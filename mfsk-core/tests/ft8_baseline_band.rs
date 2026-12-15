// SPDX-License-Identifier: GPL-3.0-only
//! `DecodeRequest::<Ft8>::baseline_band` (`Ft8Extras::baseline_band`): the noise baseline of
//! the SNR fitted over a band the caller names, apart from the band that is searched.
//!
//! `get_spectrum_baseline(dd,nfa,nfb,sbase)` (`sync8.f90:45`) fits over the decode band, and
//! `xsnr2` is measured against the fit (`ft8b.f90:479`). Searched 20 Hz either side of a
//! signal, as WSJT-X decodes a period again (`nagain`, `ft8_decode.f90:165-169`), the band
//! holds little but that signal, and WSJT-X reports another estimate in that case
//! (`ft8b.f90:483-485`). With the passband named for the baseline, the narrow decode reports
//! what a decode of the passband does.
#![cfg(feature = "fft-rustfft")]

use mfsk_core::__internal::msg::decode_request::DecodeRequest;
use mfsk_core::decoder::{DecodeParams, Decoder, Depth, SlotInput};
use mfsk_core::engine::frame::DecodeResult;
use mfsk_core::ft8::Ft8;
use mfsk_core::msg::wsjt77::{pack77, unpack77};

const SENT: &str = "K1ABC W9XYZ EN37";
const PASSBAND: (f32, f32) = (100.0, 3000.0);
/// 20 Hz either side of the signal's 1500 Hz.
const NEAR: (f32, f32) = (1480.0, 1520.0);

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn gauss(&mut self) -> f64 {
        let u1 = ((self.next() >> 11) as f64 + 0.5) / (1u64 << 53) as f64;
        let u2 = ((self.next() >> 11) as f64 + 0.5) / (1u64 << 53) as f64;
        (-2.0 * u1.ln()).sqrt() * (core::f64::consts::TAU * u2).cos()
    }
}

/// A 15 s slot holding [`SENT`] at 1500 Hz, DT 0, at `snr_db` in 2500 Hz, over white
/// Gaussian noise from `seed`.
fn slot(snr_db: f64, seed: u64) -> Vec<i16> {
    const AMP: f64 = 100.0;
    let w: Vec<&str> = SENT.split(' ').collect();
    let m77 = pack77(w[0], w[1], w[2]).expect("packs");
    let tones = mfsk_core::engine::tx::message_to_tones::<Ft8>(&m77);
    let pcm = mfsk_core::engine::tx::synthesize_i16::<Ft8>(&tones, 12_000, 1500.0, AMP as i16);
    let mut audio = vec![0f64; 180_000];
    for (a, &p) in audio[6_000..].iter_mut().zip(pcm.iter()) {
        *a = p as f64;
    }
    // Signal power AMP^2/2 against noise in 2500 of the 6000 Hz: sigma^2 * 2500/6000.
    let sigma = (AMP * AMP / 2.0 / (10f64.powf(snr_db / 10.0) * 2500.0 / 6000.0)).sqrt();
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15 ^ seed);
    audio
        .iter()
        .map(|&a| (a + sigma * rng.gauss()).round().clamp(-32768.0, 32767.0) as i16)
        .collect()
}

fn request(audio: &[i16], band: (f32, f32)) -> DecodeRequest<'_, Ft8> {
    DecodeRequest::<Ft8>::new(audio, band.0, band.1, 1.3, 50)
}

/// The SNR `results` give [`SENT`].
fn snr_of(results: &[DecodeResult], what: &str) -> f32 {
    results
        .iter()
        .find(|r| unpack77(r.message77()).as_deref() == Some(SENT))
        .unwrap_or_else(|| panic!("{what}: the signal is not decoded"))
        .snr_db
}

/// The single pass and the SIC passes, at three levels of the signal: searched 20 Hz either
/// side of it, the signal is reported far from what the passband's decode gives it, and with
/// the passband named for the baseline at the same figure.
#[test]
fn a_narrow_decode_reports_the_snr_of_the_band_named() {
    for snr_db in [-16.0, -8.0, 2.0] {
        let audio = slot(snr_db, 7);
        for sic in [false, true] {
            let shape = |band| {
                let req = request(&audio, band);
                if sic { req.sic_early() } else { req }
            };
            let at = format!("{snr_db} dB, sic {sic}");
            let wide = snr_of(&shape(PASSBAND).decode().results, &at);
            let narrow = snr_of(&shape(NEAR).decode().results, &at);
            let named = snr_of(
                &shape(NEAR)
                    .baseline_band(PASSBAND.0, PASSBAND.1)
                    .decode()
                    .results,
                &at,
            );
            println!(
                "{at}: passband {wide:.1}, 40 Hz {narrow:.1}, 40 Hz with the passband's baseline {named:.1}"
            );
            // The synthesis convention and the decoder's agree to a decibel or two.
            assert!((f64::from(wide) - snr_db).abs() < 2.5, "{at}: {wide}");
            assert!((narrow - wide).abs() > 3.0, "{at}: {narrow} against {wide}");
            assert!((named - wide).abs() < 0.05, "{at}: {named} against {wide}");
        }
    }
}

/// The decode band named for the baseline is the default said aloud: the same results.
#[test]
fn the_decode_band_named_changes_nothing() {
    let audio = slot(-12.0, 3);
    let rows = |results: &[DecodeResult]| -> Vec<(String, f32, f32, f32)> {
        results
            .iter()
            .map(|r| {
                (
                    unpack77(r.message77()).unwrap_or_default(),
                    r.freq_hz,
                    r.dt_sec,
                    r.snr_db,
                )
            })
            .collect()
    };
    for sic in [false, true] {
        let shape = || {
            let req = request(&audio, PASSBAND);
            if sic { req.sic_early() } else { req }
        };
        let plain = rows(&shape().decode().results);
        let named = rows(
            &shape()
                .baseline_band(PASSBAND.0, PASSBAND.1)
                .decode()
                .results,
        );
        assert!(!plain.is_empty());
        assert_eq!(plain, named, "sic {sic}");
    }
}

/// Through the facade: `Ft8Extras::baseline_band` beside a narrow `band_hz`.
#[test]
fn the_decoder_takes_the_band_from_its_extras() {
    let audio = slot(-8.0, 11);
    let snr = |band: (f32, f32), baseline: Option<(f32, f32)>| -> f32 {
        let mut decoder = Decoder::<Ft8>::new(DecodeParams::for_band(band).depth(Depth::Deep));
        decoder.extras_mut().baseline_band = baseline;
        decoder
            .decode(&SlotInput::i16(&audio))
            .rows
            .into_iter()
            .find(|r| r.decoded.text == SENT)
            .expect("the signal is decoded")
            .decoded
            .snr_db
    };
    let wide = snr(PASSBAND, None);
    let narrow = snr(NEAR, None);
    let named = snr(NEAR, Some(PASSBAND));
    println!(
        "passband {wide:.1}, 40 Hz {narrow:.1}, 40 Hz with the passband's baseline {named:.1}"
    );
    assert!((narrow - wide).abs() > 3.0, "{narrow} against {wide}");
    assert!((named - wide).abs() < 0.05, "{named} against {wide}");
}

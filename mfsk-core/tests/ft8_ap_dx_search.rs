//! `ApHint::dx_search`: JTDX's search for the DX call across the band (`iaptype` 31, 36, 35 of
//! `lib/ft8_mod1.f90:33-60`). Its CQ and the end of its QSO with another station are found far
//! from the QSO frequency, where the hint without the search tries no hypothesis that names the
//! DX call; on noise alone the search finds nothing.
#![cfg(feature = "fft-rustfft")]

use mfsk_core::__internal::msg::decode_request::DecodeRequest;
use mfsk_core::engine::frame::DecodeResult;
use mfsk_core::ft8::Ft8;
use mfsk_core::msg::ap::ApHint;
use mfsk_core::msg::wsjt77::unpack77;

/// The DX call, and where its signal is: far from Rx.
const DX: &str = "K1ABC";
const AT: f32 = 900.0;
const RX: f32 = 1500.0;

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

/// A 15 s slot holding `sent` at [`AT`], DT 0, at `snr_db` in 2500 Hz (none: noise alone), over
/// white Gaussian noise from `seed`.
fn slot(sent: &str, snr_db: Option<f64>, seed: u64) -> Vec<i16> {
    const AMP: f64 = 100.0;
    let w: Vec<&str> = sent.split(' ').collect();
    let m77 = mfsk_core::msg::wsjt77::pack77(w[0], w[1], w[2]).expect("packs");
    let tones = mfsk_core::engine::tx::message_to_tones::<Ft8>(&m77);
    let pcm = mfsk_core::engine::tx::synthesize_i16::<Ft8>(&tones, 12_000, AT, AMP as i16);
    let mut audio = vec![0f64; 180_000];
    if snr_db.is_some() {
        for (a, &p) in audio[6_000..].iter_mut().zip(pcm.iter()) {
            *a = p as f64;
        }
    }
    // Signal power AMP^2/2 against noise in 2500 of the 6000 Hz: sigma^2 * 2500/6000.
    let snr = snr_db.unwrap_or(-20.0);
    let sigma = (AMP * AMP / 2.0 / (10f64.powf(snr / 10.0) * 2500.0 / 6000.0)).sqrt();
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15 ^ seed);
    audio
        .iter()
        .map(|&a| (a + sigma * rng.gauss()).round().clamp(-32768.0, 32767.0) as i16)
        .collect()
}

/// The decodes of `audio` with `hint`: the band around the signal, Rx far from it.
fn decode(audio: &[i16], hint: &ApHint) -> Vec<DecodeResult> {
    DecodeRequest::<Ft8>::new(audio, AT - 150.0, AT + 150.0, 1.3, 50)
        .ap_hint(hint)
        .freq_hint(RX)
        .decode()
        .results
}

/// The pass of the decode of `sent`, if `sent` was decoded.
fn pass_of(results: &[DecodeResult], sent: &str) -> Option<u8> {
    results
        .iter()
        .find(|r| unpack77(r.message77()).as_deref() == Some(sent))
        .map(|r| r.pass)
}

/// The operator listens with K1ABC in DX Call, its square known: the hint names both calls, as
/// a station's does, and the square for the search's CQ alone.
fn hint(search: bool) -> ApHint {
    ApHint::new()
        .with_call1("UR0QQQ")
        .with_call2(DX)
        .with_dx_grid("FN42")
        .with_dx_search(search)
}

/// How many of eight slots of `sent` at `snr_db` in 2500 Hz each hint finds it in, and the
/// passes of what only the search found.
fn found(sent: &str, snr_db: f64) -> (u32, u32, Vec<u8>) {
    let (mut without, mut with, mut passes) = (0, 0, Vec::new());
    for seed in 0..8 {
        let audio = slot(sent, Some(snr_db), seed);
        let before = pass_of(&decode(&audio, &hint(false)), sent);
        let after = pass_of(&decode(&audio, &hint(true)), sent);
        without += before.is_some() as u32;
        with += after.is_some() as u32;
        if before.is_none() {
            passes.extend(after);
        }
    }
    (without, with, passes)
}

/// The DX's CQ far from Rx: without the search only the blind `CQ` (pass 12) may find it,
/// with it pass 7 locks the whole message.
#[test]
fn the_dx_s_cq_is_found_far_from_rx() {
    let (without, with, passes) = found("CQ K1ABC FN42", -22.0);
    assert!(with >= without + 3, "without {without}, with {with}");
    assert!(passes.iter().all(|&p| p == 7), "{passes:?}");
}

/// The end of the DX's QSO with another station, far from Rx: passes 24 and 26.
#[test]
fn the_end_of_the_dx_s_qso_is_found_far_from_rx() {
    for (sent, snr_db, pass) in [
        ("W9XYZ K1ABC RR73", -22.0, 24),
        ("W9XYZ K1ABC 73", -21.0, 26),
    ] {
        let (without, with, passes) = found(sent, snr_db);
        assert!(
            with >= without + 3,
            "{sent}: without {without}, with {with}"
        );
        assert!(passes.iter().all(|&p| p == pass), "{sent}: {passes:?}");
    }
}

/// Noise alone: the search names the DX call in nothing.
#[test]
fn the_search_finds_nothing_in_noise() {
    for seed in 0..24 {
        let audio = slot("CQ K1ABC FN42", None, 100 + seed);
        let named: Vec<String> = decode(&audio, &hint(true))
            .iter()
            .filter_map(|r| unpack77(r.message77()))
            .filter(|m| m.contains(DX))
            .collect();
        assert!(named.is_empty(), "seed {seed}: {named:?}");
    }
}

//! `Ft8Extras::sync_lag`: the coarse search looks for a late signal further than the ±2.5 s of
//! `sync8.f90`, as far as JTDX keeps one (+3.0 s, `sync8.f90:189-193` of JTDX 2.2.159).
#![cfg(feature = "fft-rustfft")]

use mfsk_core::decoder::{DecodeParams, Decoder, Depth, Ft8Strategy, SlotInput};
use mfsk_core::ft8::Ft8;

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

/// A 15 s slot holding `text` at 1500 Hz and DT `dt_sec`, at `snr_db` in 2500 Hz, over white
/// Gaussian noise from `seed`. What of the frame falls after the 15 s is not there.
fn slot(text: &str, dt_sec: f64, snr_db: f64, seed: u64) -> Vec<i16> {
    const AMP: f64 = 100.0;
    let w: Vec<&str> = text.split(' ').collect();
    let m77 = mfsk_core::msg::wsjt77::pack77(w[0], w[1], w[2]).expect("packs");
    let tones = mfsk_core::engine::tx::message_to_tones::<Ft8>(&m77);
    let pcm = mfsk_core::engine::tx::synthesize_i16::<Ft8>(&tones, 12_000, 1500.0, AMP as i16);
    let mut audio = vec![0f64; 180_000];
    let start = ((0.5 + dt_sec) * 12_000.0).round() as usize;
    for (a, &p) in audio[start..].iter_mut().zip(pcm.iter()) {
        *a = p as f64;
    }
    let sigma = (AMP * AMP / 2.0 / (10f64.powf(snr_db / 10.0) * 2500.0 / 6000.0)).sqrt();
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15 ^ seed);
    audio
        .iter()
        .map(|&a| (a + sigma * rng.gauss()).round().clamp(-32768.0, 32767.0) as i16)
        .collect()
}

/// `(DT, SNR)` of `text` in one pass over `audio`, read to its end, with the coarse search's
/// window `±sync_lag` seconds or the crate's.
fn decoded(audio: &[i16], text: &str, sync_lag: Option<f32>) -> Option<(f32, f32)> {
    let mut decoder =
        Decoder::<Ft8>::new(DecodeParams::for_band((100.0, 3000.0)).depth(Depth::Normal));
    decoder.extras_mut().sync_lag = sync_lag;
    decoder.extras_mut().audio_end = Some(audio.len());
    decoder.extras_mut().tuning.strategy = Some(Ft8Strategy::SinglePass);
    decoder
        .decode(&SlotInput::i16(audio))
        .rows
        .into_iter()
        .find(|row| row.decoded.text == text)
        .map(|row| (row.native.dt_sec, row.native.snr_db))
}

/// A strong signal at DT +2.7 s, from a station whose clock is late: the crate's window ends
/// at +2.46 s and the fine sync reaches 70 ms past it, so the signal is not found; a window of
/// ±3.0 s finds it where it is. A signal on time is decoded the same in either window. Fails
/// if the window does not reach the coarse search of the decoder's own pass.
#[test]
fn a_signal_later_than_the_window_of_wsjtx_is_found_in_a_wider_one() {
    let text = "K1ABC W9XYZ -10";
    let late = slot(text, 2.7, 0.0, 7);
    assert_eq!(decoded(&late, text, None), None, "found outside ±2.5 s");
    let (dt, _) = decoded(&late, text, Some(3.0)).expect("found in ±3.0 s");
    assert!((dt - 2.7).abs() < 0.05, "found at DT {dt}");

    let on_time = slot(text, 0.2, 0.0, 7);
    let plain = decoded(&on_time, text, None);
    assert!(plain.is_some());
    assert_eq!(plain, decoded(&on_time, text, Some(3.0)));
}

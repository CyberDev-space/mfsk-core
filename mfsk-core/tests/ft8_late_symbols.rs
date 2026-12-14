//! `Ft8Extras::audio_end`: the last symbols of a late signal are read as far as the audio
//! goes, past the 14.06 s that `ft8b.f90` and `sync8d.f90` read of a period (`NP2=2812`).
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

/// `(hard errors, DT)` of `text` in one pass over `audio`, told where the audio ends or not.
/// One pass, because a staged decode reports a strong signal from a prefix of the period,
/// where the symbols not recorded yet are missing whatever the bound.
fn decoded(audio: &[i16], text: &str, audio_end: Option<usize>) -> Option<(u32, f32)> {
    let mut decoder =
        Decoder::<Ft8>::new(DecodeParams::for_band((100.0, 3000.0)).depth(Depth::Normal));
    decoder.extras_mut().audio_end = audio_end;
    decoder.extras_mut().tuning.strategy = Some(Ft8Strategy::SinglePass);
    decoder
        .decode(&SlotInput::i16(audio))
        .rows
        .into_iter()
        .find(|row| row.decoded.text == text)
        .map(|row| (row.native.hard_errors, row.native.dt_sec))
}

/// A strong signal at DT +2.4 s starts at sample 580 of the baseband: its last three message
/// symbols (69 to 71, `580 + 69 * 32 + 31 = 2819`) and its closing Costas array reach past
/// sample 2812. As WSJT-X reads the period they count for nothing, and the message is
/// decoded on the rest with the bits of those symbols wrong where they fell; told that the
/// audio goes on to 15 s, the decoder reads them and no bit is wrong. A signal on time is
/// decoded the same either way. Fails if the bound does not reach the symbol spectra of a
/// candidate.
#[test]
fn the_last_symbols_of_a_late_signal_are_read_as_far_as_the_audio_goes() {
    let text = "K1ABC W9XYZ -10";
    let late = slot(text, 2.4, 0.0, 7);
    let (cut, _) = decoded(&late, text, None).expect("decodes without its last symbols");
    let (whole, _) = decoded(&late, text, Some(late.len())).expect("decodes with them");
    assert!(
        cut > 0,
        "the symbols past `NP2` were read with no end given"
    );
    assert_eq!(
        whole, 0,
        "the symbols past `NP2` were not read up to the end given"
    );

    let on_time = slot(text, 0.0, 0.0, 7);
    let plain = decoded(&on_time, text, None);
    assert_eq!(plain.map(|d| d.0), Some(0));
    assert_eq!(plain, decoded(&on_time, text, Some(on_time.len())));
}

/// The same signal in a period recorded up to 14.4 s, as a live one is when it is decoded,
/// the rest of the slice being padding. Told where the audio ends, the decoder reads the two
/// message symbols that lie in it (70 ends at sample 2851 of 2880) and not the one that
/// reaches into the padding: fewer bits are wrong than at `NP2`.
#[test]
fn a_late_signal_is_read_to_the_end_of_a_period_decoded_at_14_4_s() {
    let text = "K1ABC W9XYZ -10";
    let end = 172_800;
    let mut live = slot(text, 2.4, 0.0, 7);
    live[end..].fill(0);
    let (cut, _) = decoded(&live, text, None).expect("decodes at `NP2`");
    let (to_the_end, _) = decoded(&live, text, Some(end)).expect("decodes to the end");
    assert!(
        to_the_end < cut,
        "{to_the_end} bits wrong to the end of the audio, {cut} at `NP2`"
    );
}

// SPDX-License-Identifier: GPL-3.0-only
//! `DecodeResult::quality`: WSJT-X's `qual`. `ft8_decoded`, `ft4_decoded` and `fst4_decoded` put
//! `?` after a decode that took something as known when the figure is under 0.17
//! (`decoder_callbacks.f90:464-467`, `:547-550`, `:605-608`).
//!
//! - **Against `jt9`.** The tag column of `tests/fixtures/ft8_lib_jt9_beta6.tsv` is what
//!   `jt9 -8 -d 3` of WSJT-X v3.3.0-beta6 printed after each decode of ft8_lib's 22 recordings:
//!   eleven `a1`, three of them with `?`. Each of them this decoder makes by the same
//!   hypothesis has its figure on `jt9`'s side of 0.17, the ones that sit on the limit too
//!   (0.1665 and 0.1678 marked, 0.1703 not).
//! - **Who has it.** A find of an a-priori pass of FT8's ladder or of FT4's, of a7 and of a8.
//!   A decode with nothing taken as known has none.
#![cfg(all(feature = "ft4", feature = "fft-rustfft"))]

#[allow(dead_code)]
mod common;
use common::load_wav_i16;

use mfsk_core::__internal::msg::decode_request::DecodeRequest;
use mfsk_core::decoder::{ApMode, DecodeParams, Decoder, Depth, SlotInput};
use mfsk_core::engine::frame::{DecodeMethod, DecodeResult};
use mfsk_core::ft4::Ft4;
use mfsk_core::ft8::Ft8;
use mfsk_core::ft8::list_decode::{PASS_ID_A7, PASS_ID_A8};
use mfsk_core::msg::ap::ApHint;
use mfsk_core::msg::wsjt77::{pack77, unpack77};

const REFERENCE: &str = include_str!("fixtures/ft8_lib_jt9_beta6.tsv");

/// `if(qual.lt.0.17) decoded0(37:37)='?'`.
const LIMIT: f32 = 0.17;

/// What holds for every decode: an a-priori find has the figure, and it is no more than the
/// hard errors alone leave (`dmin` is a sum of magnitudes); a list decode has one of the
/// constants of `ft8_decode.f90:278` and `:301-302`; nothing else has a figure.
fn holds(r: &DecodeResult, at: &str) {
    match (r.method, r.quality) {
        (Some(DecodeMethod::Ap { .. }), Some(q)) => assert!(
            q.is_finite() && q <= 1.0 - r.hard_errors as f32 / 60.0 + 1e-4,
            "{at}: {q} with {} hard errors",
            r.hard_errors
        ),
        (Some(DecodeMethod::Ap { .. }), None) => panic!("{at}: an a-priori find with no figure"),
        (Some(DecodeMethod::ListA7), q) => assert_eq!(q, Some(1.0), "{at}: a7"),
        (Some(DecodeMethod::ListA8), q) => {
            assert!(q == Some(1.0) || q == Some(0.16), "{at}: a8 has {q:?}")
        }
        (method, q) => assert_eq!(q, None, "{at}: {method:?}"),
    }
}

#[test]
fn the_figure_marks_what_jt9_marks() {
    // (recording, message, marked `?`) of every decode `jt9` made by a-priori.
    let tagged: Vec<(&str, &str, bool)> = REFERENCE
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            let tag = f.get(5).copied().unwrap_or("");
            tag.contains("a1").then(|| (f[0], f[4], tag.contains('?')))
        })
        .collect();
    assert_eq!(tagged.len(), 11, "{tagged:?}");
    assert_eq!(tagged.iter().filter(|t| t.2).count(), 3, "{tagged:?}");

    let mut files: Vec<&str> = tagged.iter().map(|t| t.0).collect();
    files.dedup();
    let (mut compared, mut marked, mut on_the_limit) = (0, 0, 0);
    for file in files {
        let path = format!(
            "{}/../embedded-poc/assets/{file}.wav",
            env!("CARGO_MANIFEST_DIR")
        );
        let audio = load_wav_i16(&path);
        let params = DecodeParams::for_band((200.0, 3000.0))
            .depth(Depth::Deep)
            .ap(ApMode::Full);
        let rows = Decoder::<Ft8>::new(params)
            .decode(&SlotInput::i16(&audio))
            .rows;
        for row in &rows {
            holds(&row.native, &format!("{file}: `{}`", row.decoded.text));
        }
        for (_, msg, jt9_marks) in tagged.iter().filter(|t| t.0 == file) {
            let row = rows
                .iter()
                .find(|r| r.decoded.text == *msg)
                .unwrap_or_else(|| panic!("{file}: `{msg}` is not decoded"));
            // One of the eleven this decoder reads with nothing assumed (`CQ DO2HC JO50`, by
            // the OSD): no figure and no mark, and `jt9` has no mark on it either.
            let Some(q) = row.native.quality else {
                assert!(!jt9_marks, "{file}: `{msg}` has no figure");
                continue;
            };
            println!("{file}\t{msg}\t{q:.4}\tjt9 marks it: {jt9_marks}");
            // Three of the figures are within 0.004 of the limit, one of them by 0.0003: an
            // FFT kernel that rounds differently (NEON on aarch64) may put such a one on the
            // other side. They are held to `jt9` on x86-64.
            if (q - LIMIT).abs() < 0.005 {
                on_the_limit += 1;
                if !cfg!(target_arch = "x86_64") {
                    continue;
                }
            }
            compared += 1;
            marked += usize::from(q < LIMIT);
            assert_eq!(q < LIMIT, *jt9_marks, "{file}: `{msg}` has {q}");
        }
    }
    println!("compared {compared}, marked {marked}, on the limit {on_the_limit}");
    if cfg!(target_arch = "x86_64") {
        assert_eq!((compared, marked, on_the_limit), (10, 3, 3));
    } else {
        assert!(compared >= 7 && marked >= 1, "{compared}, {marked}");
    }
}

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

/// A 15 s slot of FT8 holding `text` at 1500 Hz, DT 0, at `snr_db` in 2500 Hz, over white
/// Gaussian noise from `seed`.
fn ft8_slot(text: &str, snr_db: f64, seed: u64) -> Vec<i16> {
    const AMP: f64 = 100.0;
    let w: Vec<&str> = text.split(' ').collect();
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

fn ft8_request(audio: &[i16]) -> DecodeRequest<'_, Ft8> {
    DecodeRequest::<Ft8>::new(audio, 100.0, 3000.0, 1.3, 50)
}

fn text_of(r: &DecodeResult) -> String {
    unpack77(r.message77()).unwrap_or_default()
}

/// FT8 with the QSO known: the partner's message under the noise is found by an a-priori
/// pass and has the figure; a signal read with nothing assumed has none.
#[test]
fn a_find_of_the_ladders_a_priori_passes_has_the_figure() {
    let sent = "W9XYZ K1ABC RR73";
    let known = ApHint::new().with_call1("W9XYZ").with_call2("K1ABC");
    let (mut by_ap, mut marked) = (0, 0);
    for snr_db in [-22.0, -23.0, -24.0] {
        for seed in 1..=8u64 {
            let audio = ft8_slot(sent, snr_db, seed);
            let results = ft8_request(&audio)
                .ap_hint(&known)
                .freq_hint(1500.0)
                .decode()
                .results;
            for r in &results {
                holds(r, &format!("{snr_db} dB, seed {seed}: `{}`", text_of(r)));
                if let Some(q) = r.quality {
                    by_ap += 1;
                    marked += usize::from(q < LIMIT);
                }
            }
        }
    }
    println!("{by_ap} a-priori finds, {marked} of them under the limit");
    // Both sides of the limit are there: the figure is not a constant.
    assert!(marked > 0 && marked < by_ap, "{marked} of {by_ap}");

    let loud = ft8_slot(sent, -10.0, 1);
    let results = ft8_request(&loud)
        .ap_hint(&known)
        .freq_hint(1500.0)
        .decode()
        .results;
    let r = results
        .iter()
        .find(|r| text_of(r) == sent)
        .expect("a -10 dB signal is decoded");
    assert_eq!((r.method, r.quality), (Some(DecodeMethod::Bp), None));
}

/// a7 and a8: the constants of `ft8_decode.f90`.
#[test]
fn the_list_decoders_give_their_constants() {
    let prev_audio = ft8_slot("K1ABC W9XYZ -10", -10.0, 1);
    let prev = ft8_request(&prev_audio).decode().results;
    let cur = ft8_slot("K1ABC W9XYZ RR73", -23.0, 2);
    let with = ft8_request(&cur).previous_cycle(&prev).decode().results;
    let a7 = with
        .iter()
        .find(|r| r.pass == PASS_ID_A7)
        .expect("a7 finds the pair's next message");
    assert_eq!(a7.quality, Some(1.0));
    for r in &with {
        holds(r, "a7");
    }

    let hint = ApHint::new()
        .with_call1("K1ABC")
        .with_call2("W9XYZ")
        .with_grid("EN37");
    let cur = ft8_slot("K1ABC W9XYZ R-12", -24.0, 3);
    let with = ft8_request(&cur)
        .ap_hint(&hint)
        .freq_hint(1500.0)
        .decode()
        .results;
    let a8 = with
        .iter()
        .find(|r| r.pass == PASS_ID_A8)
        .expect("a8 finds the QSO's message");
    assert!(a8.quality.is_some());
    for r in &with {
        holds(r, "a8");
    }
}

/// The LCG and the SNR convention of `ft4_ap_scramble.rs`.
struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0
    }
    fn u(&mut self) -> f32 {
        ((self.next() >> 11) as f32 + 1.0) / ((1u64 << 53) as f32 + 1.0)
    }
    fn gauss(&mut self) -> f32 {
        let (u, v) = (self.u(), self.u());
        (-2.0 * u.ln()).sqrt() * (2.0 * core::f32::consts::PI * v).cos()
    }
}

/// A 7.5 s slot of FT4 holding `msg77` at `freq_hz`, at `snr_db` in 2500 Hz.
fn ft4_slot(msg77: &[u8; 77], freq_hz: f32, snr_db: f32, seed: u64) -> Vec<i16> {
    const FS: f32 = 12_000.0;
    const SLOT: usize = 90_000;
    let mut mix = vec![0.0f32; SLOT];
    let amp = (4.0 * 10f32.powf(snr_db / 10.0) * 2_500.0 / FS).sqrt();
    let itone = mfsk_core::engine::tx::message_to_tones::<Ft4>(msg77);
    let pcm = mfsk_core::engine::tx::synthesize::<Ft4>(&itone, 12_000, freq_hz, amp);
    // `synthesize` frames the tones with a ramp symbol each side: the tones start at 0.5 s.
    let start = (0.5 * FS) as usize - mfsk_core::engine::tx::synth_lead_samples::<Ft4>(12_000);
    for (i, s) in pcm.iter().take(SLOT - start).enumerate() {
        mix[start + i] += s;
    }
    let mut rng = Lcg(seed.wrapping_add(1));
    for s in mix.iter_mut() {
        *s += rng.gauss();
    }
    let peak = mix.iter().map(|x| x.abs()).fold(0.0f32, f32::max).max(1e-6);
    let scale = 29_000.0 / peak;
    mix.iter()
        .map(|&s| (s * scale).clamp(-32_768.0, 32_767.0) as i16)
        .collect()
}

/// FT4: a find of the a-priori rung has the figure of `ft4_decode.f90:452`, and a decode with
/// nothing assumed has none.
#[test]
fn a_find_of_ft4s_a_priori_rung_has_the_figure() {
    let msg = pack77("CQ", "JA1ABC", "PM95").expect("pack");
    let hint = ApHint::new()
        .with_call1("CQ")
        .with_call2("JA1ABC")
        .with_grid("PM95");
    let (mut by_ap, mut plain) = (0, 0);
    for snr in [-12.0f32, -17.0, -18.0, -19.0] {
        for seed in 0..12u64 {
            let audio = ft4_slot(&msg, 1000.0, snr, 0x51EED + seed);
            let results = DecodeRequest::<Ft4>::new(&audio, 300.0, 2700.0, 1.2, 50)
                .ap_hint(&hint)
                .freq_hint(1000.0)
                .decode()
                .results;
            for r in &results {
                holds(r, &format!("{snr} dB, seed {seed}"));
                match r.quality {
                    Some(_) => by_ap += 1,
                    None => plain += 1,
                }
            }
        }
    }
    println!("FT4: {by_ap} a-priori finds, {plain} with nothing assumed");
    assert!(by_ap > 0 && plain > 0, "{by_ap}, {plain}");
}

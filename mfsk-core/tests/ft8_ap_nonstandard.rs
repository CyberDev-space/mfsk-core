//! `ApHint::nonstandard`: a DX call that is not a standard callsign, taken as known as WSJT-X
//! sends it, as JTDX's a-priori types for such a call do (`ndxnsaptypes`,
//! `lib/ft8_mod1.f90:54-60`). What the DX sends the operator at the QSO frequency, and its CQ
//! and the end of its QSO with another station far from it ([`ApHint::dx_search`]), are found
//! with the hint that names it, where without the switch nothing of it is locked; on noise
//! alone nothing names it.
#![cfg(feature = "fft-rustfft")]

use mfsk_core::__internal::msg::decode_request::DecodeRequest;
use mfsk_core::engine::frame::DecodeResult;
use mfsk_core::ft8::Ft8;
use mfsk_core::msg::ap::ApHint;
use mfsk_core::msg::wsjt77::{Pack77Options, pack77_message, unpack77};

/// The operator, the QSO frequency, and where a station far from it is.
const MY: &str = "UR0QQQ";
const RX: f32 = 1500.0;
const FAR: f32 = 900.0;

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

/// The 77 bits of `sent`, as WSJT-X packs it.
fn bits(sent: &str) -> [u8; 77] {
    pack77_message(sent, &Pack77Options::new())
        .expect("packs")
        .bits
}

/// A 15 s slot holding `sent` at `at` Hz, DT 0, at `snr_db` in 2500 Hz (none: noise alone),
/// over white Gaussian noise from `seed`.
fn slot(sent: &str, at: f32, snr_db: Option<f64>, seed: u64) -> Vec<i16> {
    const AMP: f64 = 100.0;
    let tones = mfsk_core::engine::tx::message_to_tones::<Ft8>(&bits(sent));
    let pcm = mfsk_core::engine::tx::synthesize_i16::<Ft8>(&tones, 12_000, at, AMP as i16);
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

/// The decodes of `audio` with `hint` in the band around `at`.
fn decode(audio: &[i16], at: f32, hint: &ApHint) -> Vec<DecodeResult> {
    DecodeRequest::<Ft8>::new(audio, at - 150.0, at + 150.0, 1.3, 50)
        .ap_hint(hint)
        .freq_hint(RX)
        .decode()
        .results
}

/// The pass of the decode of `sent`, if `sent` was decoded.
fn pass_of(results: &[DecodeResult], sent: &str) -> Option<u8> {
    let sent = bits(sent);
    results
        .iter()
        .find(|r| r.message77() == sent.as_slice())
        .map(|r| r.pass)
}

/// The operator waits for `dx`, its square known, and looks for it across the band, as
/// `fts-decode` tells the decoder; `on` is the switch.
fn hint(dx: &str, on: bool) -> ApHint {
    ApHint::new()
        .with_call1(MY)
        .with_call2(dx)
        .with_dx_grid("FN42")
        .with_dx_search(true)
        .with_nonstandard(on)
}

/// How many of eight slots of `sent` from `dx` at `at` and `snr_db` each hint finds it in, and
/// the passes of what only the switch found.
fn found(dx: &str, sent: &str, at: f32, snr_db: f64) -> (u32, u32, Vec<u8>) {
    let (mut without, mut with, mut passes) = (0, 0, Vec::new());
    for seed in 0..8 {
        let audio = slot(sent, at, Some(snr_db), seed);
        let before = pass_of(&decode(&audio, at, &hint(dx, false)), sent);
        let after = pass_of(&decode(&audio, at, &hint(dx, true)), sent);
        without += before.is_some() as u32;
        with += after.is_some() as u32;
        if before.is_none() {
            passes.extend(after);
        }
    }
    (without, with, passes)
}

/// The cases: who sends, what, where, at what SNR, and the pass that finds it.
const CASES: &[(&str, &str, f32, f64, u8)] = &[
    // Type 4, all 77 bits: the end of the QSO with the operator, the DX's CQ.
    ("EM35UARL", "<UR0QQQ> EM35UARL RR73", RX, -22.0, 10),
    ("EM35UARL", "<UR0QQQ> EM35UARL RRR", RX, -22.0, 9),
    ("PJ4/K1ABC", "<UR0QQQ> PJ4/K1ABC 73", RX, -22.0, 11),
    ("EM35UARL", "CQ EM35UARL", FAR, -22.0, 7),
    // Type 4 with the other station's hash left to the signal.
    ("EM35UARL", "<W9XYZ> EM35UARL RR73", FAR, -22.0, 24),
    ("PJ4/K1ABC", "<W9XYZ> PJ4/K1ABC 73", FAR, -21.0, 26),
    // Type 1, the DX as a hash: its report.
    ("EM35UARL", "UR0QQQ <EM35UARL> -15", RX, -22.0, 8),
    // Type 2: /P in its field. (WSJT-X drops a message with /R outside a contest.)
    ("K1ABC/P", "UR0QQQ K1ABC/P RR73", RX, -22.0, 10),
    ("K1ABC/P", "UR0QQQ K1ABC/P -15", RX, -22.0, 8),
    ("K1ABC/P", "CQ K1ABC/P FN42", FAR, -22.0, 7),
    ("K1ABC/P", "W9XYZ K1ABC/P RR73", FAR, -22.0, 24),
];

#[test]
#[ignore]
fn probe() {
    for &(dx, sent, at, _, _) in CASES {
        for snr in [-24.0, -23.0, -22.0, -21.0, -20.0] {
            let (without, with, passes) = found(dx, sent, at, snr);
            println!("{sent:28} {snr:5.0} dB: without {without}, with {with}, {passes:?}");
        }
    }
}

/// Each message of a DX call that is not a standard one is found with the switch where it is
/// not without it, by the pass that takes it as JTDX does. The OSD need not return every locked
/// bit as locked, as in WSJT-X: an end of the DX's QSO may come out of the search's other pass.
#[test]
fn what_a_dx_call_that_is_not_a_standard_one_sends_is_found() {
    for &(dx, sent, at, snr_db, pass) in CASES {
        let (without, with, passes) = found(dx, sent, at, snr_db);
        assert!(
            with >= without + 3,
            "{sent}: without {without}, with {with}"
        );
        let fits = |p: u8| p == pass || (matches!(pass, 24 | 26) && matches!(p, 24..=26));
        assert!(passes.iter().all(|&p| fits(p)), "{sent}: {passes:?}");
    }
}

/// Noise alone: none of the passes that name the DX call finds anything.
#[test]
fn nothing_is_found_in_noise() {
    for dx in ["EM35UARL", "K1ABC/P"] {
        for seed in 0..24 {
            let audio = slot("CQ EM35UARL", RX, None, 100 + seed);
            let named: Vec<(u8, Option<String>)> = [RX, FAR]
                .iter()
                .flat_map(|&at| decode(&audio, at, &hint(dx, true)))
                .filter(|r| matches!(r.pass, 7..=11 | 24..=26))
                .map(|r| (r.pass, unpack77(r.message77())))
                .collect();
            assert!(named.is_empty(), "{dx}, seed {seed}: {named:?}");
        }
    }
}

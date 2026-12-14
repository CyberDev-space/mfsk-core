//! `ApHint::max_errors`: the caller's bound on the hard errors of what its hypotheses find,
//! applied where the find is made, so that a find over the bound leaves the LLR variants and
//! hypotheses that follow still to be tried.
#![cfg(feature = "fft-rustfft")]

use mfsk_core::__internal::msg::decode_request::DecodeRequest;
use mfsk_core::engine::frame::DecodeResult;
use mfsk_core::ft8::Ft8;
use mfsk_core::msg::ap::ApHint;
use mfsk_core::msg::wsjt77::unpack77;

/// What the partner sends: the end of a QSO with the station that decodes.
const SENT: &str = "W9XYZ K1ABC RR73";
/// The caller's bound: stricter than the 36 of `ft8b.f90`.
const MOST: u32 = 24;
/// The blind `CQ` hypothesis, which is not the hint's.
const PASS_BLIND_CQ: u8 = 12;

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
    let m77 = mfsk_core::msg::wsjt77::pack77(w[0], w[1], w[2]).expect("packs");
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

/// The decodes of `audio` with the QSO known: both callsigns, at the signal's frequency.
fn decode(audio: &[i16], hint: &ApHint) -> Vec<DecodeResult> {
    DecodeRequest::<Ft8>::new(audio, 1400.0, 1600.0, 1.3, 50)
        .ap_hint(hint)
        .freq_hint(1500.0)
        .decode()
        .results
}

fn sent(results: &[DecodeResult]) -> Option<&DecodeResult> {
    results
        .iter()
        .find(|r| unpack77(r.message77()).as_deref() == Some(SENT))
}

/// A decode found under a hypothesis of the hint: every a-priori pass but the blind `CQ`.
fn of_the_hint(r: &DecodeResult) -> bool {
    (5..=13).contains(&r.pass) && r.pass != PASS_BLIND_CQ
}

#[test]
fn a_find_over_the_bound_does_not_end_the_search() {
    let known = ApHint::new().with_call1("W9XYZ").with_call2("K1ABC");
    let bounded = known.clone().with_max_errors(MOST);

    // The bound applied by the caller, to what a decode without it gives back, against the
    // bound applied in the decoder.
    let (mut found, mut kept_by_the_caller, mut kept_inside) = (0, 0, 0);
    for snr_db in [-22.0, -23.0, -24.0] {
        for seed in 1..=20u64 {
            let audio = slot(snr_db, seed);

            let free = decode(&audio, &known);
            if let Some(r) = sent(&free) {
                found += 1;
                if !of_the_hint(r) || r.hard_errors <= MOST {
                    kept_by_the_caller += 1;
                }
            }

            let inside = decode(&audio, &bounded);
            for r in inside.iter().filter(|r| of_the_hint(r)) {
                assert!(
                    r.hard_errors <= MOST,
                    "{snr_db} dB, seed {seed}: pass {} with {} hard errors",
                    r.pass,
                    r.hard_errors
                );
            }
            kept_inside += usize::from(sent(&inside).is_some());
        }
    }
    println!("found {found}, kept by the caller {kept_by_the_caller}, kept inside {kept_inside}");
    // A caller's refusal of the first find loses the message; the decoder's leaves the
    // variants and hypotheses that follow to find it within the bound.
    assert!(
        kept_by_the_caller < found,
        "{kept_by_the_caller} of {found}"
    );
    assert!(
        kept_inside > kept_by_the_caller,
        "{kept_inside} against {kept_by_the_caller}"
    );
}

#[test]
fn without_the_bound_nothing_changes() {
    let known = ApHint::new().with_call1("W9XYZ").with_call2("K1ABC");
    assert_eq!(known.max_errors, None);
    // A bound at the decoder's own (36: a find with 36 hard errors or more is refused
    // already) changes nothing either.
    let at_the_decoders = known.clone().with_max_errors(35);
    for seed in 1..=5u64 {
        let audio = slot(-23.0, seed);
        let a = decode(&audio, &known);
        let b = decode(&audio, &at_the_decoders);
        assert_eq!(a.len(), b.len(), "seed {seed}");
        for (x, y) in a.iter().zip(&b) {
            assert_eq!(x.message77(), y.message77(), "seed {seed}");
            assert_eq!(
                (x.pass, x.hard_errors),
                (y.pass, y.hard_errors),
                "seed {seed}"
            );
        }
    }
}

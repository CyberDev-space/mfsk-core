//! `ApHint::look_past`: a find of the hint's hypotheses with more hard errors than the caller
//! will accept is set aside where it is made, so that the LLR variants and hypotheses that
//! follow are still tried; and it stands when they find nothing the caller would rather have.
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
fn a_find_looked_past_does_not_end_the_search() {
    let known = ApHint::new().with_call1("W9XYZ").with_call2("K1ABC");
    let looking = known.clone().with_look_past(MOST);
    // What the caller keeps of a decode: its bound, on the finds of the hint's hypotheses.
    let kept = |r: &DecodeResult| !of_the_hint(r) || r.hard_errors <= MOST;

    let (mut found, mut kept_before, mut kept_looking) = (0, 0, 0);
    for snr_db in [-22.0, -23.0, -24.0] {
        for seed in 1..=20u64 {
            let audio = slot(snr_db, seed);
            let first = decode(&audio, &known);
            let past = decode(&audio, &looking);
            // The candidate has a decode with the one as with the other.
            assert_eq!(first.len(), past.len(), "{snr_db} dB, seed {seed}");
            if let Some(r) = sent(&first) {
                found += 1;
                kept_before += usize::from(kept(r));
                let p = sent(&past).unwrap_or_else(|| panic!("{snr_db} dB, seed {seed}: lost"));
                kept_looking += usize::from(kept(p));
                if (p.pass, p.hard_errors) != (r.pass, r.hard_errors) || !kept(r) {
                    println!(
                        "{snr_db} dB, seed {seed}: pass {} with {} hard errors -> pass {} with {}",
                        r.pass, r.hard_errors, p.pass, p.hard_errors
                    );
                }
                // Looked past only for a find the caller would rather have.
                assert!(
                    p.hard_errors == r.hard_errors || p.hard_errors <= MOST,
                    "{snr_db} dB, seed {seed}: {} hard errors for {}",
                    p.hard_errors,
                    r.hard_errors
                );
            }
        }
    }
    println!(
        "found {found}, kept of the first finds {kept_before}, kept looking past {kept_looking}"
    );
    // The caller's bound on the first find loses the message; looked past, the same
    // hypothesis finds it within the bound on a later LLR variant.
    assert!(kept_before < found, "{kept_before} of {found}");
    assert!(
        kept_looking > kept_before,
        "{kept_looking} against {kept_before}"
    );
}

/// The same rows, message by message.
fn same(a: &[DecodeResult], b: &[DecodeResult], at: &str) {
    assert_eq!(a.len(), b.len(), "{at}");
    for (x, y) in a.iter().zip(b) {
        assert_eq!(x.message77(), y.message77(), "{at}");
        assert_eq!((x.pass, x.hard_errors), (y.pass, y.hard_errors), "{at}");
        assert_eq!(x.quality, y.quality, "{at}");
    }
}

#[test]
fn a_find_stands_when_there_is_none_within_the_number() {
    let known = ApHint::new().with_call1("W9XYZ").with_call2("K1ABC");
    // No find under the noise has no hard error at all: every one is set aside, the search
    // goes through every variant and hypothesis, and the first find stands.
    let none_within = known.clone().with_look_past(0);
    let mut of_the_hints = 0;
    for seed in 1..=10u64 {
        let audio = slot(-23.0, seed);
        let first = decode(&audio, &known);
        of_the_hints += first.iter().filter(|r| of_the_hint(r)).count();
        same(
            &first,
            &decode(&audio, &none_within),
            &format!("seed {seed}"),
        );
    }
    assert!(
        of_the_hints >= 3,
        "{of_the_hints} finds of the hint's hypotheses"
    );
}

#[test]
fn without_it_nothing_changes() {
    let known = ApHint::new().with_call1("W9XYZ").with_call2("K1ABC");
    assert_eq!(known.look_past, None);
    // Nor with a number at the decoder's own bound (36: a find with 36 hard errors or more
    // is refused already).
    let at_the_decoders = known.clone().with_look_past(35);
    for seed in 1..=5u64 {
        let audio = slot(-23.0, seed);
        same(
            &decode(&audio, &known),
            &decode(&audio, &at_the_decoders),
            &format!("seed {seed}"),
        );
    }
}

//! A synthetic FT8 period for the tests of the coarse search: four signals, two of them a `CQ`,
//! over white noise that is the same on every run, the whole of each signal or some of its symbols.

use alloc::vec;
use alloc::vec::Vec;

use super::super::params::{NMAX, NSPS};
use crate::ft8::Ft8;
use crate::msg::wsjt77::pack77;

/// splitmix64 and Box-Muller.
struct Rng(u64);

impl Rng {
    fn next_f64(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }

    fn gauss(&mut self) -> f64 {
        let (u1, u2) = (self.next_f64().max(1e-300), self.next_f64());
        (-2.0 * u1.ln()).sqrt() * (2.0 * core::f64::consts::PI * u2).cos()
    }
}

/// A signal of a period: its three words, its frequency, its DT and its amplitude.
pub(super) type Sig = (&'static str, &'static str, &'static str, f32, f32, i16);

pub(super) const SIGS: [Sig; 4] = [
    ("CQ", "K1ABC", "FN42", 612.5, 0.0, 900),
    ("W9XYZ", "K1ABC", "-11", 1031.25, 0.36, 900),
    ("CQ", "JA1ZZZ", "PM95", 1503.125, -0.4, 900),
    ("K1ABC", "W9XYZ", "R-09", 2253.125, 1.2, 900),
];

/// A period of `sigs` over white noise of `sigma`.
pub(super) fn period(sigs: &[Sig], sigma: f64, seed: u64) -> Vec<i16> {
    period_of_symbols(sigs, sigma, seed, |_| true)
}

/// [`period`] with only the symbols `keep` keeps of each signal (by their index, 0 to 78): the
/// others are left out of the audio, and the noise is there as everywhere.
pub(super) fn period_of_symbols(
    sigs: &[Sig],
    sigma: f64,
    seed: u64,
    keep: impl Fn(usize) -> bool,
) -> Vec<i16> {
    let mut acc = vec![0.0f64; NMAX];
    for &(c1, c2, c3, f0, dt, amp) in sigs {
        let m = pack77(c1, c2, c3).expect("a message");
        let tones = crate::engine::tx::message_to_tones::<Ft8>(&m);
        let wave = crate::engine::tx::synthesize_i16::<Ft8>(&tones, 12_000, f0, amp);
        let start = ((0.5 + dt) * 12_000.0) as usize;
        for (k, (a, &w)) in acc[start..].iter_mut().zip(&wave).enumerate() {
            // FT8 has no ramp before its first symbol: symbol `k / NSPS` of the wave
            if keep(k / NSPS) {
                *a += w as f64;
            }
        }
    }
    let mut rng = Rng(seed);
    acc.iter()
        .map(|&a| (a + sigma * rng.gauss()).round().clamp(-32768.0, 32767.0) as i16)
        .collect()
}

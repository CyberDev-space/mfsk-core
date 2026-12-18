//! The coarse search with the nine data symbols a `CQ` fixes counted beside the Costas arrays,
//! as JTDX's `sync8.f90:116-155` (JTDX 2.2.159) counts them, on WSJT-X's metric.
//!
//! A standard message starts with its first callsign, 28 bits, and a plain `CQ` puts 2 there:
//! the nine symbols after the first Costas array carry 27 of those bits, tone 0 in the first
//! eight and tone 1 in the ninth, in every `CQ` that is not `CQ DX`, `CQ 123` and the like.
//! JTDX takes them as known. For each carrier and lag it scores the Costas arrays alone and the
//! Costas arrays with those nine symbols, over the three arrays and over the last two, and keeps
//! the best of the four (`syncf`, `syncs`): a `CQ` scores higher, anything else as before, or a
//! little higher where noise happens to sit on those tones.
//!
//! JTDX measures a symbol's noise over the 17 bins from the carrier up less the bin past the
//! tone. Here each of the four figures is WSJT-X's (`sync8.f90`): the tones against the other
//! six of the seven Costas tones, `t / ((t0 - t) / 6)`, with the nine symbols' tones and their
//! seven bins added to `t` and `t0`. With JTDX's noise, as with JTDX's noise alone, the search
//! found fewer messages on off-air recordings (`FORK.md`).

use alloc::vec;
use alloc::vec::Vec;

#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use num_traits::Float;

use super::super::super::params::{COSTAS, COSTAS_POS};
use super::super::spectrogram::Spectrogram;
use super::super::types::{NSSY, ratio_eps};
use super::{CarrierPeaks, SyncGrid, outer_peak, select_candidates, sync_grid, sync_grid_wider};
use crate::engine::sync::SyncCandidate;

/// `score_carriers`' `MLAG`: the half-window of the primary channel, in rows.
const MLAG: i32 = 13;

/// The data symbols a plain `CQ` fixes, and their tones (`sync8.f90:135-142`): the nine after
/// the first Costas array, tone 0 in the first eight and tone 1 in the ninth.
const CQ_TONES: [(i32, usize); 9] = [
    (7, 0),
    (8, 0),
    (9, 0),
    (10, 0),
    (11, 0),
    (12, 0),
    (13, 0),
    (14, 0),
    (15, 1),
];

/// [`coarse_sync_lag_dt`](super::coarse_sync_lag_dt) with the symbols of a `CQ` counted beside
/// the Costas arrays: the same grid, channels, threshold and candidates, each lag scored by the
/// best of the four figures of this module's doc. `sync_lag_s` is the window of lag, as
/// [`coarse_sync_lag_dt_within`](super::coarse_sync_lag_dt_within)'s.
pub(crate) fn coarse_sync_cq_lag_dt(
    spec: &Spectrogram,
    freq_min: f32,
    freq_max: f32,
    sync_min: f32,
    max_cand: usize,
    sync_lag_s: Option<f32>,
) -> Vec<SyncCandidate> {
    let _stage = crate::ft8::stage_timing::scope(crate::ft8::stage_timing::Stage::CoarseSync);
    let g = match sync_lag_s {
        Some(wider_s) => sync_grid_wider(spec.n_time, spec.n_freq, freq_min, freq_max, wider_s),
        None => sync_grid(spec.n_time, spec.n_freq, freq_min, freq_max, None),
    };
    let Some(g) = g else {
        return Vec::new();
    };
    select_candidates(&score_carriers_cq(spec, &g), &g, sync_min, max_cand, true)
}

/// `score_carriers` with the four figures: each carrier's best lag in the `±MLAG` window
/// (primary) and in the whole window (secondary), its score there and the parabola's offset,
/// picked as `score_carriers` picks them.
fn score_carriers_cq(spec: &Spectrogram, g: &SyncGrid) -> CarrierPeaks {
    let (jstrt, jz) = (g.jstrt, g.jz);
    let n_time = spec.n_time as i32;
    let n_lag = (2 * jz + 1) as usize;
    let cell = |bin: usize, m: i32| -> f32 { spec.data[m as usize * spec.n_freq + bin] };
    // the bin of each tone above the carrier: 2 at NFFT 3840, as `score_carriers`' `tone_bin_lo`
    let off: [usize; 8] = core::array::from_fn(|k| (k as f32 * g.tone_step_bins).floor() as usize);
    let eps = ratio_eps();
    let primary_half = MLAG.min(jz);
    let ratio = |t: f32, t0: f32| t / ((t0 - t) / 6.0 + eps);

    let mut peaks = CarrierPeaks::default();
    let mut sync_row = vec![0.0f32; n_lag];
    let mut tones7 = vec![0.0f32; spec.n_time];
    for i in g.ia..=g.ib {
        // `sum(s(i:i+nfos*6:nfos,m))`: the seven Costas tones of the carrier, in every row
        for (m, v) in tones7.iter_mut().enumerate() {
            *v = (0..7).map(|k| cell(i + off[k], m as i32)).sum();
        }
        for lag in -jz..=jz {
            let (mut t, mut t0) = ([0.0f32; 3], [0.0f32; 3]);
            for (bk, &start) in COSTAS_POS.iter().enumerate() {
                for (n, &tone) in COSTAS.iter().enumerate() {
                    let m = lag + jstrt + NSSY * (start as i32 + n as i32);
                    // block a: `k > 0`; c: `k72 <= NHSYM` (b is always inside)
                    if m < 0 || m >= n_time {
                        continue;
                    }
                    t[bk] += cell(i + off[tone], m);
                    t0[bk] += tones7[m as usize];
                }
            }
            let (mut tcq, mut t0cq) = (0.0f32, 0.0f32);
            for &(n, tone) in &CQ_TONES {
                let m = lag + jstrt + NSSY * n;
                if m < 0 {
                    continue;
                }
                tcq += cell(i + off[tone], m);
                t0cq += tones7[m as usize];
            }
            let (ta, t0a) = (t[0] + t[1] + t[2], t0[0] + t0[1] + t0[2]);
            let (tb, t0b) = (t[1] + t[2], t0[1] + t0[2]);
            sync_row[(lag + jz) as usize] = ratio(ta, t0a)
                .max(ratio(tb, t0b))
                .max(ratio(ta + tcq, t0a + t0cq))
                .max(ratio(tb + tcq, t0b + t0cq));
        }
        // the channels as `score_carriers` takes them, first maximum wins
        let jz_in = g.jz_in;
        let (mut best_p, mut lag_p, mut best_s, mut lag_s) =
            (f32::NEG_INFINITY, -primary_half, f32::NEG_INFINITY, -jz_in);
        for lag in -jz..=jz {
            let v = sync_row[(lag + jz) as usize];
            if lag.abs() <= jz_in && v > best_s {
                best_s = v;
                lag_s = lag;
            }
            if (-primary_half..=primary_half).contains(&lag) && v > best_p {
                best_p = v;
                lag_p = lag;
            }
        }
        // within the window the peak was searched in, as `score_carriers`
        let quanta_at = |lag: i32, bound: i32| -> f32 {
            if lag > -bound && lag < bound {
                let y_lo = sync_row[(lag - 1 + jz) as usize];
                let y_mi = sync_row[(lag + jz) as usize];
                let y_hi = sync_row[(lag + 1 + jz) as usize];
                let denom = y_lo - 2.0 * y_mi + y_hi;
                if denom.abs() > f32::EPSILON {
                    (0.5 * (y_lo - y_hi) / denom).clamp(-1.0, 1.0)
                } else {
                    0.0
                }
            } else {
                0.0
            }
        };
        peaks.red_primary.push(best_p);
        peaks.jpeak_primary.push(lag_p);
        peaks.quanta_primary.push(quanta_at(lag_p, jz));
        peaks.red_secondary.push(best_s);
        peaks.jpeak_secondary.push(lag_s);
        peaks.quanta_secondary.push(quanta_at(lag_s, jz_in));
        if jz > jz_in {
            let (best_o, lag_o) = outer_peak(&sync_row, jz, jz_in);
            peaks.red_outer.push(best_o);
            peaks.jpeak_outer.push(lag_o);
            peaks.quanta_outer.push(quanta_at(lag_o, jz));
        }
    }
    peaks
}

#[cfg(test)]
mod tests {
    use super::super::super::spectrogram::compute_spectrogram;
    use super::super::super::synth_period::{SIGS, Sig, period, period_of_symbols};
    use super::super::{coarse_sync_lag_dt, coarse_sync_lag_dt_within};
    use super::*;

    #[test]
    fn the_symbols_are_those_every_plain_cq_sends() {
        for (call, grid) in [("K1ABC", "FN42"), ("JA1ZZZ", "PM95"), ("G4ABC", "IO91")] {
            let m = crate::msg::wsjt77::pack77("CQ", call, grid).expect("a message");
            let tones = crate::engine::tx::message_to_tones::<crate::ft8::Ft8>(&m);
            for &(n, tone) in &CQ_TONES {
                assert_eq!(
                    tones[n as usize] as usize, tone,
                    "CQ {call} {grid}, symbol {n}"
                );
            }
        }
    }

    #[test]
    fn every_signal_is_found_where_it_is() {
        let spec = compute_spectrogram(&period(&SIGS, 2500.0, 3), 3000.0);
        let cands = coarse_sync_cq_lag_dt(&spec, 200.0, 3000.0, 1.3, 1000, None);
        for &(_, _, _, f0, dt, _) in &SIGS {
            // a bin (3.125 Hz) and a lag (40 ms), and the 20 ms of `(jpeak-0.5)*tstep`
            let near = cands
                .iter()
                .take(20)
                .any(|c| (c.freq_hz - f0).abs() <= 3.2 && (c.dt_sec - dt).abs() <= 0.065);
            assert!(near, "nothing at {f0} Hz, {dt} s");
        }
    }

    #[test]
    fn a_wider_window_adds_the_late_signal_and_changes_nothing_inside_the_crates() {
        // the four signals of `SIGS` and a fifth from a station whose clock is late by 2.75 s
        let mut sigs = SIGS.to_vec();
        sigs.push(("CQ", "G4ABC", "IO91", 1800.0, 2.75, 900));
        let spec = compute_spectrogram(&period(&sigs, 2500.0, 5), 3000.0);
        // the crate's window, in lags
        let edge = sync_grid(spec.n_time, spec.n_freq, 200.0, 3000.0, None)
            .expect("a grid")
            .jz;
        let late = |c: &&SyncCandidate| {
            (c.freq_hz - 1800.0).abs() <= 3.2 && (c.dt_sec - 2.75).abs() <= 0.065
        };
        for cq in [false, true] {
            let what = if cq {
                "with a CQ's symbols"
            } else {
                "Costas arrays"
            };
            let search = |lag: Option<f32>| {
                if cq {
                    coarse_sync_cq_lag_dt(&spec, 200.0, 3000.0, 1.3, 1000, lag)
                } else {
                    coarse_sync_lag_dt_within(&spec, 200.0, 3000.0, 1.3, 1000, lag)
                }
            };
            let (inside, wider) = (search(None), search(Some(3.0)));
            assert!(
                !inside.iter().any(|c| late(&c)),
                "{what}: found past the crate's window"
            );
            assert!(
                wider.iter().any(|c| late(&c)),
                "{what}: not found in a wider window"
            );
            // the candidate type has no equality: its fields, bit for bit; and the lag of its DT, `(lag - 0.5) * tstep`
            let key =
                |c: &SyncCandidate| (c.freq_hz.to_bits(), c.dt_sec.to_bits(), c.score.to_bits());
            let lag = |c: &SyncCandidate| (c.dt_sec / 0.04 + 0.5).round() as i32;
            let (keys_in, keys_wide): (Vec<_>, Vec<_>) = (
                inside.iter().map(key).collect(),
                wider.iter().map(key).collect(),
            );
            for c in &inside {
                // the one that may go: a candidate on the edge of the crate's window whose carrier peaks past it,
                // where the dedupe's 40 ms keeps the peak, which scores no lower
                let gave_way = || {
                    lag(c).abs() == edge
                        && wider.iter().any(|w| {
                            (w.freq_hz - c.freq_hz).abs() < 4.0
                                && lag(w) == lag(c) + lag(c).signum()
                                && w.score >= c.score
                        })
                };
                assert!(
                    keys_wide.contains(&key(c)) || gave_way(),
                    "{what}: {c:?} is no longer as it was"
                );
            }
            for w in wider.iter().filter(|w| !keys_in.contains(&key(w))) {
                assert!(
                    lag(w).abs() > edge,
                    "{what}: {w:?} added inside the crate's window"
                );
            }
        }
    }

    #[test]
    fn the_symbols_of_a_cq_find_it_where_its_costas_arrays_are_gone() {
        // a CQ and a reply with nothing of their three Costas arrays in the audio: the nine
        // symbols the CQ fixes are all that is left to find it by, and the reply has none
        let sigs = [SIGS[0], SIGS[1]];
        let costas = |k: usize| COSTAS_POS.iter().any(|&p| (p..p + 7).contains(&k));
        let audio = period_of_symbols(&sigs, 1500.0, 4, |k| !costas(k));
        let spec = compute_spectrogram(&audio, 3000.0);
        let alone = coarse_sync_lag_dt(&spec, 200.0, 3000.0, 1.3, 1000);
        let with_cq = coarse_sync_cq_lag_dt(&spec, 200.0, 3000.0, 1.3, 1000, None);
        // within a bin, and within a symbol: eight of the nine symbols hold tone 0, so a lag a
        // little off still reads most of them
        let found = |cands: &[SyncCandidate], (_, _, _, f0, dt, _): Sig| {
            cands
                .iter()
                .take(10)
                .any(|c| (c.freq_hz - f0).abs() <= 3.2 && (c.dt_sec - dt).abs() <= 0.18)
        };
        assert!(
            found(&with_cq, sigs[0]),
            "the CQ is not found by its symbols"
        );
        assert!(
            !found(&alone, sigs[0]),
            "the CQ is found without its Costas arrays"
        );
        assert!(
            !found(&with_cq, sigs[1]),
            "the reply is found without its Costas arrays"
        );
    }
}

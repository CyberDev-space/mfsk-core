//! The coarse search's spectrogram with the cell a pass asks for ([`SearchCells`]): WSJT-X's power,
//! or JTDX's magnitude and `|re| + |im|` (`lib/sync8.f90:20-63` of JTDX 2.2.159).

use alloc::vec;

#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use num_traits::Float;

use num_complex::Complex;

use super::spectrogram::{Spectrogram, compute_spectrogram, spectrogram_n_freq};
use super::types::{AudioSample, Ft8Rate};
use crate::engine::fft::default_planner;
use crate::engine::search_cells::{Cell, SearchCells};

/// The spectrogram the coarse search of pass `pass` (from 0) reads under `cells`. The power is
/// [`compute_spectrogram`]'s, bit for bit. The other cells are those of the same frames (a
/// symbol of samples every quarter symbol, times `1/300`, in an FFT of two symbols), the samples
/// read as they are where `compute_spectrogram` rounds them, as JTDX reads its `dd8`.
pub(crate) fn search_spectrogram<S: AudioSample>(
    audio: &[S],
    max_freq_hz: f32,
    cells: SearchCells,
    pass: usize,
) -> Spectrogram {
    let cell = cells.cell(pass);
    if cell == Cell::Power {
        return compute_spectrogram(audio, max_freq_hz);
    }
    let _stage = crate::ft8::stage_timing::scope(crate::ft8::stage_timing::Stage::Spectrogram);
    let rate = Ft8Rate::Hz12000;
    let (nsps, nfft, nstep, nmax) = (rate.nsps(), rate.nfft(), rate.nstep(), rate.nmax());
    let n_freq = spectrogram_n_freq(max_freq_hz, rate);
    let n_time = nmax / nstep - 3;
    let fac = 1.0f32 / 300.0;
    let mut planner = default_planner();
    let fft = planner.plan_real_forward(nfft);
    let mut data = vec![0.0f32; n_freq * n_time];
    let mut input = vec![0.0f32; nfft];
    let mut buf = vec![Complex::new(0.0f32, 0.0); nfft / 2 + 1];
    for j in 0..n_time {
        let ia = j * nstep;
        // `process` may use `input` as scratch, so it is rewritten whole for every row.
        input.fill(0.0);
        for (x, s) in input[..nsps].iter_mut().zip(audio.iter().skip(ia)) {
            *x = s.to_f32() * fac;
        }
        fft.process(&mut input, &mut buf);
        let row = &mut data[j * n_freq..(j + 1) * n_freq];
        for (v, c) in row.iter_mut().zip(&buf) {
            *v = match cell {
                Cell::Magnitude => c.norm(),
                Cell::AbsSum => c.re.abs() + c.im.abs(),
                Cell::Power => c.norm_sqr(),
            };
        }
    }
    Spectrogram::from_parts(n_freq, n_time, data)
}

#[cfg(test)]
mod tests {
    use super::super::synth_period::{SIGS, period};
    use super::*;
    use crate::ft8::decode_block::coarse_sync_lag_dt;

    #[test]
    fn the_power_is_wsjtx_spectrogram() {
        let audio = period(&SIGS, 2500.0, 1);
        let want = compute_spectrogram(&audio, 3000.0);
        for (cells, pass) in [
            (SearchCells::Power, 0),
            (SearchCells::Power, 2),
            (SearchCells::ByPass, 1),
        ] {
            let got = search_spectrogram(&audio, 3000.0, cells, pass);
            assert_eq!((got.n_freq, got.n_time), (want.n_freq, want.n_time));
            assert!(
                got.data
                    .iter()
                    .zip(&want.data)
                    .all(|(a, b)| a.to_bits() == b.to_bits())
            );
        }
    }

    #[test]
    fn the_other_cells_are_the_same_frames() {
        // the same FFT bins: the magnitude squared is the power, `|re| + |im|` lies between the
        // magnitude and its root two (up to the rounding of the samples the power reads)
        let audio = period(&SIGS, 2500.0, 2);
        let power = compute_spectrogram(&audio, 3000.0);
        let mag = search_spectrogram(&audio, 3000.0, SearchCells::ByPass, 0);
        let abs = search_spectrogram(&audio, 3000.0, SearchCells::ByPass, 2);
        for ((&p, &m), &a) in power.data.iter().zip(&mag.data).zip(&abs.data) {
            assert!((m * m - p).abs() <= 1e-3 * p.max(1.0), "{m}^2 against {p}");
            assert!(a >= m * (1.0 - 1e-5) && a <= m * 1.415, "{a} against {m}");
        }
    }

    #[test]
    fn every_pass_finds_every_signal_where_it_is() {
        let audio = period(&SIGS, 2500.0, 3);
        for pass in 0..3 {
            let spec = search_spectrogram(&audio, 3000.0, SearchCells::ByPass, pass);
            let cands = coarse_sync_lag_dt(&spec, 200.0, 3000.0, 1.3, 1000);
            for &(_, _, _, f0, dt, _) in &SIGS {
                // a bin (3.125 Hz) and a lag (40 ms), and the 20 ms of `(jpeak-0.5)*tstep`
                let near = cands
                    .iter()
                    .take(20)
                    .any(|c| (c.freq_hz - f0).abs() <= 3.2 && (c.dt_sec - dt).abs() <= 0.065);
                assert!(near, "pass {pass}: nothing at {f0} Hz, {dt} s");
            }
        }
    }
}

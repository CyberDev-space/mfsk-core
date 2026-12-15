//! The receiver's gain at the start of a period, measured and evened out.
//!
//! A receiver whose AGC follows the band raises its gain when the stations of a
//! period stop, and holds it raised until those of the next one start. The first
//! half second and more of a period's audio is then noise well over the noise of
//! the rest, and the first symbol of every signal that starts on time lies across
//! the fall. Everything that sums over the period weighs that stretch by its
//! level: the search for candidates, the fine sync over the three Costas arrays,
//! the noise the SNR is measured against.
//!
//! JTDX meets this with its "AGCc" switch (`lib/agccft8.f90`): the median over
//! the passband of the root of the spectrum, in each of the first ten and the
//! last ten 80 ms steps of the period, and each of those steps divided by its
//! own; for FT4 (`lib/ft4/agccft4.f90`) the same of the first and the last 8192
//! samples. That is a level on an absolute scale (its `fac1`), right for one
//! audio level, and on a busy band the median of the passband is its signals as
//! much as its noise.
//!
//! This is that idea with the two changed. The gain of a step is measured against
//! the middle of the same period, and only where the period has no signal: in
//! the fifth of the passband's bins that are the quietest over the middle. What
//! is left there is the receiver's noise times its gain. Only the start is
//! evened out. After the last signal ends the gain holds for a while before it
//! rises, a period is decoded before it has risen far, and measured the same way
//! the end did no better than leaving it alone.
//!
//! Nothing here is called by the decoders. A caller that wants the start evened
//! out calls [`level_start`] on a period's audio before it decodes it.

#![cfg(feature = "std")]

use crate::engine::fft::default_planner;
use crate::engine::source::AudioSample;
use num_complex::Complex32;

/// One step: 80 ms at 12 kHz, the step of `agccft8.f90`.
pub const STEP: usize = 960;
/// The steps of the start the gain is fitted over, 1.2 s of audio.
pub const HEAD_STEPS: usize = 15;
/// Where the stations of an FT8 period are all on the air, seconds from its start:
/// the stretch the start is measured against.
pub const MIDDLE_FT8: (f32, f32) = (2.0, 12.0);
/// The same for FT4, whose signal lasts 4.94 s of a 7.5 s period.
pub const MIDDLE_FT4: (f32, f32) = (2.0, 4.9);

const NFFT: usize = 1024;
/// 200 to 3000 Hz in bins of 12000 / 1024 Hz.
const BINS: core::ops::RangeInclusive<usize> = 18..=256;
/// A run of zeros this long is samples the sound card dropped, not audio.
const DROPPED: usize = 48;
/// No step is moved by more than this, dB.
const MOST_DB: f32 = 20.0;

/// The gain of the first [`HEAD_STEPS`] steps of a period against its middle, dB:
/// what [`level_start`] divides the audio by, a value for the centre of each
/// step. `middle_s` is where the period's stations are all on the air
/// ([`MIDDLE_FT8`], [`MIDDLE_FT4`]).
///
/// The measured gains are fitted with the monotone sequence nearest to them, one
/// that falls towards the middle when the start stands over it and one that
/// rises when it stands under: a receiver's gain moves one way as a period
/// starts, and the fit takes the scatter of a measurement made in 80 ms out of
/// it. The last step is 0 dB, where the curve meets the rest of the period.
///
/// `None` when the audio, taken to end at its last sample that is not zero, does
/// not reach the end of the middle: there is nothing to measure against.
pub fn start_gain_db<S: AudioSample>(
    audio: &[S],
    middle_s: (f32, f32),
) -> Option<[f32; HEAD_STEPS]> {
    let end = audio
        .iter()
        .rposition(|s| s.to_f32() != 0.0)
        .map_or(0, |i| i + 1);
    let steps = end.checked_sub(NFFT)? / STEP + 1;
    let step_of = |s: f32| (s * 12_000.0 / STEP as f32).round() as usize;
    let (from, to) = (step_of(middle_s.0), step_of(middle_s.1));
    if from < HEAD_STEPS || to <= from || steps <= to {
        return None;
    }

    // A Blackman window: its far sidelobes, 58 dB down, keep a strong station out of
    // the bins between the stations.
    let window: Vec<f32> = (0..NFFT)
        .map(|k| {
            let x = core::f32::consts::TAU * k as f32 / (NFFT - 1) as f32;
            0.42 - 0.5 * x.cos() + 0.08 * (2.0 * x).cos()
        })
        .collect();
    let fft = default_planner().plan_real_forward(NFFT);
    let width = BINS.end() - BINS.start() + 1;
    let mut input = vec![0.0f32; NFFT];
    let mut output = vec![Complex32::new(0.0, 0.0); NFFT / 2 + 1];
    let mut power = |step: usize, out: &mut [f32]| {
        let at = step * STEP;
        for ((x, s), w) in input.iter_mut().zip(&audio[at..at + NFFT]).zip(&window) {
            *x = s.to_f32() * w;
        }
        fft.process(&mut input, &mut output);
        for (p, c) in out.iter_mut().zip(&output[BINS]) {
            *p = c.norm_sqr();
        }
    };

    // The middle: the mean power of every bin, and the fifth of the bins where it is
    // lowest.
    let mut middle = vec![0.0f32; (to - from) * width];
    for (row, step) in middle.chunks_exact_mut(width).zip(from..to) {
        power(step, row);
    }
    let mut mean = vec![0.0f32; width];
    for row in middle.chunks_exact(width) {
        for (m, p) in mean.iter_mut().zip(row) {
            *m += p;
        }
    }
    for m in &mut mean {
        *m /= (to - from) as f32;
    }
    let mut quiet: Vec<usize> = (0..width).collect();
    quiet.sort_by(|&a, &b| mean[a].total_cmp(&mean[b]));
    quiet.truncate(width / 5);
    if quiet.iter().any(|&k| mean[k] <= 0.0) {
        return None;
    }

    // A step against the middle: the median over the quiet bins of its power over
    // the bin's own mean. The same median over the steps of the middle is what a
    // gain of one reads as.
    let mut ratios = vec![0.0f32; quiet.len()];
    let mut level = |row: &[f32]| {
        for (r, &k) in ratios.iter_mut().zip(&quiet) {
            *r = row[k] / mean[k];
        }
        median(&mut ratios)
    };
    let mut of_middle: Vec<f32> = middle.chunks_exact(width).map(&mut level).collect();
    let unity = median(&mut of_middle);
    if unity <= 0.0 {
        return None;
    }

    let mut row = vec![0.0f32; width];
    let mut gain = [None; HEAD_STEPS];
    for (step, g) in gain.iter_mut().enumerate() {
        // A step with dropped samples in it says nothing of the gain: its neighbours do.
        let at = step * STEP;
        if has_dropped(&audio[at..at + NFFT]) {
            continue;
        }
        power(step, &mut row);
        *g = Some(10.0 * (level(&row) / unity).max(1e-6).log10());
    }
    let mut db = bridged(&gain)?;

    let falls = db[..6].iter().sum::<f32>() >= 0.0;
    monotone(&mut db, falls);
    db[HEAD_STEPS - 1] = 0.0;
    for g in &mut db {
        *g = g.clamp(-MOST_DB, MOST_DB);
    }
    Some(db)
}

/// Evens out the start of a period's audio: measures the gain of its first steps
/// ([`start_gain_db`]) and divides the audio by it, the gain between the centres
/// of two steps read off the line through them. Returns the gains it used, `None`
/// when there was nothing to measure against and the audio is as it was.
///
/// Only what precedes the centre of the last step of the start, 1.16 s, is
/// touched.
pub fn level_start(audio: &mut [i16], middle_s: (f32, f32)) -> Option<[f32; HEAD_STEPS]> {
    let db = start_gain_db(audio, middle_s)?;
    let centre = |step: usize| (step * STEP + NFFT / 2) as f32;
    for (i, s) in audio
        .iter_mut()
        .enumerate()
        .take((HEAD_STEPS - 1) * STEP + NFFT / 2)
    {
        let t = i as f32;
        let g = if t <= centre(0) {
            db[0]
        } else {
            let step = ((t - centre(0)) / STEP as f32) as usize;
            let x = (t - centre(step)) / STEP as f32;
            db[step] + (db[step + 1] - db[step]) * x
        };
        if g != 0.0 {
            let v = f32::from(*s) / 10f32.powf(g / 20.0);
            *s = v.round().clamp(f32::from(i16::MIN), f32::from(i16::MAX)) as i16;
        }
    }
    Some(db)
}

fn median(v: &mut [f32]) -> f32 {
    v.sort_by(f32::total_cmp);
    let n = v.len();
    if n % 2 == 1 {
        v[n / 2]
    } else {
        0.5 * (v[n / 2 - 1] + v[n / 2])
    }
}

fn has_dropped<S: AudioSample>(audio: &[S]) -> bool {
    let mut run = 0;
    audio.iter().any(|s| {
        run = if s.to_f32() == 0.0 { run + 1 } else { 0 };
        run >= DROPPED
    })
}

/// The steps that have no measurement take the line between the nearest that have
/// one, and the nearest one's value past the last of them. `None` when no step has
/// one.
fn bridged(gain: &[Option<f32>; HEAD_STEPS]) -> Option<[f32; HEAD_STEPS]> {
    let known: Vec<(usize, f32)> = gain
        .iter()
        .enumerate()
        .filter_map(|(i, g)| g.map(|g| (i, g)))
        .collect();
    let (&first, &last) = (known.first()?, known.last()?);
    let mut out = [0.0; HEAD_STEPS];
    for (i, o) in out.iter_mut().enumerate() {
        *o = if i <= first.0 {
            first.1
        } else if i >= last.0 {
            last.1
        } else {
            let k = known.partition_point(|&(j, _)| j <= i);
            let ((a, ga), (b, gb)) = (known[k - 1], known[k]);
            ga + (gb - ga) * (i - a) as f32 / (b - a) as f32
        };
    }
    Some(out)
}

/// The monotone sequence nearest to `v` in the least squares, falling or rising
/// (pool adjacent violators).
fn monotone(v: &mut [f32], falling: bool) {
    if falling {
        v.reverse();
    }
    // Blocks of equal value: their sum and their length.
    let mut blocks: Vec<(f32, usize)> = Vec::with_capacity(v.len());
    for &x in v.iter() {
        blocks.push((x, 1));
        while blocks.len() > 1 {
            let (b, a) = (blocks[blocks.len() - 1], blocks[blocks.len() - 2]);
            if a.0 / a.1 as f32 <= b.0 / b.1 as f32 {
                break;
            }
            blocks.pop();
            *blocks.last_mut().expect("two blocks") = (a.0 + b.0, a.1 + b.1);
        }
    }
    let mut i = 0;
    for (sum, n) in blocks {
        v[i..i + n].fill(sum / n as f32);
        i += n;
    }
    if falling {
        v.reverse();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A period as a receiver hands it over: noise, and twenty carriers that come up
    /// between 0.64 s and 0.88 s and go down between 13.1 s and 13.34 s, as a busy
    /// band's stations do. 14.06 s of audio, the rest zeros.
    fn period(seed: u64) -> Vec<f32> {
        let mut state = seed;
        let mut uniform = move || {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((state >> 40) as f32 + 0.5) / (1u64 << 24) as f32
        };
        let mut audio = vec![0.0f32; 180_000];
        let len = 168_720;
        for s in &mut audio[..len] {
            let (a, b) = (uniform(), uniform());
            *s = 300.0 * (-2.0 * a.ln()).sqrt() * (core::f32::consts::TAU * b).cos();
        }
        // A carrier that is switched on at once splatters over the whole passband in
        // the step it starts in; a transmitter shapes its start, and so do these.
        let (up, down, ramp) = (7_680, 157_200, 2_880);
        let shape = |i: usize| {
            let x = if i < up + ramp {
                (i - up) as f32 / ramp as f32
            } else if i >= down {
                1.0 - (i - down) as f32 / ramp as f32
            } else {
                1.0
            };
            0.5 - 0.5 * (core::f32::consts::PI * x).cos()
        };
        for n in 0..20 {
            let hz = 250.0 + 2700.0 * uniform();
            let amplitude = 600.0 * (1.0 + n as f32 % 5.0);
            for (i, s) in audio.iter_mut().enumerate().take(down + ramp).skip(up) {
                *s += amplitude
                    * shape(i)
                    * (core::f32::consts::TAU * hz * i as f32 / 12_000.0).sin();
            }
        }
        audio
    }

    /// The gain of a receiver that held `db` over the pause and lets it go between
    /// 0.64 s and 0.88 s.
    fn raised(audio: &mut [f32], db: f32) {
        for (i, s) in audio.iter_mut().enumerate().take(10_560) {
            let left = ((10_560 - i) as f32 / 2_880.0).min(1.0);
            *s *= 10f32.powf(db * left / 20.0);
        }
    }

    fn pcm(audio: &[f32]) -> Vec<i16> {
        audio.iter().map(|s| s.round() as i16).collect()
    }

    /// The mean of the steps that lie wholly before the receiver lets its gain go.
    fn held(db: &[f32; HEAD_STEPS]) -> f32 {
        db[..7].iter().sum::<f32>() / 7.0
    }

    #[test]
    fn a_raised_start_is_measured_and_evened_out() {
        for seed in 1..=4 {
            let mut audio = period(seed);
            raised(&mut audio, 10.0);
            let mut audio = pcm(&audio);
            let db = level_start(&mut audio, MIDDLE_FT8).expect("a whole period");
            // One step's measurement, made in 80 ms, scatters by a dB and more; the steps
            // together say what the gain was.
            assert!((held(&db) - 10.0).abs() < 1.5, "seed {seed}: {db:?}");
            assert!(
                db[..7].iter().all(|g| (g - 10.0).abs() < 3.5),
                "seed {seed}: {db:?}"
            );
            let fitted = &db[..HEAD_STEPS - 1];
            assert!(
                fitted.windows(2).all(|w| w[0] >= w[1]),
                "seed {seed}: {db:?}"
            );
            assert_eq!(db[HEAD_STEPS - 1], 0.0);
            // Measured again, the start stands where the middle does.
            let after = start_gain_db(&audio, MIDDLE_FT8).expect("a whole period");
            assert!(held(&after).abs() < 1.5, "seed {seed}: {after:?}");
            assert!(
                after.iter().all(|g| g.abs() < 3.5),
                "seed {seed}: {after:?}"
            );
        }
    }

    #[test]
    fn a_start_under_the_middle_is_raised() {
        let mut audio = period(5);
        raised(&mut audio, -6.0);
        let mut audio = pcm(&audio);
        let db = level_start(&mut audio, MIDDLE_FT8).expect("a whole period");
        assert!((held(&db) + 6.0).abs() < 1.5, "{db:?}");
        let fitted = &db[..HEAD_STEPS - 1];
        assert!(fitted.windows(2).all(|w| w[0] <= w[1]), "{db:?}");
        let after = start_gain_db(&audio, MIDDLE_FT8).expect("a whole period");
        assert!(held(&after).abs() < 1.5, "{after:?}");
    }

    #[test]
    fn a_level_start_is_left_within_the_scatter_of_the_measurement() {
        for seed in 6..=9 {
            let plain = pcm(&period(seed));
            let mut audio = plain.clone();
            let db = level_start(&mut audio, MIDDLE_FT8).expect("a whole period");
            assert!(held(&db).abs() < 1.5, "seed {seed}: {db:?}");
            assert!(db.iter().all(|g| g.abs() < 3.5), "seed {seed}: {db:?}");
            // And nothing past the start is touched at all.
            assert_eq!(audio[13_952..], plain[13_952..]);
        }
    }

    #[test]
    fn samples_the_sound_card_dropped_do_not_move_the_fit() {
        let mut audio = period(10);
        raised(&mut audio, 10.0);
        audio[3_600..6_600].fill(0.0);
        let db = start_gain_db(&pcm(&audio), MIDDLE_FT8).expect("a whole period");
        assert!((held(&db) - 10.0).abs() < 1.5, "{db:?}");
    }

    #[test]
    fn audio_that_ends_before_the_middle_does_is_not_touched() {
        let mut audio = period(11);
        raised(&mut audio, 10.0);
        audio[120_000..].fill(0.0);
        let plain = pcm(&audio);
        let mut audio = plain.clone();
        assert!(level_start(&mut audio, MIDDLE_FT8).is_none());
        assert_eq!(audio, plain);
        assert!(level_start(&mut [0i16; 180_000], MIDDLE_FT8).is_none());
        assert!(level_start(&mut [], MIDDLE_FT8).is_none());
    }

    #[test]
    fn ft4s_shorter_period_has_a_middle_of_its_own() {
        // An FT4 period as WSJT-X saves it, 6.048 s: too short for FT8's middle.
        let mut audio = period(12);
        raised(&mut audio, 10.0);
        audio[72_576..].fill(0.0);
        let mut audio = pcm(&audio);
        assert!(start_gain_db(&audio, MIDDLE_FT8).is_none());
        let db = level_start(&mut audio, MIDDLE_FT4).expect("FT4's period");
        assert!((held(&db) - 10.0).abs() < 1.5, "{db:?}");
    }

    #[test]
    fn the_nearest_monotone_sequence() {
        let mut v = [3.0, 1.0, 2.0, 5.0, 4.0];
        monotone(&mut v, false);
        assert_eq!(v, [2.0, 2.0, 2.0, 4.5, 4.5]);
        let mut v = [1.0, 3.0, 2.0, 0.0];
        monotone(&mut v, true);
        assert_eq!(v, [2.0, 2.0, 2.0, 0.0]);
    }
}

// SPDX-License-Identifier: GPL-3.0-only
//! FT8 signal subtraction (successive interference cancellation).
//!
//! Thin FT8-tuned wrapper around the protocol-agnostic
//! [`crate::engine::dsp::subtract`] implementation. Given a decoded message and
//! its time/frequency coordinates, reconstructs the ideal 8-GFSK waveform and
//! subtracts it in place so weaker signals become decodable.

use super::decode::DecodeResult;
use crate::engine::dsp::subtract::{
    GfskParams, StartSearch, SubtractCfg, subtract_tones_lpf, subtract_tones_lpf_matched,
    subtract_tones_lpf_refine_dt,
};

/// FT8 subtract configuration: 12 kHz sample rate, 6.25 Hz tone spacing,
/// 1920 samples/symbol, frame origin at 0.5 s, GFSK pulse shaping
/// matching `wave_gen::tones_to_*` (BT=2.0, hmod=1.0, ramp=nsps/8).
///
/// The GFSK shaping is required for correct subtract: without it, the
/// reference reverts to abrupt phase transitions and only achieves
/// ~-19 dB drop on a perfectly clean self-synthesised signal vs > -100 dB
/// with GFSK. See test `tests/ft8_subtract_self_test.rs`.
const FT8_CFG: SubtractCfg = SubtractCfg {
    sample_rate: 12_000.0,
    tone_spacing_hz: <super::Ft8 as crate::engine::ModulationParams>::TONE_SPACING_HZ,
    samples_per_symbol: 1920,
    base_offset_s: 0.5,
    gfsk: Some(GfskParams {
        bt: 2.0,
        hmod: 1.0,
        ramp_samples: 1920 / 8,
        frame_ramp: false,
    }),
};

/// WSJT-X-style channel-aware subtract for FT8. Wraps
/// [`crate::engine::dsp::subtract::subtract_tones_lpf`] with the FT8 cfg
/// and `lpf_half = 2000` matching WSJT-X NFILT=4000. The canonical
/// FT8 subtract entry point as of v0.6.2 — both the host
/// `decode_frame_subtract*` driver and the embedded
/// `decode_block_multipass` driver call this for every accepted
/// decode in their sequential-subtract loop.
///
/// Pre-v0.6.2 the host path used a constant-amplitude
/// `subtract_signal_weighted` (with QSB-aware partial gain) which
/// underused the residual on busy bands; see the v0.6.2 CHANGELOG
/// for the recall delta this rewire produced on `qso3_busy.wav`.
pub fn subtract_signal_lpf<S: crate::engine::dsp::subtract::Pcm>(
    audio: &mut [S],
    result: &DecodeResult,
) {
    let _stage = crate::ft8::stage_timing::scope(crate::ft8::stage_timing::Stage::Subtract);
    let tones = crate::engine::tx::message_to_tones::<crate::ft8::Ft8>(result.message77());
    subtract_tones_lpf(
        audio,
        &tones,
        result.freq_hz,
        result.dt_sec,
        &FT8_CFG,
        2000,
        true, // endcorrection: matches subtractft8.f90
    );
}

/// `subtractft8.f90`'s `lrefinedt=.true.` variant of
/// [`subtract_signal_lpf`]: probes `dt` around `result.dt_sec` for the
/// offset that leaves the least residual energy in the signal's own
/// tone band, then subtracts there. Matches `ft8_decode.f90`'s two
/// early-decode-and-subtract checkpoints (issue #180) — candidates
/// found early in a staged/checkpointed SIC pass, whose `dt` hasn't had
/// a final decode pass to lock it down. Use plain [`subtract_signal_lpf`]
/// once a candidate's `dt` is already final.
pub fn subtract_signal_lpf_refine_dt<S: crate::engine::dsp::subtract::Pcm>(
    audio: &mut [S],
    result: &DecodeResult,
) {
    let _stage = crate::ft8::stage_timing::scope(crate::ft8::stage_timing::Stage::Subtract);
    let tones = crate::engine::tx::message_to_tones::<crate::ft8::Ft8>(result.message77());
    subtract_tones_lpf_refine_dt(
        audio,
        &tones,
        result.freq_hz,
        result.dt_sec,
        &FT8_CFG,
        2000,
        true,
    );
}

/// Where [`subtract_signal_lpf_matched`] looks for the start: 1.5 ms apart, 6 ms either side of
/// the decode's. A decode's start lies on the fine sync's 5 ms grid; on off-air recordings the
/// start that left the least behind lay 2 ms after it at the median, and within 6 ms of it for
/// nine strong decodes in ten.
const FT8_START_SEARCH: StartSearch = StartSearch { step: 18, steps: 4 };

/// [`subtract_signal_lpf`] at the start, near the decode's, where its waveform fits the audio
/// best ([`subtract_tones_lpf_matched`]). A caller that does its own subtractions chooses it in
/// place of [`subtract_signal_lpf`]; nothing in the crate calls it.
pub fn subtract_signal_lpf_matched<S: crate::engine::dsp::subtract::Pcm>(
    audio: &mut [S],
    result: &DecodeResult,
) {
    let _stage = crate::ft8::stage_timing::scope(crate::ft8::stage_timing::Stage::Subtract);
    let tones = crate::engine::tx::message_to_tones::<crate::ft8::Ft8>(result.message77());
    subtract_tones_lpf_matched(
        audio,
        &tones,
        result.freq_hz,
        result.dt_sec,
        &FT8_CFG,
        2000,
        true,
        FT8_START_SEARCH,
    );
}

/// Refine `result.freq_hz` by grid-searching ±2.5 Hz at 0.1 Hz resolution
/// for the carrier that maximises the LS amplitude of the GFSK reference
/// against `audio`. Returns the refined frequency.
///
/// Use this before [`subtract_signal_lpf`] when the input is a
/// real-WAV decode (not a self-synthesised signal). mfsk-core's
/// coarse_sync reports carriers on a 2.93 Hz bin grid; real signals
/// routinely sit ±0.5..3 Hz off-bin and the resulting phase drift
/// over the 12.7 s frame defeats the LS estimate inside
/// `subtract_tones_lpf`. Empirical: refines CQ F5RXL on qso3_busy
/// from 1198 → 1196.8 Hz, |amp| jumps 3.6 → 16.2 (~4.5×).
///
/// Cost: ~50 GFSK reference builds × ~150 k samples each. On host f32
/// this is a few ms per signal — call once per decoded result rather
/// than per pass-2 candidate.
pub fn refine_signal_freq(audio: &[i16], result: &DecodeResult) -> f32 {
    let tones = crate::engine::tx::message_to_tones::<crate::ft8::Ft8>(result.message77());
    crate::engine::dsp::subtract::refine_freq(
        audio,
        &tones,
        result.freq_hz,
        result.dt_sec,
        &FT8_CFG,
        2.5,
        0.1,
    )
}

#[cfg(test)]
mod tests {
    use super::super::decode::DecodeStrictness;
    use super::*;

    /// Build a 91-bit `info` (K for LDPC174_91) from a 77-bit message,
    /// zero-padding the CRC-14 tail — `message77()` only reads the
    /// leading 77 bits, so the padding is never exercised by these
    /// signal-reconstruction tests.
    fn info91(msg77: [u8; 77]) -> Box<[u8]> {
        let mut info = vec![0u8; 91];
        info[..77].copy_from_slice(&msg77);
        info.into_boxed_slice()
    }

    #[test]
    fn subtract_reduces_power() {
        let msg = [0u8; 77];
        let itone = crate::engine::tx::message_to_tones::<crate::ft8::Ft8>(&msg);
        let samples =
            crate::engine::tx::synthesize_i16::<crate::ft8::Ft8>(&itone, 12_000, 1000.0, 20_000);

        let mut audio = vec![0i16; 180_000];
        let offset = 6_000usize;
        let len = samples.len().min(180_000 - offset);
        audio[offset..offset + len].copy_from_slice(&samples[..len]);

        let power_before: f32 =
            audio.iter().map(|&s| (s as f32).powi(2)).sum::<f32>() / audio.len() as f32;

        let result = DecodeResult {
            info: info91(msg),
            freq_hz: 1000.0,
            dt_sec: 0.0,
            hard_errors: 0,
            sync_score: 10.0,
            pass: 0,
            method: None,
            sync_cv: 0.0,
            quality: None,
            snr_db: 0.0,
        };

        subtract_signal_lpf(&mut audio, &result);

        let power_after: f32 =
            audio.iter().map(|&s| (s as f32).powi(2)).sum::<f32>() / audio.len() as f32;

        assert!(
            power_after < power_before * 0.10,
            "power before={power_before:.1} after={power_after:.1}"
        );
    }

    #[test]
    fn subtract_with_exact_timing_near_zero() {
        let msg = [1u8; 77];
        let itone = crate::engine::tx::message_to_tones::<crate::ft8::Ft8>(&msg);
        let samples =
            crate::engine::tx::synthesize_i16::<crate::ft8::Ft8>(&itone, 12_000, 1000.0, 20_000);

        let mut audio = vec![0i16; 180_000];
        let offset = 6_000usize;
        let len = samples.len().min(180_000 - offset);
        audio[offset..offset + len].copy_from_slice(&samples[..len]);

        let power_before: f32 = audio.iter().map(|&s| (s as f32).powi(2)).sum::<f32>();

        let result = DecodeResult {
            info: info91(msg),
            freq_hz: 1000.0,
            dt_sec: 0.0,
            hard_errors: 0,
            sync_score: 10.0,
            pass: 0,
            method: None,
            sync_cv: 0.0,
            quality: None,
            snr_db: 0.0,
        };
        subtract_signal_lpf(&mut audio, &result);

        let power_after: f32 = audio.iter().map(|&s| (s as f32).powi(2)).sum::<f32>();
        assert!(
            power_after < power_before * 0.02,
            "power before={power_before:.0} after={power_after:.0}"
        );
    }

    #[test]
    fn subtract_reveals_hidden_signal() {
        use super::super::Ft8;
        use crate::msg::decode_request::DecodeRequest;
        use crate::msg::wsjt77::pack77;

        // Two valid FT8 standard messages (the inner's unpack77 +
        // plausibility gate inside `process_one_candidate_inner`
        // requires real-shape codewords; v0.6.1 host redirect through
        // the inner inherits embedded's strictness).
        let msg_strong = pack77("CQ", "JA1ABC", "PM95").expect("pack77 strong");
        let itone_s = crate::engine::tx::message_to_tones::<crate::ft8::Ft8>(&msg_strong);
        let strong =
            crate::engine::tx::synthesize_i16::<crate::ft8::Ft8>(&itone_s, 12_000, 1000.0, 20_000);

        let msg_weak = pack77("W1AW", "JA1ABC", "73").expect("pack77 weak");
        let itone_w = crate::engine::tx::message_to_tones::<crate::ft8::Ft8>(&msg_weak);
        let weak =
            crate::engine::tx::synthesize_i16::<crate::ft8::Ft8>(&itone_w, 12_000, 1500.0, 3_000);

        let mut audio = vec![0i16; 180_000];
        let off = 6_000usize;
        let len = strong.len().min(180_000 - off);
        for i in 0..len {
            let v = strong[i] as i32 + weak[i] as i32;
            audio[off + i] = v.clamp(-32_768, 32_767) as i16;
        }

        let results = DecodeRequest::<Ft8>::new(&audio, 800.0, 1700.0, 1.0, 50)
            .osd(false)
            .strictness(DecodeStrictness::Normal)
            .sic_early()
            .decode()
            .results;
        let found_strong = results.iter().any(|r| *r.message77() == msg_strong);
        let found_weak = results.iter().any(|r| *r.message77() == msg_weak);
        assert!(found_strong, "strong signal not decoded");
        assert!(found_weak, "weak signal not decoded after subtract");
    }

    /// A strong FT8 signal over a little noise, `audio`, and the span of samples it occupies.
    fn strong_signal(
        msg: &[u8; 77],
        freq_hz: f32,
        dt_sec: f32,
    ) -> (Vec<i16>, core::ops::Range<usize>) {
        let itone = crate::engine::tx::message_to_tones::<crate::ft8::Ft8>(msg);
        let pcm = crate::engine::tx::synthesize::<crate::ft8::Ft8>(&itone, 12_000, freq_hz, 1.0);
        let start = ((0.5 + dt_sec) * 12_000.0).round() as i64;
        let mut state = 0x2545_F491_4F6C_DD1Du64; // xorshift; sum of 12 uniforms ~ N(0, 1)
        let mut gauss = move || {
            let mut a = 0.0f32;
            for _ in 0..12 {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                a += (state >> 40) as f32 / (1u64 << 24) as f32;
            }
            a - 6.0
        };
        let mut audio = vec![0i16; 180_000];
        for (i, a) in audio.iter_mut().enumerate() {
            let j = i as i64 - start;
            let sig = if (0..pcm.len() as i64).contains(&j) {
                pcm[j as usize]
            } else {
                0.0
            };
            *a = (6000.0 * sig + 20.0 * gauss()).round() as i16;
        }
        let span = (start.max(0) as usize)..((start + pcm.len() as i64).clamp(0, 180_000) as usize);
        (audio, span)
    }

    /// The energy left over `span` after `subtract` takes the decode out, dB against what was there.
    fn left_db(
        audio: &[i16],
        span: &core::ops::Range<usize>,
        subtract: impl Fn(&mut [i16]),
    ) -> f64 {
        let mut left = audio.to_vec();
        subtract(&mut left);
        let energy = |v: &[i16]| {
            v[span.clone()]
                .iter()
                .map(|&x| f64::from(x) * f64::from(x))
                .sum::<f64>()
        };
        10.0 * (energy(&left) / energy(audio)).log10()
    }

    /// The fine sync reports a start on its 5 ms grid. A strong signal half-way between two points
    /// of it is left far above the noise by [`subtract_signal_lpf`], which subtracts at the start
    /// reported; [`subtract_signal_lpf_matched`] finds the signal's start and takes it out as deep as
    /// one on the grid (-39 dB, `decoded_signal_is_reported_and_subtracted_at_xdt`).
    #[test]
    fn matched_subtract_takes_out_a_signal_between_two_points_of_the_grid() {
        use super::super::Ft8;
        use crate::msg::decode_request::DecodeRequest;
        use crate::msg::wsjt77::pack77_type1;

        let msg = pack77_type1("CQ", "JA1ABC", "PM95").unwrap();
        let (audio, span) = strong_signal(&msg, 1503.7, 0.3025);
        let results = DecodeRequest::<Ft8>::new(&audio, 100.0, 3000.0, 1.0, 200)
            .decode()
            .results;
        let r = results
            .iter()
            .find(|r| *r.message77() == msg)
            .expect("a +40 dB signal must decode");
        let plain = left_db(&audio, &span, |a| subtract_signal_lpf(a, r));
        let matched = left_db(&audio, &span, |a| subtract_signal_lpf_matched(a, r));
        assert!(
            matched < -35.0,
            "{matched:.1} dB left by the matched subtraction"
        );
        assert!(
            plain > matched + 10.0,
            "{plain:.1} dB left at the start reported, {matched:.1} dB matched"
        );
    }

    /// A frame that starts before the audio (a DT under -0.5 s) or ends after it: the start is
    /// found, and the part the audio holds taken out as deep as at the signal's own start (-31 dB,
    /// the edge of the audio being where the low-pass of the fit has nothing on one side).
    #[test]
    fn matched_subtract_fits_a_frame_past_either_end_of_the_audio() {
        use crate::msg::wsjt77::pack77_type1;

        let msg = pack77_type1("CQ", "JA1ABC", "PM95").unwrap();
        for dt in [-1.5f32, 2.9] {
            let (audio, span) = strong_signal(&msg, 1503.7, dt);
            let mut result = DecodeResult {
                info: info91(msg),
                freq_hz: 1503.7,
                dt_sec: dt - 0.0025,
                hard_errors: 0,
                sync_score: 10.0,
                pass: 0,
                method: None,
                sync_cv: 0.0,
                quality: None,
                snr_db: 0.0,
            };
            let plain = left_db(&audio, &span, |a| subtract_signal_lpf(a, &result));
            let matched = left_db(&audio, &span, |a| subtract_signal_lpf_matched(a, &result));
            result.dt_sec = dt;
            let exact = left_db(&audio, &span, |a| subtract_signal_lpf(a, &result));
            assert!(
                (matched - exact).abs() < 1.0,
                "DT {dt}: {matched:.1} dB left matched, {exact:.1} dB at the signal's own start"
            );
            assert!(
                plain > matched + 5.0,
                "DT {dt}: {plain:.1} dB left 2.5 ms early, {matched:.1} dB matched"
            );
        }
    }

    /// A strong signal half-way between two points of the fine sync's grid and a signal 43 dB
    /// weaker (+7 dB in 2500 Hz) one tone above it, sent 0.3 s later. Subtracted at its DT, the
    /// strong signal still hides the weak one from the SIC passes that follow; subtracted at the
    /// start where it fits (`DecodeRequest::<Ft8>::subtract_matched`), it does not. Of the
    /// amplitudes tried (2026-12-18), the weak signal was found from 120 up without the switch and
    /// from 20 up with it.
    #[test]
    fn subtract_matched_uncovers_a_weak_signal_under_a_strong_one() {
        use super::super::Ft8;
        use crate::msg::decode_request::DecodeRequest;
        use crate::msg::wsjt77::pack77_type1;

        let strong = pack77_type1("CQ", "JA1ABC", "PM95").unwrap();
        let weak = pack77_type1("W1AW", "JA1ABC", "FN31").unwrap();
        let (mut audio, _) = strong_signal(&strong, 1500.0, 0.3025);
        let itone = crate::engine::tx::message_to_tones::<Ft8>(&weak);
        let pcm = crate::engine::tx::synthesize::<Ft8>(&itone, 12_000, 1506.0, 1.0);
        let start = ((0.5 + 0.6) * 12_000.0f32).round() as usize;
        for (a, &v) in audio[start..].iter_mut().zip(&pcm) {
            *a = (f32::from(*a) + 40.0 * v).round() as i16;
        }
        let found = |matched: bool| -> (bool, bool) {
            let results = DecodeRequest::<Ft8>::new(&audio, 1000.0, 2000.0, 1.0, 200)
                .subtract_matched(matched)
                .decode()
                .results;
            let has = |m: &[u8; 77]| results.iter().any(|r| *r.message77() == *m);
            (has(&strong), has(&weak))
        };
        assert_eq!(
            found(false),
            (true, false),
            "at the DT: the strong signal and not the weak one"
        );
        assert_eq!(found(true), (true, true), "where it fits: both");
    }
}

//! FT4's repeat: a message of an earlier period of the sequence that the decode has not found,
//! looked for again as it is, at the place it had ([`Ft4Extras::repeat`]).
//!
//! The idea is jtdx_contest's hint memory for FT4 (`lib/ft4_mod1.f90`, `lib/ft4b.f90` and
//! `lib/ft4_decode.f90` of jtdx_contest, `iaptype` 7): a station sends the same message again
//! until it hears what it waits for, so a message decoded in one of the last four periods of the
//! sequence (`nft4hintdepth`) is likely sent again where it was. jtdx_contest fixes all 77 bits of
//! it on a candidate of its search that comes within 3 Hz and 0.1 s of where it was
//! (`ft4hint_find`), and takes it when belief propagation converges or the OSD's best is it. Here
//! it is looked for within the same 3 Hz and 0.1 s, whether or not the search has a candidate
//! there, and taken by the test FT8's a7 puts to a message sent again ([`ListRepeat`]): its
//! codeword laid against the bit metrics of the signal there.
//!
//! The metrics are those of four symbols together (`llrc`, `get_ft4_bitmetrics.f90`'s `nsym=4`).
//! On recordings of FT4 on 20 m they find more repeats than those of single symbols (`llra`,
//! `llrd`) and of two (`llrb`) at the same share of false ones: the signals looked for are weak
//! and steady.
//!
//! [`Ft4Extras::repeat`]: crate::decoder::Ft4Extras::repeat

use super::Ft4;
use super::decode::FT4_DOWNSAMPLE;
use crate::engine::dsp::downsample::{build_fft_cache, downsample_cached};
use crate::engine::frame::{BudgetCheck, DecodeMethod, DecodeResult};
use crate::engine::ft4_coarse::{Ft4SavgBuilder, Ft4SnrProfile};
use crate::engine::list_repeat::ListRepeat;
use crate::engine::{FrameLayout, ModulationParams, Protocol, SyncFrontEnd};
use alloc::vec::Vec;
use num_complex::Complex;
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
// needed with no std in the graph; a dep linking std makes f32's own methods shadow it
use num_traits::Float;

/// The pass id of a message the repeat takes: the one FT8's a7 gives a message of the cycle
/// before it takes as sent again (`ft8::list_decode::PASS_ID_A7_REPEAT`).
pub const PASS_ID_REPEAT: u8 = 32;

/// How far from where it was a message is looked for, in whole hertz either way and in samples
/// of the baseband either way (100 ms at 666.7 Hz): jtdx_contest's `ft4hint_find`.
const NEAR_HZ: i32 = 3;
const NEAR_SAMPLES: i32 = 67;

/// The sender of a standard message (`i3` 1 or 2): its second callsign, as the 28 bits that carry
/// it. `None` for any other kind of message.
fn sender28(m77: &[u8]) -> Option<&[u8]> {
    let i3 = (m77[74] << 2) | (m77[75] << 1) | m77[76];
    matches!(i3, 1 | 2).then(|| &m77[29..57])
}

/// The baseband at `freq_hz` of the audio `cache` holds, of unit power, as the decode's own
/// (`ft4_decode.f90:231-232`).
fn baseband(cache: &[Complex<f32>], freq_hz: f32) -> Vec<Complex<f32>> {
    let mut cd0 = downsample_cached(cache, freq_hz, &FT4_DOWNSAMPLE);
    let sum2: f32 = cd0.iter().map(|c| c.norm_sqr()).sum::<f32>() / cd0.len() as f32;
    if sum2 > f32::EPSILON {
        let inv = 1.0 / sum2.sqrt();
        for c in cd0.iter_mut() {
            *c *= inv;
        }
    }
    cd0
}

/// Look for each message of `list` in `audio` less the signals of `found`, the decodes of the
/// period so far, as [`ListRepeat`] `bounds` takes a message as sent again. A message `found`
/// has, or one from a station `found` has heard sending something else, is not looked for, nor
/// one from outside `band`; of two of the same message the first is. Returns what was taken, in
/// the order of `list`, and whether `keep_going` stopped the look with messages left; `on_new`
/// sees each as it is taken.
pub(crate) fn look(
    audio: &[i16],
    list: &[DecodeResult],
    found: &[DecodeResult],
    bounds: ListRepeat,
    band: (f32, f32),
    keep_going: Option<BudgetCheck<'_>>,
    mut on_new: impl FnMut(&DecodeResult),
) -> (Vec<DecodeResult>, bool) {
    let mut sought: Vec<&DecodeResult> = Vec::new();
    for entry in list {
        let m77 = entry.message77();
        let sender = sender28(m77);
        let had = |r: &DecodeResult| {
            r.message77() == m77 || sender.is_some_and(|s| sender28(r.message77()) == Some(s))
        };
        if found.iter().any(had)
            || sought.iter().any(|e| e.message77() == m77)
            || !(band.0..=band.1).contains(&entry.freq_hz)
        {
            continue;
        }
        sought.push(entry);
    }
    if sought.is_empty() {
        return (Vec::new(), false);
    }

    let mut rest = audio.to_vec();
    for r in found {
        super::subtract::subtract_signal_lpf(&mut rest, r);
    }
    let cache = build_fft_cache(&rest, &FT4_DOWNSAMPLE);
    let mut savg = Ft4SavgBuilder::new(rest.len());
    savg.push(&rest);
    let snr = Ft4SnrProfile::new(&savg.finish(), band.0, band.1);
    let ds_rate = FT4_DOWNSAMPLE.input_rate as f32 / <Ft4 as SyncFrontEnd>::NDOWN as f32;

    let mut taken = Vec::new();
    for entry in sought {
        if keep_going.is_some_and(|keep_going| !keep_going()) {
            return (taken, true);
        }
        let cd0 = baseband(&cache, entry.freq_hz);
        let i0 =
            ((entry.dt_sec + <Ft4 as FrameLayout>::TX_START_OFFSET_S) * ds_rate).round() as i32;
        let place = crate::engine::sync2d::ft4_sync_near::<Ft4>(
            &cd0,
            entry.freq_hz,
            i0,
            NEAR_HZ,
            NEAR_SAMPLES,
        );
        let cd =
            crate::engine::sync2d::freq_shift_cd0(&cd0, place.freq_hz - entry.freq_hz, ds_rate);
        let cs = crate::engine::llr::symbol_spectra::<Ft4>(&cd, place.i0);
        let llrc = crate::engine::llr::compute_llr_partial::<Ft4, f32, f32>(
            &cs,
            <Ft4 as ModulationParams>::LLR_NSYM_MAX as usize,
        );
        // The codeword as sent: the message scrambled (`genft4.f90:67`), with the CRC the
        // decode carries, which was taken over the scrambled bits.
        let mut info = entry.info.to_vec();
        crate::engine::llr::descramble_info::<Ft4>(&mut info);
        let mut codeword = alloc::vec![0u8; llrc.len()];
        crate::engine::FecCodec::encode(&<Ft4 as Protocol>::Fec::default(), &info, &mut codeword);
        if !bounds.accepts(&codeword, &llrc, 77) {
            continue;
        }
        let hard_errors = codeword
            .iter()
            .zip(&llrc)
            .filter(|&(&b, &l)| (l >= 0.0) != (b == 1))
            .count() as u32;
        let r = DecodeResult {
            info: entry.info.clone(),
            freq_hz: place.freq_hz,
            dt_sec: place.i0 as f32 / ds_rate - <Ft4 as FrameLayout>::TX_START_OFFSET_S,
            hard_errors,
            sync_score: place.score,
            pass: PASS_ID_REPEAT,
            method: Some(DecodeMethod::ListA7),
            sync_cv: 0.0,
            // Taken as sent again, as FT8's a7 takes a message of its list (`ft8_decode.f90:278`).
            quality: Some(1.0),
            snr_db: crate::engine::pipeline::ft4_snr_db(
                snr.as_ref().map_or(0.0, |p| p.score_at(place.freq_hz)),
            ),
        };
        on_new(&r);
        taken.push(r);
    }
    (taken, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decoder::{Decoder, SlotInput, default_params};
    use crate::engine::tx::{dt0_buffer_start, message_to_tones, synthesize};
    use crate::msg::wsjt77::pack77;

    const BAND: (f32, f32) = (200.0, 3000.0);
    const BOUNDS: ListRepeat = ListRepeat {
        check: 3.75,
        message: 2.0,
    };

    /// 7.5 s of noise of unit power, scaled to `i16`, with the frame of `message` at `f0_hz`,
    /// `dt_sec` late and `snr_db` in 2500 Hz, as WSJT-X gives the SNR.
    fn audio(
        message: Option<[u8; 77]>,
        f0_hz: f32,
        dt_sec: f32,
        snr_db: f32,
        seed: u64,
    ) -> Vec<i16> {
        // splitmix64 and Box-Muller, as `ft8::decode`'s tests.
        let mut state = seed;
        let mut uniform = || {
            state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            (((z ^ (z >> 31)) >> 40) as f32 / (1u64 << 24) as f32).max(1e-9)
        };
        let mut x: Vec<f32> = (0..90_000)
            .map(|_| {
                let (u1, u2) = (uniform(), uniform());
                (-2.0 * u1.ln()).sqrt() * (2.0 * core::f32::consts::PI * u2).cos()
            })
            .collect();
        if let Some(m77) = message {
            let amplitude = (4.0 * 10f32.powf(snr_db / 10.0) * 2500.0 / 12_000.0).sqrt();
            let frame = synthesize::<Ft4>(&message_to_tones::<Ft4>(&m77), 12_000, f0_hz, amplitude);
            let start = dt0_buffer_start::<Ft4>(12_000) as i64 + (dt_sec * 12_000.0) as i64;
            for (i, &s) in frame.iter().enumerate() {
                if let Some(v) = usize::try_from(start + i as i64)
                    .ok()
                    .and_then(|j| x.get_mut(j))
                {
                    *v += s;
                }
            }
        }
        x.iter().map(|&v| (v * 1000.0).round() as i16).collect()
    }

    /// The decode of `message` from a strong frame: what an earlier period gave.
    fn heard(message: [u8; 77], f0_hz: f32, dt_sec: f32) -> DecodeResult {
        let mut decoder = Decoder::<Ft4>::new(default_params(crate::Mode::Ft4));
        let result = decoder.decode(&SlotInput::i16(&audio(
            Some(message),
            f0_hz,
            dt_sec,
            0.0,
            7,
        )));
        let row = result
            .rows
            .into_iter()
            .next()
            .expect("a strong frame decodes");
        assert_eq!(row.native.message77(), &message);
        row.native
    }

    #[test]
    fn a_message_sent_again_is_taken_where_it_is_now() {
        let m77 = pack77("CQ", "K1ABC", "FN42").unwrap();
        let entry = heard(m77, 1500.0, 0.1);
        // Too weak for the decode, 2 Hz and 50 ms from where it was heard.
        let weak = audio(Some(m77), 1502.0, 0.15, -20.0, 11);
        let mut decoder = Decoder::<Ft4>::new(default_params(crate::Mode::Ft4));
        assert!(decoder.decode(&SlotInput::i16(&weak)).rows.is_empty());
        let mut seen = 0;
        let (taken, stopped) = look(&weak, &[entry], &[], BOUNDS, BAND, None, |_| seen += 1);
        assert!(!stopped);
        assert_eq!(taken.len(), 1);
        assert_eq!(seen, 1);
        let r = &taken[0];
        assert_eq!(r.message77(), &m77);
        assert_eq!(r.pass, PASS_ID_REPEAT);
        assert_eq!(r.method, Some(DecodeMethod::ListA7));
        // Where the place is at -20 dB: within the search, 3 Hz either way of where it was heard.
        assert!((r.freq_hz - 1502.0).abs() <= 2.5, "{}", r.freq_hz);
        assert!((r.dt_sec - 0.15).abs() <= 0.02, "{}", r.dt_sec);
    }

    #[test]
    fn the_place_is_looked_for_as_far_as_asked_and_no_further() {
        // A frame at 1502 Hz and 0.15 s, heard before at 1500 Hz and 0.1 s.
        let air = audio(
            Some(pack77("CQ", "K1ABC", "FN42").unwrap()),
            1502.0,
            0.15,
            -5.0,
            31,
        );
        let cd0 = baseband(&build_fft_cache(&air, &FT4_DOWNSAMPLE), 1500.0);
        let at = |dt: f32| ((dt + 0.5) * 12_000.0 / 18.0).round() as i32;
        let near = crate::engine::sync2d::ft4_sync_near::<Ft4>(&cd0, 1500.0, at(0.1), 3, 67);
        assert_eq!(near.freq_hz, 1502.0);
        assert!(
            (near.i0 - at(0.15)).abs() <= 1,
            "{} for {}",
            near.i0,
            at(0.15)
        );
        let short = crate::engine::sync2d::ft4_sync_near::<Ft4>(&cd0, 1500.0, at(0.1), 1, 10);
        assert!(
            (1499.0..=1501.0).contains(&short.freq_hz),
            "{}",
            short.freq_hz
        );
        assert!((short.i0 - at(0.1)).abs() <= 10, "{}", short.i0);
    }

    #[test]
    fn what_the_station_sends_now_is_not_taken_for_what_it_sent() {
        let heard_before = heard(pack77("K1ABC", "W9XYZ", "-12").unwrap(), 1500.0, 0.1);
        for (seed, now) in [(13, "R-12"), (17, "RR73"), (19, "-13")] {
            let sent = pack77("K1ABC", "W9XYZ", now).unwrap();
            let air = audio(Some(sent), 1500.0, 0.1, -16.0, seed);
            let (taken, _) = look(
                &air,
                core::slice::from_ref(&heard_before),
                &[],
                BOUNDS,
                BAND,
                None,
                |_| {},
            );
            assert!(taken.is_empty(), "{now}");
        }
        let (taken, _) = look(
            &audio(None, 0.0, 0.0, 0.0, 23),
            &[heard_before],
            &[],
            BOUNDS,
            BAND,
            None,
            |_| {},
        );
        assert!(taken.is_empty(), "noise");
    }

    #[test]
    fn a_station_the_decode_has_is_not_looked_for() {
        let m77 = pack77("CQ", "K1ABC", "FN42").unwrap();
        let entry = heard(m77, 1500.0, 0.1);
        let air = audio(Some(m77), 1500.0, 0.1, -20.0, 29);
        // The same message, and the same station sending another one, found elsewhere.
        for found in [m77, pack77("W9XYZ", "K1ABC", "-05").unwrap()] {
            let mut other = heard(found, 2200.0, 0.1);
            other.freq_hz = 2200.0;
            let (taken, _) = look(
                &air,
                core::slice::from_ref(&entry),
                &[other],
                BOUNDS,
                BAND,
                None,
                |_| {},
            );
            assert!(taken.is_empty());
        }
        // Nor one outside the band, and a budget that says stop leaves it all.
        let (taken, _) = look(
            &air,
            core::slice::from_ref(&entry),
            &[],
            BOUNDS,
            (200.0, 1400.0),
            None,
            |_| {},
        );
        assert!(taken.is_empty());
        let (taken, stopped) = look(&air, &[entry], &[], BOUNDS, BAND, Some(&|| false), |_| {});
        assert!(taken.is_empty() && stopped);
    }
}

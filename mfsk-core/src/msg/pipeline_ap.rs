//! A-priori hypotheses for the WSJT 77-bit family: which configurations
//! to try, and what bits each one locks.
//!
//! **This module used to own a decoder as well**, and that was the
//! problem. `decode_sniper_ap` ran its own per-candidate ladder —
//! refine, spectra, a plain-BP staircase, then AP passes with OSD at
//! depth 2 — parallel to the one `engine::pipeline` runs and shallower
//! than it, with no depth-3/4 escalation and no Top-K rescue. Because
//! AP lived there, reaching AP meant leaving the real ladder: routing a
//! wide-band FT4 decode through it returned 4 decodes where the
//! wide-band engine returns 11 on the WSJT-X golden.
//!
//! AP is now a rung at the end of the wide-band ladder
//! (`engine::pipeline::process_candidate_basic_impl`), which is where
//! WSJT-X has it too — `ft4_decode.f90`'s `npasses = 3 + nappasses(…)`
//! continues the same pass loop rather than starting a second decoder.
//! What remains here is the part that was always this module's own: the
//! hypothesis set, and the mapping from an `ApHint` to locked bits.
//!
//! Typical threshold improvement is 2–4 dB when both call1 and call2 are
//! known (CQ + DX scenario) and can exceed that when a specific response
//! token (RRR / RR73 / 73) is also locked. The blind CQ hypothesis,
//! which needs nothing, is worth about 1.1 dB on FT4's AWGN sweep
//! (`docs/historical/FT4_BENCHMARK_LOG.md` §48).

use alloc::vec::Vec;

use crate::engine::{FecCodec, Protocol};

use super::ap::{ApHint, WsjtApCompatible};
use super::wsjt77::{is_standard_callsign, pack28};

/// Build one AP configuration: derive the mask/values bit vectors from a
/// hint for this protocol's codeword length. Convenience for callers that
/// want to try several hint shapes (full lock, partial lock, …).
///
/// Bound on [`WsjtApCompatible`] keeps callers honest: the hint encodes
/// callsign / grid / report at fixed Wsjt77 bit positions and is meaningless
/// for protocols whose info layout differs (e.g. byte-oriented codecs).
// FT4 and FST4 build their AP bits here; FT8 only uses `ap_passes`.
#[cfg_attr(not(any(feature = "ft4", feature = "fst4")), allow(dead_code))]
pub(crate) fn ap_bits_for<P: Protocol>(hint: &ApHint) -> (Vec<u8>, Vec<u8>)
where
    P::Msg: WsjtApCompatible,
{
    let (mask, mut values) = hint.build_bits(P::Fec::N);
    // **The hint describes the message; the decoder works on the
    // codeword.** FT4 and FST4 XOR the 77-bit message with their own
    // RVEC before CRC and FEC encode (`ModulationParams::INFO_SCRAMBLE_RVEC`),
    // so the info bits inside the codeword are the *scrambled* message.
    // A value locked in message space is therefore the wrong value
    // wherever the RVEC bit is 1 — which is about half of them, i.e. AP
    // was locking roughly half its bits to the opposite of the truth.
    //
    // Measured on an FT4 AWGN sweep at 12 trials per point, hinting a
    // CQ the decoder is trying to find: 2/12 → 10/12 at −18 dB and
    // 0/12 → 5/12 at −19 dB once the values are scrambled. Before this,
    // AP-hinted decoding on FT4 was not merely weak, it was actively
    // worse than plain decoding.
    //
    // The mask is untouched: an XOR moves no positions. FT8 has no
    // RVEC and is unaffected.
    if let Some(rvec) = <P as crate::engine::ModulationParams>::INFO_SCRAMBLE_RVEC {
        let n = rvec.len().min(values.len());
        for (b, &r) in values[..n].iter_mut().zip(rvec.iter()) {
            *b = (*b ^ r) & 1;
        }
    }
    (mask, values)
}

/// Whether `base.call2` is a callsign that [`ApHint::nonstandard`] locks as type 4 sends it in
/// full, which has no grid code of `RR73`.
fn call2_in_type4(base: &ApHint) -> bool {
    base.nonstandard
        && base
            .call2
            .as_deref()
            .is_some_and(|c| pack28(c).is_none() && !is_standard_callsign(c))
}

/// Enumerate the multi-pass AP configurations WSJT-X cycles through in
/// sniper mode — the `u8` is a pass-id tag for diagnostics.
///
/// - 9/10/11: full 77-bit lock with `RRR` / `RR73` / `73` (QSO in progress).
/// - 13:      as 10, with `RR73` as the grid square WSJT-X up to 3.2 sends
///   ([`ApHint::grid_rr73`]; right after 10, and only where 10 is allowed).
/// - 7:       CQ + DX call (expected "CQ DXCALL GRID").
/// - 24/26:   `??? DXCALL RR73` / `??? DXCALL 73`, with [`ApHint::dx_search`] (which also
///   tries 7 when `call1` is given); 25, `RR73` as the grid square, right after 24 with
///   [`ApHint::grid_rr73`].
/// - 8:       my-call + DX call (directed message).
/// - 6:       DX call only (partial lock, fallback).
///
/// **FT8 analog for pass 7**: `ft8::decode_block::process_candidates`'s
/// own blind-CQ `Pass 12` is FT8's bespoke equivalent, independently
/// implemented — review both when adjusting either (issue #285, split
/// from #192). Neither gates on an nsync value of its own (FT8's
/// `nsync >= 12` gate went in #721), so there is no paired threshold to
/// ratchet-test. Prose cross-reference only; a future change to either
/// still needs a human to remember this comment.
pub(crate) fn ap_passes(base: &ApHint) -> Vec<(ApHint, u8)> {
    let mut passes = Vec::new();
    if base.call1.is_some() && base.call2.is_some() {
        for (rpt, pid) in [("RRR", 9u8), ("RR73", 10), ("73", 11)] {
            passes.push((base.clone().with_report(rpt), pid));
        }
    }
    if base.call2.is_some() && base.call1.is_none() && !base.dx_search {
        passes.push((base.clone().with_call1("CQ"), 7));
    }
    // `ApHint::dx_search`: JTDX's `iaptype` 31, `CQ DxCall` with the DX's grid when it is
    // known, then 36 and 35, the end of the DX's QSO with a station nobody named
    // (`ft8b.f90:1076-1097`: `apmask(30:77)`, the DX call in the second field and `mrr73` or
    // `m73` after it).
    if base.dx_search && base.call2.is_some() {
        let mut cq = base.clone().with_call1("CQ");
        cq.report = None;
        cq.grid = base.dx_grid.clone().or_else(|| base.grid.clone());
        passes.push((cq, 7));
        for (rpt, pid) in [("RR73", 24u8), ("73", 26)] {
            let mut end = base.clone().with_report(rpt);
            end.call1 = None;
            end.grid = None;
            passes.push((end, pid));
        }
    }
    if base.call1.is_some() && base.call2.is_some() {
        passes.push((base.clone(), 8));
    }
    passes.push((base.clone(), 6));
    passes.retain(|(_, pid)| base.allow.allows(*pid));
    // `ApHint::grid_rr73`: the hypothesis of pass 10 with RR73 in its other code, the grid
    // square 32373. That is what `iaptype` 6 locks in v3.2.0-rc1: `mrr73` (`ft8b.f90:47`,
    // `fst4_decode.f90:79`), and in FT4 the `apbits` of a packed `MyCall HisCall RR73`
    // (`ft4_decode.f90:163-166`, `:402`). The same for pass 24, where JTDX's `iaptype` 36
    // locks `mrr73` too: pass 25. A `call2` that type 4 sends has no such code
    // (`ApHint::nonstandard`).
    for (after, id) in [(10u8, 13u8), (24, 25)] {
        if base.grid_rr73
            && !call2_in_type4(base)
            && let Some(at) = passes.iter().position(|(_, pid)| *pid == after)
        {
            let mut as_grid = passes[at].0.clone().with_grid("RR73");
            as_grid.report = None;
            passes.insert(at + 1, (as_grid, id));
        }
    }
    passes
}

/// [`ApHint::dx_search`]: `CQ DxCall` (7), then `??? DxCall RR73` (24, and 25 with the grid
/// RR73) and `??? DxCall 73` (26), each locking what JTDX's `iaptype` 31, 36 and 35 lock; and
/// without the switch the passes are what they were.
#[cfg(test)]
mod dx_search_tests {
    use super::*;
    use crate::msg::ap::ApPassMask;

    fn ids(hint: &ApHint) -> Vec<u8> {
        ap_passes(hint).iter().map(|p| p.1).collect()
    }

    #[test]
    fn the_search_adds_its_passes_and_nothing_else() {
        let base = ApHint::new().with_call1("K1ABC").with_call2("W9XYZ");
        assert_eq!(ids(&base), [9, 10, 11, 8, 6]);
        assert_eq!(ids(&ApHint::new().with_call2("W9XYZ")), [7, 6]);
        let search = base.clone().with_dx_search(true);
        assert_eq!(ids(&search), [9, 10, 11, 7, 24, 26, 8, 6]);
        let both = search.clone().with_grid_rr73(true);
        assert_eq!(ids(&both), [9, 10, 13, 11, 7, 24, 25, 26, 8, 6]);
        let only = both.with_allow(ApPassMask::only(&[5, 7, 12, 24, 26]));
        assert_eq!(ids(&only), [7, 24, 25, 26]);
        // No DX call: nothing to search for.
        assert_eq!(
            ids(&ApHint::new().with_call1("K1ABC").with_dx_search(true)),
            [6]
        );
    }

    #[test]
    fn each_pass_locks_what_jtdx_locks() {
        let hint = ApHint::new()
            .with_call1("K1ABC")
            .with_call2("W9XYZ")
            .with_dx_grid("EN37")
            .with_dx_search(true)
            .with_grid_rr73(true);
        let passes = ap_passes(&hint);
        let pass = |id: u8| {
            passes
                .iter()
                .find(|p| p.1 == id)
                .expect("the pass")
                .0
                .clone()
        };
        // 31: `CQ DxCall Grid`, all 77 bits.
        let (mask, values) = pass(7).build_bits(174);
        let cq = crate::msg::wsjt77::pack77("CQ", "W9XYZ", "EN37").unwrap();
        assert!(mask[..77].iter().all(|&m| m == 1));
        assert_eq!(&values[..77], &cq[..]);
        // 36 and 35: the DX call in the second field and RR73 or 73 after it, bits 29 to 76.
        for (id, tail) in [(24u8, "RR73"), (26, "73")] {
            let (mask, values) = pass(id).build_bits(174);
            let sent = crate::msg::wsjt77::pack77("JA1XYZ", "W9XYZ", tail).unwrap();
            assert!(mask[..29].iter().all(|&m| m == 0), "{tail}");
            assert!(mask[29..77].iter().all(|&m| m == 1), "{tail}");
            assert_eq!(&values[29..77], &sent[29..77], "{tail}");
        }
        // 25: RR73 as the grid square, as JTDX's `mrr73` (32373).
        let (mask, values) = pass(25).build_bits(174);
        let sent = crate::msg::wsjt77::pack77_message(
            "JA1XYZ W9XYZ RR73",
            &crate::msg::wsjt77::Pack77Options::new().grid_rr73(true),
        )
        .unwrap()
        .bits;
        assert!(mask[..29].iter().all(|&m| m == 0));
        assert_eq!(&values[29..77], &sent[29..77]);
    }
}

/// `ApHint::nonstandard`: a `call2` that is not a standard callsign is locked as WSJT-X sends
/// it, in the fields JTDX's types for such a DX call lock (`ndxnsaptypes`, `ft8b.f90:1159-1202`
/// of JTDX 2.2.159).
#[cfg(test)]
mod nonstandard_tests {
    use super::*;
    use crate::msg::wsjt77::{Pack77Options, pack77_message};

    /// What `id` of the ladder of `hint` locks: each locked bit, and its value.
    fn locked(hint: &ApHint, id: u8) -> Vec<(usize, u8)> {
        let passes = ap_passes(hint);
        let (pass, _) = passes.iter().find(|p| p.1 == id).expect("the pass");
        let (mask, values) = pass.build_bits(174);
        (0..174)
            .filter(|&i| mask[i] == 1)
            .map(|i| (i, values[i]))
            .collect()
    }

    /// The bits `range` of `sent` as WSJT-X packs it (with the grid code of RR73 or without).
    fn sent(text: &str, grid_rr73: bool, range: impl Iterator<Item = usize>) -> Vec<(usize, u8)> {
        let bits = pack77_message(text, &Pack77Options::new().grid_rr73(grid_rr73))
            .expect("packs")
            .bits;
        range.map(|i| (i, bits[i])).collect()
    }

    fn hint(call2: &str) -> ApHint {
        ApHint::new()
            .with_call1("K1ABC")
            .with_call2(call2)
            .with_dx_grid("EN37")
            .with_dx_search(true)
            .with_grid_rr73(true)
            .with_nonstandard(true)
    }

    /// Type 4, and the report of type 1 with the call as a hash.
    #[test]
    fn a_call_type_4_sends_is_locked_as_it_sends_it() {
        let type4 = hint("PJ4/W9XYZ");
        let ids: Vec<u8> = ap_passes(&type4).iter().map(|p| p.1).collect();
        // Type 4 has no grid code of RR73: no 13, no 25.
        assert_eq!(ids, [9, 10, 11, 7, 24, 26, 8, 6]);
        // 12, 14, 13 and 31: all 77 bits, `<MyCall>`'s hash first, or the CQ's own.
        for (id, text) in [
            (9, "<K1ABC> PJ4/W9XYZ RRR"),
            (10, "<K1ABC> PJ4/W9XYZ RR73"),
            (11, "<K1ABC> PJ4/W9XYZ 73"),
            (7, "CQ PJ4/W9XYZ"),
        ] {
            assert_eq!(locked(&type4, id), sent(text, false, 0..77), "{id}");
        }
        // 36 and 35: the hash of the station the DX ends its QSO with is left to the signal.
        for (id, text) in [
            (24, "<JA1XYZ> PJ4/W9XYZ RR73"),
            (26, "<JA1XYZ> PJ4/W9XYZ 73"),
        ] {
            assert_eq!(locked(&type4, id), sent(text, false, 12..77), "{id}");
        }
        // 11: `MyCall <DxCall> ???`, the 58 bits of the two callsigns and the type.
        assert_eq!(
            locked(&type4, 8),
            sent("K1ABC <PJ4/W9XYZ> -10", false, (0..58).chain(74..77))
        );
        // A special event's callsign, and a short modifier after a standard one, alike.
        for call in ["EM35UARL", "W9XYZ/QRP"] {
            let hint = hint(call);
            let cq = format!("CQ {call}");
            assert_eq!(locked(&hint, 7), sent(&cq, false, 0..77), "{call}");
            let rr73 = format!("<K1ABC> {call} RR73");
            assert_eq!(locked(&hint, 10), sent(&rr73, false, 0..77), "{call}");
        }
    }

    /// `/P` and `/R`: the field of a standard callsign, the flag set (types 2 and 1).
    #[test]
    fn a_call_with_p_or_r_is_locked_in_its_field() {
        for call in ["W9XYZ/P", "W9XYZ/R"] {
            let hint = hint(call);
            let ids: Vec<u8> = ap_passes(&hint).iter().map(|p| p.1).collect();
            assert_eq!(ids, [9, 10, 13, 11, 7, 24, 25, 26, 8, 6], "{call}");
            for (id, text, grid_rr73) in [
                (9, format!("K1ABC {call} RRR"), false),
                (10, format!("K1ABC {call} RR73"), false),
                (13, format!("K1ABC {call} RR73"), true),
                (11, format!("K1ABC {call} 73"), false),
                (7, format!("CQ {call} EN37"), false),
            ] {
                assert_eq!(
                    locked(&hint, id),
                    sent(&text, grid_rr73, 0..77),
                    "{call} {id}"
                );
            }
            for (id, text, grid_rr73) in [
                (24, format!("JA1XYZ {call} RR73"), false),
                (25, format!("JA1XYZ {call} RR73"), true),
                (26, format!("JA1XYZ {call} 73"), false),
            ] {
                assert_eq!(
                    locked(&hint, id),
                    sent(&text, grid_rr73, 29..77),
                    "{call} {id}"
                );
            }
            let report = format!("K1ABC {call} -10");
            assert_eq!(
                locked(&hint, 8),
                sent(&report, false, (0..58).chain(74..77)),
                "{call}"
            );
        }
    }

    /// Without the switch such a callsign is not locked; with it a standard one is locked as
    /// before.
    #[test]
    fn the_switch_changes_nothing_else() {
        for call in ["PJ4/W9XYZ", "W9XYZ/P"] {
            let (mask, _) = ApHint::new()
                .with_call1("K1ABC")
                .with_call2(call)
                .with_report("RR73")
                .build_bits(174);
            assert!(mask[29..58].iter().all(|&m| m == 0), "{call}");
        }
        let standard = ApHint::new().with_call1("K1ABC").with_call2("W9XYZ");
        let switched = standard.clone().with_nonstandard(true);
        for (a, b) in ap_passes(&standard).iter().zip(ap_passes(&switched).iter()) {
            assert_eq!(a.1, b.1);
            assert_eq!(a.0.build_bits(174), b.0.build_bits(174), "{}", a.1);
        }
    }
}

/// The RR73 AP lock is what `pack77` transmits, in every protocol that uses a 77-bit
/// `ApHint` (WSJT-X v3.3.0-beta4: `PACK77_TYPE1_RR73_TAIL` in ft8b.f90 / q65_ap.f90, and the
/// iaptype-6 `apbits` of fst4_decode.f90 / ft4_decode.f90, a packed `MyCall HisCall RR73`).
/// A lock on the grid 32373 would fail this.
#[cfg(test)]
mod rr73_lock_tests {
    use super::*;
    use crate::msg::wsjt77::pack77;

    fn assert_locks_what_pack77_sends<P: Protocol>()
    where
        P::Msg: WsjtApCompatible,
    {
        let hint = ApHint::new()
            .with_call1("K1ABC")
            .with_call2("W9XYZ")
            .with_report("RR73");
        let sent = pack77("K1ABC", "W9XYZ", "RR73").unwrap();
        let (mask, mut values) = ap_bits_for::<P>(&hint);
        // Back to message space: ap_bits_for XORs the protocol's RVEC into the values.
        if let Some(rvec) = <P as crate::engine::ModulationParams>::INFO_SCRAMBLE_RVEC {
            for (b, &r) in values.iter_mut().zip(rvec.iter()).take(77) {
                *b ^= r & 1;
            }
        }
        for i in 58..77 {
            assert_eq!(mask[i], 1, "bit {i} locked");
            assert_eq!(values[i], sent[i], "bit {i} of the RR73 lock vs pack77");
        }
    }

    /// With [`ApHint::grid_rr73`] the pass after 10 is 13, and it locks, in all 77 bits, the
    /// message a sender up to WSJT-X 3.2 transmits (`Pack77Options::grid_rr73`, which a test
    /// holds to rc1's own packer). Without it there is no such pass, nor where pass 10 is
    /// not allowed.
    fn assert_pass_13_locks_the_grid_rr73<P: Protocol>()
    where
        P::Msg: WsjtApCompatible,
    {
        use crate::msg::ap::ApPassMask;
        use crate::msg::wsjt77::{Pack77Options, pack77_message};

        let ids = |hint: &ApHint| -> Vec<u8> { ap_passes(hint).iter().map(|p| p.1).collect() };
        let base = ApHint::new().with_call1("K1ABC").with_call2("W9XYZ");
        assert_eq!(ids(&base), [9, 10, 11, 8, 6]);
        let hint = base.clone().with_grid_rr73(true);
        assert_eq!(ids(&hint), [9, 10, 13, 11, 8, 6]);
        let no_rr73 = hint.clone().with_allow(ApPassMask::only(&[8, 9, 11]));
        assert_eq!(ids(&no_rr73), [9, 11, 8]);
        // No partner: nothing to say RR73 to.
        assert_eq!(
            ids(&ApHint::new().with_call1("K1ABC").with_grid_rr73(true)),
            [6]
        );

        let sent = pack77_message("K1ABC W9XYZ RR73", &Pack77Options::new().grid_rr73(true))
            .unwrap()
            .bits;
        let passes = ap_passes(&hint);
        let (mask, mut values) = ap_bits_for::<P>(&passes[2].0);
        if let Some(rvec) = <P as crate::engine::ModulationParams>::INFO_SCRAMBLE_RVEC {
            for (b, &r) in values.iter_mut().zip(rvec.iter()).take(77) {
                *b ^= r & 1;
            }
        }
        for i in 0..77 {
            assert_eq!(mask[i], 1, "bit {i} locked");
            assert_eq!(values[i], sent[i], "bit {i} of the grid RR73 lock");
        }
        assert!(mask[77..].iter().all(|&m| m == 0));
    }

    #[test]
    #[cfg(feature = "ft8")]
    fn ft8_pass_13_locks_the_grid_rr73() {
        assert_pass_13_locks_the_grid_rr73::<crate::ft8::Ft8>();
    }

    #[test]
    #[cfg(feature = "ft4")]
    fn ft4_pass_13_locks_the_grid_rr73() {
        assert_pass_13_locks_the_grid_rr73::<crate::ft4::Ft4>();
    }

    #[test]
    #[cfg(feature = "fst4")]
    fn fst4_pass_13_locks_the_grid_rr73() {
        assert_pass_13_locks_the_grid_rr73::<crate::fst4::Fst4s60>();
    }

    #[test]
    #[cfg(feature = "ft8")]
    fn ft8_locks_what_pack77_sends() {
        assert_locks_what_pack77_sends::<crate::ft8::Ft8>();
        // FT8's own AP rung calls `build_bits` directly.
        let hint = ApHint::new()
            .with_call1("K1ABC")
            .with_call2("W9XYZ")
            .with_report("RR73");
        let (mask, v) = hint.build_bits(174);
        let sent = pack77("K1ABC", "W9XYZ", "RR73").unwrap();
        assert!((58..77).all(|i| mask[i] == 1 && v[i] == sent[i]));
    }

    #[test]
    #[cfg(feature = "ft4")]
    fn ft4_locks_what_pack77_sends() {
        assert_locks_what_pack77_sends::<crate::ft4::Ft4>();
    }

    #[test]
    #[cfg(feature = "fst4")]
    fn fst4_locks_what_pack77_sends() {
        assert_locks_what_pack77_sends::<crate::fst4::Fst4s60>();
    }
}

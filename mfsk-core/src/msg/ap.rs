//! A Priori (AP) hint for WSJT 77-bit message payloads.
//!
//! Known parts of the message (callsigns, grid, report) are converted to
//! their packed bit representation and marked as "locked" so a downstream
//! FEC decoder can clamp those LLRs to a high-confidence value. AP hints
//! typically drop the decode threshold by a few dB when the caller knows
//! the expected message format (e.g. "CQ from a specific DX call", or
//! "RRR/RR73/73 as part of a QSO exchange").
//!
//! The 77-bit bit layout is shared across FT8, FT4, FT2 and FST4 — all WSJT
//! Type-1 messages use the same `call1 / call2 / grid-or-report / i3` field
//! positions — so `ApHint` lives in the protocol-agnostic message layer.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

use super::wsjt77::{Pack77Options, is_standard_callsign, pack_grid4, pack28, pack77_message};
use crate::engine::MessageCodec;

/// Marker trait for `MessageCodec`s whose information-bit layout matches the
/// 77-bit Wsjt77 family field positions (call1 at 0..28, call2 at 29..57,
/// grid at 58..73, message-type i3 at 74..76). Used to gate the
/// callsign/grid-based [`ApHint`] AP path to compatible protocols.
///
/// Implementing this trait is an assertion that the codec's bit layout is
/// byte-for-byte equivalent to [`crate::msg::Wsjt77Message`] for the first 77
/// bits — the AP module reads / writes those positions directly. Codecs with
/// different layouts (e.g. byte-oriented packet codecs whose first bits
/// encode a length field rather than a callsign hash) must NOT implement
/// this trait; they need their own AP design.
///
/// Sealed: only the `mfsk-core` crate may implement.
pub trait WsjtApCompatible: MessageCodec + sealed::Sealed {}

mod sealed {
    pub trait Sealed {}
}

impl sealed::Sealed for super::Wsjt77Message {}
impl WsjtApCompatible for super::Wsjt77Message {}

#[cfg(feature = "q65")]
impl sealed::Sealed for super::Q65Message {}
#[cfg(feature = "q65")]
impl WsjtApCompatible for super::Q65Message {}

/// Which a-priori hypotheses a decode may try, by the pass id each carries
/// (5 `MyCall ??? ???`, 6 the hint as supplied, 7 `CQ DxCall`, 8 both calls,
/// 9 / 10 / 11 both calls and `RRR` / `RR73` / `73`, 12 the blind `CQ`).
/// Pass 13, `RR73` in its other code ([`ApHint::grid_rr73`]), runs where pass 10 may.
/// Passes 24 to 26 belong to the search for the DX call ([`ApHint::dx_search`]).
///
/// Upstream chooses its `iaptype`s from where the QSO stands
/// (`naptypes(nQSOProgress, ...)`, `ft8b.f90:55-70`), so a hint can name
/// both calls and still allow only some of what they would lock. The
/// default allows everything, which is what a hint without a mask always
/// meant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ApPassMask(u32);

impl ApPassMask {
    /// Every pass.
    pub const ALL: ApPassMask = ApPassMask(u32::MAX);
    /// No pass: AP off.
    pub const NONE: ApPassMask = ApPassMask(0);

    /// Only the passes in `ids`.
    pub fn only(ids: &[u8]) -> Self {
        ApPassMask(ids.iter().fold(0u32, |m, &i| m | (1 << (i & 31))))
    }

    pub fn allows(self, pass_id: u8) -> bool {
        self.0 & (1 << (pass_id & 31)) != 0
    }
}

impl Default for ApPassMask {
    fn default() -> Self {
        Self::ALL
    }
}

/// A Priori information to bias decoding.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct ApHint {
    /// Which hypotheses may run; see [`ApPassMask`]. Default: all.
    pub allow: ApPassMask,
    /// The token of the blind `CQ` hypothesis (`CQ`, `CQ TEST`, `CQ FD`,
    /// `CQ RU`, `CQ WW`: upstream's `mcq*` tables by contest). `None` is `CQ`.
    pub cq: Option<String>,
    /// The other station's locator, kept for FT8's a8 list decoder
    /// (`ft8_a8d.f90`). Not locked: `iaptype` 3 locks 58 bits and no more.
    pub his_grid: Option<String>,
    /// Known first callsign (e.g. "CQ", "JA1ABC"). Locks message bits 0–28.
    pub call1: Option<String>,
    /// Known second callsign (e.g. "3Y0Z"). Locks message bits 29–57.
    pub call2: Option<String>,
    /// Known grid locator (e.g. "PM95"). Locks bits 58–73.
    pub grid: Option<String>,
    /// Known response token: "RRR", "RR73", or "73". Locks bits 58–73.
    pub report: Option<String>,
    /// Also try the pair's `RR73` as WSJT-X up to 3.2 sends it, the grid square RR73
    /// (32373), wherever pass 10 tries the acknowledgment `MAXGRID4 + 3` (32403): pass 13,
    /// right after pass 10. It is what `iaptype` 6 locks in rc1 (`mrr73`, `ft8b.f90:47` and
    /// `fst4_decode.f90:79`; in `ft4_decode.f90:163-166` a packed `MyCall HisCall RR73`),
    /// and what the stations that run that code send. Default: off.
    pub grid_rr73: bool,
    /// The search looks past a find of one of this hint's hypotheses that carries more hard
    /// errors than this, for one that carries no more: the find is set aside, and the next
    /// LLR variant and then the next hypothesis are tried, as `ft8b.f90`'s loop goes on
    /// after a find that fails a check (`cycle`, `ft8b.f90:447`). The first find within the
    /// number is the candidate's decode. If there is none, the find set aside is: the
    /// decode the candidate has with nothing asked, with its count of hard errors for the
    /// caller to judge, subtracted and counted like any other.
    ///
    /// It is for a caller with a bound of its own, stricter than the decoder's
    /// ([`DecodeStrictness::ap_max_errors`](crate::engine::frame::DecodeStrictness::ap_max_errors)),
    /// which it applies to the decodes it gets back. Without this it has only what came
    /// first, and its refusal costs the message a later variant or hypothesis would have
    /// found within the bound (`tests/ft8_ap_look_past.rs`). The decodes it refuses are the
    /// ones it refused before, and the decoder subtracts what it subtracted before: a find
    /// the caller will not show still uncovers the signals under it.
    ///
    /// `None` (the default): the first find stands, as WSJT-X's. The blind `CQ` hypothesis
    /// (pass 12) is not the hint's and is never looked past. FT8's ladder only: the generic
    /// pipeline (FT4, FST4) and the cells flow do not read it.
    pub look_past: Option<u32>,
    /// Look for the DX call, `call2`, across the band, as JTDX does while the operator has
    /// a DX call and is not in a QSO with it (`lenabledxcsearch`; `iaptype` 31, 36 and 35 of
    /// `naptypes`, `lib/ft8_mod1.f90:33-60`, locked as `lib/ft8b.f90:1076-1097` locks them,
    /// JTDX 2.2.159). Pass 7, `CQ DxCall` with [`dx_grid`](Self::dx_grid) when it is given
    /// (all 77 bits; without it the 61 of the two calls and the message type), is then tried on
    /// every candidate the ladder reaches, not only near the QSO frequency: JTDX's
    /// "wideband" search, its default (`lwidedxcsearch`). After it come pass 24,
    /// `??? DxCall RR73` (pass 25, the grid form of RR73, right after it with
    /// [`grid_rr73`](Self::grid_rr73)), and pass 26, `??? DxCall 73`: the end of the DX's QSO
    /// with another station, 48 bits each, anywhere as well. JTDX tries these two only near
    /// the QSO frequency, at the end of the operator's own QSO (`lqsorr73`, `lqso73`,
    /// `ft8b.f90:585-613`). Pass 7 runs with `call1` given too: it stands in for it with `CQ`.
    ///
    /// Before a pass of the search is tried on a candidate, its tones are asked whether they
    /// look like what the pass takes as known, as JTDX asks them whether they look like the DX
    /// call (`ldxcsig`, `ft8b.f90:626-635`): of the data symbols whose three bits the pass
    /// locks, two in five have to carry their strongest tone where the pass puts it. A find is
    /// then judged as any other of the hint's. A `call2` that is not a standard callsign takes
    /// [`nonstandard`](Self::nonstandard). Default: off. FT8's ladder only.
    pub dx_search: bool,
    /// The DX's square, for the `CQ DxCall Grid` of the search for the DX call
    /// ([`dx_search`](Self::dx_search)) and nothing else; [`grid`](Self::grid) when not
    /// given. `grid` is the square of every hypothesis that names one, and with both calls
    /// and a `freq_hint` it also makes FT8 look at the QSO frequency for the DX's messages
    /// (a8) at the end of the decode.
    pub dx_grid: Option<String>,
    /// Take a `call2` that is not a standard callsign as WSJT-X sends it, as JTDX's a-priori
    /// types for such a DX call do (`ndxnsaptypes`, `lib/ft8_mod1.f90:54-60`, and
    /// `lib/ft8b.f90:1100-1202` of JTDX 2.2.159). A standard callsign with `/P` or `/R` after it
    /// is locked in its field with the flag set, in types 1 and 2, as a standard `call2` is. Any
    /// other, such as `PJ4/K1ABC` or a special event's `EM35UARL`, is locked as type 4 sends it
    /// in full: `CQ PJ4/K1ABC`, all 77 bits, with the 12-bit hash of the callsign itself, which
    /// WSJT-X and JTDX both send; `<call1> PJ4/K1ABC RRR`, `RR73` or `73`, the 12-bit hash of
    /// `call1` left to the signal when `call1` is not given. In the report of type 1 it is sent
    /// as a hash: `call1 <PJ4/K1ABC> ???` locks the 61 bits of the two callsigns and the type.
    /// Type 4 has no grid code of `RR73` ([`grid_rr73`](Self::grid_rr73)). Without the switch
    /// such a `call2` is not locked. Default: off.
    pub nonstandard: bool,
}

impl ApHint {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn with_call1(mut self, call: &str) -> Self {
        self.call1 = Some(call.to_string());
        self
    }
    pub fn with_call2(mut self, call: &str) -> Self {
        self.call2 = Some(call.to_string());
        self
    }
    pub fn with_grid(mut self, grid: &str) -> Self {
        self.grid = Some(grid.to_string());
        self
    }
    pub fn with_report(mut self, rpt: &str) -> Self {
        self.report = Some(rpt.to_string());
        self
    }
    pub fn with_allow(mut self, allow: ApPassMask) -> Self {
        self.allow = allow;
        self
    }
    /// Set [`grid_rr73`](Self::grid_rr73).
    pub fn with_grid_rr73(mut self, on: bool) -> Self {
        self.grid_rr73 = on;
        self
    }
    pub fn with_cq(mut self, token: &str) -> Self {
        self.cq = Some(token.to_string());
        self
    }
    pub fn with_his_grid(mut self, grid: &str) -> Self {
        self.his_grid = Some(grid.to_string());
        self
    }
    /// Set [`look_past`](Self::look_past).
    pub fn with_look_past(mut self, most: u32) -> Self {
        self.look_past = Some(most);
        self
    }
    /// Set [`dx_search`](Self::dx_search).
    pub fn with_dx_search(mut self, on: bool) -> Self {
        self.dx_search = on;
        self
    }
    /// Set [`dx_grid`](Self::dx_grid).
    pub fn with_dx_grid(mut self, grid: &str) -> Self {
        self.dx_grid = Some(grid.to_string());
        self
    }
    /// Set [`nonstandard`](Self::nonstandard).
    pub fn with_nonstandard(mut self, on: bool) -> Self {
        self.nonstandard = on;
        self
    }

    /// AP off: a hint that allows no pass and locks nothing.
    pub fn off() -> Self {
        Self::default().with_allow(ApPassMask::NONE)
    }

    /// The blind-CQ hypothesis this hint allows, if any: a hint-less decode
    /// (`None`) has always tried plain `CQ`; a hint says which token, or
    /// that it may not.
    pub fn blind_cq(hint: Option<&ApHint>) -> Option<ApHint> {
        let token = match hint {
            None => "CQ",
            Some(h) if h.allow.allows(12) => h.cq.as_deref().unwrap_or("CQ"),
            Some(_) => return None,
        };
        Some(ApHint::new().with_call1(token))
    }

    /// True if any AP field is populated.
    pub fn has_info(&self) -> bool {
        self.call1.is_some() || self.call2.is_some()
    }

    /// Build the `(mask, bit_values)` bit vectors of length `n_codeword` for
    /// a downstream FEC codec. Bits 0–76 (the message payload) are populated
    /// from the hint fields; bits 77..N are left unmasked.
    ///
    /// `mask[i] == 1` means bit `i` is AP-locked; `values[i]` is the target
    /// bit value (0 or 1). The FEC codec clamps its LLR at these positions
    /// to `±apmag` accordingly.
    pub fn build_bits(&self, n_codeword: usize) -> (Vec<u8>, Vec<u8>) {
        if self.nonstandard
            && let Some(call2) = self.call2.as_deref()
            && pack28(call2).is_none()
        {
            return self.nonstandard_bits(call2, n_codeword);
        }
        let mut mask = vec![0u8; n_codeword];
        let mut values = vec![0u8; n_codeword];

        // Write 28-bit packed call + 1-bit flag (=0) starting at `start`.
        let mut set_call_bits = |call: &str, start: usize| {
            if let Some(n28) = pack28(call) {
                for i in 0..28 {
                    let bit = ((n28 >> (27 - i)) & 1) as u8;
                    mask[start + i] = 1;
                    values[start + i] = bit;
                }
                // Flag bit (ipa/ipb) = 0 for standard calls.
                mask[start + 28] = 1;
                values[start + 28] = 0;
            }
        };

        if let Some(ref c1) = self.call1 {
            set_call_bits(c1, 0);
        }
        if let Some(ref c2) = self.call2 {
            set_call_bits(c2, 29);
        }

        // Bits 58–73: grid or response field (15-bit value + 1-bit ir flag).
        if let Some(ref grid) = self.grid
            && let Some(igrid) = pack_grid4(grid)
        {
            mask[58] = 1;
            values[58] = 0; // ir=0
            for i in 0..15 {
                let bit = ((igrid >> (14 - i)) & 1) as u8;
                mask[59 + i] = 1;
                values[59 + i] = bit;
            }
        }
        if let Some(ref rpt) = self.report {
            // RRR / RR73 / 73 are `MAXGRID4 + 2` / `+ 3` / `+ 4`. Since WSJT-X
            // v3.3.0-beta3 (2c1b22b6c) that is what `pack77` sends for a non-CQ
            // message, and what `ft8b.f90` `mrr73` and `q65_ap.f90` `mrr73`
            // (`PACK77_TYPE1_RR73_TAIL`) lock, and what the iaptype-6 `apbits` of
            // `fst4_decode.f90` and `ft4_decode.f90` (a packed `MyCall HisCall
            // RR73`) lock. FT4's own `mrr73` data table is unused upstream.
            // Up to 3.2 RR73 went out as the grid RR73 (32373); #464 locked that,
            // and before it this locked `MAXGRID4 + 3` for a pattern nobody sent.
            let igrid_val: Option<u32> = match rpt.as_str() {
                "RRR" => Some(32_400 + 2),
                "RR73" => Some(32_400 + 3),
                "73" => Some(32_400 + 4),
                _ => None,
            };
            if let Some(igrid) = igrid_val {
                mask[58] = 1;
                values[58] = 0;
                for i in 0..15 {
                    let bit = ((igrid >> (14 - i)) & 1) as u8;
                    mask[59 + i] = 1;
                    values[59 + i] = bit;
                }
            }
        }

        // Lock message type i3 = 001 (Type 1 standard) when any call known.
        if self.has_info() {
            mask[74] = 1;
            values[74] = 0;
            mask[75] = 1;
            values[75] = 0;
            mask[76] = 1;
            values[76] = 1;
        }

        (mask, values)
    }

    /// [`build_bits`](Self::build_bits) of a `call2` that is not a standard callsign
    /// ([`nonstandard`](Self::nonstandard)): the hypothesis written as WSJT-X writes it, packed
    /// as its packer packs it, and the fields of it that are known locked. A callsign the
    /// hypothesis leaves to the signal is written as another, whose bits are not locked.
    fn nonstandard_bits(&self, call2: &str, n_codeword: usize) -> (Vec<u8>, Vec<u8>) {
        const ANY: &str = "K1ABC";
        let mut mask = vec![0u8; n_codeword];
        let mut values = vec![0u8; n_codeword];
        let call1 = self.call1.as_deref().filter(|c| !c.is_empty());
        let ending = self
            .report
            .as_deref()
            .filter(|r| matches!(*r, "RRR" | "RR73" | "73"));
        let grid = self.grid.as_deref().filter(|g| pack_grid4(g).is_some());
        let grid_rr73 = ending.is_none() && grid == Some("RR73");
        let mut known: Vec<core::ops::Range<usize>> = Vec::with_capacity(4);
        // The message type is known whatever else is not.
        known.push(74..77);
        let text = if is_standard_callsign(call2) {
            // `/R` or `/P`: the fields of type 1 or 2, as a standard `call2` has them.
            known.push(29..58);
            if call1.is_some() {
                known.push(0..29);
            }
            let tail = ending.or(grid);
            if tail.is_some() {
                known.push(58..74);
            }
            format!("{} {call2} {}", call1.unwrap_or(ANY), tail.unwrap_or(""))
        } else {
            match (call1, ending) {
                // `h12 c58 iflip nrpt icq`: the hash first is the callsign's own.
                (Some("CQ"), _) => {
                    known.push(0..74);
                    format!("CQ {call2}")
                }
                (call1, Some(ending)) => {
                    known.push(12..74);
                    if call1.is_some() {
                        known.push(0..12);
                    }
                    format!("<{}> {call2} {ending}", call1.unwrap_or(ANY))
                }
                // `c28 p1 c28 p1 R1 g15`: both callsigns, the exchange left to the signal.
                (Some(call1), None) if !grid_rr73 => {
                    known.push(0..58);
                    format!("{call1} <{call2}>")
                }
                _ => return (mask, values),
            }
        };
        let options = Pack77Options::new().grid_rr73(grid_rr73);
        let Ok(packed) = pack77_message(text.trim_end(), &options) else {
            return (mask, values);
        };
        for i in known.into_iter().flatten() {
            mask[i] = 1;
            values[i] = packed.bits[i];
        }
        (mask, values)
    }

    /// Number of AP-locked message bits (informational; callers use it to
    /// scale per-pass confidence thresholds).
    pub fn locked_bits(&self, n_codeword: usize) -> usize {
        let (mask, _) = self.build_bits(n_codeword);
        mask.iter().filter(|&&m| m != 0).count()
    }
}

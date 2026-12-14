# This fork

Branch `cyberdev` is [jl1nie/mfsk-core](https://github.com/jl1nie/mfsk-core) (GPL-3.0-only)
with the changes listed here on top. `main` follows the original's `main` and has none of them.

Rules of the branch:

- A change is off until a parameter asks for it: a caller that does not know of it gets the
  original's behaviour, bit for bit.
- A ported algorithm names the WSJT-X or JTDX file it comes from.
- The original's files of record (`CHANGELOG.md`, `docs/reference/`) are left as they are, so
  that its changes merge without conflicts; what the branch adds is described in this file and
  in the rustdoc of each switch.

## Changes

### `RR73` in both codes (`grid_rr73`)

WSJT-X up to 3.2, and the programs built on its code, send the `RR73` that ends a standard
message as the grid square RR73 (32373 in the 15-bit field): the packer tests the tail for a
grid first (`v3.2.0-rc1:lib/77bit/packjt77_grammar.f90:852-860`). From v3.3.0-beta3 it sends
the acknowledgment `MAXGRID4 + 3` (32403), and that is the one code the original packs, locks
a priori and lists. Every decoder prints `RR73` for both; what guesses a message before
decoding it knows only its own code.

| Switch | What it adds |
|---|---|
| `msg::wsjt77::Pack77Options::grid_rr73`, `encoder::EncodeOptions::grid_rr73` | pack and send the grid form (FT8, FT4, FST4) |
| `msg::ap::ApHint::grid_rr73` | a-priori pass 13, right after pass 10 and only where 10 is allowed: both calls and RR73 as the grid, what `iaptype` 6 locks in v3.2.0-rc1 (`mrr73`, `ft8b.f90:47` and `fst4_decode.f90:79`; the packed `MyCall HisCall RR73` of `ft4_decode.f90:163-166`) |
| `DecodeRequest::<Ft8>::grid_rr73` | one message more in the a7 and a8 lists: message 3 (`ft8_a7.f90:292`, `:401`) as `genft8` packs it in v3.2.0-rc1 |
| `decoder::Ft8Extras::grid_rr73`, `Ft4Extras::grid_rr73`, `Fst4Extras::grid_rr73` | the decoder's switch: pass 13 and, in FT8, the lists as well |

### The a7 list from the caller (`a7_list`)

`ft8_decode.f90:84-98` keeps the decodes of the cycle before in a table that moves once a
period (`msg0(:,jseq,0)`), and every decode of the period reads it. The decoder's own list
(`Ft8Extras::a7`) is the decodes of period `n - 2` and is dropped by the first decode that
follows it: a period decoded twice, such as a first decode stopped by its budget and a full
one after it, has the list once.

| Switch | What it adds |
|---|---|
| `decoder::Ft8Extras::a7_list` | `Some(list)`: a7 looks in the caller's list, in every decode it is set for, whatever `a7` and the period say. The caller also chooses what the list holds, such as what further decodes of that period's audio found |

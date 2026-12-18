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

### The last symbols of a late signal (`audio_end`)

`ft8b.f90` and `sync8d.f90` read `NP2=2812` samples of the 200 Hz baseband, 14.06 s of the
period: a symbol that reaches past it counts for nothing. That is where WSJT-X's own audio
is sure to have got to when it decodes (49 half-symbols, 14.11 s). A signal that starts
later than +0.92 s is decoded without the end of its closing Costas array, and one later
than +2.04 s without its last message symbols as well, whatever the period holds after
14.06 s: a recording holds 15 s, and a period decoded at 14.4 s holds that much. The original
took the bound in 0.18.0 (#780), to decode as `jt9` does; before that it read the buffer's
3200 samples, padding included.

A caller that says where its audio ends has the baseband read up to there by the same rule:
a symbol that reaches past the end of the audio counts for nothing. The rule matters as much
as the length. On a recording that ends at 14.36 s, a signal at DT +1.48 s and -16 dB under
others was decoded with the bound at 2812, 2860 and 2880 samples, and lost at 2892 and
beyond, where a symbol that lies half in the padding is read: it moves the fine sync.

Past `NP2` one more thing shows. `sync8d.f90` decides position by position which Costas
symbols lie inside the window, so where the edge of the window crosses a symbol within the
+-10 samples of the search, the positions that still hold the symbol are summed over one
symbol more than the others, and the search compares unlike sums. At `NP2` WSJT-X has this
too, for a signal whose closing symbols end near 14.06 s. On the same kind of recording,
read to its end at sample 2871, a -2 dB signal at DT +2.21 s had come up at the end of the
period: its first closing Costas symbol held twice the power of its other fourteen and fits
the window 7 samples early and no later. The search put the signal there, 35 ms off, and it
was not decoded. So with `audio_end` each search of the fine sync compares its positions over
the same symbols, those that lie inside the audio at all of them
(`refine_fine::fine_sync_power_over`).

| Switch | What it adds |
|---|---|
| `DecodeRequest::<Ft8>::audio_end` | the fine sync and the symbol spectra of a candidate, and those of a7, read `samples / 60` baseband samples in place of `NP2` (a7's fine sync: in place of the whole buffer), and each search of the fine sync sums the same symbols at all of its positions |
| `decoder::Ft8Extras::audio_end` | the decoder's switch for it |

### Looking past a find the caller will not keep (`look_past`)

`ft8b.f90:286-459` tries its passes in a loop, and a find that fails one of its checks, the
bound on the hard errors among them (`nharderrors.gt.36`, `:447`), is left with `cycle`: the
next pass is tried. A caller with a stricter bound of its own, applied to the decodes it gets
back, has no such loop. The search for the candidate ended at the find the caller refuses, and
what the next LLR set or the next hypothesis would have found within the bound is lost.

With `look_past` the caller says its number with the hint. A find of the hint's hypotheses
with more hard errors is set aside, and the loop goes on as after a find that failed a check;
the first find within the number is the candidate's decode. When there is none, the find set
aside is: the candidate has the decode it has with nothing asked, the caller refuses it as it
did before, and the decoder subtracts it as it did before.

That last part was first done otherwise: a find over the number was refused outright
(`max_errors`, the commit before this one). A find refused is not a decode. It is not
subtracted, and it does not count for the passes that follow, where `ft8_decode.f90` makes
its third pass only when the second found something new. Off the air that costs more than
the search gains. Measured on 477 decodes of periods of 15, 20, 40 and 80 m, each told a QSO
whose reply a decode told nothing finds only in a later, slower pass over the period, and
against the bound applied by the caller to what it gets back:

| | Messages more | Messages lost |
|---|---|---|
| the find over the bound refused (`max_errors`) | 23, of them 21 replies | 14: three replies and eleven signals beside a reply |
| the find over the bound set aside (`look_past`) | 21, of them 19 replies | none |

A reply found with 25 to 35 hard errors is, more often than not, the signal that is there:
its subtraction uncovers what lies under it, and three times the reply itself came out only
so, picked at the QSO frequency (a8) once a neighbour was gone. The two replies more of the
refusal are found in a later pass, where the find set aside has by then been subtracted.

Measured in `tests/ft8_ap_look_past.rs` on sixty synthetic slots, `W9XYZ K1ABC RR73` at -22
to -24 dB with both callsigns known: the message is found in 36, seven times with 26 to 31
hard errors. A bound of 24 applied to the results keeps 29. Looked past, five of the seven
are found by the same hypothesis on a later LLR set, with 14 to 24 hard errors, and the
other two stand as they were found: 34 within the bound.

| Switch | What it adds |
|---|---|
| `msg::ap::ApHint::look_past` (`with_look_past`) | `Some(n)`: a find under one of the hint's hypotheses (passes 5 to 11 and 13) with more than `n` hard errors is set aside and the loop goes on; it is the candidate's decode if no find with `n` or fewer follows. The blind `CQ` (pass 12) is never looked past. FT8's ladder (`ft8b.f90`); the generic pipeline of FT4 and FST4 does not read it |

### A budget for the list decoders (`list_budget`)

`ft8_decode.f90` has no budget: a7 looks for every message of its table and a8 follows it,
whatever the time. Here a decode has one (`SlotInput::budget`), asked before each candidate,
and the a7 and a8 tail did not ask it. After candidates the budget had cut short, the
candidates in hand were finished and then the whole a7 list was read: some tens of messages on
a busy band, each a fine sync and a set of symbol spectra.

Measured on 60 consecutive periods of a busy 20 m band, one thread, with a deadline the
candidates do not meet (0.4 s on a fast core, 0.9 s on a slow one):

| What is asked | Fast core | Slow core |
|---|---|---|
| the candidates ask the deadline, the lists nothing, as before: the decode returns after the deadline by | 17 ms on average, 27 ms at most | 27 ms, 47 ms |
| the lists ask it too: after the deadline by | 5 ms, 9 ms | 8 ms, 19 ms |
| and the 60 decodes have of their messages | 1893 of 2050 | 1914 of 2079 |
| the candidates are stopped 50 ms before the deadline, the lists at it: the decode returns before the deadline by | 33 ms on average, 21 ms at the least | 23 ms, 6 ms |
| and the 60 decodes have of their messages | 2023 and 2024 of 2060 and 2068 | 2053 of 2068 |

The plain cure, the lists asking the check the candidates ask, brings the decode back as soon
as the candidates in hand are done, and costs what the lists would have found: a stopped
decode reads no list at all. And the list is the cheap part. Its dozen milliseconds gave 157
messages on those 60 periods, where the last 50 ms of the candidates gave 40. So the lists
take a budget of their own. A caller with a deadline gives the candidates a check that says no
a little before it, and the lists one that says no at it: the candidates in hand are finished
and the list is read in the time left, and the decode is back by the deadline.

| Switch | What it adds |
|---|---|
| `decoder::SlotInput::list_budget` | a check asked before each message of the a7 list and before a8; once it says no nothing more of the lists is looked for, and the result says a budget ran out (`BudgetReport::exhausted`). The same check as `budget` holds the whole decode to the one budget. `None`, the default: the lists ask nothing, as before |
| `DecodeRequest::<Ft8>::list_budget` | the same on a request |

### WSJT-X's decode quality (`quality`)

`ft8_decoded`, `ft4_decoded` and `fst4_decoded` put `?` after a decode that took something as
known when its `qual` is under 0.17 (`decoder_callbacks.f90:464-467`, `:547-550`, `:605-608`:
`nap /= 0` and `qual < 0.17`), and WSJT-X keeps a decode so marked from PSK Reporter. The
figure is `1 - (nharderrors + dmin) / 60` for an a-priori pass (`ft8_decode.f90:233`,
`ft4_decode.f90:452`), `dmin` being the sum of `|llr|` over the bits of the codeword that the
LLRs it was found on disagree with (`decode174_91.f90:82-85`, `:139-144`); a constant for the
list decoders and for FST4. A decode here carried its hard errors and not `dmin`, so a caller
could not tell the decodes WSJT-X marks from the ones it does not.

Against `jt9`: on ft8_lib's 22 recordings `jt9 -8 -d 3` of WSJT-X v3.3.0-beta6 prints `a1`
after eleven decodes and `?` before three of them (`tests/fixtures/ft8_lib_jt9_beta6.tsv`).
This decoder makes ten of the eleven by the same hypothesis, and their figures are 0.077,
0.1665 and 0.1678 for the three `jt9` marks and 0.1703 to 0.50 for the seven it does not
(`tests/decode_quality.rs`; the eleventh it reads with nothing assumed).

FT4's figure is that of the LLR set the find was made on. `ft4_decode.f90` makes its
a-priori passes on `llrc` alone and the rung here tries every set of the ladder, so a find
made on another set carries another figure than `jt9` prints. On 200 off-air periods of FT4,
of the seven `a1` decodes this decoder and `jt9` 3.0.2 both make, none marked by `jt9`, five
are over the limit here and two under it (0.12 and 0.15).

| Field | What it holds |
|---|---|
| `engine::frame::DecodeResult::quality` | `Some(qual)` for a find of an a-priori pass of FT8's ladder (`ft8b.f90`) and of FT4's rung; `Some(0.0)` for one of FST4's (`fst4_decode.f90:624`, a constant); `Some(1.0)` for a7 (`ft8_decode.f90:278`); `Some(1.0)` for a8, `Some(0.16)` where `plog < -147` (`:301-302`). `None` for a decode with nothing taken as known, and for the cells flow's a-priori rung. Nothing else of a decode changes |

### The SNR of a narrow decode (`baseline_band`)

`sync8.f90:45` fits the noise baseline over the decode band
(`get_spectrum_baseline(dd,nfa,nfb,sbase)`), and `ft8b.f90:479` measures a decode's SNR,
`xsnr2`, against the fit at the signal's frequency. Searched over the passband, that is the
passband's noise. Decoding a period again where the operator listens, WSJT-X searches 20 Hz
either side of the QSO frequency (`nagain`, `ft8_decode.f90:165-169`), and 40 Hz hold little
but the signal that is looked for: the fit sits at the signal's own level. WSJT-X reports its
other estimate in that case, `xsnr`, the signal's tones against the tone four away
(`ft8b.f90:468-485`), which is not on the scale of the reports of an ordinary decode, and
judges by it whether the decode is a likely false one (`nsync <= 10` and under -25 dB,
`:486`). This decoder has `xsnr2` alone, so a narrow decode reported, and judged, a signal
against itself.

A synthetic signal in white noise (`tests/ft8_baseline_band.rs`), the SNR reported for it:

| Sent at | Decoded over 100-3000 Hz | Over 40 Hz | Over 40 Hz, the baseline of 100-3000 Hz |
|---|---|---|---|
| -16 dB | -16.8 | -21.0 | -16.8 |
| -8 dB | -8.3 | -17.2 | -8.3 |
| +2 dB | +1.9 | -16.2 | +1.9 |

With the band of the baseline named apart from the band that is searched, the narrow decode
measures against the noise of the band named: the report an ordinary decode of that band
gives the signal, and the same judgment of what is likely false. It is not WSJT-X's `xsnr`,
which answers the same need with a cruder figure.

| Switch | What it does |
|---|---|
| `DecodeRequest::<Ft8>::baseline_band(low_hz, high_hz)` | the baseline of the request's decoders (the single pass and the SIC passes) is fitted over this band in place of the decode band. Not set, the default: the decode band, as WSJT-X |
| `decoder::Ft8Extras::baseline_band` | the same on a `Decoder`, beside a narrow `DecodeParams::band_hz` |

### The receiver's gain at the start of a period (`engine::rx_gain`)

A receiver whose AGC follows the band raises its gain when the stations of a period stop,
and holds it raised until those of the next one come up. In off-air recordings of such a
receiver the first 0.6 s of a period stand over the rest of it: by 10.5 dB at the median
over 362 periods of a busy 20 m band (6.8 dB at the tenth of them, 14.7 dB at the
ninetieth), by 13.5 dB over 68 periods of 40 m, and by 0.4 dB over 268 periods of a 15 m
band too weak to bring the AGC off its highest gain. The gain falls between 0.64 s and
0.9 s, and the stations of those recordings start at 0.69 s at the median: the first Costas
symbol of a signal that is on time lies across the fall, and an early signal has several
symbols in the raised noise. Everything that sums over the period weighs that stretch by its
level.

JTDX has "AGCc" for this (`lib/agccft8.f90`, called from `lib/decoder.f90:143` when `nagcc`
is set): the median over the decode band of the root of the spectrum, in each of the first
ten and the last ten 80 ms steps of the period; each of those steps is divided by its own
median, unless the largest is under 1.26 of the smallest, and the audio past 14.3 s is
zeroed. `lib/sync8.f90:73` then normalises its Costas metric symbol by symbol. For FT4
(`lib/ft4/agccft4.f90`, `lib/decoder.f90:2329`) the first 8192 samples of the period and
the last 8192 are each divided by the median of the root of their own spectrum. The level
it divides by is on an absolute scale (`fac1`), right for one audio level, and on a busy
band the median of the passband is its signals as much as its noise. At the level of the
recordings measured here it lowers the first 0.6 s of an FT8 period by 12.9 dB at the
median, where the noise stands 10.5 dB up, and what follows 13.5 s by 7.6 dB, where the
noise between the stations has dropped 3 to 4 dB and the gain has hardly begun to rise; in
FT4 it lowers both ends by 13 dB, where the start stands 1.9 dB up.

The module keeps the idea and changes the measurement. The gain of a step is measured
against the middle of the same period, and only where the period has no signal: in the
fifth of the passband's bins that are quietest over the middle, where what is left is the
receiver's noise times its gain. The fifteen steps of the start (1.2 s) are fitted with the
monotone sequence nearest to them, falling or rising, which takes the scatter of an 80 ms
measurement out; the audio is divided by the fit, the gain between the centres of two steps
read off the line through them. A step in which the sound card dropped samples is not
measured, and takes its value from its neighbours. No sample is moved by more than 20 dB.

Measured on recordings of one receiver with its AGC on, each series decoded by a caller that
keeps one decoder over its consecutive periods (unique messages, of the first full-depth
decode and of every pass together):

| Recordings | As recorded | The start evened out |
|---|---|---|
| 20 m, FT8, 362 periods | 15 920 and 16 524 | 16 190 and 16 771 |
| 40 m, 38 | 1685 and 1749 | 1708 and 1773 |
| 80 m, 32 | 561 and 566 | 561 and 566 |
| 40 m, another day, 68 | 3453 and 3582 | 3483 and 3622 |
| 15 m, 268, the AGC at rest | 3679 and 3779 | 3693 and 3787 |
| 20 m, FT4, 200 | 1264 and 1294 | 1299 and 1321 |
| 20 m of another receiver, 38 | 1102 and 1132 | 1101 and 1131 |

On the 20 m series, 161 messages are no longer found and 408 are new, most of them under
-12 dB; 96 % of the new ones are from stations the series as recorded has in another period,
as 99 % of all its messages are. JTDX's levelling alone, done to the audio to the letter
ahead of this decoder (without `sync8.f90`'s change of metric, which this decoder has not),
gives 16 024 and 16 601 on the 20 m series (`agccft8.f90`) and 1253 and 1283 on the FT4
series (`agccft4.f90`).

Only the start is evened out. After the last stations stop the gain holds for some 0.6 s
before it rises, and by 14.06 s, where the recordings of the 20 m series end, it has hardly
moved: with the end evened out as the start is, that series gives 16 174 and 16 750. The
68 periods of 40 m run to 14.36 s, where the gain stands 10 dB up; they give 3501 and 3626
so, against 3483 and 3624 with the start alone in the same probe, which is no difference
such a series can show.

False decodes, counted by the same caller on versions of the recordings that hold no signal
(reversed in time, mirrored in frequency, and both): 30 as recorded and 38 evened out in
the 1086 versions of the 20 m series, the 30 among the 38; seven of the eight more are in
the mirrored version, where the band's signals keep their timing and none of them can be
decoded. In the 1932 versions of the other six series there are 25 either way, 24 of them
the same. In the recordings themselves the messages that come and go with the levelling
were looked through for the plainly false, senders heard in no other period: 17 of those
go and 13 come.

| Function | What it does |
|---|---|
| `engine::rx_gain::start_gain_db(audio, middle_s)` | the gain of the first fifteen 80 ms steps against the middle of the period, dB, fitted; `None` when the audio does not reach the end of the middle |
| `engine::rx_gain::level_start(audio, middle_s)` | divides the first 1.16 s of the audio by it and returns it |
| `engine::rx_gain::MIDDLE_FT8`, `MIDDLE_FT4` | where the stations of a period are all on the air: 2 to 12 s, and 2 to 4.9 s |

No decoder calls them, so nothing changes for a caller that does not: one that wants the
start evened out does it to a period's audio before it hands the period over, FT4's as
FT8's.

### JTDX's coarse search: the cells and the symbols of a `CQ` (`search_cells`, `search_cq`)

JTDX's `sync8.f90` (2.2.159) searches as WSJT-X's does, over the same 1920-sample spectra, the
same carriers and lags, the same two channels, and changes four things in it. Two of them are
taken, each behind its own switch.

**The cells, pass by pass** (`lib/sync8.f90:20-63`). WSJT-X scores the Costas arrays on the
power of each bin in every pass of a decode that subtracts. JTDX changes what a cell holds from
pass to pass: the magnitude in passes 1, 4 and 7, the power in 2, 5 and 8, and `|re| + |im|` in
3, 6 and 9. The magnitude and `|re| + |im|` grow with the amplitude where the power grows with its
square, so in those passes a strong tone among the bins the metric takes for a signal's noise
weighs less against the signal, and each pass ranks what the passes before it left by another
figure.

**The symbols of a `CQ`** (`lib/sync8.f90:135-152`). A standard message starts with its first
callsign, 28 bits, and a plain `CQ` puts 2 there: the nine symbols after the first Costas array
carry 27 of those bits, tone 0 in the first eight and tone 1 in the ninth. JTDX takes them as
known. For each carrier and lag it scores the Costas arrays alone and the Costas arrays with
those nine symbols, over the three arrays and over the last two, and keeps the best of the four
(`syncf`, `syncs`). JTDX measures a symbol's noise over the 17 bins from the carrier up less
the bin past the tone; here each of the four figures is WSJT-X's, the tones against the other
six of the seven Costas tones, `t / ((t0 - t) / 6)`, with the nine symbols' tones and their seven
bins added to `t` and `t0`. With JTDX's noise the search found fewer messages (below).

Measured on off-air recordings of FT8 cut into quarter hours, each quarter decoded by a caller
that keeps one decoder over its consecutive periods (unique messages, of every pass together):

| Recordings | WSJT-X's search | JTDX's cells | and the symbols of a `CQ` |
|---|---|---|---|
| 20 m, 362 periods | 16 470 | 16 574 | 16 599 |
| 15 m, 268 | 3763 | 3762 | 3765 |
| 40 m, 38 | 1749 | 1767 | 1770 |
| 80 m, 32 | 566 | 566 | 569 |
| 40 m, another day, 68 | 3582 | 3596 | 3606 |
| 20 m of another receiver, 38 | 1132 | 1137 | 1136 |
| all | 27 262 | 27 402 | 27 445 |

Against WSJT-X's search 264 messages are new and 81 are no longer found, both weak (-18 and
-19 dB at the median), 45 % and 43 % of them a `CQ`; 94 % of the new ones are from stations the
recordings have in another period, as 83 % of the lost ones are. The symbols of a `CQ` alone,
over JTDX's cells: 93 new, 59 % of them a `CQ`, and 50 lost.

False decodes, counted by the same caller on versions of the recordings that hold no signal
(reversed in time, mirrored in frequency, and both; 2418 versions): 55 with WSJT-X's search, 56
with JTDX's cells and 56 with the symbols of a `CQ` as well, 47 of them among the 55. Of the
nine that are new, five carry a callsign whose country does not hold their square or a callsign
of no country, the three `CQ`s among them, and four are messages of other kinds than a QSO's:
telemetry, a DXpedition's, a roger with a square and an RTTY contest's exchange.

What else JTDX changes was measured on the first quarter hour of each of the six series, against
the search with JTDX's cells alone or with neither, and is not taken:

| What else JTDX does | Messages | False decodes |
|---|---|---|
| the frame: the first and the last of the 1920 samples raised by 1.9, and 201 samples tapered to nothing either side (`sync8.f90:24-28`, `cwfilter.f90:65-69`), against WSJT-X's search | -18 | -3 |
| the noise of the metric: the 17 bins from the carrier up less the bin past the tone (`sync8.f90:116-155`), against WSJT-X's search | -43 | +3 |
| that noise and the nine symbols of a `CQ` (`sync8.f90:135-152`), against WSJT-X's search | -60 | +3 |
| the metric of the branch JTDX takes under its AGCc (`sync8.f90:73-113`), each symbol's tone against the others on its own, averaged, against JTDX's cells alone | +28 | +11 |
| the same with the nine symbols of a `CQ` from the second pass on | +31 | +11 |
| a lower threshold in the magnitude and `\|re\| + \|im\|` passes, 1.14 for 1.3, against JTDX's cells alone | +37 | +12 |

On the same quarter hours the symbols of a `CQ` on WSJT-X's figure gave +14 messages and +2
false decodes against WSJT-X's search, and +19 and +1 over JTDX's cells; over all the quarter
hours, +43 and none (above). These measurements were made with a probe that read the samples
unrounded in the power passes too; here those passes keep WSJT-X's spectrogram bit for bit, which
moved one message of the first quarter hours from the plain decode to a7 and gave two more
messages over the whole of 20 m.

| Switch | What it does |
|---|---|
| `DecodeRequest::<Ft8>::search_cells(cells)` | the cells of the coarse search of the request's decoders (the single pass and the SIC passes; each checkpoint of `sic_early` counts its passes from the first): `SearchCells::ByPass`, JTDX's, or `SearchCells::Power`, WSJT-X's and the default |
| `DecodeRequest::<Ft8>::search_cq(on)` | the request's coarse search counts the symbols of a `CQ`; off by default |
| `decoder::Ft8Extras::search_cells`, `search_cq` | the same on a `Decoder` |
| `engine::search_cells::SearchCells` | the choice of cells |

The sniper and the block decoders search as WSJT-X whatever is set.

### A message sent again, tried as it was (`list_repeat`)

A station that was decoded one cycle earlier and is not decoded now has most often sent the
same message again, and a7 is a poor judge of that. `ft8_a7d` builds the 206 messages the pair
could send, takes the nearest to the signal and asks that the best of the other 205 lie 1.3
times further (`ft8_a7.f90:372`). The nearest is always some message, so what is tested is how
alone it stands, and a repeat a little under the noise fails that as a wrong guess does. And
some messages have no list: `ft8_a7_save` keeps none with a `/` or a hashed callsign
(`ft8_a7.f90:36`), and a directed CQ is stored as `CQ DX Call_2` (`:50-51`) and then read as
the pair `CQ` and `DX` (`ft8_decode.f90:260-262`), whose messages nobody sends.

JTDX has decoders for this case (`lib/ft8sd1.f90` and `lib/ft8sd.f90` of JTDX 2.2.159): the
message of the cycle before is tried as it is, by counting how many of the strongest tones
are its own against thresholds chosen by the kind of message. The idea is taken; the test is
another one.

**The test.** The codeword of the message is laid against the bit metrics of the signal a7
finds at the entry's place, the 97 check bits (CRC and parity) apart from the 77 message
bits. The code is linear and its generator dense: another message, be it the pair's next one
with the report changed by one, has about half of the check bits different, so the check bits
tell the message from every other one. The message bits, most of which the messages of one
pair share, tell that the pair's signal is there at all. Each part gives a figure: the sum of
its bits' metrics, each with the sign the codeword gives the bit, over the root of the sum of
their squares. For a codeword that has nothing to do with the signal the figure is about a
standard normal number whatever the metrics are, so a bound is a chance, the same for a
strong signal and a weak one: a wrong message passes a check figure of 3.75 about once in ten
thousand tries. The repeat is taken when both figures reach their bounds. It is tried before
the list, and the list is read where it fails. With the bounds 3.75 and 2.0 of the tables
below, 28 of the repeats taken are messages the list picks too, but with more wrong bits than
a careful caller takes from the list; and in the 26 entries where the repeat passes while the
list's nearest message is another one, no decode contradicts the repeat.

**How false repeats are counted.** A recording that holds no signal cannot count them: the
test is made only where the cycle before had a decode. So each entry is also tried with 48
decoys, its own message with the 16 bits of its tail (the report or the square) replaced by
random ones, and the share of an entry's decoys that pass, summed over the entries, is the
number of false repeats to expect. Where the count can be checked it holds: with looser
tests, the repeats that a decode of the same sender in that period contradicts were 35 where
the decoys said 37.4, 111 for 120.7 and 6 for 6.2. Nearly all of what is to be expected is
where the pair's own signal is there with another message: the message bits then agree by
themselves, and the check figure alone stands in the way.

Measured on off-air recordings of FT8, 362 consecutive periods of 20 m and 268 of 15 m,
decoded by a caller that keeps one decoder over the periods and gives a7 its list
(`a7_list`). In the decode that reads the list a7 looked at 7822 messages of the cycle
before, 2245 of them with no list of their own (1921 with a hashed callsign, 103 with a `/`
and 221 directed CQs); 5642 were messages the caller did not otherwise have in the period,
1273 of them with no list. A new message is counted as borne out when WSJT-X 3.0.2 or JTDX
2.2.159 has it in that period too, and as contradicted when any of the decoders has another
message of its sender there.

| The metrics the figures are taken on | New messages, at bounds that let 0.2 false repeats through |
|---|---|
| `llra`, single symbols | 208 |
| `llrb`, pairs of symbols | 199 |
| `llrc`, triples | 174 |
| `llrd`, single symbols with each bit's difference over the larger of its two tones (`bmetd`, `ft8b.f90`) | 284 |
| a pass in any of the four | 280 |

`llrd` is bounded bit by bit, so the few symbols a fade or a neighbour makes strong do not
outweigh the rest. On it:

| Bounds: check, message | New messages | Borne out | Contradicted | False repeats to expect |
|---|---|---|---|---|
| 3.5, 2.0 | 273 | 127 | 0 | 0.27 |
| 3.75, 2.0 | 247 | 112 | 0 | 0.12 |
| 3.875, 2.0 | 235 | 108 | 0 | 0.06 |
| 4.0, 2.0 | 213 | 99 | 0 | 0.04 |
| 3.75, 1.0 | 277 | 126 | 1 | 0.19 |
| 3.75, none | 309 | 142 | 1 | 0.42 |

Of the 247 at 3.75 and 2.0, 118 are messages a7 has no list for: 79 with a hashed callsign,
12 with a `/` and 27 directed CQs. Against decodes that owe nothing to the cycle before (JTDX
with its hint decoders off, WSJT-X without its a7): 19 of the 247 are borne out and none
contradicted, where of the 5395 the test refuses 38 are borne out and 795 contradicted. The
message bound is what refuses the one contradicted repeat: its check bits fit, and the nine
symbols after the first Costas array, the first callsign, do not.

The test was also put to the other messages of the list (a report, `RRR`, `RR73`, `73`, the
square), at 4.0 and 2.0: 16 new messages, 11 borne out and one contradicted. It is not made:
the list's own test stays for them.

**What a caller gets.** A caller that keeps one decoder over the periods, gives a7 its list
and takes a repeat without the limit on wrong bits it puts on the list's other decodes was
run on 806 periods of FT8 from six off-air series on four bands, decoded in pieces of a
quarter of an hour: 27 543 different messages without `list_repeat` and 27 921 with the
bounds 3.75 and 2.0, which is 378 more (1.4 %), and 470 more (1.8 %) in the decode it makes
before its reply deadline. Of the 334 new messages in the two series the other decoders were
run on, 144 are borne out and none is contradicted. In one of the 806 periods the repeat
stands where the list read another message of the same station before. The list's pick there
has 52 wrong bits and a check figure of 2.76, the message of the cycle before a check figure
of 5.65; and that period decoded alone, with the two callsigns taken as known and nothing
else (the a-priori pass a3, which finds the rest of the message itself), gives the message
of the cycle before: the list's pick was a false decode, and the repeat took its place. The
decode before the deadline takes as long as before: on 38 periods of a busy band 0.53 to
0.61 s a period without and 0.54 to 0.61 s with. In the 2418 versions of those periods that
hold no signal (each period reversed in time, mirrored in frequency around 1600 Hz, and
both, put in the place of the period in its series, so that a7 comes to it with the real
list of the cycle before) the caller has the same 56 false decodes with and without.

One decode of those versions is not among the 56 and is not a false one. A period mirrored
around 1600 Hz is not free of the signal of a station that stands at 1600 Hz: the image of a
station at 1602 to 1652 Hz lies at 1548 to 1598 Hz, against the station's own place. The
lower the tone the station sends, the nearer its image is to that place and the more of it
leaks into the lowest tone looked for there, and the lower tones are the ones with more zeros
in their bits, so the bit metrics lean towards the station's own message. Where such a
station did send its message again, the repeat reads it from the image: one decode in the
806 periods, 15 dB under the station's own signal, and gone with the axis of the mirror moved
by 5, 10 or 50 Hz.

| Switch | What it adds |
|---|---|
| `DecodeRequest::<Ft8>::list_repeat(bounds)` | a7 first tries each message of `previous_cycle` as it is and takes it when both figures reach `bounds`; it keeps in its table the messages `ft8_a7_save` skips (a `/`, a hashed callsign), for this alone. A decode found so has pass id `ft8::list_decode::PASS_ID_A7_REPEAT` (32), the method of an a7 decode, and its `hard_errors` counted on `llrd`. Not set by default: a7 reads the list alone |
| `decoder::Ft8Extras::a7_repeat` | the same on a `Decoder` |
| `engine::list_repeat::ListRepeat` | the two bounds |

### The search for the DX call (`dx_search`)

JTDX keeps looking for the station in DX Call while the operator is not in a QSO with it: DX
Call is filled, "Enable Tx" is off, and the station is not the one last logged
(`lenabledxcsearch`, `mainwindow.cpp:3409` of JTDX 2.2.159). Every row of its `naptypes` ends
with three hypotheses for it (`lib/ft8_mod1.f90:33-60`): `iaptype` 31, `CQ DxCall` with the
DX's grid when it is known (all 77 bits, `ft8b.f90:1076-1085`), tried across the band
(`lwidedxcsearch`, on by default), and 36 and 35, `??? DxCall RR73` and `??? DxCall 73`
(`apmask(30:77)`, `:1086-1097`), which it tries only near the QSO frequency once the operator's
own QSO is at its end (`lqsorr73`, `lqso73`, `:585-613`). Before 31 it asks the candidate's
tones whether they look like the DX call: four of the ten symbols of the call have to carry
their strongest tone where the call puts it (`ldxcsig`, `:626-635`).

Here the three go across the band together: the end of the DX's QSO with another station tells
a station that waits for it, as WSJT-Z's Pounce does, that it may call now, and the reply
deadline is what decides whether that call goes out in the next period. Before a pass of the
search is tried on a candidate, its tones are asked the same question as in JTDX, of every data
symbol the pass locks entirely: two in five have to agree. A signal that carries another
message has each of those tones right one time in eight. Without that test, the search for the
end of a QSO made the callsign it leaves to the signal up from the noise: `BP9UQT K0QQQ 73` and
`KS6UQS K0QQQ RR73`, four false decodes in 134 periods that hold no signal, where the decoder
has five without the search. The test is made before the `CQ` with all 77 bits locked too:
without it, a period mirrored in frequency gave `CQ K0QQQ FN42` at -9 dB, and a station that
waits for that call would have called it, where the search found one `CQ` more of 19 on 15 m.

The grid of the `CQ` is a field of its own, `dx_grid`: the hint's `grid`, given with both calls
and a `freq_hint`, also makes FT8 look at the QSO frequency for the DX's messages (a8) at the
end of the decode, which a caller with a reply deadline makes apart.

Measured on 806 periods of FT8 from six off-air series on four bands, in pieces of a quarter of
an hour, each decoded in order by one decoder as a station decodes them: before the reply
deadline, then deeper. For each CQ, and each RR73 or 73 to another station, that only the
deeper decode found, the period was decoded again before the deadline by three new decoders,
the QSO frequency on the message and the operator not transmitting, where `pack28` takes the
sender's callsign (the others are in the next section). The first was told nothing; the second
had the sender as `call2` (with the grid heard from it before, if any) and looked at the QSO
frequency afterwards (a8); the third had the same and searched.

| | Only the deeper decode | Told nothing | `call2`, and the look after it | The search, and the look after it |
|---|---|---|---|---|
| `CQ` | 219 | 2 | 2 + 38 | 72 + 15 |
| The end of a QSO with another station | 90 | 0 | 0 | 34 |

The search finds before the deadline what the deeper decode would find after it: it found no
message the whole decode of the period does not have. On the same periods reversed in time,
mirrored in frequency and both, which hold no signal, a decoder that waits for a station not on
the air (`K0QQQ`, `FN42`), the operator listening, has the same false decodes with the search
as without: 47 before the deadline and 56 in all, the same ones. On the periods themselves no
message of that station is found with it or without. On the busiest of the series, 38 periods
of a crowded 20 m, the decode before the deadline of a station that waits for the DX call takes
0.54 s a period on average with the search and without it, and its slowest period 0.70 s
against 0.68 s, the two measured in turn on the same free machine.

| Switch | What it adds |
|---|---|
| `msg::ap::ApHint::dx_search` | pass 7, `CQ DxCall`, with `dx_grid` when it is given, and passes 24 and 26, `??? DxCall RR73` and `??? DxCall 73` (25 after 24 with `grid_rr73`), on every candidate the ladder reaches whose tones agree. A find has the method of an a-priori decode of its pass. Not set by default |
| `msg::ap::ApHint::dx_grid` | the DX's square for that `CQ` alone |
| `msg::ap::ApPassMask` | 32 pass ids in place of 16, so that 24 to 26 can be allowed |

### A DX call that is not a standard one (`nonstandard`)

A hint's `call2` is locked through `pack28`, which takes a standard callsign and nothing else:
a DX call with `/P` after it, a compound one (`PJ4/K1ABC`, `K1ABC/QRP`) or a special event's of
seven characters or more (`EM35UARL`) is not locked at all, and WSJT-X 3.2 takes no callsign as
known for such a station either (`ft8apset` returns when `MyCall HisCall RRR` does not pack as
type 1). JTDX has a row of `naptypes` for it (`ndxnsaptypes`, `lib/ft8_mod1.f90:54-60` of JTDX
2.2.159) and locks each message as WSJT-X sends it (`lib/ft8b.f90:1100-1202`): the report of
type 1 with the DX call as a hash, `MyCall <DxCall> ???` (`iaptype` 11, the 58 bits of the two
callsigns and the message type), and type 4 for `<MyCall> DxCall RRR`, `RR73` and `73` (12 to
14, all 77 bits), and for the search for the DX call, `CQ DxCall` (31, all 77) and `??? DxCall
RR73` and `73` (36 and 35, the bits after the 12-bit hash of the station nobody named).

Here the hypothesis is written as WSJT-X writes it, packed by the crate's own `pack77`, and the
fields of it that are known are locked; a callsign it leaves to the signal is written as
another one, whose bits stay unlocked. A callsign with `/P` is locked in the field of a
standard one, its flag set (type 2), with every hypothesis a standard callsign has, the grid
code of `RR73` included. Any other is locked as type 4 sends it in full, which has no grid code
of `RR73`. The 12 bits at the head of a type-4 `CQ` are the hash of the callsign itself: WSJT-X
sets them to zero and `save_hash_call` puts the hash there right after (`packjt77.f90`, 3.0.0),
and JTDX's `save_hash_txcall` does the same, so the `CQ` is locked whole, as JTDX locks it. A
message with `/R` is dropped outside a contest, as WSJT-X drops it (`wsjtx_quirky`), so a DX
call with `/R` gains nothing.

The validator of an a-priori find asks that the callsigns locked come back out of the callsign
fields. With no table of callsigns there, a hash reads `<...>`, so every type-4 find and every
report with the DX call hashed would be refused. With the switch, a hash field stands for a
callsign locked as a hash where every bit the hypothesis locked came back as it was locked. A
decode can return a locked bit turned over, and then the field is another hash and the callsign
beside it may be another callsign: before that condition was there, three such bits made
`PJ4/K0QQQ` of `<K1JT> PJ4/K0QQQ RRR` (all 77 bits locked) into `U23DJRAMQ` in a period that
held no signal, and the hash in the first field stood for the DX call.

Measured as the search was (the section before), on the same 806 periods. Of the replies of a
QSO that only the deeper decode found, 21 carry a callsign `pack28` does not take, as a hash or
in full in type 4. Told that QSO, as the station the reply goes to, the decode before the
deadline found one of them without the switch, a report it found with the receiving station's
callsign alone, and four with it: two `73` and an `RR73` of type 4 more. A report from a
callsign with `/P` was found as well. Of the `CQ`s and the ends of a QSO with another station
from such callsigns that only the deeper decode found, 16 and 7, the search finds 4 and 2: two
`CQ`s of a callsign that is not of the standard shape, two of a compound one, and two `73` of
type 4. On the periods without a signal, a decoder that waits for `PJ4/K0QQQ` or `K0QQQ/P`,
neither on the air, its R-report out, or that listens and searches for `PJ4/K0QQQ`, has the
same false decodes as one that cannot take either callsign as known: 47 before the deadline and
56 in all, the same ones. On the periods themselves, each decoded by new decoders told the
same, none of them finds a message of either callsign. With `PJ4/K1ABC` in DX Call, the decode
before the deadline of the busiest series takes at most 0.01 s a period more on average than
without the switch, and its slowest period 0.02 s more.

| Switch | What it adds |
|---|---|
| `msg::ap::ApHint::nonstandard` | a `call2` that `pack28` refuses is locked as WSJT-X sends it: in its field with the flag set (`/P`, `/R`), or in full in type 4 and as a hash in the report of type 1 (any other). The grid code of `RR73` (passes 13 and 25) is not tried for a callsign type 4 sends. A hash field stands for the callsign locked as a hash where every locked bit came back as it was locked. Not set by default |

### FT4's repeat (`Ft4Extras::repeat`)

FT4's decoder has no list, in WSJT-X or in JTDX, but in FT4 too a station sends its message
again until it hears what it waits for. jtdx_contest keeps the decodes of the last four periods
of each sequence (`nft4hintdepth`, `lib/ft4_mod1.f90`) and, where its search has a candidate
within 3 Hz and 0.1 s of one of them (`ft4hint_find`, `ft4hint_near`), decodes the candidate
once more with all 77 bits of that message fixed (`iaptype` 7, `lib/ft4b.f90`), taking it when
belief propagation converges or the OSD's best is that codeword. The idea is taken; the test is
the one FT8's repeat makes (`list_repeat`, above), and the place is looked for whether or not
the search has a candidate there.

**What is looked for, and where.** `Ft4Extras::repeat` gives the decoder messages of earlier
periods, such as its decodes of the last four of the sequence, the latest first, and the bounds
of the test. Once the decode of the period is done, each message is looked for in the audio
less every signal the decode found, within 3 Hz either way in steps of 1 Hz and 67 samples of
the baseband either way (0.1 s) of where it was heard (`engine::sync2d::ft4_sync_near`: the
fine search FT4's coarse passes end with, over a span the caller gives), and its codeword is
laid against the bit metrics of the signal at the best place. A message the decode has found
is not looked for, nor one whose sender the decode has heard sending something else (the
second callsign of a standard message), nor one from outside the band; of two of the same
message the first is. The look keeps to `SlotInput::list_budget`. That there is no candidate
does not stop it: of the repeats taken on the recordings below, a quarter (307 of 1167) had 8
or fewer of the 16 sync tones right at their place, and the decoder takes a candidate from 9.

**The metrics** are those of four symbols together (`llrc`, `nsym=4` of
`get_ft4_bitmetrics.f90`), not FT8's `llrd`: the signals a repeat finds are weak and steady. At
bounds on the check figure that let 0.2 to 0.25 false repeats through, with the message figure
at 2.0, on the recordings below:

| The metrics the figures are taken on | New messages |
|---|---|
| `llra`, single symbols | 1027 |
| `llrb`, pairs of symbols | 1087 |
| `llrc`, four symbols | 1150 |
| `llrd`, single symbols, each bit's difference over the larger of its two tones | 987 |
| a pass in any of the four | 1199 |

**False repeats** are counted as for FT8, with 16 decoys an entry. Where it can be checked it
holds for FT4 too: of the 20 692 entries whose sender the period has decoded sending another
message, which are not looked for, 60 pass a check figure of 2.5 where the decoys say 60.9, 10
pass 3.0 for 12.0, and 2 pass 3.5 for 1.6. One of them passes 3.75 and 2.0, and it is not a
false one: the station sends two messages in each period, to two stations, and jtdx_contest's
hint memory finds the same one.

Measured on 2175 consecutive periods of FT4 from one off-air series on 20 m, at the true
sample rate. A caller that keeps one decoder over the periods, without the repeat, looked once
more at the end of each period's decode, in the audio less everything it had found, for each
message of the last four periods of the sequence that the period did not have, leaving out
those whose sender the period had. A new message is counted as borne out when jtdx_contest
(`6b70e6d`) or WSJT-X 3.0.2 has it in that period, and as contradicted when another decode of
its sender there says something else:

| Bounds: check, message | New messages | Borne out | Contradicted | False repeats to expect |
|---|---|---|---|---|
| 3.5, 2.0 | 1202 | 446 | 0 | 0.88 |
| 3.75, 2.0 | 1167 | 445 | 0 | 0.38 |
| 4.0, 2.0 | 1128 | 444 | 0 | 0.25 |
| 3.75, 1.0 | 1223 | 458 | 0 | 0.62 |
| 3.75, none | 1286 | 474 | 0 | 1.00 |

**What a caller gets.** The same caller, giving the repeat what it decoded in the last four
periods of the sequence at its first decode of a period and twice more after later passes, in
what is left, with the bounds 3.75 and 2.0 FT8 has, finds 20 269 different messages in the
2175 periods, against 18 827 without the repeat: 1442 more (7.7 %), 1456 new and 14 lost.
jtdx_contest finds 19 547 on the same recordings (19 026 with its hint memory off), WSJT-X
18 499. Of the 1456 new messages 521 are borne out and none is contradicted. Of the 535
messages jtdx_contest finds only with its hint memory, the caller had 205 and has 459. Of
the 1673 repeats, 1640 come in the first decode of their period.

The caller leaves out of the list what a station sent at a place where a later period of the
sequence heard another station, within the 3 Hz looked through: the place has been taken.
jtdx_contest leaves out more, everything of a deeper period that the newer one had something
near (`ft4hint_find`), and so the earlier messages of the same station too. That costs the
caller 9 messages of the 20 278 it finds without it.

**False decodes.** The caller decodes the same series with every second period of either
sequence replaced by a version of it that holds no signal (reversed in time, mirrored in
frequency, or both), having heard the real periods between: 6525 such periods. It makes 21
false decodes there, where it made 19 without the repeat. One is a message of the list taken
by chance in noise, at -21 dB, from a station no decoder hears in that period, as often as
the decoys say. The other repeats a false decode the caller made from the same version of the
same station two cycles before: a false decode its source gives again, wherever that source
is not decoded and taken out. The place rule above takes out a third such one. Messages the
recording itself holds, read where the version put their station, are not counted: the image
of a station that has moved since lies over where it was heard, one of its tones on one of
the place's, and comes and goes with the message; a station's own reversal at its place has
its data symbols in the opposite order, so the test sees the same pairs of symbols from
either end and for some messages both of its figures agree together (a frame of one such
message in noise, reversed, gives 3.1 and 3.9). There are six of those.

**Time.** On 100 periods of the series, the first decode of a period, which reads the list
at the depth that has it, takes a caller that keeps one decoder 0.05 s on average with the
repeat and 0.04 s without, and its slowest period 0.08 to 0.09 s against 0.07 to 0.08 s: the
two measured in turn on the same free machine, in four states of a QSO and two rounds each.

| Switch | What it adds |
|---|---|
| `decoder::Ft4Extras::repeat` | `(messages, bounds)`: once the decode is done, each message is looked for again near where it was heard, in the audio less what the decode found, and taken when both figures reach `bounds` (`engine::list_repeat::ListRepeat`). A decode found so has pass id `ft4::repeat::PASS_ID_REPEAT` (32), method `DecodeMethod::ListA7`, quality 1.0 and its `hard_errors` counted on `llrc`. `None` by default: nothing is looked for |
| `engine::sync2d::ft4_sync_near` | the best place of FT4's Costas arrays within a given number of hertz and samples of a place; the fine pass of the coarse search, whose span stays what it was |

### FT4's second DT peak (`Ft4Extras::second_peak`)

WSJT-X looks for an FT4 candidate's start in three segments of the period, one after the
other, and decodes at the best place of each segment that sync scores well enough
(`ft4_decode.f90`, `iseg`). The search here is one sweep over their union, and decodes at its
one best place: trying the three segments' best places came to nothing on the author's AWGN
sweep (`docs/historical/FT4_BENCHMARK_LOG.md`, section 11). jtdx_contest adds a fourth try
(`lib/ft4b.f90`, `iseg=4`, item 57 of its list, after FT8's second DT peak of each bin): its
coarse sweep keeps the runner-up, the best place 32 samples (48 ms) or more from the winner of
the moment, the winner it displaces included, and when no segment decoded, it refines that
place over ±4 Hz and ±5 samples and decodes there. The weaker of two stations on one carrier,
whose start lies in the shadow of the stronger one's.

**What is done.** `Ft4Extras::second_peak`, or `DecodeRequest::<Ft4>::second_peak`: the
coarse sweep keeps the runner-up as jtdx_contest does
(`engine::sync2d::ft4_sync_search_runner_up`), and when the decode at the winner gives nothing,
the runner-up is refined (`ft4_refine_runner_up`, the fine pass of the winner) and decoded,
where it and its refinement both reach WSJT-X's least sync score, 1.2 in `sync4d`'s units
(153.6 in this crate's, which sums each Costas block's 128 products where `sync4d` averages 64).
The single pass and every SIC round take it. The winner, its refinement and everything after
them are those of the sweep without it, bit for bit.

**By belief propagation alone.** jtdx_contest decodes the runner-up as it decodes its
segments, with the OSD and the a-priori passes. Here belief propagation alone decodes it: at the
runner-up of a candidate whose best place gave nothing, the rest of the ladder found false
decodes the decoder does not make without it. Measured on the recordings of FT4's repeat above,
by the same caller, with the repeat:

| At the second DT peak | Different messages | New | Borne out | False decodes in 6525 periods |
|---|---|---|---|---|
| nothing (no second peak) | 20 269 | | | 21 |
| the whole ladder: BP, the OSD, the a-priori rungs | 20 427 | 160 | 102 | 26 |
| BP and the OSD | 20 418 | 152 | 101 | 22 |
| BP alone | 20 386 | 120 | 78 | 21 |

Of the five false decodes the whole ladder adds, three are a `CQ` the a-priori rung for `CQ`
took in noise, a fourth is one of them the repeat took again two periods of its sequence later,
and the fifth is a `CQ` from a nonstandard callsign the OSD took.

**What a caller gets.** The same caller finds 20 386 different messages in the 2175 periods
with the second peak, against 20 269 without it: 117 more (0.6 %), 120 new and 3 lost, of which
one is in jtdx_contest or WSJT-X. Of the 120 new messages 78 are borne out and 103 come in the
first decode of their period. One is contradicted, and it is not a false one: it is the station
that sends two messages in each period, to two stations, and this is the second, the next
message of the pair it sent from the same place a period before. The senders of the other 41
are heard in other periods. Of the 144 messages jtdx_contest finds only with its second DT peak
(19 547 with it, 19 410 without), the caller had 88 and has 109. Of the 20 019 messages
jtdx_contest or WSJT-X has, it had 19 092 and has 19 169.

**False decodes.** In the 6525 periods without a signal of the repeat's measurement, the
caller makes the same 21 false decodes with the second peak as without it.

**Time.** On 100 periods of the series, the first decode of a period takes a caller that keeps
one decoder 0.05 s on average with the second peak and without it, and its slowest period 0.08
to 0.09 s either way: the two measured in turn on the same free machine, in four states of a QSO
and two rounds each.

| Switch | What it adds |
|---|---|
| `decoder::Ft4Extras::second_peak` | when the decode at the winner of a candidate's Δt search gives nothing, decode at the runner-up of its coarse sweep too, refined, by belief propagation alone, where both reach WSJT-X's least sync score. `false` by default |
| `msg::DecodeRequest::<Ft4>::second_peak` | the same, for a caller of the request API |
| `engine::sync2d::ft4_sync_search_runner_up`, `ft4_refine_runner_up` | the Δt search with the runner-up of its coarse sweep (`Ft4RunnerUp`), and the fine pass around it |

### A wider window for the coarse search (`sync_lag`)

`sync8.f90` looks for a signal's start up to 2.5 s either side of where it should be, 0.5 s
into the period (`JZ=62` steps of 40 ms: from -2.5 s to +2.46 s), and so does the crate
(`SYNC_LAG_S_DEFAULT`, or `MFSK_SYNC_LAG_S` for the whole process). The fine sync reaches some
70 ms past that, and no further: a station whose clock is late by more than 2.5 s is not found
at all. JTDX slides its window of the same width with the average DT of the band
(`ft8_decode.f90:162-165`, `jzb=-62+avexdt*25`, `jzt=62+avexdt*25`) and keeps a candidate from
-2.0 s to +3.0 s (`sync8.f90:189-193`), so it finds those stations and loses any that is early
by more than 2.0 s. On three hours of 40 m heard by both on one receiver, JTDX logged 24
decodes at DT +2.5 to +2.8 s and none earlier than -2.0 s; WSJT-X two at +2.5 s and none later,
and 16 earlier than -2.0 s, down to -2.6 s.

**What is done.** `Ft8Extras::sync_lag`, or `DecodeRequest::<Ft8>::sync_lag`: the coarse
search of the request's own decoders looks `±` the seconds given, with or without the symbols
of a `CQ` (`search_cq`). One window either side rather than JTDX's sliding one, so that neither
side is lost. Inside the crate's window the search is the crate's, bit for bit: the primary
channel keeps its `±MLAG`, the secondary channel and its noise floor the crate's window. A third
channel beside `sync8.f90`'s two adds a carrier's best lag past that window where it beats the
carrier's best inside, as a secondary channel over the whole window would take it, but beside
the secondary channel's candidate and not in its place, and measured against that channel's
floor. The only candidate that can go is one on the edge of the crate's window whose carrier
peaks just past it: the dedupe's 40 ms keeps the peak, which scores no lower. A candidate past
the crate's window is not tried by the light a-priori hypotheses, those tried on every candidate
of the band: the blind `CQ` (WSJT-X's `iaptype` 1) and MyCall alone (`iaptype` 2;
`PassCtx::past_window`). By every other pass, the hypotheses of a QSO tried near its frequency
and the search for the DX call among them, it is tried as any other. The sniper and the block
decoders search as WSJT-X.

Two designs were measured before this one. The first version of the switch (`b03b9b74`) let the
secondary channel and its floor see the whole window. The lags past the crate's window then
changed what that channel took on a carrier and where its floor stood, and from a window of
±2.7 s on two signals that WSJT-X's `jt9` decodes in its first pass, 334 Hz at DT -1.7 and
+1.4 s (`websdr_test12` of `ft8_lib`), were found only by a caller's later passes. A third
channel that took a carrier's best peak past the window wherever it stood, lower than its best
inside or not, found three messages more than this one but gave five false decodes more than the
crate's window (61 against 56), three of them from such lower peaks. Without them, the blind
`CQ` gave 9 real decodes past the window and 2 false ones; inside it, 752 and 19. Told a QSO,
MyCall alone gave one false decode past the window and no real one.

**What a caller gets.** Measured on off-air recordings of FT8 cut into quarter hours, each
quarter decoded by a caller that keeps one decoder over its consecutive periods, as for JTDX's
coarse search above (unique messages, of every pass together):

| Recordings | ±2.5 s | ±3.0 s |
|---|---|---|
| 20 m, 362 periods | 17 076 | 17 119 |
| 15 m, 268 | 3800 | 3810 |
| 40 m, 38 | 1801 | 1809 |
| 80 m, 32 | 570 | 571 |
| 40 m, another day, 68 | 3652 | 3654 |
| 20 m of another receiver, 38 | 1163 | 1202 |
| all | 28 062 | 28 165 |

105 messages are new and 2 are no longer found. 80 of the new ones are at DT +2.46 to +2.94 s,
none earlier than -2.5 s, and they are not weak: -14 dB at the median, 71 of them in the first
decode of their period, from 26 senders. The other 25 are inside the crate's window (-16 dB at
the median), all in a period with a new late decode and 23 of them within 50 Hz of one: what a
late signal hid until it was decoded and taken out of the audio, and the same messages sent
again later. The 2 no longer found are weak decodes of a caller's later passes (-17 and -18 dB)
in one period. False decodes, counted by the same caller on 2418 versions of the recordings that
hold no signal: the same 56 either way. Told a QSO, in three of its states (the caller calls
`CQ`, replies to a station, sends its roger), the gains are the same: +43 on 20 m, +10 on 15 m,
+39 on the other receiver's 20 m. So are the false decodes, line for line.

**Time.** On the 38 periods of the other receiver's 20 m, the first decode of a period took the
same caller 0.49 to 0.54 s on average at ±2.5 s and 0.52 to 0.56 s at ±3.0 s, and its slowest
period 0.61 to 0.71 s and 0.63 to 0.71 s; the whole decode of a period, 1.26 to 1.47 s and 1.36
to 1.57 s: the two measured in turn on the same free machine, in four states of a QSO and two
rounds each. Those periods gain the most messages of all the recordings (+39 on 1163), and the
outer channel adds candidates to try.

| Switch | What it adds |
|---|---|
| `decoder::Ft8Extras::sync_lag` | the coarse search's window, `±` the seconds given, in place of the crate's ±2.5 s. `None` by default |
| `msg::DecodeRequest::<Ft8>::sync_lag` | the same, for a caller of the request API |
| `ft8::decode_block::coarse_sync_lag_dt_within` | `coarse_sync_lag_dt` that looks as far as the caller gives: past the crate's window, by the third channel, where a carrier's best is there |

### The start a decode is subtracted at (`subtract_matched`)

A decode's DT comes from its fine sync on the 200 Hz baseband and lies on that baseband's 5 ms
grid (`ft8b.f90`: `xdt=(ibest-1)*dt2`). WSJT-X subtracts a decode at its DT
(`lib/ft8/ft8b.f90:465`, `lrefinedt=.false.`), and so does the crate (`subtract_signal_lpf`).
The least-squares fit of `subtractft8.f90` follows the slow changes of a signal's amplitude and
phase, not a start that is off by a few milliseconds: FT8's tones are 6.25 Hz apart, so 2.5 ms
turns the highest tone 0.7 rad against the lowest, and every change of tone is met at the wrong
sample. A clean signal half-way between two points of the grid is left at -22 dB, where one on
the grid is left at -39 dB. On the air it is the same: 324 decodes of eight off-air periods
(four of `20m_busy` of `ft8_lib`, four of another receiver's 40 m), each subtracted at starts
0.5 ms apart up to 10 ms either side of its DT, left the least energy over the signal's span at
a start 2 ms after the DT at the median (quartiles 0 and 4.5 ms), in every part of the band and
at every SNR. What a decode subtracted at its DT left more than at that start was 22 dB under
the decode's own energy at the median. A strong signal is left above the noise, over the weaker
ones beside it.

JTDX moves the start before it subtracts (`lib/ft8b.f90:1990-2005`, 2.2.159): it correlates the
decoded waveform with the 200 Hz baseband symbol by symbol at the decode's start and 50 ms
either side, sums the power of each symbol's correlation and puts a parabola through the three
sums (`peakup`).

**What is done.** `ft8::subtract::subtract_signal_lpf_matched` subtracts a decode at the start,
of nine 1.5 ms apart within 6 ms of its DT, where the power of the audio's correlation with the
decoded waveform, symbol by symbol and smoothed over the neighbouring symbols as the low-pass of
the subtraction smooths the amplitude it fits, sums highest, moved between its neighbours by a
parabola through the three (`engine::dsp::subtract::subtract_tones_lpf_matched`, `StartSearch`).
One reference serves the search and the subtraction. `Ft8Extras::subtract_matched`, or
`DecodeRequest::<Ft8>::subtract_matched`, has the SIC passes subtract with it; the subtractions
of a checkpoint's early decodes keep WSJT-X's own refinement of the start
(`subtract_signal_lpf_refine_dt`, `lib/ft8_decode.f90:135`, `:158`). A caller that subtracts
decodes itself calls the function.

Two other ways were measured first, on the first quarter hour of each set of recordings below,
by a caller that does subtractions of its own as well, in both:

| A decode subtracted | FT8 messages | Time |
|---|---|---|
| at its DT | 10 851 | |
| by WSJT-X's refinement of the start (`subtract_signal_lpf_refine_dt`) | 10 661 | +36 % |
| at the best of five starts 3 ms apart, kept by the energy left, and a parabola | 10 946 | +42 % |
| where the correlation is highest, as here | 10 946 | |

WSJT-X's refinement subtracts at three starts 7.5 ms apart and puts a parabola through the
power each leaves in the signal's band; where the vertex falls outside them it does not
subtract at all. It gave fewer messages on every set. False decodes, on versions of the same
recordings that hold no signal, were the same with each of the four.

FT4 is not changed. Its fine sync's grid is 1.5 ms (`NDOWN=18`): on 74 decodes of nine periods
the best start lay at the DT at the median (quartiles -0.25 and +0.5 ms; 60 of the 74 within
1 ms), and what a decode
subtracted at its DT left more than at that start was 32 dB under its own energy at the median,
against FT8's 22.

**What a caller gets.** Measured on off-air recordings of FT8 cut into quarter hours, each
quarter decoded by a caller that keeps one decoder over its consecutive periods, with the crate's
wider window of lag (`sync_lag`, ±3.0 s), and subtracts decodes itself as well, at the start
found in both (unique messages, of every pass together):

| Recordings | at the DT | where it fits |
|---|---|---|
| 20 m, 362 periods | 17 119 | 17 360 |
| 15 m, 268 | 3810 | 3825 |
| 40 m, 38 | 1809 | 1829 |
| 80 m, 32 | 571 | 571 |
| 40 m, another day, 68 | 3654 | 3697 |
| 20 m of another receiver, 38 | 1202 | 1209 |
| all | 28 165 | 28 491 |

The first decode of a period finds 169 messages more (27 163 to 27 332). 515 messages are new
and 189 are no longer found, both weak (-19 dB at the median). 492 of the new ones come from a
station heard in another period of the same recordings; of the 23 others, 17 have the look of a
false decode (a grid outside the sender's country, a sender of no country, free text of 13
characters, a contest's exchange), and so do 12 of those no longer found. False decodes, counted
on 2418 versions of the recordings that hold no signal: the same 56 either way, line for line.
A subtraction acts only where something was decoded, and those versions show little of what it
changes.

**Time.** On the 38 periods of the other receiver's 20 m, the first decode of a period took the
same caller 0.52 to 0.56 s on average with decodes subtracted at their DT and 0.52 to 0.57 s
with them subtracted where they fit, and its slowest period 0.63 to 0.71 s and 0.64 to 0.74 s;
the whole decode of a period, 1.36 to 1.57 s and 1.28 to 1.51 s: the two measured in turn on
the same free machine, in four states of a QSO and two rounds each.

| Switch | What it adds |
|---|---|
| `decoder::Ft8Extras::subtract_matched` | the SIC passes subtract a decode at the start where its waveform fits best. Off by default |
| `msg::DecodeRequest::<Ft8>::subtract_matched` | the same, for a caller of the request API |
| `ft8::subtract::subtract_signal_lpf_matched` | `subtract_signal_lpf` at that start, for a caller's own subtractions |
| `engine::dsp::subtract::subtract_tones_lpf_matched`, `StartSearch` | the same for any mode, with the starts it scores |

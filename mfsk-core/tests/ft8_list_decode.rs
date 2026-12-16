//! WSJT-X's a7 and a8 list decoders (`ft8_a7.f90`, `ft8_a8d.f90`, #464):
//! measurements against real `jt9` on `ft8sim` corpora, and gates.
#![cfg(feature = "fft-rustfft")]

use std::path::{Path, PathBuf};

use mfsk_core::__internal::msg::decode_request::DecodeRequest;
use mfsk_core::engine::list_repeat::ListRepeat;
use mfsk_core::ft8::Ft8;
use mfsk_core::ft8::list_decode::{PASS_ID_A7, PASS_ID_A7_REPEAT, PASS_ID_A8};
use mfsk_core::msg::ap::ApHint;
use mfsk_core::msg::wsjt77::unpack77;

#[allow(dead_code)]
mod common;
use common::load_wav_i16;

/// jt9 `-d3`'s shape (`Depth::Deep`): OSD, the checkpointed passes, and the
/// AP hint when given.
fn d3<'a>(audio: &'a [i16], ap: Option<&'a ApHint>) -> DecodeRequest<'a, Ft8> {
    let req = DecodeRequest::<Ft8>::new(audio, 100.0, 3000.0, 1.3, 600).sic_early();
    match ap {
        Some(ap) => req.ap_hint(ap),
        None => req,
    }
}

/// `(found, found by the list decoder)` for `want` in one decode.
fn found(
    results: &[mfsk_core::engine::frame::DecodeResult],
    want: &str,
    list_pass: u8,
) -> (bool, bool) {
    let hit = results
        .iter()
        .find(|r| unpack77(r.message77()).as_deref() == Some(want));
    (hit.is_some(), hit.is_some_and(|r| r.pass == list_pass))
}

fn wavs(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "wav"))
        .collect();
    v.sort();
    v
}

// ── Gates (tier A+B): one synthetic slot each, deterministic noise ──────────

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn gauss(&mut self) -> f64 {
        let u1 = ((self.next() >> 11) as f64 + 0.5) / (1u64 << 53) as f64;
        let u2 = ((self.next() >> 11) as f64 + 0.5) / (1u64 << 53) as f64;
        (-2.0 * u1.ln()).sqrt() * (core::f64::consts::TAU * u2).cos()
    }
}

/// A 15 s slot holding `text` at 1500 Hz, DT 0, at `snr_db` in 2500 Hz, over white
/// Gaussian noise from `seed`; `text` `None` for noise alone.
fn slot(text: Option<&str>, snr_db: f64, seed: u64) -> Vec<i16> {
    let m77 = text.map(|t| {
        let w: Vec<&str> = t.split(' ').collect();
        mfsk_core::msg::wsjt77::pack77(w[0], w[1], w.get(2).copied().unwrap_or("")).expect("packs")
    });
    slot_bits(m77.as_ref(), snr_db, seed)
}

/// [`slot`] for a message already packed (a hashed shape `pack77` does not take).
fn slot_bits(m77: Option<&[u8; 77]>, snr_db: f64, seed: u64) -> Vec<i16> {
    const AMP: f64 = 100.0;
    let mut audio = vec![0f64; 180_000];
    if let Some(m77) = m77 {
        let tones = mfsk_core::engine::tx::message_to_tones::<Ft8>(m77);
        let pcm = mfsk_core::engine::tx::synthesize_i16::<Ft8>(&tones, 12_000, 1500.0, AMP as i16);
        for (a, &p) in audio[6_000..].iter_mut().zip(pcm.iter()) {
            *a = p as f64;
        }
    }
    // Signal power AMP^2/2 against noise in 2500 of the 6000 Hz: sigma^2 * 2500/6000.
    let sigma = (AMP * AMP / 2.0 / (10f64.powf(snr_db / 10.0) * 2500.0 / 6000.0)).sqrt();
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15 ^ seed);
    audio
        .iter()
        .map(|&a| (a + sigma * rng.gauss()).round().clamp(-32768.0, 32767.0) as i16)
        .collect()
}

fn texts(r: &[mfsk_core::engine::frame::DecodeResult]) -> Vec<(u8, String)> {
    r.iter()
        .map(|r| (r.pass, unpack77(r.message77()).unwrap_or_default()))
        .collect()
}

/// a7: a message the ladder cannot decode is found once the previous cycle's
/// decode of the same pair is passed (`ft8_a7d`).
#[test]
fn a7_finds_the_pairs_next_message() {
    let prev_audio = slot(Some("K1ABC W9XYZ -10"), -10.0, 1);
    let prev = DecodeRequest::<Ft8>::new(&prev_audio, 100.0, 3000.0, 1.3, 50)
        .decode()
        .results;
    assert!(
        texts(&prev).iter().any(|(_, t)| t == "K1ABC W9XYZ -10"),
        "{:?}",
        texts(&prev)
    );

    let cur = slot(Some("K1ABC W9XYZ RR73"), -23.0, 2);
    let plain = DecodeRequest::<Ft8>::new(&cur, 100.0, 3000.0, 1.3, 50)
        .decode()
        .results;
    assert!(
        !texts(&plain).iter().any(|(_, t)| t == "K1ABC W9XYZ RR73"),
        "the ladder alone decodes it, so this does not test a7: {:?}",
        texts(&plain)
    );
    let with = DecodeRequest::<Ft8>::new(&cur, 100.0, 3000.0, 1.3, 50)
        .previous_cycle(&prev)
        .decode()
        .results;
    assert!(
        texts(&with).contains(&(PASS_ID_A7, "K1ABC W9XYZ RR73".into())),
        "a7 did not find it: {:?}",
        texts(&with)
    );
}

/// `Ft8Extras::a7_list`: a7 looks in the list the caller gives as it does in the decoder's
/// own decodes of period n - 2, and a period decoded twice has the caller's list both times,
/// where the decoder's own is gone after the first decode (`ft8_decode.f90:84-98` keeps the
/// table of the cycle before for every call of the period).
#[test]
fn a7_looks_in_the_list_the_caller_gives() {
    use mfsk_core::decoder::{DecodeParams, Decoder, Depth, SlotInput, SlotResult};
    use mfsk_core::engine::frame::DecodeResult;

    let prev_audio = slot(Some("K1ABC W9XYZ -10"), -10.0, 1);
    let cur = slot(Some("K1ABC W9XYZ RR73"), -23.0, 2);
    let params = || DecodeParams::for_band((100.0, 3000.0)).depth(Depth::Normal);
    let listed = |r: SlotResult<DecodeResult>| -> Vec<String> {
        r.rows
            .into_iter()
            .filter(|row| row.native.pass == PASS_ID_A7)
            .map(|row| row.decoded.text)
            .collect()
    };
    let want = vec!["K1ABC W9XYZ RR73".to_string()];

    // The decoder's own list: period 0, then period 2 twice.
    let mut own = Decoder::<Ft8>::new(params());
    own.extras_mut().a7 = true;
    let prev: Vec<DecodeResult> = own
        .decode(&SlotInput::i16(&prev_audio).period(0))
        .rows
        .into_iter()
        .map(|row| row.native)
        .collect();
    assert_eq!(listed(own.decode(&SlotInput::i16(&cur).period(2))), want);
    assert!(
        listed(own.decode(&SlotInput::i16(&cur).period(2))).is_empty(),
        "the decoder's own list of period 0 outlived the first decode of period 2"
    );

    // The caller's list: the same row, each time it is asked for.
    let mut given = Decoder::<Ft8>::new(params());
    assert!(listed(given.decode(&SlotInput::i16(&cur))).is_empty());
    given.extras_mut().a7_list = Some(prev);
    for _ in 0..2 {
        assert_eq!(listed(given.decode(&SlotInput::i16(&cur).period(2))), want);
    }
    // It is the caller's whatever the decoder remembers and whatever `a7` says.
    given.extras_mut().a7 = true;
    given.extras_mut().a7_list = Some(Vec::new());
    assert!(listed(given.decode(&SlotInput::i16(&cur).period(4))).is_empty());
}

/// The bounds the tests give `list_repeat`: a wrong message passes the check figure about
/// once in ten thousand tries.
const REPEAT: ListRepeat = ListRepeat {
    check: 3.75,
    message: 2.0,
};

/// `text` as `pack77_message` packs it: the shapes `pack77` does not take as well.
fn bits_of(text: &str) -> [u8; 77] {
    mfsk_core::msg::wsjt77::pack77_message(text, &mfsk_core::msg::wsjt77::Pack77Options::new())
        .expect("packs")
        .bits
}

/// `list_repeat`: a message sent again one cycle later, too weak for the ladder and for the
/// list (whose best message is to lie 1.3 times nearer than the best of the other 205), is
/// taken once a7 tries it as it is; and by the decoder, when `Ft8Extras::a7_repeat` asks.
#[test]
fn a7_takes_a_message_sent_again_where_the_list_does_not() {
    use mfsk_core::decoder::{DecodeParams, Decoder, Depth, SlotInput};

    let text = "K1ABC W9XYZ -10";
    let prev_audio = slot(Some(text), -10.0, 1);
    let prev = DecodeRequest::<Ft8>::new(&prev_audio, 100.0, 3000.0, 1.3, 50)
        .decode()
        .results;
    assert_eq!(texts(&prev), [(0, text.to_string())]);

    let cur = slot(Some(text), -24.0, 9);
    let request = || DecodeRequest::<Ft8>::new(&cur, 100.0, 3000.0, 1.3, 50);
    let plain = request().decode().results;
    assert!(
        plain.is_empty(),
        "the ladder decodes it: {:?}",
        texts(&plain)
    );
    let listed = request().previous_cycle(&prev).decode().results;
    assert!(
        listed.is_empty(),
        "the list finds it, so this does not test the repeat: {:?}",
        texts(&listed)
    );
    let again = request()
        .previous_cycle(&prev)
        .list_repeat(REPEAT)
        .decode()
        .results;
    assert_eq!(texts(&again), [(PASS_ID_A7_REPEAT, text.to_string())]);
    let hit = &again[0];
    assert_eq!(
        hit.method,
        Some(mfsk_core::engine::frame::DecodeMethod::ListA7)
    );
    assert!((hit.freq_hz - 1500.0).abs() < 2.0, "{}", hit.freq_hz);
    // The bounds are the caller's: a check figure nothing reaches finds nothing.
    let strict = ListRepeat {
        check: 20.0,
        message: 2.0,
    };
    let none = request()
        .previous_cycle(&prev)
        .list_repeat(strict)
        .decode()
        .results;
    assert!(none.is_empty(), "{:?}", texts(&none));

    // The decoder: off unless its extras ask.
    let params = || DecodeParams::for_band((100.0, 3000.0)).depth(Depth::Normal);
    let mut decoder = Decoder::<Ft8>::new(params());
    decoder.extras_mut().a7_list = Some(prev);
    assert!(decoder.decode(&SlotInput::i16(&cur)).rows.is_empty());
    decoder.extras_mut().a7_repeat = Some(REPEAT);
    let rows = decoder.decode(&SlotInput::i16(&cur)).rows;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].native.pass, PASS_ID_A7_REPEAT);
    assert_eq!(rows[0].decoded.text, text);
}

/// `list_repeat`: a directed CQ, which a7 reads as the pair `CQ` and `DX`, and the messages
/// `ft8_a7_save` leaves out of the table (a call with a `/`, a hashed call) have no list that
/// holds them, and a7 without the repeat never finds them. With it they are tried as they
/// are, with the bits they were decoded with.
#[test]
fn a7_tries_again_a_message_it_has_no_list_for() {
    for text in [
        "CQ DX W9XYZ EN37",
        "K1ABC/P W9XYZ -10",
        "<PJ4/K1ABC> W9XYZ -10",
        "CQ PJ4/K1ABC",
    ] {
        let m77 = bits_of(text);
        let prev_audio = slot_bits(Some(&m77), -10.0, 1);
        let prev = DecodeRequest::<Ft8>::new(&prev_audio, 100.0, 3000.0, 1.3, 50)
            .decode()
            .results;
        assert_eq!(prev.len(), 1, "{text}: {:?}", texts(&prev));
        assert_eq!(prev[0].message77(), &m77, "{text}");

        let cur = slot_bits(Some(&m77), -23.0, 2);
        let listed = DecodeRequest::<Ft8>::new(&cur, 100.0, 3000.0, 1.3, 50)
            .previous_cycle(&prev)
            .decode()
            .results;
        assert!(listed.is_empty(), "{text}: {:?}", texts(&listed));
        let again = DecodeRequest::<Ft8>::new(&cur, 100.0, 3000.0, 1.3, 50)
            .previous_cycle(&prev)
            .list_repeat(REPEAT)
            .decode()
            .results;
        assert_eq!(again.len(), 1, "{text}: {:?}", texts(&again));
        assert_eq!(again[0].pass, PASS_ID_A7_REPEAT, "{text}");
        assert_eq!(again[0].message77(), &m77, "{text}");
    }
}

/// `list_repeat` takes no other message for the one sent before. With the pair's next
/// message on the air, or its report changed by one, or another station answering the same
/// one, each too weak for the ladder, a7 tries the message of the cycle before on that
/// signal and refuses it; what it then reports, if anything, is what its list finds, as
/// without the repeat. Noise alone gives nothing.
#[test]
fn a7_takes_no_other_message_for_the_one_sent_before() {
    let before = "K1ABC W9XYZ -10";
    let prev_audio = slot(Some(before), -10.0, 1);
    let prev = DecodeRequest::<Ft8>::new(&prev_audio, 100.0, 3000.0, 1.3, 50)
        .decode()
        .results;
    let again = |audio: &[i16]| {
        texts(
            &DecodeRequest::<Ft8>::new(audio, 100.0, 3000.0, 1.3, 50)
                .previous_cycle(&prev)
                .list_repeat(REPEAT)
                .decode()
                .results,
        )
    };
    // The slots the ladder did not decode: there the repeat was tried, on another message.
    let mut tried = 0;
    for other in [
        "K1ABC W9XYZ -11",
        "K1ABC W9XYZ RR73",
        "K1ABC W9XYZ R-10",
        "JA1ABC W9XYZ -10",
    ] {
        for seed in 2..10 {
            let got = again(&slot(Some(other), -24.0, seed));
            assert!(
                got.iter()
                    .all(|(pass, text)| *pass != PASS_ID_A7_REPEAT && text == other),
                "{other}, seed {seed}: {got:?}"
            );
            tried += usize::from(got.iter().all(|(pass, _)| *pass == PASS_ID_A7));
        }
    }
    println!("the repeat tried on another message: {tried} of 32 slots");
    assert!(tried >= 24, "{tried}");
    for seed in 10..14 {
        let got = again(&slot(None, 0.0, seed));
        assert!(got.is_empty(), "noise, seed {seed}: {got:?}");
    }
}

/// `SlotInput::list_budget`: the budget of the list decoders. Given none they ask nothing and
/// run to the end, as those of `ft8_decode.f90` do, which has no budget. Given the check of
/// the decode's own budget, one that lasts exactly as long as the candidates ask for stops
/// the list before its first message, and the result says a budget ran out. Given a check of
/// their own that lasts, the list is read to its end after candidates that were stopped at
/// once.
#[test]
fn the_lists_keep_to_the_budget_they_are_given() {
    use std::sync::atomic::{AtomicU32, Ordering};

    use mfsk_core::decoder::{DecodeParams, Decoder, Depth, SlotInput};
    use mfsk_core::engine::frame::DecodeResult;

    enum Lists {
        NoBudget,
        TheDecodes,
        TheirOwn,
    }

    let prev_audio = slot(Some("K1ABC W9XYZ -10"), -10.0, 1);
    let cur = slot(Some("K1ABC W9XYZ RR73"), -23.0, 2);
    let params = || DecodeParams::for_band((100.0, 3000.0)).depth(Depth::Normal);
    let prev: Vec<DecodeResult> = Decoder::<Ft8>::new(params())
        .decode(&SlotInput::i16(&prev_audio))
        .rows
        .into_iter()
        .map(|row| row.native)
        .collect();

    // One decode of `cur` with the list and a budget that says yes `lasts` times: what a7
    // found, whether a budget ran out, how many times the decode's budget was asked and how
    // many times the lists' own.
    let decode = |lists: Lists, lasts: u32| {
        let asked = AtomicU32::new(0);
        let budget = || asked.fetch_add(1, Ordering::Relaxed) < lasts;
        let own_asked = AtomicU32::new(0);
        let own = || {
            own_asked.fetch_add(1, Ordering::Relaxed);
            true
        };
        let mut decoder = Decoder::<Ft8>::new(params());
        decoder.extras_mut().a7_list = Some(prev.clone());
        let input = SlotInput::i16(&cur).budget(&budget);
        let input = match lists {
            Lists::NoBudget => input,
            Lists::TheDecodes => input.list_budget(&budget),
            Lists::TheirOwn => input.list_budget(&own),
        };
        let r = decoder.decode(&input);
        let listed: Vec<String> = r
            .rows
            .into_iter()
            .filter(|row| row.native.pass == PASS_ID_A7)
            .map(|row| row.decoded.text)
            .collect();
        (
            listed,
            r.budget.exhausted,
            asked.load(Ordering::Relaxed),
            own_asked.load(Ordering::Relaxed),
        )
    };
    let want = vec!["K1ABC W9XYZ RR73".to_string()];

    // No budget of their own: the candidates ask, the lists do not.
    let (listed, ran_out, of_the_candidates, _) = decode(Lists::NoBudget, u32::MAX);
    assert_eq!((listed, ran_out), (want.clone(), false));
    // The decode's budget, and it lasts: the same decode, and the lists have asked too.
    let (listed, ran_out, asked, _) = decode(Lists::TheDecodes, u32::MAX);
    assert_eq!((listed, ran_out), (want.clone(), false));
    assert!(
        asked > of_the_candidates,
        "{asked}, the candidates' {of_the_candidates}"
    );
    // The decode's budget, lasting as long as the candidates need: the list is stopped at
    // its first message...
    let (listed, ran_out, _, _) = decode(Lists::TheDecodes, of_the_candidates);
    assert_eq!((listed, ran_out), (Vec::new(), true));
    // ...and runs to the end with no budget of its own.
    let (listed, ran_out, _, _) = decode(Lists::NoBudget, of_the_candidates);
    assert_eq!((listed, ran_out), (want.clone(), false));
    // A budget of their own: the candidates are stopped at once, and the list is read.
    let (listed, ran_out, _, own_asked) = decode(Lists::TheirOwn, 0);
    assert_eq!((listed, ran_out), (want, true));
    assert!(own_asked > 0);
}

/// a8: MyCall, HisCall, HisGrid and the QSO frequency find a message the ladder
/// cannot decode; without the QSO frequency a8 does not run (`ft8_a8d`).
#[test]
fn a8_finds_the_qso_message_at_the_qso_frequency() {
    let hint = ApHint::new()
        .with_call1("K1ABC")
        .with_call2("W9XYZ")
        .with_grid("EN37");
    let cur = slot(Some("K1ABC W9XYZ R-12"), -24.0, 3);
    let with = DecodeRequest::<Ft8>::new(&cur, 100.0, 3000.0, 1.3, 50)
        .ap_hint(&hint)
        .freq_hint(1500.0)
        .decode()
        .results;
    assert!(
        texts(&with).contains(&(PASS_ID_A8, "K1ABC W9XYZ R-12".into())),
        "a8 did not find it: {:?}",
        texts(&with)
    );
    let without = DecodeRequest::<Ft8>::new(&cur, 100.0, 3000.0, 1.3, 50)
        .ap_hint(&hint)
        .decode()
        .results;
    assert!(
        !texts(&without).iter().any(|(p, _)| *p == PASS_ID_A8),
        "a8 ran without a QSO frequency: {:?}",
        texts(&without)
    );
}

/// `K1ABC W9XYZ RR73` as a sender up to WSJT-X 3.2 packs it, the grid square RR73.
fn grid_rr73() -> [u8; 77] {
    use mfsk_core::msg::wsjt77::{Pack77Options, pack77_message};
    pack77_message("K1ABC W9XYZ RR73", &Pack77Options::new().grid_rr73(true))
        .unwrap()
        .bits
}

/// a7 with `grid_rr73`: the pair's RR73 sent as the grid square is on the list, and found with
/// the bits it was sent with; without it the list has only the acknowledgment of
/// WSJT-X 3.3, and the message is not found.
#[test]
fn a7_finds_an_rr73_sent_as_the_grid_square_when_asked() {
    let prev_audio = slot(Some("K1ABC W9XYZ -10"), -10.0, 1);
    let prev = DecodeRequest::<Ft8>::new(&prev_audio, 100.0, 3000.0, 1.3, 50)
        .decode()
        .results;
    let sent = grid_rr73();
    let cur = slot_bits(Some(&sent), -23.0, 2);
    let without = DecodeRequest::<Ft8>::new(&cur, 100.0, 3000.0, 1.3, 50)
        .previous_cycle(&prev)
        .decode()
        .results;
    assert!(
        !texts(&without).iter().any(|(_, t)| t == "K1ABC W9XYZ RR73"),
        "found without the grid RR73 on the list, so this does not test it: {:?}",
        texts(&without)
    );
    let with = DecodeRequest::<Ft8>::new(&cur, 100.0, 3000.0, 1.3, 50)
        .previous_cycle(&prev)
        .grid_rr73(true)
        .decode()
        .results;
    assert!(
        with.iter()
            .any(|r| r.pass == PASS_ID_A7 && r.message77() == &sent),
        "a7 did not find it: {:?}",
        texts(&with)
    );
}

/// a8 with `grid_rr73`: the same for the QSO's own list.
#[test]
fn a8_finds_an_rr73_sent_as_the_grid_square_when_asked() {
    let hint = ApHint::new()
        .with_call1("K1ABC")
        .with_call2("W9XYZ")
        .with_grid("EN37");
    let sent = grid_rr73();
    let cur = slot_bits(Some(&sent), -24.0, 3);
    let without = DecodeRequest::<Ft8>::new(&cur, 100.0, 3000.0, 1.3, 50)
        .ap_hint(&hint)
        .freq_hint(1500.0)
        .decode()
        .results;
    assert!(
        !without.iter().any(|r| r.message77() == &sent),
        "found without the grid RR73 on the list, so this does not test it: {:?}",
        texts(&without)
    );
    let with = DecodeRequest::<Ft8>::new(&cur, 100.0, 3000.0, 1.3, 50)
        .ap_hint(&hint)
        .freq_hint(1500.0)
        .grid_rr73(true)
        .decode()
        .results;
    assert!(
        with.iter()
            .any(|r| r.pass == PASS_ID_A8 && r.message77() == &sent),
        "a8 did not find it: {:?}",
        texts(&with)
    );
}

/// Noise alone, with a previous cycle and a full a8 hint: nothing comes back. Run for a plain
/// DX call (the 206-candidate list) and for a `/R` one (411 candidates, v3.3.0-beta4): the
/// larger list must not produce phantom decodes.
#[test]
fn list_decoders_find_nothing_in_noise() {
    let prev_audio = slot(Some("K1ABC W9XYZ -10"), -10.0, 1);
    let prev = DecodeRequest::<Ft8>::new(&prev_audio, 100.0, 3000.0, 1.3, 50)
        .decode()
        .results;
    for (dx, grid) in [("W9XYZ", "EN37"), ("K1ABC/R", "FN42")] {
        let hint = ApHint::new()
            .with_call1("JA1ABC")
            .with_call2(dx)
            .with_grid(grid);
        let mut total = 0;
        for seed in 10..14 {
            let noise = slot(None, 0.0, seed);
            let r = DecodeRequest::<Ft8>::new(&noise, 100.0, 3000.0, 1.3, 50)
                .previous_cycle(&prev)
                .ap_hint(&hint)
                .freq_hint(1500.0)
                .decode()
                .results;
            assert!(r.is_empty(), "{dx} seed {seed}: {:?}", texts(&r));
            total += r.len();
        }
        println!("noise, JA1ABC {dx}: {total} decodes in 4 slots");
    }
    // The original pair, as before.
    let hint = ApHint::new()
        .with_call1("K1ABC")
        .with_call2("W9XYZ")
        .with_grid("EN37");
    for seed in 10..14 {
        let noise = slot(None, 0.0, seed);
        let r = DecodeRequest::<Ft8>::new(&noise, 100.0, 3000.0, 1.3, 50)
            .previous_cycle(&prev)
            .ap_hint(&hint)
            .freq_hint(1500.0)
            .decode()
            .results;
        assert!(r.is_empty(), "seed {seed}: {:?}", texts(&r));
    }
}

/// a8 with a `/R` DX call (the 411-candidate run): `JA1ABC K1ABC/R -10` (candidate 87 of the run, found by the
/// correlation among all 411) is found at -22 dB, as the
/// message itself, at the QSO frequency in seeded noise.
#[test]
fn a8_finds_a_suffix_dx_call_message() {
    let hint = ApHint::new()
        .with_call1("JA1ABC")
        .with_call2("K1ABC/R")
        .with_grid("FN42");
    let cur = slot(Some("JA1ABC K1ABC/R -10"), -22.0, 5);
    let with = DecodeRequest::<Ft8>::new(&cur, 100.0, 3000.0, 1.3, 50)
        .ap_hint(&hint)
        .freq_hint(1500.0)
        .decode()
        .results;
    println!("a8 /R: {:?}", texts(&with));
    assert!(
        texts(&with).contains(&(PASS_ID_A8, "JA1ABC K1ABC/R -10".into())),
        "a8 did not find it: {:?}",
        texts(&with)
    );
}

/// a8 with a `/R` DX call, a frame that only the candidates 207-411 hold: `<JA1ABC> K1ABC/R RR73`
/// (candidate 210, Type 4). The ladder cannot send it to a8's own list, so a decode of this text
/// by pass 31 can only be one of 208-211.
#[test]
fn a8_finds_a_hashed_suffix_candidate() {
    let hint = ApHint::new()
        .with_call1("JA1ABC")
        .with_call2("K1ABC/R")
        .with_grid("FN42");
    let m77 = mfsk_core::msg::wsjt77::pack77_message(
        "<JA1ABC> K1ABC/R RR73",
        &mfsk_core::msg::wsjt77::Pack77Options::new(),
    )
    .expect("packs")
    .bits;
    let cur = slot_bits(Some(&m77), SNR_HASHED, 5);
    let with = DecodeRequest::<Ft8>::new(&cur, 100.0, 3000.0, 1.3, 50)
        .ap_hint(&hint)
        .freq_hint(1500.0)
        .decode()
        .results;
    println!(
        "a8 <JA1ABC> K1ABC/R RR73 at {SNR_HASHED} dB: {:?}",
        texts(&with)
    );
    let hit = with
        .iter()
        .find(|r| r.pass == PASS_ID_A8)
        .unwrap_or_else(|| panic!("a8 did not find it: {:?}", texts(&with)));
    assert_eq!(hit.message77(), &m77);
    assert_eq!(
        unpack77(hit.message77()).as_deref(),
        Some("<...> K1ABC/R RR73")
    );
}

const SNR_HASHED: f64 = -22.0;

/// a7 on a corpus laid out as `<dir>/prev.wav` (`K1ABC W9XYZ -10`, strong) and
/// `<dir>/m<snr>/cur_<nn>.wav` (`K1ABC W9XYZ RR73` at that SNR, same frequency and
/// DT). Prints, per SNR, how many trials decode the RR73 without the previous
/// cycle and with it, and how many of the latter came from a7.
/// `MFSK_A7_CORPUS=<dir> cargo test --release --test ft8_list_decode a7_measure -- --ignored --nocapture`
#[test]
#[ignore = "measurement, needs MFSK_A7_CORPUS"]
fn a7_measure() {
    let Ok(dir) = std::env::var("MFSK_A7_CORPUS") else {
        return;
    };
    let dir = PathBuf::from(dir);
    let prev_audio = load_wav_i16(dir.join("prev.wav"));
    let prev = d3(&prev_audio, None).decode().results;
    assert!(
        prev.iter()
            .any(|r| unpack77(r.message77()).as_deref() == Some("K1ABC W9XYZ -10")),
        "the previous cycle's signal must decode"
    );
    let mut sub: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir())
        .collect();
    sub.sort();
    for s in sub {
        let (mut plain, mut with, mut by_a7, mut extra) = (0, 0, 0, 0);
        let files = wavs(&s);
        for f in &files {
            let audio = load_wav_i16(f);
            plain += found(
                &d3(&audio, None).decode().results,
                "K1ABC W9XYZ RR73",
                PASS_ID_A7,
            )
            .0 as u32;
            let r = d3(&audio, None).previous_cycle(&prev).decode().results;
            let (a, b) = found(&r, "K1ABC W9XYZ RR73", PASS_ID_A7);
            with += a as u32;
            by_a7 += b as u32;
            extra += r
                .iter()
                .filter(|r| r.pass == PASS_ID_A7)
                .filter(|r| unpack77(r.message77()).as_deref() != Some("K1ABC W9XYZ RR73"))
                .count() as u32;
            println!(
                "A7ROW {} {} {} {}",
                s.file_name().unwrap().to_string_lossy(),
                f.file_name().unwrap().to_string_lossy(),
                a as u8,
                b as u8
            );
        }
        println!(
            "A7 {}: {} files, plain {plain}, with previous cycle {with} (a7 {by_a7}), wrong a7 decodes {extra}",
            s.file_name().unwrap().to_string_lossy(),
            files.len()
        );
    }
}

/// a8 on `<dir>/m<snr>/*.wav` holding `K1ABC W9XYZ R-12` at 1500 Hz, with MyCall
/// K1ABC, HisCall W9XYZ, HisGrid EN37 and the QSO frequency 1500 Hz given.
/// `MFSK_A8_CORPUS=<dir> ... a8_measure -- --ignored --nocapture`
#[test]
#[ignore = "measurement, needs MFSK_A8_CORPUS"]
fn a8_measure() {
    let Ok(dir) = std::env::var("MFSK_A8_CORPUS") else {
        return;
    };
    let hint = ApHint::new()
        .with_call1("K1ABC")
        .with_call2("W9XYZ")
        .with_grid("EN37");
    let want = std::env::var("MFSK_A8_WANT").unwrap_or_else(|_| "K1ABC W9XYZ R-12".into());
    let mut sub: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir())
        .collect();
    sub.sort();
    for s in sub {
        let (mut ap, mut by_a8, mut extra) = (0, 0, 0);
        let files = wavs(&s);
        for f in &files {
            let audio = load_wav_i16(f);
            let r = d3(&audio, Some(&hint)).freq_hint(1500.0).decode().results;
            let (a, b) = found(&r, &want, PASS_ID_A8);
            ap += a as u32;
            by_a8 += b as u32;
            extra += r
                .iter()
                .filter(|r| unpack77(r.message77()).as_deref() != Some(want.as_str()))
                .count() as u32;
            println!(
                "A8ROW {} {} {} {}",
                s.file_name().unwrap().to_string_lossy(),
                f.file_name().unwrap().to_string_lossy(),
                a as u8,
                b as u8
            );
        }
        println!(
            "A8 {}: {} files, decoded {ap} (a8 {by_a8}), other decodes {extra}",
            s.file_name().unwrap().to_string_lossy(),
            files.len()
        );
    }
}

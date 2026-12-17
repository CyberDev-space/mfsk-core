//! A message looked for again as it was sent one cycle earlier: the test FT8's a7 list decoder
//! puts to it where the list itself finds nothing (`DecodeRequest::<Ft8>::list_repeat`,
//! `Ft8Extras::a7_repeat`), and FT4's repeat to a message of its last four cycles
//! (`Ft4Extras::repeat`, [`crate::ft4::repeat`]).
//!
//! The idea is JTDX's (`lib/ft8sd1.f90` and `lib/ft8sd.f90` of JTDX 2.2.159): a station that
//! was decoded one cycle earlier and is not decoded now has most likely sent the same message
//! again, so that message is tried, as it is, on the signal at its place. JTDX counts how many
//! of the strongest tones are the message's own, against thresholds chosen by the kind of
//! message. The test here is another one, and asks more.
//!
//! The codeword of the message is laid against the bit metrics of the signal, the 97 check
//! bits (CRC and parity) apart from the 77 message bits. The code is linear and its generator
//! dense, so another message, be it the next one of the same two stations with one bit of the
//! report changed, has about half of the check bits different: the check bits are what tells
//! the message from every other one. The message bits, most of which the messages of one pair
//! share, tell that the pair's signal is there at all.
//!
//! Each part gives a figure: the sum of its bits' metrics, each taken with the
//! sign the codeword gives the bit, over the root of the sum of their squares. For a codeword
//! that has nothing to do with the signal the signs are a coin's, and the figure is about a
//! standard normal number whatever the metrics are; that is what lets one threshold serve a
//! strong signal and a weak one, and what gives a threshold its meaning: a wrong message
//! passes a check figure of 3.75 about once in ten thousand tries.
//!
//! The metrics the figures are taken on are the caller's choice. FT8 takes `llrd`, the metric
//! of single symbols with each bit's difference divided by the larger of its two tones
//! (`bmetd` of `ft8b.f90`): bounded bit by bit, it does not let the few symbols that a fade
//! or a neighbour makes strong outweigh the rest, and on recordings it finds a third more
//! repeats than `llra` does at the same share of false ones.

#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
// needed with no std in the graph; a dep linking std makes f32's own methods shadow it
use num_traits::Float;

/// The least the two figures of a message of the cycle before may be for it to be taken as
/// sent again (`DecodeRequest::<Ft8>::list_repeat`). See the [module](self) for what the
/// figures are.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ListRepeat {
    /// The least the figure of the check bits (CRC and parity) may be: what a wrong message
    /// passes by chance, as a standard normal number does.
    pub check: f32,
    /// The least the figure of the message bits may be: without them the first half of the
    /// transmission may be anything.
    pub message: f32,
}

impl ListRepeat {
    /// Whether `codeword`, whose first `message_bits` bits are the message, is borne out by
    /// the bit metrics `llr` (positive for a 1).
    // FT8's list decoder and FT4's repeat are the callers, and they are built with an FFT
    // backend only.
    #[cfg_attr(
        not(all(
            any(feature = "ft8", feature = "ft4"),
            any(feature = "fft-rustfft", feature = "fft-extern")
        )),
        allow(dead_code)
    )]
    pub(crate) fn accepts(self, codeword: &[u8], llr: &[f32], message_bits: usize) -> bool {
        agreement(&codeword[message_bits..], &llr[message_bits..]) >= self.check
            && agreement(&codeword[..message_bits], &llr[..message_bits]) >= self.message
    }
}

/// How far the metrics `llr` (positive for a 1) bear out `bits`: the sum of the metrics, each
/// with the sign its bit gives it, over the root of the sum of their squares. 0 when the
/// metrics are all zero.
#[cfg_attr(
    not(all(
        any(feature = "ft8", feature = "ft4"),
        any(feature = "fft-rustfft", feature = "fft-extern")
    )),
    allow(dead_code)
)]
pub(crate) fn agreement(bits: &[u8], llr: &[f32]) -> f32 {
    let (mut sum, mut squares) = (0.0f32, 0.0f32);
    for (&bit, &l) in bits.iter().zip(llr) {
        sum += if bit == 1 { l } else { -l };
        squares += l * l;
    }
    if squares > 0.0 {
        sum / squares.sqrt()
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    /// xorshift64: the tests' coin.
    fn next(seed: &mut u64) -> u64 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        *seed
    }

    #[test]
    fn metrics_that_agree_give_the_root_of_their_number() {
        let bits = [1u8, 0, 1, 1, 0, 0, 1, 0, 1];
        let llr: Vec<f32> = bits
            .iter()
            .map(|&b| if b == 1 { 2.0 } else { -2.0 })
            .collect();
        assert!((agreement(&bits, &llr) - 3.0).abs() < 1e-6);
        let against: Vec<f32> = llr.iter().map(|l| -l).collect();
        assert!((agreement(&bits, &against) + 3.0).abs() < 1e-6);
        assert_eq!(agreement(&bits, &[0.0; 9]), 0.0);
    }

    #[test]
    fn the_figure_does_not_depend_on_the_scale_of_the_metrics() {
        let bits = [1u8, 0, 0, 1, 1, 0, 1, 0];
        let llr = [0.7f32, -1.9, 0.4, 2.2, -0.3, -1.1, 0.9, 0.2];
        let louder: Vec<f32> = llr.iter().map(|l| l * 40.0).collect();
        assert!((agreement(&bits, &llr) - agreement(&bits, &louder)).abs() < 1e-5);
    }

    #[test]
    fn bits_that_have_nothing_to_do_with_the_metrics_give_a_standard_normal_number() {
        // 20 000 words of 97 bits against metrics of uneven size: the figures have mean 0 and
        // variance 1, and their tail is the normal one (3.75 is passed 8.8 times in 100 000).
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let llr: Vec<f32> = (0..97)
            .map(|_| ((next(&mut seed) >> 40) as f32 / (1u64 << 24) as f32) * 4.0 - 2.0)
            .collect();
        let (mut sum, mut squares, mut over) = (0.0f64, 0.0f64, 0);
        let n = 20_000;
        for _ in 0..n {
            let bits: Vec<u8> = (0..97).map(|_| (next(&mut seed) >> 33 & 1) as u8).collect();
            let z = f64::from(agreement(&bits, &llr));
            sum += z;
            squares += z * z;
            over += usize::from(z >= 3.75);
        }
        let mean = sum / f64::from(n);
        let variance = squares / f64::from(n) - mean * mean;
        assert!(mean.abs() < 0.03, "mean {mean}");
        assert!((variance - 1.0).abs() < 0.05, "variance {variance}");
        assert!(over <= 8, "{over} of {n} over 3.75");
    }

    #[test]
    fn a_repeat_needs_both_figures() {
        // 6 message bits and 10 check bits, the metrics all of one size: the figures are
        // the bits that agree less the bits that do not, over the root of their number.
        let codeword = [1u8, 0, 1, 1, 0, 1, 0, 0, 1, 1, 0, 1, 0, 1, 1, 0];
        let clean: Vec<f32> = codeword
            .iter()
            .map(|&b| if b == 1 { 1.0 } else { -1.0 })
            .collect();
        let bounds = ListRepeat {
            check: 2.5,
            message: 1.5,
        };
        assert!(bounds.accepts(&codeword, &clean, 6));
        // One check bit against: (9 - 1) / sqrt(10) = 2.53 still passes; two do not.
        let mut llr = clean.clone();
        llr[8] = -llr[8];
        assert!(bounds.accepts(&codeword, &llr, 6));
        llr[11] = -llr[11];
        assert!(!bounds.accepts(&codeword, &llr, 6));
        // One message bit against: (5 - 1) / sqrt(6) = 1.63 passes; two do not.
        let mut llr = clean.clone();
        llr[0] = -llr[0];
        assert!(bounds.accepts(&codeword, &llr, 6));
        llr[3] = -llr[3];
        assert!(!bounds.accepts(&codeword, &llr, 6));
    }
}

//! What a cell of FT8's coarse search spectrogram holds, pass by pass: JTDX's choice
//! (`lib/sync8.f90:20-63` of JTDX 2.2.159) beside WSJT-X's.
//!
//! WSJT-X's search (`sync8.f90`) scores the Costas arrays on the power of each bin of the
//! spectra of 1920-sample frames, `real(cx(i))**2 + aimag(cx(i))**2`, in every pass of a decode
//! that subtracts. JTDX changes the cell from pass to pass: the magnitude in passes 1, 4 and 7,
//! the power in 2, 5 and 8, and `|re| + |im|` in 3, 6 and 9. (It changes the frame of a spectrum
//! and the sync metric as well, `sync8.f90:24-28` and `:116-155`; of those only the symbols of a
//! `CQ` are taken, on WSJT-X's metric: `DecodeRequest::<Ft8>::search_cq`.)
//! The magnitude and `|re| + |im|` grow with the amplitude and the power with its square, so in
//! those two passes a strong tone among the bins the search takes for a signal's noise weighs
//! less against the signal, and each pass ranks what the passes before it left by another
//! figure.

/// What a cell of FT8's coarse search spectrogram holds in each pass of a decode
/// (`DecodeRequest::<Ft8>::search_cells`, `Ft8Extras::search_cells`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum SearchCells {
    /// The power in every pass, as WSJT-X (`sync8.f90`: `s(i,j)=real(cx(i))**2 + aimag(cx(i))**2`).
    #[default]
    Power,
    /// JTDX's (`lib/sync8.f90:20-63` of JTDX 2.2.159): the magnitude in the first pass of every
    /// three, the power in the second, `|re| + |im|` in the third. A single pass is the first.
    ByPass,
}

/// What a cell holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(any(not(feature = "ft8"), feature = "old-s3-flow"), allow(dead_code))]
pub(crate) enum Cell {
    Power,
    Magnitude,
    AbsSum,
}

impl SearchCells {
    /// The cell of pass `pass`, counted from 0: JTDX's passes 1, 4, 7 are 0, 3, 6 here.
    #[cfg_attr(any(not(feature = "ft8"), feature = "old-s3-flow"), allow(dead_code))]
    pub(crate) fn cell(self, pass: usize) -> Cell {
        match (self, pass % 3) {
            (SearchCells::Power, _) | (SearchCells::ByPass, 1) => Cell::Power,
            (SearchCells::ByPass, 0) => Cell::Magnitude,
            (SearchCells::ByPass, _) => Cell::AbsSum,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cells_follow_jtdx_passes() {
        let by_pass: alloc::vec::Vec<Cell> = (0..9).map(|p| SearchCells::ByPass.cell(p)).collect();
        assert_eq!(
            by_pass,
            [
                Cell::Magnitude,
                Cell::Power,
                Cell::AbsSum,
                Cell::Magnitude,
                Cell::Power,
                Cell::AbsSum,
                Cell::Magnitude,
                Cell::Power,
                Cell::AbsSum
            ]
        );
        assert!((0..9).all(|p| SearchCells::Power.cell(p) == Cell::Power));
        assert_eq!(SearchCells::default(), SearchCells::Power);
    }
}

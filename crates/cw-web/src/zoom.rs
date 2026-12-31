//! The finer picture of the zoomed waterfall for the page (FUNC8, SPEC §36). It lives in the decoder's worker, which has the sound, and longer than a
//! session, as the picture does. All arithmetic is `cw_engine::zoom`; here are only the row numbers and the buffers for the messages.

use crate::spectrum::SpectrumRows;
use cw_engine::waterfall::COLS;
use cw_engine::zoom::{Piece, Zoomer};

/// The kept sound and the finer rows waiting for the page.
#[derive(Default)]
pub struct PageZoom {
    zoomer: Zoomer,
    numbers: Vec<f64>,
    rows: Vec<f32>,
}

impl PageZoom {
    /// Chooses the piece of the band whose finer picture is made: `thin`, `first` and `cols` of `cw_engine::zoom::Piece`; `cols` 0 (or numbers no piece
    /// has) for none.
    pub fn set(&mut self, thin: u32, first: u32, cols: u32) {
        self.zoomer.set(Some(Piece { thin, first, cols }));
    }

    /// Takes the sound of the rows that wait in `spectrum`. With a piece it also makes a finer row for each: the one of the row before it, because a
    /// finer row needs the sound of the next one.
    pub fn feed(&mut self, spectrum: &mut SpectrumRows) {
        for sound in spectrum.take_sound() {
            let no = self.zoomer.sound.push(&sound);
            self.numbers.push(no as f64);
            if let Some(p) = self.zoomer.piece() {
                let at = self.rows.len();
                self.rows.resize(at + p.cols as usize, 0.0);
                self.zoomer
                    .column(no.saturating_sub(1), 1, &mut self.rows[at..]);
            }
        }
    }

    /// The numbers of the rows since the last call, one for each row of `SpectrumRows::take_db`.
    pub fn take_numbers(&mut self) -> Vec<f64> {
        std::mem::take(&mut self.numbers)
    }

    /// The finer rows since the last call, dB, `cols` for each number: the row before it.
    pub fn take_rows(&mut self) -> Vec<f32> {
        std::mem::take(&mut self.rows)
    }

    /// A column of the past made anew, dB: the loudest of the `rows` rows that end with the row `no`. Empty when the sound of it is gone or no piece is
    /// chosen.
    pub fn column(&mut self, no: f64, rows: u32) -> Vec<f32> {
        let mut out = vec![0.0; self.zoomer.piece().map_or(0, |p| p.cols as usize)];
        // a picture has at most 256 columns of a second at the slowest, 32 rows each
        if !self
            .zoomer
            .column(no.max(0.0) as u64, rows.min(64), &mut out)
        {
            out.clear();
        }
        out
    }

    /// A column of the past as today's picture draws it (FUNC8.5, `cw_engine::zoom::Zoomer::plain`): 486 bins in dB, the loudest of the `rows` rows
    /// that end with the row `no`. Empty when its sound is gone.
    pub fn plain(&mut self, no: f64, rows: u32) -> Vec<f32> {
        let mut out = vec![0.0; COLS];
        if !self.zoomer.plain(no.max(0.0) as u64, rows, &mut out) {
            out.clear();
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_engine::zoom::View;

    fn spectrum(from: usize, rows: usize) -> SpectrumRows {
        let mut s = SpectrumRows::default();
        for r in from..from + rows {
            let n = if r == 0 {
                0..1024
            } else {
                768 + 256 * r..1024 + 256 * r
            };
            let x: Vec<f32> = n
                .map(|i| (0.1 * (std::f64::consts::TAU * 700.0 * i as f64 / 8000.0).sin()) as f32)
                .collect();
            s.push(&[1e-6; 513], r as f64 * 0.032);
            s.push_sound(&x);
        }
        s
    }

    /// A row that came without sound before any other (a bad first event) gives its number and an empty finer row.
    #[test]
    fn a_first_row_without_sound_is_no_error() {
        let mut z = PageZoom::default();
        let p = Piece::of(View::new(600.0, 800.0));
        z.set(p.thin, p.first, p.cols);
        let mut s = SpectrumRows::default();
        s.push(&[1e-6; 513], 0.0);
        s.push_sound(&[]);
        z.feed(&mut s);
        assert_eq!(z.take_numbers(), [0.0]);
        assert_eq!(z.take_rows().len(), p.cols as usize);
    }

    #[test]
    fn a_finer_row_comes_with_the_next_row_and_is_the_one_made_again() {
        let mut z = PageZoom::default();
        z.feed(&mut spectrum(0, 10));
        // nobody zooms: only the numbers
        let numbers: Vec<f64> = (4..14).map(f64::from).collect();
        assert_eq!(z.take_numbers(), numbers);
        assert!(z.take_rows().is_empty() && z.column(12.0, 1).is_empty());
        let p = Piece::of(View::new(600.0, 800.0));
        z.set(p.thin, p.first, p.cols);
        z.feed(&mut spectrum(10, 3));
        assert_eq!(z.take_numbers(), [14.0, 15.0, 16.0]);
        let rows = z.take_rows();
        let cols = p.cols as usize;
        assert_eq!(rows.len(), 3 * cols);
        for (k, no) in [13.0, 14.0, 15.0].into_iter().enumerate() {
            assert_eq!(rows[k * cols..(k + 1) * cols], z.column(no, 1));
        }
        let tone = (700.0 / p.step_hz()).round() as usize - p.first as usize;
        assert!((z.column(12.0, 4)[tone] + 20.0).abs() < 0.2);
        // what a damaged message could ask for
        for (no, rows) in [(f64::NAN, 1), (-3.0, 1), (1e18, 1), (12.0, 0)] {
            assert!(z.column(no, rows).is_empty(), "{no} {rows}");
        }
        z.set(8, 4_000_000_000, 4_000_000_000);
        assert!(z.column(12.0, 1).is_empty());
        z.set(0, 0, 0);
        z.feed(&mut spectrum(13, 1));
        assert!(z.take_rows().is_empty());
    }

    #[test]
    fn a_column_of_the_past_has_the_bins_of_today_and_needs_its_sound() {
        let mut z = PageZoom::default();
        z.feed(&mut spectrum(0, 20));
        // a 700 Hz tone of 0.1 in the bins 26..=511 of 7.8125 Hz
        let column = z.plain(16.0, 4);
        assert_eq!(column.len(), COLS);
        let tone = (700.0f32 / 7.8125).round() as usize - 26;
        let top = (0..COLS).max_by(|&a, &b| column[a].total_cmp(&column[b]));
        assert_eq!(top, Some(tone));
        for (no, rows) in [(f64::NAN, 1), (16.0, 0), (16.0, 65), (1e18, 1), (900.0, 1)] {
            assert!(z.plain(no, rows).is_empty(), "{no} {rows}");
        }
    }
}

//! Rows and columns that a driver adds to make a page as large as was asked for.
//!
//! They have one value from end to end, up to the picture's edge. So can white paper that is
//! brighter than the scanner measures, so more is asked for: at one end of the first row of
//! filler the scanner's inside, or paper that is not as white, stops from one row to the next.
//! An edge that was scanned is blurred over a row or two.
//!
//! Columns are only told from paper: white ones beside the scanner's dark inside are what a white
//! sheet looks like that lies at the side.

/// Pixels in memory, row after row.
#[derive(Clone, Copy)]
pub struct Pixels<'a> {
    pub data: &'a [u8],
    pub width: usize,
    pub height: usize,
    /// Bytes a pixel.
    pub channels: usize,
    /// The picture was a JPEG, which blurs the border between page and filler.
    pub blurred: bool,
}

/// The part of a picture that was scanned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Kept {
    pub left: usize,
    pub top: usize,
    pub width: usize,
    pub height: usize,
}

/// Fewer lines than this are left alone.
const FEWEST: usize = 8;
/// Lines of filler that a JPEG may have blurred: one of its blocks.
const BLOCK: usize = 16;
/// How far a JPEG's filler may be from one value.
const UNEVEN: u8 = 2;
/// How far a JPEG may put the last row of a page from the one before it.
const RINGS: f32 = 3.0;
/// Smallest difference between filler and what it borders on.
const JUMP: f32 = 4.0;
/// How far from the middle the pixels at the end of a line may be to be the scanner's inside or
/// bare paper, and not a picture.
const EVEN: f32 = 25.0;
/// Darker than this may be the scanner's inside.
const DARK: f32 = 60.0;

/// Lines read from one side inward: `v` counts them, `u` runs along them.
struct Lines<'a> {
    pixels: Pixels<'a>,
    kept: Kept,
    /// Top, right, bottom, left.
    side: usize,
}

impl Lines<'_> {
    /// How long a line is, and how many there are.
    fn size(&self) -> (usize, usize) {
        if self.side.is_multiple_of(2) {
            (self.kept.width, self.kept.height)
        } else {
            (self.kept.height, self.kept.width)
        }
    }

    fn at(&self, u: usize, v: usize) -> &[u8] {
        let k = self.kept;
        let (x, y) = match self.side {
            0 => (u, v),
            1 => (k.width - 1 - v, u),
            2 => (u, k.height - 1 - v),
            _ => (v, u),
        };
        let p = self.pixels;
        let start = ((k.top + y) * p.width + k.left + x) * p.channels;
        &p.data[start..start + p.channels]
    }

    fn bright(&self, u: usize, v: usize) -> f32 {
        let p = self.at(u, v);
        p.iter().map(|&c| c as f32).sum::<f32>() / p.len() as f32
    }

    /// The first line from `v` on that is not filler, by the part `along` of it, when what is
    /// there is even and ends without a blur.
    fn stop(&self, v: usize, along: std::ops::Range<usize>, value: f32) -> Option<usize> {
        let count = along.len() as f32;
        let mean = |v: usize| along.clone().map(|u| self.bright(u, v)).sum::<f32>() / count;
        let blurred = if self.pixels.blurred { BLOCK } else { 0 };
        let end = (v..=v + blurred).find(|&v| (mean(v) - value).abs() >= JUMP)?;
        let (last, before) = (mean(end), mean(end + 1));
        let jump = (before - value).abs();
        let odd = (end..end + 2)
            .flat_map(|v| along.clone().map(move |u| (u, v)))
            .filter(|&(u, v)| (self.bright(u, v) - before).abs() > EVEN)
            .count() as f32;
        let same = if self.pixels.blurred { RINGS } else { 1.0 };
        let sharp = (last - before).abs() <= (jump * 0.1).max(same);
        let paper = self.side.is_multiple_of(2) || before >= DARK;
        (sharp && paper && jump >= JUMP && odd <= count * 0.2).then_some(end)
    }

    /// How many lines of filler there are.
    fn filler(&self) -> usize {
        let (along, deep) = self.size();
        if along < 64 || deep < 64 {
            return 0;
        }
        let value = self.at(0, 0);
        let uneven = if self.pixels.blurred { UNEVEN } else { 0 };
        let is = |p: &[u8]| p.iter().zip(value).all(|(a, b)| a.abs_diff(*b) <= uneven);
        let exact = (0..deep)
            .take_while(|&v| (0..along).all(|u| is(self.at(u, v))))
            .count();
        if exact < FEWEST || exact + BLOCK + 4 > deep {
            return 0;
        }
        let value = self.bright(0, 0);
        // The narrower part is for a sheet nearly as wide as the picture.
        [33, 200]
            .iter()
            .flat_map(|share| {
                let part = (along / share).max(8);
                [0..part, along - part..along]
            })
            .find_map(|part| self.stop(exact, part, value))
            .unwrap_or(0)
    }
}

/// What is left of a picture without its filler.
pub fn kept(pixels: Pixels) -> Kept {
    let mut kept = Kept {
        left: 0,
        top: 0,
        width: pixels.width,
        height: pixels.height,
    };
    // Rows before columns: a column can be told once the rows of filler are gone.
    for side in [2, 0, 1, 3] {
        let cut = Lines { pixels, kept, side }.filler();
        match side {
            0 => (kept.top, kept.height) = (cut, kept.height - cut),
            1 => kept.width -= cut,
            2 => kept.height -= cut,
            _ => (kept.left, kept.width) = (cut, kept.width - cut),
        }
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A gray picture of 200 x 300 from a rule for each pixel.
    fn cut(at: impl Fn(usize, usize) -> u8) -> Kept {
        let data: Vec<u8> = (0..300)
            .flat_map(|y| (0..200).map(move |x| (x, y)))
            .map(|(x, y)| at(x, y))
            .collect();
        kept(Pixels {
            data: &data,
            width: 200,
            height: 300,
            channels: 1,
            blurred: false,
        })
    }

    fn part(left: usize, top: usize, width: usize, height: usize) -> Kept {
        Kept {
            left,
            top,
            width,
            height,
        }
    }

    /// Paper with a little noise.
    fn paper(x: usize, y: usize) -> u8 {
        240 + ((x * 7 + y * 13) % 5) as u8
    }

    #[test]
    fn filler_on_every_side_is_cut_to_the_row() {
        assert_eq!(
            cut(|x, y| if y >= 210 { 255 } else { paper(x, y) }),
            part(0, 0, 200, 210)
        );
        assert_eq!(
            cut(|x, y| if y < 20 || x >= 150 { 0 } else { paper(x, y) }),
            part(0, 20, 150, 280)
        );
        assert_eq!(
            cut(|x, y| if x < 33 { 255 } else { paper(x, y) }),
            part(33, 0, 167, 300)
        );
        // The rows go first, and the columns beside what is left.
        let corner = cut(|x, y| {
            if x >= 120 || y >= 180 {
                255
            } else {
                paper(x, y)
            }
        });
        assert_eq!(corner, part(0, 0, 120, 180));
    }

    #[test]
    fn the_inside_beside_white_paper_tells_where_filler_starts() {
        let beside = |x: usize, y: usize| if x < 120 { 255 } else { 20 + (y % 3) as u8 };
        assert_eq!(
            cut(|x, y| if y >= 210 { 255 } else { beside(x, y) }),
            part(0, 0, 200, 210)
        );
    }

    #[test]
    fn white_paper_is_not_filler() {
        let whole = part(0, 0, 200, 300);
        // Nothing but white.
        assert_eq!(cut(|_, _| 255), whole);
        // Print that ends inside the page.
        let print = |x: usize, y: usize| (10..190).contains(&x) && y < 150;
        assert_eq!(cut(|x, y| if print(x, y) { 30 } else { 255 }), whole);
        // A band printed to the edges, whose scanned edge is blurred over one row.
        let band = cut(|_, y| match y {
            0..150 => 40,
            150 => 150,
            _ => 255,
        });
        assert_eq!(band, whole);
        let pale = cut(|_, y| match y {
            0..150 => 215,
            150 => 233,
            _ => 255,
        });
        assert_eq!(pale, whole);
        // A picture printed to the edges.
        let picture = cut(|x, y| if y < 150 { (x * 11 % 200) as u8 } else { 255 });
        assert_eq!(picture, whole);
    }

    #[test]
    fn a_page_with_no_more_than_a_few_even_rows_is_whole() {
        assert_eq!(
            cut(|x, y| if y >= 294 { 255 } else { paper(x, y) }),
            part(0, 0, 200, 300)
        );
    }
}

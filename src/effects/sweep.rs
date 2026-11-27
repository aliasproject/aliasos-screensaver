//! sweep: a bright band crosses the mark left to right, leaving the mark
//! behind it, which cools from the accent to its resting colour.

use super::{Ctx, progress};
use crate::grid::{Cell, Grid};

const BAND: i32 = 3;
/// Steps for the band to cross the mark (3 s).
const TRAVEL: u32 = 180;
/// Steps for a revealed cell to cool (0.6 s).
const COOL: u32 = 36;
pub const DURATION: u32 = TRAVEL + COOL;
const NOT_YET: u32 = u32::MAX;

pub struct Sweep {
    revealed_at: Vec<u32>,
    /// Columns the band covered last step, `lo..hi`.
    band: (i32, i32),
}

impl Sweep {
    pub fn new(ctx: &Ctx) -> Sweep {
        Sweep {
            revealed_at: vec![NOT_YET; ctx.homes.len()],
            band: (0, 0),
        }
    }

    pub fn step(&mut self, t: u32, ctx: &Ctx, grid: &mut Grid) {
        let b = ctx.bounds;
        // The band's leading edge runs from the mark's left edge until the
        // whole band has left the mark on the right.
        let (lead, band) = if t < TRAVEL {
            let span = (b.x1 + BAND + 1 - b.x0) as f32;
            let lead = b.x0 as f32 + span * progress(t, 0, TRAVEL);
            let hi = lead.ceil() as i32;
            (lead, (hi - BAND, hi))
        } else {
            (f32::INFINITY, (0, 0))
        };

        for x in self.band.0..self.band.1 {
            if x < band.0 || x >= band.1 {
                for y in b.y0..=b.y1 {
                    grid.set(x, y, Cell::BLANK);
                }
            }
        }

        let pal = ctx.palette;
        for (k, home) in ctx.homes.iter().enumerate() {
            if self.revealed_at[k] == NOT_YET && (home.x as f32) < lead {
                self.revealed_at[k] = t;
            }
            let at = self.revealed_at[k];
            if at != NOT_YET {
                let cool = (t - at) as f32 / COOL as f32;
                grid.set(home.x, home.y, Cell::new(home.ch, pal.accent.lerp(home.rest, cool)));
            }
        }

        let bar = Cell::new('█', pal.accent);
        for x in band.0..band.1 {
            for y in b.y0..=b.y1 {
                grid.set(x, y, bar);
            }
        }
        self.band = band;
    }
}

//! drift: every character starts somewhere random and glides home.

use super::{Ctx, NONE, index, progress};
use crate::grid::{Cell, Grid};
use crate::rng::Rng;

/// Latest start, in steps (1 s).
const MAX_DELAY: u32 = 60;
/// Time to glide home, in steps.
const TRAVEL: u32 = 150;
pub const DURATION: u32 = MAX_DELAY + TRAVEL;

pub struct Drift {
    from: Vec<(f32, f32)>,
    delay: Vec<u32>,
    /// Where each character was drawn last step, to blank it before moving.
    last: Vec<u32>,
}

impl Drift {
    pub fn new(ctx: &Ctx, mut rng: Rng) -> Drift {
        let n = ctx.homes.len();
        let mut from = Vec::with_capacity(n);
        let mut delay = Vec::with_capacity(n);
        for _ in 0..n {
            from.push((
                rng.below(ctx.cols as u32) as f32,
                rng.below(ctx.rows as u32) as f32,
            ));
            delay.push(rng.below(MAX_DELAY + 1));
        }
        Drift { from, delay, last: vec![NONE; n] }
    }

    pub fn step(&mut self, t: u32, ctx: &Ctx, grid: &mut Grid) {
        for &i in &self.last {
            if i != NONE {
                grid.set_index(i as usize, Cell::BLANK);
            }
        }
        let dim = ctx.palette.color8;
        for (k, home) in ctx.homes.iter().enumerate() {
            let p = progress(t, self.delay[k], TRAVEL).clamp(0.0, 1.0);
            // Ease-out cubic: fast start, gentle arrival; exactly 1 at p = 1.
            let e = 1.0 - (1.0 - p) * (1.0 - p) * (1.0 - p);
            let (fx, fy) = self.from[k];
            let x = (fx + (home.x as f32 - fx) * e).round() as i32;
            let y = (fy + (home.y as f32 - fy) * e).round() as i32;
            let i = index(ctx, x, y);
            if i != NONE {
                grid.set_index(i as usize, Cell::new(home.ch, dim.lerp(home.rest, e)));
            }
            self.last[k] = i;
        }
    }
}

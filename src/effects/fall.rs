//! fall: columns of the mark drop in from above, left to right, accelerate
//! like falling objects and bounce once on landing.

use super::{Ctx, NONE, index};
use crate::grid::{Cell, Grid};
use crate::rng::Rng;

/// Steps over which column start times are spread (2.5 s).
const SPREAD: u32 = 150;
/// Up to this many steps of random delay per column.
const JITTER: u32 = 6;
/// Steps from release to landing.
const DROP: u32 = 45;
/// Steps of the single bounce.
const BOUNCE: u32 = 12;
pub const DURATION: u32 = SPREAD + JITTER + DROP + BOUNCE;

pub struct Fall {
    /// Per mark column: the step it is released.
    start: Vec<u32>,
    /// Per mark column: rows it must fall so its lowest character starts
    /// just above the top edge.
    depth: Vec<i32>,
    last: Vec<u32>,
}

impl Fall {
    pub fn new(ctx: &Ctx, mut rng: Rng) -> Fall {
        let b = ctx.bounds;
        let width = if ctx.homes.is_empty() { 0 } else { (b.x1 - b.x0 + 1) as usize };
        let mut start = Vec::with_capacity(width);
        for c in 0..width {
            start.push((c as u32 * SPREAD) / width as u32 + rng.below(JITTER + 1));
        }
        let mut depth = vec![0; width];
        for home in ctx.homes {
            let c = (home.x - b.x0) as usize;
            depth[c] = depth[c].max(home.y + 1);
        }
        Fall { start, depth, last: vec![NONE; ctx.homes.len()] }
    }

    /// How far above home a column is drawn `u` steps after release
    /// (negative is up).
    fn offset(u: i32, depth: i32) -> i32 {
        if u <= 0 {
            -depth
        } else if u < DROP as i32 {
            // Distance fallen grows with the square of time: gravity.
            let f = u as f32 / DROP as f32;
            -(depth as f32 * (1.0 - f * f)).ceil() as i32
        } else if u < (DROP + BOUNCE) as i32 {
            let f = (u - DROP as i32) as f32 / BOUNCE as f32;
            -(4.0 * f * (1.0 - f)).round() as i32
        } else {
            0
        }
    }

    pub fn step(&mut self, t: u32, ctx: &Ctx, grid: &mut Grid) {
        for &i in &self.last {
            if i != NONE {
                grid.set_index(i as usize, Cell::BLANK);
            }
        }
        for (k, home) in ctx.homes.iter().enumerate() {
            let c = (home.x - ctx.bounds.x0) as usize;
            let u = (t + 1) as i32 - self.start[c] as i32;
            let y = home.y + Fall::offset(u, self.depth[c]);
            let i = index(ctx, home.x, y);
            if i != NONE {
                grid.set_index(i as usize, Cell::new(home.ch, home.rest));
            }
            self.last[k] = i;
        }
    }
}

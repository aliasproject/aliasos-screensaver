//! ripple: a ring grows from the mark's centre; cells light up in a rainbow
//! by distance as it passes, then cool to rest.

use super::Ctx;
use crate::grid::{Cell, Grid};
use crate::theme::Rgb;

/// Steps for the ring to reach the farthest cell (2.5 s).
const EXPAND: u32 = 150;
/// Steps for a lit cell to cool (0.8 s).
const COOL: u32 = 48;
pub const DURATION: u32 = EXPAND + COOL;

pub struct Ripple {
    lit_at: Vec<u32>,
    hue: Vec<Rgb>,
}

impl Ripple {
    pub fn new(ctx: &Ctx) -> Ripple {
        let b = ctx.bounds;
        let cx = (b.x0 + b.x1) as f32 / 2.0;
        let cy = (b.y0 + b.y1) as f32 / 2.0;
        // Cells are about twice as tall as wide; doubling dy makes the ring
        // round on screen rather than a tall ellipse.
        let dist = |x: i32, y: i32| {
            let dx = x as f32 - cx;
            let dy = (y as f32 - cy) * 2.0;
            (dx * dx + dy * dy).sqrt()
        };
        let far = ctx
            .homes
            .iter()
            .map(|h| dist(h.x, h.y))
            .fold(1.0f32, f32::max);
        let mut lit_at = Vec::with_capacity(ctx.homes.len());
        let mut hue = Vec::with_capacity(ctx.homes.len());
        for h in ctx.homes {
            let d = dist(h.x, h.y);
            // First step whose radius, (t + 1) * (far + 1) / EXPAND, reaches d.
            let t = (d * EXPAND as f32 / (far + 1.0)).ceil() as u32;
            lit_at.push(t.saturating_sub(1).min(EXPAND - 1));
            hue.push(ctx.palette.ramp(d / far));
        }
        Ripple { lit_at, hue }
    }

    pub fn step(&mut self, t: u32, ctx: &Ctx, grid: &mut Grid) {
        for (k, home) in ctx.homes.iter().enumerate() {
            if t >= self.lit_at[k] {
                let cool = (t - self.lit_at[k]) as f32 / COOL as f32;
                grid.set(home.x, home.y, Cell::new(home.ch, self.hue[k].lerp(home.rest, cool)));
            }
        }
    }
}

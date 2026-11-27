//! glow: the mark appears dim, a soft diagonal highlight passes over it
//! twice, then it warms to its resting colours.

use super::{Ctx, progress};
use crate::grid::{Cell, Grid};

/// Steps per highlight pass (1.5 s).
const PASS: u32 = 90;
const PASSES: u32 = 2;
/// Half the highlight's width, in cells (8 wide).
const HALF: f32 = 4.0;
/// Steps to fade to resting colours afterwards.
const SETTLE: u32 = 30;
pub const DURATION: u32 = PASS * PASSES + SETTLE;

pub struct Glow {
    /// Each cell's position along the diagonal the band travels.
    along: Vec<f32>,
    far: f32,
}

impl Glow {
    pub fn new(ctx: &Ctx) -> Glow {
        let b = ctx.bounds;
        // x + 2y: cells are about twice as tall as wide, so this runs at 45
        // degrees on screen.
        let along: Vec<f32> = ctx
            .homes
            .iter()
            .map(|h| ((h.x - b.x0) + 2 * (h.y - b.y0)) as f32)
            .collect();
        let far = along.iter().copied().fold(0.0, f32::max);
        Glow { along, far }
    }

    pub fn step(&mut self, t: u32, ctx: &Ctx, grid: &mut Grid) {
        let pal = ctx.palette;
        if t < PASS * PASSES {
            // The band enters fully off one corner and leaves off the other.
            let centre = -2.0 * HALF + (self.far + 4.0 * HALF) * progress(t % PASS, 0, PASS);
            for (k, home) in ctx.homes.iter().enumerate() {
                let d = (self.along[k] - centre).abs();
                let glow = if d < HALF {
                    let q = 1.0 - d / HALF;
                    q * q * (3.0 - 2.0 * q)
                } else {
                    0.0
                };
                grid.set(home.x, home.y, Cell::new(home.ch, pal.color8.lerp(pal.foreground, glow)));
            }
        } else {
            let f = progress(t, PASS * PASSES, SETTLE);
            for home in ctx.homes {
                grid.set(home.x, home.y, Cell::new(home.ch, pal.color8.lerp(home.rest, f)));
            }
        }
    }
}

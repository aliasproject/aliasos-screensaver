//! unscramble: every cell of the mark flickers through random glyphs, then
//! locks to its true character with a short accent flash.

use super::Ctx;
use crate::grid::{Cell, Grid};
use crate::rng::Rng;

/// Glyphs shown while scrambled.
pub const POOL: [char; 32] = [
    '░', '▒', '▓', '▖', '▗', '▘', '▝', '▚', '▞', '▀', '▄', '▌', '▐', '▙', '▟', '!', '#', '$', '%',
    '&', '*', '+', '/', ':', ';', '<', '=', '>', '?', '@', '^', '~',
];
/// Cells lock at a random step within this window (3 s).
const LOCK_WINDOW: u32 = 180;
/// The accent flash on locking (150 ms).
const FLASH: u32 = 9;
/// Fade from accent to resting colour after the flash.
const SETTLE: u32 = 15;
pub const DURATION: u32 = LOCK_WINDOW + FLASH + SETTLE;

pub struct Unscramble {
    lock_at: Vec<u32>,
    next_change: Vec<u32>,
    glyph: Vec<char>,
    rng: Rng,
}

impl Unscramble {
    pub fn new(ctx: &Ctx, mut rng: Rng) -> Unscramble {
        let n = ctx.homes.len();
        let lock_at = (0..n).map(|_| rng.below(LOCK_WINDOW)).collect();
        Unscramble {
            lock_at,
            next_change: vec![0; n],
            glyph: vec![POOL[0]; n],
            rng,
        }
    }

    pub fn step(&mut self, t: u32, ctx: &Ctx, grid: &mut Grid) {
        let pal = ctx.palette;
        for (k, home) in ctx.homes.iter().enumerate() {
            let cell = if t < self.lock_at[k] {
                if t >= self.next_change[k] {
                    self.glyph[k] = POOL[self.rng.below(POOL.len() as u32) as usize];
                    self.next_change[k] = t + 3 + self.rng.below(4);
                }
                Cell::new(self.glyph[k], pal.color8)
            } else {
                let age = t - self.lock_at[k];
                let fg = if age < FLASH {
                    pal.accent
                } else {
                    pal.accent
                        .lerp(home.rest, (age + 1 - FLASH) as f32 / SETTLE as f32)
                };
                Cell::new(home.ch, fg)
            };
            grid.set(home.x, home.y, cell);
        }
    }
}

//! The six reveal effects.
//!
//! Each effect is a state machine stepped at a fixed 60 steps per second. It
//! allocates its state once in `new` (sized to the mark and grid), then
//! `step(t)` for `t` in `0..kind.duration()` writes into the grid. After the
//! last step the grid holds exactly the resting mark. Durations are fixed per
//! effect, not per grid, so every display finishes at the same moment.

mod drift;
mod fall;
mod glow;
mod ripple;
mod sweep;
mod unscramble;

use crate::grid::Grid;
use crate::rng::Rng;
use crate::theme::{Palette, Rgb};

/// Simulation steps per second.
pub const STEPS_PER_SECOND: u32 = 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Drift,
    Sweep,
    Fall,
    Unscramble,
    Ripple,
    Glow,
}

impl Kind {
    pub const ALL: [Kind; 6] = [
        Kind::Drift,
        Kind::Sweep,
        Kind::Fall,
        Kind::Unscramble,
        Kind::Ripple,
        Kind::Glow,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Drift => "drift",
            Kind::Sweep => "sweep",
            Kind::Fall => "fall",
            Kind::Unscramble => "unscramble",
            Kind::Ripple => "ripple",
            Kind::Glow => "glow",
        }
    }

    pub fn from_name(name: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.name() == name)
    }

    /// Steps from the first frame to the resting mark.
    pub fn duration(self) -> u32 {
        match self {
            Kind::Drift => drift::DURATION,
            Kind::Sweep => sweep::DURATION,
            Kind::Fall => fall::DURATION,
            Kind::Unscramble => unscramble::DURATION,
            Kind::Ripple => ripple::DURATION,
            Kind::Glow => glow::DURATION,
        }
    }

    /// Picks the next effect at random, never the one just shown (unless it
    /// is the only choice).
    pub fn pick(rng: &mut Rng, previous: Option<Kind>, pinned: Option<Kind>) -> Kind {
        if let Some(k) = pinned {
            return k;
        }
        match previous {
            None => Kind::ALL[rng.below(6) as usize],
            Some(prev) => {
                let others: [Kind; 5] = {
                    let mut out = [Kind::Drift; 5];
                    let mut n = 0;
                    for k in Kind::ALL {
                        if k != prev {
                            out[n] = k;
                            n += 1;
                        }
                    }
                    out
                };
                others[rng.below(5) as usize]
            }
        }
    }
}

/// A character's home: where it rests and in what colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Home {
    pub x: i32,
    pub y: i32,
    pub ch: char,
    pub rest: Rgb,
}

/// Inclusive bounds of the homes on the grid.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Bounds {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

/// Everything an effect reads but does not own.
pub struct Ctx<'a> {
    pub homes: &'a [Home],
    pub palette: &'a Palette,
    pub cols: usize,
    pub rows: usize,
    pub bounds: Bounds,
}

pub enum Effect {
    Drift(drift::Drift),
    Sweep(sweep::Sweep),
    Fall(fall::Fall),
    Unscramble(unscramble::Unscramble),
    Ripple(ripple::Ripple),
    Glow(glow::Glow),
}

impl Effect {
    pub fn new(kind: Kind, ctx: &Ctx, rng: Rng) -> Effect {
        match kind {
            Kind::Drift => Effect::Drift(drift::Drift::new(ctx, rng)),
            Kind::Sweep => Effect::Sweep(sweep::Sweep::new(ctx)),
            Kind::Fall => Effect::Fall(fall::Fall::new(ctx, rng)),
            Kind::Unscramble => Effect::Unscramble(unscramble::Unscramble::new(ctx, rng)),
            Kind::Ripple => Effect::Ripple(ripple::Ripple::new(ctx)),
            Kind::Glow => Effect::Glow(glow::Glow::new(ctx)),
        }
    }

    pub fn step(&mut self, t: u32, ctx: &Ctx, grid: &mut Grid) {
        match self {
            Effect::Drift(e) => e.step(t, ctx, grid),
            Effect::Sweep(e) => e.step(t, ctx, grid),
            Effect::Fall(e) => e.step(t, ctx, grid),
            Effect::Unscramble(e) => e.step(t, ctx, grid),
            Effect::Ripple(e) => e.step(t, ctx, grid),
            Effect::Glow(e) => e.step(t, ctx, grid),
        }
    }
}

/// Marks "no cell" in per-character position lists.
pub(crate) const NONE: u32 = u32::MAX;

/// Progress of `t` through a span of `len` steps that starts at `start`,
/// counting the step itself as done, clamped to 0..=1.
#[inline]
pub(crate) fn progress(t: u32, start: u32, len: u32) -> f32 {
    ((t + 1) as f32 - start as f32) / len as f32
}

#[inline]
pub(crate) fn index(ctx: &Ctx, x: i32, y: i32) -> u32 {
    if x >= 0 && y >= 0 && (x as usize) < ctx.cols && (y as usize) < ctx.rows {
        (y as usize * ctx.cols + x as usize) as u32
    } else {
        NONE
    }
}

/// The glyphs unscramble can show, for warming glyph caches.
pub fn unscramble_pool() -> impl Iterator<Item = char> {
    unscramble::POOL.into_iter()
}

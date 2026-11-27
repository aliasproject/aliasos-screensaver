//! A scene: one grid, the mark placed on it, and the effect playing there.
//! Overlay mode keeps one scene per display; headless mode has one.

use crate::effects::{Bounds, Ctx, Effect, Home, Kind};
use crate::grid::{Cell, Grid};
use crate::mark::Mark;
use crate::rng::Rng;
use crate::theme::Palette;

/// The pause after an effect, in steps (8 s).
pub const REST_STEPS: u32 = 8 * crate::effects::STEPS_PER_SECOND;

pub struct Scene {
    grid: Grid,
    homes: Vec<Home>,
    bounds: Bounds,
    palette: Palette,
    effect: Option<(Kind, Effect)>,
    t: u32,
}

impl Scene {
    pub fn new(cols: usize, rows: usize, mark: &Mark, palette: &Palette) -> Scene {
        // Centre the block; parts that do not fit are simply not drawn.
        let ox = (cols as i32 - mark.width as i32).div_euclid(2);
        let oy = (rows as i32 - mark.height as i32).div_euclid(2);
        let homes: Vec<Home> = mark
            .glyphs
            .iter()
            .map(|g| Home {
                x: ox + i32::from(g.x),
                y: oy + i32::from(g.y),
                ch: g.ch,
                rest: palette.rest(usize::from(g.y), mark.height),
            })
            .filter(|h| h.x >= 0 && h.y >= 0 && (h.x as usize) < cols && (h.y as usize) < rows)
            .collect();
        let bounds = homes.iter().fold(None, |acc: Option<Bounds>, h| {
            Some(match acc {
                None => Bounds { x0: h.x, y0: h.y, x1: h.x, y1: h.y },
                Some(b) => Bounds {
                    x0: b.x0.min(h.x),
                    y0: b.y0.min(h.y),
                    x1: b.x1.max(h.x),
                    y1: b.y1.max(h.y),
                },
            })
        });
        Scene {
            grid: Grid::new(cols, rows),
            homes,
            bounds: bounds.unwrap_or_default(),
            palette: palette.clone(),
            effect: None,
            t: 0,
        }
    }

    fn ctx(&self) -> Ctx<'_> {
        Ctx {
            homes: &self.homes,
            palette: &self.palette,
            cols: self.grid.cols(),
            rows: self.grid.rows(),
            bounds: self.bounds,
        }
    }

    /// Begins an effect. This is the only place effect state is allocated.
    pub fn start(&mut self, kind: Kind, seed: u64) {
        let effect = Effect::new(kind, &self.ctx(), Rng::new(seed));
        self.effect = Some((kind, effect));
        self.t = 0;
    }

    /// Advances one step. The first step also wipes whatever the grid held,
    /// so each effect starts from the background. Returns true once the
    /// effect has played out (and from then on does nothing).
    pub fn step(&mut self) -> bool {
        self.grid.begin_step();
        let Some((kind, mut effect)) = self.effect.take() else {
            self.grid.end_step();
            return true;
        };
        if self.t >= kind.duration() {
            self.effect = Some((kind, effect));
            self.grid.end_step();
            return true;
        }
        if self.t == 0 {
            self.grid.clear();
        }
        let ctx = Ctx {
            homes: &self.homes,
            palette: &self.palette,
            cols: self.grid.cols(),
            rows: self.grid.rows(),
            bounds: self.bounds,
        };
        effect.step(self.t, &ctx, &mut self.grid);
        self.grid.end_step();
        self.t += 1;
        let done = self.t >= kind.duration();
        self.effect = Some((kind, effect));
        done
    }

    /// Jumps straight to the resting mark (a display that appears between
    /// effects).
    pub fn show_rest(&mut self) {
        self.effect = None;
        self.grid.begin_step();
        self.grid.clear();
        for h in &self.homes {
            self.grid.set(h.x, h.y, Cell::new(h.ch, h.rest));
        }
        self.grid.end_step();
    }

    pub fn grid(&self) -> &Grid {
        &self.grid
    }

    pub fn kind(&self) -> Option<Kind> {
        self.effect.as_ref().map(|(k, _)| *k)
    }

    /// What the grid must hold when an effect has finished.
    pub fn resting_cells(&self) -> Vec<Cell> {
        let mut cells = vec![Cell::BLANK; self.grid.cols() * self.grid.rows()];
        for h in &self.homes {
            cells[h.y as usize * self.grid.cols() + h.x as usize] = Cell::new(h.ch, h.rest);
        }
        cells
    }

    /// Mark cells that fit on this grid.
    pub fn home_count(&self) -> usize {
        self.homes.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Rgb;

    fn scene(cols: usize, rows: usize) -> Scene {
        Scene::new(cols, rows, &Mark::bundled(), &Palette::default())
    }

    fn run_full(s: &mut Scene, kind: Kind, seed: u64) -> Vec<Vec<Cell>> {
        s.start(kind, seed);
        let mut frames = Vec::new();
        loop {
            let done = s.step();
            frames.push(s.grid().cells().to_vec());
            if done {
                break;
            }
        }
        frames
    }

    #[test]
    fn every_effect_ends_on_the_exact_resting_grid() {
        for (cols, rows) in [(80, 24), (160, 48), (34, 17), (20, 8), (1, 1)] {
            for kind in Kind::ALL {
                for seed in [1, 2, 99] {
                    let mut s = scene(cols, rows);
                    let frames = run_full(&mut s, kind, seed);
                    assert_eq!(frames.len() as u32, kind.duration());
                    assert_eq!(
                        s.grid().cells(),
                        &s.resting_cells()[..],
                        "{} at {cols}x{rows} seed {seed}",
                        kind.name()
                    );
                }
            }
        }
    }

    #[test]
    fn effects_last_three_to_six_seconds() {
        for kind in Kind::ALL {
            let d = kind.duration();
            assert!((180..=360).contains(&d), "{} lasts {d} steps", kind.name());
        }
    }

    #[test]
    fn deterministic_for_a_seed() {
        for kind in Kind::ALL {
            let a = run_full(&mut scene(80, 24), kind, 42);
            let b = run_full(&mut scene(80, 24), kind, 42);
            assert!(a == b, "{} differs between runs", kind.name());
        }
        let a = run_full(&mut scene(80, 24), Kind::Drift, 1);
        let b = run_full(&mut scene(80, 24), Kind::Drift, 2);
        assert!(a != b, "different seeds should differ");
    }

    #[test]
    fn reports_exactly_the_changed_cells() {
        for kind in Kind::ALL {
            let mut s = scene(80, 24);
            // Start from a resting mark so the first step has to clear it.
            s.show_rest();
            s.start(kind, 5);
            let mut before = s.grid().cells().to_vec();
            loop {
                let done = s.step();
                let after = s.grid().cells();
                let mut expected: Vec<u32> = (0..after.len())
                    .filter(|&i| before[i] != after[i])
                    .map(|i| i as u32)
                    .collect();
                let mut got = s.grid().changed().to_vec();
                got.sort_unstable();
                expected.sort_unstable();
                assert_eq!(got, expected, "{}", kind.name());
                before.copy_from_slice(after);
                if done {
                    break;
                }
            }
            // Resting: nothing changes.
            assert!(s.step());
            assert!(s.grid().changed().is_empty());
        }
    }

    #[test]
    fn first_step_starts_from_background() {
        // The resting mark from before must be wiped by the first step.
        let mut s = scene(80, 24);
        s.show_rest();
        s.start(Kind::Ripple, 3);
        s.step();
        // Ripple lights only the very centre at first.
        assert!(s.grid().drawn() < s.home_count() / 4);
    }

    #[test]
    fn mark_is_centred_and_coloured() {
        let s = scene(80, 24);
        let rest = s.resting_cells();
        let first = rest.iter().position(|c| !c.is_blank()).unwrap();
        // 34x17 mark on 80x24: offset (23, 3); top glyph at column 16.
        assert_eq!(first, 3 * 80 + 23 + 16);
        assert_eq!(rest[first].fg, Palette::default().accent);
        let last = rest.iter().rposition(|c| !c.is_blank()).unwrap();
        assert_eq!(rest[last].fg, Palette::default().foreground);
        assert_ne!(rest[first].fg, Rgb(0));
    }
}

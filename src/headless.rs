//! Headless mode: the same show loop as the overlay, on an in-memory grid.

use crate::effects::Kind;
use crate::mark::Mark;
use crate::rng::Rng;
use crate::scene::{REST_STEPS, Scene};
use crate::theme::Palette;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    /// The first effect played (later ones follow if the run outlasts it
    /// and its rest).
    pub effect: Kind,
    pub frames: u32,
    pub cols: usize,
    pub rows: usize,
    pub drawn: usize,
    pub changed: u64,
}

impl std::fmt::Display for Summary {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "effect={} frames={} cols={} rows={} drawn={} changed={}",
            self.effect.name(),
            self.frames,
            self.cols,
            self.rows,
            self.drawn,
            self.changed
        )
    }
}

/// Runs `frames` steps and returns the summary and the final scene.
pub fn run(
    cols: usize,
    rows: usize,
    frames: u32,
    seed: u64,
    pinned: Option<Kind>,
    mark: &Mark,
    palette: &Palette,
) -> (Summary, Scene) {
    let mut rng = Rng::new(seed);
    let mut scene = Scene::new(cols, rows, mark, palette);
    let first = Kind::pick(&mut rng, None, pinned);
    let mut kind = first;
    scene.start(kind, rng.next_u64());
    let mut resting: Option<u32> = None;
    let mut changed = 0u64;

    for _ in 0..frames {
        if let Some(left) = resting {
            if left > 0 {
                resting = Some(left - 1);
                continue;
            }
            kind = Kind::pick(&mut rng, Some(kind), pinned);
            scene.start(kind, rng.next_u64());
            resting = None;
        }
        if scene.step() {
            // This step was the last of the effect; the rest follows.
            resting = Some(REST_STEPS);
        }
        changed += scene.grid().changed().len() as u64;
    }

    let summary = Summary {
        effect: first,
        frames,
        cols,
        rows,
        drawn: scene.grid().drawn(),
        changed,
    };
    (summary, scene)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_line_and_determinism() {
        let mark = Mark::bundled();
        let pal = Palette::default();
        let (a, sa) = run(80, 24, 400, 7, Some(Kind::Sweep), &mark, &pal);
        let (b, sb) = run(80, 24, 400, 7, Some(Kind::Sweep), &mark, &pal);
        assert_eq!(a, b);
        assert_eq!(sa.grid().text(), sb.grid().text());
        assert_eq!(a.drawn, mark.glyphs.len());
        assert!(a.to_string().starts_with("effect=sweep frames=400 cols=80 rows=24 drawn="));
    }

    #[test]
    fn loops_to_a_different_effect_after_the_rest() {
        let mark = Mark::bundled();
        let pal = Palette::default();
        let first_len = Kind::ALL.iter().map(|k| k.duration()).max().unwrap();
        let frames = first_len + REST_STEPS + 2;
        let (s, scene) = run(80, 24, frames, 3, None, &mark, &pal);
        assert_ne!(scene.kind(), Some(s.effect));

        let (_, pinned) = run(80, 24, frames, 3, Some(Kind::Glow), &mark, &pal);
        assert_eq!(pinned.kind(), Some(Kind::Glow));
    }

    #[test]
    fn rest_changes_nothing() {
        let mark = Mark::bundled();
        let pal = Palette::default();
        let d = Kind::Fall.duration();
        let (a, _) = run(80, 24, d, 1, Some(Kind::Fall), &mark, &pal);
        let (b, _) = run(80, 24, d + REST_STEPS, 1, Some(Kind::Fall), &mark, &pal);
        assert_eq!(a.changed, b.changed);
    }
}

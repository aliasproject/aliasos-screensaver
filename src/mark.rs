//! The text mark: the block of characters the effects draw.

use std::path::Path;

/// The aliasOS mark, compiled into the binary so it always has something to
/// draw.
pub const BUNDLED: &str = include_str!("../assets/mark.txt");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Glyph {
    pub x: u16,
    pub y: u16,
    pub ch: char,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mark {
    pub width: usize,
    pub height: usize,
    /// Every non-space character, in reading order.
    pub glyphs: Vec<Glyph>,
}

impl Mark {
    /// Parses a text block. Tabs become four spaces, trailing whitespace is
    /// dropped, and blank lines above and below plus any indent shared by
    /// every line are trimmed so the block centres on what is actually drawn.
    /// Returns `None` when there is nothing to draw.
    pub fn parse(text: &str) -> Option<Mark> {
        let lines: Vec<Vec<char>> = text
            .lines()
            .map(|l| l.replace('\t', "    ").trim_end().chars().collect())
            .collect();
        let first = lines.iter().position(|l| !l.is_empty())?;
        let last = lines.iter().rposition(|l| !l.is_empty())?;
        let lines = &lines[first..=last];
        let indent = lines
            .iter()
            .filter(|l| !l.is_empty())
            .map(|l| l.iter().take_while(|c| c.is_whitespace()).count())
            .min()
            .unwrap_or(0);

        let mut glyphs = Vec::new();
        let mut width = 0;
        for (y, line) in lines.iter().enumerate() {
            let line = line.get(indent..).unwrap_or(&[]);
            width = width.max(line.len());
            for (x, &ch) in line.iter().enumerate() {
                if !ch.is_whitespace() && !ch.is_control() {
                    glyphs.push(Glyph {
                        x: x.min(u16::MAX as usize) as u16,
                        y: y.min(u16::MAX as usize) as u16,
                        ch,
                    });
                }
            }
        }
        if glyphs.is_empty() {
            return None;
        }
        Some(Mark { width, height: lines.len(), glyphs })
    }

    pub fn bundled() -> Mark {
        Mark::parse(BUNDLED).expect("bundled mark is not empty")
    }

    /// Picks the mark: `--input` if given, else the user's branding file,
    /// else the bundled mark. An empty file falls back to the bundled mark;
    /// an unreadable `--input` is an error, an unreadable branding file is
    /// not (it is optional).
    pub fn load(input: Option<&Path>, branding: Option<&Path>) -> Result<Mark, String> {
        if let Some(path) = input {
            let text = std::fs::read_to_string(path)
                .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
            return Ok(Mark::parse(&text).unwrap_or_else(Mark::bundled));
        }
        if let Some(path) = branding
            && let Ok(text) = std::fs::read_to_string(path)
            && let Some(mark) = Mark::parse(&text)
        {
            return Ok(mark);
        }
        Ok(Mark::bundled())
    }

    /// Every distinct character, for warming the glyph cache.
    pub fn chars(&self) -> impl Iterator<Item = char> + '_ {
        self.glyphs.iter().map(|g| g.ch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_mark_shape() {
        let m = Mark::bundled();
        assert_eq!(m.height, 17);
        assert_eq!(m.width, 34);
        assert!(m.glyphs.iter().all(|g| "◢◣◤◥█".contains(g.ch)));
        assert_eq!(m.glyphs[0], Glyph { x: 16, y: 0, ch: '◢' });
    }

    #[test]
    fn tabs_trailing_space_and_trimming() {
        let m = Mark::parse("\n\n\tab  \t \n  c\n\n").unwrap();
        // Shared indent of two columns is removed; the tab made four.
        assert_eq!(m.height, 2);
        assert_eq!(m.width, 4);
        assert_eq!(
            m.glyphs,
            vec![
                Glyph { x: 2, y: 0, ch: 'a' },
                Glyph { x: 3, y: 0, ch: 'b' },
                Glyph { x: 0, y: 1, ch: 'c' },
            ]
        );
    }

    #[test]
    fn empty_text_is_none() {
        assert!(Mark::parse("").is_none());
        assert!(Mark::parse(" \n\t\n   ").is_none());
    }

    #[test]
    fn empty_file_falls_back_to_bundled() {
        let dir = std::env::temp_dir().join(format!("ss-mark-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let empty = dir.join("empty.txt");
        std::fs::write(&empty, "  \n").unwrap();
        let custom = dir.join("custom.txt");
        std::fs::write(&custom, "hi").unwrap();

        assert_eq!(Mark::load(None, Some(&empty)).unwrap(), Mark::bundled());
        assert_eq!(Mark::load(Some(&empty), None).unwrap(), Mark::bundled());
        assert_eq!(Mark::load(None, Some(&custom)).unwrap().glyphs.len(), 2);
        assert_eq!(
            Mark::load(Some(&custom), Some(&empty)).unwrap().glyphs.len(),
            2
        );
        assert_eq!(
            Mark::load(None, Some(&dir.join("missing"))).unwrap(),
            Mark::bundled()
        );
        assert!(Mark::load(Some(&dir.join("missing")), None).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

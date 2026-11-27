//! Finding and loading the monospace font.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The first non-empty `font-family = ...` in a Ghostty config.
pub fn ghostty_family(config: &str) -> Option<String> {
    config.lines().find_map(|line| {
        let line = line.trim();
        let (key, value) = line.split_once('=')?;
        if key.trim() != "font-family" {
            return None;
        }
        let value = value.trim();
        let value = value
            .strip_prefix('"')
            .and_then(|v| v.split_once('"').map(|(v, _)| v))
            .unwrap_or(value)
            .trim();
        (!value.is_empty()).then(|| value.to_string())
    })
}

/// Asks fontconfig for the file behind a family name.
fn fc_match(name: &str) -> Option<PathBuf> {
    let out = Command::new("fc-match")
        .arg("--format=%{file}")
        .arg(name)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let path = PathBuf::from(String::from_utf8(out.stdout).ok()?.trim());
    path.is_file().then_some(path)
}

/// The font file to use: the terminal's family from Ghostty's config if
/// set, else fontconfig's monospace.
pub fn find(ghostty_config: Option<&Path>) -> Option<PathBuf> {
    let family = ghostty_config
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| ghostty_family(&t));
    family
        .as_deref()
        .and_then(fc_match)
        .or_else(|| fc_match("monospace"))
}

/// A parsed font. Only the file bytes and a few metrics are kept; the
/// outline tables are read in place when a glyph is first needed, so
/// loading costs one file read however many glyphs the font has.
pub struct Font {
    data: Vec<u8>,
    units_per_em: f32,
    ascent: f32,
    descent: f32,
    line_gap: f32,
    /// Advance of 'M', in font units.
    advance: f32,
}

/// A rasterised glyph: coverage rows, positioned relative to the pen on
/// the baseline (y down, so `top` is usually negative).
pub struct Glyph {
    pub left: i32,
    pub top: i32,
    pub width: usize,
    pub height: usize,
    pub coverage: Vec<u8>,
}

/// Vertical metrics at a pixel size: ascent above the baseline (positive),
/// descent below it (negative), and the extra gap between lines.
#[derive(Clone, Copy, Debug)]
pub struct LineMetrics {
    pub ascent: f32,
    pub descent: f32,
    pub line_gap: f32,
}

impl Font {
    pub fn from_bytes(data: Vec<u8>) -> Result<Font, String> {
        let face = ttf_parser::Face::parse(&data, 0).map_err(|e| e.to_string())?;
        let units_per_em = f32::from(face.units_per_em().max(1));
        let advance = face
            .glyph_index('M')
            .and_then(|g| face.glyph_hor_advance(g))
            .map_or(units_per_em * 0.6, f32::from);
        let (ascent, descent, line_gap) = (
            f32::from(face.ascender()),
            f32::from(face.descender()),
            f32::from(face.line_gap()),
        );
        Ok(Font { data, units_per_em, ascent, descent, line_gap, advance })
    }

    /// Horizontal advance per pixel of font size.
    pub fn advance_per_px(&self) -> f32 {
        (self.advance / self.units_per_em).max(0.01)
    }

    pub fn line_metrics(&self, px: f32) -> LineMetrics {
        let s = px / self.units_per_em;
        LineMetrics { ascent: self.ascent * s, descent: self.descent * s, line_gap: self.line_gap * s }
    }

    /// Rasterises `ch` at `px` pixels per em. `None` if the font has no
    /// outline for it (missing, or a space).
    pub fn rasterize(&self, ch: char, px: f32) -> Option<Glyph> {
        let face = ttf_parser::Face::parse(&self.data, 0).ok()?;
        let id = face.glyph_index(ch)?;
        let scale = px / self.units_per_em;
        let mut flat = crate::raster::Flattener::new(scale);
        let bbox = face.outline_glyph(id, &mut flat)?;
        let left = (f32::from(bbox.x_min) * scale).floor() as i32;
        let right = (f32::from(bbox.x_max) * scale).ceil() as i32;
        let top = (-f32::from(bbox.y_max) * scale).floor() as i32;
        let bottom = (-f32::from(bbox.y_min) * scale).ceil() as i32;
        let width = (right - left).max(1) as usize;
        let height = (bottom - top).max(1) as usize;
        let mut raster = crate::raster::Raster::new(width, height);
        let (dx, dy) = (left as f32, top as f32);
        for &(a, b) in &flat.lines {
            raster.line((a.0 - dx, a.1 - dy), (b.0 - dx, b.1 - dy));
        }
        let mut coverage = vec![0; width * height];
        raster.finish(&mut coverage);
        Some(Glyph { left, top, width, height, coverage })
    }
}

pub fn load(path: &Path) -> Result<Font, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    Font::from_bytes(bytes).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_font_family() {
        let cfg = "# comment\ntheme = x\nfont-family = \"JetBrains Mono\"\nfont-family = Other\n";
        assert_eq!(ghostty_family(cfg).as_deref(), Some("JetBrains Mono"));
        assert_eq!(ghostty_family("font-family = Iosevka # x").as_deref(), Some("Iosevka # x"));
        assert_eq!(ghostty_family("font-family = \"\"\nfont-family=B").as_deref(), Some("B"));
        assert_eq!(ghostty_family("font-size = 12"), None);
    }

    #[test]
    fn rasterises_a_system_font_if_present() {
        // Skips quietly on machines without fontconfig or fonts.
        let Some(path) = find(None) else { return };
        let font = load(&path).unwrap();
        let g = font.rasterize('M', 32.0).unwrap();
        assert!(g.width > 8 && g.height > 12, "{}x{}", g.width, g.height);
        assert!(g.top < 0, "glyph sits above the baseline");
        assert!(g.coverage.contains(&255));
        assert!(font.rasterize(' ', 32.0).is_none());
        let lm = font.line_metrics(32.0);
        assert!(lm.ascent > 0.0 && lm.descent < 0.0);
        assert!((0.3..1.0).contains(&font.advance_per_px()));
    }
}

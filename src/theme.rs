//! Theme colours, read from aliasOS's current `colors.toml`.

use std::path::Path;

/// A 24-bit colour, `0xRRGGBB`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rgb(pub u32);

impl Rgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Rgb {
        Rgb(((r as u32) << 16) | ((g as u32) << 8) | b as u32)
    }

    pub const fn r(self) -> u8 {
        (self.0 >> 16) as u8
    }

    pub const fn g(self) -> u8 {
        (self.0 >> 8) as u8
    }

    pub const fn b(self) -> u8 {
        self.0 as u8
    }

    /// Mixes towards `to` by `t` (clamped to 0..=1). The weight is quantised
    /// to 1/256 steps so `t == 1.0` lands on `to` exactly, which is what lets
    /// every effect finish on the precise resting colour.
    pub fn lerp(self, to: Rgb, t: f32) -> Rgb {
        let w = (t.clamp(0.0, 1.0) * 256.0).round() as i32;
        let mix = |a: u8, b: u8| -> u8 {
            let a = i32::from(a);
            (a + (((i32::from(b) - a) * w) >> 8)) as u8
        };
        Rgb::new(
            mix(self.r(), to.r()),
            mix(self.g(), to.g()),
            mix(self.b(), to.b()),
        )
    }

    /// Parses `#RRGGBB` (the `#` is optional).
    pub fn parse(s: &str) -> Option<Rgb> {
        let hex = s.trim().strip_prefix('#').unwrap_or(s.trim());
        if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        u32::from_str_radix(hex, 16).ok().map(Rgb)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Palette {
    pub background: Rgb,
    pub foreground: Rgb,
    pub accent: Rgb,
    /// `color1`..`color6`.
    pub colors: [Rgb; 6],
    pub color8: Rgb,
}

impl Default for Palette {
    fn default() -> Palette {
        Palette {
            background: Rgb(0x0A0C10),
            foreground: Rgb(0xD4E2E4),
            accent: Rgb(0xE8CF45),
            // An even walk round the colour wheel at similar lightness.
            colors: [
                Rgb(0xE5606A),
                Rgb(0xE8A04F),
                Rgb(0xD9CF5A),
                Rgb(0x6CCB7A),
                Rgb(0x5AA7E0),
                Rgb(0xA77FE0),
            ],
            color8: Rgb(0x4A5160),
        }
    }
}

impl Palette {
    /// Reads the tiny TOML subset aliasOS themes use: `key = "value"` lines
    /// and `#` comments. Unknown keys, sections and bad values are ignored so
    /// a half-written theme still gives a usable palette.
    pub fn parse(text: &str) -> Palette {
        let mut pal = Palette::default();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with('[') {
                continue;
            }
            let Some((key, rest)) = line.split_once('=') else {
                continue;
            };
            let rest = rest.trim();
            // A '#' inside the quotes is the colour itself, not a comment.
            let value = match rest.strip_prefix('"') {
                Some(inner) => match inner.split_once('"') {
                    Some((v, _)) => v,
                    None => continue,
                },
                None => rest.split('#').next().unwrap_or("").trim(),
            };
            let Some(rgb) = Rgb::parse(value) else {
                continue;
            };
            match key.trim() {
                "background" => pal.background = rgb,
                "foreground" => pal.foreground = rgb,
                "accent" => pal.accent = rgb,
                "color8" => pal.color8 = rgb,
                k => {
                    if let Some(n) = k.strip_prefix("color").and_then(|n| n.parse::<usize>().ok())
                        && (1..=6).contains(&n)
                    {
                        pal.colors[n - 1] = rgb;
                    }
                }
            }
        }
        pal
    }

    /// The theme file, or the defaults when it is missing or unreadable.
    pub fn load(path: &Path) -> Palette {
        std::fs::read_to_string(path)
            .map(|t| Palette::parse(&t))
            .unwrap_or_default()
    }

    /// The resting colour of mark row `row` out of `height`: `accent` at the
    /// top fading to `foreground` at the bottom.
    pub fn rest(&self, row: usize, height: usize) -> Rgb {
        if height <= 1 {
            return self.accent;
        }
        self.accent
            .lerp(self.foreground, row as f32 / (height - 1) as f32)
    }

    /// A smooth walk across `color1`..`color6` for `t` in 0..=1.
    pub fn ramp(&self, t: f32) -> Rgb {
        let pos = t.clamp(0.0, 1.0) * 5.0;
        let i = (pos.floor() as usize).min(4);
        self.colors[i].lerp(self.colors[i + 1], pos - i as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_keys_comments_and_ignores_junk() {
        let text = r##"
# a comment
background = "#101112"
foreground="#AABBCC"   # trailing comment
accent = "#zzzzzz"
color1 = "#010203"
color6 = "#060606"
color7 = "#070707"
color8 = "#080808"
[section]
nonsense
"##;
        let p = Palette::parse(text);
        let d = Palette::default();
        assert_eq!(p.background, Rgb(0x101112));
        assert_eq!(p.foreground, Rgb(0xAABBCC));
        assert_eq!(p.accent, d.accent, "bad value keeps the default");
        assert_eq!(p.colors[0], Rgb(0x010203));
        assert_eq!(p.colors[5], Rgb(0x060606));
        assert_eq!(p.colors[1], d.colors[1]);
        assert_eq!(p.color8, Rgb(0x080808));
    }

    #[test]
    fn missing_file_gives_defaults() {
        let p = Palette::load(Path::new("/nonexistent/colors.toml"));
        assert_eq!(p, Palette::default());
        assert_eq!(p.background, Rgb(0x0A0C10));
        assert_eq!(p.foreground, Rgb(0xD4E2E4));
        assert_eq!(p.accent, Rgb(0xE8CF45));
    }

    #[test]
    fn lerp_hits_both_ends_exactly() {
        let a = Rgb(0x102030);
        let b = Rgb(0xF0E0D0);
        assert_eq!(a.lerp(b, 0.0), a);
        assert_eq!(a.lerp(b, 1.0), b);
        assert_eq!(b.lerp(a, 1.0), a);
        assert_eq!(a.lerp(b, 7.0), b);
    }

    #[test]
    fn rest_gradient_runs_accent_to_foreground() {
        let p = Palette::default();
        assert_eq!(p.rest(0, 17), p.accent);
        assert_eq!(p.rest(16, 17), p.foreground);
        assert_eq!(p.ramp(0.0), p.colors[0]);
        assert_eq!(p.ramp(1.0), p.colors[5]);
    }
}

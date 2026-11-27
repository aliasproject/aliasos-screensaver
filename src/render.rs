//! Rasterising grid cells into an XRGB8888 pixel buffer.
//!
//! Every character becomes a cell-sized coverage mask, built once per cell
//! size and cached; drawing a cell is then a blend of two colours through
//! the mask. Block elements and the mark's triangles are drawn as exact
//! shapes rather than font glyphs so neighbouring cells meet without seams.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::rc::Rc;

use crate::bits::BitSet;
use crate::grid::{Cell, Grid};
use crate::theme::Rgb;

/// Logical cell width: 120 columns on a 1920 px wide display.
pub const LOGICAL_CELL_WIDTH: f32 = 1920.0 / 120.0;

/// More damage rectangles than this and we merge them; compositors handle
/// a few large rectangles better than hundreds of small ones.
pub const MAX_RECTS: usize = 32;

/// Pixel size of one cell and where glyphs sit inside it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellMetrics {
    pub w: usize,
    pub h: usize,
    /// Font size in pixels per em.
    pub px: f32,
    /// Baseline, from the top of the cell.
    pub baseline: f32,
    /// Left padding that centres the font's advance in the cell.
    pub pad_x: f32,
}

impl CellMetrics {
    /// Cells for a display at `scale` (1.0, 1.25, 2.0, ...): the font is
    /// sized so a cell is `LOGICAL_CELL_WIDTH` logical pixels wide, and
    /// rasterised at the real pixel size so text stays sharp.
    pub fn for_scale(font: Option<&crate::font::Font>, scale: f32) -> CellMetrics {
        let w = (LOGICAL_CELL_WIDTH * scale).round().max(1.0);
        let Some(font) = font else {
            return CellMetrics::fixed(None, w as usize, (w * 2.0) as usize);
        };
        let px = w / font.advance_per_px();
        let lm = font.line_metrics(px);
        let h = (lm.ascent - lm.descent + lm.line_gap).round().max(1.0);
        CellMetrics::fixed(Some(font), w as usize, h as usize)
    }

    /// Cells of an exact pixel size, with the font fitted to the width.
    pub fn fixed(font: Option<&crate::font::Font>, w: usize, h: usize) -> CellMetrics {
        let w = w.max(1);
        let h = h.max(1);
        let Some(font) = font else {
            return CellMetrics { w, h, px: 0.0, baseline: h as f32 * 0.8, pad_x: 0.0 };
        };
        let px = w as f32 / font.advance_per_px();
        let lm = font.line_metrics(px);
        // Centre the font's ascent-to-descent box vertically in the cell.
        let baseline = ((h as f32 - (lm.ascent - lm.descent)) / 2.0 + lm.ascent).round();
        let advance = font.advance_per_px() * px;
        CellMetrics { w, h, px, baseline, pad_x: (w as f32 - advance) / 2.0 }
    }
}

/// Where the grid sits in a buffer: whole cells, centred.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    pub width: usize,
    pub height: usize,
    pub cols: usize,
    pub rows: usize,
    pub ox: usize,
    pub oy: usize,
    pub cw: usize,
    pub ch: usize,
}

impl Placement {
    pub fn fit(width: usize, height: usize, m: &CellMetrics) -> Placement {
        let cols = (width / m.w).max(1);
        let rows = (height / m.h).max(1);
        Placement {
            width,
            height,
            cols,
            rows,
            ox: width.saturating_sub(cols * m.w) / 2,
            oy: height.saturating_sub(rows * m.h) / 2,
            cw: m.w,
            ch: m.h,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PixelRect {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

#[derive(Clone, Copy, Debug)]
enum Shape {
    Empty,
    Full,
    Mask(usize),
}

/// Characters are small integers; a multiply is all the hashing they need.
#[derive(Default)]
struct CharHasher(u64);

impl Hasher for CharHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x0100_0000_01B3);
        }
    }
    fn write_u32(&mut self, n: u32) {
        self.0 = u64::from(n).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
}

type CharMap = HashMap<char, Shape, BuildHasherDefault<CharHasher>>;

pub struct Renderer {
    font: Option<Rc<crate::font::Font>>,
    m: CellMetrics,
    bg: [u8; 4],
    shapes: CharMap,
    masks: Vec<u8>,
}

#[inline]
fn pixel(c: Rgb) -> [u8; 4] {
    // XRGB8888 is little-endian: B, G, R, X.
    [c.b(), c.g(), c.r(), 0xFF]
}

impl Renderer {
    pub fn new(font: Option<Rc<crate::font::Font>>, m: CellMetrics, background: Rgb) -> Renderer {
        Renderer { font, m, bg: pixel(background), shapes: CharMap::default(), masks: Vec::new() }
    }

    pub fn metrics(&self) -> &CellMetrics {
        &self.m
    }

    /// Builds masks ahead of time so drawing never allocates for these.
    pub fn warm(&mut self, chars: impl IntoIterator<Item = char>) {
        for ch in chars {
            self.shape(ch);
        }
    }

    fn shape(&mut self, ch: char) -> Shape {
        if let Some(&s) = self.shapes.get(&ch) {
            return s;
        }
        let shape = self.build(ch);
        self.shapes.insert(ch, shape);
        shape
    }

    fn build(&mut self, ch: char) -> Shape {
        let (w, h) = (self.m.w, self.m.h);
        if ch == ' ' {
            return Shape::Empty;
        }
        if ch == '█' {
            return Shape::Full;
        }
        let start = self.masks.len();
        self.masks.resize(start + w * h, 0);
        let mask = &mut self.masks[start..];
        if !geometric_mask(ch, w, h, mask) {
            match &self.font {
                Some(font) => glyph_mask(font, &self.m, ch, mask),
                // Without a font, a centred dot still shows that something is there.
                None => {
                    let (s, x0, y0) = (w.min(h) / 3, w / 2, h / 2);
                    for y in y0.saturating_sub(s / 2)..(y0 + s.div_ceil(2)).min(h) {
                        for x in x0.saturating_sub(s / 2)..(x0 + s.div_ceil(2)).min(w) {
                            mask[y * w + x] = 255;
                        }
                    }
                }
            }
        }
        if mask.iter().all(|&a| a == 0) {
            self.masks.truncate(start);
            return Shape::Empty;
        }
        if mask.iter().all(|&a| a == 255) {
            self.masks.truncate(start);
            return Shape::Full;
        }
        Shape::Mask(start)
    }

    /// Draws one cell. `buf` is the whole buffer, `stride` in pixels.
    pub fn paint_cell(&mut self, buf: &mut [[u8; 4]], stride: usize, place: &Placement, i: usize, cell: Cell) {
        let (cw, chh) = (place.cw, place.ch);
        let x0 = place.ox + (i % place.cols) * cw;
        let y0 = place.oy + (i / place.cols) * chh;
        let fg = pixel(cell.fg);
        let bg = self.bg;
        let shape = if cell.is_blank() { Shape::Empty } else { self.shape(cell.ch) };
        match shape {
            Shape::Empty | Shape::Full => {
                let c = if matches!(shape, Shape::Full) { fg } else { bg };
                for y in y0..y0 + chh {
                    buf[y * stride + x0..][..cw].fill(c);
                }
            }
            Shape::Mask(off) => {
                let mask = &self.masks[off..off + cw * chh];
                for (row, y) in mask.chunks_exact(cw).zip(y0..) {
                    let out = &mut buf[y * stride + x0..][..cw];
                    for (px, &a) in out.iter_mut().zip(row) {
                        *px = match a {
                            0 => bg,
                            255 => fg,
                            a => blend(bg, fg, a),
                        };
                    }
                }
            }
        }
    }

    /// Redraws everything: background, then every non-blank cell.
    pub fn paint_all(&mut self, buf: &mut [[u8; 4]], stride: usize, place: &Placement, grid: &Grid) {
        let bg = self.bg;
        for y in 0..place.height {
            buf[y * stride..][..place.width].fill(bg);
        }
        for (i, &cell) in grid.cells().iter().enumerate() {
            if !cell.is_blank() {
                self.paint_cell(buf, stride, place, i, cell);
            }
        }
    }

    /// Redraws the cells in `set`.
    pub fn paint_set(&mut self, buf: &mut [[u8; 4]], stride: usize, place: &Placement, grid: &Grid, set: &BitSet) {
        for i in set.iter() {
            self.paint_cell(buf, stride, place, i, grid.get(i));
        }
    }

    /// Redraws the cells listed.
    pub fn paint_list(&mut self, buf: &mut [[u8; 4]], stride: usize, place: &Placement, grid: &Grid, list: &[u32]) {
        for &i in list {
            self.paint_cell(buf, stride, place, i as usize, grid.get(i as usize));
        }
    }
}

#[inline]
fn blend(bg: [u8; 4], fg: [u8; 4], a: u8) -> [u8; 4] {
    let a = u32::from(a);
    let mix = |b: u8, f: u8| -> u8 {
        let v = u32::from(f) * a + u32::from(b) * (255 - a) + 128;
        ((v + (v >> 8)) >> 8) as u8
    };
    [mix(bg[0], fg[0]), mix(bg[1], fg[1]), mix(bg[2], fg[2]), 0xFF]
}

/// How a character is drawn geometrically, as a test on a point (u, v) in
/// the unit cell with v pointing down.
enum Geo {
    /// Axis-aligned pieces: sampled at pixel centres so edges snap to whole
    /// pixels and halves of neighbouring cells meet exactly.
    Rect(fn(f32, f32) -> bool),
    /// Diagonals: supersampled for smooth edges.
    Slope(fn(f32, f32) -> bool),
    Shade(u8),
}

fn geo(ch: char) -> Option<Geo> {
    let cp = ch as u32;
    Some(match ch {
        '▀' => Geo::Rect(|_, v| v < 0.5),
        '\u{2581}'..='\u{2587}' => {
            // Lower n eighths; the fn pointer cannot capture n, so match it.
            match cp - 0x2580 {
                1 => Geo::Rect(|_, v| v >= 7.0 / 8.0),
                2 => Geo::Rect(|_, v| v >= 6.0 / 8.0),
                3 => Geo::Rect(|_, v| v >= 5.0 / 8.0),
                4 => Geo::Rect(|_, v| v >= 4.0 / 8.0),
                5 => Geo::Rect(|_, v| v >= 3.0 / 8.0),
                6 => Geo::Rect(|_, v| v >= 2.0 / 8.0),
                _ => Geo::Rect(|_, v| v >= 1.0 / 8.0),
            }
        }
        '█' => Geo::Rect(|_, _| true),
        '\u{2589}'..='\u{258F}' => match 0x2590 - cp {
            7 => Geo::Rect(|u, _| u < 7.0 / 8.0),
            6 => Geo::Rect(|u, _| u < 6.0 / 8.0),
            5 => Geo::Rect(|u, _| u < 5.0 / 8.0),
            4 => Geo::Rect(|u, _| u < 4.0 / 8.0),
            3 => Geo::Rect(|u, _| u < 3.0 / 8.0),
            2 => Geo::Rect(|u, _| u < 2.0 / 8.0),
            _ => Geo::Rect(|u, _| u < 1.0 / 8.0),
        },
        '▐' => Geo::Rect(|u, _| u >= 0.5),
        '░' => Geo::Shade(64),
        '▒' => Geo::Shade(128),
        '▓' => Geo::Shade(191),
        '▔' => Geo::Rect(|_, v| v < 1.0 / 8.0),
        '▕' => Geo::Rect(|u, _| u >= 7.0 / 8.0),
        '▖' => Geo::Rect(|u, v| u < 0.5 && v >= 0.5),
        '▗' => Geo::Rect(|u, v| u >= 0.5 && v >= 0.5),
        '▘' => Geo::Rect(|u, v| u < 0.5 && v < 0.5),
        '▙' => Geo::Rect(|u, v| u < 0.5 || v >= 0.5),
        '▚' => Geo::Rect(|u, v| (u < 0.5) == (v < 0.5)),
        '▛' => Geo::Rect(|u, v| u < 0.5 || v < 0.5),
        '▜' => Geo::Rect(|u, v| u >= 0.5 || v < 0.5),
        '▝' => Geo::Rect(|u, v| u >= 0.5 && v < 0.5),
        '▞' => Geo::Rect(|u, v| (u < 0.5) != (v < 0.5)),
        '▟' => Geo::Rect(|u, v| u >= 0.5 || v >= 0.5),
        '◢' => Geo::Slope(|u, v| u + v >= 1.0),
        '◣' => Geo::Slope(|u, v| v >= u),
        '◤' => Geo::Slope(|u, v| u + v <= 1.0),
        '◥' => Geo::Slope(|u, v| v <= u),
        _ => return None,
    })
}

/// Fills `mask` for a block element or triangle; false if `ch` is neither.
fn geometric_mask(ch: char, w: usize, h: usize, mask: &mut [u8]) -> bool {
    let Some(g) = geo(ch) else { return false };
    const SS: usize = 8;
    for y in 0..h {
        for x in 0..w {
            mask[y * w + x] = match g {
                Geo::Shade(a) => a,
                Geo::Rect(inside) => {
                    let (u, v) = ((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32);
                    if inside(u, v) { 255 } else { 0 }
                }
                Geo::Slope(inside) => {
                    let mut hits = 0;
                    for sy in 0..SS {
                        for sx in 0..SS {
                            let u = (x as f32 + (sx as f32 + 0.5) / SS as f32) / w as f32;
                            let v = (y as f32 + (sy as f32 + 0.5) / SS as f32) / h as f32;
                            hits += usize::from(inside(u, v));
                        }
                    }
                    ((hits * 255 + SS * SS / 2) / (SS * SS)) as u8
                }
            };
        }
    }
    true
}

fn glyph_mask(font: &crate::font::Font, m: &CellMetrics, ch: char, mask: &mut [u8]) {
    let Some(g) = font.rasterize(ch, m.px) else { return };
    let left = m.pad_x.round() as i32 + g.left;
    let top = m.baseline as i32 + g.top;
    for gy in 0..g.height {
        let y = top + gy as i32;
        if y < 0 || y as usize >= m.h {
            continue;
        }
        for gx in 0..g.width {
            let x = left + gx as i32;
            if x < 0 || x as usize >= m.w {
                continue;
            }
            mask[y as usize * m.w + x as usize] = g.coverage[gy * g.width + gx];
        }
    }
}

/// Damage rectangles for the cells in `set`: runs of neighbouring cells on a
/// row become one rectangle. Too many, and each row becomes one span; still
/// too many, and the bounding box of everything is used.
pub fn damage_rects(set: &BitSet, place: &Placement, out: &mut Vec<PixelRect>) {
    out.clear();
    let cols = place.cols;
    let cell_rect = |row: usize, c0: usize, c1: usize| PixelRect {
        x: place.ox + c0 * place.cw,
        y: place.oy + row * place.ch,
        w: (c1 - c0 + 1) * place.cw,
        h: place.ch,
    };

    // Pass 1: runs.
    let mut run: Option<(usize, usize, usize)> = None; // (row, first col, last col)
    let mut overflow = false;
    for i in set.iter() {
        let (row, col) = (i / cols, i % cols);
        match run {
            Some((r, c0, c1)) if r == row && c1 + 1 == col => run = Some((r, c0, col)),
            _ => {
                if let Some((r, c0, c1)) = run {
                    if out.len() == MAX_RECTS {
                        overflow = true;
                        break;
                    }
                    out.push(cell_rect(r, c0, c1));
                }
                run = Some((row, col, col));
            }
        }
    }
    if !overflow {
        if let Some((r, c0, c1)) = run {
            if out.len() < MAX_RECTS {
                out.push(cell_rect(r, c0, c1));
                return;
            }
        } else {
            return;
        }
    }

    // Pass 2: one span per row.
    out.clear();
    let mut span: Option<(usize, usize, usize)> = None;
    let mut bbox = (usize::MAX, usize::MAX, 0, 0); // (row0, col0, row1, col1)
    let mut fits = true;
    for i in set.iter() {
        let (row, col) = (i / cols, i % cols);
        bbox = (bbox.0.min(row), bbox.1.min(col), bbox.2.max(row), bbox.3.max(col));
        match span {
            Some((r, c0, c1)) if r == row => span = Some((r, c0.min(col), c1.max(col))),
            _ => {
                if let Some((r, c0, c1)) = span {
                    if out.len() == MAX_RECTS {
                        fits = false;
                    } else {
                        out.push(cell_rect(r, c0, c1));
                    }
                }
                span = Some((row, col, col));
            }
        }
    }
    if let Some((r, c0, c1)) = span {
        if fits && out.len() < MAX_RECTS {
            out.push(cell_rect(r, c0, c1));
            return;
        }
    } else {
        return;
    }

    // Pass 3: the bounding box.
    out.clear();
    let (r0, c0, r1, c1) = bbox;
    out.push(PixelRect {
        x: place.ox + c0 * place.cw,
        y: place.oy + r0 * place.ch,
        w: (c1 - c0 + 1) * place.cw,
        h: (r1 - r0 + 1) * place.ch,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(cols: usize, rows: usize) -> Placement {
        Placement { width: cols * 4, height: rows * 8, cols, rows, ox: 0, oy: 0, cw: 4, ch: 8 }
    }

    #[test]
    fn rects_merge_runs() {
        let p = place(10, 4);
        let mut set = BitSet::new(40);
        for i in [1, 2, 3, 9, 10, 25] {
            set.insert(i);
        }
        let mut out = Vec::with_capacity(MAX_RECTS);
        damage_rects(&set, &p, &mut out);
        assert_eq!(
            out,
            vec![
                PixelRect { x: 4, y: 0, w: 12, h: 8 },
                PixelRect { x: 36, y: 0, w: 4, h: 8 },
                PixelRect { x: 0, y: 8, w: 4, h: 8 },
                PixelRect { x: 20, y: 16, w: 4, h: 8 },
            ]
        );
        set.clear();
        damage_rects(&set, &p, &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn rects_fall_back_to_rows_then_bbox() {
        // Every other cell on 4 rows: 20 runs fits; on 80 rows it does not.
        let p = place(10, 80);
        let mut set = BitSet::new(800);
        for row in 0..4 {
            for col in (0..10).step_by(2) {
                set.insert(row * 10 + col);
            }
        }
        let mut out = Vec::new();
        damage_rects(&set, &p, &mut out);
        assert_eq!(out.len(), 20);

        for row in 4..20 {
            set.insert(row * 10 + 3);
            set.insert(row * 10 + 7);
        }
        damage_rects(&set, &p, &mut out);
        assert_eq!(out.len(), 20, "one span per row");
        assert_eq!(out[0], PixelRect { x: 0, y: 0, w: 36, h: 8 });

        for row in 20..80 {
            set.insert(row * 10 + 5);
        }
        damage_rects(&set, &p, &mut out);
        assert_eq!(out, vec![PixelRect { x: 0, y: 0, w: 36, h: 640 }]);
    }

    #[test]
    fn rects_cover_every_set_cell() {
        let p = place(17, 9);
        let mut set = BitSet::new(17 * 9);
        let mut rng = crate::rng::Rng::new(4);
        for _ in 0..60 {
            set.insert(rng.below(17 * 9) as usize);
        }
        let mut out = Vec::new();
        damage_rects(&set, &p, &mut out);
        assert!(out.len() <= MAX_RECTS);
        for i in set.iter() {
            let (x, y) = ((i % 17) * 4, (i / 17) * 8);
            assert!(
                out.iter().any(|r| x >= r.x && x + 4 <= r.x + r.w && y >= r.y && y + 8 <= r.y + r.h),
                "cell {i} not covered"
            );
        }
    }

    #[test]
    fn block_shapes_tile_exactly() {
        let (w, h) = (9, 19);
        let mut m = vec![0u8; w * h];
        assert!(geometric_mask('▀', w, h, &mut m));
        let top: Vec<u8> = m.clone();
        assert!(geometric_mask('▄', w, h, &mut m));
        // Upper and lower halves are exact complements: no seam, no overlap.
        for i in 0..w * h {
            assert_eq!(u16::from(top[i]) + u16::from(m[i]), 255);
        }
        assert!(geometric_mask('◢', w, h, &mut m));
        let lr = m.clone();
        assert!(geometric_mask('◤', w, h, &mut m));
        for i in 0..w * h {
            let sum = i32::from(lr[i]) + i32::from(m[i]);
            assert!((250..=260).contains(&sum), "triangles complement at {i}: {sum}");
        }
        assert_eq!(lr[w - 1 + (h - 1) * w], 255);
        assert_eq!(lr[0], 0);
        assert!(!geometric_mask('a', w, h, &mut m));
    }

    #[test]
    fn paints_cells_and_background() {
        let m = CellMetrics::fixed(None, 4, 8);
        let p = Placement::fit(4 * 3 + 2, 8 * 2 + 1, &m);
        assert_eq!((p.cols, p.rows, p.ox, p.oy), (3, 2, 1, 0));
        let mut r = Renderer::new(None, m, Rgb(0x000000));
        let mut grid = Grid::new(3, 2);
        grid.set(1, 0, Cell::new('█', Rgb(0x112233)));
        grid.set(2, 1, Cell::new('▀', Rgb(0xFFFFFF)));
        let stride = p.width;
        let mut buf = vec![[9u8; 4]; stride * p.height];
        r.paint_all(&mut buf, stride, &p, &grid);
        let at = |x: usize, y: usize| buf[y * stride + x];
        assert_eq!(at(0, 0), [0, 0, 0, 0xFF]);
        assert_eq!(at(5, 3), [0x33, 0x22, 0x11, 0xFF]);
        // '▀' at column 2, row 1: top half white, bottom half background.
        assert_eq!(at(1 + 8 + 1, 8 + 1), [0xFF, 0xFF, 0xFF, 0xFF]);
        assert_eq!(at(1 + 8 + 1, 8 + 6), [0, 0, 0, 0xFF]);
        assert_eq!(at(13, 16), [0, 0, 0, 0xFF]);
    }

    #[test]
    fn blend_ends() {
        let (b, f) = ([10, 20, 30, 255], [200, 100, 0, 255]);
        assert_eq!(blend(b, f, 255), [200, 100, 0, 255]);
        assert_eq!(blend(b, f, 0), [10, 20, 30, 255]);
    }
}

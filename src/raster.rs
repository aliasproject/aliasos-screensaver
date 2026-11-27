//! A small anti-aliasing rasteriser for glyph outlines.
//!
//! Each edge adds its signed area coverage into an accumulation buffer, one
//! scanline at a time; a running sum along each row then gives every
//! pixel's coverage under the non-zero rule. Curves are flattened into
//! short lines first. This is exact for straight edges and needs no sorting
//! or edge lists.

pub struct Raster {
    w: usize,
    h: usize,
    /// One extra column so an edge touching the right border has somewhere
    /// to put its remainder.
    acc: Vec<f32>,
}

impl Raster {
    pub fn new(w: usize, h: usize) -> Raster {
        Raster { w, h, acc: vec![0.0; (w + 2) * h] }
    }

    /// Adds the edge from `a` to `b`, in pixel coordinates (y down).
    pub fn line(&mut self, a: (f32, f32), b: (f32, f32)) {
        if a.1 == b.1 {
            return;
        }
        let (dir, top, bot) = if a.1 < b.1 { (1.0, a, b) } else { (-1.0, b, a) };
        let stride = self.w + 2;
        let max_x = self.w as f32;
        let dxdy = (bot.0 - top.0) / (bot.1 - top.1);
        let y_start = top.1.max(0.0);
        let y_end = bot.1.min(self.h as f32);
        if y_start >= y_end {
            return;
        }
        let mut x = top.0 + (y_start - top.1) * dxdy;
        let mut y = y_start;
        while y < y_end {
            let row = y.floor() as usize;
            let next_y = ((row + 1) as f32).min(y_end);
            let dy = next_y - y;
            let next_x = x + dxdy * dy;
            let d = dy * dir;
            let (x0, x1) = if x < next_x { (x, next_x) } else { (next_x, x) };
            let (x0, x1) = (x0.clamp(0.0, max_x), x1.clamp(0.0, max_x));
            let line = &mut self.acc[row * stride..(row + 1) * stride];
            let x0f = x0.floor();
            let x0i = x0f as usize;
            let x1c = x1.ceil();
            let x1i = x1c as usize;
            if x1i <= x0i + 1 {
                // The edge stays within one pixel column on this row: the part
                // of the pixel right of the edge is covered.
                let mid = 0.5 * (x0 + x1) - x0f;
                line[x0i] += d * (1.0 - mid);
                line[x0i + 1] += d * mid;
            } else {
                // Spread across several columns: a ramp of partial coverage.
                let s = 1.0 / (x1 - x0);
                let f0 = x0 - x0f;
                let a0 = 0.5 * s * (1.0 - f0) * (1.0 - f0);
                let f1 = x1 - x1c + 1.0;
                let am = 0.5 * s * f1 * f1;
                line[x0i] += d * a0;
                if x1i == x0i + 2 {
                    line[x0i + 1] += d * (1.0 - a0 - am);
                } else {
                    let a1 = s * (1.5 - f0);
                    line[x0i + 1] += d * (a1 - a0);
                    for cell in &mut line[x0i + 2..x1i - 1] {
                        *cell += d * s;
                    }
                    let a2 = a1 + (x1i - x0i - 3) as f32 * s;
                    line[x1i - 1] += d * (1.0 - a2 - am);
                }
                line[x1i] += d * am;
            }
            x = next_x;
            y = next_y;
        }
    }

    /// Coverage per pixel, 0..=255, row by row.
    pub fn finish(&self, out: &mut [u8]) {
        let stride = self.w + 2;
        for (row, line) in self.acc.chunks_exact(stride).enumerate() {
            let mut sum = 0.0f32;
            for x in 0..self.w {
                sum += line[x];
                out[row * self.w + x] = (sum.abs().min(1.0) * 255.0 + 0.5) as u8;
            }
        }
    }
}

/// Collects a glyph outline as flattened lines, scaled to pixels with y
/// pointing down.
pub struct Flattener {
    pub lines: Vec<((f32, f32), (f32, f32))>,
    scale: f32,
    start: (f32, f32),
    pen: (f32, f32),
}

impl Flattener {
    pub fn new(scale: f32) -> Flattener {
        Flattener { lines: Vec::new(), scale, start: (0.0, 0.0), pen: (0.0, 0.0) }
    }

    fn pt(&self, x: f32, y: f32) -> (f32, f32) {
        (x * self.scale, -y * self.scale)
    }

    fn to(&mut self, p: (f32, f32)) {
        self.lines.push((self.pen, p));
        self.pen = p;
    }

    /// Enough segments that the chord error stays well under a pixel.
    fn segments(points: &[(f32, f32)]) -> usize {
        let len: f32 = points
            .windows(2)
            .map(|w| ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt())
            .sum();
        (len / 2.0).ceil().clamp(1.0, 32.0) as usize
    }
}

impl ttf_parser::OutlineBuilder for Flattener {
    fn move_to(&mut self, x: f32, y: f32) {
        self.start = self.pt(x, y);
        self.pen = self.start;
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let p = self.pt(x, y);
        self.to(p);
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (p0, c, p1) = (self.pen, self.pt(x1, y1), self.pt(x, y));
        let n = Flattener::segments(&[p0, c, p1]);
        for i in 1..=n {
            let t = i as f32 / n as f32;
            let u = 1.0 - t;
            self.to((
                u * u * p0.0 + 2.0 * u * t * c.0 + t * t * p1.0,
                u * u * p0.1 + 2.0 * u * t * c.1 + t * t * p1.1,
            ));
        }
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (p0, c1, c2, p1) = (self.pen, self.pt(x1, y1), self.pt(x2, y2), self.pt(x, y));
        let n = Flattener::segments(&[p0, c1, c2, p1]);
        for i in 1..=n {
            let t = i as f32 / n as f32;
            let u = 1.0 - t;
            let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
            self.to((
                a * p0.0 + b * c1.0 + c * c2.0 + d * p1.0,
                a * p0.1 + b * c1.1 + c * c2.1 + d * p1.1,
            ));
        }
    }

    fn close(&mut self) {
        if self.pen != self.start {
            let s = self.start;
            self.to(s);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(r: &mut Raster, x0: f32, y0: f32, x1: f32, y1: f32) {
        r.line((x0, y0), (x1, y0));
        r.line((x1, y0), (x1, y1));
        r.line((x1, y1), (x0, y1));
        r.line((x0, y1), (x0, y0));
    }

    #[test]
    fn pixel_aligned_square_is_solid() {
        let mut r = Raster::new(6, 6);
        square(&mut r, 1.0, 1.0, 4.0, 5.0);
        let mut out = vec![0; 36];
        r.finish(&mut out);
        for y in 0..6 {
            for x in 0..6 {
                let inside = (1..4).contains(&x) && (1..5).contains(&y);
                assert_eq!(out[y * 6 + x], if inside { 255 } else { 0 }, "({x},{y})");
            }
        }
    }

    #[test]
    fn half_pixel_edges_are_half_covered() {
        let mut r = Raster::new(4, 2);
        square(&mut r, 0.5, 0.0, 2.5, 2.0);
        let mut out = vec![0; 8];
        r.finish(&mut out);
        assert_eq!(&out[..4], &[128, 255, 128, 0]);
    }

    #[test]
    fn diagonal_triangle_area() {
        // Right triangle filling half of a 8x8 box: total coverage is half.
        let mut r = Raster::new(8, 8);
        r.line((0.0, 8.0), (8.0, 0.0));
        r.line((8.0, 0.0), (8.0, 8.0));
        r.line((8.0, 8.0), (0.0, 8.0));
        let mut out = vec![0; 64];
        r.finish(&mut out);
        let total: u32 = out.iter().map(|&v| u32::from(v)).sum();
        let expected = 32 * 255;
        assert!((total as i32 - expected).abs() < 64, "{total} vs {expected}");
        // Winding direction does not matter.
        let mut r = Raster::new(8, 8);
        r.line((0.0, 8.0), (8.0, 8.0));
        r.line((8.0, 8.0), (8.0, 0.0));
        r.line((8.0, 0.0), (0.0, 8.0));
        let mut out2 = vec![0; 64];
        r.finish(&mut out2);
        assert_eq!(out, out2);
    }
}

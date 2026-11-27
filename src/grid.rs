//! The cell grid the effects draw into, with exact per-step change tracking.

use crate::bits::BitSet;
use crate::theme::Rgb;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub ch: char,
    pub fg: Rgb,
}

impl Cell {
    pub const BLANK: Cell = Cell { ch: ' ', fg: Rgb(0) };

    /// A blank cell always has the same colour so that "blank" compares
    /// equal however it was written.
    #[inline]
    pub fn new(ch: char, fg: Rgb) -> Cell {
        if ch == ' ' { Cell::BLANK } else { Cell { ch, fg } }
    }

    #[inline]
    pub fn is_blank(self) -> bool {
        self.ch == ' '
    }
}

/// Effects may write a cell several times in one step (clear, then draw);
/// only cells whose value at the end of the step differs from the start are
/// reported as changed. The first write in a step saves the old value, so the
/// diff costs one comparison per touched cell rather than a full scan.
#[derive(Clone, Debug)]
pub struct Grid {
    cols: usize,
    rows: usize,
    cells: Vec<Cell>,
    touched: BitSet,
    saved: Vec<(u32, Cell)>,
    changed: Vec<u32>,
}

impl Grid {
    pub fn new(cols: usize, rows: usize) -> Grid {
        let n = cols * rows;
        Grid {
            cols,
            rows,
            cells: vec![Cell::BLANK; n],
            touched: BitSet::new(n),
            // Each cell is saved at most once per step, so this never grows.
            saved: Vec::with_capacity(n),
            changed: Vec::with_capacity(n),
        }
    }

    pub fn cols(&self) -> usize {
        self.cols
    }

    pub fn rows(&self) -> usize {
        self.rows
    }

    pub fn cells(&self) -> &[Cell] {
        &self.cells
    }

    #[inline]
    pub fn get(&self, i: usize) -> Cell {
        self.cells[i]
    }

    /// Writes a cell; coordinates off the grid are ignored.
    #[inline]
    pub fn set(&mut self, x: i32, y: i32, cell: Cell) {
        if x >= 0 && y >= 0 && (x as usize) < self.cols && (y as usize) < self.rows {
            self.set_index(y as usize * self.cols + x as usize, cell);
        }
    }

    #[inline]
    pub fn set_index(&mut self, i: usize, cell: Cell) {
        if self.touched.insert(i) {
            self.saved.push((i as u32, self.cells[i]));
        }
        self.cells[i] = cell;
    }

    pub fn begin_step(&mut self) {
        self.changed.clear();
    }

    pub fn end_step(&mut self) {
        for &(i, before) in &self.saved {
            self.touched.remove(i as usize);
            if self.cells[i as usize] != before {
                self.changed.push(i);
            }
        }
        self.saved.clear();
    }

    /// Indices of cells that changed in the last step.
    pub fn changed(&self) -> &[u32] {
        &self.changed
    }

    /// Blanks every cell that holds something.
    pub fn clear(&mut self) {
        for i in 0..self.cells.len() {
            if !self.cells[i].is_blank() {
                self.set_index(i, Cell::BLANK);
            }
        }
    }

    /// Cells holding a character.
    pub fn drawn(&self) -> usize {
        self.cells.iter().filter(|c| !c.is_blank()).count()
    }

    /// The grid as text, one line per row, trailing spaces trimmed.
    pub fn text(&self) -> String {
        let mut out = String::with_capacity((self.cols + 1) * self.rows);
        for row in self.cells.chunks(self.cols.max(1)) {
            let line: String = row.iter().map(|c| c.ch).collect();
            out.push_str(line.trim_end());
            out.push('\n');
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_only_net_changes() {
        let mut g = Grid::new(4, 3);
        let a = Cell::new('a', Rgb(1));
        g.begin_step();
        g.set(1, 1, a);
        g.set(2, 1, a);
        g.set(2, 1, Cell::BLANK); // written then undone: no change
        g.set(9, 9, a); // off grid
        g.set(-1, 0, a);
        g.end_step();
        assert_eq!(g.changed(), &[5]);

        g.begin_step();
        g.set(1, 1, Cell::BLANK);
        g.set(1, 1, a); // same as before the step
        g.end_step();
        assert!(g.changed().is_empty());

        g.begin_step();
        g.clear();
        g.end_step();
        assert_eq!(g.changed(), &[5]);
        assert_eq!(g.drawn(), 0);
    }

    #[test]
    fn blank_ignores_colour() {
        assert_eq!(Cell::new(' ', Rgb(0x123456)), Cell::BLANK);
    }

    #[test]
    fn text_dump() {
        let mut g = Grid::new(3, 2);
        g.set(0, 0, Cell::new('x', Rgb(0)));
        g.set(2, 1, Cell::new('y', Rgb(0)));
        assert_eq!(g.text(), "x\n  y\n");
        assert_eq!(g.drawn(), 2);
    }
}

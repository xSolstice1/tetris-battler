//! The playfield grid. Row 0 is the top. The top `HIDDEN_ROWS` rows are a buffer
//! above the visible field (pieces spawn there, and garbage can push blocks up into it).

use crate::piece::PieceKind;

pub const WIDTH: usize = 10;
pub const VISIBLE_ROWS: usize = 20;
pub const TOTAL_ROWS: usize = 40;
pub const HIDDEN_ROWS: usize = TOTAL_ROWS - VISIBLE_ROWS;

/// What occupies a cell: part of a locked piece, or a garbage block sent by an opponent.
/// Chaos adds cursed garbage (ice, bombs, vines) and Tug of War's wall rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Cell {
    Piece(PieceKind),
    Garbage,
    /// Cursed garbage: a row of it cracks into plain garbage (with a new hole) the first
    /// time it's cleared instead of going.
    Ice,
    /// Cursed garbage: explodes into more garbage if it's still on the field when its fuse
    /// runs out.
    Bomb,
    /// Cursed garbage: creeps up into the empty cell above it every few pieces.
    Vine,
    /// Tug of War: the other side's territory. Whole rows, never cleared.
    Wall,
}

impl Cell {
    /// Garbage of any kind (cursed included): what a heal digs out.
    pub fn is_garbage(self) -> bool {
        matches!(self, Cell::Garbage | Cell::Ice | Cell::Bomb | Cell::Vine)
    }

    /// Cursed garbage (what Tidy Up turns plain).
    pub fn is_cursed(self) -> bool {
        matches!(self, Cell::Ice | Cell::Bomb | Cell::Vine)
    }
}

/// What's cursed about a garbage chunk.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Curse {
    #[default]
    None,
    /// The rows are ice.
    Ice,
    /// One bomb in the top row.
    Bomb,
    /// One vine in the top row.
    Vine,
}

pub type Row = [Option<Cell>; WIDTH];

#[derive(Clone, Debug, PartialEq)]
pub struct Board {
    rows: Vec<Row>,
}

impl Default for Board {
    fn default() -> Self {
        Self::new()
    }
}

impl Board {
    pub fn new() -> Self {
        Board {
            rows: vec![[None; WIDTH]; TOTAL_ROWS],
        }
    }

    pub fn get(&self, x: usize, y: usize) -> Option<Cell> {
        self.rows[y][x]
    }

    /// In bounds and empty. Anything outside the field counts as solid.
    pub fn is_free(&self, x: i32, y: i32) -> bool {
        x >= 0
            && y >= 0
            && (x as usize) < WIDTH
            && (y as usize) < TOTAL_ROWS
            && self.rows[y as usize][x as usize].is_none()
    }

    pub fn fits(&self, kind: PieceKind, rot: u8, x: i32, y: i32) -> bool {
        kind.cells(rot)
            .iter()
            .all(|&(cx, cy)| self.is_free(x + cx, y + cy))
    }

    /// Writes a piece into the grid. Caller must have checked `fits`.
    pub fn place(&mut self, kind: PieceKind, rot: u8, x: i32, y: i32) {
        for (cx, cy) in kind.cells(rot) {
            self.rows[(y + cy) as usize][(x + cx) as usize] = Some(Cell::Piece(kind));
        }
    }

    pub fn row(&self, y: usize) -> Row {
        self.rows[y]
    }

    /// Indices of completely filled rows, top to bottom (wall rows never count).
    pub fn full_rows(&self) -> Vec<usize> {
        (0..TOTAL_ROWS)
            .filter(|&y| self.rows[y].iter().all(Option::is_some) && !self.rows[y].contains(&Some(Cell::Wall)))
            .collect()
    }

    /// Rows of wall at the bottom (Tug of War).
    pub fn walls(&self) -> usize {
        self.rows.iter().rev().take_while(|r| r.contains(&Some(Cell::Wall))).count()
    }

    /// Pushes `n` wall rows up from the bottom. False if that shoved blocks off the top.
    pub fn push_walls(&mut self, n: usize) -> bool {
        let mut fits = true;
        for _ in 0..n {
            if self.rows[0].iter().any(Option::is_some) {
                fits = false;
            }
            self.rows.remove(0);
            self.rows.push([Some(Cell::Wall); WIDTH]);
        }
        fits
    }

    /// Takes up to `n` wall rows off the bottom (everything above drops). Returns how many.
    pub fn pull_walls(&mut self, n: usize) -> usize {
        let k = n.min(self.walls());
        for _ in 0..k {
            self.rows.pop();
            self.rows.insert(0, [None; WIDTH]);
        }
        k
    }

    /// Removes the lowest row holding garbage (cursed or not), above any walls: a heal.
    /// Returns whether there was one.
    pub fn remove_lowest_garbage(&mut self) -> bool {
        let floor = TOTAL_ROWS - self.walls();
        let Some(y) = (0..floor).rev().find(|&y| self.rows[y].iter().flatten().any(|c| c.is_garbage())) else {
            return false;
        };
        self.rows.remove(y);
        self.rows.insert(0, [None; WIDTH]);
        true
    }

    /// Removes the bottom `n` rows above any walls, whatever they hold (Wings). Returns how
    /// many had anything in them.
    pub fn lift_bottom(&mut self, n: usize) -> usize {
        let floor = TOTAL_ROWS - self.walls();
        let mut filled = 0;
        for _ in 0..n {
            let y = floor - 1;
            if self.rows[y].iter().any(Option::is_some) {
                filled += 1;
            }
            self.rows.remove(y);
            self.rows.insert(0, [None; WIDTH]);
        }
        filled
    }

    /// Every cursed cell turns into plain garbage. Returns how many there were.
    pub fn purify(&mut self) -> usize {
        let mut n = 0;
        for c in self.rows.iter_mut().flatten() {
            if c.is_some_and(Cell::is_cursed) {
                *c = Some(Cell::Garbage);
                n += 1;
            }
        }
        n
    }

    /// How many cells of `cell` there are.
    pub fn count(&self, cell: Cell) -> usize {
        self.rows.iter().flatten().filter(|&&c| c == Some(cell)).count()
    }

    /// Turns every `from` cell into `to`.
    pub fn replace(&mut self, from: Cell, to: Option<Cell>) {
        for c in self.rows.iter_mut().flatten() {
            if *c == Some(from) {
                *c = to;
            }
        }
    }

    /// Vines grow: the top vine of each column creeps into the empty cell above it (never
    /// above the visible field). Returns how many grew.
    pub fn grow_vines(&mut self) -> usize {
        let mut grew = 0;
        for x in 0..WIDTH {
            let Some(y) = (0..TOTAL_ROWS).find(|&y| self.rows[y][x] == Some(Cell::Vine)) else {
                continue;
            };
            if y > HIDDEN_ROWS && self.rows[y - 1][x].is_none() {
                self.rows[y - 1][x] = Some(Cell::Vine);
                grew += 1;
            }
        }
        grew
    }

    /// An ice row that was just filled cracks instead of clearing: its ice turns into plain
    /// garbage and the cell at `hole` opens.
    pub fn crack(&mut self, y: usize, hole: usize) {
        for c in self.rows[y].iter_mut() {
            if *c == Some(Cell::Ice) {
                *c = Some(Cell::Garbage);
            }
        }
        self.rows[y][hole % WIDTH] = None;
    }

    /// Removes the given rows (ascending order) and shifts everything above them down.
    pub fn remove_rows(&mut self, ys: &[usize]) {
        for &y in ys.iter().rev() {
            self.rows.remove(y);
        }
        for _ in ys {
            self.rows.insert(0, [None; WIDTH]);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.rows.iter().flatten().all(Option::is_none)
    }

    /// Pushes `lines` garbage rows (solid except column `hole`) up from the bottom.
    /// Returns false if that shoved any block off the top of the field (a top out).
    pub fn push_garbage(&mut self, lines: usize, hole: usize) -> bool {
        self.push_cursed(lines, hole, Curse::None, 0)
    }

    /// Like `push_garbage`, cursed: ice rows, or a bomb / vine at column `spot` of the top
    /// row (moved off the hole). Garbage rises above any wall rows.
    pub fn push_cursed(&mut self, lines: usize, hole: usize, curse: Curse, spot: usize) -> bool {
        let mut fits = true;
        let fill = if curse == Curse::Ice { Cell::Ice } else { Cell::Garbage };
        let mut row = [Some(fill); WIDTH];
        row[hole % WIDTH] = None;
        let floor = TOTAL_ROWS - self.walls();
        for i in 0..lines {
            if self.rows[0].iter().any(Option::is_some) {
                fits = false;
            }
            self.rows.remove(0);
            let mut r = row;
            if i == 0 {
                let mut at = spot % WIDTH;
                if at == hole % WIDTH {
                    at = (at + 1) % WIDTH;
                }
                match curse {
                    Curse::Bomb => r[at] = Some(Cell::Bomb),
                    Curse::Vine => r[at] = Some(Cell::Vine),
                    Curse::None | Curse::Ice => {}
                }
            }
            self.rows.insert(floor - 1, r);
        }
        fits
    }

    /// Writes one cell (mirroring a remote player's field).
    pub fn put(&mut self, x: usize, y: usize, cell: Option<Cell>) {
        self.rows[y][x] = cell;
    }

    /// Direct cell write for tests and debug board presets.
    #[cfg(any(test, debug_assertions))]
    pub fn set(&mut self, x: usize, y: usize, kind: PieceKind) {
        self.rows[y][x] = Some(Cell::Piece(kind));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clears_full_rows_and_drops_the_rest() {
        let mut b = Board::new();
        let bottom = TOTAL_ROWS - 1;
        for x in 0..WIDTH {
            b.set(x, bottom, PieceKind::I);
        }
        b.set(0, bottom - 1, PieceKind::T);

        let full = b.full_rows();
        assert_eq!(full, vec![bottom]);
        b.remove_rows(&full);
        assert_eq!(b.get(0, bottom), Some(Cell::Piece(PieceKind::T)));
        assert_eq!(b.get(1, bottom), None);
        assert_eq!(b.rows.len(), TOTAL_ROWS);
    }

    #[test]
    fn removes_non_adjacent_rows() {
        let mut b = Board::new();
        let bottom = TOTAL_ROWS - 1;
        for x in 0..WIDTH {
            b.set(x, bottom, PieceKind::I);
            b.set(x, bottom - 2, PieceKind::I);
        }
        b.set(3, bottom - 1, PieceKind::S); // survives between the two full rows
        b.set(5, bottom - 3, PieceKind::Z); // survives above both

        let full = b.full_rows();
        assert_eq!(full, vec![bottom - 2, bottom]);
        b.remove_rows(&full);
        assert_eq!(b.get(3, bottom), Some(Cell::Piece(PieceKind::S)));
        assert_eq!(b.get(5, bottom - 1), Some(Cell::Piece(PieceKind::Z)));
    }

    #[test]
    fn garbage_rises_from_the_bottom_with_a_hole() {
        let mut b = Board::new();
        let bottom = TOTAL_ROWS - 1;
        b.set(2, bottom, PieceKind::O);
        assert!(b.push_garbage(2, 7));
        assert_eq!(b.get(2, bottom - 2), Some(Cell::Piece(PieceKind::O)), "stack pushed up");
        for y in [bottom - 1, bottom] {
            assert_eq!(b.get(7, y), None, "hole");
            assert_eq!(b.get(0, y), Some(Cell::Garbage));
        }
        assert_eq!(b.rows.len(), TOTAL_ROWS);
    }

    #[test]
    fn garbage_pushing_blocks_off_the_top_reports_top_out() {
        let mut b = Board::new();
        b.set(4, 0, PieceKind::I);
        assert!(!b.push_garbage(1, 0));
    }

    #[test]
    fn walls_rise_under_the_stack_never_clear_and_come_back_off() {
        let mut b = Board::new();
        let bottom = TOTAL_ROWS - 1;
        b.set(2, bottom, PieceKind::O);
        assert!(b.push_walls(3));
        assert_eq!(b.walls(), 3);
        assert_eq!(b.get(2, bottom - 3), Some(Cell::Piece(PieceKind::O)));
        assert!(b.full_rows().is_empty(), "a wall row is full but never clears");
        // Garbage rises above the walls.
        assert!(b.push_garbage(1, 0));
        assert_eq!(b.get(1, bottom - 3), Some(Cell::Garbage));
        assert_eq!(b.get(2, bottom - 4), Some(Cell::Piece(PieceKind::O)));
        assert_eq!(b.pull_walls(5), 3);
        assert_eq!(b.walls(), 0);
        assert_eq!(b.get(2, bottom - 1), Some(Cell::Piece(PieceKind::O)));
    }

    #[test]
    fn cursed_garbage_and_its_cures() {
        let mut b = Board::new();
        let bottom = TOTAL_ROWS - 1;
        // A vine on its own creeps up a cell at a time.
        b.push_cursed(1, 9, Curse::Vine, 5);
        assert_eq!(b.get(5, bottom), Some(Cell::Vine));
        assert_eq!(b.grow_vines(), 1);
        assert_eq!(b.get(5, bottom - 1), Some(Cell::Vine));
        // Garbage rises from the bottom: the newest chunk is lowest.
        b.push_cursed(1, 0, Curse::Bomb, 0);
        assert_eq!(b.get(1, bottom), Some(Cell::Bomb), "moved off the hole");
        assert_eq!(b.count(Cell::Bomb), 1);
        assert!(b.push_cursed(2, 4, Curse::Ice, 0));
        assert_eq!(b.get(0, bottom), Some(Cell::Ice));
        assert_eq!(b.get(4, bottom), None);
        assert_eq!(b.get(1, bottom - 2), Some(Cell::Bomb));
        b.crack(bottom, 7);
        assert_eq!(b.get(0, bottom), Some(Cell::Garbage));
        assert_eq!(b.get(7, bottom), None);
        assert!(b.purify() > 0);
        assert_eq!(b.count(Cell::Ice) + b.count(Cell::Bomb) + b.count(Cell::Vine), 0);
        assert!(b.remove_lowest_garbage());
        assert_eq!(b.lift_bottom(2), 2);
    }

    #[test]
    fn walls_and_floor_are_solid() {
        let b = Board::new();
        assert!(!b.is_free(-1, 0));
        assert!(!b.is_free(WIDTH as i32, 0));
        assert!(!b.is_free(0, TOTAL_ROWS as i32));
        assert!(b.is_free(0, 0));
    }
}

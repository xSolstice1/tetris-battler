//! Rules for a single player's field: movement, rotation, gravity, lock delay,
//! hold, preview queue, line clears and scoring. No rendering or input here, so
//! it's unit-testable and can later be driven by a bot or the network.
//!
//! Everything noteworthy that happens is pushed as an [`Event`]; the effects layer
//! (and later audio and the battle layer) consume those. Logic never waits on them.

use std::collections::VecDeque;

use crate::bag::{Bag, Rng};
use crate::board::{Board, Cell, Curse, HIDDEN_ROWS, Row, TOTAL_ROWS, WIDTH};
use crate::piece::PieceKind;
use crate::stats::Stats;

pub const NEXT_PREVIEW: usize = 5;
const LOCK_DELAY: f32 = 0.5;
const MAX_LOCK_RESETS: u32 = 15;
const SPAWN_X: i32 = 3;
/// Box top sits one row above the visible field, so the piece's lower row starts visible.
const SPAWN_Y: i32 = HIDDEN_ROWS as i32 - 1;

/// Keys held as a piece spawns (initial rotation / initial hold, "IRS" / "IHS"): the new
/// piece spawns already rotated or swapped with hold, which can dodge a block out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Initial {
    /// Some(true) = clockwise, Some(false) = counter-clockwise.
    pub rotate: Option<bool>,
    pub hold: bool,
}

/// Garbage lines sent per clear, indexed by lines cleared.
const LINE_ATTACK: [u32; 5] = [0, 0, 1, 2, 4];
/// T-spin attack, indexed by lines cleared (zero-line T-spins send nothing).
const T_SPIN_ATTACK: [u32; 4] = [0, 2, 4, 6];
/// Bonus by combo count (0 = first clear of a chain); the last entry repeats.
const COMBO_ATTACK: [u32; 12] = [0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 4, 5];
const BACK_TO_BACK_ATTACK: u32 = 1;
const PERFECT_CLEAR_ATTACK: u32 = 10;
/// At most this many garbage rows rise per lock; the rest wait for the next one.
const MAX_GARBAGE_PER_LOCK: u32 = 8;
/// Pieces a bomb waits on the field before it goes off...
pub const BOMB_FUSE: u32 = 8;
/// ...and the garbage rows it raises when it does.
const BOMB_BLAST: u32 = 2;
/// Vines creep up a cell every this many pieces.
pub const VINE_EVERY: u32 = 3;
/// Rows a revive leaves at the bottom of the field.
const REVIVE_KEEP: usize = 4;

/// Attack value of a clear, before it cancels any incoming garbage.
pub fn attack_for(lines: u32, t_spin: bool, back_to_back: bool, combo: u32, perfect_clear: bool) -> u32 {
    if lines == 0 {
        return 0;
    }
    let base = if t_spin {
        T_SPIN_ATTACK[lines.min(3) as usize]
    } else {
        LINE_ATTACK[lines.min(4) as usize]
    };
    let mut attack = base + COMBO_ATTACK[(combo as usize).min(COMBO_ATTACK.len() - 1)];
    if back_to_back {
        attack += BACK_TO_BACK_ATTACK;
    }
    if perfect_clear {
        attack += PERFECT_CLEAR_ATTACK;
    }
    attack
}

/// A chunk of incoming garbage: rows share one hole column (and any curse).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Garbage {
    lines: u32,
    hole: usize,
    curse: Curse,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    MoveLeft,
    MoveRight,
    SoftDrop,
    HardDrop,
    RotateCw,
    RotateCcw,
    Hold,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Active {
    pub kind: PieceKind,
    pub rot: u8,
    pub x: i32,
    pub y: i32,
}

impl Active {
    /// Absolute board cells occupied by this piece.
    pub fn cells(&self) -> [(i32, i32); 4] {
        self.kind
            .cells(self.rot)
            .map(|(cx, cy)| (self.x + cx, self.y + cy))
    }
}

/// A line clear (or a zero-line T-spin). `rows` are pre-clear board indices,
/// top to bottom, and `snapshot` holds what those rows contained.
#[derive(Clone, Debug, PartialEq)]
pub struct LineClear {
    pub rows: Vec<usize>,
    pub snapshot: Vec<Row>,
    pub t_spin: bool,
    pub back_to_back: bool,
    pub combo: u32,
    pub perfect_clear: bool,
    /// Attack value of this clear (garbage lines), before cancelling.
    pub attack: u32,
    /// How much of `attack` went into cancelling incoming garbage.
    pub cancelled: u32,
}

impl LineClear {
    pub fn lines(&self) -> u32 {
        self.rows.len() as u32
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Moved,
    Rotated,
    SoftDropped,
    /// Emitted before the matching `Locked`. `piece` is the position before the drop
    /// and `board` the field before the piece locked, so the effects layer can show
    /// the piece travelling down before the logic's result (lock, clears) appears.
    HardDropped {
        piece: Active,
        distance: i32,
        board: Board,
    },
    Locked { piece: Active },
    LinesCleared(LineClear),
    Held,
    Spawned,
    LevelUp { level: u32 },
    /// Garbage was queued against this player; it rises on their next non-clearing lock.
    GarbageIncoming { lines: u32 },
    /// Queued garbage just pushed the stack up.
    GarbageRose { lines: u32 },
    /// Ice rows (pre-clear indices) were filled and cracked instead of clearing.
    IceCracked { rows: Vec<usize> },
    /// A clear took a bomb with it before it went off.
    BombDefused,
    /// A bomb's fuse ran out: more garbage rose.
    BombExploded { lines: u32 },
    VinesGrew { cells: u32 },
    /// Tug of War: wall rows came in (the rope moved toward us) or went (away).
    WallsMoved { delta: i32 },
    /// Garbage dug out by an effect (a heal, Wings).
    Lifted { rows: u32 },
    /// A revive cleared the field instead of the game ending.
    Revived,
    GameOver,
}

pub struct Game {
    pub board: Board,
    pub active: Active,
    pub hold: Option<PieceKind>,
    pub hold_used: bool,
    pub next: VecDeque<PieceKind>,
    pub score: u64,
    pub lines: u32,
    pub level: u32,
    pub game_over: bool,
    /// Multiplies gravity speed (battle abilities use this). 1.0 = normal.
    pub gravity_scale: f32,
    pub stats: Stats,
    /// IRS / IHS keys held right now (set by the input layer each frame).
    pub initial: Initial,
    bag: Bag,
    pending_garbage: VecDeque<Garbage>,
    garbage_rng: Rng,
    /// Level rises with lines cleared unless a mode has fixed it via `set_level`.
    auto_level: bool,
    combo: i32,
    back_to_back: bool,
    /// Pieces left before the bombs on the field go off (None: no bombs).
    pub bomb_fuse: Option<u32>,
    /// Pieces locked with vines on the field (they grow every `VINE_EVERY`).
    vine_clock: u32,
    gravity_acc: f32,
    lock_timer: f32,
    lock_resets: u32,
    lowest_y: i32,
    last_move_was_rotation: bool,
    events: Vec<Event>,
}

/// Seconds per row at a given level (guideline curve), capped at level 20.
fn gravity_interval(level: u32) -> f32 {
    let l = (level.clamp(1, 20) - 1) as f32;
    (0.8 - l * 0.007).powf(l)
}

impl Game {
    pub fn new(seed: u64) -> Self {
        let mut bag = Bag::new(seed);
        let first = bag.next();
        let next = (0..NEXT_PREVIEW).map(|_| bag.next()).collect();
        let mut game = Game {
            board: Board::new(),
            active: Active {
                kind: first,
                rot: 0,
                x: SPAWN_X,
                y: SPAWN_Y,
            },
            hold: None,
            hold_used: false,
            next,
            score: 0,
            lines: 0,
            level: 1,
            game_over: false,
            gravity_scale: 1.0,
            stats: Stats::default(),
            initial: Initial::default(),
            bag,
            pending_garbage: VecDeque::new(),
            garbage_rng: Rng::new(seed.rotate_left(17) ^ 0x6A4B_A6E5),
            auto_level: true,
            combo: -1,
            back_to_back: false,
            bomb_fuse: None,
            vine_clock: 0,
            gravity_acc: 0.0,
            lock_timer: 0.0,
            lock_resets: 0,
            lowest_y: SPAWN_Y,
            last_move_was_rotation: false,
            events: Vec::new(),
        };
        game.spawn(first);
        game
    }

    pub fn apply(&mut self, action: Action) {
        if self.game_over {
            return;
        }
        match action {
            Action::MoveLeft | Action::MoveRight => {
                let dx = if action == Action::MoveLeft { -1 } else { 1 };
                if self.try_move(dx, 0) {
                    self.events.push(Event::Moved);
                }
            }
            Action::SoftDrop => {
                if self.try_move(0, 1) {
                    self.score += 1;
                    self.events.push(Event::SoftDropped);
                }
            }
            Action::HardDrop => self.hard_drop(),
            Action::RotateCw => self.rotate(true),
            Action::RotateCcw => self.rotate(false),
            Action::Hold => self.hold_piece(),
        }
    }

    /// Advances gravity and lock delay by `dt` seconds.
    pub fn tick(&mut self, dt: f32) {
        if self.game_over {
            return;
        }
        self.stats.time += dt;
        if self.grounded() {
            self.gravity_acc = 0.0;
            self.lock_timer += dt;
            if self.lock_timer >= LOCK_DELAY {
                self.lock();
            }
        } else {
            self.gravity_acc += dt;
            let step = gravity_interval(self.level) / self.gravity_scale.max(0.01);
            while self.gravity_acc >= step {
                self.gravity_acc -= step;
                if !self.try_move(0, 1) {
                    self.gravity_acc = 0.0;
                    break;
                }
            }
        }
    }

    /// Row the active piece would land on if hard-dropped.
    pub fn ghost_y(&self) -> i32 {
        let a = self.active;
        let mut y = a.y;
        while self.board.fits(a.kind, a.rot, a.x, y + 1) {
            y += 1;
        }
        y
    }

    /// 0.0 while airborne, rising to 1.0 as the lock delay runs out.
    pub fn lock_progress(&self) -> f32 {
        if self.game_over || !self.grounded() {
            0.0
        } else {
            (self.lock_timer / LOCK_DELAY).min(1.0)
        }
    }

    pub fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }

    /// Queues garbage against this player. It rises on their next lock that
    /// doesn't clear lines, unless their clears cancel it first.
    pub fn receive_garbage(&mut self, lines: u32) {
        self.receive_cursed(lines, Curse::None);
    }

    /// Queues cursed garbage (Chaos).
    pub fn receive_cursed(&mut self, lines: u32, curse: Curse) {
        if lines == 0 || self.game_over {
            return;
        }
        let hole = self.garbage_rng.below(WIDTH);
        self.pending_garbage.push_back(Garbage { lines, hole, curse });
        self.events.push(Event::GarbageIncoming { lines });
    }

    /// The curses waiting in the incoming garbage, oldest first.
    pub fn pending_curses(&self) -> Vec<(u32, Curse)> {
        self.pending_garbage.iter().map(|g| (g.lines, g.curse)).collect()
    }

    /// Wall rows at the bottom (Tug of War).
    pub fn walls(&self) -> u32 {
        self.board.walls() as u32
    }

    /// Tug of War: `n` wall rows come in under the stack (the rope moved toward us).
    /// Tops out if the stack is pushed off the top.
    pub fn push_walls(&mut self, n: u32) {
        if n == 0 || self.game_over {
            return;
        }
        let fits = self.board.push_walls(n as usize);
        self.events.push(Event::WallsMoved { delta: n as i32 });
        self.settle(fits);
    }

    /// Tug of War: up to `n` of our wall rows go (the rope moved away). Returns how many.
    pub fn pull_walls(&mut self, n: u32) -> u32 {
        if self.game_over {
            return 0;
        }
        let k = self.board.pull_walls(n as usize) as u32;
        if k > 0 {
            self.events.push(Event::WallsMoved { delta: -(k as i32) });
            self.settle(true);
        }
        k
    }

    /// Digs out the `n` lowest garbage rows (a heal). Returns how many there were.
    pub fn heal(&mut self, n: u32) -> u32 {
        if self.game_over {
            return 0;
        }
        let k = (0..n).take_while(|_| self.board.remove_lowest_garbage()).count() as u32;
        if k > 0 {
            self.events.push(Event::Lifted { rows: k });
            self.settle(true);
            self.check_bombs();
        }
        k
    }

    /// Takes the bottom `n` rows out, whatever is in them (Wings). Returns how many held
    /// anything.
    pub fn lift(&mut self, n: u32) -> u32 {
        if self.game_over {
            return 0;
        }
        let k = self.board.lift_bottom(n as usize) as u32;
        self.events.push(Event::Lifted { rows: k });
        self.settle(true);
        self.check_bombs();
        k
    }

    /// Every cursed cell on the field turns plain (Tidy Up), and the waiting garbage loses
    /// its curses. Returns how many cells changed.
    pub fn purify(&mut self) -> u32 {
        for g in &mut self.pending_garbage {
            g.curse = Curse::None;
        }
        let n = self.board.purify() as u32;
        self.check_bombs();
        n
    }

    /// Clears the top of a topped-out field (a revive): only the bottom `REVIVE_KEEP` rows
    /// stay, the incoming garbage goes, and play goes on with the next piece.
    pub fn revive(&mut self) {
        if !self.game_over {
            return;
        }
        let floor = TOTAL_ROWS - self.board.walls();
        for y in 0..floor.saturating_sub(REVIVE_KEEP) {
            for x in 0..WIDTH {
                self.board.put(x, y, None);
            }
        }
        self.pending_garbage.clear();
        self.bomb_fuse = None;
        self.events.retain(|e| *e != Event::GameOver);
        self.events.push(Event::Revived);
        self.game_over = false;
        self.hold_used = false;
        let kind = self.pop_next();
        self.spawn(kind);
    }

    /// After the stack moved under the falling piece: lifts the piece clear of it (a few
    /// rows at most), and tops out if `fits` is false or it can't be.
    fn settle(&mut self, fits: bool) {
        let a = self.active;
        let mut y = a.y;
        while !self.board.fits(a.kind, a.rot, a.x, y) && y > a.y - 8 {
            y -= 1;
        }
        let ok = fits && self.board.fits(a.kind, a.rot, a.x, y);
        self.active.y = y;
        self.lowest_y = self.lowest_y.min(y);
        if !ok {
            self.end_game();
        }
    }

    /// No bombs left on the field: no fuse.
    fn check_bombs(&mut self) {
        if self.board.count(Cell::Bomb) == 0 {
            self.bomb_fuse = None;
        }
    }

    /// Shows `lines` of garbage waiting (a remote player's mirror; nothing will rise).
    pub fn mirror_pending(&mut self, lines: u32) {
        self.pending_garbage.clear();
        if lines > 0 {
            self.pending_garbage.push_back(Garbage { lines, hole: 0, curse: Curse::None });
        }
    }

    /// Total garbage lines waiting to rise.
    pub fn pending_garbage(&self) -> u32 {
        self.pending_garbage.iter().map(|g| g.lines).sum()
    }

    /// Forgives up to `lines` of queued garbage, oldest first (a quiz reward). Returns how many.
    pub fn forgive_garbage(&mut self, lines: u32) -> u32 {
        self.cancel_garbage(lines)
    }

    /// Raises `lines` of garbage at once, not queued (a quiz penalty): no clear can cancel
    /// it. A falling piece the rows run into is lifted with them. Tops out if it doesn't fit.
    pub fn raise_now(&mut self, lines: u32) {
        if lines == 0 || self.game_over {
            return;
        }
        let hole = self.garbage_rng.below(WIDTH);
        let mut fits = self.board.push_garbage(lines as usize, hole);
        let a = self.active;
        let mut y = a.y;
        while !self.board.fits(a.kind, a.rot, a.x, y) && y > a.y - lines as i32 {
            y -= 1;
        }
        fits &= self.board.fits(a.kind, a.rot, a.x, y);
        self.active.y = y;
        self.lowest_y = self.lowest_y.min(y);
        self.events.push(Event::GarbageRose { lines });
        if !fits {
            self.end_game();
        }
    }

    /// Drops all incoming garbage (e.g. between battle opponents).
    pub fn clear_pending_garbage(&mut self) {
        self.pending_garbage.clear();
    }

    /// Fixes the level (gravity) and stops it rising with lines cleared.
    pub fn set_level(&mut self, level: u32) {
        self.auto_level = false;
        self.level = level.max(1);
    }

    /// Replaces the field and active piece. Debug presets only.
    #[cfg(debug_assertions)]
    pub fn load_preset(&mut self, board: Board, kind: PieceKind) {
        self.board = board;
        self.hold_used = false;
        self.game_over = false;
        self.spawn(kind);
    }

    /// The last difficult clear (quad or T-spin) is still chaining back-to-back.
    pub fn back_to_back(&self) -> bool {
        self.back_to_back
    }

    /// Clears in a row so far (-1 when the last lock cleared nothing).
    pub fn combo(&self) -> i32 {
        self.combo
    }

    /// The active piece is resting on the stack or floor.
    pub fn grounded(&self) -> bool {
        let a = self.active;
        !self.board.fits(a.kind, a.rot, a.x, a.y + 1)
    }

    fn try_move(&mut self, dx: i32, dy: i32) -> bool {
        let a = self.active;
        if !self.board.fits(a.kind, a.rot, a.x + dx, a.y + dy) {
            return false;
        }
        self.active.x += dx;
        self.active.y += dy;
        self.last_move_was_rotation = false;
        self.after_move();
        true
    }

    fn rotate(&mut self, clockwise: bool) {
        let a = self.active;
        let to = if clockwise { (a.rot + 1) % 4 } else { (a.rot + 3) % 4 };
        for (dx, dy) in a.kind.kicks(a.rot, clockwise) {
            if self.board.fits(a.kind, to, a.x + dx, a.y + dy) {
                self.active = Active {
                    rot: to,
                    x: a.x + dx,
                    y: a.y + dy,
                    ..a
                };
                self.last_move_was_rotation = true;
                self.after_move();
                self.events.push(Event::Rotated);
                return;
            }
        }
    }

    /// Lock-delay bookkeeping: reaching a new lowest row refreshes everything;
    /// moving while on the ground buys more time, up to `MAX_LOCK_RESETS` times.
    fn after_move(&mut self) {
        if self.active.y > self.lowest_y {
            self.lowest_y = self.active.y;
            self.lock_resets = 0;
            self.lock_timer = 0.0;
        } else if self.grounded() && self.lock_resets < MAX_LOCK_RESETS {
            self.lock_resets += 1;
            self.lock_timer = 0.0;
        }
    }

    fn hard_drop(&mut self) {
        let start = self.active;
        let target = self.ghost_y();
        let distance = target - start.y;
        if distance > 0 {
            self.active.y = target;
            self.last_move_was_rotation = false;
        }
        self.score += 2 * distance as u64;
        self.events.push(Event::HardDropped {
            piece: start,
            distance,
            board: self.board.clone(),
        });
        self.lock();
    }

    fn hold_piece(&mut self) {
        if self.hold_used {
            return;
        }
        let current = self.active.kind;
        let kind = match self.hold.replace(current) {
            Some(held) => held,
            None => self.pop_next(),
        };
        self.events.push(Event::Held);
        self.spawn(kind);
        self.hold_used = true;
    }

    fn pop_next(&mut self) -> PieceKind {
        let kind = self.next.pop_front().expect("preview queue is never empty");
        self.next.push_back(self.bag.next());
        kind
    }

    /// Spawns `kind` (block out if it can't). With `initial`, held IRS / IHS keys apply as
    /// it appears: hold swaps it first, rotate turns it (with kicks), so a blocked spawn can
    /// still be saved.
    fn spawn(&mut self, kind: PieceKind) {
        self.spawn_with(kind, false);
    }

    fn spawn_with(&mut self, mut kind: PieceKind, initial: bool) {
        if initial && self.initial.hold && !self.hold_used {
            kind = match self.hold.replace(kind) {
                Some(held) => held,
                None => self.pop_next(),
            };
            self.hold_used = true;
            self.events.push(Event::Held);
        }
        self.active = Active {
            kind,
            rot: 0,
            x: SPAWN_X,
            y: SPAWN_Y,
        };
        self.gravity_acc = 0.0;
        self.lock_timer = 0.0;
        self.lock_resets = 0;
        self.lowest_y = SPAWN_Y;
        self.last_move_was_rotation = false;
        let mut fits = self.board.fits(kind, 0, SPAWN_X, SPAWN_Y);
        if let (true, Some(cw)) = (initial, self.initial.rotate) {
            let before = self.active.rot;
            self.rotate(cw);
            fits |= self.active.rot != before;
        }
        // Block out: no room to spawn.
        if fits {
            self.events.push(Event::Spawned);
        } else {
            self.end_game();
        }
    }

    fn end_game(&mut self) {
        self.game_over = true;
        self.events.push(Event::GameOver);
    }

    /// 3-corner rule: a T whose last move was a rotation, with 3 of the 4
    /// corners around its centre occupied.
    fn is_t_spin(&self) -> bool {
        let a = self.active;
        if a.kind != PieceKind::T || !self.last_move_was_rotation {
            return false;
        }
        [(0, 0), (2, 0), (0, 2), (2, 2)]
            .iter()
            .filter(|&&(cx, cy)| !self.board.is_free(a.x + cx, a.y + cy))
            .count()
            >= 3
    }

    fn lock(&mut self) {
        let piece = self.active;
        let t_spin = self.is_t_spin();
        self.board.place(piece.kind, piece.rot, piece.x, piece.y);
        self.events.push(Event::Locked { piece });

        // The field goes on above the visible rows (garbage can push the stack up there),
        // but a piece locked entirely above them is a lock out, unless it clears a line
        // (a clutch clear).
        let above = piece.cells().iter().all(|&(_, y)| y < HIDDEN_ROWS as i32);

        self.stats.pieces += 1;
        // Filled ice rows crack (and stay) instead of clearing.
        let (ice, rows): (Vec<usize>, Vec<usize>) = self.board.full_rows().into_iter().partition(|&y| self.board.row(y).contains(&Some(Cell::Ice)));
        for &y in &ice {
            let hole = self.garbage_rng.below(WIDTH);
            self.board.crack(y, hole);
        }
        if !ice.is_empty() {
            self.events.push(Event::IceCracked { rows: ice.clone() });
        }
        let cleared = rows.len();
        let snapshot: Vec<Row> = rows.iter().map(|&y| self.board.row(y)).collect();
        self.stats.garbage_cleared += snapshot
            .iter()
            .filter(|row| row.iter().flatten().any(|c| c.is_garbage()))
            .count() as u32;
        let bombs = self.board.count(Cell::Bomb);
        self.board.remove_rows(&rows);
        if bombs > self.board.count(Cell::Bomb) {
            self.events.push(Event::BombDefused);
            self.check_bombs();
        }
        self.score_clear(rows, snapshot, t_spin);
        let busy = cleared > 0 || !ice.is_empty();
        if above && !busy {
            self.end_game();
            return;
        }

        // Garbage only rises when the lock didn't clear (or crack) anything.
        if !busy && !self.raise_garbage() {
            self.end_game();
            return;
        }
        if !self.tick_curses() {
            self.end_game();
            return;
        }

        self.hold_used = false;
        let kind = self.pop_next();
        self.spawn_with(kind, true);
    }

    /// A piece went down: bombs burn their fuse (and go off at zero), vines grow. False if
    /// that topped the player out.
    fn tick_curses(&mut self) -> bool {
        let mut fits = true;
        if self.board.count(Cell::Bomb) > 0 {
            let fuse = match self.bomb_fuse {
                None => BOMB_FUSE,
                Some(f) => f.saturating_sub(1),
            };
            if fuse == 0 {
                self.board.replace(Cell::Bomb, Some(Cell::Garbage));
                let hole = self.garbage_rng.below(WIDTH);
                fits &= self.board.push_garbage(BOMB_BLAST as usize, hole);
                self.bomb_fuse = None;
                self.events.push(Event::BombExploded { lines: BOMB_BLAST });
                self.events.push(Event::GarbageRose { lines: BOMB_BLAST });
            } else {
                self.bomb_fuse = Some(fuse);
            }
        } else {
            self.bomb_fuse = None;
        }
        if self.board.count(Cell::Vine) > 0 {
            self.vine_clock += 1;
            if self.vine_clock % VINE_EVERY == 0 {
                let cells = self.board.grow_vines() as u32;
                if cells > 0 {
                    self.events.push(Event::VinesGrew { cells });
                }
            }
        } else {
            self.vine_clock = 0;
        }
        fits
    }

    /// Raises up to `MAX_GARBAGE_PER_LOCK` queued rows. False if that topped the player out.
    fn raise_garbage(&mut self) -> bool {
        let mut budget = MAX_GARBAGE_PER_LOCK;
        let mut raised = 0;
        let mut fits = true;
        while budget > 0 {
            let Some(chunk) = self.pending_garbage.front_mut() else {
                break;
            };
            let n = chunk.lines.min(budget);
            let spot = self.garbage_rng.below(WIDTH);
            fits &= self.board.push_cursed(n as usize, chunk.hole, chunk.curse, spot);
            // A curse marks one chunk once (a split chunk's second half rises plain).
            if matches!(chunk.curse, Curse::Bomb | Curse::Vine) {
                chunk.curse = Curse::None;
            }
            chunk.lines -= n;
            budget -= n;
            raised += n;
            if chunk.lines == 0 {
                self.pending_garbage.pop_front();
            }
        }
        if raised > 0 {
            self.events.push(Event::GarbageRose { lines: raised });
        }
        fits
    }

    /// Spends `attack` cancelling queued garbage, oldest first. Returns the amount used.
    fn cancel_garbage(&mut self, attack: u32) -> u32 {
        let mut left = attack;
        while left > 0 {
            let Some(chunk) = self.pending_garbage.front_mut() else {
                break;
            };
            let n = chunk.lines.min(left);
            chunk.lines -= n;
            left -= n;
            if chunk.lines == 0 {
                self.pending_garbage.pop_front();
            }
        }
        attack - left
    }

    fn score_clear(&mut self, rows: Vec<usize>, snapshot: Vec<Row>, t_spin: bool) {
        let cleared = rows.len() as u32;
        let level = self.level as u64;
        let base: u64 = match (t_spin, cleared) {
            (false, 0) => 0,
            (false, 1) => 100,
            (false, 2) => 300,
            (false, 3) => 500,
            (false, _) => 800,
            (true, 0) => 400,
            (true, 1) => 800,
            (true, 2) => 1200,
            (true, _) => 1600,
        };

        if cleared == 0 {
            self.combo = -1;
            self.score += base * level;
            if t_spin {
                self.events.push(Event::LinesCleared(LineClear {
                    rows,
                    snapshot,
                    t_spin,
                    back_to_back: false,
                    combo: 0,
                    perfect_clear: false,
                    attack: 0,
                    cancelled: 0,
                }));
            }
            return;
        }

        let difficult = cleared == 4 || t_spin;
        let back_to_back = difficult && self.back_to_back;
        self.back_to_back = difficult;
        self.combo += 1;

        let mut points = base * level;
        if back_to_back {
            points = points * 3 / 2;
        }
        points += 50 * self.combo as u64 * level;
        self.score += points;

        let combo = self.combo as u32;
        let perfect_clear = self.board.is_empty();
        let attack = attack_for(cleared, t_spin, back_to_back, combo, perfect_clear);
        let cancelled = self.cancel_garbage(attack);
        self.stats
            .record_clear(cleared, t_spin, back_to_back, combo, perfect_clear, attack);
        self.events.push(Event::LinesCleared(LineClear {
            rows,
            snapshot,
            t_spin,
            back_to_back,
            combo,
            perfect_clear,
            attack,
            cancelled,
        }));

        self.lines += cleared;
        let new_level = self.lines / 10 + 1;
        if self.auto_level && new_level > self.level {
            self.level = new_level;
            self.events.push(Event::LevelUp { level: new_level });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::{Cell, TOTAL_ROWS, VISIBLE_ROWS};

    fn game_with(kind: PieceKind) -> Game {
        let mut g = Game::new(1);
        g.spawn(kind);
        g.take_events();
        g
    }

    fn clears(events: &[Event]) -> Vec<&LineClear> {
        events
            .iter()
            .filter_map(|e| match e {
                Event::LinesCleared(c) => Some(c),
                _ => None,
            })
            .collect()
    }

    /// Vertical I in the rightmost column, hard-dropped.
    fn drop_i_into_right_well(g: &mut Game) {
        g.apply(Action::RotateCw);
        for _ in 0..10 {
            g.apply(Action::MoveRight);
        }
        g.apply(Action::HardDrop);
    }

    #[test]
    fn hard_drop_locks_and_spawns_next_from_queue() {
        let mut g = Game::new(3);
        let expected_next = g.next[0];
        g.apply(Action::HardDrop);
        assert_eq!(g.active.kind, expected_next);
        assert_eq!(g.next.len(), NEXT_PREVIEW);
        assert!(!g.board.is_empty());
    }

    #[test]
    fn hard_drop_reports_start_and_distance_before_locking() {
        let mut g = game_with(PieceKind::O);
        let start = g.active;
        let landing = g.ghost_y();
        let board_before = g.board.clone();
        g.apply(Action::HardDrop);
        let events = g.take_events();
        assert_eq!(
            events[0],
            Event::HardDropped {
                piece: start,
                distance: landing - start.y,
                board: board_before,
            }
        );
        assert!(matches!(events[1], Event::Locked { .. }));
    }

    #[test]
    fn hold_only_once_per_piece() {
        let mut g = Game::new(5);
        let first = g.active.kind;
        g.apply(Action::Hold);
        assert_eq!(g.hold, Some(first));
        let after_hold = g.active.kind;
        g.apply(Action::Hold);
        assert_eq!(g.active.kind, after_hold, "second hold must be ignored");
        g.apply(Action::HardDrop);
        g.apply(Action::Hold);
        assert_eq!(g.active.kind, first, "hold re-enabled after locking");
    }

    #[test]
    fn i_piece_kicks_off_the_left_wall() {
        let mut g = game_with(PieceKind::I);
        g.apply(Action::RotateCw); // vertical
        for _ in 0..10 {
            g.apply(Action::MoveLeft);
        }
        let x_before = g.active.x;
        g.apply(Action::RotateCw); // would poke through the wall without a kick
        assert_eq!(g.active.rot, 2);
        assert_ne!(g.active.x, x_before);
        assert!(g.board.fits(g.active.kind, g.active.rot, g.active.x, g.active.y));
    }

    #[test]
    fn quad_clear_reports_rows_snapshot_and_perfect_clear() {
        let mut g = game_with(PieceKind::I);
        for y in TOTAL_ROWS - 4..TOTAL_ROWS {
            for x in 0..WIDTH - 1 {
                g.board.set(x, y, PieceKind::J);
            }
        }
        drop_i_into_right_well(&mut g);

        assert_eq!(g.lines, 4);
        let events = g.take_events();
        let c = clears(&events);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].rows, (TOTAL_ROWS - 4..TOTAL_ROWS).collect::<Vec<_>>());
        assert_eq!(c[0].snapshot[0][0], Some(Cell::Piece(PieceKind::J)));
        assert_eq!(c[0].snapshot[0][WIDTH - 1], Some(Cell::Piece(PieceKind::I)));
        assert!(c[0].perfect_clear);
        assert_eq!(c[0].attack, 4 + PERFECT_CLEAR_ATTACK);
    }

    #[test]
    fn non_adjacent_clear_reports_both_rows() {
        let mut g = game_with(PieceKind::I);
        let bottom = TOTAL_ROWS - 1;
        // Rows bottom and bottom-2 need only column 9; rows in between need more.
        for x in 0..WIDTH - 1 {
            g.board.set(x, bottom, PieceKind::J);
            g.board.set(x, bottom - 2, PieceKind::J);
        }
        g.board.set(0, bottom - 1, PieceKind::S);
        g.board.set(0, bottom - 3, PieceKind::S);
        drop_i_into_right_well(&mut g);

        let events = g.take_events();
        let c = clears(&events);
        assert_eq!(c[0].rows, vec![bottom - 2, bottom]);
        assert!(!c[0].perfect_clear);
    }

    #[test]
    fn level_up_fires_once_when_crossing_ten_lines() {
        let mut g = game_with(PieceKind::I);
        g.lines = 8;
        for y in TOTAL_ROWS - 4..TOTAL_ROWS {
            for x in 0..WIDTH - 1 {
                g.board.set(x, y, PieceKind::J);
            }
        }
        drop_i_into_right_well(&mut g);

        let level_ups: Vec<_> = g
            .take_events()
            .into_iter()
            .filter(|e| matches!(e, Event::LevelUp { .. }))
            .collect();
        assert_eq!(level_ups, vec![Event::LevelUp { level: 2 }]);
    }

    #[test]
    fn lock_progress_rises_only_while_grounded() {
        let mut g = game_with(PieceKind::O);
        assert_eq!(g.lock_progress(), 0.0);
        while !g.grounded() {
            g.apply(Action::SoftDrop);
        }
        g.tick(LOCK_DELAY / 2.0);
        assert!((g.lock_progress() - 0.5).abs() < 1e-4);
    }

    #[test]
    fn attack_table() {
        assert_eq!(attack_for(1, false, false, 0, false), 0);
        assert_eq!(attack_for(2, false, false, 0, false), 1);
        assert_eq!(attack_for(4, false, false, 0, false), 4);
        assert_eq!(attack_for(2, true, false, 0, false), 4, "T-spin double");
        assert_eq!(attack_for(4, false, true, 0, false), 5, "back-to-back quad");
        assert_eq!(attack_for(1, false, false, 5, false), 2, "combo bonus");
        assert_eq!(attack_for(1, false, false, 99, false), 5, "combo bonus caps");
        assert_eq!(attack_for(0, true, false, 0, false), 0, "zero-line T-spin");
    }

    #[test]
    fn garbage_rises_on_a_lock_that_clears_nothing() {
        let mut g = game_with(PieceKind::O);
        g.receive_garbage(3);
        assert_eq!(g.pending_garbage(), 3);
        g.apply(Action::HardDrop);
        assert_eq!(g.pending_garbage(), 0);
        let bottom = TOTAL_ROWS - 1;
        let garbage_cells = (0..WIDTH).filter(|&x| g.board.get(x, bottom) == Some(Cell::Garbage)).count();
        assert_eq!(garbage_cells, WIDTH - 1, "one hole per row");
        assert!(g.take_events().contains(&Event::GarbageRose { lines: 3 }));
    }

    #[test]
    fn clears_cancel_garbage_before_it_rises() {
        let mut g = game_with(PieceKind::I);
        for y in TOTAL_ROWS - 4..TOTAL_ROWS {
            for x in 0..WIDTH - 1 {
                g.board.set(x, y, PieceKind::J);
            }
        }
        g.receive_garbage(2);
        g.receive_garbage(20);
        drop_i_into_right_well(&mut g); // quad + perfect clear = 14 attack
        let c = clears(&g.take_events())[0].clone();
        assert_eq!((c.attack, c.cancelled), (14, 14));
        assert_eq!(g.pending_garbage(), 8);
        assert!(g.board.is_empty(), "a clearing lock raises nothing");
    }

    #[test]
    fn garbage_rises_at_most_eight_per_lock() {
        let mut g = game_with(PieceKind::O);
        g.receive_garbage(12);
        g.apply(Action::HardDrop);
        assert_eq!(g.pending_garbage(), 4);
    }

    #[test]
    fn garbage_can_top_out() {
        let mut g = game_with(PieceKind::O);
        g.receive_garbage(TOTAL_ROWS as u32);
        for _ in 0..10 {
            if g.game_over {
                break;
            }
            g.apply(Action::HardDrop);
        }
        assert!(g.game_over);
    }

    #[test]
    fn fixed_level_ignores_lines() {
        let mut g = game_with(PieceKind::I);
        g.set_level(7);
        g.lines = 9;
        for y in TOTAL_ROWS - 4..TOTAL_ROWS {
            for x in 0..WIDTH - 1 {
                g.board.set(x, y, PieceKind::J);
            }
        }
        drop_i_into_right_well(&mut g);
        assert_eq!(g.level, 7);
    }

    #[test]
    fn stats_count_pieces_time_attack_and_garbage_dug() {
        let mut g = game_with(PieceKind::I);
        g.tick(0.5);
        assert!((g.stats.time - 0.5).abs() < 1e-6);
        // Bottom 4 rows are garbage with the hole in column 9.
        assert!(g.board.push_garbage(4, WIDTH - 1));
        drop_i_into_right_well(&mut g);
        assert_eq!(g.stats.pieces, 1);
        assert_eq!(g.stats.lines, 4);
        assert_eq!(g.stats.garbage_cleared, 4);
        assert_eq!(g.stats.quads, 1);
        assert_eq!(g.stats.attack, 4 + 10, "quad + perfect clear");
    }

    #[test]
    fn stats_clock_stops_at_game_over() {
        let mut g = game_with(PieceKind::O);
        g.game_over = true;
        g.tick(1.0);
        assert_eq!(g.stats.time, 0.0);
    }

    /// A full-height wall over columns 8-9 (clear of the spawn), with the O moved above it,
    /// so a hard drop lands it on rows HIDDEN_ROWS-2 and -1: entirely above the field.
    fn tower(g: &mut Game) {
        for y in HIDDEN_ROWS..TOTAL_ROWS {
            for x in 8..10 {
                g.board.set(x, y, PieceKind::J);
            }
        }
        g.active.y = HIDDEN_ROWS as i32 - 5;
        g.active.x = 7;
    }

    #[test]
    fn locking_entirely_above_the_field_is_a_lock_out() {
        let mut g = game_with(PieceKind::O);
        tower(&mut g);
        g.apply(Action::HardDrop);
        assert!(g.game_over);
    }

    #[test]
    fn a_clutch_clear_above_the_field_survives() {
        let mut g = game_with(PieceKind::O);
        tower(&mut g);
        // The two rows the O lands in are full apart from its cells: it clears them.
        for y in HIDDEN_ROWS - 2..HIDDEN_ROWS {
            for x in 0..8 {
                g.board.set(x, y, PieceKind::J);
            }
        }
        g.apply(Action::HardDrop);
        assert!(!g.game_over, "a lock out that clears lines is a clutch clear");
    }

    #[test]
    fn garbage_can_push_the_stack_into_the_buffer_without_ending() {
        let mut g = game_with(PieceKind::I);
        assert!(g.board.push_garbage(VISIBLE_ROWS + 4, 0));
        assert!(!g.game_over);
    }

    #[test]
    fn a_blocked_spawn_is_a_block_out_unless_irs_saves_it() {
        // Block the row a flat piece spawns in, but leave room for it standing up.
        // A one-wide gap in column 5, where a clockwise I stands.
        let block = |g: &mut Game| {
            for x in (0..WIDTH).filter(|&x| x != 5) {
                g.board.set(x, SPAWN_Y as usize + 1, PieceKind::J);
            }
            for y in SPAWN_Y as usize + 2..TOTAL_ROWS {
                for x in (0..WIDTH).filter(|&x| x != 5) {
                    g.board.set(x, y, PieceKind::J);
                }
            }
        };
        let mut g = game_with(PieceKind::O);
        block(&mut g);
        g.spawn_with(PieceKind::I, true);
        assert!(g.game_over, "flat I has no room: block out");

        let mut g = game_with(PieceKind::O);
        block(&mut g);
        g.initial = Initial { rotate: Some(true), hold: false };
        g.spawn_with(PieceKind::I, true);
        assert!(!g.game_over, "initial rotation stands the I up into the gap");
        assert_eq!(g.active.rot, 1);
    }

    #[test]
    fn initial_hold_swaps_the_spawning_piece() {
        let mut g = game_with(PieceKind::O);
        g.hold = Some(PieceKind::T);
        g.initial = Initial { rotate: None, hold: true };
        g.apply(Action::HardDrop);
        assert_eq!(g.active.kind, PieceKind::T, "spawned the held piece");
        assert!(g.hold_used);
    }

    /// Fills `rows` bottom rows except column 9, as `cell`.
    fn fill_except_right(g: &mut Game, rows: usize, cell: Cell) {
        for y in TOTAL_ROWS - rows..TOTAL_ROWS {
            for x in 0..WIDTH - 1 {
                g.board.put(x, y, Some(cell));
            }
        }
    }

    #[test]
    fn a_filled_ice_row_cracks_and_needs_a_second_clear() {
        let mut g = game_with(PieceKind::I);
        fill_except_right(&mut g, 4, Cell::Ice);
        drop_i_into_right_well(&mut g);
        let events = g.take_events();
        assert!(events.iter().any(|e| matches!(e, Event::IceCracked { rows } if rows.len() == 4)));
        assert!(clears(&events).is_empty(), "nothing cleared");
        assert_eq!(g.lines, 0);
        let bottom = TOTAL_ROWS - 1;
        for y in bottom - 3..=bottom {
            assert_eq!((0..WIDTH).filter(|&x| g.board.get(x, y).is_none()).count(), 1, "one new hole");
            assert!(!g.board.row(y).contains(&Some(Cell::Ice)));
        }
    }

    #[test]
    fn a_bomb_goes_off_unless_cleared_in_time() {
        let mut g = game_with(PieceKind::O);
        g.receive_cursed(1, Curse::Bomb);
        let mut exploded = false;
        for _ in 0..BOMB_FUSE + 2 {
            g.spawn(PieceKind::O);
            g.apply(Action::HardDrop);
            exploded |= g.take_events().iter().any(|e| matches!(e, Event::BombExploded { .. }));
        }
        assert!(exploded);
        assert_eq!(g.board.count(Cell::Bomb), 0);
        assert_eq!(g.bomb_fuse, None);
    }

    #[test]
    fn clearing_a_bomb_defuses_it() {
        let mut g = game_with(PieceKind::I);
        fill_except_right(&mut g, 4, Cell::Garbage);
        g.board.put(0, TOTAL_ROWS - 1, Some(Cell::Bomb));
        g.bomb_fuse = Some(3);
        drop_i_into_right_well(&mut g);
        assert!(g.take_events().contains(&Event::BombDefused));
        assert_eq!(g.bomb_fuse, None);
    }

    #[test]
    fn vines_creep_up_every_few_pieces() {
        let mut g = game_with(PieceKind::O);
        g.receive_cursed(1, Curse::Vine);
        g.apply(Action::HardDrop);
        let start = g.board.count(Cell::Vine);
        assert_eq!(start, 1);
        for _ in 0..VINE_EVERY * 2 {
            g.spawn(PieceKind::I);
            g.apply(Action::RotateCw);
            for _ in 0..10 {
                g.apply(Action::MoveLeft);
            }
            g.apply(Action::HardDrop);
        }
        assert!(g.board.count(Cell::Vine) > start);
    }

    #[test]
    fn walls_move_the_stack_and_lift_the_piece() {
        let mut g = game_with(PieceKind::O);
        g.push_walls(5);
        assert_eq!(g.walls(), 5);
        g.apply(Action::HardDrop);
        assert_eq!(g.board.get(4, TOTAL_ROWS - 6), Some(Cell::Piece(PieceKind::O)));
        assert_eq!(g.pull_walls(9), 5);
        assert_eq!(g.board.get(4, TOTAL_ROWS - 1), Some(Cell::Piece(PieceKind::O)));
        g.push_walls(TOTAL_ROWS as u32);
        assert!(g.game_over, "walls can push a stack off the top");
    }

    #[test]
    fn heal_lift_purify_and_revive() {
        let mut g = game_with(PieceKind::O);
        g.receive_cursed(3, Curse::Ice);
        g.apply(Action::HardDrop);
        assert_eq!(g.heal(1), 1);
        assert!(g.purify() > 0);
        assert_eq!(g.board.count(Cell::Ice), 0);
        g.lift(10);
        assert!(g.board.is_empty());
        g.board.push_garbage(30, 0);
        g.game_over = true;
        g.revive();
        assert!(!g.game_over);
        assert!(g.take_events().contains(&Event::Revived));
        assert!((0..TOTAL_ROWS - REVIVE_KEEP).all(|y| g.board.row(y).iter().all(Option::is_none)));
    }

    #[test]
    fn gravity_moves_piece_down() {
        let mut g = Game::new(9);
        let y0 = g.active.y;
        g.tick(1.01);
        assert!(g.active.y > y0);
    }
}

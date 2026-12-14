//! The training stage's lessons: one thing at a time (move, rotate, drop, hold, clear),
//! each done by doing it, then the last lesson arms the attack and the player knocks the
//! training dummy out.
//!
//! Pure logic: the session feeds it the player's field events.

use crate::game::Event;
use crate::settings::Bind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lesson {
    pub title: &'static str,
    pub text: &'static str,
    /// The keys it's about (shown as keycaps from the player's own bindings).
    pub binds: &'static [Bind],
    /// How many times to do it.
    pub need: u32,
}

pub const LESSONS: [Lesson; 7] = [
    Lesson { title: "MOVE", text: "Slide the piece left and right.", binds: &[Bind::Left, Bind::Right], need: 4 },
    Lesson { title: "ROTATE", text: "Turn the piece both ways.", binds: &[Bind::RotateCw, Bind::RotateCcw], need: 3 },
    Lesson { title: "SOFT DROP", text: "Hold to bring the piece down faster.", binds: &[Bind::SoftDrop], need: 6 },
    Lesson { title: "HARD DROP", text: "Slam the piece straight down. The ghost shows where it lands.", binds: &[Bind::HardDrop], need: 2 },
    Lesson { title: "HOLD", text: "Put the piece aside for later. Once per piece.", binds: &[Bind::Hold], need: 1 },
    Lesson { title: "CLEAR A LINE", text: "Fill a whole row from wall to wall and it clears.", binds: &[], need: 1 },
    Lesson { title: "KNOCK IT OUT", text: "Now every line you clear lands on the dummy. Bury it!", binds: &[], need: 0 },
];

/// Where the player is in the lessons.
#[derive(Clone, Debug, PartialEq)]
pub struct Tutorial {
    pub step: usize,
    /// Times the current lesson has been done.
    pub count: u32,
    /// Seconds since the last lesson was finished (for its tick).
    pub since_done: f32,
}

impl Default for Tutorial {
    fn default() -> Self {
        Tutorial { step: 0, count: 0, since_done: f32::MAX }
    }
}

impl Tutorial {
    pub fn lesson(&self) -> &'static Lesson {
        &LESSONS[self.step.min(LESSONS.len() - 1)]
    }

    /// The last lesson: the player's clears now hit the dummy.
    pub fn armed(&self) -> bool {
        self.step >= LESSONS.len() - 1
    }

    pub fn update(&mut self, dt: f32) {
        self.since_done += dt;
    }

    /// Counts what the player just did toward the lesson up. Returns whether it finished it.
    pub fn on_event(&mut self, e: &Event) -> bool {
        if self.armed() {
            return false;
        }
        let counts = match (self.step, e) {
            (0, Event::Moved) | (1, Event::Rotated) | (2, Event::SoftDropped) | (3, Event::HardDropped { .. }) | (4, Event::Held) => 1,
            (5, Event::LinesCleared(c)) => c.lines(),
            _ => 0,
        };
        if counts == 0 {
            return false;
        }
        self.count += counts;
        if self.count < self.lesson().need {
            return false;
        }
        self.step += 1;
        self.count = 0;
        self.since_done = 0.0;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::{Action, Game};

    #[test]
    fn lessons_go_in_order_and_only_the_right_thing_counts() {
        let mut t = Tutorial::default();
        // Rotating first teaches nothing: moving comes first.
        assert!(!t.on_event(&Event::Rotated));
        assert_eq!((t.step, t.count), (0, 0));
        for i in 0..4 {
            assert_eq!(t.on_event(&Event::Moved), i == 3);
        }
        assert_eq!(t.lesson().title, "ROTATE");
        assert!(!t.armed());
    }

    #[test]
    fn a_real_game_walks_through_every_lesson() {
        let mut g = Game::new(5);
        let mut t = Tutorial::default();
        let mut feed = |g: &mut Game, t: &mut Tutorial| {
            for e in g.take_events() {
                t.on_event(&e);
            }
        };
        for a in [Action::MoveLeft, Action::MoveRight, Action::MoveLeft, Action::MoveRight, Action::RotateCw, Action::RotateCcw, Action::RotateCw] {
            g.apply(a);
        }
        for _ in 0..6 {
            g.apply(Action::SoftDrop);
        }
        feed(&mut g, &mut t);
        assert_eq!(t.lesson().title, "HARD DROP");
        g.apply(Action::HardDrop);
        g.apply(Action::HardDrop);
        g.apply(Action::Hold);
        feed(&mut g, &mut t);
        assert_eq!(t.lesson().title, "CLEAR A LINE");
        // Every lesson's keys exist; the knock-out lesson needs no count.
        assert!(LESSONS.iter().take(5).all(|l| !l.binds.is_empty() && l.need > 0));
        assert_eq!(LESSONS.last().unwrap().need, 0);
    }
}

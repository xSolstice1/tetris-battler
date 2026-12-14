//! Shadow 1v1: you against a bot on its own field, exactly like a match against
//! a person. Both fields get the same pieces in the same order; whatever a clear
//! is worth after cancelling your own incoming garbage is sent to the other side;
//! the first to top out loses. Gravity creeps up after the first minute so every
//! match ends.
//!
//! Pure logic: the session feeds it the player's events and calls `update`.

use crate::bot::{Bot, Profile};
use crate::online::Msg;
use crate::party::Party;
use crate::game::{Event, Game};
use crate::quiz::{Glitch, Outcome, Quiz, QuizEvent};

/// Seconds of "3, 2, 1" before pieces fall.
pub const COUNTDOWN: f32 = 3.0;
/// Gravity starts rising after this long...
const MARGIN_TIME: f32 = 60.0;
/// ...by one level every this many seconds...
const LEVEL_EVERY: f32 = 20.0;
/// ...up to this level.
const MAX_LEVEL: u32 = 15;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Phase {
    Countdown { left: f32 },
    Fighting,
    Over { player_won: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VsEvent {
    /// The match started (countdown done).
    Go,
    Won,
    Lost,
    /// The player's clear sent garbage to the shadow.
    Sent { lines: u32 },
    /// The shadow's clear sent garbage to the player.
    Received { lines: u32 },
    /// Terrynator's quiz and glitches.
    Quiz(QuizEvent),
}

pub struct Versus {
    pub profile: Profile,
    /// The shadow's field.
    pub shadow: Game,
    bot: Bot,
    pub phase: Phase,
    /// Seconds of play since the countdown ended.
    pub time: f32,
    /// Garbage lines each side has sent so far.
    pub sent: u32,
    pub received: u32,
    /// Seconds since the player's garbage last hit the shadow, and how much it was.
    pub since_hit: f32,
    pub last_hit: u32,
    /// Seconds since the shadow last sent garbage, and how much.
    pub since_sent: f32,
    pub last_sent: u32,
    events: Vec<VsEvent>,
    /// Online: the opponent's name. Their field is mirrored from the network into `shadow`
    /// (never ticked here) and garbage goes out through `outbox`.
    pub remote: Option<String>,
    outbox: Vec<Msg>,
    /// Party rooms: everyone else's fields and the standings (`shadow` goes unused).
    pub party: Option<Party>,
    /// A quiz shadow's questions (and Nightmare's glitches).
    pub quiz: Option<Quiz>,
    /// Campaign: lasting this many seconds wins the match.
    pub survive: Option<f32>,
    /// The training stage: the shadow (the dummy) never plays, and once `armed` every
    /// line the player clears rises on its field at once.
    pub training: bool,
    pub armed: bool,
}

/// Garbage rows the training dummy starts under. It's knocked out once its stack reaches
/// the top of its field, so `VISIBLE_ROWS - DUMMY_ROWS` lines finish it.
pub const DUMMY_ROWS: u32 = 14;

/// The stand-in profile for an online opponent (colour, labels; no bot, no portrait).
pub const REMOTE: Profile = Profile {
    name: "OPPONENT",
    blurb: "",
    rank: "ONLINE",
    ppm: (0.0, 0.0),
    key_gap: 0.0,
    sloppy: 0.0,
    misdrop: 0.0,
    stacks_for_quads: false,
    holds: false,
    lookahead: false,
    spins: false,
    pc_search: false,
    noise: 0.0,
    fumble: 0.0,
    color: 0x7fd8ff,
    portrait: "",
    tier: 5,
    unlock: None,
    quiz: None,
};

/// Garbage a clear sends: its attack minus what went into cancelling.
fn sent_by(event: &Event) -> u32 {
    match event {
        Event::LinesCleared(c) => c.attack.saturating_sub(c.cancelled),
        _ => 0,
    }
}

fn level_at(time: f32) -> u32 {
    let ramp = ((time - MARGIN_TIME).max(0.0) / LEVEL_EVERY) as u32;
    (1 + ramp).min(MAX_LEVEL)
}

impl Versus {
    /// `player` must have been made from `seed` so both fields share their pieces.
    pub fn new(profile: Profile, seed: u64, player: &mut Game) -> Self {
        let mut shadow = Game::new(seed);
        shadow.set_level(1);
        player.set_level(1);
        shadow.take_events();
        Versus {
            profile,
            shadow,
            bot: Bot::new(profile, seed.rotate_left(29)),
            phase: Phase::Countdown { left: COUNTDOWN },
            time: 0.0,
            sent: 0,
            received: 0,
            since_hit: f32::MAX,
            last_hit: 0,
            since_sent: f32::MAX,
            last_sent: 0,
            events: Vec::new(),
            remote: None,
            outbox: Vec::new(),
            party: None,
            quiz: profile.quiz.map(|rules| Quiz::new(rules, seed)),
            survive: None,
            training: false,
            armed: false,
        }
    }

    /// The training stage: the dummy, already under `DUMMY_ROWS` of garbage.
    pub fn new_training(seed: u64, player: &mut Game) -> Self {
        let mut vs = Versus::new(crate::bot::DUMMY, seed, player);
        for _ in 0..DUMMY_ROWS {
            vs.shadow.raise_now(1);
        }
        vs.shadow.take_events();
        vs.training = true;
        vs
    }

    /// An online match against `name`: both fields from `seed`.
    pub fn new_remote(name: String, seed: u64, player: &mut Game) -> Self {
        Versus { remote: Some(name), ..Versus::new(REMOTE, seed, player) }
    }

    /// A party match: us (`me`) and the rest of `roster`, all from `seed`.
    pub fn new_party(me: &str, roster: &[(String, String)], seed: u64, player: &mut Game) -> Self {
        let party = Party::new(me, roster, seed);
        let rivals = party.members.len();
        let name = format!("{rivals} RIVAL{}", if rivals == 1 { "" } else { "S" });
        Versus { party: Some(party), ..Versus::new_remote(name, seed, player) }
    }

    /// Party: something arrived from `from`.
    pub fn on_party(&mut self, from: &str, msg: &Msg, player: &mut Game) {
        let fighting = self.fighting();
        let Some(party) = &mut self.party else {
            return;
        };
        match msg {
            Msg::Snap(snap) => party.on_snapshot(from, snap),
            Msg::Hit { to, lines } if fighting && *to == party.me => {
                party.attacked_by(from);
                self.received += lines;
                player.receive_garbage(*lines);
                self.since_sent = 0.0;
                self.last_sent = *lines;
                self.events.push(VsEvent::Received { lines: *lines });
            }
            Msg::Ko => {
                if party.knock_out(from) {
                    self.party_won();
                }
            }
            _ => {}
        }
    }

    /// Party: who's still in the room (players who left are out).
    pub fn party_present(&mut self, here: &[String]) {
        if let Some(party) = &mut self.party {
            if here.contains(&party.me) && party.present(here) {
                self.party_won();
            }
        }
    }

    fn party_won(&mut self) {
        if !self.over() {
            self.phase = Phase::Over { player_won: true };
            self.events.push(VsEvent::Won);
        }
    }

    /// The opponent's name as shown.
    pub fn name(&self) -> &str {
        self.remote.as_deref().unwrap_or(self.profile.name)
    }

    pub fn online(&self) -> bool {
        self.remote.is_some()
    }

    /// Messages for the other side (online), oldest first.
    pub fn take_outbox(&mut self) -> Vec<Msg> {
        std::mem::take(&mut self.outbox)
    }

    /// Something arrived from the online opponent.
    pub fn on_remote(&mut self, msg: &Msg, player: &mut Game) {
        match msg {
            Msg::Snap(snap) => snap.apply(&mut self.shadow),
            Msg::Garbage(lines) if self.fighting() => {
                self.received += lines;
                player.receive_garbage(*lines);
                self.since_sent = 0.0;
                self.last_sent = *lines;
                self.events.push(VsEvent::Received { lines: *lines });
            }
            Msg::Ko if !self.over() => {
                self.shadow.game_over = true;
                self.phase = Phase::Over { player_won: true };
                self.events.push(VsEvent::Won);
            }
            _ => {}
        }
    }

    /// The online opponent left mid-match: a win by forfeit.
    pub fn opponent_left(&mut self) {
        if !self.over() {
            self.phase = Phase::Over { player_won: true };
            self.events.push(VsEvent::Won);
        }
    }

    /// Pieces only fall once the countdown is over and until someone tops out.
    pub fn fighting(&self) -> bool {
        self.phase == Phase::Fighting
    }

    pub fn over(&self) -> bool {
        matches!(self.phase, Phase::Over { .. })
    }

    pub fn player_won(&self) -> bool {
        self.phase == Phase::Over { player_won: true }
    }

    pub fn take_events(&mut self) -> Vec<VsEvent> {
        std::mem::take(&mut self.events)
    }

    /// A question is up: the player's keys are locked until it's answered or runs out. The
    /// piece still falls and locks, and the match goes on.
    pub fn field_frozen(&self) -> bool {
        self.fighting() && self.quiz.as_ref().is_some_and(Quiz::is_open)
    }

    /// The invert glitch is on: left / right and the rotations are swapped.
    pub fn controls_inverted(&self) -> bool {
        self.fighting() && self.quiz.as_ref().is_some_and(Quiz::inverted)
    }

    /// How far the player's field is turned over (0 upright, 1 upside down).
    pub fn flip(&self) -> f32 {
        if self.fighting() { self.quiz.as_ref().map_or(0.0, Quiz::flip) } else { 0.0 }
    }

    /// A glitch about to hit, and seconds until it does.
    pub fn glitch_warning(&self) -> Option<(Glitch, f32)> {
        if self.fighting() { self.quiz.as_ref().and_then(Quiz::warning) } else { None }
    }

    /// The player picked option `i` of the question up. Wrong: a garbage line rises at once
    /// (the question stays; the player digs it out like any garbage row). Right first time: one queued line is forgiven.
    pub fn answer(&mut self, i: usize, player: &mut Game) {
        if !self.fighting() {
            return;
        }
        let Some(quiz) = &mut self.quiz else {
            return;
        };
        // A penalty line rises at once, like a garbage row: the player clears it by digging.
        let lines = quiz.answer(i);
        player.raise_now(lines);
        let events = quiz.take_events();
        if events.contains(&QuizEvent::Closed(Outcome::Correct)) {
            player.forgive_garbage(1);
        }
        self.events.extend(events.into_iter().map(VsEvent::Quiz));
    }

    /// The player's field did something: their clears attack the shadow.
    pub fn on_player_event(&mut self, event: &Event) {
        if !self.fighting() {
            return;
        }
        // Training: every cleared line counts once armed, and nothing before.
        let lines = match event {
            Event::LinesCleared(c) if self.training => if self.armed { c.lines() } else { 0 },
            _ if self.training => 0,
            _ => sent_by(event),
        };
        if lines > 0 {
            self.sent += lines;
            if let Some(party) = &mut self.party {
                if let Some(to) = party.pick_target() {
                    self.outbox.push(Msg::Hit { to, lines });
                }
            } else if self.online() {
                self.outbox.push(Msg::Garbage(lines));
            } else if self.training {
                self.shadow.raise_now(lines);
                let top = crate::board::HIDDEN_ROWS;
                if (0..crate::board::WIDTH).any(|x| self.shadow.board.get(x, top).is_some()) {
                    self.shadow.game_over = true;
                }
            } else {
                self.shadow.receive_garbage(lines);
            }
            self.since_hit = 0.0;
            self.last_hit = lines;
            self.events.push(VsEvent::Sent { lines });
        }
    }

    pub fn update(&mut self, dt: f32, player: &mut Game) {
        let running = !matches!(self.phase, Phase::Countdown { .. });
        if let Some(party) = &mut self.party {
            party.update(dt, running);
        }
        match self.phase {
            Phase::Countdown { left } => {
                let left = left - dt;
                self.phase = if left <= 0.0 {
                    self.events.push(VsEvent::Go);
                    Phase::Fighting
                } else {
                    Phase::Countdown { left }
                };
                return;
            }
            Phase::Over { .. } => return,
            Phase::Fighting => {}
        }
        self.time += dt;
        self.since_hit += dt;
        self.since_sent += dt;
        let level = level_at(self.time);
        if level != self.shadow.level {
            self.shadow.set_level(level);
            player.set_level(level);
        }

        if let Some(quiz) = &mut self.quiz {
            let lines = quiz.update(dt, player.grounded());
            player.raise_now(lines);
            self.events.extend(quiz.take_events().into_iter().map(VsEvent::Quiz));
        }

        if self.online() {
            // Their field is theirs to play: only our own top out is decided here.
            if player.game_over {
                self.phase = Phase::Over { player_won: false };
                self.events.push(VsEvent::Lost);
                self.outbox.push(Msg::Ko);
                if let Some(party) = &mut self.party {
                    party.topped_out();
                }
            }
            return;
        }
        // The dummy just stands there.
        if !self.training {
            self.bot.update(dt, &mut self.shadow);
            self.shadow.tick(dt);
        }
        for event in self.shadow.take_events() {
            let lines = sent_by(&event);
            if lines > 0 {
                self.received += lines;
                player.receive_garbage(lines);
                self.since_sent = 0.0;
                self.last_sent = lines;
                self.events.push(VsEvent::Received { lines });
            }
        }

        // Whoever tops out first loses (the player is checked first: a draw goes to the shadow).
        if player.game_over {
            self.phase = Phase::Over { player_won: false };
            self.events.push(VsEvent::Lost);
        } else if self.shadow.game_over || self.survive.is_some_and(|s| self.time >= s) {
            self.phase = Phase::Over { player_won: true };
            self.events.push(VsEvent::Won);
        }
    }

    /// Survive stages: seconds still to last (None in a normal match).
    pub fn survive_left(&self) -> Option<f32> {
        self.survive.map(|s| (s - self.time).max(0.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bot::SHADOWS;
    use crate::game::Action;

    fn start(profile: Profile) -> (Game, Versus) {
        let mut player = Game::new(42);
        let vs = Versus::new(profile, 42, &mut player);
        (player, vs)
    }

    fn run(vs: &mut Versus, player: &mut Game, secs: f32) {
        let dt = 1.0 / 60.0;
        let mut t = 0.0;
        while t < secs && !vs.over() {
            if vs.fighting() {
                player.tick(dt);
            }
            for e in player.take_events() {
                vs.on_player_event(&e);
            }
            vs.update(dt, player);
            t += dt;
        }
    }

    #[test]
    fn the_dummy_stands_still_until_armed_then_falls_to_a_few_lines() {
        let (mut player, _) = start(SHADOWS[0]);
        let mut vs = Versus::new_training(42, &mut player);
        run(&mut vs, &mut player, COUNTDOWN + 30.0);
        assert!(vs.fighting());
        assert_eq!(vs.shadow.stats.pieces, 0, "it never plays");
        assert_eq!(player.pending_garbage(), 0, "or attacks");
        // A clear before the last lesson does nothing to it.
        let clear = |n: usize| Event::LinesCleared(crate::game::LineClear { rows: (0..n).collect(), snapshot: Vec::new(), t_spin: false, back_to_back: false, combo: 0, perfect_clear: false, attack: 0, cancelled: 0 });
        vs.on_player_event(&clear(2));
        assert_eq!(vs.sent, 0);
        vs.armed = true;
        let mut lines = 0;
        while !vs.over() && lines < 40 {
            vs.on_player_event(&clear(1));
            lines += 1;
            run(&mut vs, &mut player, 0.05);
        }
        assert!(vs.player_won());
        assert_eq!(lines, (crate::board::VISIBLE_ROWS as u32 - DUMMY_ROWS) as usize, "lines to knock it out");
    }

    #[test]
    fn lasting_a_survive_match_wins_it() {
        let (mut player, mut vs) = start(SHADOWS[0]);
        vs.survive = Some(5.0);
        run(&mut vs, &mut player, COUNTDOWN + 4.5);
        assert!(vs.fighting());
        assert!(vs.survive_left().unwrap() > 0.0);
        run(&mut vs, &mut player, 1.0);
        assert!(vs.player_won());
        assert_eq!(vs.survive_left(), Some(0.0));
    }

    #[test]
    fn both_fields_get_the_same_pieces() {
        let (player, vs) = start(SHADOWS[3]);
        assert_eq!(player.active.kind, vs.shadow.active.kind);
        assert_eq!(player.next, vs.shadow.next);
    }

    #[test]
    fn nothing_moves_during_the_countdown() {
        let (mut player, mut vs) = start(SHADOWS[5]);
        run(&mut vs, &mut player, COUNTDOWN - 0.1);
        assert_eq!(vs.shadow.stats.pieces, 0);
        assert!(!vs.fighting());
        run(&mut vs, &mut player, 0.2);
        assert!(vs.fighting());
        assert_eq!(vs.take_events(), vec![VsEvent::Go]);
    }

    #[test]
    fn a_player_who_does_nothing_loses_to_the_shadow() {
        let (mut player, mut vs) = start(SHADOWS[5]);
        run(&mut vs, &mut player, 600.0);
        assert_eq!(vs.phase, Phase::Over { player_won: false });
        let events = vs.take_events();
        assert!(events.contains(&VsEvent::Lost));
        assert!(events.iter().any(|e| matches!(e, VsEvent::Received { .. })), "the shadow's garbage is reported");
    }

    #[test]
    fn the_shadow_topping_out_is_a_win() {
        let (mut player, mut vs) = start(SHADOWS[3]);
        run(&mut vs, &mut player, COUNTDOWN + 0.1);
        vs.shadow.receive_garbage(60);
        // Each lock raises up to 8 rows: a few drops bury the shadow.
        for _ in 0..10 {
            vs.shadow.apply(Action::HardDrop);
        }
        run(&mut vs, &mut player, 0.1);
        assert!(vs.player_won());
    }

    #[test]
    fn clears_send_their_attack_minus_what_they_cancelled() {
        let (mut player, mut vs) = start(SHADOWS[3]);
        run(&mut vs, &mut player, COUNTDOWN + 0.1);
        let clear = crate::game::LineClear {
            rows: vec![36, 37, 38, 39],
            snapshot: vec![],
            t_spin: false,
            back_to_back: false,
            combo: 0,
            perfect_clear: false,
            attack: 4,
            cancelled: 1,
        };
        vs.take_events();
        vs.on_player_event(&Event::LinesCleared(clear));
        assert_eq!(vs.sent, 3);
        assert_eq!(vs.shadow.pending_garbage(), 3);
        assert_eq!(vs.take_events(), vec![VsEvent::Sent { lines: 3 }]);
    }

    #[test]
    fn gravity_ramps_after_the_margin() {
        assert_eq!(level_at(0.0), 1);
        assert_eq!(level_at(MARGIN_TIME + LEVEL_EVERY * 2.5), 3);
        assert_eq!(level_at(10_000.0), MAX_LEVEL);
    }

    /// A match between two shadows ends with a winner (the stronger, usually).
    #[test]
    fn a_sharper_shadow_beats_luoyi() {
        let sharp = Profile { ppm: (240.0, 260.0), key_gap: 0.03, sloppy: 0.0, misdrop: 0.0, stacks_for_quads: true, ..SHADOWS[5] };
        let mut deon_game = Game::new(9);
        let mut vs = Versus::new(sharp, 9, &mut deon_game);
        let mut deon = Bot::new(SHADOWS[3], 99);
        let dt = 1.0 / 60.0;
        for _ in 0..(60 * 600) {
            if vs.over() {
                break;
            }
            if vs.fighting() {
                deon.update(dt, &mut deon_game);
                deon_game.tick(dt);
            }
            for e in deon_game.take_events() {
                vs.on_player_event(&e);
            }
            vs.update(dt, &mut deon_game);
        }
        assert_eq!(vs.phase, Phase::Over { player_won: false }, "the sharp shadow should win");
    }
}
#[cfg(test)]
mod quiz_tests {
    use super::*;
    use crate::bot::SHADOWS;
    use crate::quiz::Outcome;

    fn terry(nightmare: bool) -> crate::bot::Profile {
        let key = if nightmare { "terrynator_nightmare" } else { "terrynator" };
        *SHADOWS.iter().find(|p| p.portrait == key).unwrap()
    }

    /// One frame as the app plays it: the player's field ticks (a question only locks the keys).
    fn frame(vs: &mut Versus, player: &mut Game, dt: f32) {
        if vs.fighting() {
            player.tick(dt);
        }
        for e in player.take_events() {
            vs.on_player_event(&e);
        }
        vs.update(dt, player);
    }

    /// Rows on the field holding garbage.
    fn garbage_rows(g: &Game) -> usize {
        (0..crate::board::TOTAL_ROWS).filter(|&y| g.board.row(y).iter().any(|c| matches!(c, Some(crate::board::Cell::Garbage)))).count()
    }

    /// A frame that also counts garbage rising on the player's field.
    /// A frame, counting the garbage that rose on the player's field during the update.
    fn frame_counting(vs: &mut Versus, player: &mut Game, dt: f32, rose: &mut u32) {
        if vs.fighting() {
            player.tick(dt);
        }
        for e in player.take_events() {
            vs.on_player_event(&e);
        }
        vs.update(dt, player);
        for e in player.take_events() {
            if let Event::GarbageRose { lines } = e {
                *rose += lines;
            }
            vs.on_player_event(&e);
        }
    }

    /// Plays until a question is up.
    fn until_asked(vs: &mut Versus, player: &mut Game) {
        for _ in 0..(60 * 60) {
            frame(vs, player, 1.0 / 60.0);
            if vs.field_frozen() {
                return;
            }
        }
        panic!("no question in a minute");
    }

    #[test]
    fn a_question_locks_the_keys_but_play_goes_on() {
        let mut player = Game::new(11);
        let mut vs = Versus::new(terry(false), 11, &mut player);
        until_asked(&mut vs, &mut player);
        let (piece, pieces, shadow_pieces, time) = (player.active, player.stats.pieces, vs.shadow.stats.pieces, player.stats.time);
        let t0 = vs.time;
        for _ in 0..(60 * 5) {
            frame(&mut vs, &mut player, 1.0 / 60.0);
        }
        assert!(vs.field_frozen(), "still up after 5 s");
        assert!(player.stats.pieces > pieces || player.active.y > piece.y, "the piece keeps falling");
        assert!(vs.shadow.stats.pieces > shadow_pieces, "Terrynator keeps playing");
        assert!((vs.time - t0 - 5.0).abs() < 0.05, "the match clock runs");
        assert!((player.stats.time - time - 5.0).abs() < 0.05, "so does the survival clock");
    }

    #[test]
    fn wrong_keeps_the_question_and_costs_a_line_right_closes_it() {
        let mut player = Game::new(12);
        let mut vs = Versus::new(terry(false), 12, &mut player);
        until_asked(&mut vs, &mut player);
        vs.take_events();
        let answer = vs.quiz.as_ref().unwrap().open.as_ref().unwrap().question.answer;
        let (pending, rows) = (player.pending_garbage(), garbage_rows(&player));
        vs.answer((answer + 1) % 4, &mut player);
        assert!(vs.field_frozen(), "a wrong answer keeps the question up");
        assert_eq!(garbage_rows(&player), rows + 1, "the line rises at once");
        assert_eq!(player.pending_garbage(), pending, "not queued: it shows straight away");
        vs.answer(answer, &mut player);
        assert!(!vs.field_frozen(), "right: play resumes");
        assert_eq!(player.pending_garbage(), pending, "no forgiveness after a slip");
        assert_eq!(vs.take_events(), vec![VsEvent::Quiz(QuizEvent::Wrong), VsEvent::Quiz(QuizEvent::Closed(Outcome::Recovered))]);
    }

    #[test]
    fn right_first_time_forgives_a_queued_line() {
        let mut player = Game::new(13);
        let mut vs = Versus::new(terry(false), 13, &mut player);
        until_asked(&mut vs, &mut player);
        player.receive_garbage(2);
        let answer = vs.quiz.as_ref().unwrap().open.as_ref().unwrap().question.answer;
        vs.answer(answer, &mut player);
        assert_eq!(player.pending_garbage(), 1);
    }

    #[test]
    fn timeout_costs_a_line_and_play_resumes() {
        let mut player = Game::new(14);
        let mut vs = Versus::new(terry(false), 14, &mut player);
        until_asked(&mut vs, &mut player);
        let mut rose = 0;
        for _ in 0..(60.0 * 10.2) as u32 {
            let open = vs.field_frozen();
            let mut now = 0;
            frame_counting(&mut vs, &mut player, 1.0 / 60.0, &mut now);
            if open && !vs.field_frozen() {
                rose = now;
                break;
            }
        }
        assert!(!vs.field_frozen());
        assert_eq!(vs.quiz.as_ref().unwrap().last.map(|l| l.0), Some(Outcome::Timeout));
        assert_eq!(vs.quiz.as_ref().unwrap().penalties, 1);
        assert!(rose >= 1, "the timeout's line rises at once");
    }

    #[test]
    fn the_quiz_stops_with_the_match() {
        let mut player = Game::new(15);
        let mut vs = Versus::new(terry(true), 15, &mut player);
        until_asked(&mut vs, &mut player);
        vs.shadow.game_over = true;
        frame(&mut vs, &mut player, 1.0 / 60.0);
        assert!(vs.player_won());
        assert!(!vs.field_frozen() && !vs.controls_inverted() && vs.flip() == 0.0 && vs.glitch_warning().is_none());
        let answer = vs.quiz.as_ref().unwrap().open.as_ref().map(|o| o.question.answer).unwrap_or(0);
        let pending = player.pending_garbage();
        vs.answer((answer + 1) % 4, &mut player);
        assert_eq!(player.pending_garbage(), pending, "answers after the end do nothing");
    }

    /// Beatable: a player who takes 2.5 s per question and gets one in five wrong beats
    /// Terrynator at Luoyi Extreme's pace (about 1.2 PPS) and his Nightmare at Deon's (1.65)
    /// most of the time. (Bots don't feel the glitches; people will.)
    #[test]
    fn a_steady_player_beats_both_terrynators() {
        for (nightmare, me) in [(false, 4), (true, 5)] {
            let mut wins = 0;
            for seed in 1..=10u64 {
                let mut player = Game::new(seed);
                let mut vs = Versus::new(terry(nightmare), seed, &mut player);
                let mut me = crate::bot::Bot::new(SHADOWS[me], seed * 7 + 1);
                let dt = 1.0 / 60.0;
                for _ in 0..(60 * 600) {
                    if vs.over() {
                        break;
                    }
                    if vs.fighting() && !vs.field_frozen() {
                        me.update(dt, &mut player);
                    }
                    if let Some(open) = vs.quiz.as_ref().and_then(|q| q.open.as_ref()) {
                        if open.age > 2.5 {
                            let slip = vs.quiz.as_ref().unwrap().asked % 5 == 0 && open.wrong.is_empty();
                            let pick = if slip { (open.question.answer + 1) % 4 } else { open.question.answer };
                            vs.answer(pick, &mut player);
                        }
                    }
                    frame(&mut vs, &mut player, dt);
                }
                wins += vs.player_won() as u32;
            }
            assert!(wins >= 7, "nightmare {nightmare}: won {wins}/10");
        }
    }

    #[test]
    fn other_shadows_never_quiz() {
        let mut player = Game::new(16);
        let mut vs = Versus::new(SHADOWS[3], 16, &mut player);
        for _ in 0..(60 * 40) {
            frame(&mut vs, &mut player, 1.0 / 60.0);
            assert!(!vs.field_frozen() && !vs.controls_inverted());
        }
        assert!(vs.quiz.is_none());
    }

    #[test]
    fn nightmare_glitches_reach_the_player() {
        let mut player = Game::new(17);
        let mut vs = Versus::new(terry(true), 17, &mut player);
        let (mut flipped, mut inverted) = (false, false);
        for _ in 0..(60 * 120) {
            frame(&mut vs, &mut player, 1.0 / 60.0);
            if let Some(open) = vs.quiz.as_ref().and_then(|q| q.open.as_ref()) {
                assert!(vs.flip() == 0.0 && !vs.controls_inverted(), "no glitch with a question up");
                if open.age > 2.0 {
                    let a = open.question.answer;
                    vs.answer(a, &mut player);
                }
            }
            flipped |= vs.flip() > 0.0;
            inverted |= vs.controls_inverted();
            if vs.over() {
                break;
            }
        }
        assert!(flipped || inverted, "a glitch in two minutes");
    }
}

#[cfg(test)]
mod online_tests {
    use super::*;
    use crate::game::Action;
    use crate::online::Snapshot;

    fn fighting(name: &str) -> (Game, Versus) {
        let mut player = Game::new(5);
        let mut vs = Versus::new_remote(name.into(), 5, &mut player);
        vs.update(COUNTDOWN + 0.1, &mut player);
        (player, vs)
    }

    #[test]
    fn online_garbage_goes_out_and_comes_in() {
        let (mut player, mut vs) = fighting("Deon");
        assert_eq!(vs.name(), "Deon");
        let clear = crate::game::LineClear { rows: vec![36, 37, 38, 39], snapshot: vec![], t_spin: false, back_to_back: false, combo: 0, perfect_clear: false, attack: 4, cancelled: 0 };
        vs.on_player_event(&Event::LinesCleared(clear));
        assert_eq!(vs.take_outbox(), vec![Msg::Garbage(4)]);
        assert_eq!(vs.shadow.pending_garbage(), 0, "the mirror isn't hit locally");
        vs.on_remote(&Msg::Garbage(3), &mut player);
        assert_eq!(player.pending_garbage(), 3);
    }

    #[test]
    fn their_ko_is_our_win_and_ours_is_sent() {
        let (mut player, mut vs) = fighting("Deon");
        vs.on_remote(&Msg::Ko, &mut player);
        assert!(vs.player_won());
        let (mut player, mut vs) = fighting("Deon");
        player.game_over = true;
        vs.update(0.1, &mut player);
        assert_eq!(vs.phase, Phase::Over { player_won: false });
        assert!(vs.take_outbox().contains(&Msg::Ko));
    }

    #[test]
    fn snapshots_draw_their_field_and_leaving_forfeits() {
        let (mut player, mut vs) = fighting("Deon");
        let mut theirs = Game::new(5);
        theirs.apply(Action::HardDrop);
        vs.on_remote(&Msg::Snap(Snapshot::of(&theirs)), &mut player);
        assert_eq!(vs.shadow.stats.pieces, 1);
        vs.opponent_left();
        assert!(vs.player_won());
    }
}

#[cfg(test)]
mod party_tests {
    use super::*;

    fn roster() -> Vec<(String, String)> {
        ["a", "b", "c"].iter().map(|id| (id.to_string(), id.to_uppercase())).collect()
    }

    #[test]
    fn party_attacks_go_to_one_rival_and_kos_decide_the_match() {
        let mut player = Game::new(5);
        let mut vs = Versus::new_party("a", &roster(), 5, &mut player);
        assert_eq!(vs.name(), "2 RIVALS");
        vs.update(COUNTDOWN + 0.1, &mut player);
        let clear = crate::game::LineClear { rows: vec![36, 37], snapshot: vec![], t_spin: false, back_to_back: false, combo: 0, perfect_clear: false, attack: 2, cancelled: 0 };
        vs.on_player_event(&Event::LinesCleared(clear));
        let out = vs.take_outbox();
        assert!(matches!(&out[..], [Msg::Hit { to, lines: 2 }] if to == "b" || to == "c"), "{out:?}");
        vs.on_party("b", &Msg::Hit { to: "c".into(), lines: 4 }, &mut player);
        assert_eq!(player.pending_garbage(), 0, "not for us");
        vs.on_party("b", &Msg::Hit { to: "a".into(), lines: 4 }, &mut player);
        assert_eq!(player.pending_garbage(), 4);
        vs.on_party("b", &Msg::Ko, &mut player);
        assert!(!vs.over());
        vs.party_present(&["a".into()]);
        assert!(vs.player_won(), "the last rival left the room");
        assert_eq!(vs.party.as_ref().unwrap().my_place, Some(1));
    }

    #[test]
    fn topping_out_in_a_party_sends_ko_and_takes_a_place() {
        let mut player = Game::new(5);
        let mut vs = Versus::new_party("a", &roster(), 5, &mut player);
        vs.update(COUNTDOWN + 0.1, &mut player);
        player.game_over = true;
        vs.update(0.1, &mut player);
        assert!(vs.take_outbox().contains(&Msg::Ko));
        assert_eq!(vs.party.as_ref().unwrap().my_place, Some(3));
        assert!(!vs.player_won());
    }
}

#[cfg(test)]
mod duel {
    use super::*;
    use crate::bot::SHADOWS;
    /// Deon (the shadow) against Luoyi (playing as "the player"), a few seeds.
    #[test]
    fn deon_beats_luoyi() {
        let mut wins = 0;
        for seed in 1..=20u64 {
            let mut lg = Game::new(seed);
            let mut vs = Versus::new(SHADOWS[5], seed, &mut lg);
            let mut luoyi = Bot::new(SHADOWS[3], seed * 7 + 1);
            let dt = 1.0 / 60.0;
            for _ in 0..(60 * 600) {
                if vs.over() {
                    break;
                }
                if vs.fighting() {
                    luoyi.update(dt, &mut lg);
                    lg.tick(dt);
                }
                for e in lg.take_events() {
                    vs.on_player_event(&e);
                }
                vs.update(dt, &mut lg);
            }
            if !vs.player_won() {
                wins += 1;
            }
        }
        assert!(wins >= 16, "Deon won {wins}/20 against Luoyi");
    }
}

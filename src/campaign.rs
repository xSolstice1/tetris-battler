//! Campaign: the shadows in order, as stages. Act 1 (the ladder) climbs through the
//! eight normal shadows with a little banter; Act 2 (the nightmares) opens once the
//! ladder is done and tells a story through the two Nightmare shadows.
//!
//! Each stage is a Shadow 1v1, sometimes with a twist (no hold, garbage already on your
//! field, or just survive). It gives up to three stars: the win, a win inside the time,
//! and its own goal. A stage opens once the one before it has a star.
//!
//! Pure data and scoring: the app runs the match, `stars` grades it.

use crate::bot::{Profile, SHADOWS};
use crate::stats::Stats;

/// Who says a line of dialogue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Who {
    /// A shadow, by portrait key.
    Shadow(&'static str),
    /// The player.
    You,
    /// Nobody: scene-setting text.
    Narrator,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Line {
    pub who: Who,
    pub text: &'static str,
}

const fn say(key: &'static str, text: &'static str) -> Line {
    Line { who: Who::Shadow(key), text }
}

const fn you(text: &'static str) -> Line {
    Line { who: Who::You, text }
}

const fn narr(text: &'static str) -> Line {
    Line { who: Who::Narrator, text }
}

/// What's different about a stage's match.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Twist {
    None,
    /// The hold key does nothing.
    NoHold,
    /// The player's field starts with this many garbage rows.
    Garbage(u32),
    /// Win by lasting this many seconds (topping them out still counts).
    Survive(f32),
    /// The tutorial: lessons over the training dummy, which never fights back.
    Training,
}

impl Twist {
    /// A short chip for the stage list ("NO HOLD").
    pub fn chip(self) -> Option<String> {
        match self {
            Twist::None => None,
            Twist::NoHold => Some("NO HOLD".to_owned()),
            Twist::Garbage(n) => Some(format!("{n} GARBAGE")),
            Twist::Survive(s) => Some(format!("SURVIVE {}", crate::stats::clock(s))),
            Twist::Training => Some("TUTORIAL".to_owned()),
        }
    }

    /// The debuff as a match shows it, above the field the whole time (a survive stage
    /// shows its clock there instead; the tutorial has its lesson card).
    pub fn rule(self) -> Option<String> {
        match self {
            Twist::NoHold => Some("DEBUFF  NO HOLD".to_owned()),
            Twist::Garbage(n) => Some(format!("DEBUFF  START WITH {n} GARBAGE")),
            Twist::None | Twist::Survive(_) | Twist::Training => None,
        }
    }

    /// One line about it, for the stage card.
    pub fn describe(self) -> Option<String> {
        match self {
            Twist::None => None,
            Twist::NoHold => Some("Your hold is switched off.".to_owned()),
            Twist::Garbage(n) => Some(format!("You start with {n} rows of garbage. Dig out.")),
            Twist::Survive(s) => Some(format!("You don't have to win: last {} and it counts.", crate::stats::clock(s))),
            Twist::Training => Some("Luoyi Angel shows you the basics on a dummy that never fights back. Optional.".to_owned()),
        }
    }
}

/// A stage's third star.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Goal {
    Quads(u32),
    Combo(u32),
    TSpins(u32),
    BackToBack(u32),
    /// Garbage lines sent at them.
    Sent(u32),
    /// Garbage rows dug out of your own field.
    Dug(u32),
    /// Quiz questions answered right.
    Quiz(u32),
    /// Take no more than this much garbage.
    TakeAtMost(u32),
}

impl Goal {
    pub fn label(self) -> String {
        let plural = |n: u32, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
        match self {
            Goal::Quads(n) => plural(n, "QUAD", "QUADS"),
            Goal::Combo(n) => format!("A {n} COMBO"),
            Goal::TSpins(n) => plural(n, "T-SPIN", "T-SPINS"),
            Goal::BackToBack(n) => format!("{n} BACK-TO-BACK"),
            Goal::Sent(n) => format!("SEND {n} LINES"),
            Goal::Dug(n) => format!("DIG OUT {n} ROWS"),
            Goal::Quiz(n) => plural(n, "RIGHT ANSWER", "RIGHT ANSWERS"),
            Goal::TakeAtMost(n) => format!("TAKE {n} LINES OR FEWER"),
        }
    }

    fn met(self, m: &Match) -> bool {
        let s = &m.stats;
        match self {
            Goal::Quads(n) => s.quads >= n,
            Goal::Combo(n) => s.max_combo >= n,
            Goal::TSpins(n) => s.t_spins >= n,
            Goal::BackToBack(n) => s.max_back_to_back >= n,
            Goal::Sent(n) => m.sent >= n,
            Goal::Dug(n) => s.garbage_cleared >= n,
            Goal::Quiz(n) => m.quiz_right >= n,
            Goal::TakeAtMost(n) => m.received <= n,
        }
    }
}

pub struct Stage {
    /// Stable id, used in saves ("1-3").
    pub id: &'static str,
    pub act: usize,
    pub title: &'static str,
    /// The shadow faced, by portrait key.
    pub shadow: &'static str,
    pub twist: Twist,
    /// Win inside this many seconds for the second star.
    pub par: f32,
    pub goal: Goal,
    /// Before the match (every time; Esc skips) and after the first win.
    pub intro: &'static [Line],
    pub outro: &'static [Line],
}

impl Stage {
    pub fn profile(&self) -> Profile {
        crate::bot::find(self.shadow).unwrap_or(SHADOWS[0])
    }

    /// Index into `SHADOWS` (None for the training dummy, which isn't one).
    pub fn shadow_index(&self) -> Option<usize> {
        SHADOWS.iter().position(|p| p.portrait == self.shadow)
    }

    /// The tutorial: optional, so it never locks the stage after it.
    pub fn training(&self) -> bool {
        self.twist == Twist::Training
    }
}

pub struct Act {
    pub title: &'static str,
    pub subtitle: &'static str,
}

pub const ACTS: [Act; 2] = [
    Act { title: "ACT 1  ·  THE LADDER", subtitle: "Beat every shadow in the club, then the champion." },
    Act { title: "ACT 2  ·  NIGHTMARES", subtitle: "The club's screens won't switch off." },
];

/// Every stage, in order.
pub const STAGES: [Stage; 12] = [
    Stage {
        id: "0",
        act: 0,
        title: "TRAINING",
        shadow: "dummy",
        twist: Twist::Training,
        par: 180.0,
        goal: Goal::Quads(1),
        intro: &[
            narr("Before the shadows, there's the practice room."),
            say("luoyi_angel", "Welcome! This is the training dummy. Say hi."),
            say("dummy", "..."),
            say("luoyi_angel", "It won't fight back, I promise. I'll walk you through the basics, one at a time."),
            say("luoyi_angel", "Watch the card on the dummy's side. It tells you what to try next."),
        ],
        outro: &[
            say("luoyi_angel", "You knocked it flat! You're ready for the real thing."),
            say("dummy", "...ow."),
        ],
    },
    Stage {
        id: "1-1",
        act: 0,
        title: "FIRST STEPS",
        shadow: "jianjie",
        twist: Twist::None,
        par: 240.0,
        goal: Goal::Quads(1),
        intro: &[
            narr("After closing time, the shadows come out to play. Beat them all and the champion has to face you."),
            say("jianjie", "Oh... a challenger. Give me a minute. Or ten."),
            you("Take your time."),
            say("jianjie", "I always do."),
        ],
        outro: &[say("jianjie", "You were fast. Way too fast. I'm going to lie down.")],
    },
    Stage {
        id: "1-2",
        act: 0,
        title: "WINGS",
        shadow: "luoyi_angel",
        twist: Twist::None,
        par: 180.0,
        goal: Goal::Combo(3),
        intro: &[
            say("luoyi_angel", "Hi! You must be the new one. I'll go easy on you, promise."),
            say("luoyi_angel", "Clear lines one after another and they chain into a combo. Show me one!"),
        ],
        outro: &[say("luoyi_angel", "You did great! My other self won't be this nice, though.")],
    },
    Stage {
        id: "1-3",
        act: 0,
        title: "BIG BROTHER'S TEST",
        shadow: "zhuang_hao",
        twist: Twist::Garbage(6),
        par: 180.0,
        goal: Goal::Dug(6),
        intro: &[
            say("zhuang_hao", "Little one. I left something on your board for you."),
            you("That's... a lot of garbage."),
            say("zhuang_hao", "Dig out, then we talk."),
        ],
        outro: &[say("zhuang_hao", "Good. You dig like family. Go on, Luoyi is waiting.")],
    },
    Stage {
        id: "1-4",
        act: 0,
        title: "TIDY STACKS",
        shadow: "luoyi",
        twist: Twist::NoHold,
        par: 180.0,
        goal: Goal::Quads(2),
        intro: &[
            say("luoyi", "No holding pieces in my matches. Stack clean, or don't stack at all."),
            you("And if I get a bad piece?"),
            say("luoyi", "Then you find a place for it."),
        ],
        outro: &[say("luoyi", "Tidy. Fine. I'll be back, and sharper.")],
    },
    Stage {
        id: "1-5",
        act: 0,
        title: "SHARPER",
        shadow: "luoyi_extreme",
        twist: Twist::None,
        par: 180.0,
        goal: Goal::Sent(30),
        intro: &[
            say("luoyi_extreme", "I said I'd be back."),
            say("luoyi_extreme", "No more slips this time."),
        ],
        outro: &[say("luoyi_extreme", "...Fine. You win. But Deon's harder. You'll see.")],
    },
    Stage {
        id: "1-6",
        act: 0,
        title: "POP QUIZ",
        shadow: "terrynator",
        twist: Twist::None,
        par: 240.0,
        goal: Goal::Quiz(6),
        intro: &[
            say("terrynator", "Before anyone faces the champion, they face my questions."),
            say("terrynator", "A wrong answer costs you a line. A right one forgives one. Your keys lock while you think."),
            you("I didn't revise for this."),
            say("terrynator", "Nobody ever does."),
        ],
        outro: &[say("terrynator", "Correct. You may proceed. Deon is at the top.")],
    },
    Stage {
        id: "1-7",
        act: 0,
        title: "THE CHAMPION",
        shadow: "deon",
        twist: Twist::None,
        par: 240.0,
        goal: Goal::TSpins(1),
        intro: &[
            say("deon", "So you're the one climbing my ladder."),
            say("deon", "Let's see if you're S-tier."),
        ],
        outro: &[
            say("deon", "Not bad. Not bad at all."),
            say("deon", "...But I wasn't really trying."),
        ],
    },
    Stage {
        id: "1-8",
        act: 0,
        title: "UNLEASHED",
        shadow: "deon_extreme",
        twist: Twist::Garbage(4),
        par: 300.0,
        goal: Goal::BackToBack(3),
        intro: &[
            say("deon_extreme", "Now I'm trying."),
            say("deon_extreme", "And you start behind."),
        ],
        outro: &[
            say("deon_extreme", "...Okay. Okay. You're the champion now."),
            narr("The club lights flicker. On every screen, something that isn't quite Deon is smiling."),
        ],
    },
    Stage {
        id: "2-1",
        act: 1,
        title: "STATIC",
        shadow: "terrynator_nightmare",
        twist: Twist::None,
        par: 240.0,
        goal: Goal::Quiz(8),
        intro: &[
            narr("That night, the club's screens won't switch off. Terrynator is standing in front of one, very still."),
            you("Terry?"),
            say("terrynator_nightmare", "QUESTION ONE. WHAT IS SEVEN TIMES EIGHT."),
            say("terrynator_nightmare", "QUESTION TWO. WHY ARE YOU STILL HERE."),
            say("terrynator_nightmare", "YOUR FIELD WILL GLITCH. ANSWER FASTER."),
        ],
        outro: &[
            say("terrynator", "...Ugh. My head."),
            say("terrynator", "It was Deon. When you took his title, something in him broke. He's still in there."),
            you("Then I'm going in after him."),
        ],
    },
    Stage {
        id: "2-2",
        act: 1,
        title: "HOLD ON",
        shadow: "deon_nightmare",
        twist: Twist::Survive(60.0),
        par: 60.0,
        goal: Goal::TakeAtMost(16),
        intro: &[
            narr("The champion's board is pitch black. Something on it is still playing."),
            say("deon_nightmare", "You took my title."),
            say("deon_nightmare", "One minute. Last one minute against me. That's all I ask."),
            you("And if I do?"),
            say("deon_nightmare", "Then you'll have to last the next one too."),
        ],
        outro: &[
            say("deon_nightmare", "Still standing. Interesting."),
            say("luoyi_angel", "We saw that! Don't face him alone. We're all with you."),
        ],
    },
    Stage {
        id: "2-3",
        act: 1,
        title: "WAKE UP",
        shadow: "deon_nightmare",
        twist: Twist::None,
        par: 300.0,
        goal: Goal::Quads(3),
        intro: &[
            say("jianjie", "I'm awake. For once. That's how serious this is."),
            say("zhuang_hao", "Dig deep, little one. We've got your back."),
            say("luoyi_extreme", "Don't slip. Not now."),
            say("deon_nightmare", "No more mercy. No wasted moves."),
            you("Wake up, Deon."),
        ],
        outro: &[
            say("deon", "...Where am I? Did I lose?"),
            you("You did. Good game."),
            say("deon", "Rematch tomorrow. Normal me this time."),
            narr("The screens go dark. The club is quiet. You're the champion of Block Brawl."),
        ],
    },
];

/// Index of the stage with this id.
#[cfg(test)]
pub fn index_of(id: &str) -> Option<usize> {
    STAGES.iter().position(|s| s.id == id)
}

/// How a campaign match went, for grading.
#[derive(Clone, Debug, PartialEq)]
pub struct Match {
    pub won: bool,
    pub time: f32,
    pub stats: Stats,
    pub sent: u32,
    pub received: u32,
    pub quiz_right: u32,
}

/// Which of the three stars a match earned: the win, the win inside par, the goal.
/// No star without the win.
pub fn stars(stage: &Stage, m: &Match) -> [bool; 3] {
    if !m.won {
        return [false; 3];
    }
    [true, m.time <= stage.par, stage.goal.met(m)]
}

/// How many stars, out of a `stars` result.
pub fn count(s: [bool; 3]) -> u8 {
    s.iter().filter(|&&b| b).count() as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win(time: f32) -> Match {
        Match { won: true, time, stats: Stats::default(), sent: 0, received: 0, quiz_right: 0 }
    }

    #[test]
    fn every_stage_faces_a_real_shadow_and_ids_are_unique() {
        for (i, s) in STAGES.iter().enumerate() {
            assert!(crate::bot::find(s.shadow).is_some(), "{}: no shadow {}", s.id, s.shadow);
            assert_eq!(index_of(s.id), Some(i), "duplicate id {}", s.id);
            assert!(s.act < ACTS.len());
            assert!(!s.intro.is_empty() && !s.outro.is_empty(), "{} needs dialogue", s.id);
            for l in s.intro.iter().chain(s.outro) {
                if let Who::Shadow(k) = l.who {
                    assert!(crate::bot::find(k).is_some(), "{}: speaker {k}", s.id);
                }
            }
        }
    }

    #[test]
    fn every_normal_shadow_is_in_act_one_and_the_nightmares_in_act_two() {
        for p in SHADOWS {
            let act = STAGES.iter().find(|s| s.shadow == p.portrait).map(|s| s.act);
            let nightmare = p.portrait.ends_with("nightmare");
            assert_eq!(act, Some(if nightmare { 1 } else { 0 }), "{}", p.name);
        }
        // Only the first stage is the tutorial.
        assert!(STAGES[0].training() && STAGES.iter().skip(1).all(|s| !s.training()));
        // The acts run in order.
        assert!(STAGES.windows(2).all(|w| w[0].act <= w[1].act));
    }

    #[test]
    fn stars_need_the_win_then_par_and_goal() {
        let stage = &STAGES[1];
        let mut m = win(stage.par + 1.0);
        assert_eq!(stars(stage, &m), [true, false, false]);
        m.time = stage.par;
        m.stats.quads = 1;
        assert_eq!(stars(stage, &m), [true, true, true]);
        m.won = false;
        assert_eq!(stars(stage, &m), [false; 3]);
    }

    #[test]
    fn goals_read_their_numbers() {
        let mut m = win(10.0);
        m.received = 16;
        assert!(Goal::TakeAtMost(16).met(&m));
        m.received = 17;
        assert!(!Goal::TakeAtMost(16).met(&m));
        m.quiz_right = 6;
        assert!(Goal::Quiz(6).met(&m) && !Goal::Quiz(7).met(&m));
        assert_eq!(Goal::Quads(1).label(), "1 QUAD");
        assert_eq!(Goal::Quads(3).label(), "3 QUADS");
    }
}

//! Terrynator's quiz and Nightmare glitches. Every so often a question covers the player's
//! field and their keys lock until they answer (the piece still falls): a generated sum or a
//! trivia question, multiple choice, against a timer. A wrong answer raises a garbage line
//! at once (dug out like any garbage row) and the question stays up (the wrong option is
//! struck out); running out of time costs a line and closes it. The match goes on meanwhile: the shadow keeps playing, the clock keeps running.
//!
//! Nightmare adds glitches between questions: the field turns upside down, or left / right
//! (and the rotations) swap, each announced a moment before it hits.
//!
//! Pure logic, deterministic from the match seed.

use crate::bag::Rng;
use crate::game::Action;

/// How a quiz shadow quizzes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rules {
    /// Seconds of fighting before the first question.
    pub first: f32,
    /// Seconds from a question closing to the next one opening, drawn from this range.
    pub every: (f32, f32),
    /// Seconds to answer.
    pub answer_time: f32,
    /// Share of questions that are trivia (the rest are sums).
    pub trivia: f32,
    /// Share of sums that are two-step ones (7 x 8 + 5).
    pub hard_maths: f32,
    /// Nightmare's glitches, if any.
    pub glitches: Option<GlitchRules>,
}

/// When and how long the field glitches.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlitchRules {
    /// Seconds of fighting before the first warning.
    pub first: f32,
    /// Seconds between one glitch ending and the next warning (question time doesn't count).
    pub every: (f32, f32),
    /// Seconds of warning before a glitch hits.
    pub warning: f32,
    /// How long the field stays upside down, and the controls swapped.
    pub flip_time: f32,
    pub invert_time: f32,
    /// From this many seconds into the match, a glitch can be both at once...
    pub both_after: f32,
    /// ...this often.
    pub both_share: f32,
}

/// A multiple-choice question.
#[derive(Clone, Debug, PartialEq)]
pub struct Question {
    pub prompt: String,
    pub options: Vec<String>,
    /// Index of the right option.
    pub answer: usize,
    pub maths: bool,
}

/// A question on screen.
#[derive(Clone, Debug, PartialEq)]
pub struct Open {
    pub question: Question,
    /// Seconds left to answer, and seconds it has been up.
    pub left: f32,
    pub age: f32,
    /// Options already tried (wrong), struck out.
    pub wrong: Vec<usize>,
    /// Seconds since the last wrong pick (for the shake).
    pub since_wrong: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Right first time.
    Correct,
    /// Right after a wrong pick or two.
    Recovered,
    Timeout,
}

/// The field's glitches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Glitch {
    /// Upside down.
    Flip,
    /// Left / right and the rotations swapped.
    Invert,
    Both,
}

impl Glitch {
    pub fn flips(self) -> bool {
        matches!(self, Glitch::Flip | Glitch::Both)
    }

    pub fn inverts(self) -> bool {
        matches!(self, Glitch::Invert | Glitch::Both)
    }

    /// The warning's words.
    pub fn warning(self) -> &'static str {
        match self {
            Glitch::Flip => "FLIP INCOMING",
            Glitch::Invert => "CONTROLS SWAP",
            Glitch::Both => "DOUBLE GLITCH",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GlitchState {
    Idle { next_in: f32 },
    Warning { glitch: Glitch, left: f32 },
    Active { glitch: Glitch, left: f32, total: f32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuizEvent {
    Asked,
    /// A wrong pick: a garbage line, and the question stays up.
    Wrong,
    Closed(Outcome),
    GlitchWarning(Glitch),
    GlitchStarted(Glitch),
    GlitchEnded,
}

/// Seconds of a flip spent turning over (each way).
pub const FLIP_TURN: f32 = 0.35;
/// A question waits this long at most for the falling piece to be off the ground.
const GROUNDED_WAIT: f32 = 1.0;
/// Seconds the last outcome stays on screen.
pub const FEEDBACK_TIME: f32 = 1.1;

pub struct Quiz {
    pub rules: Rules,
    rng: Rng,
    /// Trivia not asked yet this match, in the order they'll come.
    deck: Vec<usize>,
    pub open: Option<Open>,
    next_in: f32,
    /// How long the due question has waited for the piece to leave the ground.
    waited: f32,
    pub glitch: Option<GlitchState>,
    /// Seconds of fighting so far (for `both_after`).
    clock: f32,
    /// The last question's outcome and seconds since.
    pub last: Option<(Outcome, f32)>,
    pub asked: u32,
    /// Answered right (first time or after a slip).
    pub right: u32,
    /// Garbage lines the quiz has cost.
    pub penalties: u32,
    events: Vec<QuizEvent>,
}

fn rand01(rng: &mut Rng) -> f32 {
    (rng.next_u64() % 1_000_000) as f32 / 1_000_000.0
}

fn between(rng: &mut Rng, (lo, hi): (f32, f32)) -> f32 {
    lo + (hi - lo) * rand01(rng)
}

/// `lo..=hi`.
fn range(rng: &mut Rng, lo: i32, hi: i32) -> i32 {
    lo + rng.below((hi - lo + 1) as usize) as i32
}

fn shuffle<T>(rng: &mut Rng, v: &mut [T]) {
    for i in (1..v.len()).rev() {
        v.swap(i, rng.below(i + 1));
    }
}

/// Four options: the answer and three near misses, shuffled.
fn options(rng: &mut Rng, answer: i32, near: &[i32]) -> (Vec<String>, usize) {
    let mut picks = vec![answer];
    let mut near: Vec<i32> = near.iter().copied().filter(|&n| n >= 0 && n != answer).collect();
    shuffle(rng, &mut near);
    for n in near {
        if picks.len() == 4 {
            break;
        }
        if !picks.contains(&n) {
            picks.push(n);
        }
    }
    let mut k = 1;
    while picks.len() < 4 {
        let n = answer + k;
        if n >= 0 && !picks.contains(&n) {
            picks.push(n);
        }
        k = if k > 0 { -k } else { 1 - k };
    }
    shuffle(rng, &mut picks);
    let at = picks.iter().position(|&n| n == answer).unwrap_or(0);
    (picks.iter().map(|n| n.to_string()).collect(), at)
}

/// A sum with a whole-number answer: + - x / with small numbers, or (hard) two steps.
pub fn maths(rng: &mut Rng, hard: bool) -> Question {
    let (prompt, answer, near) = if hard {
        match rng.below(3) {
            0 => {
                let (a, b, c) = (range(rng, 3, 9), range(rng, 3, 9), range(rng, 2, 19));
                let n = a * b + c;
                (format!("{a} × {b} + {c}"), n, vec![n + 1, n - 1, n + 10, n - 10, a * (b + c), n + a, n - b])
            }
            1 => {
                let (a, b) = (range(rng, 3, 9), range(rng, 4, 9));
                let c = range(rng, 1, a * b - 1);
                let n = a * b - c;
                (format!("{a} × {b} - {c}"), n, vec![n + 1, n - 1, n + 10, n - 10, n + 2 * c, n + a, n - a])
            }
            _ => {
                let (a, b) = (range(rng, 12, 25), range(rng, 3, 6));
                let n = a * b;
                (format!("{a} × {b}"), n, vec![n + 10, n - 10, n + b, n - b, n + 1, n - 1, n + 2])
            }
        }
    } else {
        match rng.below(4) {
            0 => {
                let (a, b) = (range(rng, 11, 59), range(rng, 5, 39));
                let n = a + b;
                (format!("{a} + {b}"), n, vec![n + 1, n - 1, n + 10, n - 10, n + 2, n - 2])
            }
            1 => {
                let a = range(rng, 20, 99);
                let b = range(rng, 5, a - 5);
                let n = a - b;
                (format!("{a} - {b}"), n, vec![n + 1, n - 1, n + 10, n - 10, n + 2, a + b])
            }
            2 => {
                let (a, b) = (range(rng, 2, 12), range(rng, 2, 12));
                let n = a * b;
                (format!("{a} × {b}"), n, vec![n + a, n - a, n + b, n - b, n + 1, n - 1, a + b])
            }
            _ => {
                let (b, n) = (range(rng, 2, 12), range(rng, 2, 12));
                let a = b * n;
                (format!("{a} ÷ {b}"), n, vec![n + 1, n - 1, n + 2, n - 2, n + b, n * 2])
            }
        }
    };
    let (options, answer) = options(rng, answer, &near);
    Question { prompt: format!("{prompt} = ?"), options, answer, maths: true }
}

/// Trivia question `i` of the bank, its options shuffled.
pub fn trivia(rng: &mut Rng, i: usize) -> Question {
    let (prompt, answer, wrong) = TRIVIA[i % TRIVIA.len()];
    let mut options: Vec<&str> = std::iter::once(answer).chain(wrong).collect();
    shuffle(rng, &mut options);
    let at = options.iter().position(|&o| o == answer).unwrap_or(0);
    Question { prompt: prompt.to_owned(), options: options.into_iter().map(str::to_owned).collect(), answer: at, maths: false }
}

/// Swaps an action's direction (the invert glitch): left / right and the rotations.
pub fn invert(action: Action) -> Action {
    match action {
        Action::MoveLeft => Action::MoveRight,
        Action::MoveRight => Action::MoveLeft,
        Action::RotateCw => Action::RotateCcw,
        Action::RotateCcw => Action::RotateCw,
        other => other,
    }
}

impl Quiz {
    pub fn new(rules: Rules, seed: u64) -> Self {
        let mut rng = Rng::new(seed ^ 0x7E44_1A70_0C1F_2B5D);
        let mut deck: Vec<usize> = (0..TRIVIA.len()).collect();
        shuffle(&mut rng, &mut deck);
        let glitch = rules.glitches.map(|g| GlitchState::Idle { next_in: g.first });
        Quiz { rules, rng, deck, open: None, next_in: rules.first, waited: 0.0, glitch, clock: 0.0, last: None, asked: 0, right: 0, penalties: 0, events: Vec::new() }
    }

    pub fn take_events(&mut self) -> Vec<QuizEvent> {
        std::mem::take(&mut self.events)
    }

    /// Opens a question at once (a Pop Quiz), unless one is up already.
    pub fn ask_now(&mut self) {
        if self.open.is_some() {
            return;
        }
        let question = self.next_question();
        self.open = Some(Open { question, left: self.rules.answer_time, age: 0.0, wrong: Vec::new(), since_wrong: f32::MAX });
        self.asked += 1;
        self.events.push(QuizEvent::Asked);
    }

    /// A question is up: the player's keys are locked (their piece still falls).
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// Seconds until the next question opens (while none is up).
    #[cfg(test)]
    pub fn next_in(&self) -> f32 {
        self.next_in
    }

    fn glitch_busy(&self) -> bool {
        !matches!(self.glitch, None | Some(GlitchState::Idle { .. }))
    }

    /// The glitch in force right now, if any.
    pub fn active_glitch(&self) -> Option<Glitch> {
        match self.glitch {
            Some(GlitchState::Active { glitch, .. }) => Some(glitch),
            _ => None,
        }
    }

    /// Left / right and the rotations are swapped right now.
    pub fn inverted(&self) -> bool {
        self.active_glitch().is_some_and(Glitch::inverts)
    }

    /// How far the field is turned over: 0 upright, 1 upside down (easing in and out).
    pub fn flip(&self) -> f32 {
        match self.glitch {
            Some(GlitchState::Active { glitch, left, total }) if glitch.flips() => {
                let since = total - left;
                (since / FLIP_TURN).min(left / FLIP_TURN).clamp(0.0, 1.0)
            }
            _ => 0.0,
        }
    }

    /// The glitch about to hit and seconds until it does.
    pub fn warning(&self) -> Option<(Glitch, f32)> {
        match self.glitch {
            Some(GlitchState::Warning { glitch, left }) => Some((glitch, left)),
            _ => None,
        }
    }

    fn next_question(&mut self) -> Question {
        if rand01(&mut self.rng) < self.rules.trivia {
            if self.deck.is_empty() {
                self.deck = (0..TRIVIA.len()).collect();
                shuffle(&mut self.rng, &mut self.deck);
            }
            let i = self.deck.pop().unwrap_or(0);
            trivia(&mut self.rng, i)
        } else {
            let hard = rand01(&mut self.rng) < self.rules.hard_maths;
            maths(&mut self.rng, hard)
        }
    }

    fn close(&mut self, outcome: Outcome) {
        self.open = None;
        self.last = Some((outcome, 0.0));
        self.next_in = between(&mut self.rng, self.rules.every);
        self.waited = 0.0;
        self.events.push(QuizEvent::Closed(outcome));
    }

    /// Advances by `dt` of fighting. `grounded`: the player's piece is resting on the stack
    /// (a question waits a moment for it to be off the ground, so it never opens on the last
    /// instant of a lock). Returns the garbage lines it costs the player.
    pub fn update(&mut self, dt: f32, grounded: bool) -> u32 {
        self.clock += dt;
        if let Some((_, since)) = &mut self.last {
            *since += dt;
        }
        let mut penalty = 0;
        if let Some(open) = &mut self.open {
            open.left -= dt;
            open.age += dt;
            open.since_wrong += dt;
            if open.left <= 0.0 {
                penalty += 1;
                self.penalties += 1;
                self.close(Outcome::Timeout);
            }
            // No glitch moves on while a question is up.
            return penalty;
        }
        self.update_glitch(dt);
        // Nor does a question open during a glitch (or its warning).
        if self.glitch_busy() {
            return penalty;
        }
        self.next_in -= dt;
        if self.next_in <= 0.0 {
            self.waited += dt;
            if !grounded || self.waited >= GROUNDED_WAIT {
                let question = self.next_question();
                self.open = Some(Open { question, left: self.rules.answer_time, age: 0.0, wrong: Vec::new(), since_wrong: f32::MAX });
                self.asked += 1;
                self.events.push(QuizEvent::Asked);
            }
        }
        penalty
    }

    fn update_glitch(&mut self, dt: f32) {
        let (Some(rules), Some(state)) = (self.rules.glitches, self.glitch) else {
            return;
        };
        self.glitch = Some(match state {
            GlitchState::Idle { next_in } => {
                // A warning never starts just before a question is due (they'd overlap).
                let next_in = next_in - dt;
                if next_in <= 0.0 && self.next_in > rules.warning + rules.flip_time.max(rules.invert_time) {
                    let glitch = if self.clock >= rules.both_after && rand01(&mut self.rng) < rules.both_share {
                        Glitch::Both
                    } else if self.rng.below(2) == 0 {
                        Glitch::Flip
                    } else {
                        Glitch::Invert
                    };
                    self.events.push(QuizEvent::GlitchWarning(glitch));
                    GlitchState::Warning { glitch, left: rules.warning }
                } else {
                    GlitchState::Idle { next_in: next_in.max(0.0) }
                }
            }
            GlitchState::Warning { glitch, left } => {
                let left = left - dt;
                if left <= 0.0 {
                    self.events.push(QuizEvent::GlitchStarted(glitch));
                    let total = if glitch.flips() { rules.flip_time } else { rules.invert_time };
                    GlitchState::Active { glitch, left: total, total }
                } else {
                    GlitchState::Warning { glitch, left }
                }
            }
            GlitchState::Active { glitch, left, total } => {
                let left = left - dt;
                if left <= 0.0 {
                    self.events.push(QuizEvent::GlitchEnded);
                    GlitchState::Idle { next_in: between(&mut self.rng, rules.every) }
                } else {
                    GlitchState::Active { glitch, left, total }
                }
            }
        });
    }

    /// The player picked option `i`. Returns the garbage lines it costs (one if wrong).
    /// Picking a struck-out option again does nothing.
    pub fn answer(&mut self, i: usize) -> u32 {
        let Some(open) = &mut self.open else {
            return 0;
        };
        if i >= open.question.options.len() || open.wrong.contains(&i) {
            return 0;
        }
        if i == open.question.answer {
            let outcome = if open.wrong.is_empty() { Outcome::Correct } else { Outcome::Recovered };
            self.right += 1;
            self.close(outcome);
            return 0;
        }
        open.wrong.push(i);
        open.since_wrong = 0.0;
        self.penalties += 1;
        self.events.push(QuizEvent::Wrong);
        1
    }
}

/// General-knowledge questions: (question, answer, three wrong options). ASCII only (the
/// game font), short enough for the card.
pub const TRIVIA: [(&str, &str, [&str; 3]); 96] = [
    ("Which is the largest planet in our solar system?", "Jupiter", ["Saturn", "Neptune", "Earth"]),
    ("Which planet is known as the Red Planet?", "Mars", ["Venus", "Jupiter", "Mercury"]),
    ("How many continents are there?", "7", ["5", "6", "8"]),
    ("What is the capital of France?", "Paris", ["Lyon", "Rome", "Madrid"]),
    ("What is the capital of Japan?", "Tokyo", ["Osaka", "Kyoto", "Seoul"]),
    ("Which is the largest ocean?", "Pacific", ["Atlantic", "Indian", "Arctic"]),
    ("How many legs does a spider have?", "8", ["6", "10", "12"]),
    ("Which gas do plants take in from the air?", "Carbon dioxide", ["Oxygen", "Helium", "Hydrogen"]),
    ("At what temperature (C) does water freeze?", "0", ["10", "32", "-10"]),
    ("At what temperature (C) does water boil at sea level?", "100", ["90", "80", "212"]),
    ("Which is the tallest animal?", "Giraffe", ["Elephant", "Camel", "Horse"]),
    ("Which is the fastest land animal?", "Cheetah", ["Lion", "Horse", "Gazelle"]),
    ("How many days are in a leap year?", "366", ["365", "364", "367"]),
    ("How many sides does a hexagon have?", "6", ["5", "7", "8"]),
    ("How many sides does an octagon have?", "8", ["6", "7", "10"]),
    ("Which is the largest mammal?", "Blue whale", ["Elephant", "Giraffe", "Orca"]),
    ("Which is the longest river in Africa?", "Nile", ["Congo", "Niger", "Zambezi"]),
    ("Who painted the Mona Lisa?", "Da Vinci", ["Picasso", "Van Gogh", "Monet"]),
    ("Blue and yellow paint mixed make...", "Green", ["Purple", "Orange", "Brown"]),
    ("Red and white paint mixed make...", "Pink", ["Purple", "Orange", "Grey"]),
    ("How many minutes are in an hour?", "60", ["100", "30", "90"]),
    ("How many hours are in a day?", "24", ["12", "20", "36"]),
    ("What is the chemical formula for water?", "H2O", ["CO2", "O2", "HO2"]),
    ("What is the chemical symbol for gold?", "Au", ["Ag", "Go", "Gd"]),
    ("What is the hardest natural material?", "Diamond", ["Gold", "Iron", "Quartz"]),
    ("Which planet is closest to the Sun?", "Mercury", ["Venus", "Mars", "Earth"]),
    ("What do bees make?", "Honey", ["Jam", "Silk", "Butter"]),
    ("Which bird is a symbol of peace?", "Dove", ["Eagle", "Crow", "Owl"]),
    ("How many players does a soccer team have on the pitch?", "11", ["9", "10", "12"]),
    ("In which country are the pyramids of Giza?", "Egypt", ["Mexico", "Peru", "Greece"]),
    ("What is the capital of Australia?", "Canberra", ["Sydney", "Melbourne", "Perth"]),
    ("What is the capital of Italy?", "Rome", ["Milan", "Venice", "Naples"]),
    ("What is the capital of Canada?", "Ottawa", ["Toronto", "Vancouver", "Montreal"]),
    ("Which is the largest hot desert?", "Sahara", ["Gobi", "Kalahari", "Mojave"]),
    ("How many colours are in a rainbow?", "7", ["5", "6", "8"]),
    ("Which is the tallest mountain on Earth?", "Everest", ["K2", "Kilimanjaro", "Fuji"]),
    ("Which instrument has 88 keys?", "Piano", ["Guitar", "Violin", "Flute"]),
    ("What is a baby frog called?", "Tadpole", ["Cub", "Kit", "Fawn"]),
    ("What is a baby cat called?", "Kitten", ["Puppy", "Calf", "Foal"]),
    ("Which planet has the most famous rings?", "Saturn", ["Mars", "Venus", "Mercury"]),
    ("What is the main language of Brazil?", "Portuguese", ["Spanish", "English", "French"]),
    ("How many strings does a standard guitar have?", "6", ["4", "5", "8"]),
    ("Which shape has three sides?", "Triangle", ["Square", "Circle", "Pentagon"]),
    ("Which organ pumps blood around the body?", "Heart", ["Lungs", "Liver", "Brain"]),
    ("How many bones are in an adult human body?", "206", ["186", "216", "306"]),
    ("What is the smallest prime number?", "2", ["1", "3", "0"]),
    ("How many legs does an insect have?", "6", ["4", "8", "10"]),
    ("Which is the largest country by area?", "Russia", ["Canada", "China", "USA"]),
    ("Which metal is liquid at room temperature?", "Mercury", ["Iron", "Lead", "Tin"]),
    ("Who wrote Romeo and Juliet?", "Shakespeare", ["Dickens", "Austen", "Homer"]),
    ("What is the capital of Germany?", "Berlin", ["Munich", "Hamburg", "Vienna"]),
    ("What is the capital of Spain?", "Madrid", ["Barcelona", "Lisbon", "Seville"]),
    ("What is the capital of the United Kingdom?", "London", ["Paris", "Dublin", "Edinburgh"]),
    ("What is the capital of China?", "Beijing", ["Shanghai", "Guangzhou", "Shenzhen"]),
    ("What is the capital of South Korea?", "Seoul", ["Busan", "Tokyo", "Incheon"]),
    ("What is the capital of Egypt?", "Cairo", ["Alexandria", "Giza", "Luxor"]),
    ("What is the capital of Thailand?", "Bangkok", ["Phuket", "Chiang Mai", "Hanoi"]),
    ("What is the capital of Malaysia?", "Kuala Lumpur", ["Penang", "Johor Bahru", "Malacca"]),
    ("What is a group of lions called?", "Pride", ["Pack", "Herd", "Flock"]),
    ("What do giant pandas mostly eat?", "Bamboo", ["Fish", "Berries", "Grass"]),
    ("How many weeks are in a year?", "52", ["48", "50", "54"]),
    ("How many months have 31 days?", "7", ["5", "6", "8"]),
    ("What is NaCl better known as?", "Salt", ["Sugar", "Chalk", "Soda"]),
    ("Which vitamin does sunlight help your body make?", "Vitamin D", ["Vitamin C", "Vitamin A", "Vitamin B12"]),
    ("Which is the longest bone in the body?", "Femur", ["Tibia", "Humerus", "Skull"]),
    ("Which star is closest to Earth?", "The Sun", ["Sirius", "Polaris", "Vega"]),
    ("Which animal is called the king of the jungle?", "Lion", ["Tiger", "Gorilla", "Elephant"]),
    ("Who described gravity after watching an apple fall?", "Newton", ["Einstein", "Galileo", "Darwin"]),
    ("Who came up with the theory of relativity?", "Einstein", ["Newton", "Tesla", "Curie"]),
    ("How many teeth does an adult usually have?", "32", ["28", "30", "36"]),
    ("Which gas do we need to breathe to live?", "Oxygen", ["Helium", "Hydrogen", "Neon"]),
    ("Which is the largest organ inside the body?", "Liver", ["Heart", "Lungs", "Stomach"]),
    ("How many sides does a pentagon have?", "5", ["4", "6", "7"]),
    ("How many things are in a dozen?", "12", ["10", "6", "20"]),
    ("What is 10 in Roman numerals?", "X", ["V", "L", "C"]),
    ("What is 50 in Roman numerals?", "L", ["X", "C", "D"]),
    ("Which country has a maple leaf on its flag?", "Canada", ["USA", "Sweden", "Japan"]),
    ("Which country is pizza from?", "Italy", ["Greece", "France", "Spain"]),
    ("Which country is sushi from?", "Japan", ["China", "Korea", "Thailand"]),
    ("Which is the smallest planet in our solar system?", "Mercury", ["Mars", "Venus", "Earth"]),
    ("How many planets are in our solar system?", "8", ["7", "9", "10"]),
    ("What colour is an emerald?", "Green", ["Red", "Blue", "Purple"]),
    ("Which continent has the most penguins?", "Antarctica", ["Europe", "Asia", "Africa"]),
    ("In which country is the Great Barrier Reef?", "Australia", ["Brazil", "Mexico", "India"]),
    ("What is the main ingredient of guacamole?", "Avocado", ["Tomato", "Pea", "Lime"]),
    ("Which mammal can truly fly?", "Bat", ["Owl", "Eagle", "Penguin"]),
    ("How many hearts does an octopus have?", "3", ["1", "2", "8"]),
    ("What is a baby kangaroo called?", "Joey", ["Cub", "Kid", "Calf"]),
    ("Which famous ship sank in 1912?", "Titanic", ["Mayflower", "Endeavour", "Victory"]),
    ("What is the square root of 81?", "9", ["8", "7", "18"]),
    ("What is frozen water called?", "Ice", ["Steam", "Fog", "Dew"]),
    ("How many seconds are in a minute?", "60", ["100", "30", "90"]),
    ("Which is the largest continent?", "Asia", ["Africa", "Europe", "Antarctica"]),
    ("What is the capital of Russia?", "Moscow", ["St Petersburg", "Kyiv", "Minsk"]),
    ("Which animal has black and white stripes?", "Zebra", ["Panda", "Skunk", "Tiger"]),
    ("What do you call a scientist who studies stars?", "Astronomer", ["Geologist", "Biologist", "Chemist"]),
];

#[cfg(test)]
mod tests {
    use super::*;

    const RULES: Rules = Rules { first: 5.0, every: (9.0, 12.0), answer_time: 10.0, trivia: 0.5, hard_maths: 0.0, glitches: None };
    const GLITCHY: GlitchRules = GlitchRules { first: 15.0, every: (13.0, 18.0), warning: 1.2, flip_time: 4.0, invert_time: 5.0, both_after: 120.0, both_share: 0.3 };

    /// Evaluates a generated sum's prompt ("7 × 8 + 5 = ?") left to right, × and ÷ first.
    fn eval(prompt: &str) -> i32 {
        let tokens: Vec<&str> = prompt.trim_end_matches(" = ?").split(' ').collect();
        let num = |s: &str| s.parse::<i32>().unwrap();
        let mut terms = vec![num(tokens[0])];
        let mut ops = Vec::new();
        for pair in tokens[1..].chunks(2) {
            let n = num(pair[1]);
            match pair[0] {
                "×" => *terms.last_mut().unwrap() *= n,
                "÷" => {
                    let last = terms.last_mut().unwrap();
                    assert_eq!(*last % n, 0, "{prompt}: not a whole number");
                    *last /= n;
                }
                op => {
                    ops.push(op);
                    terms.push(n);
                }
            }
        }
        let mut total = terms[0];
        for (op, n) in ops.iter().zip(&terms[1..]) {
            total = if *op == "+" { total + n } else { total - n };
        }
        total
    }

    fn check(q: &Question) {
        assert_eq!(q.options.len(), 4, "{q:?}");
        let mut seen = q.options.clone();
        seen.sort();
        seen.dedup();
        assert_eq!(seen.len(), 4, "options repeat: {q:?}");
        assert!(q.answer < 4);
    }

    #[test]
    fn sums_have_whole_answers_and_four_distinct_options() {
        let mut rng = Rng::new(3);
        for i in 0..4000 {
            let q = maths(&mut rng, i % 2 == 0);
            check(&q);
            let want = eval(&q.prompt);
            assert!(want >= 0, "{q:?}");
            assert_eq!(q.options[q.answer], want.to_string(), "{q:?}");
            assert!(q.options.iter().all(|o| o.parse::<i32>().is_ok_and(|n| n >= 0)), "{q:?}");
        }
    }

    #[test]
    fn sums_stay_small() {
        let mut rng = Rng::new(9);
        for i in 0..2000 {
            let q = maths(&mut rng, i % 2 == 1);
            assert!(eval(&q.prompt) <= 150, "{q:?}");
        }
    }

    #[test]
    fn trivia_bank_is_big_clean_and_fits() {
        assert!(TRIVIA.len() >= 80);
        let mut prompts: Vec<&str> = TRIVIA.iter().map(|t| t.0).collect();
        prompts.sort();
        prompts.dedup();
        assert_eq!(prompts.len(), TRIVIA.len(), "a question is in the bank twice");
        for (q, a, wrong) in TRIVIA {
            assert!(q.is_ascii() && a.is_ascii() && wrong.iter().all(|w| w.is_ascii()), "{q}");
            assert!(q.len() <= 60, "too long for the card: {q}");
            assert!(std::iter::once(a).chain(wrong).all(|o| o.len() <= 14), "an option is too long: {q}");
            assert!(!wrong.contains(&a), "{q}");
        }
        let mut rng = Rng::new(1);
        for i in 0..TRIVIA.len() {
            let q = trivia(&mut rng, i);
            check(&q);
            assert_eq!(q.options[q.answer], TRIVIA[i].1);
        }
    }

    #[test]
    fn same_seed_same_questions() {
        let run = |seed| {
            let mut q = Quiz::new(RULES, seed);
            let mut out = Vec::new();
            for _ in 0..(60 * 120) {
                q.update(1.0 / 60.0, false);
                if let Some(open) = &q.open {
                    out.push(open.question.prompt.clone());
                    let wrong = (open.question.answer + 1) % 4;
                    q.answer(wrong);
                    let right = q.open.as_ref().unwrap().question.answer;
                    q.answer(right);
                }
            }
            out
        };
        assert_eq!(run(5), run(5));
        assert_ne!(run(5), run(6));
        assert!(run(5).len() >= 8, "a question every ~10 s");
    }

    #[test]
    fn questions_come_about_every_ten_seconds_after_closing() {
        let mut q = Quiz::new(RULES, 2);
        let dt = 1.0 / 60.0;
        let mut t = 0.0;
        let mut closed_at = None;
        let mut gaps = Vec::new();
        while t < 300.0 {
            q.update(dt, false);
            t += dt;
            for e in q.take_events() {
                match e {
                    QuizEvent::Asked => {
                        if let Some(c) = closed_at {
                            gaps.push(t - c);
                        } else {
                            assert!((RULES.first - 0.1..RULES.first + 0.1).contains(&t), "first at {t}");
                        }
                        // Answer after two seconds' thought.
                    }
                    QuizEvent::Closed(_) => closed_at = Some(t),
                    _ => {}
                }
            }
            if q.open.as_ref().is_some_and(|o| o.age >= 2.0) {
                let right = q.open.as_ref().unwrap().question.answer;
                q.answer(right);
            }
        }
        assert!(gaps.len() >= 20);
        assert!(gaps.iter().all(|g| (8.9..=12.1).contains(g)), "{gaps:?}");
    }

    #[test]
    fn a_wrong_answer_costs_a_line_and_keeps_the_question() {
        let mut q = Quiz::new(RULES, 4);
        q.update(RULES.first + 0.01, false);
        let open = q.open.clone().expect("a question");
        let wrong = (open.question.answer + 1) % 4;
        assert_eq!(q.answer(wrong), 1);
        assert!(q.is_open(), "still up after a wrong pick");
        assert_eq!(q.answer(wrong), 0, "a struck-out option can't cost twice");
        assert_eq!(q.open.as_ref().unwrap().wrong, vec![wrong]);
        assert_eq!(q.answer(open.question.answer), 0);
        assert!(!q.is_open());
        assert_eq!(q.last.map(|l| l.0), Some(Outcome::Recovered));
        assert_eq!((q.asked, q.right, q.penalties), (1, 1, 1));
        assert_eq!(q.take_events(), vec![QuizEvent::Asked, QuizEvent::Wrong, QuizEvent::Closed(Outcome::Recovered)]);
    }

    #[test]
    fn running_out_of_time_costs_a_line_and_closes_it() {
        let mut q = Quiz::new(RULES, 4);
        q.update(RULES.first + 0.01, false);
        assert!(q.is_open());
        let mut lines = 0;
        for _ in 0..(60.0 * RULES.answer_time) as u32 + 2 {
            lines += q.update(1.0 / 60.0, false);
        }
        assert_eq!(lines, 1);
        assert!(!q.is_open());
        assert_eq!(q.last.map(|l| l.0), Some(Outcome::Timeout));
        assert!(q.next_in() >= RULES.every.0 - 0.1, "the next one is a while off");
    }

    #[test]
    fn right_first_time_costs_nothing() {
        let mut q = Quiz::new(RULES, 8);
        q.update(RULES.first + 0.01, false);
        let a = q.open.as_ref().unwrap().question.answer;
        assert_eq!(q.answer(a), 0);
        assert_eq!(q.last.map(|l| l.0), Some(Outcome::Correct));
        assert_eq!(q.penalties, 0);
    }

    #[test]
    fn a_question_waits_for_the_piece_to_leave_the_ground() {
        let mut q = Quiz::new(RULES, 1);
        q.update(RULES.first - 0.05, false);
        q.update(0.1, true);
        assert!(!q.is_open(), "the piece is about to lock");
        q.update(0.1, false);
        assert!(q.is_open());
        // But not forever.
        let mut q = Quiz::new(RULES, 1);
        for _ in 0..100 {
            q.update(0.1, true);
        }
        assert!(q.is_open());
    }

    #[test]
    fn invert_swaps_directions_only() {
        assert_eq!(invert(Action::MoveLeft), Action::MoveRight);
        assert_eq!(invert(Action::MoveRight), Action::MoveLeft);
        assert_eq!(invert(Action::RotateCw), Action::RotateCcw);
        assert_eq!(invert(Action::RotateCcw), Action::RotateCw);
        for a in [Action::HardDrop, Action::SoftDrop, Action::Hold] {
            assert_eq!(invert(a), a);
        }
    }

    /// Glitches: each warned before it hits, never while a question is up, never one on
    /// top of another, and only both at once late in the match.
    #[test]
    fn glitches_are_warned_and_never_overlap_questions() {
        let rules = Rules { glitches: Some(GLITCHY), ..RULES };
        for seed in 1..=6u64 {
            let mut q = Quiz::new(rules, seed);
            let dt = 1.0 / 60.0;
            let (mut t, mut warned_at, mut started) = (0.0, None, 0);
            let mut kinds = Vec::new();
            while t < 400.0 {
                q.update(dt, false);
                t += dt;
                if q.is_open() {
                    assert!(q.active_glitch().is_none() && q.warning().is_none(), "seed {seed}: glitch with a question up at {t:.1}");
                    if q.open.as_ref().unwrap().age > 1.5 {
                        let a = q.open.as_ref().unwrap().question.answer;
                        q.answer(a);
                    }
                }
                assert!(q.inverted() == q.active_glitch().is_some_and(Glitch::inverts));
                for e in q.take_events() {
                    match e {
                        QuizEvent::GlitchWarning(_) => warned_at = Some(t),
                        QuizEvent::GlitchStarted(g) => {
                            let w = warned_at.take().expect("started without a warning");
                            assert!((t - w - GLITCHY.warning).abs() < 0.05, "warned {:.2}s ahead", t - w);
                            if g == Glitch::Both {
                                assert!(t >= GLITCHY.both_after, "both at once at {t:.0}s");
                            }
                            kinds.push(g);
                            started += 1;
                        }
                        _ => {}
                    }
                }
            }
            assert!(started >= 8, "seed {seed}: only {started} glitches in 400 s");
            assert!(kinds.contains(&Glitch::Flip) && kinds.contains(&Glitch::Invert), "seed {seed}: {kinds:?}");
        }
    }

    #[test]
    fn a_flip_turns_over_and_back() {
        let rules = Rules { first: 1000.0, glitches: Some(GlitchRules { first: 1.0, ..GLITCHY }), ..RULES };
        let mut q = Quiz::new(rules, 1);
        let mut flips = Vec::new();
        for _ in 0..(60 * 120) {
            q.update(1.0 / 60.0, false);
            if q.active_glitch().is_some_and(Glitch::flips) {
                flips.push(q.flip());
            }
        }
        assert!(!flips.is_empty());
        assert!(flips.iter().any(|&f| f == 1.0), "fully upside down at some point");
        assert!(flips[0] < 0.2 && *flips.last().unwrap() < 0.2, "eases in and out");
    }
}

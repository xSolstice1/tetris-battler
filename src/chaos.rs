//! Block Brawl: CHAOS. Everyone plays as a fighter from the cast, with a meter that fills as
//! they clear and attack and one signature move to spend it on. Clears are coloured: the
//! colour a cleared line is mostly made of adds an element on top of its attack (fire burns
//! harder, ice freezes the garbage, nature heals, hex curses, gold charges the meter).
//! Cursed garbage (ice, bombs, vines) lives in `board.rs` / `game.rs`.
//!
//! Modes: Brawl (a 1v1 with all of that), Run (climb the shadows, a relic after each win,
//! one loss ends it), Quiz Brawl (questions for both sides: right answers attack) and Tug of
//! War (one shared field; clears push the line into the other side's half).
//!
//! Pure rules: `versus.rs` applies what they decide to the fields.

use crate::bag::Rng;
use crate::board::{Cell, Curse};
use crate::bot::{self, Profile};
use crate::game::LineClear;
use crate::piece::PieceKind;
use crate::quiz::Rules;

/// The meter is full at this.
pub const METER_FULL: f32 = 100.0;
/// Tug of War: wall rows each side starts with (each side's half is `VISIBLE_ROWS` minus
/// its walls), and the most one side can be pushed to.
pub const TUG_START: u32 = 8;
pub const TUG_MAX: u32 = 2 * TUG_START;
/// How long the banner for a cast and an element callout stay up.
pub const CAST_TIME: f32 = 1.6;
pub const TOAST_TIME: f32 = 1.3;

/// A playable character and their signature move.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Fighter {
    Jianjie,
    Angel,
    Zhuang,
    Luoyi,
    Terry,
    Deon,
}

impl Fighter {
    pub const ALL: [Fighter; 6] = [Fighter::Jianjie, Fighter::Angel, Fighter::Zhuang, Fighter::Luoyi, Fighter::Terry, Fighter::Deon];

    pub fn index(self) -> usize {
        Fighter::ALL.iter().position(|&f| f == self).unwrap_or(0)
    }

    pub fn from_index(i: usize) -> Fighter {
        Fighter::ALL[i.min(Fighter::ALL.len() - 1)]
    }

    /// Save key.
    pub fn id(self) -> &'static str {
        match self {
            Fighter::Jianjie => "jianjie",
            Fighter::Angel => "luoyi_angel",
            Fighter::Zhuang => "zhuang_hao",
            Fighter::Luoyi => "luoyi",
            Fighter::Terry => "terrynator",
            Fighter::Deon => "deon",
        }
    }

    pub fn from_id(id: &str) -> Option<Fighter> {
        Fighter::ALL.into_iter().find(|f| f.id() == id)
    }

    /// The shadow they're based on (name, portrait, colour).
    pub fn profile(self) -> Profile {
        bot::find(self.id()).unwrap_or(bot::SHADOWS[0])
    }

    /// The fighter a shadow plays as (its Extreme / Nightmare forms included).
    pub fn of(p: &Profile) -> Fighter {
        let key = p.portrait;
        if key.starts_with("luoyi_angel") {
            Fighter::Angel
        } else if key.starts_with("luoyi") {
            Fighter::Luoyi
        } else if key.starts_with("zhuang") {
            Fighter::Zhuang
        } else if key.starts_with("terrynator") {
            Fighter::Terry
        } else if key.starts_with("deon") {
            Fighter::Deon
        } else {
            Fighter::Jianjie
        }
    }

    pub fn name(self) -> &'static str {
        self.profile().name
    }

    pub fn move_name(self) -> &'static str {
        match self {
            Fighter::Jianjie => "NAP TIME",
            Fighter::Angel => "WINGS",
            Fighter::Zhuang => "BIG BROTHER'S TEST",
            Fighter::Luoyi => "TIDY UP",
            Fighter::Terry => "POP QUIZ",
            Fighter::Deon => "CHAMPION'S RUSH",
        }
    }

    pub fn move_text(self) -> &'static str {
        match self {
            Fighter::Jianjie => "Your pieces stop falling for 8 s, and 2 incoming lines are forgiven.",
            Fighter::Angel => "Lift the bottom 4 rows of your field away.",
            Fighter::Zhuang => "Send 3 rows of ice: each cracks once before it clears.",
            Fighter::Luoyi => "Cancel all incoming garbage and turn every curse on your field plain.",
            Fighter::Terry => "Your opponent gets a question now: their keys lock till they answer.",
            Fighter::Deon => "For 10 s, every attack you send is doubled.",
        }
    }

    /// Short tag for the fighter list.
    pub fn role(self) -> &'static str {
        match self {
            Fighter::Jianjie | Fighter::Angel | Fighter::Luoyi => "DEFENCE",
            Fighter::Zhuang | Fighter::Terry => "DISRUPT",
            Fighter::Deon => "ATTACK",
        }
    }

    /// A move that saves you, so a bot keeps it for when it's in trouble.
    pub fn defensive(self) -> bool {
        matches!(self, Fighter::Jianjie | Fighter::Angel | Fighter::Luoyi)
    }

    /// Open from the start; the others are won by beating their shadow (any mode).
    pub fn starter(self) -> bool {
        matches!(self, Fighter::Jianjie | Fighter::Angel | Fighter::Zhuang)
    }
}

/// What a coloured clear adds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Element {
    /// Z / L (red, orange): one more line.
    Fire,
    /// I / J (cyan, blue): the garbage it sends is ice, plus a row.
    Ice,
    /// S (green): digs out your lowest garbage row.
    Nature,
    /// T (purple): sends a cursed row (a bomb or a vine).
    Hex,
    /// O (yellow): fills the meter a quarter.
    Gold,
}

impl Element {
    pub const ALL: [Element; 5] = [Element::Fire, Element::Ice, Element::Nature, Element::Hex, Element::Gold];

    pub fn name(self) -> &'static str {
        match self {
            Element::Fire => "FIRE",
            Element::Ice => "ICE",
            Element::Nature => "NATURE",
            Element::Hex => "HEX",
            Element::Gold => "GOLD",
        }
    }

    pub fn color(self) -> u32 {
        match self {
            Element::Fire => 0xff6a3c,
            Element::Ice => 0x7fd8ff,
            Element::Nature => 0x5cdb5c,
            Element::Hex => 0xc061ff,
            Element::Gold => 0xffd23f,
        }
    }

    pub fn of(kind: PieceKind) -> Element {
        match kind {
            PieceKind::Z | PieceKind::L => Element::Fire,
            PieceKind::I | PieceKind::J => Element::Ice,
            PieceKind::S => Element::Nature,
            PieceKind::T => Element::Hex,
            PieceKind::O => Element::Gold,
        }
    }

    /// Share of a clear's piece cells it needs (fire and ice come from two pieces each).
    fn needs(self) -> f32 {
        match self {
            Element::Fire | Element::Ice => 0.5,
            Element::Nature | Element::Hex | Element::Gold => 0.3,
        }
    }

    pub fn what(self) -> &'static str {
        match self {
            Element::Fire => "+1 line",
            Element::Ice => "sends ice, +1 row",
            Element::Nature => "heals a garbage row",
            Element::Hex => "sends a bomb or vine",
            Element::Gold => "+25 meter",
        }
    }
}

/// The element of a clear, if one colour (by piece) has enough of its cells.
pub fn element_of(clear: &LineClear) -> Option<Element> {
    if clear.lines() == 0 {
        return None;
    }
    let mut counts = [0usize; 5];
    let mut total = 0;
    for cell in clear.snapshot.iter().flatten().flatten() {
        if let Cell::Piece(k) = cell {
            counts[Element::ALL.iter().position(|&e| e == Element::of(*k)).unwrap_or(0)] += 1;
            total += 1;
        }
    }
    if total == 0 {
        return None;
    }
    let (i, &n) = counts.iter().enumerate().max_by_key(|&(_, n)| *n)?;
    let e = Element::ALL[i];
    (n as f32 / total as f32 >= e.needs()).then_some(e)
}

/// A Run's upgrades, picked one at a time after each win.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Relic {
    SecondWind,
    SharpEdges,
    ThickSkin,
    Ember,
    Permafrost,
    GreenThumb,
    Hexer,
    Midas,
    Overclock,
    Phoenix,
    ComboKid,
    OpeningGambit,
}

impl Relic {
    pub const ALL: [Relic; 12] = [
        Relic::SecondWind,
        Relic::SharpEdges,
        Relic::ThickSkin,
        Relic::Ember,
        Relic::Permafrost,
        Relic::GreenThumb,
        Relic::Hexer,
        Relic::Midas,
        Relic::Overclock,
        Relic::Phoenix,
        Relic::ComboKid,
        Relic::OpeningGambit,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Relic::SecondWind => "SECOND WIND",
            Relic::SharpEdges => "SHARP EDGES",
            Relic::ThickSkin => "THICK SKIN",
            Relic::Ember => "EMBER",
            Relic::Permafrost => "PERMAFROST",
            Relic::GreenThumb => "GREEN THUMB",
            Relic::Hexer => "HEXER",
            Relic::Midas => "MIDAS",
            Relic::Overclock => "OVERCLOCK",
            Relic::Phoenix => "PHOENIX",
            Relic::ComboKid => "COMBO KID",
            Relic::OpeningGambit => "OPENING GAMBIT",
        }
    }

    pub fn text(self) -> &'static str {
        match self {
            Relic::SecondWind => "Start every match with a half-full meter.",
            Relic::SharpEdges => "Quads and T-spins send 1 more line.",
            Relic::ThickSkin => "Each attack you take is 1 line smaller.",
            Relic::Ember => "Fire clears send 2 more lines, not 1.",
            Relic::Permafrost => "Ice clears add 2 ice rows, not 1.",
            Relic::GreenThumb => "Nature clears heal 2 rows, not 1.",
            Relic::Hexer => "Hex clears send a bomb and a vine.",
            Relic::Midas => "Gold clears fill half the meter.",
            Relic::Overclock => "Your meter fills 30% faster.",
            Relic::Phoenix => "Once this run, topping out clears your field instead.",
            Relic::ComboKid => "Clears 3+ in a combo send 1 more line.",
            Relic::OpeningGambit => "Your opponent starts under 4 garbage rows.",
        }
    }

    pub fn color(self) -> u32 {
        match self {
            Relic::Ember => Element::Fire.color(),
            Relic::Permafrost => Element::Ice.color(),
            Relic::GreenThumb => Element::Nature.color(),
            Relic::Hexer => Element::Hex.color(),
            Relic::Midas | Relic::Phoenix => Element::Gold.color(),
            Relic::SecondWind | Relic::Overclock => 0x2ee6d6,
            Relic::SharpEdges | Relic::ComboKid | Relic::OpeningGambit => 0xff4f6d,
            Relic::ThickSkin => 0x9aa3b8,
        }
    }
}

/// Quiz Brawl's question packs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pack {
    Mixed,
    Maths,
    HardMaths,
    Trivia,
}

impl Pack {
    pub const ALL: [Pack; 4] = [Pack::Mixed, Pack::Maths, Pack::HardMaths, Pack::Trivia];

    pub fn name(self) -> &'static str {
        match self {
            Pack::Mixed => "MIXED",
            Pack::Maths => "MATHS",
            Pack::HardMaths => "HARD MATHS",
            Pack::Trivia => "TRIVIA",
        }
    }

    pub fn rules(self) -> Rules {
        let (trivia, hard_maths) = match self {
            Pack::Mixed => (0.5, 0.3),
            Pack::Maths => (0.0, 0.15),
            Pack::HardMaths => (0.0, 0.85),
            Pack::Trivia => (1.0, 0.0),
        };
        Rules { first: 8.0, every: (11.0, 15.0), answer_time: 10.0, trivia, hard_maths, glitches: None }
    }
}

/// Rules for a quiz that only opens when someone casts Pop Quiz.
pub fn pop_quiz_rules() -> Rules {
    Rules { first: f32::MAX / 4.0, every: (f32::MAX / 4.0, f32::MAX / 4.0), answer_time: 9.0, trivia: 0.4, hard_maths: 0.2, glitches: None }
}

/// Which Chaos game this is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Brawl,
    Quiz(Pack),
    Tug,
    /// A floor of a Run.
    Run,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Brawl => "BRAWL",
            Kind::Quiz(_) => "QUIZ BRAWL",
            Kind::Tug => "TUG OF WAR",
            Kind::Run => "RUN",
        }
    }
}

/// One side of a Chaos match.
#[derive(Clone, Debug, PartialEq)]
pub struct Side {
    pub fighter: Fighter,
    pub meter: f32,
    /// Seconds left of Champion's Rush (attacks doubled) and of Nap Time (no gravity).
    pub rush: f32,
    pub nap: f32,
    /// A bot thinking over a question: it can't press keys (its piece still falls).
    pub stun: f32,
    /// Whether the bot will get the question it's thinking about right.
    stun_right: bool,
    pub relics: Vec<Relic>,
    /// Revives left (Phoenix).
    pub revives: u32,
    /// A bot with a full meter waits this long before an attacking move.
    cast_wait: f32,
    /// Quiz Brawl, bots: seconds until their next question.
    quiz_in: f32,
    /// Seconds the meter has sat full (auto-cast holds a saving move a little while).
    full_for: f32,
    /// Moves cast, and elements set off.
    pub casts: u32,
    pub elements: u32,
    /// Hex alternates bombs and vines.
    hex_flip: bool,
}

impl Side {
    pub fn new(fighter: Fighter, relics: Vec<Relic>) -> Self {
        let meter = if relics.contains(&Relic::SecondWind) { METER_FULL / 2.0 } else { 0.0 };
        let revives = relics.contains(&Relic::Phoenix) as u32;
        Side { fighter, meter, rush: 0.0, nap: 0.0, stun: 0.0, stun_right: false, relics, revives, full_for: 0.0, cast_wait: -1.0, quiz_in: 0.0, casts: 0, elements: 0, hex_flip: false }
    }

    pub fn full(&self) -> bool {
        self.meter >= METER_FULL
    }

    pub fn has(&self, r: Relic) -> bool {
        self.relics.contains(&r)
    }

    /// Fills the meter by `amount` (Overclock: faster).
    pub fn charge(&mut self, amount: f32) {
        let k = if self.has(Relic::Overclock) { 1.3 } else { 1.0 };
        self.meter = (self.meter + amount * k).min(METER_FULL);
    }
}

/// What a clear sends and does, once Chaos has had its say.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outgoing {
    /// Plain garbage lines to the other side.
    pub plain: u32,
    /// Cursed chunks to the other side.
    pub cursed: Vec<(u32, Curse)>,
    /// Garbage rows the sender digs out of their own field.
    pub heal: u32,
    pub element: Option<Element>,
}

impl Outgoing {
    /// Every line sent (Tug of War pushes by this).
    pub fn lines(&self) -> u32 {
        self.plain + self.cursed.iter().map(|c| c.0).sum::<u32>()
    }
}

/// What a cast does to the fields (`versus.rs` carries it out).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    /// The caster's gravity stops for a while, and 2 incoming lines are forgiven.
    Nap,
    /// The caster's bottom rows go.
    Wings,
    /// Ice rows to the other side.
    Test,
    /// The caster's incoming garbage goes and their curses turn plain.
    Tidy,
    /// The other side gets a question.
    Quiz,
    /// The caster's attacks double for a while.
    Rush,
}

impl Move {
    pub fn of(f: Fighter) -> Move {
        match f {
            Fighter::Jianjie => Move::Nap,
            Fighter::Angel => Move::Wings,
            Fighter::Zhuang => Move::Test,
            Fighter::Luoyi => Move::Tidy,
            Fighter::Terry => Move::Quiz,
            Fighter::Deon => Move::Rush,
        }
    }
}

pub const NAP_TIME: f32 = 8.0;
/// Auto-cast: longest a saving move waits, charged, for a moment it helps.
pub const AUTO_HOLD: f32 = 4.0;
pub const RUSH_TIME: f32 = 10.0;
pub const WINGS_ROWS: u32 = 4;
pub const TEST_ROWS: u32 = 3;
pub const NAP_FORGIVE: u32 = 2;
/// Tug of War: Tidy Up pulls the line back this far.
pub const TIDY_PULL: u32 = 2;
/// Quiz Brawl: a right answer sends this (one after a slip).
pub const QUIZ_HIT: u32 = 2;

/// A callout over one side's field ("FIRE +1", "NOT READY").
#[derive(Clone, Debug, PartialEq)]
pub struct Toast {
    pub text: String,
    pub color: u32,
    /// Over the player's field (else the opponent's).
    pub mine: bool,
    pub t: f32,
}

/// A move being cast: the banner over the caster's side.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cast {
    pub fighter: Fighter,
    pub mine: bool,
    pub t: f32,
}

/// A Chaos match's state beyond the two fields.
pub struct Chaos {
    pub kind: Kind,
    pub me: Side,
    pub them: Side,
    pub toasts: Vec<Toast>,
    pub casts: Vec<Cast>,
    rng: Rng,
}

fn rand01(rng: &mut Rng) -> f32 {
    (rng.next_u64() % 1_000_000) as f32 / 1_000_000.0
}

impl Chaos {
    pub fn new(kind: Kind, me: Side, them: Side, seed: u64) -> Self {
        let mut c = Chaos { kind, me, them, toasts: Vec::new(), casts: Vec::new(), rng: Rng::new(seed ^ 0xC4A0_5EED) };
        let first = c.quiz_gap();
        c.them.quiz_in = first.0;
        c
    }

    fn side(&mut self, mine: bool) -> &mut Side {
        if mine { &mut self.me } else { &mut self.them }
    }

    pub fn toast(&mut self, mine: bool, text: impl Into<String>, color: u32) {
        self.toasts.retain(|t| t.mine != mine || t.t < TOAST_TIME * 0.5);
        self.toasts.push(Toast { text: text.into(), color, mine, t: 0.0 });
    }

    /// Time passes: callouts fade, timed moves run down.
    pub fn update(&mut self, dt: f32) {
        for t in &mut self.toasts {
            t.t += dt;
        }
        self.toasts.retain(|t| t.t < TOAST_TIME);
        for c in &mut self.casts {
            c.t += dt;
        }
        self.casts.retain(|c| c.t < CAST_TIME);
        for s in [&mut self.me, &mut self.them] {
            s.rush = (s.rush - dt).max(0.0);
            s.nap = (s.nap - dt).max(0.0);
        }
    }

    /// A clear on `mine`'s field: its element, relics and moves turn the plain attack
    /// (`sent`, after cancelling) into what's sent and done, and the meter fills.
    pub fn on_clear(&mut self, mine: bool, clear: &LineClear, sent: u32) -> Outgoing {
        let tug = self.kind == Kind::Tug;
        let element = element_of(clear);
        let side = self.side(mine);
        let mut plain = sent;
        if sent > 0 && side.has(Relic::SharpEdges) && (clear.lines() == 4 || clear.t_spin) {
            plain += 1;
        }
        if sent > 0 && side.has(Relic::ComboKid) && clear.combo >= 3 {
            plain += 1;
        }
        let mut out = Outgoing { element, ..Outgoing::default() };
        let mut note = None;
        match element {
            Some(Element::Fire) => {
                let extra = if side.has(Relic::Ember) { 2 } else { 1 };
                plain += extra;
                note = Some(format!("FIRE +{extra}"));
            }
            // Tug of War has no garbage to curse: every element pushes the line instead.
            Some(Element::Ice | Element::Hex | Element::Nature) if tug => {
                plain += 1;
                note = Some(format!("{} +1", element.map_or("", Element::name)));
            }
            Some(Element::Ice) => {
                let extra = if side.has(Relic::Permafrost) { 2 } else { 1 };
                out.cursed.push((plain + extra, Curse::Ice));
                plain = 0;
                note = Some("ICE".to_owned());
            }
            Some(Element::Nature) => {
                out.heal = if side.has(Relic::GreenThumb) { 2 } else { 1 };
                note = Some("NATURE  HEAL".to_owned());
            }
            Some(Element::Hex) => {
                if side.has(Relic::Hexer) {
                    out.cursed.push((1, Curse::Bomb));
                    out.cursed.push((1, Curse::Vine));
                    note = Some("HEX  BOMB + VINE".to_owned());
                } else {
                    side.hex_flip = !side.hex_flip;
                    let curse = if side.hex_flip { Curse::Bomb } else { Curse::Vine };
                    out.cursed.push((1, curse));
                    note = Some(if curse == Curse::Bomb { "HEX  BOMB" } else { "HEX  VINE" }.to_owned());
                }
            }
            Some(Element::Gold) => {
                let k = if side.has(Relic::Midas) { 50.0 } else { 25.0 };
                side.charge(k);
                note = Some(format!("GOLD +{k:.0}"));
            }
            None => {}
        }
        if side.rush > 0.0 {
            plain *= 2;
            for c in &mut out.cursed {
                c.0 *= 2;
            }
        }
        out.plain = plain;
        if element.is_some() {
            side.elements += 1;
        }
        let charge = clear.lines() as f32 * 7.0 + out.lines() as f32 * 5.0 + if clear.t_spin { 10.0 } else { 0.0 };
        side.charge(charge);
        if let (Some(text), Some(e)) = (note, element) {
            self.toast(mine, text, e.color());
        }
        out
    }

    /// `lines` of garbage arriving on `mine`'s side: Thick Skin takes one off, and taking
    /// a hit fills the meter a little (a comeback).
    pub fn incoming(&mut self, mine: bool, lines: u32) -> u32 {
        let side = self.side(mine);
        let lines = if side.has(Relic::ThickSkin) && lines > 0 { lines - 1 } else { lines };
        side.charge(lines as f32 * 3.0);
        lines
    }

    /// `mine` casts their move, if their meter is full: the move to carry out.
    pub fn cast(&mut self, mine: bool) -> Option<Move> {
        let side = self.side(mine);
        if !side.full() {
            return None;
        }
        side.meter = 0.0;
        side.casts += 1;
        side.cast_wait = -1.0;
        let f = side.fighter;
        let m = Move::of(f);
        match m {
            Move::Nap => side.nap = NAP_TIME,
            Move::Rush => side.rush = RUSH_TIME,
            Move::Wings | Move::Test | Move::Tidy | Move::Quiz => {}
        }
        self.casts.retain(|c| c.mine != mine);
        self.casts.push(Cast { fighter: f, mine, t: 0.0 });
        Some(m)
    }

    /// Shows an online opponent's cast (their move happens on their side).
    pub fn announce(&mut self, fighter: Fighter) {
        self.them.fighter = fighter;
        self.casts.retain(|c| c.mine);
        self.casts.push(Cast { fighter, mine: false, t: 0.0 });
    }

    /// The bot decides whether to cast now: attacking moves after a short pause once the
    /// meter is full, saving moves when it's in trouble (`danger` 0..1, `pending` lines).
    pub fn bot_wants_cast(&mut self, dt: f32, danger: f32, pending: u32) -> bool {
        if !self.them.full() || self.them.stun > 0.0 {
            return false;
        }
        if self.them.fighter.defensive() {
            return danger > 0.3 || pending >= 5;
        }
        if self.them.cast_wait < 0.0 {
            self.them.cast_wait = 0.8 + 2.5 * rand01(&mut self.rng);
        }
        self.them.cast_wait -= dt;
        self.them.cast_wait <= 0.0
    }

    /// Auto-cast for the player: an attacking move goes as soon as it's charged; a saving
    /// move waits for a moment it helps (`danger` 0..1, `pending` lines) or `AUTO_HOLD` s.
    pub fn player_wants_cast(&mut self, dt: f32, danger: f32, pending: u32) -> bool {
        if !self.me.full() {
            self.me.full_for = 0.0;
            return false;
        }
        self.me.full_for += dt;
        // In Tug of War, Tidy Up pulls the wall: an attack there.
        let saving = self.me.fighter.defensive() && !(self.kind == Kind::Tug && self.me.fighter == Fighter::Luoyi);
        !saving || danger > 0.2 || pending >= 3 || self.me.full_for >= AUTO_HOLD
    }

    /// A Pop Quiz (or a Quiz Brawl question) lands on the bot: it stops to think for a
    /// while, its odds by `tier`.
    pub fn stun_bot(&mut self, tier: u32) {
        let think = (3.6 - tier as f32 * 0.3).max(1.4) + rand01(&mut self.rng);
        let right = rand01(&mut self.rng) < (0.6 + tier as f32 * 0.05).min(0.95);
        self.them.stun = think;
        self.them.stun_right = right;
        self.toast(false, "THINKING...", 0x39ff6a);
    }

    /// The bot's thinking runs down. When it answers: Some(right).
    pub fn update_stun(&mut self, dt: f32) -> Option<bool> {
        if self.them.stun <= 0.0 {
            return None;
        }
        self.them.stun -= dt;
        if self.them.stun > 0.0 {
            return None;
        }
        self.them.stun = 0.0;
        let right = self.them.stun_right;
        self.toast(false, if right { "RIGHT" } else { "WRONG" }, if right { 0x5cdb5c } else { 0xff4f6d });
        Some(right)
    }

    fn quiz_gap(&mut self) -> (f32, f32) {
        let r = if let Kind::Quiz(p) = self.kind { p.rules() } else { Pack::Mixed.rules() };
        let a = r.every.0 + (r.every.1 - r.every.0) * rand01(&mut self.rng);
        (a, r.first)
    }

    /// Quiz Brawl: the bot's own questions come on a clock. True when one is due.
    pub fn bot_quiz_due(&mut self, dt: f32) -> bool {
        if !matches!(self.kind, Kind::Quiz(_)) || self.them.stun > 0.0 {
            return false;
        }
        self.them.quiz_in -= dt;
        if self.them.quiz_in > 0.0 {
            return false;
        }
        self.them.quiz_in = self.quiz_gap().0;
        true
    }
}

/// The opponents of a Run, floor by floor.
pub const RUN_FLOORS: [&str; 9] = ["jianjie", "luoyi_angel", "zhuang_hao", "luoyi", "luoyi_extreme", "terrynator", "deon", "deon_extreme", "deon_nightmare"];

/// A Run in progress: who you are, how far you've climbed and what you've picked up.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub fighter: Fighter,
    /// Floors cleared (the next opponent is `RUN_FLOORS[floor]`).
    pub floor: usize,
    pub relics: Vec<Relic>,
    /// Phoenix already spent this run.
    pub revived: bool,
    /// Lost (or won it all): the run is over.
    pub over: bool,
    seed: u64,
}

impl Run {
    pub fn new(fighter: Fighter, seed: u64) -> Self {
        Run { fighter, floor: 0, relics: Vec::new(), revived: false, over: false, seed }
    }

    pub fn opponent(&self) -> Profile {
        bot::find(RUN_FLOORS[self.floor.min(RUN_FLOORS.len() - 1)]).unwrap_or(bot::SHADOWS[0])
    }

    pub fn won_all(&self) -> bool {
        self.floor >= RUN_FLOORS.len()
    }

    /// Three relics to choose from after a win (ones not held yet), the same each time for
    /// the same run and floor.
    pub fn choices(&self) -> Vec<Relic> {
        let mut rng = Rng::new(self.seed ^ (self.floor as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let mut pool: Vec<Relic> = Relic::ALL.into_iter().filter(|r| !self.relics.contains(r)).collect();
        for i in (1..pool.len()).rev() {
            pool.swap(i, rng.below(i + 1));
        }
        pool.truncate(3);
        pool
    }

    /// This floor's player side: the fighter with the relics (a spent Phoenix is gone).
    pub fn side(&self) -> Side {
        let mut s = Side::new(self.fighter, self.relics.clone());
        if self.revived {
            s.revives = 0;
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::{Row, WIDTH};

    fn clear_of(kinds: &[PieceKind], lines: usize, attack: u32) -> LineClear {
        let mut row: Row = [Some(Cell::Garbage); WIDTH];
        for (i, k) in kinds.iter().enumerate() {
            row[i] = Some(Cell::Piece(*k));
        }
        LineClear { rows: (0..lines).collect(), snapshot: vec![row; lines], t_spin: false, back_to_back: false, combo: 0, perfect_clear: false, attack, cancelled: 0 }
    }

    #[test]
    fn auto_cast_fires_attacks_at_once_and_holds_saves_for_trouble() {
        let mut c = chaos(Fighter::Deon, Vec::new());
        assert!(!c.player_wants_cast(0.1, 0.0, 0), "not charged");
        c.me.meter = METER_FULL;
        assert!(c.player_wants_cast(0.1, 0.0, 0), "an attack goes at once");
        let mut c = chaos(Fighter::Angel, Vec::new());
        c.me.meter = METER_FULL;
        assert!(!c.player_wants_cast(0.1, 0.0, 0), "a save waits while all is calm");
        assert!(c.player_wants_cast(0.1, 0.0, 4), "garbage coming: now");
        let mut c = chaos(Fighter::Angel, Vec::new());
        c.me.meter = METER_FULL;
        let waited = (0..50).any(|_| c.player_wants_cast(0.1, 0.0, 0));
        assert!(waited, "never held for ever");
    }

    #[test]
    fn a_clear_takes_the_colour_most_of_it_is() {
        use PieceKind::*;
        assert_eq!(element_of(&clear_of(&[Z, Z, L, L, Z, I], 1, 0)), Some(Element::Fire));
        assert_eq!(element_of(&clear_of(&[I, I, I, J, J, O], 2, 1)), Some(Element::Ice));
        assert_eq!(element_of(&clear_of(&[S, S, S, I, J, Z, L, O, O, T], 1, 0)), Some(Element::Nature));
        assert_eq!(element_of(&clear_of(&[Z, I, S, T, O, L, J], 1, 0)), None, "a bit of everything");
        assert_eq!(element_of(&clear_of(&[], 1, 0)), None, "garbage only");
    }

    fn chaos(f: Fighter, relics: Vec<Relic>) -> Chaos {
        Chaos::new(Kind::Brawl, Side::new(f, relics), Side::new(Fighter::Deon, Vec::new()), 1)
    }

    #[test]
    fn elements_change_what_a_clear_does() {
        use PieceKind::*;
        let mut c = chaos(Fighter::Angel, Vec::new());
        assert_eq!(c.on_clear(true, &clear_of(&[Z; 8], 2, 1), 1).plain, 2, "fire +1");
        let ice = c.on_clear(true, &clear_of(&[I; 8], 2, 1), 1);
        assert_eq!((ice.plain, ice.cursed.clone()), (0, vec![(2, Curse::Ice)]));
        assert_eq!(c.on_clear(true, &clear_of(&[S; 8], 1, 0), 0).heal, 1);
        let hex = c.on_clear(true, &clear_of(&[T; 8], 1, 0), 0);
        assert_eq!(hex.cursed.len(), 1);
        let before = c.me.meter;
        c.on_clear(true, &clear_of(&[O; 8], 1, 0), 0);
        assert!(c.me.meter >= before + 25.0);
        assert!(c.toasts.iter().all(|t| t.mine));
    }

    #[test]
    fn relics_boost_their_element_and_rush_doubles() {
        use PieceKind::*;
        let mut c = chaos(Fighter::Deon, vec![Relic::Ember, Relic::SharpEdges, Relic::ThickSkin]);
        assert_eq!(c.on_clear(true, &clear_of(&[Z; 8], 4, 4), 4).plain, 4 + 1 + 2);
        assert_eq!(c.incoming(true, 3), 2);
        c.me.meter = METER_FULL;
        assert_eq!(c.cast(true), Some(Move::Rush));
        assert_eq!(c.on_clear(true, &clear_of(&[O; 8], 2, 1), 1).plain, 2, "doubled");
        assert_eq!(c.cast(true), None, "the meter is spent");
    }

    #[test]
    fn tug_turns_elements_into_pushes() {
        use PieceKind::*;
        let mut c = Chaos::new(Kind::Tug, Side::new(Fighter::Angel, Vec::new()), Side::new(Fighter::Deon, Vec::new()), 1);
        for k in [I, S, T] {
            let out = c.on_clear(true, &clear_of(&[k; 8], 1, 0), 0);
            assert_eq!((out.lines(), out.heal, out.cursed.len()), (1, 0, 0), "{k:?}");
        }
    }

    #[test]
    fn meters_fill_from_play_and_bots_cast_sensibly() {
        let mut c = chaos(Fighter::Angel, vec![Relic::SecondWind]);
        assert_eq!(c.me.meter, METER_FULL / 2.0);
        c.them.meter = METER_FULL;
        c.them.fighter = Fighter::Angel;
        assert!(!c.bot_wants_cast(1.0, 0.0, 0), "a saving move waits for trouble");
        assert!(c.bot_wants_cast(0.1, 0.6, 0));
        c.them.fighter = Fighter::Deon;
        let mut waited = 0.0;
        while !c.bot_wants_cast(0.1, 0.0, 0) {
            waited += 0.1;
            assert!(waited < 5.0);
        }
        assert!(waited > 0.5, "a short pause first");
    }

    #[test]
    fn a_stunned_bot_answers_after_thinking() {
        let mut c = chaos(Fighter::Terry, Vec::new());
        c.stun_bot(3);
        assert!(c.them.stun > 1.0);
        let mut t = 0.0;
        let answer = loop {
            if let Some(a) = c.update_stun(0.1) {
                break a;
            }
            t += 0.1;
        };
        assert!(t > 1.0);
        let _ = answer;
        assert_eq!(c.them.stun, 0.0);
    }

    #[test]
    fn runs_offer_three_new_relics_and_climb_the_ladder() {
        let mut r = Run::new(Fighter::Zhuang, 5);
        assert_eq!(r.opponent().portrait, "jianjie");
        let picks = r.choices();
        assert_eq!(picks.len(), 3);
        assert_eq!(picks, r.choices(), "stable");
        r.relics.push(picks[0]);
        r.floor += 1;
        assert!(!r.choices().contains(&picks[0]));
        assert_eq!(r.opponent().portrait, "luoyi_angel");
        r.relics.push(Relic::Phoenix);
        assert_eq!(r.side().revives, 1);
        r.revived = true;
        assert_eq!(r.side().revives, 0);
        for f in RUN_FLOORS {
            assert!(bot::find(f).is_some(), "{f}");
        }
    }

    #[test]
    fn every_fighter_is_a_shadow_and_round_trips() {
        for f in Fighter::ALL {
            assert_eq!(Fighter::from_id(f.id()), Some(f));
            assert_eq!(Fighter::of(&f.profile()), f);
            assert_eq!(Fighter::from_index(f.index()), f);
        }
        assert_eq!(Fighter::of(&bot::find("deon_nightmare").unwrap()), Fighter::Deon);
        assert_eq!(Fighter::of(&bot::find("luoyi_extreme").unwrap()), Fighter::Luoyi);
    }
}

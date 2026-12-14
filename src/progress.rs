//! Player progression: XP and level from play, a record per shadow, and the skin
//! unlocks they earn. Pure logic (no drawing, no storage; see `save` for that).

use std::collections::{BTreeMap, BTreeSet};

use crate::skins::{Item, Skin, Unlock};

/// Highest reachable level.
pub const MAX_LEVEL: u32 = 99;
/// Runs shorter than this many pieces earn nothing (no farming instant top-outs).
const MIN_PIECES: u32 = 5;

/// XP needed to go from `level` to the next.
pub fn xp_for_level(level: u32) -> u32 {
    100 + 50 * level.saturating_sub(1)
}

/// Level for a total XP, plus the XP into that level and the XP the level needs.
pub fn level_of(xp: u32) -> (u32, u32, u32) {
    let (mut level, mut left) = (1, xp);
    while level < MAX_LEVEL && left >= xp_for_level(level) {
        left -= xp_for_level(level);
        level += 1;
    }
    (level, left, xp_for_level(level))
}

/// Your history against one shadow.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ShadowRecord {
    pub wins: u32,
    pub losses: u32,
    /// Fastest win, seconds.
    pub best_time: Option<f32>,
    /// Your best APM / PPS in any match against them.
    pub best_apm: Option<f32>,
    pub best_pps: Option<f32>,
}

/// What a finished run was.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RunKind {
    Classic { score: u64 },
    Battler { defeated: u32 },
    /// `shadow` is the index into `bot::SHADOWS`; `time` the match length.
    Shadow { shadow: usize, won: bool, time: f32 },
    /// An online 1v1 against another player.
    Online { won: bool },
    /// A party free-for-all: where we finished out of how many.
    Party { place: u32, players: u32 },
    /// A Chaos match (offline or online) against a shadow of `tier`.
    Chaos { won: bool, tier: u32 },
}

/// The numbers of a finished run that progression cares about.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Run {
    pub kind: RunKind,
    pub lines: u32,
    pub attack: u32,
    pub pieces: u32,
    pub apm: Option<f32>,
    pub pps: Option<f32>,
}

/// What a run earned, for the results screen.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reward {
    pub xp: u32,
    pub level_before: u32,
    pub level: u32,
    /// XP into the level reached / XP that level needs.
    pub into: u32,
    pub need: u32,
    pub unlocks: Vec<Item>,
    /// New records worth calling out ("best score", "fastest win", ...).
    pub records: Vec<&'static str>,
}

impl Reward {
    pub fn leveled_up(&self) -> bool {
        self.level > self.level_before
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Progress {
    pub xp: u32,
    pub classic_best: u64,
    /// Most monsters defeated in one Battler run.
    pub battle_best: u32,
    /// Keyed by the shadow's portrait key (stable across renames).
    pub records: BTreeMap<String, ShadowRecord>,
    pub skin: Skin,
    /// Handling, effects, audio and keys (the settings screen).
    pub settings: crate::settings::Settings,
    /// Campaign stars per stage id (0-3; a stage with none isn't cleared).
    pub campaign: BTreeMap<String, u8>,
    /// Chaos: the fighter picked (id), the fighters whose shadows have been beaten in
    /// Chaos, the most Run floors cleared, and how many Runs were started.
    pub chaos_fighter: String,
    pub chaos_beaten: BTreeSet<String>,
    pub chaos_best: u32,
    pub chaos_runs: u32,
}

/// XP a run is worth, before any first-win bonus.
fn run_xp(run: &Run) -> u32 {
    if run.pieces < MIN_PIECES {
        return 0;
    }
    let base = run.lines * 2 + run.attack * 3;
    let mode = match run.kind {
        RunKind::Classic { score } => (score / 1000).min(200) as u32,
        RunKind::Battler { defeated } => defeated * 25,
        RunKind::Shadow { shadow, won: true, .. } => 60 + 40 * crate::bot::SHADOWS.get(shadow).map_or(0, |p| p.tier),
        RunKind::Shadow { won: false, .. } => 10,
        RunKind::Online { won: true } => 120,
        RunKind::Online { won: false } => 20,
        RunKind::Chaos { won: true, tier } => 60 + 30 * tier,
        RunKind::Chaos { won: false, .. } => 10,
        // 150 for the win, down to 20 for last, by how many we outlasted.
        RunKind::Party { place, players } => {
            let beaten = players.saturating_sub(place.max(1)) as f32 / players.saturating_sub(1).max(1) as f32;
            if place == 1 { 150 } else { 20 + (100.0 * beaten) as u32 }
        }
    };
    base + mode
}

/// Bonus for beating a shadow for the first time.
const FIRST_WIN_XP: u32 = 100;

fn better(new: Option<f32>, old: Option<f32>, higher: bool) -> bool {
    match (new, old) {
        (Some(n), Some(o)) => if higher { n > o } else { n < o },
        (Some(_), None) => true,
        _ => false,
    }
}

impl Progress {
    pub fn level(&self) -> u32 {
        level_of(self.xp).0
    }

    pub fn record(&self, shadow_key: &str) -> ShadowRecord {
        self.records.get(shadow_key).copied().unwrap_or_default()
    }

    pub fn unlocked(&self, item: Item) -> bool {
        match item.unlock() {
            Unlock::Free => true,
            Unlock::Level(n) => self.level() >= n,
            Unlock::Beat(key) => self.record(key).wins > 0,
        }
    }

    /// A shadow can be fought: it has no lock, or the shadow before it has been beaten.
    pub fn shadow_unlocked(&self, p: &crate::bot::Profile) -> bool {
        p.unlock.is_none_or(|key| self.record(key).wins > 0)
    }

    /// Chaos: a fighter can be played if they're a starter, or their shadow has been
    /// beaten (in Chaos, or anywhere else).
    pub fn fighter_unlocked(&self, f: crate::chaos::Fighter) -> bool {
        f.starter() || self.chaos_beaten.contains(f.id()) || self.record(f.id()).wins > 0
    }

    /// Chaos: the fighter last picked (if still open), else the first.
    pub fn chaos_fighter(&self) -> crate::chaos::Fighter {
        crate::chaos::Fighter::from_id(&self.chaos_fighter).filter(|&f| self.fighter_unlocked(f)).unwrap_or(crate::chaos::Fighter::Jianjie)
    }

    /// Stars earned on campaign stage `i` (0 if never cleared).
    pub fn stage_stars(&self, i: usize) -> u8 {
        crate::campaign::STAGES.get(i).and_then(|s| self.campaign.get(s.id)).copied().unwrap_or(0)
    }

    /// A campaign stage can be played: it's the first, or the one before it is cleared.
    /// (The tutorial is optional: it never locks the stage after it.)
    pub fn stage_open(&self, i: usize) -> bool {
        let stages = &crate::campaign::STAGES;
        i == 0 || self.stage_stars(i - 1) > 0 || self.stage_stars(i) > 0 || stages.get(i - 1).is_some_and(|s| s.training())
    }

    /// Books stars on campaign stage `i`, keeping the best. Returns whether it was the
    /// stage's first clear.
    pub fn book_stars(&mut self, i: usize, stars: u8) -> bool {
        let Some(stage) = crate::campaign::STAGES.get(i) else {
            return false;
        };
        let best = self.campaign.entry(stage.id.to_owned()).or_insert(0);
        let first = *best == 0 && stars > 0;
        *best = (*best).max(stars.min(3));
        first
    }

    /// Total campaign stars.
    pub fn total_stars(&self) -> u32 {
        (0..crate::campaign::STAGES.len()).map(|i| self.stage_stars(i) as u32).sum()
    }

    fn unlocked_items(&self) -> Vec<Item> {
        Item::all().filter(|&i| self.unlocked(i)).collect()
    }

    /// Joins two saves of the same player (this browser's and the cloud's, or a guest's
    /// and the account they signed in to): the most XP, the best of every record, and the
    /// skin and settings of whichever has played more (this one on a tie). Never loses
    /// progress; wins and losses take the larger count rather than adding, so merging the
    /// same save twice changes nothing.
    pub fn merge(&self, other: &Progress) -> Progress {
        let lead = if other.xp > self.xp { other } else { self };
        let mut records = self.records.clone();
        for (key, theirs) in &other.records {
            let r = records.entry(key.clone()).or_default();
            r.wins = r.wins.max(theirs.wins);
            r.losses = r.losses.max(theirs.losses);
            for (mine, theirs, higher) in [(&mut r.best_time, theirs.best_time, false), (&mut r.best_apm, theirs.best_apm, true), (&mut r.best_pps, theirs.best_pps, true)] {
                if better(theirs, *mine, higher) {
                    *mine = theirs;
                }
            }
        }
        let mut campaign = self.campaign.clone();
        for (id, &stars) in &other.campaign {
            let mine = campaign.entry(id.clone()).or_insert(0);
            *mine = (*mine).max(stars);
        }
        let mut merged = Progress {
            xp: self.xp.max(other.xp),
            classic_best: self.classic_best.max(other.classic_best),
            battle_best: self.battle_best.max(other.battle_best),
            records,
            skin: lead.skin,
            settings: lead.settings.clone(),
            campaign,
            chaos_fighter: lead.chaos_fighter.clone(),
            chaos_beaten: self.chaos_beaten.union(&other.chaos_beaten).cloned().collect(),
            chaos_best: self.chaos_best.max(other.chaos_best),
            chaos_runs: self.chaos_runs.max(other.chaos_runs),
        };
        merged.sanitize();
        merged
    }

    /// Takes off anything equipped that isn't unlocked (e.g. an edited save).
    pub fn sanitize(&mut self) {
        let d = Skin::default();
        let s = self.skin;
        for (item, fallback) in [
            (Item::Style(s.style), Item::Style(d.style)),
            (Item::Theme(s.theme), Item::Theme(d.theme)),
            (Item::Palette(s.palette), Item::Palette(d.palette)),
        ] {
            if !self.unlocked(item) {
                self.skin = fallback.apply(self.skin);
            }
        }
    }

    /// Equips `item` if it's unlocked. Returns whether it was.
    pub fn equip(&mut self, item: Item) -> bool {
        let ok = self.unlocked(item);
        if ok {
            self.skin = item.apply(self.skin);
        }
        ok
    }

    /// Books a finished run. `shadow_key` is the portrait key of the shadow faced (Shadow runs).
    pub fn finish(&mut self, run: &Run, shadow_key: Option<&str>) -> Reward {
        let before_items = self.unlocked_items();
        let level_before = self.level();
        let mut xp = run_xp(run);
        let mut records = Vec::new();
        match run.kind {
            RunKind::Classic { score } => {
                if score > self.classic_best && score > 0 {
                    if self.classic_best > 0 {
                        records.push("NEW BEST SCORE");
                    }
                    self.classic_best = score;
                }
            }
            RunKind::Battler { defeated } => {
                if defeated > self.battle_best {
                    if self.battle_best > 0 {
                        records.push("MOST MONSTERS YET");
                    }
                    self.battle_best = defeated;
                }
            }
            // Online results only earn XP (no per-player records yet).
            RunKind::Online { .. } | RunKind::Party { .. } | RunKind::Chaos { .. } => {}
            RunKind::Shadow { won, time, .. } => {
                let key = shadow_key.unwrap_or("unknown").to_owned();
                let r = self.records.entry(key).or_default();
                if won {
                    if r.wins == 0 {
                        xp += FIRST_WIN_XP;
                        records.push("FIRST WIN");
                    } else if better(Some(time), r.best_time, false) {
                        records.push("FASTEST WIN");
                    }
                    r.wins += 1;
                    if better(Some(time), r.best_time, false) {
                        r.best_time = Some(time);
                    }
                } else {
                    r.losses += 1;
                }
                // Rates only count from real matches.
                if run.pieces >= MIN_PIECES {
                    if better(run.apm, r.best_apm, true) {
                        r.best_apm = run.apm;
                    }
                    if better(run.pps, r.best_pps, true) {
                        r.best_pps = run.pps;
                    }
                }
            }
        }
        self.xp = self.xp.saturating_add(xp);
        let (level, into, need) = level_of(self.xp);
        let unlocks = self.unlocked_items().into_iter().filter(|i| !before_items.contains(i)).collect();
        Reward { xp, level_before, level, into, need, unlocks, records }
    }
}

/// How to unlock `item`, for a locked item's description.
pub fn unlock_hint(item: Item) -> String {
    match item.unlock() {
        Unlock::Free => "free".to_owned(),
        Unlock::Level(n) => format!("reach level {n}"),
        Unlock::Beat(key) => {
            let name = crate::bot::SHADOWS.iter().find(|p| p.portrait == key).map_or(key, |p| p.name);
            format!("beat {name}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skins::{BlockStyle, BoardTheme, Palette};

    fn run(kind: RunKind) -> Run {
        Run { kind, lines: 10, attack: 4, pieces: 30, apm: Some(20.0), pps: Some(1.0) }
    }

    #[test]
    fn beating_terrynator_opens_his_nightmare() {
        let nightmare = crate::bot::SHADOWS.iter().find(|p| p.portrait == "terrynator_nightmare").unwrap();
        let terry = crate::bot::SHADOWS.iter().position(|p| p.portrait == "terrynator").unwrap();
        let mut p = Progress::default();
        assert!(!p.shadow_unlocked(nightmare));
        assert!(p.shadow_unlocked(&crate::bot::SHADOWS[terry]));
        p.finish(&run(RunKind::Shadow { shadow: terry, won: false, time: 60.0 }), Some("terrynator"));
        assert!(!p.shadow_unlocked(nightmare), "a loss doesn't open it");
        p.finish(&run(RunKind::Shadow { shadow: terry, won: true, time: 90.0 }), Some("terrynator"));
        assert!(p.shadow_unlocked(nightmare));
    }

    #[test]
    fn chaos_fighters_open_by_beating_their_shadow() {
        use crate::chaos::Fighter;
        let mut p = Progress::default();
        assert!(p.fighter_unlocked(Fighter::Jianjie) && p.fighter_unlocked(Fighter::Zhuang));
        assert!(!p.fighter_unlocked(Fighter::Deon));
        p.chaos_fighter = "deon".to_owned();
        assert_eq!(p.chaos_fighter(), Fighter::Jianjie, "a locked pick falls back");
        p.chaos_beaten.insert("deon".to_owned());
        assert!(p.fighter_unlocked(Fighter::Deon));
        assert_eq!(p.chaos_fighter(), Fighter::Deon);
        // A shadow win anywhere counts too.
        p.records.insert("terrynator".to_owned(), ShadowRecord { wins: 1, ..Default::default() });
        assert!(p.fighter_unlocked(Fighter::Terry));
        let merged = Progress::default().merge(&p);
        assert!(merged.chaos_beaten.contains("deon"));
        let win = p.finish(&run(RunKind::Chaos { won: true, tier: 2 }), None);
        let loss = p.finish(&run(RunKind::Chaos { won: false, tier: 2 }), None);
        assert!(win.xp > loss.xp);
    }

    #[test]
    fn levels_follow_the_curve() {
        assert_eq!(level_of(0), (1, 0, 100));
        assert_eq!(level_of(99), (1, 99, 100));
        assert_eq!(level_of(100), (2, 0, 150));
        assert_eq!(level_of(250), (3, 0, 200));
        assert_eq!(level_of(u32::MAX).0, MAX_LEVEL);
    }

    #[test]
    fn xp_comes_from_lines_attack_and_the_mode() {
        let mut p = Progress::default();
        let r = p.finish(&run(RunKind::Classic { score: 5000 }), None);
        assert_eq!(r.xp, 10 * 2 + 4 * 3 + 5);
        let r = p.finish(&run(RunKind::Battler { defeated: 2 }), None);
        assert_eq!(r.xp, 32 + 50);
        // A loss is worth a little; a first win a lot more.
        let loss = p.finish(&run(RunKind::Shadow { shadow: 0, won: false, time: 60.0 }), Some("jianjie"));
        assert_eq!(loss.xp, 32 + 10);
        let win = p.finish(&run(RunKind::Shadow { shadow: 0, won: true, time: 60.0 }), Some("jianjie"));
        assert_eq!(win.xp, 32 + 60 + FIRST_WIN_XP);
        let again = p.finish(&run(RunKind::Shadow { shadow: 0, won: true, time: 50.0 }), Some("jianjie"));
        assert_eq!(again.xp, 32 + 60);
        assert_eq!(again.records, vec!["FASTEST WIN"]);
    }

    #[test]
    fn instant_top_outs_earn_nothing() {
        let mut p = Progress::default();
        let r = p.finish(&Run { pieces: 2, ..run(RunKind::Classic { score: 0 }) }, None);
        assert_eq!(r.xp, 0);
        assert_eq!(p.xp, 0);
    }

    #[test]
    fn shadow_records_track_wins_losses_and_bests() {
        let mut p = Progress::default();
        p.finish(&run(RunKind::Shadow { shadow: 5, won: false, time: 90.0 }), Some("deon"));
        p.finish(&Run { apm: Some(35.0), pps: Some(0.8), ..run(RunKind::Shadow { shadow: 5, won: true, time: 80.0 }) }, Some("deon"));
        p.finish(&Run { apm: Some(30.0), pps: Some(1.4), ..run(RunKind::Shadow { shadow: 5, won: true, time: 100.0 }) }, Some("deon"));
        let r = p.record("deon");
        assert_eq!((r.wins, r.losses), (2, 1));
        assert_eq!(r.best_time, Some(80.0));
        assert_eq!(r.best_apm, Some(35.0));
        assert_eq!(r.best_pps, Some(1.4));
        assert_eq!(p.record("luoyi"), ShadowRecord::default());
    }

    #[test]
    fn beating_a_shadow_unlocks_its_skin_once() {
        let mut p = Progress::default();
        assert!(!p.unlocked(Item::Style(BlockStyle::Deon)));
        let r = p.finish(&run(RunKind::Shadow { shadow: 5, won: true, time: 80.0 }), Some("deon"));
        assert!(r.unlocks.contains(&Item::Style(BlockStyle::Deon)));
        assert!(p.unlocked(Item::Style(BlockStyle::Deon)));
        let r = p.finish(&run(RunKind::Shadow { shadow: 5, won: true, time: 70.0 }), Some("deon"));
        assert!(!r.unlocks.contains(&Item::Style(BlockStyle::Deon)));
    }

    #[test]
    fn levelling_up_unlocks_level_items() {
        let mut p = Progress { xp: 99, ..Default::default() };
        let r = p.finish(&run(RunKind::Classic { score: 0 }), None);
        assert!(r.leveled_up());
        assert_eq!(r.unlocks, vec![Item::Style(BlockStyle::Flat)]);
    }

    #[test]
    fn locked_items_cannot_be_equipped_and_are_taken_off() {
        let mut p = Progress::default();
        assert!(!p.equip(Item::Theme(BoardTheme::Inferno)));
        assert!(p.equip(Item::Palette(Palette::Contrast)));
        assert_eq!(p.skin.palette, Palette::Contrast);
        p.skin.style = BlockStyle::Neon;
        p.sanitize();
        assert_eq!(p.skin.style, BlockStyle::Classic);
        assert_eq!(p.skin.palette, Palette::Contrast);
    }

    #[test]
    fn merging_keeps_the_best_of_both() {
        let mut a = Progress { xp: 900, classic_best: 5000, battle_best: 2, ..Default::default() };
        a.records.insert("deon".into(), ShadowRecord { wins: 3, losses: 1, best_time: Some(80.0), best_apm: Some(30.0), best_pps: None });
        let mut b = Progress { xp: 400, classic_best: 7000, battle_best: 1, ..Default::default() };
        b.records.insert("deon".into(), ShadowRecord { wins: 1, losses: 4, best_time: Some(60.0), best_apm: Some(20.0), best_pps: Some(1.5) });
        b.records.insert("luoyi".into(), ShadowRecord { wins: 2, ..Default::default() });
        let m = a.merge(&b);
        assert_eq!((m.xp, m.classic_best, m.battle_best), (900, 7000, 2));
        assert_eq!(m.record("deon"), ShadowRecord { wins: 3, losses: 4, best_time: Some(60.0), best_apm: Some(30.0), best_pps: Some(1.5) });
        assert_eq!(m.record("luoyi").wins, 2);
        assert_eq!(m.merge(&b), m);
        assert_eq!(b.merge(&a), m);
        assert_eq!(Progress::default().merge(&a), a);
    }

    #[test]
    fn merging_takes_the_skin_of_the_bigger_save() {
        let mut a = Progress { xp: 50_000, ..Default::default() };
        let item = Item::all().find(|&i| matches!(i.unlock(), Unlock::Level(n) if n > 1)).expect("a level unlock");
        assert!(a.equip(item));
        let fresh = Progress::default();
        assert_eq!(fresh.merge(&a).skin, a.skin);
        assert_eq!(a.merge(&fresh).skin, a.skin);
    }

    #[test]
    fn hints_name_the_shadow() {
        assert_eq!(unlock_hint(Item::Theme(BoardTheme::Inferno)), "beat DEON NIGHTMARE");
        assert_eq!(unlock_hint(Item::Style(BlockStyle::Neon)), "reach level 15");
    }
}

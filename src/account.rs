//! The player's account: in the browser, Supabase Auth through a small JS plugin
//! (web/auth.js), which also syncs the save to the cloud and talks to the leaderboards;
//! natively, nobody is signed in (local saves only).
//!
//! Everyone online is a user: a guest is an anonymous one. Guests sync their save but never
//! rank; members (an email, then a username) appear on the leaderboards.

/// Who's playing, as far as the account goes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct User {
    pub id: String,
    pub guest: bool,
    /// Empty until a member picks one (guests have none).
    pub username: String,
}

impl User {
    /// The name to show: the username, or a guest label from the id.
    pub fn display_name(&self) -> String {
        if !self.username.is_empty() {
            return self.username.clone();
        }
        guest_name(&self.id)
    }

    /// Can this player's runs go on the leaderboards?
    pub fn ranked(&self) -> bool {
        !self.guest && !self.username.is_empty()
    }
}

/// "GUEST 1A2B" from a user id (stable for that guest).
pub fn guest_name(id: &str) -> String {
    let tag: String = id.chars().filter(char::is_ascii_alphanumeric).take(4).collect::<String>().to_uppercase();
    if tag.is_empty() { "GUEST".to_owned() } else { format!("GUEST {tag}") }
}

/// A leaderboard, as fetched.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Board {
    pub mode: Mode,
    /// Our place (members with an entry only).
    pub mine: Option<u32>,
    pub rows: Vec<Row>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub place: u32,
    pub name: String,
    pub value: u64,
    pub lines: u32,
    pub pieces: u32,
    pub secs: f32,
}

/// The leaderboards there are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Classic,
    Battler,
}

#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
impl Mode {
    pub const ALL: [Mode; 2] = [Mode::Classic, Mode::Battler];

    pub fn id(self) -> &'static str {
        match self {
            Mode::Classic => "classic",
            Mode::Battler => "battler",
        }
    }

    fn from_id(id: &str) -> Option<Mode> {
        Mode::ALL.into_iter().find(|m| m.id() == id)
    }
}

/// Something the account side has for the game.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub enum Event {
    /// The signed-in user's cloud save (empty: they have none yet). Once per user.
    Cloud(String),
    /// A run went in: a new personal best, or not; `Err` says why it was refused.
    Score(Result<bool, String>),
    Board(Board),
}

/// Reads an event line from the plugin (see web/auth.js).
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub fn parse_event(text: &str) -> Option<Event> {
    let (kind, rest) = text.split_once('\n').unwrap_or((text, ""));
    match kind {
        "cloud" => Some(Event::Cloud(rest.to_owned())),
        "score" => {
            let (code, msg) = rest.split_once('\n').unwrap_or((rest, ""));
            Some(Event::Score(match code {
                "1" => Ok(true),
                "0" => Ok(false),
                _ => Err(msg.to_owned()),
            }))
        }
        "board" => {
            let mut lines = rest.lines();
            let mode = Mode::from_id(lines.next()?)?;
            let mine = lines.next()?.parse().ok();
            let rows = lines
                .filter_map(|l| {
                    let f: Vec<&str> = l.split('|').collect();
                    let [place, name, value, lines, pieces, secs] = f[..] else {
                        return None;
                    };
                    Some(Row { place: place.parse().ok()?, name: name.to_owned(), value: value.parse().ok()?, lines: lines.parse().ok()?, pieces: pieces.parse().ok()?, secs: secs.parse().ok()? })
                })
                .collect();
            Some(Event::Board(Board { mode, mine, rows }))
        }
        _ => None,
    }
}

/// Reads the plugin's user line: id, guest flag, username, email.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub fn parse_user(text: &str) -> Option<User> {
    let mut f = text.split('\n');
    let id = f.next().filter(|s| !s.is_empty())?.to_owned();
    let guest = f.next() != Some("0");
    let username = f.next().unwrap_or("").to_owned();
    Some(User { id, guest, username })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub enum Status {
    Starting,
    Ready,
    Offline,
    /// No project configured, or a native build.
    Unavailable,
}

#[cfg(target_arch = "wasm32")]
mod imp {
    use super::{Event, Mode, Status, User};

    unsafe extern "C" {
        fn bb_auth_status() -> i32;
        fn bb_auth_version() -> i32;
        fn bb_auth_info() -> i32;
        fn bb_auth_poll() -> i32;
        fn bb_auth_take(ptr: *mut u8);
        fn bb_auth_open();
        fn bb_auth_panel_open() -> i32;
        fn bb_auth_save(ptr: *const u8, len: u32);
        fn bb_auth_submit(ptr: *const u8, len: u32, value: f64, lines: u32, pieces: u32, secs: f64);
        fn bb_auth_board(ptr: *const u8, len: u32);
    }

    fn take(n: i32) -> Option<String> {
        if n < 0 {
            return None;
        }
        let mut buf = vec![0u8; n as usize];
        unsafe { bb_auth_take(buf.as_mut_ptr()) };
        String::from_utf8(buf).ok()
    }

    pub fn status() -> Status {
        match unsafe { bb_auth_status() } {
            0 => Status::Starting,
            1 => Status::Ready,
            4 => Status::Unavailable,
            _ => Status::Offline,
        }
    }
    pub fn version() -> i32 {
        unsafe { bb_auth_version() }
    }
    pub fn user() -> Option<User> {
        super::parse_user(&take(unsafe { bb_auth_info() })?)
    }
    pub fn poll() -> Option<Event> {
        loop {
            let text = take(unsafe { bb_auth_poll() })?;
            if let Some(e) = super::parse_event(&text) {
                return Some(e);
            }
        }
    }
    pub fn open_panel() {
        unsafe { bb_auth_open() }
    }
    pub fn panel_open() -> bool {
        unsafe { bb_auth_panel_open() == 1 }
    }
    pub fn push_save(text: &str) {
        unsafe { bb_auth_save(text.as_ptr(), text.len() as u32) }
    }
    pub fn submit(mode: Mode, value: u64, lines: u32, pieces: u32, secs: f32) {
        let id = mode.id();
        unsafe { bb_auth_submit(id.as_ptr(), id.len() as u32, value as f64, lines, pieces, secs as f64) }
    }
    pub fn request_board(mode: Mode) {
        let id = mode.id();
        unsafe { bb_auth_board(id.as_ptr(), id.len() as u32) }
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod imp {
    use super::{Event, Mode, Status, User};

    pub fn status() -> Status {
        Status::Unavailable
    }
    pub fn version() -> i32 {
        0
    }
    pub fn user() -> Option<User> {
        None
    }
    pub fn poll() -> Option<Event> {
        None
    }
    pub fn open_panel() {}
    pub fn panel_open() -> bool {
        false
    }
    pub fn push_save(_text: &str) {}
    pub fn submit(_mode: Mode, _value: u64, _lines: u32, _pieces: u32, _secs: f32) {}
    pub fn request_board(_mode: Mode) {}
}

pub use imp::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn users_read_from_the_plugin_line() {
        let u = parse_user("abc-123\n0\nAna_1\nana@example.com").unwrap();
        assert_eq!(u, User { id: "abc-123".into(), guest: false, username: "Ana_1".into() });
        assert!(u.ranked());
        assert_eq!(u.display_name(), "Ana_1");
        let g = parse_user("9f3e-77\n1\n\n").unwrap();
        assert!(g.guest && !g.ranked());
        assert_eq!(g.display_name(), "GUEST 9F3E");
        assert_eq!(parse_user(""), None);
    }

    #[test]
    fn members_without_a_username_do_not_rank() {
        let u = parse_user("abc\n0\n\nx@y.z").unwrap();
        assert!(!u.ranked());
        assert_eq!(u.display_name(), "GUEST ABC");
    }

    #[test]
    fn events_parse() {
        assert_eq!(parse_event("cloud\nblock-brawl-save 1\nxp=5"), Some(Event::Cloud("block-brawl-save 1\nxp=5".into())));
        assert_eq!(parse_event("cloud\n"), Some(Event::Cloud(String::new())));
        assert_eq!(parse_event("score\n1\n"), Some(Event::Score(Ok(true))));
        assert_eq!(parse_event("score\n-1\nimplausible run"), Some(Event::Score(Err("implausible run".into()))));
        let Some(Event::Board(b)) = parse_event("board\nbattler\n3\n1|Ana_1|12|40|300|180.5\nbad row\n2|Bo|9|30|200|150") else {
            panic!("no board");
        };
        assert_eq!((b.mode, b.mine, b.rows.len()), (Mode::Battler, Some(3), 2));
        assert_eq!(b.rows[0], Row { place: 1, name: "Ana_1".into(), value: 12, lines: 40, pieces: 300, secs: 180.5 });
        let Some(Event::Board(b)) = parse_event("board\nclassic\n-") else {
            panic!("no board");
        };
        assert_eq!((b.mine, b.rows.len()), (None, 0));
        assert_eq!(parse_event("board\nsprint\n-"), None);
        assert_eq!(parse_event("nonsense"), None);
    }
}

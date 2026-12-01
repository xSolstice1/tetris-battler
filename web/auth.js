// Accounts (see src/account.rs and supabase/migrations): one Supabase client for the page
// (net.js reuses it), the signed-in user, cloud saves, leaderboards, and the account panel
// (an HTML overlay: real inputs, so password managers, paste and phone keyboards work).
//
// Everyone has a user: a guest is an anonymous user, signed in on the first visit. Creating
// an account (username, email, password; the email confirms by link) makes a new member;
// once they sign in, this browser's progress is merged into theirs, so a guest's progress
// comes along. Members sign in with their username or their email, and a password.
//
// The game polls: bb_auth_version() changes whenever the user does; bb_auth_poll() hands
// over events one at a time (read with bb_auth_take):
//   "cloud\n<save text>"                 the user's cloud save (empty: none yet), once per user
//   "score\n<1 best | 0 not | -1 err>\n<message>"
//   "board\n<mode>\n<my place or ->\n<place|username|value|lines|pieces|secs>..."
(function () {
  const cfg = window.BB_NET || {};
  // 0 starting, 1 ready, 2 offline / error, 4 not configured
  let status = 0, version = 0, user = null, username = "", events = [], out = new Uint8Array(0);
  let pulledFor = null, pendingSave = null, saveTimer = 0;
  let panelOpen = false;

  const client = cfg.url && cfg.anonKey && window.supabase
    ? window.supabase.createClient(cfg.url, cfg.anonKey, {
        auth: { persistSession: true, autoRefreshToken: true, detectSessionInUrl: true },
        realtime: { params: { eventsPerSecond: 20 } },
      })
    : null;
  window.BB_SUPA = client;
  window.BB_USER_ID = () => (user ? user.id : "");
  if (!client) status = 4;

  const isGuest = () => !user || !!user.is_anonymous;
  // (Only the home view shows live state; re-rendering a form would wipe what was typed.)
  const changed = () => { version++; if (view === "home") render(); };
  const back = () => location.origin + location.pathname;

  async function loadProfile() {
    username = "";
    if (!user || isGuest()) return;
    const { data, error } = await client.from("profiles").select("username").eq("id", user.id).maybeSingle();
    if (error) console.warn("profile", error);
    username = (data && data.username) || "";
  }

  async function pullSave() {
    if (!user || pulledFor === user.id) return;
    const id = user.id;
    const { data, error } = await client.from("saves").select("body").eq("user_id", id).maybeSingle();
    if (error) { console.warn("cloud save", error); return; }
    if (!user || user.id !== id) return;
    pulledFor = id;
    events.push("cloud\n" + ((data && data.body) || ""));
  }

  async function flushSave() {
    saveTimer = 0;
    if (!user || pulledFor !== user.id || pendingSave === null) return;
    const body = pendingSave;
    pendingSave = null;
    const { error } = await client.from("saves").upsert({ user_id: user.id, body, updated_at: new Date().toISOString() });
    if (error) console.warn("cloud save", error);
  }

  async function onUser(next) {
    const before = user && user.id;
    user = next;
    if (!user) { username = ""; status = 1; changed(); return; }
    if (before !== user.id) pulledFor = null;
    await loadProfile();
    status = 1;
    changed();
    await pullSave();
    // A member without a username (their name was taken while they confirmed) picks one.
    if (!isGuest() && !username && !panelOpen) openPanel("username");
  }

  async function start() {
    if (!client) return;
    client.auth.onAuthStateChange((event, session) => {
      if (event === "PASSWORD_RECOVERY") openPanel("newpass");
      // Defer: calling the client inside this callback can deadlock it.
      setTimeout(() => onUser(session ? session.user : null), 0);
    });
    try {
      const { data } = await client.auth.getSession();
      if (!data.session) {
        const { error } = await client.auth.signInAnonymously();
        if (error) throw error;
      }
    } catch (e) {
      console.warn("auth", e);
      status = 2;
      changed();
    }
  }

  // ---- Account panel ----------------------------------------------------------------

  let panel, view = "home", note = "", busy = false;

  function el(tag, attrs, ...kids) {
    const e = document.createElement(tag);
    for (const k in attrs || {}) {
      if (k === "on") for (const ev in attrs.on) e.addEventListener(ev, attrs.on[ev]);
      else e.setAttribute(k, attrs[k]);
    }
    for (const kid of kids) if (kid != null) e.append(kid);
    return e;
  }

  function field(name, type, label, auto) {
    return el("label", {}, label, el("input", { name, type, autocomplete: auto, required: "", spellcheck: "false" }));
  }

  function act(fn) {
    return async (ev) => {
      ev.preventDefault();
      if (busy) return;
      busy = true; note = ""; render();
      const form = ev.target.closest("form");
      const v = form ? Object.fromEntries(new FormData(form)) : {};
      try { note = (await fn(v)) || ""; } catch (e) { note = (e && e.message) || String(e); }
      busy = false; render();
    };
  }

  const go = (to) => (ev) => { ev.preventDefault(); view = to; note = ""; render(); };
  const check = (r) => { if (r.error) throw r.error; return r.data; };

  const badName = (name) =>
    !/^[A-Za-z0-9_]{3,16}$/.test(name) ? "Usernames are 3 to 16 letters, numbers or _."
      : /^guest/i.test(name) ? "Pick a username that doesn't start with Guest." : "";
  const badPassword = (v) =>
    v.password.length < 8 ? "Use a password of at least 8 characters."
      : v.password !== v.again ? "Those passwords don't match." : "";

  const actions = {
    async signin(v) {
      const login = v.login.trim();
      let email = login;
      // A username: the server says which email it signs in with (only for the right password).
      if (!login.includes("@")) {
        email = check(await client.rpc("login_email", { p_username: login, p_password: v.password }));
        if (!email) return "Wrong username or password.";
      }
      const r = await client.auth.signInWithPassword({ email, password: v.password });
      if (r.error) {
        if (/confirm/i.test(r.error.message)) return "Confirm your email first: check your inbox for the link.";
        if (/invalid login/i.test(r.error.message)) return "Wrong username or password.";
        throw r.error;
      }
      view = "home";
    },
    async create(v) {
      const name = v.username.trim();
      const bad = badName(name) || badPassword(v);
      if (bad) return bad;
      if (!check(await client.rpc("username_available", { p_username: name }))) return "That username is taken.";
      check(await client.auth.signUp({
        email: v.email.trim(),
        password: v.password,
        options: { data: { username: name }, emailRedirectTo: back() },
      }));
      view = "sent";
    },
    async reset(v) {
      check(await client.auth.resetPasswordForEmail(v.email.trim(), { redirectTo: back() }));
      return "Check your email for a link to set a new password.";
    },
    async password(v) {
      const bad = badPassword(v);
      if (bad) return bad;
      check(await client.auth.updateUser({ password: v.password }));
      view = "home";
      return "Password saved.";
    },
    async username(v) {
      const name = v.username.trim();
      const bad = badName(name);
      if (bad) return bad;
      const row = { id: user.id, username: name };
      const r = username
        ? await client.from("profiles").update({ username: name }).eq("id", user.id)
        : await client.from("profiles").insert(row);
      if (r.error) return r.error.code === "23505" ? "That name is taken." : r.error.message;
      username = name;
      view = "home";
      changed();
    },
    async signout() {
      await client.auth.signOut();
      pulledFor = null;
      check(await client.auth.signInAnonymously());
      view = "home";
    },
  };

  function body() {
    const who = !user ? "Offline" : isGuest() ? "Playing as a guest" : username || user.email;
    const views = {
      home: () => isGuest()
        ? [
            el("p", {}, "You're playing as a guest. Your progress is saved to this browser and the cloud, but guests don't appear on the leaderboards."),
            el("button", { class: "primary", on: { click: go("create") } }, "Create account"),
            el("button", { on: { click: go("signin") } }, "Sign in"),
          ]
        : [
            el("p", {}, "Signed in as ", el("b", {}, username || "(no username yet)"), el("br"), el("small", {}, user.email || "")),
            el("button", { on: { click: go("username") } }, username ? "Change username" : "Pick a username"),
            el("button", { on: { click: go("password") } }, "Change password"),
            el("button", { on: { click: act(actions.signout) } }, "Sign out"),
          ],
      signin: () => [
        el("form", { on: { submit: act(actions.signin) } },
          field("login", "text", "Username or email", "username"), field("password", "password", "Password", "current-password"),
          el("button", { class: "primary", type: "submit" }, "Sign in")),
        el("button", { class: "link", on: { click: go("reset") } }, "Forgot password?"),
        el("button", { class: "link", on: { click: go("create") } }, "No account? Create one"),
        el("p", {}, el("small", {}, "Signing in switches to that account: what you've earned here is merged into it.")),
      ],
      create: () => [
        el("form", { on: { submit: act(actions.create) } },
          field("username", "text", "Username", "username"), field("email", "email", "Email", "email"),
          field("password", "password", "Password", "new-password"), field("again", "password", "Confirm password", "new-password"),
          el("button", { class: "primary", type: "submit" }, "Create account")),
        el("p", {}, el("small", {}, "Your email is only used to confirm the account and reset your password. Your level, records and skins come with you.")),
      ],
      sent: () => [
        el("p", {}, "Almost there: we've emailed you a link. Open it to confirm your account, then sign in with your username or email."),
        el("button", { class: "primary", on: { click: go("signin") } }, "Sign in"),
      ],
      reset: () => [
        el("form", { on: { submit: act(actions.reset) } },
          field("email", "email", "Email", "email"), el("button", { class: "primary", type: "submit" }, "Send reset link")),
      ],
      password: () => [
        el("form", { on: { submit: act(actions.password) } },
          field("password", "password", "New password", "new-password"), field("again", "password", "Confirm password", "new-password"),
          el("button", { class: "primary", type: "submit" }, "Save password")),
      ],
      newpass: () => views.password(),
      username: () => [
        el("p", {}, "Your name on the leaderboards and in rooms."),
        el("form", { on: { submit: act(actions.username) } },
          field("username", "text", "Username", "username"), el("button", { class: "primary", type: "submit" }, "Save")),
      ],
    };
    return [
      el("h2", {}, "ACCOUNT"),
      el("div", { class: "who" }, who),
      ...(views[view] || views.home)(),
      note ? el("p", { class: "note" }, note) : null,
      view !== "home" ? el("button", { class: "link", on: { click: go("home") } }, "Back") : null,
      el("button", { class: "close", "aria-label": "Close", on: { click: () => closePanel() } }, "×"),
    ];
  }

  function render() {
    if (!panel || !panelOpen) return;
    // Keep what was typed (an error shouldn't wipe the email), except passwords.
    const typed = [...panel.querySelectorAll("input")].map((i) => [i.closest("form"), i.name, i.type, i.value]);
    const forms = [...panel.querySelectorAll("form")];
    panel.firstChild.replaceChildren(...body().filter((e) => e != null));
    const now = [...panel.querySelectorAll("form")];
    for (const [form, name, type, value] of typed) {
      if (type === "password" || forms.length !== now.length) continue;
      const input = now[forms.indexOf(form)]?.querySelector(`input[name="${name}"]`);
      if (input) input.value = value;
    }
    panel.firstChild.classList.toggle("busy", busy);
    const input = panel.querySelector("input");
    if (input && !panel.contains(document.activeElement)) input.focus();
  }

  function openPanel(to) {
    if (!client) return;
    if (!panel) {
      panel = el("div", { id: "bb-account", role: "dialog", "aria-modal": "true" }, el("div", { class: "card" }));
      panel.addEventListener("keydown", (e) => { e.stopPropagation(); if (e.key === "Escape") closePanel(); });
      panel.addEventListener("keyup", (e) => e.stopPropagation());
      panel.addEventListener("pointerdown", (e) => { if (e.target === panel) closePanel(); });
      document.body.append(panel);
    }
    view = to || "home"; note = ""; panelOpen = true;
    panel.hidden = false;
    render();
  }

  function closePanel() {
    if (!panel) return;
    panelOpen = false;
    panel.hidden = true;
    document.getElementById("glcanvas")?.focus();
  }

  // ---- Game plugin -----------------------------------------------------------------

  const text = (p, l) => new TextDecoder().decode(new Uint8Array(wasm_memory.buffer, p, l));
  const give = (s) => { out = new TextEncoder().encode(s); return out.length; };

  miniquad_add_plugin({
    name: "bb_auth",
    version: 1,
    register_plugin(importObject) {
      const env = importObject.env;
      env.bb_auth_status = () => status;
      env.bb_auth_version = () => version;
      // "<user id>\n<1 guest | 0 member>\n<username>\n<email>"
      env.bb_auth_info = () => give(user ? [user.id, isGuest() ? 1 : 0, username, user.email || ""].join("\n") : "");
      env.bb_auth_poll = () => (events.length ? give(events.shift()) : -1);
      env.bb_auth_take = (p) => { new Uint8Array(wasm_memory.buffer, p, out.length).set(out); out = new Uint8Array(0); };
      env.bb_auth_open = () => openPanel("home");
      env.bb_auth_panel_open = () => (panelOpen ? 1 : 0);
      env.bb_auth_save = (p, l) => {
        if (!client) return;
        pendingSave = text(p, l);
        if (!saveTimer) saveTimer = setTimeout(flushSave, 2000);
      };
      env.bb_auth_submit = (p, l, value, lines, pieces, secs) => {
        if (!client || isGuest() || !username) return;
        const mode = text(p, l);
        client.rpc("submit_score", { p_mode: mode, p_value: value, p_lines: lines, p_pieces: pieces, p_secs: secs }).then(({ data, error }) => {
          if (error) console.warn("score", error);
          events.push("score\n" + (error ? -1 : data ? 1 : 0) + "\n" + (error ? error.message : ""));
        });
      };
      env.bb_auth_board = (p, l) => {
        if (!client) return;
        const mode = text(p, l);
        Promise.all([
          client.rpc("leaderboard", { p_mode: mode, p_limit: 50 }),
          isGuest() ? Promise.resolve({ data: null }) : client.rpc("my_place", { p_mode: mode }),
        ]).then(([board, place]) => {
          if (board.error) { console.warn("leaderboard", board.error); return; }
          const rows = board.data.map((r) => [r.place, r.username, r.value, r.lines, r.pieces, r.secs].join("|"));
          events.push(["board", mode, place.data == null ? "-" : place.data, ...rows].join("\n"));
        });
      };
    },
  });

  addEventListener("pagehide", () => { if (saveTimer) { clearTimeout(saveTimer); flushSave(); } });
  start();
})();

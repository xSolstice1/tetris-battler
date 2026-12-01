// Online play (see src/net.rs): a private Supabase Realtime broadcast channel per room.
// Messages are short text lines; presence tells who's in the room.
//
// Identity comes from the account (auth.js): joining records us in the room on the server
// (join_room), and only room members may use the channel. Presence is keyed by user id,
// and the room roster from the server (room_roster) says which ids really joined and what
// they're called, so the game only counts, and only hears from, verified players.
(function () {
  let client = null, channel = null, room = "", status = 0, members = [], verified = new Map();
  let inbox = [], out = new Uint8Array(0), rosterTimer = 0, joinSeq = 0;
  // status: 0 off, 1 joining, 2 in the room, 3 error, 4 not configured
  const me = () => (window.BB_USER_ID ? window.BB_USER_ID() : "");
  function ensure() {
    client = window.BB_SUPA || null;
    if (!client) { status = 4; return false; }
    return true;
  }
  function leave() {
    joinSeq++;
    clearTimeout(rosterTimer); rosterTimer = 0;
    if (channel && client) client.removeChannel(channel);
    channel = null; status = 0; members = []; inbox = []; verified = new Map(); room = "";
  }
  // Present and confirmed by the server.
  const here = () => members.filter((id) => verified.has(id));
  async function refreshRoster() {
    rosterTimer = 0;
    if (!channel) return;
    const seq = joinSeq;
    const { data, error } = await client.rpc("room_roster", { p_room: room });
    if (seq !== joinSeq) return;
    if (error) { console.warn("bb_net roster", error); return; }
    verified = new Map(data.map((r) => [r.user_id, r.username || ""]));
    // Someone present but not on the roster may just have joined: look again soon.
    if (members.some((id) => !verified.has(id))) rosterTimer = setTimeout(refreshRoster, 1500);
  }
  function rosterSoon() {
    if (!rosterTimer) rosterTimer = setTimeout(refreshRoster, 150);
  }
  async function join(code) {
    const seq = joinSeq;
    room = code;
    status = 1;
    const { error } = await client.rpc("join_room", { p_room: code });
    if (seq !== joinSeq) return;
    if (error) { console.warn("bb_net join_room", error); status = 3; return; }
    await client.realtime.setAuth();
    if (seq !== joinSeq) return;
    channel = client.channel("block-brawl-" + code, {
      config: { private: true, broadcast: { self: false, ack: false }, presence: { key: me() } },
    });
    channel.on("broadcast", { event: "m" }, (m) => {
      const p = m.payload;
      if (!p || typeof p.t !== "string" || typeof p.f !== "string") return;
      if (!verified.has(p.f)) { rosterSoon(); return; }
      inbox.push(p.f + "\n" + p.t);
    });
    channel.on("presence", { event: "sync" }, () => {
      members = Object.keys(channel.presenceState()).sort();
      rosterSoon();
    });
    // The client retries a failed join by itself (Realtime can refuse the first join for a
    // moment, e.g. while it creates its message partitions): only give up after a while.
    const giveUp = setTimeout(() => { if (seq === joinSeq && status !== 2) status = 3; }, 15000);
    channel.subscribe(async (s, err) => {
      console.log("bb_net " + s + (err ? " " + err.message : ""));
      if (seq !== joinSeq) return;
      if (s === "SUBSCRIBED") {
        clearTimeout(giveUp);
        status = 2;
        try { await channel.track({ at: Date.now() }); } catch (e) { console.warn(e); }
        refreshRoster();
      } else if (err && /unauthorized|permission/i.test(err.message || "")) {
        clearTimeout(giveUp);
        status = 3;
      } else if (status === 2) status = 1;
    });
  }
  const text = (p, l) => new TextDecoder().decode(new Uint8Array(wasm_memory.buffer, p, l));
  const give = (s) => { out = new TextEncoder().encode(s); return out.length; };
  miniquad_add_plugin({
    name: "bb_net",
    version: 2,
    register_plugin(importObject) {
      const env = importObject.env;
      env.bb_net_join = function (p, l) {
        const code = text(p, l);
        console.log("bb_net join " + code);
        leave();
        if (!ensure()) return;
        if (!me()) { status = 3; return; }
        join(code);
      };
      env.bb_net_send = function (p, l) {
        if (channel && status === 2) channel.send({ type: "broadcast", event: "m", payload: { t: text(p, l), f: me() } });
      };
      env.bb_net_poll = () => (inbox.length ? give(inbox.shift()) : -1);
      // Our id, and everyone verified present (ids, comma separated): read with bb_net_take.
      env.bb_net_me = () => give(me());
      env.bb_net_roster = () => give(here().join(","));
      // A verified player's username ("" for a guest); -1 when not verified.
      env.bb_net_name = (p, l) => {
        const id = text(p, l);
        return verified.has(id) ? give(verified.get(id)) : -1;
      };
      env.bb_net_take = function (p) {
        new Uint8Array(wasm_memory.buffer, p, out.length).set(out);
        out = new Uint8Array(0);
      };
      env.bb_net_status = () => status;
      env.bb_net_peers = () => here().length;
      // The host (who picks the seed) is whoever sorts first among those present.
      env.bb_net_is_host = () => { const h = here(); return h.length > 0 && h[0] === me() ? 1 : 0; };
      env.bb_net_leave = () => leave();
    },
  });
})();

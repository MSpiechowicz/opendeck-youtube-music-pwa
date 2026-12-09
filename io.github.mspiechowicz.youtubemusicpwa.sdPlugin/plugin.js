// YouTube Music PWA for OpenDeck: play/pause (with cover art and track progress),
// previous, next and playlists keys for the YouTube Music web app installed from a
// Chromium browser. Not installed -> the keys offer the install.
//
// Stream Deck SDK v2 protocol over the local WebSocket; zero dependencies (Node >= 22).

const Y = require("./ytm.js");
const K = require("./kwin.js");
const { renderKey, PRESS_MS } = require("./render.js");
const raster = require("./raster.js");

const args = {};
for (let i = 2; i < process.argv.length; i += 2) args[process.argv[i].replace(/^-+/, "")] = process.argv[i + 1];
const log = (...m) => console.error("[youtubemusicpwa]", ...m);

const PREFIX = "io.github.mspiechowicz.youtubemusicpwa.";
const ACTIONS = ["playpause", "previous", "next", "playlists"];
const TICK_MS = 66;        // while a press animation runs
const POLL_MS = 1000;      // player state
const DEBOUNCE_MS = 350;

// ---------- shared state (one player, one app for all keys) ----------
let player = null;          // last MPRIS state
let playlistsWin = null;    // uuid of a Playlists window we opened next to the music
let polling = null;          // the poll in flight, shared by everyone who asks meanwhile

// After a play/pause press the key flips at once, like YouTube Music's own button;
// Chromium reports the new status about a second later. Until then (or EXPECT_MS),
// polls that still show the old status don't flip the key back.
const EXPECT_MS = 2500;
let expect = null; // { status, until }
function poll() {
  if (!polling) polling = Y.state().catch(() => null).then((s) => {
    if (s && expect) {
      if (s.status === expect.status || Date.now() > expect.until) expect = null;
      else s.status = expect.status;
    }
    player = s; polling = null;
  });
  return polling;
}
function flip(p) {
  const status = p.status === "Playing" ? "Paused" : "Playing";
  if (p.status === "Playing") p.position += (Date.now() - p.at) / 1000; // freeze progress where it is
  p.status = status; p.at = Date.now();
  expect = { status, until: Date.now() + EXPECT_MS };
}
// A fresh read (for presses): a poll already in flight may predate a change.
const freshPoll = () => (polling ? polling.then(poll) : poll());

const artThumbs = new Map();
function art(url) {
  const uri = Y.artData(url);
  if (!uri) return null;
  if (uri.length < 60000) return uri;
  if (!artThumbs.has(url)) { if (artThumbs.size > 10) artThumbs.clear(); artThumbs.set(url, raster.thumbUri(uri, 144) || uri); }
  return artThumbs.get(url);
}

let iconCache = { file: null, uri: null };
function model() {
  const app = Y.findApp();
  if (!app) return { installed: false };
  if (iconCache.file !== app.icon) iconCache = { file: app.icon, uri: Y.appIcon(app) };
  const p = player;
  const m = { installed: true, running: !!(p && (p.loaded || p.canPlay)), appIcon: iconCache.uri, status: "Stopped", title: "" };
  if (p && p.loaded) {
    let pos = p.position;
    if (p.status === "Playing") pos += (Date.now() - p.at) / 1000;
    Object.assign(m, { loaded: true, status: p.status, title: p.title, artist: p.artist, art: art(p.art), canNext: p.canNext, canPrev: p.canPrev, progress: p.length > 0 ? Math.min(1, pos / p.length) : 0 });
  }
  return m;
}

// ---------- actions ----------
async function bringUp(app) {
  const wins = await K.windows(app.wmIds);
  if (!wins.length) { const ok = await Y.launchApp(app); K.focusApp(app.wmIds); return ok; }
  K.focusApp(app.wmIds);
  return true;
}

// Playlists ("smart swap"): Chromium can only open the app at a page in a NEW window.
// - a Playlists window we opened earlier next to the music is still there: focus it
// - nothing is playing: open Playlists and close the old window (still one window)
// - music is playing: open Playlists in a second window, the music keeps going
async function openPlaylists(app) {
  if (!K.available()) return Y.launchAt(app, Y.PLAYLISTS);
  const wins = await K.windows(app.wmIds);
  if (playlistsWin && wins.length > 1 && wins.some((w) => w.uuid === playlistsWin)) { K.focusWindow(playlistsWin); return true; }
  playlistsWin = null;
  const playing = player && player.status === "Playing";
  const before = new Set(wins.map((w) => w.uuid));
  K.focusApp(app.wmIds, { waitMs: 4000, close: playing ? [] : [...before] });
  const ok = await Y.launchAt(app, Y.PLAYLISTS);
  if (ok && playing && wins.length) {
    // remember the new window, so the next press reuses it
    for (let i = 0; i < 12 && !playlistsWin; i++) {
      await new Promise((r) => setTimeout(r, 300));
      const nw = (await K.windows(app.wmIds)).find((w) => !before.has(w.uuid));
      if (nw) playlistsWin = nw.uuid;
    }
  }
  return ok;
}

// Start the key's saved playlist. With nothing loaded there is nothing to lose, so like the
// Playlists swap it opens the app at the playlist and closes the old window. Browsers may
// block autoplay; then, once the song is loaded, we press play over MPRIS ourselves.
async function startPlaylist(app, id) {
  const wins = K.available() ? await K.windows(app.wmIds) : [];
  if (wins.length) K.focusApp(app.wmIds, { waitMs: 5000, close: wins.map((w) => w.uuid) });
  else K.focusApp(app.wmIds, { waitMs: 5000 });
  playlistsWin = null;
  const ok = await Y.launchAt(app, Y.playlistUrl(id));
  if (!ok) return false;
  (async () => {
    for (let i = 0; i < 20; i++) {
      await new Promise((r) => setTimeout(r, 600));
      await freshPoll();
      const p = player;
      if (p && p.loaded && p.status === "Playing") return;
      if (p && p.loaded && (p.canPlay || p.status === "Paused")) { await Y.call(p.player, "Play"); return; }
    }
  })().catch(() => {});
  return true;
}

// After the install page was opened, watch for the app to appear (up to 15 min), then
// say so and redraw the keys right away.
let installWatch = null;
function watchInstall() {
  if (installWatch) return;
  const until = Date.now() + 15 * 60 * 1000;
  installWatch = setInterval(() => {
    const app = Y.findApp(true);
    if (app || Date.now() > until) {
      clearInterval(installWatch); installWatch = null;
      if (app) { Y.notify("YouTube Music is installed", "Your deck keys are ready."); renderAll(true); }
    }
  }, 3000);
}
async function install() {
  const r = await Y.openInstallPage();
  if (r.ok) watchInstall();
  return r;
}

async function act(action, settings = {}) {
  const app = Y.findApp(true);
  if (!app) return (await install()).ok;
  await freshPoll();
  const p = player;
  const loaded = p && (p.loaded || p.canPlay);
  switch (action) {
    case "playpause":
      if (p && p.loaded) {                                       // a song is loaded: toggle it
        const ok = await Y.call(p.player, "PlayPause");
        if (ok) { flip(p); renderAll(); }
        return ok;
      }
      if (settings.playlist) return startPlaylist(app, settings.playlist); // nothing loaded: the saved playlist
      if (loaded) return Y.call(p.player, "PlayPause");
      return bringUp(app); // no playlist saved: just show the app
    case "next":
    case "previous":
      if (p && p.loaded) return Y.call(p.player, action === "next" ? "Next" : "Previous");
      return bringUp(app);
    case "playlists":
      return openPlaylists(app);
  }
  return false;
}

// ---------- per-key state ----------
class Key {
  constructor(context, action, settings = {}) {
    this.context = context;
    this.settings = { playlist: "", playlistName: "", ...settings };
    this.action = action.startsWith(PREFIX) ? action.slice(PREFIX.length) : action;
    this.pressAt = 0;
    this.failed = false;
    this.lastSvg = "";
    this.lastPress = 0;
  }
  anim(now) {
    if (!this.pressAt) return { k: 1 };
    const k = (now - this.pressAt) / PRESS_MS;
    if (k >= 1) { this.pressAt = 0; this.failed = false; return { k: 1 }; }
    return { k, failed: this.failed };
  }
  svg(now = Date.now()) {
    const m = model();
    if (this.action === "playpause" && this.settings.playlist) m.idleLabel = this.settings.playlistName || "Play playlist";
    return renderKey(this.action, m, this.anim(now));
  }
  render(force = false, now = Date.now()) {
    const svg = this.svg(now);
    if (!force && svg === this.lastSvg) return;
    this.lastSvg = svg;
    send({ event: "setImage", context: this.context, payload: { image: "data:image/svg+xml;base64," + Buffer.from(svg).toString("base64"), target: 0, state: 0 } });
  }
  async press(now = Date.now()) {
    if (now - this.lastPress < DEBOUNCE_MS) return;
    this.lastPress = now;
    this.pressAt = now;
    this.failed = false;
    let ok = false;
    try { ok = await act(this.action, this.settings); } catch (e) { log(this.action, e.message); }
    if (!ok) this.failed = true;
    setTimeout(() => poll().then(() => renderAll()), 250); // show the new state quickly
  }
}

// ---------- Stream Deck SDK v2 protocol ----------
let ws = null;
const keys = new Map();
function send(obj) { if (ws && ws.readyState === 1) ws.send(JSON.stringify(obj)); }
function renderAll(force = false) { for (const k of keys.values()) { try { k.render(force); } catch (e) { log("render", e.message); } } }

function status(k) {
  const app = Y.findApp(true);
  return { type: "status", settings: k ? k.settings : {}, installed: !!app, app: app ? { name: app.name, browser: app.exec[0].split("/").pop() } : null,
    playing: player && player.loaded ? { title: player.title, artist: player.artist, status: player.status } : null, kde: K.available() };
}

function handle(msg) {
  const { event, context, payload = {} } = msg;
  const k = keys.get(context);
  switch (event) {
    case "willAppear": {
      const key = new Key(context, msg.action || "", payload.settings || {});
      keys.set(context, key);
      send({ event: "setTitle", context, payload: { title: "", target: 0, state: 0 } });
      key.render(true);
      poll().then(() => key.render());
      break;
    }
    case "didReceiveSettings":
      if (k && payload.settings) { k.settings = { ...k.settings, ...payload.settings }; k.render(true); }
      break;
    case "willDisappear":
      keys.delete(context);
      break;
    case "keyUp":
      if (k) k.press().catch((e) => log("press", e.message));
      break;
    case "sendToPlugin":
      if (!k) break;
      if (payload.type === "playlist") {
        // save (or clear) this key's playlist; it stays until changed
        const raw = String(payload.playlist || "").trim();
        const id = raw ? Y.parsePlaylist(raw) : "";
        if (raw && !id) { send({ event: "sendToPropertyInspector", action: msg.action, context, payload: { type: "playlistSaved", ok: false } }); break; }
        k.settings = { ...k.settings, playlist: id, playlistName: String(payload.playlistName || "").trim().slice(0, 40) };
        send({ event: "setSettings", context, payload: k.settings });
        k.render(true);
        send({ event: "sendToPropertyInspector", action: msg.action, context, payload: { type: "playlistSaved", ok: true, settings: k.settings } });
      } else if (payload.type === "status") poll().then(() => send({ event: "sendToPropertyInspector", action: msg.action, context, payload: status(k) }));
      else if (payload.type === "install") install().then((r) => send({ event: "sendToPropertyInspector", action: msg.action, context, payload: { type: "installOpened", ...r } }));
      else if (payload.type === "open") { const app = Y.findApp(true); if (app) bringUp(app); }
      break;
    default:
      break;
  }
}

let lastPoll = 0;
function tick(now = Date.now()) {
  if (!keys.size) return;
  if (now - lastPoll >= POLL_MS) { lastPoll = now; poll().then(() => renderAll()); }
  for (const k of keys.values()) if (k.pressAt) { try { k.render(false, now); } catch (e) { log("render", e.message); } }
}

function connect() {
  if (!args.port || !args.pluginUUID || !args.registerEvent) {
    console.error("youtubemusicpwa: missing -port / -pluginUUID / -registerEvent");
    process.exit(1);
  }
  ws = new WebSocket(`ws://127.0.0.1:${args.port}`);
  ws.addEventListener("open", () => {
    ws.send(JSON.stringify({ event: args.registerEvent, uuid: args.pluginUUID }));
    log("registered", args.pluginUUID);
    setInterval(tick, TICK_MS);
  });
  ws.addEventListener("message", (e) => {
    let msg;
    try { msg = JSON.parse(e.data); } catch { return; }
    try { handle(msg); } catch (err) { log(err); }
  });
  ws.addEventListener("close", () => process.exit(0));
  ws.addEventListener("error", () => {});
}

if (require.main === module) connect();

module.exports = { Key, handle, tick, keys, act, model, _setSocket: (s) => { ws = s; }, _setPlayer: (p) => { player = p; } };

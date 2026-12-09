// YouTube Music PWA: find the installed web app, start it, offer the install, and
// control playback over MPRIS (the media keys interface Chromium browsers expose).
//
// - The PWA is found by its .desktop entry: Chromium browsers write one per installed
//   web app with `--app-id=<id>` in Exec. YouTube Music's app id is the same in every
//   Chromium browser and profile, so we look for that id (or the app's name).
// - Playback goes through `busctl` (systemd's D-Bus tool): no dependencies.

const fs = require("node:fs");
const path = require("node:path");
const os = require("node:os");
const { execFile, spawn } = require("node:child_process");

const HOME = os.homedir();
const APP_ID = "cinhimbnkkaeohfgghhklpknlkffjgod";
const SITE = "https://music.youtube.com/";
const PLAYLISTS = "https://music.youtube.com/library/playlists";

// ---------- environment for things we start ----------
function desktopEnv() {
  const env = { ...process.env };
  const user = (process.env.YTMUSIC_USER_PATH || "").split(":").filter((d) => d && !/\/tmp\/\.mount_|squashfs-root/.test(d));
  const extra = [path.join(HOME, ".local/bin"), "/usr/local/bin", "/usr/bin", "/bin", "/var/lib/flatpak/exports/bin", path.join(HOME, ".local/share/flatpak/exports/bin"), "/snap/bin"];
  env.PATH = [...new Set([...user, ...extra])].join(":");
  delete env.YTMUSIC_USER_PATH;
  return env;
}
function which(bin, env = desktopEnv()) {
  for (const d of env.PATH.split(":")) { const p = path.join(d, bin); try { fs.accessSync(p, fs.constants.X_OK); return p; } catch {} }
  return null;
}
function start(argv) {
  return new Promise((resolve) => {
    try {
      const c = spawn(argv[0], argv.slice(1), { cwd: HOME, env: desktopEnv(), detached: true, stdio: "ignore" });
      c.once("error", () => resolve(false));
      c.once("spawn", () => { c.unref(); resolve(true); });
    } catch { resolve(false); }
  });
}

// ---------- finding the installed PWA ----------
function appDirs() {
  const dataHome = process.env.XDG_DATA_HOME || path.join(HOME, ".local/share");
  const sys = (process.env.XDG_DATA_DIRS || "/usr/local/share:/usr/share").split(":");
  return [...new Set([dataHome, ...sys, path.join(HOME, ".local/share/flatpak/exports/share"), "/var/lib/flatpak/exports/share"])]
    .map((d) => path.join(d, "applications"));
}

// Split an Exec value (Desktop Entry quoting rules) and drop field codes.
function splitExec(exec) {
  const out = []; let cur = "", q = false, has = false;
  for (let i = 0; i < exec.length; i++) {
    const ch = exec[i];
    if (q) { if (ch === "\\" && i + 1 < exec.length) { cur += exec[++i]; continue; } if (ch === '"') { q = false; continue; } cur += ch; }
    else if (ch === '"') { q = true; has = true; }
    else if (ch === " " || ch === "\t") { if (cur || has) out.push(cur); cur = ""; has = false; }
    else cur += ch;
  }
  if (cur || has) out.push(cur);
  return out.filter((a) => !/^%[a-zA-Z]$/.test(a));
}

let appCache = { at: 0, app: null };
// -> { file, name, exec: argv, icon, wmIds: [names KWin may know the window by] } or null
function findApp(force = false) {
  if (!force && Date.now() - appCache.at < 10000) return appCache.app;
  let found = null;
  for (const dir of appDirs()) {
    let files;
    try { files = fs.readdirSync(dir).filter((f) => f.endsWith(".desktop")); } catch { continue; }
    for (const f of files) {
      let text;
      try { text = fs.readFileSync(path.join(dir, f), "utf8"); } catch { continue; }
      const get = (k) => { const m = text.match(new RegExp(`^${k}=(.*)$`, "m")); return m ? m[1].trim() : ""; };
      const exec = get("Exec");
      const byId = exec.includes(`--app-id=${APP_ID}`);
      const byName = /--app-id=/.test(exec) && /^YouTube Music$/i.test(get("Name"));
      if (!byId && !byName) continue;
      if (get("NoDisplay") === "true" && !byId) continue;
      const id = f.slice(0, -8);
      found = { file: path.join(dir, f), id, name: get("Name") || "YouTube Music", exec: splitExec(exec), icon: get("Icon"),
        wmIds: [id, get("StartupWMClass"), `crx_${APP_ID}`].filter(Boolean).map((s) => s.toLowerCase()) };
      if (byId) break;
    }
    if (found) break;
  }
  appCache = { at: Date.now(), app: found };
  return found;
}

// The app's own icon (written by the browser at install time), as a data URI.
function appIcon(app) {
  if (!app || !app.icon) return null;
  const cands = app.icon.startsWith("/") ? [app.icon] : ["512x512", "256x256", "192x192", "128x128"].map((s) => path.join(HOME, ".local/share/icons/hicolor", s, "apps", app.icon + ".png"));
  for (const f of cands) { try { return "data:image/png;base64," + fs.readFileSync(f).toString("base64"); } catch {} }
  return null;
}

// A playlist from what the user pastes: a music.youtube.com / youtube.com link with
// ?list=..., a "browse/VL<id>" link, or a bare id (PL..., OLAK5uy_..., RD..., LM = Liked music).
function parsePlaylist(input) {
  const s = String(input || "").trim();
  if (!s) return null;
  let id = null;
  const q = s.match(/[?&]list=([A-Za-z0-9_-]+)/);
  if (q) id = q[1];
  else { const b = s.match(/\/browse\/VL([A-Za-z0-9_-]+)/); if (b) id = b[1]; else if (/^(VL)?[A-Za-z0-9_-]{2,64}$/.test(s)) id = s.replace(/^VL/, ""); }
  return id && /^[A-Za-z0-9_-]{2,64}$/.test(id) ? id : null;
}
// /watch?list= starts playing the playlist (unlike /playlist?list=, which only shows it).
const playlistUrl = (id) => `https://music.youtube.com/watch?list=${encodeURIComponent(id)}`;

const launchApp = (app) => start(app.exec);
// Chromium opens an installed web app at a given page with this switch (it is what the
// app's shortcuts menu uses). It always opens a new window.
const launchAt = (app, url) => start([...app.exec, `--app-launch-url-for-shortcuts-menu-item=${url}`]);

// Not installed: open the site in a Chromium-based browser, where the install button is.
const BROWSERS = ["google-chrome-stable", "google-chrome", "chromium", "chromium-browser", "brave", "brave-browser", "microsoft-edge-stable", "microsoft-edge", "vivaldi-stable", "vivaldi"];
// Installing: browsers never pop up an install prompt on their own (only a small icon in
// the address bar). Chromium's Web Install API (navigator.install) can, after a click on
// a page. So we serve a one-button page on 127.0.0.1 and open it in a Chromium browser:
// the button opens the browser's own "Install YouTube Music" dialog. Without that API the
// page reports back (/unsupported), moves on to music.youtube.com, and we show a desktop
// notification with the steps. No Chromium browser at all: site + notification directly.
const http = require("node:http");
let installServer = null;
function serveInstallPage(onEvent) {
  return new Promise((resolve) => {
    if (installServer) { installServer.onEvent = onEvent; return resolve(`http://${installServer.host}:${installServer.port}/`); }
    let page;
    try { page = fs.readFileSync(path.join(__dirname, "install.html")); } catch { return resolve(0); }
    const srv = http.createServer((req, res) => {
      const u = (req.url || "/").split("?")[0];
      if (req.method === "GET" && u === "/") { res.writeHead(200, { "content-type": "text/html; charset=utf-8", "cache-control": "no-store" }); return res.end(page); }
      if (req.method === "GET" && u === "/status") {
        installStatus().then((st) => { res.writeHead(200, { "content-type": "application/json", "cache-control": "no-store" }); res.end(JSON.stringify(st)); });
        return;
      }
      if (req.method === "POST" && (u === "/unsupported" || u === "/installed")) { res.writeHead(204); res.end(); try { installServer.onEvent(u.slice(1)); } catch {} return; }
      res.writeHead(404); res.end();
    });
    // 127.0.0.2: still loopback (and a secure context for navigator.install), but a host of
    // its own, so a page zoom the user once set for 127.0.0.1 doesn't blow this page up.
    let host = "127.0.0.2";
    srv.on("error", () => {
      if (host === "127.0.0.2") { host = "127.0.0.1"; srv.listen(0, host); } else resolve(0);
    });
    srv.on("listening", () => {
      installServer = { srv, host, port: srv.address().port, onEvent };
      // one install session: shut the page down after 20 minutes
      setTimeout(() => { srv.close(); installServer = null; }, 20 * 60 * 1000).unref?.();
      resolve(`http://${host}:${installServer.port}/`);
    });
    srv.listen(0, host);
  });
}

// Chrome writes the menu entry and icons a moment before its dialog finishes and switches
// to "Installed" (with Close / Open in app). So "done" means: the app's window is open, or
// the app has been there for 3 s. "open" lets the page close itself once the app is up.
let seenAt = 0;
async function installStatus() {
  const app = findApp(true);
  if (!app) { seenAt = 0; return { installed: false, done: false }; }
  if (!seenAt) seenAt = Date.now();
  let open = false;
  try { const K = require("./kwin.js"); if (await K.available()) open = (await K.windows(app.wmIds)).length > 0; } catch {}
  return { installed: true, open, done: open || Date.now() - seenAt > 3000 };
}

const STEPS = "Click the install icon at the right of the address bar.";
async function openInstallPage() {
  const env = desktopEnv();
  for (const b of BROWSERS) {
    const bin = which(b, env);
    if (!bin) continue;
    const url = await serveInstallPage((ev) => { if (ev === "unsupported") notify("Install YouTube Music", STEPS); });
    // a small chromeless window, like a dialog
    if (url) return { ok: await start([bin, `--app=${url}`, "--window-size=400,340"]), browser: b, page: true };
    const ok = await start([bin, "--new-window", SITE]);
    if (ok) notify("Install YouTube Music", STEPS);
    return { ok, browser: b, page: false };
  }
  const xdg = which("xdg-open", env);
  const ok = xdg ? await start([xdg, SITE]) : false;
  if (ok) notify("Install YouTube Music", "Open it in Chrome or Chromium and click the install icon in the address bar.");
  return { ok, browser: null, page: false };
}

// Desktop notification (notify-send, part of libnotify on nearly every desktop).
function notify(title, body) {
  const bin = which("notify-send");
  if (!bin) return false;
  // Shown as coming from OpenDeck (its desktop entry gives the app name and icon), with
  // this plugin's own icon; no expiry override, so the desktop's normal timeout applies.
  const icon = path.join(__dirname, "icon@2x.png");
  start([bin, "--app-name=OpenDeck", "--hint=string:desktop-entry:opendeck", ...(fs.existsSync(icon) ? [`--icon=${icon}`] : []), title, body]);
  return true;
}

// ---------- MPRIS ----------
function busctl(args) {
  return new Promise((resolve) => {
    execFile("busctl", ["--user", ...args], { timeout: 2000, env: { ...process.env, PATH: "/usr/bin:/bin" } }, (err, out) => resolve(err ? null : String(out)));
  });
}
async function players() {
  const out = await busctl(["--json=short", "call", "org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "ListNames"]);
  try { return JSON.parse(out).data[0].filter((n) => n.startsWith("org.mpris.MediaPlayer2.")); } catch { return []; }
}
const val = (v) => (v && typeof v === "object" && "data" in v ? v.data : v);

// Chromium browsers register one MPRIS player per browser process (chromium.instance<pid>,
// Identity "Chrome"/"Chromium"/"Brave"…), which follows the browser's active media session.
// The PWA plays inside that process. Pick a Chromium player, preferring a playing one.
async function state() {
  const names = (await players()).filter((n) => /\.chromium\.|\.chrome\.|\.brave\.|\.edge\.|\.vivaldi\./i.test(n));
  let best = null;
  for (const name of names) {
    const out = await busctl(["--json=short", "call", name, "/org/mpris/MediaPlayer2", "org.freedesktop.DBus.Properties", "GetAll", "s", "org.mpris.MediaPlayer2.Player"]);
    let p;
    try { p = JSON.parse(out).data[0]; } catch { continue; }
    const md = val(p.Metadata) || {};
    const s = {
      player: name,
      status: val(p.PlaybackStatus) || "Stopped",
      canNext: !!val(p.CanGoNext), canPrev: !!val(p.CanGoPrevious), canPlay: !!val(p.CanPlay) || !!val(p.CanPause),
      // Chromium often passes only the window title ("Song | YouTube Music", or just
      // "YouTube Music" while loading) with no artist or artwork: keep the song name.
      title: String(val(md["xesam:title"]) || "").replace(/\s*[|\u00b7\u2022-]\s*YouTube Music\s*$/i, "").replace(/^YouTube Music$/i, "").trim(),
      artist: (val(md["xesam:artist"]) || []).filter(Boolean).join(", "), album: val(md["xesam:album"]) || "",
      art: val(md["mpris:artUrl"]) || "", length: Number(val(md["mpris:length"]) || 0) / 1e6, position: Number(val(p.Position) || 0) / 1e6,
      at: Date.now(),
    };
    s.loaded = !!s.title || (s.status !== "Stopped" && s.length > 0); // a track is in the player
    const score = (x) => (x.status === "Playing" ? 3 : x.loaded ? 2 : x.canPlay ? 1 : 0);
    if (!best || score(s) > score(best)) best = s;
  }
  return best;
}
const call = (player, method) => busctl(["call", player, "/org/mpris/MediaPlayer2", "org.mpris.MediaPlayer2.Player", method]).then((r) => r !== null);

// Cover art: Chromium hands MPRIS a local file:// copy of the artwork.
const artCache = new Map();
function artData(url) {
  if (!url || !url.startsWith("file://")) return null;
  if (artCache.has(url)) return artCache.get(url);
  let uri = null;
  try {
    const buf = fs.readFileSync(decodeURIComponent(url.slice(7)));
    const mime = buf[0] === 0x89 ? "image/png" : buf[0] === 0xff ? "image/jpeg" : buf.toString("ascii", 8, 12) === "WEBP" ? "image/webp" : "image/png";
    uri = `data:${mime};base64,${buf.toString("base64")}`;
  } catch {}
  if (artCache.size > 20) artCache.clear();
  artCache.set(url, uri);
  return uri;
}

module.exports = { APP_ID, SITE, PLAYLISTS, parsePlaylist, playlistUrl, notify, findApp, appIcon, launchApp, launchAt, openInstallPage, state, call, artData, splitExec };

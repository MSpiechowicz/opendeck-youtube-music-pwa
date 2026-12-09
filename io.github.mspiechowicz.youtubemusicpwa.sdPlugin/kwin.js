// Window handling on KDE Plasma (KWin), over D-Bus with gdbus.
// On Wayland a background process can neither see other apps' windows nor raise them,
// so we ask KWin: its window search (the krunner "Windows" runner) lists windows by
// name, getWindowInfo confirms which app they belong to, and a short temporary KWin
// script focuses or closes them. Other desktops: everything here is a no-op.

const fs = require("node:fs");
const path = require("node:path");
const os = require("node:os");
const { execFile } = require("node:child_process");

const CACHE = path.join(process.env.XDG_CACHE_HOME || path.join(os.homedir(), ".cache"), "opendeck-youtubemusicpwa");
const GDBUS = ["/usr/bin/gdbus", "/bin/gdbus"].find((p) => fs.existsSync(p)) || null;
const available = () => /KDE/i.test(process.env.XDG_CURRENT_DESKTOP || "") && !!process.env.DBUS_SESSION_BUS_ADDRESS && !!GDBUS;

function gdbus(args) {
  return new Promise((resolve) => {
    execFile(GDBUS, ["call", "--session", "--dest", "org.kde.KWin", ...args], { timeout: 3000 }, (err, out) => resolve(err ? null : String(out)));
  });
}

// The app's windows: [{ uuid, minimized, caption }]
async function windows(ids) {
  if (!available()) return [];
  const seen = new Map();
  for (const q of ids) {
    const out = await gdbus(["--object-path", "/WindowsRunner", "--method", "org.kde.krunner1.Match", q]);
    for (const m of (out || "").matchAll(/'\d+_(\{[0-9a-fA-F-]+\})'/g)) {
      if (seen.has(m[1])) continue;
      const info = await gdbus(["--object-path", "/KWin", "--method", "org.kde.KWin.getWindowInfo", m[1]]);
      if (!info) continue;
      const field = (k) => ((info.match(new RegExp(`'${k}': <'([^']*)'>`)) || [])[1] || "");
      const ours = ["resourceClass", "resourceName", "desktopFile"].some((k) => ids.includes(field(k).toLowerCase().replace(/\.desktop$/, "")));
      if (ours) seen.set(m[1], { uuid: m[1], minimized: /'minimized': <true>/.test(info), caption: field("caption") });
    }
  }
  return [...seen.values()];
}

let seq = 0;
async function runScript(body, keepMs = 0) {
  if (!available()) return false;
  const name = `youtubemusicpwa-${process.pid}-${++seq}`;
  const file = path.join(CACHE, name + ".js");
  try { fs.mkdirSync(CACHE, { recursive: true }); fs.writeFileSync(file, body); } catch { return false; }
  const out = await gdbus(["--object-path", "/Scripting", "--method", "org.kde.kwin.Scripting.loadScript", file, name]);
  const m = out && out.match(/(-?\d+)/);
  if (m && Number(m[1]) >= 0) await gdbus(["--object-path", `/Scripting/Script${m[1]}`, "--method", "org.kde.kwin.Script.run"]);
  setTimeout(() => {
    gdbus(["--object-path", "/Scripting", "--method", "org.kde.kwin.Scripting.unloadScript", name]).finally(() => fs.rm(file, { force: true }, () => {}));
  }, keepMs + 1500).unref?.();
  return !!m;
}

const PRELUDE = `
const ws = workspace;
const list = () => (ws.windowList ? ws.windowList() : ws.clientList());
const uid = (w) => String(w.internalId);
const focus = (w) => { w.minimized = false; if ("activeWindow" in ws) ws.activeWindow = w; else ws.activeClient = w; };
`;

// Restore + focus one window by uuid.
const focusWindow = (uuid) => runScript(PRELUDE + `for (const w of list()) if (uid(w) === ${JSON.stringify(uuid)}) focus(w);`);

// Focus the app: its newest window that opens within waitMs, else an existing one right
// away. `close` = uuids of windows to close once the new window is there (playlists swap).
function focusApp(ids, { waitMs = 1500, close = [] } = {}) {
  return runScript(PRELUDE + `
const ids = ${JSON.stringify(ids)};
const closeIds = ${JSON.stringify(close)};
const ours = (w) => w && [w.resourceClass, w.resourceName, w.desktopFileName].some((v) => v && ids.includes(String(v).toLowerCase().replace(/\\.desktop$/, "")));
const existing = list().filter(ours);
if (existing.length && !closeIds.length) focus(existing[existing.length - 1]);
let done = false;
(ws.windowAdded || ws.clientAdded).connect((w) => {
  if (done || !ours(w)) return;
  done = true;
  focus(w);
  for (const o of list()) if (closeIds.includes(uid(o)) && o !== w) o.closeWindow();
});
const t = new QTimer(); t.singleShot = true; t.interval = ${waitMs};
t.timeout.connect(() => { done = true; });
t.start();
`, waitMs);
}

module.exports = { available, windows, focusWindow, focusApp };

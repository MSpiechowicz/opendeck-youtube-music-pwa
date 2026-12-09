//! Window handling on KDE Plasma (KWin), over D-Bus with gdbus.
//! On Wayland a background process can neither see other apps' windows nor raise them,
//! so we ask KWin: its window search (the krunner "Windows" runner) lists windows by
//! name, getWindowInfo confirms which app they belong to, and a short temporary KWin
//! script focuses or closes them. Other desktops: everything here is a no-op.

use std::path::Path;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use regex::Regex;

use crate::sys;

fn gdbus_bin() -> Option<&'static str> {
	["/usr/bin/gdbus", "/bin/gdbus"].into_iter().find(|p| Path::new(p).exists())
}

pub fn available() -> bool {
	sys::env("XDG_CURRENT_DESKTOP").is_some_and(|d| d.to_lowercase().contains("kde")) && sys::env("DBUS_SESSION_BUS_ADDRESS").is_some() && gdbus_bin().is_some()
}

/// `gdbus call` on KWin; its output, or None when it fails or takes over 3 s.
async fn gdbus(args: &[&str]) -> Option<String> {
	let mut cmd = tokio::process::Command::new(gdbus_bin()?);
	sys::clean_env_tokio(&mut cmd);
	cmd.args(["call", "--session", "--dest", "org.kde.KWin"]).args(args).kill_on_drop(true);
	let out = tokio::time::timeout(Duration::from_secs(3), cmd.output()).await.ok()?.ok()?;
	out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

#[derive(Clone, Debug)]
pub struct Window {
	pub uuid: String,
}

/// The app's windows.
pub async fn windows(ids: &[String]) -> Vec<Window> {
	if !available() {
		return vec![];
	}
	static HIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"'\d+_(\{[0-9a-fA-F-]+\})'").unwrap());
	let mut seen: Vec<String> = Vec::new();
	let mut out = Vec::new();
	for q in ids {
		let res = gdbus(&["--object-path", "/WindowsRunner", "--method", "org.kde.krunner1.Match", q]).await.unwrap_or_default();
		for m in HIT.captures_iter(&res) {
			let uuid = m[1].to_string();
			if seen.contains(&uuid) {
				continue;
			}
			let Some(info) = gdbus(&["--object-path", "/KWin", "--method", "org.kde.KWin.getWindowInfo", &uuid]).await else {
				continue;
			};
			let field = |k: &str| -> String {
				let re = Regex::new(&format!(r"'{k}': <'([^']*)'>")).unwrap();
				let v = re.captures(&info).map(|c| c[1].to_lowercase()).unwrap_or_default();
				v.strip_suffix(".desktop").map(String::from).unwrap_or(v)
			};
			if ["resourceClass", "resourceName", "desktopFile"].iter().any(|k| ids.contains(&field(k))) {
				seen.push(uuid.clone());
				out.push(Window { uuid });
			}
		}
	}
	out
}

static SEQ: AtomicU32 = AtomicU32::new(0);

async fn run_script(body: String, keep_ms: u64) -> bool {
	if !available() {
		return false;
	}
	let name = format!("youtubemusicpwa-{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed) + 1);
	let dir = crate::raster::cache_dir();
	let file = dir.join(format!("{name}.js"));
	if std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&file, body)).is_err() {
		return false;
	}
	let file_s = file.to_string_lossy().into_owned();
	let out = gdbus(&["--object-path", "/Scripting", "--method", "org.kde.kwin.Scripting.loadScript", &file_s, &name]).await;
	static NUM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(-?\d+)").unwrap());
	let id = out.as_deref().and_then(|o| NUM.captures(o)).and_then(|c| c[1].parse::<i64>().ok());
	if let Some(n) = id.filter(|n| *n >= 0) {
		gdbus(&["--object-path", &format!("/Scripting/Script{n}"), "--method", "org.kde.kwin.Script.run"]).await;
	}
	tokio::spawn(async move {
		tokio::time::sleep(Duration::from_millis(keep_ms + 1500)).await;
		gdbus(&["--object-path", "/Scripting", "--method", "org.kde.kwin.Scripting.unloadScript", &name]).await;
		let _ = std::fs::remove_file(&file);
	});
	id.is_some()
}

const PRELUDE: &str = r#"
const ws = workspace;
const list = () => (ws.windowList ? ws.windowList() : ws.clientList());
const uid = (w) => String(w.internalId);
const focus = (w) => { w.minimized = false; if ("activeWindow" in ws) ws.activeWindow = w; else ws.activeClient = w; };
"#;

fn js(v: serde_json::Value) -> String {
	v.to_string()
}

/// Restore + focus one window by uuid.
pub fn focus_window(uuid: &str) {
	let body = format!("{PRELUDE}for (const w of list()) if (uid(w) === {}) focus(w);", js(uuid.into()));
	tokio::spawn(run_script(body, 0));
}

/// Focus the app: its newest window that opens within wait_ms, else an existing one right
/// away. `close` = uuids of windows to close once the new window is there (playlists swap).
pub fn focus_app(ids: &[String], wait_ms: u64, close: &[String]) {
	let body = format!(
		r#"{PRELUDE}
const ids = {};
const closeIds = {};
const ours = (w) => w && [w.resourceClass, w.resourceName, w.desktopFileName].some((v) => v && ids.includes(String(v).toLowerCase().replace(/\.desktop$/, "")));
const existing = list().filter(ours);
if (existing.length && !closeIds.length) focus(existing[existing.length - 1]);
let done = false;
(ws.windowAdded || ws.clientAdded).connect((w) => {{
  if (done || !ours(w)) return;
  done = true;
  focus(w);
  for (const o of list()) if (closeIds.includes(uid(o)) && o !== w) o.closeWindow();
}});
const t = new QTimer(); t.singleShot = true; t.interval = {wait_ms};
t.timeout.connect(() => {{ done = true; }});
t.start();
"#,
		js(ids.into()),
		js(close.into())
	);
	tokio::spawn(run_script(body, wait_ms));
}

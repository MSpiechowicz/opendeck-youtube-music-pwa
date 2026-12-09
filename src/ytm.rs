//! YouTube Music PWA: find the installed web app, start it, offer the install, and
//! control playback over MPRIS (the media keys interface Chromium browsers expose).
//!
//! - The PWA is found by its .desktop entry: Chromium browsers write one per installed
//!   web app with `--app-id=<id>` in Exec. YouTube Music's app id is the same in every
//!   Chromium browser and profile, so we look for that id (or the app's name).
//! - Playback goes through `busctl` (systemd's D-Bus tool).

use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use regex::Regex;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::{kwin, sys};

pub const APP_ID: &str = "cinhimbnkkaeohfgghhklpknlkffjgod";
pub const SITE: &str = "https://music.youtube.com/";
pub const PLAYLISTS: &str = "https://music.youtube.com/library/playlists";
const INSTALL_PAGE: &str = include_str!("install.html");

fn re(s: &str) -> Regex {
	Regex::new(s).unwrap()
}

// ---------- things we start ----------

pub fn which(bin: &str) -> Option<PathBuf> {
	sys::desktop_path()
		.split(':')
		.filter(|d| !d.is_empty())
		.map(|d| Path::new(d).join(bin))
		.find(|p| p.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0))
}

/// Starts a program detached, in the user's desktop environment. True when it started.
pub fn start(argv: &[String]) -> bool {
	let Some(bin) = argv.first() else { return false };
	let mut cmd = std::process::Command::new(bin);
	sys::clean_env(&mut cmd);
	cmd.args(&argv[1..])
		.current_dir(sys::home())
		.stdin(Stdio::null())
		.stdout(Stdio::null())
		.stderr(Stdio::null())
		.process_group(0);
	match cmd.spawn() {
		Ok(mut child) => {
			// reap it when it exits, so no zombie is left behind
			std::thread::spawn(move || child.wait());
			true
		}
		Err(_) => false,
	}
}

// ---------- finding the installed PWA ----------

fn app_dirs() -> Vec<PathBuf> {
	let home = sys::home();
	let data_home = sys::env("XDG_DATA_HOME").unwrap_or_else(|| home.join(".local/share").to_string_lossy().into_owned());
	let system = sys::env("XDG_DATA_DIRS").unwrap_or_else(|| "/usr/local/share:/usr/share".into());
	let mut dirs: Vec<String> = Vec::new();
	for d in std::iter::once(data_home)
		.chain(system.split(':').map(String::from))
		.chain([home.join(".local/share/flatpak/exports/share").to_string_lossy().into_owned(), "/var/lib/flatpak/exports/share".into()])
	{
		if !dirs.contains(&d) {
			dirs.push(d);
		}
	}
	dirs.into_iter().map(|d| Path::new(&d).join("applications")).collect()
}

/// Splits an Exec value (Desktop Entry quoting rules) and drops field codes.
pub fn split_exec(exec: &str) -> Vec<String> {
	let ch: Vec<char> = exec.chars().collect();
	let (mut out, mut cur, mut q, mut has) = (Vec::new(), String::new(), false, false);
	let mut i = 0;
	while i < ch.len() {
		let c = ch[i];
		if q {
			if c == '\\' && i + 1 < ch.len() {
				i += 1;
				cur.push(ch[i]);
			} else if c == '"' {
				q = false;
			} else {
				cur.push(c);
			}
		} else if c == '"' {
			q = true;
			has = true;
		} else if c == ' ' || c == '\t' {
			if !cur.is_empty() || has {
				out.push(std::mem::take(&mut cur));
			}
			has = false;
		} else {
			cur.push(c);
		}
		i += 1;
	}
	if !cur.is_empty() || has {
		out.push(cur);
	}
	out.retain(|a| !(a.len() == 2 && a.starts_with('%') && a.as_bytes()[1].is_ascii_alphabetic()));
	out
}

#[derive(Clone, Debug)]
pub struct App {
	pub id: String,
	pub name: String,
	pub exec: Vec<String>,
	pub icon: String,
	/// names KWin may know the window by
	pub wm_ids: Vec<String>,
}

/// The app menu folders' modification times: they change when a browser installs a
/// web app (its .desktop file is added).
fn dirs_stamp() -> Vec<Option<std::time::SystemTime>> {
	app_dirs().iter().map(|d| d.metadata().and_then(|m| m.modified()).ok()).collect()
}

/// What tells us the last lookup is out of date: while the app is installed, its own
/// .desktop file disappearing (one file check); while it is not, a menu folder changing.
#[derive(PartialEq)]
enum Watch {
	File(PathBuf),
	Dirs(Vec<Option<std::time::SystemTime>>),
}

impl Watch {
	fn still_valid(&self) -> bool {
		match self {
			Watch::File(f) => f.exists(),
			Watch::Dirs(st) => *st == dirs_stamp(),
		}
	}
}

static APP_CACHE: Mutex<Option<(Instant, Watch, Option<App>)>> = Mutex::new(None);

/// The installed app. The full lookup reads the app menu folders, so it runs only when
/// the app comes or goes (see Watch), and once a minute to be safe.
pub fn find_app(force: bool) -> Option<App> {
	if !force
		&& let Some((at, watch, app)) = APP_CACHE.lock().unwrap().as_ref()
		&& at.elapsed() < Duration::from_secs(60)
		&& watch.still_valid()
	{
		return app.clone();
	}
	let stamp = dirs_stamp();
	static NAME: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^YouTube Music$"));
	let mut found: Option<App> = None;
	let mut file = None;
	'dirs: for dir in app_dirs() {
		let Ok(rd) = std::fs::read_dir(&dir) else { continue };
		let mut files: Vec<String> = rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|f| f.ends_with(".desktop")).collect();
		files.sort();
		for f in files {
			let Ok(text) = std::fs::read_to_string(dir.join(&f)) else { continue };
			let get = |k: &str| -> String { re(&format!(r"(?m)^{k}=(.*)$")).captures(&text).map(|c| c[1].trim().to_string()).unwrap_or_default() };
			let exec = get("Exec");
			let by_id = exec.contains(&format!("--app-id={APP_ID}"));
			let by_name = exec.contains("--app-id=") && NAME.is_match(&get("Name"));
			if !by_id && !by_name {
				continue;
			}
			if get("NoDisplay") == "true" && !by_id {
				continue;
			}
			let id = f[..f.len() - 8].to_string();
			let name = Some(get("Name")).filter(|n| !n.is_empty()).unwrap_or_else(|| "YouTube Music".into());
			let wm_ids = [id.clone(), get("StartupWMClass"), format!("crx_{APP_ID}")]
				.into_iter()
				.filter(|s| !s.is_empty())
				.map(|s| s.to_lowercase())
				.collect();
			file = Some(dir.join(&f));
			found = Some(App {
				id,
				name,
				exec: split_exec(&exec),
				icon: get("Icon"),
				wm_ids,
			});
			if by_id {
				break 'dirs;
			}
		}
		if found.is_some() {
			break;
		}
	}
	let watch = match file {
		Some(f) if found.is_some() => Watch::File(f),
		_ => Watch::Dirs(stamp),
	};
	*APP_CACHE.lock().unwrap() = Some((Instant::now(), watch, found.clone()));
	found
}

/// The app's own icon (written by the browser at install time), as a data URI.
pub fn app_icon(app: &App) -> Option<String> {
	if app.icon.is_empty() {
		return None;
	}
	let cands: Vec<PathBuf> = if app.icon.starts_with('/') {
		vec![app.icon.clone().into()]
	} else {
		["512x512", "256x256", "192x192", "128x128"]
			.iter()
			.map(|s| sys::home().join(".local/share/icons/hicolor").join(s).join("apps").join(format!("{}.png", app.icon)))
			.collect()
	};
	cands.iter().find_map(|f| std::fs::read(f).ok()).map(|b| format!("data:image/png;base64,{}", sys::base64(&b)))
}

/// A playlist from what the user pastes: a music.youtube.com / youtube.com link with
/// ?list=..., a "browse/VL<id>" link, or a bare id (PL..., OLAK5uy_..., RD..., LM = Liked music).
pub fn parse_playlist(input: &str) -> Option<String> {
	static Q: LazyLock<Regex> = LazyLock::new(|| re(r"[?&]list=([A-Za-z0-9_-]+)"));
	static B: LazyLock<Regex> = LazyLock::new(|| re(r"/browse/VL([A-Za-z0-9_-]+)"));
	static BARE: LazyLock<Regex> = LazyLock::new(|| re(r"^(VL)?[A-Za-z0-9_-]{2,64}$"));
	static ID: LazyLock<Regex> = LazyLock::new(|| re(r"^[A-Za-z0-9_-]{2,64}$"));
	let s = input.trim();
	if s.is_empty() {
		return None;
	}
	let id = if let Some(c) = Q.captures(s) {
		c[1].to_string()
	} else if let Some(c) = B.captures(s) {
		c[1].to_string()
	} else if BARE.is_match(s) {
		s.strip_prefix("VL").unwrap_or(s).to_string()
	} else {
		return None;
	};
	ID.is_match(&id).then_some(id)
}

/// /watch?list= starts playing the playlist (unlike /playlist?list=, which only shows it).
pub fn playlist_url(id: &str) -> String {
	// ids are [A-Za-z0-9_-], which encodeURIComponent leaves as they are
	format!("https://music.youtube.com/watch?list={id}")
}

pub fn launch_app(app: &App) -> bool {
	start(&app.exec)
}

/// Chromium opens an installed web app at a given page with this switch (it is what the
/// app's shortcuts menu uses). It always opens a new window.
pub fn launch_at(app: &App, url: &str) -> bool {
	let mut argv = app.exec.clone();
	argv.push(format!("--app-launch-url-for-shortcuts-menu-item={url}"));
	start(&argv)
}

// ---------- installing ----------

/// Not installed: open the site in a Chromium-based browser, where the install button is.
const BROWSERS: [&str; 10] = [
	"google-chrome-stable",
	"google-chrome",
	"chromium",
	"chromium-browser",
	"brave",
	"brave-browser",
	"microsoft-edge-stable",
	"microsoft-edge",
	"vivaldi-stable",
	"vivaldi",
];

/// Address of the install page server while it runs (one install session).
static INSTALL_URL: Mutex<Option<String>> = Mutex::new(None);

/// Installing: browsers never pop up an install prompt on their own (only a small icon in
/// the address bar). Chromium's Web Install API (navigator.install) can, after a click on
/// a page. So we serve a one-button page on loopback and open it in a Chromium browser:
/// the button opens the browser's own "Install YouTube Music" dialog. Without that API the
/// page reports back (/unsupported), moves on to music.youtube.com, and we show a desktop
/// notification with the steps.
async fn serve_install_page() -> Option<String> {
	if let Some(u) = INSTALL_URL.lock().unwrap().clone() {
		return Some(u);
	}
	// 127.0.0.2: still loopback (and a secure context for navigator.install), but a host of
	// its own, so a page zoom the user once set for 127.0.0.1 doesn't blow this page up.
	let mut listener = None;
	for host in ["127.0.0.2", "127.0.0.1"] {
		if let Ok(l) = tokio::net::TcpListener::bind((host, 0)).await {
			listener = Some((host, l));
			break;
		}
	}
	let (host, listener) = listener?;
	let url = format!("http://{host}:{}/", listener.local_addr().ok()?.port());
	*INSTALL_URL.lock().unwrap() = Some(url.clone());
	tokio::spawn(async move {
		let serve = async {
			loop {
				let Ok((sock, _)) = listener.accept().await else { continue };
				tokio::spawn(handle_http(sock));
			}
		};
		// shut the page down after 20 minutes
		let _ = tokio::time::timeout(Duration::from_secs(20 * 60), serve).await;
		*INSTALL_URL.lock().unwrap() = None;
	});
	Some(url)
}

async fn handle_http(mut sock: tokio::net::TcpStream) {
	let mut buf = Vec::new();
	let mut chunk = [0u8; 2048];
	// read the head (and a small body, if any)
	let head_end = loop {
		let Ok(Ok(n)) = tokio::time::timeout(Duration::from_secs(5), sock.read(&mut chunk)).await else {
			return;
		};
		if n == 0 {
			return;
		}
		buf.extend_from_slice(&chunk[..n]);
		if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
			break i + 4;
		}
		if buf.len() > 16 * 1024 {
			return;
		}
	};
	let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
	let mut first = head.lines().next().unwrap_or("").split(' ');
	let (method, target) = (first.next().unwrap_or(""), first.next().unwrap_or("/"));
	let path = target.split('?').next().unwrap_or("/");
	let len: usize = head
		.lines()
		.find_map(|l| l.to_lowercase().strip_prefix("content-length:").and_then(|v| v.trim().parse().ok()))
		.unwrap_or(0);
	while buf.len() < head_end + len.min(64 * 1024) {
		match tokio::time::timeout(Duration::from_secs(5), sock.read(&mut chunk)).await {
			Ok(Ok(n)) if n > 0 => buf.extend_from_slice(&chunk[..n]),
			_ => break,
		}
	}
	let reply = |status: &str, kind: &str, body: &[u8]| {
		let mut r = format!("HTTP/1.1 {status}\r\ncache-control: no-store\r\nconnection: close\r\ncontent-length: {}\r\n", body.len()).into_bytes();
		if !kind.is_empty() {
			r.extend_from_slice(format!("content-type: {kind}\r\n").as_bytes());
		}
		r.extend_from_slice(b"\r\n");
		r.extend_from_slice(body);
		r
	};
	let out = match (method, path) {
		("GET", "/") => reply("200 OK", "text/html; charset=utf-8", INSTALL_PAGE.as_bytes()),
		("GET", "/status") => reply("200 OK", "application/json", install_status().await.to_string().as_bytes()),
		("POST", "/unsupported") => {
			notify("Install YouTube Music", STEPS);
			reply("204 No Content", "", b"")
		}
		("POST", "/installed") => reply("204 No Content", "", b""),
		_ => reply("404 Not Found", "", b""),
	};
	let _ = sock.write_all(&out).await;
	let _ = sock.shutdown().await;
}

static SEEN_AT: Mutex<Option<Instant>> = Mutex::new(None);

/// Chrome writes the menu entry and icons a moment before its dialog finishes and switches
/// to "Installed" (with Close / Open in app). So "done" means: the app's window is open,
/// or the app has been there for 3 s. "open" lets the page close itself once the app is up.
async fn install_status() -> Value {
	let Some(app) = find_app(true) else {
		*SEEN_AT.lock().unwrap() = None;
		return json!({ "installed": false, "done": false });
	};
	let seen = *SEEN_AT.lock().unwrap().get_or_insert_with(Instant::now);
	let open = kwin::available() && !kwin::windows(&app.wm_ids).await.is_empty();
	json!({ "installed": true, "open": open, "done": open || seen.elapsed() > Duration::from_secs(3) })
}

const STEPS: &str = "Click the install icon at the right of the address bar.";

/// Opens the install page (or the site). Returns { ok, browser, page }.
pub async fn open_install_page() -> Value {
	for b in BROWSERS {
		let Some(bin) = which(b) else { continue };
		let bin = bin.to_string_lossy().into_owned();
		// a small chromeless window, like a dialog
		if let Some(url) = serve_install_page().await {
			return json!({ "ok": start(&[bin, format!("--app={url}"), "--window-size=400,340".into()]), "browser": b, "page": true });
		}
		let ok = start(&[bin, "--new-window".into(), SITE.into()]);
		if ok {
			notify("Install YouTube Music", STEPS);
		}
		return json!({ "ok": ok, "browser": b, "page": false });
	}
	let ok = which("xdg-open").is_some_and(|x| start(&[x.to_string_lossy().into_owned(), SITE.into()]));
	if ok {
		notify("Install YouTube Music", "Open it in Chrome or Chromium and click the install icon in the address bar.");
	}
	json!({ "ok": ok, "browser": null, "page": false })
}

/// The plugin folder: the binary lives in <plugin>/<target>/bin/.
fn plugin_dir() -> Option<PathBuf> {
	std::env::current_exe().ok()?.ancestors().nth(3).map(Path::to_path_buf)
}

/// Desktop notification (notify-send, part of libnotify on nearly every desktop).
pub fn notify(title: &str, body: &str) -> bool {
	let Some(bin) = which("notify-send") else { return false };
	// Shown as coming from OpenDeck (its desktop entry gives the app name and icon), with
	// this plugin's own icon; no expiry override, so the desktop's normal timeout applies.
	let mut argv = vec![bin.to_string_lossy().into_owned(), "--app-name=OpenDeck".into(), "--hint=string:desktop-entry:opendeck".into()];
	if let Some(icon) = plugin_dir().map(|d| d.join("icon@2x.png")).filter(|p| p.exists()) {
		argv.push(format!("--icon={}", icon.display()));
	}
	argv.extend([title.to_string(), body.to_string()]);
	start(&argv);
	true
}

// ---------- MPRIS ----------

async fn busctl(args: &[&str]) -> Option<String> {
	let mut cmd = tokio::process::Command::new("busctl");
	for v in sys::SCRUB {
		cmd.env_remove(v);
	}
	cmd.env("PATH", "/usr/bin:/bin").arg("--user").args(args).stdin(Stdio::null()).kill_on_drop(true);
	let out = tokio::time::timeout(Duration::from_secs(2), cmd.output()).await.ok()?.ok()?;
	out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

async fn players() -> Vec<String> {
	let out = busctl(&["--json=short", "call", "org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "ListNames"]).await;
	let v: Value = out.and_then(|o| serde_json::from_str(&o).ok()).unwrap_or_default();
	v["data"][0]
		.as_array()
		.map(|a| a.iter().filter_map(Value::as_str).filter(|n| n.starts_with("org.mpris.MediaPlayer2.")).map(String::from).collect())
		.unwrap_or_default()
}

/// busctl wraps variants as { type, data }.
fn val(v: &Value) -> &Value {
	match v {
		Value::Object(o) if o.contains_key("data") => &o["data"],
		_ => v,
	}
}

fn truthy(v: &Value) -> bool {
	match v {
		Value::Null => false,
		Value::Bool(b) => *b,
		Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
		Value::String(s) => !s.is_empty(),
		_ => true,
	}
}

fn number(v: &Value) -> f64 {
	match v {
		Value::Number(n) => n.as_f64().unwrap_or(0.0),
		Value::String(s) => s.trim().parse().unwrap_or(0.0),
		Value::Bool(b) => *b as i64 as f64,
		_ => 0.0,
	}
}

/// What the player reports.
#[derive(Clone, Debug)]
pub struct Player {
	pub player: String,
	pub status: String,
	pub can_next: bool,
	pub can_prev: bool,
	pub can_play: bool,
	pub title: String,
	pub artist: String,
	pub art: String,
	/// seconds
	pub length: f64,
	pub position: f64,
	/// when position was read
	pub at: Instant,
	/// a track is in the player
	pub loaded: bool,
}

fn clean_title(t: &str) -> String {
	static SUFFIX: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\s*[|\x{00b7}\x{2022}-]\s*YouTube Music\s*$"));
	static ONLY: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^YouTube Music$"));
	let t = SUFFIX.replace(t, "");
	ONLY.replace(&t, "").trim().to_string()
}

/// Chromium browsers register one MPRIS player per browser process (chromium.instance<pid>,
/// Identity "Chrome"/"Chromium"/"Brave"...), which follows the browser's active media
/// session. The PWA plays inside that process. Pick a Chromium player, preferring a playing one.
pub async fn state() -> Option<Player> {
	static CHROMIUM: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\.chromium\.|\.chrome\.|\.brave\.|\.edge\.|\.vivaldi\."));
	let mut best: Option<Player> = None;
	let score = |x: &Player| {
		if x.status == "Playing" {
			3
		} else if x.loaded {
			2
		} else if x.can_play {
			1
		} else {
			0
		}
	};
	for name in players().await.into_iter().filter(|n| CHROMIUM.is_match(n)) {
		let out = busctl(&[
			"--json=short",
			"call",
			&name,
			"/org/mpris/MediaPlayer2",
			"org.freedesktop.DBus.Properties",
			"GetAll",
			"s",
			"org.mpris.MediaPlayer2.Player",
		])
		.await;
		let Some(v) = out.and_then(|o| serde_json::from_str::<Value>(&o).ok()) else { continue };
		let p = &v["data"][0];
		if !p.is_object() {
			continue;
		}
		let md = val(&p["Metadata"]);
		let s = |v: &Value| match v {
			Value::String(s) => s.clone(),
			Value::Null => String::new(),
			v if !truthy(v) => String::new(),
			v => v.to_string(),
		};
		let status = Some(s(val(&p["PlaybackStatus"]))).filter(|s| !s.is_empty()).unwrap_or_else(|| "Stopped".into());
		let artist = val(&md["xesam:artist"])
			.as_array()
			.map(|a| a.iter().filter(|x| truthy(x)).map(&s).collect::<Vec<_>>().join(", "))
			.unwrap_or_default();
		let mut pl = Player {
			player: name.clone(),
			status,
			can_next: truthy(val(&p["CanGoNext"])),
			can_prev: truthy(val(&p["CanGoPrevious"])),
			can_play: truthy(val(&p["CanPlay"])) || truthy(val(&p["CanPause"])),
			// Chromium often passes only the window title ("Song | YouTube Music", or just
			// "YouTube Music" while loading) with no artist or artwork: keep the song name.
			title: clean_title(&s(val(&md["xesam:title"]))),
			artist,
			art: s(val(&md["mpris:artUrl"])),
			length: number(val(&md["mpris:length"])) / 1e6,
			position: number(val(&p["Position"])) / 1e6,
			at: Instant::now(),
			loaded: false,
		};
		pl.loaded = !pl.title.is_empty() || (pl.status != "Stopped" && pl.length > 0.0);
		if best.as_ref().is_none_or(|b| score(&pl) > score(b)) {
			best = Some(pl);
		}
	}
	best
}

pub async fn call(player: &str, method: &str) -> bool {
	busctl(&["call", player, "/org/mpris/MediaPlayer2", "org.mpris.MediaPlayer2.Player", method]).await.is_some()
}

fn percent_decode(s: &str) -> String {
	let b = s.as_bytes();
	let mut out = Vec::with_capacity(b.len());
	let mut i = 0;
	while i < b.len() {
		if b[i] == b'%'
			&& i + 2 < b.len()
			&& let Some(v) = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok())
		{
			out.push(v);
			i += 3;
			continue;
		}
		out.push(b[i]);
		i += 1;
	}
	String::from_utf8_lossy(&out).into_owned()
}

static ART: LazyLock<Mutex<HashMap<String, Option<String>>>> = LazyLock::new(Default::default);

/// Cover art: Chromium hands MPRIS a local file:// copy of the artwork.
pub fn art_data(url: &str) -> Option<String> {
	let path = url.strip_prefix("file://")?;
	if let Some(v) = ART.lock().unwrap().get(url) {
		return v.clone();
	}
	let uri = std::fs::read(percent_decode(path)).ok().map(|buf| {
		let mime = match buf.first() {
			Some(0x89) => "image/png",
			Some(0xff) => "image/jpeg",
			_ if buf.get(8..12) == Some(b"WEBP") => "image/webp",
			_ => "image/png",
		};
		format!("data:{mime};base64,{}", sys::base64(&buf))
	});
	let mut cache = ART.lock().unwrap();
	if cache.len() > 20 {
		cache.clear();
	}
	cache.insert(url.into(), uri.clone());
	uri
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn playlists_from_links_and_ids() {
		assert_eq!(parse_playlist("https://music.youtube.com/playlist?list=PLabc_-1").as_deref(), Some("PLabc_-1"));
		assert_eq!(parse_playlist("https://music.youtube.com/browse/VLPLxyz").as_deref(), Some("PLxyz"));
		assert_eq!(parse_playlist(" VLRDxx ").as_deref(), Some("RDxx"));
		assert_eq!(parse_playlist("LM").as_deref(), Some("LM"));
		assert_eq!(parse_playlist("not a playlist"), None);
		assert_eq!(parse_playlist(""), None);
	}

	#[test]
	fn exec_and_titles() {
		assert_eq!(
			split_exec(r#"/opt/google/chrome/chrome "--profile-directory=Default" --app-id=x %U"#),
			["/opt/google/chrome/chrome", "--profile-directory=Default", "--app-id=x"]
		);
		assert_eq!(clean_title("Song | YouTube Music"), "Song");
		assert_eq!(clean_title("Song - YouTube Music"), "Song");
		assert_eq!(clean_title("YouTube Music"), "");
		assert_eq!(percent_decode("/tmp/a%20b.png"), "/tmp/a b.png");
	}

	#[tokio::test]
	async fn install_page_server() {
		let url = serve_install_page().await.unwrap();
		let addr = url.trim_start_matches("http://").trim_end_matches('/').to_string();
		let get = |req: String| {
			let addr = addr.clone();
			async move {
				let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
				s.write_all(req.as_bytes()).await.unwrap();
				let mut out = String::new();
				s.read_to_string(&mut out).await.unwrap();
				out
			}
		};
		let page = get("GET / HTTP/1.1\r\nhost: x\r\n\r\n".into()).await;
		assert!(
			page.starts_with("HTTP/1.1 200 OK") && page.contains("text/html") && page.contains("navigator.install"),
			"{}",
			&page[..200.min(page.len())]
		);
		let st = get("GET /status?x=1 HTTP/1.1\r\n\r\n".into()).await;
		assert!(st.starts_with("HTTP/1.1 200 OK") && st.contains("\"installed\""), "{st}");
		assert!(get("POST /installed HTTP/1.1\r\ncontent-length: 2\r\n\r\n{}".into()).await.starts_with("HTTP/1.1 204"));
		assert!(get("GET /nope HTTP/1.1\r\n\r\n".into()).await.starts_with("HTTP/1.1 404"));
		// one server per session
		assert_eq!(serve_install_page().await.unwrap(), url);
	}
}

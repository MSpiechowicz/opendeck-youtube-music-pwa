//! YouTube Music PWA for OpenDeck: play/pause (with cover art and track progress),
//! previous, next and playlists keys for the YouTube Music web app installed from a
//! Chromium browser. Not installed -> the keys offer the install.
//!
//! Built on the OpenAction API crate. Frames are SVGs pushed with setImage.

mod kwin;
mod raster;
mod render;
mod sys;
mod ytm;

use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use openaction::{Action, Instance, OpenActionResult, async_trait, run, send_arbitrary_json};
use serde_json::{Map, Value, json};

use render::{Anim, Model};
use ytm::{App, Player};

const PREFIX: &str = "io.github.mspiechowicz.youtubemusicpwa.";
const TICK: Duration = Duration::from_millis(66); // while a press animation runs
const POLL_MS: f64 = 1000.0; // player state
const DEBOUNCE_MS: f64 = 350.0;
/// After a play/pause press the key flips at once, like YouTube Music's own button;
/// Chromium reports the new status about a second later. Until then (or EXPECT), polls
/// that still show the old status don't flip the key back.
const EXPECT: Duration = Duration::from_millis(2500);

fn now_ms() -> f64 {
	SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_millis() as f64)
}

fn lock<T>(m: &'static Mutex<T>) -> std::sync::MutexGuard<'static, T> {
	m.lock().unwrap_or_else(|e| e.into_inner())
}

// ---------- shared state (one player, one app for all keys) ----------

static PLAYER: Mutex<Option<Player>> = Mutex::new(None);
static EXPECTED: Mutex<Option<(String, Instant)>> = Mutex::new(None);
/// uuid of a Playlists window we opened next to the music
static PLAYLISTS_WIN: Mutex<Option<String>> = Mutex::new(None);
/// held while a poll runs; who asks meanwhile shares that poll
static POLLING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn do_poll() {
	let mut s = ytm::state().await;
	if let Some(p) = s.as_mut() {
		let mut exp = lock(&EXPECTED);
		if let Some((status, until)) = exp.clone() {
			if p.status == status || Instant::now() > until {
				*exp = None;
			} else {
				p.status = status;
			}
		}
	}
	*lock(&PLAYER) = s;
}

/// Reads the player state; a poll already in flight is shared.
async fn poll() {
	match POLLING.try_lock() {
		Ok(_g) => do_poll().await,
		Err(_) => drop(POLLING.lock().await),
	}
}

/// A fresh read (for presses): a poll already in flight may predate a change.
async fn fresh_poll() {
	let _g = POLLING.lock().await;
	do_poll().await;
}

fn flip() {
	if let Some(p) = lock(&PLAYER).as_mut() {
		let status = if p.status == "Playing" { "Paused" } else { "Playing" };
		if p.status == "Playing" {
			p.position += p.at.elapsed().as_secs_f64(); // freeze progress where it is
		}
		p.status = status.into();
		p.at = Instant::now();
		*lock(&EXPECTED) = Some((status.into(), Instant::now() + EXPECT));
	}
}

static ART_THUMBS: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Default::default);

fn art(url: &str) -> Option<String> {
	let uri = ytm::art_data(url)?;
	if uri.len() < 60000 {
		return Some(uri);
	}
	let mut thumbs = lock(&ART_THUMBS);
	if !thumbs.contains_key(url) {
		if thumbs.len() > 10 {
			thumbs.clear();
		}
		thumbs.insert(url.into(), raster::thumb_uri(&uri, 144).unwrap_or(uri));
	}
	thumbs.get(url).cloned()
}

static ICON: Mutex<(Option<String>, Option<String>)> = Mutex::new((None, None));

fn model() -> Model {
	let Some(app) = ytm::find_app(false) else { return Model::default() };
	{
		let mut icon = lock(&ICON);
		if icon.0.as_deref() != Some(&app.icon) {
			*icon = (Some(app.icon.clone()), ytm::app_icon(&app));
		}
	}
	let mut m = Model {
		installed: true,
		status: "Stopped".into(),
		..Model::default()
	};
	let p = lock(&PLAYER).clone();
	if let Some(p) = p.filter(|p| p.loaded) {
		let mut pos = p.position;
		if p.status == "Playing" {
			pos += p.at.elapsed().as_secs_f64();
		}
		m.loaded = true;
		m.status = p.status.clone();
		m.title = p.title.clone();
		m.artist = p.artist.clone();
		m.art = art(&p.art);
		m.can_next = p.can_next;
		m.can_prev = p.can_prev;
		m.progress = if p.length > 0.0 { (pos / p.length).min(1.0) } else { 0.0 };
	}
	m
}

// ---------- actions ----------

async fn bring_up(app: &App) -> bool {
	let wins = kwin::windows(&app.wm_ids).await;
	if wins.is_empty() {
		let ok = ytm::launch_app(app);
		kwin::focus_app(&app.wm_ids, 1500, &[]);
		return ok;
	}
	kwin::focus_app(&app.wm_ids, 1500, &[]);
	true
}

/// Playlists ("smart swap"): Chromium can only open the app at a page in a NEW window.
/// - a Playlists window we opened earlier next to the music is still there: focus it
/// - nothing is playing: open Playlists and close the old window (still one window)
/// - music is playing: open Playlists in a second window, the music keeps going
async fn open_playlists(app: &App) -> bool {
	if !kwin::available() {
		return ytm::launch_at(app, ytm::PLAYLISTS);
	}
	let wins = kwin::windows(&app.wm_ids).await;
	let prev = lock(&PLAYLISTS_WIN).take();
	if let Some(w) = prev
		&& wins.len() > 1
		&& wins.iter().any(|x| x.uuid == w)
	{
		kwin::focus_window(&w);
		*lock(&PLAYLISTS_WIN) = Some(w);
		return true;
	}
	let playing = lock(&PLAYER).as_ref().is_some_and(|p| p.status == "Playing");
	let before: HashSet<String> = wins.iter().map(|w| w.uuid.clone()).collect();
	let close: Vec<String> = if playing { vec![] } else { before.iter().cloned().collect() };
	kwin::focus_app(&app.wm_ids, 4000, &close);
	let ok = ytm::launch_at(app, ytm::PLAYLISTS);
	if ok && playing && !wins.is_empty() {
		// remember the new window, so the next press reuses it
		for _ in 0..12 {
			tokio::time::sleep(Duration::from_millis(300)).await;
			if let Some(nw) = kwin::windows(&app.wm_ids).await.into_iter().find(|w| !before.contains(&w.uuid)) {
				*lock(&PLAYLISTS_WIN) = Some(nw.uuid);
				break;
			}
		}
	}
	ok
}

/// Start the key's saved playlist. With nothing loaded there is nothing to lose, so like
/// the Playlists swap it opens the app at the playlist and closes the old window. Browsers
/// may block autoplay; then, once the song is loaded, we press play over MPRIS ourselves.
async fn start_playlist(app: &App, id: &str) -> bool {
	let wins = if kwin::available() { kwin::windows(&app.wm_ids).await } else { vec![] };
	let close: Vec<String> = wins.iter().map(|w| w.uuid.clone()).collect();
	kwin::focus_app(&app.wm_ids, 5000, &close);
	*lock(&PLAYLISTS_WIN) = None;
	if !ytm::launch_at(app, &ytm::playlist_url(id)) {
		return false;
	}
	tokio::spawn(async {
		for _ in 0..20 {
			tokio::time::sleep(Duration::from_millis(600)).await;
			fresh_poll().await;
			let p = lock(&PLAYER).clone();
			if let Some(p) = p.filter(|p| p.loaded) {
				if p.status == "Playing" {
					return;
				}
				if p.can_play || p.status == "Paused" {
					ytm::call(&p.player, "Play").await;
					return;
				}
			}
		}
	});
	true
}

static INSTALL_WATCH: Mutex<bool> = Mutex::new(false);

/// After the install page was opened, watch for the app to appear (up to 15 min), then
/// say so and redraw the keys right away.
fn watch_install() {
	{
		let mut w = lock(&INSTALL_WATCH);
		if *w {
			return;
		}
		*w = true;
	}
	tokio::spawn(async {
		let until = Instant::now() + Duration::from_secs(15 * 60);
		loop {
			tokio::time::sleep(Duration::from_secs(3)).await;
			let app = ytm::find_app(true);
			if app.is_some() || Instant::now() > until {
				*lock(&INSTALL_WATCH) = false;
				if app.is_some() {
					ytm::notify("YouTube Music is installed", "Your deck keys are ready.");
					render_all(true).await;
				}
				return;
			}
		}
	});
}

async fn install() -> Value {
	let r = ytm::open_install_page().await;
	if r["ok"] == true {
		watch_install();
	}
	r
}

async fn act(action: &str, playlist: &str) -> bool {
	let Some(app) = ytm::find_app(true) else { return install().await["ok"] == true };
	fresh_poll().await;
	let p = lock(&PLAYER).clone();
	let loaded = p.as_ref().is_some_and(|p| p.loaded || p.can_play);
	match action {
		"playpause" => {
			if let Some(p) = p.as_ref().filter(|p| p.loaded) {
				// a song is loaded: toggle it
				let ok = ytm::call(&p.player, "PlayPause").await;
				if ok {
					flip();
					render_all(false).await;
				}
				return ok;
			}
			if !playlist.is_empty() {
				return start_playlist(&app, playlist).await; // nothing loaded: the saved playlist
			}
			if let Some(p) = p.as_ref().filter(|_| loaded) {
				return ytm::call(&p.player, "PlayPause").await;
			}
			bring_up(&app).await // no playlist saved: just show the app
		}
		"next" | "previous" => match p.as_ref().filter(|p| p.loaded) {
			Some(p) => ytm::call(&p.player, if action == "next" { "Next" } else { "Previous" }).await,
			None => bring_up(&app).await,
		},
		"playlists" => open_playlists(&app).await,
		_ => false,
	}
}

// ---------- per-key state ----------

struct Key {
	context: String,
	/// full action UUID, for messages to the settings panel
	uuid: String,
	/// playpause | previous | next | playlists
	action: String,
	settings: Map<String, Value>,
	press_at: f64,
	failed: bool,
	last_svg: String,
	last_press: f64,
}

impl Key {
	fn new(context: &str, uuid: &str, settings: &Value) -> Key {
		let Value::Object(mut s) = json!({ "playlist": "", "playlistName": "" }) else { unreachable!() };
		if let Some(o) = settings.as_object() {
			s.extend(o.clone());
		}
		Key {
			context: context.into(),
			uuid: uuid.into(),
			action: uuid.strip_prefix(PREFIX).unwrap_or(uuid).into(),
			settings: s,
			press_at: 0.0,
			failed: false,
			last_svg: String::new(),
			last_press: 0.0,
		}
	}

	fn playlist(&self) -> String {
		self.settings.get("playlist").and_then(Value::as_str).unwrap_or("").into()
	}

	fn anim(&mut self, now: f64) -> Anim {
		if self.press_at == 0.0 {
			return render::IDLE;
		}
		let k = (now - self.press_at) / render::PRESS_MS;
		if k >= 1.0 {
			self.press_at = 0.0;
			self.failed = false;
			return render::IDLE;
		}
		Anim { k, failed: self.failed }
	}

	fn render(&mut self, m: &Model, force: bool, now: f64, out: &mut Vec<Value>) {
		let mut m = m.clone();
		if self.action == "playpause" && !self.playlist().is_empty() {
			let name = self.settings.get("playlistName").and_then(Value::as_str).unwrap_or("");
			m.idle_label = Some(if name.is_empty() { "Play playlist".into() } else { name.into() });
		}
		let a = self.anim(now);
		let svg = render::render_key(&self.action, &m, a);
		if !force && svg == self.last_svg {
			return;
		}
		out.push(json!({ "event": "setImage", "context": self.context,
			"payload": { "image": format!("data:image/svg+xml;base64,{}", sys::base64(svg.as_bytes())), "target": 0, "state": 0 } }));
		self.last_svg = svg;
	}

	fn to_inspector(&self, payload: Value) -> Value {
		json!({ "event": "sendToPropertyInspector", "action": self.uuid, "context": self.context, "payload": payload })
	}
}

/// context -> Key. Locked only briefly, never across an await.
static KEYS: LazyLock<Mutex<HashMap<String, Key>>> = LazyLock::new(Default::default);

async fn send(out: Vec<Value>) {
	for v in out {
		if let Err(e) = send_arbitrary_json(v).await {
			log::error!("send: {e}");
		}
	}
}

/// Draws the keys whose picture changed (all of them with `force`).
async fn render_all(force: bool) {
	let m = model();
	let now = now_ms();
	let mut out = Vec::new();
	for k in lock(&KEYS).values_mut() {
		k.render(&m, force, now, &mut out);
	}
	send(out).await;
}

async fn render_one(ctx: &str, force: bool) {
	let m = model();
	let mut out = Vec::new();
	if let Some(k) = lock(&KEYS).get_mut(ctx) {
		k.render(&m, force, now_ms(), &mut out);
	}
	send(out).await;
}

async fn press(ctx: String) {
	let now = now_ms();
	let (action, playlist) = {
		let mut keys = lock(&KEYS);
		let Some(k) = keys.get_mut(&ctx) else { return };
		if now - k.last_press < DEBOUNCE_MS {
			return;
		}
		k.last_press = now;
		k.press_at = now;
		k.failed = false;
		(k.action.clone(), k.playlist())
	};
	let ok = act(&action, &playlist).await;
	if !ok && let Some(k) = lock(&KEYS).get_mut(&ctx) {
		k.failed = true;
	}
	// show the new state quickly
	tokio::time::sleep(Duration::from_millis(250)).await;
	poll().await;
	render_all(false).await;
}

fn status(k: &Key) -> Value {
	let app = ytm::find_app(true);
	let player = lock(&PLAYER).clone();
	json!({
		"type": "status", "settings": k.settings, "installed": app.is_some(),
		"app": app.map(|a| json!({ "name": a.name, "browser": a.exec.first().map(|e| e.rsplit('/').next().unwrap_or(e)).unwrap_or("") })),
		"playing": player.filter(|p| p.loaded).map(|p| json!({ "title": p.title, "artist": p.artist, "status": p.status })),
		"kde": kwin::available(),
	})
}

// ---------- OpenAction ----------

async fn will_appear(instance: &Instance, settings: &Value) -> OpenActionResult<()> {
	let ctx = instance.instance_id.clone();
	lock(&KEYS).insert(ctx.clone(), Key::new(&ctx, &instance.action_uuid, settings));
	// Text lives in the image; keep the OpenDeck title empty so nothing overlaps it.
	instance.set_title(Some(""), Some(0)).await?;
	render_one(&ctx, true).await;
	tokio::spawn(async move {
		poll().await;
		render_one(&ctx, false).await;
	});
	Ok(())
}

async fn did_receive_settings(instance: &Instance, settings: &Value) -> OpenActionResult<()> {
	let found = match (lock(&KEYS).get_mut(&instance.instance_id), settings.as_object()) {
		(Some(k), Some(o)) => {
			k.settings.extend(o.clone());
			true
		}
		_ => false,
	};
	if found {
		render_one(&instance.instance_id, true).await;
	}
	Ok(())
}

async fn send_to_plugin(instance: &Instance, payload: &Value) -> OpenActionResult<()> {
	let ctx = instance.instance_id.clone();
	if !lock(&KEYS).contains_key(&ctx) {
		return Ok(());
	}
	match payload["type"].as_str() {
		Some("playlist") => {
			// save (or clear) this key's playlist; it stays until changed
			let raw = payload["playlist"].as_str().unwrap_or("").trim().to_string();
			let id = if raw.is_empty() { Some(String::new()) } else { ytm::parse_playlist(&raw) };
			let mut out = Vec::new();
			if let Some(k) = lock(&KEYS).get_mut(&ctx) {
				match id {
					None => out.push(k.to_inspector(json!({ "type": "playlistSaved", "ok": false }))),
					Some(id) => {
						let name: String = payload["playlistName"].as_str().unwrap_or("").trim().chars().take(40).collect();
						k.settings.insert("playlist".into(), id.into());
						k.settings.insert("playlistName".into(), name.into());
						out.push(json!({ "event": "setSettings", "context": ctx, "payload": k.settings }));
						k.last_svg.clear();
						out.push(k.to_inspector(json!({ "type": "playlistSaved", "ok": true, "settings": k.settings })));
					}
				}
			}
			send(out).await;
			render_one(&ctx, false).await;
		}
		Some("status") => {
			tokio::spawn(async move {
				poll().await;
				let msg = lock(&KEYS).get(&ctx).map(|k| k.to_inspector(status(k)));
				send(msg.into_iter().collect()).await;
			});
		}
		Some("install") => {
			tokio::spawn(async move {
				let mut r = install().await;
				r["type"] = "installOpened".into();
				let msg = lock(&KEYS).get(&ctx).map(|k| k.to_inspector(r));
				send(msg.into_iter().collect()).await;
			});
		}
		Some("open") => {
			if let Some(app) = ytm::find_app(true) {
				tokio::spawn(async move { bring_up(&app).await });
			}
		}
		_ => {}
	}
	Ok(())
}

macro_rules! key_action {
	($name:ident, $uuid:literal) => {
		struct $name;

		#[async_trait]
		impl Action for $name {
			const UUID: &'static str = $uuid;
			type Settings = Value;

			async fn will_appear(&self, instance: &Instance, settings: &Value) -> OpenActionResult<()> {
				will_appear(instance, settings).await
			}

			async fn will_disappear(&self, instance: &Instance, _: &Value) -> OpenActionResult<()> {
				lock(&KEYS).remove(&instance.instance_id);
				Ok(())
			}

			async fn key_up(&self, instance: &Instance, _: &Value) -> OpenActionResult<()> {
				tokio::spawn(press(instance.instance_id.clone()));
				Ok(())
			}

			async fn did_receive_settings(&self, instance: &Instance, settings: &Value) -> OpenActionResult<()> {
				did_receive_settings(instance, settings).await
			}

			async fn send_to_plugin(&self, instance: &Instance, _: &Value, payload: &Value) -> OpenActionResult<()> {
				send_to_plugin(instance, payload).await
			}
		}
	};
}

key_action!(PlayPause, "io.github.mspiechowicz.youtubemusicpwa.playpause");
key_action!(Previous, "io.github.mspiechowicz.youtubemusicpwa.previous");
key_action!(Next, "io.github.mspiechowicz.youtubemusicpwa.next");
key_action!(Playlists, "io.github.mspiechowicz.youtubemusicpwa.playlists");

/// Polls the player every second while keys are shown; animates pressed keys.
async fn tick_loop() {
	let mut timer = tokio::time::interval(TICK);
	timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
	let mut last_poll = 0.0;
	loop {
		timer.tick().await;
		let now = now_ms();
		if lock(&KEYS).is_empty() {
			continue;
		}
		if now - last_poll >= POLL_MS {
			last_poll = now;
			tokio::spawn(async {
				poll().await;
				render_all(false).await;
			});
		}
		let pressed = lock(&KEYS).values().any(|k| k.press_at != 0.0);
		if pressed {
			let m = model();
			let mut out = Vec::new();
			for k in lock(&KEYS).values_mut().filter(|k| k.press_at != 0.0) {
				k.render(&m, false, now, &mut out);
			}
			send(out).await;
		}
	}
}

struct StderrLog;
impl log::Log for StderrLog {
	fn enabled(&self, m: &log::Metadata) -> bool {
		m.level() <= log::Level::Warn
	}
	fn log(&self, r: &log::Record) {
		if self.enabled(r.metadata()) {
			eprintln!("[youtubemusicpwa] {}: {}", r.level(), r.args());
		}
	}
	fn flush(&self) {}
}

/// Developer commands, used by tools/; OpenDeck never passes these.
fn dev_command(args: &[String]) -> Option<i32> {
	use std::io::{BufRead, Write};
	let out = &mut std::io::stdout().lock();
	match args.get(1).map(String::as_str)? {
		// Reads JSON lines {"action", "m": {installed, loaded, status, title, artist, art,
		// progress, canPrev, canNext, idleLabel}, "a": {k, failed}} and prints one SVG each.
		"--render-key" => {
			for line in std::io::stdin().lock().lines().map_while(Result::ok) {
				let v: Value = serde_json::from_str(&line).unwrap_or_default();
				let j = &v["m"];
				let s = |k: &str| j[k].as_str().unwrap_or("").to_string();
				let m = Model {
					installed: j["installed"].as_bool().unwrap_or(false),
					loaded: j["loaded"].as_bool().unwrap_or(false),
					status: s("status"),
					title: s("title"),
					artist: s("artist"),
					art: j["art"].as_str().filter(|a| !a.is_empty()).map(String::from),
					progress: j["progress"].as_f64().unwrap_or(0.0),
					// absent = enabled, like JS's default parameter for undefined
					can_prev: j["canPrev"].as_bool().unwrap_or(true),
					can_next: j["canNext"].as_bool().unwrap_or(true),
					idle_label: j["idleLabel"].as_str().filter(|a| !a.is_empty()).map(String::from),
				};
				let a = Anim {
					k: v["a"]["k"].as_f64().unwrap_or(1.0),
					failed: v["a"]["failed"].as_bool().unwrap_or(false),
				};
				let _ = writeln!(out, "{}", render::render_key(v["action"].as_str().unwrap_or(""), &m, a));
			}
		}
		// What the plugin sees: the installed app and the player.
		"--status" => {
			let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().ok()?;
			let p = rt.block_on(ytm::state());
			let app = ytm::find_app(true);
			let _ = writeln!(
				out,
				"{}",
				json!({
					"app": app.map(|a| json!({ "id": a.id, "name": a.name, "exec": a.exec, "icon": a.icon, "wmIds": a.wm_ids })),
					"player": p.map(|p| json!({ "player": p.player, "status": p.status, "title": p.title, "artist": p.artist, "art": p.art, "length": p.length, "position": p.position, "loaded": p.loaded, "canPlay": p.can_play, "canNext": p.can_next, "canPrev": p.can_prev })),
				})
			);
		}
		_ => return None,
	}
	Some(0)
}

fn main() {
	let args: Vec<String> = std::env::args().collect();
	if let Some(code) = dev_command(&args) {
		std::process::exit(code);
	}
	let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("tokio runtime");
	rt.block_on(plugin(args));
}

async fn plugin(args: Vec<String>) {
	let _ = log::set_logger(&StderrLog).map(|()| log::set_max_level(log::LevelFilter::Warn));
	openaction::register_action(PlayPause).await;
	openaction::register_action(Previous).await;
	openaction::register_action(Next).await;
	openaction::register_action(Playlists).await;
	tokio::spawn(tick_loop());
	// OpenDeck owns our lifetime: run() returns when it closes the connection.
	if let Err(e) = run(args).await {
		log::error!("{e}");
		std::process::exit(1);
	}
}

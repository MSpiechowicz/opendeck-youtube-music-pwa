//! YouTube Music PWA key renderer: pure functions -> 144x144 SVG frames.
//!   playpause - cover art of the current song (when the browser provides it), the border
//!               fills with the track's progress; paused = dimmed + play badge
//!   previous / next / playlists - glyph keys on the family tile
//! Every key: press = squish + white spark lapping the border; "Install" when the web app
//! is missing; red flash when an action could not be done.

use std::f64::consts::PI;

/// What the keys show. Filled from the player state (see main.rs).
#[derive(Clone, Debug, Default)]
pub struct Model {
	pub installed: bool,
	pub loaded: bool,
	/// "Playing" | "Paused" | "Stopped"
	pub status: String,
	pub title: String,
	pub artist: String,
	pub art: Option<String>,
	pub progress: f64,
	pub can_prev: bool,
	pub can_next: bool,
	/// label of an idle play key with a saved playlist
	pub idle_label: Option<String>,
}

/// Press progress k (0..1, 1 = idle) and whether the action failed.
#[derive(Clone, Copy, Debug)]
pub struct Anim {
	pub k: f64,
	pub failed: bool,
}

pub const IDLE: Anim = Anim { k: 1.0, failed: false };
pub const PRESS_MS: f64 = 900.0;

const BG: &str = "#0d1117";
const TEXT: &str = "#e8eaed";
const MUTED: &str = "#9aa0a6";
const RED: &str = "#ff5252";
pub const ACCENT: &str = "#ff4060"; // YouTube-ish red, slightly lifted for the dark keys
const BADGE: &str = "#ff1f45";
const TILE: &str = r#"x="9" y="9" width="126" height="126" rx="14""#;

/// Rounds half up (towards +inf), like JavaScript's Math.round.
pub fn js_round(x: f64) -> f64 {
	let f = x.floor();
	if x - f >= 0.5 { f + 1.0 } else { f }
}

/// Formats a number the way JavaScript prints it (shortest form, no "-0").
fn num(n: f64) -> String {
	if n == 0.0 { "0".into() } else { format!("{n}") }
}

fn f1(n: f64) -> String {
	num(js_round(n * 10.0) / 10.0)
}

fn esc(s: &str) -> String {
	s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn mix(hex: &str, k: f64) -> String {
	let p = |h: &str, i: usize| h.get(i..i + 2).and_then(|x| u8::from_str_radix(x, 16).ok()).unwrap_or(0) as f64;
	let c = |i: usize| js_round(p(hex, i) * k + p(BG, i) * (1.0 - k)) as u8;
	format!("#{:02x}{:02x}{:02x}", c(1), c(3), c(5))
}

fn open() -> String {
	format!(
		r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 144 144"><defs><clipPath id="cv"><rect {TILE}/></clipPath><linearGradient id="fd" x1="0" y1="0" x2="0" y2="1"><stop offset="0.3" stop-color="#000" stop-opacity="0"/><stop offset="1" stop-color="#000" stop-opacity="0.9"/></linearGradient></defs><rect width="144" height="144" rx="10" fill="{BG}"/>"##
	)
}

/// Label shrinks to fit (down to 9 px), then gets an ellipsis.
fn fit_label(text: &str, max_w: f64, max_size: f64) -> (String, f64) {
	// JS string length counts UTF-16 units; slicing drops one unit at a time.
	let units: Vec<u16> = text.encode_utf16().collect();
	let mut n = units.len();
	let mut size = max_size.min((max_w / (n as f64 * 0.6)).floor());
	while size < 9.0 && n > 1 {
		n -= 1;
		size = max_size.min((max_w / ((n + 1) as f64 * 0.6)).floor());
	}
	let txt = String::from_utf16_lossy(&units[..n]);
	let txt = if n == units.len() { txt } else { txt.trim_end().to_string() + "…" };
	(txt, size.max(9.0))
}

fn label(text: &str, y: i32, color: &str, max: f64, weight: i32) -> String {
	if text.is_empty() {
		return String::new();
	}
	let (txt, size) = fit_label(text, 112.0, max);
	format!(
		r#"<text x="72" y="{y}" text-anchor="middle" font-family="sans-serif" font-weight="{weight}" font-size="{}" fill="{color}">{}</text>"#,
		num(size),
		esc(&txt)
	)
}

// ---- border path, runner spark, squish (shared family pieces) ----

const RR: (f64, f64, f64, f64, f64) = (9.0, 9.0, 126.0, 126.0, 14.0);

fn perim() -> f64 {
	let (_, _, w, h, r) = RR;
	2.0 * (w + h - 4.0 * r) + 2.0 * PI * r
}

fn rr_path() -> String {
	let (x, y, w, h, r) = RR;
	let n = num;
	format!(
		"M{},{} L{},{} A{r},{r} 0 0 1 {},{} L{},{} A{r},{r} 0 0 1 {},{} L{},{} A{r},{r} 0 0 1 {},{} L{},{} A{r},{r} 0 0 1 {},{} Z",
		n(x + w / 2.0),
		n(y),
		n(x + w - r),
		n(y),
		n(x + w),
		n(y + r),
		n(x + w),
		n(y + h - r),
		n(x + w - r),
		n(y + h),
		n(x + r),
		n(y + h),
		n(x),
		n(y + h - r),
		n(x),
		n(y + r),
		n(x + r),
		n(y)
	)
}

/// A point on the border, d px along it from top centre (clockwise).
fn rr_point(d: f64) -> (f64, f64) {
	let (x, y, w, h, r) = RR;
	let (sw, sh, q) = (w - 2.0 * r, h - 2.0 * r, (PI * r) / 2.0);
	enum S {
		L(f64, f64, f64, f64, f64),
		A(f64, f64, f64, f64),
	}
	let segs = [
		S::L(sw / 2.0, x + w / 2.0, y, 1.0, 0.0),
		S::A(q, x + w - r, y + r, -PI / 2.0),
		S::L(sh, x + w, y + r, 0.0, 1.0),
		S::A(q, x + w - r, y + h - r, 0.0),
		S::L(sw, x + w - r, y + h, -1.0, 0.0),
		S::A(q, x + r, y + h - r, PI / 2.0),
		S::L(sh, x, y + h - r, 0.0, -1.0),
		S::A(q, x + r, y + r, PI),
		S::L(sw / 2.0, x + r, y, 1.0, 0.0),
	];
	let p = perim();
	let mut d = ((d % p) + p) % p;
	for s in segs {
		match s {
			S::L(len, sx, sy, dx, dy) => {
				if d <= len {
					return (sx + dx * d, sy + dy * d);
				}
				d -= len;
			}
			S::A(len, cx, cy, a0) => {
				if d <= len {
					return (cx + r * (a0 + d / r).cos(), cy + r * (a0 + d / r).sin());
				}
				d -= len;
			}
		}
	}
	(x + w / 2.0, y)
}

fn runner(c: &str, k: f64) -> String {
	let p = perim();
	let head = (k * 2.0 * p) % p;
	let seg = 46.0;
	let fade = 1f64.min(k * 6.0).min((1.0 - k) * 5.0);
	let dash = format!(r#"stroke-dasharray="{} {}" stroke-dashoffset="{}""#, num(seg), f1(p - seg), f1(seg - head));
	let path = rr_path();
	format!(
		r##"<path d="{path}" fill="none" stroke="{c}" stroke-opacity="{}" stroke-width="10" stroke-linecap="round" {dash}/><path d="{path}" fill="none" stroke="#ffffff" stroke-opacity="{}" stroke-width="3.5" stroke-linecap="round" {dash}/>"##,
		f1(0.3 * fade),
		f1(fade)
	)
}

fn squish(k: f64) -> f64 {
	let t = (k * PRESS_MS) / 1000.0;
	if t < 0.08 {
		1.0 - (t / 0.08) * 0.1
	} else if t < 0.4 {
		0.9 + 0.1 * (1.0 - (((t - 0.08) / 0.32) * PI).cos()) / 2.0
	} else {
		1.0
	}
}

fn scaled(s: f64, inner: &str) -> String {
	if s >= 0.999 {
		inner.into()
	} else {
		format!(r#"<g transform="translate(72 72) scale({}) translate(-72 -72)">{inner}</g>"#, num(js_round(s * 1000.0) / 1000.0))
	}
}

fn fail_flash(a: Anim) -> String {
	if !a.failed || a.k >= 1.0 {
		return String::new();
	}
	let o = (1.0 - a.k * 1.6).max(0.0);
	format!(
		r#"<rect {TILE} fill="{RED}" fill-opacity="{}" stroke="{RED}" stroke-opacity="{}" stroke-width="4"/>"#,
		f1(o * 0.18),
		f1(o)
	)
}

fn press_fx(a: Anim) -> String {
	(if a.k < 1.0 { runner(ACCENT, a.k) } else { String::new() }) + &fail_flash(a)
}

// ---- glyphs (centred on cx, cy; s = size), YouTube Music player style ----

pub fn glyph(kind: &str, cx: f64, cy: f64, s: f64, color: &str) -> String {
	let u = s / 48.0; // drawn on a 48-unit grid
	let pts = |p: &[(f64, f64)]| p.iter().map(|&(x, y)| format!("{},{}", f1(cx + (x - 24.0) * u), f1(cy + (y - 24.0) * u))).collect::<Vec<_>>().join(" ");
	let tri = |p: &[(f64, f64)], w: f64| format!(r#"<polygon points="{}" fill="{color}" stroke="{color}" stroke-width="{}" stroke-linejoin="round"/>"#, pts(p), f1(w * u));
	let bar = |x: f64, y: f64, w: f64, h: f64, r: f64| {
		format!(
			r#"<rect x="{}" y="{}" width="{}" height="{}" rx="{}" fill="{color}"/>"#,
			f1(cx + (x - 24.0) * u),
			f1(cy + (y - 24.0) * u),
			f1(w * u),
			f1(h * u),
			f1(r * u)
		)
	};
	match kind {
		"play" => tri(&[(14.0, 9.0), (36.0, 24.0), (14.0, 39.0)], 5.0),
		"pause" => bar(12.0, 9.0, 9.0, 30.0, 2.5) + &bar(27.0, 9.0, 9.0, 30.0, 2.5),
		"next" => tri(&[(11.0, 11.0), (31.0, 24.0), (11.0, 37.0)], 4.0) + &bar(33.0, 10.0, 5.0, 28.0, 1.6),
		"previous" => bar(10.0, 10.0, 5.0, 28.0, 1.6) + &tri(&[(37.0, 11.0), (17.0, 24.0), (37.0, 37.0)], 4.0),
		"playlists" => bar(5.3, 6.3, 26.0, 5.0, 1.6) + &bar(5.3, 16.3, 26.0, 5.0, 1.6) + &bar(5.3, 26.3, 15.0, 5.0, 1.6) + &tri(&[(26.3, 24.3), (41.3, 32.3), (26.3, 40.3)], 3.0),
		"install" => format!(
			r#"<path d="M{},{} L{},{} M{},{} L{},{} L{},{} M{},{} L{},{} L{},{} L{},{}" fill="none" stroke="{color}" stroke-width="{}" stroke-linecap="round" stroke-linejoin="round"/>"#,
			f1(cx),
			f1(cy - 20.0 * u),
			f1(cx),
			f1(cy + 6.0 * u),
			f1(cx - 11.0 * u),
			f1(cy - 5.0 * u),
			f1(cx),
			f1(cy + 6.0 * u),
			f1(cx + 11.0 * u),
			f1(cy - 5.0 * u),
			f1(cx - 20.0 * u),
			f1(cy + 12.0 * u),
			f1(cx - 20.0 * u),
			f1(cy + 20.0 * u),
			f1(cx + 20.0 * u),
			f1(cy + 20.0 * u),
			f1(cx + 20.0 * u),
			f1(cy + 12.0 * u),
			f1(5.0 * u)
		),
		_ => String::new(),
	}
}

/// The control badge: a red disc with a white ring and the control's icon inside.
pub fn badge(kind: &str, cx: f64, cy: f64, r: f64, enabled: bool) -> String {
	let (fill, ink) = if enabled { (BADGE, "#ffffff") } else { ("#4a4d55", "#9aa0a6") };
	format!(
		r#"<circle cx="{}" cy="{}" r="{}" fill="{fill}"/><circle cx="{}" cy="{}" r="{}" fill="none" stroke="{ink}" stroke-width="{}"/>{}"#,
		num(cx),
		num(cy),
		num(r),
		num(cx),
		num(cy),
		f1(r * 0.7),
		f1(r * 0.085),
		glyph(kind, cx, cy, r * 0.95, ink)
	)
}

// ---- keys ----

fn install_key(a: Anim) -> String {
	open()
		+ &format!(r##"<rect {TILE} fill="#ffffff" fill-opacity="0.03" stroke="{MUTED}" stroke-opacity="0.55" stroke-width="2" stroke-dasharray="7 6"/>"##)
		+ &scaled(if a.k < 1.0 { squish(a.k) } else { 1.0 }, &glyph("install", 72.0, 56.0, 52.0, MUTED))
		+ &label("Install app", 108, TEXT, 13.0, 700)
		+ &label("YouTube Music", 124, MUTED, 11.0, 600)
		+ &press_fx(a)
		+ "</svg>"
}

fn plain_tile(opacity: &str) -> String {
	format!(r#"<rect {TILE} fill="{ACCENT}" fill-opacity="{opacity}" stroke="{}" stroke-width="2"/>"#, mix(ACCENT, 0.45))
}

fn button_key(kind: &str, m: &Model, a: Anim) -> String {
	if !m.installed {
		return install_key(a);
	}
	let enabled = kind == "playlists" || m.title.is_empty() || if kind == "next" { m.can_next } else { m.can_prev };
	let name = match kind {
		"previous" => "Previous",
		"next" => "Next",
		"playlists" => "Playlists",
		_ => "",
	};
	open() + &plain_tile("0.07") + &scaled(if a.k < 1.0 { squish(a.k) } else { 1.0 }, &badge(kind, 72.0, 60.0, 36.0, enabled)) + &label(name, 122, MUTED, 13.0, 700) + &press_fx(a) + "</svg>"
}

fn play_key(m: &Model, a: Anim) -> String {
	if !m.installed {
		return install_key(a);
	}
	let playing = m.status == "Playing";
	let s = if a.k < 1.0 { squish(a.k) } else { 1.0 };
	// nothing loaded (app closed or idle): a plain play key
	if !m.loaded && m.title.is_empty() {
		let body = badge("play", 72.0, 60.0, 36.0, true);
		return open() + &plain_tile("0.07") + &scaled(s, &body) + &label(m.idle_label.as_deref().unwrap_or("Play"), 122, MUTED, 13.0, 700) + &press_fx(a) + "</svg>";
	}
	// A track is loaded. Without artwork (Chromium usually sends none for the PWA) the key
	// keeps the exact layout of the other keys: the same badge and the song name.
	let name = if !m.title.is_empty() {
		m.title.as_str()
	} else if playing {
		"Playing"
	} else {
		"Paused"
	};
	let inner = match &m.art {
		None => {
			format!(r#"<rect {TILE} fill="{ACCENT}" fill-opacity="{}"/>"#, if playing { "0.12" } else { "0.07" })
				+ &badge(if playing { "pause" } else { "play" }, 72.0, 60.0, 36.0, true)
				+ &label(name, 122, if playing { TEXT } else { MUTED }, 13.0, 700)
		}
		Some(art) => {
			format!(r#"<g clip-path="url(#cv)"><image href="{art}" x="9" y="9" width="126" height="126" preserveAspectRatio="xMidYMid slice"/><rect {TILE} fill="url(#fd)"/>"#)
				+ &(if playing { String::new() } else { format!(r##"<rect {TILE} fill="#000" fill-opacity="0.45"/>"##) })
				+ "</g>" + &(if playing { String::new() } else { badge("play", 72.0, 52.0, 28.0, true) })
				+ &(if !m.artist.is_empty() {
					label(name, 110, TEXT, 13.0, 700) + &label(&m.artist, 125, MUTED, 11.0, 600)
				} else {
					label(name, 122, TEXT, 13.0, 700)
				})
		}
	};
	// progress round the border: dim track, accent fill from top centre, white head
	let p = m.progress.clamp(0.0, 1.0);
	let len = p * perim();
	let (hx, hy) = rr_point(len);
	let path = rr_path();
	let mut progress = format!(r##"<path d="{path}" fill="none" stroke="#ffffff" stroke-opacity="0.16" stroke-width="4"/>"##);
	if len > 0.5 {
		progress += &format!(
			r#"<path d="{path}" fill="none" stroke="{}" stroke-width="4" stroke-linecap="round" stroke-dasharray="{} {}"/>"#,
			if playing { ACCENT.to_string() } else { mix(ACCENT, 0.55) },
			f1(len),
			f1(perim())
		);
		if playing {
			progress += &format!(r##"<circle cx="{}" cy="{}" r="4" fill="#ffffff"/>"##, f1(hx), f1(hy));
		}
	}
	open() + &scaled(s, &inner) + &progress + &press_fx(a) + "</svg>"
}

pub fn render_key(action: &str, m: &Model, a: Anim) -> String {
	if action == "playpause" { play_key(m, a) } else { button_key(action, m, a) }
}

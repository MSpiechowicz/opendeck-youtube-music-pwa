//! Plays OpenDeck: a local WebSocket server starts the real plugin binary with the
//! usual CLI flags and checks what it sends back for each event of the OpenAction API.
//! The plugin runs in a temporary home with no D-Bus session, so no player is found;
//! the YouTube Music app is "installed" midway as a stub that records how it was started.

use std::path::Path;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio_tungstenite::{WebSocketStream, accept_async, tungstenite::Message};

type Ws = WebSocketStream<tokio::net::TcpStream>;
const PREFIX: &str = "io.github.mspiechowicz.youtubemusicpwa.";

async fn recv(ws: &mut Ws) -> Value {
	loop {
		let msg = tokio::time::timeout(Duration::from_secs(5), ws.next()).await.expect("plugin went quiet").unwrap().unwrap();
		if let Message::Text(t) = msg {
			let v: Value = serde_json::from_str(&t).unwrap();
			if std::env::var_os("TRACE").is_some() && v["event"] != "setImage" {
				eprintln!("<- {}", v.to_string().chars().take(300).collect::<String>());
			}
			return v;
		}
	}
}

/// The next message with this event (for this key, if given), skipping everything else.
async fn expect(ws: &mut Ws, event: &str) -> Value {
	expect_for(ws, event, None).await
}

async fn expect_for(ws: &mut Ws, event: &str, ctx: Option<&str>) -> Value {
	loop {
		let m = recv(ws).await;
		if m["event"] == event && ctx.is_none_or(|c| m["context"] == c) {
			return m;
		}
	}
}

/// The next message to the settings panel of this type.
async fn expect_pi(ws: &mut Ws, kind: &str) -> Value {
	loop {
		let m = expect(ws, "sendToPropertyInspector").await;
		if m["payload"]["type"] == kind {
			return m["payload"].clone();
		}
	}
}

async fn send(ws: &mut Ws, v: Value) {
	ws.send(Message::Text(v.to_string().into())).await.unwrap();
}

fn ev(event: &str, action: &str, settings: Value) -> Value {
	json!({ "event": event, "action": format!("{PREFIX}{action}"), "context": action, "device": "dev",
		"payload": { "settings": settings, "controller": "Keypad", "state": 0, "isInMultiAction": false } })
}

fn to_plugin(action: &str, payload: Value) -> Value {
	json!({ "event": "sendToPlugin", "action": format!("{PREFIX}{action}"), "context": action, "payload": payload })
}

fn decode_svg(img: &Value) -> String {
	let uri = img["payload"]["image"].as_str().unwrap();
	let b64 = uri.strip_prefix("data:image/svg+xml;base64,").unwrap();
	let mut out = Vec::new();
	let val = |c: u8| match c {
		b'A'..=b'Z' => c - b'A',
		b'a'..=b'z' => c - b'a' + 26,
		b'0'..=b'9' => c - b'0' + 52,
		b'+' => 62,
		_ => 63,
	} as u32;
	for chunk in b64.as_bytes().chunks(4) {
		let n = chunk.iter().filter(|&&c| c != b'=').count();
		let v = chunk.iter().take(n).enumerate().fold(0u32, |acc, (i, &c)| acc | val(c) << (18 - 6 * i));
		out.extend_from_slice(&[(v >> 16) as u8, (v >> 8) as u8, v as u8][..n - 1]);
	}
	String::from_utf8(out).unwrap()
}

const APP_ID: &str = "cinhimbnkkaeohfgghhklpknlkffjgod";

/// The next key picture of this key that contains `text`.
async fn image_with(ws: &mut Ws, ctx: &str, text: &str) -> String {
	loop {
		let svg = decode_svg(&expect_for(ws, "setImage", Some(ctx)).await);
		if svg.contains(text) {
			return svg;
		}
	}
}

async fn wait_for(file: &Path) -> String {
	for _ in 0..60 {
		if let Ok(s) = std::fs::read_to_string(file)
			&& !s.is_empty()
		{
			return s;
		}
		tokio::time::sleep(Duration::from_millis(50)).await;
	}
	panic!("{} was not written", file.display());
}

#[tokio::test]
async fn talks_openaction() {
	let home = std::env::temp_dir().join(format!("youtubemusicpwa-test-{}", std::process::id()));
	let _ = std::fs::remove_dir_all(&home);
	std::fs::create_dir_all(home.join("data/applications")).unwrap();
	std::fs::create_dir_all(home.join("run")).unwrap();
	let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
	let port = listener.local_addr().unwrap().port().to_string();
	let info = json!({ "application": { "platform": "linux", "version": "test" }, "plugin": { "uuid": "x", "version": "0" }, "devices": [] });
	let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_youtubemusicpwa"))
		.args(["-port", &port, "-pluginUUID", "io.github.mspiechowicz.youtubemusicpwa", "-registerEvent", "registerPlugin", "-info"])
		.arg(info.to_string())
		.env("HOME", &home)
		.env("XDG_DATA_HOME", home.join("data"))
		.env("XDG_DATA_DIRS", home.join("none"))
		.env("XDG_CACHE_HOME", home.join("cache"))
		.env("XDG_RUNTIME_DIR", home.join("run")) // no session bus: no player
		.env_remove("DBUS_SESSION_BUS_ADDRESS")
		.env_remove("XDG_CURRENT_DESKTOP") // no KWin calls
		.kill_on_drop(true)
		.spawn()
		.unwrap();
	let (stream, _) = tokio::time::timeout(Duration::from_secs(5), listener.accept()).await.unwrap().unwrap();
	let mut ws = accept_async(stream).await.unwrap();
	assert_eq!(recv(&mut ws).await, json!({ "event": "registerPlugin", "uuid": "io.github.mspiechowicz.youtubemusicpwa" }));

	// Not installed: every key offers the install.
	for action in ["playpause", "previous", "next", "playlists"] {
		send(&mut ws, ev("willAppear", action, json!({}))).await;
		assert_eq!(expect_for(&mut ws, "setTitle", Some(action)).await["payload"]["title"], "");
		image_with(&mut ws, action, "Install app").await;
	}
	send(&mut ws, to_plugin("playpause", json!({ "type": "status" }))).await;
	let st = expect_pi(&mut ws, "status").await;
	assert_eq!((st["installed"].clone(), st["kde"].clone(), st["playing"].clone()), (json!(false), json!(false), Value::Null));

	// A playlist for the play key: a bad link is refused, a good one saved as its id.
	send(&mut ws, to_plugin("playpause", json!({ "type": "playlist", "playlist": "hello world" }))).await;
	assert_eq!(expect_pi(&mut ws, "playlistSaved").await["ok"], false);
	send(
		&mut ws,
		to_plugin(
			"playpause",
			json!({ "type": "playlist", "playlist": "https://music.youtube.com/playlist?list=PLtest_1", "playlistName": "  Focus  " }),
		),
	)
	.await;
	let saved = expect(&mut ws, "setSettings").await;
	assert_eq!((saved["payload"]["playlist"].clone(), saved["payload"]["playlistName"].clone()), (json!("PLtest_1"), json!("Focus")));
	assert_eq!(expect_pi(&mut ws, "playlistSaved").await["ok"], true);

	// The app gets installed (a stub that writes down its arguments): the keys turn into controls.
	let stub = home.join("fake-chrome");
	std::fs::write(&stub, format!("#!/bin/sh\nprintf '%s\\n' \"$@\" > {}\n", home.join("started").display())).unwrap();
	std::fs::set_permissions(&stub, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
	std::fs::write(
		home.join("data/applications/chrome-ytm.desktop"),
		format!(
			"[Desktop Entry]\nName=YouTube Music\nExec={} --profile-directory=Default --app-id={APP_ID} %U\nIcon=chrome-ytm\nStartupWMClass=crx_{APP_ID}\n",
			stub.display()
		),
	)
	.unwrap();
	send(&mut ws, to_plugin("playpause", json!({ "type": "status" }))).await;
	let st = expect_pi(&mut ws, "status").await;
	assert_eq!(st["installed"], true);
	assert_eq!(st["app"], json!({ "name": "YouTube Music", "browser": "fake-chrome" }));
	// both keys redraw, in either order
	let (mut play, mut lists) = (false, false);
	while !(play && lists) {
		let m = expect(&mut ws, "setImage").await;
		let svg = decode_svg(&m);
		play |= m["context"] == "playpause" && svg.contains(">Focus</text>");
		lists |= m["context"] == "playlists" && svg.contains(">Playlists</text>");
	}

	// Playlists: opens the app at the playlists page, with the press animation.
	send(&mut ws, ev("keyDown", "playlists", json!({}))).await;
	send(&mut ws, ev("keyUp", "playlists", json!({}))).await;
	let started = wait_for(&home.join("started")).await;
	assert!(
		started.contains(&format!("--app-id={APP_ID}")) && started.contains("--app-launch-url-for-shortcuts-menu-item=https://music.youtube.com/library/playlists"),
		"{started}"
	);
	image_with(&mut ws, "playlists", "stroke-dashoffset").await;
	let _ = std::fs::remove_file(home.join("started"));

	// Play with nothing loaded and a saved playlist: the app opens at the playlist.
	send(&mut ws, ev("keyUp", "playpause", json!({}))).await;
	let started = wait_for(&home.join("started")).await;
	assert!(started.contains("--app-launch-url-for-shortcuts-menu-item=https://music.youtube.com/watch?list=PLtest_1"), "{started}");

	// Uninstalled again: every key offers the install, within about a second.
	std::fs::remove_file(home.join("data/applications/chrome-ytm.desktop")).unwrap();
	let t = std::time::Instant::now();
	let mut left: Vec<&str> = vec!["playpause", "previous", "next", "playlists"];
	while !left.is_empty() {
		let m = expect(&mut ws, "setImage").await;
		if decode_svg(&m).contains("Install app") {
			left.retain(|c| m["context"] != *c);
		}
	}
	assert!(t.elapsed() < Duration::from_secs(3), "took {:?}", t.elapsed());

	// Closing the connection ends the plugin.
	ws.close(None).await.unwrap();
	while let Ok(Some(_)) = tokio::time::timeout(Duration::from_secs(3), ws.next()).await {}
	drop(ws);
	let status = tokio::time::timeout(Duration::from_secs(3), child.wait()).await.expect("plugin did not exit").unwrap();
	assert!(status.success());
	let _ = std::fs::remove_dir_all(&home);
}

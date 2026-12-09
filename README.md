# opendeck-youtube-music-pwa

**YouTube Music PWA** is a plugin for [OpenDeck](https://github.com/nekename/OpenDeck) that controls the YouTube Music web app (the PWA you install from Chrome or another Chromium browser) from your Stream Deck keys. It is a small native Linux binary with no runtime dependencies.

![keys: play/pause with cover art and progress, previous, next, playlists, and the install key](docs/keys.png)

⬇️ **Download ready-to-install zip:** [`YouTubeMusicPWA.zip`](https://github.com/MSpiechowicz/opendeck-youtube-music-pwa/releases/latest/download/YouTubeMusicPWA.zip) (always the latest version; release notes and older versions are on the [Releases page](https://github.com/MSpiechowicz/opendeck-youtube-music-pwa/releases/latest)). See [Installation](#installation) below.

## Keys

| Key | What it does |
|---|---|
| **Play / Pause** | Pauses and resumes the song that's loaded. With nothing loaded, it **starts the key's saved playlist** (see below), or opens the app if none is saved. The key shows the song's title, plus its cover art when the browser provides it. Its **border fills with the track's progress**, with a white dot at the current position. When paused, the key dims and shows ▶. |
| **Previous** / **Next** | Previous or next track. Greyed out when the player can't skip that way. If the app is closed, the key opens it. |
| **Playlists** | Opens your playlists (see below). |

Pressing any key gives the same feedback as the other plugins in this family: a little squish and a white spark running round the border. The key flashes red if the action couldn't be done.

**Not installed?** Every key shows **Install app**. Pressing one opens a small local page (served on `127.0.0.1` by the plugin) in Chrome/Chromium with an **Install** button: it opens the browser's own "Install YouTube Music" dialog through the Web Install API (`navigator.install`). Browsers without that API move on to `music.youtube.com` and the plugin shows a desktop notification saying where the install icon is. Once the app is installed the keys switch over by themselves.

### A saved playlist on Play / Pause

Each Play / Pause key can remember a playlist. It stays saved in the key's settings until you change it. To set it:

1. Open the playlist in YouTube Music and choose **⋮ → Share → Copy link**.
2. Paste the link in the key's settings and press **Save**. You can also press **Liked music**, and give the key a name.

When nothing is loaded, the key opens the app on that playlist and starts it. If the browser blocks autoplay, the plugin presses Play itself once the song has loaded. Several Play keys can hold different playlists.

### Playlists

Chromium can open an installed web app at a given page, but only in a **new** window; it can't switch the window you already have. So the Playlists key decides what to do:

- **Nothing playing:** it opens your playlists and closes the old YouTube Music window, so you still have a single window.
- **Music playing:** it opens your playlists in a second window, so the music keeps going. A later press brings that window back instead of opening yet another.

Finding and closing windows needs KDE Plasma (see below). On other desktops the key always opens a new Playlists window.

## How it works

- **Finding the app:** Chromium browsers write a `.desktop` file for every installed web app, with `--app-id=…` in its `Exec=` line. YouTube Music's app id is the same in every Chromium browser and profile, so the plugin finds the app however it was installed.
- **Playback:** through **MPRIS**, the standard Linux media-control interface, which Chromium browsers support. The plugin calls it with `busctl`, part of systemd. Chromium exposes one player for the whole browser, following its active media session. If a YouTube video is playing in a normal browser tab, the keys control that tab instead. Chromium usually passes on only the window title for the installed app: the plugin shows the song name from it, but has no artist or cover art to show. The key then uses the app's own icon instead.
- **The plugin** is a Rust binary built on the [`openaction`](https://crates.io/crates/openaction) crate, which handles the OpenAction WebSocket protocol.
- **Windows (KDE Plasma):** on Wayland a background program can't see or raise other apps' windows. The plugin asks KWin over D-Bus: its window search finds the app's windows, and a short temporary KWin script focuses or closes them.

## Requirements

- Linux (x86_64 or aarch64, glibc ≥ 2.35) + OpenDeck ≥ 6.0
- A Chromium-based browser (Chrome, Chromium, Brave, Edge, Vivaldi) to install YouTube Music as an app. Firefox can't install web apps.
- `busctl` (systemd), which is on virtually every desktop distro.
- optional: `notify-send` (libnotify) for the install notifications.
- recommended: KDE Plasma for the window handling, and `rsvg-convert` (librsvg) to shrink large cover art.

## Installation

### Option A: from the zip

1. **Download the zip:** [`YouTubeMusicPWA.zip`](https://github.com/MSpiechowicz/opendeck-youtube-music-pwa/releases/latest/download/YouTubeMusicPWA.zip).
   It always points to the latest release. The [Releases page](https://github.com/MSpiechowicz/opendeck-youtube-music-pwa/releases/latest) has the version number, release notes and older versions.
2. **Install it in OpenDeck:** go to **Plugins → Install from file** and pick the downloaded zip. Don't unpack it first.
3. **Put it on keys:** find the **YouTube Music** category in the action list and drag **Play / Pause**, **Previous**, **Next** and **Playlists** onto keys. You don't need to restart anything.

### Option B: from source (git clone)

Needs a Rust toolchain ([rustup](https://rustup.rs)).

```bash
git clone https://github.com/MSpiechowicz/opendeck-youtube-music-pwa.git
cd opendeck-youtube-music-pwa
./build-zip.sh   # builds the binary and copies it into the plugin folder
ln -s "$PWD/io.github.mspiechowicz.youtubemusicpwa.sdPlugin" ~/.config/opendeck/plugins/
pkill -x opendeck || true
setsid opendeck >/dev/null 2>&1 &
```

> The folder is named after the plugin UUID (`io.github.mspiechowicz.youtubemusicpwa`), because OpenDeck requires the directory name to match the UUID in `manifest.json`.

### Upgrading from 1.x

Up to 1.0 the plugin ID was `io.github.mspiechowicz.ytmusicpwa`. It is now `io.github.mspiechowicz.youtubemusicpwa`, to match the plugin's name, so OpenDeck treats it as a separate plugin: put the keys on your deck again after installing, then remove the old **YouTube Music PWA** entry on OpenDeck's **Plugins** page.

### Troubleshooting

- **The keys say "Install app" but YouTube Music is installed:** the plugin didn't find a `.desktop` file for it. Look for `~/.local/share/applications/*cinhimbnkkaeohfgghhklpknlkffjgod*.desktop`. If it's missing, reinstall the app from the browser.
- **Play / Pause does nothing:** check that the browser exposes media controls with `busctl --user list | grep mpris`; a `chromium.instance…` entry should be listed. Something must be loaded in YouTube Music first.

## Releases (automatic)

Every push to `main` that changes the plugin folder, the Rust sources (or `build-zip.sh`) tests the plugin, builds the binaries for x86_64 and aarch64 and makes a release: [`.github/workflows/release.yml`](.github/workflows/release.yml) picks the next version from the [Conventional Commits](https://www.conventionalcommits.org/) messages since the last tag (`fix:` bumps the patch number, `feat:` the minor one). It writes the version into `manifest.json`, then builds the zip and publishes it as a GitHub Release.

```bash
./build-zip.sh                  # dist/YouTubeMusicPWA.zip (the version comes from manifest.json)
tools/make-icons.sh             # renders every icon SVG to PNG (1x + @2x) and docs/store-icon.png
python3 tools/next-version.py   # prints the version the next release would get
```

## Repo layout

```
├── .github/workflows/release.yml # test, build, auto version + zip + GitHub Release on push to main
├── Cargo.toml / Cargo.lock      # Rust package
├── src/
│   ├── main.rs                  # OpenAction actions, key state, polling, playlists swap
│   ├── ytm.rs                   # finding the PWA, launching, install page, MPRIS via busctl
│   ├── install.html             # the one-button install page (built into the binary)
│   ├── kwin.rs                  # KDE: list / focus / close the app's windows
│   ├── raster.rs                # optional rsvg-convert downscaling of cover art
│   ├── render.rs                # key frames (SVG)
│   └── sys.rs                   # environment helpers: clean desktop env, PATH, base64
├── tests/protocol.rs            # fake OpenDeck driving the real binary with a stub app
├── build-zip.sh                 # builds the binary and packages dist/YouTubeMusicPWA.zip
├── docs/                        # key sheet, store icon
├── tools/                       # next-version.py, make-icons.sh
└── io.github.mspiechowicz.youtubemusicpwa.sdPlugin/
    ├── manifest.json            # plugin + the four actions
    ├── <target>/bin/youtubemusicpwa  # the binary (built, not in git)
    ├── pi/inspector.html        # settings panel: status, now playing, install steps
    ├── icon.svg / icon.png      # plugin icon (+ @2x)
    └── icons/                   # action list icons + default key images (SVG + PNG)
```

## License

See [LICENSE](LICENSE).

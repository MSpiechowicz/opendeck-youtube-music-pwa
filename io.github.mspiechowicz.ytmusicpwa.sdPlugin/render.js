// YouTube Music PWA key renderer: pure functions -> 144x144 SVG frames.
//   playpause - cover art of the current song (when the browser provides it), the border fills with the track's
//               progress (the CountdownTimer "border" look); paused = dimmed + ▶
//   previous / next / playlists - glyph keys on the family tile
// Every key: press = squish + white spark lapping the border; "Install" when the
// web app is missing; red flash when an action could not be done.
//
// m = { installed, status: "Playing"|"Paused"|"Stopped", title, artist, art, progress,
//       canPrev, canNext, appIcon }
// a = { k: 0..1 press animation progress (1 = idle), failed }

const BG = "#0d1117", TEXT = "#e8eaed", MUTED = "#9aa0a6", RED = "#ff5252";
const ACCENT = "#ff4060"; // YouTube-ish red, slightly lifted for the dark keys
const f1 = (n) => Math.round(n * 10) / 10;
const esc = (s) => String(s).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
function mix(hex, k, bg = BG) {
  const p = (h) => [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16));
  const a = p(hex), b = p(bg);
  return "#" + a.map((v, i) => Math.round(v * k + b[i] * (1 - k)).toString(16).padStart(2, "0")).join("");
}
const TILE = `x="9" y="9" width="126" height="126" rx="14"`;
const DEFS = `<clipPath id="cv"><rect ${TILE}/></clipPath>` +
  `<linearGradient id="fd" x1="0" y1="0" x2="0" y2="1"><stop offset="0.3" stop-color="#000" stop-opacity="0"/><stop offset="1" stop-color="#000" stop-opacity="0.9"/></linearGradient>`;
const open = () => `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 144 144"><defs>${DEFS}</defs><rect width="144" height="144" rx="10" fill="${BG}"/>`;

function fitLabel(text, maxW, maxSize) {
  let txt = text, size = Math.min(maxSize, Math.floor(maxW / (txt.length * 0.6)));
  while (size < 9 && txt.length > 1) { txt = txt.slice(0, -1); size = Math.min(maxSize, Math.floor(maxW / ((txt.length + 1) * 0.6))); }
  return { txt: txt === text ? txt : txt.trimEnd() + "…", size: Math.max(9, size) };
}
function label(text, y, color = MUTED, max = 13, weight = 700) {
  if (!text) return "";
  const { txt, size } = fitLabel(text, 112, max);
  return `<text x="72" y="${y}" text-anchor="middle" font-family="sans-serif" font-weight="${weight}" font-size="${size}" fill="${color}">${esc(txt)}</text>`;
}

// ---- border path, runner spark, squish (shared family pieces) ----
const RR = { x: 9, y: 9, w: 126, h: 126, r: 14 };
const PERIM = 2 * (RR.w + RR.h - 4 * RR.r) + 2 * Math.PI * RR.r;
function rrPath() { const { x, y, w, h, r } = RR; return `M${x + w / 2},${y} L${x + w - r},${y} A${r},${r} 0 0 1 ${x + w},${y + r} L${x + w},${y + h - r} A${r},${r} 0 0 1 ${x + w - r},${y + h} L${x + r},${y + h} A${r},${r} 0 0 1 ${x},${y + h - r} L${x},${y + r} A${r},${r} 0 0 1 ${x + r},${y} Z`; }
// A point on the border, d px along it from top centre (clockwise).
function rrPoint(d) {
  const { x, y, w, h, r } = RR, sw = w - 2 * r, sh = h - 2 * r, q = (Math.PI * r) / 2;
  const segs = [["l", sw / 2, x + w / 2, y, 1, 0], ["a", q, x + w - r, y + r, -Math.PI / 2], ["l", sh, x + w, y + r, 0, 1], ["a", q, x + w - r, y + h - r, 0],
    ["l", sw, x + w - r, y + h, -1, 0], ["a", q, x + r, y + h - r, Math.PI / 2], ["l", sh, x, y + h - r, 0, -1], ["a", q, x + r, y + r, Math.PI], ["l", sw / 2, x + r, y, 1, 0]];
  d = ((d % PERIM) + PERIM) % PERIM;
  for (const s of segs) {
    if (d <= s[1]) return s[0] === "l" ? [s[2] + s[4] * d, s[3] + s[5] * d] : [s[2] + r * Math.cos(s[4] + d / r), s[3] + r * Math.sin(s[4] + d / r)];
    d -= s[1];
  }
  return [x + w / 2, y];
}
function runner(c, k) {
  const head = (k * 2 * PERIM) % PERIM, seg = 46, fade = Math.min(1, k * 6, (1 - k) * 5);
  const dash = `stroke-dasharray="${seg} ${f1(PERIM - seg)}" stroke-dashoffset="${f1(seg - head)}"`;
  return `<path d="${rrPath()}" fill="none" stroke="${c}" stroke-opacity="${f1(0.3 * fade)}" stroke-width="10" stroke-linecap="round" ${dash}/>` +
    `<path d="${rrPath()}" fill="none" stroke="#ffffff" stroke-opacity="${f1(fade)}" stroke-width="3.5" stroke-linecap="round" ${dash}/>`;
}
const PRESS_MS = 900;
function squish(k) {
  const t = (k * PRESS_MS) / 1000;
  if (t < 0.08) return 1 - (t / 0.08) * 0.1;
  if (t < 0.4) return 0.9 + 0.1 * (1 - Math.cos(((t - 0.08) / 0.32) * Math.PI)) / 2;
  return 1;
}
const scaled = (s, inner) => (s >= 0.999 ? inner : `<g transform="translate(72 72) scale(${Math.round(s * 1000) / 1000}) translate(-72 -72)">${inner}</g>`);
function failFlash(a) {
  if (!a.failed || a.k >= 1) return "";
  const o = Math.max(0, 1 - a.k * 1.6);
  return `<rect ${TILE} fill="${RED}" fill-opacity="${f1(o * 0.18)}" stroke="${RED}" stroke-opacity="${f1(o)}" stroke-width="4"/>`;
}
const pressFx = (a) => (a.k < 1 ? runner(ACCENT, a.k) : "") + failFlash(a);

// ---- glyphs (centred on cx, cy; s = size), YouTube Music player style ----
function glyph(kind, cx, cy, s, color = TEXT) {
  const u = s / 48; // drawn on a 48-unit grid
  const P = (pts) => pts.map(([x, y]) => `${f1(cx + (x - 24) * u)},${f1(cy + (y - 24) * u)}`).join(" ");
  const tri = (pts, w = 4) => `<polygon points="${P(pts)}" fill="${color}" stroke="${color}" stroke-width="${f1(w * u)}" stroke-linejoin="round"/>`;
  const bar = (x, y, w, h, r = 1.6) => `<rect x="${f1(cx + (x - 24) * u)}" y="${f1(cy + (y - 24) * u)}" width="${f1(w * u)}" height="${f1(h * u)}" rx="${f1(r * u)}" fill="${color}"/>`;
  switch (kind) {
    case "play": return tri([[14, 9], [36, 24], [14, 39]], 5); // optically centred: box slightly right, weight left
    case "pause": return bar(12, 9, 9, 30, 2.5) + bar(27, 9, 9, 30, 2.5);
    case "next": return tri([[11, 11], [31, 24], [11, 37]]) + bar(33, 10, 5, 28);
    case "previous": return bar(10, 10, 5, 28) + tri([[37, 11], [17, 24], [37, 37]]);
    case "playlists": return bar(5.3, 6.3, 26, 5) + bar(5.3, 16.3, 26, 5) + bar(5.3, 26.3, 15, 5) + tri([[26.3, 24.3], [41.3, 32.3], [26.3, 40.3]], 3);
    case "install": return `<path d="M${f1(cx)},${f1(cy - 20 * u)} L${f1(cx)},${f1(cy + 6 * u)} M${f1(cx - 11 * u)},${f1(cy - 5 * u)} L${f1(cx)},${f1(cy + 6 * u)} L${f1(cx + 11 * u)},${f1(cy - 5 * u)} M${f1(cx - 20 * u)},${f1(cy + 12 * u)} L${f1(cx - 20 * u)},${f1(cy + 20 * u)} L${f1(cx + 20 * u)},${f1(cy + 20 * u)} L${f1(cx + 20 * u)},${f1(cy + 12 * u)}" fill="none" stroke="${color}" stroke-width="${f1(5 * u)}" stroke-linecap="round" stroke-linejoin="round"/>`;
    default: return "";
  }
}

// The control badge: a red disc with a white ring and the control's icon inside.
const BADGE = "#ff1f45";
const NUDGE = {}; // per-glyph optical shifts (none needed now)
function badge(kind, cx, cy, r, enabled = true) {
  const fill = enabled ? BADGE : "#4a4d55", ink = enabled ? "#ffffff" : "#9aa0a6";
  return `<circle cx="${cx}" cy="${cy}" r="${r}" fill="${fill}"/>` +
    `<circle cx="${cx}" cy="${cy}" r="${f1(r * 0.7)}" fill="none" stroke="${ink}" stroke-width="${f1(r * 0.085)}"/>` +
    glyph(kind, cx + (NUDGE[kind] || 0) * (r / 36), cy, r * 0.95, ink);
}

// ---- keys ----
function installKey(a) {
  return open() +
    `<rect ${TILE} fill="#ffffff" fill-opacity="0.03" stroke="${MUTED}" stroke-opacity="0.55" stroke-width="2" stroke-dasharray="7 6"/>` +
    scaled(a.k < 1 ? squish(a.k) : 1, glyph("install", 72, 56, 52, MUTED)) +
    label("Install app", 108, TEXT, 13) + label("YouTube Music", 124, MUTED, 11, 600) + pressFx(a) + `</svg>`;
}

const LABELS = { previous: "Previous", next: "Next", playlists: "Playlists" };
function buttonKey(kind, m, a) {
  if (!m.installed) return installKey(a);
  const enabled = kind === "playlists" || !m.title || (kind === "next" ? m.canNext : m.canPrev);
  return open() +
    `<rect ${TILE} fill="${ACCENT}" fill-opacity="0.07" stroke="${mix(ACCENT, 0.45)}" stroke-width="2"/>` +
    scaled(a.k < 1 ? squish(a.k) : 1, badge(kind, 72, 60, 36, enabled)) +
    label(LABELS[kind], 122, MUTED) + pressFx(a) + `</svg>`;
}

function playKey(m, a) {
  if (!m.installed) return installKey(a);
  const playing = m.status === "Playing";
  const s = a.k < 1 ? squish(a.k) : 1;
  // nothing loaded (app closed or idle): a plain play key
  if (!m.loaded && !m.title) {
    const body = badge("play", 72, 60, 36);
    return open() + `<rect ${TILE} fill="${ACCENT}" fill-opacity="0.07" stroke="${mix(ACCENT, 0.45)}" stroke-width="2"/>` +
      scaled(s, body) + label(m.idleLabel || "Play", 122, MUTED, 13) + pressFx(a) + `</svg>`;
  }
  // A track is loaded. Without artwork (Chromium usually sends none for the PWA) the key
  // keeps the exact layout of the other keys: the same badge (⏸ while playing, ▶ when
  // paused) and the song name on one line where their labels are.
  const name = m.title || (playing ? "Playing" : "Paused");
  let inner;
  if (!m.art) {
    inner = `<rect ${TILE} fill="${ACCENT}" fill-opacity="${playing ? 0.12 : 0.07}"/>` +
      badge(playing ? "pause" : "play", 72, 60, 36) + label(name, 122, playing ? TEXT : MUTED, 13);
  } else {
    inner = `<g clip-path="url(#cv)"><image href="${m.art}" x="9" y="9" width="126" height="126" preserveAspectRatio="xMidYMid slice"/><rect ${TILE} fill="url(#fd)"/>` +
      (playing ? "" : `<rect ${TILE} fill="#000" fill-opacity="0.45"/>`) + `</g>` +
      (playing ? "" : badge("play", 72, 52, 28)) +
      (m.artist ? label(name, 110, TEXT, 13) + label(m.artist, 125, MUTED, 11, 600) : label(name, 122, TEXT, 13));
  }
  // progress round the border: dim track, accent fill from top centre, white head
  const p = Math.max(0, Math.min(1, m.progress || 0)), len = p * PERIM;
  const [hx, hy] = rrPoint(len);
  const progress = `<path d="${rrPath()}" fill="none" stroke="#ffffff" stroke-opacity="0.16" stroke-width="4"/>` +
    (len > 0.5 ? `<path d="${rrPath()}" fill="none" stroke="${playing ? ACCENT : mix(ACCENT, 0.55)}" stroke-width="4" stroke-linecap="round" stroke-dasharray="${f1(len)} ${f1(PERIM)}"/>` : "") +
    (playing && len > 0.5 ? `<circle cx="${f1(hx)}" cy="${f1(hy)}" r="4" fill="#ffffff"/>` : "");
  return open() + scaled(s, inner) + progress + pressFx(a) + `</svg>`;
}

function renderKey(action, m, a = { k: 1 }) {
  if (action === "playpause") return playKey(m, a);
  return buttonKey(action, m, a);
}

const api = { renderKey, PRESS_MS, ACCENT, glyph, badge };
if (typeof module !== "undefined" && module.exports) module.exports = api;
else globalThis.YtmRender = api;

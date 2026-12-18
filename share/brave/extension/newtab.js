// eDEX new tab page: clock, search, shortcuts; colours and fonts follow the live eDEX theme
// through the native messaging host (`edex-de brave-host`), which pushes every theme change.
"use strict";

const HOST = "com.edex_os.edex_de";
const HEX = /^#[0-9a-fA-F]{6}$/;

function applyTheme(t) {
  if (!t || typeof t !== "object") return;
  const root = document.documentElement.style;
  const colors = {
    "--bg": t.background,
    "--panel": t.panel,
    "--accent": t.accent,
    "--text": t.text,
    "--text2": t.text_secondary,
    "--error": t.error,
  };
  for (const [k, v] of Object.entries(colors)) {
    if (typeof v === "string" && HEX.test(v)) root.setProperty(k, v);
  }
  const font = (name) =>
    `"${String(name).replace(/["\\]/g, "")}", "JetBrains Mono", monospace`;
  if (typeof t.ui_font === "string" && t.ui_font) root.setProperty("--ui", font(t.ui_font));
  if (typeof t.mono_font === "string" && t.mono_font) root.setProperty("--mono", font(t.mono_font));
  if (typeof t.name === "string") document.getElementById("theme-name").textContent = `theme: ${t.name}`;
  if (typeof t.accent === "string") document.getElementById("accent-hex").textContent = t.accent;
}

function setStatus(live) {
  document.getElementById("status").classList.toggle("live", live);
  document.getElementById("status-text").textContent = live ? "LIVE" : "OFFLINE";
}

// Paint the last known theme at once, then follow the host.
chrome.storage.local.get("theme").then(({ theme }) => applyTheme(theme));

function connect() {
  let port;
  try {
    port = chrome.runtime.connectNative(HOST);
  } catch (e) {
    setStatus(false);
    setTimeout(connect, 15000);
    return;
  }
  port.onMessage.addListener((msg) => {
    if (msg && msg.type === "theme") {
      setStatus(true);
      applyTheme(msg);
      chrome.storage.local.set({ theme: msg });
    }
  });
  port.onDisconnect.addListener(() => {
    void chrome.runtime.lastError;
    setStatus(false);
    setTimeout(connect, 15000);
  });
  port.postMessage({ cmd: "watch" });
}
connect();

// Clock.
const pad = (n) => String(n).padStart(2, "0");
function tick() {
  const d = new Date();
  const time = document.getElementById("time");
  time.textContent = `${pad(d.getHours())}:${pad(d.getMinutes())}`;
  const sec = document.createElement("span");
  sec.className = "sec";
  sec.textContent = pad(d.getSeconds());
  time.appendChild(sec);
  document.getElementById("date").textContent = d
    .toLocaleDateString(undefined, { weekday: "long", year: "numeric", month: "short", day: "numeric" })
    .toUpperCase();
}
tick();
setInterval(tick, 1000);

// Search: addresses open directly, everything else goes to the default search engine.
function asUrl(text) {
  if (/\s/.test(text)) return null;
  if (/^[a-z][a-z0-9+.-]*:\/\//i.test(text)) return text;
  if (/^(localhost|[\w-]+(\.[\w-]+)+)(:\d+)?(\/.*)?$/i.test(text)) return `https://${text}`;
  return null;
}
document.getElementById("search").addEventListener("submit", (ev) => {
  ev.preventDefault();
  const text = document.getElementById("q").value.trim();
  if (!text) return;
  const url = asUrl(text);
  if (url) {
    location.href = url;
  } else {
    chrome.search.query({ text, disposition: "CURRENT_TAB" });
  }
});

// Shortcuts: the most visited sites.
function favicon(url) {
  const u = new URL(chrome.runtime.getURL("/_favicon/"));
  u.searchParams.set("pageUrl", url);
  u.searchParams.set("size", "32");
  return u.toString();
}
chrome.topSites.get().then((sites) => {
  const nav = document.getElementById("sites");
  const list = sites.filter((s) => /^https?:/.test(s.url)).slice(0, 8);
  if (!list.length) {
    nav.parentElement.hidden = true;
    return;
  }
  for (const s of list) {
    const a = document.createElement("a");
    a.href = s.url;
    a.title = s.url;
    const img = document.createElement("img");
    img.src = favicon(s.url);
    img.alt = "";
    const span = document.createElement("span");
    span.textContent = s.title || new URL(s.url).hostname;
    a.append(img, span);
    nav.appendChild(a);
  }
});

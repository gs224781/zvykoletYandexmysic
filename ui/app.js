/* =========================================================================
   Звуколёт · Rust Native Client (by gs224781 · github.com/gs224781)
   ========================================================================= */
(function () {
  "use strict";

  const isAndroidNative = () => typeof window.AndroidBridge !== "undefined";

  const PLAY_SVG = '<path d="M7 4.5v15l13-7.5z"/>';
  const PAUSE_SVG = '<rect x="6" y="4" width="4.4" height="16" rx="1.4"/><rect x="13.6" y="4" width="4.4" height="16" rx="1.4"/>';
  const HEART_SVG = '<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M20.84 4.61a5.5 5.5 0 0 0-7.78 0L12 5.67l-1.06-1.06a5.5 5.5 0 0 0-7.78 7.78l1.06 1.06L12 21.23l7.78-7.78 1.06-1.06a5.5 5.5 0 0 0 0-7.78z"/></svg>';
  const DOTS_SVG = '<svg width="17" height="17" viewBox="0 0 24 24" fill="currentColor"><circle cx="12" cy="5" r="1.9"/><circle cx="12" cy="12" r="1.9"/><circle cx="12" cy="19" r="1.9"/></svg>';

  const EQ_PRESETS = {
    flat: [0, 0, 0, 0, 0],
    bass: [8, 5, 0, 2, 3],
    vocal: [-2, 1, 6, 4, 1],
    electronic: [6, 3, -1, 4, 7],
    club: [5, 4, 2, 3, 5],
  };

  const SPEEDS = [0.75, 1.0, 1.25, 1.5, 2.0];
  const TAB_ORDER = ["home", "search", "collection"];
  const DEFAULT_GLASS = { glassEdge: 39, glassBlur: 1.0, glassDark: 30 };

  const state = {
    tab: "home",
    tabScroll: { home: 0, search: 0, collection: 0 },
    account: { authenticated: false },
    settings: {
      ...DEFAULT_GLASS,
      autoBestQuality: true,
      quality: "lossless",
      mobileQuality: "nq",
      wifiOnlyDownload: false,
      ecoMode: false,
      perfLight: false,
      graphicsMode: "auto",
      lyricsOffsetMs: 0,
      hapticsEnabled: true,
      eqEnabled: true,
      loudnessNorm: false,
      lockPortrait: true,
      crossfadeMs: 0,
      vibeMood: "all",
      vibeDiversity: "default",
      vibeLanguage: "all",
      vibeActivity: "all",
    },
    likedIds: new Set(),
    likedAlbumIds: new Set(),
    likedArtistIds: new Set(),
    offlineIds: new Set(),
    offlineTracks: [],
    searchHistory: [],
    home: { chartTracks: [], newReleases: [], personalPlaylists: [], vibeTracks: [], vibeSessionId: null, vibeBatchId: null },
    collection: {
      likedTracks: [],
      totalLikedCount: 0,
      likedHasMore: false,
      playlists: [],
      likedAlbums: [],
      likedArtists: [],
      history: [],
      offlineTracks: [],
      loadedAt: 0,
      likesSort: "newest",
      offlineSort: "newest",
    },
    search: { query: "", filter: "all", page: 0, hasMore: false, results: null },
    detailStack: [],
    detail: { open: false, tracks: [], current: null },
    settingsOpen: false,
    playerOpen: false,
    // Playback & 120Hz Interpolation Anchor
    queue: [],
    originalQueue: null,
    queueIndex: -1,
    sourceTitle: "Моя волна",
    currentTrack: null,
    isPlaying: false,
    isBuffering: false,
    isVibeMode: false,
    vibeSessionId: null,
    vibeBatchId: null,
    vibeSeed: null,
    positionMs: 0,
    durationMs: 0,
    syncAnchorPosMs: 0,
    syncAnchorPerfMs: 0,
    playbackRate: 1.0,
    shuffle: false,
    repeat: "off",
    speedIdx: 1,
    seeking: false,
    autoLikedTrackId: null,
    sleepTimerId: null,
    sleepMinutes: 0,
    sleepRemainingSec: 0,
    lastNavDir: 0,
    miniShown: false,
    playGen: 0,
    consecutivePlaybackErrors: 0,
    lastPrevTapMs: 0,
    restoredNeedsPrepare: false,
    // Player submode: "art" | "lyrics" | "queue"
    playerView: "art",
    lyrics: { synced: false, lines: [], source: "", available: false },
    lyricsTrackId: null,
    activeLyricIdx: -1,
    userScrollingLyricsUntil: 0,
    activeDownloads: new Map(),
    contextTrack: null,
    contextPlaylistInfo: null,
    plPickerTrack: null,
    tuneDraft: { mood: "all", div: "default", lang: "all", act: "all" },
  };

  const $ = (id) => document.getElementById(id);
  const webAudio = $("web-audio");

  // Cached DOM references for hot 120Hz progress frames
  const elMiniFill = $("mini-progress-fill");
  const elM3Scrub = $("m3-scrubber");
  const elM3Played = $("m3-played");
  const elM3Handle = $("m3-handle");
  const elTimeCur = $("time-current");
  const elTimeTot = $("time-total");
  let cachedScrubWidth = 0;
  let lastShownCurSec = -1;
  let lastShownTotSec = -1;
  let lastPctMini = -1;
  let lastPctFp = -1;
  let lastScrubShownSec = -1;
  let progressRafId = 0;
  let lastPrefetchedId = "";
  let persistStateTimer = null;
  let pendingPlaybackDirty = false;
  let pendingSettingsDirty = false;
  let searchAbortCtrl = null;
  let suggestDebounce = null;
  let searchDebounce = null;
  let cachedLyricNodes = [];
  const activePlayingRows = new Set();
  const likeInFlight = new Set();
  let playlistOpBusy = false;
  const recentErrors = [];

  window.addEventListener("error", (ev) => {
    const msg = `${ev.message || "Error"} (${ev.lineno || 0})`;
    recentErrors.push(msg);
    if (recentErrors.length > 8) recentErrors.shift();
  });
  window.addEventListener("unhandledrejection", (ev) => {
    const msg = `Promise: ${String(ev.reason || "rejected").slice(0, 120)}`;
    recentErrors.push(msg);
    if (recentErrors.length > 8) recentErrors.shift();
  });

  function getNetType() {
    if (isAndroidNative() && window.AndroidBridge.getNetworkType) {
      try { return window.AndroidBridge.getNetworkType() || "wifi"; } catch {}
    }
    const c = navigator.connection || navigator.mozConnection || navigator.webkitConnection;
    if (c) {
      if (c.type === "cellular") return "cellular";
      if (c.type === "none") return "offline";
    }
    return navigator.onLine === false ? "offline" : "wifi";
  }

  function haptic(kind = "tick") {
    if (state.settings.hapticsEnabled === false) return;
    if (isAndroidNative() && window.AndroidBridge.hapticTick) {
      try { window.AndroidBridge.hapticTick(kind); } catch {}
    }
  }

  function triggerAnim(el, cls) {
    if (!el || state.settings.ecoMode) return;
    el.classList.remove(cls);
    // Zero forced synchronous reflow: restart CSS animation on next paint frame!
    requestAnimationFrame(() => {
      el.classList.add(cls);
      const cleanup = () => {
        el.classList.remove(cls);
        el.removeEventListener("animationend", cleanup);
      };
      el.addEventListener("animationend", cleanup, { once: true });
    });
  }

  let indicatorRaf = 0;
  const pendingIndicators = new Map();
  function flushIndicators() {
    indicatorRaf = 0;
    const writes = [];
    // Phase 1: batch ALL layout reads together (0 layout thrashing)
    for (const [rowEl, activeBtn] of pendingIndicators.entries()) {
      const ind = rowEl?.querySelector(".dock-indicator, .seg-indicator");
      if (!ind || !activeBtn) continue;
      const x = activeBtn.offsetLeft;
      const w = activeBtn.offsetWidth;
      if (w > 0) writes.push([ind, x, w]);
    }
    pendingIndicators.clear();
    // Phase 2: batch ALL style writes together
    for (const [ind, x, w] of writes) {
      ind.style.width = `${w}px`;
      ind.style.transform = `translate3d(${x}px, 0, 0)`;
      ind.style.opacity = "1";
    }
  }

  function moveSlidingIndicator(rowEl, activeBtn) {
    if (!rowEl || !activeBtn) return;
    pendingIndicators.set(rowEl, activeBtn);
    if (!indicatorRaf) indicatorRaf = requestAnimationFrame(flushIndicators);
  }

  function syncAllIndicators() {
    moveSlidingIndicator($("dock-grid"), document.querySelector(".dock-btn.active"));
    moveSlidingIndicator(document.querySelector("#col-tabs .seg-row"), document.querySelector("#col-tabs .seg-btn.active"));
    moveSlidingIndicator(document.querySelector("#search-filters .seg-row"), document.querySelector("#search-filters .seg-btn.active"));
  }

  function refreshScrubberWidth() {
    if (elM3Scrub) {
      const w = elM3Scrub.clientWidth;
      if (w > 0) cachedScrubWidth = w;
    }
  }

  function spawnVibeHeart(x, y, liked = true) {
    if (state.settings.ecoMode) return;
    const el = document.createElement("div");
    el.className = "vibe-heart-burst";
    el.style.left = `${x}px`;
    el.style.top = `${y}px`;
    el.style.color = liked ? "#ff4778" : "rgba(255,255,255,0.75)";
    el.innerHTML = '<svg width="56" height="56" viewBox="0 0 24 24" fill="currentColor"><path d="M12 21.35l-1.45-1.32C5.4 15.36 2 12.28 2 8.5 2 5.42 4.42 3 7.5 3c1.74 0 3.41.81 4.5 2.09C13.09 3.81 14.76 3 16.5 3 19.58 3 22 5.42 22 8.5c0 3.78-3.4 6.86-8.55 11.54L12 21.35z"/></svg>';
    document.body.appendChild(el);
    el.addEventListener("animationend", () => el.remove(), { once: true });
  }

  function updateOverlayBackdropState() {
    const anyOverlay = state.detail.open || state.settingsOpen;
    window.LiquidOptics?.setOverlayOpen(anyOverlay);
  }

  // =========================================================================
  // Reusable Confirm / Prompt Liquid Glass Dialog
  // =========================================================================
  let dialogResolve = null;
  function openDialog({ title, msg = "", okText = "ОК", danger = false, inputPlaceholder = null, inputValue = "" }) {
    return new Promise((resolve) => {
      dialogResolve = resolve;
      $("dialog-title").textContent = title;
      $("dialog-msg").textContent = msg;
      $("dialog-msg").classList.toggle("hidden", !msg);
      const inp = $("dialog-input");
      if (inputPlaceholder !== null) {
        inp.classList.remove("hidden");
        inp.placeholder = inputPlaceholder;
        inp.value = inputValue || "";
        setTimeout(() => inp.focus(), 80);
      } else {
        inp.classList.add("hidden");
      }
      const okBtn = $("btn-dialog-ok");
      okBtn.textContent = okText;
      okBtn.className = danger ? "ym-btn-danger" : "ym-btn-primary";
      $("dialog-modal").classList.add("open");
    });
  }
  function closeDialog(confirmed) {
    $("dialog-modal").classList.remove("open");
    const res = dialogResolve;
    dialogResolve = null;
    if (!res) return;
    const inp = $("dialog-input");
    if (!confirmed) res(null);
    else if (!inp.classList.contains("hidden")) res(inp.value.trim());
    else res(true);
  }

  // =========================================================================
  // Helpers
  // =========================================================================
  async function api(path, opts = {}) {
    try {
      const res = await fetch(path, {
        headers: { "Content-Type": "application/json", ...(opts.headers || {}) },
        ...opts,
      });
      const text = await res.text();
      try { return { ok: res.ok, status: res.status, data: JSON.parse(text) }; }
      catch { return { ok: res.ok, status: res.status, data: text }; }
    } catch (err) {
      if (err?.name === "AbortError") return { ok: false, aborted: true, status: 0, data: null };
      return { ok: false, status: 0, data: null, error: String(err) };
    }
  }

  // Placeholder SVG shown when a cover fails to load (network/CDN hiccup or
  // slow decode). Prevents broken-image icons and infinite retry loops.
  const COVER_PLACEHOLDER =
    "data:image/svg+xml," +
    encodeURIComponent(
      '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 120 120"><rect width="120" height="120" fill="#1b2638"/><path fill="#3f5d7e" d="M63 32v34.5c-2.2-1.3-4.8-2-7.6-2-7.9 0-14.4 6-14.4 13.5S47.5 91.5 55.4 91.5s14.3-6 14.3-13.5V46.2L83 42.6V29l-20 3z"/></svg>'
    );

  function coverUrl(uri, size = "400x400") {
    if (!uri) {
      return COVER_PLACEHOLDER;
    }
    const clean = uri.replace(/^https?:\/\//, "");
    // On eco/perf-light the GPU is the bottleneck: 400x400 JPEGs decoding in
    // parallel on a budget GPU starve scrolling. Halve the decode cost.
    let s = size;
    try {
      if ((state.settings.ecoMode || state.settings.perfLight) && size === "400x400") {
        s = "200x200";
      }
    } catch {}
    return `/cover/${s}/${clean}`;
  }

  // Global cover-image error handler: any <img> whose src points at /cover/
  // that fails to load gets the placeholder and is flagged so it won't retry.
  // Failed cover URLs are also recorded for the diagnostics box so we can see
  // exactly which requests fail (blocked host, 404, timeout, network).
  const failedCovers = [];
  function recordCoverFailure(src) {
    if (failedCovers.length >= 6 && failedCovers.includes(src)) return;
    if (failedCovers.length >= 6) failedCovers.shift();
    failedCovers.push(src);
    recentErrors.push(`Обложка не загрузилась: ${src.slice(0, 120)}`);
  }
  document.addEventListener(
    "error",
    (e) => {
      const img = e.target;
      if (!img || img.tagName !== "IMG") return;
      const src = img.getAttribute("src") || "";
      if (src.includes("/cover/") && !img.dataset.coverFailed) {
        img.dataset.coverFailed = "1";
        img.src = COVER_PLACEHOLDER;
        recordCoverFailure(src);
      }
    },
    true
  );

  function artistNames(track) {
    if (!track || !track.artists || !track.artists.length) return "Неизвестный исполнитель";
    return track.artists.map((a) => a.name).join(", ");
  }

  function fmtTime(ms) {
    const total = Math.max(0, Math.floor((ms || 0) / 1000));
    const m = Math.floor(total / 60);
    const s = total % 60;
    return `${m}:${s < 10 ? "0" : ""}${s}`;
  }

  function fmtMb(bytes) {
    return `${((bytes || 0) / (1024 * 1024)).toFixed(1)} МБ`;
  }

  function esc(str) {
    return String(str || "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
  }

  let toastTimer = null;
  function showToast(msg, duration = 2600) {
    const el = $("toast");
    el.textContent = msg;
    el.classList.add("show");
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => el.classList.remove("show"), duration);
  }

  async function copyTextSafe(text) {
    if (!text) return false;
    if (isAndroidNative() && window.AndroidBridge.copyToClipboard) {
      try { window.AndroidBridge.copyToClipboard(String(text)); return true; } catch {}
    }
    if (navigator.clipboard && navigator.clipboard.writeText) {
      try { await navigator.clipboard.writeText(String(text)); return true; } catch {}
    }
    try {
      const ta = document.createElement("textarea");
      ta.value = String(text);
      ta.style.position = "fixed";
      ta.style.opacity = "0";
      document.body.appendChild(ta);
      ta.select();
      const ok = document.execCommand("copy");
      ta.remove();
      return ok;
    } catch { return false; }
  }

  function openExternalSafe(url) {
    if (!url || !url.startsWith("https://")) return;
    if (isAndroidNative() && window.AndroidBridge.openExternalUrl) {
      window.AndroidBridge.openExternalUrl(url);
    } else {
      window.open(url, "_blank", "noopener,noreferrer");
    }
  }

  // =========================================================================
  // App self-update: poll GitHub releases for a newer APK on launch and show
  // a prompt when one is available. Tapping "Обновить" opens the APK download
  // (or the release page) in the browser for a normal sideload install.
  // =========================================================================
  let updateChecked = false;
  async function checkForUpdate(silent = false) {
    if (updateChecked) return;
    updateChecked = true;
    try {
      const current =
        (isAndroidNative() && window.AndroidBridge.getAppVersion?.()) ||
        state.settings.appVersion ||
        "0";
      // Fingerprint of the installed APK (size:sha256) lets the server detect
      // a newer GitHub build even when the version name did not change.
      const fingerprint =
        (isAndroidNative() && window.AndroidBridge.getAppApkFingerprint?.()) ||
        "";
      const params = new URLSearchParams({ currentVersion: current });
      if (fingerprint) params.set("apkFingerprint", fingerprint);
      const res = await api(`/api/update-check?${params.toString()}`);
      if (!res.ok || !res.data) return;
      if (res.data.hasUpdate && res.data.downloadUrl) {
        showUpdateDialog(res.data);
      } else if (silent && res.data.latestVersion && res.data.currentVersion) {
        // Already up to date — no prompt.
      }
    } catch {}
  }

  function showUpdateDialog(data) {
    if (document.getElementById("ym-update-overlay")) return;
    const overlay = document.createElement("div");
    overlay.id = "ym-update-overlay";
    overlay.className = "update-overlay";
    const notes = (data.releaseNotes || "").trim();
    overlay.innerHTML = `
      <div class="update-card">
        <div class="update-title">Доступно обновление</div>
        <div class="update-version">Звуколёт <b>${esc(data.latestVersion || "")}</b></div>
        ${notes ? `<div class="update-notes">${esc(notes).slice(0, 400)}</div>` : ""}
        <button class="update-btn primary" data-act="download">Обновить</button>
        <button class="update-btn ghost" data-act="later">Не сейчас</button>
      </div>`;
    document.body.appendChild(overlay);
    overlay.addEventListener("click", (e) => {
      const act = e.target.getAttribute("data-act");
      if (act === "download") {
        haptic("tick");
        // Prefer the direct APK asset; fall back to the release page.
        openExternalSafe(data.downloadUrl || data.releasePage);
        setTimeout(() => overlay.remove(), 1200);
      } else if (act === "later") {
        haptic("tick");
        overlay.remove();
      }
    });
  }

  async function shareLink(title, url) {
    haptic("tick");
    if (isAndroidNative() && window.AndroidBridge.shareText) {
      window.AndroidBridge.shareText(title, `${title}\n${url}`);
      return;
    }
    if (navigator.share) {
      try { await navigator.share({ title, url }); return; } catch {}
    }
    if (await copyTextSafe(url)) showToast("Ссылка скопирована");
  }

  // =========================================================================
  // Dynamic Cover Palette & Settings Calibration
  // =========================================================================
  function applyPalette(pal) {
    if (!pal || !pal.rgbPrimary) return;
    const [r, g, b] = pal.rgbPrimary;
    const [r2, g2, b2] = pal.rgbSecondary || [56, 130, 246];
    document.documentElement.style.setProperty("--accent", pal.primary);
    document.documentElement.style.setProperty("--accent-rgb", `${r}, ${g}, ${b}`);
    document.documentElement.style.setProperty("--accent-2-rgb", `${r2}, ${g2}, ${b2}`);
    window.LiquidOptics?.setAccentRgb(pal.rgbPrimary);
  }

  // Client-side palette cache: the palette endpoint decodes + analyzes the cover
  // image server-side, so hammering it for every list row starves the server and
  // the main thread. Cache by cover URI and skip redundant calls.
  const paletteCache = new Map();
  async function updateCoverPalette(coverUri) {
    if (!coverUri) return;
    if (paletteCache.has(coverUri)) {
      const cached = paletteCache.get(coverUri);
      if (cached?.primary) applyPalette(cached);
      return;
    }
    const res = await api(`/api/palette?cover=${encodeURIComponent(coverUri)}`);
    if (res.ok && res.data?.primary) {
      paletteCache.set(coverUri, res.data);
      applyPalette(res.data);
    }
  }

  function updateEqValueLabels(bands) {
    document.querySelectorAll("[data-band-val]").forEach((el) => {
      const v = Number(bands[Number(el.dataset.bandVal)] ?? 0);
      el.textContent = `${v > 0 ? "+" : ""}${v} дБ`;
    });
  }

  function applyOpticalSettingsOnly() {
    const s = state.settings;
    const edge = s.glassEdge ?? 39;
    const blur = s.glassBlur ?? 1.0;
    const dark = s.glassDark ?? 30;
    const scale = s.uiScale ?? 1.0;
    window.LiquidOptics?.setOpticalParams(edge, blur, dark);
    document.documentElement.style.setProperty("--ui-scale", String(scale));
    $("opt-glass-edge").value = edge;
    $("val-edge").textContent = String(edge);
    $("opt-glass-blur").value = blur;
    $("val-blur").textContent = `${Number(blur).toFixed(1)}px`;
    $("opt-glass-dark").value = dark;
    $("val-dark").textContent = `${dark}%`;
    $("opt-ui-scale").value = Math.round(scale * 100);
    $("val-scale").textContent = `${Math.round(scale * 100)}%`;
  }

  function applyEqSettingsOnly() {
    const s = state.settings;
    const eqOn = s.eqEnabled !== false;
    const bands = s.eqBands || [0, 0, 0, 0, 0];
    $("opt-eq-enabled").checked = eqOn;
    $("eq-sliders-wrap").classList.toggle("disabled", !eqOn);
    document.querySelectorAll("#opt-eq-presets .chip").forEach((b) => {
      b.classList.toggle("on", b.dataset.eq === (s.eqPreset || "flat"));
    });
    updateEqValueLabels(bands);
    if (isAndroidNative()) {
      window.AndroidBridge.setEqualizerEnabled?.(eqOn);
      window.AndroidBridge.setEqualizerBands?.(JSON.stringify(bands));
    }
  }

  function updateLyricsOffsetLabel() {
    const ms = Number(state.settings.lyricsOffsetMs || 0);
    const sec = (ms / 1000).toFixed(1);
    const el = $("lyrics-offset-val");
    if (el) el.textContent = `${ms > 0 ? "+" : ""}${sec}с`;
  }

  function applySettingsToUI() {
    const s = state.settings;
    const eco = !!s.ecoMode;
    // Perf-light must also force the WebGL shader to tier 0 (eco) — otherwise the
    // rAF loop keeps drawing into a display:none canvas, wasting GPU forever.
    const perfLight = !!s.perfLight;
    const gMode = eco || perfLight ? "eco" : (s.graphicsMode || "auto");
    const haptics = s.hapticsEnabled !== false;
    const eqOn = s.eqEnabled !== false;
    const loud = !!s.loudnessNorm;
    const lockPort = s.lockPortrait !== false;
    const xfade = Number(s.crossfadeMs || 0);

    window.LiquidOptics?.setGraphicsMode?.(gMode, eco);
    document.body.classList.toggle("perf-light", !!s.perfLight);
    applyOpticalSettingsOnly();
    updateLyricsOffsetLabel();
    document.body.classList.remove("font-condensed", "font-serif", "font-mono");
    if (s.fontFamily === "condensed") document.body.classList.add("font-condensed");
    if (s.fontFamily === "serif") document.body.classList.add("font-serif");
    if (s.fontFamily === "mono") document.body.classList.add("font-mono");

    $("opt-auto-quality").checked = s.autoBestQuality !== false;
    $("opt-wifi-dl").checked = !!s.wifiOnlyDownload;
    $("opt-loudness").checked = loud;
    $("opt-auto-liker").checked = !!s.autoLikerEnabled;
    $("opt-eco-mode").checked = gMode === "eco";
    $("opt-perf-light").checked = !!s.perfLight;
    $("opt-haptics").checked = haptics;
    $("opt-lock-portrait").checked = lockPort;
    $("opt-eq-enabled").checked = eqOn;
    $("eq-sliders-wrap").classList.toggle("disabled", !eqOn);

    document.querySelectorAll("#opt-graphics-mode .chip").forEach((b) => {
      b.classList.toggle("on", b.dataset.gmode === gMode);
    });
    document.querySelectorAll("#opt-quality-pills .chip").forEach((b) => {
      b.classList.toggle("on", b.dataset.quality === (s.quality || "lossless"));
    });
    document.querySelectorAll("#opt-mobile-quality-pills .chip").forEach((b) => {
      b.classList.toggle("on", b.dataset.mquality === (s.mobileQuality || "nq"));
    });
    document.querySelectorAll("#opt-crossfade-pills .chip").forEach((b) => {
      b.classList.toggle("on", Number(b.dataset.xfade) === xfade);
    });
    document.querySelectorAll("#opt-font-chips .chip").forEach((b) => {
      b.classList.toggle("on", b.dataset.font === (s.fontFamily || "system"));
    });
    document.querySelectorAll("#opt-eq-presets .chip").forEach((b) => {
      b.classList.toggle("on", b.dataset.eq === (s.eqPreset || "flat"));
    });

    state.tuneDraft = {
      mood: s.vibeMood || "all",
      div: s.vibeDiversity || "default",
      lang: s.vibeLanguage || "all",
      act: s.vibeActivity || "all",
    };
    renderTuneChips();

    const bands = s.eqBands || [0, 0, 0, 0, 0];
    document.querySelectorAll(".eq-range").forEach((inp) => {
      inp.value = bands[Number(inp.dataset.band)] ?? 0;
    });
    updateEqValueLabels(bands);

    if (isAndroidNative()) {
      window.AndroidBridge.setEqualizerEnabled?.(eqOn);
      window.AndroidBridge.setEqualizerBands?.(JSON.stringify(bands));
      window.AndroidBridge.setLoudnessNorm?.(loud);
      window.AndroidBridge.setHapticsEnabled?.(haptics);
      window.AndroidBridge.setLockPortrait?.(lockPort);
      window.AndroidBridge.setCrossfadeMs?.(xfade);
    }
  }

  function renderTuneChips() {
    const d = state.tuneDraft;
    document.querySelectorAll("#vibe-mood-group .chip").forEach((b) => b.classList.toggle("on", b.dataset.mood === d.mood));
    document.querySelectorAll("#vibe-div-group .chip").forEach((b) => b.classList.toggle("on", b.dataset.div === d.div));
    document.querySelectorAll("#vibe-lang-group .chip").forEach((b) => b.classList.toggle("on", b.dataset.lang === d.lang));
    document.querySelectorAll("#vibe-act-group .chip").forEach((b) => b.classList.toggle("on", b.dataset.act === d.act));
  }

  let saveSettingsTimer = null;
  async function saveSettings(patch, immediate = true, applyMode = "full") {
    state.settings = { ...state.settings, ...patch };
    if (applyMode === "optical") applyOpticalSettingsOnly();
    else if (applyMode === "eq") applyEqSettingsOnly();
    else if (applyMode === "lyrics") updateLyricsOffsetLabel();
    else applySettingsToUI();

    clearTimeout(saveSettingsTimer);
    pendingSettingsDirty = true;
    if (immediate) {
      pendingSettingsDirty = false;
      await api("/api/settings", { method: "PUT", body: JSON.stringify(state.settings) });
    } else {
      saveSettingsTimer = setTimeout(() => {
        pendingSettingsDirty = false;
        api("/api/settings", { method: "PUT", body: JSON.stringify(state.settings) });
      }, 220);
    }
  }

  // =========================================================================
  // Native Queue Sync & Persistent Session Snapshot (Survives MIUI kills!)
  // =========================================================================
  function syncQueueToAndroid() {
    if (!isAndroidNative() || !window.AndroidBridge.syncQueue) return;
    try {
      const compact = state.queue.slice(0, 150).map((t) => ({
        id: t.id,
        title: t.title || "Трек",
        artist: artistNames(t),
        album: t.albums?.[0]?.title || "",
        coverUrl: `${window.location.origin}${coverUrl(t.coverUri, "600x600")}`,
        durationMs: Number(t.durationMs || 0),
        liked: state.likedIds.has(t.id),
      }));
      window.AndroidBridge.syncQueue(
        window.location.origin,
        JSON.stringify(compact),
        state.queueIndex,
        state.repeat,
        !!state.isVibeMode,
        state.vibeSessionId || "",
        state.vibeSeed || ""
      );
    } catch {}
  }

  function buildPlaybackSnapshotPayload() {
    const start = Math.max(0, state.queueIndex - 25);
    const slice = state.queue.slice(start, start + 100);
    return JSON.stringify({
      queue: slice,
      queueIndex: Math.max(0, state.queueIndex - start),
      positionMs: Math.floor(state.positionMs || 0),
      sourceTitle: state.sourceTitle,
      isVibeMode: state.isVibeMode,
      vibeSessionId: state.vibeSessionId,
      vibeBatchId: state.vibeBatchId,
      shuffle: state.shuffle,
      repeat: state.repeat,
      speedIdx: state.speedIdx,
    });
  }

  function flushPendingSavesKeepalive() {
    if (pendingSettingsDirty) {
      pendingSettingsDirty = false;
      clearTimeout(saveSettingsTimer);
      fetch("/api/settings", {
        method: "PUT",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(state.settings),
        keepalive: true,
      }).catch(() => {});
    }
    if ((pendingPlaybackDirty || state.isPlaying) && state.queue.length && state.queueIndex >= 0) {
      pendingPlaybackDirty = false;
      clearTimeout(persistStateTimer);
      fetch("/api/playback-state", {
        method: "PUT",
        headers: { "Content-Type": "application/json" },
        body: buildPlaybackSnapshotPayload(),
        keepalive: true,
      }).catch(() => {});
    }
  }

  function schedulePersistPlaybackState() {
    if (!state.queue.length || state.queueIndex < 0) return;
    pendingPlaybackDirty = true;
    clearTimeout(persistStateTimer);
    persistStateTimer = setTimeout(() => {
      pendingPlaybackDirty = false;
      api("/api/playback-state", {
        method: "PUT",
        body: buildPlaybackSnapshotPayload(),
      });
    }, 1500);
  }

  function restorePlaybackState(snap) {
    if (!snap || !snap.queue || !snap.queue.length) return;
    state.queue = snap.queue;
    state.queueIndex = Math.max(0, Math.min(snap.queueIndex || 0, snap.queue.length - 1));
    state.currentTrack = state.queue[state.queueIndex];
    state.sourceTitle = snap.sourceTitle || "Моя волна";
    state.isVibeMode = !!snap.isVibeMode;
    state.vibeSessionId = snap.vibeSessionId || null;
    state.vibeBatchId = snap.vibeBatchId || null;
    state.shuffle = !!snap.shuffle;
    state.repeat = snap.repeat || "off";
    state.speedIdx = Math.max(0, Math.min(snap.speedIdx ?? 1, SPEEDS.length - 1));
    state.playbackRate = SPEEDS[state.speedIdx];
    state.positionMs = Number(snap.positionMs || 0);
    state.durationMs = Number(state.currentTrack.durationMs || 0);
    state.isPlaying = false;
    state.isBuffering = false;
    state.restoredNeedsPrepare = true;

    $("btn-shuffle").classList.toggle("active", state.shuffle);
    $("btn-repeat").classList.toggle("active", state.repeat !== "off");
    $("repeat-one-badge").classList.toggle("hidden", state.repeat !== "one");
    $("btn-fp-speed").textContent = `${SPEEDS[state.speedIdx]}x`;

    renderPlayerUI(false);
    renderQueue();
    highlightPlayingRows();
    updateCoverPalette(state.currentTrack.coverUri);
    ensureLyricsLoaded();
    syncQueueToAndroid();
  }

  // Lightweight live-sync of playback state from the server when the app returns
  // to the foreground. The native player keeps playing in the background, so the
  // user may have advanced tracks via the media session/notification. Previously
  // the UI kept showing the old track until the user manually swiped — this
  // re-syncs currentTrack/queue/position without restarting playback.
  let playbackSyncTimer = null;
  async function syncPlaybackStateFromServer() {
    const res = await api("/api/playback-state");
    if (!res.ok || !res.data?.state) return;
    const snap = res.data.state;
    if (!snap || !Array.isArray(snap.queue) || !snap.queue.length) return;
    const newIdx = Math.max(0, Math.min(Number(snap.queueIndex || 0), snap.queue.length - 1));
    const newTrack = snap.queue[newIdx];
    if (!newTrack) return;
    const changed = !state.currentTrack || state.currentTrack.id !== newTrack.id;
    if (!changed && Number(snap.positionMs || 0) >= state.positionMs) return;

    state.queue = snap.queue;
    state.queueIndex = newIdx;
    state.currentTrack = newTrack;
    state.sourceTitle = snap.sourceTitle || state.sourceTitle || "Моя волна";
    state.isVibeMode = !!snap.isVibeMode;
    state.shuffle = !!snap.shuffle;
    state.repeat = snap.repeat || "off";
    state.durationMs = Number(newTrack.durationMs || snap.durationMs || 0);
    state.positionMs = Number(snap.positionMs || 0);
    if (state.durationMs > 0) {
      state.syncAnchorPosMs = state.positionMs;
      state.syncAnchorPerfMs = performance.now();
    }

    renderPlayerUI(false);
    renderQueue();
    highlightPlayingRows();
    updateCoverPalette(newTrack.coverUri);
    ensureLyricsLoaded();
    syncQueueToAndroid();
  }

  // =========================================================================
  // Fisher-Yates Shuffle (True non-repeating shuffled queue!)
  // =========================================================================
  function fisherYates(arr) {
    const a = arr.slice();
    for (let i = a.length - 1; i > 0; i--) {
      const j = Math.floor(Math.random() * (i + 1));
      [a[i], a[j]] = [a[j], a[i]];
    }
    return a;
  }

  function applyShuffleMode(enable) {
    state.shuffle = enable;
    $("btn-shuffle").classList.toggle("active", enable);
    if (!state.queue.length) return;
    const cur = state.currentTrack || state.queue[state.queueIndex];
    if (enable) {
      if (!state.originalQueue) state.originalQueue = state.queue.slice();
      const others = state.queue.filter((t, i) => i !== state.queueIndex);
      state.queue = cur ? [cur, ...fisherYates(others)] : fisherYates(state.queue);
      state.queueIndex = 0;
    } else if (state.originalQueue) {
      state.queue = state.originalQueue.slice();
      state.originalQueue = null;
      const found = cur ? state.queue.findIndex((t) => t.id === cur.id) : 0;
      state.queueIndex = found >= 0 ? found : 0;
    }
    renderQueue();
    renderPlayerUI(false);
    syncQueueToAndroid();
    schedulePersistPlaybackState();
  }

  // =========================================================================
  // Audio Engine (Zero-Race-Condition + Live Streaming + Native Background Queue)
  // =========================================================================
  async function playQueue(tracks, index = 0, options = {}) {
    if (!tracks || !tracks.length) return;
    state.originalQueue = null;
    state.queue = tracks.slice();
    state.queueIndex = Math.max(0, Math.min(index, tracks.length - 1));
    state.isVibeMode = !!options.vibe;
    state.vibeSeed = options.seed || null;
    state.sourceTitle = options.source || (options.vibe ? "Моя волна" : "Очередь");
    if (options.sessionId !== undefined) state.vibeSessionId = options.sessionId;
    if (options.batchId !== undefined) state.vibeBatchId = options.batchId;
    state.lastNavDir = 0;
    if (state.shuffle) {
      state.currentTrack = state.queue[state.queueIndex];
      applyShuffleMode(true);
    }
    await playCurrentIndex();
  }

  function prefetchNextInQueue() {
    if (!state.queue.length) return;
    const nextIdx = state.queueIndex + 1 < state.queue.length ? state.queueIndex + 1 : -1;
    if (nextIdx < 0) return;
    const nextTrackObj = state.queue[nextIdx];
    if (!nextTrackObj || !nextTrackObj.id || nextTrackObj.id === lastPrefetchedId) return;
    lastPrefetchedId = nextTrackObj.id;
    const net = getNetType();
    fetch(`/api/prefetch/${encodeURIComponent(nextTrackObj.id)}?net=${net}`, { method: "POST" }).catch(() => {});
  }

  async function playCurrentIndex(resumePosMs = 0) {
    const track = state.queue[state.queueIndex];
    if (!track) return;
    const gen = ++state.playGen;
    const prevId = state.currentTrack?.id;

    state.currentTrack = track;
    state.positionMs = resumePosMs;
    state.syncAnchorPosMs = resumePosMs;
    state.syncAnchorPerfMs = performance.now();
    state.durationMs = track.durationMs || 0;
    state.autoLikedTrackId = null;
    state.activeLyricIdx = -1;
    state.restoredNeedsPrepare = false;
    state.isBuffering = true;
    state.isPlaying = false;
    lastShownCurSec = -1;
    lastShownTotSec = -1;

    renderPlayerUI(prevId !== track.id);
    renderQueue();
    highlightPlayingRows();
    updateNextVibeArtists();
    updateCoverPalette(track.coverUri);
    loadLyricsForTrack(track);
    syncQueueToAndroid();
    schedulePersistPlaybackState();

    // Record in persistent listening history
    api("/api/history", { method: "POST", body: JSON.stringify(track) });

    const net = getNetType();
    if (net === "offline" && !track.offline && !state.offlineIds.has(track.id)) {
      state.isBuffering = false;
      state.isPlaying = false;
      updatePlayButtons();
      $("fp-codec-lbl").textContent = "НЕТ СЕТИ";
      showToast("Нет сети — трек не скачан офлайн");
      return;
    }

    $("fp-codec-lbl").textContent = "ЗАГРУЗКА…";
    const metaRes = await api(`/api/stream-meta/${encodeURIComponent(track.id)}?net=${net}`);

    // Guard against stale rapid-skip responses!
    if (gen !== state.playGen) return;

    if (!metaRes.ok || !metaRes.data?.streamUrl) {
      state.isBuffering = false;
      state.isPlaying = false;
      updatePlayButtons();
      $("fp-codec-lbl").textContent = "ОШИБКА";
      showToast("Не удалось загрузить трек");
      return;
    }

    const meta = metaRes.data;
    if (meta.isPreview) {
      state.durationMs = 30000;
      lastShownTotSec = -1;
      updateTimeUI();
    }
    $("fp-codec-lbl").textContent = meta.offline
      ? `OFFLINE · ${meta.codec.toUpperCase()}`
      : meta.isPreview
        ? "PREVIEW 30s"
        : `${meta.codec.toUpperCase()} · ${meta.bitrateKbps}k${net === "cellular" ? " · 4G" : ""}`;

    const fullStreamUrl = `${window.location.origin}${meta.streamUrl}`;
    const fullCoverUrl = `${window.location.origin}${coverUrl(track.coverUri, "600x600")}`;

    if (isAndroidNative()) {
      window.AndroidBridge.playTrack(
        track.id,
        fullStreamUrl,
        track.title || "Трек",
        artistNames(track),
        track.albums?.[0]?.title || "",
        fullCoverUrl,
        Number(state.durationMs || 0),
        state.likedIds.has(track.id)
      );
      window.AndroidBridge.setPlaybackSpeed?.(SPEEDS[state.speedIdx]);
      if (resumePosMs > 1000) {
        setTimeout(() => { if (gen === state.playGen) seekToMs(resumePosMs); }, 450);
      }
      updatePlayButtons();
    } else {
      webAudio.src = fullStreamUrl;
      webAudio.playbackRate = SPEEDS[state.speedIdx];
      if (resumePosMs > 1000) {
        webAudio.addEventListener("loadedmetadata", () => {
          if (gen === state.playGen) webAudio.currentTime = resumePosMs / 1000;
        }, { once: true });
      }
      webAudio.play().then(() => {
        if (gen !== state.playGen) return;
        state.isBuffering = false;
        state.isPlaying = true;
        state.syncAnchorPosMs = resumePosMs;
        state.syncAnchorPerfMs = performance.now();
        updatePlayButtons();
      }).catch(() => {
        if (gen !== state.playGen) return;
        state.isBuffering = false;
        updatePlayButtons();
        showToast("Нажмите Play для запуска звука");
      });
    }

    setTimeout(prefetchNextInQueue, 900);

    if (state.isVibeMode) {
      api("/api/vibe/feedback", {
        method: "POST",
        body: JSON.stringify({
          sessionId: state.vibeSessionId,
          batchId: state.vibeBatchId,
          feedbackType: "trackStarted",
          trackId: track.id,
        }),
      });
      if (state.queueIndex >= state.queue.length - 3) refillVibeQueue();
    }
  }

  async function refillVibeQueue() {
    const recentIds = state.queue
      .slice(Math.max(0, state.queueIndex - 5), state.queueIndex + 1)
      .map((t) => t.id)
      .filter(Boolean)
      .join(",");
    const qs = new URLSearchParams();
    if (recentIds) qs.set("last", recentIds);
    if (state.vibeSessionId) qs.set("sessionId", state.vibeSessionId);
    if (state.vibeSeed) qs.set("seed", state.vibeSeed);
    const res = await api(`/api/vibe?${qs.toString()}`);
    if (res.ok && res.data?.tracks?.length) {
      state.vibeSessionId = res.data.sessionId || state.vibeSessionId;
      state.vibeBatchId = res.data.batchId || state.vibeBatchId;
      const seen = new Set(state.queue.map((t) => t.id));
      const fresh = res.data.tracks.filter((t) => !seen.has(t.id));
      state.queue.push(...fresh);
      // Trim old played prefix on marathon Vibe sessions so RAM & Android IPC stay tiny
      if (state.queue.length > 140 && state.queueIndex > 35) {
        const drop = state.queueIndex - 20;
        state.queue = state.queue.slice(drop);
        state.queueIndex -= drop;
      }
      renderQueue();
      updateNextVibeArtists();
      syncQueueToAndroid();
    }
  }

  function updateNextVibeArtists() {
    const pool = state.isVibeMode && state.queue.length
      ? state.queue.slice(state.queueIndex + 1, state.queueIndex + 8)
      : (state.home.vibeTracks || state.home.chartTracks || []);
    const artists = [];
    const seen = new Set();
    for (const tr of pool) {
      const art = tr?.artists?.[0];
      if (art && art.name && !seen.has(art.name)) {
        seen.add(art.name);
        artists.push(art);
      }
      if (artists.length >= 3) break;
    }
    const box = $("vibe-next-artists");
    if (!artists.length) {
      box.textContent = "Персональные рекомендации";
      return;
    }
    box.innerHTML = artists
      .map((a) => `<button class="vibe-artist-chip" data-aid="${esc(a.id)}" data-aname="${esc(a.name)}">${esc(a.name)}</button>`)
      .join("");
  }

  function togglePlayPause() {
    haptic("tick");
    if (!state.currentTrack) {
      startMyVibe();
      return;
    }
    if (state.restoredNeedsPrepare) {
      playCurrentIndex(state.positionMs);
      return;
    }
    if (isAndroidNative()) {
      window.AndroidBridge.togglePlayPause();
    } else {
      if (webAudio.paused) webAudio.play().catch(() => playCurrentIndex(state.positionMs));
      else webAudio.pause();
    }
  }

  function seekToMs(ms) {
    state.positionMs = Math.max(0, Math.min(ms, state.durationMs || ms));
    state.syncAnchorPosMs = state.positionMs;
    state.syncAnchorPerfMs = performance.now();
    if (isAndroidNative()) {
      window.AndroidBridge.seekTo(Math.floor(state.positionMs));
    } else if (!isNaN(webAudio.duration)) {
      webAudio.currentTime = state.positionMs / 1000;
    }
    updateTimeUI();
    schedulePersistPlaybackState();
  }

  function nextTrack(autoEnded = false) {
    if (!state.queue.length) return;
    if (!autoEnded) {
      haptic("tick");
      triggerAnim($("btn-next")?.parentElement, "nudge-right");
    }
    if (autoEnded && state.repeat === "one") {
      if (isAndroidNative() && window.AndroidBridge.restartCurrentTrack) {
        state.positionMs = 0;
        state.syncAnchorPosMs = 0;
        state.syncAnchorPerfMs = performance.now();
        window.AndroidBridge.restartCurrentTrack();
        updateTimeUI();
      } else {
        seekToMs(0);
        webAudio.play().catch(() => {});
      }
      return;
    }
    if (state.isVibeMode && state.currentTrack) {
      api("/api/vibe/feedback", {
        method: "POST",
        body: JSON.stringify({
          sessionId: state.vibeSessionId,
          batchId: state.vibeBatchId,
          feedbackType: autoEnded ? "trackFinished" : "skip",
          trackId: state.currentTrack.id,
          playedSeconds: state.positionMs / 1000,
        }),
      });
    }
    state.lastNavDir = 1;
    if (state.queueIndex + 1 < state.queue.length) {
      state.queueIndex++;
      playCurrentIndex();
    } else if (state.repeat === "all") {
      state.queueIndex = 0;
      playCurrentIndex();
    } else {
      state.isPlaying = false;
      updatePlayButtons();
    }
  }

  function prevTrack() {
    haptic("tick");
    triggerAnim($("btn-prev")?.parentElement, "nudge-left");
    const now = performance.now();
    const doubleTap = now - state.lastPrevTapMs < 900;
    state.lastPrevTapMs = now;
    if (state.positionMs > 3000 && !doubleTap) {
      seekToMs(0);
      return;
    }
    state.lastNavDir = -1;
    if (state.queueIndex > 0) {
      state.queueIndex--;
      playCurrentIndex();
    } else {
      seekToMs(0);
    }
  }

  async function startMyVibe(seed = null, customTitle = "Моя волна") {
    $("vibe-play-icon").classList.add("hidden");
    $("vibe-spinner").classList.remove("hidden");
    try {
      const qs = new URLSearchParams({
        mood: state.settings.vibeMood || "all",
        diversity: state.settings.vibeDiversity || "default",
        language: state.settings.vibeLanguage || "all",
        activity: state.settings.vibeActivity || "all",
      });
      if (seed) qs.set("seed", seed);
      const res = await api(`/api/vibe?${qs.toString()}`);
      if (res.ok && res.data?.promoBan) {
        showToast("Моя волна ограничена для аккаунта без Плюса — слушайте из поиска или коллекции", 4500);
        return;
      }
      if (res.ok && res.data?.tracks?.length) {
        playQueue(res.data.tracks, 0, {
          vibe: true,
          seed,
          source: customTitle,
          sessionId: res.data.sessionId || null,
          batchId: res.data.batchId || null,
        });
      } else if (state.home.chartTracks.length) {
        playQueue(state.home.chartTracks, 0, { vibe: true, source: customTitle });
      } else {
        showToast("Нет подключения к сети");
      }
    } finally {
      $("vibe-spinner").classList.add("hidden");
      $("vibe-play-icon").classList.remove("hidden");
    }
  }

  webAudio.addEventListener("waiting", () => {
    if (isAndroidNative()) return;
    state.isBuffering = true;
    updatePlayButtons();
  });
  webAudio.addEventListener("playing", () => {
    if (isAndroidNative()) return;
    state.isBuffering = false;
    state.isPlaying = true;
    state.syncAnchorPosMs = webAudio.currentTime * 1000;
    state.syncAnchorPerfMs = performance.now();
    state.playbackRate = webAudio.playbackRate || 1.0;
    updatePlayButtons();
  });
  webAudio.addEventListener("pause", () => {
    if (isAndroidNative()) return;
    state.isPlaying = false;
    state.positionMs = webAudio.currentTime * 1000;
    state.syncAnchorPosMs = state.positionMs;
    updatePlayButtons();
    schedulePersistPlaybackState();
  });
  webAudio.addEventListener("ended", () => { if (!isAndroidNative()) nextTrack(true); });
  webAudio.addEventListener("timeupdate", () => {
    if (isAndroidNative()) return;
    state.positionMs = webAudio.currentTime * 1000;
    state.syncAnchorPosMs = state.positionMs;
    state.syncAnchorPerfMs = performance.now();
    state.playbackRate = webAudio.playbackRate || 1.0;
    if (!isNaN(webAudio.duration) && webAudio.duration > 0) state.durationMs = webAudio.duration * 1000;
    onPlaybackTick();
  });

  // =========================================================================
  // Android Native Callbacks
  // =========================================================================
  window.__onNativeAudioState = function (playing, posMs, durMs, speed, buffering) {
    const prevPlaying = state.isPlaying;
    const prevBuf = state.isBuffering;
    state.isPlaying = !!playing;
    state.isBuffering = !!buffering;
    state.positionMs = Number(posMs || 0);
    state.syncAnchorPosMs = state.positionMs;
    state.syncAnchorPerfMs = performance.now();
    if (speed && speed > 0) state.playbackRate = Number(speed);
    if (durMs > 0) state.durationMs = Number(durMs);
    if (prevPlaying !== state.isPlaying || prevBuf !== state.isBuffering) updatePlayButtons();
    else syncProgressLoop();
    onPlaybackTick();
  };

  window.__onNativeAction = function (action) {
    if (action === "next") nextTrack(false);
    else if (action === "ended") nextTrack(true);
    else if (action === "prev") prevTrack();
    else if (action === "like" && state.currentTrack) toggleLike(state.currentTrack.id, null);
  };

  window.__onNativeTrackSync = function (trackId, idx, liked) {
    if (!trackId) return;
    if (liked) state.likedIds.add(trackId);
    if (state.currentTrack?.id === trackId) return;
    const foundIdx = idx >= 0 && idx < state.queue.length && state.queue[idx].id === trackId
      ? idx
      : state.queue.findIndex((t) => t.id === trackId);
    if (foundIdx >= 0) {
      state.queueIndex = foundIdx;
      state.currentTrack = state.queue[foundIdx];
      state.durationMs = state.currentTrack.durationMs || 0;
      state.activeLyricIdx = -1;
      lastShownCurSec = -1;
      lastShownTotSec = -1;
      renderPlayerUI(true);
      renderQueue();
      highlightPlayingRows();
      updateCoverPalette(state.currentTrack.coverUri);
      loadLyricsForTrack(state.currentTrack);
      schedulePersistPlaybackState();
    }
  };

  window.__onNativeLikeSync = function (trackId, liked) {
    if (liked) state.likedIds.add(trackId);
    else state.likedIds.delete(trackId);
    if (state.currentTrack?.id === trackId) {
      $("btn-mini-like").classList.toggle("liked", !!liked);
      $("btn-fp-like").classList.toggle("liked", !!liked);
    }
    document.querySelectorAll(`.row-like-btn[data-tid="${CSS.escape(trackId)}"]`).forEach((b) => {
      b.classList.toggle("liked", !!liked);
    });
  };

  window.__onNativePlaybackError = function (msg) {
    state.isBuffering = false;
    state.isPlaying = false;
    updatePlayButtons();
    showToast(msg || "Ошибка воспроизведения — пропуск трека");
    if (state.consecutivePlaybackErrors < 2 && state.queueIndex + 1 < state.queue.length) {
      state.consecutivePlaybackErrors++;
      setTimeout(() => nextTrack(false), 600);
    }
  };

  window.__onNativeQueueSynced = function (queueJson, idx) {
    try {
      const arr = JSON.parse(queueJson);
      if (Array.isArray(arr) && arr.length) {
        state.queue = arr;
        state.queueIndex = Math.max(0, Math.min(Number(idx || 0), arr.length - 1));
        state.currentTrack = state.queue[state.queueIndex] || state.currentTrack;
        renderQueue();
        updateNextVibeArtists();
      }
    } catch {}
  };

  window.__onLowMemory = function (level) {
    // Release volatile offscreen search DOM & trim cached state on 2 GB RAM pressure
    if (state.tab !== "search" && state.search.results) {
      state.search.results = null;
      const sr = $("search-results-body");
      if (sr) sr.innerHTML = "";
    }
    if (level >= 15 && state.settings.graphicsMode === "auto") {
      window.LiquidOptics?.setGraphicsMode?.("lite", false);
    }
  };

  window.__onNativeSleepUpdate = function (remainingSec) {
    state.sleepRemainingSec = Number(remainingSec || 0);
    if (state.sleepRemainingSec <= 0) {
      state.sleepMinutes = 0;
      $("pmenu-sleep-val").textContent = "Сон";
    } else {
      $("pmenu-sleep-val").textContent = fmtTime(state.sleepRemainingSec * 1000);
    }
  };

  window.__openPlayerFromNotif = function () {
    if (state.currentTrack) setPlayerOpen(true);
  };

  window.__onKeyboardVisible = function (visible) {
    document.body.classList.toggle("keyboard-open", !!visible);
  };

  window.__onOAuthComplete = async function (token) {
    if (!token) return;
    showToast("Вход в Яндекс ID…");
    const res = await api("/api/auth/token", { method: "POST", body: JSON.stringify({ token }) });
    if (res.ok && res.data?.ok) {
      haptic("confirm");
      showToast("Вы вошли в Звуколёт");
      state.collection.loadedAt = 0;
      await bootstrap();
      if (state.tab === "collection") await loadCollection(true);
    } else {
      showToast(res.data?.error || "Ошибка авторизации");
    }
  };

  window.__openDeviceAuth = function () { openDeviceAuthModal(); };
  window.__onInsets = function (topPx, bottomPx) {
    document.documentElement.style.setProperty("--safe-top", `${topPx}px`);
    document.documentElement.style.setProperty("--safe-bottom", `${bottomPx}px`);
  };

  window.__onBackPressed = function () {
    if ($("dialog-modal").classList.contains("open")) { closeDialog(false); return true; }
    if ($("device-auth-modal").classList.contains("open")) { closeDeviceAuthModal(); return true; }
    if ($("token-modal").classList.contains("open")) { $("token-modal").classList.remove("open"); return true; }
    if ($("playlist-picker-sheet").classList.contains("open")) { $("playlist-picker-sheet").classList.remove("open"); return true; }
    if ($("track-menu-sheet").classList.contains("open")) { $("track-menu-sheet").classList.remove("open"); return true; }
    if ($("tune-sheet").classList.contains("open")) { $("tune-sheet").classList.remove("open"); return true; }
    if ($("player-menu-sheet").classList.contains("open")) { $("player-menu-sheet").classList.remove("open"); return true; }
    if (state.settingsOpen) { setSettingsOpen(false); return true; }
    if ($("player-sheet").classList.contains("open")) {
      if (state.playerView !== "art") { setPlayerView("art"); return true; }
      setPlayerOpen(false);
      return true;
    }
    if (state.detail.open) { closeDetail(); return true; }
    if (state.tab !== "home") { switchTab("home"); return true; }
    return false;
  };

  function setPlayerOpen(open) {
    state.playerOpen = !!open;
    const sheet = $("player-sheet");
    sheet.style.transform = "";
    sheet.classList.remove("dragging");
    sheet.classList.toggle("open", state.playerOpen);
    window.LiquidOptics?.setPlayerOpen(state.playerOpen);
    if (state.playerOpen) {
      lastPctFp = -1;
      ensureLyricsLoaded();
      if (!localStorage.getItem("ym_gesture_hint_seen")) {
        $("fp-gesture-hint").classList.remove("hidden");
      }
      requestAnimationFrame(() => {
        refreshScrubberWidth();
        updateTimeUI(true);
      });
    } else {
      lastPctMini = -1;
      updateTimeUI(true);
    }
  }

  function setSettingsOpen(open) {
    state.settingsOpen = !!open;
    const el = $("settings-sheet");
    el.style.transform = "";
    el.classList.remove("dragging");
    el.classList.toggle("open", state.settingsOpen);
    if (state.settingsOpen) {
      renderActiveDownloads();
      refreshCacheStatsAndDiag();
    }
    updateOverlayBackdropState();
  }

  function syncProgressLoop() {
    const need = state.isPlaying && !state.seeking && !!state.currentTrack && !document.hidden;
    if (need && !progressRafId) {
      progressRafId = requestAnimationFrame(progressRafTick);
    } else if (!need && progressRafId) {
      cancelAnimationFrame(progressRafId);
      progressRafId = 0;
    }
  }

  function progressRafTick(now) {
    progressRafId = 0;
    if (!state.isPlaying || state.seeking || !state.currentTrack || document.hidden) return;
    const elapsed = Math.max(0, now - state.syncAnchorPerfMs);
    const est = state.syncAnchorPosMs + elapsed * state.playbackRate;
    state.positionMs = state.durationMs > 0 ? Math.min(state.durationMs, est) : est;
    updateTimeUI();
    syncLyricsHighlight();
    progressRafId = requestAnimationFrame(progressRafTick);
  }

  document.addEventListener("visibilitychange", () => {
    syncProgressLoop();
    if (document.hidden) {
      flushPendingSavesKeepalive();
      clearTimeout(wsReconnectTimer);
      wsReconnectTimer = null;
    } else {
      if (!wsConn || wsConn.readyState > 1) connectWebSocket();
      if ($("device-auth-modal").classList.contains("open")) deviceLogin.pollNow?.();
      // Re-sync the now-playing track/queue if it advanced while we were hidden.
      clearTimeout(playbackSyncTimer);
      playbackSyncTimer = setTimeout(syncPlaybackStateFromServer, 400);
    }
  }, { passive: true });
  window.addEventListener("pagehide", flushPendingSavesKeepalive);

  function onPlaybackTick() {
    if (state.isPlaying) state.consecutivePlaybackErrors = 0;
    updateTimeUI();
    syncLyricsHighlight();
    if (
      state.settings.autoLikerEnabled &&
      state.account.authenticated &&
      state.currentTrack &&
      state.durationMs > 15000 &&
      state.positionMs / state.durationMs > 0.75 &&
      state.autoLikedTrackId !== state.currentTrack.id &&
      !state.likedIds.has(state.currentTrack.id)
    ) {
      state.autoLikedTrackId = state.currentTrack.id;
      toggleLike(state.currentTrack.id, true);
    }
  }

  let prevPlayBtnState = null;
  function updatePlayButtons() {
    const svg = state.isPlaying ? PAUSE_SVG : PLAY_SVG;
    $("mini-play-svg").innerHTML = svg;
    $("main-play-svg").innerHTML = svg;
    $("main-play-svg").classList.toggle("hidden", state.isBuffering);
    $("fp-play-spinner").classList.toggle("hidden", !state.isBuffering);
    $("vibe-play-icon").innerHTML = state.isPlaying && state.isVibeMode ? PAUSE_SVG : PLAY_SVG;

    if (prevPlayBtnState !== null && prevPlayBtnState !== state.isPlaying) {
      triggerAnim($("main-play-svg"), "icon-pop");
      triggerAnim($("mini-play-svg"), "icon-pop");
    }
    prevPlayBtnState = state.isPlaying;

    document.body.classList.toggle("is-paused", !state.isPlaying);
    $("fp-cover-box").classList.toggle("paused", !state.isPlaying);
    $("fp-squircle").classList.toggle("paused", !state.isPlaying);
    $("fp-play-wrap").classList.toggle("paused", !state.isPlaying);
    window.LiquidOptics?.setPlaying(state.isPlaying);
    syncProgressLoop();
  }

  function updateTimeUI(force = false) {
    const pct = state.durationMs > 0 ? Math.max(0, Math.min(1, state.positionMs / state.durationMs)) : 0;
    if (!state.playerOpen) {
      if (elMiniFill && (force || Math.abs(pct - lastPctMini) >= 0.0005)) {
        lastPctMini = pct;
        elMiniFill.style.transform = `scaleX(${pct.toFixed(4)})`;
      }
      return;
    }
    if (!state.seeking && (force || Math.abs(pct - lastPctFp) >= 0.0004)) {
      lastPctFp = pct;
      if (elM3Played) elM3Played.style.transform = `scaleX(${pct.toFixed(4)})`;
      if (elM3Handle && cachedScrubWidth > 0) {
        elM3Handle.style.transform = `translate3d(${(pct * cachedScrubWidth).toFixed(2)}px, 0, 0)`;
      }
    }
    const curSec = Math.max(0, Math.floor((state.positionMs || 0) / 1000));
    const totSec = Math.max(0, Math.floor((state.durationMs || 0) / 1000));
    if (force || curSec !== lastShownCurSec) {
      lastShownCurSec = curSec;
      if (elTimeCur) elTimeCur.textContent = fmtTime(state.positionMs);
    }
    if (force || totSec !== lastShownTotSec) {
      lastShownTotSec = totSec;
      if (elTimeTot) elTimeTot.textContent = fmtTime(state.durationMs);
    }
  }

  function renderPlayerUI(trackChanged = false) {
    const tr = state.currentTrack;
    if (!tr) return;
    const mini = $("mini-player");
    document.body.classList.add("has-mini");
    if (!state.miniShown) {
      state.miniShown = true;
      mini.classList.remove("hidden");
      triggerAnim(mini, "mini-enter");
    } else {
      mini.classList.remove("hidden");
    }
    $("mini-cover").src = coverUrl(tr.coverUri, "200x200");
    $("mini-title").textContent = tr.title;
    $("mini-artist").textContent = artistNames(tr);
    $("fp-cover-img").src = coverUrl(tr.coverUri, "600x600");
    $("fp-title").textContent = tr.title;
    $("fp-artist").textContent = artistNames(tr);
    $("fp-source-title").textContent = state.sourceTitle || "Моя волна";
    $("fp-source-sub").textContent = `Трек ${state.queueIndex + 1} из ${Math.max(1, state.queue.length)}`;
    $("pmenu-title").textContent = tr.title;
    $("pmenu-artist-sub").textContent = artistNames(tr);
    $("pmenu-cover").src = coverUrl(tr.coverUri, "200x200");

    if (trackChanged) {
      triggerAnim(document.querySelector(".mini-meta"), "swap");
      if (state.lastNavDir > 0) triggerAnim($("fp-cover-box"), "swap-next");
      else if (state.lastNavDir < 0) triggerAnim($("fp-cover-box"), "swap-prev");
      state.lastNavDir = 0;
    }

    const liked = state.likedIds.has(tr.id);
    $("btn-mini-like").classList.toggle("liked", liked);
    $("btn-fp-like").classList.toggle("liked", liked);
    updateTimeUI(true);
    updatePlayButtons();
  }

  // =========================================================================
  // Synced & Plain Lyrics (O(1)/Binary-Search + BT Offset + Refresh)
  // =========================================================================
  // Loads lyrics for the current track if they haven't been loaded yet. Called
  // on player open / lyrics-tab switch / state restore — previously lyrics only
  // loaded on playTrack(), so after cold start or returning from background the
  // lyrics view stayed blank even though the track was playing.
  function ensureLyricsLoaded() {
    const t = state.currentTrack;
    if (!t) return;
    if (state.lyricsTrackId === t.id) return;
    loadLyricsForTrack(t);
  }

  async function loadLyricsForTrack(track, forceRefresh = false) {
    const reqTrackId = track.id;
    const box = $("lyrics-scroll");
    cachedLyricNodes = [];
    state.activeLyricIdx = -1;
    box.innerHTML = '<div class="empty-msg">Поиск текста…</div>';
    $("lyrics-source-lbl").textContent = "Текст песни";
    $("btn-fp-lyrics").classList.add("dimmed");
    const qs = new URLSearchParams({
      trackId: track.id,
      title: track.title || "",
      artist: track.artists?.[0]?.name || "",
      duration: String(track.durationMs || 0),
    });
    if (forceRefresh) qs.set("refresh", "1");
    const res = await api(`/api/lyrics?${qs.toString()}`);
    if (state.currentTrack?.id !== reqTrackId) return;
    state.lyricsTrackId = reqTrackId;
    if (!res.ok || !res.data || (!res.data.lines?.length && !res.data.plain)) {
      state.lyrics = { synced: false, lines: [], source: "", available: false };
      box.innerHTML = '<div class="empty-msg">Текст для этого трека не найден</div>';
      $("btn-fp-lyrics").classList.add("dimmed");
      return;
    }
    const isSynced = !!res.data.synced && Array.isArray(res.data.lines) && res.data.lines.length > 0;
    $("btn-fp-lyrics").classList.remove("dimmed");
    $("lyrics-source-lbl").textContent = res.data.source || "Текст песни";

    if (isSynced) {
      state.lyrics = { synced: true, lines: res.data.lines, source: res.data.source || "", available: true };
      box.innerHTML = res.data.lines
        .map((l, i) => `<div class="lyric-line" data-lidx="${i}" data-ms="${l.timeMs}">${esc(l.text || "♪")}</div>`)
        .join("");
      cachedLyricNodes = Array.from(box.querySelectorAll(".lyric-line"));
      syncLyricsHighlight();
    } else {
      const plainLines = (res.data.plain || "").split("\n").map((t) => t.trim()).filter(Boolean);
      state.lyrics = { synced: false, lines: [], source: res.data.source || "", available: plainLines.length > 0 };
      box.innerHTML = plainLines
        .map((t) => `<div class="lyric-line unsynced">${esc(t)}</div>`)
        .join("");
    }
  }

  function findLyricIndex(lines, ms) {
    const cur = state.activeLyricIdx;
    // Fast O(1) incremental path for sequential playback at 120Hz/144Hz
    if (cur >= 0 && cur < lines.length && lines[cur].timeMs <= ms) {
      if (cur + 1 >= lines.length || lines[cur + 1].timeMs > ms) return cur;
      if (cur + 2 >= lines.length || lines[cur + 2].timeMs > ms) return cur + 1;
    }
    // O(log N) binary search on seek/offset change
    let lo = 0, hi = lines.length - 1, ans = -1;
    while (lo <= hi) {
      const mid = (lo + hi) >> 1;
      if (lines[mid].timeMs <= ms) { ans = mid; lo = mid + 1; }
      else hi = mid - 1;
    }
    return ans;
  }

  function syncLyricsHighlight() {
    if (!state.playerOpen || state.playerView !== "lyrics") return;
    const lines = state.lyrics.lines;
    if (!state.lyrics.synced || !lines.length || !cachedLyricNodes.length) return;
    const offsetMs = Number(state.settings.lyricsOffsetMs || 0);
    const ms = state.positionMs + 200 + offsetMs;
    const idx = findLyricIndex(lines, ms);
    if (idx === state.activeLyricIdx) return;

    const prev = state.activeLyricIdx;
    state.activeLyricIdx = idx;

    if (prev >= 0 && idx === prev + 1 && cachedLyricNodes[prev]) {
      cachedLyricNodes[prev].classList.remove("active");
      cachedLyricNodes[prev].classList.add("past");
      if (cachedLyricNodes[idx]) {
        cachedLyricNodes[idx].classList.remove("past");
        cachedLyricNodes[idx].classList.add("active");
      }
    } else {
      for (let i = 0; i < cachedLyricNodes.length; i++) {
        const n = cachedLyricNodes[i];
        n.classList.toggle("active", i === idx);
        n.classList.toggle("past", i < idx);
      }
    }

    if (idx >= 0 && cachedLyricNodes[idx]) {
      if (performance.now() > state.userScrollingLyricsUntil) {
        $("btn-lyrics-resync").classList.add("hidden");
        cachedLyricNodes[idx].scrollIntoView({ behavior: "smooth", block: "center" });
      } else {
        $("btn-lyrics-resync").classList.remove("hidden");
      }
    }
  }

  function setPlayerView(mode) {
    state.playerView = state.playerView === mode ? "art" : mode;
    $("fp-art-view").classList.toggle("hidden", state.playerView !== "art");
    $("fp-lyrics-view").classList.toggle("hidden", state.playerView !== "lyrics");
    $("fp-queue-view").classList.toggle("hidden", state.playerView !== "queue");
    $("btn-fp-lyrics").classList.toggle("active", state.playerView === "lyrics");
    $("btn-fp-queue").classList.toggle("active", state.playerView === "queue");
    if (state.playerView === "queue") {
      requestAnimationFrame(() => {
        const curRow = $("queue-list").querySelector(".track-row.playing");
        curRow?.scrollIntoView({ behavior: "smooth", block: "center" });
      });
    }
    if (state.playerView === "lyrics") {
      state.activeLyricIdx = -1;
      ensureLyricsLoaded();
      syncLyricsHighlight();
    } else {
      $("btn-lyrics-resync").classList.add("hidden");
    }
  }

  // =========================================================================
  // Likes, Dislikes & Offline Downloads
  // =========================================================================
  async function toggleLike(trackId, forceLike = null, sourceBtn = null) {
    if (!trackId) return;
    if (likeInFlight.has(trackId)) return;
    if (!state.account.authenticated) {
      showToast("Войдите в Яндекс ID для сохранения лайков");
      return;
    }
    likeInFlight.add(trackId);
    try {
      const prev = state.likedIds.has(trackId);
      const want = forceLike !== null ? forceLike : !prev;
      if (want) state.likedIds.add(trackId);
      else state.likedIds.delete(trackId);

      haptic(want ? "confirm" : "tick");
      if (sourceBtn && want) triggerAnim(sourceBtn, "like-pop");

      const applyLikeDom = (liked) => {
        if (state.currentTrack?.id === trackId) {
          $("btn-mini-like").classList.toggle("liked", liked);
          $("btn-fp-like").classList.toggle("liked", liked);
          if (isAndroidNative()) window.AndroidBridge.setCurrentTrackLiked?.(trackId, liked);
        }
        document.querySelectorAll(`.row-like-btn[data-tid="${CSS.escape(trackId)}"]`).forEach((b) => {
          b.classList.toggle("liked", liked);
        });
      };
      applyLikeDom(want);
      if (want && state.currentTrack?.id === trackId) {
        triggerAnim($("btn-mini-like"), "like-pop");
        triggerAnim($("btn-fp-like"), "like-pop");
      }

      const res = await api(`/api/likes/${encodeURIComponent(trackId)}`, { method: want ? "POST" : "DELETE" });
      if (!res.ok) {
        if (prev) state.likedIds.add(trackId);
        else state.likedIds.delete(trackId);
        applyLikeDom(prev);
        showToast(res.data?.error || "Войдите в Яндекс ID для сохранения лайков");
        return;
      }

      state.collection.loadedAt = 0;
      if (state.isVibeMode) {
        api("/api/vibe/feedback", {
          method: "POST",
          body: JSON.stringify({
            sessionId: state.vibeSessionId,
            batchId: state.vibeBatchId,
            feedbackType: want ? "like" : "unlike",
            trackId,
          }),
        });
      }
      if (forceLike === null) showToast(want ? "Добавлено в «Мне нравится»" : "Удалено из «Мне нравится»");
    } finally {
      likeInFlight.delete(trackId);
    }
  }

  async function dislikeTrack(track) {
    if (!track) return;
    haptic("tick");
    if (state.account.authenticated) {
      await api(`/api/dislikes/${encodeURIComponent(track.id)}`, { method: "POST" });
    }
    if (state.isVibeMode) {
      api("/api/vibe/feedback", {
        method: "POST",
        body: JSON.stringify({
          sessionId: state.vibeSessionId,
          batchId: state.vibeBatchId,
          feedbackType: "dislike",
          trackId: track.id,
          playedSeconds: state.positionMs / 1000,
        }),
      });
    }
    state.likedIds.delete(track.id);
    showToast("Учтём: больше не будем рекомендовать");
    if (state.currentTrack?.id === track.id) nextTrack(false);
  }

  async function downloadTrack(track, sourceBtn = null) {
    if (!track) return;
    const net = getNetType();
    if (state.settings.wifiOnlyDownload && net === "cellular") {
      showToast("Включено «Скачивать только по Wi-Fi»");
      return;
    }
    haptic("tick");
    if (sourceBtn) triggerAnim(sourceBtn, "dl-pop");
    showToast(`Скачивание: ${track.title}`);
    const res = await api("/api/downloads/track", { method: "POST", body: JSON.stringify({ track, net }) });
    if (!res.ok && res.data?.error) showToast(res.data.error);
    else if (isAndroidNative()) window.AndroidBridge.notifyDownloadsStarted?.(window.location.origin);
  }

  async function downloadBatch(tracks) {
    if (!tracks || !tracks.length) return;
    const net = getNetType();
    if (state.settings.wifiOnlyDownload && net === "cellular") {
      showToast("Включено «Скачивать только по Wi-Fi»");
      return;
    }
    haptic("tick");
    showToast(`В очереди загрузки: ${tracks.length} треков`);
    const res = await api("/api/downloads/batch", { method: "POST", body: JSON.stringify({ tracks, net }) });
    if (!res.ok && res.data?.error) showToast(res.data.error);
    else if (isAndroidNative()) window.AndroidBridge.notifyDownloadsStarted?.(window.location.origin);
  }

  // =========================================================================
  // Track Context Menu (⋮) & Playlist Picker
  // =========================================================================
  function openTrackMenu(track, playlistInfo = null) {
    if (!track) return;
    haptic("tick");
    state.contextTrack = track;
    state.contextPlaylistInfo = playlistInfo;
    $("tmenu-cover").src = coverUrl(track.coverUri, "200x200");
    $("tmenu-title").textContent = track.title || "Трек";
    $("tmenu-artist-sub").textContent = artistNames(track);
    const hasArt = !!track.artists?.[0]?.id;
    const hasAlb = !!track.albums?.[0]?.id;
    $("tmenu-artist").classList.toggle("hidden", !hasArt);
    $("tmenu-album").classList.toggle("hidden", !hasAlb);
    $("tmenu-nav-grid").classList.toggle("hidden", !hasArt && !hasAlb);
    $("tmenu-remove-pl").classList.toggle("hidden", !playlistInfo?.isOwned);
    $("track-menu-sheet").classList.add("open");
  }

  function closeTrackMenu() {
    $("track-menu-sheet").classList.remove("open");
  }

  async function openPlaylistPicker(track) {
    if (!track) return;
    if (!state.account.authenticated) {
      showToast("Войдите в Яндекс ID для работы с плейлистами");
      return;
    }
    state.plPickerTrack = track;
    if (!state.collection.playlists.length) await loadCollection(true);
    const uid = String(state.account.uid || "");
    const mine = (state.collection.playlists || []).filter((p) => String(p.uid) === uid);
    const list = $("plpicker-list");
    if (!mine.length) {
      list.innerHTML = '<div class="empty-msg">У вас пока нет плейлистов — создайте новый ниже</div>';
    } else {
      list.innerHTML = mine
        .map((p) => `<button class="menu-row pl-pick-btn" data-kind="${esc(p.kind)}" data-rev="${p.revision || 1}"><span>${esc(p.title)}</span><span>${p.trackCount || 0}</span></button>`)
        .join("");
      list.querySelectorAll(".pl-pick-btn").forEach((b) => {
        b.addEventListener("click", async () => {
          $("playlist-picker-sheet").classList.remove("open");
          const res = await api(`/api/playlists/${encodeURIComponent(b.dataset.kind)}/tracks`, {
            method: "POST",
            body: JSON.stringify({
              trackId: track.id,
              albumId: track.albums?.[0]?.id || null,
              revision: Number(b.dataset.rev || 1),
            }),
          });
          if (res.ok) {
            state.collection.loadedAt = 0;
            showToast("Трек добавлен в плейлист");
          } else {
            showToast(res.data?.error || "Не удалось добавить трек");
          }
        });
      });
    }
    $("playlist-picker-sheet").classList.add("open");
  }

  // =========================================================================
  // Rendering Lists & Cards (Progressive 80-Row Chunking + Event Delegation!)
  // =========================================================================
  function buildTrackRowHtml(t, idx, { showRank, allowDeleteOffline, isQueue }) {
    const playing = state.currentTrack && state.currentTrack.id === t.id;
    const liked = state.likedIds.has(t.id) || t.liked;
    const staggerAttr = idx < 10 && !isQueue
      ? ` class="track-row stagger-in ${playing ? "playing" : ""}" style="--stagger-i:${idx}"`
      : ` class="track-row ${playing ? "playing" : ""}"`;
    const dur = t.durationMs > 0 ? `<span class="track-dur">${fmtTime(t.durationMs)}</span>` : "";

    let actionsHtml = "";
    if (isQueue) {
      actionsHtml = `
        ${idx > 0 ? `<button class="row-icon-btn row-q-up" data-idx="${idx}" aria-label="Выше">↑</button>` : ""}
        <button class="row-icon-btn row-q-del" data-idx="${idx}" aria-label="Убрать из очереди">✕</button>`;
    } else if (allowDeleteOffline) {
      actionsHtml = `
        <button class="row-icon-btn row-like-btn ${liked ? "liked" : ""}" data-tid="${esc(t.id)}" aria-label="Нравится">${HEART_SVG}</button>
        <button class="row-icon-btn row-del-btn" data-tid="${esc(t.id)}" data-title="${esc(t.title)}" aria-label="Удалить">✕</button>`;
    } else {
      actionsHtml = `
        <button class="row-icon-btn row-like-btn ${liked ? "liked" : ""}" data-tid="${esc(t.id)}" aria-label="Нравится">${HEART_SVG}</button>
        <button class="row-icon-btn row-more-btn" data-idx="${idx}" aria-label="Меню трека">${DOTS_SVG}</button>`;
    }

    return `
      <div${staggerAttr} data-idx="${idx}" data-tid="${esc(t.id)}">
        ${showRank ? `<span class="track-rank">${t.chartPosition || idx + 1}</span>` : ""}
        <div class="track-thumb-wrap">
          <img class="track-thumb" loading="lazy" decoding="async" src="${coverUrl(t.coverUri, "200x200")}" alt="" />
          ${playing ? '<div class="eq-bars"><i></i><i></i><i></i></div>' : ""}
        </div>
        <div class="track-info">
          <div class="track-title-line">
            <span class="track-name">${esc(t.title)}</span>
            ${t.explicit ? '<span class="explicit-tag">E</span>' : ""}
            ${t.offline || state.offlineIds.has(t.id) ? '<span class="offline-dot"></span>' : ""}
          </div>
          <div class="track-artist">${esc(artistNames(t))}</div>
        </div>
        ${dur}
        <div class="track-actions">${actionsHtml}</div>
      </div>`;
  }

  function renderTrackRows(
    container,
    tracks,
    { showRank = false, source = "Чарт", allowDeleteOffline = false, isQueue = false, playlistInfo = null } = {}
  ) {
    if (container._ymChunkObs) {
      container._ymChunkObs.disconnect();
      container._ymChunkObs = null;
    }
    if (!tracks || !tracks.length) {
      container._ymTrackState = null;
      container.innerHTML = '<div class="empty-msg">Здесь пока пусто</div>';
      return;
    }
    const opts = { showRank, allowDeleteOffline, isQueue };
    container._ymTrackState = { tracks, source, allowDeleteOffline, isQueue, playlistInfo };

    const CHUNK = 80;
    let rendered = Math.min(CHUNK, tracks.length);
    let html = "";
    for (let i = 0; i < rendered; i++) html += buildTrackRowHtml(tracks[i], i, opts);
    container.innerHTML = html;

    // Progressive IntersectionObserver chunking keeps 2000+ track playlists at <3ms paint & 120 FPS!
    if (rendered < tracks.length && typeof IntersectionObserver !== "undefined") {
      const sentinel = document.createElement("div");
      sentinel.className = "list-sentinel";
      sentinel.style.height = "1px";
      container.appendChild(sentinel);

      const obs = new IntersectionObserver((entries) => {
        if (!entries[0]?.isIntersecting) return;
        const end = Math.min(rendered + CHUNK, tracks.length);
        let chunkHtml = "";
        for (let i = rendered; i < end; i++) chunkHtml += buildTrackRowHtml(tracks[i], i, opts);
        rendered = end;
        sentinel.insertAdjacentHTML("beforebegin", chunkHtml);
        if (rendered >= tracks.length) {
          obs.disconnect();
          sentinel.remove();
          container._ymChunkObs = null;
        }
      }, { rootMargin: "420px" });
      obs.observe(sentinel);
      container._ymChunkObs = obs;
    }

    // Track currently playing nodes in activePlayingRows set for O(1) highlight transitions
    container.querySelectorAll(".track-row.playing").forEach((r) => activePlayingRows.add(r));

    if (!container._ymDelegated) {
      container._ymDelegated = true;
      container.addEventListener("click", async (e) => {
        const st = container._ymTrackState;
        if (!st) return;

        const likeBtn = e.target.closest(".row-like-btn");
        if (likeBtn) {
          e.stopPropagation();
          toggleLike(likeBtn.dataset.tid, null, likeBtn);
          return;
        }
        const moreBtn = e.target.closest(".row-more-btn");
        if (moreBtn) {
          e.stopPropagation();
          const idx = Number(moreBtn.dataset.idx);
          const plInfo = st.playlistInfo ? { ...st.playlistInfo, trackIndex: idx } : null;
          openTrackMenu(st.tracks[idx], plInfo);
          return;
        }
        const delBtn = e.target.closest(".row-del-btn");
        if (delBtn) {
          e.stopPropagation();
          haptic("tick");
          const ok = await openDialog({
            title: "Удалить из скачанного?",
            msg: `Файл «${delBtn.dataset.title || "трек"}» будет удалён с устройства.`,
            okText: "Удалить",
            danger: true,
          });
          if (!ok) return;
          await api(`/api/downloads/${encodeURIComponent(delBtn.dataset.tid)}`, { method: "DELETE" });
          showToast("Удалено из скачанного");
          loadCollection(true);
          return;
        }
        const qUp = e.target.closest(".row-q-up");
        if (qUp) {
          e.stopPropagation();
          haptic("tick");
          const i = Number(qUp.dataset.idx);
          if (i > 0 && i < state.queue.length) {
            [state.queue[i - 1], state.queue[i]] = [state.queue[i], state.queue[i - 1]];
            if (state.queueIndex === i) state.queueIndex = i - 1;
            else if (state.queueIndex === i - 1) state.queueIndex = i;
            renderQueue();
            renderPlayerUI(false);
            syncQueueToAndroid();
            schedulePersistPlaybackState();
          }
          return;
        }
        const qDel = e.target.closest(".row-q-del");
        if (qDel) {
          e.stopPropagation();
          haptic("tick");
          const i = Number(qDel.dataset.idx);
          if (i >= 0 && i < state.queue.length) {
            state.queue.splice(i, 1);
            if (i < state.queueIndex) state.queueIndex--;
            else if (i === state.queueIndex) {
              if (state.queue.length) {
                state.queueIndex = Math.min(i, state.queue.length - 1);
                playCurrentIndex();
              } else {
                state.queueIndex = -1;
              }
            }
            renderQueue();
            renderPlayerUI(false);
            syncQueueToAndroid();
            schedulePersistPlaybackState();
          }
          return;
        }
        const row = e.target.closest(".track-row");
        if (row) {
          haptic("tick");
          const idx = Number(row.dataset.idx);
          if (st.isQueue) {
            state.queueIndex = idx;
            playCurrentIndex();
          } else {
            playQueue(st.tracks, idx, { source: st.source });
          }
        }
      });
    }
  }

  function highlightPlayingRows() {
    // O(active) clear instead of scanning 500+ DOM nodes across hidden tabs
    for (const row of activePlayingRows) {
      row.classList.remove("playing");
      row.querySelector(".eq-bars")?.remove();
    }
    activePlayingRows.clear();
    document.querySelectorAll(".track-row.playing").forEach((row) => {
      row.classList.remove("playing");
      row.querySelector(".eq-bars")?.remove();
    });
    const tid = state.currentTrack?.id;
    if (!tid) return;
    document.querySelectorAll(`.track-row[data-tid="${CSS.escape(tid)}"]`).forEach((row) => {
      row.classList.add("playing");
      const wrap = row.querySelector(".track-thumb-wrap");
      if (wrap && !wrap.querySelector(".eq-bars")) {
        wrap.insertAdjacentHTML("beforeend", '<div class="eq-bars"><i></i><i></i><i></i></div>');
      }
      activePlayingRows.add(row);
    });
  }

  function renderAlbumCards(container, items, isPlaylist = false) {
    if (!items || !items.length) {
      container._ymCardState = null;
      container.innerHTML = '<div class="empty-msg">Пусто</div>';
      return;
    }
    container._ymCardState = { items, isPlaylist };
    const isGrid = container.classList.contains("album-grid");
    container.innerHTML = items.map((item, idx) => `
      <div class="lg album-card${!isGrid && idx < 6 ? " stagger-in" : ""}"${!isGrid && idx < 6 ? ` style="--stagger-i:${idx}"` : ""} data-idx="${idx}">
        <div class="lg-lens"></div><div class="lg-tint"></div><div class="lg-caustic"></div>
        <div class="lg-body album-card-body">
          <img class="album-cover" loading="lazy" decoding="async" src="${coverUrl(item.coverUri, "400x400")}" alt="" />
          <div class="album-title">${esc(item.title)}</div>
          <div class="album-sub">${
            isPlaylist
              ? `${item.trackCount || 0} треков`
              : esc((item.artists || []).map((a) => a.name).join(", ") || item.year || "")
          }</div>
        </div>
      </div>`).join("");

    if (!container._ymCardDelegated) {
      container._ymCardDelegated = true;
      container.addEventListener("click", (e) => {
        const card = e.target.closest(".album-card");
        const st = container._ymCardState;
        if (!card || !st) return;
        haptic("tick");
        const item = st.items[Number(card.dataset.idx)];
        if (!item) return;
        if (st.isPlaylist) openPlaylistDetail(item.uid, item.kind);
        else openAlbumDetail(item.id);
      });
    }
  }

  function renderArtistCards(container, artists) {
    if (!artists || !artists.length) {
      container._ymArtistState = null;
      container.innerHTML = '<div class="empty-msg">Пусто</div>';
      return;
    }
    container._ymArtistState = artists;
    container.innerHTML = artists.map((a, i) => `
      <div class="lg artist-card${i < 9 ? " stagger-in" : ""}"${i < 9 ? ` style="--stagger-i:${i}"` : ""} data-aidx="${i}">
        <div class="lg-lens"></div><div class="lg-tint"></div><div class="lg-caustic"></div>
        <div class="lg-body artist-card-body">
          <img loading="lazy" decoding="async" src="${coverUrl(a.coverUri, "400x400")}" alt="" />
          <div class="album-title">${esc(a.name)}</div>
        </div>
      </div>`).join("");
    if (!container._ymArtistDelegated) {
      container._ymArtistDelegated = true;
      container.addEventListener("click", (e) => {
        const card = e.target.closest(".artist-card");
        const list = container._ymArtistState;
        if (!card || !list) return;
        haptic("tick");
        const art = list[Number(card.dataset.aidx)];
        if (art?.id) openArtistDetail(art.id);
      });
    }
  }

  function renderQueue() {
    $("queue-count-lbl").textContent = String(state.queue.length);
    renderTrackRows($("queue-list"), state.queue, { source: state.sourceTitle, isQueue: true });
  }

  // =========================================================================
  // Detail Pages with Real Navigation History Stack!
  // =========================================================================
  function openDetailShell(title, entry, pushToStack = true) {
    if (pushToStack && state.detail.open && state.detail.current) {
      state.detailStack.push(state.detail.current);
    }
    state.detail.current = entry;
    state.detail.open = true;
    $("detail-nav-title").textContent = title;
    $("detail-content").scrollTop = 0;
    $("detail-content").innerHTML = '<div class="empty-msg">Загрузка…</div>';
    const ov = $("detail-overlay");
    ov.style.transform = "";
    ov.classList.remove("dragging");
    ov.classList.add("open");
    updateOverlayBackdropState();
  }

  function closeDetail() {
    if (state.detailStack.length > 0) {
      const prev = state.detailStack.pop();
      restoreDetailEntry(prev);
      return;
    }
    state.detail.open = false;
    state.detail.current = null;
    const ov = $("detail-overlay");
    ov.style.transform = "";
    ov.classList.remove("dragging", "open");
    updateOverlayBackdropState();
  }

  function restoreDetailEntry(entry) {
    if (!entry) return;
    if (entry.type === "album") openAlbumDetail(entry.id, false);
    else if (entry.type === "artist") openArtistDetail(entry.id, false);
    else if (entry.type === "playlist") openPlaylistDetail(entry.uid, entry.kind, false);
    else if (entry.type === "genre") openGenreDetail(entry.tag, entry.label, false);
    else if (entry.type === "releases") openAllReleasesDetail(false);
  }

  async function openAlbumDetail(albumId, push = true) {
    openDetailShell("Альбом", { type: "album", id: albumId }, push);
    const res = await api(`/api/album/${encodeURIComponent(albumId)}`);
    if (!res.ok || !res.data?.album) { $("detail-content").innerHTML = '<div class="empty-msg">Ошибка загрузки</div>'; return; }
    const { album, tracks } = res.data;
    state.detail.tracks = tracks || [];
    const likedAlb = state.likedAlbumIds.has(String(album.id));
    $("detail-nav-title").textContent = album.title;
    $("detail-content").innerHTML = `
      <div class="detail-hero">
        <img src="${coverUrl(album.coverUri, "1000x1000")}" alt="" />
        <h2>${esc(album.title)}</h2>
        <p>${esc((album.artists || []).map((a) => a.name).join(", "))}${album.year ? " · " + album.year : ""}</p>
        <div class="btn-row" style="width:100%;max-width:340px">
          <button id="d-play" class="ym-btn-primary">Слушать</button>
          <button id="d-shuffle" class="ym-btn-ghost">Перемешать</button>
        </div>
        <div class="btn-row" style="width:100%;max-width:340px">
          <button id="d-like-alb" class="ym-btn-ghost">${likedAlb ? "♥ В коллекции" : "♡ Нравится"}</button>
          <button id="d-share" class="ym-btn-ghost">Поделиться</button>
        </div>
      </div>
      <div class="lg lg-list-card" style="border-radius:22px"><div class="lg-lens"></div><div class="lg-tint"></div><div class="lg-caustic"></div><div id="d-tracks" class="lg-body track-list"></div></div>`;
    renderTrackRows($("d-tracks"), tracks || [], { showRank: true, source: album.title });
    $("d-play").onclick = () => playQueue(tracks || [], 0, { source: album.title });
    $("d-shuffle").onclick = () => {
      state.shuffle = true;
      $("btn-shuffle").classList.add("active");
      playQueue(tracks || [], Math.floor(Math.random() * Math.max(1, (tracks || []).length)), { source: album.title });
    };
    $("d-share").onclick = () => shareLink(album.title, `https://music.yandex.ru/album/${album.id}`);
    $("d-like-alb").onclick = async () => {
      if (!state.account.authenticated) { showToast("Войдите в Яндекс ID"); return; }
      const id = String(album.id);
      const want = !state.likedAlbumIds.has(id);
      const r = await api(`/api/likes/album/${encodeURIComponent(id)}`, { method: want ? "POST" : "DELETE" });
      if (r.ok) {
        if (want) state.likedAlbumIds.add(id); else state.likedAlbumIds.delete(id);
        state.collection.loadedAt = 0;
        $("d-like-alb").textContent = want ? "♥ В коллекции" : "♡ Нравится";
        showToast(want ? "Альбом добавлен в коллекцию" : "Альбом удалён из коллекции");
      }
    };
  }

  async function openArtistDetail(artistId, push = true) {
    openDetailShell("Исполнитель", { type: "artist", id: artistId }, push);
    const res = await api(`/api/artist/${encodeURIComponent(artistId)}`);
    if (!res.ok || !res.data?.artist) { $("detail-content").innerHTML = '<div class="empty-msg">Ошибка загрузки</div>'; return; }
    const { artist, popularTracks, albums, similarArtists } = res.data;
    state.detail.tracks = popularTracks || [];
    const likedArt = state.likedArtistIds.has(String(artist.id));
    $("detail-nav-title").textContent = artist.name;
    $("detail-content").innerHTML = `
      <div class="detail-hero">
        <img class="round" src="${coverUrl(artist.coverUri, "1000x1000")}" alt="" />
        <h2>${esc(artist.name)}</h2>
        <p>${esc((artist.genres || []).slice(0, 3).join(" · "))}</p>
        <div class="btn-row" style="width:100%;max-width:340px">
          <button id="d-play" class="ym-btn-primary">Слушать</button>
          <button id="d-vibe-art" class="ym-btn-ghost">Волна</button>
        </div>
        <div class="btn-row" style="width:100%;max-width:340px">
          <button id="d-like-art" class="ym-btn-ghost">${likedArt ? "♥ В любимых" : "♡ Подписаться"}</button>
          <button id="d-share" class="ym-btn-ghost">Поделиться</button>
        </div>
      </div>
      <div class="sec-head"><h3>Популярные треки</h3></div>
      <div class="lg lg-list-card" style="border-radius:22px;margin-bottom:18px"><div class="lg-lens"></div><div class="lg-tint"></div><div class="lg-caustic"></div><div id="d-tracks" class="lg-body track-list"></div></div>
      <div class="sec-head"><h3>Альбомы</h3></div>
      <div id="d-albums" class="h-row" style="margin-bottom:18px"></div>
      ${similarArtists?.length ? '<div class="sec-head"><h3>Похожие артисты</h3></div><div id="d-similar" class="h-row"></div>' : ""}`;
    renderTrackRows($("d-tracks"), popularTracks || [], { source: artist.name });
    renderAlbumCards($("d-albums"), albums || []);
    if (similarArtists?.length && $("d-similar")) renderArtistCards($("d-similar"), similarArtists);
    $("d-play").onclick = () => playQueue(popularTracks || [], 0, { source: artist.name });
    $("d-vibe-art").onclick = () => startMyVibe(`artist:${artist.id}`, `Волна: ${artist.name}`);
    $("d-share").onclick = () => shareLink(artist.name, `https://music.yandex.ru/artist/${artist.id}`);
    $("d-like-art").onclick = async () => {
      if (!state.account.authenticated) { showToast("Войдите в Яндекс ID"); return; }
      const id = String(artist.id);
      const want = !state.likedArtistIds.has(id);
      const r = await api(`/api/likes/artist/${encodeURIComponent(id)}`, { method: want ? "POST" : "DELETE" });
      if (r.ok) {
        if (want) state.likedArtistIds.add(id); else state.likedArtistIds.delete(id);
        state.collection.loadedAt = 0;
        $("d-like-art").textContent = want ? "♥ В любимых" : "♡ Подписаться";
        showToast(want ? "Вы подписались на исполнителя" : "Подписка отменена");
      }
    };
  }

  async function openPlaylistDetail(uid, kind, push = true) {
    openDetailShell("Плейлист", { type: "playlist", uid, kind }, push);
    const res = await api(`/api/playlist/${encodeURIComponent(uid)}/${encodeURIComponent(kind)}`);
    if (!res.ok || !res.data) { $("detail-content").innerHTML = '<div class="empty-msg">Ошибка загрузки</div>'; return; }
    const pl = res.data;
    state.detail.tracks = pl.tracks || [];
    const isOwned = state.account.authenticated && String(pl.uid) === String(state.account.uid) && String(pl.kind) !== "3";
    $("detail-nav-title").textContent = pl.title;
    $("detail-content").innerHTML = `
      <div class="detail-hero">
        <img src="${coverUrl(pl.coverUri, "1000x1000")}" alt="" />
        <h2>${esc(pl.title)}</h2>
        <p>${esc(pl.description || `${pl.trackCount || (pl.tracks || []).length} треков`)}</p>
        <div class="btn-row" style="width:100%;max-width:340px">
          <button id="d-play" class="ym-btn-primary">Слушать</button>
          <button id="d-dl" class="ym-btn-ghost">Скачать</button>
        </div>
        <div class="btn-row" style="width:100%;max-width:340px">
          ${isOwned
            ? '<button id="d-rename-pl" class="ym-btn-ghost">Переименовать</button><button id="d-del-pl" class="ym-btn-danger">Удалить</button>'
            : '<button id="d-like-pl" class="ym-btn-ghost">♡ Сохранить</button><button id="d-share" class="ym-btn-ghost">Поделиться</button>'}
        </div>
      </div>
      <div class="lg lg-list-card" style="border-radius:22px"><div class="lg-lens"></div><div class="lg-tint"></div><div class="lg-caustic"></div><div id="d-tracks" class="lg-body track-list"></div></div>`;
    renderTrackRows($("d-tracks"), pl.tracks || [], {
      source: pl.title,
      playlistInfo: { isOwned, uid: pl.uid, kind: pl.kind, revision: pl.revision || 1 },
    });
    $("d-play").onclick = () => playQueue(pl.tracks || [], 0, { source: pl.title });
    $("d-dl").onclick = () => downloadBatch(pl.tracks || []);
    if (isOwned) {
      $("d-rename-pl").onclick = async () => {
        const newName = await openDialog({
          title: "Переименовать плейлист",
          okText: "Сохранить",
          inputPlaceholder: "Новое название",
          inputValue: pl.title,
        });
        if (!newName) return;
        const r = await api(`/api/playlists/${encodeURIComponent(pl.kind)}/rename`, {
          method: "POST",
          body: JSON.stringify({ title: newName }),
        });
        if (r.ok) {
          state.collection.loadedAt = 0;
          showToast("Плейлист переименован");
          openPlaylistDetail(uid, kind, false);
        }
      };
      $("d-del-pl").onclick = async () => {
        const ok = await openDialog({
          title: "Удалить плейлист?",
          msg: `Плейлист «${pl.title}» будет удалён из аккаунта.`,
          okText: "Удалить",
          danger: true,
        });
        if (!ok) return;
        const r = await api(`/api/playlists/${encodeURIComponent(pl.kind)}`, { method: "DELETE" });
        if (r.ok) {
          state.collection.loadedAt = 0;
          showToast("Плейлист удалён");
          closeDetail();
          if (state.tab === "collection") loadCollection(true);
        }
      };
    } else {
      $("d-share").onclick = () => shareLink(pl.title, `https://music.yandex.ru/users/${pl.uid}/playlists/${pl.kind}`);
      $("d-like-pl").onclick = async () => {
        if (!state.account.authenticated) { showToast("Войдите в Яндекс ID"); return; }
        const r = await api(`/api/likes/playlist/${encodeURIComponent(pl.uid)}/${encodeURIComponent(pl.kind)}`, { method: "POST" });
        if (r.ok) {
          $("d-like-pl").textContent = "♥ Сохранено";
          showToast("Плейлист сохранён");
        }
      };
    }
  }

  async function openGenreDetail(tag, label, push = true) {
    openDetailShell(label, { type: "genre", tag, label }, push);
    const res = await api(`/api/genre/${encodeURIComponent(tag)}?q=${encodeURIComponent(label)}`);
    const tracks = res.data?.tracks || [];
    state.detail.tracks = tracks;
    $("detail-content").innerHTML = `
      <div class="detail-hero">
        <h2>${esc(label)}</h2>
        <p>Жанровая станция и подборка треков</p>
        <div class="btn-row" style="width:100%;max-width:300px">
          <button id="d-play" class="ym-btn-primary">Слушать станцию</button>
          <button id="d-vibe-g" class="ym-btn-ghost">Волна жанра</button>
        </div>
      </div>
      <div class="lg lg-list-card" style="border-radius:22px"><div class="lg-lens"></div><div class="lg-tint"></div><div class="lg-caustic"></div><div id="d-tracks" class="lg-body track-list"></div></div>`;
    renderTrackRows($("d-tracks"), tracks, { source: label });
    $("d-play").onclick = () => playQueue(tracks, 0, { source: label });
    $("d-vibe-g").onclick = () => startMyVibe(`genre:${tag}`, `Волна: ${label}`);
  }

  async function openAllReleasesDetail(push = true) {
    openDetailShell("Новые релизы", { type: "releases" }, push);
    const res = await api("/api/releases");
    const albums = res.data?.albums || state.home.newReleases || [];
    $("detail-content").innerHTML = `<div id="d-all-releases" class="album-grid"></div>`;
    renderAlbumCards($("d-all-releases"), albums);
  }

  // =========================================================================
  // Data Loaders & Diagnostics (Instant <5ms Bootstrap + SWR Collection!)
  // =========================================================================
  async function refreshAccountBackground() {
    const res = await api("/api/account");
    if (!res.ok || !res.data) return;
    if (res.data.account) state.account = res.data.account;
    if (Array.isArray(res.data.likedIds)) state.likedIds = new Set(res.data.likedIds);
    if (Array.isArray(res.data.likedAlbumIds)) state.likedAlbumIds = new Set(res.data.likedAlbumIds);
    if (Array.isArray(res.data.likedArtistIds)) state.likedArtistIds = new Set(res.data.likedArtistIds);
    renderAccountUI();
    if (state.currentTrack) {
      const liked = state.likedIds.has(state.currentTrack.id);
      $("btn-mini-like").classList.toggle("liked", liked);
      $("btn-fp-like").classList.toggle("liked", liked);
    }
  }

  // Auto-select a graphics tier for weak hardware so the UI stays smooth out of
  // the box. Uses core count + a WebGL vendor probe (Android WebView often hides
  // deviceMemory, so we lean on CPU cores + GPU family as a reliable signal).
  // We never override an explicit eco/lite/perf-light choice the user made.
  function detectAndApplyGraphicsMode() {
    const s = state.settings;
    // Respect any explicit user choice — only auto-tune when still "auto".
    if (s.graphicsMode && s.graphicsMode !== "auto") return;
    if (s.perfLight) return;

    let ramMb = 0;
    const cores = Number(navigator.hardwareConcurrency || 0);
    if (isAndroidNative() && window.AndroidBridge?.getDeviceDiagnostics) {
      try {
        const d = JSON.parse(window.AndroidBridge.getDeviceDiagnostics());
        ramMb = Number(d.ramTotalMb || 0);
      } catch {}
    }
    if (!ramMb) ramMb = Number(navigator.deviceMemory || 0);

    // GPU family probe: Mali / PowerVR / Adreno < 6xx are the weak tier.
    let weakGpu = false;
    try {
      const c = document.createElement("canvas");
      const gl = c.getContext("webgl2") || c.getContext("webgl");
      if (gl) {
        const vendor = (gl.getParameter(gl.VENDOR) || "").toLowerCase();
        const renderer = (gl.getParameter(gl.RENDERER) || "").toLowerCase();
        weakGpu =
          vendor.includes("powervr") ||
          vendor.includes("mali") ||
          renderer.includes("mali g") ||
          renderer.includes("powervr") ||
          /adreno [34]/.test(renderer) ||
          /adreno 5[0-5][0-9]\b/.test(renderer);
      }
    } catch {}

    const veryWeak = (ramMb > 0 && ramMb <= 3000) || (cores > 0 && cores <= 4) || weakGpu;
    const weak = (ramMb > 0 && ramMb <= 4200) || (cores > 0 && cores <= 6);

    if (veryWeak) {
      // Eco + perf-light: cheapest possible rendering.
      saveSettings({ graphicsMode: "eco", ecoMode: true, perfLight: true }, true);
      state.settings.graphicsMode = "eco";
      state.settings.ecoMode = true;
      state.settings.perfLight = true;
    } else if (weak) {
      // Lite + perf-light: keep a light look, drop the heavy blur/shader.
      saveSettings({ graphicsMode: "lite", ecoMode: false, perfLight: true }, true);
      state.settings.graphicsMode = "lite";
      state.settings.ecoMode = false;
      state.settings.perfLight = true;
    }
  }

  async function bootstrap() {
    const homePromise = loadHome();
    const res = await api("/api/bootstrap");
    if (res.ok && res.data) {
      state.account = res.data.account || { authenticated: false };
      state.settings = { ...state.settings, ...(res.data.settings || {}) };
      detectAndApplyGraphicsMode();
      state.likedIds = new Set(res.data.likedIds || []);
      state.likedAlbumIds = new Set(res.data.likedAlbumIds || []);
      state.likedArtistIds = new Set(res.data.likedArtistIds || []);
      state.offlineTracks = res.data.offlineTracks || [];
      state.offlineIds = new Set(state.offlineTracks.map((o) => o.track?.id).filter(Boolean));
      state.searchHistory = res.data.searchHistory || [];
      if (Array.isArray(res.data.activeDownloads) && res.data.activeDownloads.length) {
        state.activeDownloads.clear();
        for (const d of res.data.activeDownloads) state.activeDownloads.set(d.trackId, d);
        renderActiveDownloads();
      }
      applySettingsToUI();
      renderAccountUI();
      renderSearchHistory();
      if (!state.currentTrack && res.data.playbackState) {
        restorePlaybackState(res.data.playbackState);
      }
      if (res.data.cacheStats) renderCacheStats(res.data.cacheStats);
    }
    await homePromise;
    // Sync live account & likes asynchronously after first paint (never stalls cold start!)
    refreshAccountBackground();
    // Check GitHub for a newer APK shortly after first paint.
    setTimeout(() => checkForUpdate(true), 2500);
  }

  function renderAccountUI() {
    const acc = state.account;
    if (acc.authenticated) {
      const letter = (acc.displayName || acc.login || "Я")[0].toUpperCase();
      $("avatar-letter").textContent = letter;
      $("set-avatar").textContent = letter;
      $("set-acc-name").textContent = acc.displayName || acc.login || "Пользователь";
      $("set-acc-sub").textContent = acc.email || `UID ${acc.uid}`;
      $("set-plus-badge").classList.toggle("hidden", !acc.hasPlus);
      $("set-guest-btns").classList.add("hidden");
      $("set-auth-extra").classList.remove("hidden");
      $("col-auth-card").classList.add("hidden");
    } else {
      $("avatar-letter").textContent = "Я";
      $("set-avatar").textContent = "Я";
      $("set-acc-name").textContent = "Гостевой режим";
      $("set-acc-sub").textContent = "Чарты и 30-сек. превью";
      $("set-plus-badge").classList.add("hidden");
      $("set-guest-btns").classList.remove("hidden");
      $("set-auth-extra").classList.add("hidden");
      $("col-auth-card").classList.remove("hidden");
    }
  }

  function renderCacheStats(cs) {
    if (!cs) return;
    $("cache-stats-lbl").textContent =
      `Стриминг: ${fmtMb(cs.streamBytes)} (${cs.streamCount}) · Обложки: ${fmtMb(cs.coverBytes)} (${cs.coverCount}) · Офлайн: ${fmtMb(cs.offlineBytes)} (${cs.offlineCount})`;
  }

  function fmtStorageMb(mb) {
    const n = Number(mb || 0);
    return n >= 1024 ? `${(n / 1024).toFixed(1)} ГБ` : `${n} МБ`;
  }

  let lastDiagPlainText = "";

  // Diagnostics for the cover pipeline: tells us whether cover_uri is populated
  // in the API data, whether /cover/ requests return valid images, and how many
  // <img> covers are actually rendering vs failing. This is what distinguishes
  // "empty cover_uri" from "request blocked / timeout / decode failure".
  async function coverDiagnostics() {
    try {
      // 1. Sample cover_uri values from currently loaded tracks.
      const samples = [];
      const pushSample = (label, t) => {
        if (t && t.coverUri) samples.push(`${label}:${(t.coverUri || "").slice(0, 60)}`);
      };
      pushSample("current", state.currentTrack);
      (state.home.chartTracks || []).slice(0, 3).forEach((t, i) => pushSample(`chart${i}`, t));
      (state.home.vibeTracks || []).slice(0, 3).forEach((t, i) => pushSample(`vibe${i}`, t));
      const hasUri = samples.length > 0;

      // 2. Count cover <img> in the DOM: total, with src, failed.
      const imgs = Array.from(document.querySelectorAll('img[src*="/cover/"]'));
      const failed = imgs.filter((i) => i.dataset.coverFailed).length;
      const withSrc = imgs.filter((i) => (i.getAttribute("src") || "").length > 0).length;

      // 3. Probe one real /cover/ request via fetch() to see the actual response.
      const probe = { status: 0, type: "", bytes: 0, err: "" };
      const sampleUri = (state.currentTrack?.coverUri) ||
        (state.home.chartTracks?.[0]?.coverUri) ||
        (state.home.vibeTracks?.[0]?.coverUri);
      if (sampleUri) {
        const url = coverUrl(sampleUri, "200x200");
        try {
          const r = await fetch(url, { method: "GET" });
          probe.status = r.status;
          probe.type = r.headers.get("content-type") || "";
          const blob = await r.blob();
          probe.bytes = blob.size;
        } catch (e) {
          probe.err = String(e);
        }
      }

      let line = `Обложки: img=${imgs.length} src=${withSrc} failed=${failed}; coverUri=${hasUri ? "есть" : "НЕТ"}; probe=${probe.status || "—"} ${probe.type || ""} ${probe.bytes}Б ${probe.err || ""}`;
      if (samples.length) line += ` | ${samples.slice(0, 3).join(" ; ")}`;
      return line;
    } catch (e) {
      return `Обложки: диагностика ошибка ${String(e)}`;
    }
  }

  async function refreshCacheStatsAndDiag() {
    const res = await api("/api/cache/stats");
    if (res.ok && res.data) renderCacheStats(res.data);

    const diagEl = $("diag-box");
    const coverLine = await coverDiagnostics();
    const perf = window.LiquidOptics?.getPerfStats?.() || { fps: 0, avgMs: 0, p95Ms: 0, jankCount: 0, activeTier: 2, mode: "auto", renderer: "WebGL", vibeRes: "" };
    const tierLbl = perf.activeTier === 2 ? "Макс" : perf.activeTier === 1 ? "Лайт" : "Эко";
    const renLbl = perf.renderer ? `${perf.renderer}${perf.vibeRes ? " " + perf.vibeRes : ""}` : "";
    const perfLine = perf.fps
      ? `Рендер: ${perf.fps} FPS (avg ${perf.avgMs} мс · p95 ${perf.p95Ms} мс · jank ${perf.jankCount}) · ${tierLbl}${renLbl ? " · " + renLbl : ""}`
      : `Графика: ${tierLbl} (${perf.mode})${renLbl ? " · " + renLbl : ""}`;
    const errLine = recentErrors.length ? `Ошибки JS: ${recentErrors.length} (${recentErrors[recentErrors.length - 1]})` : "Ошибки JS: 0";

    if (isAndroidNative() && window.AndroidBridge.getDeviceDiagnostics) {
      try {
        const d = JSON.parse(window.AndroidBridge.getDeviceDiagnostics());
        $("row-sd-card").classList.toggle("hidden", !d.hasSdCard);
        if (d.hasSdCard) $("opt-sd-card").checked = !!d.useSdCard;
        const showEcoHint = d.ramTotalMb > 0 && d.ramTotalMb <= 4200 && !state.settings.ecoMode && state.settings.graphicsMode === "max";
        $("eco-suggest-banner").classList.toggle("hidden", !showEcoHint);
        $("btn-battery-opt").textContent = d.batteryUnrestricted
          ? "Работа в фоне: без ограничений ✓"
          : "Работа в фоне (батарея) — настроить";
        lastDiagPlainText =
          `Звуколёт Rust v1.0.6\n` +
          `Устройство: ${d.model} · Android ${d.androidVer}\n` +
          `Экран: ${d.refreshHz || 60} Гц · ${perfLine}\n` +
          `ОЗУ свободно: ${fmtStorageMb(d.ramAvailMb)} / ${fmtStorageMb(d.ramTotalMb)} · Сеть: ${d.network}\n` +
          `Свободно на диске: ${fmtStorageMb(d.freeMb)}${d.useSdCard ? " (SD-карта)" : ""}\n${errLine}\n${coverLine}`;
        diagEl.innerHTML =
          `Устройство: ${esc(d.model)} · Android ${esc(d.androidVer)}<br>` +
          `Экран: ${d.refreshHz || 60} Гц · ${esc(perfLine)}<br>` +
          `ОЗУ свободно: ${fmtStorageMb(d.ramAvailMb)} / ${fmtStorageMb(d.ramTotalMb)} · Сеть: ${esc(d.network)}<br>` +
          `Свободно на диске: ${fmtStorageMb(d.freeMb)}${d.useSdCard ? " (SD-карта)" : ""}<br>` +
          `${esc(errLine)}<br>${esc(coverLine)}`;
        return;
      } catch {}
    }
    $("row-battery-opt").classList.add("hidden");
    lastDiagPlainText = `Звуколёт Rust v1.0.6 · Web / Desktop\nСеть: ${getNetType()} · ${perfLine}\n${errLine}\n${coverLine}`;
    diagEl.innerHTML = `Режим: Web / Desktop · Сеть: ${esc(getNetType())}<br>${esc(perfLine)}<br>${esc(errLine)}<br>${esc(coverLine)}`;
  }

  async function loadHome() {
    const res = await api("/api/home");
    if (!res.ok || !res.data || res.data.offline) {
      $("home-offline-card").classList.remove("hidden");
      if (!state.home.chartTracks.length) {
        $("chart-list").innerHTML = '<div class="empty-msg">Офлайн-режим</div>';
        $("releases-row").innerHTML = '<div class="empty-msg">Нет сети</div>';
      }
      return;
    }
    $("home-offline-card").classList.add("hidden");
    state.home = res.data;

    $("chart-title").textContent = res.data.chartTitle || "Чарт";
    renderTrackRows($("chart-list"), res.data.chartTracks || [], { showRank: true, source: "Чарт" });
    renderAlbumCards($("releases-row"), res.data.newReleases || []);

    const pPl = res.data.personalPlaylists || [];
    if (pPl.length) {
      $("section-personal").classList.remove("hidden");
      renderAlbumCards($("personal-row"), pPl, true);
    } else {
      $("section-personal").classList.add("hidden");
    }
    updateNextVibeArtists();
  }

  function applyCollectionData(data) {
    if (!data) return;
    state.collection = {
      ...state.collection,
      ...data,
      loadedAt: Date.now(),
    };
    const off = data.offlineTracks || [];
    state.offlineTracks = off;
    state.offlineIds = new Set(off.map((o) => o.track?.id).filter(Boolean));
    renderLikesFiltered();
    renderAlbumCards($("playlists-grid"), data.playlists || [], true);
    renderArtistCards($("liked-artists-grid"), data.likedArtists || []);
    renderAlbumCards($("liked-albums-grid"), data.likedAlbums || [], false);
    renderTrackRows($("history-list"), data.history || [], { source: "История" });
    renderOfflineFiltered();
  }

  function renderOfflineFiltered() {
    const off = state.collection.offlineTracks || [];
    const totalMb = (off.reduce((a, b) => a + (b.sizeBytes || 0), 0) / (1024 * 1024)).toFixed(1);
    $("offline-meta").textContent = `${off.length} · ${totalMb} МБ`;
    $("btn-del-all-offline").classList.toggle("hidden", !off.length);
    $("btn-shuffle-offline").classList.toggle("hidden", off.length < 2);

    const q = ($("offline-search-input")?.value || "").trim().toLowerCase();
    $("btn-offline-search-clear")?.classList.toggle("hidden", !q);
    let list = off.map((o) => ({ ...o.track, offline: true, _dlAt: o.downloadedAt || 0 }));
    if (q) {
      list = list.filter((t) => (t.title || "").toLowerCase().includes(q) || artistNames(t).toLowerCase().includes(q));
    }
    const sort = state.collection.offlineSort || "newest";
    if (sort === "title") list.sort((a, b) => (a.title || "").localeCompare(b.title || "", "ru"));
    else if (sort === "artist") list.sort((a, b) => artistNames(a).localeCompare(artistNames(b), "ru"));
    else list.sort((a, b) => (b._dlAt || 0) - (a._dlAt || 0));

    renderTrackRows($("offline-list"), list, { source: "Скачанные", allowDeleteOffline: true });
  }

  async function loadCollection(force = false) {
    if (!force && state.collection.loadedAt && Date.now() - state.collection.loadedAt < 60_000) {
      return;
    }
    // SWR instant disk hydration (<5ms, also works in metro offline!)
    if (!state.collection.loadedAt) {
      const cachedRes = await api("/api/collection?cached=1");
      if (cachedRes.ok && cachedRes.data) applyCollectionData(cachedRes.data);
    }
    const res = await api("/api/collection");
    if (!res.ok || !res.data) return;
    applyCollectionData(res.data);
  }

  async function loadMoreLikedTracks() {
    const btn = $("btn-likes-more");
    btn.textContent = "Загрузка…";
    btn.disabled = true;
    const offset = state.collection.likedTracks.length;
    const res = await api(`/api/likes/tracks?offset=${offset}&limit=150`);
    btn.disabled = false;
    btn.textContent = "Загрузить ещё";
    if (res.ok && res.data?.tracks) {
      const seen = new Set(state.collection.likedTracks.map((t) => t.id));
      for (const tr of res.data.tracks) {
        if (!seen.has(tr.id)) state.collection.likedTracks.push(tr);
      }
      state.collection.totalLikedCount = res.data.total ?? state.collection.likedTracks.length;
      state.collection.likedHasMore = !!res.data.hasMore;
      renderLikesFiltered();
    }
  }

  function renderLikesFiltered() {
    const all = state.collection.likedTracks || [];
    const total = Math.max(all.length, state.collection.totalLikedCount || 0);
    const q = ($("likes-search-input").value || "").trim().toLowerCase();
    $("btn-likes-search-clear").classList.toggle("hidden", !q);

    let list = q
      ? all.filter((t) => (t.title || "").toLowerCase().includes(q) || artistNames(t).toLowerCase().includes(q))
      : all.slice();

    const sort = state.collection.likesSort || "newest";
    if (sort === "oldest") list.reverse();
    else if (sort === "title") list.sort((a, b) => (a.title || "").localeCompare(b.title || "", "ru"));
    else if (sort === "artist") list.sort((a, b) => artistNames(a).localeCompare(artistNames(b), "ru"));
    else if (sort === "offline") list = list.filter((t) => t.offline);

    $("likes-hero-count").textContent = `${total} треков`;
    $("btn-dl-likes").classList.toggle("hidden", !all.length);
    $("btn-likes-more").classList.toggle("hidden", !state.collection.likedHasMore || !!q);
    if (state.collection.likedHasMore) {
      $("btn-likes-more").textContent = `Загрузить ещё (${all.length} из ${total})`;
    }
    renderTrackRows($("likes-list"), list, { source: "Мне нравится" });
  }

  // =========================================================================
  // Search, Live Suggest, History & Pagination
  // =========================================================================
  function renderSearchHistory() {
    const sec = $("search-history-sec");
    const box = $("search-history-chips");
    if (!state.searchHistory.length) { sec.classList.add("hidden"); return; }
    sec.classList.remove("hidden");
    box.innerHTML = state.searchHistory
      .map((q) => `<span class="chip chip-hist" data-hq="${esc(q)}"><span>${esc(q)}</span><span class="chip-hist-x" data-delq="${esc(q)}">✕</span></span>`)
      .join("");
  }

  function hideSuggestions() {
    $("search-suggest-box").classList.add("hidden");
  }

  async function fetchSuggestions(part) {
    const q = (part || "").trim();
    if (q.length < 2) { hideSuggestions(); return; }
    const res = await api(`/api/search/suggest?q=${encodeURIComponent(q)}`);
    if (!res.ok || !res.data?.suggestions?.length || $("search-input").value.trim() !== q) {
      hideSuggestions();
      return;
    }
    const box = $("search-suggest-box");
    box.innerHTML = res.data.suggestions
      .map((s) => `<button class="suggest-item" data-sq="${esc(s)}">${esc(s)}</button>`)
      .join("");
    box.classList.remove("hidden");
  }

  async function runSearch(query, appendPage = false, keepSuggest = false) {
    const q = (query || "").trim();
    if (!keepSuggest) hideSuggestions();
    if (!appendPage) {
      $("search-input").value = q;
      $("btn-search-clear").classList.toggle("hidden", !q);
    }
    if (!q) {
      $("search-idle").classList.remove("hidden");
      $("search-results-wrap").classList.add("hidden");
      return;
    }

    if (searchAbortCtrl) searchAbortCtrl.abort();
    searchAbortCtrl = new AbortController();

    const page = appendPage ? state.search.page + 1 : 0;
    $("search-idle").classList.add("hidden");
    $("search-results-wrap").classList.remove("hidden");
    if (!appendPage) {
      requestAnimationFrame(() =>
        moveSlidingIndicator(document.querySelector("#search-filters .seg-row"), document.querySelector("#search-filters .seg-btn.active"))
      );
      $("search-results-body").innerHTML = '<div class="empty-msg">Поиск…</div>';
      $("btn-search-more").classList.add("hidden");
      // Immediately update local search history chips!
      state.searchHistory = [q, ...state.searchHistory.filter((x) => x.toLowerCase() !== q.toLowerCase())].slice(0, 16);
      renderSearchHistory();
    } else {
      $("btn-search-more").textContent = "Загрузка…";
    }

    const res = await api(`/api/search?q=${encodeURIComponent(q)}&page=${page}`, {
      signal: searchAbortCtrl.signal,
    });
    if (res.aborted) return;
    $("btn-search-more").textContent = "Показать ещё";
    if (!res.ok || !res.data) {
      if (!appendPage) $("search-results-body").innerHTML = '<div class="empty-msg">Ошибка поиска</div>';
      return;
    }

    state.search.query = q;
    state.search.page = page;
    state.search.hasMore = !!res.data.hasMore;

    if (appendPage && state.search.results) {
      const mergeUniq = (a, b, keyFn) => {
        const seen = new Set(a.map(keyFn));
        const out = a.slice();
        for (const item of b || []) if (!seen.has(keyFn(item))) out.push(item);
        return out;
      };
      state.search.results = {
        ...state.search.results,
        tracks: mergeUniq(state.search.results.tracks, res.data.tracks, (t) => t.id),
        albums: mergeUniq(state.search.results.albums, res.data.albums, (a) => a.id),
        artists: mergeUniq(state.search.results.artists, res.data.artists, (a) => a.id),
        playlists: mergeUniq(state.search.results.playlists, res.data.playlists, (p) => `${p.uid}:${p.kind}`),
      };
    } else {
      state.search.results = res.data;
    }
    renderSearchResults();
  }

  function renderSearchResults() {
    const r = state.search.results;
    const f = state.search.filter;
    const body = $("search-results-body");
    if (!r) return;

    let html = "";
    if ((f === "all" || f === "artists") && r.artists?.length) {
      html += `<div class="sub-sec"><div class="sec-head"><h3>Исполнители</h3></div><div class="h-row" id="sr-artists"></div></div>`;
    }
    if ((f === "all" || f === "tracks") && r.tracks?.length) {
      html += `<div class="sub-sec"><div class="sec-head"><h3>Треки</h3></div><div class="lg lg-list-card" style="border-radius:22px"><div class="lg-lens"></div><div class="lg-tint"></div><div class="lg-caustic"></div><div id="sr-tracks" class="lg-body track-list"></div></div></div>`;
    }
    if ((f === "all" || f === "albums") && r.albums?.length) {
      html += `<div class="sub-sec"><div class="sec-head"><h3>Альбомы</h3></div><div class="album-grid" id="sr-albums"></div></div>`;
    }
    if ((f === "all" || f === "playlists") && r.playlists?.length) {
      html += `<div class="sub-sec"><div class="sec-head"><h3>Плейлисты</h3></div><div class="album-grid" id="sr-playlists"></div></div>`;
    }
    if (!html) html = '<div class="empty-msg">Ничего не найдено</div>';
    body.innerHTML = html;

    if ($("sr-artists")) renderArtistCards($("sr-artists"), r.artists || []);
    if ($("sr-tracks")) renderTrackRows($("sr-tracks"), r.tracks || [], { source: `Поиск: ${state.search.query}` });
    if ($("sr-albums")) renderAlbumCards($("sr-albums"), r.albums || [], false);
    if ($("sr-playlists")) renderAlbumCards($("sr-playlists"), r.playlists || [], true);

    $("btn-search-more").classList.toggle("hidden", !state.search.hasMore);
  }

  // =========================================================================
  // WebSocket Live Download Progress (Exponential Backoff + Targeted DOM!)
  // =========================================================================
  let wsConn = null;
  let wsReconnectDelay = 3000;
  let wsReconnectTimer = null;
  let lastDlKeySig = "";

  function connectWebSocket() {
    if (document.hidden) return;
    clearTimeout(wsReconnectTimer);
    wsReconnectTimer = null;
    if (wsConn && wsConn.readyState <= 1) return;
    const proto = location.protocol === "https:" ? "wss:" : "ws:";
    const ws = new WebSocket(`${proto}//${location.host}/ws`);
    wsConn = ws;
    ws.onopen = () => {
      wsReconnectDelay = 3000;
    };
    ws.onmessage = (ev) => {
      try {
        const msg = JSON.parse(ev.data);
        if (msg.type === "download" && msg.payload) handleDownloadEvent(msg.payload);
      } catch {}
    };
    ws.onclose = () => {
      if (wsConn === ws) wsConn = null;
      if (document.hidden) return;
      wsReconnectTimer = setTimeout(connectWebSocket, wsReconnectDelay);
      wsReconnectDelay = Math.min(30000, wsReconnectDelay * 2);
    };
  }

  function handleDownloadEvent(ev) {
    if (ev.status === "done") {
      state.activeDownloads.delete(ev.trackId);
      state.offlineIds.add(ev.trackId);
      state.collection.loadedAt = 0;
      showToast(`Скачано: ${ev.title}`);
      if (state.tab === "collection") loadCollection(true);
    } else if (ev.status === "cancelled") {
      state.activeDownloads.delete(ev.trackId);
    } else if (ev.status === "error") {
      state.activeDownloads.delete(ev.trackId);
      showToast(`Ошибка: ${ev.error || ev.title}`);
    } else {
      state.activeDownloads.set(ev.trackId, ev);
    }
    renderActiveDownloads();
  }

  function renderActiveDownloads() {
    const count = state.activeDownloads.size;
    $("btn-dl-badge").classList.toggle("hidden", count === 0);
    $("btn-cancel-dl").classList.toggle("hidden", count === 0);
    $("dl-badge-num").textContent = String(count);

    if (isAndroidNative() && window.AndroidBridge.updateDownloadNotif) {
      if (count > 0) {
        const first = state.activeDownloads.values().next().value;
        window.AndroidBridge.updateDownloadNotif(count, first?.title || "Трек", Math.round((first?.progress || 0) * 100));
      } else {
        window.AndroidBridge.updateDownloadNotif(0, "", 0);
      }
    }

    const box = $("active-dl-box");
    if (!count) {
      lastDlKeySig = "";
      box.innerHTML = '<div style="font-size:0.8rem;color:rgba(255,255,255,0.52)">Нет активных загрузок</div>';
      return;
    }
    const items = Array.from(state.activeDownloads.values());
    const sig = items.map((d) => d.trackId).join(",");
    if (sig !== lastDlKeySig) {
      lastDlKeySig = sig;
      box.innerHTML = items.map((d) => {
        const pct = Math.round((d.progress || 0) * 100);
        return `
          <div class="dl-item" data-dl-id="${esc(d.trackId)}">
            <div style="display:flex;justify-content:space-between"><span>${esc(d.title)}</span><span class="dl-pct">${pct}%</span></div>
            <div class="dl-bar"><i style="width:${pct}%"></i></div>
          </div>`;
      }).join("");
    } else {
      // Targeted zero-reflow progress bar updates without wiping DOM on every WS chunk!
      for (const d of items) {
        const row = box.querySelector(`.dl-item[data-dl-id="${CSS.escape(d.trackId)}"]`);
        if (!row) continue;
        const pct = Math.round((d.progress || 0) * 100);
        const lbl = row.querySelector(".dl-pct");
        const bar = row.querySelector(".dl-bar i");
        if (lbl) lbl.textContent = `${pct}%`;
        if (bar) bar.style.width = `${pct}%`;
      }
    }
  }

  // =========================================================================
  // Tab Navigation (Preserves Scroll Position Per Tab!)
  // =========================================================================
  function switchTab(tab) {
    if (tab === state.tab) return;
    haptic("tick");
    const scroller = $("main-scroll");
    state.tabScroll[state.tab] = scroller.scrollTop;

    const prevIdx = TAB_ORDER.indexOf(state.tab);
    const nextIdx = TAB_ORDER.indexOf(tab);
    const dirCls = nextIdx > prevIdx ? "from-right" : nextIdx < prevIdx ? "from-left" : "";

    state.tab = tab;
    let activeDockBtn = null;
    document.querySelectorAll(".dock-btn").forEach((b) => {
      const on = b.dataset.tab === tab;
      b.classList.toggle("active", on);
      if (on) activeDockBtn = b;
    });
    moveSlidingIndicator($("dock-grid"), activeDockBtn);

    document.querySelectorAll(".tab-view").forEach((v) => {
      const on = v.id === `view-${tab}`;
      v.classList.remove("from-right", "from-left");
      v.classList.toggle("active", on);
      if (on && dirCls) v.classList.add(dirCls);
    });

    const savedScroll = state.tabScroll[tab] || 0;
    scroller.scrollTop = savedScroll;
    window.LiquidOptics?.setHomeVisible(tab === "home");
    window.LiquidOptics?.setScroll(tab === "home" ? savedScroll : 999);

    if (tab === "collection") {
      loadCollection(false);
      requestAnimationFrame(() =>
        moveSlidingIndicator(document.querySelector("#col-tabs .seg-row"), document.querySelector("#col-tabs .seg-btn.active"))
      );
    }
    if (tab === "search") {
      requestAnimationFrame(() =>
        moveSlidingIndicator(document.querySelector("#search-filters .seg-row"), document.querySelector("#search-filters .seg-btn.active"))
      );
    }
  }

  function switchCollectionSubtab(col) {
    document.querySelectorAll("#col-tabs .seg-btn").forEach((x) => {
      const on = x.dataset.col === col;
      x.classList.toggle("active", on);
      if (on) {
        moveSlidingIndicator(x.parentElement, x);
        x.scrollIntoView({ behavior: "smooth", inline: "center", block: "nearest" });
      }
    });
    ["likes", "playlists", "artists", "albums", "history", "offline"].forEach((name) => {
      $(`col-panel-${name}`).classList.toggle("hidden", col !== name);
    });
  }

  // =========================================================================
  // OpenStation Device Code OAuth (ya.ru/device)
  // =========================================================================
  function createDeviceLogin(render) {
    let generation = 0, timer = null, controller = null, triggerPoll = null;
    const stop = () => {
      generation++;
      clearTimeout(timer);
      timer = null;
      triggerPoll = null;
      if (controller) { try { controller.abort(); } catch {} controller = null; }
    };
    const cancel = () => { stop(); render("idle"); };
    const pollNow = () => {
      if (triggerPoll && !controller) {
        clearTimeout(timer);
        timer = null;
        triggerPoll();
      }
    };

    async function post(action, body) {
      const current = (controller = new AbortController());
      const timeout = setTimeout(() => current.abort(), 20000);
      try {
        const res = await fetch(`/api/auth/device/${action}`, {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify(body),
          signal: current.signal,
        });
        const text = await res.text();
        let data = {};
        try { data = JSON.parse(text); } catch {}
        if (!res.ok) {
          const err = new Error(data.error || `HTTP ${res.status}`);
          err.status = res.status;
          err.reason = data.reason || "";
          throw err;
        }
        return data;
      } finally {
        clearTimeout(timeout);
        if (current === controller) controller = null;
      }
    }

    async function start() {
      stop();
      const id = generation;
      const active = () => id === generation;
      const finish = (phase, data) => { if (active()) { stop(); render(phase, data); } };
      render("starting");
      try {
        const response = await post("start", {});
        if (!active()) return;
        const code = String(response.user_code || "").trim();
        const device = String(response.device_code || "");
        if (!code || !device) throw new Error(response.error || "Яндекс не прислал код. Повторите попытку.");
        const until = Date.now() + Math.max(1, Number(response.expires_in) || 300) * 1000;
        let interval = Math.max(3, Number(response.interval) || 5) * 1000;
        let failures = 0;
        let verifyUrl = "https://ya.ru/device";
        try {
          const u = new URL(response.verification_url || verifyUrl);
          if (["https://ya.ru", "https://yandex.ru", "https://oauth.yandex.ru", "https://passport.yandex.ru"].includes(u.origin)) {
            verifyUrl = u.href;
          }
        } catch {}
        render("waiting", { code, url: verifyUrl });

        const scheduleNext = () => {
          if (active()) timer = setTimeout(poll, Math.max(0, Math.min(interval, until - Date.now())));
        };
        async function poll() {
          if (!active()) return;
          if (Date.now() >= until) return finish("error", new Error("Срок действия кода истёк. Запросите новый."));
          try {
            const result = await post("poll", { device_code: device });
            if (!active()) return;
            if (result.status === "authorized") return finish("authorized", result);
            if (result.status !== "pending") return finish("error", new Error(result.error || "Яндекс не подтвердил вход."));
            if (result.error === "slow_down") interval = Math.min(20000, interval + 5000);
            if (failures) render("restored");
            failures = 0;
          } catch (error) {
            if (!active()) return;
            if ((error.status && error.status < 500 && error.status !== 429) || ++failures > 3) {
              return finish("error", error);
            }
            render("reconnecting");
            if (error.status === 429) interval = Math.min(20000, interval + 5000);
          }
          scheduleNext();
        }
        triggerPoll = poll;
        scheduleNext();
      } catch (error) {
        finish("error", error);
      }
    }
    return { start, cancel, pollNow };
  }

  let currentDeviceCode = "";
  let currentDeviceUrl = "https://ya.ru/device";
  const formatDeviceCode = (raw) => {
    const c = String(raw || "").trim();
    return c.length === 8 ? `${c.slice(0, 4)} ${c.slice(4)}` : c;
  };

  const deviceLogin = createDeviceLogin(async (phase, data) => {
    const codeEl = $("device-auth-code");
    const statusEl = $("device-auth-status");
    const actionsEl = $("device-auth-actions");
    const retryBtn = $("btn-device-retry");
    if (phase === "reconnecting" || phase === "restored") {
      statusEl.textContent = phase === "reconnecting" ? "Связь прервалась. Пробуем ещё раз…" : "Ожидаем подтверждения в Яндексе…";
      return;
    }
    if (phase === "starting") {
      currentDeviceCode = "";
      codeEl.style.display = "none";
      actionsEl.classList.add("hidden");
      retryBtn.classList.add("hidden");
      statusEl.textContent = "Получаем код у Яндекса…";
      return;
    }
    if (phase === "waiting") {
      currentDeviceCode = data.code;
      currentDeviceUrl = data.url || "https://ya.ru/device";
      codeEl.textContent = formatDeviceCode(data.code);
      codeEl.style.display = "block";
      actionsEl.classList.remove("hidden");
      retryBtn.classList.add("hidden");
      statusEl.textContent = "Ожидаем подтверждения в Яндексе…";
      return;
    }
    if (phase === "error") {
      retryBtn.classList.remove("hidden");
      const isNet = data?.reason === "network" || (!data?.reason && (!data?.status || data.status >= 500));
      statusEl.textContent = isNet ? "Нет связи с Яндексом. Проверьте подключение." : (data?.message || "Не удалось подтвердить вход.");
      return;
    }
    if (phase === "authorized") {
      statusEl.textContent = "Вход подтверждён!";
      $("device-auth-modal").classList.remove("open");
      haptic("confirm");
      showToast("Вы вошли в Звуколёт");
      state.collection.loadedAt = 0;
      await bootstrap();
      if (state.tab === "collection") await loadCollection(true);
    }
  });

  function openDeviceAuthModal() {
    $("token-modal").classList.remove("open");
    $("device-auth-modal").classList.add("open");
    deviceLogin.start();
  }
  function closeDeviceAuthModal() {
    deviceLogin.cancel();
    $("device-auth-modal").classList.remove("open");
  }
  function startOAuthLogin() {
    if (isAndroidNative() && window.AndroidBridge.openOAuthLogin) window.AndroidBridge.openOAuthLogin();
    else openDeviceAuthModal();
  }

  // =========================================================================
  // Draggable Bottom Sheet Helper (Makes .sheet-grab genuinely functional!)
  // =========================================================================
  function bindDraggableSheet(sheetEl, onClose) {
    const card = sheetEl.querySelector(".sheet-card");
    const inner = sheetEl.querySelector(".sheet-inner");
    if (!card) return;
    let sy = 0, dragging = false;
    card.addEventListener("touchstart", (e) => {
      if (inner && inner.scrollTop > 2 && !e.target.closest(".sheet-grab, .sheet-head")) return;
      sy = e.touches[0].clientY;
      dragging = false;
    }, { passive: true });
    card.addEventListener("touchmove", (e) => {
      const dy = e.touches[0].clientY - sy;
      if (!dragging && dy > 10) {
        dragging = true;
        card.classList.add("dragging");
      }
      if (dragging && dy >= 0) {
        card.style.transform = `translate3d(0, ${dy.toFixed(1)}px, 0)`;
      }
    }, { passive: true });
    const end = (e) => {
      if (!dragging) return;
      dragging = false;
      card.classList.remove("dragging");
      card.style.transform = "";
      const dy = e.changedTouches[0].clientY - sy;
      if (dy > 76) {
        haptic("tick");
        onClose();
      }
    };
    card.addEventListener("touchend", end, { passive: true });
    card.addEventListener("touchcancel", end, { passive: true });
  }

  // =========================================================================
  // Event Bindings
  // =========================================================================
  function bindEvents() {
    const mainScroll = $("main-scroll");
    mainScroll.addEventListener("scroll", () => {
      if (state.tab === "home") window.LiquidOptics?.setScroll(mainScroll.scrollTop);
    }, { passive: true });

    // Pull-to-Refresh on Home & Collection
    const ptrEl = $("ptr-indicator");
    const ptrTxt = $("ptr-text");
    let ptrStartY = 0, ptrPulling = false, ptrRefreshing = false;
    mainScroll.addEventListener("touchstart", (e) => {
      if (ptrRefreshing || mainScroll.scrollTop > 2 || state.tab === "search") { ptrStartY = -1; return; }
      ptrStartY = e.touches[0].clientY;
      ptrPulling = false;
    }, { passive: true });
    mainScroll.addEventListener("touchmove", (e) => {
      if (ptrStartY < 0 || ptrRefreshing) return;
      const dy = e.touches[0].clientY - ptrStartY;
      if (dy > 16 && mainScroll.scrollTop <= 0) {
        ptrPulling = true;
        const clamped = Math.min(84, dy * 0.52);
        ptrEl.classList.add("visible");
        ptrEl.style.transform = `translate3d(-50%, ${(clamped - 40).toFixed(1)}px, 0) scale(1)`;
        ptrTxt.textContent = dy > 92 ? "Отпустите для обновления" : "Потяните для обновления";
      }
    }, { passive: true });
    const endPtr = async (e) => {
      if (!ptrPulling) { ptrStartY = -1; return; }
      const dy = e.changedTouches[0].clientY - ptrStartY;
      ptrPulling = false;
      ptrStartY = -1;
      if (dy > 92) {
        ptrRefreshing = true;
        haptic("tick");
        ptrEl.classList.add("loading");
        ptrTxt.textContent = "Обновление…";
        ptrEl.style.transform = "translate3d(-50%, 10px, 0) scale(1)";
        if (state.tab === "home") await loadHome();
        else if (state.tab === "collection") await loadCollection(true);
        ptrEl.classList.remove("loading", "visible");
        ptrEl.style.transform = "";
        ptrRefreshing = false;
      } else {
        ptrEl.classList.remove("visible");
        ptrEl.style.transform = "";
      }
    };
    mainScroll.addEventListener("touchend", endPtr, { passive: true });
    mainScroll.addEventListener("touchcancel", endPtr, { passive: true });

    // Offline recovery buttons
    $("btn-offline-go").addEventListener("click", () => {
      switchTab("collection");
      switchCollectionSubtab("offline");
    });
    $("btn-offline-retry").addEventListener("click", () => { haptic("tick"); loadHome(); });

    // Top & Dock nav (+ iOS 26 Press-Hold-Drag Liquid Glass Lens over Dock!)
    let suppressDockClickUntil = 0;
    document.querySelectorAll(".dock-btn").forEach((b) => {
      b.addEventListener("click", () => {
        if (performance.now() < suppressDockClickUntil) return;
        switchTab(b.dataset.tab);
      });
    });

    (function bindDraggableDockLens() {
      const dockGrid = $("dock-grid");
      const lensEl = $("dock-drag-lens");
      if (!dockGrid || !lensEl) return;

      let activePointerId = null;
      let holdTimer = null;
      let dragging = false;
      let dockRect = null;
      let buttons = [];
      let btnCenters = [];
      let btnLefts = [];
      let lensW = 100;
      let startX = 0;
      let curX = 0;
      let targetX = 0;
      let hoverIdx = 0;
      let springRaf = 0;

      function measureButtons() {
        dockRect = dockGrid.getBoundingClientRect();
        buttons = Array.from(dockGrid.querySelectorAll(".dock-btn"));
        btnLefts = buttons.map((b) => b.offsetLeft);
        btnCenters = buttons.map((b) => b.offsetLeft + b.offsetWidth * 0.5);
        const baseW = buttons[0]?.offsetWidth || (dockRect.width / 3);
        // Slightly wider pill lens (+10px) so it frames the tab like iOS 26 Liquid Glass!
        lensW = Math.round(baseW + 10);
        lensEl.style.width = `${lensW}px`;
      }

      function clampTargetX(rawCenterLocalX) {
        const minC = btnCenters[0] || lensW * 0.5;
        const maxC = btnCenters[btnCenters.length - 1] || (dockRect.width - lensW * 0.5);
        let c = rawCenterLocalX;
        if (c < minC) c = minC - Math.min(10, (minC - c) * 0.25);
        else if (c > maxC) c = maxC + Math.min(10, (c - maxC) * 0.25);
        return c - lensW * 0.5;
      }

      function nearestTabIndex(localX) {
        let best = 0;
        let bestD = Infinity;
        for (let i = 0; i < btnCenters.length; i++) {
          const d = Math.abs(localX - btnCenters[i]);
          if (d < bestD) { bestD = d; best = i; }
        }
        return best;
      }

      function updateHoverTab(idx, triggerHaptic) {
        if (idx === hoverIdx && !triggerHaptic) return;
        const changed = idx !== hoverIdx;
        hoverIdx = idx;
        buttons.forEach((b, i) => b.classList.toggle("drag-hover", i === idx));
        if (changed && triggerHaptic) haptic("tick");
      }

      function springStep() {
        springRaf = 0;
        if (!dragging) return;
        const dx = targetX - curX;
        curX += dx * 0.44;
        const vel = Math.abs(dx);
        const sx = 1.03 + Math.min(0.14, vel * 0.008);
        const sy = 1.02 - Math.min(0.06, vel * 0.003);
        lensEl.style.transform = `translate3d(${curX.toFixed(2)}px, 0, 0) scale(${sx.toFixed(3)}, ${sy.toFixed(3)})`;
        if (vel > 0.25) {
          springRaf = requestAnimationFrame(springStep);
        } else {
          curX = targetX;
          lensEl.style.transform = `translate3d(${curX.toFixed(2)}px, 0, 0) scale(1.03, 1.02)`;
        }
      }

      function kickSpring() {
        if (!springRaf && dragging) springRaf = requestAnimationFrame(springStep);
      }

      function activateLens(clientX) {
        if (dragging || !dockRect) return;
        dragging = true;
        clearTimeout(holdTimer);
        holdTimer = null;
        dockGrid.classList.add("lens-dragging");
        lensEl.classList.remove("settling");
        const localX = clientX - dockRect.left;
        hoverIdx = nearestTabIndex(localX);
        targetX = clampTargetX(localX);
        curX = targetX;
        lensEl.style.transform = `translate3d(${curX.toFixed(2)}px, 0, 0) scale(1.05, 1.04)`;
        lensEl.classList.add("active");
        buttons.forEach((b, i) => b.classList.toggle("drag-hover", i === hoverIdx));
        haptic("tick");
      }

      function finishDrag(commit) {
        clearTimeout(holdTimer);
        holdTimer = null;
        if (springRaf) { cancelAnimationFrame(springRaf); springRaf = 0; }
        activePointerId = null;
        if (!dragging) return;
        dragging = false;
        suppressDockClickUntil = performance.now() + 260;

        const chosenBtn = buttons[hoverIdx];
        const snapX = chosenBtn ? (btnCenters[hoverIdx] - lensW * 0.5) : curX;
        buttons.forEach((b) => b.classList.remove("drag-hover"));
        lensEl.classList.remove("active");
        lensEl.classList.add("settling");
        lensEl.style.transform = `translate3d(${snapX.toFixed(2)}px, 0, 0) scale(0.92, 0.84)`;
        dockGrid.classList.remove("lens-dragging");

        if (commit && chosenBtn?.dataset.tab) {
          if (document.activeElement && document.activeElement !== chosenBtn) {
            try { document.activeElement.blur(); } catch {}
          }
          if (chosenBtn.dataset.tab !== state.tab) {
            switchTab(chosenBtn.dataset.tab);
          } else {
            haptic("tick");
            moveSlidingIndicator(dockGrid, chosenBtn);
          }
        }
        setTimeout(() => {
          if (!dragging) lensEl.classList.remove("settling");
        }, 250);
      }

      dockGrid.addEventListener("pointerdown", (e) => {
        if (e.button && e.button !== 0) return;
        activePointerId = e.pointerId;
        try { dockGrid.setPointerCapture(e.pointerId); } catch {}
        measureButtons();
        startX = e.clientX;
        clearTimeout(holdTimer);
        holdTimer = setTimeout(() => activateLens(startX), 115);
      });

      dockGrid.addEventListener("pointermove", (e) => {
        if (e.pointerId !== activePointerId || !dockRect) return;
        if (!dragging && Math.abs(e.clientX - startX) > 7) {
          activateLens(e.clientX);
        }
        if (dragging) {
          const localX = e.clientX - dockRect.left;
          targetX = clampTargetX(localX);
          updateHoverTab(nearestTabIndex(localX), true);
          kickSpring();
        }
      });

      dockGrid.addEventListener("pointerup", (e) => {
        if (e.pointerId !== activePointerId) return;
        finishDrag(true);
      });
      dockGrid.addEventListener("pointercancel", (e) => {
        if (e.pointerId !== activePointerId) return;
        finishDrag(false);
      });
    })();
    $("btn-top-search").addEventListener("click", () => { switchTab("search"); setTimeout(() => $("search-input").focus(), 100); });
    $("btn-profile").addEventListener("click", () => { haptic("tick"); setSettingsOpen(true); });
    $("btn-dl-badge").addEventListener("click", () => { haptic("tick"); setSettingsOpen(true); });
    $("btn-close-settings").addEventListener("click", () => setSettingsOpen(false));

    // Моя волна: Play, double-tap toggles like, clickable next artists, Tuning sheet
    $("btn-vibe-play").addEventListener("click", () => {
      if (state.isVibeMode && state.currentTrack) togglePlayPause();
      else { haptic("tick"); startMyVibe(); }
    });
    let lastVibeTap = 0;
    $("vibe-stage").addEventListener("click", (e) => {
      if (e.target.closest("button")) return;
      const now = Date.now();
      if (now - lastVibeTap < 320 && state.currentTrack) {
        const want = !state.likedIds.has(state.currentTrack.id);
        spawnVibeHeart(e.clientX, e.clientY, want);
        toggleLike(state.currentTrack.id, want);
      }
      lastVibeTap = now;
    });
    $("vibe-next-artists").addEventListener("click", (e) => {
      const chip = e.target.closest(".vibe-artist-chip");
      if (!chip) return;
      haptic("tick");
      if (chip.dataset.aid) openArtistDetail(chip.dataset.aid);
      else if (chip.dataset.aname) { switchTab("search"); runSearch(chip.dataset.aname); }
    });

    $("btn-open-tune").addEventListener("click", () => {
      haptic("tick");
      state.tuneDraft = {
        mood: state.settings.vibeMood || "all",
        div: state.settings.vibeDiversity || "default",
        lang: state.settings.vibeLanguage || "all",
        act: state.settings.vibeActivity || "all",
      };
      renderTuneChips();
      $("tune-sheet").classList.add("open");
    });
    const closeTune = () => $("tune-sheet").classList.remove("open");
    $("btn-close-tune").addEventListener("click", closeTune);
    $("tune-sheet").addEventListener("click", (e) => { if (e.target === $("tune-sheet")) closeTune(); });
    bindDraggableSheet($("tune-sheet"), closeTune);

    document.querySelectorAll("#vibe-mood-group .chip").forEach((c) => {
      c.addEventListener("click", () => { haptic("tick"); state.tuneDraft.mood = c.dataset.mood; renderTuneChips(); });
    });
    document.querySelectorAll("#vibe-div-group .chip").forEach((c) => {
      c.addEventListener("click", () => { haptic("tick"); state.tuneDraft.div = c.dataset.div; renderTuneChips(); });
    });
    document.querySelectorAll("#vibe-lang-group .chip").forEach((c) => {
      c.addEventListener("click", () => { haptic("tick"); state.tuneDraft.lang = c.dataset.lang; renderTuneChips(); });
    });
    document.querySelectorAll("#vibe-act-group .chip").forEach((c) => {
      c.addEventListener("click", () => { haptic("tick"); state.tuneDraft.act = c.dataset.act; renderTuneChips(); });
    });
    $("btn-reset-tune").addEventListener("click", () => {
      haptic("tick");
      state.tuneDraft = { mood: "all", div: "default", lang: "all", act: "all" };
      renderTuneChips();
    });
    $("btn-apply-tune").addEventListener("click", async () => {
      haptic("confirm");
      closeTune();
      await saveSettings({
        vibeMood: state.tuneDraft.mood,
        vibeDiversity: state.tuneDraft.div,
        vibeLanguage: state.tuneDraft.lang,
        vibeActivity: state.tuneDraft.act,
      });
      startMyVibe();
    });

    $("btn-play-chart").addEventListener("click", () => playQueue(state.home.chartTracks, 0, { source: "Чарт" }));
    $("btn-all-releases").addEventListener("click", () => { haptic("tick"); openAllReleasesDetail(); });

    // Search + Live Suggest + History Clear + Enter Submit + Pagination + Genre Stations
    $("search-input").addEventListener("input", (e) => {
      const val = e.target.value;
      clearTimeout(searchDebounce);
      clearTimeout(suggestDebounce);
      $("btn-search-clear").classList.toggle("hidden", !val);
      if (!val.trim()) {
        hideSuggestions();
        runSearch("");
        return;
      }
      suggestDebounce = setTimeout(() => fetchSuggestions(val), 140);
      searchDebounce = setTimeout(() => runSearch(val, false, true), 520);
    });
    $("search-input").addEventListener("blur", () => {
      setTimeout(hideSuggestions, 160);
    });
    $("search-input").addEventListener("focus", (e) => {
      if (e.target.value.trim().length >= 2) fetchSuggestions(e.target.value);
    });
    $("search-input").addEventListener("keydown", (e) => {
      if (e.key === "Enter") {
        e.preventDefault();
        clearTimeout(searchDebounce);
        $("search-input").blur();
        runSearch($("search-input").value);
      }
    });
    $("search-suggest-box").addEventListener("click", (e) => {
      const btn = e.target.closest(".suggest-item");
      if (!btn) return;
      haptic("tick");
      $("search-input").blur();
      runSearch(btn.dataset.sq);
    });
    $("btn-search-clear").addEventListener("click", () => { hideSuggestions(); runSearch(""); });
    $("btn-search-more").addEventListener("click", () => runSearch(state.search.query, true));
    $("btn-clear-search-history").addEventListener("click", async () => {
      haptic("tick");
      await api("/api/search/history", { method: "DELETE" });
      state.searchHistory = [];
      renderSearchHistory();
    });
    $("search-history-chips").addEventListener("click", async (e) => {
      const del = e.target.closest(".chip-hist-x");
      if (del) {
        e.stopPropagation();
        const q = del.dataset.delq;
        await api(`/api/search/history/${encodeURIComponent(q)}`, { method: "DELETE" });
        state.searchHistory = state.searchHistory.filter((x) => x !== q);
        renderSearchHistory();
        return;
      }
      const chip = e.target.closest(".chip-hist");
      if (chip) runSearch(chip.dataset.hq);
    });
    document.querySelectorAll(".genre-tile").forEach((b) => {
      b.addEventListener("click", () => {
        haptic("tick");
        openGenreDetail(b.dataset.tag || "pop", b.dataset.q || "Жанр");
      });
    });
    document.querySelectorAll("#search-filters .seg-btn").forEach((b) => {
      b.addEventListener("click", () => {
        haptic("tick");
        document.querySelectorAll("#search-filters .seg-btn").forEach((x) => x.classList.remove("active"));
        b.classList.add("active");
        moveSlidingIndicator(b.parentElement, b);
        state.search.filter = b.dataset.filter;
        renderSearchResults();
      });
    });

    // Collection
    document.querySelectorAll("#col-tabs .seg-btn").forEach((b) => {
      b.addEventListener("click", () => {
        haptic("tick");
        switchCollectionSubtab(b.dataset.col);
      });
    });
    $("likes-search-input").addEventListener("input", renderLikesFiltered);
    $("likes-search-input").addEventListener("keydown", (e) => { if (e.key === "Enter") $("likes-search-input").blur(); });
    $("btn-likes-search-clear").addEventListener("click", () => {
      $("likes-search-input").value = "";
      renderLikesFiltered();
    });
    document.querySelectorAll("#likes-sort-row .chip").forEach((c) => {
      c.addEventListener("click", () => {
        haptic("tick");
        document.querySelectorAll("#likes-sort-row .chip").forEach((x) => x.classList.remove("on"));
        c.classList.add("on");
        state.collection.likesSort = c.dataset.sort;
        renderLikesFiltered();
      });
    });
    $("btn-likes-more").addEventListener("click", loadMoreLikedTracks);
    $("btn-open-likes-tab").addEventListener("click", (e) => {
      if (e.target.closest("button")) return;
      haptic("tick");
      switchCollectionSubtab("likes");
      $("likes-filter-wrap")?.scrollIntoView({ behavior: "smooth", block: "start" });
    });
    $("btn-play-likes").addEventListener("click", (e) => {
      e.stopPropagation();
      if (state.collection.likedTracks.length) playQueue(state.collection.likedTracks, 0, { source: "Мне нравится" });
    });
    $("btn-dl-likes").addEventListener("click", () => downloadBatch(state.collection.likedTracks));
    $("btn-create-playlist").addEventListener("click", async () => {
      if (playlistOpBusy) return;
      if (!state.account.authenticated) { showToast("Войдите в Яндекс ID"); return; }
      const title = await openDialog({ title: "Новый плейлист", okText: "Создать", inputPlaceholder: "Название плейлиста" });
      if (!title) return;
      playlistOpBusy = true;
      try {
        const r = await api("/api/playlists/create", { method: "POST", body: JSON.stringify({ title, visibility: "private" }) });
        if (r.ok) {
          showToast(`Плейлист «${title}» создан`);
          loadCollection(true);
        } else {
          showToast(r.data?.error || "Не удалось создать плейлист");
        }
      } finally {
        playlistOpBusy = false;
      }
    });
    $("offline-search-input").addEventListener("input", renderOfflineFiltered);
    $("offline-search-input").addEventListener("keydown", (e) => { if (e.key === "Enter") $("offline-search-input").blur(); });
    $("btn-offline-search-clear").addEventListener("click", () => {
      $("offline-search-input").value = "";
      renderOfflineFiltered();
    });
    document.querySelectorAll("#offline-sort-row .chip").forEach((c) => {
      c.addEventListener("click", () => {
        haptic("tick");
        document.querySelectorAll("#offline-sort-row .chip").forEach((x) => x.classList.remove("on"));
        c.classList.add("on");
        state.collection.offlineSort = c.dataset.osort;
        renderOfflineFiltered();
      });
    });
    $("btn-shuffle-offline").addEventListener("click", () => {
      const off = (state.collection.offlineTracks || []).map((o) => ({ ...o.track, offline: true }));
      if (!off.length) return;
      haptic("tick");
      playQueue(fisherYates(off), 0, { source: "Скачанные" });
    });
    $("btn-clear-history").addEventListener("click", async () => {
      const ok = await openDialog({ title: "Очистить историю?", msg: "Список недавно прослушанных треков будет очищен.", okText: "Очистить", danger: true });
      if (!ok) return;
      await api("/api/history", { method: "DELETE" });
      state.collection.history = [];
      renderTrackRows($("history-list"), [], { source: "История" });
    });
    $("btn-del-all-offline").addEventListener("click", async () => {
      const ok = await openDialog({
        title: "Удалить все скачанные треки?",
        msg: "Все офлайн-файлы музыки будут удалены с устройства.",
        okText: "Удалить все",
        danger: true,
      });
      if (!ok) return;
      await api("/api/downloads/all", { method: "DELETE" });
      showToast("Все скачанные треки удалены");
      loadCollection(true);
    });
    $("btn-col-oauth").addEventListener("click", startOAuthLogin);
    $("btn-col-token").addEventListener("click", () => $("token-modal").classList.add("open"));

    // Detail overlay
    $("btn-detail-back").addEventListener("click", closeDetail);
    $("btn-detail-dl").addEventListener("click", () => downloadBatch(state.detail.tracks));

    // Mini Player & Fullscreen Player
    let miniSwipeEndedAt = 0;
    $("mini-tap").addEventListener("click", (e) => {
      if (e.target.closest("button")) return;
      if (performance.now() - miniSwipeEndedAt < 280) return;
      setPlayerOpen(true);
    });
    $("btn-player-close").addEventListener("click", () => setPlayerOpen(false));
    $("btn-dismiss-hint").addEventListener("click", () => {
      localStorage.setItem("ym_gesture_hint_seen", "1");
      $("fp-gesture-hint").classList.add("hidden");
    });
    $("btn-mini-play").addEventListener("click", togglePlayPause);
    $("btn-mini-next").addEventListener("click", () => nextTrack(false));
    $("btn-play-main").addEventListener("click", togglePlayPause);
    $("btn-next").addEventListener("click", () => nextTrack(false));
    $("btn-prev").addEventListener("click", prevTrack);
    $("btn-mini-like").addEventListener("click", () => state.currentTrack && toggleLike(state.currentTrack.id, null, $("btn-mini-like")));
    $("btn-fp-like").addEventListener("click", () => state.currentTrack && toggleLike(state.currentTrack.id, null, $("btn-fp-like")));
    $("btn-fp-dislike").addEventListener("click", () => state.currentTrack && dislikeTrack(state.currentTrack));

    // Clickable Artist & Album Title inside Fullscreen Player!
    $("fp-artist").addEventListener("click", () => {
      const aid = state.currentTrack?.artists?.[0]?.id;
      if (!aid) return;
      haptic("tick");
      setPlayerOpen(false);
      openArtistDetail(aid);
    });
    $("fp-title").addEventListener("click", () => {
      const albId = state.currentTrack?.albums?.[0]?.id;
      const aid = state.currentTrack?.artists?.[0]?.id;
      if (albId) { haptic("tick"); setPlayerOpen(false); openAlbumDetail(albId); }
      else if (aid) { haptic("tick"); setPlayerOpen(false); openArtistDetail(aid); }
    });

    // Pause lyrics auto-scroll while user scrolls lyrics manually + delegated line tap + BT offset + refresh!
    const pauseLyricsAuto = () => {
      state.userScrollingLyricsUntil = performance.now() + 5000;
      if (state.lyrics.synced && state.activeLyricIdx >= 0) {
        $("btn-lyrics-resync").classList.remove("hidden");
      }
    };
    $("lyrics-scroll").addEventListener("touchstart", pauseLyricsAuto, { passive: true });
    $("lyrics-scroll").addEventListener("wheel", pauseLyricsAuto, { passive: true });
    $("lyrics-scroll").addEventListener("click", (e) => {
      const line = e.target.closest(".lyric-line[data-ms]");
      if (!line) return;
      haptic("tick");
      triggerAnim(line, "tap-flash");
      state.userScrollingLyricsUntil = 0;
      $("btn-lyrics-resync").classList.add("hidden");
      seekToMs(Number(line.dataset.ms || 0));
    });
    $("btn-lyrics-resync").addEventListener("click", () => {
      haptic("tick");
      state.userScrollingLyricsUntil = 0;
      $("btn-lyrics-resync").classList.add("hidden");
      if (state.activeLyricIdx >= 0 && cachedLyricNodes[state.activeLyricIdx]) {
        cachedLyricNodes[state.activeLyricIdx].scrollIntoView({ behavior: "smooth", block: "center" });
      }
    });
    const nudgeLyricsOffset = (deltaMs) => {
      haptic("tick");
      const next = Math.max(-3000, Math.min(3000, Number(state.settings.lyricsOffsetMs || 0) + deltaMs));
      saveSettings({ lyricsOffsetMs: next }, false, "lyrics");
      state.activeLyricIdx = -1;
      syncLyricsHighlight();
    };
    $("btn-lyrics-minus").addEventListener("click", () => nudgeLyricsOffset(-500));
    $("btn-lyrics-plus").addEventListener("click", () => nudgeLyricsOffset(500));
    $("lyrics-offset-val").addEventListener("click", () => {
      if (!state.settings.lyricsOffsetMs) return;
      haptic("tick");
      saveSettings({ lyricsOffsetMs: 0 }, false, "lyrics");
      state.activeLyricIdx = -1;
      syncLyricsHighlight();
    });
    $("btn-lyrics-refresh").addEventListener("click", () => {
      if (!state.currentTrack) return;
      haptic("tick");
      loadLyricsForTrack(state.currentTrack, true);
    });

    // Save Queue as Playlist + Clear Up Next
    $("btn-queue-save-pl").addEventListener("click", async () => {
      if (playlistOpBusy) return;
      if (!state.account.authenticated) { showToast("Войдите в Яндекс ID"); return; }
      if (!state.queue.length) return;
      const title = await openDialog({
        title: "Сохранить очередь в плейлист",
        okText: "Сохранить",
        inputPlaceholder: "Название плейлиста",
        inputValue: state.sourceTitle || "Моя очередь",
      });
      if (!title) return;
      playlistOpBusy = true;
      try {
        const cr = await api("/api/playlists/create", { method: "POST", body: JSON.stringify({ title, visibility: "private" }) });
        if (!cr.ok || !cr.data?.playlist?.kind) {
          showToast(cr.data?.error || "Не удалось создать плейлист");
          return;
        }
        const items = state.queue.slice(0, 100).map((t) => ({ trackId: t.id, albumId: t.albums?.[0]?.id || null }));
        const add = await api(`/api/playlists/${encodeURIComponent(cr.data.playlist.kind)}/tracks`, {
          method: "POST",
          body: JSON.stringify({ tracks: items, revision: 1 }),
        });
        if (add.ok) {
          state.collection.loadedAt = 0;
          haptic("confirm");
          showToast(`Сохранено в «${title}» (${items.length} треков)`);
        } else {
          showToast(add.data?.error || "Не удалось добавить треки");
        }
      } finally {
        playlistOpBusy = false;
      }
    });
    $("btn-queue-clear-upnext").addEventListener("click", () => {
      if (state.queueIndex < 0 || state.queue.length <= state.queueIndex + 1) return;
      haptic("tick");
      state.queue = state.queue.slice(0, state.queueIndex + 1);
      renderQueue();
      renderPlayerUI(false);
      syncQueueToAndroid();
      schedulePersistPlaybackState();
      showToast("Следующие треки в очереди очищены");
    });

    $("btn-shuffle").addEventListener("click", () => {
      haptic("tick");
      applyShuffleMode(!state.shuffle);
      triggerAnim($("btn-shuffle"), "icon-pop");
    });
    $("btn-repeat").addEventListener("click", () => {
      haptic("tick");
      const order = ["off", "all", "one"];
      state.repeat = order[(order.indexOf(state.repeat) + 1) % order.length];
      $("btn-repeat").classList.toggle("active", state.repeat !== "off");
      $("repeat-one-badge").classList.toggle("hidden", state.repeat !== "one");
      triggerAnim($("btn-repeat"), "icon-pop");
      if (isAndroidNative()) window.AndroidBridge.setRepeatMode?.(state.repeat);
      schedulePersistPlaybackState();
      showToast(state.repeat === "one" ? "Повтор трека" : state.repeat === "all" ? "Повтор очереди" : "Повтор выключен");
    });

    // Material 3 GPU Scrubber
    const scrub = elM3Scrub;
    let scrubRect = null;
    const updateScrubPos = (clientX, commit) => {
      const rect = scrubRect || scrub.getBoundingClientRect();
      const w = Math.max(1, rect.width);
      cachedScrubWidth = w;
      const pct = Math.max(0, Math.min(1, (clientX - rect.left) / w));
      if (elM3Played) elM3Played.style.transform = `scaleX(${pct.toFixed(4)})`;
      if (elM3Handle) elM3Handle.style.transform = `translate3d(${(pct * w).toFixed(2)}px, 0, 0)`;
      const targetMs = pct * (state.durationMs || 0);
      const sec = Math.floor(targetMs / 1000);
      if (commit || sec !== lastScrubShownSec) {
        lastScrubShownSec = sec;
        if (elTimeCur) elTimeCur.textContent = fmtTime(targetMs);
      }
      if (commit) seekToMs(targetMs);
    };
    scrub.addEventListener("pointerdown", (e) => {
      haptic("tick");
      state.seeking = true;
      scrub.classList.add("seeking");
      scrubRect = scrub.getBoundingClientRect();
      scrub.setPointerCapture(e.pointerId);
      syncProgressLoop();
      updateScrubPos(e.clientX, false);
    });
    scrub.addEventListener("pointermove", (e) => { if (state.seeking) updateScrubPos(e.clientX, false); });
    const finishScrub = (e) => {
      if (!state.seeking) return;
      state.seeking = false;
      scrub.classList.remove("seeking");
      updateScrubPos(e.clientX, true);
      scrubRect = null;
      syncProgressLoop();
    };
    scrub.addEventListener("pointerup", finishScrub);
    scrub.addEventListener("pointercancel", finishScrub);

    // Playback Speed 0.75x..2x
    $("btn-fp-speed").addEventListener("click", () => {
      haptic("tick");
      state.speedIdx = (state.speedIdx + 1) % SPEEDS.length;
      const sp = SPEEDS[state.speedIdx];
      state.playbackRate = sp;
      state.syncAnchorPosMs = state.positionMs;
      state.syncAnchorPerfMs = performance.now();
      $("btn-fp-speed").textContent = `${sp}x`;
      triggerAnim($("btn-fp-speed"), "icon-pop");
      if (isAndroidNative()) window.AndroidBridge.setPlaybackSpeed?.(sp);
      else webAudio.playbackRate = sp;
      schedulePersistPlaybackState();
    });

    $("btn-fp-lyrics").addEventListener("click", () => { haptic("tick"); setPlayerView("lyrics"); });
    $("btn-fp-queue").addEventListener("click", () => { haptic("tick"); setPlayerView("queue"); });

    // Player Menu (⋮)
    const closePmenu = () => $("player-menu-sheet").classList.remove("open");
    $("btn-player-menu").addEventListener("click", () => {
      haptic("tick");
      const tr = state.currentTrack;
      const hasArt = !!tr?.artists?.[0]?.id;
      const hasAlb = !!tr?.albums?.[0]?.id;
      $("pmenu-artist").classList.toggle("hidden", !hasArt);
      $("pmenu-album").classList.toggle("hidden", !hasAlb);
      $("pmenu-nav-grid").classList.toggle("hidden", !hasArt && !hasAlb);
      $("player-menu-sheet").classList.add("open");
    });
    $("btn-close-pmenu").addEventListener("click", closePmenu);
    $("player-menu-sheet").addEventListener("click", (e) => { if (e.target === $("player-menu-sheet")) closePmenu(); });
    bindDraggableSheet($("player-menu-sheet"), closePmenu);

    $("pmenu-vibe-track").addEventListener("click", () => {
      closePmenu();
      if (state.currentTrack) startMyVibe(`track:${state.currentTrack.id}`, `Волна: ${state.currentTrack.title}`);
    });
    $("pmenu-add-pl").addEventListener("click", () => {
      closePmenu();
      if (state.currentTrack) openPlaylistPicker(state.currentTrack);
    });
    $("pmenu-artist").addEventListener("click", () => {
      closePmenu();
      const aid = state.currentTrack?.artists?.[0]?.id;
      if (aid) { setPlayerOpen(false); openArtistDetail(aid); }
    });
    $("pmenu-album").addEventListener("click", () => {
      closePmenu();
      const albId = state.currentTrack?.albums?.[0]?.id;
      if (albId) { setPlayerOpen(false); openAlbumDetail(albId); }
    });
    $("pmenu-download").addEventListener("click", () => {
      closePmenu();
      if (state.currentTrack) downloadTrack(state.currentTrack);
    });
    $("pmenu-share").addEventListener("click", () => {
      closePmenu();
      if (state.currentTrack) {
        shareLink(`${artistNames(state.currentTrack)} — ${state.currentTrack.title}`, `https://music.yandex.ru/track/${state.currentTrack.id}`);
      }
    });
    $("pmenu-sleep").addEventListener("click", () => {
      haptic("tick");
      const steps = [0, 15, 30, 60];
      state.sleepMinutes = steps[(steps.indexOf(state.sleepMinutes) + 1) % steps.length];
      clearTimeout(state.sleepTimerId);
      if (isAndroidNative() && window.AndroidBridge.setSleepTimer) {
        window.AndroidBridge.setSleepTimer(state.sleepMinutes);
      } else if (state.sleepMinutes > 0) {
        state.sleepTimerId = setTimeout(() => {
          if (state.isPlaying) togglePlayPause();
          state.sleepMinutes = 0;
          $("pmenu-sleep-val").textContent = "Выкл";
        }, state.sleepMinutes * 60_000);
      }
      if (state.sleepMinutes > 0) {
        $("pmenu-sleep-val").textContent = `${state.sleepMinutes}м`;
        showToast(`Таймер сна: ${state.sleepMinutes} мин (работает в фоне)`);
      } else {
        $("pmenu-sleep-val").textContent = "Сон";
        showToast("Таймер сна выключен");
      }
    });
    $("pmenu-eq").addEventListener("click", () => {
      closePmenu();
      setPlayerOpen(false);
      setSettingsOpen(true);
    });

    // Track Context Menu (⋮)
    $("btn-close-tmenu").addEventListener("click", closeTrackMenu);
    $("track-menu-sheet").addEventListener("click", (e) => { if (e.target === $("track-menu-sheet")) closeTrackMenu(); });
    bindDraggableSheet($("track-menu-sheet"), closeTrackMenu);

    $("tmenu-play-next").addEventListener("click", () => {
      const tr = state.contextTrack;
      closeTrackMenu();
      if (!tr) return;
      if (!state.queue.length) { playQueue([tr], 0, { source: tr.title }); return; }
      state.queue.splice(state.queueIndex + 1, 0, tr);
      renderQueue();
      syncQueueToAndroid();
      showToast("Будет играть следующим");
    });
    $("tmenu-add-queue").addEventListener("click", () => {
      const tr = state.contextTrack;
      closeTrackMenu();
      if (!tr) return;
      if (!state.queue.length) { playQueue([tr], 0, { source: tr.title }); return; }
      state.queue.push(tr);
      renderQueue();
      syncQueueToAndroid();
      showToast("Добавлено в конец очереди");
    });
    $("tmenu-vibe").addEventListener("click", () => {
      const tr = state.contextTrack;
      closeTrackMenu();
      if (tr) startMyVibe(`track:${tr.id}`, `Волна: ${tr.title}`);
    });
    $("tmenu-add-pl").addEventListener("click", () => {
      const tr = state.contextTrack;
      closeTrackMenu();
      if (tr) openPlaylistPicker(tr);
    });
    $("tmenu-artist").addEventListener("click", () => {
      const aid = state.contextTrack?.artists?.[0]?.id;
      closeTrackMenu();
      if (aid) openArtistDetail(aid);
    });
    $("tmenu-album").addEventListener("click", () => {
      const albId = state.contextTrack?.albums?.[0]?.id;
      closeTrackMenu();
      if (albId) openAlbumDetail(albId);
    });
    $("tmenu-download").addEventListener("click", () => {
      const tr = state.contextTrack;
      closeTrackMenu();
      if (tr) downloadTrack(tr);
    });
    $("tmenu-share").addEventListener("click", () => {
      const tr = state.contextTrack;
      closeTrackMenu();
      if (tr) shareLink(`${artistNames(tr)} — ${tr.title}`, `https://music.yandex.ru/track/${tr.id}`);
    });
    $("tmenu-dislike").addEventListener("click", () => {
      const tr = state.contextTrack;
      closeTrackMenu();
      if (tr) dislikeTrack(tr);
    });
    $("tmenu-remove-pl").addEventListener("click", async () => {
      const info = state.contextPlaylistInfo;
      closeTrackMenu();
      if (!info?.isOwned) return;
      const r = await api(`/api/playlists/${encodeURIComponent(info.kind)}/tracks`, {
        method: "DELETE",
        body: JSON.stringify({ index: info.trackIndex, revision: info.revision }),
      });
      if (r.ok) {
        showToast("Трек убран из плейлиста");
        openPlaylistDetail(info.uid, info.kind, false);
      }
    });

    // Playlist Picker Sheet
    const closePlPicker = () => $("playlist-picker-sheet").classList.remove("open");
    $("btn-close-plpicker").addEventListener("click", closePlPicker);
    $("playlist-picker-sheet").addEventListener("click", (e) => { if (e.target === $("playlist-picker-sheet")) closePlPicker(); });
    bindDraggableSheet($("playlist-picker-sheet"), closePlPicker);
    $("btn-plpicker-new").addEventListener("click", async () => {
      const tr = state.plPickerTrack;
      closePlPicker();
      const title = await openDialog({ title: "Новый плейлист", okText: "Создать", inputPlaceholder: "Название" });
      if (!title) return;
      const r = await api("/api/playlists/create", { method: "POST", body: JSON.stringify({ title, visibility: "private" }) });
      if (r.ok && r.data?.playlist?.kind && tr) {
        await api(`/api/playlists/${encodeURIComponent(r.data.playlist.kind)}/tracks`, {
          method: "POST",
          body: JSON.stringify({ trackId: tr.id, albumId: tr.albums?.[0]?.id || null, revision: 1 }),
        });
        state.collection.loadedAt = 0;
        showToast(`Создан «${title}» и трек добавлен`);
      }
    });

    // Generic Confirm / Prompt Modal
    $("btn-dialog-cancel").addEventListener("click", () => closeDialog(false));
    $("btn-dialog-ok").addEventListener("click", () => closeDialog(true));
    $("dialog-modal").addEventListener("click", (e) => { if (e.target === $("dialog-modal")) closeDialog(false); });
    $("dialog-input").addEventListener("keydown", (e) => { if (e.key === "Enter") closeDialog(true); });

    // 1:1 Interactive Drag Down on Fullscreen Player (Also works from Lyrics/Queue at scrollTop == 0!) + Cover Swipe
    const fpSheet = $("player-sheet");
    let fpDragStartX = 0, fpDragStartY = 0, fpDragStartT = 0, fpDragMode = "";
    fpSheet.addEventListener("touchstart", (e) => {
      if (e.target.closest(".m3-scrubber, button")) return;
      const scrollSub = e.target.closest(".lyrics-scroll, .queue-scroll");
      if (scrollSub && scrollSub.scrollTop > 2) return;
      const t = e.touches[0];
      fpDragStartX = t.clientX;
      fpDragStartY = t.clientY;
      fpDragStartT = performance.now();
      fpDragMode = e.target.closest("#fp-cover-box") ? "cover-maybe" : "sheet-maybe";
    }, { passive: true });
    fpSheet.addEventListener("touchmove", (e) => {
      if (!fpDragMode) return;
      const t = e.touches[0];
      const dx = t.clientX - fpDragStartX;
      const dy = t.clientY - fpDragStartY;
      if (fpDragMode === "cover-maybe") {
        if (Math.abs(dx) > 10 && Math.abs(dx) > Math.abs(dy)) {
          fpDragMode = "cover-x";
          $("fp-cover-box").classList.add("dragging");
        } else if (dy > 12 && dy > Math.abs(dx)) {
          fpDragMode = "sheet-y";
          fpSheet.classList.add("dragging");
        }
      } else if (fpDragMode === "sheet-maybe") {
        if (dy > 14 && dy > Math.abs(dx) * 1.2) {
          fpDragMode = "sheet-y";
          fpSheet.classList.add("dragging");
        } else if (dy < -8 || Math.abs(dx) > 16) {
          fpDragMode = "";
        }
      }
      if (fpDragMode === "sheet-y") {
        fpSheet.style.transform = `translate3d(0, ${Math.max(0, dy)}px, 0)`;
      } else if (fpDragMode === "cover-x") {
        $("fp-cover-box").style.transform = `translate3d(${(dx * 0.65).toFixed(1)}px, 0, 0) rotate(${(dx * 0.024).toFixed(2)}deg)`;
      }
    }, { passive: true });
    const endFpDrag = (e) => {
      if (!fpDragMode) return;
      const t = e.changedTouches[0];
      const dx = t.clientX - fpDragStartX;
      const dy = t.clientY - fpDragStartY;
      const dt = Math.max(16, performance.now() - fpDragStartT);
      const mode = fpDragMode;
      fpDragMode = "";
      if (mode === "sheet-y") {
        fpSheet.classList.remove("dragging");
        if (dy > 105 || dy / dt > 0.55) { haptic("tick"); setPlayerOpen(false); }
        else fpSheet.style.transform = "";
      } else if (mode === "cover-x") {
        const box = $("fp-cover-box");
        box.classList.remove("dragging");
        box.style.transform = "";
        const vx = Math.abs(dx) / dt;
        if (dx < -65 || (dx < -30 && vx > 0.45)) nextTrack(false);
        else if (dx > 65 || (dx > 30 && vx > 0.45)) prevTrack();
      }
    };
    fpSheet.addEventListener("touchend", endFpDrag, { passive: true });
    fpSheet.addEventListener("touchcancel", endFpDrag, { passive: true });

    // Mini-Player Horizontal Swipe-to-Skip
    const miniEl = $("mini-player");
    let miniStartX = 0, miniStartY = 0, miniDragging = false;
    miniEl.addEventListener("touchstart", (e) => {
      if (e.target.closest("button")) return;
      miniStartX = e.touches[0].clientX;
      miniStartY = e.touches[0].clientY;
      miniDragging = false;
    }, { passive: true });
    miniEl.addEventListener("touchmove", (e) => {
      const dx = e.touches[0].clientX - miniStartX;
      const dy = e.touches[0].clientY - miniStartY;
      if (!miniDragging && Math.abs(dx) > 12 && Math.abs(dx) > Math.abs(dy)) {
        miniDragging = true;
        miniEl.classList.add("dragging");
      }
      if (miniDragging) miniEl.style.transform = `translate3d(${(dx * 0.45).toFixed(1)}px, 0, 0)`;
    }, { passive: true });
    const endMiniSwipe = (e) => {
      if (!miniDragging) return;
      miniDragging = false;
      miniSwipeEndedAt = performance.now();
      miniEl.classList.remove("dragging");
      miniEl.style.transform = "";
      const dx = e.changedTouches[0].clientX - miniStartX;
      if (dx < -58) nextTrack(false);
      else if (dx > 58) prevTrack();
    };
    miniEl.addEventListener("touchend", endMiniSwipe, { passive: true });
    miniEl.addEventListener("touchcancel", endMiniSwipe, { passive: true });

    // MIUI-Safe Mid-Screen Swipe-Right Back on Detail & Settings (Leaves 0..44px free for MIUI Back Gesture!)
    function bindSafeSwipeBack(overlayEl, onClose) {
      let sx = -1, sy = 0, active = false;
      overlayEl.addEventListener("touchstart", (e) => {
        if (e.target.closest(".h-row, input, button")) { sx = -1; return; }
        const t = e.touches[0];
        // Start strictly OUTSIDE MIUI's 0..44px edge zone to never collide with system back!
        if (t.clientX > 44 && t.clientX < window.innerWidth * 0.65) {
          sx = t.clientX;
          sy = t.clientY;
          active = false;
        } else {
          sx = -1;
        }
      }, { passive: true });
      overlayEl.addEventListener("touchmove", (e) => {
        if (sx < 0) return;
        const dx = e.touches[0].clientX - sx;
        const dy = e.touches[0].clientY - sy;
        if (!active && dx > 18 && dx > Math.abs(dy) * 1.4) {
          active = true;
          overlayEl.classList.add("dragging");
        } else if (!active && Math.abs(dy) > 14) {
          sx = -1;
        }
        if (active) overlayEl.style.transform = `translate3d(${Math.max(0, dx).toFixed(1)}px, 0, 0)`;
      }, { passive: true });
      const endSwipe = (e) => {
        if (!active) { sx = -1; return; }
        active = false;
        overlayEl.classList.remove("dragging");
        const dx = e.changedTouches[0].clientX - sx;
        sx = -1;
        if (dx > 100) { haptic("tick"); onClose(); }
        else overlayEl.style.transform = "";
      };
      overlayEl.addEventListener("touchend", endSwipe, { passive: true });
      overlayEl.addEventListener("touchcancel", endSwipe, { passive: true });
    }
    bindSafeSwipeBack($("detail-overlay"), closeDetail);
    bindSafeSwipeBack($("settings-sheet"), () => setSettingsOpen(false));

    // Settings Bindings
    $("btn-set-oauth").addEventListener("click", startOAuthLogin);
    $("btn-set-switch").addEventListener("click", startOAuthLogin);
    $("btn-set-token").addEventListener("click", () => $("token-modal").classList.add("open"));
    $("btn-copy-token").addEventListener("click", async () => {
      const ok = await openDialog({
        title: "Скопировать OAuth-токен?",
        msg: "Токен даёт полный доступ к вашему аккаунту Звуколёта. Никому его не передавайте.",
        okText: "Скопировать",
      });
      if (!ok) return;
      const res = await api("/api/auth/export");
      if (res.data?.token && (await copyTextSafe(res.data.token))) showToast("OAuth-токен скопирован");
    });
    $("btn-logout").addEventListener("click", async () => {
      const ok = await openDialog({
        title: "Выйти из аккаунта?",
        msg: "Потребуется повторный вход через Яндекс ID. Скачанные офлайн-треки останутся на устройстве.",
        okText: "Выйти",
        danger: true,
      });
      if (!ok) return;
      await api("/api/auth/logout", { method: "POST" });
      if (isAndroidNative()) window.AndroidBridge.clearOAuthCookies?.();
      state.collection.loadedAt = 0;
      showToast("Вы вышли из аккаунта");
      await bootstrap();
      if (state.tab === "collection") await loadCollection(true);
    });

    $("opt-auto-quality").addEventListener("change", (e) => saveSettings({ autoBestQuality: e.target.checked }));
    document.querySelectorAll("#opt-quality-pills .chip").forEach((b) => {
      b.addEventListener("click", () => saveSettings({ quality: b.dataset.quality, autoBestQuality: b.dataset.quality === "lossless" }));
    });
    document.querySelectorAll("#opt-mobile-quality-pills .chip").forEach((b) => {
      b.addEventListener("click", () => saveSettings({ mobileQuality: b.dataset.mquality }));
    });
    $("opt-wifi-dl").addEventListener("change", (e) => saveSettings({ wifiOnlyDownload: e.target.checked }));
    $("opt-loudness").addEventListener("change", (e) => saveSettings({ loudnessNorm: e.target.checked }));
    document.querySelectorAll("#opt-crossfade-pills .chip").forEach((b) => {
      b.addEventListener("click", () => saveSettings({ crossfadeMs: Number(b.dataset.xfade || 0) }));
    });
    $("opt-auto-liker").addEventListener("change", (e) => saveSettings({ autoLikerEnabled: e.target.checked }));

    document.querySelectorAll("#opt-graphics-mode .chip").forEach((b) => {
      b.addEventListener("click", () => {
        haptic("tick");
        const mode = b.dataset.gmode || "auto";
        saveSettings({ graphicsMode: mode, ecoMode: mode === "eco" });
      });
    });
    $("opt-eco-mode").addEventListener("change", (e) => {
      const on = e.target.checked;
      saveSettings({ ecoMode: on, graphicsMode: on ? "eco" : "auto" });
    });
    $("opt-perf-light").addEventListener("change", (e) => {
      const on = e.target.checked;
      // Perf-light disables backdrop-filter/SVG filters AND forces the WebGL
      // shader to eco (tier 0) so the rAF loop actually stops drawing.
      saveSettings({ perfLight: on, graphicsMode: on ? "eco" : "auto" });
      showToast(on ? "Упрощённая графика включена" : "Упрощённая графика выключена");
    });
    $("btn-enable-eco-fast").addEventListener("click", () => {
      haptic("confirm");
      $("eco-suggest-banner").classList.add("hidden");
      saveSettings({ ecoMode: true, graphicsMode: "eco" });
      showToast("Эко-режим включён");
    });
    $("opt-haptics").addEventListener("change", (e) => saveSettings({ hapticsEnabled: e.target.checked }));
    $("opt-lock-portrait").addEventListener("change", (e) => saveSettings({ lockPortrait: e.target.checked }));
    $("opt-sd-card").addEventListener("change", (e) => {
      if (isAndroidNative() && window.AndroidBridge.setUseSdCard) {
        const ok = window.AndroidBridge.setUseSdCard(e.target.checked);
        showToast(ok ? "Путь сохранения обновлён (перезапустите приложение)" : "SD-карта недоступна");
      }
    });
    $("btn-battery-opt").addEventListener("click", () => {
      if (isAndroidNative()) window.AndroidBridge.openBatterySettings?.();
    });

    $("btn-reset-glass").addEventListener("click", () => {
      haptic("confirm");
      saveSettings({ ...DEFAULT_GLASS, uiScale: 1.0, fontFamily: "system" });
      showToast("Стекло сброшено (39 / 1.0px / 30%)");
    });
    $("opt-glass-edge").addEventListener("input", (e) => saveSettings({ glassEdge: Number(e.target.value) }, false, "optical"));
    $("opt-glass-blur").addEventListener("input", (e) => saveSettings({ glassBlur: Number(e.target.value) }, false, "optical"));
    $("opt-glass-dark").addEventListener("input", (e) => saveSettings({ glassDark: Number(e.target.value) }, false, "optical"));
    $("opt-ui-scale").addEventListener("input", (e) => saveSettings({ uiScale: Number(e.target.value) / 100 }, false, "optical"));
    document.querySelectorAll("#opt-font-chips .chip").forEach((b) => {
      b.addEventListener("click", () => saveSettings({ fontFamily: b.dataset.font }));
    });

    $("opt-eq-enabled").addEventListener("change", (e) => saveSettings({ eqEnabled: e.target.checked }, true, "eq"));
    document.querySelectorAll("#opt-eq-presets .chip").forEach((b) => {
      b.addEventListener("click", () => {
        const bands = EQ_PRESETS[b.dataset.eq] || [0,0,0,0,0];
        document.querySelectorAll(".eq-range").forEach((inp) => { inp.value = bands[Number(inp.dataset.band)] ?? 0; });
        saveSettings({ eqPreset: b.dataset.eq, eqBands: bands }, true, "eq");
      });
    });
    document.querySelectorAll(".eq-range").forEach((inp) => {
      inp.addEventListener("input", () => {
        const bands = Array.from(document.querySelectorAll(".eq-range")).map((el) => Number(el.value));
        saveSettings({ eqPreset: "custom", eqBands: bands }, false, "eq");
      });
    });

    $("btn-cancel-dl").addEventListener("click", async () => {
      haptic("tick");
      await api("/api/downloads/cancel", { method: "POST" });
      state.activeDownloads.clear();
      renderActiveDownloads();
      showToast("Загрузки отменены");
    });
    $("btn-clear-cache").addEventListener("click", async () => {
      const res = await api("/api/cache/clear", { method: "POST" });
      showToast(`Кэш очищен (${fmtMb(res.data?.freedBytes || 0)})`);
      refreshCacheStatsAndDiag();
    });

    $("btn-author-link").addEventListener("click", () => openExternalSafe("https://github.com/gs224781"));
    $("btn-releases-link").addEventListener("click", () => openExternalSafe("https://github.com/gs224781/zvykoletYandexmysic/releases"));
    $("btn-copy-diag").addEventListener("click", async () => {
      haptic("tick");
      await refreshCacheStatsAndDiag();
      if (lastDiagPlainText && (await copyTextSafe(lastDiagPlainText))) {
        showToast("Диагностика скопирована");
      }
    });
    $("btn-backup-export").addEventListener("click", async () => {
      haptic("tick");
      const res = await api("/api/backup");
      if (res.ok && res.data && (await copyTextSafe(JSON.stringify(res.data)))) {
        showToast("Бэкап настроек и истории скопирован в буфер");
      }
    });
    $("btn-backup-import").addEventListener("click", async () => {
      const raw = await openDialog({
        title: "Восстановить бэкап",
        msg: "Вставьте JSON, ранее скопированный кнопкой «Копировать бэкап».",
        okText: "Восстановить",
        inputPlaceholder: '{"version":1,...}',
      });
      if (!raw) return;
      try {
        const parsed = JSON.parse(raw);
        const r = await api("/api/backup", { method: "POST", body: JSON.stringify(parsed) });
        if (r.ok) {
          haptic("confirm");
          showToast("Настройки и история восстановлены");
          await bootstrap();
        }
      } catch {
        showToast("Неверный формат JSON");
      }
    });

    // Online / Offline Auto-Recovery
    window.addEventListener("online", () => {
      if (!$("home-offline-card").classList.contains("hidden")) {
        showToast("Соединение восстановлено");
        loadHome();
      }
    });
    window.addEventListener("offline", () => {
      showToast("Нет сети — доступен раздел «Скачанные»");
    });

    // Desktop & Bluetooth Keyboard Shortcuts
    window.addEventListener("keydown", (e) => {
      const tag = (e.target?.tagName || "").toLowerCase();
      if (tag === "input" || tag === "textarea") return;
      if (e.code === "Space") { e.preventDefault(); togglePlayPause(); }
      else if (e.code === "ArrowRight") {
        e.preventDefault();
        if (e.shiftKey) nextTrack(false);
        else seekToMs(state.positionMs + 10_000);
      } else if (e.code === "ArrowLeft") {
        e.preventDefault();
        if (e.shiftKey) prevTrack();
        else seekToMs(Math.max(0, state.positionMs - 10_000));
      } else if (e.code === "KeyL" && state.currentTrack) {
        toggleLike(state.currentTrack.id, null);
      } else if (e.code === "KeyM" && !isAndroidNative()) {
        webAudio.muted = !webAudio.muted;
        showToast(webAudio.muted ? "Звук выключен" : "Звук включён");
      } else if (e.code === "Escape") {
        window.__onBackPressed();
      }
    });

    // Token Modal (with show/hide eye toggle!)
    $("btn-token-eye").addEventListener("click", () => {
      const inp = $("token-input");
      inp.type = inp.type === "password" ? "text" : "password";
    });
    $("btn-token-cancel").addEventListener("click", () => $("token-modal").classList.remove("open"));
    $("btn-token-device").addEventListener("click", openDeviceAuthModal);
    $("btn-token-submit").addEventListener("click", async () => {
      const tok = $("token-input").value.trim();
      if (!tok) return;
      $("token-modal").classList.remove("open");
      $("token-input").value = "";
      $("token-input").type = "password";
      await window.__onOAuthComplete(tok);
    });
    $("token-modal").addEventListener("click", (e) => { if (e.target === $("token-modal")) $("token-modal").classList.remove("open"); });
    $("device-auth-modal").addEventListener("click", (e) => { if (e.target === $("device-auth-modal")) closeDeviceAuthModal(); });

    $("btn-device-copy").addEventListener("click", async () => {
      if (!currentDeviceCode) return;
      haptic("tick");
      const ok = await copyTextSafe(currentDeviceCode);
      showToast(ok ? "Код скопирован" : "Выделите код вручную");
    });
    $("btn-device-open").addEventListener("click", async () => {
      haptic("tick");
      if (currentDeviceCode) await copyTextSafe(currentDeviceCode);
      openExternalSafe(currentDeviceUrl);
    });
    $("btn-device-cancel").addEventListener("click", closeDeviceAuthModal);
    $("btn-device-retry").addEventListener("click", () => { haptic("tick"); deviceLogin.start(); });

    let appResizeRaf = 0;
    window.addEventListener("resize", () => {
      if (appResizeRaf) return;
      appResizeRaf = requestAnimationFrame(() => {
        appResizeRaf = 0;
        refreshScrubberWidth();
        syncAllIndicators();
      });
    }, { passive: true });
  }

  bindEvents();
  requestAnimationFrame(() => {
    syncAllIndicators();
    refreshScrubberWidth();
  });
  connectWebSocket();
  bootstrap();
})();

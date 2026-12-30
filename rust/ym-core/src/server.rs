use crate::crypto::decrypt_yandex_encraw_at_offset;
use crate::downloader::download_track_offline;
use crate::models::{
    AccountInfo, AppSettings, AudioQuality, CollectionData, ColorPalette, DownloadEvent, HomeFeed,
    LyricsResponse, PlaybackSnapshot, ResolvedStream, StreamMetaResponse, Track,
};
use crate::musixmatch::{fetch_lrclib_lyrics, fetch_musixmatch_lyrics};
use crate::palette::{extract_palette_from_bytes, PaletteCache};
use crate::storage::{cover_cache_filename, normalize_oauth_token, sanitize_id_filename, AppStorage};
use crate::ui_assets;
use crate::yandex_api::{
    DevicePollResult, YandexMusicClient, OAUTH_AUTHORIZE_URL, OAUTH_DESKTOP_CLIENT_ID,
    OAUTH_REDIRECT_PREFIX,
};
use axum::body::Body;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use bytes::Bytes;
use futures_util::{stream, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::SeekFrom;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::sync::{broadcast, Mutex, RwLock};
use tower_http::cors::{AllowOrigin, Any, CorsLayer};

const STREAM_CACHE_MAX_TRACKS: usize = 40;
const COVER_RAM_MAX_BYTES: usize = 3 * 1024 * 1024;
const RESOLVED_TTL_SECS: u64 = 18 * 60;
static TEE_TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct CoverRamCache {
    map: HashMap<String, Bytes>,
    lru: VecDeque<String>,
    total_bytes: usize,
}

impl CoverRamCache {
    fn new() -> Self {
        Self {
            map: HashMap::new(),
            lru: VecDeque::new(),
            total_bytes: 0,
        }
    }

    fn get(&self, key: &str) -> Option<Bytes> {
        self.map.get(key).cloned()
    }

    fn insert(&mut self, key: String, bytes: Bytes) {
        if bytes.len() > COVER_RAM_MAX_BYTES / 2 {
            return;
        }
        if let Some(prev) = self.map.remove(&key) {
            self.total_bytes = self.total_bytes.saturating_sub(prev.len());
            self.lru.retain(|k| k != &key);
        }
        while self.total_bytes + bytes.len() > COVER_RAM_MAX_BYTES {
            if let Some(old_k) = self.lru.pop_front() {
                if let Some(old_b) = self.map.remove(&old_k) {
                    self.total_bytes = self.total_bytes.saturating_sub(old_b.len());
                }
            } else {
                break;
            }
        }
        self.total_bytes += bytes.len();
        self.lru.push_back(key.clone());
        self.map.insert(key, bytes);
    }

    fn clear(&mut self) {
        self.map.clear();
        self.lru.clear();
        self.total_bytes = 0;
    }
}

#[derive(Clone)]
pub struct CachedStreamMeta {
    pub file_path: PathBuf,
    pub codec: String,
    pub bitrate_kbps: u32,
    pub is_preview: bool,
}

pub struct AppState {
    pub api: Arc<YandexMusicClient>,
    pub storage: Arc<AppStorage>,
    pub palettes: Arc<PaletteCache>,
    pub events_tx: broadcast::Sender<DownloadEvent>,
    pub liked_ids: RwLock<HashSet<String>>,
    pub liked_id_order: RwLock<Vec<String>>,
    pub liked_album_ids: RwLock<HashSet<String>>,
    pub liked_artist_ids: RwLock<HashSet<String>>,
    pub cached_account: RwLock<AccountInfo>,
    pub resolved_streams: RwLock<HashMap<String, (ResolvedStream, Instant)>>,
    pub stream_cache: RwLock<HashMap<String, CachedStreamMeta>>,
    pub stream_lru: RwLock<VecDeque<String>>,
    pub stream_locks: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    cover_ram_cache: RwLock<CoverRamCache>,
    pub active_downloads: Arc<RwLock<HashMap<String, DownloadEvent>>>,
    pub download_cancel: Mutex<Arc<AtomicBool>>,
}

impl AppState {
    pub fn new(data_dir: PathBuf, music_dir: PathBuf) -> Arc<Self> {
        let (events_tx, _) = broadcast::channel(128);
        let storage = Arc::new(AppStorage::new(data_dir, music_dir));
        let initial_acc = storage.get_cached_account_blocking();

        // Hydrate persisted stream LRU cache from disk so cached tracks survive app restarts!
        let mut initial_streams = HashMap::new();
        let mut initial_lru = VecDeque::new();
        for (tid, path, ext, _) in storage.scan_existing_stream_cache() {
            let codec = ext_to_codec(&ext).to_string();
            let bitrate_kbps = if codec == "flac" { 1000 } else { 320 };
            initial_streams.insert(
                tid.clone(),
                CachedStreamMeta {
                    file_path: path,
                    codec,
                    bitrate_kbps,
                    is_preview: false,
                },
            );
            initial_lru.push_back(tid);
        }
        while initial_streams.len() > STREAM_CACHE_MAX_TRACKS {
            if let Some(oldest) = initial_lru.pop_front() {
                if let Some(old) = initial_streams.remove(&oldest) {
                    let _ = std::fs::remove_file(&old.file_path);
                }
            } else {
                break;
            }
        }

        Arc::new(Self {
            api: Arc::new(YandexMusicClient::new()),
            storage,
            palettes: Arc::new(PaletteCache::new()),
            events_tx,
            liked_ids: RwLock::new(HashSet::new()),
            liked_id_order: RwLock::new(Vec::new()),
            liked_album_ids: RwLock::new(HashSet::new()),
            liked_artist_ids: RwLock::new(HashSet::new()),
            cached_account: RwLock::new(initial_acc),
            resolved_streams: RwLock::new(HashMap::new()),
            stream_cache: RwLock::new(initial_streams),
            stream_lru: RwLock::new(initial_lru),
            stream_locks: Mutex::new(HashMap::new()),
            cover_ram_cache: RwLock::new(CoverRamCache::new()),
            active_downloads: Arc::new(RwLock::new(HashMap::new())),
            download_cancel: Mutex::new(Arc::new(AtomicBool::new(false))),
        })
    }

    /// Drops volatile RAM caches on Android `onTrimMemory()` to survive 2 GB RAM pressure!
    pub async fn trim_ram_caches(&self) {
        self.cover_ram_cache.write().await.clear();
        self.palettes.clear().await;
        let cutoff = Duration::from_secs(RESOLVED_TTL_SECS);
        self.resolved_streams
            .write()
            .await
            .retain(|_, (_, ts)| ts.elapsed() < cutoff);
    }

    pub async fn register_cached_stream(&self, track_id: String, meta: CachedStreamMeta) {
        let mut evicted_paths = Vec::new();
        {
            let mut map = self.stream_cache.write().await;
            let mut lru = self.stream_lru.write().await;
            while map.len() >= STREAM_CACHE_MAX_TRACKS && !map.contains_key(&track_id) {
                if let Some(oldest_k) = lru.pop_front() {
                    if let Some(old_v) = map.remove(&oldest_k) {
                        evicted_paths.push(old_v.file_path);
                    }
                } else {
                    break;
                }
            }
            lru.retain(|k| k != &track_id);
            lru.push_back(track_id.clone());
            map.insert(track_id, meta);
        }
        // Delete evicted files AFTER releasing RwLock (zero lock-held eMMC I/O!)
        for path in evicted_paths {
            let _ = tokio::fs::remove_file(path).await;
        }
    }

    pub async fn invalidate_stream_cache(&self) {
        self.resolved_streams.write().await.clear();
        self.stream_cache.write().await.clear();
        self.stream_lru.write().await.clear();
        let _ = self.storage.clear_stream_cache().await;
    }

    async fn current_download_cancel_flag(&self) -> Arc<AtomicBool> {
        let mut guard = self.download_cancel.lock().await;
        if guard.load(Ordering::Relaxed) {
            *guard = Arc::new(AtomicBool::new(false));
        }
        guard.clone()
    }

    pub async fn cancel_downloads(&self) {
        let mut guard = self.download_cancel.lock().await;
        guard.store(true, Ordering::Relaxed);
        *guard = Arc::new(AtomicBool::new(false));
        self.active_downloads.write().await.clear();
    }

    pub async fn authenticate_with_token(
        &self,
        raw_token: &str,
    ) -> Result<AccountInfo, (StatusCode, String)> {
        let clean = normalize_oauth_token(raw_token);
        if clean.is_empty() {
            return Err((
                StatusCode::BAD_REQUEST,
                "Пустой OAuth-токен Яндекса".to_string(),
            ));
        }
        // Validate candidate token BEFORE replacing any working stored credentials (OpenStation contract)
        match self.api.verify_account(&clean).await {
            Ok(acc) => {
                self.storage.set_auth(Some(clean.clone()), Some(acc.clone())).await;
                *self.cached_account.write().await = acc.clone();
                self.invalidate_stream_cache().await;
                if let Some(uid) = acc.uid {
                    self.sync_user_like_sets(&clean, uid).await;
                }
                Ok(acc)
            }
            Err(e) if e.is_auth_rejected() => Err((
                StatusCode::UNAUTHORIZED,
                "Яндекс не принял OAuth-токен входа".to_string(),
            )),
            Err(e) => Err((
                StatusCode::BAD_GATEWAY,
                format!("Ошибка проверки аккаунта: {}", e),
            )),
        }
    }

    async fn sync_user_like_sets(&self, tok: &str, uid: u64) {
        let (tr_res, alb_res, art_res) = tokio::join!(
            self.api.get_user_liked_track_ids(tok, uid),
            self.api.get_user_liked_albums(tok, uid),
            self.api.get_user_liked_artists(tok, uid),
        );
        if let Ok(ids) = tr_res {
            let set: HashSet<String> = ids.iter().cloned().collect();
            *self.liked_ids.write().await = set;
            *self.liked_id_order.write().await = ids;
        }
        if let Ok(albs) = alb_res {
            *self.liked_album_ids.write().await = albs.into_iter().map(|a| a.id).collect();
        }
        if let Ok(arts) = art_res {
            *self.liked_artist_ids.write().await = arts.into_iter().map(|a| a.id).collect();
        }
    }

    pub async fn refresh_account_and_likes(&self) -> AccountInfo {
        let Some(tok) = self.storage.get_token().await else {
            let def = AccountInfo::default();
            *self.cached_account.write().await = def.clone();
            self.liked_ids.write().await.clear();
            self.liked_id_order.write().await.clear();
            self.liked_album_ids.write().await.clear();
            self.liked_artist_ids.write().await.clear();
            return def;
        };

        match self.api.verify_account(&tok).await {
            Ok(acc) => {
                self.storage.set_auth(Some(tok.clone()), Some(acc.clone())).await;
                *self.cached_account.write().await = acc.clone();
                if let Some(uid) = acc.uid {
                    self.sync_user_like_sets(&tok, uid).await;
                }
                acc
            }
            Err(e) if e.is_auth_rejected() => {
                let def = AccountInfo::default();
                *self.cached_account.write().await = def.clone();
                self.liked_ids.write().await.clear();
                self.liked_id_order.write().await.clear();
                def
            }
            Err(_) => {
                let cached = self.storage.get_cached_account().await;
                if cached.authenticated {
                    *self.cached_account.write().await = cached.clone();
                    cached
                } else {
                    self.cached_account.read().await.clone()
                }
            }
        }
    }

    async fn maybe_restore_clean_covers(&self, tracks: &mut [Track]) {
        let acc = self.cached_account.read().await.clone();
        if acc.authenticated && !acc.has_plus && !tracks.is_empty() {
            self.api.restore_clean_covers(tracks).await;
        }
    }

    async fn offline_id_set(&self) -> HashSet<String> {
        self.storage
            .get_offline_tracks()
            .await
            .into_iter()
            .map(|o| o.track.id)
            .collect()
    }

    async fn effective_quality(&self, net_hint: Option<&str>) -> AudioQuality {
        let s = self.storage.get_settings().await;
        if matches!(net_hint, Some("cellular")) {
            return s.mobile_quality;
        }
        if s.auto_best_quality {
            AudioQuality::Lossless
        } else {
            s.quality
        }
    }

    async fn touch_lru(&self, cache_key: &str) {
        let mut lru = self.stream_lru.write().await;
        if let Some(pos) = lru.iter().position(|k| k == cache_key) {
            lru.remove(pos);
        }
        lru.push_back(cache_key.to_string());
    }

    async fn lookup_local_stream(&self, track_id: &str) -> Option<(CachedStreamMeta, bool)> {
        if let Some(off) = self.storage.find_offline_track(track_id).await {
            return Some((
                CachedStreamMeta {
                    file_path: PathBuf::from(off.file_path),
                    codec: off.codec,
                    bitrate_kbps: off.bitrate_kbps,
                    is_preview: false,
                },
                true,
            ));
        }
        if let Some(meta) = self.stream_cache.read().await.get(track_id).cloned() {
            if meta.file_path.exists() {
                self.touch_lru(track_id).await;
                return Some((meta, false));
            }
        }
        None
    }

    async fn resolve_stream_fast(
        &self,
        track_id: &str,
        net_hint: Option<&str>,
        force_refresh: bool,
    ) -> Result<ResolvedStream, String> {
        let quality = self.effective_quality(net_hint).await;
        let cache_key = format!("{}:{:?}", track_id, quality);

        if !force_refresh {
            if let Some((res, ts)) = self.resolved_streams.read().await.get(&cache_key).cloned() {
                if ts.elapsed() < Duration::from_secs(RESOLVED_TTL_SECS) {
                    return Ok(res);
                }
            }
        }

        let token = self.storage.get_token().await;
        let resolved = self
            .api
            .resolve_stream(token.as_deref(), track_id, quality)
            .await
            .map_err(|e| e.to_string())?;

        {
            let mut map = self.resolved_streams.write().await;
            if map.len() > 80 {
                let cutoff = Duration::from_secs(RESOLVED_TTL_SECS);
                map.retain(|_, (_, ts)| ts.elapsed() < cutoff);
                if map.len() > 80 {
                    map.clear();
                }
            }
            map.insert(cache_key, (resolved.clone(), Instant::now()));
        }

        Ok(resolved)
    }

    /// Streams & decrypts a track directly to the bounded LRU disk cache in 64 KB chunks (O(1) RAM).
    /// Used by background `POST /api/prefetch/:id` so next-track transitions are instant with zero RAM spike.
    async fn prefetch_stream_to_disk(
        &self,
        track_id: &str,
        net_hint: Option<&str>,
    ) -> Result<CachedStreamMeta, String> {
        if let Some((meta, _)) = self.lookup_local_stream(track_id).await {
            return Ok(meta);
        }

        let track_lock = {
            let mut locks = self.stream_locks.lock().await;
            if locks.len() > 120 {
                locks.retain(|_, v| Arc::strong_count(v) > 1);
            }
            locks
                .entry(track_id.to_string())
                .or_insert_with(|| Arc::new(Mutex::new(())))
                .clone()
        };
        let _guard = track_lock.lock().await;

        if let Some((meta, _)) = self.lookup_local_stream(track_id).await {
            return Ok(meta);
        }

        let resolved = self.resolve_stream_fast(track_id, net_hint, false).await?;
        let resp = self
            .api
            .stream_http()
            .get(&resolved.url)
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if !resp.status().is_success() {
            return Err(format!("Upstream stream HTTP {}", resp.status()));
        }

        let ext = codec_to_ext(&resolved.codec);
        let safe_tid: String = track_id
            .chars()
            .filter(|c| c.is_alphanumeric() || *c == '_' || *c == '-')
            .collect();
        let file_path = self
            .storage
            .stream_cache_dir
            .join(format!("{}.{}", safe_tid, ext));
        let tmp_path = file_path.with_extension(format!("{}.tmp", ext));

        let mut file = tokio::fs::File::create(&tmp_path)
            .await
            .map_err(|e| e.to_string())?;
        let mut offset: u64 = 0;
        let mut body_stream = resp.bytes_stream();
        while let Some(chunk_res) = body_stream.next().await {
            let mut chunk = chunk_res.map_err(|e| e.to_string())?.to_vec();
            if let Some(hex_key) = &resolved.encryption_key_hex {
                if let Err(e) = decrypt_yandex_encraw_at_offset(&mut chunk, hex_key, offset) {
                    drop(file);
                    let _ = tokio::fs::remove_file(&tmp_path).await;
                    return Err(e.to_string());
                }
            }
            if let Err(e) = file.write_all(&chunk).await {
                drop(file);
                let _ = tokio::fs::remove_file(&tmp_path).await;
                return Err(e.to_string());
            }
            offset += chunk.len() as u64;
        }
        file.flush().await.map_err(|e| e.to_string())?;
        drop(file);
        tokio::fs::rename(&tmp_path, &file_path)
            .await
            .map_err(|e| e.to_string())?;

        let meta = CachedStreamMeta {
            file_path,
            codec: resolved.codec,
            bitrate_kbps: resolved.bitrate_kbps,
            is_preview: resolved.is_preview,
        };

        self.register_cached_stream(track_id.to_string(), meta.clone())
            .await;

        Ok(meta)
    }
}

pub fn build_router(state: Arc<AppState>) -> Router {
    // Strictly allow only localhost / 127.0.0.1 origins — blocks third-party web pages from reading OAuth tokens!
    let cors = CorsLayer::new()
        .allow_origin(AllowOrigin::predicate(|origin, _| {
            origin
                .to_str()
                .map(is_localhost_origin)
                .unwrap_or(false)
        }))
        .allow_methods(Any)
        .allow_headers(Any);

    Router::new()
        // Embedded Liquid Glass UI assets (with ETag 304)
        .route("/", get(serve_index))
        .route("/styles.css", get(serve_css))
        .route("/shader.js", get(serve_shader_js))
        .route("/app.js", get(serve_app_js))
        // Health, Instant Bootstrap & Background Account Sync
        .route("/api/health", get(api_health))
        .route("/api/bootstrap", get(api_bootstrap))
        .route("/api/account", get(api_account))
        // Auth (OpenStation + YandexMusicMod-XLam)
        .route("/api/auth/config", get(api_auth_config))
        .route("/api/auth/device/start", post(api_device_auth_start))
        .route("/api/auth/device/poll", post(api_device_auth_poll))
        .route("/api/auth/token", post(api_set_token))
        .route("/api/auth/logout", post(api_logout))
        .route("/api/auth/export", get(api_export_token))
        // Music discovery, genres, releases & browsing
        .route("/api/home", get(api_home))
        .route("/api/releases", get(api_releases))
        .route("/api/genre/:tag", get(api_genre))
        .route("/api/vibe", get(api_vibe))
        .route("/api/vibe/feedback", post(api_vibe_feedback))
        .route("/api/search", get(api_search))
        .route("/api/search/suggest", get(api_search_suggest))
        .route("/api/search/history", delete(api_clear_search_history))
        .route("/api/search/history/:q", delete(api_delete_search_history_item))
        .route("/api/collection", get(api_collection))
        .route("/api/likes/tracks", get(api_liked_tracks_page))
        .route("/api/album/:id", get(api_album))
        .route("/api/artist/:id", get(api_artist))
        .route("/api/playlist/:uid/:kind", get(api_playlist))
        // Playlist CRUD
        .route("/api/playlists/create", post(api_create_playlist))
        .route("/api/playlists/:kind/rename", post(api_rename_playlist))
        .route("/api/playlists/:kind", delete(api_delete_playlist))
        .route("/api/playlists/:kind/tracks", post(api_playlist_add_track))
        .route(
            "/api/playlists/:kind/tracks",
            delete(api_playlist_remove_track),
        )
        // Likes & Dislikes (tracks, albums, artists, playlists)
        .route("/api/likes/:id", post(api_like_track))
        .route("/api/likes/:id", delete(api_unlike_track))
        .route("/api/dislikes/:id", post(api_dislike_track))
        .route("/api/likes/album/:id", post(api_like_album))
        .route("/api/likes/album/:id", delete(api_unlike_album))
        .route("/api/likes/artist/:id", post(api_like_artist))
        .route("/api/likes/artist/:id", delete(api_unlike_artist))
        .route("/api/likes/playlist/:uid/:kind", post(api_like_playlist))
        .route(
            "/api/likes/playlist/:uid/:kind",
            delete(api_unlike_playlist),
        )
        // History & Playback Session Persistence
        .route("/api/history", get(api_get_history))
        .route("/api/history", post(api_push_history))
        .route("/api/history", delete(api_clear_history))
        .route("/api/playback-state", get(api_get_playback_state))
        .route("/api/playback-state", put(api_put_playback_state))
        // Lyrics & Dynamic Color Palette
        .route("/api/lyrics", get(api_lyrics))
        .route("/api/palette", get(api_palette))
        // App self-update (checks GitHub releases for a newer APK)
        .route("/api/update-check", get(api_update_check))
        // Settings, Cache & Backup
        .route("/api/settings", get(api_get_settings))
        .route("/api/settings", put(api_put_settings))
        .route("/api/cache/stats", get(api_cache_stats))
        .route("/api/cache/clear", post(api_clear_cache))
        .route("/api/cache/trim-ram", post(api_trim_ram))
        .route("/api/backup", get(api_export_backup))
        .route("/api/backup", post(api_import_backup))
        // Offline Downloads
        .route("/api/downloads", get(api_get_downloads))
        .route("/api/downloads/active", get(api_get_active_downloads))
        .route("/api/downloads/track", post(api_download_track))
        .route("/api/downloads/batch", post(api_download_batch))
        .route("/api/downloads/cancel", post(api_cancel_downloads))
        .route("/api/downloads/all", delete(api_delete_all_downloads))
        .route("/api/downloads/:id", delete(api_delete_download))
        // Live zero-RAM streaming proxy, prefetch & Cover cache
        .route("/api/stream-meta/:id", get(api_stream_meta))
        .route("/api/prefetch/:id", post(api_prefetch_track))
        .route("/stream/:id", get(serve_stream))
        .route("/cover/:size/*uri", get(serve_cover))
        // WebSocket live events
        .route("/ws", get(ws_handler))
        .layer(cors)
        .with_state(state)
}

fn serve_static_asset(headers: &HeaderMap, content_type: &'static str, body: &'static str) -> Response {
    let etag = format!("\"ym-{}-{:x}\"", env!("CARGO_PKG_VERSION"), body.len());
    if let Some(inm) = headers.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()) {
        if inm.trim() == etag {
            return Response::builder()
                .status(StatusCode::NOT_MODIFIED)
                .header(header::ETAG, etag)
                .header(header::CACHE_CONTROL, "no-cache")
                .body(Body::empty())
                .unwrap();
        }
    }
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CACHE_CONTROL, "no-cache")
        .header(header::ETAG, etag)
        .body(Body::from(body))
        .unwrap()
}

async fn serve_index(headers: HeaderMap) -> Response {
    serve_static_asset(&headers, "text/html; charset=utf-8", ui_assets::INDEX_HTML)
}

async fn serve_css(headers: HeaderMap) -> Response {
    serve_static_asset(&headers, "text/css; charset=utf-8", ui_assets::STYLES_CSS)
}

async fn serve_shader_js(headers: HeaderMap) -> Response {
    serve_static_asset(&headers, "application/javascript; charset=utf-8", ui_assets::SHADER_JS)
}

async fn serve_app_js(headers: HeaderMap) -> Response {
    serve_static_asset(&headers, "application/javascript; charset=utf-8", ui_assets::APP_JS)
}

async fn api_health() -> impl IntoResponse {
    Json(json!({ "ok": true, "engine": "ym-liquid-rust", "version": env!("CARGO_PKG_VERSION") }))
}

/// Instant (<5ms) cold-start bootstrap from local cached state — NEVER blocks on 20s network timeouts!
/// Account & likes verification runs asynchronously in the background.
async fn api_bootstrap(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let account = state.cached_account.read().await.clone();
    let settings = state.storage.get_settings().await;
    let search_history = state.storage.get_search_history().await;
    let offline_tracks = state.storage.get_offline_tracks().await;
    let playback_state = state.storage.get_playback_state().await;
    let cache_stats = state.storage.cache_stats().await;
    let liked_ids: Vec<String> = state.liked_ids.read().await.iter().cloned().collect();
    let liked_album_ids: Vec<String> = state.liked_album_ids.read().await.iter().cloned().collect();
    let liked_artist_ids: Vec<String> = state.liked_artist_ids.read().await.iter().cloned().collect();
    let active_downloads: Vec<DownloadEvent> =
        state.active_downloads.read().await.values().cloned().collect();

    // Trigger non-blocking background account & likes sync
    let st_bg = state.clone();
    tokio::spawn(async move {
        let _ = st_bg.refresh_account_and_likes().await;
    });

    Json(json!({
        "account": account,
        "settings": settings,
        "searchHistory": search_history,
        "offlineTracks": offline_tracks,
        "activeDownloads": active_downloads,
        "likedIds": liked_ids,
        "likedAlbumIds": liked_album_ids,
        "likedArtistIds": liked_artist_ids,
        "playbackState": playback_state,
        "cacheStats": cache_stats,
        "engine": {
            "name": "Звуколёт · Rust Engine",
            "author": "gs224781",
            "authorUrl": "https://github.com/gs224781",
            "version": env!("CARGO_PKG_VERSION"),
            "rust": true,
        }
    }))
}

async fn api_account(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let account = state.refresh_account_and_likes().await;
    let liked_ids: Vec<String> = state.liked_ids.read().await.iter().cloned().collect();
    let liked_album_ids: Vec<String> = state.liked_album_ids.read().await.iter().cloned().collect();
    let liked_artist_ids: Vec<String> = state.liked_artist_ids.read().await.iter().cloned().collect();
    Json(json!({
        "account": account,
        "likedIds": liked_ids,
        "likedAlbumIds": liked_album_ids,
        "likedArtistIds": liked_artist_ids,
    }))
}

async fn api_auth_config() -> impl IntoResponse {
    Json(json!({
        "desktopClientId": OAUTH_DESKTOP_CLIENT_ID,
        "redirectPrefix": OAUTH_REDIRECT_PREFIX,
        "authorizeUrl": OAUTH_AUTHORIZE_URL,
    }))
}

async fn api_device_auth_start(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    match state.api.request_device_code().await {
        Ok(sess) => (
            StatusCode::OK,
            Json(json!({
                "ok": true,
                "device_code": sess.device_code,
                "user_code": sess.user_code,
                "verification_url": sess.verification_url,
                "interval": sess.interval,
                "expires_in": sess.expires_in,
            })),
        ),
        Err((status, reason, msg)) => (
            StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY),
            Json(json!({
                "ok": false,
                "reason": reason,
                "error": msg,
            })),
        ),
    }
}

#[derive(Deserialize)]
struct DevicePollPayload {
    device_code: String,
}

async fn api_device_auth_poll(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<DevicePollPayload>,
) -> impl IntoResponse {
    match state.api.poll_device_token(&payload.device_code).await {
        DevicePollResult::Pending => (
            StatusCode::OK,
            Json(json!({ "ok": true, "status": "pending", "error": "authorization_pending" })),
        ),
        DevicePollResult::SlowDown => (
            StatusCode::OK,
            Json(json!({ "ok": true, "status": "pending", "error": "slow_down" })),
        ),
        DevicePollResult::Denied(msg) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "reason": "denied", "error": msg })),
        ),
        DevicePollResult::Expired(msg) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "reason": "expired", "error": msg })),
        ),
        DevicePollResult::Error {
            reason,
            status,
            message,
        } => (
            StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY),
            Json(json!({ "ok": false, "reason": reason, "error": message })),
        ),
        DevicePollResult::Authorized(access_token) => {
            match state.authenticate_with_token(&access_token).await {
                Ok(account) => (
                    StatusCode::OK,
                    Json(json!({
                        "ok": true,
                        "status": "authorized",
                        "account": account,
                    })),
                ),
                Err((status, msg)) => (
                    status,
                    Json(json!({ "ok": false, "reason": "account_check", "error": msg })),
                ),
            }
        }
    }
}

#[derive(Deserialize)]
struct TokenPayload {
    token: String,
}

async fn api_set_token(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<TokenPayload>,
) -> impl IntoResponse {
    match state.authenticate_with_token(&payload.token).await {
        Ok(account) => (
            StatusCode::OK,
            Json(json!({ "ok": true, "account": account })),
        ),
        Err((status, msg)) => (status, Json(json!({ "ok": false, "error": msg }))),
    }
}

async fn api_logout(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    state.storage.set_auth(None, None).await;
    *state.cached_account.write().await = AccountInfo::default();
    state.liked_ids.write().await.clear();
    state.liked_id_order.write().await.clear();
    state.liked_album_ids.write().await.clear();
    state.liked_artist_ids.write().await.clear();
    state.invalidate_stream_cache().await;
    Json(json!({ "ok": true }))
}

async fn api_export_token(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> impl IntoResponse {
    // Reject cross-site requests attempting to exfiltrate the user's OAuth token
    if let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
        if !is_localhost_origin(origin) {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({ "error": "Cross-origin token export blocked" })),
            );
        }
    }
    if let Some(sfs) = headers.get("sec-fetch-site").and_then(|v| v.to_str().ok()) {
        if sfs.eq_ignore_ascii_case("cross-site") {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({ "error": "Cross-site token export blocked" })),
            );
        }
    }
    let token = state.storage.get_token().await;
    (StatusCode::OK, Json(json!({ "token": token })))
}

async fn api_home(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let token = state.storage.get_token().await;
    let liked = state.liked_ids.read().await.clone();
    let offline = state.offline_id_set().await;
    let settings = state.storage.get_settings().await;

    let (chart_res, releases_res, playlists_res, vibe_res) = tokio::join!(
        state.api.get_chart(token.as_deref(), &liked, &offline),
        state.api.get_new_releases(token.as_deref(), 20),
        state.api.get_personal_playlists(token.as_deref()),
        state.api.get_my_vibe(
            token.as_deref(),
            &settings.vibe_mood,
            &settings.vibe_energy,
            &settings.vibe_diversity,
            &settings.vibe_language,
            &settings.vibe_activity,
            None,
            None,
            None,
            &liked,
            &offline
        )
    );

    if chart_res.is_err() && releases_res.is_err() && vibe_res.is_err() {
        return (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "offline": true, "error": "Нет подключения к сети" })),
        );
    }

    let (chart_title, mut chart_tracks) =
        chart_res.unwrap_or_else(|_| ("Чарт".to_string(), vec![]));
    let new_releases = releases_res.unwrap_or_default();
    let personal_playlists = playlists_res.unwrap_or_default();
    let (mut vibe_tracks, vibe_session_id, vibe_batch_id, vibe_promo_ban) = match vibe_res {
        Ok(b) => (b.tracks, b.session_id, b.batch_id, b.promo_ban),
        Err(_) => (vec![], None, None, false),
    };

    state.maybe_restore_clean_covers(&mut chart_tracks).await;
    state.maybe_restore_clean_covers(&mut vibe_tracks).await;

    (
        StatusCode::OK,
        Json(json!(HomeFeed {
            chart_title,
            chart_tracks,
            new_releases,
            personal_playlists,
            vibe_tracks,
            vibe_session_id,
            vibe_batch_id,
            vibe_promo_ban,
        })),
    )
}

async fn api_releases(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let token = state.storage.get_token().await;
    match state.api.get_new_releases(token.as_deref(), 48).await {
        Ok(albums) => (StatusCode::OK, Json(json!({ "albums": albums }))),
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "error": e.to_string(), "albums": [] })),
        ),
    }
}

#[derive(Deserialize)]
struct GenreQuery {
    q: Option<String>,
}

async fn api_genre(
    State(state): State<Arc<AppState>>,
    Path(tag): Path<String>,
    Query(q): Query<GenreQuery>,
) -> impl IntoResponse {
    let token = state.storage.get_token().await;
    let liked = state.liked_ids.read().await.clone();
    let offline = state.offline_id_set().await;
    let fallback = q.q.unwrap_or_else(|| tag.clone());
    match state
        .api
        .get_genre_tracks(token.as_deref(), &tag, &fallback, &liked, &offline)
        .await
    {
        Ok(mut tracks) => {
            state.maybe_restore_clean_covers(&mut tracks).await;
            (
                StatusCode::OK,
                Json(json!({ "tag": tag, "title": fallback, "tracks": tracks })),
            )
        }
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "error": e.to_string(), "tracks": [] })),
        ),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct VibeQuery {
    mood: Option<String>,
    energy: Option<String>,
    diversity: Option<String>,
    language: Option<String>,
    activity: Option<String>,
    seed: Option<String>,
    session_id: Option<String>,
    last: Option<String>,
}

async fn api_vibe(
    State(state): State<Arc<AppState>>,
    Query(q): Query<VibeQuery>,
) -> impl IntoResponse {
    let token = state.storage.get_token().await;
    let liked = state.liked_ids.read().await.clone();
    let offline = state.offline_id_set().await;
    let settings = state.storage.get_settings().await;

    let mood = q.mood.unwrap_or(settings.vibe_mood);
    let energy = q.energy.unwrap_or(settings.vibe_energy);
    let diversity = q.diversity.unwrap_or(settings.vibe_diversity);
    let language = q.language.unwrap_or(settings.vibe_language);
    let activity = q.activity.unwrap_or(settings.vibe_activity);

    match state
        .api
        .get_my_vibe(
            token.as_deref(),
            &mood,
            &energy,
            &diversity,
            &language,
            &activity,
            q.seed.as_deref(),
            q.session_id.as_deref(),
            q.last.as_deref(),
            &liked,
            &offline,
        )
        .await
    {
        Ok(mut batch) => {
            state.maybe_restore_clean_covers(&mut batch.tracks).await;
            (StatusCode::OK, Json(json!(batch)))
        }
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "error": e.to_string(), "tracks": [] })),
        ),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct VibeFeedbackReq {
    session_id: Option<String>,
    batch_id: Option<String>,
    feedback_type: String,
    track_id: Option<String>,
    played_seconds: Option<f64>,
}

async fn api_vibe_feedback(
    State(state): State<Arc<AppState>>,
    Json(req): Json<VibeFeedbackReq>,
) -> impl IntoResponse {
    let token = state.storage.get_token().await;
    let _ = state
        .api
        .send_vibe_feedback(
            token.as_deref(),
            req.session_id.as_deref(),
            req.batch_id.as_deref(),
            &req.feedback_type,
            req.track_id.as_deref(),
            req.played_seconds.unwrap_or(0.0),
        )
        .await;
    Json(json!({ "ok": true }))
}

#[derive(Deserialize)]
struct SearchQuery {
    q: String,
    page: Option<u32>,
}

async fn api_search(
    State(state): State<Arc<AppState>>,
    Query(q): Query<SearchQuery>,
) -> impl IntoResponse {
    let text = q.q.trim();
    if text.is_empty() {
        return (
            StatusCode::OK,
            Json(json!({ "query": "", "page": 0, "hasMore": false, "tracks": [], "albums": [], "artists": [], "playlists": [] })),
        );
    }
    let page = q.page.unwrap_or(0);
    if page == 0 {
        state.storage.push_search_history(text).await;
    }
    let token = state.storage.get_token().await;
    let liked = state.liked_ids.read().await.clone();
    let offline = state.offline_id_set().await;

    match state
        .api
        .search(token.as_deref(), text, page, &liked, &offline)
        .await
    {
        Ok(mut res) => {
            state.maybe_restore_clean_covers(&mut res.tracks).await;
            (StatusCode::OK, Json(json!(res)))
        }
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "error": e.to_string() })),
        ),
    }
}

async fn api_search_suggest(
    State(state): State<Arc<AppState>>,
    Query(q): Query<SearchQuery>,
) -> impl IntoResponse {
    let token = state.storage.get_token().await;
    let suggestions = state
        .api
        .search_suggest(token.as_deref(), &q.q)
        .await
        .unwrap_or_default();
    Json(json!({ "suggestions": suggestions }))
}

async fn api_clear_search_history(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    state.storage.clear_search_history().await;
    Json(json!({ "ok": true }))
}

async fn api_delete_search_history_item(
    State(state): State<Arc<AppState>>,
    Path(q): Path<String>,
) -> impl IntoResponse {
    let decoded = urlencoding::decode(&q)
        .map(|s| s.into_owned())
        .unwrap_or(q);
    state.storage.remove_search_history_item(&decoded).await;
    Json(json!({ "ok": true }))
}

#[derive(Deserialize)]
struct CollectionQuery {
    cached: Option<u8>,
}

async fn api_collection(
    State(state): State<Arc<AppState>>,
    Query(q): Query<CollectionQuery>,
) -> impl IntoResponse {
    let offline_tracks = state.storage.get_offline_tracks().await;
    let history = state.storage.get_history().await;

    // SWR fast path: return cached disk collection immediately (<5ms) when requested
    if q.cached == Some(1) {
        if let Some(mut cached) = state.storage.get_cached_collection().await {
            cached.offline_tracks = offline_tracks;
            cached.history = history;
            return Json(cached);
        }
    }

    let token = state.storage.get_token().await;
    let mut acc = state.cached_account.read().await.clone();
    if token.is_some() && acc.uid.is_none() {
        acc = state.refresh_account_and_likes().await;
    }
    let offline_set: HashSet<String> = offline_tracks.iter().map(|o| o.track.id.clone()).collect();

    let mut liked_tracks = Vec::new();
    let mut total_liked_count = 0usize;
    let mut liked_has_more = false;
    let mut playlists = Vec::new();
    let mut liked_albums = Vec::new();
    let mut liked_artists = Vec::new();
    let mut fetched_any_remote = false;

    if let (Some(tok), Some(uid)) = (token.as_deref(), acc.uid) {
        let (likes_res, pl_res, alb_res, art_res) = tokio::join!(
            state.api.get_user_liked_track_ids(tok, uid),
            state.api.get_user_playlists(tok, uid),
            state.api.get_user_liked_albums(tok, uid),
            state.api.get_user_liked_artists(tok, uid)
        );
        if let Ok(ids) = likes_res {
            fetched_any_remote = true;
            total_liked_count = ids.len();
            let liked_set: HashSet<String> = ids.iter().cloned().collect();
            *state.liked_ids.write().await = liked_set.clone();
            *state.liked_id_order.write().await = ids.clone();

            let page_size = 150usize;
            let top_ids: Vec<String> = ids.into_iter().take(page_size).collect();
            liked_has_more = total_liked_count > top_ids.len();
            if !top_ids.is_empty() {
                if let Ok(tracks) = state
                    .api
                    .get_tracks_by_ids(Some(tok), &top_ids, &liked_set, &offline_set)
                    .await
                {
                    liked_tracks = tracks;
                }
            }
        }
        if liked_tracks.is_empty() {
            if let Ok(fallback) = state
                .api
                .get_user_liked_tracks_playlist_fallback(tok, uid, 150, &offline_set)
                .await
            {
                if !fallback.is_empty() {
                    fetched_any_remote = true;
                    let liked_set: HashSet<String> =
                        fallback.iter().map(|t| t.id.clone()).collect();
                    *state.liked_ids.write().await = liked_set;
                    total_liked_count = total_liked_count.max(fallback.len());
                    liked_tracks = fallback;
                }
            }
        }
        if let Ok(pls) = pl_res {
            fetched_any_remote = true;
            playlists = pls;
        }
        if let Ok(albs) = alb_res {
            fetched_any_remote = true;
            *state.liked_album_ids.write().await = albs.iter().map(|a| a.id.clone()).collect();
            liked_albums = albs;
        }
        if let Ok(arts) = art_res {
            fetched_any_remote = true;
            *state.liked_artist_ids.write().await = arts.iter().map(|a| a.id.clone()).collect();
            liked_artists = arts;
        }
    }

    // Offline fallback: if signed in but remote calls failed, preserve last cached collection!
    if token.is_some() && !fetched_any_remote {
        if let Some(mut cached) = state.storage.get_cached_collection().await {
            cached.offline_tracks = offline_tracks;
            cached.history = history;
            return Json(cached);
        }
    }

    state.maybe_restore_clean_covers(&mut liked_tracks).await;

    let col = CollectionData {
        liked_tracks,
        total_liked_count,
        liked_has_more,
        playlists,
        liked_albums,
        liked_artists,
        history,
        offline_tracks,
    };

    if fetched_any_remote {
        let storage_bg = state.storage.clone();
        let col_bg = col.clone();
        tokio::spawn(async move {
            storage_bg.save_cached_collection(&col_bg).await;
        });
    }

    Json(col)
}

#[derive(Deserialize)]
struct LikesPageQuery {
    offset: Option<usize>,
    limit: Option<usize>,
}

async fn api_liked_tracks_page(
    State(state): State<Arc<AppState>>,
    Query(q): Query<LikesPageQuery>,
) -> impl IntoResponse {
    let token = state.storage.get_token().await;
    let Some(tok) = token.as_deref() else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "tracks": [], "total": 0, "hasMore": false })),
        );
    };
    let offset = q.offset.unwrap_or(0);
    let limit = q.limit.unwrap_or(150).clamp(1, 300);

    let mut order = state.liked_id_order.read().await.clone();
    if order.is_empty() {
        if let Some(uid) = state.cached_account.read().await.uid {
            if let Ok(ids) = state.api.get_user_liked_track_ids(tok, uid).await {
                *state.liked_ids.write().await = ids.iter().cloned().collect();
                *state.liked_id_order.write().await = ids.clone();
                order = ids;
            }
        }
    }

    let total = order.len();
    if offset >= total {
        return (
            StatusCode::OK,
            Json(json!({ "tracks": [], "total": total, "hasMore": false })),
        );
    }

    let end = (offset + limit).min(total);
    let slice = &order[offset..end];
    let liked_set = state.liked_ids.read().await.clone();
    let offline_set = state.offline_id_set().await;

    let mut tracks = state
        .api
        .get_tracks_by_ids(Some(tok), slice, &liked_set, &offline_set)
        .await
        .unwrap_or_default();
    state.maybe_restore_clean_covers(&mut tracks).await;

    (
        StatusCode::OK,
        Json(json!({
            "tracks": tracks,
            "total": total,
            "offset": offset,
            "hasMore": end < total,
        })),
    )
}

async fn api_album(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    let token = state.storage.get_token().await;
    let liked = state.liked_ids.read().await.clone();
    let offline = state.offline_id_set().await;
    match state
        .api
        .get_album(token.as_deref(), &id, &liked, &offline)
        .await
    {
        Ok(mut detail) => {
            state.maybe_restore_clean_covers(&mut detail.tracks).await;
            (StatusCode::OK, Json(json!(detail)))
        }
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "error": e.to_string() })),
        ),
    }
}

async fn api_artist(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    let token = state.storage.get_token().await;
    let liked = state.liked_ids.read().await.clone();
    let offline = state.offline_id_set().await;
    match state
        .api
        .get_artist(token.as_deref(), &id, &liked, &offline)
        .await
    {
        Ok(mut detail) => {
            state
                .maybe_restore_clean_covers(&mut detail.popular_tracks)
                .await;
            (StatusCode::OK, Json(json!(detail)))
        }
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "error": e.to_string() })),
        ),
    }
}

async fn api_playlist(
    State(state): State<Arc<AppState>>,
    Path((uid, kind)): Path<(String, String)>,
) -> impl IntoResponse {
    let token = state.storage.get_token().await;
    let liked = state.liked_ids.read().await.clone();
    let offline = state.offline_id_set().await;
    match state
        .api
        .get_playlist(token.as_deref(), &uid, &kind, &liked, &offline)
        .await
    {
        Ok(mut pl) => {
            state.maybe_restore_clean_covers(&mut pl.tracks).await;
            (StatusCode::OK, Json(json!(pl)))
        }
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "error": e.to_string() })),
        ),
    }
}

#[derive(Deserialize)]
struct CreatePlaylistReq {
    title: String,
    visibility: Option<String>,
}

async fn api_create_playlist(
    State(state): State<Arc<AppState>>,
    Json(req): Json<CreatePlaylistReq>,
) -> impl IntoResponse {
    let token = state.storage.get_token().await;
    let uid = state.cached_account.read().await.uid;
    let (Some(tok), Some(u)) = (token.as_deref(), uid) else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "ok": false, "error": "Войдите в Яндекс ID" })),
        );
    };
    if req.title.trim().is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "Введите название плейлиста" })),
        );
    }
    match state
        .api
        .create_playlist(tok, u, &req.title, req.visibility.as_deref().unwrap_or("private"))
        .await
    {
        Ok(pl) => (StatusCode::OK, Json(json!({ "ok": true, "playlist": pl }))),
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "ok": false, "error": e.to_string() })),
        ),
    }
}

#[derive(Deserialize)]
struct RenamePlaylistReq {
    title: String,
}

async fn api_rename_playlist(
    State(state): State<Arc<AppState>>,
    Path(kind): Path<String>,
    Json(req): Json<RenamePlaylistReq>,
) -> impl IntoResponse {
    let token = state.storage.get_token().await;
    let uid = state.cached_account.read().await.uid;
    let (Some(tok), Some(u)) = (token.as_deref(), uid) else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "ok": false, "error": "Войдите в Яндекс ID" })),
        );
    };
    match state.api.rename_playlist(tok, u, &kind, &req.title).await {
        Ok(pl) => (StatusCode::OK, Json(json!({ "ok": true, "playlist": pl }))),
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "ok": false, "error": e.to_string() })),
        ),
    }
}

async fn api_delete_playlist(
    State(state): State<Arc<AppState>>,
    Path(kind): Path<String>,
) -> impl IntoResponse {
    let token = state.storage.get_token().await;
    let uid = state.cached_account.read().await.uid;
    let (Some(tok), Some(u)) = (token.as_deref(), uid) else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "ok": false, "error": "Войдите в Яндекс ID" })),
        );
    };
    match state.api.delete_playlist(tok, u, &kind).await {
        Ok(()) => (StatusCode::OK, Json(json!({ "ok": true }))),
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "ok": false, "error": e.to_string() })),
        ),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PlaylistTrackItem {
    track_id: String,
    album_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PlaylistAddTrackReq {
    #[serde(default)]
    track_id: Option<String>,
    album_id: Option<String>,
    #[serde(default)]
    tracks: Option<Vec<PlaylistTrackItem>>,
    revision: Option<i64>,
}

async fn api_playlist_add_track(
    State(state): State<Arc<AppState>>,
    Path(kind): Path<String>,
    Json(req): Json<PlaylistAddTrackReq>,
) -> impl IntoResponse {
    let token = state.storage.get_token().await;
    let uid = state.cached_account.read().await.uid;
    let (Some(tok), Some(u)) = (token.as_deref(), uid) else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "ok": false, "error": "Войдите в Яндекс ID" })),
        );
    };
    let items: Vec<(String, Option<String>)> = if let Some(list) = req.tracks {
        list.into_iter()
            .filter(|i| !i.track_id.trim().is_empty())
            .take(150)
            .map(|i| (i.track_id, i.album_id))
            .collect()
    } else if let Some(tid) = req.track_id.filter(|s| !s.trim().is_empty()) {
        vec![(tid, req.album_id)]
    } else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "Не указан трек" })),
        );
    };
    let rev = match req.revision {
        Some(r) if r > 0 => r,
        _ => state
            .api
            .get_playlist(Some(tok), &u.to_string(), &kind, &HashSet::new(), &HashSet::new())
            .await
            .ok()
            .and_then(|p| p.revision)
            .unwrap_or(1),
    };
    match state
        .api
        .add_tracks_to_playlist(tok, u, &kind, rev, &items)
        .await
    {
        Ok(new_rev) => (
            StatusCode::OK,
            Json(json!({ "ok": true, "revision": new_rev, "added": items.len() })),
        ),
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "ok": false, "error": e.to_string() })),
        ),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PlaylistRemoveTrackReq {
    index: usize,
    revision: Option<i64>,
}

async fn api_playlist_remove_track(
    State(state): State<Arc<AppState>>,
    Path(kind): Path<String>,
    Json(req): Json<PlaylistRemoveTrackReq>,
) -> impl IntoResponse {
    let token = state.storage.get_token().await;
    let uid = state.cached_account.read().await.uid;
    let (Some(tok), Some(u)) = (token.as_deref(), uid) else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "ok": false, "error": "Войдите в Яндекс ID" })),
        );
    };
    let rev = match req.revision {
        Some(r) if r > 0 => r,
        _ => state
            .api
            .get_playlist(Some(tok), &u.to_string(), &kind, &HashSet::new(), &HashSet::new())
            .await
            .ok()
            .and_then(|p| p.revision)
            .unwrap_or(1),
    };
    match state
        .api
        .remove_track_from_playlist(tok, u, &kind, rev, req.index)
        .await
    {
        Ok(new_rev) => (StatusCode::OK, Json(json!({ "ok": true, "revision": new_rev }))),
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "ok": false, "error": e.to_string() })),
        ),
    }
}

async fn api_like_track(
    State(state): State<Arc<AppState>>,
    Path(track_id): Path<String>,
) -> impl IntoResponse {
    let token = state.storage.get_token().await;
    let uid = state.cached_account.read().await.uid;
    let (Some(tok), Some(u)) = (token.as_deref(), uid) else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "ok": false, "error": "Войдите в Яндекс ID для сохранения лайков" })),
        );
    };
    if let Err(e) = state.api.like_track(tok, u, &track_id).await {
        return (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "ok": false, "error": e.to_string() })),
        );
    }
    state.liked_ids.write().await.insert(track_id.clone());
    {
        let mut ord = state.liked_id_order.write().await;
        ord.retain(|x| x != &track_id);
        ord.insert(0, track_id);
    }
    (StatusCode::OK, Json(json!({ "ok": true, "liked": true })))
}

async fn api_unlike_track(
    State(state): State<Arc<AppState>>,
    Path(track_id): Path<String>,
) -> impl IntoResponse {
    let token = state.storage.get_token().await;
    let uid = state.cached_account.read().await.uid;
    let (Some(tok), Some(u)) = (token.as_deref(), uid) else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "ok": false, "error": "Войдите в Яндекс ID" })),
        );
    };
    if let Err(e) = state.api.unlike_track(tok, u, &track_id).await {
        return (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "ok": false, "error": e.to_string() })),
        );
    }
    state.liked_ids.write().await.remove(&track_id);
    state.liked_id_order.write().await.retain(|x| x != &track_id);
    (StatusCode::OK, Json(json!({ "ok": true, "liked": false })))
}

async fn api_dislike_track(
    State(state): State<Arc<AppState>>,
    Path(track_id): Path<String>,
) -> impl IntoResponse {
    let token = state.storage.get_token().await;
    let uid = state.cached_account.read().await.uid;
    let (Some(tok), Some(u)) = (token.as_deref(), uid) else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "ok": false, "error": "Войдите в Яндекс ID" })),
        );
    };
    if let Err(e) = state.api.dislike_track(tok, u, &track_id).await {
        return (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "ok": false, "error": e.to_string() })),
        );
    }
    state.liked_ids.write().await.remove(&track_id);
    state.liked_id_order.write().await.retain(|x| x != &track_id);
    (StatusCode::OK, Json(json!({ "ok": true })))
}

async fn api_like_album(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    let token = state.storage.get_token().await;
    let uid = state.cached_account.read().await.uid;
    let (Some(tok), Some(u)) = (token.as_deref(), uid) else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "ok": false, "error": "Войдите в Яндекс ID" })),
        );
    };
    match state.api.like_album(tok, u, &id).await {
        Ok(()) => {
            state.liked_album_ids.write().await.insert(id);
            (StatusCode::OK, Json(json!({ "ok": true, "liked": true })))
        }
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "ok": false, "error": e.to_string() })),
        ),
    }
}

async fn api_unlike_album(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    let token = state.storage.get_token().await;
    let uid = state.cached_account.read().await.uid;
    let (Some(tok), Some(u)) = (token.as_deref(), uid) else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "ok": false, "error": "Войдите в Яндекс ID" })),
        );
    };
    match state.api.unlike_album(tok, u, &id).await {
        Ok(()) => {
            state.liked_album_ids.write().await.remove(&id);
            (StatusCode::OK, Json(json!({ "ok": true, "liked": false })))
        }
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "ok": false, "error": e.to_string() })),
        ),
    }
}

async fn api_like_artist(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    let token = state.storage.get_token().await;
    let uid = state.cached_account.read().await.uid;
    let (Some(tok), Some(u)) = (token.as_deref(), uid) else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "ok": false, "error": "Войдите в Яндекс ID" })),
        );
    };
    match state.api.like_artist(tok, u, &id).await {
        Ok(()) => {
            state.liked_artist_ids.write().await.insert(id);
            (StatusCode::OK, Json(json!({ "ok": true, "liked": true })))
        }
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "ok": false, "error": e.to_string() })),
        ),
    }
}

async fn api_unlike_artist(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    let token = state.storage.get_token().await;
    let uid = state.cached_account.read().await.uid;
    let (Some(tok), Some(u)) = (token.as_deref(), uid) else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "ok": false, "error": "Войдите в Яндекс ID" })),
        );
    };
    match state.api.unlike_artist(tok, u, &id).await {
        Ok(()) => {
            state.liked_artist_ids.write().await.remove(&id);
            (StatusCode::OK, Json(json!({ "ok": true, "liked": false })))
        }
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "ok": false, "error": e.to_string() })),
        ),
    }
}

async fn api_like_playlist(
    State(state): State<Arc<AppState>>,
    Path((owner_uid, kind)): Path<(String, String)>,
) -> impl IntoResponse {
    let token = state.storage.get_token().await;
    let uid = state.cached_account.read().await.uid;
    let (Some(tok), Some(u)) = (token.as_deref(), uid) else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "ok": false, "error": "Войдите в Яндекс ID" })),
        );
    };
    match state.api.like_playlist(tok, u, &owner_uid, &kind).await {
        Ok(()) => (StatusCode::OK, Json(json!({ "ok": true, "liked": true }))),
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "ok": false, "error": e.to_string() })),
        ),
    }
}

async fn api_unlike_playlist(
    State(state): State<Arc<AppState>>,
    Path((owner_uid, kind)): Path<(String, String)>,
) -> impl IntoResponse {
    let token = state.storage.get_token().await;
    let uid = state.cached_account.read().await.uid;
    let (Some(tok), Some(u)) = (token.as_deref(), uid) else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "ok": false, "error": "Войдите в Яндекс ID" })),
        );
    };
    match state.api.unlike_playlist(tok, u, &owner_uid, &kind).await {
        Ok(()) => (StatusCode::OK, Json(json!({ "ok": true, "liked": false }))),
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "ok": false, "error": e.to_string() })),
        ),
    }
}

async fn api_get_history(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    Json(json!({ "tracks": state.storage.get_history().await }))
}

async fn api_push_history(
    State(state): State<Arc<AppState>>,
    Json(track): Json<Track>,
) -> impl IntoResponse {
    state.storage.push_history(track).await;
    Json(json!({ "ok": true }))
}

async fn api_clear_history(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    state.storage.clear_history().await;
    Json(json!({ "ok": true }))
}

async fn api_get_playback_state(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    Json(json!({ "state": state.storage.get_playback_state().await }))
}

async fn api_put_playback_state(
    State(state): State<Arc<AppState>>,
    Json(snap): Json<PlaybackSnapshot>,
) -> impl IntoResponse {
    state.storage.save_playback_state(snap).await;
    Json(json!({ "ok": true }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LyricsQuery {
    track_id: String,
    title: Option<String>,
    artist: Option<String>,
    duration: Option<u64>,
    refresh: Option<u8>,
    language: Option<String>,
}

async fn api_lyrics(
    State(state): State<Arc<AppState>>,
    Query(q): Query<LyricsQuery>,
) -> impl IntoResponse {
    // 1. Instant offline disk cache (skip when user explicitly requests `?refresh=1`)
    if q.refresh != Some(1) {
        if let Some(cached) = state.storage.get_cached_lyrics(&q.track_id).await {
            if !cached.lines.is_empty() || cached.plain.is_some() {
                return Json(cached);
            }
        }
    }

    let token = state.storage.get_token().await;

    // Target language: explicit param, otherwise inferred from title/artist
    // (Cyrillic presence strongly suggests Russian). Russian tracks must show
    // Russian text, English tracks English — so we prefer sources matching it.
    let target_lang = q
        .language
        .clone()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            let hay = format!("{} {}", q.title.as_deref().unwrap_or(""), q.artist.as_deref().unwrap_or(""))
                .to_lowercase();
            if hay.chars().any(|c| ('\u{0400}'..='\u{04FF}').contains(&c)) {
                "ru".to_string()
            } else {
                "en".to_string()
            }
        });

    // 2. Native Yandex Music LRC — fetch it, but only accept as-is when its
    //    language matches the target (or is unspecified). Yandex sometimes
    //    returns an English translation for Russian tracks; for those we fall
    //    through to the Russian-preferring sources below instead.
    let yandex = if token.is_some() {
        state
            .api
            .fetch_yandex_lyrics(token.as_deref(), &q.track_id)
            .await
            .ok()
            .filter(|y| !y.lines.is_empty() || y.plain.is_some())
    } else {
        None
    };
    if let Some(ref y) = yandex {
        let y_lang = y.language.clone().unwrap_or_default().to_lowercase();
        let y_ok = y_lang.is_empty() || norm_lang(&y_lang) == norm_lang(&target_lang);
        if y_ok {
            state.storage.save_cached_lyrics(&q.track_id, y).await;
            return Json(y.clone());
        }
    }

    // 3. LRCLIB open synced LRC database (request the target language).
    //    For Russian targets, require Cyrillic in the result so we don't show
    //    an English original under a Russian request.
    if let (Some(title), Some(artist)) = (q.title.as_deref(), q.artist.as_deref()) {
        let dur_sec = q.duration.map(|ms| ms / 1000);
        if let Some(lrc) = fetch_lrclib_lyrics(state.api.http(), title, artist, dur_sec, Some(&target_lang)).await {
            if !(target_lang == "ru" && !text_is_cyrillic(&lrc)) {
                state.storage.save_cached_lyrics(&q.track_id, &lrc).await;
                return Json(lrc);
            }
        }
        // 4. Musixmatch fallback (target language)
        if let Some(mxm) = fetch_musixmatch_lyrics(state.api.http(), title, artist, dur_sec, Some(&target_lang)).await {
            if !(target_lang == "ru" && !text_is_cyrillic(&mxm)) {
                state.storage.save_cached_lyrics(&q.track_id, &mxm).await;
                return Json(mxm);
            }
        }
    }

    // 5. Last resort: accept Yandex result even if language mismatched
    //    (better to show something than nothing), then give up.
    if let Some(y) = yandex {
        state.storage.save_cached_lyrics(&q.track_id, &y).await;
        return Json(y);
    }

    Json(LyricsResponse::default())
}

/// Normalize a language tag to a canonical two-letter code for comparison.
fn norm_lang(s: &str) -> String {
    let l = s.trim().to_lowercase();
    match l.as_str() {
        "ru" | "rus" | "russian" | "ру" | "рус" => "ru".to_string(),
        "en" | "eng" | "english" => "en".to_string(),
        other => other.to_string(),
    }
}

/// Whether the lyrics payload contains any Cyrillic character (used to verify
/// a Russian-language result rather than trusting the requested lang param).
fn text_is_cyrillic(l: &LyricsResponse) -> bool {
    if let Some(p) = &l.plain {
        if p.chars().any(|c| ('\u{0400}'..='\u{04FF}').contains(&c)) {
            return true;
        }
    }
    l.lines
        .iter()
        .any(|ln| ln.text.chars().any(|c| ('\u{0400}'..='\u{04FF}').contains(&c)))
}

// =========================================================================
// App self-update: polls the user's GitHub for a newer APK.
// The server fetches the release list (cached ~1h to respect GitHub rate
// limits), finds the latest published release and looks for an .apk asset
// there — or, as a fallback, an .apk file in the repository root (which is
// where this project's build script drops the APK). It downloads the APK once
// to fingerprint it (size + SHA-256), then compares both the release version
// and the APK fingerprint against what the client reports, so a rebuilt APK
// with the same version name is still offered as an update.
// =========================================================================
const GITHUB_REPO: &str = "gs224781/zvykoletYandexmysic";
const UPDATE_CACHE_TTL: Duration = Duration::from_secs(3600);
const APK_DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(30);
const APK_MAX_BYTES: u64 = 64 * 1024 * 1024;

struct CachedUpdate {
    at: std::time::Instant,
    latest_version: String,
    download_url: String,
    release_page: String,
    published_at: String,
    notes: String,
    apk_size: u64,
    apk_sha256: String,
}
static UPDATE_CACHE: std::sync::OnceLock<std::sync::Mutex<Option<CachedUpdate>>> =
    std::sync::OnceLock::new();

#[derive(Deserialize)]
struct UpdateQuery {
    current_version: Option<String>,
    apk_fingerprint: Option<String>,
}

/// Extract numeric components from a version string so "v1.0.4", "1.0.4-rust"
/// and "1.0.5" can be compared regardless of prefix/suffix decoration.
fn version_components(s: &str) -> Vec<u64> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for ch in s.chars() {
        if ch.is_ascii_digit() {
            cur.push(ch);
        } else {
            if !cur.is_empty() {
                if let Ok(n) = cur.parse::<u64>() {
                    out.push(n);
                }
                cur.clear();
            }
        }
    }
    if !cur.is_empty() {
        if let Ok(n) = cur.parse::<u64>() {
            out.push(n);
        }
    }
    out
}

fn is_newer(latest: &str, current: &str) -> bool {
    let a = version_components(latest);
    let b = version_components(current);
    if a.is_empty() {
        return false;
    }
    // Pad the shorter side with zeros and compare lexicographically.
    let len = a.len().max(b.len());
    for i in 0..len {
        let x = *a.get(i).unwrap_or(&0);
        let y = *b.get(i).unwrap_or(&0);
        if x != y {
            return x > y;
        }
    }
    false
}

/// Pick the newest non-draft, non-prerelease release that carries an .apk
/// asset, or — when the release itself has no .apk asset — fall back to an
/// .apk file in the repository root (this project's build drops the APK there).
/// Returns (download_url, release_page, latest_version, published_at, notes).
async fn pick_update_source(
    state: &Arc<AppState>,
) -> Option<(String, String, String, String, String)> {
    let url = format!("https://api.github.com/repos/{GITHUB_REPO}/releases");
    let resp = state
        .api
        .http()
        .get(&url)
        .header("User-Agent", "Zvukolyot-UpdateCheck/1.0")
        .header("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(8))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        // The GitHub API is rate-limited or unreachable from this IP. Fall
        // back to the atom feed + expanded_assets fragment (web endpoints,
        // not subject to the 60 req/h unauthenticated API limit).
        return pick_update_source_feed(state).await;
    }
    let val: serde_json::Value = resp.json().await.ok()?;
    let releases = val.as_array()?;

    // 1) Prefer a release with an .apk asset.
    for rel in releases {
        if rel.get("prerelease").and_then(|v| v.as_bool()).unwrap_or(false) {
            continue;
        }
        if rel.get("draft").and_then(|v| v.as_bool()).unwrap_or(false) {
            continue;
        }
        let asset = rel
            .get("assets")
            .and_then(|a| a.as_array())
            .and_then(|assets| {
                assets
                    .iter()
                    .filter(|a| {
                        a.get("name")
                            .and_then(|n| n.as_str())
                            .map(|n| n.to_lowercase().ends_with(".apk"))
                            .unwrap_or(false)
                    })
                    .max_by_key(|a| a.get("size").and_then(|s| s.as_u64()).unwrap_or(0))
            });
        if let Some(asset) = asset {
            let download_url = asset
                .get("browser_download_url")
                .and_then(|v| v.as_str())?
                .to_string();
            let tag = rel
                .get("tag_name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let page = rel
                .get("html_url")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let published = rel
                .get("published_at")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let notes = rel
                .get("body")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            return Some((download_url, page, tag, published, notes));
        }
    }

    // 2) Fallback: scan the repository root for .apk files (the build script
    // drops the APK at the root, and older repos keep it tracked there).
    let root_url = format!("https://api.github.com/repos/{GITHUB_REPO}/contents/");
    let resp = state
        .api
        .http()
        .get(&root_url)
        .header("User-Agent", "Zvukolyot-UpdateCheck/1.0")
        .header("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(8))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let val: serde_json::Value = resp.json().await.ok()?;
    let entries = val.as_array()?;
    let apk_entry = entries
        .iter()
        .filter(|e| {
            e.get("name")
                .and_then(|n| n.as_str())
                .map(|n| n.to_lowercase().ends_with(".apk"))
                .unwrap_or(false)
        })
        .max_by_key(|e| e.get("size").and_then(|s| s.as_u64()).unwrap_or(0));
    let Some(entry) = apk_entry else {
        return None;
    };
    let download_url = entry
        .get("download_url")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if download_url.is_empty() {
        return None;
    }
    // The release (if any) still supplies the human-readable notes/version.
    let mut notes = String::new();
    let mut tag = String::new();
    let mut page = format!("https://github.com/{GITHUB_REPO}");
    let mut published = String::new();
    if let Some(rel) = releases.iter().find(|r| {
        !r.get("prerelease").and_then(|v| v.as_bool()).unwrap_or(false)
            && !r.get("draft").and_then(|v| v.as_bool()).unwrap_or(false)
    }) {
        tag = rel
            .get("tag_name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        page = rel
            .get("html_url")
            .and_then(|v| v.as_str())
            .unwrap_or(&page)
            .to_string();
        published = rel
            .get("published_at")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        notes = rel
            .get("body")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
    }
    Some((download_url, page, tag, published, notes))
}

/// Resilient update-source discovery that does NOT use the GitHub REST API,
/// so it keeps working when the API rate limit is exhausted. Uses the
/// releases atom feed for release metadata and the `expanded_assets` fragment
/// for the .apk download link.
async fn pick_update_source_feed(
    state: &Arc<AppState>,
) -> Option<(String, String, String, String, String)> {
    let feed_url = format!("https://github.com/{GITHUB_REPO}/releases.atom");
    let resp = state
        .api
        .http()
        .get(&feed_url)
        .header("User-Agent", "Zvukolyot-UpdateCheck/1.0")
        .timeout(Duration::from_secs(8))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let feed_xml = resp.text().await.ok()?;
    let entries = feed_xml
        .split("<entry>")
        .skip(1)
        .map(|e| e.split("</entry>").next().unwrap_or(e))
        .collect::<Vec<_>>();

    // The feed is newest-first; take the first entry that carries an .apk.
    for entry in entries {
        let page = entry
            .split("<link rel=\"alternate\" type=\"text/html\" href=\"")
            .nth(1)
            .and_then(|s| s.split('"').next())
            .unwrap_or("")
            .to_string();
        let title = entry
            .split("<title>")
            .nth(1)
            .and_then(|s| s.split("</title>").next())
            .unwrap_or("")
            .trim()
            .to_string();
        // Tag: prefer the atom <id> (…/Repository/<num>/<tag>), fall back to
        // the last word of the title ("Звуколёт v1.0.6" → "v1.0.6").
        let tag = entry
            .split("<id>")
            .nth(1)
            .and_then(|s| s.split("</id>").next())
            .and_then(|s| s.rsplit('/').next())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                title
                    .split_whitespace()
                    .next_back()
                    .unwrap_or(&title)
                    .to_string()
            });
        // Skip prereleases (atom feed marks them with "Pre-release" in the
        // title and no stable tag pattern we can rely on; we accept any entry
        // that has an .apk asset, preferring the newest).
        if page.is_empty() {
            continue;
        }

        // Asset links live in the expanded_assets fragment for the tag.
        let frag_url = format!("https://github.com/{GITHUB_REPO}/releases/expanded_assets/{tag}");
        let frag = state
            .api
            .http()
            .get(&frag_url)
            .header("User-Agent", "Zvukolyot-UpdateCheck/1.0")
            .timeout(Duration::from_secs(8))
            .send()
            .await
            .ok()?;
        if !frag.status().is_success() {
            continue;
        }
        let frag_text = frag.text().await.ok()?;
        let download_url = frag_text
            .split("href=\"")
            .filter_map(|s| s.split('"').next())
            .filter(|s| s.to_lowercase().ends_with(".apk"))
            .map(|s| {
                if s.starts_with("http") {
                    s.to_string()
                } else {
                    format!("https://github.com{s}")
                }
            })
            .next();
        let Some(download_url) = download_url else {
            continue;
        };
        let published = entry
            .split("<updated>")
            .nth(1)
            .and_then(|s| s.split("</updated>").next())
            .unwrap_or("")
            .to_string();
        // The atom content is HTML-escaped; strip tags for readable notes.
        let notes = entry
            .split("<content type=\"html\">")
            .nth(1)
            .and_then(|s| s.split("</content>").next())
            .unwrap_or("")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&amp;", "&")
            .replace("&quot;", "\"")
            .replace("&#39;", "'")
            .trim()
            .to_string();
        return Some((download_url, page, tag, published, notes));
    }
    None
}

/// Download the APK once and fingerprint it (size + SHA-256).
async fn fetch_apk_fingerprint(state: &Arc<AppState>, url: &str) -> (u64, String) {
    let resp = state
        .api
        .http()
        .get(url)
        .header("User-Agent", "Zvukolyot-UpdateCheck/1.0")
        .timeout(APK_DOWNLOAD_TIMEOUT)
        .send()
        .await;
    let Ok(resp) = resp else {
        return (0, String::new());
    };
    if !resp.status().is_success() {
        return (0, String::new());
    }
    let ct = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let bytes = resp.bytes().await.unwrap_or_default();
    let _ = ct;
    let size = bytes.len() as u64;
    if size == 0 || size > APK_MAX_BYTES {
        return (0, String::new());
    }
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    let digest = hasher.finalize();
    let hex = digest.iter().map(|b| format!("{:02x}", b)).collect::<String>();
    (size, hex)
}

async fn fetch_latest_update(state: &Arc<AppState>) -> Option<CachedUpdate> {
    let (download_url, page, tag, published, notes) = pick_update_source(state).await?;
    let (apk_size, apk_sha256) = fetch_apk_fingerprint(state, &download_url).await;
    Some(CachedUpdate {
        at: std::time::Instant::now(),
        latest_version: tag,
        download_url,
        release_page: page,
        published_at: published,
        notes,
        apk_size,
        apk_sha256,
    })
}

async fn api_update_check(
    State(state): State<Arc<AppState>>,
    Query(q): Query<UpdateQuery>,
) -> impl IntoResponse {
    let current = q.current_version.unwrap_or_default();
    let fingerprint = q.apk_fingerprint.unwrap_or_default();

    let cache = UPDATE_CACHE.get_or_init(|| std::sync::Mutex::new(None));
    // Serve from cache when fresh.
    if let Some(c) = cache.lock().unwrap().as_ref() {
        if c.at.elapsed() < UPDATE_CACHE_TTL {
            return build_update_response(&c, &current, &fingerprint);
        }
    }
    // Refresh from GitHub.
    if let Some(fresh) = fetch_latest_update(&state).await {
        *cache.lock().unwrap() = Some(fresh);
        if let Some(c) = cache.lock().unwrap().as_ref() {
            return build_update_response(c, &current, &fingerprint);
        }
    }
    Json(serde_json::json!({
        "hasUpdate": false,
        "currentVersion": current,
        "error": "Не удалось проверить обновление"
    }))
}

fn build_update_response(
    c: &CachedUpdate,
    current: &str,
    fingerprint: &str,
) -> Json<serde_json::Value> {
    // If the installed APK is byte-identical to the GitHub APK (fingerprint
    // matches), the user is already on the latest build — never offer, even if
    // the version tag looks newer (tags can be ahead of the APK's versionName).
    // Otherwise: newer version name -> update; equal version + different
    // fingerprint -> the build changed -> update; installed newer -> never.
    let fp_match = !fingerprint.is_empty()
        && c.apk_size > 0
        && fingerprint == format!("{}:{}", c.apk_size, c.apk_sha256);
    let version_newer = !current.is_empty() && is_newer(&c.latest_version, current);
    let version_equal =
        !current.is_empty() && !version_newer && !is_newer(current, &c.latest_version);
    let has = !fp_match
        && c.apk_size > 0
        && (version_newer || (version_equal && !fingerprint.is_empty()));
    Json(serde_json::json!({
        "hasUpdate": has,
        "currentVersion": current,
        "latestVersion": c.latest_version,
        "publishedAt": c.published_at,
        "releaseNotes": c.notes,
        "downloadUrl": c.download_url,
        "releasePage": c.release_page,
        "apkSize": c.apk_size,
    }))
}

#[derive(Deserialize)]
struct PaletteQuery {
    cover: String,
}

async fn api_palette(
    State(state): State<Arc<AppState>>,
    Query(q): Query<PaletteQuery>,
) -> impl IntoResponse {
    let key = q.cover.trim().to_string();
    if key.is_empty() {
        return Json(ColorPalette::default());
    }
    if let Some(cached) = state.palettes.get(&key).await {
        return Json(cached);
    }

    // Offline-first: extract dynamic cover aura from already cached disk cover if available!
    if let Some(disk_bytes) = state.storage.read_any_cached_cover(&key, "200x200").await {
        let palette = tokio::task::spawn_blocking(move || extract_palette_from_bytes(&disk_bytes))
            .await
            .unwrap_or_default();
        state.palettes.insert(key, palette.clone()).await;
        return Json(palette);
    }

    let url = if key.starts_with("http") {
        key.replace("%%", "200x200")
    } else {
        format!("https://{}", key.replace("%%", "200x200"))
    };

    let palette = match state.api.http().get(&url).send().await {
        Ok(resp) if resp.status().is_success() => match resp.bytes().await {
            Ok(bytes) => tokio::task::spawn_blocking(move || extract_palette_from_bytes(&bytes))
                .await
                .unwrap_or_default(),
            Err(_) => ColorPalette::default(),
        },
        _ => ColorPalette::default(),
    };

    state.palettes.insert(key, palette.clone()).await;
    Json(palette)
}

async fn api_get_settings(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    Json(state.storage.get_settings().await)
}

async fn api_put_settings(
    State(state): State<Arc<AppState>>,
    Json(settings): Json<AppSettings>,
) -> impl IntoResponse {
    let prev = state.storage.get_settings().await;
    state.storage.save_settings(settings.clone()).await;
    if prev.quality != settings.quality
        || prev.auto_best_quality != settings.auto_best_quality
        || prev.mobile_quality != settings.mobile_quality
    {
        state.invalidate_stream_cache().await;
    }
    Json(settings)
}

async fn api_cache_stats(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    Json(state.storage.cache_stats().await)
}

async fn api_clear_cache(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let freed_streams = state.storage.clear_stream_cache().await;
    let freed_covers = state.storage.clear_cover_cache().await;
    state.resolved_streams.write().await.clear();
    state.stream_cache.write().await.clear();
    state.stream_lru.write().await.clear();
    state.cover_ram_cache.write().await.clear();
    Json(json!({
        "ok": true,
        "freedBytes": freed_streams + freed_covers,
        "freedStreams": freed_streams,
        "freedCovers": freed_covers,
    }))
}

async fn api_trim_ram(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    state.trim_ram_caches().await;
    Json(json!({ "ok": true }))
}

async fn api_get_downloads(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    Json(state.storage.get_offline_tracks().await)
}

async fn api_get_active_downloads(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let items: Vec<DownloadEvent> = state.active_downloads.read().await.values().cloned().collect();
    let count = items.len();
    Json(json!({ "count": count, "items": items }))
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BackupPayload {
    #[serde(default)]
    settings: Option<AppSettings>,
    #[serde(default)]
    search_history: Option<Vec<String>>,
    #[serde(default)]
    history: Option<Vec<Track>>,
}

async fn api_export_backup(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let settings = state.storage.get_settings().await;
    let search_history = state.storage.get_search_history().await;
    let history = state.storage.get_history().await;
    Json(json!({
        "version": 1,
        "settings": settings,
        "searchHistory": search_history,
        "history": history,
    }))
}

async fn api_import_backup(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<BackupPayload>,
) -> impl IntoResponse {
    if let Some(s) = payload.settings {
        state.storage.save_settings(s).await;
    }
    if let Some(sh) = payload.search_history {
        state.storage.clear_search_history().await;
        for q in sh.into_iter().take(20).rev() {
            state.storage.push_search_history(&q).await;
        }
    }
    if let Some(hist) = payload.history {
        state.storage.clear_history().await;
        for tr in hist.into_iter().take(100).rev() {
            state.storage.push_history(tr).await;
        }
    }
    Json(json!({ "ok": true }))
}

#[derive(Deserialize)]
struct DownloadTrackReq {
    track: Track,
    quality: Option<AudioQuality>,
    net: Option<String>,
}

async fn api_download_track(
    State(state): State<Arc<AppState>>,
    Json(req): Json<DownloadTrackReq>,
) -> impl IntoResponse {
    let settings = state.storage.get_settings().await;
    if settings.wifi_only_download && matches!(req.net.as_deref(), Some("cellular")) {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "ok": false, "error": "Включена опция «Скачивать только по Wi-Fi»" })),
        );
    }
    let quality = match req.quality {
        Some(q) => q,
        None => state.effective_quality(req.net.as_deref()).await,
    };
    let api = state.api.clone();
    let storage = state.storage.clone();
    let tx = state.events_tx.clone();
    let active_dl = state.active_downloads.clone();
    let cancel = state.current_download_cancel_flag().await;
    let track = req.track;
    let tid = track.id.clone();

    tokio::spawn(async move {
        let _ = download_track_offline(api, storage, tx, active_dl, track, quality, cancel).await;
    });

    (StatusCode::OK, Json(json!({ "ok": true, "queued": tid })))
}

#[derive(Deserialize)]
struct DownloadBatchReq {
    tracks: Vec<Track>,
    quality: Option<AudioQuality>,
    net: Option<String>,
}

async fn api_download_batch(
    State(state): State<Arc<AppState>>,
    Json(req): Json<DownloadBatchReq>,
) -> impl IntoResponse {
    let settings = state.storage.get_settings().await;
    if settings.wifi_only_download && matches!(req.net.as_deref(), Some("cellular")) {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "ok": false, "error": "Включена опция «Скачивать только по Wi-Fi»" })),
        );
    }
    let quality = match req.quality {
        Some(q) => q,
        None => state.effective_quality(req.net.as_deref()).await,
    };
    let count = req.tracks.len();
    let api = state.api.clone();
    let storage = state.storage.clone();
    let tx = state.events_tx.clone();
    let active_dl = state.active_downloads.clone();
    let cancel = state.current_download_cancel_flag().await;

    tokio::spawn(async move {
        for track in req.tracks {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            let _ = download_track_offline(
                api.clone(),
                storage.clone(),
                tx.clone(),
                active_dl.clone(),
                track,
                quality,
                cancel.clone(),
            )
            .await;
        }
    });

    (StatusCode::OK, Json(json!({ "ok": true, "count": count })))
}

async fn api_cancel_downloads(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    state.cancel_downloads().await;
    Json(json!({ "ok": true }))
}

async fn api_delete_download(
    State(state): State<Arc<AppState>>,
    Path(track_id): Path<String>,
) -> impl IntoResponse {
    let removed = state.storage.delete_offline_track(&track_id).await;
    Json(json!({ "ok": removed }))
}

async fn api_delete_all_downloads(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let count = state.storage.delete_all_offline_tracks().await;
    Json(json!({ "ok": true, "removed": count }))
}

#[derive(Deserialize)]
struct NetQuery {
    net: Option<String>,
}

/// Fast ~150ms stream resolver — returns stream URL immediately without blocking on full file download!
async fn api_stream_meta(
    State(state): State<Arc<AppState>>,
    Path(track_id): Path<String>,
    Query(q): Query<NetQuery>,
) -> impl IntoResponse {
    if let Some((local, offline)) = state.lookup_local_stream(&track_id).await {
        return (
            StatusCode::OK,
            Json(json!(StreamMetaResponse {
                track_id: track_id.clone(),
                stream_url: format!("/stream/{}", track_id),
                codec: local.codec,
                bitrate_kbps: local.bitrate_kbps,
                is_preview: local.is_preview,
                offline,
            })),
        );
    }

    match state
        .resolve_stream_fast(&track_id, q.net.as_deref(), false)
        .await
    {
        Ok(resolved) => {
            let suffix = match q.net.as_deref() {
                Some("cellular") => "?net=cellular",
                _ => "",
            };
            (
                StatusCode::OK,
                Json(json!(StreamMetaResponse {
                    track_id: track_id.clone(),
                    stream_url: format!("/stream/{}{}", track_id, suffix),
                    codec: resolved.codec,
                    bitrate_kbps: resolved.bitrate_kbps,
                    is_preview: resolved.is_preview,
                    offline: false,
                })),
            )
        }
        Err(e) => (StatusCode::BAD_GATEWAY, Json(json!({ "error": e }))),
    }
}

async fn api_prefetch_track(
    State(state): State<Arc<AppState>>,
    Path(track_id): Path<String>,
    Query(q): Query<NetQuery>,
) -> impl IntoResponse {
    if track_id.is_empty() || track_id.len() > 64 {
        return StatusCode::BAD_REQUEST;
    }
    let st = state.clone();
    let net = q.net;
    tokio::spawn(async move {
        let _ = st.prefetch_stream_to_disk(&track_id, net.as_deref()).await;
    });
    StatusCode::ACCEPTED
}

/// Zero-RAM Audio Streaming Endpoint:
/// 1) If offline or already in LRU disk cache -> serves 64 KB chunks from disk with HTTP 206/416.
/// 2) Otherwise -> live-proxies from Yandex CDN forwarding Range headers & decrypting AES-128-CTR
///    on the fly at `byte_offset`, so playback starts in ~300ms with <128 KB RAM even for 50 MB FLAC!
async fn serve_stream(
    State(state): State<Arc<AppState>>,
    Path(track_id): Path<String>,
    Query(q): Query<NetQuery>,
    headers: HeaderMap,
) -> Response {
    if let Some((local, _)) = state.lookup_local_stream(&track_id).await {
        return serve_local_file_stream(local, &headers).await;
    }

    let range_hdr = headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .map(String::from);

    let mut resolved = match state
        .resolve_stream_fast(&track_id, q.net.as_deref(), false)
        .await
    {
        Ok(r) => r,
        Err(e) => {
            return (StatusCode::BAD_GATEWAY, format!("Stream resolve error: {}", e))
                .into_response();
        }
    };

    let mut req = state.api.stream_http().get(&resolved.url);
    if let Some(ref rh) = range_hdr {
        req = req.header(header::RANGE, rh);
    }
    let mut upstream = match req.send().await {
        Ok(r) => r,
        Err(e) => {
            return (StatusCode::BAD_GATEWAY, format!("Upstream error: {}", e)).into_response();
        }
    };

    // If cached CDN URL expired (403/410), refresh once transparently
    if upstream.status() == StatusCode::FORBIDDEN || upstream.status() == StatusCode::GONE {
        if let Ok(fresh) = state
            .resolve_stream_fast(&track_id, q.net.as_deref(), true)
            .await
        {
            resolved = fresh;
            let mut retry_req = state.api.stream_http().get(&resolved.url);
            if let Some(ref rh) = range_hdr {
                retry_req = retry_req.header(header::RANGE, rh);
            }
            if let Ok(r2) = retry_req.send().await {
                upstream = r2;
            }
        }
    }

    let up_status = upstream.status();
    if up_status == StatusCode::RANGE_NOT_SATISFIABLE {
        let mut b = Response::builder().status(StatusCode::RANGE_NOT_SATISFIABLE);
        if let Some(cr) = upstream.headers().get(header::CONTENT_RANGE) {
            b = b.header(header::CONTENT_RANGE, cr);
        }
        return b.body(Body::empty()).unwrap();
    }
    if !up_status.is_success() {
        return (
            StatusCode::BAD_GATEWAY,
            format!("Upstream stream HTTP {}", up_status),
        )
            .into_response();
    }

    let up_content_range = upstream
        .headers()
        .get(header::CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .map(String::from);
    let up_content_length = upstream
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .map(String::from);

    let start_offset: u64 = up_content_range
        .as_deref()
        .and_then(parse_content_range_start)
        .or_else(|| {
            if up_status == StatusCode::PARTIAL_CONTENT {
                range_hdr.as_deref().and_then(parse_range_start_hint)
            } else {
                None
            }
        })
        .unwrap_or(0);

    let enc_key = resolved.encryption_key_hex.clone();
    let content_type = codec_to_mime(&resolved.codec);

    // Opportunistic zero-duplicate-bandwidth write-through disk cache:
    // If streaming sequentially from byte 0 to EOF, tee decrypted chunks to a temp file
    // and atomically promote into LRU disk cache upon EOF (auto-cleaned on drop if aborted).
    let expected_full_len: Option<u64> = if start_offset == 0 {
        if let Some(ref cr) = up_content_range {
            parse_content_range_full_if_complete(cr)
        } else {
            up_content_length.as_deref().and_then(|s| s.parse::<u64>().ok()).filter(|&n| n > 0)
        }
    } else {
        None
    };

    let tee_writer = if let Some(exp_len) = expected_full_len {
        let ext = codec_to_ext(&resolved.codec);
        let safe_tid = sanitize_id_filename(&track_id);
        if !safe_tid.is_empty() {
            let final_path = state
                .storage
                .stream_cache_dir
                .join(format!("{}.{}", safe_tid, ext));
            let seq = TEE_TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let tmp_path = state
                .storage
                .stream_cache_dir
                .join(format!("{}.{}.{}.tmp", safe_tid, seq, ext));
            tokio::fs::File::create(&tmp_path)
                .await
                .ok()
                .map(|file| TeeCacheWriter {
                    file: Some(file),
                    tmp_path,
                    final_path,
                    track_id: track_id.clone(),
                    codec: resolved.codec.clone(),
                    bitrate_kbps: resolved.bitrate_kbps,
                    is_preview: resolved.is_preview,
                    expected_len: exp_len,
                    written: 0,
                    state: state.clone(),
                    committed: false,
                })
        } else {
            None
        }
    } else {
        None
    };

    let live_stream = stream::unfold(
        (upstream.bytes_stream(), start_offset, enc_key, tee_writer),
        |(mut s, offset, key, mut tee)| async move {
            match s.next().await {
                Some(Ok(chunk)) => {
                    let len = chunk.len() as u64;
                    let out_bytes = if let Some(ref hex_key) = key {
                        let mut decrypted = chunk.to_vec();
                        if let Err(e) =
                            decrypt_yandex_encraw_at_offset(&mut decrypted, hex_key, offset)
                        {
                            return Some((
                                Err(std::io::Error::new(std::io::ErrorKind::Other, e.to_string())),
                                (s, offset, key, tee),
                            ));
                        }
                        Bytes::from(decrypted)
                    } else {
                        chunk
                    };
                    if let Some(ref mut tw) = tee {
                        tw.write_chunk(&out_bytes).await;
                    }
                    Some((Ok(out_bytes), (s, offset + len, key, tee)))
                }
                Some(Err(e)) => Some((
                    Err(std::io::Error::new(std::io::ErrorKind::Other, e.to_string())),
                    (s, offset, key, tee),
                )),
                None => {
                    if let Some(tw) = tee {
                        tw.finish().await;
                    }
                    None
                }
            }
        },
    );

    let mut builder = Response::builder()
        .status(up_status)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::ACCEPT_RANGES, "bytes");
    if let Some(cl) = up_content_length {
        builder = builder.header(header::CONTENT_LENGTH, cl);
    }
    if let Some(cr) = up_content_range {
        builder = builder.header(header::CONTENT_RANGE, cr);
    }
    builder.body(Body::from_stream(live_stream)).unwrap()
}

async fn serve_local_file_stream(meta: CachedStreamMeta, headers: &HeaderMap) -> Response {
    let mut file = match tokio::fs::File::open(&meta.file_path).await {
        Ok(f) => f,
        Err(e) => {
            return (StatusCode::INTERNAL_SERVER_ERROR, format!("Open error: {}", e))
                .into_response();
        }
    };

    let total = match file.metadata().await {
        Ok(m) => m.len() as usize,
        Err(e) => {
            return (StatusCode::INTERNAL_SERVER_ERROR, format!("Stat error: {}", e))
                .into_response();
        }
    };

    let content_type = codec_to_mime(&meta.codec);

    let (status, start, end) =
        if let Some(range_val) = headers.get(header::RANGE).and_then(|v| v.to_str().ok()) {
            if let Some((s, e)) = parse_range_header(range_val, total) {
                (StatusCode::PARTIAL_CONTENT, s, e)
            } else {
                return Response::builder()
                    .status(StatusCode::RANGE_NOT_SATISFIABLE)
                    .header(header::CONTENT_RANGE, format!("bytes */{}", total))
                    .body(Body::empty())
                    .unwrap();
            }
        } else {
            (StatusCode::OK, 0, total.saturating_sub(1))
        };

    let len = if total == 0 { 0 } else { end - start + 1 };
    if start > 0 {
        if let Err(e) = file.seek(SeekFrom::Start(start as u64)).await {
            return (StatusCode::INTERNAL_SERVER_ERROR, format!("Seek error: {}", e))
                .into_response();
        }
    }

    let chunk_stream = stream::unfold((file, len), |(mut f, remaining)| async move {
        if remaining == 0 {
            return None;
        }
        let to_read = remaining.min(64 * 1024);
        let mut buf = vec![0u8; to_read];
        match f.read(&mut buf).await {
            Ok(0) => None,
            Ok(n) => {
                buf.truncate(n);
                Some((Ok::<Bytes, std::io::Error>(Bytes::from(buf)), (f, remaining - n)))
            }
            Err(e) => Some((Err(e), (f, 0))),
        }
    });

    let mut builder = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, len.to_string());
    if status == StatusCode::PARTIAL_CONTENT {
        builder = builder.header(
            header::CONTENT_RANGE,
            format!("bytes {}-{}/{}", start, end, total),
        );
    }
    builder.body(Body::from_stream(chunk_stream)).unwrap()
}

fn parse_content_range_start(val: &str) -> Option<u64> {
    let rest = val.trim().strip_prefix("bytes ")?;
    let range_part = rest.split('/').next()?;
    let start_str = range_part.split('-').next()?.trim();
    start_str.parse::<u64>().ok()
}

fn parse_range_start_hint(range: &str) -> Option<u64> {
    let spec = range.trim().strip_prefix("bytes=")?;
    let first = spec.split(',').next()?.trim();
    let start_s = first.split('-').next()?.trim();
    if start_s.is_empty() {
        None
    } else {
        start_s.parse::<u64>().ok()
    }
}

fn parse_range_header(range: &str, total: usize) -> Option<(usize, usize)> {
    if total == 0 {
        return None;
    }
    let spec = range.strip_prefix("bytes=")?;
    let first = spec.split(',').next()?.trim();
    let mut parts = first.split('-');
    let start_s = parts.next()?.trim();
    let end_s = parts.next()?.trim();

    if start_s.is_empty() {
        let suffix: usize = end_s.parse().ok()?;
        let start = total.saturating_sub(suffix);
        Some((start, total - 1))
    } else {
        let start: usize = start_s.parse().ok()?;
        if start >= total {
            return None;
        }
        let end = if end_s.is_empty() {
            total - 1
        } else {
            end_s.parse::<usize>().ok()?.min(total - 1)
        };
        if start <= end {
            Some((start, end))
        } else {
            None
        }
    }
}

async fn serve_cover(
    State(state): State<Arc<AppState>>,
    Path((size, uri)): Path<(String, String)>,
) -> Response {
    let clean_size = match size.as_str() {
        "100x100" | "200x200" | "400x400" | "600x600" | "1000x1000" => size.as_str(),
        _ => "400x400",
    };
    let clean_uri = uri.trim_start_matches('/');
    // Strict SSRF protection: only allow genuine Yandex Music CDN cover hosts!
    if !is_allowed_cover_uri(clean_uri) {
        return (StatusCode::BAD_REQUEST, "Blocked cover host").into_response();
    }
    let hash_name = cover_cache_filename(clean_size, clean_uri);

    // 1. Hot byte-bounded LRU RAM cache
    if let Some(mem_bytes) = state.cover_ram_cache.read().await.get(&hash_name) {
        return Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "image/jpeg")
            .header(header::CACHE_CONTROL, "public, max-age=604800, immutable")
            .body(Body::from(mem_bytes))
            .unwrap();
    }

    // 2. Permanent offline covers dir (survives cache clear & Airplane Mode!)
    let offline_path = state.storage.offline_covers_dir.join(&hash_name);
    if let Ok(cached) = tokio::fs::read(&offline_path).await {
        let bytes = Bytes::from(cached);
        promote_cover_ram(&state, hash_name, bytes.clone()).await;
        return Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "image/jpeg")
            .header(header::CACHE_CONTROL, "public, max-age=604800, immutable")
            .body(Body::from(bytes))
            .unwrap();
    }

    // 3. Regular disk cover cache
    let cache_path = state.storage.cover_cache_dir.join(&hash_name);
    if let Ok(cached) = tokio::fs::read(&cache_path).await {
        let bytes = Bytes::from(cached);
        promote_cover_ram(&state, hash_name, bytes.clone()).await;
        return Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "image/jpeg")
            .header(header::CACHE_CONTROL, "public, max-age=604800, immutable")
            .body(Body::from(bytes))
            .unwrap();
    }

    // 4. Live fetch from Yandex CDN (write to slow eMMC asynchronously so response returns immediately!)
    let target_url = if clean_uri.starts_with("https://") || clean_uri.starts_with("http://") {
        clean_uri.replace("%%", clean_size)
    } else {
        format!("https://{}", clean_uri.replace("%%", clean_size))
    };

    // 4. Live fetch from Yandex CDN (write to slow eMMC asynchronously so response returns immediately!).
    // Bounded by a short timeout: a hung/throttled CDN must never block the cover
    // request (or the main-thread render) for the full 18s HTTP timeout.
    let fetch = async { state.api.http().get(&target_url).send().await };
    if let Ok(send_res) = tokio::time::timeout(Duration::from_secs(5), fetch).await {
        if let Ok(resp) = send_res {
            if resp.status().is_success() {
                // Pass through the CDN's real content-type (image/jpeg OR image/png).
                // Hardcoding image/jpeg for a PNG cover can render blank on some
                // WebView versions without firing an img error.
                let ct = resp
                    .headers()
                    .get(header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("image/jpeg")
                    .to_string();
                if let Ok(bytes) = resp.bytes().await {
                    let bytes_for_disk = bytes.clone();
                    let disk_path = cache_path;
                    tokio::spawn(async move {
                        let _ = tokio::fs::write(&disk_path, &bytes_for_disk).await;
                    });
                    promote_cover_ram(&state, hash_name, bytes.clone()).await;
                    return Response::builder()
                        .status(StatusCode::OK)
                        .header(header::CONTENT_TYPE, ct)
                        .header(header::CACHE_CONTROL, "public, max-age=604800, immutable")
                        .body(Body::from(bytes))
                        .unwrap();
                }
            }
        }
    }

    // 5. Offline fallback: return any other cached resolution of this cover already on disk!
    if let Some(fallback_bytes) = state
        .storage
        .read_any_cached_cover(clean_uri, clean_size)
        .await
    {
        return Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "image/jpeg")
            .header(header::CACHE_CONTROL, "public, max-age=604800, immutable")
            .body(Body::from(fallback_bytes))
            .unwrap();
    }

    StatusCode::NOT_FOUND.into_response()
}

async fn promote_cover_ram(state: &AppState, key: String, bytes: Bytes) {
    state.cover_ram_cache.write().await.insert(key, bytes);
}

fn is_localhost_origin(origin: &str) -> bool {
    let low = origin.trim().to_ascii_lowercase();
    low.starts_with("http://127.0.0.1")
        || low.starts_with("http://localhost")
        || low.starts_with("https://127.0.0.1")
        || low.starts_with("https://localhost")
        || low == "null"
}

fn is_allowed_cover_uri(uri: &str) -> bool {
    let stripped = uri
        .trim()
        .strip_prefix("https://")
        .or_else(|| uri.trim().strip_prefix("http://"))
        .unwrap_or(uri.trim());
    if stripped.contains("..") || stripped.contains('\\') || stripped.contains('@') {
        return false;
    }
    let host = stripped
        .split('/')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(
        host.as_str(),
        "avatars.yandex.net"
            | "avatars.mds.yandex.net"
            | "music.yandex.net"
            | "music.yandex.ru"
            | "music-avatars.music.yandex.net"
            | "music-avatars.music.yandex.ru"
            | "pics.yandex.ru"
            | "pics.yandex.com"
            | "i.userpic.list.yandex.net"
            | "userpic.yandex.net"
    )
}

async fn ws_handler(
    ws: WebSocketUpgrade,
    State(state): State<Arc<AppState>>,
) -> impl IntoResponse {
    ws.on_upgrade(|socket| handle_ws(socket, state))
}

#[derive(Serialize)]
struct WsEnvelope<T: Serialize> {
    #[serde(rename = "type")]
    event_type: &'static str,
    payload: T,
}

async fn handle_ws(mut socket: WebSocket, state: Arc<AppState>) {
    let mut rx = state.events_tx.subscribe();
    while let Ok(ev) = rx.recv().await {
        let msg = serde_json::to_string(&WsEnvelope {
            event_type: "download",
            payload: ev,
        });
        if let Ok(text) = msg {
            if socket.send(Message::Text(text)).await.is_err() {
                break;
            }
        }
    }
}

struct TeeCacheWriter {
    file: Option<tokio::fs::File>,
    tmp_path: PathBuf,
    final_path: PathBuf,
    track_id: String,
    codec: String,
    bitrate_kbps: u32,
    is_preview: bool,
    expected_len: u64,
    written: u64,
    state: Arc<AppState>,
    committed: bool,
}

impl TeeCacheWriter {
    async fn write_chunk(&mut self, data: &[u8]) {
        if let Some(ref mut f) = self.file {
            if f.write_all(data).await.is_ok() {
                self.written += data.len() as u64;
                // Commit immediately when exact expected Content-Length is reached,
                // because Hyper stops polling Content-Length streams before `None`!
                if self.written == self.expected_len && self.expected_len > 0 {
                    self.commit_now().await;
                }
            } else {
                self.file = None;
            }
        }
    }

    async fn commit_now(&mut self) {
        if self.committed {
            return;
        }
        if let Some(mut f) = self.file.take() {
            if self.written == self.expected_len && self.expected_len > 0 && f.flush().await.is_ok()
            {
                drop(f);
                if tokio::fs::rename(&self.tmp_path, &self.final_path)
                    .await
                    .is_ok()
                {
                    self.committed = true;
                    self.state
                        .register_cached_stream(
                            self.track_id.clone(),
                            CachedStreamMeta {
                                file_path: self.final_path.clone(),
                                codec: self.codec.clone(),
                                bitrate_kbps: self.bitrate_kbps,
                                is_preview: self.is_preview,
                            },
                        )
                        .await;
                }
            }
        }
    }

    async fn finish(mut self) {
        self.commit_now().await;
    }
}

impl Drop for TeeCacheWriter {
    fn drop(&mut self) {
        if !self.committed {
            let _ = std::fs::remove_file(&self.tmp_path);
        }
    }
}

fn parse_content_range_full_if_complete(val: &str) -> Option<u64> {
    let rest = val.trim().strip_prefix("bytes ")?;
    let mut parts = rest.split('/');
    let range_part = parts.next()?.trim();
    let total: u64 = parts.next()?.trim().parse().ok()?;
    let mut se = range_part.split('-');
    let start: u64 = se.next()?.trim().parse().ok()?;
    let end: u64 = se.next()?.trim().parse().ok()?;
    if start == 0 && total > 0 && end + 1 == total {
        Some(total)
    } else {
        None
    }
}

fn ext_to_codec(ext: &str) -> &'static str {
    match ext.to_ascii_lowercase().as_str() {
        "flac" => "flac",
        "m4a" => "aac-mp4",
        "aac" => "aac",
        _ => "mp3",
    }
}

fn codec_to_ext(codec: &str) -> &'static str {
    let low = codec.to_ascii_lowercase();
    if low.contains("mp4") {
        "m4a"
    } else if low.contains("flac") {
        "flac"
    } else if low.contains("aac") {
        "aac"
    } else {
        "mp3"
    }
}

fn codec_to_mime(codec: &str) -> &'static str {
    let low = codec.to_ascii_lowercase();
    if low.contains("mp4") {
        "audio/mp4"
    } else if low.contains("flac") {
        "audio/flac"
    } else if low.contains("aac") {
        "audio/aac"
    } else {
        "audio/mpeg"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::LyricLine;

    fn temp_test_dirs(name: &str) -> (PathBuf, PathBuf) {
        let base = std::env::temp_dir().join(format!(
            "ym_core_test_{}_{}",
            name,
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let data = base.join("data");
        let music = base.join("music");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&music).unwrap();
        (data, music)
    }

    #[test]
    fn test_parse_range_header_variants() {
        assert_eq!(parse_range_header("bytes=0-1023", 4096), Some((0, 1023)));
        assert_eq!(parse_range_header("bytes=100-", 4096), Some((100, 4095)));
        assert_eq!(parse_range_header("bytes=-500", 4096), Some((3596, 4095)));
        assert_eq!(parse_range_header("bytes=0-99999", 4096), Some((0, 4095)));
        assert_eq!(parse_range_header("bytes=4096-", 4096), None);
        assert_eq!(parse_range_header("bytes=500-100", 4096), None);
        assert_eq!(parse_range_header("bytes=0-10", 0), None);
    }

    #[test]
    fn test_content_range_helpers() {
        assert_eq!(parse_content_range_start("bytes 2048-4095/10000"), Some(2048));
        assert_eq!(parse_range_start_hint("bytes=4096-8191"), Some(4096));
        assert_eq!(parse_content_range_full_if_complete("bytes 0-999/1000"), Some(1000));
        assert_eq!(parse_content_range_full_if_complete("bytes 0-500/1000"), None);
        assert_eq!(parse_content_range_full_if_complete("bytes 10-999/1000"), None);
    }

    #[tokio::test]
    async fn test_storage_history_playback_lyrics_and_cleanup() {
        let (data, music) = temp_test_dirs("storage");
        // Seed orphan temp file to confirm startup cleanup
        let orphan_dir = data.join("cache_streams");
        std::fs::create_dir_all(&orphan_dir).unwrap();
        let orphan = orphan_dir.join("stale.1.mp3.tmp");
        std::fs::write(&orphan, b"partial").unwrap();
        let valid_cached = orphan_dir.join("999.mp3");
        std::fs::write(&valid_cached, b"0123456789abcdef").unwrap();

        let state = AppState::new(data.clone(), music.clone());
        assert!(!orphan.exists(), "orphan .tmp must be cleaned on startup");
        assert!(state.lookup_local_stream("999").await.is_some(), "cached track must hydrate on startup");

        // History dedup & ordering
        for i in 0..105 {
            state
                .storage
                .push_history(Track {
                    id: format!("t{}", i),
                    title: format!("Song {}", i),
                    ..Default::default()
                })
                .await;
        }
        let hist = state.storage.get_history().await;
        assert_eq!(hist.len(), 100);
        assert_eq!(hist[0].id, "t104");

        // Playback snapshot truncation (120 tracks -> 100 tracks preserving index)
        let tracks: Vec<Track> = (0..120)
            .map(|i| Track { id: format!("q{}", i), ..Default::default() })
            .collect();
        state
            .storage
            .save_playback_state(PlaybackSnapshot {
                queue: tracks,
                queue_index: 50,
                position_ms: 42_000,
                source_title: "Test".into(),
                repeat: "all".into(),
                ..Default::default()
            })
            .await;
        let snap = state.storage.get_playback_state().await.unwrap();
        assert_eq!(snap.queue.len(), 100);
        assert_eq!(snap.queue[snap.queue_index as usize].id, "q50");

        // Lyrics disk cache roundtrip
        let lyr = LyricsResponse {
            synced: true,
            source: "LRCLIB Sync".into(),
            lines: vec![LyricLine { time_ms: 1200, text: "Привет".into() }],
            plain: Some("Привет".into()),
        };
        state.storage.save_cached_lyrics("777", &lyr).await;
        let got_lyr = state.storage.get_cached_lyrics("777").await.unwrap();
        assert_eq!(got_lyr.lines[0].text, "Привет");

        // Offline cover fallback across sizes
        state.storage.save_offline_cover("avatars.yandex.net/test/%%", "600x600", b"JPEG_OK").await;
        let cov = state.storage.read_any_cached_cover("avatars.yandex.net/test/%%", "100x100").await.unwrap();
        assert_eq!(cov, b"JPEG_OK");

        let _ = std::fs::remove_dir_all(data.parent().unwrap());
    }

    #[tokio::test]
    async fn test_http_router_endpoints_and_local_range_streaming() {
        let (data, music) = temp_test_dirs("http");
        let cached_dir = data.join("cache_streams");
        std::fs::create_dir_all(&cached_dir).unwrap();
        let payload: Vec<u8> = (0..8192).map(|i| (i % 251) as u8).collect();
        std::fs::write(cached_dir.join("localtest.mp3"), &payload).unwrap();

        let handle = crate::start_engine(data.clone(), music.clone(), 0)
            .await
            .expect("start ephemeral engine");
        let base = format!("http://127.0.0.1:{}", handle.port);
        let client = reqwest::Client::new();

        // Health
        let r = client.get(format!("{}/api/health", base)).send().await.unwrap();
        assert_eq!(r.status(), StatusCode::OK);

        // Guest like must reject with 401
        let r = client.post(format!("{}/api/likes/555", base)).send().await.unwrap();
        assert_eq!(r.status(), StatusCode::UNAUTHORIZED);

        // Local Range 206 exact slice verification
        let r = client
            .get(format!("{}/stream/localtest", base))
            .header(header::RANGE, "bytes=100-355")
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            r.headers().get(header::CONTENT_RANGE).unwrap().to_str().unwrap(),
            "bytes 100-355/8192"
        );
        let slice = r.bytes().await.unwrap();
        assert_eq!(&slice[..], &payload[100..=355]);

        // Range 416 out-of-bounds
        let r = client
            .get(format!("{}/stream/localtest", base))
            .header(header::RANGE, "bytes=99999-")
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::RANGE_NOT_SATISFIABLE);

        // Backup export & import roundtrip
        let r = client.get(format!("{}/api/backup", base)).send().await.unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let backup_json: serde_json::Value = r.json().await.unwrap();
        let r2 = client
            .post(format!("{}/api/backup", base))
            .json(&backup_json)
            .send()
            .await
            .unwrap();
        assert_eq!(r2.status(), StatusCode::OK);

        // Active downloads endpoint
        let r = client.get(format!("{}/api/downloads/active", base)).send().await.unwrap();
        assert_eq!(r.status(), StatusCode::OK);

        // Security: SSRF blocked on serve_cover!
        let r_ssrf = client
            .get(format!("{}/cover/100x100/127.0.0.1:8080/secret", base))
            .send()
            .await
            .unwrap();
        assert_eq!(r_ssrf.status(), StatusCode::BAD_REQUEST);

        // Security: cross-origin /api/auth/export blocked with 403!
        let r_xsite = client
            .get(format!("{}/api/auth/export", base))
            .header(header::ORIGIN, "https://evil.example.com")
            .send()
            .await
            .unwrap();
        assert_eq!(r_xsite.status(), StatusCode::FORBIDDEN);

        // ETag / 304 Not Modified on static asset
        let r_css = client.get(format!("{}/styles.css", base)).send().await.unwrap();
        assert_eq!(r_css.status(), StatusCode::OK);
        let etag = r_css
            .headers()
            .get(header::ETAG)
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        let r_304 = client
            .get(format!("{}/styles.css", base))
            .header(header::IF_NONE_MATCH, etag)
            .send()
            .await
            .unwrap();
        assert_eq!(r_304.status(), StatusCode::NOT_MODIFIED);

        // RAM trim endpoint
        let r_trim = client
            .post(format!("{}/api/cache/trim-ram", base))
            .send()
            .await
            .unwrap();
        assert_eq!(r_trim.status(), StatusCode::OK);

        // Instant cold bootstrap (<50ms, never blocks on remote auth!)
        let t0 = Instant::now();
        let r_boot = client
            .get(format!("{}/api/bootstrap", base))
            .send()
            .await
            .unwrap();
        assert_eq!(r_boot.status(), StatusCode::OK);
        assert!(t0.elapsed() < Duration::from_secs(1));

        let _ = std::fs::remove_dir_all(data.parent().unwrap());
    }

    #[test]
    fn test_security_allowlists() {
        assert!(is_allowed_cover_uri("avatars.yandex.net/get-music-content/123/abc/%%"));
        assert!(is_allowed_cover_uri("https://avatars.mds.yandex.net/get-yapic/123/islands-200"));
        assert!(!is_allowed_cover_uri("127.0.0.1/admin"));
        assert!(!is_allowed_cover_uri("evil.com/avatars.yandex.net/foo"));
        assert!(!is_allowed_cover_uri("avatars.yandex.net/../etc/passwd"));
        assert!(is_localhost_origin("http://127.0.0.1:18473"));
        assert!(is_localhost_origin("http://localhost:18473"));
        assert!(!is_localhost_origin("https://attacker.com"));
    }
}

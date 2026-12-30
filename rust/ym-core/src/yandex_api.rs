use crate::crypto::{sign_yandex_file_info, sign_yandex_legacy_download, sign_yandex_lyrics};
use crate::models::{
    AccountInfo, Album, AlbumDetail, Artist, ArtistDetail, AudioQuality, DeviceCodeSession,
    LyricLine, LyricsResponse, Playlist, ResolvedStream, SearchResults, Track, VibeBatch,
};
use crate::storage::normalize_oauth_token;
use chrono::Utc;
use reqwest::{header, Client};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::time::Duration;
use thiserror::Error;
use tokio::sync::RwLock;

const API_BASE: &str = "https://api.music.yandex.net";
const CLIENT_HEADER: &str = "YandexMusicDesktopAppWindows/5.86.0";
const DESKTOP_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
    (KHTML, like Gecko) YandexMusic/5.86.0 Chrome/126.0.0.0 Electron/31.0.0 Safari/537.36";
const VIBE_FROM: &str = "web-home-rup_main-radio-personal";

/// Official Yandex Music Desktop (YandexMusicMod-XLam / OpenStation) OAuth client ID.
pub const OAUTH_DESKTOP_CLIENT_ID: &str = "97fe03033fa34407ac9bcf91d5afed5b";
pub const OAUTH_REDIRECT_PREFIX: &str = "music-application://desktop/oauth";
pub const OAUTH_AUTHORIZE_URL: &str = "https://oauth.yandex.ru/authorize?response_type=token&display=popup\
    &scope=music%3Acontent&scope=music%3Aread&scope=music%3Awrite\
    &client_id=97fe03033fa34407ac9bcf91d5afed5b\
    &redirect_uri=music-application%3A%2F%2Fdesktop%2Foauth\
    &origin=music_desktop&language=ru";

/// OpenStation Device Code OAuth client credentials (`https://ya.ru/device`).
pub const OAUTH_DEVICE_CLIENT_ID: &str = "23cabbbdc6cd418abb4b39c32c41195d";
pub const OAUTH_DEVICE_CLIENT_SECRET: &str = "53bc75238f0c4d08a118e51fe9203300";

const ALL_CODECS: &[&str] = &[
    "flac",
    "aac",
    "he-aac",
    "mp3",
    "flac-mp4",
    "aac-mp4",
    "he-aac-mp4",
];
const STANDARD_CODECS: &[&str] = &["mp3", "aac", "aac-mp4", "he-aac"];

#[derive(Debug, Error)]
pub enum ApiError {
    #[error("Network error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("API status {0}: {1}")]
    Status(u16, String),
    #[error("Parse error: {0}")]
    Parse(String),
    #[error("Authentication required")]
    AuthRequired,
}

impl ApiError {
    pub fn is_auth_rejected(&self) -> bool {
        matches!(self, ApiError::Status(401 | 403, _) | ApiError::AuthRequired)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DevicePollResult {
    Pending,
    SlowDown,
    Expired(String),
    Denied(String),
    Error {
        reason: String,
        status: u16,
        message: String,
    },
    Authorized(String),
}

pub struct YandexMusicClient {
    http: Client,
    stream_http: Client,
    clean_cover_cache: RwLock<HashMap<String, String>>,
}

impl YandexMusicClient {
    pub fn new() -> Self {
        let http = Client::builder()
            .timeout(Duration::from_secs(18))
            .connect_timeout(Duration::from_secs(8))
            .tcp_nodelay(true)
            .pool_max_idle_per_host(6)
            .pool_idle_timeout(Duration::from_secs(30))
            .user_agent(DESKTOP_USER_AGENT)
            .build()
            .expect("Failed to construct reqwest API client");
        // Separate streaming/download client with NO total request timeout (only connect + read),
        // so 50 MB FLAC tracks on 3G/4G never abort mid-download at 20s!
        let stream_http = Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(20))
            .tcp_nodelay(true)
            .pool_max_idle_per_host(4)
            .pool_idle_timeout(Duration::from_secs(30))
            .user_agent(DESKTOP_USER_AGENT)
            .build()
            .expect("Failed to construct reqwest streaming client");
        Self {
            http,
            stream_http,
            clean_cover_cache: RwLock::new(HashMap::new()),
        }
    }

    pub fn http(&self) -> &Client {
        &self.http
    }

    pub fn stream_http(&self) -> &Client {
        &self.stream_http
    }

    fn build_headers(&self, token: Option<&str>) -> header::HeaderMap {
        let mut h = header::HeaderMap::new();
        h.insert(header::ACCEPT, "application/json".parse().unwrap());
        h.insert("X-Yandex-Music-Client", CLIENT_HEADER.parse().unwrap());
        h.insert("X-Yandex-Music-Frontend", "new".parse().unwrap());
        h.insert(
            "X-Yandex-Music-Without-Invocation-Info",
            "1".parse().unwrap(),
        );
        h.insert("Accept-Language", "ru".parse().unwrap());
        if let Some(tok) = token {
            let clean = normalize_oauth_token(tok);
            if !clean.is_empty() {
                if let Ok(val) = format!("OAuth {}", clean).parse() {
                    h.insert(header::AUTHORIZATION, val);
                }
            }
        }
        h
    }

    async fn get_json(&self, path: &str, token: Option<&str>) -> Result<Value, ApiError> {
        let url = if path.starts_with("http") {
            path.to_string()
        } else {
            format!("{}{}", API_BASE, path)
        };
        let mut last_err: Option<ApiError> = None;
        for attempt in 0..2 {
            let send_res = self
                .http
                .get(&url)
                .headers(self.build_headers(token))
                .send()
                .await;
            let resp = match send_res {
                Ok(r) => r,
                Err(e) => {
                    last_err = Some(ApiError::Http(e));
                    if attempt == 0 {
                        tokio::time::sleep(Duration::from_millis(250)).await;
                        continue;
                    }
                    break;
                }
            };
            let status = resp.status();
            let text = match resp.text().await {
                Ok(t) => t,
                Err(e) => {
                    last_err = Some(ApiError::Http(e));
                    if attempt == 0 {
                        tokio::time::sleep(Duration::from_millis(250)).await;
                        continue;
                    }
                    break;
                }
            };
            if status.is_server_error() && attempt == 0 {
                last_err = Some(ApiError::Status(
                    status.as_u16(),
                    text.chars().take(240).collect(),
                ));
                tokio::time::sleep(Duration::from_millis(250)).await;
                continue;
            }
            if !status.is_success() {
                return Err(ApiError::Status(
                    status.as_u16(),
                    text.chars().take(240).collect(),
                ));
            }
            let val: Value =
                serde_json::from_str(&text).map_err(|e| ApiError::Parse(e.to_string()))?;
            return Ok(unwrap_result(val));
        }
        Err(last_err.unwrap_or_else(|| ApiError::Parse("Request failed".into())))
    }

    async fn post_form(
        &self,
        path: &str,
        form: &[(&str, &str)],
        token: Option<&str>,
    ) -> Result<Value, ApiError> {
        let url = format!("{}{}", API_BASE, path);
        let resp = self
            .http
            .post(&url)
            .headers(self.build_headers(token))
            .form(form)
            .send()
            .await?;
        let status = resp.status();
        let text = resp.text().await?;
        if !status.is_success() {
            return Err(ApiError::Status(
                status.as_u16(),
                text.chars().take(240).collect(),
            ));
        }
        let val: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        Ok(unwrap_result(val))
    }

    async fn post_json(
        &self,
        path: &str,
        body: &Value,
        token: Option<&str>,
    ) -> Result<Value, ApiError> {
        let url = format!("{}{}", API_BASE, path);
        let resp = self
            .http
            .post(&url)
            .headers(self.build_headers(token))
            .json(body)
            .send()
            .await?;
        let status = resp.status();
        let text = resp.text().await?;
        if !status.is_success() {
            return Err(ApiError::Status(
                status.as_u16(),
                text.chars().take(240).collect(),
            ));
        }
        let val: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        Ok(unwrap_result(val))
    }

    // =========================================================================
    // OpenStation Device Code OAuth (`https://ya.ru/device`)
    // =========================================================================

    pub async fn request_device_code(&self) -> Result<DeviceCodeSession, (u16, &'static str, String)> {
        let body = format!(
            "client_id={}&scope={}",
            urlencoding::encode(OAUTH_DEVICE_CLIENT_ID),
            urlencoding::encode("music:content music:read music:write")
        );
        let resp = self
            .http
            .post("https://oauth.yandex.ru/device/code")
            .timeout(Duration::from_secs(12))
            .header(
                header::CONTENT_TYPE,
                "application/x-www-form-urlencoded; charset=UTF-8",
            )
            .header(header::ACCEPT, "application/json")
            .body(body)
            .send()
            .await
            .map_err(|_| {
                (
                    502,
                    "network",
                    "Не удалось связаться с Яндексом. Проверьте подключение к интернету.".to_string(),
                )
            })?;

        let status = resp.status().as_u16();
        let raw = resp.text().await.unwrap_or_default();
        if status == 429 {
            return Err((
                429,
                "rate_limit",
                "Слишком много запросов. Попробуйте через минуту.".to_string(),
            ));
        }
        if !(200..300).contains(&status) {
            return Err((
                502,
                "provider",
                "Яндекс не выдал код входа. Попробуйте ещё раз.".to_string(),
            ));
        }
        parse_device_code_json(&raw).ok_or_else(|| {
            (
                502,
                "provider",
                "Яндекс прислал неполный код. Запросите новый.".to_string(),
            )
        })
    }

    pub async fn poll_device_token(&self, device_code: &str) -> DevicePollResult {
        if device_code.is_empty() || device_code.len() > 1024 {
            return DevicePollResult::Error {
                reason: "invalid_code".to_string(),
                status: 400,
                message: "Запросите новый код входа.".to_string(),
            };
        }
        // Preserve opaque device_code characters like "+", "/" and "=" via percent-encoding.
        let body = format!(
            "grant_type=device_code&code={}&client_id={}&client_secret={}",
            urlencoding::encode(device_code),
            urlencoding::encode(OAUTH_DEVICE_CLIENT_ID),
            urlencoding::encode(OAUTH_DEVICE_CLIENT_SECRET),
        );
        let resp = match self
            .http
            .post("https://oauth.yandex.ru/token")
            .timeout(Duration::from_secs(12))
            .header(
                header::CONTENT_TYPE,
                "application/x-www-form-urlencoded; charset=UTF-8",
            )
            .header(header::ACCEPT, "application/json")
            .body(body)
            .send()
            .await
        {
            Ok(r) => r,
            Err(_) => {
                return DevicePollResult::Error {
                    reason: "network".to_string(),
                    status: 502,
                    message: "Нет связи с Яндексом. Проверьте подключение к интернету.".to_string(),
                };
            }
        };
        let status = resp.status().as_u16();
        let raw = resp.text().await.unwrap_or_default();
        classify_device_token_response(status, &raw)
    }

    // =========================================================================
    // Account Verification (OpenStation `YandexAccountSync` + XLam `/account/about`)
    // =========================================================================

    /// Strictly verifies a Yandex OAuth token against `/account/about` (and enriches from `/account/status`).
    /// Distinguishes 401/403 rejection from transient network errors.
    pub async fn verify_account(&self, raw_token: &str) -> Result<AccountInfo, ApiError> {
        let tok = normalize_oauth_token(raw_token);
        if tok.is_empty() {
            return Err(ApiError::AuthRequired);
        }

        // Primary check: `/account/about` (used by both YandexMusicMod-XLam and OpenStation)
        let about_res = self.get_json("/account/about", Some(&tok)).await;
        let mut account = match about_res {
            Ok(val) => parse_account_json(&val),
            Err(e) if e.is_auth_rejected() => return Err(e),
            Err(first_err) => {
                // Fallback to `/account/status` if `/account/about` failed transiently
                let status_val = self
                    .get_json("/account/status", Some(&tok))
                    .await
                    .map_err(|e2| {
                        if e2.is_auth_rejected() {
                            e2
                        } else {
                            first_err
                        }
                    })?;
                parse_account_json(&status_val)
            }
        };

        // Enrich with `/account/status` for displayName, defaultEmail, plus.hasPlus
        if let Ok(status_val) = self.get_json("/account/status", Some(&tok)).await {
            let enriched = parse_account_json(&status_val);
            if account.uid.is_none() {
                account.uid = enriched.uid;
            }
            if account.login.is_none() {
                account.login = enriched.login;
            }
            if enriched.display_name.is_some() {
                account.display_name = enriched.display_name;
            }
            if enriched.email.is_some() {
                account.email = enriched.email;
            }
            if enriched.has_plus {
                account.has_plus = true;
            }
            if enriched.avatar_url.is_some() {
                account.avatar_url = enriched.avatar_url;
            }
        }

        if account.uid.is_some() {
            account.authenticated = true;
            Ok(account)
        } else {
            Err(ApiError::Status(
                401,
                "Не удалось подтвердить вход в Звуколёт".to_string(),
            ))
        }
    }

    pub async fn account_info(&self, token: Option<&str>) -> AccountInfo {
        let Some(tok) = token else {
            return AccountInfo::default();
        };
        self.verify_account(tok).await.unwrap_or_default()
    }

    // =========================================================================
    // XLam Clean Cover Restoration (strips Yandex's non-Plus promotional covers)
    // =========================================================================

    pub async fn restore_clean_covers(&self, tracks: &mut [Track]) {
        if tracks.is_empty() {
            return;
        }
        let mut missing_ids: Vec<String> = Vec::new();
        {
            let cache = self.clean_cover_cache.read().await;
            let mut seen = HashSet::new();
            for tr in tracks.iter_mut() {
                let clean_id = clean_track_id(&tr.id);
                if clean_id.is_empty() {
                    continue;
                }
                if let Some(clean_cover) = cache.get(clean_id) {
                    if !clean_cover.is_empty() {
                        tr.cover_uri = Some(clean_cover.clone());
                    }
                } else if seen.insert(clean_id.to_string()) {
                    missing_ids.push(clean_id.to_string());
                }
            }
        }

        if missing_ids.is_empty() {
            return;
        }

        let mut fetched: HashMap<String, String> = HashMap::new();
        for chunk in missing_ids.chunks(60) {
            let joined = chunk.join(",");
            let path = format!(
                "/tracks?trackIds={}&removeDuplicates=false&withProgress=true",
                urlencoding::encode(&joined)
            );
            // Request WITHOUT Authorization header (exact YandexMusicMod-XLam technique).
            // Bounded by a short timeout so a slow/throttled endpoint can never block
            // list rendering (this runs synchronously before every list is returned).
            let fut = self.get_json(&path, None);
            let val = match tokio::time::timeout(Duration::from_secs(4), fut).await {
                Ok(Ok(v)) => v,
                _ => continue,
            };
            if let Some(arr) = val.as_array() {
                for item in arr {
                    if let Some(id) = item.get("id").and_then(value_as_id) {
                        let clean_id = clean_track_id(&id).to_string();
                        let cover = item
                            .get("coverUri")
                            .or_else(|| item.get("ogImage"))
                            .or_else(|| item.pointer("/albums/0/coverUri"))
                            .and_then(|v| v.as_str())
                            .map(String::from);
                        if let Some(c) = cover {
                            if !c.is_empty() {
                                fetched.insert(clean_id, c);
                            }
                        }
                    }
                }
            }
        }

        if fetched.is_empty() {
            return;
        }

        {
            let mut cache = self.clean_cover_cache.write().await;
            if cache.len() > 2500 {
                cache.clear();
            }
            for (k, v) in &fetched {
                cache.insert(k.clone(), v.clone());
            }
        }

        for tr in tracks.iter_mut() {
            let clean_id = clean_track_id(&tr.id);
            if let Some(clean_cover) = fetched.get(clean_id) {
                tr.cover_uri = Some(clean_cover.clone());
            }
        }
    }

    // =========================================================================
    // Discovery, Chart, New Releases, Personal Playlists
    // =========================================================================

    pub async fn get_chart(
        &self,
        token: Option<&str>,
        liked_ids: &HashSet<String>,
        offline_ids: &HashSet<String>,
    ) -> Result<(String, Vec<Track>), ApiError> {
        let val = self.get_json("/landing3/chart", token).await?;
        let chart = val.get("chart").unwrap_or(&val);
        let title = chart
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or("Чарт Звуколёта")
            .to_string();
        let mut tracks = Vec::new();
        if let Some(arr) = chart.get("tracks").and_then(|v| v.as_array()) {
            for (idx, item) in arr.iter().take(50).enumerate() {
                let tr_val = item.get("track").unwrap_or(item);
                if let Some(mut tr) = parse_track(tr_val) {
                    if is_promo_ban_track(&tr) || !tr.available {
                        continue;
                    }
                    tr.chart_position = item
                        .pointer("/chart/position")
                        .and_then(|v| v.as_u64())
                        .map(|n| n as u32)
                        .or(Some((idx + 1) as u32));
                    tr.chart_progress = item
                        .pointer("/chart/progress")
                        .and_then(|v| v.as_str())
                        .map(String::from);
                    tr.liked = liked_ids.contains(&tr.id);
                    tr.offline = offline_ids.contains(&tr.id);
                    tracks.push(tr);
                }
            }
        }
        Ok((title, tracks))
    }

    pub async fn get_new_releases(
        &self,
        token: Option<&str>,
        limit: usize,
    ) -> Result<Vec<Album>, ApiError> {
        let val = self.get_json("/landing3/new-releases", token).await?;
        let ids: Vec<String> = val
            .get("newReleases")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .take(limit.clamp(1, 50))
                    .filter_map(|v| value_as_id(v))
                    .collect()
            })
            .unwrap_or_default();
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let joined = ids.join(",");
        let albums_val = self
            .post_form("/albums", &[("album-ids", joined.as_str())], token)
            .await?;
        let mut out = Vec::new();
        if let Some(arr) = albums_val.as_array() {
            for a in arr {
                if let Some(alb) = parse_album(a) {
                    out.push(alb);
                }
            }
        }
        Ok(out)
    }

    pub async fn get_personal_playlists(
        &self,
        token: Option<&str>,
    ) -> Result<Vec<Playlist>, ApiError> {
        let Some(tok) = token else {
            return Ok(Vec::new());
        };
        let val = self
            .get_json("/landing3?blocks=personalplaylists", Some(tok))
            .await?;
        let mut playlists = Vec::new();
        if let Some(blocks) = val.get("blocks").and_then(|v| v.as_array()) {
            for block in blocks {
                if let Some(entities) = block.get("entities").and_then(|v| v.as_array()) {
                    for ent in entities {
                        let data = ent.get("data").and_then(|d| d.get("data")).unwrap_or(ent);
                        if let Some(pl) = parse_playlist(data) {
                            if !pl.title.is_empty() {
                                playlists.push(pl);
                            }
                        }
                    }
                }
            }
        }
        Ok(playlists)
    }

    // =========================================================================
    // «Моя волна» — Modern Rotor Session v2 (OpenStation & YandexMusicMod-XLam)
    // =========================================================================

    pub async fn get_my_vibe(
        &self,
        token: Option<&str>,
        mood: &str,
        energy: &str,
        diversity: &str,
        language: &str,
        activity: &str,
        seed_override: Option<&str>,
        session_id: Option<&str>,
        queue_last_id: Option<&str>,
        liked_ids: &HashSet<String>,
        offline_ids: &HashSet<String>,
    ) -> Result<VibeBatch, ApiError> {
        let primary_seed = seed_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("user:onyourwave");

        if let Some(tok) = token.filter(|t| !t.is_empty()) {
            let queue_vec: Vec<String> = queue_last_id
                .filter(|q| !q.trim().is_empty())
                .map(|q| {
                    q.split(',')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect()
                })
                .unwrap_or_default();

            // 1) Refill existing Rotor Session v2 if we already have a session_id
            if let Some(sid) = session_id.filter(|s| !s.trim().is_empty()) {
                let body = serde_json::json!({ "queue": queue_vec });
                let path = format!("/rotor/session/{}/tracks", urlencoding::encode(sid));
                if let Ok(val) = self.post_json(&path, &body, Some(tok)).await {
                    let (batch_id, tracks, promo_ban) =
                        parse_rotor_sequence(&val, liked_ids, offline_ids);
                    if promo_ban || !tracks.is_empty() {
                        return Ok(VibeBatch {
                            session_id: Some(sid.to_string()),
                            batch_id,
                            tracks,
                            promo_ban,
                        });
                    }
                }
            }

            // 2) Start a fresh Rotor Session v2 (`POST /rotor/session/new`) — OpenStation & XLam protocol
            let mut seeds: Vec<String> = vec![primary_seed.to_string()];
            if primary_seed == "user:onyourwave" {
                if mood != "all" && !mood.is_empty() {
                    seeds.push(format!("moodEnergy:{}", mood));
                } else if energy != "all" && !energy.is_empty() {
                    seeds.push(format!("moodEnergy:{}", energy));
                }
                if diversity != "default" && !diversity.is_empty() {
                    seeds.push(format!("diversity:{}", diversity));
                }
                if language != "all" && !language.is_empty() {
                    seeds.push(format!("language:{}", language));
                }
                if activity != "all" && !activity.is_empty() {
                    seeds.push(format!("activity:{}", activity));
                }
            }

            let new_body = serde_json::json!({
                "seeds": seeds,
                "queue": queue_vec,
                "includeTracksInResponse": true,
                "includeWaveModel": true,
                "allowExplicit": true,
                "interactive": true,
            });
            if let Ok(val) = self
                .post_json("/rotor/session/new", &new_body, Some(tok))
                .await
            {
                let radio_sid = val
                    .get("radioSessionId")
                    .and_then(|v| v.as_str())
                    .map(String::from);
                let (batch_id, tracks, promo_ban) =
                    parse_rotor_sequence(&val, liked_ids, offline_ids);
                if promo_ban {
                    return Ok(VibeBatch {
                        session_id: radio_sid,
                        batch_id,
                        tracks: Vec::new(),
                        promo_ban: true,
                    });
                }
                if !tracks.is_empty() {
                    if let Some(ref sid) = radio_sid {
                        let _ = self
                            .send_vibe_feedback(Some(tok), Some(sid), None, "radioStarted", None, 0.0)
                            .await;
                    }
                    return Ok(VibeBatch {
                        session_id: radio_sid,
                        batch_id,
                        tracks,
                        promo_ban: false,
                    });
                }
            }

            // 3) Legacy Rotor station fallback
            let station_enc = urlencoding::encode(primary_seed);
            if primary_seed == "user:onyourwave"
                && (mood != "all" || energy != "all" || diversity != "default" || language != "all")
            {
                let mut body = serde_json::Map::new();
                if mood != "all" && !mood.is_empty() {
                    body.insert("moodEnergy".to_string(), Value::String(mood.to_string()));
                } else if energy != "all" && !energy.is_empty() {
                    body.insert("moodEnergy".to_string(), Value::String(energy.to_string()));
                }
                if diversity != "default" && !diversity.is_empty() {
                    body.insert(
                        "diversity".to_string(),
                        Value::String(diversity.to_string()),
                    );
                }
                if language != "all" && !language.is_empty() {
                    body.insert("language".to_string(), Value::String(language.to_string()));
                }
                if !body.is_empty() {
                    let _ = self
                        .post_json(
                            "/rotor/station/user:onyourwave/settings2",
                            &Value::Object(body),
                            Some(tok),
                        )
                        .await;
                }
            }

            let path = match queue_last_id.filter(|q| !q.is_empty()) {
                Some(q) => format!(
                    "/rotor/station/{}/tracks?settings2=true&queue={}",
                    station_enc,
                    urlencoding::encode(q)
                ),
                None => format!("/rotor/station/{}/tracks?settings2=true", station_enc),
            };
            if let Ok(val) = self.get_json(&path, Some(tok)).await {
                let (batch_id, tracks, promo_ban) =
                    parse_rotor_sequence(&val, liked_ids, offline_ids);
                if promo_ban || !tracks.is_empty() {
                    return Ok(VibeBatch {
                        session_id: None,
                        batch_id,
                        tracks,
                        promo_ban,
                    });
                }
            }
        }

        // Guest fallback: energetic selection from live Yandex chart
        let (_, mut chart_tracks) = self.get_chart(token, liked_ids, offline_ids).await?;
        let offset = (Utc::now().timestamp() as usize) % chart_tracks.len().max(1);
        chart_tracks.rotate_left(offset);
        chart_tracks.truncate(15);
        Ok(VibeBatch {
            session_id: None,
            batch_id: None,
            tracks: chart_tracks,
            promo_ban: false,
        })
    }

    pub async fn get_genre_tracks(
        &self,
        token: Option<&str>,
        genre_tag: &str,
        fallback_query: &str,
        liked_ids: &HashSet<String>,
        offline_ids: &HashSet<String>,
    ) -> Result<Vec<Track>, ApiError> {
        let seed = format!("genre:{}", genre_tag.trim());
        // 1) Try Rotor genre station directly (works authenticated and often works publicly too)
        if let Ok(batch) = self
            .get_my_vibe(
                token,
                "all",
                "all",
                "default",
                "all",
                "all",
                Some(&seed),
                None,
                None,
                liked_ids,
                offline_ids,
            )
            .await
        {
            if !batch.tracks.is_empty() && token.is_some() && !batch.promo_ban {
                return Ok(batch.tracks);
            }
        }
        // 2) Try public Rotor genre tracks endpoint
        let rotor_path = format!(
            "/rotor/station/{}/tracks?settings2=true",
            urlencoding::encode(&seed)
        );
        if let Ok(val) = self.get_json(&rotor_path, token).await {
            let (_, tracks, promo_ban) = parse_rotor_sequence(&val, liked_ids, offline_ids);
            if !promo_ban && !tracks.is_empty() {
                return Ok(tracks);
            }
        }
        // 3) Fallback to genre playlist search (find a real playlist for the genre, then load its tracks!)
        let sr = self
            .search(token, fallback_query, 0, liked_ids, offline_ids)
            .await?;
        if let Some(pl) = sr.playlists.first() {
            if !pl.uid.is_empty() && !pl.kind.is_empty() {
                if let Ok(full) = self
                    .get_playlist(token, &pl.uid, &pl.kind, liked_ids, offline_ids)
                    .await
                {
                    if !full.tracks.is_empty() {
                        return Ok(full.tracks);
                    }
                }
            }
        }
        Ok(sr.tracks)
    }

    pub async fn search_suggest(
        &self,
        token: Option<&str>,
        part: &str,
    ) -> Result<Vec<String>, ApiError> {
        let q = part.trim();
        if q.is_empty() {
            return Ok(Vec::new());
        }
        let path = format!("/search/suggest?part={}", urlencoding::encode(q));
        let val = self.get_json(&path, token).await?;
        let mut out = Vec::new();
        if let Some(arr) = val.get("suggestions").and_then(|v| v.as_array()) {
            for item in arr.iter().take(8) {
                if let Some(s) = item.as_str() {
                    let s = s.trim();
                    if !s.is_empty() {
                        out.push(s.to_string());
                    }
                }
            }
        }
        Ok(out)
    }

    pub async fn send_vibe_feedback(
        &self,
        token: Option<&str>,
        session_id: Option<&str>,
        batch_id: Option<&str>,
        feedback_type: &str,
        track_id: Option<&str>,
        played_seconds: f64,
    ) -> Result<(), ApiError> {
        let Some(tok) = token.filter(|t| !t.is_empty()) else {
            return Ok(());
        };
        let ts = Utc::now().to_rfc3339();

        // Rotor Session v2 feedback (`POST /rotor/session/{sid}/feedback/`)
        if let Some(sid) = session_id.filter(|s| !s.trim().is_empty()) {
            let mut ev = serde_json::json!({
                "type": feedback_type,
                "timestamp": ts,
            });
            if feedback_type == "radioStarted" {
                ev["from"] = Value::String(VIBE_FROM.to_string());
            } else {
                if let Some(tid) = track_id.filter(|s| !s.is_empty()) {
                    ev["trackId"] = Value::String(tid.to_string());
                }
                if played_seconds > 0.0 {
                    ev["totalPlayedSeconds"] =
                        serde_json::json!((played_seconds * 1000.0).round() / 1000.0);
                }
            }
            let mut body = serde_json::json!({
                "event": ev,
                "from": VIBE_FROM,
            });
            if feedback_type != "radioStarted" {
                if let Some(b) = batch_id.filter(|s| !s.is_empty()) {
                    body["batchId"] = Value::String(b.to_string());
                }
            }
            let path = format!("/rotor/session/{}/feedback/", urlencoding::encode(sid));
            let _ = self.post_json(&path, &body, Some(tok)).await;
            return Ok(());
        }

        // Legacy station feedback fallback
        let path = match batch_id.filter(|b| !b.is_empty()) {
            Some(b) => format!(
                "/rotor/station/user:onyourwave/feedback?batch-id={}",
                urlencoding::encode(b)
            ),
            None => "/rotor/station/user:onyourwave/feedback".to_string(),
        };
        let mut body = serde_json::json!({
            "type": feedback_type,
            "timestamp": ts,
        });
        if let Some(tid) = track_id {
            body["trackId"] = Value::String(tid.to_string());
        }
        if played_seconds > 0.0 {
            body["totalPlayedSeconds"] = serde_json::json!(played_seconds);
        }
        let _ = self.post_json(&path, &body, Some(tok)).await;
        Ok(())
    }

    // =========================================================================
    // Search, Albums, Artists, Playlists, Collection & Likes
    // =========================================================================

    pub async fn search(
        &self,
        token: Option<&str>,
        query: &str,
        page: u32,
        liked_ids: &HashSet<String>,
        offline_ids: &HashSet<String>,
    ) -> Result<SearchResults, ApiError> {
        let path = format!(
            "/search?type=all&text={}&page={}",
            urlencoding::encode(query),
            page
        );
        let val = self.get_json(&path, token).await?;

        let mut tracks = Vec::new();
        if let Some(arr) = val.pointer("/tracks/results").and_then(|v| v.as_array()) {
            for item in arr {
                if let Some(mut tr) = parse_track(item) {
                    if is_promo_ban_track(&tr) || !tr.available {
                        continue;
                    }
                    tr.liked = liked_ids.contains(&tr.id);
                    tr.offline = offline_ids.contains(&tr.id);
                    tracks.push(tr);
                }
            }
        }

        let mut albums = Vec::new();
        if let Some(arr) = val.pointer("/albums/results").and_then(|v| v.as_array()) {
            for item in arr {
                if let Some(alb) = parse_album(item) {
                    albums.push(alb);
                }
            }
        }

        let mut artists = Vec::new();
        if let Some(arr) = val.pointer("/artists/results").and_then(|v| v.as_array()) {
            for item in arr {
                if let Some(art) = parse_artist(item) {
                    artists.push(art);
                }
            }
        }

        let mut playlists = Vec::new();
        if let Some(arr) = val.pointer("/playlists/results").and_then(|v| v.as_array()) {
            for item in arr {
                if let Some(pl) = parse_playlist(item) {
                    playlists.push(pl);
                }
            }
        }

        let total_tracks = val
            .pointer("/tracks/total")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let per_page = val
            .pointer("/tracks/perPage")
            .and_then(|v| v.as_u64())
            .unwrap_or(20)
            .max(1);
        let has_more = ((page as u64 + 1) * per_page) < total_tracks
            || tracks.len() >= 15
            || albums.len() >= 10
            || playlists.len() >= 10;

        Ok(SearchResults {
            query: query.to_string(),
            page,
            has_more,
            tracks,
            albums,
            artists,
            playlists,
        })
    }

    pub async fn get_album(
        &self,
        token: Option<&str>,
        album_id: &str,
        liked_ids: &HashSet<String>,
        offline_ids: &HashSet<String>,
    ) -> Result<AlbumDetail, ApiError> {
        let path = format!("/albums/{}/with-tracks", album_id);
        let val = self.get_json(&path, token).await?;
        let album = parse_album(&val).unwrap_or_default();
        let mut tracks = Vec::new();
        if let Some(volumes) = val.get("volumes").and_then(|v| v.as_array()) {
            for vol in volumes {
                if let Some(arr) = vol.as_array() {
                    for item in arr {
                        if let Some(mut tr) = parse_track(item) {
                            if is_promo_ban_track(&tr) || !tr.available {
                                continue;
                            }
                            if tr.cover_uri.is_none() {
                                tr.cover_uri = album.cover_uri.clone();
                            }
                            tr.liked = liked_ids.contains(&tr.id);
                            tr.offline = offline_ids.contains(&tr.id);
                            tracks.push(tr);
                        }
                    }
                }
            }
        }
        Ok(AlbumDetail { album, tracks })
    }

    pub async fn get_artist(
        &self,
        token: Option<&str>,
        artist_id: &str,
        liked_ids: &HashSet<String>,
        offline_ids: &HashSet<String>,
    ) -> Result<ArtistDetail, ApiError> {
        let path = format!("/artists/{}/brief-info", artist_id);
        let val = self.get_json(&path, token).await?;
        let artist = val
            .get("artist")
            .and_then(parse_artist)
            .unwrap_or_default();

        let mut popular_tracks = Vec::new();
        if let Some(arr) = val.get("popularTracks").and_then(|v| v.as_array()) {
            for item in arr {
                if let Some(mut tr) = parse_track(item) {
                    if is_promo_ban_track(&tr) || !tr.available {
                        continue;
                    }
                    tr.liked = liked_ids.contains(&tr.id);
                    tr.offline = offline_ids.contains(&tr.id);
                    popular_tracks.push(tr);
                }
            }
        }

        let mut albums = Vec::new();
        if let Some(arr) = val.get("albums").and_then(|v| v.as_array()) {
            for item in arr.iter().take(24) {
                if let Some(alb) = parse_album(item) {
                    albums.push(alb);
                }
            }
        }

        let mut similar_artists = Vec::new();
        if let Some(arr) = val.get("similarArtists").and_then(|v| v.as_array()) {
            for item in arr.iter().take(12) {
                if let Some(art) = parse_artist(item) {
                    similar_artists.push(art);
                }
            }
        }

        Ok(ArtistDetail {
            artist,
            popular_tracks,
            albums,
            similar_artists,
        })
    }

    pub async fn get_user_liked_track_ids(
        &self,
        token: &str,
        uid: u64,
    ) -> Result<Vec<String>, ApiError> {
        let path = format!("/users/{}/likes/tracks", uid);
        let val = self.get_json(&path, Some(token)).await?;
        let lib = val.get("library").unwrap_or(&val);
        let ids: Vec<String> = lib
            .get("tracks")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|item| item.get("id").and_then(value_as_id))
                    .collect()
            })
            .unwrap_or_default();
        Ok(ids)
    }

    /// Fallback liked tracks loader via built-in playlist `kind=3` (OpenStation `YandexMusicApi.kt:2018`).
    pub async fn get_user_liked_tracks_playlist_fallback(
        &self,
        token: &str,
        uid: u64,
        limit: usize,
        offline_ids: &HashSet<String>,
    ) -> Result<Vec<Track>, ApiError> {
        let path = format!(
            "/users/{}/playlists/3?richTracks=true&page=0&pageSize={}",
            uid, limit
        );
        let val = self.get_json(&path, Some(token)).await?;
        let mut tracks = Vec::new();
        if let Some(arr) = val.get("tracks").and_then(|v| v.as_array()) {
            for item in arr {
                let tr_val = item.get("track").unwrap_or(item);
                if let Some(mut tr) = parse_track(tr_val) {
                    if is_promo_ban_track(&tr) || !tr.available {
                        continue;
                    }
                    tr.liked = true;
                    tr.offline = offline_ids.contains(&tr.id);
                    tracks.push(tr);
                }
            }
        }
        Ok(tracks)
    }

    pub async fn get_tracks_by_ids(
        &self,
        token: Option<&str>,
        ids: &[String],
        liked_ids: &HashSet<String>,
        offline_ids: &HashSet<String>,
    ) -> Result<Vec<Track>, ApiError> {
        let mut out = Vec::new();
        for chunk in ids.chunks(80) {
            let joined = chunk.join(",");
            // Primary: Desktop 5.86.0 GET endpoint (OpenStation & XLam)
            let get_path = format!(
                "/tracks?trackIds={}&removeDuplicates=false&withProgress=true",
                urlencoding::encode(&joined)
            );
            let val = match self.get_json(&get_path, token).await {
                Ok(v) if v.is_array() => v,
                _ => {
                    self.post_form("/tracks", &[("track-ids", joined.as_str())], token)
                        .await?
                }
            };
            if let Some(arr) = val.as_array() {
                for item in arr {
                    if let Some(mut tr) = parse_track(item) {
                        if is_promo_ban_track(&tr) || !tr.available {
                            continue;
                        }
                        tr.liked = liked_ids.contains(&tr.id);
                        tr.offline = offline_ids.contains(&tr.id);
                        out.push(tr);
                    }
                }
            }
        }
        Ok(out)
    }

    pub async fn get_user_playlists(
        &self,
        token: &str,
        uid: u64,
    ) -> Result<Vec<Playlist>, ApiError> {
        let path = format!("/users/{}/playlists/list", uid);
        let val = self.get_json(&path, Some(token)).await?;
        let mut out = Vec::new();
        if let Some(arr) = val.as_array() {
            for item in arr {
                if let Some(pl) = parse_playlist(item) {
                    out.push(pl);
                }
            }
        }
        Ok(out)
    }

    pub async fn get_playlist(
        &self,
        token: Option<&str>,
        uid: &str,
        kind: &str,
        liked_ids: &HashSet<String>,
        offline_ids: &HashSet<String>,
    ) -> Result<Playlist, ApiError> {
        let path = format!("/users/{}/playlists/{}", uid, kind);
        let val = self.get_json(&path, token).await?;
        let mut pl = parse_playlist(&val).unwrap_or_default();
        let mut tracks = Vec::new();
        if let Some(arr) = val.get("tracks").and_then(|v| v.as_array()) {
            for item in arr {
                let tr_val = item.get("track").unwrap_or(item);
                if let Some(mut tr) = parse_track(tr_val) {
                    if is_promo_ban_track(&tr) || !tr.available {
                        continue;
                    }
                    tr.liked = liked_ids.contains(&tr.id);
                    tr.offline = offline_ids.contains(&tr.id);
                    tracks.push(tr);
                }
            }
        }
        pl.tracks = tracks;
        Ok(pl)
    }

    pub async fn like_track(&self, token: &str, uid: u64, track_id: &str) -> Result<(), ApiError> {
        let clean = clean_track_id(track_id);
        // Primary: Desktop/OpenStation endpoint
        let query_path = format!(
            "/users/{}/likes/tracks/add?track-id={}",
            uid,
            urlencoding::encode(clean)
        );
        if self
            .post_json(&query_path, &serde_json::json!({}), Some(token))
            .await
            .is_ok()
        {
            return Ok(());
        }
        let path = format!("/users/{}/likes/tracks/add-multiple", uid);
        let _ = self
            .post_form(&path, &[("track-ids", clean)], Some(token))
            .await?;
        Ok(())
    }

    pub async fn unlike_track(
        &self,
        token: &str,
        uid: u64,
        track_id: &str,
    ) -> Result<(), ApiError> {
        let clean = clean_track_id(track_id);
        let query_path = format!(
            "/users/{}/likes/tracks/{}/remove",
            uid,
            urlencoding::encode(clean)
        );
        if self
            .post_json(&query_path, &serde_json::json!({}), Some(token))
            .await
            .is_ok()
        {
            return Ok(());
        }
        let path = format!("/users/{}/likes/tracks/remove", uid);
        let _ = self
            .post_form(&path, &[("track-ids", clean)], Some(token))
            .await?;
        Ok(())
    }

    pub async fn dislike_track(
        &self,
        token: &str,
        uid: u64,
        track_id: &str,
    ) -> Result<(), ApiError> {
        let clean = clean_track_id(track_id);
        let query_path = format!(
            "/users/{}/dislikes/tracks/add?track-id={}",
            uid,
            urlencoding::encode(clean)
        );
        if self
            .post_json(&query_path, &serde_json::json!({}), Some(token))
            .await
            .is_ok()
        {
            return Ok(());
        }
        let path = format!("/users/{}/dislikes/tracks/add-multiple", uid);
        let _ = self
            .post_form(&path, &[("track-ids", clean)], Some(token))
            .await?;
        Ok(())
    }

    pub async fn get_user_liked_albums(
        &self,
        token: &str,
        uid: u64,
    ) -> Result<Vec<Album>, ApiError> {
        let path = format!("/users/{}/likes/albums?rich=true", uid);
        let val = self.get_json(&path, Some(token)).await?;
        let mut out = Vec::new();
        let mut missing_ids = Vec::new();
        if let Some(arr) = val.as_array() {
            for item in arr.iter().take(60) {
                let alb_val = item.get("album").unwrap_or(item);
                if alb_val.get("title").is_some() {
                    if let Some(a) = parse_album(alb_val) {
                        out.push(a);
                    }
                } else if let Some(id) = item.get("id").and_then(value_as_id) {
                    missing_ids.push(id);
                }
            }
        }
        if out.is_empty() && !missing_ids.is_empty() {
            let joined = missing_ids.join(",");
            if let Ok(albums_val) = self
                .post_form("/albums", &[("album-ids", joined.as_str())], Some(token))
                .await
            {
                if let Some(arr) = albums_val.as_array() {
                    for a in arr {
                        if let Some(alb) = parse_album(a) {
                            out.push(alb);
                        }
                    }
                }
            }
        }
        Ok(out)
    }

    pub async fn get_user_liked_artists(
        &self,
        token: &str,
        uid: u64,
    ) -> Result<Vec<Artist>, ApiError> {
        let path = format!("/users/{}/likes/artists", uid);
        let val = self.get_json(&path, Some(token)).await?;
        let mut out = Vec::new();
        if let Some(arr) = val.as_array() {
            for item in arr.iter().take(80) {
                if let Some(art) = parse_artist(item) {
                    out.push(art);
                }
            }
        }
        Ok(out)
    }

    pub async fn like_album(&self, token: &str, uid: u64, album_id: &str) -> Result<(), ApiError> {
        let path = format!("/users/{}/likes/albums/add-multiple", uid);
        let _ = self
            .post_form(&path, &[("album-ids", album_id)], Some(token))
            .await?;
        Ok(())
    }

    pub async fn unlike_album(
        &self,
        token: &str,
        uid: u64,
        album_id: &str,
    ) -> Result<(), ApiError> {
        let path = format!("/users/{}/likes/albums/remove", uid);
        let _ = self
            .post_form(&path, &[("album-ids", album_id)], Some(token))
            .await?;
        Ok(())
    }

    pub async fn like_artist(
        &self,
        token: &str,
        uid: u64,
        artist_id: &str,
    ) -> Result<(), ApiError> {
        let path = format!("/users/{}/likes/artists/add-multiple", uid);
        let _ = self
            .post_form(&path, &[("artist-ids", artist_id)], Some(token))
            .await?;
        Ok(())
    }

    pub async fn unlike_artist(
        &self,
        token: &str,
        uid: u64,
        artist_id: &str,
    ) -> Result<(), ApiError> {
        let path = format!("/users/{}/likes/artists/remove", uid);
        let _ = self
            .post_form(&path, &[("artist-ids", artist_id)], Some(token))
            .await?;
        Ok(())
    }

    pub async fn like_playlist(
        &self,
        token: &str,
        uid: u64,
        owner_uid: &str,
        kind: &str,
    ) -> Result<(), ApiError> {
        let pid = format!("{}:{}", owner_uid, kind);
        let path = format!("/users/{}/likes/playlists/add-multiple", uid);
        let _ = self
            .post_form(&path, &[("playlist-ids", pid.as_str())], Some(token))
            .await?;
        Ok(())
    }

    pub async fn unlike_playlist(
        &self,
        token: &str,
        uid: u64,
        owner_uid: &str,
        kind: &str,
    ) -> Result<(), ApiError> {
        let pid = format!("{}:{}", owner_uid, kind);
        let path = format!("/users/{}/likes/playlists/remove", uid);
        let _ = self
            .post_form(&path, &[("playlist-ids", pid.as_str())], Some(token))
            .await?;
        Ok(())
    }

    pub async fn create_playlist(
        &self,
        token: &str,
        uid: u64,
        title: &str,
        visibility: &str,
    ) -> Result<Playlist, ApiError> {
        let path = format!("/users/{}/playlists/create", uid);
        let vis = if visibility == "public" {
            "public"
        } else {
            "private"
        };
        let val = self
            .post_form(&path, &[("title", title.trim()), ("visibility", vis)], Some(token))
            .await?;
        parse_playlist(&val).ok_or_else(|| ApiError::Parse("Failed to parse created playlist".into()))
    }

    pub async fn rename_playlist(
        &self,
        token: &str,
        uid: u64,
        kind: &str,
        title: &str,
    ) -> Result<Playlist, ApiError> {
        let path = format!("/users/{}/playlists/{}/name", uid, urlencoding::encode(kind));
        let val = self
            .post_form(&path, &[("value", title.trim())], Some(token))
            .await?;
        parse_playlist(&val).ok_or_else(|| ApiError::Parse("Failed to parse renamed playlist".into()))
    }

    pub async fn delete_playlist(
        &self,
        token: &str,
        uid: u64,
        kind: &str,
    ) -> Result<(), ApiError> {
        let path = format!(
            "/users/{}/playlists/{}/delete",
            uid,
            urlencoding::encode(kind)
        );
        let _ = self.post_form(&path, &[], Some(token)).await?;
        Ok(())
    }

    pub async fn add_track_to_playlist(
        &self,
        token: &str,
        uid: u64,
        kind: &str,
        revision: i64,
        track_id: &str,
        album_id: Option<&str>,
    ) -> Result<i64, ApiError> {
        let items = vec![(track_id.to_string(), album_id.map(|s| s.to_string()))];
        self.add_tracks_to_playlist(token, uid, kind, revision, &items)
            .await
    }

    pub async fn add_tracks_to_playlist(
        &self,
        token: &str,
        uid: u64,
        kind: &str,
        revision: i64,
        items: &[(String, Option<String>)],
    ) -> Result<i64, ApiError> {
        if items.is_empty() {
            return Ok(revision);
        }
        let tracks_json: Vec<Value> = items
            .iter()
            .take(150)
            .map(|(tid, aid)| {
                let clean = clean_track_id(tid);
                let mut tr_obj = serde_json::json!({ "id": clean });
                if let Some(a) = aid.as_deref().filter(|s| !s.is_empty()) {
                    tr_obj["albumId"] = Value::String(a.to_string());
                }
                tr_obj
            })
            .collect();
        let diff = serde_json::json!([{
            "op": "insert",
            "at": 0,
            "tracks": tracks_json
        }])
        .to_string();
        let rev_str = revision.max(1).to_string();
        let path = format!(
            "/users/{}/playlists/{}/change-relative",
            uid,
            urlencoding::encode(kind)
        );
        let val = self
            .post_form(
                &path,
                &[("diff", diff.as_str()), ("revision", rev_str.as_str())],
                Some(token),
            )
            .await?;
        Ok(val
            .get("revision")
            .and_then(|v| v.as_i64())
            .unwrap_or(revision + 1))
    }

    pub async fn remove_track_from_playlist(
        &self,
        token: &str,
        uid: u64,
        kind: &str,
        revision: i64,
        index: usize,
    ) -> Result<i64, ApiError> {
        let diff = serde_json::json!([{
            "op": "delete",
            "from": index,
            "to": index + 1
        }])
        .to_string();
        let rev_str = revision.max(1).to_string();
        let path = format!(
            "/users/{}/playlists/{}/change-relative",
            uid,
            urlencoding::encode(kind)
        );
        let val = self
            .post_form(
                &path,
                &[("diff", diff.as_str()), ("revision", rev_str.as_str())],
                Some(token),
            )
            .await?;
        Ok(val
            .get("revision")
            .and_then(|v| v.as_i64())
            .unwrap_or(revision + 1))
    }

    // =========================================================================
    // Audio Stream Resolution — OpenStation + YandexMusicMod-XLam Pipeline
    // =========================================================================

    /// Resolves audio stream URL & optional AES-128-CTR decryption key:
    /// 1) Authenticated: tries `/get-file-info` with XLam/OpenStation HMAC signing,
    ///    ad-track mismatch retry loop (`downloadInfo.trackId != trackId`), and
    ///    multi-tier quality + transport (`raw` / `encraw`) cascade.
    /// 2) Fallback / Guest: classic `/tracks/{id}/download-info` XML + MD5 signing.
    pub async fn resolve_stream(
        &self,
        token: Option<&str>,
        track_id: &str,
        quality: AudioQuality,
    ) -> Result<ResolvedStream, ApiError> {
        let clean_id = clean_track_id(track_id);

        if let Some(tok) = token.filter(|t| !t.is_empty()) {
            let tiers: &[(&str, &[&str], &str)] = match quality {
                AudioQuality::Lossless => &[
                    ("lossless", ALL_CODECS, "encraw"),
                    ("nq", ALL_CODECS, "encraw"),
                    ("normal", STANDARD_CODECS, "raw"),
                    ("normal", STANDARD_CODECS, "encraw"),
                ],
                AudioQuality::Nq => &[
                    ("nq", STANDARD_CODECS, "raw"),
                    ("nq", STANDARD_CODECS, "encraw"),
                    ("normal", STANDARD_CODECS, "raw"),
                    ("normal", STANDARD_CODECS, "encraw"),
                ],
                AudioQuality::Lq => &[
                    ("lq", STANDARD_CODECS, "raw"),
                    ("lq", STANDARD_CODECS, "encraw"),
                ],
            };

            for &(q_str, codecs, transport) in tiers {
                match self
                    .try_fetch_file_info(tok, clean_id, q_str, codecs, transport, 6)
                    .await
                {
                    Ok(Some(stream)) => return Ok(stream),
                    Ok(None) => continue,
                    Err(e) if e.is_auth_rejected() => return Err(e),
                    Err(_) => continue,
                }
            }
        }

        self.resolve_legacy_download_info(token, clean_id, quality)
            .await
    }

    async fn try_fetch_file_info(
        &self,
        token: &str,
        clean_id: &str,
        quality_str: &str,
        codecs: &[&str],
        transport: &str,
        max_attempts: usize,
    ) -> Result<Option<ResolvedStream>, ApiError> {
        let codecs_csv = urlencoding::encode(&codecs.join(",")).into_owned();

        for attempt in 0..max_attempts {
            let ts = Utc::now().timestamp();
            let sign = sign_yandex_file_info(ts, clean_id, quality_str, codecs, transport)
                .map_err(|e| ApiError::Parse(e.to_string()))?;

            let path = format!(
                "/get-file-info?ts={}&trackId={}&quality={}&codecs={}&transports={}&sign={}",
                ts,
                urlencoding::encode(clean_id),
                quality_str,
                codecs_csv,
                transport,
                urlencoding::encode(&sign)
            );

            let val = match self.get_json(&path, Some(token)).await {
                Ok(v) => v,
                Err(e) if e.is_auth_rejected() => return Err(e),
                Err(_) => return Ok(None),
            };

            let info = val.get("downloadInfo").unwrap_or(&val);
            if info.get("error").is_some() {
                return Ok(None);
            }

            // YandexMusicMod-XLam & OpenStation ad-track bypass:
            // Yandex occasionally injects a different ad trackId in downloadInfo; retry until clean match.
            if let Some(ret_id) = info.get("trackId").and_then(value_as_id) {
                let ret_clean = clean_track_id(&ret_id);
                if !ret_clean.is_empty() && ret_clean != clean_id {
                    tracing::warn!(
                        "get-file-info ad-track mismatch ({} != {}), retry {}/{}",
                        ret_clean,
                        clean_id,
                        attempt + 1,
                        max_attempts
                    );
                    tokio::time::sleep(Duration::from_millis(150)).await;
                    continue;
                }
            }

            let url = info
                .get("url")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    info.get("urls")
                        .and_then(|v| v.as_array())
                        .and_then(|a| a.first())
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                });
            let Some(url_str) = url else {
                return Ok(None);
            };

            let codec = info
                .get("codec")
                .and_then(|v| v.as_str())
                .unwrap_or("mp3")
                .to_string();
            let bitrate = info
                .get("bitrate")
                .and_then(|v| v.as_u64())
                .unwrap_or(if codec.contains("flac") { 1000 } else { 320 })
                as u32;
            let ret_transport = info
                .get("transport")
                .and_then(|v| v.as_str())
                .unwrap_or(transport)
                .to_ascii_lowercase();
            let key = info
                .get("key")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|k| k.len() == 32 && ret_transport.contains("enc"));

            return Ok(Some(ResolvedStream {
                url: url_str.to_string(),
                codec,
                bitrate_kbps: bitrate,
                encryption_key_hex: key,
                is_preview: false,
            }));
        }

        Ok(None)
    }

    async fn resolve_legacy_download_info(
        &self,
        token: Option<&str>,
        track_id: &str,
        quality: AudioQuality,
    ) -> Result<ResolvedStream, ApiError> {
        let clean_id = clean_track_id(track_id);
        let path = format!("/tracks/{}/download-info", clean_id);
        let val = self.get_json(&path, token).await?;
        let items = val
            .as_array()
            .ok_or_else(|| ApiError::Parse("download-info not an array".into()))?;
        if items.is_empty() {
            return Err(ApiError::Parse("No download-info entries available".into()));
        }

        let best = items
            .iter()
            .max_by_key(|item| {
                let bitrate = item
                    .get("bitrateInKbps")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                let is_mp3 = item
                    .get("codec")
                    .and_then(|v| v.as_str())
                    .map(|c| c == "mp3")
                    .unwrap_or(false);
                let preview = item
                    .get("preview")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let target = match quality {
                    AudioQuality::Lq => 128u64,
                    AudioQuality::Nq => 192u64,
                    AudioQuality::Lossless => 320u64,
                };
                let full_bonus = if preview { 0 } else { 10_000 };
                let mp3_bonus = if is_mp3 { 500 } else { 0 };
                let dist = bitrate.abs_diff(target);
                full_bonus + mp3_bonus + (1000u64.saturating_sub(dist))
            })
            .unwrap();

        let dl_info_url = best
            .get("downloadInfoUrl")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::Parse("Missing downloadInfoUrl".into()))?;
        let codec = best
            .get("codec")
            .and_then(|v| v.as_str())
            .unwrap_or("mp3")
            .to_string();
        let bitrate = best
            .get("bitrateInKbps")
            .and_then(|v| v.as_u64())
            .unwrap_or(192) as u32;
        let is_preview = best
            .get("preview")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        // Do not send OAuth header to third-party/CDN storage host for XML download info
        let xml_resp = self
            .http
            .get(dl_info_url)
            .header(header::USER_AGENT, DESKTOP_USER_AGENT)
            .send()
            .await?;
        let xml = xml_resp.text().await?;

        let host = extract_xml_tag(&xml, "host")
            .ok_or_else(|| ApiError::Parse("Missing <host> in download XML".into()))?;
        let xml_path = extract_xml_tag(&xml, "path")
            .ok_or_else(|| ApiError::Parse("Missing <path> in download XML".into()))?;
        let ts = extract_xml_tag(&xml, "ts")
            .ok_or_else(|| ApiError::Parse("Missing <ts> in download XML".into()))?;
        let s = extract_xml_tag(&xml, "s")
            .ok_or_else(|| ApiError::Parse("Missing <s> in download XML".into()))?;

        let sign = sign_yandex_legacy_download(&xml_path, &s);
        let direct_url = format!("https://{}/get-{}/{}/{}{}", host, codec, sign, ts, xml_path);

        Ok(ResolvedStream {
            url: direct_url,
            codec,
            bitrate_kbps: bitrate,
            encryption_key_hex: None,
            is_preview,
        })
    }

    pub async fn fetch_yandex_lyrics(
        &self,
        token: Option<&str>,
        track_id: &str,
    ) -> Result<LyricsResponse, ApiError> {
        let Some(tok) = token else {
            return Err(ApiError::AuthRequired);
        };
        let clean_id = clean_track_id(track_id);
        let ts = Utc::now().timestamp();
        let sign =
            sign_yandex_lyrics(clean_id, ts).map_err(|e| ApiError::Parse(e.to_string()))?;
        let path = format!(
            "/tracks/{}/lyrics?format=LRC&timeStamp={}&sign={}",
            clean_id,
            ts,
            urlencoding::encode(&sign)
        );
        let val = self.get_json(&path, Some(tok)).await?;
        let dl_url = val
            .get("downloadUrl")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::Parse("No downloadUrl for lyrics".into()))?;

        let raw_text = self.http.get(dl_url).send().await?.text().await?;
        let lines = parse_lrc(&raw_text);
        // Yandex's lyrics payload carries the language of the returned text.
        let language = val
            .get("language")
            .or_else(|| val.get("lang"))
            .and_then(|v| v.as_str())
            .map(|s| s.to_lowercase())
            .filter(|s| !s.is_empty());
        if !lines.is_empty() {
            Ok(LyricsResponse {
                synced: true,
                source: "Yandex Music LRC".to_string(),
                lines,
                plain: Some(raw_text),
                language,
            })
        } else {
            Ok(LyricsResponse {
                synced: false,
                source: "Yandex Music".to_string(),
                lines: Vec::new(),
                plain: Some(raw_text),
                language,
            })
        }
    }
}

// =============================================================================
// Parsers & Helpers
// =============================================================================

pub fn parse_device_code_json(raw: &str) -> Option<DeviceCodeSession> {
    let val: Value = serde_json::from_str(raw.trim()).ok()?;
    let device_code = val
        .get("device_code")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 1024)?
        .to_string();
    let user_code = val
        .get("user_code")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 128)?
        .to_string();
    let verification_url = val
        .get("verification_url")
        .or_else(|| val.get("verification_uri"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| s.starts_with("https://"))
        .unwrap_or("https://ya.ru/device")
        .to_string();
    let interval = val
        .get("interval")
        .and_then(|v| v.as_u64())
        .unwrap_or(5)
        .clamp(2, 30);
    let expires_in = val
        .get("expires_in")
        .and_then(|v| v.as_u64())
        .unwrap_or(300)
        .clamp(30, 1800);
    Some(DeviceCodeSession {
        device_code,
        user_code,
        verification_url,
        interval,
        expires_in,
    })
}

pub fn classify_device_token_response(http_code: u16, raw_body: &str) -> DevicePollResult {
    if http_code == 429 {
        return DevicePollResult::SlowDown;
    }
    let parsed: Option<Value> = serde_json::from_str(raw_body.trim()).ok();
    if (200..300).contains(&http_code) {
        if let Some(tok) = parsed
            .as_ref()
            .and_then(|v| v.get("access_token"))
            .and_then(|v| v.as_str())
            .map(normalize_oauth_token)
            .filter(|s| !s.is_empty())
        {
            return DevicePollResult::Authorized(tok);
        }
    }
    if http_code >= 500 || parsed.is_none() {
        return DevicePollResult::Error {
            reason: "provider".to_string(),
            status: 502,
            message: "Яндекс временно недоступен. Попробуйте ещё раз.".to_string(),
        };
    }
    let val = parsed.unwrap();
    let err = val
        .get("error")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let desc = val
        .get("error_description")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();

    match err.as_str() {
        "authorization_pending" => DevicePollResult::Pending,
        "slow_down" => DevicePollResult::SlowDown,
        "expired_token" | "invalid_grant" | "code_expired" => {
            DevicePollResult::Expired("Код больше не действует. Запросите новый.".to_string())
        }
        "access_denied" => DevicePollResult::Denied("Вход отменён в Яндексе.".to_string()),
        "invalid_request" | "invalid_client" => DevicePollResult::Error {
            reason: "rejected".to_string(),
            status: 400,
            message: if desc.is_empty() {
                format!("Ошибка OAuth ({})", err)
            } else {
                desc
            },
        },
        _ => {
            if (200..300).contains(&http_code) {
                DevicePollResult::Pending
            } else {
                DevicePollResult::Error {
                    reason: "rejected".to_string(),
                    status: 400,
                    message: if desc.is_empty() {
                        "Яндекс не подтвердил вход. Запросите новый код.".to_string()
                    } else {
                        desc
                    },
                }
            }
        }
    }
}

pub fn parse_account_json(val: &Value) -> AccountInfo {
    let result = val.get("result").unwrap_or(val);
    let profile = result.get("account").unwrap_or(result);

    let uid = profile
        .get("uid")
        .and_then(value_as_u64)
        .or_else(|| result.get("uid").and_then(value_as_u64))
        .filter(|&u| u > 0);

    let field_str = |key: &str| -> Option<String> {
        profile
            .get(key)
            .or_else(|| result.get(key))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
    };

    let login = field_str("login");
    let display_name = field_str("displayName")
        .or_else(|| field_str("fullName"))
        .or_else(|| field_str("publicName"))
        .or_else(|| login.clone());
    let email = field_str("defaultEmail");

    let has_plus = result
        .get("hasPlus")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
        || profile
            .get("hasPlus")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        || result
            .pointer("/plus/hasPlus")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        || result
            .get("hasOptions")
            .and_then(|v| v.as_array())
            .map(|a| !a.is_empty())
            .unwrap_or(false);

    let avatar_url = field_str("avatarHash")
        .or_else(|| field_str("defaultAvatarId"))
        .map(|hash| format!("https://avatars.mds.yandex.net/get-yapic/{}/islands-200", hash));

    AccountInfo {
        authenticated: uid.is_some(),
        uid,
        login,
        display_name,
        email,
        has_plus,
        avatar_url,
    }
}

fn parse_rotor_sequence(
    val: &Value,
    liked_ids: &HashSet<String>,
    offline_ids: &HashSet<String>,
) -> (Option<String>, Vec<Track>, bool) {
    let batch_id = val
        .get("batchId")
        .and_then(|v| v.as_str())
        .map(String::from);
    let mut tracks = Vec::new();
    let mut raw_count = 0usize;
    let mut promo_count = 0usize;

    if let Some(seq) = val.get("sequence").and_then(|v| v.as_array()) {
        for item in seq {
            let tr_val = item.get("track").unwrap_or(item);
            if let Some(mut tr) = parse_track(tr_val) {
                raw_count += 1;
                if is_promo_ban_track(&tr) {
                    promo_count += 1;
                    continue;
                }
                if !tr.available {
                    continue;
                }
                let item_liked = item.get("liked").and_then(|v| v.as_bool());
                tr.liked = item_liked.unwrap_or(false) || liked_ids.contains(&tr.id);
                tr.offline = offline_ids.contains(&tr.id);
                tracks.push(tr);
            }
        }
    }

    let promo_ban = raw_count > 0 && promo_count == raw_count;
    (batch_id, tracks, promo_ban)
}

pub fn is_promo_ban_track(track: &Track) -> bool {
    track.title.trim().eq_ignore_ascii_case("Промокод Upgrade")
        || track.title.trim().to_lowercase() == "промокод upgrade"
}

fn clean_track_id(track_id: &str) -> &str {
    track_id.split(':').next().unwrap_or(track_id).trim()
}

pub fn parse_lrc(lrc: &str) -> Vec<LyricLine> {
    let mut out = Vec::new();
    for raw_line in lrc.lines() {
        let line = raw_line.trim();
        if !line.starts_with('[') {
            continue;
        }
        let Some(end_bracket) = line.find(']') else {
            continue;
        };
        let ts_str = &line[1..end_bracket];
        let text = line[end_bracket + 1..].trim();
        if let Some(ms) = parse_lrc_timestamp(ts_str) {
            out.push(LyricLine {
                time_ms: ms,
                text: text.to_string(),
            });
        }
    }
    out.sort_by_key(|l| l.time_ms);
    out
}

fn parse_lrc_timestamp(ts: &str) -> Option<u64> {
    let mut parts = ts.split(':');
    let mins: u64 = parts.next()?.trim().parse().ok()?;
    let sec_part = parts.next()?.trim();
    let mut sec_split = sec_part.split('.');
    let secs: u64 = sec_split.next()?.parse().ok()?;
    let frac_str = sec_split.next().unwrap_or("0");
    let ms: u64 = match frac_str.len() {
        0 => 0,
        1 => frac_str.parse::<u64>().ok()? * 100,
        2 => frac_str.parse::<u64>().ok()? * 10,
        _ => frac_str[..3].parse::<u64>().ok()?,
    };
    Some(mins * 60_000 + secs * 1_000 + ms)
}

fn unwrap_result(val: Value) -> Value {
    if let Some(res) = val.get("result") {
        res.clone()
    } else {
        val
    }
}

fn extract_xml_tag(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{}>", tag);
    let close = format!("</{}>", tag);
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    Some(xml[start..end].trim().to_string())
}

fn value_as_id(v: &Value) -> Option<String> {
    if let Some(s) = v.as_str() {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    } else if let Some(n) = v.as_u64() {
        Some(n.to_string())
    } else if let Some(n) = v.as_i64() {
        Some(n.to_string())
    } else {
        None
    }
}

fn value_as_u64(v: &Value) -> Option<u64> {
    if let Some(n) = v.as_u64() {
        Some(n)
    } else if let Some(n) = v.as_i64() {
        u64::try_from(n).ok()
    } else if let Some(s) = v.as_str() {
        s.trim().parse::<u64>().ok()
    } else {
        None
    }
}

pub fn parse_artist(v: &Value) -> Option<Artist> {
    let id = v.get("id").and_then(value_as_id).unwrap_or_default();
    let name = v.get("name").and_then(|x| x.as_str())?.to_string();
    let cover_uri = v
        .pointer("/cover/uri")
        .or_else(|| v.get("coverUri"))
        .and_then(|x| x.as_str())
        .map(String::from);
    let genres = v
        .get("genres")
        .and_then(|x| x.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|g| g.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    Some(Artist {
        id,
        name,
        cover_uri,
        genres,
    })
}

pub fn parse_album(v: &Value) -> Option<Album> {
    let id = v.get("id").and_then(value_as_id)?;
    let title = v
        .get("title")
        .and_then(|x| x.as_str())
        .unwrap_or("Без названия")
        .to_string();
    let year = v.get("year").and_then(|x| x.as_i64()).map(|n| n as i32);
    let genre = v.get("genre").and_then(|x| x.as_str()).map(String::from);
    let cover_uri = v
        .get("coverUri")
        .or_else(|| v.pointer("/cover/uri"))
        .or_else(|| v.get("ogImage"))
        .and_then(|x| x.as_str())
        .map(String::from);
    let track_count = v
        .get("trackCount")
        .and_then(|x| x.as_u64())
        .map(|n| n as u32);
    let artists = v
        .get("artists")
        .and_then(|x| x.as_array())
        .map(|arr| arr.iter().filter_map(parse_artist).collect())
        .unwrap_or_default();
    let version = v.get("version").and_then(|x| x.as_str()).map(String::from);
    Some(Album {
        id,
        title,
        year,
        genre,
        cover_uri,
        track_count,
        artists,
        version,
    })
}

pub fn parse_track(v: &Value) -> Option<Track> {
    let id = v.get("id").and_then(value_as_id)?;
    let title = v
        .get("title")
        .and_then(|x| x.as_str())
        .unwrap_or("Unknown Track")
        .to_string();
    let version = v.get("version").and_then(|x| x.as_str()).map(String::from);
    let duration_ms = v.get("durationMs").and_then(|x| x.as_u64()).unwrap_or(0);
    let artists: Vec<Artist> = v
        .get("artists")
        .and_then(|x| x.as_array())
        .map(|arr| arr.iter().filter_map(parse_artist).collect())
        .unwrap_or_default();
    let albums: Vec<Album> = v
        .get("albums")
        .and_then(|x| x.as_array())
        .map(|arr| arr.iter().filter_map(parse_album).collect())
        .unwrap_or_default();
    let cover_uri = v
        .get("coverUri")
        .or_else(|| v.get("ogImage"))
        .and_then(|x| x.as_str())
        .map(String::from)
        .or_else(|| albums.first().and_then(|a| a.cover_uri.clone()));
    let available = v.get("available").and_then(|x| x.as_bool()).unwrap_or(true);
    let explicit = v
        .get("contentWarning")
        .and_then(|x| x.as_str())
        .map(|s| s == "explicit")
        .unwrap_or(false)
        || v
            .get("disclaimers")
            .and_then(|x| x.as_array())
            .map(|a| a.iter().any(|d| d.as_str() == Some("explicit")))
            .unwrap_or(false);

    Some(Track {
        id,
        title,
        version,
        duration_ms,
        cover_uri,
        artists,
        albums,
        available,
        explicit,
        liked: false,
        offline: false,
        chart_position: None,
        chart_progress: None,
    })
}

pub fn parse_playlist(v: &Value) -> Option<Playlist> {
    let uid = v
        .get("uid")
        .or_else(|| v.pointer("/owner/uid"))
        .and_then(value_as_id)
        .unwrap_or_default();
    let kind = v.get("kind").and_then(value_as_id).unwrap_or_default();
    let title = v
        .get("title")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    if title.is_empty() && kind.is_empty() {
        return None;
    }
    let description = v
        .get("description")
        .and_then(|x| x.as_str())
        .map(String::from);
    let track_count = v
        .get("trackCount")
        .and_then(|x| x.as_u64())
        .unwrap_or(0) as u32;
    let cover_uri = v
        .pointer("/cover/uri")
        .or_else(|| v.pointer("/cover/itemsUri/0"))
        .or_else(|| v.get("ogImage"))
        .and_then(|x| x.as_str())
        .map(String::from);
    let owner_name = v
        .pointer("/owner/name")
        .or_else(|| v.pointer("/owner/login"))
        .and_then(|x| x.as_str())
        .map(String::from);
    let playlist_uuid = v
        .get("playlistUuid")
        .and_then(|x| x.as_str())
        .map(String::from);
    let revision = v.get("revision").and_then(|x| x.as_i64());
    Some(Playlist {
        uid,
        kind,
        playlist_uuid,
        title,
        description,
        track_count,
        cover_uri,
        owner_name,
        revision,
        tracks: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_normalize_oauth_token_variants() {
        assert_eq!(normalize_oauth_token("  \"y0_AgAAAA123\" "), "y0_AgAAAA123");
        assert_eq!(normalize_oauth_token("OAuth y0_AgAAAA123"), "y0_AgAAAA123");
        assert_eq!(normalize_oauth_token("bearer y0_AgAAAA123"), "y0_AgAAAA123");
        assert_eq!(
            normalize_oauth_token(
                "music-application://desktop/oauth#access_token=y0_AgAAAA_URL&token_type=bearer&expires_in=31536000"
            ),
            "y0_AgAAAA_URL"
        );
        assert_eq!(normalize_oauth_token(""), "");
    }

    #[test]
    fn test_parse_device_code_json() {
        let raw = r#"{
            "device_code": "dab03b36fd224b5d8b71a9ba217371ad",
            "expires_in": 300,
            "interval": 5,
            "user_code": "c2b6z45y",
            "verification_url": "https://ya.ru/device"
        }"#;
        let parsed = parse_device_code_json(raw).expect("valid device payload");
        assert_eq!(parsed.device_code, "dab03b36fd224b5d8b71a9ba217371ad");
        assert_eq!(parsed.user_code, "c2b6z45y");
        assert_eq!(parsed.verification_url, "https://ya.ru/device");
        assert_eq!(parsed.interval, 5);
        assert_eq!(parsed.expires_in, 300);

        assert!(parse_device_code_json("").is_none());
        assert!(parse_device_code_json(r#"{"device_code":"abc"}"#).is_none());
    }

    #[test]
    fn test_classify_device_token_response() {
        assert_eq!(
            classify_device_token_response(400, r#"{"error":"authorization_pending"}"#),
            DevicePollResult::Pending
        );
        assert_eq!(
            classify_device_token_response(400, r#"{"error":"slow_down"}"#),
            DevicePollResult::SlowDown
        );
        assert_eq!(
            classify_device_token_response(429, ""),
            DevicePollResult::SlowDown
        );
        assert!(matches!(
            classify_device_token_response(400, r#"{"error":"expired_token"}"#),
            DevicePollResult::Expired(_)
        ));
        assert!(matches!(
            classify_device_token_response(400, r#"{"error":"access_denied"}"#),
            DevicePollResult::Denied(_)
        ));
        assert_eq!(
            classify_device_token_response(
                200,
                r#"{"token_type":"bearer","access_token":"y0_AgAAAAExampleToken"}"#
            ),
            DevicePollResult::Authorized("y0_AgAAAAExampleToken".to_string())
        );
    }

    #[test]
    fn test_parse_account_json_string_and_int_uid() {
        let about_str = serde_json::json!({
            "uid": "123456789",
            "login": "olegu621",
            "publicName": "Oleg",
            "hasPlus": true
        });
        let acc = parse_account_json(&about_str);
        assert!(acc.authenticated);
        assert_eq!(acc.uid, Some(123456789));
        assert_eq!(acc.login.as_deref(), Some("olegu621"));
        assert_eq!(acc.display_name.as_deref(), Some("Oleg"));
        assert!(acc.has_plus);

        let status_nested = serde_json::json!({
            "account": {
                "uid": 987654,
                "login": "user2",
                "displayName": "User Two"
            },
            "defaultEmail": "user2@yandex.ru",
            "plus": { "hasPlus": false }
        });
        let acc2 = parse_account_json(&status_nested);
        assert!(acc2.authenticated);
        assert_eq!(acc2.uid, Some(987654));
        assert_eq!(acc2.email.as_deref(), Some("user2@yandex.ru"));
        assert!(!acc2.has_plus);
    }

    #[test]
    fn test_rotor_promo_ban_detection() {
        let val = serde_json::json!({
            "batchId": "b1",
            "sequence": [
                { "track": { "id": "1", "title": "Промокод Upgrade", "available": true } }
            ]
        });
        let (bid, tracks, promo_ban) =
            parse_rotor_sequence(&val, &HashSet::new(), &HashSet::new());
        assert_eq!(bid.as_deref(), Some("b1"));
        assert!(tracks.is_empty());
        assert!(promo_ban);
    }
}

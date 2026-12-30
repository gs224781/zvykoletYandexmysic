use serde::{Deserialize, Deserializer, Serialize};

/// Yandex Music API returns numeric IDs either as strings or integers depending on endpoint.
pub fn deserialize_id<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum IdVal {
        Str(String),
        Num(i64),
        Unum(u64),
    }

    match IdVal::deserialize(deserializer)? {
        IdVal::Str(s) => Ok(s),
        IdVal::Num(n) => Ok(n.to_string()),
        IdVal::Unum(n) => Ok(n.to_string()),
    }
}

pub fn deserialize_opt_id<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OptIdVal {
        Str(String),
        Num(i64),
        Unum(u64),
        Null,
    }

    match Option::<OptIdVal>::deserialize(deserializer)? {
        Some(OptIdVal::Str(s)) => Ok(Some(s)),
        Some(OptIdVal::Num(n)) => Ok(Some(n.to_string())),
        Some(OptIdVal::Unum(n)) => Ok(Some(n.to_string())),
        _ => Ok(None),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Artist {
    #[serde(default, deserialize_with = "deserialize_id")]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub cover_uri: Option<String>,
    #[serde(default)]
    pub genres: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Album {
    #[serde(default, deserialize_with = "deserialize_id")]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub year: Option<i32>,
    #[serde(default)]
    pub genre: Option<String>,
    #[serde(default)]
    pub cover_uri: Option<String>,
    #[serde(default)]
    pub track_count: Option<u32>,
    #[serde(default)]
    pub artists: Vec<Artist>,
    #[serde(default)]
    pub version: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Track {
    #[serde(default, deserialize_with = "deserialize_id")]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub duration_ms: u64,
    #[serde(default)]
    pub cover_uri: Option<String>,
    #[serde(default)]
    pub artists: Vec<Artist>,
    #[serde(default)]
    pub albums: Vec<Album>,
    #[serde(default)]
    pub available: bool,
    #[serde(default)]
    pub explicit: bool,
    #[serde(default)]
    pub liked: bool,
    #[serde(default)]
    pub offline: bool,
    #[serde(default)]
    pub chart_position: Option<u32>,
    #[serde(default)]
    pub chart_progress: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Playlist {
    #[serde(default, deserialize_with = "deserialize_id")]
    pub uid: String,
    #[serde(default, deserialize_with = "deserialize_id")]
    pub kind: String,
    #[serde(default)]
    pub playlist_uuid: Option<String>,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub track_count: u32,
    #[serde(default)]
    pub cover_uri: Option<String>,
    #[serde(default)]
    pub owner_name: Option<String>,
    #[serde(default)]
    pub revision: Option<i64>,
    #[serde(default)]
    pub tracks: Vec<Track>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AccountInfo {
    pub authenticated: bool,
    pub uid: Option<u64>,
    pub login: Option<String>,
    pub display_name: Option<String>,
    pub email: Option<String>,
    pub has_plus: bool,
    pub avatar_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct HomeFeed {
    pub chart_title: String,
    pub chart_tracks: Vec<Track>,
    pub new_releases: Vec<Album>,
    pub personal_playlists: Vec<Playlist>,
    pub vibe_tracks: Vec<Track>,
    pub vibe_session_id: Option<String>,
    pub vibe_batch_id: Option<String>,
    #[serde(default)]
    pub vibe_promo_ban: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SearchResults {
    pub query: String,
    #[serde(default)]
    pub page: u32,
    #[serde(default)]
    pub has_more: bool,
    pub tracks: Vec<Track>,
    pub albums: Vec<Album>,
    pub artists: Vec<Artist>,
    pub playlists: Vec<Playlist>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AlbumDetail {
    pub album: Album,
    pub tracks: Vec<Track>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ArtistDetail {
    pub artist: Artist,
    pub popular_tracks: Vec<Track>,
    pub albums: Vec<Album>,
    pub similar_artists: Vec<Artist>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CollectionData {
    pub liked_tracks: Vec<Track>,
    #[serde(default)]
    pub total_liked_count: usize,
    #[serde(default)]
    pub liked_has_more: bool,
    pub playlists: Vec<Playlist>,
    #[serde(default)]
    pub liked_albums: Vec<Album>,
    #[serde(default)]
    pub liked_artists: Vec<Artist>,
    #[serde(default)]
    pub history: Vec<Track>,
    pub offline_tracks: Vec<OfflineTrack>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LyricLine {
    pub time_ms: u64,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct LyricsResponse {
    pub synced: bool,
    pub source: String,
    pub lines: Vec<LyricLine>,
    pub plain: Option<String>,
    #[serde(default)]
    pub language: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ColorPalette {
    pub primary: String,
    pub secondary: String,
    pub tertiary: String,
    pub background: String,
    pub glow: String,
    pub rgb_primary: [u8; 3],
    pub rgb_secondary: [u8; 3],
    pub rgb_tertiary: [u8; 3],
}

impl Default for ColorPalette {
    fn default() -> Self {
        Self {
            primary: "#4A9EFF".to_string(),
            secondary: "#B74BD9".to_string(),
            tertiary: "#14B8A6".to_string(),
            background: "#070B14".to_string(),
            glow: "rgba(74, 158, 255, 0.45)".to_string(),
            rgb_primary: [74, 158, 255],
            rgb_secondary: [183, 75, 217],
            rgb_tertiary: [20, 184, 166],
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum AudioQuality {
    Lossless,
    Nq,
    Lq,
}

impl Default for AudioQuality {
    fn default() -> Self {
        Self::Lossless
    }
}

impl AudioQuality {
    pub fn as_api_str(&self) -> &'static str {
        match self {
            AudioQuality::Lossless => "lossless",
            AudioQuality::Nq => "nq",
            AudioQuality::Lq => "lq",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    #[serde(default = "default_true")]
    pub auto_best_quality: bool,
    #[serde(default)]
    pub quality: AudioQuality,
    #[serde(default = "default_mobile_quality")]
    pub mobile_quality: AudioQuality,
    #[serde(default)]
    pub wifi_only_download: bool,
    #[serde(default)]
    pub eco_mode: bool,
    #[serde(default)]
    pub perf_light: bool,
    #[serde(default = "default_auto")]
    pub graphics_mode: String,
    #[serde(default)]
    pub lyrics_offset_ms: i32,
    #[serde(default = "default_true")]
    pub haptics_enabled: bool,
    #[serde(default = "default_true")]
    pub eq_enabled: bool,
    #[serde(default)]
    pub loudness_norm: bool,
    #[serde(default = "default_true")]
    pub lock_portrait: bool,
    #[serde(default)]
    pub crossfade_ms: u32,
    #[serde(default)]
    pub custom_theme_enabled: bool,
    #[serde(default = "default_accent")]
    pub accent_color: String,
    #[serde(default = "default_true")]
    pub dynamic_cover_aura: bool,
    #[serde(default = "default_glass_blur")]
    pub glass_blur: f32,
    #[serde(default = "default_glass_edge")]
    pub glass_edge: u32,
    #[serde(default = "default_glass_dark")]
    pub glass_dark: u32,
    #[serde(default = "default_true")]
    pub liquid_refraction: bool,
    #[serde(default = "default_true")]
    pub fluid_shader: bool,
    #[serde(default)]
    pub snowfall_enabled: bool,
    #[serde(default)]
    pub auto_liker_enabled: bool,
    #[serde(default = "default_font")]
    pub font_family: String,
    #[serde(default = "default_ui_scale")]
    pub ui_scale: f32,
    #[serde(default = "default_eq")]
    pub eq_preset: String,
    #[serde(default)]
    pub eq_bands: [i16; 5],
    #[serde(default)]
    pub hide_explicit_badge: bool,
    #[serde(default)]
    pub vibe_mood: String,
    #[serde(default)]
    pub vibe_energy: String,
    #[serde(default)]
    pub vibe_diversity: String,
    #[serde(default = "default_all")]
    pub vibe_language: String,
    #[serde(default = "default_all")]
    pub vibe_activity: String,
}

fn default_true() -> bool {
    true
}
fn default_mobile_quality() -> AudioQuality {
    AudioQuality::Nq
}
fn default_all() -> String {
    "all".to_string()
}
fn default_auto() -> String {
    "auto".to_string()
}
fn default_accent() -> String {
    "#48A9FF".to_string()
}
fn default_glass_blur() -> f32 {
    1.0
}
fn default_glass_edge() -> u32 {
    39
}
fn default_glass_dark() -> u32 {
    30
}
fn default_font() -> String {
    "system".to_string()
}
fn default_ui_scale() -> f32 {
    1.0
}
fn default_eq() -> String {
    "flat".to_string()
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            auto_best_quality: true,
            quality: AudioQuality::Lossless,
            mobile_quality: AudioQuality::Nq,
            wifi_only_download: false,
            eco_mode: false,
            perf_light: false,
            graphics_mode: default_auto(),
            lyrics_offset_ms: 0,
            haptics_enabled: true,
            eq_enabled: true,
            loudness_norm: false,
            lock_portrait: true,
            crossfade_ms: 0,
            custom_theme_enabled: false,
            accent_color: default_accent(),
            dynamic_cover_aura: true,
            glass_blur: default_glass_blur(),
            glass_edge: default_glass_edge(),
            glass_dark: default_glass_dark(),
            liquid_refraction: true,
            fluid_shader: true,
            snowfall_enabled: false,
            auto_liker_enabled: false,
            font_family: default_font(),
            ui_scale: default_ui_scale(),
            eq_preset: default_eq(),
            eq_bands: [0, 0, 0, 0, 0],
            hide_explicit_badge: false,
            vibe_mood: "all".to_string(),
            vibe_energy: "all".to_string(),
            vibe_diversity: "default".to_string(),
            vibe_language: "all".to_string(),
            vibe_activity: "all".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OfflineTrack {
    pub track: Track,
    pub file_path: String,
    pub codec: String,
    pub bitrate_kbps: u32,
    pub size_bytes: u64,
    pub downloaded_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadEvent {
    pub track_id: String,
    pub title: String,
    pub status: String, // "queued" | "downloading" | "decrypting" | "tagging" | "done" | "error"
    pub progress: f32,  // 0.0..=1.0
    pub codec: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ResolvedStream {
    pub url: String,
    pub codec: String,
    pub bitrate_kbps: u32,
    pub encryption_key_hex: Option<String>,
    pub is_preview: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamMetaResponse {
    pub track_id: String,
    pub stream_url: String,
    pub codec: String,
    pub bitrate_kbps: u32,
    pub is_preview: bool,
    pub offline: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VibeBatch {
    pub session_id: Option<String>,
    pub batch_id: Option<String>,
    pub tracks: Vec<Track>,
    #[serde(default)]
    pub promo_ban: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceCodeSession {
    pub device_code: String,
    pub user_code: String,
    pub verification_url: String,
    pub interval: u64,
    pub expires_in: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackSnapshot {
    #[serde(default)]
    pub queue: Vec<Track>,
    #[serde(default)]
    pub queue_index: i32,
    #[serde(default)]
    pub position_ms: u64,
    #[serde(default)]
    pub source_title: String,
    #[serde(default)]
    pub is_vibe_mode: bool,
    #[serde(default)]
    pub vibe_session_id: Option<String>,
    #[serde(default)]
    pub vibe_batch_id: Option<String>,
    #[serde(default)]
    pub shuffle: bool,
    #[serde(default)]
    pub repeat: String,
    #[serde(default)]
    pub speed_idx: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CacheStats {
    pub stream_bytes: u64,
    pub stream_count: usize,
    pub cover_bytes: u64,
    pub cover_count: usize,
    pub offline_bytes: u64,
    pub offline_count: usize,
}

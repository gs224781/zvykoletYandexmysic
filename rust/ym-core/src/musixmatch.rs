use crate::crypto::sign_musixmatch_url;
use crate::models::{LyricLine, LyricsResponse};
use crate::yandex_api::parse_lrc;
use reqwest::Client;
use serde_json::Value;
use std::time::Duration;

const MUSIXMATCH_BASE: &str = "https://apic.musixmatch.com/ws/1.1/";
const DEFAULT_MXM_TOKEN: &str = "250721b994519ea801e6582aeb61c797d5cecb501ed93b6c22e42d";

/// Fetches synchronized LRC or plain lyrics from the open LRCLIB database (fast, free, zero key).
/// `language` is an optional two-letter code (e.g. "ru", "en") used to prefer the
/// matching translation when one is available.
pub async fn fetch_lrclib_lyrics(
    http: &Client,
    track_name: &str,
    artist_name: &str,
    duration_sec: Option<u64>,
    language: Option<&str>,
) -> Option<LyricsResponse> {
    let t = track_name.trim();
    let a = artist_name.trim();
    if t.is_empty() || a.is_empty() {
        return None;
    }
    let mut url = format!(
        "https://lrclib.net/api/get?track_name={}&artist_name={}",
        urlencoding::encode(t),
        urlencoding::encode(a),
    );
    if let Some(dur) = duration_sec.filter(|&d| d > 0) {
        url.push_str(&format!("&duration={}", dur));
    }
    if let Some(lang) = language.filter(|l| !l.is_empty()) {
        url.push_str(&format!("&lang={}", lang));
    }
    let resp = http
        .get(&url)
        .timeout(Duration::from_secs(6))
        .header("User-Agent", "YandexMusicLiquidRust/1.0.2 (https://github.com/Olegu621)")
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let val: Value = resp.json().await.ok()?;
    if let Some(synced) = val.get("syncedLyrics").and_then(|v| v.as_str()) {
        let lines = parse_lrc(synced);
        if !lines.is_empty() {
            return Some(LyricsResponse {
                synced: true,
                source: "LRCLIB Sync".to_string(),
                lines,
                plain: val
                    .get("plainLyrics")
                    .and_then(|v| v.as_str())
                    .map(String::from)
                    .or_else(|| Some(synced.to_string())),
                language: language.map(|l| l.to_string()).filter(|s| !s.is_empty()),
            });
        }
    }
    if let Some(plain) = val
        .get("plainLyrics")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(LyricsResponse {
            synced: false,
            source: "LRCLIB".to_string(),
            lines: Vec::new(),
            plain: Some(plain.to_string()),
            language: language.map(|l| l.to_string()).filter(|s| !s.is_empty()),
        });
    }
    None
}

/// Fetches synchronized lyrics from Musixmatch.
pub async fn fetch_musixmatch_lyrics(
    http: &Client,
    track_name: &str,
    artist_name: &str,
    duration_sec: Option<u64>,
    language: Option<&str>,
) -> Option<LyricsResponse> {
    let mut query = format!(
        "macro.subtitles.get?app_id=android-player-v1.0&country=ru&format=json&usertoken={}&q_track={}&q_artist={}&subtitle_format=lrc&page_size=1&optional_calls=track.richsync&scrobbling_package=ru.yandex.music",
        DEFAULT_MXM_TOKEN,
        urlencoding::encode(track_name),
        urlencoding::encode(artist_name),
    );
    if let Some(dur) = duration_sec {
        if dur > 0 {
            query.push_str(&format!("&f_subtitle_length={}&q_duration={}", dur, dur));
        }
    }

    let signed = sign_musixmatch_url(&query).ok()?;
    let url = format!("{}{}", MUSIXMATCH_BASE, signed);

    let resp = http
        .get(&url)
        .header(
            "User-Agent",
            "Dalvik/2.1.0 (Linux; U; Android 13; Pixel 7 Build/TQ3A.230901.001)",
        )
        .header("x-mxm-endpoint", "default")
        .header(
            "Cookie",
            "x-mxm-token-guid=7a3f9c2e1b4d8a60; mxm-encrypted-token=; x-mxm-user-id=mxm:liquidrust",
        )
        .send()
        .await
        .ok()?;

    if !resp.status().is_success() {
        return None;
    }

    let json: Value = resp.json().await.ok()?;
    let calls = json.pointer("/message/body/macro_calls")?;

    // 1. Try synced LRC subtitles
    if let Some(sub_body) = calls
        .pointer("/track.subtitles.get/message/body/subtitle_list/0/subtitle/subtitle_body")
        .and_then(|v| v.as_str())
    {
        let lines = parse_lrc(sub_body);
        if !lines.is_empty() {
            return Some(LyricsResponse {
                synced: true,
                source: "Musixmatch Sync".to_string(),
                lines,
                plain: Some(sub_body.to_string()),
                language: language.map(|l| l.to_string()).filter(|s| !s.is_empty()),
            });
        }
        let dfxp_lines = parse_dfxp(sub_body);
        if !dfxp_lines.is_empty() {
            return Some(LyricsResponse {
                synced: true,
                source: "Musixmatch DFXP".to_string(),
                lines: dfxp_lines,
                plain: None,
                language: language.map(|l| l.to_string()).filter(|s| !s.is_empty()),
            });
        }
    }

    // 2. Fallback to plain lyrics
    if let Some(lyrics_body) = calls
        .pointer("/track.lyrics.get/message/body/lyrics/lyrics_body")
        .and_then(|v| v.as_str())
    {
        let cleaned = lyrics_body
            .split("*******")
            .next()
            .unwrap_or(lyrics_body)
            .trim()
            .to_string();
        if !cleaned.is_empty() {
            return Some(LyricsResponse {
                synced: false,
                source: "Musixmatch".to_string(),
                lines: Vec::new(),
                plain: Some(cleaned),
                language: language.map(|l| l.to_string()).filter(|s| !s.is_empty()),
            });
        }
    }

    None
}

fn parse_dfxp(xml: &str) -> Vec<LyricLine> {
    let mut lines = Vec::new();
    let mut cursor = xml;
    while let Some(p_idx) = cursor.find("<p ") {
        cursor = &cursor[p_idx..];
        let Some(tag_end) = cursor.find('>') else {
            break;
        };
        let header = &cursor[..tag_end];
        let Some(close_idx) = cursor.find("</p>") else {
            break;
        };
        let text = cursor[tag_end + 1..close_idx]
            .replace("<br/>", " ")
            .replace("<br />", " ")
            .trim()
            .to_string();
        if let Some(begin_pos) = header.find("begin=\"") {
            let rest = &header[begin_pos + 7..];
            if let Some(q_end) = rest.find('"') {
                if let Some(ms) = parse_hms_ms(&rest[..q_end]) {
                    if !text.is_empty() {
                        lines.push(LyricLine { time_ms: ms, text });
                    }
                }
            }
        }
        cursor = &cursor[close_idx + 4..];
    }
    lines.sort_by_key(|l| l.time_ms);
    lines
}

fn parse_hms_ms(s: &str) -> Option<u64> {
    let parts: Vec<&str> = s.split(':').collect();
    if parts.len() == 3 {
        let h: u64 = parts[0].parse().ok()?;
        let m: u64 = parts[1].parse().ok()?;
        let mut sp = parts[2].split('.');
        let sec: u64 = sp.next()?.parse().ok()?;
        let ms: u64 = sp
            .next()
            .and_then(|f| format!("{:0<3}", &f[..f.len().min(3)]).parse().ok())
            .unwrap_or(0);
        Some((h * 3600 + m * 60 + sec) * 1000 + ms)
    } else {
        None
    }
}

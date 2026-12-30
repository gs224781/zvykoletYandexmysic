use crate::crypto::decrypt_yandex_encraw_at_offset;
use crate::models::{AudioQuality, DownloadEvent, OfflineTrack, Track};
use crate::storage::AppStorage;
use crate::yandex_api::YandexMusicClient;
use chrono::Utc;
use futures_util::StreamExt;
use id3::frame::{Picture, PictureType};
use id3::{Tag, TagLike, Version};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::io::AsyncWriteExt;
use tokio::sync::{broadcast, RwLock};

/// Offline track downloader in pure Rust with O(1) streaming RAM usage and instant cancellation:
/// Streams & decrypts AES-128-CTR (`encraw`) chunk-by-chunk directly to disk,
/// caches offline cover art + lyrics, embeds ID3v2 tags (for MP3), and registers in offline library.
pub async fn download_track_offline(
    api: Arc<YandexMusicClient>,
    storage: Arc<AppStorage>,
    events_tx: broadcast::Sender<DownloadEvent>,
    active_downloads: Arc<RwLock<HashMap<String, DownloadEvent>>>,
    track: Track,
    quality: AudioQuality,
    cancel_flag: Arc<AtomicBool>,
) -> Result<OfflineTrack, String> {
    let tid = track.id.clone();
    let title = track.title.clone();

    let emit = |status: &str, progress: f32, codec: Option<String>, error: Option<String>| {
        let ev = DownloadEvent {
            track_id: tid.clone(),
            title: title.clone(),
            status: status.to_string(),
            progress,
            codec,
            error,
        };
        let active_ref = active_downloads.clone();
        let tid_c = tid.clone();
        let terminal = matches!(status, "done" | "error" | "cancelled");
        let ev_clone = ev.clone();
        tokio::spawn(async move {
            let mut map = active_ref.write().await;
            if terminal {
                map.remove(&tid_c);
            } else {
                map.insert(tid_c, ev_clone);
            }
        });
        let _ = events_tx.send(ev);
    };

    if cancel_flag.load(Ordering::Relaxed) {
        emit("cancelled", 0.0, None, None);
        return Err("Cancelled".to_string());
    }

    // Atomic per-track deduplication: prevent concurrent downloads from racing on the same `.part` file!
    {
        let mut map = active_downloads.write().await;
        if map.contains_key(&tid) {
            return Err("Already downloading".to_string());
        }
        map.insert(
            tid.clone(),
            DownloadEvent {
                track_id: tid.clone(),
                title: title.clone(),
                status: "queued".to_string(),
                progress: 0.02,
                codec: None,
                error: None,
            },
        );
    }

    emit("queued", 0.02, None, None);

    let token = storage.get_token().await;
    let resolved = api
        .resolve_stream(token.as_deref(), &tid, quality)
        .await
        .map_err(|e| {
            emit("error", 0.0, None, Some(e.to_string()));
            e.to_string()
        })?;

    if cancel_flag.load(Ordering::Relaxed) {
        emit("cancelled", 0.0, Some(resolved.codec.clone()), None);
        return Err("Cancelled".to_string());
    }

    let codec_low = resolved.codec.to_ascii_lowercase();
    let ext = if codec_low.contains("mp4") {
        "m4a"
    } else if codec_low.contains("flac") {
        "flac"
    } else if codec_low.contains("aac") {
        "aac"
    } else {
        "mp3"
    };

    emit("downloading", 0.06, Some(resolved.codec.clone()), None);

    // Use `stream_http()` (no total timeout, only connect+read timeouts) so 50 MB FLAC downloads survive 3G/4G!
    let resp = api
        .stream_http()
        .get(&resolved.url)
        .send()
        .await
        .map_err(|e| {
            emit("error", 0.0, Some(resolved.codec.clone()), Some(e.to_string()));
            e.to_string()
        })?;

    if !resp.status().is_success() {
        let msg = format!("Download HTTP {}", resp.status());
        emit("error", 0.0, Some(resolved.codec.clone()), Some(msg.clone()));
        return Err(msg);
    }

    let artists_str = if track.artists.is_empty() {
        "Unknown Artist".to_string()
    } else {
        track
            .artists
            .iter()
            .map(|a| a.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };

    let safe_name = sanitize_filename(&format!("{} - {}", artists_str, track.title));
    let out_path: PathBuf = storage.music_dir.join(format!("{}.{}", safe_name, ext));
    let tmp_path: PathBuf = storage.music_dir.join(format!("{}.{}.part", safe_name, ext));

    let mut file = tokio::fs::File::create(&tmp_path).await.map_err(|e| {
        emit("error", 0.06, Some(resolved.codec.clone()), Some(e.to_string()));
        e.to_string()
    })?;

    let total_len = resp.content_length().unwrap_or(0);
    let mut written: u64 = 0;
    let mut stream = resp.bytes_stream();
    let mut last_emit = 0.06f32;

    while let Some(chunk_res) = stream.next().await {
        if cancel_flag.load(Ordering::Relaxed) {
            drop(file);
            let _ = tokio::fs::remove_file(&tmp_path).await;
            emit("cancelled", last_emit, Some(resolved.codec.clone()), None);
            return Err("Cancelled".to_string());
        }

        let mut buf = chunk_res
            .map_err(|e| {
                emit("error", last_emit, Some(resolved.codec.clone()), Some(e.to_string()));
                e.to_string()
            })?
            .to_vec();

        if let Some(hex_key) = &resolved.encryption_key_hex {
            if let Err(e) = decrypt_yandex_encraw_at_offset(&mut buf, hex_key, written) {
                drop(file);
                let _ = tokio::fs::remove_file(&tmp_path).await;
                emit("error", last_emit, Some(resolved.codec.clone()), Some(e.to_string()));
                return Err(e.to_string());
            }
        }

        if let Err(e) = file.write_all(&buf).await {
            drop(file);
            let _ = tokio::fs::remove_file(&tmp_path).await;
            emit("error", last_emit, Some(resolved.codec.clone()), Some(e.to_string()));
            return Err(e.to_string());
        }

        written += buf.len() as u64;
        if total_len > 0 {
            let p = 0.06 + 0.84 * ((written as f32) / (total_len as f32)).min(1.0);
            if p - last_emit >= 0.05 {
                last_emit = p;
                emit("downloading", p, Some(resolved.codec.clone()), None);
            }
        }
    }

    if let Err(e) = file.flush().await {
        drop(file);
        let _ = tokio::fs::remove_file(&tmp_path).await;
        emit("error", 0.90, Some(resolved.codec.clone()), Some(e.to_string()));
        return Err(e.to_string());
    }
    drop(file);

    if let Err(e) = tokio::fs::rename(&tmp_path, &out_path).await {
        let _ = tokio::fs::remove_file(&tmp_path).await;
        emit("error", 0.91, Some(resolved.codec.clone()), Some(e.to_string()));
        return Err(e.to_string());
    }

    // Download & persist cover art for offline playback (survives Airplane Mode & cache clears!)
    let mut cover_data_600: Option<Vec<u8>> = None;
    if let Some(uri) = &track.cover_uri {
        let clean = uri.trim_start_matches("https://").trim_start_matches("http://");
        let url_600 = format!("https://{}", clean.replace("%%", "600x600"));
        if let Ok(resp) = api.http().get(&url_600).send().await {
            if resp.status().is_success() {
                if let Ok(b) = resp.bytes().await {
                    storage.save_offline_cover(clean, "600x600", &b).await;
                    cover_data_600 = Some(b.to_vec());
                }
            }
        }
        let url_100 = format!("https://{}", clean.replace("%%", "100x100"));
        if let Ok(resp) = api.http().get(&url_100).send().await {
            if resp.status().is_success() {
                if let Ok(b) = resp.bytes().await {
                    storage.save_offline_cover(clean, "100x100", &b).await;
                }
            }
        }
    }

    // Opportunistically cache lyrics for offline karaoke
    if storage.get_cached_lyrics(&tid).await.is_none() {
        if let Ok(lyr) = api.fetch_yandex_lyrics(token.as_deref(), &tid).await {
            if !lyr.lines.is_empty() || lyr.plain.is_some() {
                storage.save_cached_lyrics(&tid, &lyr).await;
            }
        }
    }

    // Embed ID3v2 tags + cover artwork for MP3 files (pure Rust, zero ffmpeg required)
    if ext == "mp3" {
        emit("tagging", 0.94, Some(resolved.codec.clone()), None);
        let cover_data = cover_data_600;
        let path_clone = out_path.clone();
        let track_clone = track.clone();
        let artists_clone = artists_str.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let mut tag = Tag::read_from_path(&path_clone).unwrap_or_else(|_| Tag::new());
            tag.set_title(&track_clone.title);
            tag.set_artist(&artists_clone);
            if let Some(alb) = track_clone.albums.first() {
                tag.set_album(&alb.title);
                if let Some(y) = alb.year {
                    tag.set_year(y);
                }
                if let Some(g) = &alb.genre {
                    tag.set_genre(g);
                }
            }
            if let Some(img) = cover_data {
                tag.add_frame(Picture {
                    mime_type: "image/jpeg".to_string(),
                    picture_type: PictureType::CoverFront,
                    description: "Cover".to_string(),
                    data: img,
                });
            }
            let _ = tag.write_to_path(&path_clone, Version::Id3v23);
        })
        .await;
    }

    let size_bytes = tokio::fs::metadata(&out_path)
        .await
        .map(|m| m.len())
        .unwrap_or(written);

    let mut saved_track = track;
    saved_track.offline = true;

    let offline = OfflineTrack {
        track: saved_track,
        file_path: out_path.to_string_lossy().to_string(),
        codec: resolved.codec.clone(),
        bitrate_kbps: resolved.bitrate_kbps,
        size_bytes,
        downloaded_at: Utc::now().timestamp(),
    };

    storage.upsert_offline_track(offline.clone()).await;
    emit("done", 1.0, Some(resolved.codec), None);
    Ok(offline)
}

fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\n' | '\r' => '_',
            _ => c,
        })
        .collect();
    cleaned.trim().chars().take(120).collect()
}

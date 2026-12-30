use aes::cipher::{KeyIvInit, StreamCipher, StreamCipherSeek};
use base64::Engine;
use chrono::Utc;
use hmac::{Hmac, Mac};
use md5::{Digest as Md5Digest, Md5};
use sha1::Sha1;
use sha2::Sha256;
use thiserror::Error;

type HmacSha256 = Hmac<Sha256>;
type HmacSha1 = Hmac<Sha1>;
type Aes128Ctr = ctr::Ctr128BE<aes::Aes128>;

/// Yandex Music `/get-file-info` HMAC-SHA256 signing key.
pub const YANDEX_FILE_INFO_SECRET: &str = "kzqU4XhfCaY6B6JTHODeq5";

/// Yandex Music `/tracks/{id}/lyrics` HMAC-SHA256 signing key.
pub const YANDEX_LYRICS_SECRET: &str = "p93jhgh689SBReK6ghtw62";

/// Yandex Music legacy XML download-info MD5 salt.
pub const YANDEX_DOWNLOAD_MD5_SALT: &str = "XGRlBW9FXlekgbPrRHuSiA";

/// Musixmatch mobile client HMAC-SHA1 signing key.
pub const MUSIXMATCH_SECRET: &str = "967Pn4)N3&R_GBg5$b('";

#[derive(Debug, Error)]
pub enum CryptoError {
    #[error("Invalid hex key: {0}")]
    InvalidHex(String),
    #[error("Invalid AES-128 key length: expected 16 bytes, got {0}")]
    InvalidKeyLen(usize),
    #[error("HMAC error: {0}")]
    Hmac(String),
}

/// Generates the HMAC-SHA256 signature for Yandex Music `/get-file-info`.
/// Base64 output with trailing `=` removed.
pub fn sign_yandex_file_info(
    ts: i64,
    track_id: &str,
    quality: &str,
    codecs: &[&str],
    transports: &str,
) -> Result<String, CryptoError> {
    let payload = format!("{}{}{}{}{}", ts, track_id, quality, codecs.concat(), transports);
    let mut mac = HmacSha256::new_from_slice(YANDEX_FILE_INFO_SECRET.as_bytes())
        .map_err(|e| CryptoError::Hmac(e.to_string()))?;
    mac.update(payload.as_bytes());
    let result = mac.finalize().into_bytes();
    let b64 = base64::engine::general_purpose::STANDARD.encode(result);
    Ok(b64.trim_end_matches('=').to_string())
}

/// Generates HMAC-SHA256 signature for Yandex Music `/tracks/{id}/lyrics`.
pub fn sign_yandex_lyrics(track_id: &str, ts: i64) -> Result<String, CryptoError> {
    let payload = format!("{}{}", track_id, ts);
    let mut mac = HmacSha256::new_from_slice(YANDEX_LYRICS_SECRET.as_bytes())
        .map_err(|e| CryptoError::Hmac(e.to_string()))?;
    mac.update(payload.as_bytes());
    let result = mac.finalize().into_bytes();
    Ok(base64::engine::general_purpose::STANDARD.encode(result))
}

/// Generates MD5 hash for legacy Yandex Music XML `download-info` direct MP3/AAC URLs.
pub fn sign_yandex_legacy_download(path: &str, s: &str) -> String {
    let trimmed_path = path.strip_prefix('/').unwrap_or(path);
    let mut hasher = Md5::new();
    hasher.update(YANDEX_DOWNLOAD_MD5_SALT.as_bytes());
    hasher.update(trimmed_path.as_bytes());
    hasher.update(s.as_bytes());
    hex::encode(hasher.finalize())
}

/// Decrypts Yandex `encraw` audio bytes in-place using AES-128-CTR with an all-zero 128-bit IV.
pub fn decrypt_yandex_encraw_in_place(data: &mut [u8], hex_key: &str) -> Result<(), CryptoError> {
    decrypt_yandex_encraw_at_offset(data, hex_key, 0)
}

/// Decrypts a slice of Yandex `encraw` audio bytes starting at `byte_offset` in-place.
/// Enables O(1) seekable HTTP Range (`206 Partial Content`) audio streaming in Rust!
pub fn decrypt_yandex_encraw_at_offset(
    data: &mut [u8],
    hex_key: &str,
    byte_offset: u64,
) -> Result<(), CryptoError> {
    let key_bytes = hex::decode(hex_key.trim()).map_err(|e| CryptoError::InvalidHex(e.to_string()))?;
    if key_bytes.len() != 16 {
        return Err(CryptoError::InvalidKeyLen(key_bytes.len()));
    }
    let iv = [0u8; 16];
    let mut cipher = Aes128Ctr::new(key_bytes.as_slice().into(), &iv.into());
    if byte_offset > 0 {
        cipher.seek(byte_offset);
    }
    cipher.apply_keystream(data);
    Ok(())
}

/// Signs a Musixmatch relative API URL using HMAC-SHA1 with the `yMMdd` date suffix.
pub fn sign_musixmatch_url(original_url: &str) -> Result<String, CryptoError> {
    let now = Utc::now();
    let y = now.format("%Y").to_string();
    let last_digit = y.chars().last().unwrap_or('6');
    let mmdd = now.format("%m%d").to_string();
    let url_with_date = format!("{}{}{}", original_url, last_digit, mmdd);

    let mut mac = HmacSha1::new_from_slice(MUSIXMATCH_SECRET.as_bytes())
        .map_err(|e| CryptoError::Hmac(e.to_string()))?;
    mac.update(url_with_date.as_bytes());
    let sig_bytes = mac.finalize().into_bytes();
    let b64 = base64::engine::general_purpose::STANDARD.encode(sig_bytes);
    let encoded = urlencoding::encode(&b64);
    let sep = if original_url.contains('?') { "&" } else { "?" };
    Ok(format!("{}{}signature={}&signature_protocol=sha1", original_url, sep, encoded))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sign_file_info_deterministic() {
        let codecs = ["flac", "aac", "he-aac", "mp3", "flac-mp4", "aac-mp4", "he-aac-mp4"];
        let sig = sign_yandex_file_info(1700000000, "159811486", "lossless", &codecs, "encraw").unwrap();
        assert_eq!(sig.len(), 43);
        assert!(!sig.ends_with('='));
    }

    #[test]
    fn test_aes_ctr_roundtrip_and_seek() {
        let key = "00112233445566778899aabbccddeeff";
        let plain = b"Yandex Liquid Glass Rust Lossless Audio Stream Test Payload 1234567890!".to_vec();
        let mut encrypted = plain.clone();
        decrypt_yandex_encraw_in_place(&mut encrypted, key).unwrap();
        assert_ne!(encrypted, plain);

        // Full decrypt
        let mut decrypted = encrypted.clone();
        decrypt_yandex_encraw_in_place(&mut decrypted, key).unwrap();
        assert_eq!(decrypted, plain);

        // Partial Range seek decrypt at offset 23
        let mut slice = encrypted[23..55].to_vec();
        decrypt_yandex_encraw_at_offset(&mut slice, key, 23).unwrap();
        assert_eq!(&slice[..], &plain[23..55]);
    }

    #[test]
    fn test_legacy_md5_sign() {
        let sig = sign_yandex_legacy_download("/get-mp3/abc/123", "salt99");
        assert_eq!(sig.len(), 32);
    }

    #[test]
    fn test_musixmatch_sign() {
        let signed = sign_musixmatch_url("macro.subtitles.get?q_track=Test").unwrap();
        assert!(signed.contains("&signature="));
        assert!(signed.ends_with("&signature_protocol=sha1"));
    }
}

use crate::models::ColorPalette;
use image::imageops::FilterType;
use std::collections::{HashMap, VecDeque};
use tokio::sync::RwLock;

const MAX_PALETTES: usize = 192;

/// Extracts a rich 4-color Liquid Glass aura palette from album cover bytes with bounded LRU cache.
pub struct PaletteCache {
    cache: RwLock<(HashMap<String, ColorPalette>, VecDeque<String>)>,
}

impl PaletteCache {
    pub fn new() -> Self {
        Self {
            cache: RwLock::new((HashMap::new(), VecDeque::new())),
        }
    }

    pub async fn get(&self, key: &str) -> Option<ColorPalette> {
        self.cache.read().await.0.get(key).cloned()
    }

    pub async fn insert(&self, key: String, palette: ColorPalette) {
        let mut guard = self.cache.write().await;
        let (ref mut map, ref mut lru) = *guard;
        if map.contains_key(&key) {
            map.insert(key, palette);
            return;
        }
        while map.len() >= MAX_PALETTES {
            if let Some(old) = lru.pop_front() {
                map.remove(&old);
            } else {
                break;
            }
        }
        lru.push_back(key.clone());
        map.insert(key, palette);
    }

    pub async fn clear(&self) {
        let mut guard = self.cache.write().await;
        guard.0.clear();
        guard.1.clear();
    }
}

pub fn extract_palette_from_bytes(bytes: &[u8]) -> ColorPalette {
    let Ok(img) = image::load_from_memory(bytes) else {
        return ColorPalette::default();
    };
    let small = img.resize_exact(28, 28, FilterType::Triangle).to_rgb8();

    // Bucket pixels into quantized 4-bit-per-channel color bins
    let mut buckets: HashMap<(u8, u8, u8), (u64, u64, u64, u64)> = HashMap::new();
    for pixel in small.pixels() {
        let [r, g, b] = pixel.0;
        let key = (r >> 4, g >> 4, b >> 4);
        let entry = buckets.entry(key).or_insert((0, 0, 0, 0));
        entry.0 += r as u64;
        entry.1 += g as u64;
        entry.2 += b as u64;
        entry.3 += 1;
    }

    let mut candidates: Vec<([u8; 3], f32, f32, u64)> = buckets
        .into_values()
        .map(|(sr, sg, sb, count)| {
            let r = (sr / count) as u8;
            let g = (sg / count) as u8;
            let b = (sb / count) as u8;
            let (_h, s, l) = rgb_to_hsl(r, g, b);
            // Vibrance score: reward saturated, mid-luminance colors that glow beautifully on dark glass
            let lum_factor = 1.0 - ((l - 0.52).abs() * 1.9).min(0.95);
            let score = (count as f32).sqrt() * (0.25 + s * 2.4) * (0.2 + lum_factor);
            ([r, g, b], score, s, count)
        })
        .collect();

    candidates.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));

    let primary_raw = candidates
        .first()
        .map(|c| c.0)
        .unwrap_or([74, 158, 255]);

    // Pick secondary color sufficiently distinct in RGB space
    let secondary_raw = candidates
        .iter()
        .skip(1)
        .find(|c| color_dist(c.0, primary_raw) > 78.0)
        .map(|c| c.0)
        .unwrap_or_else(|| shift_hue(primary_raw, 48.0));

    let tertiary_raw = candidates
        .iter()
        .skip(1)
        .find(|c| color_dist(c.0, primary_raw) > 70.0 && color_dist(c.0, secondary_raw) > 70.0)
        .map(|c| c.0)
        .unwrap_or_else(|| shift_hue(primary_raw, -54.0));

    let primary = boost_for_glass(primary_raw, 0.56);
    let secondary = boost_for_glass(secondary_raw, 0.48);
    let tertiary = boost_for_glass(tertiary_raw, 0.40);

    // Rich deep tinted obsidian background
    let bg = [
        ((primary[0] as f32) * 0.08 + 6.0) as u8,
        ((primary[1] as f32) * 0.08 + 8.0) as u8,
        ((primary[2] as f32) * 0.09 + 14.0) as u8,
    ];

    ColorPalette {
        primary: to_hex(primary),
        secondary: to_hex(secondary),
        tertiary: to_hex(tertiary),
        background: to_hex(bg),
        glow: format!("rgba({}, {}, {}, 0.48)", primary[0], primary[1], primary[2]),
        rgb_primary: primary,
        rgb_secondary: secondary,
        rgb_tertiary: tertiary,
    }
}

fn color_dist(a: [u8; 3], b: [u8; 3]) -> f32 {
    let dr = a[0] as f32 - b[0] as f32;
    let dg = a[1] as f32 - b[1] as f32;
    let db = a[2] as f32 - b[2] as f32;
    (dr * dr + dg * dg + db * db).sqrt()
}

fn boost_for_glass(rgb: [u8; 3], target_l: f32) -> [u8; 3] {
    let (h, s, l) = rgb_to_hsl(rgb[0], rgb[1], rgb[2]);
    let s2 = (s * 1.18).clamp(0.32, 0.92);
    let l2 = (l * 0.5 + target_l * 0.5).clamp(0.34, 0.68);
    hsl_to_rgb(h, s2, l2)
}

fn shift_hue(rgb: [u8; 3], deg: f32) -> [u8; 3] {
    let (h, s, l) = rgb_to_hsl(rgb[0], rgb[1], rgb[2]);
    let h2 = (h + deg).rem_euclid(360.0);
    hsl_to_rgb(h2, s.clamp(0.35, 0.85), l.clamp(0.35, 0.62))
}

fn to_hex(rgb: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2])
}

fn rgb_to_hsl(r: u8, g: u8, b: u8) -> (f32, f32, f32) {
    let rf = r as f32 / 255.0;
    let gf = g as f32 / 255.0;
    let bf = b as f32 / 255.0;
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let l = (max + min) * 0.5;
    let d = max - min;
    if d < 1e-5 {
        return (0.0, 0.0, l);
    }
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let h = if (max - rf).abs() < 1e-5 {
        ((gf - bf) / d + if gf < bf { 6.0 } else { 0.0 }) * 60.0
    } else if (max - gf).abs() < 1e-5 {
        ((bf - rf) / d + 2.0) * 60.0
    } else {
        ((rf - gf) / d + 4.0) * 60.0
    };
    (h, s, l)
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> [u8; 3] {
    if s < 1e-5 {
        let v = (l * 255.0).round().clamp(0.0, 255.0) as u8;
        return [v, v, v];
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let hk = h / 360.0;
    let hue2rgb = |mut t: f32| -> f32 {
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        if t < 1.0 / 6.0 {
            return p + (q - p) * 6.0 * t;
        }
        if t < 0.5 {
            return q;
        }
        if t < 2.0 / 3.0 {
            return p + (q - p) * (2.0 / 3.0 - t) * 6.0;
        }
        p
    };
    [
        (hue2rgb(hk + 1.0 / 3.0) * 255.0).round().clamp(0.0, 255.0) as u8,
        (hue2rgb(hk) * 255.0).round().clamp(0.0, 255.0) as u8,
        (hue2rgb(hk - 1.0 / 3.0) * 255.0).round().clamp(0.0, 255.0) as u8,
    ]
}

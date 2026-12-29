//! Zero-key Movies & Series backend:
//! - Cinemeta (`https://v3-cinemeta.strem.io`) for catalogs, search, metadata, IMDb ratings, & episode lists.
//! - Direct MovieBox mobile BFF client (signed requests, visitor JWT, multi-host fallback, no Stremio/Nuvio server).
//! - Local persistence for Watchlist, Continue Watching progress, manual MovieBox overrides, and per-section Search History.

use crate::anime::AnimeStream;
use crate::app_paths;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const CINEMETA_BASE: &str = "https://v3-cinemeta.strem.io";
pub const MOVIEBOX_USER_AGENT: &str = "com.community.oneroom/50020121 (Linux; U; Android 13; en_US; 23078RKD5C; Build/TQ2A.230405.003; Cronet/135.0.7012.3)";
pub const MOVIEBOX_REFERER: &str = "https://sportslive.wine";
const MOVIEBOX_APP_ID: &str = "4U01pxRu278GqCZKY9";
const MOVIEBOX_VERSION_NAME: &str = "4.0.01.0813.03";

pub const DEFAULT_MOVIEBOX_HOSTS: &[&str] = &[
    "https://apig.inmoviebox.com",
    "https://api6.aoneroom.com",
    "https://api5.aoneroom.com",
    "https://api4.aoneroom.com",
    "https://api4sg.aoneroom.com",
    "https://api3.aoneroom.com",
    "https://api6sg.aoneroom.com",
];

const DEFAULT_SECRET_BYTES: [u8; 30] = [
    0xef, 0xa8, 0x91, 0x97, 0x4e, 0xec, 0xd3, 0x14, 0x8d, 0xf6, 0x3a, 0xa6, 0x11, 0x60, 0x2d,
    0xef, 0xd1, 0x01, 0x25, 0x9b, 0xa5, 0x21, 0x02, 0x2c, 0x57, 0xae, 0x05, 0x66, 0xbd, 0x8e,
];

const XFF_PREFIXES: &[&str] = &[
    "103.241", "49.36", "117.195", "106.198", "122.162", "157.32", "182.70", "103.58", "27.60",
    "59.90",
];

const BUILD_SALT_PREFIX: &str =
    "03d4b741632d136bc23e2de4c6adcdb7712f1980b619c183221801730bbd0410oneroom";

const DEPRECATION_MARKERS: &[&str] = &[
    "1c7de0bd3393702d9191801f15f88f8d",
    "9a0461bc39da389663bf3dbb17091d3f",
    "80da52722ee7de7a4303290af6783424",
    "b164fbfb4347792950bdfbfb563d39d9",
    "/notice.mp4",
];

// ---------------------------------------------------------------- Types

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaFilter {
    All,
    Movie,
    Series,
}

impl MediaFilter {
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Movie => "Movies",
            Self::Series => "Series",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaSort {
    Popular,
    TopRated,
}

impl MediaSort {
    pub fn label(self) -> &'static str {
        match self {
            Self::Popular => "Popular",
            Self::TopRated => "Top Rated",
        }
    }
    fn cinemeta_catalog(self) -> &'static str {
        match self {
            Self::Popular => "top",
            Self::TopRated => "imdbRating",
        }
    }
}

#[derive(Debug, Clone)]
pub struct MediaItem {
    pub imdb_id: String,
    pub media_type: String, // "movie" | "series"
    pub title: String,
    pub poster_url: String,
    pub background_url: Option<String>,
    pub description: Option<String>,
    pub genres: Vec<String>,
    pub year: Option<u16>,
    pub release_info: String,
    pub imdb_rating: Option<String>,
    pub runtime: Option<String>,
}

impl MediaItem {
    pub fn is_series(&self) -> bool {
        self.media_type.eq_ignore_ascii_case("series")
    }
}

#[derive(Debug, Clone)]
pub struct MediaEpisode {
    pub season: u32,
    pub episode: u32,
    pub title: String,
    pub overview: Option<String>,
    pub thumbnail: Option<String>,
    pub released: Option<String>,
}

#[derive(Debug, Clone)]
pub struct MediaMeta {
    pub item: MediaItem,
    pub cast: Vec<String>,
    pub director: Vec<String>,
    pub seasons: Vec<u32>,
    pub episodes: Vec<MediaEpisode>,
}

#[derive(Debug, Clone)]
pub struct MovieBoxCandidate {
    pub subject_id: String,
    pub title: String,
    pub year: Option<u16>,
    pub is_series: bool,
    pub score: i32,
}

#[derive(Debug, Clone)]
pub struct MovieBoxStream {
    pub url: String,
    pub format: String,
    pub codec: String,
    pub audio_language: String,
    pub height: u32,
    pub file_size: Option<u64>,
    pub referer: String,
    pub user_agent: String,
    pub cookie: Option<String>,
    pub is_dash: bool,
}

impl MovieBoxStream {
    pub fn label(&self) -> String {
        let size = self
            .file_size
            .filter(|&b| b > 0)
            .map(|b| {
                let mb = b as f64 / (1024.0 * 1024.0);
                if mb >= 1024.0 {
                    format!(" · {:.2} GB", mb / 1024.0)
                } else {
                    format!(" · {:.0} MB", mb)
                }
            })
            .unwrap_or_default();
        let lang = if self.audio_language.is_empty() || self.audio_language == "Original" {
            String::new()
        } else {
            format!(" · {}", self.audio_language)
        };
        format!("{}p {}{}{}", self.height, self.format, lang, size)
    }

    pub fn to_anime_stream(&self, subtitle_url: Option<String>) -> AnimeStream {
        AnimeStream {
            quality: format!("{}p", self.height),
            server: format!(
                "MovieBox{}{}",
                if self.audio_language.is_empty() || self.audio_language == "Original" {
                    "".to_string()
                } else {
                    format!(" ({})", self.audio_language)
                },
                if self.is_dash { " DASH" } else { "" }
            ),
            url: self.url.clone(),
            referer: self.referer.clone(),
            origin: String::new(),
            is_hls: self.url.contains(".m3u8"),
            audio_url: None,
            subtitle_url,
            user_agent: if self.user_agent.is_empty() { None } else { Some(self.user_agent.clone()) },
            cookie: self.cookie.clone(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct MovieBoxSubtitle {
    pub url: String,
    pub language: String,
    pub label: String,
}

#[derive(Debug, Clone)]
pub struct MediaLibraryEntry {
    pub imdb_id: String,
    pub media_type: String,
    pub title: String,
    pub poster_url: String,
    pub year: Option<u16>,
    pub imdb_rating: Option<String>,
    pub added_at: u64,
}

#[derive(Debug, Clone)]
pub struct MediaProgressEntry {
    pub imdb_id: String,
    pub media_type: String,
    pub title: String,
    pub poster_url: String,
    pub season: Option<u32>,
    pub episode: Option<u32>,
    pub episode_title: Option<String>,
    pub position_secs: f64,
    pub duration_secs: f64,
    pub updated_at: u64,
}

// ---------------------------------------------------------------- Helpers

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn http_agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(18))
        .timeout_write(Duration::from_secs(10))
        .build()
}

pub fn first_4_digit_year(s: &str) -> Option<u16> {
    let bytes = s.as_bytes();
    if bytes.len() < 4 {
        return None;
    }
    for win in bytes.windows(4) {
        if win.iter().all(|b| b.is_ascii_digit()) {
            if let Ok(text) = std::str::from_utf8(win) {
                if let Ok(y) = text.parse::<u16>() {
                    if (1900..=2100).contains(&y) {
                        return Some(y);
                    }
                }
            }
        }
    }
    None
}

fn extract_year(year_val: Option<&Value>, release_info: Option<&str>) -> Option<u16> {
    if let Some(v) = year_val {
        if let Some(n) = v.as_u64() {
            if (1900..=2100).contains(&n) {
                return Some(n as u16);
            }
        }
        if let Some(s) = v.as_str() {
            if let Some(y) = first_4_digit_year(s) {
                return Some(y);
            }
        }
    }
    release_info.and_then(first_4_digit_year)
}

fn url_encode(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

fn clean_cookie_header(raw: &str) -> String {
    raw.split(';')
        .map(|part| part.trim())
        .filter(|part| {
            let lower = part.to_ascii_lowercase();
            !part.is_empty()
                && !lower.starts_with("path=")
                && !lower.starts_with("domain=")
                && !lower.starts_with("expires=")
                && !lower.starts_with("max-age=")
                && lower != "httponly"
                && lower != "secure"
        })
        .collect::<Vec<_>>()
        .join("; ")
}

fn is_deprecated_placeholder(url: &str) -> bool {
    if DEPRECATION_MARKERS.iter().any(|m| url.contains(m)) {
        return true;
    }
    if let Some(pos) = url.find("macdn.aoneroom.com") {
        return url[pos..].contains("/other/");
    }
    false
}

fn normalize_title(raw: &str) -> String {
    raw.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn title_similarity_score(query: &str, candidate: &str) -> i32 {
    let q_norm = normalize_title(query);
    let c_norm = normalize_title(candidate);
    if q_norm.is_empty() || c_norm.is_empty() {
        return 0;
    }
    if q_norm == c_norm {
        return 100;
    }
    if c_norm.contains(&q_norm) || q_norm.contains(&c_norm) {
        return 75;
    }
    let q_words: HashSet<&str> = q_norm.split_whitespace().collect();
    let c_words: HashSet<&str> = c_norm.split_whitespace().collect();
    let overlap = q_words.intersection(&c_words).count() as i32;
    let total = q_words.len().max(c_words.len()).max(1) as i32;
    (overlap * 70) / total
}

// ---------------------------------------------------------------- Pure-Rust MD5 / HMAC-MD5 / Base64

fn md5_digest(msg: &[u8]) -> [u8; 16] {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22,
        5,  9, 14, 20, 5,  9, 14, 20, 5,  9, 14, 20, 5,  9, 14, 20,
        4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23,
        6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    const K: [u32; 64] = [
        0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee,
        0xf57c0faf, 0x4787c62a, 0xa8304613, 0xfd469501,
        0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be,
        0x6b901122, 0xfd987193, 0xa679438e, 0x49b40821,
        0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa,
        0xd62f105d, 0x02441453, 0xd8a1e681, 0xe7d3fbc8,
        0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed,
        0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a,
        0xfffa3942, 0x8771f681, 0x6d9d6122, 0xfde5380c,
        0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70,
        0x289b7ec6, 0xeaa127fa, 0xd4ef3085, 0x04881d05,
        0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665,
        0xf4292244, 0x432aff97, 0xab9423a7, 0xfc93a039,
        0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
        0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1,
        0xf7537e82, 0xbd3af235, 0x2ad7d2bb, 0xeb86d391,
    ];

    let mut a0: u32 = 0x67452301;
    let mut b0: u32 = 0xefcdab89;
    let mut c0: u32 = 0x98badcfe;
    let mut d0: u32 = 0x10325476;

    let bit_len = (msg.len() as u64).wrapping_mul(8);
    let mut data = msg.to_vec();
    data.push(0x80);
    while data.len() % 64 != 56 {
        data.push(0x00);
    }
    data.extend_from_slice(&bit_len.to_le_bytes());

    for chunk in data.chunks_exact(64) {
        let mut m = [0u32; 16];
        for i in 0..16 {
            let j = i * 4;
            m[i] = u32::from_le_bytes([chunk[j], chunk[j + 1], chunk[j + 2], chunk[j + 3]]);
        }
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i {
                0..=15 => ((b & c) | ((!b) & d), i),
                16..=31 => ((d & b) | ((!d) & c), (5 * i + 1) % 16),
                32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | (!d)), (7 * i) % 16),
            };
            let f = f.wrapping_add(a).wrapping_add(K[i]).wrapping_add(m[g]);
            a = d;
            d = c;
            c = b;
            b = b.wrapping_add(f.rotate_left(S[i]));
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }

    let mut out = [0u8; 16];
    out[0..4].copy_from_slice(&a0.to_le_bytes());
    out[4..8].copy_from_slice(&b0.to_le_bytes());
    out[8..12].copy_from_slice(&c0.to_le_bytes());
    out[12..16].copy_from_slice(&d0.to_le_bytes());
    out
}

fn md5_hex(data: &[u8]) -> String {
    let bytes = md5_digest(data);
    let mut s = String::with_capacity(32);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut s, "{:02x}", b);
    }
    s
}

fn hmac_md5(key: &[u8], data: &[u8]) -> [u8; 16] {
    let mut k_pad = [0u8; 64];
    if key.len() > 64 {
        let h = md5_digest(key);
        k_pad[..16].copy_from_slice(&h);
    } else {
        k_pad[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for i in 0..64 {
        ipad[i] ^= k_pad[i];
        opad[i] ^= k_pad[i];
    }
    let mut inner = Vec::with_capacity(64 + data.len());
    inner.extend_from_slice(&ipad);
    inner.extend_from_slice(data);
    let inner_hash = md5_digest(&inner);

    let mut outer = [0u8; 80];
    outer[..64].copy_from_slice(&opad);
    outer[64..80].copy_from_slice(&inner_hash);
    md5_digest(&outer)
}

fn b64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((input.len() + 2) / 3 * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 63) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 63) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn b64_decode(input: &str) -> Option<Vec<u8>> {
    fn val(b: u8) -> Option<u32> {
        match b {
            b'A'..=b'Z' => Some((b - b'A') as u32),
            b'a'..=b'z' => Some((b - b'a' + 26) as u32),
            b'0'..=b'9' => Some((b - b'0' + 52) as u32),
            b'+' | b'-' => Some(62),
            b'/' | b'_' => Some(63),
            _ => None,
        }
    }
    let clean: Vec<u8> = input
        .bytes()
        .filter(|&b| b != b'\r' && b != b'\n' && b != b' ' && b != b'=' && b != b'~')
        .collect();
    let mut out = Vec::with_capacity(clean.len() * 3 / 4);
    let mut i = 0;
    while i + 1 < clean.len() {
        let a = val(clean[i])?;
        let b = val(clean[i + 1])?;
        out.push(((a << 2) | (b >> 4)) as u8);
        if i + 2 < clean.len() {
            let c = val(clean[i + 2])?;
            out.push((((b & 0x0f) << 4) | (c >> 2)) as u8);
            if i + 3 < clean.len() {
                let d = val(clean[i + 3])?;
                out.push((((c & 0x03) << 6) | d) as u8);
            }
        }
        i += 4;
    }
    Some(out)
}

fn resolve_dash_manifest_from_cookie(sign_cookie: &str) -> Option<String> {
    if sign_cookie.is_empty() {
        return None;
    }
    if let Some(rest) = sign_cookie.split("urlprefix=").nth(1) {
        let token = rest.split([';', ',', ' ', '\r', '\n']).next().unwrap_or("");
        if let Some(bytes) = b64_decode(token) {
            if let Ok(decoded) = String::from_utf8(bytes) {
                if decoded.contains("/dash/") {
                    let trimmed = decoded.trim_end_matches(['*', '/']);
                    return Some(format!("{trimmed}/index.mpd"));
                }
            }
        }
    }
    if let Some(rest) = sign_cookie.split("CloudFront-Policy=").nth(1) {
        let token = rest.split([';', ',', ' ', '\r', '\n']).next().unwrap_or("");
        if let Some(bytes) = b64_decode(token) {
            if let Ok(decoded) = String::from_utf8(bytes) {
                if let Ok(json) = serde_json::from_str::<Value>(&decoded) {
                    if let Some(res) = json
                        .pointer("/Statement/0/Resource")
                        .and_then(|r| r.as_str())
                    {
                        if res.contains("/dash/") {
                            let trimmed = res.trim_end_matches(['*', '/']);
                            return Some(format!("{trimmed}/index.mpd"));
                        }
                    }
                }
            }
        }
    }
    None
}

// ---------------------------------------------------------------- Cinemeta Client (Zero-Key)

fn parse_cinemeta_item(v: &Value, default_type: &str) -> Option<MediaItem> {
    let imdb_id = v.get("imdb_id").or_else(|| v.get("id")).and_then(|x| x.as_str())?.trim();
    if imdb_id.is_empty() {
        return None;
    }
    let title = v.get("name").and_then(|x| x.as_str())?.trim().to_string();
    if title.is_empty() {
        return None;
    }
    let media_type = v
        .get("type")
        .and_then(|x| x.as_str())
        .unwrap_or(default_type)
        .to_ascii_lowercase();
    let poster_url = v
        .get("poster")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let background_url = v
        .get("background")
        .and_then(|x| x.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    let description = v
        .get("description")
        .and_then(|x| x.as_str())
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.trim().to_string());
    let genres = v
        .get("genres")
        .or_else(|| v.get("genre"))
        .and_then(|x| x.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|g| g.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let release_info = v
        .get("releaseInfo")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let year = extract_year(v.get("year"), Some(&release_info));
    let imdb_rating = v
        .get("imdbRating")
        .and_then(|x| {
            x.as_str()
                .map(|s| s.trim().to_string())
                .or_else(|| x.as_f64().map(|n| format!("{n:.1}")))
        })
        .filter(|s| !s.is_empty() && s != "0" && s != "0.0" && s != "N/A");
    let runtime = v
        .get("runtime")
        .and_then(|x| x.as_str())
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.trim().to_string());

    Some(MediaItem {
        imdb_id: imdb_id.to_string(),
        media_type,
        title,
        poster_url,
        background_url,
        description,
        genres,
        year,
        release_info,
        imdb_rating,
        runtime,
    })
}

fn fetch_cinemeta_list(url: &str, default_type: &str) -> Result<Vec<MediaItem>, String> {
    let agent = http_agent();
    let resp = agent
        .get(url)
        .set("Accept", "application/json")
        .call()
        .map_err(|e| format!("Cinemeta request failed: {e}"))?;
    let body: Value = resp
        .into_json()
        .map_err(|e| format!("Cinemeta JSON error: {e}"))?;
    let metas = body
        .get("metas")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    Ok(metas
        .iter()
        .filter_map(|v| parse_cinemeta_item(v, default_type))
        .collect())
}

pub fn fetch_catalog(
    filter: MediaFilter,
    sort: MediaSort,
    skip: usize,
) -> Result<Vec<MediaItem>, String> {
    let cat = sort.cinemeta_catalog();
    let suffix = if skip > 0 {
        format!("/skip={skip}.json")
    } else {
        ".json".to_string()
    };

    match filter {
        MediaFilter::Movie => {
            let url = format!("{CINEMETA_BASE}/catalog/movie/{cat}{suffix}");
            fetch_cinemeta_list(&url, "movie")
        }
        MediaFilter::Series => {
            let url = format!("{CINEMETA_BASE}/catalog/series/{cat}{suffix}");
            fetch_cinemeta_list(&url, "series")
        }
        MediaFilter::All => {
            let m_url = format!("{CINEMETA_BASE}/catalog/movie/{cat}{suffix}");
            let s_url = format!("{CINEMETA_BASE}/catalog/series/{cat}{suffix}");
            let movies = fetch_cinemeta_list(&m_url, "movie").unwrap_or_default();
            let series = fetch_cinemeta_list(&s_url, "series").unwrap_or_default();
            if movies.is_empty() && series.is_empty() {
                return Err("Could not reach Cinemeta catalog.".to_string());
            }
            // Interleave movies and series so both show up prominently
            let mut out = Vec::with_capacity(movies.len() + series.len());
            let max_len = movies.len().max(series.len());
            for i in 0..max_len {
                if i < movies.len() {
                    out.push(movies[i].clone());
                }
                if i < series.len() {
                    out.push(series[i].clone());
                }
            }
            Ok(out)
        }
    }
}

pub fn search_catalog(query: &str, filter: MediaFilter) -> Result<Vec<MediaItem>, String> {
    let q = query.trim();
    if q.is_empty() {
        return Ok(Vec::new());
    }
    let enc = url_encode(q);
    match filter {
        MediaFilter::Movie => {
            let url = format!("{CINEMETA_BASE}/catalog/movie/top/search={enc}.json");
            fetch_cinemeta_list(&url, "movie")
        }
        MediaFilter::Series => {
            let url = format!("{CINEMETA_BASE}/catalog/series/top/search={enc}.json");
            fetch_cinemeta_list(&url, "series")
        }
        MediaFilter::All => {
            let m_url = format!("{CINEMETA_BASE}/catalog/movie/top/search={enc}.json");
            let s_url = format!("{CINEMETA_BASE}/catalog/series/top/search={enc}.json");
            let movies = fetch_cinemeta_list(&m_url, "movie").unwrap_or_default();
            let series = fetch_cinemeta_list(&s_url, "series").unwrap_or_default();
            let mut out = Vec::with_capacity(movies.len() + series.len());
            let max_len = movies.len().max(series.len());
            for i in 0..max_len {
                if i < movies.len() {
                    out.push(movies[i].clone());
                }
                if i < series.len() {
                    out.push(series[i].clone());
                }
            }
            Ok(out)
        }
    }
}

pub fn fetch_meta(media_type: &str, imdb_id: &str) -> Result<MediaMeta, String> {
    let norm_type = if media_type.eq_ignore_ascii_case("series") {
        "series"
    } else {
        "movie"
    };
    let url = format!("{CINEMETA_BASE}/meta/{norm_type}/{imdb_id}.json");
    let agent = http_agent();
    let resp = agent
        .get(&url)
        .set("Accept", "application/json")
        .call()
        .map_err(|e| format!("Cinemeta meta error: {e}"))?;
    let body: Value = resp
        .into_json()
        .map_err(|e| format!("Cinemeta meta JSON error: {e}"))?;
    let meta = body
        .get("meta")
        .ok_or_else(|| "Missing meta in Cinemeta response".to_string())?;
    let item = parse_cinemeta_item(meta, norm_type)
        .ok_or_else(|| "Invalid Cinemeta metadata".to_string())?;

    let cast = meta
        .get("cast")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str())
                .map(|s| s.to_string())
                .take(8)
                .collect()
        })
        .unwrap_or_default();
    let director = meta
        .get("director")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str())
                .map(|s| s.to_string())
                .take(4)
                .collect()
        })
        .unwrap_or_default();

    let mut episodes = Vec::new();
    let mut seasons_set = HashSet::new();
    if let Some(videos) = meta.get("videos").and_then(|v| v.as_array()) {
        for v in videos {
            let season = v.get("season").and_then(|x| x.as_u64()).unwrap_or(1) as u32;
            let ep = v
                .get("episode")
                .or_else(|| v.get("number"))
                .and_then(|x| x.as_u64())
                .unwrap_or(0) as u32;
            if ep == 0 {
                continue;
            }
            let title = v
                .get("title")
                .or_else(|| v.get("name"))
                .and_then(|x| x.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("Episode {ep}"));
            let overview = v
                .get("overview")
                .or_else(|| v.get("description"))
                .and_then(|x| x.as_str())
                .filter(|s| !s.trim().is_empty())
                .map(|s| s.trim().to_string());
            let thumbnail = v
                .get("thumbnail")
                .and_then(|x| x.as_str())
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string());
            let released = v
                .get("released")
                .and_then(|x| x.as_str())
                .map(|s| s.chars().take(10).collect());
            seasons_set.insert(season);
            episodes.push(MediaEpisode {
                season,
                episode: ep,
                title,
                overview,
                thumbnail,
                released,
            });
        }
    }
    episodes.sort_by_key(|e| (e.season, e.episode));
    let mut seasons: Vec<u32> = seasons_set.into_iter().collect();
    seasons.sort();
    // Put Season 1+ before Season 0 specials
    if let Some(pos) = seasons.iter().position(|&s| s == 0) {
        if seasons.len() > 1 {
            let z = seasons.remove(pos);
            seasons.push(z);
        }
    }

    Ok(MediaMeta {
        item,
        cast,
        director,
        seasons,
        episodes,
    })
}

// ---------------------------------------------------------------- MovieBox Direct Client

#[derive(Default)]
struct MovieBoxState {
    device_id: String,
    gaid: String,
    jwt: Option<String>,
}

fn mb_state() -> &'static Mutex<MovieBoxState> {
    static STATE: OnceLock<Mutex<MovieBoxState>> = OnceLock::new();
    STATE.get_or_init(|| {
        let now = now_unix_ms();
        let dev_hex = md5_hex(format!("comichut-dev-{now}-{}", std::process::id()).as_bytes());
        let gaid_hex = md5_hex(format!("comichut-gaid-{now}").as_bytes());
        let gaid = format!(
            "{}-{}-{}-{}-{}",
            &gaid_hex[0..8],
            &gaid_hex[8..12],
            &gaid_hex[12..16],
            &gaid_hex[16..20],
            &gaid_hex[20..32]
        );
        // Load persisted state if present
        let path = app_paths::data_dir().unwrap_or_else(|| PathBuf::from(".")).join("moviebox_session.json");
        let (device_id, gaid, jwt) = if let Ok(txt) = fs::read_to_string(&path) {
            if let Ok(v) = serde_json::from_str::<Value>(&txt) {
                (
                    v.get("device_id")
                        .and_then(|x| x.as_str())
                        .filter(|s| s.len() == 32)
                        .map(|s| s.to_string())
                        .unwrap_or(dev_hex),
                    v.get("gaid")
                        .and_then(|x| x.as_str())
                        .filter(|s| !s.is_empty())
                        .map(|s| s.to_string())
                        .unwrap_or(gaid),
                    v.get("jwt")
                        .and_then(|x| x.as_str())
                        .filter(|s| !s.is_empty())
                        .map(|s| s.to_string()),
                )
            } else {
                (dev_hex, gaid, None)
            }
        } else {
            (dev_hex, gaid, None)
        };
        Mutex::new(MovieBoxState {
            device_id,
            gaid,
            jwt,
        })
    })
}

fn save_mb_session(state: &MovieBoxState) {
    let dir = app_paths::data_dir().unwrap_or_else(|| PathBuf::from("."));
    let _ = fs::create_dir_all(&dir);
    let path = dir.join("moviebox_session.json");
    let val = json!({
        "device_id": state.device_id,
        "gaid": state.gaid,
        "jwt": state.jwt,
    });
    let _ = fs::write(path, serde_json::to_string(&val).unwrap_or_default());
}

fn canonicalize_url(path_and_query: &str) -> String {
    let Some((path, query)) = path_and_query.split_once('?') else {
        return path_and_query.to_string();
    };
    if query.is_empty() {
        return path_and_query.to_string();
    }
    let mut pairs: Vec<(&str, &str)> = query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|pair| (pair.split('=').next().unwrap_or(pair), pair))
        .collect();
    pairs.sort_by(|a, b| a.0.cmp(b.0));
    let joined: Vec<&str> = pairs.into_iter().map(|(_, p)| p).collect();
    format!("{path}?{}", joined.join("&"))
}

struct SignedHeaders {
    x_forwarded_for: String,
    x_client_token: String,
    x_client_build: String,
    x_client_info: String,
    x_tr_signature: String,
}

fn sign_request(
    method: &str,
    url_path_and_query: &str,
    body: Option<&str>,
    ts_ms: u64,
    build_rand_0_999: u32,
    device_id_hex32: &str,
    gaid_uuid: &str,
) -> SignedHeaders {
    let ts_str = ts_ms.to_string();
    let pfx_idx = (ts_ms as usize) % XFF_PREFIXES.len();
    let oct_c = ((ts_ms / 7 + build_rand_0_999 as u64) % 253) + 1;
    let oct_d = ((ts_ms / 13 + (build_rand_0_999 as u64) * 3) % 253) + 1;
    let x_forwarded_for = format!("{}.{}.{}", XFF_PREFIXES[pfx_idx], oct_c, oct_d);

    let rev_ts: String = ts_str.chars().rev().collect();
    let x_client_token = format!("{ts_str},{}", md5_hex(rev_ts.as_bytes()));

    let stamp = format!(
        "{}{:03}000{}",
        ts_ms / 1000,
        ts_ms % 1000,
        build_rand_0_999 % 1000
    );
    let build_hash = md5_hex(format!("{BUILD_SALT_PREFIX}{stamp}").as_bytes());
    let x_client_build = format!("{stamp}.{build_hash}");

    let x_client_info = format!(
        "{{\"package_name\":\"com.community.oneroom\",\"version_name\":\"{MOVIEBOX_VERSION_NAME}\",\
         \"version_code\":50020121,\"os\":\"android\",\"os_version\":\"13\",\
         \"install_ch\":\"ps\",\"device_id\":\"{device_id_hex32}\",\"install_store\":\"ps\",\
         \"gaid\":\"{gaid_uuid}\",\"brand\":\"Redmi\",\"model\":\"23078RKD5C\",\
         \"system_language\":\"en\",\"net\":\"NETWORK_WIFI\",\"region\":\"US\",\
         \"timezone\":\"Asia/Kolkata\",\"sp_code\":\"40401\",\"X-Play-Mode\":\"2\",\
         \"X-Client-Build\":\"{x_client_build}\"}}"
    );

    let method_upper = method.to_ascii_uppercase();
    let (body_len_str, body_md5) = match body {
        Some(b) if !b.is_empty() => {
            let bytes = b.as_bytes();
            let slice_len = bytes.len().min(102_400);
            (bytes.len().to_string(), md5_hex(&bytes[..slice_len]))
        }
        _ => (String::new(), String::new()),
    };
    let canon_url = canonicalize_url(url_path_and_query);
    let canonical = format!(
        "{method_upper}\napplication/json\napplication/json;charset=UTF-8\n{body_len_str}\n{ts_str}\n{body_md5}\n{canon_url}"
    );
    let mac = hmac_md5(&DEFAULT_SECRET_BYTES, canonical.as_bytes());
    let x_tr_signature = format!("{ts_str}|2|{}", b64_encode(&mac));

    SignedHeaders {
        x_forwarded_for,
        x_client_token,
        x_client_build,
        x_client_info,
        x_tr_signature,
    }
}

fn mb_call_raw(
    method: &str,
    path_and_query: &str,
    body: Option<&str>,
    jwt: Option<&str>,
) -> Result<(Value, Option<String>), (String, Option<u16>)> {
    let (device_id, gaid) = {
        let st = mb_state().lock().unwrap_or_else(|e| e.into_inner());
        (st.device_id.clone(), st.gaid.clone())
    };
    let agent = http_agent();
    let mut last_err = ("No MovieBox hosts available".to_string(), None);

    for &base_url in DEFAULT_MOVIEBOX_HOSTS {
        let ts = now_unix_ms();
        let rand_999 = (ts % 997) as u32;
        let host_header = url::Url::parse(base_url)
            .ok()
            .and_then(|u| {
                u.host_str().map(|h| match u.port() {
                    Some(p) => format!("{h}:{p}"),
                    None => h.to_string(),
                })
            })
            .unwrap_or_default();
        let path_with_host = if !host_header.is_empty() && !path_and_query.contains("host=") {
            let sep = if path_and_query.contains('?') { '&' } else { '?' };
            format!("{path_and_query}{sep}host={host_header}")
        } else {
            path_and_query.to_string()
        };
        let canon_path = canonicalize_url(&path_with_host);
        let signed = sign_request(method, &canon_path, body, ts, rand_999, &device_id, &gaid);
        let full_url = format!("{base_url}{canon_path}");
        let client_status = if jwt.map(|s| !s.is_empty()).unwrap_or(false) {
            "0"
        } else {
            "1"
        };

        let mut req = match method {
            "POST" => agent.post(&full_url),
            _ => agent.get(&full_url),
        };
        req = req
            .set("Accept", "application/json")
            .set("Content-Type", "application/json;charset=UTF-8")
            .set("X-M-Version", MOVIEBOX_VERSION_NAME)
            .set("Referer", &format!("{base_url}/"))
            .set("X-Sign-Version", "2.0")
            .set("X-Play-Mode", "2")
            .set("appid", MOVIEBOX_APP_ID)
            .set("region", "IN")
            .set("lang", "en")
            .set("os", "android")
            .set("X-Timestamp", &ts.to_string())
            .set("X-Client-Status", client_status)
            .set("User-Agent", MOVIEBOX_USER_AGENT)
            .set("X-Forwarded-For", &signed.x_forwarded_for)
            .set("X-Client-Token", &signed.x_client_token)
            .set("X-Client-Build", &signed.x_client_build)
            .set("X-Client-Info", &signed.x_client_info)
            .set("x-tr-signature", &signed.x_tr_signature);

        if let Some(tok) = jwt {
            if !tok.is_empty() {
                req = req.set("Authorization", &format!("Bearer {tok}"));
            }
        }

        let res = match body {
            Some(b) => req.send_string(b),
            None => req.call(),
        };

        match res {
            Ok(resp) => {
                let mut fresh_tok = None;
                if let Some(x_user) = resp.header("x-user") {
                    if let Ok(parsed) = serde_json::from_str::<Value>(x_user) {
                        if let Some(tok) = parsed.get("token").and_then(|v| v.as_str()) {
                            if !tok.is_empty() {
                                fresh_tok = Some(tok.to_string());
                            }
                        }
                    }
                }
                match resp.into_json::<Value>() {
                    Ok(val) => return Ok((val, fresh_tok)),
                    Err(e) => {
                        last_err = (format!("MovieBox JSON parse error: {e}"), None);
                        continue;
                    }
                }
            }
            Err(ureq::Error::Status(code, _)) => {
                last_err = (format!("MovieBox HTTP {code}"), Some(code));
                if code == 401 || code == 403 {
                    // Caller can refresh JWT
                    return Err(last_err);
                }
                continue;
            }
            Err(e) => {
                last_err = (format!("MovieBox request error: {e}"), None);
                continue;
            }
        }
    }

    Err(last_err)
}

fn mb_refresh_jwt() -> Option<String> {
    let (val, fresh_x_user) = mb_call_raw(
        "POST",
        "/wefeed-mobile-bff/user-api/visitor-login",
        Some("{}"),
        None,
    )
    .ok()?;
    let token = fresh_x_user.or_else(|| {
        val.pointer("/data/token")
            .or_else(|| val.get("token"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
    })?;
    let mut st = mb_state().lock().unwrap_or_else(|e| e.into_inner());
    st.jwt = Some(token.clone());
    save_mb_session(&st);
    Some(token)
}

fn mb_ensure_jwt() -> Result<String, String> {
    {
        let st = mb_state().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(ref tok) = st.jwt {
            if !tok.is_empty() {
                return Ok(tok.clone());
            }
        }
    }
    mb_refresh_jwt().ok_or_else(|| "MovieBox visitor login failed. Check your connection.".to_string())
}

fn mb_call_api(method: &str, path_and_query: &str, body: Option<&str>) -> Result<Value, String> {
    let jwt = mb_ensure_jwt()?;
    match mb_call_raw(method, path_and_query, body, Some(&jwt)) {
        Ok((val, fresh_tok)) => {
            if let Some(t) = fresh_tok {
                let mut st = mb_state().lock().unwrap_or_else(|e| e.into_inner());
                st.jwt = Some(t);
                save_mb_session(&st);
            }
            Ok(val)
        }
        Err((_, Some(401))) | Err((_, Some(403))) => {
            let fresh = mb_refresh_jwt()
                .ok_or_else(|| "MovieBox session expired and refresh failed.".to_string())?;
            let (val, new_tok) = mb_call_raw(method, path_and_query, body, Some(&fresh))
                .map_err(|(msg, _)| msg)?;
            if let Some(t) = new_tok {
                let mut st = mb_state().lock().unwrap_or_else(|e| e.into_inner());
                st.jwt = Some(t);
                save_mb_session(&st);
            }
            Ok(val)
        }
        Err((msg, _)) => Err(msg),
    }
}

pub fn search_moviebox_candidates(
    title: &str,
    year: Option<u16>,
    is_series: bool,
) -> Result<Vec<MovieBoxCandidate>, String> {
    let subject_type = if is_series { 2 } else { 1 };
    let body = json!({
        "keyword": title,
        "page": 1,
        "perPage": 20,
        "pageSize": 20,
        "subjectType": subject_type,
        "type": subject_type,
        "q": title,
    });
    let body_str = serde_json::to_string(&body).unwrap_or_default();
    let search_json = mb_call_api("POST", "/wefeed-mobile-bff/subject-api/search/v2", Some(&body_str))?;

    let mut flat_items: Vec<Value> = Vec::new();
    if let Some(groups) = search_json.pointer("/data/results").and_then(|v| v.as_array()) {
        for g in groups {
            if let Some(subjects) = g.get("subjects").and_then(|v| v.as_array()) {
                flat_items.extend(subjects.iter().cloned());
            }
        }
    }
    if let Some(arr) = search_json
        .pointer("/data/items")
        .or_else(|| search_json.get("items"))
        .and_then(|v| v.as_array())
    {
        flat_items.extend(arr.iter().cloned());
    }

    let mut seen_ids = HashSet::new();
    let mut candidates = Vec::new();
    for raw in &flat_items {
        let sid = raw
            .get("subjectId")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let cand_title = raw
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if sid.is_empty() || cand_title.is_empty() || !seen_ids.insert(sid.clone()) {
            continue;
        }
        let cand_year = raw
            .get("releaseDate")
            .and_then(|v| v.as_str())
            .and_then(first_4_digit_year);
        let cand_is_series = raw.get("subjectType").and_then(|v| v.as_i64()) == Some(2);

        let mut score = title_similarity_score(title, &cand_title);
        if cand_is_series == is_series {
            score += 30;
        } else {
            score -= 40;
        }
        if let (Some(wy), Some(ry)) = (year, cand_year) {
            if wy == ry {
                score += 25;
            } else if wy.abs_diff(ry) <= 1 {
                score += 10;
            } else {
                score -= 15;
            }
        }

        candidates.push(MovieBoxCandidate {
            subject_id: sid,
            title: cand_title,
            year: cand_year,
            is_series: cand_is_series,
            score,
        });
    }

    candidates.sort_by(|a, b| b.score.cmp(&a.score));
    Ok(candidates)
}

fn fetch_subject_dubs(subject_id: &str) -> Vec<(String, String)> {
    let mut dubs = Vec::new();
    let path = format!("/wefeed-mobile-bff/subject-api/get?subjectId={subject_id}");
    if let Ok(details) = mb_call_api("GET", &path, None) {
        let arr = details
            .pointer("/data/subject/dubs")
            .or_else(|| details.pointer("/data/dubs"))
            .or_else(|| details.get("dubs"))
            .and_then(|v| v.as_array());
        if let Some(items) = arr {
            for d in items {
                let sid = d
                    .get("subjectId")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let lang = d
                    .get("lanName")
                    .or_else(|| d.get("language"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("Unknown")
                    .to_string();
                if !sid.is_empty() && sid != subject_id {
                    dubs.push((sid, lang));
                }
            }
        }
    }
    dubs
}

fn extract_captions(payload: &Value, out_subs: &mut Vec<MovieBoxSubtitle>) {
    let arr = payload
        .pointer("/data/extCaptions")
        .or_else(|| payload.pointer("/data/subTitleList"))
        .or_else(|| payload.pointer("/data/captions"))
        .or_else(|| payload.pointer("/data/list"))
        .or_else(|| payload.get("captions"))
        .and_then(|v| v.as_array());
    let Some(items) = arr else { return };
    for c in items {
        let Some(url) = c.get("url").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) else {
            continue;
        };
        if out_subs.iter().any(|s| s.url == url) {
            continue;
        }
        let lang = c
            .get("lan")
            .or_else(|| c.get("lanName"))
            .or_else(|| c.get("lang"))
            .and_then(|v| v.as_str())
            .unwrap_or("en")
            .to_string();
        let label = c
            .get("lanName")
            .or_else(|| c.get("label"))
            .and_then(|v| v.as_str())
            .unwrap_or(&lang)
            .to_string();
        out_subs.push(MovieBoxSubtitle {
            url: url.to_string(),
            language: lang,
            label,
        });
    }
}

fn extract_streams_from_json(
    subject_id: &str,
    lang_label: &str,
    payload: &Value,
    out_streams: &mut Vec<MovieBoxStream>,
    out_subs: &mut Vec<MovieBoxSubtitle>,
    out_rids: &mut Vec<String>,
) {
    extract_captions(payload, out_subs);

    let arr = payload
        .pointer("/data/streams")
        .or_else(|| payload.pointer("/data/streamList"))
        .or_else(|| payload.pointer("/data/list"))
        .or_else(|| payload.get("streams"))
        .and_then(|v| v.as_array());
    let Some(items) = arr else { return };

    for item in items {
        let mut url = item
            .get("url")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let sign_cookie = item
            .get("signCookie")
            .and_then(|v| v.as_str())
            .map(clean_cookie_header)
            .filter(|s| !s.is_empty());
        let rid = item
            .get("id")
            .or_else(|| item.get("resourceId"))
            .and_then(|v| {
                v.as_str()
                    .map(|s| s.to_string())
                    .or_else(|| v.as_i64().map(|n| n.to_string()))
            })
            .unwrap_or_default();
        if !rid.is_empty() && !out_rids.contains(&rid) {
            out_rids.push(rid.clone());
        }

        if !url.is_empty() && is_deprecated_placeholder(&url) && !rid.is_empty() {
            let rec_path = format!(
                "/wefeed-mobile-bff/subject-api/resource-position/v2?subjectId={subject_id}&resourceId={rid}&failUrl={}&failCode=404&resourceNum=0&isVip=true",
                url_encode(&url)
            );
            if let Ok(rec) = mb_call_api("GET", &rec_path, None) {
                if let Some(new_url) = rec
                    .pointer("/data/url")
                    .or_else(|| rec.get("url"))
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                {
                    url = new_url.to_string();
                }
            }
        }

        let height = item
            .get("resolutions")
            .or_else(|| item.get("resolution"))
            .and_then(|v| {
                v.as_u64()
                    .or_else(|| v.as_str().and_then(|s| s.trim_end_matches('p').parse().ok()))
            })
            .unwrap_or(1080) as u32;
        let file_size = item
            .get("size")
            .or_else(|| item.get("fileSize"))
            .and_then(|v| {
                v.as_u64()
                    .or_else(|| v.as_str().and_then(|s| s.parse::<u64>().ok()))
            });
        let codec = item
            .get("codecName")
            .or_else(|| item.get("codec"))
            .and_then(|v| v.as_str())
            .unwrap_or("H.264")
            .to_string();
        let format_str = item
            .get("format")
            .and_then(|v| v.as_str())
            .unwrap_or("MP4")
            .to_ascii_uppercase();

        if !url.is_empty() && !is_deprecated_placeholder(&url) && !out_streams.iter().any(|s| s.url == url) {
            let is_dash = url.contains(".mpd");
            out_streams.push(MovieBoxStream {
                url: url.clone(),
                format: if is_dash { "DASH".to_string() } else { format_str.clone() },
                codec: codec.clone(),
                audio_language: lang_label.to_string(),
                height,
                file_size,
                referer: MOVIEBOX_REFERER.to_string(),
                user_agent: MOVIEBOX_USER_AGENT.to_string(),
                cookie: sign_cookie.clone(),
                is_dash,
            });
        }

        if let Some(ref cookie) = sign_cookie {
            if let Some(mpd_url) = resolve_dash_manifest_from_cookie(cookie) {
                if mpd_url != url && !out_streams.iter().any(|s| s.url == mpd_url) {
                    out_streams.push(MovieBoxStream {
                        url: mpd_url,
                        format: "DASH".to_string(),
                        codec,
                        audio_language: lang_label.to_string(),
                        height,
                        file_size,
                        referer: MOVIEBOX_REFERER.to_string(),
                        user_agent: MOVIEBOX_USER_AGENT.to_string(),
                        cookie: Some(cookie.clone()),
                        is_dash: true,
                    });
                }
            }
        }
    }
}

pub fn fetch_streams_and_subs(
    subject_id: &str,
    season: Option<u32>,
    episode: Option<u32>,
) -> Result<(Vec<MovieBoxStream>, Vec<MovieBoxSubtitle>), String> {
    let mut targets = vec![(subject_id.to_string(), "Original".to_string())];
    for (sid, lang) in fetch_subject_dubs(subject_id).into_iter().take(4) {
        if !targets.iter().any(|(existing, _)| existing == &sid) {
            targets.push((sid, lang));
        }
    }

    let mut streams = Vec::new();
    let mut subs = Vec::new();

    for (sid, lang_label) in targets {
        let mut rids = Vec::new();
        let (play_path, res_v2_path) = match (season, episode) {
            (Some(se), Some(ep)) => (
                format!("/wefeed-mobile-bff/subject-api/play-info/v2?subjectId={sid}&se={se}&ep={ep}"),
                format!(
                    "/wefeed-mobile-bff/subject-api/resource/v2?subjectId={sid}&page=1&perPage=20&all=0&startPosition=1&endPosition=1&pagerMode=2&resolution=0&se={se}&epFrom={ep}&epTo={ep}&isVip=true"
                ),
            ),
            _ => (
                format!("/wefeed-mobile-bff/subject-api/play-info/v2?subjectId={sid}"),
                format!(
                    "/wefeed-mobile-bff/subject-api/resource/v2?subjectId={sid}&page=1&perPage=20&all=0&startPosition=1&endPosition=1&pagerMode=2&resolution=0&isVip=true"
                ),
            ),
        };

        if let Ok(play_json) = mb_call_api("GET", &play_path, None) {
            extract_streams_from_json(&sid, &lang_label, &play_json, &mut streams, &mut subs, &mut rids);
        }
        if let Ok(rv2_json) = mb_call_api("GET", &res_v2_path, None) {
            extract_streams_from_json(&sid, &lang_label, &rv2_json, &mut streams, &mut subs, &mut rids);
        }

        if streams.iter().all(|s| s.audio_language != lang_label) {
            let fb_path = match (season, episode) {
                (Some(se), Some(ep)) => format!(
                    "/wefeed-mobile-bff/subject-api/resource?subjectId={sid}&se={se}&ep={ep}&page=1&perPage=20"
                ),
                _ => format!(
                    "/wefeed-mobile-bff/subject-api/resource?subjectId={sid}&page=1&perPage=20"
                ),
            };
            if let Ok(fb_json) = mb_call_api("GET", &fb_path, None) {
                extract_streams_from_json(&sid, &lang_label, &fb_json, &mut streams, &mut subs, &mut rids);
            }
        }

        if let Some(rid) = rids.first() {
            let cap_path = format!(
                "/wefeed-mobile-bff/subject-api/get-ext-captions?subjectId={sid}&resourceId={rid}"
            );
            if let Ok(cap_json) = mb_call_api("GET", &cap_path, None) {
                extract_captions(&cap_json, &mut subs);
            }
        }
    }

    // Prefer non-DASH MP4, then higher resolution
    streams.sort_by(|a, b| {
        a.is_dash
            .cmp(&b.is_dash)
            .then_with(|| b.height.cmp(&a.height))
    });

    if streams.is_empty() {
        return Err("No playable MovieBox streams found for this title.".to_string());
    }
    Ok((streams, subs))
}

pub fn pick_best_stream_index(streams: &[MovieBoxStream], preferred_quality: &str) -> usize {
    if streams.is_empty() {
        return 0;
    }
    let target_h: Option<u32> = match preferred_quality.to_ascii_lowercase().as_str() {
        "2160p" | "4k" => Some(2160),
        "1080p" => Some(1080),
        "720p" => Some(720),
        "480p" => Some(480),
        "360p" => Some(360),
        _ => None, // "best"
    };
    if let Some(th) = target_h {
        if let Some(idx) = streams.iter().position(|s| s.height == th && !s.is_dash) {
            return idx;
        }
        if let Some(idx) = streams.iter().position(|s| s.height == th) {
            return idx;
        }
        // Closest height not exceeding target
        if let Some((idx, _)) = streams
            .iter()
            .enumerate()
            .filter(|(_, s)| s.height <= th)
            .max_by_key(|(_, s)| (if s.is_dash { 0u32 } else { 10_000 }, s.height))
        {
            return idx;
        }
    }
    0
}

pub fn pick_best_subtitle(subs: &[MovieBoxSubtitle], preferred_lang: &str) -> Option<usize> {
    if subs.is_empty() {
        return None;
    }
    let pref = preferred_lang.trim().to_ascii_lowercase();
    if pref.is_empty() || pref == "off" || pref == "none" {
        return None;
    }
    if let Some(i) = subs.iter().position(|s| {
        s.language.to_ascii_lowercase() == pref || s.label.to_ascii_lowercase() == pref
    }) {
        return Some(i);
    }
    if let Some(i) = subs.iter().position(|s| {
        s.language.to_ascii_lowercase().starts_with(&pref)
            || s.label.to_ascii_lowercase().contains(&pref)
    }) {
        return Some(i);
    }
    if pref == "en" || pref == "english" {
        if let Some(i) = subs.iter().position(|s| {
            let l = s.language.to_ascii_lowercase();
            let lb = s.label.to_ascii_lowercase();
            l.starts_with("en") || lb.contains("english")
        }) {
            return Some(i);
        }
    }
    None
}

// ---------------------------------------------------------------- Local Persistence

fn data_file(name: &str) -> PathBuf {
    let dir = app_paths::data_dir().unwrap_or_else(|| PathBuf::from("."));
    let _ = fs::create_dir_all(&dir);
    dir.join(name)
}

// --- Manual MovieBox override mapping (`imdb_id` -> `subject_id`)

pub fn load_match_overrides() -> HashMap<String, String> {
    let path = data_file("movies_matches.json");
    let Ok(txt) = fs::read_to_string(path) else {
        return HashMap::new();
    };
    let Ok(Value::Object(map)) = serde_json::from_str(&txt) else {
        return HashMap::new();
    };
    map.into_iter()
        .filter_map(|(k, v)| v.as_str().map(|s| (k, s.to_string())))
        .collect()
}

pub fn save_match_override(imdb_id: &str, subject_id: &str) {
    let mut map = load_match_overrides();
    map.insert(imdb_id.to_string(), subject_id.to_string());
    let obj: serde_json::Map<String, Value> = map
        .into_iter()
        .map(|(k, v)| (k, Value::String(v)))
        .collect();
    let _ = fs::write(
        data_file("movies_matches.json"),
        serde_json::to_string_pretty(&Value::Object(obj)).unwrap_or_default(),
    );
}

// --- Watchlist (Library)

pub fn load_library() -> Vec<MediaLibraryEntry> {
    let Ok(txt) = fs::read_to_string(data_file("movies_library.json")) else {
        return Vec::new();
    };
    let Ok(Value::Array(arr)) = serde_json::from_str(&txt) else {
        return Vec::new();
    };
    arr.into_iter()
        .filter_map(|v| {
            Some(MediaLibraryEntry {
                imdb_id: v.get("imdb_id")?.as_str()?.to_string(),
                media_type: v.get("media_type")?.as_str()?.to_string(),
                title: v.get("title")?.as_str()?.to_string(),
                poster_url: v.get("poster_url").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                year: v.get("year").and_then(|x| x.as_u64()).map(|n| n as u16),
                imdb_rating: v.get("imdb_rating").and_then(|x| x.as_str()).map(|s| s.to_string()),
                added_at: v.get("added_at").and_then(|x| x.as_u64()).unwrap_or(0),
            })
        })
        .collect()
}

pub fn save_library(entries: &[MediaLibraryEntry]) {
    let arr: Vec<Value> = entries
        .iter()
        .map(|e| {
            json!({
                "imdb_id": e.imdb_id,
                "media_type": e.media_type,
                "title": e.title,
                "poster_url": e.poster_url,
                "year": e.year,
                "imdb_rating": e.imdb_rating,
                "added_at": e.added_at,
            })
        })
        .collect();
    let _ = fs::write(
        data_file("movies_library.json"),
        serde_json::to_string_pretty(&Value::Array(arr)).unwrap_or_default(),
    );
}

// --- Progress / Continue Watching

pub fn load_progress() -> Vec<MediaProgressEntry> {
    let Ok(txt) = fs::read_to_string(data_file("movies_progress.json")) else {
        return Vec::new();
    };
    let Ok(Value::Array(arr)) = serde_json::from_str(&txt) else {
        return Vec::new();
    };
    let mut out: Vec<MediaProgressEntry> = arr
        .into_iter()
        .filter_map(|v| {
            Some(MediaProgressEntry {
                imdb_id: v.get("imdb_id")?.as_str()?.to_string(),
                media_type: v.get("media_type")?.as_str()?.to_string(),
                title: v.get("title")?.as_str()?.to_string(),
                poster_url: v.get("poster_url").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                season: v.get("season").and_then(|x| x.as_u64()).map(|n| n as u32),
                episode: v.get("episode").and_then(|x| x.as_u64()).map(|n| n as u32),
                episode_title: v.get("episode_title").and_then(|x| x.as_str()).map(|s| s.to_string()),
                position_secs: v.get("position_secs").and_then(|x| x.as_f64()).unwrap_or(0.0),
                duration_secs: v.get("duration_secs").and_then(|x| x.as_f64()).unwrap_or(0.0),
                updated_at: v.get("updated_at").and_then(|x| x.as_u64()).unwrap_or(0),
            })
        })
        .collect();
    out.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    out
}

pub fn save_progress(entries: &[MediaProgressEntry]) {
    let arr: Vec<Value> = entries
        .iter()
        .take(150)
        .map(|e| {
            json!({
                "imdb_id": e.imdb_id,
                "media_type": e.media_type,
                "title": e.title,
                "poster_url": e.poster_url,
                "season": e.season,
                "episode": e.episode,
                "episode_title": e.episode_title,
                "position_secs": e.position_secs,
                "duration_secs": e.duration_secs,
                "updated_at": e.updated_at,
            })
        })
        .collect();
    let _ = fs::write(
        data_file("movies_progress.json"),
        serde_json::to_string_pretty(&Value::Array(arr)).unwrap_or_default(),
    );
}

pub fn record_progress(entry: MediaProgressEntry) {
    let mut all = load_progress();
    all.retain(|e| {
        !(e.imdb_id == entry.imdb_id && e.season == entry.season && e.episode == entry.episode)
    });
    all.insert(0, entry);
    save_progress(&all);
}

// --- Per-section Search History (manga / anime / movies)

pub const MAX_SEARCH_HISTORY: usize = 10;

pub fn load_search_history(section: &str) -> Vec<String> {
    let Ok(txt) = fs::read_to_string(data_file("search_history.json")) else {
        return Vec::new();
    };
    let Ok(Value::Object(map)) = serde_json::from_str(&txt) else {
        return Vec::new();
    };
    map.get(section)
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str())
                .map(|s| s.to_string())
                .take(MAX_SEARCH_HISTORY)
                .collect()
        })
        .unwrap_or_default()
}

fn save_search_history_map(map: &HashMap<String, Vec<String>>) {
    let obj: serde_json::Map<String, Value> = map
        .iter()
        .map(|(k, v)| {
            (
                k.clone(),
                Value::Array(v.iter().map(|s| Value::String(s.clone())).collect()),
            )
        })
        .collect();
    let _ = fs::write(
        data_file("search_history.json"),
        serde_json::to_string_pretty(&Value::Object(obj)).unwrap_or_default(),
    );
}

fn load_all_search_history() -> HashMap<String, Vec<String>> {
    let Ok(txt) = fs::read_to_string(data_file("search_history.json")) else {
        return HashMap::new();
    };
    let Ok(Value::Object(map)) = serde_json::from_str(&txt) else {
        return HashMap::new();
    };
    map.into_iter()
        .map(|(k, v)| {
            let items = v
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str())
                        .map(|s| s.to_string())
                        .collect()
                })
                .unwrap_or_default();
            (k, items)
        })
        .collect()
}

pub fn add_search_history(section: &str, query: &str) {
    let q = query.trim();
    if q.is_empty() {
        return;
    }
    let mut all = load_all_search_history();
    let list = all.entry(section.to_string()).or_default();
    let lower = q.to_ascii_lowercase();
    list.retain(|item| item.to_ascii_lowercase() != lower);
    list.insert(0, q.to_string());
    list.truncate(MAX_SEARCH_HISTORY);
    save_search_history_map(&all);
}

pub fn remove_search_history_item(section: &str, query: &str) {
    let mut all = load_all_search_history();
    if let Some(list) = all.get_mut(section) {
        list.retain(|item| item != query);
    }
    save_search_history_map(&all);
}

pub fn clear_search_history(section: &str) {
    let mut all = load_all_search_history();
    all.insert(section.to_string(), Vec::new());
    save_search_history_map(&all);
}

pub fn now_secs() -> u64 {
    now_unix_secs()
}

//! Native Anime catalog (AniList GraphQL), stream resolver (ported from ani-cli 5.2 / Miruro),
//! and isolated Anime Watchlist & Watch Progress persistence.

use regex::Regex;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MIRURO_BASE: &str = "https://miruro.cx";
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36";

// ---------------------------------------------------------------- Data models

#[derive(Debug, Clone)]
pub struct AnimeItem {
    pub anilist_id: u64,
    pub title: String,
    pub alt_title: Option<String>,
    pub cover_url: String,
    pub banner_url: Option<String>,
    pub score: Option<u32>,
    pub episodes: Option<u32>,
    pub status: String,
    pub description: String,
}

#[derive(Debug, Clone, Default)]
pub struct AnimeCatalog {
    pub famous: Vec<AnimeItem>,
    pub airing: Vec<AnimeItem>,
    pub trending: Vec<AnimeItem>,
    pub newest: Vec<AnimeItem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AnimeBrowseSort {
    Popularity,
    Airing,
    Trending,
    Newest,
}

impl AnimeBrowseSort {
    pub fn label(self) -> &'static str {
        match self {
            Self::Popularity => "Famous",
            Self::Airing => "Airing",
            Self::Trending => "Trending",
            Self::Newest => "Newest",
        }
    }
}

#[derive(Debug, Clone)]
pub struct MiruroMatch {
    pub miruro_id: String,
    pub anilist_id: Option<u64>,
    pub mal_id: Option<u64>,
    pub title: String,
}

#[derive(Debug, Clone)]
pub struct AnimeStream {
    pub quality: String,
    pub server: String,
    pub url: String,
    pub referer: String,
    pub origin: String,
    pub is_hls: bool,
    pub audio_url: Option<String>,
    pub subtitle_url: Option<String>,
    pub user_agent: Option<String>,
    pub cookie: Option<String>,
}

#[derive(Debug, Clone)]
pub struct AnimeLibraryEntry {
    pub anilist_id: u64,
    pub title: String,
    pub alt_title: Option<String>,
    pub cover_url: String,
    pub score: Option<u32>,
    pub episodes: Option<u32>,
    pub status: String,
    pub description: String,
    pub miruro_id: Option<String>,
    pub added_at: u64,
}

#[derive(Debug, Clone)]
pub struct AnimeProgressEntry {
    pub anilist_id: u64,
    pub title: String,
    pub cover_url: String,
    pub episode: String,
    pub position_secs: f64,
    pub duration_secs: f64,
    pub watched: bool,
    pub dub: bool,
    pub updated_at: u64,
}

pub fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

// ---------------------------------------------------------------- AniList GraphQL (type: ANIME)

fn http_agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(15))
        .build()
}

fn anilist_cache() -> &'static std::sync::Mutex<HashMap<String, (std::time::Instant, Value)>> {
    static CACHE: OnceLock<std::sync::Mutex<HashMap<String, (std::time::Instant, Value)>>> =
        OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(HashMap::new()))
}

fn post_anilist(payload: &str) -> Result<Value, String> {
    if let Ok(guard) = anilist_cache().lock() {
        if let Some((ts, val)) = guard.get(payload) {
            if ts.elapsed() < Duration::from_secs(300) {
                return Ok(val.clone());
            }
        }
    }
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(12))
        .timeout_read(Duration::from_secs(18))
        .build();

    let mut last_err = String::new();
    for attempt in 0..3 {
        let res = agent
            .post("https://graphql.anilist.co")
            .set("Content-Type", "application/json")
            .set("Accept", "application/json")
            .set("User-Agent", "ComicHut/0.3.1")
            .send_string(payload);
        match res {
            Ok(resp) => {
                let text = resp
                    .into_string()
                    .map_err(|e| format!("AniList read error: {e}"))?;
                let val: Value =
                    serde_json::from_str(&text).map_err(|e| format!("AniList JSON error: {e}"))?;
                if let Ok(mut guard) = anilist_cache().lock() {
                    if guard.len() > 160 {
                        guard.clear();
                    }
                    guard.insert(payload.to_string(), (std::time::Instant::now(), val.clone()));
                }
                return Ok(val);
            }
            Err(ureq::Error::Status(429, resp)) => {
                let retry_after = resp
                    .header("retry-after")
                    .and_then(|s| s.trim().parse::<u64>().ok())
                    .unwrap_or(1 + attempt as u64 * 2)
                    .clamp(1, 5);
                last_err = "AniList rate limit (HTTP 429)".to_string();
                if attempt < 2 {
                    std::thread::sleep(Duration::from_secs(retry_after));
                    continue;
                }
            }
            Err(e) => {
                return Err(format!("AniList network error: {e}"));
            }
        }
    }
    Err(last_err)
}

fn jikan_search_fallback(query_text: &str) -> Result<Vec<AnimeItem>, String> {
    let encoded: String = query_text
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            b' ' => "%20".to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect();
    let url = format!("https://api.jikan.moe/v4/anime?q={encoded}&limit=24&sfw=true");
    let resp = http_agent()
        .get(&url)
        .set("User-Agent", USER_AGENT)
        .set("Accept", "application/json")
        .call()
        .map_err(|e| format!("Fallback search error: {e}"))?;
    let text = resp
        .into_string()
        .map_err(|e| format!("Fallback read error: {e}"))?;
    let v: Value =
        serde_json::from_str(&text).map_err(|e| format!("Fallback JSON error: {e}"))?;
    let mut out = Vec::new();
    if let Some(arr) = v.get("data").and_then(Value::as_array) {
        for m in arr {
            let mal_id = m.get("mal_id").and_then(Value::as_u64).unwrap_or(0);
            if mal_id == 0 {
                continue;
            }
            let eng = m
                .get("title_english")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let def = m
                .get("title")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let Some(title_s) = eng.or(def) else {
                continue;
            };
            let alt_title = match (eng, def) {
                (Some(e), Some(r)) if !e.eq_ignore_ascii_case(r) => Some(r.to_string()),
                _ => None,
            };
            let cover_url = m
                .pointer("/images/jpg/large_image_url")
                .or_else(|| m.pointer("/images/jpg/image_url"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let score = m
                .get("score")
                .and_then(Value::as_f64)
                .map(|s| (s * 10.0).round() as u32);
            let episodes = m.get("episodes").and_then(Value::as_u64).map(|e| e as u32);
            let status = m
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let description = m
                .get("synopsis")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            out.push(AnimeItem {
                anilist_id: mal_id,
                title: title_s.to_string(),
                alt_title,
                cover_url,
                banner_url: None,
                score,
                episodes,
                status,
                description,
            });
        }
    }
    if out.is_empty() {
        Err("No matching anime found.".to_string())
    } else {
        Ok(out)
    }
}

fn strip_html_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                if !out.ends_with(' ') && !out.ends_with('\n') {
                    out.push(' ');
                }
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.replace("&quot;", "\"")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&#039;", "'")
        .replace("&apos;", "'")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn parse_anilist_anime(arr: &[Value]) -> Vec<AnimeItem> {
    arr.iter()
        .filter_map(|m| {
            let id = m.get("id").and_then(Value::as_u64)?;
            let eng = m
                .pointer("/title/english")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let rom = m
                .pointer("/title/romaji")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let title = eng.or(rom)?.to_string();
            let alt_title = match (eng, rom) {
                (Some(e), Some(r)) if !e.eq_ignore_ascii_case(r) => Some(r.to_string()),
                _ => None,
            };
            let cover_url = m
                .pointer("/coverImage/large")
                .or_else(|| m.pointer("/coverImage/medium"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let score = m.get("averageScore").and_then(Value::as_u64).map(|s| s as u32);
            let episodes = m.get("episodes").and_then(Value::as_u64).map(|e| e as u32);
            let status = m
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let description = m
                .get("description")
                .and_then(Value::as_str)
                .map(strip_html_tags)
                .unwrap_or_default();
            let banner_url = m
                .get("bannerImage")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            Some(AnimeItem {
                anilist_id: id,
                title,
                alt_title,
                cover_url,
                banner_url,
                score,
                episodes,
                status,
                description,
            })
        })
        .collect()
}

pub fn fetch_anime_catalog() -> Result<AnimeCatalog, String> {
    let query = r#"
query {
  famous: Page(page: 1, perPage: 18) {
    media(type: ANIME, isAdult: false, sort: [POPULARITY_DESC]) {
      id title { english romaji } coverImage { large medium } bannerImage averageScore episodes status description(asHtml: false)
    }
  }
  airing: Page(page: 1, perPage: 18) {
    media(type: ANIME, status: RELEASING, isAdult: false, sort: [POPULARITY_DESC]) {
      id title { english romaji } coverImage { large medium } bannerImage averageScore episodes status description(asHtml: false)
    }
  }
  trending: Page(page: 1, perPage: 18) {
    media(type: ANIME, isAdult: false, sort: [TRENDING_DESC, POPULARITY_DESC]) {
      id title { english romaji } coverImage { large medium } bannerImage averageScore episodes status description(asHtml: false)
    }
  }
  newest: Page(page: 1, perPage: 18) {
    media(type: ANIME, isAdult: false, popularity_greater: 150, sort: [START_DATE_DESC]) {
      id title { english romaji } coverImage { large medium } bannerImage averageScore episodes status description(asHtml: false)
    }
  }
}
"#;
    let payload = json!({ "query": query }).to_string();
    let v = post_anilist(&payload)?;
    let grab = |key: &str| {
        v.pointer(&format!("/data/{key}/media"))
            .and_then(Value::as_array)
            .map(|a| parse_anilist_anime(a))
            .unwrap_or_default()
    };
    Ok(AnimeCatalog {
        famous: grab("famous"),
        airing: grab("airing"),
        trending: grab("trending"),
        newest: grab("newest"),
    })
}

pub fn fetch_anime_search(query_text: &str) -> Result<Vec<AnimeItem>, String> {
    let query = r#"
query ($search: String) {
  Page(page: 1, perPage: 36) {
    media(type: ANIME, search: $search, isAdult: false, sort: [SEARCH_MATCH, POPULARITY_DESC]) {
      id title { english romaji } coverImage { large medium } bannerImage averageScore episodes status description(asHtml: false)
    }
  }
}
"#;
    let payload = json!({
        "query": query,
        "variables": { "search": query_text }
    })
    .to_string();
    match post_anilist(&payload) {
        Ok(v) => {
            let arr = v
                .pointer("/data/Page/media")
                .and_then(Value::as_array)
                .ok_or_else(|| "Unexpected AniList anime search response".to_string())?;
            Ok(parse_anilist_anime(arr))
        }
        Err(_) => jikan_search_fallback(query_text),
    }
}

pub fn fetch_anime_full_page(sort: AnimeBrowseSort, page: u32) -> Result<(Vec<AnimeItem>, bool), String> {
    let (status_filter, sort_expr) = match sort {
        AnimeBrowseSort::Popularity => ("", "[POPULARITY_DESC]"),
        AnimeBrowseSort::Airing => ("status: RELEASING,", "[POPULARITY_DESC]"),
        AnimeBrowseSort::Trending => ("", "[TRENDING_DESC, POPULARITY_DESC]"),
        AnimeBrowseSort::Newest => ("popularity_greater: 150,", "[START_DATE_DESC]"),
    };
    let query = format!(
        r#"
query ($page: Int) {{
  Page(page: $page, perPage: 36) {{
    pageInfo {{ hasNextPage }}
    media(type: ANIME, {status_filter} isAdult: false, sort: {sort_expr}) {{
      id title {{ english romaji }} coverImage {{ large medium }} bannerImage averageScore episodes status description(asHtml: false)
    }}
  }}
}}
"#
    );
    let payload = json!({
        "query": query,
        "variables": { "page": page }
    })
    .to_string();
    let v = post_anilist(&payload)?;
    let has_next = v
        .pointer("/data/Page/pageInfo/hasNextPage")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let arr = v
        .pointer("/data/Page/media")
        .and_then(Value::as_array)
        .ok_or_else(|| "Unexpected AniList page response".to_string())?;
    Ok((parse_anilist_anime(arr), has_next))
}

// ---------------------------------------------------------------- Miruro scraper (ani-cli 5.2 port)

fn preferred_curl_bin() -> Option<&'static str> {
    static BIN: OnceLock<Option<&'static str>> = OnceLock::new();
    *BIN.get_or_init(|| {
        for cand in [
            "curl_firefox135",
            "curl_chrome136",
            "curl_chrome116",
            "curl_ff117",
            "curl",
        ] {
            if Command::new(cand)
                .arg("--version")
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
            {
                return Some(cand);
            }
        }
        None
    })
}

fn miruro_get(url: &str, referer: Option<&str>, origin: Option<&str>) -> Result<String, String> {
    if let Some(curl) = preferred_curl_bin() {
        let mut cmd = Command::new(curl);
        cmd.args(["-sL", "-A", USER_AGENT, "--max-time", "14"]);
        if let Some(r) = referer.filter(|s| !s.is_empty()) {
            cmd.args(["-H", &format!("Referer: {r}")]);
        }
        if let Some(o) = origin.filter(|s| !s.is_empty()) {
            cmd.args(["-H", &format!("Origin: {o}")]);
        }
        cmd.arg(url);
        if let Ok(out) = cmd.output() {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout).into_owned();
                if text.to_lowercase().contains("<title>just a moment") {
                    return Err("Blocked by Cloudflare on miruro.cx".to_string());
                }
                if !text.is_empty() {
                    return Ok(text);
                }
            }
        }
    }
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(12))
        .timeout_read(Duration::from_secs(16))
        .build();
    let mut req = agent.get(url).set("User-Agent", USER_AGENT);
    if let Some(r) = referer.filter(|s| !s.is_empty()) {
        req = req.set("Referer", r);
    }
    if let Some(o) = origin.filter(|s| !s.is_empty()) {
        req = req.set("Origin", o);
    }
    let resp = req.call().map_err(|e| format!("Miruro fetch failed: {e}"))?;
    let text = resp
        .into_string()
        .map_err(|e| format!("Miruro read failed: {e}"))?;
    if text.to_lowercase().contains("<title>just a moment") {
        return Err("Blocked by Cloudflare on miruro.cx".to_string());
    }
    Ok(text)
}

fn url_encode_query(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub fn miruro_search(query: &str) -> Result<Vec<MiruroMatch>, String> {
    let url = format!("{MIRURO_BASE}/search?q={}", url_encode_query(query));
    let page = miruro_get(&url, None, None)?;
    let Some(items_start) = page.find("items:[") else {
        return Ok(Vec::new());
    };
    let rest = &page[items_start + 7..];
    let items_slice = rest
        .find("],entityItems:")
        .map(|i| &rest[..i])
        .unwrap_or(rest);

    let re_id = Regex::new(r#"^\{id:"([^"]+)""#).unwrap();
    let re_al = Regex::new(r#"anilist:\["(\d+)"\]"#).unwrap();
    let re_mal = Regex::new(r#"mal:\["(\d+)"\]"#).unwrap();
    let re_eng = Regex::new(r#"english:"([^"]+)""#).unwrap();
    let re_rom = Regex::new(r#"romaji:"([^"]+)""#).unwrap();

    let mut out = Vec::new();
    for chunk in items_slice.split("},{id:\"") {
        let normalized = if chunk.starts_with("{id:\"") {
            chunk.to_string()
        } else {
            format!("{{id:\"{chunk}")
        };
        let Some(id_cap) = re_id.captures(&normalized) else {
            continue;
        };
        let miruro_id = id_cap[1].to_string();
        let anilist_id = re_al
            .captures(&normalized)
            .and_then(|c| c[1].parse::<u64>().ok());
        let mal_id = re_mal
            .captures(&normalized)
            .and_then(|c| c[1].parse::<u64>().ok());
        let title = re_eng
            .captures(&normalized)
            .or_else(|| re_rom.captures(&normalized))
            .map(|c| c[1].to_string())
            .unwrap_or_else(|| miruro_id.clone());
        out.push(MiruroMatch {
            miruro_id,
            anilist_id,
            mal_id,
            title,
        });
    }
    Ok(out)
}

pub fn miruro_resolve_show(
    anilist_id: u64,
    title: &str,
    alt_title: Option<&str>,
) -> Result<String, String> {
    let mut candidates = miruro_search(title)?;
    if let Some(m) = candidates.iter().find(|c| c.anilist_id == Some(anilist_id)) {
        return Ok(m.miruro_id.clone());
    }
    if let Some(alt) = alt_title {
        if let Ok(alt_cands) = miruro_search(alt) {
            if let Some(m) = alt_cands.iter().find(|c| c.anilist_id == Some(anilist_id)) {
                return Ok(m.miruro_id.clone());
            }
            if candidates.is_empty() {
                candidates = alt_cands;
            }
        }
    }
    let needle = title.to_lowercase();
    if let Some(m) = candidates
        .iter()
        .find(|c| c.title.to_lowercase() == needle)
        .or_else(|| candidates.first())
    {
        return Ok(m.miruro_id.clone());
    }
    Err(format!("No Miruro match found for \"{title}\""))
}

pub fn miruro_episodes(miruro_id: &str) -> Result<Vec<String>, String> {
    let url = format!("{MIRURO_BASE}/watch/{miruro_id}/x?ep=1");
    let page = miruro_get(&url, None, None)?;
    let re = Regex::new(r#"(?:[,{;]number:|\.number=)(\d+(?:\.\d+)?)"#).unwrap();
    let mut map: BTreeMap<u64, String> = BTreeMap::new();
    for cap in re.captures_iter(&page) {
        let s = cap[1].to_string();
        if let Ok(f) = s.parse::<f64>() {
            let key = (f * 1000.0).round() as u64;
            map.entry(key).or_insert(s);
        }
    }
    Ok(map.into_values().collect())
}

fn resolve_m3u8_url(base_url: &str, rel: &str) -> String {
    let rel = rel.trim();
    if rel.starts_with("http://") || rel.starts_with("https://") {
        return rel.to_string();
    }
    if rel.starts_with("//") {
        return format!("https:{rel}");
    }
    let no_query = base_url.split('?').next().unwrap_or(base_url);
    if rel.starts_with('/') {
        let mut parts = no_query.split('/');
        let scheme = parts.next().unwrap_or("https:");
        let _ = parts.next();
        let host = parts.next().unwrap_or("");
        return format!("{scheme}//{host}{rel}");
    }
    let dir = no_query
        .rfind('/')
        .map(|i| &no_query[..=i])
        .unwrap_or(no_query);
    format!("{dir}{rel}")
}

fn parse_m3u8_variants(playlist: &str, playlist_url: &str) -> (Vec<(String, String)>, Option<String>) {
    if !playlist.contains("#EXTM3U") {
        return (Vec::new(), None);
    }
    let lines: Vec<&str> = playlist.lines().map(|l| l.trim()).collect();
    let re_uri = Regex::new(r#"URI="([^"]+)""#).unwrap();
    let re_res = Regex::new(r#"RESOLUTION=\d+x(\d+)"#).unwrap();

    let mut audio_url: Option<String> = None;
    for l in &lines {
        if l.starts_with("#EXT-X-MEDIA:") && l.contains("TYPE=AUDIO") && l.contains("DEFAULT=YES") {
            if let Some(c) = re_uri.captures(l) {
                audio_url = Some(resolve_m3u8_url(playlist_url, &c[1]));
                break;
            }
        }
    }
    if audio_url.is_none() {
        for l in &lines {
            if l.starts_with("#EXT-X-MEDIA:") && l.contains("TYPE=AUDIO") {
                if let Some(c) = re_uri.captures(l) {
                    audio_url = Some(resolve_m3u8_url(playlist_url, &c[1]));
                    break;
                }
            }
        }
    }

    let mut variants: Vec<(u32, String, String)> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if lines[i].starts_with("#EXT-X-STREAM-INF:") {
            let (q_num, q_label) = re_res
                .captures(lines[i])
                .and_then(|c| c[1].parse::<u32>().ok())
                .map(|h| (h, format!("{h}p")))
                .unwrap_or((0, "Auto".to_string()));
            if let Some(next_line) = lines.get(i + 1) {
                if !next_line.is_empty() && !next_line.starts_with('#') {
                    let abs = resolve_m3u8_url(playlist_url, next_line);
                    variants.push((q_num, q_label, abs));
                }
            }
            i += 2;
        } else {
            i += 1;
        }
    }
    variants.sort_by(|a, b| b.0.cmp(&a.0));
    if variants.is_empty() {
        return (
            vec![("Auto".to_string(), playlist_url.to_string())],
            audio_url,
        );
    }
    (
        variants.into_iter().map(|(_, q, u)| (q, u)).collect(),
        audio_url,
    )
}

fn quality_rank(q: &str) -> u32 {
    q.trim_end_matches('p')
        .parse::<u32>()
        .unwrap_or(0)
}

pub fn miruro_streams(miruro_id: &str, ep_no: &str, dub: bool) -> Result<Vec<AnimeStream>, String> {
    let url = format!("{MIRURO_BASE}/watch/{miruro_id}/x?ep={ep_no}");
    let page = miruro_get(&url, None, None)?;

    let Some(tracks_pos) = page.find("tracks:[") else {
        return Err("No stream tracks found on Miruro page".to_string());
    };
    let hoisted = &page[..tracks_pos];
    let after_tracks = &page[tracks_pos + 8..];
    let tracks_slice = after_tracks
        .find("],config:")
        .map(|i| &after_tracks[..i])
        .unwrap_or(after_tracks);

    let wanted_kinds: &[&str] = if dub { &["dub"] } else { &["ssub", "sub"] };

    let re_file = Regex::new(r#"file:"([^"]+)""#).unwrap();
    let re_sub_var = Regex::new(r#"subtitles:([a-zA-Z0-9_$]+)[,}]"#).unwrap();
    let re_srv_name = Regex::new(r#"^\{server:"([^"]+)""#).unwrap();
    let re_refr = Regex::new(r#"Referer:"([^"]*)""#).unwrap();
    let re_orig = Regex::new(r#"Origin:"([^"]*)""#).unwrap();
    let re_streams_arr = Regex::new(r#"streams:\[([^\]]*)\]"#).unwrap();
    let re_url = Regex::new(r#"url:"([^"]+)""#).unwrap();
    let re_fmt = Regex::new(r#"format:"([^"]+)""#).unwrap();
    let re_qual = Regex::new(r#"quality:"([^"]+)""#).unwrap();

    let mut collected: Vec<AnimeStream> = Vec::new();

    for &kind in wanted_kinds {
        let marker = format!("{{track:\"{kind}\"");
        let Some(kind_pos) = tracks_slice.find(&marker) else {
            continue;
        };
        let rest_kind = &tracks_slice[kind_pos..];
        let kind_block = rest_kind[marker.len()..]
            .find("{track:\"")
            .map(|i| &rest_kind[..marker.len() + i])
            .unwrap_or(rest_kind);

        for prov_part in kind_block.split("{provider:\"").skip(1) {
            let prov = format!("{{provider:\"{prov_part}");
            // Extract English subtitle file
            let mut sub_url: Option<String> = None;
            for sub_obj in prov.split("},{") {
                let is_en = sub_obj.contains("language:\"en")
                    || sub_obj.contains("language:\"En")
                    || sub_obj.contains("label:\"English")
                    || sub_obj.contains("label:\"english");
                if is_en {
                    if let Some(c) = re_file.captures(sub_obj) {
                        let candidate = c[1].to_string();
                        let is_default = sub_obj.contains("default:true");
                        if sub_url.is_none() || is_default {
                            sub_url = Some(candidate);
                        }
                    }
                }
            }
            if sub_url.is_none() {
                if let Some(vc) = re_sub_var.captures(&prov) {
                    let var_name = &vc[1];
                    let prefix = format!("{var_name}[");
                    for seg in hoisted.split(&prefix).skip(1) {
                        let end = seg.find(';').unwrap_or(seg.len().min(300));
                        let s = &seg[..end];
                        if s.contains("language:\"en") || s.contains("label:\"English") {
                            if let Some(c) = re_file.captures(s) {
                                sub_url = Some(c[1].to_string());
                                if s.contains("default:true") {
                                    break;
                                }
                            }
                        }
                    }
                }
            }

            for srv_part in prov.split("{server:\"").skip(1) {
                let srv = format!("{{server:\"{srv_part}");
                let Some(name_cap) = re_srv_name.captures(&srv) else {
                    continue;
                };
                let server_name = name_cap[1].to_string();
                let referer = re_refr
                    .captures(&srv)
                    .map(|c| c[1].to_string())
                    .unwrap_or_default();
                let origin = re_orig
                    .captures(&srv)
                    .map(|c| c[1].to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| {
                        if let Some(idx) = referer.find("://") {
                            let rest = &referer[idx + 3..];
                            let host = rest.split('/').next().unwrap_or("");
                            if !host.is_empty() {
                                return format!("{}://{host}", &referer[..idx]);
                            }
                        }
                        String::new()
                    });

                let Some(arr_cap) = re_streams_arr.captures(&srv) else {
                    continue;
                };
                let arr_body = &arr_cap[1];
                for st_chunk in arr_body.split("},{url:\"") {
                    let st = if st_chunk.starts_with("{url:\"") {
                        st_chunk.to_string()
                    } else {
                        format!("{{url:\"{st_chunk}")
                    };
                    let Some(u_cap) = re_url.captures(&st) else {
                        continue;
                    };
                    let stream_url = u_cap[1].to_string();
                    let fmt = re_fmt
                        .captures(&st)
                        .map(|c| c[1].to_string())
                        .unwrap_or_default();
                    if fmt.contains("hls") || stream_url.contains(".m3u8") {
                        if let Ok(playlist) = miruro_get(
                            &stream_url,
                            (!referer.is_empty()).then_some(referer.as_str()),
                            (!origin.is_empty()).then_some(origin.as_str()),
                        ) {
                            let (variants, audio_url) = parse_m3u8_variants(&playlist, &stream_url);
                            for (q, v_url) in variants {
                                collected.push(AnimeStream {
                                    quality: q,
                                    server: server_name.clone(),
                                    url: v_url,
                                    referer: referer.clone(),
                                    origin: origin.clone(),
                                    is_hls: true,
                                    audio_url: audio_url.clone(),
                                    subtitle_url: sub_url.clone(),
                                    user_agent: None,
                                    cookie: None,
                                });
                            }
                        } else {
                            // Even if playlist pre-fetch failed, mpv can try the master m3u8 directly
                            collected.push(AnimeStream {
                                quality: "Auto".to_string(),
                                server: server_name.clone(),
                                url: stream_url,
                                referer: referer.clone(),
                                origin: origin.clone(),
                                is_hls: true,
                                audio_url: None,
                                subtitle_url: sub_url.clone(),
                                user_agent: None,
                                cookie: None,
                            });
                        }
                    } else {
                        let q = re_qual
                            .captures(&st)
                            .map(|c| c[1].to_string())
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| "Auto".to_string());
                        collected.push(AnimeStream {
                            quality: q,
                            server: server_name.clone(),
                            url: stream_url,
                            referer: referer.clone(),
                            origin: origin.clone(),
                            is_hls: false,
                            audio_url: None,
                            subtitle_url: sub_url.clone(),
                            user_agent: None,
                            cookie: None,
                        });
                    }
                }
            }
        }
        if !collected.is_empty() {
            break;
        }
    }

    if collected.is_empty() {
        return Err(format!(
            "No playable {} streams found for episode {ep_no}",
            if dub { "dub" } else { "sub" }
        ));
    }
    collected.sort_by(|a, b| {
        quality_rank(&b.quality)
            .cmp(&quality_rank(&a.quality))
            .then_with(|| b.subtitle_url.is_some().cmp(&a.subtitle_url.is_some()))
    });
    Ok(collected)
}

// ---------------------------------------------------------------- Isolated Anime Persistence

fn anime_library_path() -> Option<PathBuf> {
    Some(crate::app_paths::data_dir()?.join("anime_library.json"))
}

fn anime_progress_path() -> Option<PathBuf> {
    Some(crate::app_paths::data_dir()?.join("anime_progress.json"))
}

pub fn load_anime_library() -> HashMap<u64, AnimeLibraryEntry> {
    let mut map = HashMap::new();
    let Some(path) = anime_library_path() else {
        return map;
    };
    let Ok(raw) = fs::read_to_string(path) else {
        return map;
    };
    let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(&raw) else {
        return map;
    };
    for v in arr {
        let Some(id) = v.get("anilist_id").and_then(Value::as_u64) else {
            continue;
        };
        map.insert(
            id,
            AnimeLibraryEntry {
                anilist_id: id,
                title: v.get("title").and_then(Value::as_str).unwrap_or("").to_string(),
                alt_title: v.get("alt_title").and_then(Value::as_str).map(str::to_string),
                cover_url: v.get("cover_url").and_then(Value::as_str).unwrap_or("").to_string(),
                score: v.get("score").and_then(Value::as_u64).map(|s| s as u32),
                episodes: v.get("episodes").and_then(Value::as_u64).map(|e| e as u32),
                status: v.get("status").and_then(Value::as_str).unwrap_or("").to_string(),
                description: v.get("description").and_then(Value::as_str).unwrap_or("").to_string(),
                miruro_id: v.get("miruro_id").and_then(Value::as_str).map(str::to_string),
                added_at: v.get("added_at").and_then(Value::as_u64).unwrap_or(0),
            },
        );
    }
    map
}

pub fn save_anime_library(map: &HashMap<u64, AnimeLibraryEntry>) {
    let Some(path) = anime_library_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let arr: Vec<Value> = map
        .values()
        .map(|e| {
            json!({
                "anilist_id": e.anilist_id,
                "title": e.title,
                "alt_title": e.alt_title,
                "cover_url": e.cover_url,
                "score": e.score,
                "episodes": e.episodes,
                "status": e.status,
                "description": e.description,
                "miruro_id": e.miruro_id,
                "added_at": e.added_at,
            })
        })
        .collect();
    if let Ok(bytes) = serde_json::to_vec_pretty(&arr) {
        let _ = fs::write(path, bytes);
    }
}

pub fn load_anime_progress() -> HashMap<(u64, String), AnimeProgressEntry> {
    let mut map = HashMap::new();
    let Some(path) = anime_progress_path() else {
        return map;
    };
    let Ok(raw) = fs::read_to_string(path) else {
        return map;
    };
    let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(&raw) else {
        return map;
    };
    for v in arr {
        let Some(id) = v.get("anilist_id").and_then(Value::as_u64) else {
            continue;
        };
        let ep = v
            .get("episode")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if ep.is_empty() {
            continue;
        }
        map.insert(
            (id, ep.clone()),
            AnimeProgressEntry {
                anilist_id: id,
                title: v.get("title").and_then(Value::as_str).unwrap_or("").to_string(),
                cover_url: v.get("cover_url").and_then(Value::as_str).unwrap_or("").to_string(),
                episode: ep,
                position_secs: v.get("position_secs").and_then(Value::as_f64).unwrap_or(0.0),
                duration_secs: v.get("duration_secs").and_then(Value::as_f64).unwrap_or(0.0),
                watched: v.get("watched").and_then(Value::as_bool).unwrap_or(false),
                dub: v.get("dub").and_then(Value::as_bool).unwrap_or(false),
                updated_at: v.get("updated_at").and_then(Value::as_u64).unwrap_or(0),
            },
        );
    }
    map
}

pub fn save_anime_progress(map: &HashMap<(u64, String), AnimeProgressEntry>) {
    let Some(path) = anime_progress_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let arr: Vec<Value> = map
        .values()
        .map(|e| {
            json!({
                "anilist_id": e.anilist_id,
                "title": e.title,
                "cover_url": e.cover_url,
                "episode": e.episode,
                "position_secs": e.position_secs,
                "duration_secs": e.duration_secs,
                "watched": e.watched,
                "dub": e.dub,
                "updated_at": e.updated_at,
            })
        })
        .collect();
    if let Ok(bytes) = serde_json::to_vec_pretty(&arr) {
        let _ = fs::write(path, bytes);
    }
}

// ---------------------------------------------------------------- Seasons & IMDb-style Episode Metadata

#[derive(Debug, Clone)]
pub struct AnimeSeason {
    pub anilist_id: u64,
    pub title: String,
    pub alt_title: String,
    pub short_label: String,
    pub format: String,
    pub year: Option<u32>,
    pub episodes: Option<u32>,
    pub score: Option<u32>,
    pub status: String,
    pub cover_url: String,
    pub description: String,
}

impl AnimeSeason {
    pub fn to_anime_item(&self) -> AnimeItem {
        AnimeItem {
            anilist_id: self.anilist_id,
            title: self.title.clone(),
            alt_title: (!self.alt_title.is_empty()).then(|| self.alt_title.clone()),
            cover_url: self.cover_url.clone(),
            banner_url: None,
            score: self.score,
            episodes: self.episodes,
            status: self.status.clone(),
            description: self.description.clone(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct EpisodeMeta {
    pub number: String,
    pub title: String,
    pub thumbnail: String,
    pub overview: String,
    pub air_date: String,
    pub runtime_mins: Option<u32>,
    pub rating: Option<String>,
    pub is_special: bool,
}

#[derive(Debug, Clone, Default)]
pub struct ShowMetaBundle {
    pub imdb_id: Option<String>,
    pub imdb_rating: Option<String>,
    pub is_movie: bool,
    pub episodes: HashMap<String, EpisodeMeta>,
}

#[derive(Debug, Clone)]
pub struct ExternalSubtitle {
    pub id: String,
    pub lang: String,
    pub lang_label: String,
    pub release: String,
    pub source: String,
    pub url: String,
}

#[derive(Debug, Clone)]
pub struct AnimeUpdateEntry {
    pub anilist_id: u64,
    pub title: String,
    pub cover_url: String,
    pub total_episodes: Option<u32>,
    pub latest_aired_ep: Option<u32>,
    pub next_ep: Option<u32>,
    pub time_until_next_secs: Option<i64>,
    pub status: String,
}

pub fn is_special_episode(ep: &str, meta: Option<&EpisodeMeta>) -> bool {
    if meta.map_or(false, |m| m.is_special) {
        return true;
    }
    let t = ep.trim();
    if t.is_empty() {
        return false;
    }
    let low = t.to_lowercase();
    if low == "0"
        || low.starts_with('s')
        || low.starts_with("ova")
        || low.starts_with("oad")
        || low.starts_with("recap")
        || low.contains("special")
        || low.contains("ova")
        || low.contains('.')
    {
        return true;
    }
    if let Some(m) = meta {
        let mt = m.title.to_lowercase();
        if mt.contains("recap") || mt.contains("special") || mt.contains("ova") {
            return true;
        }
    }
    false
}

fn fetch_anilist_relations_node(id: u64) -> Option<Value> {
    let query = r#"
    query($id: Int) {
      Media(id: $id, type: ANIME) {
        id
        format
        seasonYear
        episodes
        averageScore
        status
        title { english romaji }
        coverImage { large extraLarge }
        description(asHtml: false)
        relations {
          edges {
            relationType
            node {
              id
              type
              format
              seasonYear
              episodes
              averageScore
              status
              title { english romaji }
              coverImage { large extraLarge }
              description(asHtml: false)
            }
          }
        }
      }
    }"#;
    let payload = json!({
        "query": query,
        "variables": { "id": id }
    })
    .to_string();
    let v = post_anilist(&payload).ok()?;
    v.pointer("/data/Media").cloned()
}

fn node_to_season(node: &Value) -> Option<AnimeSeason> {
    let id = node.get("id").and_then(Value::as_u64)?;
    let format = node.get("format").and_then(Value::as_str).unwrap_or("TV").to_string();
    let en = node
        .pointer("/title/english")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let rom = node
        .pointer("/title/romaji")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let title = if !en.is_empty() { en.clone() } else { rom.clone() };
    if title.is_empty() {
        return None;
    }
    let alt_title = if !rom.is_empty() && rom != title { rom } else { en };
    let cover_url = node
        .pointer("/coverImage/large")
        .or_else(|| node.pointer("/coverImage/extraLarge"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let description = node
        .get("description")
        .and_then(Value::as_str)
        .map(strip_html_tags)
        .unwrap_or_default();
    Some(AnimeSeason {
        anilist_id: id,
        title,
        alt_title,
        short_label: String::new(),
        format,
        year: node.get("seasonYear").and_then(Value::as_u64).map(|x| x as u32),
        episodes: node.get("episodes").and_then(Value::as_u64).map(|x| x as u32),
        score: node.get("averageScore").and_then(Value::as_u64).map(|x| x as u32),
        status: node.get("status").and_then(Value::as_str).unwrap_or("").to_string(),
        cover_url,
        description,
    })
}

fn is_season_format(fmt: &str) -> bool {
    matches!(fmt, "TV" | "TV_SHORT" | "ONA" | "MOVIE" | "OVA")
}

fn pick_relation_edge(node: &Value, rel_type: &str) -> Option<u64> {
    let edges = node.pointer("/relations/edges").and_then(Value::as_array)?;
    let mut best: Option<(u8, u64)> = None;
    for edge in edges {
        if edge.get("relationType").and_then(Value::as_str) != Some(rel_type) {
            continue;
        }
        let Some(target) = edge.get("node") else {
            continue;
        };
        if target.get("type").and_then(Value::as_str) != Some("ANIME") {
            continue;
        }
        let fmt = target.get("format").and_then(Value::as_str).unwrap_or("");
        if !is_season_format(fmt) {
            continue;
        }
        let Some(tid) = target.get("id").and_then(Value::as_u64) else {
            continue;
        };
        // Prefer TV / ONA / TV_SHORT over MOVIE / OVA when multiple sequels exist
        let prio = match fmt {
            "TV" => 0,
            "ONA" => 1,
            "TV_SHORT" => 2,
            "MOVIE" => 3,
            _ => 4,
        };
        if best.map_or(true, |(bp, _)| prio < bp) {
            best = Some((prio, tid));
        }
    }
    best.map(|(_, id)| id)
}

/// Walks AniList PREQUEL/SEQUEL links to collect all seasons of an anime in chronological order.
pub fn fetch_anime_seasons(anilist_id: u64) -> Vec<AnimeSeason> {
    use std::collections::HashSet;

    let mut cache: HashMap<u64, Value> = HashMap::new();
    let mut get_node = |id: u64| -> Option<Value> {
        if let Some(v) = cache.get(&id) {
            return Some(v.clone());
        }
        let v = fetch_anilist_relations_node(id)?;
        cache.insert(id, v.clone());
        Some(v)
    };

    let Some(start) = get_node(anilist_id) else {
        return Vec::new();
    };

    // Walk backwards to Season 1
    let mut cur_id = anilist_id;
    let mut visited = HashSet::new();
    visited.insert(cur_id);
    for _ in 0..10 {
        let Some(node) = get_node(cur_id) else {
            break;
        };
        let Some(prev_id) = pick_relation_edge(&node, "PREQUEL") else {
            break;
        };
        if !visited.insert(prev_id) {
            break;
        }
        cur_id = prev_id;
    }

    // Walk forwards along SEQUEL chain
    let mut chain: Vec<AnimeSeason> = Vec::new();
    let mut seen = HashSet::new();
    let mut walk_id = cur_id;
    for _ in 0..16 {
        if !seen.insert(walk_id) {
            break;
        }
        let Some(node) = get_node(walk_id) else {
            break;
        };
        if let Some(season) = node_to_season(&node) {
            chain.push(season);
        }
        let Some(next_id) = pick_relation_edge(&node, "SEQUEL") else {
            break;
        };
        walk_id = next_id;
    }

    // Ensure the requested anilist_id is present in case it was a side entry
    if !chain.iter().any(|s| s.anilist_id == anilist_id) {
        if let Some(s) = node_to_season(&start) {
            chain.push(s);
        }
    }

    // Assign clean short labels: "Season 1", "Season 2", "Movie", etc.
    let mut tv_num = 0u32;
    for s in &mut chain {
        if s.format == "MOVIE" {
            s.short_label = if let Some(y) = s.year {
                format!("Movie ({y})")
            } else {
                "Movie".to_string()
            };
        } else {
            tv_num += 1;
            s.short_label = format!("Season {tv_num}");
        }
    }
    chain
}

/// Fetches full AnimeItem metadata (description, score, episodes, status, cover, alt title)
/// by AniList ID (cached 5 min via `post_anilist`). Used when opening from History or the floating card.
pub fn fetch_anime_item_by_id(anilist_id: u64) -> Option<AnimeItem> {
    if anilist_id == 0 {
        return None;
    }
    let query = r#"
query ($id: Int) {
  Media(id: $id, type: ANIME) {
    id
    title { romaji english }
    coverImage { extraLarge large }
    bannerImage
    averageScore
    episodes
    status
    description(asHtml: false)
  }
}
"#;
    let body = serde_json::json!({
        "query": query,
        "variables": { "id": anilist_id }
    });
    let v = post_anilist(&body.to_string()).ok()?;
    let m = v.pointer("/data/Media")?;
    let id = m.get("id").and_then(Value::as_u64)?;
    let english = m.pointer("/title/english").and_then(Value::as_str).unwrap_or("").trim();
    let romaji = m.pointer("/title/romaji").and_then(Value::as_str).unwrap_or("").trim();
    let title = if !english.is_empty() { english } else { romaji };
    if title.is_empty() {
        return None;
    }
    let alt_title = if !english.is_empty() && !romaji.is_empty() && english != romaji {
        Some(romaji.to_string())
    } else {
        None
    };
    let cover_url = m
        .pointer("/coverImage/extraLarge")
        .or_else(|| m.pointer("/coverImage/large"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let score = m.get("averageScore").and_then(Value::as_u64).map(|s| s as u32);
    let episodes = m.get("episodes").and_then(Value::as_u64).map(|e| e as u32);
    let status = m.get("status").and_then(Value::as_str).unwrap_or("").to_string();
    let description = strip_html_tags(m.get("description").and_then(Value::as_str).unwrap_or(""));
    let banner_url = m
        .get("bannerImage")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    Some(AnimeItem {
        anilist_id: id,
        title: title.to_string(),
        alt_title,
        cover_url,
        banner_url,
        score,
        episodes,
        status,
        description,
    })
}

/// Fetches IMDb-style per-episode metadata (thumbnails, titles, air dates, ratings, overviews)
/// from api.ani.zip mapped directly by AniList ID, with AniList streamingEpisodes fallback.
pub fn fetch_episode_metadata(anilist_id: u64) -> HashMap<String, EpisodeMeta> {
    fetch_show_metadata(anilist_id).episodes
}

fn normalize_title_key(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// Resolves an IMDb ID (`tt...`) by anime title using keyless Cinemeta search and IMDb suggestion API.
/// Used as a fallback when api.ani.zip has no IMDb mapping (e.g., newer donghua like Lord of Mysteries).
pub fn resolve_imdb_id_by_title(title: &str, is_movie: bool) -> Option<String> {
    let clean = title.trim();
    if clean.is_empty() {
        return None;
    }
    let target_norm = normalize_title_key(clean);
    let encoded = url_encode_query(clean);
    let kinds: [&str; 2] = if is_movie {
        ["movie", "series"]
    } else {
        ["series", "movie"]
    };

    // 1. Cinemeta catalog search
    for kind in kinds {
        let url = format!("https://v3-cinemeta.strem.io/catalog/{kind}/top/search={encoded}.json");
        if let Ok(resp) = http_agent()
            .get(&url)
            .set("User-Agent", USER_AGENT)
            .set("Accept", "application/json")
            .call()
        {
            if let Ok(text) = resp.into_string() {
                if let Ok(v) = serde_json::from_str::<Value>(&text) {
                    if let Some(metas) = v.get("metas").and_then(Value::as_array) {
                        let mut first_tt: Option<String> = None;
                        for m in metas {
                            let Some(id) = m.get("id").and_then(Value::as_str).map(str::trim) else {
                                continue;
                            };
                            if !id.starts_with("tt") {
                                continue;
                            }
                            let name = m.get("name").and_then(Value::as_str).unwrap_or("");
                            if normalize_title_key(name) == target_norm {
                                return Some(id.to_string());
                            }
                            if first_tt.is_none() {
                                first_tt = Some(id.to_string());
                            }
                        }
                        if first_tt.is_some() {
                            return first_tt;
                        }
                    }
                }
            }
        }
    }

    // 2. IMDb suggestion API fallback
    let slug: String = clean
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' })
        .collect::<String>()
        .split('_')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("_");
    if let Some(first_ch) = slug.chars().next() {
        let url = format!("https://v3.sg.media-imdb.com/suggestion/{first_ch}/{slug}.json");
        if let Ok(resp) = http_agent()
            .get(&url)
            .set("User-Agent", USER_AGENT)
            .set("Accept", "application/json")
            .call()
        {
            if let Ok(text) = resp.into_string() {
                if let Ok(v) = serde_json::from_str::<Value>(&text) {
                    if let Some(arr) = v.get("d").and_then(Value::as_array) {
                        let mut fallback_tt: Option<String> = None;
                        for item in arr {
                            let Some(id) = item.get("id").and_then(Value::as_str).map(str::trim) else {
                                continue;
                            };
                            if !id.starts_with("tt") {
                                continue;
                            }
                            let qid = item.get("qid").and_then(Value::as_str).unwrap_or("");
                            let kind_ok = if is_movie {
                                matches!(qid, "movie" | "tvMovie" | "short")
                            } else {
                                matches!(qid, "tvSeries" | "tvMiniSeries")
                            };
                            let label = item.get("l").and_then(Value::as_str).unwrap_or("");
                            if kind_ok && normalize_title_key(label) == target_norm {
                                return Some(id.to_string());
                            }
                            if kind_ok && fallback_tt.is_none() {
                                fallback_tt = Some(id.to_string());
                            }
                        }
                        if fallback_tt.is_some() {
                            return fallback_tt;
                        }
                    }
                }
            }
        }
    }
    None
}

/// Fetches IMDb ID, live IMDb rating (via Cinemeta), and IMDb-style episode + special metadata.
pub fn fetch_show_metadata(anilist_id: u64) -> ShowMetaBundle {
    fetch_show_metadata_with_title(anilist_id, None)
}

/// Same as `fetch_show_metadata`, with a title fallback to resolve IMDb ID when api.ani.zip has none.
pub fn fetch_show_metadata_with_title(anilist_id: u64, title_hint: Option<&str>) -> ShowMetaBundle {
    let mut bundle = ShowMetaBundle::default();

    // 1. Fetch ani.zip mappings (gives IMDb ID, media type, episode thumbnails/ratings/specials)
    let url = format!("https://api.ani.zip/mappings?anilist_id={anilist_id}");
    if let Ok(resp) = http_agent()
        .get(&url)
        .set("User-Agent", USER_AGENT)
        .set("Accept", "application/json")
        .call()
    {
        if let Ok(text) = resp.into_string() {
            if let Ok(v) = serde_json::from_str::<Value>(&text) {
                if let Some(imdb) = v
                    .pointer("/mappings/imdb_id")
                    .and_then(Value::as_str)
                    .map(|s| s.trim().to_string())
                    .filter(|s| s.starts_with("tt"))
                {
                    bundle.imdb_id = Some(imdb);
                }
                let mtype = v
                    .pointer("/mappings/type")
                    .and_then(Value::as_str)
                    .unwrap_or("TV");
                bundle.is_movie = mtype.eq_ignore_ascii_case("MOVIE");

                if let Some(eps) = v.get("episodes").and_then(Value::as_object) {
                    for (key, epv) in eps {
                        let key_is_special = key.starts_with('S')
                            || key.starts_with('s')
                            || key == "0"
                            || key.contains('.');
                        // Skip non-episode keys like "T1" (trailers), "C1" (credits), "P1" (parodies)
                        if !key_is_special && key.parse::<u32>().is_err() {
                            continue;
                        }
                        let ep_num = if key.starts_with('S') || key.starts_with('s') {
                            key.to_uppercase()
                        } else {
                            epv.get("episode")
                                .and_then(Value::as_str)
                                .unwrap_or(key.as_str())
                                .trim()
                                .to_string()
                        };
                        let title = epv
                            .pointer("/title/en")
                            .or_else(|| epv.pointer("/title/x-jat"))
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .trim()
                            .to_string();
                        let thumbnail = epv
                            .get("image")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .trim()
                            .to_string();
                        let overview = epv
                            .get("overview")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .trim()
                            .to_string();
                        let air_date = epv
                            .get("airDate")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .trim()
                            .to_string();
                        let runtime_mins = epv
                            .get("length")
                            .or_else(|| epv.get("runtime"))
                            .and_then(Value::as_u64)
                            .map(|x| x as u32);
                        let rating = epv
                            .get("rating")
                            .and_then(|r| {
                                r.as_str()
                                    .map(|s| s.to_string())
                                    .or_else(|| r.as_f64().map(|f| format!("{f:.1}")))
                            })
                            .filter(|s| !s.is_empty() && s != "0" && s != "0.0");

                        bundle.episodes.insert(
                            ep_num.clone(),
                            EpisodeMeta {
                                number: ep_num,
                                title,
                                thumbnail,
                                overview,
                                air_date,
                                runtime_mins,
                                rating,
                                is_special: key_is_special,
                            },
                        );
                    }
                }
            }
        }
    }

    // 1b. Title-based IMDb ID fallback when api.ani.zip lacks a mapping
    if bundle.imdb_id.is_none() {
        if let Some(title) = title_hint {
            bundle.imdb_id = resolve_imdb_id_by_title(title, bundle.is_movie);
        }
    }

    // 2. Fetch live IMDb rating via Cinemeta (keyless official IMDb metadata mirror)
    if let Some(imdb_id) = &bundle.imdb_id {
        let kinds: [&str; 2] = if bundle.is_movie {
            ["movie", "series"]
        } else {
            ["series", "movie"]
        };
        for kind in kinds {
            let cm_url = format!("https://v3-cinemeta.strem.io/meta/{kind}/{imdb_id}.json");
            if let Ok(resp) = http_agent()
                .get(&cm_url)
                .set("User-Agent", USER_AGENT)
                .set("Accept", "application/json")
                .call()
            {
                if let Ok(text) = resp.into_string() {
                    if let Ok(v) = serde_json::from_str::<Value>(&text) {
                        if let Some(r) = v
                            .pointer("/meta/imdbRating")
                            .and_then(|rv| {
                                rv.as_str()
                                    .map(|s| s.trim().to_string())
                                    .or_else(|| rv.as_f64().map(|f| format!("{f:.1}")))
                            })
                            .filter(|s| !s.is_empty() && s != "0" && s != "0.0")
                        {
                            bundle.imdb_rating = Some(r);
                            break;
                        }
                    }
                }
            }
        }
    }

    // 3. Fallback / fill missing thumbnails & titles from AniList streamingEpisodes
    if bundle.episodes.is_empty() {
        let query = r#"
        query($id: Int) {
          Media(id: $id, type: ANIME) {
            streamingEpisodes { title thumbnail }
          }
        }"#;
        let payload = json!({ "query": query, "variables": { "id": anilist_id } }).to_string();
        if let Ok(v) = post_anilist(&payload) {
            if let Some(arr) = v
                .pointer("/data/Media/streamingEpisodes")
                .and_then(Value::as_array)
            {
                for (idx, item) in arr.iter().enumerate() {
                    let raw_title = item.get("title").and_then(Value::as_str).unwrap_or("").trim();
                    let thumb = item
                        .get("thumbnail")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    let (ep_num, ep_title) = if let Some(rest) = raw_title.strip_prefix("Episode ") {
                        if let Some((num, t)) = rest.split_once(" - ") {
                            (num.trim().to_string(), t.trim().to_string())
                        } else {
                            ((idx + 1).to_string(), raw_title.to_string())
                        }
                    } else {
                        ((idx + 1).to_string(), raw_title.to_string())
                    };
                    let is_sp = is_special_episode(&ep_num, None);
                    bundle.episodes.entry(ep_num.clone()).or_insert(EpisodeMeta {
                        number: ep_num,
                        title: ep_title,
                        thumbnail: thumb,
                        overview: String::new(),
                        air_date: String::new(),
                        runtime_mins: None,
                        rating: None,
                        is_special: is_sp,
                    });
                }
            }
        }
    }

    bundle
}

fn lang_code_label(code: &str) -> String {
    match code.to_lowercase().as_str() {
        "eng" | "en" => "English".to_string(),
        "spa" | "es" => "Spanish".to_string(),
        "fre" | "fra" | "fr" => "French".to_string(),
        "ger" | "deu" | "de" => "German".to_string(),
        "por" | "pt" | "pob" => "Portuguese".to_string(),
        "ita" | "it" => "Italian".to_string(),
        "ara" | "ar" => "Arabic".to_string(),
        "ben" | "bn" => "Bengali".to_string(),
        "hin" | "hi" => "Hindi".to_string(),
        "ind" | "id" => "Indonesian".to_string(),
        "jpn" | "ja" => "Japanese".to_string(),
        "kor" | "ko" => "Korean".to_string(),
        "chi" | "zho" | "zh" => "Chinese".to_string(),
        "rus" | "ru" => "Russian".to_string(),
        "tur" | "tr" => "Turkish".to_string(),
        "vie" | "vi" => "Vietnamese".to_string(),
        "pol" | "pl" => "Polish".to_string(),
        "dut" | "nld" | "nl" => "Dutch".to_string(),
        other => other.to_uppercase(),
    }
}

/// Searches external subtitles from OpenSubtitles v3 (keyless Stremio mirror) for a given IMDb ID,
/// season, and episode. Returns direct UTF-8 `.srt` URLs sorted with English first.
pub fn search_external_subtitles(
    anilist_id: u64,
    title_opt: Option<&str>,
    imdb_id_opt: Option<&str>,
    season: u32,
    episode: &str,
    is_movie: bool,
) -> Result<Vec<ExternalSubtitle>, String> {
    let imdb_id = match imdb_id_opt {
        Some(id) if id.starts_with("tt") => id.to_string(),
        _ => fetch_show_metadata_with_title(anilist_id, title_opt)
            .imdb_id
            .or_else(|| title_opt.and_then(|t| resolve_imdb_id_by_title(t, is_movie)))
            .ok_or_else(|| "Could not find an IMDb ID for this anime to search OpenSubtitles.".to_string())?,
    };
    let ep_digits: String = episode.chars().take_while(|c| c.is_ascii_digit()).collect();
    let ep_num: u32 = ep_digits.parse().unwrap_or(1).max(1);
    let url = if is_movie {
        format!("https://opensubtitles-v3.strem.io/subtitles/movie/{imdb_id}.json")
    } else {
        format!("https://opensubtitles-v3.strem.io/subtitles/series/{imdb_id}:{season}:{ep_num}.json")
    };

    let resp = http_agent()
        .get(&url)
        .set("User-Agent", USER_AGENT)
        .set("Accept", "application/json")
        .call()
        .map_err(|e| format!("OpenSubtitles request failed: {e}"))?;
    let text = resp
        .into_string()
        .map_err(|e| format!("Failed reading OpenSubtitles response: {e}"))?;
    let v: Value =
        serde_json::from_str(&text).map_err(|e| format!("Invalid OpenSubtitles JSON: {e}"))?;

    let mut out = Vec::new();
    if let Some(arr) = v.get("subtitles").and_then(Value::as_array) {
        for item in arr {
            let sub_url = item
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            if sub_url.is_empty() {
                continue;
            }
            let id = item
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let lang = item
                .get("lang")
                .and_then(Value::as_str)
                .unwrap_or("und")
                .to_string();
            let release = item
                .get("movieReleaseName")
                .or_else(|| item.get("subtitleFileName"))
                .and_then(Value::as_str)
                .unwrap_or("OpenSubtitles Track")
                .trim()
                .to_string();
            out.push(ExternalSubtitle {
                id,
                lang_label: lang_code_label(&lang),
                lang,
                release,
                source: "OpenSubtitles".to_string(),
                url: sub_url,
            });
        }
    }

    // Sort English tracks first, then alphabetically by language
    out.sort_by(|a, b| {
        let a_en = a.lang.eq_ignore_ascii_case("eng") || a.lang.eq_ignore_ascii_case("en");
        let b_en = b.lang.eq_ignore_ascii_case("eng") || b.lang.eq_ignore_ascii_case("en");
        b_en.cmp(&a_en).then_with(|| a.lang_label.cmp(&b.lang_label))
    });

    if out.is_empty() {
        Err("No external subtitles found on OpenSubtitles for this episode.".to_string())
    } else {
        Ok(out)
    }
}

/// Fetches latest episode / airing updates for all anime in the user's Watchlist in a single AniList query.
pub fn fetch_watchlist_updates(anilist_ids: &[u64]) -> Result<Vec<AnimeUpdateEntry>, String> {
    if anilist_ids.is_empty() {
        return Ok(Vec::new());
    }
    let query = r#"
    query($ids: [Int]) {
      Page(page: 1, perPage: 50) {
        media(id_in: $ids, type: ANIME, sort: UPDATED_AT_DESC) {
          id
          title { english romaji }
          coverImage { large }
          episodes
          status
          nextAiringEpisode { episode timeUntilAiring }
        }
      }
    }"#;
    let payload = json!({ "query": query, "variables": { "ids": anilist_ids } }).to_string();
    let v = post_anilist(&payload)?;
    let mut out = Vec::new();
    if let Some(arr) = v.pointer("/data/Page/media").and_then(Value::as_array) {
        for m in arr {
            let id = m.get("id").and_then(Value::as_u64).unwrap_or(0);
            if id == 0 {
                continue;
            }
            let title = m
                .pointer("/title/english")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .or_else(|| m.pointer("/title/romaji").and_then(Value::as_str))
                .unwrap_or("Untitled")
                .trim()
                .to_string();
            let cover_url = m
                .pointer("/coverImage/large")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let total_episodes = m.get("episodes").and_then(Value::as_u64).map(|x| x as u32);
            let status = m
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("UNKNOWN")
                .to_string();
            let next_ep = m
                .pointer("/nextAiringEpisode/episode")
                .and_then(Value::as_u64)
                .map(|x| x as u32);
            let time_until_next_secs = m
                .pointer("/nextAiringEpisode/timeUntilAiring")
                .and_then(Value::as_i64);
            let latest_aired_ep = match next_ep {
                Some(n) if n > 1 => Some(n - 1),
                _ => total_episodes,
            };
            out.push(AnimeUpdateEntry {
                anilist_id: id,
                title,
                cover_url,
                total_episodes,
                latest_aired_ep,
                next_ep,
                time_until_next_secs,
                status,
            });
        }
    }
    Ok(out)
}

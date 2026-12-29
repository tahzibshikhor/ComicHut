//! Mihon / Tachiyomi `.tachibk` (gzip-compressed Protocol Buffers) backup reader and writer.
//!
//! Compatible with Mihon's `Backup` protobuf schema so users can export from ComicHut and
//! restore in Mihon (or vice versa) with selective section and category filtering.

use crate::apk_bridge::{ExportedPref, ExportedPrefValue, ExportedSourcePrefs};
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default)]
pub struct BackupData {
    pub manga: Vec<BackupManga>,
    pub categories: Vec<BackupCategory>,
    pub sources: Vec<BackupSource>,
    pub source_preferences: Vec<ExportedSourcePrefs>,
    pub extension_repos: Vec<BackupExtensionRepo>,
}

#[derive(Debug, Clone)]
pub struct BackupManga {
    pub source: i64,
    pub url: String,
    pub title: String,
    pub artist: String,
    pub author: String,
    pub description: String,
    pub genre: Vec<String>,
    pub status: i32,
    pub thumbnail_url: String,
    pub date_added: i64,
    pub chapters: Vec<BackupChapter>,
    pub categories: Vec<i64>,
    pub tracking: Vec<BackupTracking>,
    /// Mihon defaults `favorite` to `true` when field 100 is omitted.
    pub favorite: bool,
    pub history: Vec<BackupHistory>,
}

impl Default for BackupManga {
    fn default() -> Self {
        Self {
            source: 0,
            url: String::new(),
            title: String::new(),
            artist: String::new(),
            author: String::new(),
            description: String::new(),
            genre: Vec::new(),
            status: 0,
            thumbnail_url: String::new(),
            date_added: 0,
            chapters: Vec::new(),
            categories: Vec::new(),
            tracking: Vec::new(),
            favorite: true,
            history: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct BackupChapter {
    pub url: String,
    pub name: String,
    pub scanlator: String,
    pub read: bool,
    pub bookmark: bool,
    pub last_page_read: i64,
    pub date_fetch: i64,
    pub date_upload: i64,
    pub chapter_number: f32,
    pub source_order: i64,
}

#[derive(Debug, Clone, Default)]
pub struct BackupCategory {
    pub name: String,
    pub order: i64,
    pub id: i64,
    pub flags: i64,
}

#[derive(Debug, Clone, Default)]
pub struct BackupHistory {
    pub url: String,
    pub last_read: i64,
    pub read_duration: i64,
}

#[derive(Debug, Clone, Default)]
pub struct BackupTracking {
    pub sync_id: i32,
    pub library_id: i64,
    pub media_id_int: i32,
    pub tracking_url: String,
    pub title: String,
    pub last_chapter_read: f32,
    pub total_chapters: i32,
    pub score: f32,
    pub status: i32,
    pub started_reading_date: i64,
    pub finished_reading_date: i64,
    pub media_id: i64,
}

#[derive(Debug, Clone, Default)]
pub struct BackupSource {
    pub name: String,
    pub source_id: i64,
}

#[derive(Debug, Clone, Default)]
pub struct BackupExtensionRepo {
    pub base_url: String,
    pub name: String,
    pub short_name: String,
    pub website: String,
    pub signing_key_fingerprint: String,
}

#[derive(Debug, Clone)]
pub struct BackupOptions {
    pub library_entries: bool,
    pub chapters: bool,
    pub tracking: bool,
    pub history: bool,
    pub categories: bool,
    pub read_entries: bool,
    pub extensions: bool,
    pub extension_settings: bool,
}

impl Default for BackupOptions {
    fn default() -> Self {
        Self {
            library_entries: true,
            chapters: true,
            tracking: true,
            history: true,
            categories: true,
            read_entries: true,
            extensions: true,
            extension_settings: true,
        }
    }
}

// ---------------------------------------------------------------- tracking persistence

fn tracking_path() -> Option<PathBuf> {
    Some(crate::app_paths::data_dir()?.join("tracking.json"))
}

pub fn load_tracking() -> HashMap<String, Vec<BackupTracking>> {
    let mut out = HashMap::new();
    let Some(path) = tracking_path() else {
        return out;
    };
    let Ok(text) = fs::read_to_string(path) else {
        return out;
    };
    let Ok(serde_json::Value::Object(map)) = serde_json::from_str(&text) else {
        return out;
    };
    for (title, arr) in map {
        let Some(items) = arr.as_array() else { continue };
        let mut list = Vec::new();
        for item in items {
            list.push(BackupTracking {
                sync_id: item.get("sync_id").and_then(|v| v.as_i64()).unwrap_or(0) as i32,
                library_id: item.get("library_id").and_then(|v| v.as_i64()).unwrap_or(0),
                media_id_int: item.get("media_id_int").and_then(|v| v.as_i64()).unwrap_or(0) as i32,
                tracking_url: item.get("tracking_url").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                title: item.get("title").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                last_chapter_read: item.get("last_chapter_read").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32,
                total_chapters: item.get("total_chapters").and_then(|v| v.as_i64()).unwrap_or(0) as i32,
                score: item.get("score").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32,
                status: item.get("status").and_then(|v| v.as_i64()).unwrap_or(0) as i32,
                started_reading_date: item.get("started_reading_date").and_then(|v| v.as_i64()).unwrap_or(0),
                finished_reading_date: item.get("finished_reading_date").and_then(|v| v.as_i64()).unwrap_or(0),
                media_id: item.get("media_id").and_then(|v| v.as_i64()).unwrap_or(0),
            });
        }
        if !list.is_empty() {
            out.insert(title, list);
        }
    }
    out
}

pub fn save_tracking(tracking: &HashMap<String, Vec<BackupTracking>>) {
    let Some(path) = tracking_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let mut root = serde_json::Map::new();
    for (title, list) in tracking {
        let arr: Vec<serde_json::Value> = list
            .iter()
            .map(|t| {
                serde_json::json!({
                    "sync_id": t.sync_id,
                    "library_id": t.library_id,
                    "media_id_int": t.media_id_int,
                    "tracking_url": t.tracking_url,
                    "title": t.title,
                    "last_chapter_read": t.last_chapter_read,
                    "total_chapters": t.total_chapters,
                    "score": t.score,
                    "status": t.status,
                    "started_reading_date": t.started_reading_date,
                    "finished_reading_date": t.finished_reading_date,
                    "media_id": t.media_id,
                })
            })
            .collect();
        root.insert(title.clone(), serde_json::Value::Array(arr));
    }
    if let Ok(json) = serde_json::to_string_pretty(&serde_json::Value::Object(root)) {
        let _ = fs::write(path, json);
    }
}

// ---------------------------------------------------------------- public file I/O

pub fn read_tachibk(path: &Path) -> Result<BackupData, String> {
    let raw = fs::read(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let bytes = if raw.len() >= 2 && raw[0] == 0x1f && raw[1] == 0x8b {
        let mut decoder = GzDecoder::new(&raw[..]);
        let mut out = Vec::new();
        decoder
            .read_to_end(&mut out)
            .map_err(|e| format!("Cannot decompress backup: {e}"))?;
        out
    } else {
        raw
    };
    decode_backup(&bytes)
}

pub fn write_tachibk(path: &Path, data: &BackupData) -> Result<(), String> {
    let proto = encode_backup(data);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Cannot create backup folder {}: {e}", parent.display()))?;
    }
    let file = fs::File::create(path)
        .map_err(|e| format!("Cannot create backup file {}: {e}", path.display()))?;
    let mut encoder = GzEncoder::new(file, Compression::default());
    encoder
        .write_all(&proto)
        .map_err(|e| format!("Cannot write backup: {e}"))?;
    encoder
        .finish()
        .map_err(|e| format!("Cannot finalize backup: {e}"))?;
    Ok(())
}

// ---------------------------------------------------------------- protobuf wire helpers

fn read_varint(buf: &[u8], pos: &mut usize) -> Result<u64, String> {
    let mut val = 0u64;
    let mut shift = 0u32;
    while *pos < buf.len() {
        let b = buf[*pos];
        *pos += 1;
        val |= ((b & 0x7f) as u64) << shift;
        if b & 0x80 == 0 {
            return Ok(val);
        }
        shift += 7;
        if shift >= 64 {
            return Err("Invalid varint in protobuf".to_string());
        }
    }
    Err("Unexpected EOF reading varint".to_string())
}

fn read_bytes<'a>(buf: &'a [u8], pos: &mut usize) -> Result<&'a [u8], String> {
    let len = read_varint(buf, pos)? as usize;
    if *pos + len > buf.len() {
        return Err("Unexpected EOF reading length-delimited field".to_string());
    }
    let slice = &buf[*pos..*pos + len];
    *pos += len;
    Ok(slice)
}

fn read_string(buf: &[u8], pos: &mut usize) -> Result<String, String> {
    let slice = read_bytes(buf, pos)?;
    Ok(String::from_utf8_lossy(slice).into_owned())
}

fn read_f32(buf: &[u8], pos: &mut usize) -> Result<f32, String> {
    if *pos + 4 > buf.len() {
        return Err("Unexpected EOF reading fixed32".to_string());
    }
    let bytes: [u8; 4] = buf[*pos..*pos + 4].try_into().unwrap();
    *pos += 4;
    Ok(f32::from_le_bytes(bytes))
}

fn skip_field(buf: &[u8], pos: &mut usize, wire_type: u64) -> Result<(), String> {
    match wire_type {
        0 => {
            let _ = read_varint(buf, pos)?;
            Ok(())
        }
        1 => {
            if *pos + 8 > buf.len() {
                return Err("Unexpected EOF skipping fixed64".to_string());
            }
            *pos += 8;
            Ok(())
        }
        2 => {
            let _ = read_bytes(buf, pos)?;
            Ok(())
        }
        5 => {
            if *pos + 4 > buf.len() {
                return Err("Unexpected EOF skipping fixed32".to_string());
            }
            *pos += 4;
            Ok(())
        }
        other => Err(format!("Unsupported protobuf wire type {other}")),
    }
}

fn write_varint(out: &mut Vec<u8>, mut val: u64) {
    loop {
        let mut byte = (val & 0x7f) as u8;
        val >>= 7;
        if val != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if val == 0 {
            break;
        }
    }
}

fn write_tag(out: &mut Vec<u8>, field: u32, wire_type: u8) {
    write_varint(out, ((field as u64) << 3) | (wire_type as u64));
}

fn write_varint_field(out: &mut Vec<u8>, field: u32, val: u64) {
    write_tag(out, field, 0);
    write_varint(out, val);
}

fn write_i64_field(out: &mut Vec<u8>, field: u32, val: i64) {
    write_varint_field(out, field, val as u64);
}

fn write_bool_field(out: &mut Vec<u8>, field: u32, val: bool) {
    write_varint_field(out, field, if val { 1 } else { 0 });
}

fn write_f32_field(out: &mut Vec<u8>, field: u32, val: f32) {
    write_tag(out, field, 5);
    out.extend_from_slice(&val.to_le_bytes());
}

fn write_bytes_field(out: &mut Vec<u8>, field: u32, bytes: &[u8]) {
    write_tag(out, field, 2);
    write_varint(out, bytes.len() as u64);
    out.extend_from_slice(bytes);
}

fn write_string_field(out: &mut Vec<u8>, field: u32, s: &str) {
    write_bytes_field(out, field, s.as_bytes());
}

// ---------------------------------------------------------------- decoding

pub fn decode_backup(buf: &[u8]) -> Result<BackupData, String> {
    let mut data = BackupData::default();
    let mut pos = 0;
    while pos < buf.len() {
        let tag = read_varint(buf, &mut pos)?;
        let field = (tag >> 3) as u32;
        let wire = tag & 7;
        match (field, wire) {
            (1, 2) => {
                let sub = read_bytes(buf, &mut pos)?;
                data.manga.push(decode_manga(sub)?);
            }
            (2, 2) => {
                let sub = read_bytes(buf, &mut pos)?;
                data.categories.push(decode_category(sub)?);
            }
            (101, 2) => {
                let sub = read_bytes(buf, &mut pos)?;
                data.sources.push(decode_source(sub)?);
            }
            (105, 2) => {
                let sub = read_bytes(buf, &mut pos)?;
                if let Some(sp) = decode_source_prefs(sub)? {
                    data.source_preferences.push(sp);
                }
            }
            (106, 2) => {
                let sub = read_bytes(buf, &mut pos)?;
                data.extension_repos.push(decode_extension_repo(sub)?);
            }
            _ => skip_field(buf, &mut pos, wire)?,
        }
    }
    Ok(data)
}

fn decode_manga(buf: &[u8]) -> Result<BackupManga, String> {
    let mut m = BackupManga::default();
    let mut pos = 0;
    while pos < buf.len() {
        let tag = read_varint(buf, &mut pos)?;
        let field = (tag >> 3) as u32;
        let wire = tag & 7;
        match (field, wire) {
            (1, 0) => m.source = read_varint(buf, &mut pos)? as i64,
            (2, 2) => m.url = read_string(buf, &mut pos)?,
            (3, 2) => m.title = read_string(buf, &mut pos)?,
            (4, 2) => m.artist = read_string(buf, &mut pos)?,
            (5, 2) => m.author = read_string(buf, &mut pos)?,
            (6, 2) => m.description = read_string(buf, &mut pos)?,
            (7, 2) => m.genre.push(read_string(buf, &mut pos)?),
            (8, 0) => m.status = read_varint(buf, &mut pos)? as i32,
            (9, 2) => m.thumbnail_url = read_string(buf, &mut pos)?,
            (13, 0) => m.date_added = read_varint(buf, &mut pos)? as i64,
            (16, 2) => {
                let sub = read_bytes(buf, &mut pos)?;
                m.chapters.push(decode_chapter(sub)?);
            }
            (17, 0) => m.categories.push(read_varint(buf, &mut pos)? as i64),
            (17, 2) => {
                let packed = read_bytes(buf, &mut pos)?;
                let mut p = 0;
                while p < packed.len() {
                    m.categories.push(read_varint(packed, &mut p)? as i64);
                }
            }
            (18, 2) => {
                let sub = read_bytes(buf, &mut pos)?;
                m.tracking.push(decode_tracking(sub)?);
            }
            (100, 0) => m.favorite = read_varint(buf, &mut pos)? != 0,
            (104, 2) => {
                let sub = read_bytes(buf, &mut pos)?;
                m.history.push(decode_history(sub)?);
            }
            _ => skip_field(buf, &mut pos, wire)?,
        }
    }
    Ok(m)
}

fn decode_chapter(buf: &[u8]) -> Result<BackupChapter, String> {
    let mut c = BackupChapter::default();
    let mut pos = 0;
    while pos < buf.len() {
        let tag = read_varint(buf, &mut pos)?;
        let field = (tag >> 3) as u32;
        let wire = tag & 7;
        match (field, wire) {
            (1, 2) => c.url = read_string(buf, &mut pos)?,
            (2, 2) => c.name = read_string(buf, &mut pos)?,
            (3, 2) => c.scanlator = read_string(buf, &mut pos)?,
            (4, 0) => c.read = read_varint(buf, &mut pos)? != 0,
            (5, 0) => c.bookmark = read_varint(buf, &mut pos)? != 0,
            (6, 0) => c.last_page_read = read_varint(buf, &mut pos)? as i64,
            (7, 0) => c.date_fetch = read_varint(buf, &mut pos)? as i64,
            (8, 0) => c.date_upload = read_varint(buf, &mut pos)? as i64,
            (9, 5) => c.chapter_number = read_f32(buf, &mut pos)?,
            (10, 0) => c.source_order = read_varint(buf, &mut pos)? as i64,
            _ => skip_field(buf, &mut pos, wire)?,
        }
    }
    Ok(c)
}

fn decode_category(buf: &[u8]) -> Result<BackupCategory, String> {
    let mut c = BackupCategory::default();
    let mut pos = 0;
    while pos < buf.len() {
        let tag = read_varint(buf, &mut pos)?;
        let field = (tag >> 3) as u32;
        let wire = tag & 7;
        match (field, wire) {
            (1, 2) => c.name = read_string(buf, &mut pos)?,
            (2, 0) => c.order = read_varint(buf, &mut pos)? as i64,
            (3, 0) => c.id = read_varint(buf, &mut pos)? as i64,
            (100, 0) => c.flags = read_varint(buf, &mut pos)? as i64,
            _ => skip_field(buf, &mut pos, wire)?,
        }
    }
    Ok(c)
}

fn decode_history(buf: &[u8]) -> Result<BackupHistory, String> {
    let mut h = BackupHistory::default();
    let mut pos = 0;
    while pos < buf.len() {
        let tag = read_varint(buf, &mut pos)?;
        let field = (tag >> 3) as u32;
        let wire = tag & 7;
        match (field, wire) {
            (1, 2) => h.url = read_string(buf, &mut pos)?,
            (2, 0) => h.last_read = read_varint(buf, &mut pos)? as i64,
            (3, 0) => h.read_duration = read_varint(buf, &mut pos)? as i64,
            _ => skip_field(buf, &mut pos, wire)?,
        }
    }
    Ok(h)
}

fn decode_tracking(buf: &[u8]) -> Result<BackupTracking, String> {
    let mut t = BackupTracking::default();
    let mut pos = 0;
    while pos < buf.len() {
        let tag = read_varint(buf, &mut pos)?;
        let field = (tag >> 3) as u32;
        let wire = tag & 7;
        match (field, wire) {
            (1, 0) => t.sync_id = read_varint(buf, &mut pos)? as i32,
            (2, 0) => t.library_id = read_varint(buf, &mut pos)? as i64,
            (3, 0) => t.media_id_int = read_varint(buf, &mut pos)? as i32,
            (4, 2) => t.tracking_url = read_string(buf, &mut pos)?,
            (5, 2) => t.title = read_string(buf, &mut pos)?,
            (6, 5) => t.last_chapter_read = read_f32(buf, &mut pos)?,
            (7, 0) => t.total_chapters = read_varint(buf, &mut pos)? as i32,
            (8, 5) => t.score = read_f32(buf, &mut pos)?,
            (9, 0) => t.status = read_varint(buf, &mut pos)? as i32,
            (10, 0) => t.started_reading_date = read_varint(buf, &mut pos)? as i64,
            (11, 0) => t.finished_reading_date = read_varint(buf, &mut pos)? as i64,
            (100, 0) => t.media_id = read_varint(buf, &mut pos)? as i64,
            _ => skip_field(buf, &mut pos, wire)?,
        }
    }
    Ok(t)
}

fn decode_source(buf: &[u8]) -> Result<BackupSource, String> {
    let mut s = BackupSource::default();
    let mut pos = 0;
    while pos < buf.len() {
        let tag = read_varint(buf, &mut pos)?;
        let field = (tag >> 3) as u32;
        let wire = tag & 7;
        match (field, wire) {
            (1, 2) => s.name = read_string(buf, &mut pos)?,
            (2, 0) => s.source_id = read_varint(buf, &mut pos)? as i64,
            _ => skip_field(buf, &mut pos, wire)?,
        }
    }
    Ok(s)
}

fn decode_extension_repo(buf: &[u8]) -> Result<BackupExtensionRepo, String> {
    let mut r = BackupExtensionRepo::default();
    let mut pos = 0;
    while pos < buf.len() {
        let tag = read_varint(buf, &mut pos)?;
        let field = (tag >> 3) as u32;
        let wire = tag & 7;
        match (field, wire) {
            (1, 2) => r.base_url = read_string(buf, &mut pos)?,
            (2, 2) => r.name = read_string(buf, &mut pos)?,
            (3, 2) => r.short_name = read_string(buf, &mut pos)?,
            (4, 2) => r.website = read_string(buf, &mut pos)?,
            (5, 2) => r.signing_key_fingerprint = read_string(buf, &mut pos)?,
            _ => skip_field(buf, &mut pos, wire)?,
        }
    }
    Ok(r)
}

fn decode_source_prefs(buf: &[u8]) -> Result<Option<ExportedSourcePrefs>, String> {
    let mut source_key = String::new();
    let mut prefs = Vec::new();
    let mut pos = 0;
    while pos < buf.len() {
        let tag = read_varint(buf, &mut pos)?;
        let field = (tag >> 3) as u32;
        let wire = tag & 7;
        match (field, wire) {
            (1, 2) => source_key = read_string(buf, &mut pos)?,
            (2, 2) => {
                let sub = read_bytes(buf, &mut pos)?;
                if let Some(pref) = decode_pref(sub)? {
                    prefs.push(pref);
                }
            }
            _ => skip_field(buf, &mut pos, wire)?,
        }
    }
    if source_key.is_empty() || prefs.is_empty() {
        return Ok(None);
    }
    Ok(Some(ExportedSourcePrefs { source_key, prefs }))
}

fn decode_pref(buf: &[u8]) -> Result<Option<ExportedPref>, String> {
    let mut key = String::new();
    let mut value_blob: Option<&[u8]> = None;
    let mut pos = 0;
    while pos < buf.len() {
        let tag = read_varint(buf, &mut pos)?;
        let field = (tag >> 3) as u32;
        let wire = tag & 7;
        match (field, wire) {
            (1, 2) => key = read_string(buf, &mut pos)?,
            (2, 2) => value_blob = Some(read_bytes(buf, &mut pos)?),
            _ => skip_field(buf, &mut pos, wire)?,
        }
    }
    let Some(blob) = value_blob else {
        return Ok(None);
    };
    if key.is_empty() {
        return Ok(None);
    }
    let mut type_name = String::new();
    let mut inner: &[u8] = &[];
    let mut p = 0;
    while p < blob.len() {
        let tag = read_varint(blob, &mut p)?;
        let field = (tag >> 3) as u32;
        let wire = tag & 7;
        match (field, wire) {
            (1, 2) => type_name = read_string(blob, &mut p)?,
            (2, 2) => inner = read_bytes(blob, &mut p)?,
            _ => skip_field(blob, &mut p, wire)?,
        }
    }
    let short = type_name.rsplit('.').next().unwrap_or(&type_name);
    let value = match short {
        "BooleanPreferenceValue" => {
            let mut v = false;
            let mut ip = 0;
            while ip < inner.len() {
                let tag = read_varint(inner, &mut ip)?;
                match (tag >> 3, tag & 7) {
                    (1, 0) => v = read_varint(inner, &mut ip)? != 0,
                    (_, w) => skip_field(inner, &mut ip, w)?,
                }
            }
            ExportedPrefValue::Bool(v)
        }
        "IntPreferenceValue" => {
            let mut v = 0i32;
            let mut ip = 0;
            while ip < inner.len() {
                let tag = read_varint(inner, &mut ip)?;
                match (tag >> 3, tag & 7) {
                    (1, 0) => v = read_varint(inner, &mut ip)? as i32,
                    (_, w) => skip_field(inner, &mut ip, w)?,
                }
            }
            ExportedPrefValue::Int(v)
        }
        "LongPreferenceValue" => {
            let mut v = 0i64;
            let mut ip = 0;
            while ip < inner.len() {
                let tag = read_varint(inner, &mut ip)?;
                match (tag >> 3, tag & 7) {
                    (1, 0) => v = read_varint(inner, &mut ip)? as i64,
                    (_, w) => skip_field(inner, &mut ip, w)?,
                }
            }
            ExportedPrefValue::Long(v)
        }
        "FloatPreferenceValue" => {
            let mut v = 0.0f32;
            let mut ip = 0;
            while ip < inner.len() {
                let tag = read_varint(inner, &mut ip)?;
                match (tag >> 3, tag & 7) {
                    (1, 5) => v = read_f32(inner, &mut ip)?,
                    (_, w) => skip_field(inner, &mut ip, w)?,
                }
            }
            ExportedPrefValue::Float(v)
        }
        "StringPreferenceValue" => {
            let mut v = String::new();
            let mut ip = 0;
            while ip < inner.len() {
                let tag = read_varint(inner, &mut ip)?;
                match (tag >> 3, tag & 7) {
                    (1, 2) => v = read_string(inner, &mut ip)?,
                    (_, w) => skip_field(inner, &mut ip, w)?,
                }
            }
            ExportedPrefValue::String(v)
        }
        "StringSetPreferenceValue" => {
            let mut set = Vec::new();
            let mut ip = 0;
            while ip < inner.len() {
                let tag = read_varint(inner, &mut ip)?;
                match (tag >> 3, tag & 7) {
                    (1, 2) => set.push(read_string(inner, &mut ip)?),
                    (_, w) => skip_field(inner, &mut ip, w)?,
                }
            }
            ExportedPrefValue::StringSet(set)
        }
        _ => return Ok(None),
    };
    Ok(Some(ExportedPref { key, value }))
}

// ---------------------------------------------------------------- encoding

pub fn encode_backup(data: &BackupData) -> Vec<u8> {
    let mut out = Vec::new();
    for m in &data.manga {
        write_bytes_field(&mut out, 1, &encode_manga(m));
    }
    for c in &data.categories {
        write_bytes_field(&mut out, 2, &encode_category(c));
    }
    for s in &data.sources {
        write_bytes_field(&mut out, 101, &encode_source(s));
    }
    for sp in &data.source_preferences {
        write_bytes_field(&mut out, 105, &encode_source_prefs(sp));
    }
    for r in &data.extension_repos {
        write_bytes_field(&mut out, 106, &encode_extension_repo(r));
    }
    out
}

fn encode_manga(m: &BackupManga) -> Vec<u8> {
    let mut out = Vec::new();
    if m.source != 0 {
        write_i64_field(&mut out, 1, m.source);
    }
    if !m.url.is_empty() {
        write_string_field(&mut out, 2, &m.url);
    }
    if !m.title.is_empty() {
        write_string_field(&mut out, 3, &m.title);
    }
    if !m.artist.is_empty() {
        write_string_field(&mut out, 4, &m.artist);
    }
    if !m.author.is_empty() {
        write_string_field(&mut out, 5, &m.author);
    }
    if !m.description.is_empty() {
        write_string_field(&mut out, 6, &m.description);
    }
    for g in &m.genre {
        write_string_field(&mut out, 7, g);
    }
    if m.status != 0 {
        write_i64_field(&mut out, 8, m.status as i64);
    }
    if !m.thumbnail_url.is_empty() {
        write_string_field(&mut out, 9, &m.thumbnail_url);
    }
    if m.date_added != 0 {
        write_i64_field(&mut out, 13, m.date_added);
    }
    for ch in &m.chapters {
        write_bytes_field(&mut out, 16, &encode_chapter(ch));
    }
    for &cat in &m.categories {
        write_i64_field(&mut out, 17, cat);
    }
    for tr in &m.tracking {
        write_bytes_field(&mut out, 18, &encode_tracking(tr));
    }
    if !m.favorite {
        write_bool_field(&mut out, 100, false);
    }
    for h in &m.history {
        write_bytes_field(&mut out, 104, &encode_history(h));
    }
    out
}

fn encode_chapter(c: &BackupChapter) -> Vec<u8> {
    let mut out = Vec::new();
    if !c.url.is_empty() {
        write_string_field(&mut out, 1, &c.url);
    }
    if !c.name.is_empty() {
        write_string_field(&mut out, 2, &c.name);
    }
    if !c.scanlator.is_empty() {
        write_string_field(&mut out, 3, &c.scanlator);
    }
    if c.read {
        write_bool_field(&mut out, 4, true);
    }
    if c.bookmark {
        write_bool_field(&mut out, 5, true);
    }
    if c.last_page_read != 0 {
        write_i64_field(&mut out, 6, c.last_page_read);
    }
    if c.date_fetch != 0 {
        write_i64_field(&mut out, 7, c.date_fetch);
    }
    if c.date_upload != 0 {
        write_i64_field(&mut out, 8, c.date_upload);
    }
    if c.chapter_number != 0.0 {
        write_f32_field(&mut out, 9, c.chapter_number);
    }
    if c.source_order != 0 {
        write_i64_field(&mut out, 10, c.source_order);
    }
    out
}

fn encode_category(c: &BackupCategory) -> Vec<u8> {
    let mut out = Vec::new();
    if !c.name.is_empty() {
        write_string_field(&mut out, 1, &c.name);
    }
    if c.order != 0 {
        write_i64_field(&mut out, 2, c.order);
    }
    if c.id != 0 {
        write_i64_field(&mut out, 3, c.id);
    }
    if c.flags != 0 {
        write_i64_field(&mut out, 100, c.flags);
    }
    out
}

fn encode_history(h: &BackupHistory) -> Vec<u8> {
    let mut out = Vec::new();
    if !h.url.is_empty() {
        write_string_field(&mut out, 1, &h.url);
    }
    if h.last_read != 0 {
        write_i64_field(&mut out, 2, h.last_read);
    }
    if h.read_duration != 0 {
        write_i64_field(&mut out, 3, h.read_duration);
    }
    out
}

fn encode_tracking(t: &BackupTracking) -> Vec<u8> {
    let mut out = Vec::new();
    if t.sync_id != 0 {
        write_i64_field(&mut out, 1, t.sync_id as i64);
    }
    if t.library_id != 0 {
        write_i64_field(&mut out, 2, t.library_id);
    }
    if t.media_id_int != 0 {
        write_i64_field(&mut out, 3, t.media_id_int as i64);
    }
    if !t.tracking_url.is_empty() {
        write_string_field(&mut out, 4, &t.tracking_url);
    }
    if !t.title.is_empty() {
        write_string_field(&mut out, 5, &t.title);
    }
    if t.last_chapter_read != 0.0 {
        write_f32_field(&mut out, 6, t.last_chapter_read);
    }
    if t.total_chapters != 0 {
        write_i64_field(&mut out, 7, t.total_chapters as i64);
    }
    if t.score != 0.0 {
        write_f32_field(&mut out, 8, t.score);
    }
    if t.status != 0 {
        write_i64_field(&mut out, 9, t.status as i64);
    }
    if t.started_reading_date != 0 {
        write_i64_field(&mut out, 10, t.started_reading_date);
    }
    if t.finished_reading_date != 0 {
        write_i64_field(&mut out, 11, t.finished_reading_date);
    }
    if t.media_id != 0 {
        write_i64_field(&mut out, 100, t.media_id);
    }
    out
}

fn encode_source(s: &BackupSource) -> Vec<u8> {
    let mut out = Vec::new();
    if !s.name.is_empty() {
        write_string_field(&mut out, 1, &s.name);
    }
    if s.source_id != 0 {
        write_i64_field(&mut out, 2, s.source_id);
    }
    out
}

fn encode_extension_repo(r: &BackupExtensionRepo) -> Vec<u8> {
    let mut out = Vec::new();
    if !r.base_url.is_empty() {
        write_string_field(&mut out, 1, &r.base_url);
    }
    if !r.name.is_empty() {
        write_string_field(&mut out, 2, &r.name);
    }
    if !r.short_name.is_empty() {
        write_string_field(&mut out, 3, &r.short_name);
    }
    if !r.website.is_empty() {
        write_string_field(&mut out, 4, &r.website);
    }
    if !r.signing_key_fingerprint.is_empty() {
        write_string_field(&mut out, 5, &r.signing_key_fingerprint);
    }
    out
}

fn encode_source_prefs(sp: &ExportedSourcePrefs) -> Vec<u8> {
    let mut out = Vec::new();
    write_string_field(&mut out, 1, &sp.source_key);
    for pref in &sp.prefs {
        write_bytes_field(&mut out, 2, &encode_pref(pref));
    }
    out
}

fn encode_pref(p: &ExportedPref) -> Vec<u8> {
    let (type_name, inner) = match &p.value {
        ExportedPrefValue::Bool(v) => {
            let mut b = Vec::new();
            write_bool_field(&mut b, 1, *v);
            ("eu.kanade.tachiyomi.data.backup.models.BooleanPreferenceValue", b)
        }
        ExportedPrefValue::Int(v) => {
            let mut b = Vec::new();
            write_i64_field(&mut b, 1, *v as i64);
            ("eu.kanade.tachiyomi.data.backup.models.IntPreferenceValue", b)
        }
        ExportedPrefValue::Long(v) => {
            let mut b = Vec::new();
            write_i64_field(&mut b, 1, *v);
            ("eu.kanade.tachiyomi.data.backup.models.LongPreferenceValue", b)
        }
        ExportedPrefValue::Float(v) => {
            let mut b = Vec::new();
            write_f32_field(&mut b, 1, *v);
            ("eu.kanade.tachiyomi.data.backup.models.FloatPreferenceValue", b)
        }
        ExportedPrefValue::String(v) => {
            let mut b = Vec::new();
            write_string_field(&mut b, 1, v);
            ("eu.kanade.tachiyomi.data.backup.models.StringPreferenceValue", b)
        }
        ExportedPrefValue::StringSet(vals) => {
            let mut b = Vec::new();
            for s in vals {
                write_string_field(&mut b, 1, s);
            }
            ("eu.kanade.tachiyomi.data.backup.models.StringSetPreferenceValue", b)
        }
    };
    let mut wrapper = Vec::new();
    write_string_field(&mut wrapper, 1, type_name);
    write_bytes_field(&mut wrapper, 2, &inner);

    let mut out = Vec::new();
    write_string_field(&mut out, 1, &p.key);
    write_bytes_field(&mut out, 2, &wrapper);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_tachibk_all_sections() {
        let original = BackupData {
            categories: vec![
                BackupCategory { name: "Reading".into(), order: 0, id: 1, flags: 0 },
                BackupCategory { name: "Completed".into(), order: 1, id: 2, flags: 0 },
            ],
            sources: vec![BackupSource { name: "Comix".into(), source_id: 123456789 }],
            manga: vec![
                BackupManga {
                    source: 123456789,
                    url: "/manga/solo".into(),
                    title: "Solo Test".into(),
                    author: "Author A".into(),
                    thumbnail_url: "https://example.com/c.jpg".into(),
                    date_added: 1700000000000,
                    categories: vec![0, 1],
                    favorite: true,
                    chapters: vec![BackupChapter {
                        url: "/ch/1".into(),
                        name: "Chapter 1".into(),
                        read: true,
                        last_page_read: 20,
                        chapter_number: 1.0,
                        ..Default::default()
                    }],
                    history: vec![BackupHistory {
                        url: "/ch/1".into(),
                        last_read: 1700000005000,
                        read_duration: 12000,
                    }],
                    tracking: vec![BackupTracking {
                        sync_id: 1,
                        title: "Solo Test".into(),
                        last_chapter_read: 1.0,
                        score: 8.5,
                        ..Default::default()
                    }],
                    ..Default::default()
                },
                BackupManga {
                    source: 123456789,
                    url: "/manga/read-only".into(),
                    title: "Read Only Entry".into(),
                    favorite: false,
                    ..Default::default()
                },
            ],
            extension_repos: vec![BackupExtensionRepo {
                base_url: "https://raw.githubusercontent.com/keiyoushi/extensions/repo".into(),
                name: "Keiyoushi".into(),
                short_name: "Keiyoushi".into(),
                website: "https://keiyoushi.github.io".into(),
                signing_key_fingerprint: "abc".into(),
            }],
            source_preferences: vec![ExportedSourcePrefs {
                source_key: "source_123456789".into(),
                prefs: vec![
                    ExportedPref {
                        key: "use_hd".into(),
                        value: ExportedPrefValue::Bool(true),
                    },
                    ExportedPref {
                        key: "mirror".into(),
                        value: ExportedPrefValue::String("https://mirror.example".into()),
                    },
                    ExportedPref {
                        key: "langs".into(),
                        value: ExportedPrefValue::StringSet(vec!["en".into(), "ja".into()]),
                    },
                ],
            }],
        };

        let encoded = encode_backup(&original);
        let decoded = decode_backup(&encoded).expect("decode should succeed");
        assert_eq!(decoded.categories.len(), 2);
        assert_eq!(decoded.categories[0].name, "Reading");
        assert_eq!(decoded.categories[1].order, 1);
        assert_eq!(decoded.manga.len(), 2);
        assert!(decoded.manga[0].favorite);
        assert!(!decoded.manga[1].favorite);
        assert_eq!(decoded.manga[0].categories, vec![0, 1]);
        assert_eq!(decoded.manga[0].chapters.len(), 1);
        assert!(decoded.manga[0].chapters[0].read);
        assert_eq!(decoded.manga[0].history.len(), 1);
        assert_eq!(decoded.manga[0].tracking.len(), 1);
        assert_eq!(decoded.extension_repos.len(), 1);
        assert_eq!(decoded.source_preferences.len(), 1);
        assert_eq!(decoded.source_preferences[0].prefs.len(), 3);
    }
}

//! Runs the embedded Kotatsu-Redo parser engine (`kotatsu-parsers-redo`, 900+ built-in sources)
//! through an isolated JVM worker (`kotatsubridge.KotatsuMain`) using the same bundled Java 21
//! runtime as the Suwayomi bridge, with zero classpath overlap.

use crate::apk_bridge::{normalize_cover_url, ChaptersResult, FetchedImage, MangaMeta};
use crate::script::{ScriptChapter, SearchResult};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone)]
pub struct KotatsuSource {
    pub name: String,
    pub title: String,
    pub lang: String,
    pub content_type: String,
    pub nsfw: bool,
}

fn find_bridge_dir() -> Result<PathBuf, String> {
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("bridge"));
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("bridge"));
        candidates.push(cwd.join("..").join("bridge"));
    }
    if let Some(data) = crate::app_paths::data_dir() {
        candidates.push(data.join("bridge"));
    }
    candidates.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("bridge"));
    for candidate in &candidates {
        if candidate.join("kotatsu-classes").is_dir() && candidate.join("kotatsu").is_dir() {
            return Ok(candidate.clone());
        }
    }
    Err("Kotatsu-Redo bridge not found (expected bridge/kotatsu-classes and bridge/kotatsu)".to_string())
}

pub fn is_available() -> bool {
    find_bridge_dir().is_ok()
}

fn java_exe_name() -> &'static str {
    if cfg!(windows) {
        "java.exe"
    } else {
        "java"
    }
}

fn find_java(bridge_dir: &Path) -> PathBuf {
    let bundled = bridge_dir.join("jre").join("bin").join(java_exe_name());
    if bundled.is_file() {
        return bundled;
    }
    if let Ok(java_home) = std::env::var("JAVA_HOME") {
        let java = PathBuf::from(java_home).join("bin").join(java_exe_name());
        if java.is_file() {
            return java;
        }
    }
    PathBuf::from(java_exe_name())
}

struct KotatsuWorker {
    child: Mutex<Child>,
    stdin: Mutex<ChildStdin>,
    pending: Arc<Mutex<HashMap<u64, mpsc::SyncSender<Result<Value, CallError>>>>>,
    next_id: AtomicU64,
    alive: Arc<AtomicBool>,
}

impl Drop for KotatsuWorker {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::SeqCst);
        if let Ok(mut child) = self.child.lock() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

enum CallError {
    Command(String),
    Transport(String),
}

fn jar_is_dex_only(path: &Path) -> bool {
    let file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(_) => return false,
    };
    let mut archive = match zip::ZipArchive::new(file) {
        Ok(a) => a,
        Err(_) => return false,
    };
    let mut has_dex = false;
    let mut has_class = false;
    for i in 0..archive.len() {
        if let Ok(entry) = archive.by_index(i) {
            let name = entry.name();
            if name.ends_with(".dex") {
                has_dex = true;
            } else if name.ends_with(".class") {
                has_class = true;
                break;
            }
        }
    }
    has_dex && !has_class
}

fn find_suwayomi_jar(bridge_dir: &Path) -> Option<PathBuf> {
    let dir = bridge_dir.join("suwayomi");
    let entries = std::fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() && path.extension().and_then(|e| e.to_str()) == Some("jar") {
            return Some(path);
        }
    }
    None
}

fn jar_has_mangled_kotlin(path: &Path) -> bool {
    let file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(_) => return false,
    };
    let mut archive = match zip::ZipArchive::new(file) {
        Ok(a) => a,
        Err(_) => return false,
    };
    if let Ok(mut entry) = archive.by_name("org/koitharu/kotatsu/parsers/network/OkHttpWebClient.class") {
        let mut buf = Vec::new();
        if std::io::Read::read_to_end(&mut entry, &mut buf).is_ok() {
            return buf.windows(b"constructor_impl".len()).any(|w| w == b"constructor_impl");
        }
    }
    false
}

fn jar_needs_kotatsu_fix(path: &Path) -> bool {
    jar_is_dex_only(path) || jar_has_mangled_kotlin(path)
}

fn convert_dex_jar_to_jvm(bridge_dir: &Path, input_jar: &Path, output_jar: &Path) -> Result<(), String> {
    let java = find_java(bridge_dir);
    let suwayomi_jar = find_suwayomi_jar(bridge_dir)
        .ok_or_else(|| "Suwayomi JAR (dex2jar/ASM) not found to convert Kotatsu parsers JAR".to_string())?;
    let sep = if cfg!(windows) { ";" } else { ":" };
    let cp = format!(
        "{}{}{}",
        bridge_dir.join("kotatsu-classes").display(),
        sep,
        suwayomi_jar.display()
    );
    let out = Command::new(&java)
        .arg("-Xmx512m")
        .arg("-Djava.awt.headless=true")
        .arg("-cp")
        .arg(&cp)
        .arg("kotatsubridge.tools.Dex2JarFixer")
        .arg(input_jar)
        .arg(output_jar)
        .arg(bridge_dir.join("libs"))
        .arg(bridge_dir.join("kotatsu"))
        .output()
        .map_err(|e| format!("Failed launching Dex2JarFixer: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!("Dex2JarFixer failed: {}", stderr.trim()));
    }
    let meta = std::fs::metadata(output_jar)
        .map_err(|e| format!("Dex2JarFixer output missing: {e}"))?;
    if meta.len() < 100_000 || jar_needs_kotatsu_fix(output_jar) {
        return Err("Dex2JarFixer produced an invalid JVM JAR".to_string());
    }
    Ok(())
}

impl KotatsuWorker {
    fn spawn() -> Result<Self, String> {
        let bridge_dir = find_bridge_dir()?;
        let java = find_java(&bridge_dir);
        let sep = if cfg!(windows) { ";" } else { ":" };
        let mut cp_parts = vec![bridge_dir.join("kotatsu-classes").display().to_string()];
        if let Some(custom_jar) = custom_parsers_jar_path() {
            if custom_jar.is_file() {
                if jar_needs_kotatsu_fix(&custom_jar) {
                    let tmp_jvm = custom_jar.with_extension("jvm.jar.tmp");
                    if convert_dex_jar_to_jvm(&bridge_dir, &custom_jar, &tmp_jvm).is_ok() {
                        let _ = std::fs::rename(&tmp_jvm, &custom_jar);
                        cp_parts.push(custom_jar.display().to_string());
                    } else {
                        let _ = std::fs::remove_file(&tmp_jvm);
                    }
                } else {
                    cp_parts.push(custom_jar.display().to_string());
                }
            }
        }
        cp_parts.push(format!("{}/*", bridge_dir.join("kotatsu").display()));
        cp_parts.push(format!("{}/*", bridge_dir.join("libs").display()));
        let classpath = cp_parts.join(sep);
        let mut cmd = Command::new(&java);
        cmd.arg("-Xmx384m")
            .arg("-Djava.awt.headless=true")
            .arg("-Dfile.encoding=UTF-8")
            .arg("-cp")
            .arg(&classpath)
            .arg("kotatsubridge.KotatsuMain")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        if let Some(data_dir) = crate::app_paths::data_dir() {
            cmd.env("COMICHUT_DATA_DIR", data_dir.display().to_string());
        }
        if let Ok(exe) = std::env::current_exe() {
            cmd.env("COMICHUT_SELF_EXE", exe);
        }
        if let Some(port) = crate::captcha::port() {
            cmd.env("MIHON_CAPTCHA_PORT", port.to_string());
        }
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Failed to start Kotatsu JVM worker: {e}"))?;
        let stdin = child
            .stdin
            .take()
            .ok_or("Kotatsu worker stdin unavailable")?;
        let stdout = child
            .stdout
            .take()
            .ok_or("Kotatsu worker stdout unavailable")?;

        let pending: Arc<Mutex<HashMap<u64, mpsc::SyncSender<Result<Value, CallError>>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let alive = Arc::new(AtomicBool::new(true));
        let pending_reader = Arc::clone(&pending);
        let alive_reader = Arc::clone(&alive);

        thread::spawn(move || {
            let reader = BufReader::new(stdout);
            for line in reader.lines() {
                let Ok(line) = line else {
                    break;
                };
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
                    continue;
                };
                let Some(id) = val.get("id").and_then(Value::as_u64) else {
                    continue;
                };
                let tx = pending_reader
                    .lock()
                    .ok()
                    .and_then(|mut map| map.remove(&id));
                if let Some(tx) = tx {
                    let ok = val.get("ok").and_then(Value::as_bool).unwrap_or(false);
                    if ok {
                        let _ = tx.send(Ok(val.get("result").cloned().unwrap_or(Value::Null)));
                    } else {
                        let err = val
                            .get("error")
                            .and_then(Value::as_str)
                            .unwrap_or("unknown kotatsu bridge error")
                            .to_string();
                        let _ = tx.send(Err(CallError::Command(err)));
                    }
                }
            }
            alive_reader.store(false, Ordering::SeqCst);
            if let Ok(mut map) = pending_reader.lock() {
                for (_, tx) in map.drain() {
                    let _ = tx.send(Err(CallError::Transport(
                        "Kotatsu JVM worker exited unexpectedly".to_string(),
                    )));
                }
            }
        });

        Ok(Self {
            child: Mutex::new(child),
            stdin: Mutex::new(stdin),
            pending,
            next_id: AtomicU64::new(1),
            alive,
        })
    }

    fn call(&self, cmd: &str, params: Value) -> Result<Value, CallError> {
        self.call_with_timeout(cmd, params, Duration::from_secs(60))
    }

    fn call_with_timeout(
        &self,
        cmd: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, CallError> {
        if !self.alive.load(Ordering::SeqCst) {
            return Err(CallError::Transport(
                "Kotatsu JVM worker is not running".to_string(),
            ));
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::sync_channel(1);
        {
            let mut map = self
                .pending
                .lock()
                .map_err(|_| CallError::Transport("Kotatsu pending lock poisoned".to_string()))?;
            map.insert(id, tx);
        }
        let allow_solver = !SOLVER_DISABLED.with(|c| c.get());
        let req = json!({ "id": id, "cmd": cmd, "params": params, "allowSolver": allow_solver });
        let mut line = req.to_string();
        line.push('\n');
        let write_res = {
            let mut stdin = self
                .stdin
                .lock()
                .map_err(|_| CallError::Transport("Kotatsu stdin lock poisoned".to_string()))?;
            stdin.write_all(line.as_bytes()).and_then(|_| stdin.flush())
        };
        if let Err(e) = write_res {
            if let Ok(mut map) = self.pending.lock() {
                map.remove(&id);
            }
            return Err(CallError::Transport(format!("Kotatsu stdin closed: {e}")));
        }
        match rx.recv_timeout(timeout) {
            Ok(res) => res,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if let Ok(mut map) = self.pending.lock() {
                    map.remove(&id);
                }
                Err(CallError::Command(format!(
                    "Kotatsu request timed out after {}s ({cmd})",
                    timeout.as_secs()
                )))
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(CallError::Transport(
                "Kotatsu JVM worker disconnected before answering".to_string(),
            )),
        }
    }
}

fn worker_slot() -> &'static Mutex<Option<Arc<KotatsuWorker>>> {
    static SLOT: OnceLock<Mutex<Option<Arc<KotatsuWorker>>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

fn epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn bridge_call(cmd: &str, params: Value) -> Result<Value, String> {
    bridge_call_with_timeout(cmd, params, Duration::from_secs(60))
}

fn bridge_call_with_timeout(cmd: &str, params: Value, timeout: Duration) -> Result<Value, String> {
    let slot = worker_slot();
    let mut last_error = String::new();
    for attempt in 0..2 {
        let worker = {
            let mut guard = slot
                .lock()
                .map_err(|_| "Kotatsu bridge lock poisoned".to_string())?;
            let needs_spawn = guard
                .as_ref()
                .map(|w| !w.alive.load(Ordering::SeqCst))
                .unwrap_or(true);
            if needs_spawn {
                *guard = Some(Arc::new(KotatsuWorker::spawn()?));
            }
            Arc::clone(guard.as_ref().expect("worker ensured"))
        };
        match worker.call_with_timeout(cmd, params.clone(), timeout) {
            Ok(val) => return Ok(val),
            Err(CallError::Command(msg)) => return Err(msg),
            Err(CallError::Transport(msg)) => {
                if let Ok(mut guard) = slot.lock() {
                    if guard.as_ref().is_some_and(|w| Arc::ptr_eq(w, &worker)) {
                        *guard = None;
                    }
                }
                last_error = msg;
                if attempt == 1 {
                    break;
                }
            }
        }
    }
    Err(last_error)
}

static LAST_GC_MS: AtomicU64 = AtomicU64::new(0);

fn trim_worker_heap() {
    let now = epoch_ms();
    let prev = LAST_GC_MS.load(Ordering::Relaxed);
    if now.saturating_sub(prev) < 30_000 {
        return;
    }
    if LAST_GC_MS
        .compare_exchange(prev, now, Ordering::SeqCst, Ordering::Relaxed)
        .is_ok()
    {
        thread::spawn(|| {
            let _ = bridge_call("gc", json!({}));
        });
    }
}

fn cache_file_path() -> Option<PathBuf> {
    crate::app_paths::data_dir().map(|d| d.join("kotatsu-sources-cache.json"))
}

fn parse_sources_array(value: &Value) -> Result<Vec<KotatsuSource>, String> {
    let items = value
        .as_array()
        .ok_or("kotatsu list-sources did not return an array")?;
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let title = item
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or(&name)
            .to_string();
        if name.is_empty() {
            continue;
        }
        let lang = item
            .get("lang")
            .and_then(Value::as_str)
            .unwrap_or("all")
            .to_string();
        let content_type = item
            .get("contentType")
            .and_then(Value::as_str)
            .unwrap_or("MANGA")
            .to_string();
        let nsfw = item.get("nsfw").and_then(Value::as_bool).unwrap_or(false);
        out.push(KotatsuSource {
            name,
            title,
            lang,
            content_type,
            nsfw,
        });
    }
    Ok(out)
}

/// Loads cached Kotatsu sources from disk instantly if available (without starting the JVM).
pub fn load_cached_sources() -> Option<Vec<KotatsuSource>> {
    let path = cache_file_path()?;
    let raw = std::fs::read_to_string(path).ok()?;
    let val: Value = serde_json::from_str(&raw).ok()?;
    let list = parse_sources_array(&val).ok()?;
    if list.is_empty() {
        None
    } else {
        Some(list)
    }
}

/// Fetches the full list of Kotatsu-Redo sources from the JVM worker and writes the disk cache.
pub fn fetch_and_cache_sources() -> Result<Vec<KotatsuSource>, String> {
    let val = bridge_call("list-sources", json!({}))?;
    let list = parse_sources_array(&val)?;
    if let Some(path) = cache_file_path() {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(path, val.to_string());
    }
    Ok(list)
}

fn parse_manga_list(value: &Value, cmd: &str) -> Result<Vec<SearchResult>, String> {
    let items = value
        .as_array()
        .ok_or_else(|| format!("kotatsu {cmd} did not return an array"))?;
    let mut results = Vec::with_capacity(items.len());
    for item in items {
        let title = item
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let url = item
            .get("url")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if title.is_empty() || url.is_empty() {
            continue;
        }
        results.push(SearchResult {
            title,
            url,
            author: item
                .get("author")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            thumbnail: normalize_cover_url(
                item.get("thumbnail").and_then(Value::as_str).unwrap_or(""),
            ),
        });
    }
    Ok(results)
}

pub fn search(source: &str, query: &str) -> Result<Vec<SearchResult>, String> {
    let val = bridge_call("search", json!({ "source": source, "query": query, "page": 1 }))?;
    trim_worker_heap();
    parse_manga_list(&val, "search")
}

pub fn popular(source: &str, page: usize) -> Result<Vec<SearchResult>, String> {
    let val = bridge_call("popular", json!({ "source": source, "page": page.max(1) }))?;
    trim_worker_heap();
    parse_manga_list(&val, "popular")
}

pub fn latest(source: &str, page: usize) -> Result<Vec<SearchResult>, String> {
    let val = bridge_call("latest", json!({ "source": source, "page": page.max(1) }))?;
    trim_worker_heap();
    parse_manga_list(&val, "latest")
}

pub fn chapters(source: &str, manga_url: &str, title: &str) -> Result<ChaptersResult, String> {
    let val = bridge_call(
        "chapters",
        json!({ "source": source, "url": manga_url, "title": title }),
    )?;
    trim_worker_heap();
    let manga_val = val.get("manga");
    let manga = MangaMeta {
        title: manga_val
            .and_then(|m| m.get("title"))
            .and_then(Value::as_str)
            .unwrap_or(title)
            .to_string(),
        author: manga_val
            .and_then(|m| m.get("author"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        artist: manga_val
            .and_then(|m| m.get("artist"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        description: manga_val
            .and_then(|m| m.get("description"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        thumbnail: normalize_cover_url(
            manga_val
                .and_then(|m| m.get("thumbnail"))
                .and_then(Value::as_str)
                .unwrap_or(""),
        ),
        status: manga_val
            .and_then(|m| m.get("status"))
            .and_then(Value::as_i64)
            .unwrap_or(0) as i32,
    };
    let mut chapters = Vec::new();
    if let Some(items) = val.get("chapters").and_then(Value::as_array) {
        for item in items {
            let name = item
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let url = item
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if name.is_empty() || url.is_empty() {
                continue;
            }
            let number = item
                .get("number")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let volume = item
                .get("volume")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let scanlator = item
                .get("scanlator")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let memo = item
                .get("memo")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            chapters.push(ScriptChapter {
                name,
                url,
                number,
                volume,
                scanlator,
                memo,
            });
        }
    }
    Ok(ChaptersResult { manga, chapters })
}

pub fn pages(
    source: &str,
    chapter_url: &str,
    chapter_name: &str,
    chapter_memo: &str,
) -> Result<Vec<String>, String> {
    let val = bridge_call(
        "pages",
        json!({
            "source": source,
            "url": chapter_url,
            "name": chapter_name,
            "memo": chapter_memo,
        }),
    )?;
    trim_worker_heap();
    let items = val
        .as_array()
        .ok_or("kotatsu pages did not return an array")?;
    Ok(items
        .iter()
        .filter_map(|v| v.as_str().map(str::to_string))
        .filter(|u| !u.is_empty())
        .collect())
}

pub fn fetch_image(
    source: &str,
    chapter_url: &str,
    chapter_name: &str,
    page_index: usize,
    chapter_memo: &str,
) -> Result<FetchedImage, String> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join("comichut");
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create temp dir: {e}"))?;
    let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
    let out = dir.join(format!("kotatsu-img-{}-{unique}.bin", std::process::id()));
    let result = bridge_call(
        "fetch-image",
        json!({
            "source": source,
            "url": chapter_url,
            "name": chapter_name,
            "page": page_index,
            "outFile": out.to_string_lossy(),
            "memo": chapter_memo,
        }),
    );
    let val = match result {
        Ok(v) => v,
        Err(e) => {
            let _ = std::fs::remove_file(&out);
            return Err(e);
        }
    };
    let bytes = std::fs::read(&out).map_err(|e| format!("kotatsu bridge did not write image: {e}"));
    let _ = std::fs::remove_file(&out);
    Ok(FetchedImage {
        bytes: bytes?,
        url: val
            .get("url")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        content_type: val
            .get("contentType")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
    })
}

pub fn fetch_url(source: &str, url: &str) -> Result<Vec<u8>, String> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join("comichut");
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create temp dir: {e}"))?;
    let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
    let out = dir.join(format!("kotatsu-url-{}-{unique}.bin", std::process::id()));
    let result = bridge_call(
        "fetch-url",
        json!({
            "source": source,
            "url": url,
            "outFile": out.to_string_lossy(),
        }),
    );
    match result {
        Ok(_) => {
            let bytes = std::fs::read(&out)
                .map_err(|e| format!("kotatsu bridge did not write fetched asset: {e}"));
            let _ = std::fs::remove_file(&out);
            bytes
        }
        Err(e) => {
            let _ = std::fs::remove_file(&out);
            Err(e)
        }
    }
}


pub fn get_preferences(
    parser_name: &str,
) -> Result<crate::apk_bridge::SourcePreferencesScreen, String> {
    let val = bridge_call("get-prefs", json!({ "source": parser_name }))?;
    Ok(crate::apk_bridge::parse_prefs_screen(&val))
}

pub fn set_preference(
    parser_name: &str,
    key: &str,
    kind: &crate::apk_bridge::ExtensionPrefKind,
    value: &crate::apk_bridge::ExtensionPrefValue,
) -> Result<crate::apk_bridge::SourcePreferencesScreen, String> {
    let val_json = match value {
        crate::apk_bridge::ExtensionPrefValue::Bool(b) => json!(b),
        crate::apk_bridge::ExtensionPrefValue::String(s) => json!(s),
        crate::apk_bridge::ExtensionPrefValue::StringSet(set) => json!(set),
    };
    let val = bridge_call(
        "set-pref",
        json!({
            "source": parser_name,
            "key": key,
            "type": kind.as_str(),
            "value": val_json,
        }),
    )?;
    Ok(crate::apk_bridge::parse_prefs_screen(&val))
}


/// Opens a Kotatsu source in ComicHut's persistent Chromium WebView so solved Cloudflare/CAPTCHA
/// cookies are saved directly into Kotatsu's cookie jar and cf_clearance.tsv.
pub fn open_webview(source: &str, url: Option<&str>) -> Result<usize, String> {
    let val = bridge_call_with_timeout(
        "open-webview",
        json!({
            "source": source,
            "url": url.unwrap_or(""),
        }),
        Duration::from_secs(180),
    )?;
    Ok(val.get("cookies").and_then(Value::as_u64).unwrap_or(0) as usize)
}

pub fn source_base_url(source: &str) -> Result<String, String> {
    let val = with_solver_disabled(|| {
        bridge_call("source-domain", json!({ "source": source }))
    })?;
    let base = val
        .get("baseUrl")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if let Some(url) = base {
        return Ok(url);
    }
    let domain = val
        .get("domain")
        .and_then(Value::as_str)
        .map(|s| s.trim().trim_start_matches("https://").trim_start_matches("http://").to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("No domain configured for Kotatsu source {source}"))?;
    Ok(format!("https://{domain}"))
}

pub fn custom_parsers_jar_path() -> Option<PathBuf> {
    crate::app_paths::data_dir().map(|d| d.join("kotatsu").join("kotatsu-parsers-redo.jar"))
}

pub fn installed_parsers_version() -> Option<String> {
    let ver_path = crate::app_paths::data_dir()?.join("kotatsu").join("parsers_version.txt");
    let raw = std::fs::read_to_string(ver_path).ok()?;
    let trimmed = raw.trim().to_string();
    if trimmed.is_empty() { None } else { Some(trimmed) }
}

thread_local! {
    static SOLVER_DISABLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub fn with_solver_disabled<T>(f: impl FnOnce() -> T) -> T {
    let prev = SOLVER_DISABLED.with(|c| {
        let p = c.get();
        c.set(true);
        p
    });
    let out = f();
    SOLVER_DISABLED.with(|c| c.set(prev));
    out
}

pub fn shutdown_worker() {
    if let Ok(mut guard) = worker_slot().lock() {
        *guard = None;
    }
}

pub fn restart_worker() {
    shutdown_worker();
}

pub fn update_parsers_jar() -> Result<String, String> {
    let jar_path = custom_parsers_jar_path()
        .ok_or_else(|| "ComicHut data directory is unavailable".to_string())?;
    let parent = jar_path
        .parent()
        .ok_or_else(|| "Invalid Kotatsu parsers directory".to_string())?;
    std::fs::create_dir_all(parent)
        .map_err(|e| format!("Cannot create Kotatsu parsers directory: {e}"))?;

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(15))
        .timeout_read(Duration::from_secs(90))
        .build();

    let mut bytes = Vec::new();
    let mut version_label = String::new();
    let mut last_err = String::new();

    // 1. Primary source: pre-built daily Kotatsu-Redo.jar from Shebyyy/kotatsu-multi-parsers
    let prebuilt_url = "https://github.com/Shebyyy/kotatsu-multi-parsers/releases/latest/download/Kotatsu-Redo.jar";
    match agent.get(prebuilt_url).set("User-Agent", "ComicHut/0.3.1").call() {
        Ok(resp) => {
            bytes.clear();
            if std::io::Read::read_to_end(&mut resp.into_reader(), &mut bytes).is_ok()
                && bytes.len() >= 100_000
                && bytes.starts_with(b"PK\x03\x04")
            {
                version_label = agent
                    .get("https://api.github.com/repos/Shebyyy/kotatsu-multi-parsers/releases/latest")
                    .set("User-Agent", "ComicHut/0.3.1")
                    .set("Accept", "application/vnd.github+json")
                    .call()
                    .ok()
                    .and_then(|r| r.into_string().ok())
                    .and_then(|body| serde_json::from_str::<Value>(&body).ok())
                    .and_then(|v| v.get("tag_name").and_then(Value::as_str).map(|s| s.to_string()))
                    .unwrap_or_else(|| "latest".to_string());
            } else {
                last_err = format!("Downloaded Kotatsu-Redo.jar is invalid ({} bytes)", bytes.len());
                bytes.clear();
            }
        }
        Err(e) => {
            last_err = format!("Failed to download prebuilt Kotatsu-Redo.jar: {e}");
        }
    }

    // 2. Fallback: latest commit on Kotatsu-Redo/kotatsu-parsers-redo via JitPack
    if bytes.is_empty() {
        let commit_resp = agent
            .get("https://api.github.com/repos/Kotatsu-Redo/kotatsu-parsers-redo/commits/master")
            .set("User-Agent", "ComicHut/0.3.1")
            .set("Accept", "application/vnd.github+json")
            .call()
            .map_err(|e| format!("{last_err}; GitHub API fallback failed: {e}"))?;
        let commit_body = commit_resp
            .into_string()
            .map_err(|e| format!("Failed to read GitHub API response: {e}"))?;
        let commit_json: Value = serde_json::from_str(&commit_body)
            .map_err(|e| format!("Invalid GitHub API JSON: {e}"))?;
        let full_sha = commit_json
            .get("sha")
            .and_then(Value::as_str)
            .ok_or_else(|| "GitHub API response missing commit sha".to_string())?;
        let short_sha: String = full_sha.chars().take(10).collect();
        if short_sha.len() < 7 {
            return Err(format!("Unexpected commit sha: {full_sha}"));
        }

        let urls = [
            format!("https://jitpack.io/com/github/Kotatsu-Redo/kotatsu-parsers-redo/{short_sha}/kotatsu-parsers-redo-{short_sha}.jar"),
            format!("https://jitpack.io/com/github/clquwu/kotatsu-parsers-redo/{short_sha}/kotatsu-parsers-redo-{short_sha}.jar"),
        ];
        for url in &urls {
            match agent.get(url).set("User-Agent", "ComicHut/0.3.1").call() {
                Ok(jar_resp) => {
                    bytes.clear();
                    if let Err(e) = std::io::Read::read_to_end(&mut jar_resp.into_reader(), &mut bytes) {
                        last_err = format!("Failed reading downloaded parsers JAR from {url}: {e}");
                        bytes.clear();
                        continue;
                    }
                    if bytes.len() >= 100_000 && bytes.starts_with(b"PK\x03\x04") {
                        version_label = short_sha.clone();
                        last_err.clear();
                        break;
                    }
                    last_err = format!("Downloaded file from {url} is not a valid JAR ({} bytes)", bytes.len());
                    bytes.clear();
                }
                Err(e) => {
                    last_err = format!("Failed to download from {url}: {e}");
                }
            }
        }
    }

    if bytes.len() < 100_000 {
        return Err(if last_err.is_empty() {
            "Failed to download updated Kotatsu parsers JAR".to_string()
        } else {
            last_err
        });
    }

    let tmp_path = parent.join("kotatsu-parsers-redo.jar.tmp");
    std::fs::write(&tmp_path, &bytes)
        .map_err(|e| format!("Failed writing temporary JAR: {e}"))?;
    if jar_needs_kotatsu_fix(&tmp_path) {
        let bridge_dir = find_bridge_dir()?;
        let jvm_tmp = parent.join("kotatsu-parsers-redo.jvm.jar.tmp");
        if let Err(e) = convert_dex_jar_to_jvm(&bridge_dir, &tmp_path, &jvm_tmp) {
            let _ = std::fs::remove_file(&tmp_path);
            let _ = std::fs::remove_file(&jvm_tmp);
            return Err(e);
        }
        let _ = std::fs::remove_file(&tmp_path);
        std::fs::rename(&jvm_tmp, &jar_path)
            .map_err(|e| format!("Failed installing converted JVM JAR: {e}"))?;
    } else {
        std::fs::rename(&tmp_path, &jar_path)
            .map_err(|e| format!("Failed installing updated JAR: {e}"))?;
    }
    let _ = std::fs::write(parent.join("parsers_version.txt"), format!("{version_label}\n"));
    restart_worker();
    Ok(version_label)
}

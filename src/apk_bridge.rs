//! Runs Android/JVM extension jars (the repository's `jarUrl` artifact, plain JVM class files)
//! through the Java bridge in `bridge/`: `mihonbridge.Main --server` is kept alive as a single
//! worker process and answers line-based JSON requests, so the JVM is started once per app run
//! instead of once per call. Extension jars and source instances are cached inside the worker
//! (see `bridge/src/mihonbridge/Main.java`).

use crate::script::{ScriptChapter, SearchResult};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone)]
pub struct ApkSource {
    pub index: usize,
    pub name: String,
    pub lang: String,
    pub base_url: String,
    pub id: i64,
    pub configurable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExtensionPrefKind {
    Switch,
    CheckBox,
    List,
    MultiSelect,
    EditText,
}

impl ExtensionPrefKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Switch => "switch",
            Self::CheckBox => "checkbox",
            Self::List => "list",
            Self::MultiSelect => "multi_select",
            Self::EditText => "edit_text",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ExtensionPrefValue {
    Bool(bool),
    String(String),
    StringSet(Vec<String>),
}

#[derive(Debug, Clone)]
pub struct ExtensionPref {
    pub key: String,
    pub kind: ExtensionPrefKind,
    pub title: String,
    pub summary: String,
    pub enabled: bool,
    pub value: ExtensionPrefValue,
    pub entries: Vec<String>,
    pub entry_values: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct SourcePreferencesScreen {
    pub configurable: bool,
    pub source_key: String,
    pub source_id: i64,
    pub source_name: String,
    pub prefs: Vec<ExtensionPref>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ExportedPrefValue {
    Bool(bool),
    Int(i32),
    Long(i64),
    Float(f32),
    String(String),
    StringSet(Vec<String>),
}

#[derive(Debug, Clone)]
pub struct ExportedPref {
    pub key: String,
    pub value: ExportedPrefValue,
}

#[derive(Debug, Clone)]
pub struct ExportedSourcePrefs {
    pub source_key: String,
    pub prefs: Vec<ExportedPref>,
}

#[derive(Debug, Clone, Default)]
pub struct MangaMeta {
    pub title: String,
    pub author: String,
    pub artist: String,
    pub description: String,
    pub thumbnail: String,
    pub status: i32,
}

#[derive(Debug, Clone)]
pub struct ChaptersResult {
    pub manga: MangaMeta,
    pub chapters: Vec<ScriptChapter>,
}

/// Result of downloading one page image through the extension's own OkHttp request.
#[derive(Debug, Clone)]
pub struct FetchedImage {
    pub bytes: Vec<u8>,
    pub url: String,
    pub content_type: String,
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
        if candidate.join("classes").is_dir() && candidate.join("libs").is_dir() {
            return Ok(candidate.clone());
        }
    }
    Err(
        "Java bridge not found (expected bridge/classes and bridge/libs next to the app)"
            .to_string(),
    )
}

fn java_exe_name() -> &'static str {
    if cfg!(windows) {
        "java.exe"
    } else {
        "java"
    }
}

fn find_java(bridge_dir: &Path) -> Result<PathBuf, String> {
    let bundled = bridge_dir
        .join("jre")
        .join("bin")
        .join(java_exe_name());
    if bundled.is_file() {
        return Ok(bundled);
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let dev = PathBuf::from(&local)
            .join("comichut-tools")
            .join("jre")
            .join("jre-21.0.5")
            .join("bin")
            .join(java_exe_name());
        if dev.is_file() {
            return Ok(dev);
        }
    }
    if let Ok(java_home) = std::env::var("JAVA_HOME") {
        let java = PathBuf::from(java_home)
            .join("bin")
            .join(java_exe_name());
        if java.is_file() {
            return Ok(java);
        }
    }
    Ok(PathBuf::from(java_exe_name()))
}

fn jar_path(jar: &Path) -> Result<String, String> {
    if !jar.is_file() {
        return Err(format!(
            "extension jar is not installed: {} (reinstall the extension from the repository)",
            jar.display()
        ));
    }
    Ok(jar.to_string_lossy().into_owned())
}

// ---------------------------------------------------------------- persistent Java worker

struct Worker {
    child: Mutex<Child>,
    stdin: Mutex<ChildStdin>,
    pending: Arc<Mutex<HashMap<u64, mpsc::SyncSender<Result<Value, CallError>>>>>,
    next_id: AtomicU64,
    alive: Arc<AtomicBool>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::SeqCst);
        if let Ok(mut child) = self.child.lock() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

enum CallError {
    /// The worker answered with an error (e.g. extension threw); do not retry.
    Command(String),
    /// The worker process died or a pipe broke; a fresh worker may be started and retried.
    Transport(String),
}

impl Worker {
    fn spawn() -> Result<Self, String> {
        let bridge_dir = find_bridge_dir()?;
        let java = find_java(&bridge_dir)?;
        // Embedded Suwayomi runtime (AndroidCompat + source-api) runs directly inside our worker
        // JVM; no Suwayomi server or other app is started. Falls back to the legacy hand-written
        // bridge shim if the Suwayomi runtime files are absent.
        let suwayomi_classes = bridge_dir.join("suwayomi-classes");
        let suwayomi_dir = bridge_dir.join("suwayomi");
        let suwayomi_jar = {
            let preferred = suwayomi_dir.join("Suwayomi-Server-v2.4.2539.jar");
            if preferred.is_file() {
                preferred
            } else {
                std::fs::read_dir(&suwayomi_dir)
                    .ok()
                    .and_then(|entries| {
                        let mut jars: Vec<PathBuf> = entries
                            .filter_map(|e| e.ok().map(|e| e.path()))
                            .filter(|p| {
                                p.is_file()
                                    && p.file_name()
                                        .and_then(|n| n.to_str())
                                        .is_some_and(|n| {
                                            n.starts_with("Suwayomi-Server") && n.ends_with(".jar")
                                        })
                            })
                            .collect();
                        jars.sort();
                        jars.pop()
                    })
                    .unwrap_or_else(|| suwayomi_dir.join("Suwayomi-Server-v2.4.2373.jar"))
            }
        };
        let classpath_sep = if cfg!(windows) { ";" } else { ":" };
        let (classpath, main_class) = if suwayomi_classes.is_dir() && suwayomi_jar.is_file() {
            (
                format!(
                    "{}{}{}",
                    suwayomi_classes.display(),
                    classpath_sep,
                    suwayomi_jar.display()
                ),
                "mihonbridge.SuwayomiMain",
            )
        } else {
            (
                format!(
                    "{}{}{}",
                    bridge_dir.join("classes").display(),
                    classpath_sep,
                    bridge_dir.join("libs").join("*").display()
                ),
                "mihonbridge.Main",
            )
        };
        let mut command = Command::new(&java);
        // Balanced JVM settings with enough heap/metaspace headroom for Suwayomi's offscreen
        // KCEF (Chromium) WebView bridge needed by JS-heavy extensions like Comix.
        for arg in [
            "-Xms16m",
            "-Xmx512m",
            "-Xss1m",
            "-XX:+UseG1GC",
            "-XX:MaxGCPauseMillis=100",
            "-XX:MaxMetaspaceSize=128m",
            "-XX:CompressedClassSpaceSize=32m",
            "-XX:ReservedCodeCacheSize=48m",
            "-XX:TieredStopAtLevel=1",
            "-XX:CICompilerCount=2",
            "-XX:SoftRefLRUPolicyMSPerMB=50",
            "-XX:MaxHeapFreeRatio=40",
            "-XX:MinHeapFreeRatio=10",
            "-XX:-UsePerfData",
        ] {
            command.arg(arg);
        }
        if let Some(data_dir) = crate::app_paths::data_dir() {
            let suwayomi_root = data_dir.join("suwayomi");
            let _ = std::fs::create_dir_all(&suwayomi_root);
            command.arg(format!(
                "-Dsuwayomi.tachidesk.config.server.rootDir={}",
                suwayomi_root.display()
            ));
            command.env("COMICHUT_DATA_DIR", data_dir.display().to_string());
        }
        if let Ok(exe) = std::env::current_exe() {
            command.env("COMICHUT_SELF_EXE", exe);
        }
        command
            .arg("-Dfile.encoding=UTF-8")
            .arg("-cp")
            .arg(&classpath)
            .arg(main_class)
            .arg("--server")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // When the GUI window is running it listens for the worker's captcha overlay stream;
        // CLI runs have no listener, so the worker keeps failing interactive captchas fast.
        if let Some(port) = crate::captcha::port() {
            command.env("MIHON_CAPTCHA_PORT", port.to_string());
        }
        let mut child = command
            .spawn()
            .map_err(|e| format!("cannot start Java bridge ({}): {e}", java.display()))?;
        let stdin = child
            .stdin
            .take()
            .ok_or("Java bridge stdin was not piped")?;
        let stdout = child
            .stdout
            .take()
            .ok_or("Java bridge stdout was not piped")?;
        if let Some(stderr) = child.stderr.take() {
            let verbose = std::env::var_os("MIHON_BRIDGE_LOG").is_some();
            thread::spawn(move || {
                // Drain stderr so extension logging can never block the worker on a full pipe.
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    if verbose && !line.trim().is_empty() {
                        eprintln!("[bridge] {line}");
                    }
                }
            });
        }
        let pending: Arc<Mutex<HashMap<u64, mpsc::SyncSender<Result<Value, CallError>>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let alive = Arc::new(AtomicBool::new(true));
        let pending_reader = Arc::clone(&pending);
        let alive_reader = Arc::clone(&alive);
        thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut response = String::new();
            loop {
                response.clear();
                match reader.read_line(&mut response) {
                    Ok(0) => {
                        alive_reader.store(false, Ordering::SeqCst);
                        if let Ok(mut map) = pending_reader.lock() {
                            for (_, tx) in map.drain() {
                                let _ = tx.send(Err(CallError::Transport(
                                    "Java bridge exited unexpectedly".to_string(),
                                )));
                            }
                        }
                        break;
                    }
                    Ok(_) => {
                        let trimmed = response.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        let Ok(mut value) = serde_json::from_str::<Value>(trimmed) else {
                            continue;
                        };
                        let Some(id) = value.get("id").and_then(Value::as_u64) else {
                            continue;
                        };
                        let outcome = if value.get("ok").and_then(Value::as_bool) == Some(true) {
                            Ok(value.get_mut("result").map(Value::take).unwrap_or(Value::Null))
                        } else {
                            let message = value
                                .get("error")
                                .and_then(Value::as_str)
                                .unwrap_or("unknown bridge error")
                                .to_string();
                            Err(CallError::Command(message))
                        };
                        if let Ok(mut map) = pending_reader.lock() {
                            if let Some(tx) = map.remove(&id) {
                                let _ = tx.send(outcome);
                            }
                        }
                    }
                    Err(e) => {
                        alive_reader.store(false, Ordering::SeqCst);
                        if let Ok(mut map) = pending_reader.lock() {
                            for (_, tx) in map.drain() {
                                let _ = tx.send(Err(CallError::Transport(format!(
                                    "Java bridge stdout failed: {e}"
                                ))));
                            }
                        }
                        break;
                    }
                }
            }
        });
        Ok(Worker {
            child: Mutex::new(child),
            stdin: Mutex::new(stdin),
            pending,
            next_id: AtomicU64::new(1),
            alive,
        })
    }

    fn call(&self, cmd: &str, params: Value) -> Result<Value, CallError> {
        if !self.alive.load(Ordering::SeqCst) {
            return Err(CallError::Transport("Java bridge is no longer running".to_string()));
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let mut request = match params {
            Value::Object(map) => map,
            _ => serde_json::Map::new(),
        };
        request.insert("id".to_string(), json!(id));
        request.insert("cmd".to_string(), json!(cmd));
        let mut line = serde_json::to_string(&Value::Object(request))
            .map_err(|e| CallError::Command(format!("cannot encode bridge request: {e}")))?;
        line.push('\n');
        let (tx, rx) = mpsc::sync_channel(1);
        {
            let mut map = self
                .pending
                .lock()
                .map_err(|_| CallError::Transport("Java bridge pending lock poisoned".to_string()))?;
            map.insert(id, tx);
        }
        let write_res = {
            let mut stdin = self
                .stdin
                .lock()
                .map_err(|_| CallError::Transport("Java bridge stdin lock poisoned".to_string()))?;
            stdin.write_all(line.as_bytes()).and_then(|_| stdin.flush())
        };
        if let Err(e) = write_res {
            if let Ok(mut map) = self.pending.lock() {
                map.remove(&id);
            }
            self.alive.store(false, Ordering::SeqCst);
            return Err(CallError::Transport(format!("Java bridge stdin closed: {e}")));
        }
        match rx.recv_timeout(Duration::from_secs(60)) {
            Ok(res) => res,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if let Ok(mut map) = self.pending.lock() {
                    map.remove(&id);
                }
                Err(CallError::Command(format!(
                    "Request timed out after 60s ({cmd})"
                )))
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(CallError::Transport(
                "Java bridge disconnected before answering".to_string(),
            )),
        }
    }
}

pub fn shutdown_worker() {
    if let Ok(mut guard) = worker_slot().lock() {
        *guard = None;
    }
}

fn worker_slot() -> &'static Mutex<Option<Arc<Worker>>> {
    static SLOT: OnceLock<Mutex<Option<Arc<Worker>>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

static LAST_ACTIVITY_MS: AtomicU64 = AtomicU64::new(0);
static IDLE_MONITOR: OnceLock<()> = OnceLock::new();

fn epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

fn touch_worker_activity() {
    LAST_ACTIVITY_MS.store(epoch_ms(), Ordering::Relaxed);
}

/// The Java worker keeps ~50-90 MB resident while it runs; after a period without online
/// requests it is shut down again so the app returns to its Rust-only memory footprint. The next
/// online request transparently starts a fresh worker. `MIHON_BRIDGE_IDLE_SECS` overrides the
/// timeout (0 disables the idle shutdown).
fn worker_idle_timeout() -> Option<Duration> {
    let secs = std::env::var("MIHON_BRIDGE_IDLE_SECS")
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .unwrap_or(0);
    if secs == 0 {
        None
    } else {
        Some(Duration::from_secs(secs))
    }
}

#[cfg(windows)]
fn trim_process_working_set(handle: *mut core::ffi::c_void) {
    #[link(name = "kernel32")]
    extern "system" {
        fn SetProcessWorkingSetSize(
            process: *mut core::ffi::c_void,
            minimum: usize,
            maximum: usize,
        ) -> i32;
    }
    unsafe {
        SetProcessWorkingSetSize(handle, usize::MAX, usize::MAX);
    }
}

fn start_idle_monitor() {
    IDLE_MONITOR.get_or_init(|| {
        thread::spawn(|| loop {
            thread::sleep(Duration::from_secs(3));
            let Some(timeout) = worker_idle_timeout() else {
                continue;
            };
            let last = LAST_ACTIVITY_MS.load(Ordering::Relaxed);
            if last == 0 {
                continue;
            }
            let idle_ms = epoch_ms().saturating_sub(last);
            if idle_ms >= timeout.as_millis() as u64 {
                let Ok(mut guard) = worker_slot().try_lock() else {
                    continue; // a request is currently running
                };
                if let Some(worker) = guard.as_ref() {
                    if worker.pending.lock().map(|m| !m.is_empty()).unwrap_or(false) {
                        continue; // requests are still in flight
                    }
                }
                let Some(worker) = guard.take() else {
                    continue;
                };
                // Ask the worker to exit cleanly first, then drop it (Drop kills if still alive).
                if let Ok(mut stdin) = worker.stdin.lock() {
                    let _ = stdin.write_all(b"{\"id\":0,\"cmd\":\"shutdown\"}\n");
                    let _ = stdin.flush();
                }
                let start = Instant::now();
                while start.elapsed() < Duration::from_millis(500) {
                    if let Ok(mut child) = worker.child.lock() {
                        if let Ok(Some(_)) = child.try_wait() {
                            break;
                        }
                    }
                    thread::sleep(Duration::from_millis(25));
                }
                drop(worker);
            } else if idle_ms >= 6_000 {
                #[cfg(windows)]
                if let Ok(guard) = worker_slot().try_lock() {
                    if let Some(worker) = guard.as_ref() {
                        if let Ok(child) = worker.child.lock() {
                            use std::os::windows::io::AsRawHandle;
                            trim_process_working_set(
                                child.as_raw_handle() as *mut core::ffi::c_void,
                            );
                        }
                    }
                }
            }
        });
    });
}

/// Sends one request to the persistent multiplexed Java bridge worker without holding a global
/// lock across the network round-trip. Restarts the worker once if the process died.
fn bridge_call(cmd: &str, params: Value) -> Result<Value, String> {
    start_idle_monitor();
    touch_worker_activity();
    let slot = worker_slot();
    let mut last_error = String::new();
    for attempt in 0..2 {
        let worker = {
            let mut guard = slot
                .lock()
                .map_err(|_| "Java bridge lock poisoned".to_string())?;
            let needs_spawn = guard
                .as_ref()
                .map(|w| !w.alive.load(Ordering::SeqCst))
                .unwrap_or(true);
            if needs_spawn {
                *guard = Some(Arc::new(Worker::spawn()?));
            }
            Arc::clone(guard.as_ref().expect("worker was just ensured"))
        };
        match worker.call(cmd, params.clone()) {
            Ok(value) => {
                touch_worker_activity();
                return Ok(value);
            }
            Err(CallError::Command(message)) => {
                touch_worker_activity();
                return Err(message);
            }
            Err(CallError::Transport(message)) => {
                if let Ok(mut guard) = slot.lock() {
                    if guard.as_ref().is_some_and(|w| Arc::ptr_eq(w, &worker)) {
                        *guard = None;
                    }
                }
                last_error = message;
                touch_worker_activity();
                if attempt == 1 {
                    break;
                }
            }
        }
    }
    Err(last_error)
}

static LAST_GC_MS: AtomicU64 = AtomicU64::new(0);

/// Throttled background GC (at most once every 30s) so catalog & settings calls never stall.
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

// ---------------------------------------------------------------- public API

/// Lists the sources an extension jar provides (`keiyoushi.source.Generated.createSources()`).
pub fn list_sources(jar: &Path) -> Result<Vec<ApkSource>, String> {
    let jar = jar_path(jar)?;
    let value = bridge_call("list", json!({ "jar": jar }))?;
    trim_worker_heap();
    let items = value
        .as_array()
        .ok_or("bridge list did not return an array")?;
    let mut sources = Vec::new();
    for item in items {
        let index = item.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if name.is_empty() {
            continue;
        }
        sources.push(ApkSource {
            index,
            name,
            lang: item
                .get("lang")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            base_url: item
                .get("baseUrl")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            id: item.get("id").and_then(Value::as_i64).unwrap_or(0),
            configurable: item
                .get("configurable")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        });
    }
    Ok(sources)
}

pub fn search(jar: &Path, source_index: usize, query: &str) -> Result<Vec<SearchResult>, String> {
    let jar = jar_path(jar)?;
    let value = bridge_call(
        "search",
        json!({ "jar": jar, "index": source_index, "query": query }),
    )?;
    trim_worker_heap();
    parse_manga_list(&value, "search")
}

/// Popular manga page from the source (`CatalogueSource.getPopularManga(page)`).
pub fn popular(jar: &Path, source_index: usize, page: usize) -> Result<Vec<SearchResult>, String> {
    let jar = jar_path(jar)?;
    let value = bridge_call(
        "popular",
        json!({ "jar": jar, "index": source_index, "page": page.max(1) }),
    )?;
    trim_worker_heap();
    parse_manga_list(&value, "popular")
}

/// Latest updates page from the source (`CatalogueSource.getLatestUpdates(page)`).
pub fn latest(jar: &Path, source_index: usize, page: usize) -> Result<Vec<SearchResult>, String> {
    let jar = jar_path(jar)?;
    let value = bridge_call(
        "latest",
        json!({ "jar": jar, "index": source_index, "page": page.max(1) }),
    )?;
    trim_worker_heap();
    parse_manga_list(&value, "latest")
}

fn parse_manga_list(value: &Value, command: &str) -> Result<Vec<SearchResult>, String> {
    let items = value
        .as_array()
        .ok_or_else(|| format!("bridge {command} did not return an array"))?;
    let mut results = Vec::new();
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
                item.get("thumbnail")
                    .and_then(Value::as_str)
                    .unwrap_or(""),
            ),
        });
    }
    Ok(results)
}

pub fn chapters(
    jar: &Path,
    source_index: usize,
    manga_url: &str,
    title: &str,
) -> Result<ChaptersResult, String> {
    let jar = jar_path(jar)?;
    let value = bridge_call(
        "chapters",
        json!({ "jar": jar, "index": source_index, "url": manga_url, "title": title }),
    )?;
    trim_worker_heap();
    let value = &value;
    let manga_value = value.get("manga");
    let manga = MangaMeta {
        title: manga_value
            .and_then(|m| m.get("title"))
            .and_then(Value::as_str)
            .unwrap_or(title)
            .to_string(),
        author: manga_value
            .and_then(|m| m.get("author"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        artist: manga_value
            .and_then(|m| m.get("artist"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        description: manga_value
            .and_then(|m| m.get("description"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        thumbnail: normalize_cover_url(
            manga_value
                .and_then(|m| m.get("thumbnail"))
                .and_then(Value::as_str)
                .unwrap_or(""),
        ),
        status: manga_value
            .and_then(|m| m.get("status"))
            .and_then(Value::as_i64)
            .unwrap_or(0) as i32,
    };
    let mut chapters = Vec::new();
    if let Some(items) = value.get("chapters").and_then(Value::as_array) {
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
                .map(|value| {
                    if let Some(text) = value.as_str() {
                        text.to_string()
                    } else if value.is_null() {
                        String::new()
                    } else {
                        value.to_string()
                    }
                })
                .unwrap_or_default();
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
    jar: &Path,
    source_index: usize,
    chapter_url: &str,
    chapter_name: &str,
    chapter_memo: &str,
) -> Result<Vec<String>, String> {
    let jar = jar_path(jar)?;
    let value = bridge_call(
        "pages",
        json!({
            "jar": jar,
            "index": source_index,
            "url": chapter_url,
            "name": chapter_name,
            "memo": chapter_memo,
        }),
    )?;
    trim_worker_heap();
    let items = value
        .as_array()
        .ok_or("bridge pages did not return an array")?;
    Ok(items
        .iter()
        .filter_map(|item| item.as_str().map(str::to_string))
        .filter(|url| !url.is_empty())
        .collect())
}

/// Resolves protocol-relative cover URLs returned by some extensions/sites.
pub fn normalize_cover_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("//") {
        format!("https://{rest}")
    } else {
        trimmed.to_string()
    }
}

/// Extracts a missing manga cover from the source's detail page (og:image / cover selectors).
pub fn manga_cover(jar: &Path, source_index: usize, manga_url: &str) -> Result<String, String> {
    let jar = jar_path(jar)?;
    let value = bridge_call(
        "manga-cover",
        json!({ "jar": jar, "index": source_index, "url": manga_url }),
    )?;
    Ok(normalize_cover_url(
        value
            .get("thumbnail")
            .and_then(Value::as_str)
            .unwrap_or(""),
    ))
}

/// Fetches an arbitrary asset URL (cover thumbnails etc.) through the worker's shared OkHttp
/// client so extension/site cookies, User-Agent and Cloudflare challenges are handled.
pub fn fetch_url(url: &str) -> Result<Vec<u8>, String> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join("comichut");
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create temp dir: {e}"))?;
    let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
    let out = dir.join(format!("bridge-url-{}-{unique}.bin", std::process::id()));
    let result = bridge_call(
        "fetch-url",
        json!({
            "url": url,
            "outFile": out.to_string_lossy(),
        }),
    );
    match result {
        Ok(_) => {
            let bytes = std::fs::read(&out)
                .map_err(|e| format!("bridge did not write fetched asset: {e}"));
            let _ = std::fs::remove_file(&out);
            bytes
        }
        Err(error) => {
            let _ = std::fs::remove_file(&out);
            Err(error)
        }
    }
}

/// Downloads page `page_index` (0-based) of a chapter through the source's `imageRequest(page)`,
/// so mirror selection, Referer/User-Agent headers and cookies configured by the extension apply.
pub fn fetch_image(
    jar: &Path,
    source_index: usize,
    chapter_url: &str,
    chapter_name: &str,
    page_index: usize,
    chapter_memo: &str,
) -> Result<FetchedImage, String> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    struct HeavyPermit(&'static (Mutex<usize>, std::sync::Condvar));
    impl Drop for HeavyPermit {
        fn drop(&mut self) {
            let (lock, cvar) = self.0;
            let mut active = lock.lock().unwrap_or_else(|e| e.into_inner());
            *active = active.saturating_sub(1);
            cvar.notify_one();
        }
    }
    const MAX_HEAVY_CONCURRENT: usize = 3;
    static HEAVY_IMAGE_SEM: OnceLock<(Mutex<usize>, std::sync::Condvar)> = OnceLock::new();
    let jar = jar_path(jar)?;
    // Cap heavy SVG/slice descrambler extensions (e.g. Toonkotsu) to 3 concurrent pages:
    // fast parallel network + native decoding while keeping JVM heap safely under 512 MB.
    let _heavy_guard = if jar.to_ascii_lowercase().contains("toonkotsu") {
        let sem = HEAVY_IMAGE_SEM.get_or_init(|| (Mutex::new(0), std::sync::Condvar::new()));
        let (lock, cvar) = sem;
        let mut active = lock.lock().unwrap_or_else(|e| e.into_inner());
        while *active >= MAX_HEAVY_CONCURRENT {
            active = cvar.wait(active).unwrap_or_else(|e| e.into_inner());
        }
        *active += 1;
        Some(HeavyPermit(sem))
    } else {
        None
    };
    let dir = std::env::temp_dir().join("comichut");
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create temp dir: {e}"))?;
    let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
    let out = dir.join(format!("bridge-image-{}-{unique}.bin", std::process::id()));
    let result = bridge_call(
        "fetch-image",
        json!({
            "jar": jar,
            "index": source_index,
            "url": chapter_url,
            "name": chapter_name,
            "page": page_index,
            "outFile": out.to_string_lossy(),
            "memo": chapter_memo,
        }),
    );
    let value = match result {
        Ok(value) => value,
        Err(error) => {
            let _ = std::fs::remove_file(&out);
            return Err(error);
        }
    };
    let bytes =
        std::fs::read(&out).map_err(|e| format!("bridge did not write the page image: {e}"));
    let _ = std::fs::remove_file(&out);
    Ok(FetchedImage {
        bytes: bytes?,
        url: value
            .get("url")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        content_type: value
            .get("contentType")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
    })
}



// ---------------------------------------------------------------- source-list cache
// Listing the sources of an installed extension jar starts the JVM and loads every extension's
// classes. The result is cached per package/version so the source list (and language menu) is
// available immediately on later launches without starting Java at all; Java starts lazily only
// when an online operation (search, chapters, pages, downloads) actually needs the worker.

fn source_cache_dir() -> Option<PathBuf> {
    Some(crate::app_paths::data_dir()?.join("source_cache"))
}

fn cache_file_name(pkg: &str) -> String {
    let safe: String = pkg
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!("{safe}.tsv")
}

fn clean_cache_field(value: &str) -> String {
    value.replace(['\t', '\n', '\r'], " ")
}

/// Loads cached extension source lists: package -> (extension version_code, sources).
pub fn load_source_cache() -> HashMap<String, (i64, Vec<ApkSource>)> {
    let mut out = HashMap::new();
    let Some(dir) = source_cache_dir() else {
        return out;
    };
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("tsv") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let mut lines = text.lines();
        let Some(header) = lines.next() else {
            continue;
        };
        let meta: Vec<&str> = header.split('\t').collect();
        if meta.len() < 2 {
            continue;
        }
        let pkg = meta[0].to_string();
        let Ok(version_code) = meta[1].parse::<i64>() else {
            continue;
        };
        let mut sources = Vec::new();
        for line in lines {
            let parts: Vec<&str> = line.split('\t').collect();
            if parts.len() < 6 {
                continue;
            }
            let (Ok(index), Ok(id)) = (parts[1].parse::<usize>(), parts[5].parse::<i64>()) else {
                continue;
            };
            sources.push(ApkSource {
                index,
                name: parts[2].to_string(),
                lang: parts[3].to_string(),
                base_url: parts[4].to_string(),
                id,
                configurable: false,
            });
        }
        if !sources.is_empty() {
            out.insert(pkg, (version_code, sources));
        }
    }
    out
}

/// Saves/updates the cached source list of one installed extension.
pub fn save_source_cache_entry(pkg: &str, version_code: i64, sources: &[ApkSource]) {
    let Some(dir) = source_cache_dir() else {
        return;
    };
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let mut out = String::new();
    out.push_str(&format!("{}\t{}\n", clean_cache_field(pkg), version_code));
    for source in sources {
        out.push_str(&format!(
            "{}\t{}\t{}\t{}\t{}\t{}\n",
            clean_cache_field(pkg),
            source.index,
            clean_cache_field(&source.name),
            clean_cache_field(&source.lang),
            clean_cache_field(&source.base_url),
            source.id
        ));
    }
    let _ = std::fs::write(dir.join(cache_file_name(pkg)), out);
}

/// Removes the cached source list of an uninstalled extension.
pub fn remove_source_cache_entry(pkg: &str) {
    if let Some(dir) = source_cache_dir() {
        let _ = std::fs::remove_file(dir.join(cache_file_name(pkg)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn persistent_worker_reuses_the_jvm_and_restarts_after_a_crash() {
        let first = bridge_call("ping", json!({})).expect("first ping starts the Java worker");
        assert_eq!(first.get("pong").and_then(Value::as_bool), Some(true));

        // A second request must reuse the already running JVM (no JVM startup).
        let started = Instant::now();
        let second = bridge_call("ping", json!({})).expect("second ping reuses the Java worker");
        assert_eq!(second.get("pong").and_then(Value::as_bool), Some(true));
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "cached ping took too long: {:?}",
            started.elapsed()
        );

        // If the worker process dies, the next call must transparently start a new one.
        {
            let mut guard = worker_slot().lock().expect("worker slot lock");
            let worker = guard.as_mut().expect("worker is running after ping");
            let _ = worker.child.kill();
            let _ = worker.child.wait();
        }
        let revived = bridge_call("ping", json!({})).expect("worker is restarted after dying");
        assert_eq!(revived.get("pong").and_then(Value::as_bool), Some(true));
    }
}


// ---------------------------------------------------------------- extension preferences

pub(crate) fn parse_prefs_screen(value: &Value) -> SourcePreferencesScreen {
    let configurable = value
        .get("configurable")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let source_key = value
        .get("sourceKey")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let source_id = value.get("sourceId").and_then(Value::as_i64).unwrap_or(0);
    let source_name = value
        .get("sourceName")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let mut prefs = Vec::new();
    if let Some(items) = value.get("prefs").and_then(Value::as_array) {
        for item in items {
            let key = item
                .get("key")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if key.is_empty() {
                continue;
            }
            let kind = match item.get("type").and_then(Value::as_str).unwrap_or("") {
                "switch" => ExtensionPrefKind::Switch,
                "checkbox" => ExtensionPrefKind::CheckBox,
                "list" => ExtensionPrefKind::List,
                "multi_select" => ExtensionPrefKind::MultiSelect,
                "edit_text" => ExtensionPrefKind::EditText,
                _ => continue,
            };
            let title = item
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or(&key)
                .to_string();
            let summary = item
                .get("summary")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let enabled = item.get("enabled").and_then(Value::as_bool).unwrap_or(true);
            let entries = item
                .get("entries")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let entry_values = item
                .get("entryValues")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let val_node = item.get("value");
            let value = match kind {
                ExtensionPrefKind::Switch | ExtensionPrefKind::CheckBox => {
                    ExtensionPrefValue::Bool(val_node.and_then(Value::as_bool).unwrap_or(false))
                }
                ExtensionPrefKind::MultiSelect => {
                    let set = val_node
                        .and_then(Value::as_array)
                        .map(|a| {
                            a.iter()
                                .filter_map(Value::as_str)
                                .map(str::to_string)
                                .collect()
                        })
                        .unwrap_or_default();
                    ExtensionPrefValue::StringSet(set)
                }
                ExtensionPrefKind::List | ExtensionPrefKind::EditText => {
                    ExtensionPrefValue::String(
                        val_node
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                    )
                }
            };
            prefs.push(ExtensionPref {
                key,
                kind,
                title,
                summary,
                enabled,
                value,
                entries,
                entry_values,
            });
        }
    }
    SourcePreferencesScreen {
        configurable,
        source_key,
        source_id,
        source_name,
        prefs,
    }
}

pub fn get_preferences(jar: &Path, source_index: usize) -> Result<SourcePreferencesScreen, String> {
    let jar = jar_path(jar)?;
    let value = bridge_call("get-prefs", json!({ "jar": jar, "index": source_index }))?;
    Ok(parse_prefs_screen(&value))
}

pub fn set_preference(
    jar: &Path,
    source_index: usize,
    key: &str,
    kind: &ExtensionPrefKind,
    value: &ExtensionPrefValue,
) -> Result<SourcePreferencesScreen, String> {
    let jar = jar_path(jar)?;
    let val_json = match value {
        ExtensionPrefValue::Bool(b) => json!(b),
        ExtensionPrefValue::String(s) => json!(s),
        ExtensionPrefValue::StringSet(set) => json!(set),
    };
    let result = bridge_call(
        "set-pref",
        json!({
            "jar": jar,
            "index": source_index,
            "key": key,
            "type": kind.as_str(),
            "value": val_json,
        }),
    )?;
    Ok(parse_prefs_screen(&result))
}

pub fn export_source_preferences(jars: &[PathBuf]) -> Result<Vec<ExportedSourcePrefs>, String> {
    let jar_strs: Vec<String> = jars
        .iter()
        .filter(|p| p.is_file())
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    if jar_strs.is_empty() {
        return Ok(Vec::new());
    }
    let value = bridge_call("export-prefs", json!({ "jars": jar_strs }))?;
    let mut out = Vec::new();
    if let Some(arr) = value.as_array() {
        for item in arr {
            let source_key = item
                .get("sourceKey")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if source_key.is_empty() {
                continue;
            }
            let mut prefs = Vec::new();
            if let Some(p_arr) = item.get("prefs").and_then(Value::as_array) {
                for p in p_arr {
                    let key = p
                        .get("key")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let ty = p.get("type").and_then(Value::as_str).unwrap_or("");
                    let Some(v) = p.get("value") else { continue };
                    let val = match ty {
                        "bool" => ExportedPrefValue::Bool(v.as_bool().unwrap_or(false)),
                        "int" => ExportedPrefValue::Int(v.as_i64().unwrap_or(0) as i32),
                        "long" => ExportedPrefValue::Long(v.as_i64().unwrap_or(0)),
                        "float" => ExportedPrefValue::Float(v.as_f64().unwrap_or(0.0) as f32),
                        "string" => ExportedPrefValue::String(v.as_str().unwrap_or("").to_string()),
                        "string_set" => ExportedPrefValue::StringSet(
                            v.as_array()
                                .map(|a| {
                                    a.iter()
                                        .filter_map(Value::as_str)
                                        .map(str::to_string)
                                        .collect()
                                })
                                .unwrap_or_default(),
                        ),
                        _ => continue,
                    };
                    if !key.is_empty() {
                        prefs.push(ExportedPref { key, value: val });
                    }
                }
            }
            if !prefs.is_empty() {
                out.push(ExportedSourcePrefs { source_key, prefs });
            }
        }
    }
    Ok(out)
}

pub fn import_source_preferences(entries: &[ExportedSourcePrefs]) -> Result<(usize, usize), String> {
    if entries.is_empty() {
        return Ok((0, 0));
    }
    let payload: Vec<Value> = entries
        .iter()
        .map(|entry| {
            let prefs: Vec<Value> = entry
                .prefs
                .iter()
                .map(|p| {
                    let (ty, val) = match &p.value {
                        ExportedPrefValue::Bool(b) => ("bool", json!(b)),
                        ExportedPrefValue::Int(i) => ("int", json!(i)),
                        ExportedPrefValue::Long(l) => ("long", json!(l)),
                        ExportedPrefValue::Float(f) => ("float", json!(f)),
                        ExportedPrefValue::String(s) => ("string", json!(s)),
                        ExportedPrefValue::StringSet(set) => ("string_set", json!(set)),
                    };
                    json!({ "key": p.key, "type": ty, "value": val })
                })
                .collect();
            json!({ "sourceKey": entry.source_key, "prefs": prefs })
        })
        .collect();
    let value = bridge_call("import-prefs", json!({ "entries": payload }))?;
    let sources = value.get("sources").and_then(Value::as_u64).unwrap_or(0) as usize;
    let prefs = value.get("prefs").and_then(Value::as_u64).unwrap_or(0) as usize;
    Ok((sources, prefs))
}

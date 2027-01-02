//! Embedded libmpv video player using runtime `dlopen` + `MPV_RENDER_API_TYPE_SW` ("sw")
//! rendering directly into a double-buffered RGBA frame for egui textures (works on Wayland,
//! Hyprland, X11, NVIDIA, AMD, and Intel with zero OpenGL context conflicts).
//! Falls back cleanly to external `mpv` / `vlc` if `libmpv.so` is unavailable.

use crate::anime::AnimeStream;
use eframe::egui;
use std::ffi::{c_char, c_double, c_int, c_void, CStr, CString};
use std::path::PathBuf;
use std::process::Command;
use std::ptr;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

// ---------------------------------------------------------------- Dynamic library FFI (Linux / macOS / Windows)

#[cfg(unix)]
extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn setlocale(category: c_int, locale: *const c_char) -> *const c_char;
}

#[cfg(windows)]
extern "system" {
    fn LoadLibraryA(lp_lib_file_name: *const c_char) -> *mut c_void;
    fn GetProcAddress(h_module: *mut c_void, lp_proc_name: *const c_char) -> *mut c_void;
}

#[cfg(windows)]
extern "C" {
    fn setlocale(category: c_int, locale: *const c_char) -> *const c_char;
}

#[cfg(unix)]
const RTLD_LAZY: c_int = 1;
#[cfg(any(target_os = "macos", windows))]
const LC_NUMERIC: c_int = 4;
#[cfg(all(unix, not(target_os = "macos")))]
const LC_NUMERIC: c_int = 1;

// ---------------------------------------------------------------- libmpv C types & constants

#[repr(C)]
struct MpvHandle {
    _private: [u8; 0],
}

#[repr(C)]
struct MpvRenderContext {
    _private: [u8; 0],
}

#[repr(C)]
struct MpvRenderParam {
    param_type: c_int,
    data: *mut c_void,
}

#[repr(C)]
struct MpvEvent {
    event_id: c_int,
    error: c_int,
    reply_userdata: u64,
    data: *mut c_void,
}

#[repr(C)]
struct MpvEventEndFile {
    reason: c_int,
    error: c_int,
    playlist_entry_id: i64,
    playlist_insert_id: i64,
    playlist_insert_num_entries: c_int,
}

const MPV_EVENT_NONE: c_int = 0;
const MPV_EVENT_END_FILE: c_int = 7;
const MPV_EVENT_FILE_LOADED: c_int = 8;
const MPV_END_FILE_REASON_ERROR: c_int = 4;

const MPV_FORMAT_FLAG: c_int = 3;
const MPV_FORMAT_DOUBLE: c_int = 5;

const MPV_RENDER_PARAM_INVALID: c_int = 0;
const MPV_RENDER_PARAM_API_TYPE: c_int = 1;
const MPV_RENDER_PARAM_SW_SIZE: c_int = 17;
const MPV_RENDER_PARAM_SW_FORMAT: c_int = 18;
const MPV_RENDER_PARAM_SW_STRIDE: c_int = 19;
const MPV_RENDER_PARAM_SW_POINTER: c_int = 20;

const MPV_RENDER_UPDATE_FRAME: u64 = 1;

type FnMpvCreate = unsafe extern "C" fn() -> *mut MpvHandle;
type FnMpvInitialize = unsafe extern "C" fn(*mut MpvHandle) -> c_int;
type FnMpvTerminateDestroy = unsafe extern "C" fn(*mut MpvHandle);
type FnMpvSetOptionString =
    unsafe extern "C" fn(*mut MpvHandle, *const c_char, *const c_char) -> c_int;
type FnMpvSetPropertyString =
    unsafe extern "C" fn(*mut MpvHandle, *const c_char, *const c_char) -> c_int;
type FnMpvCommand = unsafe extern "C" fn(*mut MpvHandle, *const *const c_char) -> c_int;
type FnMpvSetProperty =
    unsafe extern "C" fn(*mut MpvHandle, *const c_char, c_int, *mut c_void) -> c_int;
type FnMpvGetProperty =
    unsafe extern "C" fn(*mut MpvHandle, *const c_char, c_int, *mut c_void) -> c_int;
type FnMpvWaitEvent = unsafe extern "C" fn(*mut MpvHandle, c_double) -> *mut MpvEvent;
type FnMpvErrorString = unsafe extern "C" fn(c_int) -> *const c_char;
type FnMpvRenderContextCreate = unsafe extern "C" fn(
    *mut *mut MpvRenderContext,
    *mut MpvHandle,
    *mut MpvRenderParam,
) -> c_int;
type FnMpvRenderContextUpdate = unsafe extern "C" fn(*mut MpvRenderContext) -> u64;
type FnMpvRenderContextRender =
    unsafe extern "C" fn(*mut MpvRenderContext, *mut MpvRenderParam) -> c_int;
type FnMpvRenderContextFree = unsafe extern "C" fn(*mut MpvRenderContext);

#[derive(Clone, Copy)]
struct MpvApi {
    _lib: *mut c_void,
    create: FnMpvCreate,
    initialize: FnMpvInitialize,
    terminate_destroy: FnMpvTerminateDestroy,
    set_option_string: FnMpvSetOptionString,
    set_property_string: FnMpvSetPropertyString,
    command: FnMpvCommand,
    set_property: FnMpvSetProperty,
    get_property: FnMpvGetProperty,
    wait_event: FnMpvWaitEvent,
    error_string: FnMpvErrorString,
    render_create: FnMpvRenderContextCreate,
    render_update: FnMpvRenderContextUpdate,
    render_render: FnMpvRenderContextRender,
    render_free: FnMpvRenderContextFree,
}

unsafe impl Send for MpvApi {}
unsafe impl Sync for MpvApi {}

// Intentionally never dlclose() libmpv.so: libmpv/FFmpeg/libass/PipeWire keep global TLS & thread state.
static MPV_API_CACHE: OnceLock<Result<MpvApi, String>> = OnceLock::new();

fn candidate_libmpv_paths() -> Vec<String> {
    let mut paths = Vec::new();
    #[cfg(target_os = "macos")]
    {
        for sys in [
            "/opt/homebrew/lib/libmpv.2.dylib",
            "/opt/homebrew/lib/libmpv.dylib",
            "/usr/local/lib/libmpv.2.dylib",
            "/usr/local/lib/libmpv.dylib",
            "libmpv.2.dylib",
            "libmpv.dylib",
        ] {
            paths.push(sys.to_string());
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                for rel in [
                    "../Frameworks/libmpv.2.dylib",
                    "../Frameworks/libmpv.dylib",
                    "libmpv.2.dylib",
                    "libmpv.dylib",
                ] {
                    let p = dir.join(rel);
                    if p.is_file() {
                        paths.push(p.to_string_lossy().into_owned());
                    }
                }
            }
        }
    }
    #[cfg(windows)]
    {
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                for rel in ["libmpv-2.dll", "mpv-2.dll", "libmpv.dll", "mpv-1.dll"] {
                    let p = dir.join(rel);
                    if p.is_file() {
                        paths.push(p.to_string_lossy().into_owned());
                    }
                }
            }
        }
        for sys in ["libmpv-2.dll", "mpv-2.dll", "libmpv.dll", "mpv-1.dll"] {
            paths.push(sys.to_string());
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        // Prefer the host system's libmpv first so it matches the host's FFmpeg/PipeWire/ALSA ABI cleanly.
        for sys in [
            "libmpv.so.2",
            "/usr/lib/libmpv.so.2",
            "/usr/lib/x86_64-linux-gnu/libmpv.so.2",
            "/usr/lib64/libmpv.so.2",
            "libmpv.so.1",
            "libmpv.so",
        ] {
            paths.push(sys.to_string());
        }
        // Fall back to AppImage-bundled libmpv if host does not have libmpv installed.
        if let Ok(appdir) = std::env::var("APPDIR") {
            let base = PathBuf::from(&appdir);
            for rel in [
                "usr/lib/mpv/libmpv.so.2",
                "usr/lib/mpv/libmpv.so.1",
                "usr/lib/mpv/libmpv.so",
                "usr/lib/libmpv.so.2",
                "usr/lib/libmpv.so.1",
            ] {
                let p = base.join(rel);
                if p.is_file() {
                    paths.push(p.to_string_lossy().into_owned());
                }
            }
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                for rel in ["../lib/mpv/libmpv.so.2", "../lib/libmpv.so.2", "libmpv.so.2"] {
                    let p = dir.join(rel);
                    if p.is_file() {
                        paths.push(p.to_string_lossy().into_owned());
                    }
                }
            }
        }
    }
    paths
}

unsafe fn load_sym<T>(lib: *mut c_void, name: &str) -> Result<T, String> {
    let c = CString::new(name).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    let ptr = dlsym(lib, c.as_ptr());
    #[cfg(windows)]
    let ptr = GetProcAddress(lib, c.as_ptr());
    if ptr.is_null() {
        return Err(format!("missing libmpv symbol: {name}"));
    }
    Ok(std::mem::transmute_copy(&ptr))
}

fn load_mpv_api() -> Result<MpvApi, String> {
    MPV_API_CACHE.get_or_init(load_mpv_api_inner).clone()
}

fn load_mpv_api_inner() -> Result<MpvApi, String> {
    unsafe {
        // libmpv strictly requires LC_NUMERIC="C" before mpv_create()
        let c_loc = CString::new("C").unwrap();
        setlocale(LC_NUMERIC, c_loc.as_ptr());

        let mut handle: *mut c_void = ptr::null_mut();
        for cand in candidate_libmpv_paths() {
            if let Ok(c) = CString::new(cand.as_str()) {
                #[cfg(unix)]
                let h = dlopen(c.as_ptr(), RTLD_LAZY);
                #[cfg(windows)]
                let h = LoadLibraryA(c.as_ptr());
                if !h.is_null() {
                    handle = h;
                    break;
                }
            }
        }
        if handle.is_null() {
            #[cfg(windows)]
            return Err(
                "libmpv-2.dll / mpv-2.dll not found. Place mpv-2.dll beside comichut.exe or enable External Player in Settings."
                    .to_string(),
            );
            #[cfg(target_os = "macos")]
            return Err(
                "libmpv.2.dylib not found. Install mpv via Homebrew (`brew install mpv`) or enable External Player in Settings."
                    .to_string(),
            );
            #[cfg(all(unix, not(target_os = "macos")))]
            return Err(
                "libmpv.so.2 not found. Install mpv (e.g. `sudo pacman -S mpv`) or rebuild the AppImage with mpv installed."
                    .to_string(),
            );
        }
        Ok(MpvApi {
            _lib: handle,
            create: load_sym(handle, "mpv_create")?,
            initialize: load_sym(handle, "mpv_initialize")?,
            terminate_destroy: load_sym(handle, "mpv_terminate_destroy")?,
            set_option_string: load_sym(handle, "mpv_set_option_string")?,
            set_property_string: load_sym(handle, "mpv_set_property_string")?,
            command: load_sym(handle, "mpv_command")?,
            set_property: load_sym(handle, "mpv_set_property")?,
            get_property: load_sym(handle, "mpv_get_property")?,
            wait_event: load_sym(handle, "mpv_wait_event")?,
            error_string: load_sym(handle, "mpv_error_string")?,
            render_create: load_sym(handle, "mpv_render_context_create")?,
            render_update: load_sym(handle, "mpv_render_context_update")?,
            render_render: load_sym(handle, "mpv_render_context_render")?,
            render_free: load_sym(handle, "mpv_render_context_free")?,
        })
    }
}

// ---------------------------------------------------------------- Public Player State & Controller

#[derive(Debug, Clone, Default)]
pub struct PlayerSnapshot {
    pub position: f64,
    pub duration: f64,
    /// Absolute timestamp buffered ahead to (`demuxer-cache-time`).
    pub cache_time: f64,
    /// Seconds of media currently buffered ahead (`demuxer-cache-duration`).
    pub cache_duration: f64,
    pub paused: bool,
    pub buffering: bool,
    pub eof_reached: bool,
    pub volume: f64,
    pub muted: bool,
    pub speed: f64,
    pub sub_visible: bool,
    pub error: Option<String>,
}

pub struct VideoFrame {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
    pub seq: u64,
}

fn download_subtitle_to_local(url: &str, referer: &str) -> Option<String> {
    let trimmed = url.trim();
    if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
        let clean = trimmed.strip_prefix("file://").unwrap_or(trimmed);
        return (!clean.is_empty()).then(|| clean.to_string());
    }
    let ext = trimmed
        .split('?')
        .next()
        .and_then(|u| u.rsplit('.').next())
        .map(|e| e.to_ascii_lowercase())
        .filter(|e| matches!(e.as_str(), "vtt" | "srt" | "ass" | "ssa" | "sub"))
        .unwrap_or_else(|| "vtt".to_string());
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    use std::io::Read;
    let mut h = DefaultHasher::new();
    trimmed.hash(&mut h);
    let dir = std::env::temp_dir().join("comichut_subs");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join(format!("sub_{:016x}.{ext}", h.finish()));
    if path.exists() && std::fs::metadata(&path).map(|m| m.len() > 16).unwrap_or(false) {
        return Some(path.to_string_lossy().into_owned());
    }
    let mut req = ureq::get(trimmed)
        .timeout(Duration::from_secs(12))
        .set("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36");
    if !referer.is_empty() {
        req = req.set("Referer", referer);
    }
    if let Ok(resp) = req.call() {
        let mut bytes = Vec::new();
        if resp.into_reader().take(8 * 1024 * 1024).read_to_end(&mut bytes).is_ok()
            && !bytes.is_empty()
        {
            if std::fs::write(&path, &bytes).is_ok() {
                return Some(path.to_string_lossy().into_owned());
            }
        }
    }
    None
}

enum PlayerCmd {
    Load {
        stream: AnimeStream,
        start_secs: f64,
    },
    SetPaused(bool),
    TogglePause,
    SeekAbs(f64),
    SeekRel(f64),
    SetVolume(f64),
    ToggleMute,
    SetSpeed(f64),
    ToggleSubtitles,
    AddSubtitle(String),
    AttachLocalSubtitle(String),
    Resize(usize, usize),
    SetHwdec(bool),
    SetLowSpec(bool),
    Stop,
    Shutdown,
}

pub struct EmbeddedMpvPlayer {
    cmd_tx: std::sync::mpsc::Sender<PlayerCmd>,
    snapshot: Arc<Mutex<PlayerSnapshot>>,
    frame: Arc<Mutex<Option<VideoFrame>>>,
    recycle: Arc<Mutex<Option<Vec<u8>>>>,
}

impl EmbeddedMpvPlayer {
    pub fn start(ctx: egui::Context) -> Result<Self, String> {
        {
            let api = load_mpv_api()?;
            let (cmd_tx, cmd_rx) = std::sync::mpsc::channel::<PlayerCmd>();
            let cmd_tx_bg = cmd_tx.clone();
            let snapshot = Arc::new(Mutex::new(PlayerSnapshot {
                volume: 100.0,
                speed: 1.0,
                sub_visible: true,
                ..Default::default()
            }));
            let frame: Arc<Mutex<Option<VideoFrame>>> = Arc::new(Mutex::new(None));
            let recycle: Arc<Mutex<Option<Vec<u8>>>> = Arc::new(Mutex::new(None));
            let snap_bg = Arc::clone(&snapshot);
            let frame_bg = Arc::clone(&frame);
            let recycle_bg = Arc::clone(&recycle);

            let (init_tx, init_rx) = std::sync::mpsc::sync_channel::<Result<(), String>>(1);

            thread::spawn(move || {
                unsafe {
                    let c_loc = CString::new("C").unwrap();
                    setlocale(LC_NUMERIC, c_loc.as_ptr());

                    let mpv = (api.create)();
                    if mpv.is_null() {
                        let _ = init_tx.send(Err("mpv_create() returned null".to_string()));
                        return;
                    }
                    let set_opt = |k: &str, v: &str| {
                        if let (Ok(ck), Ok(cv)) = (CString::new(k), CString::new(v)) {
                            (api.set_option_string)(mpv, ck.as_ptr(), cv.as_ptr());
                        }
                    };
                    let set_prop_str = |k: &str, v: &str| {
                        if let (Ok(ck), Ok(cv)) = (CString::new(k), CString::new(v)) {
                            (api.set_property_string)(mpv, ck.as_ptr(), cv.as_ptr());
                        }
                    };

                    // Software render context tuned for low CPU & bounded RAM:
                    set_opt("vo", "libmpv");
                    set_opt("hwdec", "auto-copy");
                    set_opt("gpu-hwdec-interop", "no");
                    set_opt("sws-scaler", "fast-bilinear");
                    set_opt("vd-lavc-threads", "4");
                    set_opt("hls-bitrate", "max");
                    set_opt("keep-open", "yes");
                    set_opt("ytdl", "no");
                    set_opt("audio-display", "no");
                    set_opt("osc", "no");
                    set_opt("osd-level", "0");
                    set_opt("sub-auto", "no");

                    // Smooth HLS/HTTP streaming with persistent connections, 2-min readahead & auto-reconnect:
                    set_opt("vd-lavc-framedrop", "nonref");
                    set_opt("cache", "yes");
                    set_opt("cache-secs", "120");
                    set_opt("demuxer-readahead-secs", "60");
                    set_opt("demuxer-max-bytes", "64MiB");
                    set_opt("demuxer-max-back-bytes", "12MiB");
                    set_opt("cache-pause", "yes");
                    set_opt("cache-pause-initial", "yes");
                    set_opt("cache-pause-wait", "1");
                    set_opt("demuxer-donate-buffer", "yes");
                    set_opt("sub-auto", "no");
                    set_opt("sub-file-paths", "");
                    set_opt("sub-create-cc-track", "no");
                    set_opt("sub-font-provider", "auto");
                    set_opt("sub-ass-force-margins", "no");
                    // Keep SW subtitle compositing & scaling lightweight so subtitles don't drop FPS
                    set_opt("sws-scaler", "fast-bilinear");
                    set_opt("sws-fast", "yes");
                    set_opt("sub-blur", "0");
                    set_opt("sub-shadow-offset", "0");
                    set_opt("sub-use-margins", "no");
                    set_opt("demuxer-seekable-cache", "yes");
                    set_opt("demuxer-lavf-o", "http_persistent=1,http_multiple=1");
                    set_opt(
                        "stream-lavf-o",
                        "reconnect=1,reconnect_streamed=1,reconnect_on_network_error=1,reconnect_on_http_error=4xx,5xx,reconnect_delay_max=5,multiple_requests=1,rw_timeout=15000000",
                    );
                    set_opt("tls-verify", "no");
                    set_opt("network-timeout", "25");
                    set_opt(
                        "user-agent",
                        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36",
                    );

                    let init_rc = (api.initialize)(mpv);
                    if init_rc < 0 {
                        (api.terminate_destroy)(mpv);
                        let _ = init_tx.send(Err(format!("mpv_initialize failed (code {init_rc})")));
                        return;
                    }

                    let api_type_sw = CString::new("sw").unwrap();
                    let mut params = [
                        MpvRenderParam {
                            param_type: MPV_RENDER_PARAM_API_TYPE,
                            data: api_type_sw.as_ptr() as *mut c_void,
                        },
                        MpvRenderParam {
                            param_type: MPV_RENDER_PARAM_INVALID,
                            data: ptr::null_mut(),
                        },
                    ];
                    let mut rctx: *mut MpvRenderContext = ptr::null_mut();
                    let r_rc = (api.render_create)(&mut rctx, mpv, params.as_mut_ptr());
                    if r_rc < 0 || rctx.is_null() {
                        (api.terminate_destroy)(mpv);
                        let _ = init_tx.send(Err(format!(
                            "mpv_render_context_create(sw) failed (code {r_rc})"
                        )));
                        return;
                    }
                    let _ = init_tx.send(Ok(()));

                    let fmt_rgba = CString::new("rgba").unwrap();
                    // Default to 960x540 (1.97 MiB/frame, ~45% less CPU/RAM than 1280x720)
                    let mut target_w: usize = 1280;
                    let mut target_h: usize = 720;
                    let mut low_spec_cap: bool = false;
                    let mut pixel_buf: Vec<u8> = vec![0u8; target_w * target_h * 4];
                    let mut seq: u64 = 0;
                    let mut last_poll = Instant::now();
                    let mut is_paused = true;
                    let mut awaiting_first_frame = false;
                    let mut user_paused_during_load = false;
                    let mut sub_grace_until: Option<Instant> = None;
                    let mut pending_audio: Option<String> = None;
                    let mut pending_sub: Option<String> = None;
                    let mut file_loaded: bool = false;
                    let mut current_referer = String::new();

                    let get_double = |name: &str| -> Option<f64> {
                        let c = CString::new(name).ok()?;
                        let mut val: c_double = 0.0;
                        let rc = (api.get_property)(
                            mpv,
                            c.as_ptr(),
                            MPV_FORMAT_DOUBLE,
                            &mut val as *mut c_double as *mut c_void,
                        );
                        (rc >= 0 && val.is_finite()).then_some(val)
                    };
                    let get_flag = |name: &str| -> Option<bool> {
                        let c = CString::new(name).ok()?;
                        let mut val: c_int = 0;
                        let rc = (api.get_property)(
                            mpv,
                            c.as_ptr(),
                            MPV_FORMAT_FLAG,
                            &mut val as *mut c_int as *mut c_void,
                        );
                        (rc >= 0).then_some(val != 0)
                    };
                    let set_double = |name: &str, mut val: f64| {
                        if let Ok(c) = CString::new(name) {
                            (api.set_property)(
                                mpv,
                                c.as_ptr(),
                                MPV_FORMAT_DOUBLE,
                                &mut val as *mut c_double as *mut c_void,
                            );
                        }
                    };
                    let set_flag = |name: &str, v: bool| {
                        if let Ok(c) = CString::new(name) {
                            let mut val: c_int = if v { 1 } else { 0 };
                            (api.set_property)(
                                mpv,
                                c.as_ptr(),
                                MPV_FORMAT_FLAG,
                                &mut val as *mut c_int as *mut c_void,
                            );
                        }
                    };
                    let run_cmd = |args: &[&str]| {
                        let cstrs: Vec<CString> = args
                            .iter()
                            .filter_map(|s| CString::new(*s).ok())
                            .collect();
                        let mut ptrs: Vec<*const c_char> =
                            cstrs.iter().map(|c| c.as_ptr()).collect();
                        ptrs.push(ptr::null());
                        (api.command)(mpv, ptrs.as_ptr());
                    };

                    loop {
                        let iter_start = Instant::now();
                        let mut quit = false;
                        let mut force_poll = false;
                        while let Ok(cmd) = cmd_rx.try_recv() {
                            force_poll = true;
                            match cmd {
                                PlayerCmd::Load { stream, start_secs } => {
                                    if let Ok(mut s) = snap_bg.lock() {
                                        s.error = None;
                                        s.eof_reached = false;
                                        s.buffering = true;
                                        s.cache_time = 0.0;
                                        s.cache_duration = 0.0;
                                    }
                                    current_referer = stream.referer.clone();
                                    set_prop_str("referrer", &stream.referer);
                                    if let Some(ref ua) = stream.user_agent {
                                        if !ua.trim().is_empty() {
                                            set_prop_str("user-agent", ua.trim());
                                        }
                                    } else {
                                        set_prop_str("user-agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36");
                                    }
                                    let mut hdrs: Vec<String> = Vec::new();
                                    if !stream.origin.is_empty() {
                                        hdrs.push(format!("Origin: {}", stream.origin));
                                    }
                                    if let Some(ref ck) = stream.cookie {
                                        if !ck.trim().is_empty() {
                                            hdrs.push(format!("Cookie: {}", ck.trim()));
                                        }
                                    }
                                    set_prop_str("http-header-fields", &hdrs.join(","));
                                    if start_secs > 2.0 {
                                        set_prop_str("start", &format!("{start_secs:.1}"));
                                    } else {
                                        set_prop_str("start", "0");
                                    }
                                    file_loaded = false;
                                    pending_audio = stream.audio_url.filter(|s| !s.is_empty());
                                    pending_sub = stream.subtitle_url.filter(|s| !s.is_empty());
                                    // Keep paused until the first decoded video frame is rendered so audio never starts before video!
                                    awaiting_first_frame = true;
                                    user_paused_during_load = false;
                                    set_flag("pause", true);
                                    is_paused = true;
                                    run_cmd(&["loadfile", &stream.url, "replace"]);
                                }
                                PlayerCmd::SetPaused(p) => {
                                    if awaiting_first_frame {
                                        user_paused_during_load = p;
                                    }
                                    set_flag("pause", p);
                                    is_paused = p;
                                }
                                PlayerCmd::TogglePause => {
                                    let cur = get_flag("pause").unwrap_or(false);
                                    if awaiting_first_frame {
                                        user_paused_during_load = !cur;
                                    }
                                    set_flag("pause", !cur);
                                    is_paused = !cur;
                                }
                                PlayerCmd::SeekAbs(s) => {
                                    let target = format!("{:.2}", s.max(0.0));
                                    run_cmd(&["seek", &target, "absolute"]);
                                }
                                PlayerCmd::SeekRel(d) => {
                                    let delta = format!("{d:.2}");
                                    run_cmd(&["seek", &delta, "relative"]);
                                }
                                PlayerCmd::SetVolume(v) => {
                                    set_double("volume", v.clamp(0.0, 130.0));
                                }
                                PlayerCmd::ToggleMute => {
                                    let cur = get_flag("mute").unwrap_or(false);
                                    set_flag("mute", !cur);
                                }
                                PlayerCmd::SetSpeed(sp) => {
                                    set_double("speed", sp.clamp(0.25, 3.0));
                                }
                                PlayerCmd::ToggleSubtitles => {
                                    let cur = get_flag("sub-visibility").unwrap_or(true);
                                    set_flag("sub-visibility", !cur);
                                }
                                PlayerCmd::AddSubtitle(url) => {
                                    let trimmed = url.trim().trim_matches('"').trim_matches('\'').to_string();
                                    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
                                        // Download remote subtitle to /tmp off-thread so libmpv never opens a
                                        // second network demuxer or triggers cache-pause buffering on subtitle cues.
                                        let tx_sub = cmd_tx_bg.clone();
                                        let ref_sub = current_referer.clone();
                                        thread::spawn(move || {
                                            if let Some(local_path) = download_subtitle_to_local(&trimmed, &ref_sub) {
                                                let _ = tx_sub.send(PlayerCmd::AttachLocalSubtitle(local_path));
                                            }
                                        });
                                    } else {
                                        let clean = resolve_local_sub_path(&trimmed);
                                        if !clean.is_empty() {
                                            if file_loaded {
                                                sub_grace_until = Some(Instant::now() + Duration::from_millis(1500));
                                                run_cmd(&["sub-add", &clean, "select"]);
                                                set_flag("sub-visibility", true);
                                                force_poll = true;
                                            } else {
                                                pending_sub = Some(clean);
                                            }
                                        }
                                    }
                                }
                                PlayerCmd::AttachLocalSubtitle(local_path) => {
                                    let clean = resolve_local_sub_path(&local_path);
                                    if !clean.is_empty() {
                                        if file_loaded {
                                            sub_grace_until = Some(Instant::now() + Duration::from_millis(1500));
                                            run_cmd(&["sub-add", &clean, "select"]);
                                            set_flag("sub-visibility", true);
                                            force_poll = true;
                                        } else {
                                            pending_sub = Some(clean);
                                        }
                                    }
                                }
                                PlayerCmd::Resize(w, h) => {
                                    // Cap to 720p in Low-Spec Mode, otherwise up to native 1080p
                                    let max_w = if low_spec_cap { 1280 } else { 1920 };
                                    let max_h = if low_spec_cap { 720 } else { 1080 };
                                    let nw = (w.clamp(480, max_w)) & !1;
                                    let nh = (h.clamp(270, max_h)) & !1;
                                    if nw >= 320 && nh >= 180 && (nw != target_w || nh != target_h)
                                    {
                                        target_w = nw;
                                        target_h = nh;
                                        pixel_buf.resize(target_w * target_h * 4, 0);
                                    }
                                }
                                PlayerCmd::SetHwdec(enabled) => {
                                    set_opt("hwdec", if enabled { "auto-copy" } else { "no" });
                                }
                                PlayerCmd::SetLowSpec(enabled) => {
                                    low_spec_cap = enabled;
                                    if enabled && (target_w > 1280 || target_h > 720) {
                                        target_w = target_w.min(1280) & !1;
                                        target_h = target_h.min(720) & !1;
                                        pixel_buf.resize(target_w * target_h * 4, 0);
                                    }
                                }
                                PlayerCmd::Stop => {
                                    awaiting_first_frame = false;
                                    user_paused_during_load = false;
                                    pending_audio = None;
                                    pending_sub = None;
                                    run_cmd(&["stop"]);
                                    is_paused = true;
                                }
                                PlayerCmd::Shutdown => {
                                    quit = true;
                                    break;
                                }
                            }
                        }
                        if quit {
                            break;
                        }

                        // Drain libmpv event queue
                        loop {
                            let ev = (api.wait_event)(mpv, 0.0);
                            if ev.is_null() {
                                break;
                            }
                            let ev_id = (*ev).event_id;
                            if ev_id == MPV_EVENT_NONE {
                                break;
                            }
                            if ev_id == MPV_EVENT_FILE_LOADED {
                                file_loaded = true;
                                if let Some(audio) = pending_audio.take() {
                                    run_cmd(&["audio-add", &audio, "select"]);
                                }
                                if let Some(sub) = pending_sub.take() {
                                    if sub.starts_with("http://") || sub.starts_with("https://") {
                                        let tx_sub = cmd_tx_bg.clone();
                                        let ref_sub = current_referer.clone();
                                        thread::spawn(move || {
                                            if let Some(local_path) = download_subtitle_to_local(&sub, &ref_sub) {
                                                let _ = tx_sub.send(PlayerCmd::AttachLocalSubtitle(local_path));
                                            }
                                        });
                                    } else {
                                        let clean = resolve_local_sub_path(&sub);
                                        run_cmd(&["sub-add", &clean, "select"]);
                                        set_flag("sub-visibility", true);
                                    }
                                }
                                force_poll = true;
                            } else if ev_id == MPV_EVENT_END_FILE && !(*ev).data.is_null() {
                                let ef = &*((*ev).data as *const MpvEventEndFile);
                                if ef.reason == MPV_END_FILE_REASON_ERROR {
                                    let err_c = (api.error_string)(ef.error);
                                    let err_msg = if !err_c.is_null() {
                                        CStr::from_ptr(err_c).to_string_lossy().into_owned()
                                    } else {
                                        format!("playback error ({})", ef.error)
                                    };
                                    if let Ok(mut s) = snap_bg.lock() {
                                        s.error =
                                            Some(format!("Stream playback failed: {err_msg}"));
                                        s.buffering = false;
                                    }
                                    ctx.request_repaint();
                                }
                            }
                        }

                        // Render next video frame if libmpv has one ready (zero per-frame heap allocs via double-buffer swap)
                        let flags = (api.render_update)(rctx);
                        if (flags & MPV_RENDER_UPDATE_FRAME) != 0 {
                            let need = target_w * target_h * 4;
                            if pixel_buf.len() != need {
                                pixel_buf.resize(need, 0);
                            }
                            let mut size: [c_int; 2] = [target_w as c_int, target_h as c_int];
                            let mut stride: usize = target_w * 4;
                            let mut rparams = [
                                MpvRenderParam {
                                    param_type: MPV_RENDER_PARAM_SW_SIZE,
                                    data: size.as_mut_ptr() as *mut c_void,
                                },
                                MpvRenderParam {
                                    param_type: MPV_RENDER_PARAM_SW_FORMAT,
                                    data: fmt_rgba.as_ptr() as *mut c_void,
                                },
                                MpvRenderParam {
                                    param_type: MPV_RENDER_PARAM_SW_STRIDE,
                                    data: &mut stride as *mut usize as *mut c_void,
                                },
                                MpvRenderParam {
                                    param_type: MPV_RENDER_PARAM_SW_POINTER,
                                    data: pixel_buf.as_mut_ptr() as *mut c_void,
                                },
                                MpvRenderParam {
                                    param_type: MPV_RENDER_PARAM_INVALID,
                                    data: ptr::null_mut(),
                                },
                            ];
                            let rc = (api.render_render)(rctx, rparams.as_mut_ptr());
                            if rc >= 0 {
                                seq += 1;
                                if awaiting_first_frame {
                                    awaiting_first_frame = false;
                                    if !user_paused_during_load {
                                        set_flag("pause", false);
                                        is_paused = false;
                                    }
                                    if let Ok(mut s) = snap_bg.lock() {
                                        s.buffering = false;
                                        s.paused = is_paused;
                                    }
                                }
                                // Swap out our rendered buffer and pull back a recycled buffer (zero alloc once warmed up)
                                let mut next_buf = recycle_bg
                                    .lock()
                                    .ok()
                                    .and_then(|mut r| r.take())
                                    .unwrap_or_default();
                                std::mem::swap(&mut pixel_buf, &mut next_buf);
                                if let Ok(mut guard) = frame_bg.lock() {
                                    // If UI hadn't consumed the previous frame yet, recycle it immediately
                                    if let Some(old) = guard.replace(VideoFrame {
                                        width: target_w,
                                        height: target_h,
                                        rgba: next_buf,
                                        seq,
                                    }) {
                                        if pixel_buf.capacity() < old.rgba.capacity() {
                                            pixel_buf = old.rgba;
                                        }
                                    }
                                }
                                ctx.request_repaint();
                            }
                        }

                        // Poll playback metadata every ~220ms (or immediately after commands)
                        if force_poll || last_poll.elapsed() >= Duration::from_millis(220) {
                            last_poll = Instant::now();
                            if let Ok(mut s) = snap_bg.lock() {
                                if let Some(v) = get_double("time-pos") {
                                    s.position = v;
                                }
                                if let Some(v) = get_double("duration") {
                                    s.duration = v;
                                }
                                if let Some(v) = get_double("demuxer-cache-time") {
                                    s.cache_time = v;
                                }
                                if let Some(v) = get_double("demuxer-cache-duration") {
                                    s.cache_duration = v;
                                }
                                if let Some(v) = get_flag("pause") {
                                    s.paused = v;
                                    is_paused = v;
                                }
                                if let Some(v) = get_flag("paused-for-cache") {
                                    let in_sub_grace = sub_grace_until
                                        .map(|t| Instant::now() < t)
                                        .unwrap_or(false);
                                    s.buffering = (v && !in_sub_grace) || awaiting_first_frame;
                                } else if awaiting_first_frame {
                                    s.buffering = true;
                                }
                                if let Some(v) = get_flag("eof-reached") {
                                    s.eof_reached = v;
                                }
                                if let Some(v) = get_double("volume") {
                                    s.volume = v;
                                }
                                if let Some(v) = get_flag("mute") {
                                    s.muted = v;
                                }
                                if let Some(v) = get_double("speed") {
                                    s.speed = v;
                                }
                                if let Some(v) = get_flag("sub-visibility") {
                                    s.sub_visible = v;
                                }
                            }
                            if force_poll {
                                ctx.request_repaint();
                            }
                        }

                        // Deadline-based frame pacing: subtract render/subtitle time so subtitle cues
                        // never add extra sleep on top of rendering and cause FPS drops.
                        let target_budget = if is_paused && !awaiting_first_frame {
                            Duration::from_millis(45)
                        } else {
                            Duration::from_millis(16)
                        };
                        if let Some(rem) = target_budget.checked_sub(iter_start.elapsed()) {
                            if !rem.is_zero() {
                                thread::sleep(rem);
                            }
                        }
                    }

                    (api.render_free)(rctx);
                    (api.terminate_destroy)(mpv);
                }
            });

            match init_rx.recv_timeout(Duration::from_secs(6)) {
                Ok(Ok(())) => Ok(Self {
                    cmd_tx,
                    snapshot,
                    frame,
                    recycle,
                }),
                Ok(Err(e)) => Err(e),
                Err(_) => Err("Timed out initializing embedded libmpv".to_string()),
            }
        }
    }

    pub fn load_stream(&self, stream: AnimeStream, start_secs: f64) {
        let _ = self.cmd_tx.send(PlayerCmd::Load { stream, start_secs });
    }
    pub fn set_paused(&self, paused: bool) {
        let _ = self.cmd_tx.send(PlayerCmd::SetPaused(paused));
    }
    pub fn toggle_pause(&self) {
        let _ = self.cmd_tx.send(PlayerCmd::TogglePause);
    }
    pub fn seek_abs(&self, secs: f64) {
        let _ = self.cmd_tx.send(PlayerCmd::SeekAbs(secs));
    }
    pub fn seek_rel(&self, delta: f64) {
        let _ = self.cmd_tx.send(PlayerCmd::SeekRel(delta));
    }
    pub fn set_volume(&self, vol: f64) {
        let _ = self.cmd_tx.send(PlayerCmd::SetVolume(vol));
    }
    pub fn toggle_mute(&self) {
        let _ = self.cmd_tx.send(PlayerCmd::ToggleMute);
    }
    pub fn set_speed(&self, speed: f64) {
        let _ = self.cmd_tx.send(PlayerCmd::SetSpeed(speed));
    }
    pub fn toggle_subtitles(&self) {
        let _ = self.cmd_tx.send(PlayerCmd::ToggleSubtitles);
    }
    pub fn add_subtitle(&self, url: String) {
        let _ = self.cmd_tx.send(PlayerCmd::AddSubtitle(url));
    }

    pub fn set_hwdec(&self, enabled: bool) {
        let _ = self.cmd_tx.send(PlayerCmd::SetHwdec(enabled));
    }

    pub fn set_low_spec(&self, enabled: bool) {
        let _ = self.cmd_tx.send(PlayerCmd::SetLowSpec(enabled));
    }
    pub fn resize(&self, w: usize, h: usize) {
        let _ = self.cmd_tx.send(PlayerCmd::Resize(w, h));
    }
    pub fn stop(&self) {
        let _ = self.cmd_tx.send(PlayerCmd::Stop);
    }
    pub fn snapshot(&self) -> PlayerSnapshot {
        self.snapshot
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }
    pub fn take_latest_frame(&self, last_seq: u64) -> Option<VideoFrame> {
        let mut guard = self.frame.lock().ok()?;
        if guard.as_ref().map_or(true, |f| f.seq <= last_seq) {
            return None;
        }
        guard.take()
    }
    /// Return a consumed frame buffer to the worker thread to avoid per-frame allocations.
    pub fn recycle_buffer(&self, buf: Vec<u8>) {
        if let Ok(mut r) = self.recycle.lock() {
            *r = Some(buf);
        }
    }
}

impl Drop for EmbeddedMpvPlayer {
    fn drop(&mut self) {
        let _ = self.cmd_tx.send(PlayerCmd::Shutdown);
    }
}

/// Normalize a local subtitle path or `file://` URI (including percent-encoded spaces).
pub fn resolve_local_sub_path(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches('"').trim_matches('\'');
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.starts_with("file://") {
        if let Ok(parsed) = url::Url::parse(trimmed) {
            if let Ok(pb) = parsed.to_file_path() {
                return pb.to_string_lossy().into_owned();
            }
        }
        return trimmed.strip_prefix("file://").unwrap_or(trimmed).to_string();
    }
    if !std::path::Path::new(trimmed).exists() && trimmed.contains('%') {
        if let Ok(parsed) = url::Url::parse(&format!("file://{trimmed}")) {
            if let Ok(pb) = parsed.to_file_path() {
                if pb.exists() {
                    return pb.to_string_lossy().into_owned();
                }
            }
        }
    }
    trimmed.to_string()
}

/// Build a `Command` for launching a host Linux binary cleanly from inside an AppImage.
/// Strips AppImage-injected `LD_LIBRARY_PATH` / Qt / GTK paths so host `mpv`, `vlc`,
/// `zenity`, etc. link against the host OS libraries instead of bundled AppImage `.so`s.
pub fn clean_external_cmd(program: &str) -> Command {
    let mut cmd = Command::new(program);
    let appdir = std::env::var("APPDIR").ok().filter(|s| !s.is_empty());
    if let Ok(ld) = std::env::var("LD_LIBRARY_PATH") {
        let filtered: Vec<&str> = ld
            .split(':')
            .filter(|seg| {
                let s = seg.trim();
                if s.is_empty() {
                    return false;
                }
                if let Some(ref ad) = appdir {
                    if s.starts_with(ad.as_str()) {
                        return false;
                    }
                }
                if s.starts_with("/tmp/.mount_") {
                    return false;
                }
                true
            })
            .collect();
        if filtered.is_empty() {
            cmd.env_remove("LD_LIBRARY_PATH");
        } else {
            cmd.env("LD_LIBRARY_PATH", filtered.join(":"));
        }
    }
    for var in [
        "APPDIR",
        "APPIMAGE",
        "OWD",
        "QT_PLUGIN_PATH",
        "QML2_IMPORT_PATH",
        "GTK_PATH",
        "GIO_EXTRA_MODULES",
        "GCONV_PATH",
    ] {
        cmd.env_remove(var);
    }
    cmd
}

fn has_working_cmd(program: &str, args: &[&str]) -> bool {
    clean_external_cmd(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Open a native Linux file picker (`zenity` or `kdialog`) for local subtitle files.
pub fn pick_local_subtitle_file() -> Option<String> {
    if has_working_cmd("zenity", &["--version"]) {
        if let Ok(out) = clean_external_cmd("zenity")
            .args([
                "--file-selection",
                "--title=Select Subtitle File",
                "--file-filter=Subtitle files (*.srt *.ass *.ssa *.vtt *.sub *.idx) | *.srt *.ass *.ssa *.vtt *.sub *.idx",
                "--file-filter=All files | *",
            ])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
        {
            if out.status.success() {
                let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !p.is_empty() {
                    return Some(p);
                }
            }
            return None;
        }
    }
    if has_working_cmd("kdialog", &["--version"]) {
        if let Ok(out) = clean_external_cmd("kdialog")
            .args([
                "--getopenfilename",
                ".",
                "*.srt *.ass *.ssa *.vtt *.sub *.idx|Subtitle Files",
            ])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
        {
            if out.status.success() {
                let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !p.is_empty() {
                    return Some(p);
                }
            }
            return None;
        }
    }
    None
}

/// Launch an external video player (`mpv`, `celluloid`, `vlc`, `haruna`, `smplayer`, or Flatpak `mpv`/`vlc`)
/// with a sanitized host environment (safe from AppImage `LD_LIBRARY_PATH` conflicts) and exact stream headers.
pub fn launch_external_player(
    stream: &AnimeStream,
    title: &str,
    start_secs: f64,
    extra_sub: Option<&str>,
    preferred: crate::settings::ExternalVideoPlayer,
) -> Result<String, String> {
    const EXT_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36";
    let chosen_sub = extra_sub
        .filter(|s| !s.trim().is_empty())
        .or_else(|| stream.subtitle_url.as_deref().filter(|s| !s.trim().is_empty()));

    let apply_mpv_args = |cmd: &mut Command, prefix: &str| {
        cmd.arg(format!("{prefix}force-media-title={title}"));
        let ua = stream.user_agent.as_deref().filter(|s| !s.trim().is_empty()).unwrap_or(EXT_UA);
        cmd.arg(format!("{prefix}user-agent={ua}"));
        if !stream.referer.is_empty() {
            cmd.arg(format!("{prefix}referrer={}", stream.referer));
        }
        let mut hdrs: Vec<String> = Vec::new();
        if !stream.origin.is_empty() {
            hdrs.push(format!("Origin: {}", stream.origin));
        }
        if let Some(ref ck) = stream.cookie {
            if !ck.trim().is_empty() {
                hdrs.push(format!("Cookie: {}", ck.trim()));
            }
        }
        if !hdrs.is_empty() {
            cmd.arg(format!("{prefix}http-header-fields={}", hdrs.join(",")));
        }
        if start_secs > 2.0 {
            cmd.arg(format!("{prefix}start={start_secs:.0}"));
        }
        if let Some(audio) = &stream.audio_url {
            if !audio.is_empty() {
                cmd.arg(format!("{prefix}audio-file={audio}"));
            }
        }
        if let Some(sub) = chosen_sub {
            cmd.arg(format!("{prefix}sub-file={sub}"));
        }
        if prefix == "--" {
            let _ = std::fs::remove_file(ext_cmd_path());
            if let Some(lua) = ensure_mpv_nav_lua() {
                cmd.arg(format!("--script={lua}"));
            }
        }
        cmd.arg(&stream.url);
        cmd.stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
    };

    let try_mpv = || -> Option<Result<String, String>> {
        let mut mpv_bins: Vec<String> = vec!["mpv".to_string()];
        #[cfg(target_os = "macos")]
        {
            mpv_bins.push("/opt/homebrew/bin/mpv".to_string());
            mpv_bins.push("/usr/local/bin/mpv".to_string());
        }
        #[cfg(windows)]
        {
            if let Ok(exe) = std::env::current_exe() {
                if let Some(dir) = exe.parent() {
                    let p = dir.join("mpv.exe");
                    if p.is_file() {
                        mpv_bins.insert(0, p.to_string_lossy().into_owned());
                    }
                }
            }
            for p in [
                r"C:\Program Files\mpv\mpv.exe",
                r"C:\Program Files (x86)\mpv\mpv.exe",
            ] {
                if std::path::Path::new(p).is_file() {
                    mpv_bins.push(p.to_string());
                }
            }
        }
        for bin in mpv_bins {
            if has_working_cmd(&bin, &["--version"]) {
                let mut cmd = clean_external_cmd(&bin);
                apply_mpv_args(&mut cmd, "--");
                return Some(
                    cmd.spawn()
                        .map(|_| "Opened stream in external MPV".to_string())
                        .map_err(|e| format!("Failed to start MPV: {e}")),
                );
            }
        }
        if has_working_cmd("celluloid", &["--version"]) {
            let mut cmd = clean_external_cmd("celluloid");
            apply_mpv_args(&mut cmd, "--mpv-");
            return Some(
                cmd.spawn()
                    .map(|_| "Opened stream in external Celluloid (MPV)".to_string())
                    .map_err(|e| format!("Failed to start Celluloid: {e}")),
            );
        }
        if has_working_cmd("flatpak", &["info", "io.mpv.Mpv"]) {
            let mut cmd = clean_external_cmd("flatpak");
            cmd.args(["run", "io.mpv.Mpv"]);
            apply_mpv_args(&mut cmd, "--");
            return Some(
                cmd.spawn()
                    .map(|_| "Opened stream in external Flatpak MPV".to_string())
                    .map_err(|e| format!("Failed to start Flatpak MPV: {e}")),
            );
        }
        None
    };

    let try_vlc = || -> Option<Result<String, String>> {
        let mut vlc_bins: Vec<String> = vec!["vlc".to_string()];
        #[cfg(target_os = "macos")]
        {
            vlc_bins.push("/Applications/VLC.app/Contents/MacOS/VLC".to_string());
        }
        #[cfg(windows)]
        {
            for p in [
                r"C:\Program Files\VideoLAN\VLC\vlc.exe",
                r"C:\Program Files (x86)\VideoLAN\VLC\vlc.exe",
            ] {
                if std::path::Path::new(p).is_file() {
                    vlc_bins.push(p.to_string());
                }
            }
        }
        if let Some(vlc_bin) = vlc_bins.into_iter().find(|b| has_working_cmd(b, &["--version"])) {
            let mut cmd = clean_external_cmd(&vlc_bin);
            cmd.arg(format!(":http-user-agent={EXT_UA}"));
            if !stream.referer.is_empty() {
                cmd.arg(format!("--http-referrer={}", stream.referer));
            }
            if start_secs > 2.0 {
                cmd.arg(format!("--start-time={start_secs:.0}"));
            }
            if let Some(audio) = &stream.audio_url {
                if !audio.is_empty() {
                    cmd.arg(format!("--input-slave={audio}"));
                }
            }
            if let Some(sub) = chosen_sub {
                cmd.arg(format!("--sub-file={sub}"));
            }
            cmd.arg(format!("--meta-title={title}"));
            cmd.arg(&stream.url);
            cmd.stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null());
            return Some(
                cmd.spawn()
                    .map(|_| "Opened stream in external VLC".to_string())
                    .map_err(|e| format!("Failed to start VLC: {e}")),
            );
        }
        if has_working_cmd("flatpak", &["info", "org.videolan.VLC"]) {
            let mut cmd = clean_external_cmd("flatpak");
            cmd.args(["run", "org.videolan.VLC"]);
            if !stream.referer.is_empty() {
                cmd.arg(format!("--http-referrer={}", stream.referer));
            }
            cmd.arg(format!("--meta-title={title}"));
            cmd.arg(&stream.url);
            cmd.stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null());
            return Some(
                cmd.spawn()
                    .map(|_| "Opened stream in external Flatpak VLC".to_string())
                    .map_err(|e| format!("Failed to start Flatpak VLC: {e}")),
            );
        }
        None
    };

    match preferred {
        crate::settings::ExternalVideoPlayer::Mpv => {
            if let Some(res) = try_mpv() {
                return res;
            }
            return Err("MPV not found. Install mpv or switch External video player in Settings.".to_string());
        }
        crate::settings::ExternalVideoPlayer::Vlc => {
            if let Some(res) = try_vlc() {
                return res;
            }
            return Err("VLC not found. Install vlc or switch External video player in Settings.".to_string());
        }
        crate::settings::ExternalVideoPlayer::Auto => {
            if let Some(res) = try_mpv() {
                return res;
            }
            if let Some(res) = try_vlc() {
                return res;
            }
            if has_working_cmd("haruna", &["--version"]) {
                let mut cmd = clean_external_cmd("haruna");
                cmd.arg(&stream.url)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null());
                cmd.spawn().map_err(|e| format!("Failed to start Haruna: {e}"))?;
                return Ok("Opened stream in external Haruna".to_string());
            }
            if has_working_cmd("smplayer", &["-help"]) {
                let mut cmd = clean_external_cmd("smplayer");
                cmd.arg(&stream.url)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null());
                cmd.spawn().map_err(|e| format!("Failed to start SMPlayer: {e}"))?;
                return Ok("Opened stream in external SMPlayer".to_string());
            }
        }
    }
    Err("No external player found. Install mpv, VLC, Celluloid, Haruna, or SMPlayer.".to_string())
}

pub fn ext_cmd_path() -> std::path::PathBuf {
    std::env::temp_dir().join("comichut_ext_cmd")
}

pub fn ensure_mpv_nav_lua() -> Option<String> {
    let cmd_path = ext_cmd_path();
    let cmd_path_lua = cmd_path.to_string_lossy().replace('\\', "/");
    let lua = format!(
        r#"local cmd_path = "{cmd_path_lua}"
local function send_cmd(cmd)
    local f = io.open(cmd_path, "w")
    if f then
        f:write(cmd)
        f:close()
    end
    mp.osd_message(cmd == "next" and "ComicHut: Loading Next Episode..." or "ComicHut: Loading Previous Episode...", 2)
    mp.command("quit")
end
mp.add_key_binding("N", "comichut-next-ep", function() send_cmd("next") end)
mp.add_key_binding("P", "comichut-prev-ep", function() send_cmd("prev") end)
mp.add_key_binding(">", "comichut-next-ep-gt", function() send_cmd("next") end)
mp.add_key_binding("<", "comichut-prev-ep-lt", function() send_cmd("prev") end)
"#
    );
    let lua_path = std::env::temp_dir().join("comichut_mpv_nav.lua");
    std::fs::write(&lua_path, lua).ok()?;
    Some(lua_path.to_string_lossy().to_string())
}

pub fn take_external_nav_cmd() -> Option<String> {
    let path = ext_cmd_path();
    let txt = std::fs::read_to_string(&path).ok()?;
    let trimmed = txt.trim().to_ascii_lowercase();
    let _ = std::fs::remove_file(&path);
    if trimmed == "next" || trimmed == "prev" {
        Some(trimmed)
    } else {
        None
    }
}

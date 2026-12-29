//! Persisted app settings: segmented download configuration and reader key bindings.
//!
//! Stored as a small key=value file under `%LOCALAPPDATA%\comichut\settings.tsv` so bindings and
//! download settings survive restarts without touching the rest of the app data.

use eframe::egui::{InputState, Key};
use std::fs;
use std::path::PathBuf;

pub const DEFAULT_DOWNLOAD_CONNECTIONS: usize = 8;
pub const MAX_DOWNLOAD_CONNECTIONS: usize = 16;
/// Number of chapters downloaded simultaneously (parallel chapter jobs).
pub const DEFAULT_DOWNLOAD_CONCURRENCY: usize = 2;
pub const MAX_DOWNLOAD_CONCURRENCY: usize = 8;

/// UI language. Persisted as `language=tr` / `language=en` in settings.tsv.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum UiLanguage {
    Turkish,
    English,
}

impl UiLanguage {
    pub const ALL: [UiLanguage; 2] = [UiLanguage::Turkish, UiLanguage::English];

    pub fn code(self) -> &'static str {
        match self {
            UiLanguage::Turkish => "tr",
            UiLanguage::English => "en",
        }
    }

    /// Native name shown in the language selector (never translated).
    pub fn native_name(self) -> &'static str {
        match self {
            UiLanguage::Turkish => "Türkçe",
            UiLanguage::English => "English",
        }
    }

    pub fn from_setting(value: &str) -> Option<Self> {
        match value.trim().to_lowercase().as_str() {
            "tr" | "tr-tr" | "turkish" | "türkçe" => Some(UiLanguage::Turkish),
            "en" | "en-us" | "en-gb" | "english" => Some(UiLanguage::English),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BindAction {
    ScrollUp,
    ScrollDown,
    PrevChapter,
    NextChapter,
}

impl BindAction {
    pub const ALL: [BindAction; 4] = [
        BindAction::ScrollUp,
        BindAction::ScrollDown,
        BindAction::PrevChapter,
        BindAction::NextChapter,
    ];

    pub fn index(self) -> usize {
        match self {
            BindAction::ScrollUp => 0,
            BindAction::ScrollDown => 1,
            BindAction::PrevChapter => 2,
            BindAction::NextChapter => 3,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            BindAction::ScrollUp => crate::i18n::t("Yukarı kaydır"),
            BindAction::ScrollDown => crate::i18n::t("Aşağı kaydır"),
            BindAction::PrevChapter => crate::i18n::t("Önceki bölüm"),
            BindAction::NextChapter => crate::i18n::t("Sonraki bölüm"),
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            BindAction::ScrollUp => crate::i18n::t("Basılı tutunca yukarı kaydırır (Webtoon ve geniş sayfa)"),
            BindAction::ScrollDown => crate::i18n::t("Basılı tutunca aşağı kaydırır (Webtoon ve geniş sayfa)"),
            BindAction::PrevChapter => crate::i18n::t("Önceki bölüme geçer"),
            BindAction::NextChapter => crate::i18n::t("Sonraki bölüme geçer"),
        }
    }
}

/// Two assignable key slots per action. Defaults: W/↑, S/↓ scroll; ←/P previous chapter;
/// →/N next chapter.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct KeyBindings {
    pub slots: [[Option<Key>; 2]; 4],
}

impl Default for KeyBindings {
    fn default() -> Self {
        Self {
            slots: [
                [Some(Key::W), Some(Key::ArrowUp)],
                [Some(Key::S), Some(Key::ArrowDown)],
                [Some(Key::ArrowLeft), Some(Key::P)],
                [Some(Key::ArrowRight), Some(Key::N)],
            ],
        }
    }
}

impl KeyBindings {
    pub fn keys(&self, action: BindAction) -> impl Iterator<Item = Key> + '_ {
        self.slots[action.index()].iter().flatten().copied()
    }

    pub fn has(&self, action: BindAction, key: Key) -> bool {
        self.slots[action.index()]
            .iter()
            .any(|slot| *slot == Some(key))
    }

    pub fn owns_key(&self, key: Key) -> bool {
        self.slots
            .iter()
            .flatten()
            .any(|slot| *slot == Some(key))
    }

    pub fn any_down(&self, input: &InputState, action: BindAction) -> bool {
        self.keys(action).any(|key| input.key_down(key))
    }

    /// True when the action key was pressed this frame (initial press, not key-repeat).
    pub fn any_pressed_once(&self, input: &InputState, action: BindAction) -> bool {
        self.keys(action).any(|bound| {
            input.events.iter().any(|event| {
                matches!(
                    event,
                    eframe::egui::Event::Key {
                        key,
                        pressed: true,
                        repeat: false,
                        ..
                    } if *key == bound
                )
            })
        })
    }

    /// Assigns `key` to `(action, slot)` and clears the same key from every other slot so one
    /// physical key never triggers two actions.
    pub fn assign(&mut self, action: BindAction, slot: usize, key: Key) {
        for a in 0..self.slots.len() {
            for s in 0..self.slots[a].len() {
                if self.slots[a][s] == Some(key) {
                    self.slots[a][s] = None;
                }
            }
        }
        if let Some(target) = self.slots[action.index()].get_mut(slot) {
            *target = Some(key);
        }
    }

    pub fn clear(&mut self, action: BindAction, slot: usize) {
        if let Some(target) = self.slots[action.index()].get_mut(slot) {
            *target = None;
        }
    }
}

pub fn key_label(key: Key) -> String {
    match key {
        Key::ArrowUp => "↑".to_string(),
        Key::ArrowDown => "↓".to_string(),
        Key::ArrowLeft => "←".to_string(),
        Key::ArrowRight => "→".to_string(),
        Key::Space => crate::i18n::t("Boşluk").to_string(),
        Key::Escape => "Esc".to_string(),
        Key::PageUp => "Page Up".to_string(),
        Key::PageDown => "Page Down".to_string(),
        other => other.name().to_string(),
    }
}

fn key_storage_name(key: Key) -> &'static str {
    key.name()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ReaderModeSetting {
    Ltr,
    Rtl,
    Webtoon,
}

impl ReaderModeSetting {
    pub fn code(self) -> &'static str {
        match self {
            ReaderModeSetting::Ltr => "ltr",
            ReaderModeSetting::Rtl => "rtl",
            ReaderModeSetting::Webtoon => "webtoon",
        }
    }

    pub fn from_setting(value: &str) -> Option<Self> {
        match value.trim().to_lowercase().as_str() {
            "ltr" | "left-to-right" => Some(ReaderModeSetting::Ltr),
            "rtl" | "right-to-left" => Some(ReaderModeSetting::Rtl),
            "webtoon" | "vertical" => Some(ReaderModeSetting::Webtoon),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LibrarySortSetting {
    Alphabetical,
    Chapters,
    Recent,
    DateAdded,
}

impl LibrarySortSetting {
    pub fn code(self) -> &'static str {
        match self {
            LibrarySortSetting::Alphabetical => "alphabetical",
            LibrarySortSetting::Chapters => "chapters",
            LibrarySortSetting::Recent => "recent",
            LibrarySortSetting::DateAdded => "date_added",
        }
    }

    pub fn from_setting(value: &str) -> Option<Self> {
        match value.trim().to_lowercase().as_str() {
            "alphabetical" | "alpha" | "title" => Some(LibrarySortSetting::Alphabetical),
            "chapters" | "chapter_count" => Some(LibrarySortSetting::Chapters),
            "recent" | "last_read" => Some(LibrarySortSetting::Recent),
            "date_added" | "last_added" | "added" => Some(LibrarySortSetting::DateAdded),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum HistoryGrouping {
    #[default]
    Title,
    Date,
    None,
}

impl HistoryGrouping {
    fn code(self) -> &'static str {
        match self {
            Self::Title => "title",
            Self::Date => "date",
            Self::None => "none",
        }
    }
}

/// Accent color used for primary controls, highlights and gradients.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AccentColor {
    Blue,
    Indigo,
    Purple,
    Pink,
    Red,
    Orange,
    Amber,
    Green,
    Teal,
    Slate,
}

impl AccentColor {
    pub const ALL: [AccentColor; 10] = [
        AccentColor::Blue,
        AccentColor::Indigo,
        AccentColor::Purple,
        AccentColor::Pink,
        AccentColor::Red,
        AccentColor::Orange,
        AccentColor::Amber,
        AccentColor::Green,
        AccentColor::Teal,
        AccentColor::Slate,
    ];

    pub fn code(self) -> &'static str {
        match self {
            AccentColor::Blue => "blue",
            AccentColor::Indigo => "indigo",
            AccentColor::Purple => "purple",
            AccentColor::Pink => "pink",
            AccentColor::Red => "red",
            AccentColor::Orange => "orange",
            AccentColor::Amber => "amber",
            AccentColor::Green => "green",
            AccentColor::Teal => "teal",
            AccentColor::Slate => "slate",
        }
    }

    pub fn from_setting(value: &str) -> Option<Self> {
        match value.trim().to_lowercase().as_str() {
            "blue" | "mavi" | "default" => Some(AccentColor::Blue),
            "indigo" | "çivit" => Some(AccentColor::Indigo),
            "purple" | "mor" | "violet" => Some(AccentColor::Purple),
            "pink" | "pembe" | "rose" => Some(AccentColor::Pink),
            "red" | "kırmızı" | "crimson" => Some(AccentColor::Red),
            "orange" | "turuncu" => Some(AccentColor::Orange),
            "amber" | "kehribar" | "gold" | "yellow" => Some(AccentColor::Amber),
            "green" | "yesil" | "yeşil" => Some(AccentColor::Green),
            "teal" | "turkuaz" | "cyan" => Some(AccentColor::Teal),
            "slate" | "gri" | "monochrome" => Some(AccentColor::Slate),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        if crate::i18n::is_english() {
            match self {
                AccentColor::Blue => "Blue",
                AccentColor::Indigo => "Indigo",
                AccentColor::Purple => "Purple",
                AccentColor::Pink => "Pink",
                AccentColor::Red => "Crimson",
                AccentColor::Orange => "Orange",
                AccentColor::Amber => "Amber",
                AccentColor::Green => "Green",
                AccentColor::Teal => "Teal",
                AccentColor::Slate => "Slate",
            }
        } else {
            match self {
                AccentColor::Blue => "Mavi",
                AccentColor::Indigo => "Çivit",
                AccentColor::Purple => "Mor",
                AccentColor::Pink => "Pembe",
                AccentColor::Red => "Kırmızı",
                AccentColor::Orange => "Turuncu",
                AccentColor::Amber => "Kehribar",
                AccentColor::Green => "Yeşil",
                AccentColor::Teal => "Turkuaz",
                AccentColor::Slate => "Arduvaz",
            }
        }
    }
}

/// Full color theme presets supporting both Dark and Light modes.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ThemePreset {
    #[default]
    Default,
    Midnight,
    Nord,
    Catppuccin,
    Dracula,
    RosePine,
    Gruvbox,
    TokyoNight,
    Sakura,
    Matcha,
}

impl ThemePreset {
    pub const ALL: [ThemePreset; 10] = [
        ThemePreset::Default,
        ThemePreset::Midnight,
        ThemePreset::Nord,
        ThemePreset::Catppuccin,
        ThemePreset::Dracula,
        ThemePreset::RosePine,
        ThemePreset::Gruvbox,
        ThemePreset::TokyoNight,
        ThemePreset::Sakura,
        ThemePreset::Matcha,
    ];

    pub fn code(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Midnight => "midnight",
            Self::Nord => "nord",
            Self::Catppuccin => "catppuccin",
            Self::Dracula => "dracula",
            Self::RosePine => "rose_pine",
            Self::Gruvbox => "gruvbox",
            Self::TokyoNight => "tokyo_night",
            Self::Sakura => "sakura",
            Self::Matcha => "matcha",
        }
    }

    pub fn from_setting(value: &str) -> Option<Self> {
        match value.trim().to_lowercase().as_str() {
            "default" | "comichut" => Some(Self::Default),
            "midnight" => Some(Self::Midnight),
            "nord" => Some(Self::Nord),
            "catppuccin" => Some(Self::Catppuccin),
            "dracula" => Some(Self::Dracula),
            "rose_pine" | "rosepine" => Some(Self::RosePine),
            "gruvbox" => Some(Self::Gruvbox),
            "tokyo_night" | "tokyonight" => Some(Self::TokyoNight),
            "sakura" => Some(Self::Sakura),
            "matcha" => Some(Self::Matcha),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Default => if crate::i18n::is_english() { "Default" } else { "Varsayılan" },
            Self::Midnight => "Midnight",
            Self::Nord => "Nord",
            Self::Catppuccin => "Catppuccin",
            Self::Dracula => "Dracula",
            Self::RosePine => "Rosé Pine",
            Self::Gruvbox => "Gruvbox",
            Self::TokyoNight => "Tokyo Night",
            Self::Sakura => "Sakura",
            Self::Matcha => "Matcha",
        }
    }

    pub fn suggested_accent(self) -> AccentColor {
        match self {
            Self::Default => AccentColor::Blue,
            Self::Midnight => AccentColor::Indigo,
            Self::Nord => AccentColor::Teal,
            Self::Catppuccin => AccentColor::Purple,
            Self::Dracula => AccentColor::Purple,
            Self::RosePine => AccentColor::Pink,
            Self::Gruvbox => AccentColor::Amber,
            Self::TokyoNight => AccentColor::Blue,
            Self::Sakura => AccentColor::Pink,
            Self::Matcha => AccentColor::Green,
        }
    }

    /// Returns `(surface, surface_container, on_surface, on_surface_variant, outline_variant)`.
    pub fn surface_rgb(
        self,
        dark: bool,
    ) -> ((u8, u8, u8), (u8, u8, u8), (u8, u8, u8), (u8, u8, u8), (u8, u8, u8)) {
        if dark {
            match self {
                Self::Default => (
                    (13, 15, 20),
                    (20, 23, 32),
                    (243, 245, 250),
                    (154, 163, 184),
                    (48, 55, 74),
                ),
                Self::Midnight => (
                    (10, 15, 29),
                    (16, 24, 46),
                    (238, 243, 255),
                    (148, 164, 198),
                    (42, 56, 88),
                ),
                Self::Nord => (
                    (46, 52, 64),
                    (59, 66, 82),
                    (236, 239, 244),
                    (180, 190, 206),
                    (76, 86, 106),
                ),
                Self::Catppuccin => (
                    (30, 30, 46),
                    (24, 24, 37),
                    (205, 214, 244),
                    (166, 173, 200),
                    (69, 71, 90),
                ),
                Self::Dracula => (
                    (40, 42, 54),
                    (33, 34, 44),
                    (248, 248, 242),
                    (169, 177, 214),
                    (68, 71, 90),
                ),
                Self::RosePine => (
                    (25, 23, 36),
                    (31, 29, 46),
                    (224, 222, 244),
                    (144, 140, 170),
                    (64, 61, 82),
                ),
                Self::Gruvbox => (
                    (29, 32, 33),
                    (40, 40, 40),
                    (235, 219, 178),
                    (168, 153, 132),
                    (80, 73, 69),
                ),
                Self::TokyoNight => (
                    (26, 27, 38),
                    (22, 22, 30),
                    (192, 202, 245),
                    (138, 147, 189),
                    (59, 66, 97),
                ),
                Self::Sakura => (
                    (26, 18, 24),
                    (37, 25, 34),
                    (250, 236, 242),
                    (190, 155, 172),
                    (78, 53, 68),
                ),
                Self::Matcha => (
                    (18, 26, 21),
                    (25, 36, 29),
                    (236, 246, 238),
                    (150, 176, 157),
                    (54, 74, 60),
                ),
            }
        } else {
            match self {
                Self::Default => (
                    (248, 249, 253),
                    (237, 240, 247),
                    (20, 23, 34),
                    (86, 94, 114),
                    (206, 212, 226),
                ),
                Self::Midnight => (
                    (243, 247, 255),
                    (229, 237, 252),
                    (15, 23, 42),
                    (78, 95, 128),
                    (196, 210, 236),
                ),
                Self::Nord => (
                    (236, 239, 244),
                    (229, 233, 240),
                    (46, 52, 64),
                    (76, 86, 106),
                    (200, 208, 220),
                ),
                Self::Catppuccin => (
                    (239, 241, 245),
                    (230, 233, 239),
                    (76, 79, 105),
                    (108, 111, 133),
                    (188, 192, 204),
                ),
                Self::Dracula => (
                    (248, 248, 242),
                    (238, 237, 232),
                    (31, 31, 40),
                    (98, 98, 122),
                    (205, 204, 218),
                ),
                Self::RosePine => (
                    (250, 244, 237),
                    (242, 233, 225),
                    (87, 82, 121),
                    (121, 117, 147),
                    (218, 207, 200),
                ),
                Self::Gruvbox => (
                    (251, 241, 199),
                    (242, 229, 188),
                    (60, 56, 54),
                    (102, 92, 84),
                    (213, 196, 161),
                ),
                Self::TokyoNight => (
                    (230, 231, 237),
                    (217, 219, 228),
                    (52, 59, 88),
                    (92, 99, 128),
                    (186, 192, 212),
                ),
                Self::Sakura => (
                    (255, 245, 248),
                    (250, 232, 239),
                    (54, 28, 40),
                    (122, 82, 100),
                    (234, 202, 214),
                ),
                Self::Matcha => (
                    (244, 249, 244),
                    (230, 240, 232),
                    (24, 42, 30),
                    (80, 108, 88),
                    (198, 218, 202),
                ),
            }
        }
    }
}

/// Corner rounding style for covers (and other rounded artwork).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CoverCorners {
    Sharp,
    Standard,
    Round,
}

impl CoverCorners {
    pub const ALL: [CoverCorners; 3] = [
        CoverCorners::Sharp,
        CoverCorners::Standard,
        CoverCorners::Round,
    ];

    pub fn code(self) -> &'static str {
        match self {
            CoverCorners::Sharp => "sharp",
            CoverCorners::Standard => "standard",
            CoverCorners::Round => "round",
        }
    }

    pub fn from_setting(value: &str) -> Option<Self> {
        match value.trim().to_lowercase().as_str() {
            "sharp" | "none" | "keskin" => Some(CoverCorners::Sharp),
            "standard" | "normal" | "standart" => Some(CoverCorners::Standard),
            "round" | "rounded" | "yuvarlak" => Some(CoverCorners::Round),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        crate::i18n::t(match self {
            CoverCorners::Sharp => "Keskin",
            CoverCorners::Standard => "Standart",
            CoverCorners::Round => "Yuvarlak",
        })
    }

    /// Multiplier applied to every cover corner radius.
    pub fn scale(self) -> f32 {
        match self {
            CoverCorners::Sharp => 0.0,
            CoverCorners::Standard => 1.0,
            CoverCorners::Round => 1.8,
        }
    }
}

/// Allowed interface scale range in percent.
pub const MIN_UI_SCALE_PERCENT: usize = 80;
pub const MAX_UI_SCALE_PERCENT: usize = 140;
pub const DEFAULT_UI_SCALE_PERCENT: usize = 100;

pub fn parse_hex_color(value: &str) -> Option<(u8, u8, u8)> {
    let s = value.trim().trim_start_matches('#');
    if s.len() != 6 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let r = u8::from_str_radix(&s[0..2], 16).ok()?;
    let g = u8::from_str_radix(&s[2..4], 16).ok()?;
    let b = u8::from_str_radix(&s[4..6], 16).ok()?;
    Some((r, g, b))
}

pub fn format_hex_color(r: u8, g: u8, b: u8) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

fn parse_bool_setting(value: &str) -> Option<bool> {
    match value.trim().to_lowercase().as_str() {
        "1" | "true" | "on" | "yes" => Some(true),
        "0" | "false" | "off" | "no" => Some(false),
        _ => None,
    }
}

/// Active manga source engine: Suwayomi (installed Mihon/Tachiyomi APK extensions),
/// Kotatsu-Redo (900+ built-in sources), or Both side-by-side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalVideoPlayer {
    Auto,
    Mpv,
    Vlc,
}

impl ExternalVideoPlayer {
    pub fn code(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Mpv => "mpv",
            Self::Vlc => "vlc",
        }
    }

    pub fn from_setting(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "mpv" => Some(Self::Mpv),
            "vlc" => Some(Self::Vlc),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MangaBackend {
    Suwayomi,
    Kotatsu,
    Both,
}

impl MangaBackend {
    pub fn code(self) -> &'static str {
        match self {
            MangaBackend::Suwayomi => "suwayomi",
            MangaBackend::Kotatsu => "kotatsu",
            MangaBackend::Both => "both",
        }
    }

    pub fn from_setting(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "suwayomi" | "mihon" | "apk" => Some(MangaBackend::Suwayomi),
            "kotatsu" | "kotatsu-redo" | "kotatsu_redo" => Some(MangaBackend::Kotatsu),
            "both" | "all" => Some(MangaBackend::Both),
            _ => None,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct AppSettings {
    /// UI language (default Turkish; older settings files without this key stay Turkish).
    pub language: UiLanguage,
    pub desktop: bool,
    pub reduce_motion: bool,
    pub compact_covers: bool,
    pub extension_grid: bool,
    pub auto_rotate_continue: bool,
    pub history_grouping: HistoryGrouping,
    pub show_authors: bool,
    /// None follows the interface language. An explicit empty list means all languages.
    pub reading_languages: Option<Vec<String>>,
    /// Dark theme on/off (default dark).
    pub dark_theme: bool,
    /// Full color theme preset (applies to both dark and light modes).
    pub theme_preset: ThemePreset,
    /// Accent color (default Mihon blue).
    pub accent: AccentColor,
    /// Use pure black surfaces in dark mode (OLED screens).
    pub oled_black: bool,
    /// Corner roundness for covers.
    pub cover_corners: CoverCorners,
    /// Whole-interface zoom in percent (80..=140, default 100).
    pub ui_scale_percent: usize,
    /// Show NSFW sources/extensions (default true).
    pub show_nsfw: bool,
    /// Reader mode last chosen in the reader toolbar.
    pub reader_mode: ReaderModeSetting,
    /// Remembered reader zoom in percent (30..=100, default 80).
    pub reader_zoom_percent: usize,
    /// Translation source language code for downloaded chapters (Windows only).
    pub translation_source: String,
    /// Translation target language code for downloaded chapters (Windows only).
    pub translation_target: String,
    /// Whether pages are fit to the available width/height.
    pub fit_width: bool,
    /// Two-page side-by-side book mode for LTR and RTL reading modes.
    pub book_mode: bool,
    /// Page-flipping transition animation in book mode.
    pub book_page_flip_animation: bool,
    /// Center spine shadow between pages in book mode.
    pub book_spine_shadow: bool,
    /// Library grid sort order.
    pub library_sort: LibrarySortSetting,
    pub library_sort_reversed: bool,
    /// Chapters downloaded at the same time (1..=8, default 2).
    pub download_concurrency: usize,
    /// Segments per file (1 = single connection, up to 16).
    pub download_connections: usize,
    pub key_bindings: KeyBindings,
    /// Startup workspace mode: "ask", "manga", "anime", or "last".
    pub startup_mode: String,
    /// Last active workspace mode: "manga" or "anime".
    pub last_app_mode: String,
    pub default_stream_quality: String,
    pub default_subtitle_lang: String,
    pub always_external_player: bool,
    /// Optional custom hex color overrides (`#RRGGBB`).
    pub custom_accent_color: Option<String>,
    pub custom_bg_color: Option<String>,
    pub custom_reader_bg_color: Option<String>,
    pub custom_logo_color: Option<String>,
    pub bg_opacity_pct: u8,
    pub bg_blur_pct: u8,
    pub video_hwdec: bool,
    pub video_low_spec: bool,
    pub external_video_player: ExternalVideoPlayer,
    pub manga_backend: MangaBackend,
    pub kotatsu_show_nsfw: bool,
    pub kotatsu_pinned: Vec<String>,
    pub suwayomi_pinned: Vec<String>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            language: UiLanguage::English,
            desktop: true,
            reduce_motion: false,
            compact_covers: false,
            extension_grid: false,
            auto_rotate_continue: false,
            history_grouping: HistoryGrouping::Title,
            show_authors: true,
            reading_languages: None,
            dark_theme: true,
            theme_preset: ThemePreset::Default,
            accent: AccentColor::Blue,
            oled_black: false,
            cover_corners: CoverCorners::Standard,
            ui_scale_percent: DEFAULT_UI_SCALE_PERCENT,
            show_nsfw: true,
            reader_mode: ReaderModeSetting::Ltr,
            reader_zoom_percent: 80,
            translation_source: "ja".to_string(),
            translation_target: "tr".to_string(),
            fit_width: false,
            book_mode: false,
            book_page_flip_animation: true,
            book_spine_shadow: true,
            library_sort: LibrarySortSetting::Alphabetical,
            library_sort_reversed: false,
            download_concurrency: DEFAULT_DOWNLOAD_CONCURRENCY,
            download_connections: DEFAULT_DOWNLOAD_CONNECTIONS,
            key_bindings: KeyBindings::default(),
            startup_mode: "ask".to_string(),
            last_app_mode: "manga".to_string(),
            default_stream_quality: "1080p".to_string(),
            default_subtitle_lang: "en".to_string(),
            always_external_player: false,
            custom_accent_color: None,
            custom_bg_color: None,
            custom_reader_bg_color: None,
            custom_logo_color: None,
            bg_opacity_pct: 100,
            bg_blur_pct: 0,
            video_hwdec: true,
            video_low_spec: false,
            external_video_player: ExternalVideoPlayer::Auto,
            manga_backend: MangaBackend::Suwayomi,
            kotatsu_show_nsfw: false,
            kotatsu_pinned: Vec::new(),
            suwayomi_pinned: Vec::new(),
        }
    }
}

fn settings_path() -> Option<PathBuf> {
    Some(crate::app_paths::data_dir()?.join("settings.tsv"))
}

impl AppSettings {
    pub fn reading_languages(&self) -> Vec<String> {
        self.reading_languages.clone().unwrap_or_else(|| vec![self.language.code().to_owned()])
    }

    pub fn load() -> Self {
        let Some(path) = settings_path() else {
            return Self::default();
        };
        match fs::read_to_string(path) {
            Ok(text) => Self::from_text(&text),
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self) {
        let Some(path) = settings_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(path, self.to_text());
    }

    pub fn from_text(text: &str) -> Self {
        let mut settings = Self::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim_end_matches('\r');
            match key {
                "interface" => settings.desktop = true,
                "reduce_motion" => settings.reduce_motion = parse_bool_setting(value).unwrap_or(false),
                "history_grouping" => settings.history_grouping = match value {
                    "date" => HistoryGrouping::Date,
                    "none" => HistoryGrouping::None,
                    _ => HistoryGrouping::Title,
                },
                "library_sort_reversed" => settings.library_sort_reversed = parse_bool_setting(value).unwrap_or(false),
                "extension_grid" => settings.extension_grid = parse_bool_setting(value).unwrap_or(false),
                "auto_rotate_continue" => settings.auto_rotate_continue = parse_bool_setting(value).unwrap_or(false),
                "compact_covers" => settings.compact_covers = parse_bool_setting(value).unwrap_or(false),
                "show_authors" => settings.show_authors = parse_bool_setting(value).unwrap_or(true),
                "startup_mode" => settings.startup_mode = value.trim().to_ascii_lowercase(),
                "last_app_mode" => settings.last_app_mode = value.trim().to_ascii_lowercase(),
                "default_stream_quality" => settings.default_stream_quality = value.trim().to_ascii_lowercase(),
                "default_subtitle_lang" => settings.default_subtitle_lang = value.trim().to_ascii_lowercase(),
                "always_external_player" => settings.always_external_player = value.trim().eq_ignore_ascii_case("true") || value.trim() == "1",
                "reader_zoom" => {
                    if let Ok(pct) = value.trim().parse::<usize>() {
                        settings.reader_zoom_percent = pct.clamp(30, 200);
                    } else if let Ok(z) = value.trim().parse::<f32>() {
                        if z.is_finite() {
                            let pct = if z <= 2.5 { (z * 100.0).round() as usize } else { z.round() as usize };
                            settings.reader_zoom_percent = pct.clamp(30, 200);
                        }
                    }
                }
                _ => {}
            }
            if key == "language" {
                if let Some(language) = UiLanguage::from_setting(value) {
                    settings.language = language;
                }
                continue;
            }
            if key == "reading_languages" {
                let mut codes = Vec::new();
                for code in value.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                    let code = code.to_ascii_lowercase();
                    if !codes.contains(&code) {
                        codes.push(code);
                    }
                }
                settings.reading_languages = Some(codes);
                continue;
            }
            if key == "theme" {
                match value.trim().to_lowercase().as_str() {
                    "dark" => settings.dark_theme = true,
                    "light" => settings.dark_theme = false,
                    _ => {}
                }
                continue;
            }
            if key == "theme_preset" {
                if let Some(preset) = ThemePreset::from_setting(value) {
                    settings.theme_preset = preset;
                }
                continue;
            }
            if key == "accent" {
                if let Some(accent) = AccentColor::from_setting(value) {
                    settings.accent = accent;
                }
                continue;
            }
            if key == "custom_accent_color" {
                settings.custom_accent_color = parse_hex_color(value).map(|(r, g, b)| format_hex_color(r, g, b));
                continue;
            }
            if key == "custom_bg_color" {
                settings.custom_bg_color = parse_hex_color(value).map(|(r, g, b)| format_hex_color(r, g, b));
                continue;
            }
            if key == "custom_reader_bg_color" {
                settings.custom_reader_bg_color = parse_hex_color(value).map(|(r, g, b)| format_hex_color(r, g, b));
                continue;
            }
            if key == "custom_logo_color" {
                settings.custom_logo_color = parse_hex_color(value).map(|(r, g, b)| format_hex_color(r, g, b));
            }
            if key == "bg_opacity_pct" {
                if let Ok(v) = value.parse::<u8>() {
                    settings.bg_opacity_pct = v.clamp(20, 100);
                }
            }
            if key == "bg_blur_pct" {
                if let Ok(v) = value.parse::<u8>() {
                    settings.bg_blur_pct = v.clamp(0, 100);
                }
            }
            if key == "video_hwdec" {
                settings.video_hwdec = matches!(value, "1" | "true" | "yes" | "on");
            }
            if key == "video_low_spec" {
                settings.video_low_spec = matches!(value, "1" | "true" | "yes" | "on");
                continue;
            }
            if key == "external_video_player" {
                if let Some(p) = ExternalVideoPlayer::from_setting(value) {
                    settings.external_video_player = p;
                }
                continue;
            }
            if key == "manga_backend" {
                if let Some(backend) = MangaBackend::from_setting(value) {
                    settings.manga_backend = backend;
                }
                continue;
            }
            if key == "kotatsu_show_nsfw" {
                if let Some(show) = parse_bool_setting(value) {
                    settings.kotatsu_show_nsfw = show;
                }
                continue;
            }
            if key == "kotatsu_pinned" {
                settings.kotatsu_pinned = value
                    .split(',')
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .map(str::to_string)
                    .collect();
                continue;
            }
            if key == "suwayomi_pinned" {
                settings.suwayomi_pinned = value
                    .split(',')
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .map(str::to_string)
                    .collect();
                continue;
            }
            if key == "oled_black" {
                if let Some(oled) = parse_bool_setting(value) {
                    settings.oled_black = oled;
                }
                continue;
            }
            if key == "cover_corners" {
                if let Some(corners) = CoverCorners::from_setting(value) {
                    settings.cover_corners = corners;
                }
                continue;
            }
            if key == "ui_scale" {
                if let Ok(scale) = value.trim().parse::<usize>() {
                    settings.ui_scale_percent =
                        scale.clamp(MIN_UI_SCALE_PERCENT, MAX_UI_SCALE_PERCENT);
                }
                continue;
            }
            if key == "show_nsfw" {
                if let Some(show) = parse_bool_setting(value) {
                    settings.show_nsfw = show;
                }
                continue;
            }
            if key == "reader_mode" {
                if let Some(mode) = ReaderModeSetting::from_setting(value) {
                    settings.reader_mode = mode;
                }
                continue;
            }
            if key == "translate_source" {
                let value = value.trim();
                if !value.is_empty() && value.len() <= 16 && value.is_ascii() {
                    settings.translation_source = value.to_string();
                }
                continue;
            }
            if key == "translate_target" {
                let value = value.trim();
                if !value.is_empty() && value.len() <= 16 && value.is_ascii() {
                    settings.translation_target = value.to_string();
                }
                continue;
            }
            if key == "fit_width" {
                if let Some(fit) = parse_bool_setting(value) {
                    settings.fit_width = fit;
                }
                continue;
            }
            if key == "book_mode" {
                if let Some(bm) = parse_bool_setting(value) {
                    settings.book_mode = bm;
                }
                continue;
            }
            if key == "book_page_flip_animation" {
                if let Some(anim) = parse_bool_setting(value) {
                    settings.book_page_flip_animation = anim;
                }
                continue;
            }
            if key == "book_spine_shadow" {
                if let Some(shadow) = parse_bool_setting(value) {
                    settings.book_spine_shadow = shadow;
                }
                continue;
            }
            if key == "library_sort" {
                if let Some(sort) = LibrarySortSetting::from_setting(value) {
                    settings.library_sort = sort;
                }
                continue;
            }
            if key == "download_connections" {
                if let Ok(connections) = value.trim().parse::<usize>() {
                    settings.download_connections = connections.clamp(1, MAX_DOWNLOAD_CONNECTIONS);
                }
                continue;
            }
            if key == "download_concurrency" {
                if let Ok(concurrency) = value.trim().parse::<usize>() {
                    settings.download_concurrency =
                        concurrency.clamp(1, MAX_DOWNLOAD_CONCURRENCY);
                }
                continue;
            }
            // key.<action>.<slot>=<key name>  (empty value = cleared slot)
            let parts: Vec<&str> = key.split('.').collect();
            if parts.len() == 3 && parts[0] == "key" {
                let (Ok(action), Ok(slot)) =
                    (parts[1].parse::<usize>(), parts[2].parse::<usize>())
                else {
                    continue;
                };
                if action < settings.key_bindings.slots.len()
                    && slot < settings.key_bindings.slots[action].len()
                {
                    let parsed = if value.trim().is_empty() {
                        None
                    } else {
                        Key::from_name(value.trim())
                    };
                    settings.key_bindings.slots[action][slot] = parsed;
                }
            }
        }
        settings
    }

    pub fn to_text(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!("language={}\n", self.language.code()));
        out.push_str(&format!("startup_mode={}\n", self.startup_mode));
        out.push_str(&format!("last_app_mode={}\n", self.last_app_mode));
        out.push_str(&format!("default_stream_quality={}\n", self.default_stream_quality));
        out.push_str(&format!("default_subtitle_lang={}\n", self.default_subtitle_lang));
        out.push_str(&format!("always_external_player={}\n", self.always_external_player));
        out.push_str("interface=desktop\n");
        out.push_str(&format!("history_grouping={}\n", self.history_grouping.code()));
        out.push_str(&format!("library_sort_reversed={}\n", self.library_sort_reversed as u8));
        out.push_str(&format!("extension_grid={}\n", self.extension_grid as u8));
        out.push_str(&format!("auto_rotate_continue={}\n", self.auto_rotate_continue as u8));
        out.push_str(&format!("reduce_motion={}\ncompact_covers={}\nshow_authors={}\n",
            self.reduce_motion as u8, self.compact_covers as u8, self.show_authors as u8));
        if let Some(codes) = &self.reading_languages {
            out.push_str(&format!("reading_languages={}\n", codes.join(",")));
        }
        out.push_str(&format!(
            "theme={}\n",
            if self.dark_theme { "dark" } else { "light" }
        ));
        out.push_str(&format!("theme_preset={}\n", self.theme_preset.code()));
        out.push_str(&format!("accent={}\n", self.accent.code()));
        if let Some(ref c) = self.custom_accent_color {
            out.push_str(&format!("custom_accent_color={c}\n"));
        }
        if let Some(ref c) = self.custom_bg_color {
            out.push_str(&format!("custom_bg_color={c}\n"));
        }
        if let Some(ref c) = self.custom_reader_bg_color {
            out.push_str(&format!("custom_reader_bg_color={c}\n"));
        }
        if let Some(ref c) = self.custom_logo_color {
            out.push_str(&format!("custom_logo_color={c}\n"));
        }
        out.push_str(&format!("bg_opacity_pct={}\n", self.bg_opacity_pct.clamp(20, 100)));
        out.push_str(&format!("bg_blur_pct={}\n", self.bg_blur_pct.clamp(0, 100)));
        out.push_str(&format!("video_hwdec={}\n", if self.video_hwdec { "1" } else { "0" }));
        out.push_str(&format!("video_low_spec={}\n", if self.video_low_spec { "1" } else { "0" }));
        out.push_str(&format!("external_video_player={}\n", self.external_video_player.code()));
        out.push_str(&format!("manga_backend={}\n", self.manga_backend.code()));
        out.push_str(&format!("kotatsu_show_nsfw={}\n", self.kotatsu_show_nsfw as u8));
        if !self.kotatsu_pinned.is_empty() {
            out.push_str(&format!("kotatsu_pinned={}\n", self.kotatsu_pinned.join(",")));
        }
        if !self.suwayomi_pinned.is_empty() {
            out.push_str(&format!("suwayomi_pinned={}\n", self.suwayomi_pinned.join(",")));
        }
        out.push_str(&format!(
            "oled_black={}\n",
            if self.oled_black { 1 } else { 0 }
        ));
        out.push_str(&format!("cover_corners={}\n", self.cover_corners.code()));
        out.push_str(&format!(
            "ui_scale={}\n",
            self.ui_scale_percent
                .clamp(MIN_UI_SCALE_PERCENT, MAX_UI_SCALE_PERCENT)
        ));
        out.push_str(&format!(
            "show_nsfw={}\n",
            if self.show_nsfw { 1 } else { 0 }
        ));
        out.push_str(&format!("reader_mode={}\n", self.reader_mode.code()));
        out.push_str(&format!("reader_zoom={}\n", self.reader_zoom_percent.clamp(30, 200)));
        out.push_str(&format!("translate_source={}\n", self.translation_source));
        out.push_str(&format!("translate_target={}\n", self.translation_target));
        out.push_str(&format!(
            "fit_width={}\n",
            if self.fit_width { 1 } else { 0 }
        ));
        out.push_str(&format!(
            "book_mode={}\n",
            if self.book_mode { 1 } else { 0 }
        ));
        out.push_str(&format!(
            "book_page_flip_animation={}\n",
            if self.book_page_flip_animation { 1 } else { 0 }
        ));
        out.push_str(&format!(
            "book_spine_shadow={}\n",
            if self.book_spine_shadow { 1 } else { 0 }
        ));
        out.push_str(&format!(
            "library_sort={}\n",
            self.library_sort.code()
        ));
        out.push_str(&format!(
            "download_connections={}\n",
            self.download_connections.clamp(1, MAX_DOWNLOAD_CONNECTIONS)
        ));
        out.push_str(&format!(
            "download_concurrency={}\n",
            self.download_concurrency.clamp(1, MAX_DOWNLOAD_CONCURRENCY)
        ));
        for action in 0..self.key_bindings.slots.len() {
            for slot in 0..self.key_bindings.slots[action].len() {
                let value = self.key_bindings.slots[action][slot]
                    .map(key_storage_name)
                    .unwrap_or("");
                out.push_str(&format!("key.{action}.{slot}={value}\n"));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reading_languages_follow_ui_until_selected_and_roundtrip_including_all() {
        let mut settings = AppSettings::from_text("language=en\n");
        assert_eq!(settings.reading_languages(), ["en"]);
        settings.language = UiLanguage::Turkish;
        assert_eq!(AppSettings::from_text(&settings.to_text()).reading_languages(), ["tr"]);

        let selected = AppSettings::from_text("reading_languages=EN, pt-BR,en\nlanguage=tr\n");
        assert_eq!(AppSettings::from_text(&selected.to_text()).reading_languages(), ["en", "pt-br"]);
        settings.reading_languages = Some(Vec::new());
        assert!(AppSettings::from_text(&settings.to_text()).reading_languages().is_empty());
    }

    #[test]
    fn classic_by_default_and_desktop_preferences_survive_switches() {
        let mut settings = AppSettings::from_text("language=en\nreading_languages=en,es\n");
        assert!(settings.desktop);
        settings.desktop = true;
        settings.reduce_motion = true;
        settings.compact_covers = true;
        settings.extension_grid = true;
        settings.library_sort_reversed = true;
        settings.auto_rotate_continue = true;
        assert_eq!(settings.history_grouping, HistoryGrouping::Title);
        settings.history_grouping = HistoryGrouping::Date;
        settings.show_authors = false;
        let mut loaded = AppSettings::from_text(&settings.to_text());
        assert_eq!(loaded, settings);
        loaded.desktop = false;
        let classic = AppSettings::from_text(&loaded.to_text());
        assert!(!classic.desktop);
        assert!(classic.reduce_motion && classic.compact_covers && !classic.show_authors);
        assert_eq!(classic.reading_languages(), ["en", "es"]);
    }

    #[test]
    fn defaults_cover_scroll_and_chapter_keys() {
        let bindings = KeyBindings::default();
        let up: Vec<Key> = bindings.keys(BindAction::ScrollUp).collect();
        let down: Vec<Key> = bindings.keys(BindAction::ScrollDown).collect();
        assert_eq!(up, vec![Key::W, Key::ArrowUp]);
        assert_eq!(down, vec![Key::S, Key::ArrowDown]);
        assert!(bindings.has(BindAction::PrevChapter, Key::ArrowLeft));
        assert!(bindings.has(BindAction::NextChapter, Key::ArrowRight));
    }

    #[test]
    fn assign_moves_key_and_roundtrips_settings_text() {
        let mut settings = AppSettings::default();
        assert_eq!(settings.language, UiLanguage::Turkish);
        settings.language = UiLanguage::English;
        settings.dark_theme = false;
        settings.accent = AccentColor::Purple;
        settings.oled_black = true;
        settings.cover_corners = CoverCorners::Round;
        settings.ui_scale_percent = 115;
        settings.show_nsfw = false;
        settings.reader_mode = ReaderModeSetting::Webtoon;
        settings.translation_source = "en".to_string();
        settings.translation_target = "tr".to_string();
        settings.fit_width = true;
        settings.library_sort = LibrarySortSetting::Recent;
        settings.download_connections = 16;
        settings.download_concurrency = 4;
        // Assigning S to next chapter must remove S from scroll down.
        settings
            .key_bindings
            .assign(BindAction::NextChapter, 1, Key::S);
        assert_eq!(
            settings.key_bindings.keys(BindAction::ScrollDown).collect::<Vec<_>>(),
            vec![Key::ArrowDown]
        );
        assert_eq!(
            settings.key_bindings.keys(BindAction::NextChapter).collect::<Vec<_>>(),
            vec![Key::ArrowRight, Key::S]
        );
        // Clearing a slot is persisted as an empty value and restores as None.
        settings.key_bindings.clear(BindAction::ScrollUp, 0);
        settings.key_bindings.assign(BindAction::PrevChapter, 0, Key::Space);
        let text = settings.to_text();
        let loaded = AppSettings::from_text(&text);
        assert_eq!(loaded, settings);
        assert_eq!(loaded.download_connections, 16);
        assert_eq!(loaded.download_concurrency, 4);
        assert_eq!(loaded.language, UiLanguage::English);
        assert_eq!(loaded.accent, AccentColor::Purple);
        assert!(loaded.oled_black);
        assert_eq!(loaded.cover_corners, CoverCorners::Round);
        assert_eq!(loaded.ui_scale_percent, 115);
        let look = AppSettings::from_text(
            "accent=teal\noled_black=1\ncover_corners=sharp\nui_scale=150\n",
        );
        assert_eq!(look.accent, AccentColor::Teal);
        assert!(look.oled_black);
        assert_eq!(look.cover_corners, CoverCorners::Sharp);
        assert_eq!(look.ui_scale_percent, MAX_UI_SCALE_PERCENT);
        let bad_look = AppSettings::from_text(
            "accent=chartreuse\ncover_corners=pillow\nui_scale=10\n",
        );
        assert_eq!(bad_look.accent, AccentColor::Blue);
        assert_eq!(bad_look.cover_corners, CoverCorners::Standard);
        assert_eq!(bad_look.ui_scale_percent, MIN_UI_SCALE_PERCENT);
        assert!(!bad_look.oled_black);
        assert_eq!(AppSettings::from_text("language=tr\n").language, UiLanguage::Turkish);
        assert_eq!(AppSettings::from_text("language=EN\n").language, UiLanguage::English);
        assert_eq!(AppSettings::from_text("language=xx\n").language, UiLanguage::Turkish);
        assert_eq!(AppSettings::from_text("download_connections=4\n").language, UiLanguage::Turkish);
        assert_eq!(loaded.key_bindings.slots[BindAction::ScrollUp.index()][0], None);
        assert_eq!(
            loaded.key_bindings.slots[BindAction::PrevChapter.index()][0],
            Some(Key::Space)
        );
        assert!(loaded.key_bindings.has(BindAction::NextChapter, Key::S));
        let defaults = AppSettings::default();
        assert_eq!(defaults.download_connections, 8);
        assert_eq!(defaults.download_concurrency, 2);
        assert!(defaults.dark_theme);
        assert!(defaults.show_nsfw);
        assert_eq!(defaults.reader_mode, ReaderModeSetting::Ltr);
        assert!(!defaults.fit_width);
        assert!(!loaded.dark_theme);
        assert!(!loaded.show_nsfw);
        assert_eq!(loaded.reader_mode, ReaderModeSetting::Webtoon);
        assert_eq!(loaded.translation_source, "en");
        assert_eq!(loaded.translation_target, "tr");
        assert!(loaded.fit_width);
        assert_eq!(loaded.library_sort, LibrarySortSetting::Recent);
        let prefs = AppSettings::from_text(
            "theme=light\nshow_nsfw=0\nreader_mode=RTL\nfit_width=true\nlibrary_sort=chapters\n",
        );
        assert!(!prefs.dark_theme);
        assert!(!prefs.show_nsfw);
        assert_eq!(prefs.reader_mode, ReaderModeSetting::Rtl);
        assert!(prefs.fit_width);
        assert_eq!(prefs.library_sort, LibrarySortSetting::Chapters);
        let bad_prefs = AppSettings::from_text(
            "theme=blue\nshow_nsfw=maybe\nreader_mode=diagonal\nfit_width=2\nlibrary_sort=random\n",
        );
        assert!(bad_prefs.dark_theme);
        assert!(bad_prefs.show_nsfw);
        assert_eq!(bad_prefs.reader_mode, ReaderModeSetting::Ltr);
        assert!(!bad_prefs.fit_width);
        assert_eq!(bad_prefs.library_sort, LibrarySortSetting::Alphabetical);
        assert_eq!(AppSettings::from_text("download_connections=99\n").download_connections, 16);
        // Settings files from before the concurrency option default to 2 chapters at once.
        let old = AppSettings::from_text("download_connections=4\nkey.0.0=W\n");
        assert_eq!(old.download_connections, 4);
        assert_eq!(old.download_concurrency, 2);
        assert_eq!(AppSettings::from_text("download_concurrency=99\n").download_concurrency, 8);
        assert_eq!(AppSettings::from_text("download_concurrency=0\n").download_concurrency, 1);
    }
}

impl AppSettings {
    pub fn is_kotatsu_pinned(&self, parser_name: &str) -> bool {
        self.kotatsu_pinned
            .iter()
            .any(|x| x.eq_ignore_ascii_case(parser_name))
    }

    pub fn toggle_kotatsu_pin(&mut self, parser_name: &str) -> bool {
        if let Some(pos) = self
            .kotatsu_pinned
            .iter()
            .position(|x| x.eq_ignore_ascii_case(parser_name))
        {
            self.kotatsu_pinned.remove(pos);
            false
        } else {
            self.kotatsu_pinned.push(parser_name.to_string());
            true
        }
    }

    pub fn is_suwayomi_pinned(&self, key: &str) -> bool {
        self.suwayomi_pinned
            .iter()
            .any(|x| x.eq_ignore_ascii_case(key))
    }

    pub fn toggle_suwayomi_pin(&mut self, key: &str) -> bool {
        if let Some(pos) = self
            .suwayomi_pinned
            .iter()
            .position(|x| x.eq_ignore_ascii_case(key))
        {
            self.suwayomi_pinned.remove(pos);
            false
        } else {
            self.suwayomi_pinned.push(key.to_string());
            true
        }
    }
}

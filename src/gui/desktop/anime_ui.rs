//! Anime workspace (Home, Watchlist, History, Details/Episodes), Embedded libmpv Video Player,
//! Sidebar `[ Manga | Anime ]` Mode Switcher, and Startup Mode Chooser modal.

use super::*;
use crate::anime::{
    self, AnimeBrowseSort, AnimeCatalog, AnimeItem, AnimeLibraryEntry, AnimeProgressEntry,
    AnimeSeason, AnimeStream, AnimeUpdateEntry, EpisodeMeta, ExternalSubtitle, ShowMetaBundle,
};
use crate::mpv_player::{self, EmbeddedMpvPlayer};
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

// ---------------------------------------------------------------- AppMode & StartupMode

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppMode {
    Manga,
    Anime,
    Movies,
}

impl AppMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Manga => "manga",
            Self::Anime => "anime",
            Self::Movies => "movies",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Manga => "Manga",
            Self::Anime => "Anime",
            Self::Movies => "Movies/Series",
        }
    }
    pub fn from_str(s: &str) -> Self {
        if s.eq_ignore_ascii_case("anime") {
            Self::Anime
        } else if s.eq_ignore_ascii_case("movies") || s.eq_ignore_ascii_case("movie") {
            Self::Movies
        } else {
            Self::Manga
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupMode {
    Ask,
    LastUsed,
    Manga,
    Anime,
    Movies,
}

impl StartupMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::LastUsed => "last_used",
            Self::Manga => "manga",
            Self::Anime => "anime",
            Self::Movies => "movies",
        }
    }
    pub fn from_str(s: &str) -> Self {
        match s.to_lowercase().as_str() {
            "last_used" => Self::LastUsed,
            "manga" => Self::Manga,
            "anime" => Self::Anime,
            "movies" => Self::Movies,
            _ => Self::Ask,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Ask => "Ask every time",
            Self::LastUsed => "Last used mode",
            Self::Manga => "Always Manga",
            Self::Anime => "Always Anime",
            Self::Movies => "Always Movies/Series",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnimeTab {
    Home,
    Watchlist,
    Updates,
    History,
}

// ---------------------------------------------------------------- Background messages

enum AnimeMsg {
    CatalogLoaded(Result<AnimeCatalog, String>),
    SearchLoaded {
        gen: u64,
        result: Result<Vec<AnimeItem>, String>,
    },
    FullPageLoaded {
        sort: AnimeBrowseSort,
        gen: u64,
        result: Result<(Vec<AnimeItem>, bool), String>,
    },
    EpisodesLoaded {
        gen: u64,
        anilist_id: u64,
        miruro_id: Option<String>,
        result: Result<Vec<String>, String>,
    },
    SeasonsLoaded {
        gen: u64,
        seasons: Vec<AnimeSeason>,
    },
    ShowMetaLoaded {
        gen: u64,
        bundle: ShowMetaBundle,
    },
    StreamsLoaded {
        gen: u64,
        episode: String,
        dub: bool,
        result: Result<Vec<AnimeStream>, String>,
    },
    UpdatesLoaded(Result<Vec<AnimeUpdateEntry>, String>),
    ExternalSubsLoaded {
        gen: u64,
        result: Result<Vec<ExternalSubtitle>, String>,
    },
    ItemMetaLoaded {
        gen: u64,
        item: AnimeItem,
    },
    DirectStreamResolved {
        gen: u64,
        miruro_id: String,
        episodes: Vec<String>,
        episode: String,
        dub: bool,
        result: Result<Vec<AnimeStream>, String>,
    },
}

struct FullAnimePage {
    items: Vec<AnimeItem>,
    seen: HashSet<u64>,
    next_page: u32,
    has_next: bool,
    loading: bool,
    error: Option<String>,
    gen: u64,
}

pub(in crate::gui) struct AnimeDetailsState {
    pub item: AnimeItem,
    pub miruro_id: Option<String>,
    pub episodes: Vec<String>,
    pub loading_episodes: bool,
    pub seasons: Vec<AnimeSeason>,
    pub loading_seasons: bool,
    pub episode_meta: HashMap<String, EpisodeMeta>,
    pub imdb_id: Option<String>,
    pub imdb_rating: Option<String>,
    pub is_movie: bool,
    pub ep_filter: u8, // 0 = All, 1 = Episodes, 2 = Specials
    pub error: Option<String>,
    pub dub: bool,
    pub gen: u64,
}

fn default_sub_browser_dir() -> std::path::PathBuf {
    if let Ok(home) = std::env::var("HOME") {
        let dl = std::path::PathBuf::from(&home).join("Downloads");
        if dl.is_dir() {
            return dl;
        }
        let h = std::path::PathBuf::from(home);
        if h.is_dir() {
            return h;
        }
    }
    std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("/"))
}

pub(in crate::gui) struct AnimePlayerView {
    pub item: AnimeItem,
    pub miruro_id: String,
    pub episodes: Vec<String>,
    pub current_episode: String,
    pub episode_title: Option<String>,
    pub dub: bool,
    pub streams: Vec<AnimeStream>,
    pub selected_stream: usize,
    pub loading_stream: bool,
    pub error: Option<String>,
    pub status: Option<String>,
    pub gen: u64,
    pub player: Option<EmbeddedMpvPlayer>,
    pub texture: Option<egui::TextureHandle>,
    pub last_frame_seq: u64,
    pub last_video_size: (usize, usize),
    pub last_mouse_move: f64,
    pub last_progress_save: f64,
    pub seek_drag: Option<f64>,
    pub osd_toast: Option<(String, f64)>,
    pub stream_menu_open: bool,
    pub imdb_id: Option<String>,
    pub is_movie: bool,
    pub season_num: u32,
    pub sub_menu_open: bool,
    pub sub_loading: bool,
    pub sub_results: Vec<ExternalSubtitle>,
    pub sub_error: Option<String>,
    pub sub_filter: String,
    pub sub_active_id: Option<String>,
    pub custom_sub_url: String,
    pub sub_gen: u64,
    pub resume_pos_override: Option<f64>,
    pub prev_dub_on_switch: Option<bool>,
    pub opened_from_details: bool,
    pub fullscreen: bool,
    pub active_sub_path: Option<String>,
    pub local_sub_rx: Option<std::sync::mpsc::Receiver<Option<String>>>,
    pub sub_browser_open: bool,
    pub sub_browser_dir: std::path::PathBuf,
    pub sub_browser_filter: String,
    pub external_active: bool,
    pub external_player_label: String,
    pub auto_ext_launched: bool,
}

pub(in crate::gui) struct AnimeUiState {
    pub mode: AppMode,
    pub show_startup_chooser: bool,
    pub startup_remember: bool,
    pub tab: AnimeTab,
    pub catalog: Option<AnimeCatalog>,
    pub catalog_loading: bool,
    pub catalog_error: Option<String>,
    pub search_query: String,
    pub search_hist_open: bool,
    pub search_history: Vec<String>,
    pub search_active_query: Option<String>,
    pub search_results: Vec<AnimeItem>,
    pub search_loading: bool,
    pub search_error: Option<String>,
    search_gen: u64,
    pub full_sort: Option<AnimeBrowseSort>,
    full_pages: HashMap<AnimeBrowseSort, FullAnimePage>,
    full_gen: u64,
    pub library: HashMap<u64, AnimeLibraryEntry>,
    pub progress: HashMap<(u64, String), AnimeProgressEntry>,
    pub updates: Vec<AnimeUpdateEntry>,
    pub updates_loading: bool,
    pub updates_error: Option<String>,
    pub updates_loaded_once: bool,
    pub currently_watching_dismissed_at: Option<u64>,
    sub_gen: u64,
    pub details: Option<AnimeDetailsState>,
    pub player_view: Option<AnimePlayerView>,
    tx: Sender<AnimeMsg>,
    rx: Receiver<AnimeMsg>,
}

impl Default for AnimeUiState {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            mode: AppMode::Manga,
            show_startup_chooser: true,
            startup_remember: false,
            tab: AnimeTab::Home,
            catalog: None,
            catalog_loading: false,
            catalog_error: None,
            search_query: String::new(),
            search_hist_open: false,
            search_history: crate::movies::load_search_history("anime"),
            search_active_query: None,
            search_results: Vec::new(),
            search_loading: false,
            search_error: None,
            search_gen: 0,
            full_sort: None,
            full_pages: HashMap::new(),
            full_gen: 0,
            library: anime::load_anime_library(),
            progress: anime::load_anime_progress(),
            updates: Vec::new(),
            updates_loading: false,
            updates_error: None,
            updates_loaded_once: false,
            currently_watching_dismissed_at: None,
            sub_gen: 0,
            details: None,
            player_view: None,
            tx,
            rx,
        }
    }
}

impl AnimeUiState {
    pub fn apply_startup_settings(&mut self, startup: StartupMode, last_mode: AppMode) {
        match startup {
            StartupMode::Ask => {
                self.mode = last_mode;
                self.show_startup_chooser = false;
            }
            StartupMode::LastUsed => {
                self.mode = last_mode;
                self.show_startup_chooser = false;
            }
            StartupMode::Manga => {
                self.mode = AppMode::Manga;
                self.show_startup_chooser = false;
            }
            StartupMode::Anime => {
                self.mode = AppMode::Anime;
                self.show_startup_chooser = false;
            }
            StartupMode::Movies => {
                self.mode = AppMode::Movies;
                self.show_startup_chooser = false;
            }
        }
    }

    pub fn is_watching_video(&self) -> bool {
        (self.mode == AppMode::Anime || self.mode == AppMode::Movies) && self.player_view.is_some()
    }
}

// ---------------------------------------------------------------- ReaderApp Anime methods

impl ReaderApp {
    pub(in crate::gui) fn set_app_mode(&mut self, mode: AppMode) {
        self.desktop.anime.mode = mode;
        self.settings.last_app_mode = mode.as_str().to_string();
        self.settings.save();
        if mode == AppMode::Manga {
            // Shut down embedded libmpv & free video texture immediately so Manga mode uses zero video CPU/RAM
            self.close_anime_player(None);
        }
    }

    pub(in crate::gui) fn close_anime_player(&mut self, ctx: Option<&Context>) {
        if let Some(mut pv) = self.desktop.anime.player_view.take() {
            if pv.fullscreen {
                if let Some(c) = ctx {
                    c.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                }
            }
            if let Some(pl) = pv.player.take() {
                let snap = pl.snapshot();
                if snap.duration > 10.0 {
                    let watched = snap.position / snap.duration >= 0.85 || snap.eof_reached;
                    self.desktop.anime.progress.insert(
                        (pv.item.anilist_id, pv.current_episode.clone()),
                        AnimeProgressEntry {
                            anilist_id: pv.item.anilist_id,
                            title: pv.item.title,
                            cover_url: pv.item.cover_url,
                            episode: pv.current_episode,
                            position_secs: snap.position,
                            duration_secs: snap.duration,
                            watched,
                            dub: pv.dub,
                            updated_at: anime::now_unix_ms(),
                        },
                    );
                    anime::save_anime_progress(&self.desktop.anime.progress);
                }
                pl.stop();
                // Dropping `pl` triggers PlayerCmd::Shutdown and frees all libmpv caches & threads
            }
            pv.texture = None;
        }
    }

    pub(in crate::gui) fn sidebar_mode_switcher(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        narrow: bool,
    ) {
        let cur = self.desktop.anime.mode;
        if narrow {
            let label = match cur {
                AppMode::Manga => "M",
                AppMode::Anime => "A",
                AppMode::Movies => "F",
            };
            let tip = format!("{} mode (click to cycle)", cur.label());
            let btn = egui::Button::new(
                RichText::new(label)
                    .font(font_bold(13.))
                    .color(p.on_primary_container),
            )
            .fill(p.primary_container)
            .rounding(10.)
            .min_size(vec2(ui.available_width(), 30.));
            if ui.add(btn).on_hover_text(tip).clicked() {
                let next = match cur {
                    AppMode::Manga => AppMode::Anime,
                    AppMode::Anime => AppMode::Movies,
                    AppMode::Movies => AppMode::Manga,
                };
                self.set_app_mode(next);
            }
            return;
        }

        let popup_id = ui.id().with("sidebar_mode_menu_open");
        let mut menu_open: bool = ui.ctx().data_mut(|d| d.get_temp(popup_id).unwrap_or(false));
        let w = ui.available_width().max(120.);
        let (btn_r, btn_resp) = ui.allocate_exact_size(vec2(w, 36.), Sense::click());
        let bg = if btn_resp.hovered() || menu_open {
            p.surface_high
        } else {
            p.surface_low
        };
        let border = if menu_open {
            p.primary
        } else {
            p.outline_variant
        };
        ui.painter().rect_filled(btn_r, 11., bg);
        ui.painter().rect_stroke(btn_r, 11., egui::Stroke::new(1., border));
        // Left accent dot
        let dot_c = egui::pos2(btn_r.left() + 14., btn_r.center().y);
        ui.painter().circle_filled(dot_c, 3.5, p.primary);
        // Active mode label
        ui.painter().text(
            egui::pos2(btn_r.left() + 26., btn_r.center().y),
            Align2::LEFT_CENTER,
            cur.label(),
            font_bold(13.),
            p.on_surface,
        );
        // Vector chevron (zero missing-font tofu glyphs!)
        let cx = btn_r.right() - 15.;
        let cy = btn_r.center().y;
        let chevron_pts = if menu_open {
            vec![
                egui::pos2(cx - 4.5, cy + 2.0),
                egui::pos2(cx + 4.5, cy + 2.0),
                egui::pos2(cx, cy - 2.8),
            ]
        } else {
            vec![
                egui::pos2(cx - 4.5, cy - 2.0),
                egui::pos2(cx + 4.5, cy - 2.0),
                egui::pos2(cx, cy + 2.8),
            ]
        };
        ui.painter().add(egui::Shape::convex_polygon(
            chevron_pts,
            p.on_surface_variant,
            egui::Stroke::NONE,
        ));
        if btn_resp.clicked() {
            menu_open = !menu_open;
        }
        let mut selected = cur;
        if menu_open {
            let area_resp = egui::Area::new(egui::Id::new("sidebar_mode_popup_area"))
                .order(egui::Order::Foreground)
                .fixed_pos(egui::pos2(btn_r.left(), btn_r.bottom() + 4.))
                .show(ui.ctx(), |ui| {
                    egui::Frame::none()
                        .fill(p.surface_high)
                        .stroke(egui::Stroke::new(1., p.outline_variant))
                        .rounding(12.)
                        .inner_margin(egui::Margin::same(5.))
                        .shadow(egui::epaint::Shadow {
                            offset: vec2(0., 8.),
                            blur: 20.,
                            spread: 0.,
                            color: Color32::from_black_alpha(140),
                        })
                        .show(ui, |ui| {
                            ui.set_width((w - 10.).max(110.));
                            for mode in [AppMode::Manga, AppMode::Anime, AppMode::Movies] {
                                let is_active = cur == mode;
                                let (mr, mresp) = ui.allocate_exact_size(
                                    vec2(ui.available_width(), 32.),
                                    Sense::click(),
                                );
                                let fill = if is_active {
                                    p.primary_container
                                } else if mresp.hovered() {
                                    p.surface_highest
                                } else {
                                    Color32::TRANSPARENT
                                };
                                let fg = if is_active {
                                    p.on_primary_container
                                } else {
                                    p.on_surface
                                };
                                ui.painter().rect_filled(mr, 8., fill);
                                if is_active {
                                    ui.painter().circle_filled(
                                        egui::pos2(mr.left() + 12., mr.center().y),
                                        3.0,
                                        p.primary,
                                    );
                                }
                                ui.painter().text(
                                    egui::pos2(mr.left() + if is_active { 23. } else { 12. }, mr.center().y),
                                    Align2::LEFT_CENTER,
                                    mode.label(),
                                    if is_active { font_bold(13.) } else { font_regular(13.) },
                                    fg,
                                );
                                if mresp.clicked() {
                                    selected = mode;
                                    menu_open = false;
                                }
                            }
                        });
                });
            if ui.ctx().input(|i| i.key_pressed(egui::Key::Escape)) {
                menu_open = false;
            } else if ui.ctx().input(|i| i.pointer.any_pressed()) {
                if let Some(pp) = ui.ctx().input(|i| i.pointer.interact_pos()) {
                    if !area_resp.response.rect.contains(pp) && !btn_r.contains(pp) {
                        menu_open = false;
                    }
                }
            }
        }
        ui.ctx().data_mut(|d| d.insert_temp(popup_id, menu_open));
        if selected != cur {
            self.set_app_mode(selected);
        }
    }

    pub(in crate::gui) fn startup_mode_chooser_modal(&mut self, ctx: &Context, p: &Palette) {
        self.desktop.anime.show_startup_chooser = false;
        if !self.desktop.anime.show_startup_chooser {
            return;
        }
        let screen = ctx.screen_rect();
        egui::Area::new(egui::Id::new("startup_mode_backdrop"))
            .fixed_pos(screen.min)
            .order(egui::Order::Middle)
            .show(ctx, |ui| {
                ui.allocate_response(screen.size(), Sense::click());
                ui.painter()
                    .rect_filled(screen, 0., Color32::from_black_alpha(185));
            });

        let mut picked: Option<AppMode> = None;

        egui::Window::new("Choose workspace")
            .id(egui::Id::new("startup_mode_window"))
            .collapsible(false)
            .resizable(false)
            .title_bar(false)
            .anchor(Align2::CENTER_CENTER, vec2(0., 0.))
            .fixed_size(vec2(480., 310.))
            .order(egui::Order::Foreground)
            .frame(
                egui::Frame::window(&ctx.style())
                    .fill(p.surface_container)
                    .stroke(egui::Stroke::new(1., p.outline_variant))
                    .rounding(18.)
                    .inner_margin(egui::Margin::same(24.)),
            )
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    ui.label(
                        RichText::new("Welcome to ComicHut")
                            .font(font_bold(22.))
                            .color(p.on_surface),
                    );
                    ui.add_space(4.);
                    text(
                        ui,
                        "What are you in the mood for right now?",
                        13.5,
                        p.on_surface_variant,
                    );
                });
                ui.add_space(18.);
                let card_w = (ui.available_width() - 14.) * 0.5;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 14.;
                    for (mode, title, subtitle) in [
                        (
                            AppMode::Manga,
                            "Read Manga",
                            "Library, extensions, updates & reader",
                        ),
                        (
                            AppMode::Anime,
                            "Watch Anime",
                            "AniList catalog, watchlist & player",
                        ),
                    ] {
                        let (rect, resp) =
                            ui.allocate_exact_size(vec2(card_w, 146.), Sense::click());
                        let hovered = resp.hovered();
                        let fill = if hovered {
                            p.primary_container
                        } else {
                            p.surface_low
                        };
                        let stroke = if hovered {
                            egui::Stroke::new(2., p.primary)
                        } else {
                            egui::Stroke::new(1., p.outline_variant)
                        };
                        ui.painter().rect(rect, 14., fill, stroke);
                        let title_col = if hovered {
                            p.on_primary_container
                        } else {
                            p.on_surface
                        };
                        let sub_col = if hovered {
                            p.on_primary_container
                        } else {
                            p.on_surface_variant
                        };
                        ui.painter().text(
                            rect.center() - vec2(0., 16.),
                            Align2::CENTER_CENTER,
                            title,
                            font_bold(18.),
                            title_col,
                        );
                        ui.painter().text(
                            rect.center() + vec2(0., 16.),
                            Align2::CENTER_CENTER,
                            subtitle,
                            font_regular(12.),
                            sub_col,
                        );
                        if resp.clicked() {
                            picked = Some(mode);
                        }
                    }
                });
                ui.add_space(16.);
                ui.horizontal(|ui| {
                    ui.checkbox(
                        &mut self.desktop.anime.startup_remember,
                        "Remember my choice (can be changed in Settings > Appearance)",
                    );
                });
            });

        if let Some(mode) = picked {
            self.desktop.anime.show_startup_chooser = false;
            if self.desktop.anime.startup_remember {
                self.settings.startup_mode = StartupMode::LastUsed.as_str().to_string();
            }
            self.set_app_mode(mode);
        }
    }

    pub(in crate::gui) fn poll_anime_messages(&mut self, ctx: &Context) {
        while let Ok(msg) = self.desktop.anime.rx.try_recv() {
            match msg {
                AnimeMsg::CatalogLoaded(res) => {
                    self.desktop.anime.catalog_loading = false;
                    match res {
                        Ok(cat) => {
                            self.desktop.anime.catalog = Some(cat);
                            self.desktop.anime.catalog_error = None;
                        }
                        Err(e) => self.desktop.anime.catalog_error = Some(e),
                    }
                }
                AnimeMsg::SearchLoaded { gen, result } => {
                    if self.desktop.anime.search_gen == gen {
                        self.desktop.anime.search_loading = false;
                        match result {
                            Ok(items) => {
                                self.desktop.anime.search_results = items;
                                self.desktop.anime.search_error = None;
                            }
                            Err(e) => self.desktop.anime.search_error = Some(e),
                        }
                    }
                }
                AnimeMsg::FullPageLoaded { sort, gen, result } => {
                    if let Some(st) = self.desktop.anime.full_pages.get_mut(&sort) {
                        if st.gen == gen {
                            st.loading = false;
                            match result {
                                Ok((items, has_next)) => {
                                    for item in items {
                                        if st.seen.insert(item.anilist_id) {
                                            st.items.push(item);
                                        }
                                    }
                                    st.next_page += 1;
                                    st.has_next = has_next;
                                    st.error = None;
                                }
                                Err(e) => st.error = Some(e),
                            }
                        }
                    }
                }
                AnimeMsg::EpisodesLoaded {
                    gen,
                    anilist_id,
                    miruro_id,
                    result,
                } => {
                    if let Some(mid) = &miruro_id {
                        if let Some(entry) = self.desktop.anime.library.get_mut(&anilist_id) {
                            if entry.miruro_id.is_none() {
                                entry.miruro_id = Some(mid.clone());
                                anime::save_anime_library(&self.desktop.anime.library);
                            }
                        }
                    }
                    let mut loaded_eps_opt: Option<Vec<String>> = None;
                    if let Some(det) = self.desktop.anime.details.as_mut() {
                        if det.gen == gen {
                            det.loading_episodes = false;
                            det.miruro_id = miruro_id;
                            match result {
                                Ok(eps) => {
                                    loaded_eps_opt = Some(eps.clone());
                                    det.episodes = eps;
                                    det.error = None;
                                }
                                Err(e) => det.error = Some(e),
                            }
                        }
                    }
                    if let (Some(eps), Some(pv)) = (loaded_eps_opt, self.desktop.anime.player_view.as_mut()) {
                        if pv.item.anilist_id == anilist_id && pv.episodes.len() <= 1 && !eps.is_empty() {
                            pv.episodes = eps;
                        }
                    }
                }
                AnimeMsg::SeasonsLoaded { gen, seasons } => {
                    if let Some(det) = self.desktop.anime.details.as_mut() {
                        if det.gen == gen {
                            det.loading_seasons = false;
                            if !seasons.is_empty() {
                                det.seasons = seasons;
                            }
                        }
                    }
                }
                AnimeMsg::ShowMetaLoaded { gen, bundle } => {
                    let mut filled_imdb: Option<(u64, Option<String>, bool)> = None;
                    if let Some(det) = self.desktop.anime.details.as_mut() {
                        if det.gen == gen {
                            det.imdb_id = bundle.imdb_id.clone();
                            det.imdb_rating = bundle.imdb_rating;
                            det.is_movie = bundle.is_movie;
                            det.episode_meta = bundle.episodes;
                            filled_imdb = Some((det.item.anilist_id, det.imdb_id.clone(), det.is_movie));
                        }
                    }
                    if let (Some((al_id, imdb, is_mov)), Some(pv)) = (filled_imdb, self.desktop.anime.player_view.as_mut()) {
                        if pv.item.anilist_id == al_id && pv.imdb_id.is_none() {
                            pv.imdb_id = imdb;
                            pv.is_movie = is_mov;
                        }
                    }
                }
                AnimeMsg::StreamsLoaded {
                    gen,
                    episode,
                    dub: loaded_dub,
                    result,
                } => {
                    if let Some(pv) = self.desktop.anime.player_view.as_mut() {
                        if pv.gen == gen {
                            pv.loading_stream = false;
                            let resume_override = pv.resume_pos_override.take();
                            let was_audio_switch = pv.prev_dub_on_switch.take();
                            match result {
                                Ok(streams) => {
                                    pv.dub = loaded_dub;
                                    pv.streams = streams;
                                    pv.selected_stream = 0;
                                    pv.error = None;
                                    let start_secs = resume_override.unwrap_or_else(|| {
                                        self.desktop
                                            .anime
                                            .progress
                                            .get(&(pv.item.anilist_id, episode.clone()))
                                            .filter(|pr| !pr.watched && pr.position_secs > 5.0)
                                            .map(|pr| pr.position_secs)
                                            .unwrap_or(0.0)
                                    });
                                    if let Some(stream) = pv.streams.first().cloned() {
                                        if pv.player.is_none() {
                                            match EmbeddedMpvPlayer::start(ctx.clone()) {
                                                Ok(p) => {
                                                    p.load_stream(stream, start_secs);
                                                    pv.player = Some(p);
                                                    pv.status = None;
                                                }
                                                Err(e) => {
                                                    pv.error = Some(e);
                                                }
                                            }
                                        } else if let Some(p) = &pv.player {
                                            p.load_stream(stream, start_secs);
                                            pv.status = None;
                                        }
                                        if was_audio_switch.is_some() {
                                            let now = ctx.input(|i| i.time);
                                            let mode = if loaded_dub { "DUB" } else { "SUB" };
                                            pv.osd_toast = Some((format!("Switched to {mode}"), now));
                                        }
                                    }
                                }
                                Err(e) => {
                                    if let Some(prev_dub) = was_audio_switch {
                                        // Mid-stream switch failed (e.g., no DUB for this episode): keep current stream playing
                                        pv.dub = prev_dub;
                                        pv.status = None;
                                        let now = ctx.input(|i| i.time);
                                        let tried = if loaded_dub { "DUB" } else { "SUB" };
                                        pv.osd_toast = Some((format!("{tried} unavailable: {e}"), now));
                                    } else {
                                        pv.error = Some(e);
                                    }
                                }
                            }
                        }
                    }
                }
                AnimeMsg::ItemMetaLoaded { gen, item: fetched } => {
                    if let Some(det) = self.desktop.anime.details.as_mut() {
                        if det.gen == gen || det.item.anilist_id == fetched.anilist_id {
                            if det.item.description.is_empty() {
                                det.item.description = fetched.description.clone();
                            }
                            if det.item.score.is_none() {
                                det.item.score = fetched.score;
                            }
                            if det.item.episodes.is_none() {
                                det.item.episodes = fetched.episodes;
                            }
                            if det.item.status.is_empty() {
                                det.item.status = fetched.status.clone();
                            }
                            if det.item.alt_title.is_none() {
                                det.item.alt_title = fetched.alt_title.clone();
                            }
                            if det.item.cover_url.is_empty() {
                                det.item.cover_url = fetched.cover_url.clone();
                            }
                        }
                    }
                    if let Some(pv) = self.desktop.anime.player_view.as_mut() {
                        if pv.item.anilist_id == fetched.anilist_id {
                            if pv.item.description.is_empty() {
                                pv.item.description = fetched.description;
                            }
                            if pv.item.score.is_none() {
                                pv.item.score = fetched.score;
                            }
                            if pv.item.episodes.is_none() {
                                pv.item.episodes = fetched.episodes;
                            }
                            if pv.item.status.is_empty() {
                                pv.item.status = fetched.status;
                            }
                            if pv.item.alt_title.is_none() {
                                pv.item.alt_title = fetched.alt_title;
                            }
                            if pv.item.cover_url.is_empty() {
                                pv.item.cover_url = fetched.cover_url;
                            }
                        }
                    }
                }
                AnimeMsg::DirectStreamResolved {
                    gen,
                    miruro_id,
                    episodes,
                    episode,
                    dub,
                    result,
                } => {
                    if let Some(pv) = self.desktop.anime.player_view.as_mut() {
                        if pv.gen == gen {
                            pv.miruro_id = miruro_id;
                            if !episodes.is_empty() {
                                pv.episodes = episodes;
                            }
                            pv.loading_stream = false;
                            match result {
                                Ok(streams) => {
                                    pv.dub = dub;
                                    pv.streams = streams;
                                    pv.selected_stream = 0;
                                    pv.error = None;
                                    let start_secs = self
                                        .desktop
                                        .anime
                                        .progress
                                        .get(&(pv.item.anilist_id, episode.clone()))
                                        .filter(|pr| !pr.watched && pr.position_secs > 5.0)
                                        .map(|pr| pr.position_secs)
                                        .unwrap_or(0.0);
                                    if let Some(stream) = pv.streams.first().cloned() {
                                        if pv.player.is_none() {
                                            match EmbeddedMpvPlayer::start(ctx.clone()) {
                                                Ok(p) => {
                                                    p.load_stream(stream, start_secs);
                                                    pv.player = Some(p);
                                                    pv.status = None;
                                                }
                                                Err(e) => {
                                                    pv.error = Some(e);
                                                }
                                            }
                                        } else if let Some(p) = &pv.player {
                                            p.load_stream(stream, start_secs);
                                            pv.status = None;
                                        }
                                    }
                                }
                                Err(e) => {
                                    pv.error = Some(e);
                                }
                            }
                        }
                    }
                }
                AnimeMsg::UpdatesLoaded(res) => {
                    self.desktop.anime.updates_loading = false;
                    self.desktop.anime.updates_loaded_once = true;
                    match res {
                        Ok(list) => {
                            self.desktop.anime.updates = list;
                            self.desktop.anime.updates_error = None;
                        }
                        Err(e) => {
                            self.desktop.anime.updates_error = Some(e);
                        }
                    }
                }
                AnimeMsg::ExternalSubsLoaded { gen, result } => {
                    if let Some(pv) = self.desktop.anime.player_view.as_mut() {
                        if pv.sub_gen == gen {
                            pv.sub_loading = false;
                            match result {
                                Ok(subs) => {
                                    pv.sub_results = subs;
                                    pv.sub_error = None;
                                }
                                Err(e) => {
                                    pv.sub_results.clear();
                                    pv.sub_error = Some(e);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    fn ensure_anime_catalog(&mut self, ctx: &Context, force: bool) {
        if !force
            && (self.desktop.anime.catalog.is_some() || self.desktop.anime.catalog_loading)
        {
            return;
        }
        self.desktop.anime.catalog_loading = true;
        self.desktop.anime.catalog_error = None;
        let tx = self.desktop.anime.tx.clone();
        let ctx2 = ctx.clone();
        thread::spawn(move || {
            let _ = tx.send(AnimeMsg::CatalogLoaded(anime::fetch_anime_catalog()));
            ctx2.request_repaint();
        });
    }

    fn trigger_anime_search(&mut self, ctx: &Context) {
        let q = self.desktop.anime.search_query.trim().to_string();
        if !q.is_empty() {
            crate::movies::add_search_history("anime", &q);
            self.desktop.anime.search_history = crate::movies::load_search_history("anime");
        }
        if q.is_empty() {
            self.desktop.anime.search_active_query = None;
            self.desktop.anime.search_results.clear();
            self.desktop.anime.search_loading = false;
            self.desktop.anime.search_error = None;
            return;
        }
        self.desktop.anime.search_gen += 1;
        let gen = self.desktop.anime.search_gen;
        self.desktop.anime.search_active_query = Some(q.clone());
        self.desktop.anime.search_loading = true;
        self.desktop.anime.search_error = None;
        let tx = self.desktop.anime.tx.clone();
        let ctx2 = ctx.clone();
        thread::spawn(move || {
            let _ = tx.send(AnimeMsg::SearchLoaded {
                gen,
                result: anime::fetch_anime_search(&q),
            });
            ctx2.request_repaint();
        });
    }

    fn fetch_next_anime_full_page(&mut self, ctx: &Context, sort: AnimeBrowseSort, reset: bool) {
        if reset {
            self.desktop.anime.full_gen += 1;
            let gen = self.desktop.anime.full_gen;
            self.desktop.anime.full_pages.insert(
                sort,
                FullAnimePage {
                    items: Vec::new(),
                    seen: HashSet::new(),
                    next_page: 1,
                    has_next: true,
                    loading: false,
                    error: None,
                    gen,
                },
            );
        }
        let st = self
            .desktop
            .anime
            .full_pages
            .entry(sort)
            .or_insert_with(|| {
                self.desktop.anime.full_gen += 1;
                FullAnimePage {
                    items: Vec::new(),
                    seen: HashSet::new(),
                    next_page: 1,
                    has_next: true,
                    loading: false,
                    error: None,
                    gen: self.desktop.anime.full_gen,
                }
            });
        if st.loading || !st.has_next {
            return;
        }
        st.loading = true;
        st.error = None;
        let page = st.next_page;
        let gen = st.gen;
        let tx = self.desktop.anime.tx.clone();
        let ctx2 = ctx.clone();
        thread::spawn(move || {
            let _ = tx.send(AnimeMsg::FullPageLoaded {
                sort,
                gen,
                result: anime::fetch_anime_full_page(sort, page),
            });
            ctx2.request_repaint();
        });
    }

    pub(in crate::gui) fn open_anime_details(&mut self, ctx: &Context, item: AnimeItem) {
        let cached_mid = self
            .desktop
            .anime
            .library
            .get(&item.anilist_id)
            .and_then(|e| e.miruro_id.clone());
        let gen = self
            .desktop
            .anime
            .details
            .as_ref()
            .map(|d| d.gen + 1)
            .unwrap_or(1);
        let al_id = item.anilist_id;
        let title = item.title.clone();
        let alt = item.alt_title.clone();
        let mid_c = cached_mid.clone();
        let tx = self.desktop.anime.tx.clone();
        let ctx2 = ctx.clone();
        thread::spawn(move || {
            let resolved = match mid_c {
                Some(m) => Ok(m),
                None => anime::miruro_resolve_show(al_id, &title, alt.as_deref()),
            };
            match resolved {
                Ok(mid) => {
                    let eps = anime::miruro_episodes(&mid);
                    let _ = tx.send(AnimeMsg::EpisodesLoaded {
                        gen,
                        anilist_id: al_id,
                        miruro_id: Some(mid),
                        result: eps,
                    });
                }
                Err(e) => {
                    let _ = tx.send(AnimeMsg::EpisodesLoaded {
                        gen,
                        anilist_id: al_id,
                        miruro_id: None,
                        result: Err(e),
                    });
                }
            }
            ctx2.request_repaint();
        });

        // Fetch seasons chain & IMDb-style episode metadata in parallel
        let tx_s = self.desktop.anime.tx.clone();
        let ctx_s = ctx.clone();
        thread::spawn(move || {
            let seasons = anime::fetch_anime_seasons(al_id);
            let _ = tx_s.send(AnimeMsg::SeasonsLoaded { gen, seasons });
            ctx_s.request_repaint();
        });
        let tx_m = self.desktop.anime.tx.clone();
        let ctx_m = ctx.clone();
        let title_m = item.title.clone();
        let need_item_meta = item.description.is_empty() || item.score.is_none() || item.status.is_empty();
        thread::spawn(move || {
            if need_item_meta {
                if let Some(full_item) = anime::fetch_anime_item_by_id(al_id) {
                    let _ = tx_m.send(AnimeMsg::ItemMetaLoaded { gen, item: full_item });
                    ctx_m.request_repaint();
                }
            }
            let bundle = anime::fetch_show_metadata_with_title(al_id, Some(&title_m));
            let _ = tx_m.send(AnimeMsg::ShowMetaLoaded { gen, bundle });
            ctx_m.request_repaint();
        });

        self.desktop.anime.details = Some(AnimeDetailsState {
            item,
            miruro_id: cached_mid,
            episodes: Vec::new(),
            loading_episodes: true,
            seasons: Vec::new(),
            loading_seasons: true,
            episode_meta: HashMap::new(),
            imdb_id: None,
            imdb_rating: None,
            is_movie: false,
            ep_filter: 0,
            error: None,
            dub: false,
            gen,
        });
    }

    fn switch_anime_season(&mut self, ctx: &Context, season: AnimeSeason) {
        let existing_seasons = self
            .desktop
            .anime
            .details
            .as_ref()
            .map(|d| d.seasons.clone())
            .unwrap_or_default();
        let existing_dub = self
            .desktop
            .anime
            .details
            .as_ref()
            .map(|d| d.dub)
            .unwrap_or(false);
        let item = season.to_anime_item();
        let cached_mid = self
            .desktop
            .anime
            .library
            .get(&item.anilist_id)
            .and_then(|e| e.miruro_id.clone());
        let gen = self
            .desktop
            .anime
            .details
            .as_ref()
            .map(|d| d.gen + 1)
            .unwrap_or(1);
        let al_id = item.anilist_id;
        let title = item.title.clone();
        let alt = item.alt_title.clone();
        let mid_c = cached_mid.clone();
        let tx = self.desktop.anime.tx.clone();
        let ctx2 = ctx.clone();
        thread::spawn(move || {
            let resolved = match mid_c {
                Some(m) => Ok(m),
                None => anime::miruro_resolve_show(al_id, &title, alt.as_deref()),
            };
            match resolved {
                Ok(mid) => {
                    let eps = anime::miruro_episodes(&mid);
                    let _ = tx.send(AnimeMsg::EpisodesLoaded {
                        gen,
                        anilist_id: al_id,
                        miruro_id: Some(mid),
                        result: eps,
                    });
                }
                Err(e) => {
                    let _ = tx.send(AnimeMsg::EpisodesLoaded {
                        gen,
                        anilist_id: al_id,
                        miruro_id: None,
                        result: Err(e),
                    });
                }
            }
            ctx2.request_repaint();
        });
        let tx_m = self.desktop.anime.tx.clone();
        let ctx_m = ctx.clone();
        let title_m = item.title.clone();
        let need_item_meta = item.description.is_empty() || item.score.is_none() || item.status.is_empty();
        thread::spawn(move || {
            if need_item_meta {
                if let Some(full_item) = anime::fetch_anime_item_by_id(al_id) {
                    let _ = tx_m.send(AnimeMsg::ItemMetaLoaded { gen, item: full_item });
                    ctx_m.request_repaint();
                }
            }
            let bundle = anime::fetch_show_metadata_with_title(al_id, Some(&title_m));
            let _ = tx_m.send(AnimeMsg::ShowMetaLoaded { gen, bundle });
            ctx_m.request_repaint();
        });

        self.desktop.anime.details = Some(AnimeDetailsState {
            item,
            miruro_id: cached_mid,
            episodes: Vec::new(),
            loading_episodes: true,
            seasons: existing_seasons,
            loading_seasons: false,
            episode_meta: HashMap::new(),
            imdb_id: None,
            imdb_rating: None,
            is_movie: false,
            ep_filter: 0,
            error: None,
            dub: existing_dub,
            gen,
        });
    }

    fn start_anime_episode(
        &mut self,
        ctx: &Context,
        item: AnimeItem,
        miruro_id: String,
        episodes: Vec<String>,
        ep_no: String,
        dub: bool,
    ) {
        let existing_player = self
            .desktop
            .anime
            .player_view
            .as_mut()
            .and_then(|pv| pv.player.take());
        let gen = self
            .desktop
            .anime
            .player_view
            .as_ref()
            .map(|pv| pv.gen + 1)
            .unwrap_or(1);

        let mid_c = miruro_id.clone();
        let ep_c = ep_no.clone();
        let tx = self.desktop.anime.tx.clone();
        let ctx2 = ctx.clone();
        thread::spawn(move || {
            let res = anime::miruro_streams(&mid_c, &ep_c, dub);
            let _ = tx.send(AnimeMsg::StreamsLoaded {
                gen,
                episode: ep_c,
                dub,
                result: res,
            });
            ctx2.request_repaint();
        });

        let (episode_title, imdb_id, is_movie, season_num) = self
            .desktop
            .anime
            .details
            .as_ref()
            .map(|d| {
                let ep_t = d
                    .episode_meta
                    .get(&ep_no)
                    .map(|m| m.title.clone())
                    .filter(|t| !t.is_empty());
                let s_num = d
                    .seasons
                    .iter()
                    .find(|s| s.anilist_id == item.anilist_id)
                    .and_then(|s| s.short_label.strip_prefix("Season "))
                    .and_then(|n| n.parse::<u32>().ok())
                    .unwrap_or(1);
                (ep_t, d.imdb_id.clone(), d.is_movie, s_num)
            })
            .unwrap_or((None, None, false, 1));
        let now = ctx.input(|i| i.time);
        self.desktop.anime.player_view = Some(AnimePlayerView {
            item,
            miruro_id,
            episodes,
            current_episode: ep_no,
            episode_title,
            dub,
            streams: Vec::new(),
            selected_stream: 0,
            loading_stream: true,
            error: None,
            status: Some("Resolving stream…".to_string()),
            gen,
            player: existing_player,
            texture: None,
            last_frame_seq: 0,
            last_video_size: (0, 0),
            last_mouse_move: now,
            last_progress_save: now,
            seek_drag: None,
            osd_toast: None,
            stream_menu_open: false,
            imdb_id,
            is_movie,
            season_num,
            sub_menu_open: false,
            sub_loading: false,
            sub_results: Vec::new(),
            sub_error: None,
            sub_filter: String::new(),
            sub_active_id: None,
            custom_sub_url: String::new(),
            sub_gen: 0,
            resume_pos_override: None,
            prev_dub_on_switch: None,
            opened_from_details: self.desktop.anime.details.is_some(),
            fullscreen: false,
            active_sub_path: None,
            local_sub_rx: None,
            sub_browser_open: false,
            sub_browser_dir: default_sub_browser_dir(),
            sub_browser_filter: String::new(),
            external_active: false,
            external_player_label: String::new(),
            auto_ext_launched: false,
        });
    }

    fn fetch_anime_updates(&mut self, ctx: &Context, force: bool) {
        if self.desktop.anime.updates_loading {
            return;
        }
        if !force && self.desktop.anime.updates_loaded_once {
            return;
        }
        let ids: Vec<u64> = self.desktop.anime.library.keys().copied().collect();
        if ids.is_empty() {
            self.desktop.anime.updates.clear();
            self.desktop.anime.updates_loaded_once = true;
            self.desktop.anime.updates_error = None;
            return;
        }
        self.desktop.anime.updates_loading = true;
        self.desktop.anime.updates_error = None;
        let tx = self.desktop.anime.tx.clone();
        let ctx2 = ctx.clone();
        thread::spawn(move || {
            let res = anime::fetch_watchlist_updates(&ids);
            let _ = tx.send(AnimeMsg::UpdatesLoaded(res));
            ctx2.request_repaint();
        });
    }

    fn trigger_external_sub_search(&mut self, ctx: &Context) {
        self.desktop.anime.sub_gen += 1;
        let gen = self.desktop.anime.sub_gen;
        let Some(pv) = self.desktop.anime.player_view.as_mut() else {
            return;
        };
        pv.sub_gen = gen;
        pv.sub_loading = true;
        pv.sub_error = None;
        let al_id = pv.item.anilist_id;
        let title = pv.item.title.clone();
        let imdb_id = pv.imdb_id.clone();
        let season_num = pv.season_num;
        let ep = pv.current_episode.clone();
        let is_movie = pv.is_movie;
        let tx = self.desktop.anime.tx.clone();
        let ctx2 = ctx.clone();
        thread::spawn(move || {
            let res = anime::search_external_subtitles(
                al_id,
                Some(&title),
                imdb_id.as_deref(),
                season_num,
                &ep,
                is_movie,
            );
            let _ = tx.send(AnimeMsg::ExternalSubsLoaded { gen, result: res });
            ctx2.request_repaint();
        });
    }

    // ---------------------------------------------------------------- Main Anime Workspace Router

    pub(in crate::gui) fn anime_workspace_screen(&mut self, ui: &mut Ui, ctx: &Context) {
        self.poll_anime_messages(ctx);
        let p = self.pal();

        if self.desktop.anime.player_view.is_some() {
            self.anime_player_screen(ui, ctx, &p);
            return;
        }
        if self.desktop.anime.details.is_some() {
            self.anime_details_screen(ui, ctx, &p);
            self.currently_watching_overlay(ctx, &p);
            return;
        }
        match self.desktop.anime.tab {
            AnimeTab::Home => {
                if let Some(sort) = self.desktop.anime.full_sort {
                    self.anime_full_catalog_screen(ui, ctx, &p, sort);
                } else {
                    self.anime_home_screen(ui, ctx, &p);
                }
            }
            AnimeTab::Watchlist => self.anime_watchlist_screen(ui, ctx, &p),
            AnimeTab::Updates => self.anime_updates_screen(ui, ctx, &p),
            AnimeTab::History => self.anime_history_screen(ui, ctx, &p),
        }
        self.currently_watching_overlay(ctx, &p);
    }

    fn anime_card(
        &mut self,
        ui: &mut Ui,
        ctx: &Context,
        p: &Palette,
        rect: Rect,
        cover_h: f32,
        item: &AnimeItem,
        id_salt: impl std::hash::Hash,
    ) -> bool {
        let cover = self.url_cover(ctx, &item.cover_url);
        let resp = ui.interact(rect, ui.id().with(id_salt), Sense::click());
        let hovered = resp.hovered();
        let cover_rect = Rect::from_min_size(rect.min, vec2(rect.width(), cover_h));
        ui_theme::paint_cover(ui, p, cover_rect, cover.as_ref(), &item.title, 10.);
        if hovered {
            ui.painter()
                .rect_stroke(cover_rect, 10., egui::Stroke::new(2., p.primary));
        }
        if let Some(sc) = item.score {
            let badge = Rect::from_min_size(cover_rect.min + vec2(6., 6.), vec2(38., 20.));
            ui.painter()
                .rect_filled(badge, 6., Color32::from_black_alpha(185));
            ui.painter().text(
                badge.center(),
                Align2::CENTER_CENTER,
                format!("{sc}%"),
                font_bold(11.),
                Color32::WHITE,
            );
        }
        if let Some(eps) = item.episodes {
            let ep_badge = Rect::from_min_size(
                egui::pos2(cover_rect.right() - 48., cover_rect.top() + 6.),
                vec2(42., 20.),
            );
            ui.painter()
                .rect_filled(ep_badge, 6., Color32::from_black_alpha(185));
            ui.painter().text(
                ep_badge.center(),
                Align2::CENTER_CENTER,
                format!("{eps} ep"),
                font_medium(10.5),
                Color32::WHITE,
            );
        }
        let font = font_medium(13.);
        let title_rect = Rect::from_min_max(
            egui::pos2(rect.left(), cover_rect.bottom() + 6.),
            egui::pos2(rect.right(), rect.bottom()),
        );
        let mut job = egui::text::LayoutJob::simple(
            item.title.clone(),
            font,
            p.on_surface,
            (rect.width() - 2.).max(40.),
        );
        job.wrap.max_rows = 2;
        job.wrap.overflow_character = Some('…');
        let galley = ctx.fonts(|f| f.layout_job(job));
        ui.painter()
            .with_clip_rect(title_rect)
            .galley(title_rect.min, galley, p.on_surface);
        resp.clicked()
    }

    // ---------------------------------------------------------------- Anime Home

    fn anime_home_screen(&mut self, parent_ui: &mut Ui, ctx: &Context, p: &Palette) {
        self.ensure_anime_catalog(ctx, false);

        let rect = parent_ui.available_rect_before_wrap();
        let pad_x = ((rect.width() - 1220.) / 2.).max(24.);
        let content_rect = Rect::from_min_max(
            egui::pos2(rect.left() + pad_x, rect.top() + 18.),
            egui::pos2(rect.right() - pad_x, rect.bottom()),
        );
        let mut ui = parent_ui.new_child(egui::UiBuilder::new().max_rect(content_rect));

        let mut submit_search = false;
        let mut clear_search = false;
        let mut refresh_now = false;
        let mut open_more: Option<AnimeBrowseSort> = None;
        let mut clicked_item: Option<AnimeItem> = None;
        let focus_search = ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::F));

        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Anime")
                    .font(font_bold(26.))
                    .color(p.on_surface),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icon_button(ui, p, Icon::Refresh, "Refresh anime catalog").clicked() {
                    refresh_now = true;
                }
                ui.add_space(6.);
                if m3_button(ui, p, ButtonKind::Tonal, "More", Some(Icon::ArrowRight), true)
                    .clicked()
                {
                    open_more = Some(AnimeBrowseSort::Popularity);
                }
                ui.add_space(10.);
                let sw = (ui.available_width() - 12.).clamp(180., 340.);
                ui.allocate_ui_with_layout(
                    vec2(sw, 40.),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        let resp = ui_theme::search_field(
                            ui,
                            p,
                            &mut self.desktop.anime.search_query,
                            "Search anime  ·  Ctrl+F",
                            sw,
                        );
                        if focus_search {
                            resp.request_focus();
                        }
                        if resp.gained_focus()
                            || (resp.clicked() && !self.desktop.anime.search_history.is_empty())
                        {
                            self.desktop.anime.search_hist_open = true;
                        }
                        if (resp.has_focus() || resp.lost_focus())
                            && ui.input(|i| i.key_pressed(egui::Key::Enter))
                        {
                            submit_search = true;
                            self.desktop.anime.search_hist_open = false;
                        }
                        if let Some(picked) = super::movies_ui::show_search_history_dropdown(
                            ctx,
                            p,
                            resp.rect,
                            "anime_search",
                            "anime",
                            &mut self.desktop.anime.search_hist_open,
                            &mut self.desktop.anime.search_history,
                        ) {
                            self.desktop.anime.search_query = picked;
                            submit_search = true;
                        }
                        if self.desktop.anime.search_query.is_empty()
                            && self.desktop.anime.search_active_query.is_some()
                        {
                            clear_search = true;
                        }
                    },
                );
            });
        });
        ui.add_space(6.);
        divider(&mut ui, p);
        ui.add_space(10.);

        if clear_search {
            self.desktop.anime.search_query.clear();
            self.desktop.anime.search_active_query = None;
            self.desktop.anime.search_results.clear();
            self.desktop.anime.search_loading = false;
            self.desktop.anime.search_error = None;
        }
        if submit_search {
            self.trigger_anime_search(ctx);
        }
        if refresh_now {
            if self.desktop.anime.search_active_query.is_some() {
                self.trigger_anime_search(ctx);
            } else {
                self.ensure_anime_catalog(ctx, true);
            }
        }
        if let Some(sort) = open_more {
            self.desktop.anime.full_sort = Some(sort);
            return;
        }

        // Search results mode
        if let Some(active_q) = self.desktop.anime.search_active_query.clone() {
            let s_loading = self.desktop.anime.search_loading;
            let s_err = self.desktop.anime.search_error.clone();
            let s_items = self.desktop.anime.search_results.clone();
            let mut clear_btn = false;
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("Search results: '{active_q}'"))
                        .font(font_bold(17.))
                        .color(p.on_surface),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if m3_button(ui, p, ButtonKind::Text, "Clear search", Some(Icon::Close), true)
                        .clicked()
                    {
                        clear_btn = true;
                    }
                });
            });
            ui.add_space(8.);
            ScrollArea::vertical()
                .id_salt("anime_search_scroll")
                .auto_shrink([false, false])
                .show(&mut ui, |ui| {
                    if s_loading && s_items.is_empty() {
                        ui.add_space(48.);
                        ui.vertical_centered(|ui| {
                            ui.spinner();
                            ui.add_space(10.);
                            text(ui, "Searching anime…", 15., p.on_surface_variant);
                        });
                    } else if let Some(err) = s_err {
                        text(ui, &err, 14., p.error);
                    } else if s_items.is_empty() {
                        ui.add_space(48.);
                        ui.vertical_centered(|ui| {
                            text(ui, "No matching anime found.", 15., p.on_surface_variant);
                        });
                    } else {
                        self.render_anime_grid(
                            ui,
                            ctx,
                            p,
                            &s_items,
                            "anime_search",
                            &mut clicked_item,
                        );
                    }
                });
            if clear_btn {
                self.desktop.anime.search_query.clear();
                self.desktop.anime.search_active_query = None;
                self.desktop.anime.search_results.clear();
            }
            if let Some(item) = clicked_item {
                self.open_anime_details(ctx, item);
            }
            return;
        }

        // Default shelves view
        let cat = self.desktop.anime.catalog.clone();
        let loading = self.desktop.anime.catalog_loading;
        let err = self.desktop.anime.catalog_error.clone();

        let scroll_top = ui.cursor().top();
        let scroll_rect = Rect::from_min_max(
            egui::pos2(rect.left(), scroll_top),
            egui::pos2(rect.right() - 2.0, rect.bottom()),
        );
        let mut scroll_ui = parent_ui.new_child(egui::UiBuilder::new().max_rect(scroll_rect));
        ScrollArea::vertical()
            .id_salt("anime_home_scroll")
            .auto_shrink([false, false])
            .show(&mut scroll_ui, |ui| {
                egui::Frame::none()
                    .inner_margin(egui::Margin {
                        left: pad_x,
                        right: (pad_x - 10.0).max(16.0),
                        top: 0.0,
                        bottom: 24.0,
                    })
                    .show(ui, |ui| {
                if let Some(cat_data) = cat {
                    // Netflix-style Trending Hero Carousel (true horizontal bannerImage + smooth slide/fade transition + native rounded clipping)
                    let mut hero_items: Vec<AnimeItem> = cat_data
                        .trending
                        .iter()
                        .filter(|it| it.banner_url.as_deref().map(|s| !s.is_empty()).unwrap_or(false))
                        .take(8)
                        .cloned()
                        .collect();
                    if hero_items.len() < 3 {
                        for it in cat_data.famous.iter() {
                            if hero_items.len() >= 8 {
                                break;
                            }
                            if it.banner_url.as_deref().map(|s| !s.is_empty()).unwrap_or(false)
                                && !hero_items.iter().any(|h| h.anilist_id == it.anilist_id)
                            {
                                hero_items.push(it.clone());
                            }
                        }
                    }
                    if hero_items.is_empty() {
                        hero_items = cat_data.trending.iter().take(6).cloned().collect();
                    }

                    if !hero_items.is_empty() {
                        let hero_count = hero_items.len();
                        let state_id = ui.id().with("anime_hero_idx");
                        let prev_id = ui.id().with("anime_hero_prev_idx");
                        let timer_id = ui.id().with("anime_hero_last_t");
                        let anim_t_id = ui.id().with("anime_hero_anim_start");
                        let dir_id = ui.id().with("anime_hero_slide_dir");

                        let now = ctx.input(|i| i.time);
                        let mut active_idx: usize = ctx.data_mut(|d| d.get_temp(state_id).unwrap_or(0)) % hero_count;
                        let mut prev_idx: usize = ctx.data_mut(|d| d.get_temp(prev_id).unwrap_or(active_idx)) % hero_count;
                        let mut last_t: f64 = ctx.data_mut(|d| d.get_temp(timer_id).unwrap_or(now));
                        let mut anim_start: f64 = ctx.data_mut(|d| d.get_temp(anim_t_id).unwrap_or(-10.0));
                        let mut slide_dir: f32 = ctx.data_mut(|d| d.get_temp(dir_id).unwrap_or(1.0));

                        let hero_w = ui.available_width().max(320.0);
                        let hero_h = 316.0_f32;
                        let (hero_r, _) = ui.allocate_exact_size(vec2(hero_w, hero_h), Sense::hover());
                        let pointer_pos = ctx.input(|i| i.pointer.hover_pos());
                        let hero_hovered = pointer_pos.map(|pp| hero_r.contains(pp)).unwrap_or(false);

                        // Auto-advance every 7 seconds when not hovered
                        if !hero_hovered && hero_count > 1 && (now - last_t) >= 7.0 {
                            prev_idx = active_idx;
                            active_idx = (active_idx + 1) % hero_count;
                            last_t = now;
                            anim_start = now;
                            slide_dir = 1.0;
                        }

                        // Pre-declare control rects so we can route clicks cleanly (fixes arrows & dots!)
                        let rounding = egui::Rounding::same(16.0);
                        let lx = hero_r.left() + 34.0;
                        let btn_y = hero_r.bottom() - 62.0;
                        let watch_r = Rect::from_min_size(egui::pos2(lx, btn_y), vec2(128.0, 38.0));
                        let info_r = Rect::from_min_size(egui::pos2(watch_r.right() + 10.0, btn_y), vec2(112.0, 38.0));
                        let l_arr = Rect::from_center_size(egui::pos2(hero_r.left() + 20.0, hero_r.center().y), vec2(32.0, 48.0));
                        let r_arr = Rect::from_center_size(egui::pos2(hero_r.right() - 20.0, hero_r.center().y), vec2(32.0, 48.0));

                        let dot_gap = 13.0_f32;
                        let total_dw = (hero_count as f32 - 1.0) * dot_gap;
                        let dx0 = hero_r.center().x - total_dw * 0.5;
                        let dy = hero_r.bottom() - 14.0;

                        let mut nav_clicked = false;

                        // Register background card click FIRST (bottom of egui hit-test stack)
                        let card_resp = ui.interact(hero_r, ui.id().with("hero_bg_click"), Sense::click());

                        // Register Watch Now / More Info buttons ABOVE card
                        let watch_resp = ui.interact(watch_r, ui.id().with("hero_watch_btn"), Sense::click());
                        let info_resp = ui.interact(info_r, ui.id().with("hero_info_btn"), Sense::click());

                        // Register arrows & dots LAST so they sit ON TOP and always receive clicks
                        let lr = ui.interact(l_arr, ui.id().with("hero_prev_btn"), Sense::click());
                        let rr = ui.interact(r_arr, ui.id().with("hero_next_btn"), Sense::click());
                        if hero_count > 1 {
                            if lr.clicked() {
                                prev_idx = active_idx;
                                active_idx = (active_idx + hero_count - 1) % hero_count;
                                last_t = now;
                                anim_start = now;
                                slide_dir = -1.0;
                                nav_clicked = true;
                            }
                            if rr.clicked() {
                                prev_idx = active_idx;
                                active_idx = (active_idx + 1) % hero_count;
                                last_t = now;
                                anim_start = now;
                                slide_dir = 1.0;
                                nav_clicked = true;
                            }
                        }

                        let mut dot_resps = Vec::with_capacity(hero_count);
                        for i in 0..hero_count {
                            let c = egui::pos2(dx0 + i as f32 * dot_gap, dy);
                            let dr = Rect::from_center_size(c, vec2(16.0, 16.0));
                            let dresp = ui.interact(dr, ui.id().with(("hero_dot_btn", i)), Sense::click());
                            if dresp.clicked() && i != active_idx {
                                prev_idx = active_idx;
                                slide_dir = if i > active_idx { 1.0 } else { -1.0 };
                                active_idx = i;
                                last_t = now;
                                anim_start = now;
                                nav_clicked = true;
                            }
                            dot_resps.push((c, dresp));
                        }

                        // Animation progress (0.0 -> 1.0 over 0.38s cubic ease-out)
                        let anim_dur = 0.38_f64;
                        let raw_t = ((now - anim_start) / anim_dur).clamp(0.0, 1.0) as f32;
                        let eased = 1.0 - (1.0 - raw_t).powi(3);
                        let animating = raw_t < 1.0 && prev_idx != active_idx;
                        if animating {
                            ctx.request_repaint();
                        } else {
                            ctx.request_repaint_after(std::time::Duration::from_secs(1));
                        }

                        let painter = ui.painter_at(hero_r);
                        painter.rect_filled(hero_r, rounding, Color32::from_rgb(13, 15, 20));

                        // Helper closure to paint a horizontal banner image clipped to exact rounded corners
                        let paint_banner = |ui: &Ui, tex: &egui::TextureHandle, rect: Rect, alpha_mul: f32, shift_x: f32| {
                            let tsize = tex.size_vec2();
                            let aspect_img = (tsize.x / tsize.y.max(1.0)).max(0.1);
                            let aspect_box = (rect.width() / rect.height().max(1.0)).max(0.1);
                            let mut uv = if aspect_img > aspect_box {
                                let w = aspect_box / aspect_img;
                                let x0 = (1.0 - w) * 0.5;
                                Rect::from_min_max(egui::pos2(x0, 0.0), egui::pos2(x0 + w, 1.0))
                            } else {
                                let h = aspect_img / aspect_box;
                                let y0 = (1.0 - h) * 0.35;
                                Rect::from_min_max(egui::pos2(0.0, y0), egui::pos2(1.0, (y0 + h).min(1.0)))
                            };
                            // Subtle horizontal parallax shift during slide transition (stays inside rounded bounds!)
                            let uv_shift = (shift_x / rect.width().max(1.0)) * uv.width() * 0.25;
                            let uv_min_x = (uv.min.x + uv_shift).clamp(0.0, 1.0 - uv.width());
                            uv = Rect::from_min_size(egui::pos2(uv_min_x, uv.min.y), uv.size());
                            let a = (alpha_mul.clamp(0.0, 1.0) * 255.0) as u8;
                            egui::Image::new((tex.id(), tsize))
                                .uv(uv)
                                .rounding(rounding)
                                .tint(Color32::from_white_alpha(a))
                                .paint_at(ui, rect);
                        };

                        let cur = &hero_items[active_idx];
                        let prev_item = &hero_items[prev_idx];

                        if animating {
                            let p_url = prev_item.banner_url.as_deref().filter(|s| !s.is_empty()).unwrap_or(&prev_item.cover_url);
                            if let Some(ptex) = self.url_banner(ctx, p_url) {
                                paint_banner(ui, &ptex, hero_r, 1.0 - eased, slide_dir * eased * 80.0);
                            }
                        }
                        let c_url = cur.banner_url.as_deref().filter(|s| !s.is_empty()).unwrap_or(&cur.cover_url);
                        if let Some(ctex) = self.url_banner(ctx, c_url) {
                            let in_alpha = if animating { eased } else { 1.0 };
                            let in_shift = if animating { -slide_dir * (1.0 - eased) * 80.0 } else { 0.0 };
                            paint_banner(ui, &ctex, hero_r, in_alpha, in_shift);
                        }

                        // Smooth left/bottom/right rounded-corner scrim (extends cleanly to exact right edge)
                        super::movies_ui::paint_hero_scrim_smooth(&painter, hero_r, rounding.nw);

                        // Subtle outer rounded border (no white-ish corner halo on dark backgrounds)
                        painter.rect_stroke(hero_r, rounding, egui::Stroke::new(1.0_f32, Color32::from_white_alpha(10)));

                        // Text slide/fade offset
                        let text_alpha = if animating { (0.25 + 0.75 * eased).clamp(0.0, 1.0) } else { 1.0 };
                        let text_shift = if animating { slide_dir * (1.0 - eased) * 18.0 } else { 0.0 };
                        let tx = lx + text_shift;
                        let ta = (text_alpha * 255.0) as u8;
                        let max_tw = (hero_w * 0.45).clamp(240.0, 480.0);

                        // Kicker: "C" accent badge + "TRENDING SERIES"
                        let badge_r = Rect::from_min_size(egui::pos2(tx, hero_r.top() + 34.0), vec2(18.0, 18.0));
                        painter.rect_filled(badge_r, 4.0, Palette::alpha(p.primary, ta));
                        painter.text(badge_r.center(), Align2::CENTER_CENTER, "C", font_bold(11.5), Palette::alpha(p.on_primary, ta));
                        painter.text(
                            egui::pos2(badge_r.right() + 7.0, badge_r.center().y),
                            Align2::LEFT_CENTER,
                            "TRENDING SERIES",
                            font_bold(10.5),
                            Color32::from_white_alpha((0.8 * text_alpha * 255.0) as u8),
                        );

                        // Hero Title
                        let h_font = font_bold(30.0);
                        let h_title = ui_theme::ellipsize(ctx, &cur.title, &h_font, max_tw);
                        painter.text(
                            egui::pos2(tx, hero_r.top() + 82.0),
                            Align2::LEFT_CENTER,
                            h_title,
                            h_font,
                            Color32::from_white_alpha(ta),
                        );

                        // Human-readable metadata row
                        let nice_status = match cur.status.as_str() {
                            "RELEASING" => "Airing Now",
                            "NOT_YET_RELEASED" => "Coming Soon",
                            "FINISHED" => "Finished",
                            "CANCELLED" => "Cancelled",
                            "HIATUS" => "On Hiatus",
                            other => other,
                        };
                        let mut meta_parts: Vec<String> = Vec::new();
                        if let Some(sc) = cur.score {
                            meta_parts.push(format!("★ {:.1}", sc as f32 / 10.0));
                        }
                        if let Some(ep) = cur.episodes {
                            meta_parts.push(format!("{ep} ep"));
                        }
                        if !nice_status.is_empty() {
                            meta_parts.push(nice_status.to_string());
                        }
                        painter.text(
                            egui::pos2(tx, hero_r.top() + 114.0),
                            Align2::LEFT_CENTER,
                            meta_parts.join("  ·  "),
                            font_medium(12.5),
                            Color32::from_white_alpha((0.85 * text_alpha * 255.0) as u8),
                        );

                        // Short description
                        let desc_clean = cur.description.trim();
                        if !desc_clean.is_empty() {
                            let snippet: String = desc_clean.chars().take(165).collect();
                            let snippet = if desc_clean.chars().count() > 165 {
                                format!("{}…", snippet.trim_end())
                            } else {
                                snippet
                            };
                            let d_col = Color32::from_white_alpha((0.78 * text_alpha * 255.0) as u8);
                            let galley = ctx.fonts(|f| f.layout(snippet, font_regular(13.0), d_col, max_tw));
                            painter.galley(egui::pos2(tx, hero_r.top() + 136.0), galley, d_col);
                        }

                        // Action pill buttons
                        painter.rect_filled(
                            watch_r,
                            19.0,
                            if watch_resp.hovered() { Color32::from_rgb(232, 232, 232) } else { Color32::WHITE },
                        );
                        painter.text(watch_r.center(), Align2::CENTER_CENTER, "▶  Watch Now", font_bold(13.0), Color32::from_rgb(16, 18, 24));

                        painter.rect_filled(
                            info_r,
                            19.0,
                            if info_resp.hovered() { Color32::from_white_alpha(68) } else { Color32::from_white_alpha(40) },
                        );
                        painter.text(info_r.center(), Align2::CENTER_CENTER, "More Info", font_bold(13.0), Color32::WHITE);

                        // Bottom-right status pill badge
                        let badge_txt = if cur.status == "RELEASING" {
                            "Releasing Now".to_string()
                        } else if cur.status == "NOT_YET_RELEASED" {
                            "Coming Soon".to_string()
                        } else if let Some(ep) = cur.episodes {
                            format!("{ep} Episodes")
                        } else {
                            "Trending Now".to_string()
                        };
                        let bg_g = ctx.fonts(|f| f.layout_no_wrap(badge_txt, font_medium(11.5), Color32::WHITE));
                        let bp_r = Rect::from_min_size(
                            egui::pos2(hero_r.right() - bg_g.size().x - 42.0, hero_r.bottom() - 48.0),
                            vec2(bg_g.size().x + 22.0, 26.0),
                        );
                        painter.rect_filled(bp_r, 8.0, Color32::from_rgba_unmultiplied(15, 17, 23, 215));
                        painter.rect_stroke(bp_r, 8.0, egui::Stroke::new(1.0, Color32::from_white_alpha(35)));
                        painter.galley(bp_r.center() - bg_g.size() * 0.5, bg_g, Color32::WHITE);

                        // Always-visible sleek arrows (brighten on hover)
                        if hero_count > 1 {
                            let la = if lr.hovered() { 185 } else if hero_hovered { 120 } else { 70 };
                            let ra = if rr.hovered() { 185 } else if hero_hovered { 120 } else { 70 };
                            painter.rect_filled(l_arr, 10.0, Color32::from_black_alpha(la));
                            painter.rect_filled(r_arr, 10.0, Color32::from_black_alpha(ra));
                            painter.text(l_arr.center(), Align2::CENTER_CENTER, "‹", font_bold(24.0), Color32::WHITE);
                            painter.text(r_arr.center(), Align2::CENTER_CENTER, "›", font_bold(24.0), Color32::WHITE);
                            if lr.hovered() || rr.hovered() {
                                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                            }
                        }

                        // Indicator dots
                        for (i, (c, dresp)) in dot_resps.iter().enumerate() {
                            if i == active_idx {
                                painter.rect_filled(
                                    Rect::from_center_size(*c, vec2(16.0, 6.0)),
                                    3.0,
                                    p.primary,
                                );
                            } else {
                                painter.circle_filled(
                                    *c,
                                    3.0,
                                    Color32::from_white_alpha(if dresp.hovered() { 200 } else { 105 }),
                                );
                            }
                            if dresp.hovered() {
                                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                            }
                        }

                        ctx.data_mut(|d| {
                            d.insert_temp(state_id, active_idx);
                            d.insert_temp(prev_id, prev_idx);
                            d.insert_temp(timer_id, last_t);
                            d.insert_temp(anim_t_id, anim_start);
                            d.insert_temp(dir_id, slide_dir);
                        });

                        if !nav_clicked && (watch_resp.clicked() || info_resp.clicked() || card_resp.clicked()) {
                            clicked_item = Some(cur.clone());
                        }
                        if watch_resp.hovered() || info_resp.hovered() {
                            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        ui.add_space(22.0);
                    }

                    let shelves = [
                        ("Famous", &cat_data.famous, "famous", AnimeBrowseSort::Popularity),
                        ("Currently Airing", &cat_data.airing, "airing", AnimeBrowseSort::Airing),
                        ("Trending", &cat_data.trending, "trending", AnimeBrowseSort::Trending),
                        ("Newest", &cat_data.newest, "newest", AnimeBrowseSort::Newest),
                    ];
                    for (title, items, salt, sort_kind) in shelves {
                        if items.is_empty() {
                            continue;
                        }
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(title)
                                    .font(font_bold(18.))
                                    .color(p.on_surface),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if m3_button(ui, p, ButtonKind::Text, "See all", None, true)
                                    .clicked()
                                {
                                    open_more = Some(sort_kind);
                                }
                            });
                        });
                        ui.add_space(6.);
                        ScrollArea::horizontal()
                            .id_salt(("anime_shelf", salt))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 14.;
                                    for (i, item) in items.iter().enumerate() {
                                        let (r, _) = ui.allocate_exact_size(
                                            vec2(146., 250.),
                                            Sense::hover(),
                                        );
                                        if self.anime_card(
                                            ui,
                                            ctx,
                                            p,
                                            r,
                                            206.,
                                            item,
                                            ("anime_shelf_card", salt, i),
                                        ) {
                                            clicked_item = Some(item.clone());
                                        }
                                    }
                                });
                            });
                        ui.add_space(16.);
                    }
                } else if loading {
                    ui.add_space(64.);
                    ui.vertical_centered(|ui| {
                        ui.spinner();
                        ui.add_space(10.);
                        text(ui, "Loading anime catalog…", 15., p.on_surface_variant);
                    });
                } else if let Some(e) = err {
                    ui.add_space(48.);
                    ui.vertical_centered(|ui| {
                        text(ui, &e, 14., p.error);
                    });
                }
                    });
            });

        if let Some(sort) = open_more {
            self.desktop.anime.full_sort = Some(sort);
        }
        if let Some(item) = clicked_item {
            self.open_anime_details(ctx, item);
        }
    }

    fn render_anime_grid(
        &mut self,
        ui: &mut Ui,
        ctx: &Context,
        p: &Palette,
        items: &[AnimeItem],
        salt: &str,
        clicked_item: &mut Option<AnimeItem>,
    ) {
        let avail_w = (ui.available_width() - 10.).max(320.);
        let card_w = 152.0_f32;
        let cover_h = 216.0_f32;
        let card_h = cover_h + 44.0_f32;
        let gap = 16.0_f32;
        let cols = ((avail_w + gap) / (card_w + gap)).floor().max(2.0) as usize;
        let grid_w = cols as f32 * card_w + (cols.saturating_sub(1)) as f32 * gap;
        let left_pad = ((avail_w - grid_w) * 0.5).max(0.0);
        let row_h = card_h + gap;
        for (row_idx, row_items) in items.chunks(cols).enumerate() {
            let (row_rect, _) = ui.allocate_exact_size(vec2(avail_w, row_h), Sense::hover());
            if !ui.is_rect_visible(row_rect) {
                continue;
            }
            for (col_idx, item) in row_items.iter().enumerate() {
                let x = row_rect.left() + left_pad + col_idx as f32 * (card_w + gap);
                let card_rect =
                    Rect::from_min_size(egui::pos2(x, row_rect.top()), vec2(card_w, card_h));
                if self.anime_card(
                    ui,
                    ctx,
                    p,
                    card_rect,
                    cover_h,
                    item,
                    (salt, row_idx, col_idx, item.anilist_id),
                ) {
                    *clicked_item = Some(item.clone());
                }
            }
        }
    }

    fn anime_full_catalog_screen(
        &mut self,
        ui: &mut Ui,
        ctx: &Context,
        p: &Palette,
        mut sort: AnimeBrowseSort,
    ) {
        let rect = ui.available_rect_before_wrap();
        let pad_x = ((rect.width() - 1260.) / 2.).max(24.);
        let content_rect = Rect::from_min_max(
            egui::pos2(rect.left() + pad_x, rect.top() + 18.),
            egui::pos2(rect.right() - pad_x, rect.bottom()),
        );
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(content_rect));

        let mut go_back = false;
        let mut clicked_item: Option<AnimeItem> = None;

        ui.horizontal(|ui| {
            if icon_button(ui, p, Icon::Back, "Back to Anime Home").clicked() {
                go_back = true;
            }
            ui.add_space(6.);
            ui.label(
                RichText::new("Anime Catalog")
                    .font(font_bold(24.))
                    .color(p.on_surface),
            );
            ui.add_space(16.);
            for s in [
                AnimeBrowseSort::Popularity,
                AnimeBrowseSort::Airing,
                AnimeBrowseSort::Trending,
                AnimeBrowseSort::Newest,
            ] {
                if tab(ui, p, s.label(), s == sort, self.settings.reduce_motion) {
                    sort = s;
                    self.desktop.anime.full_sort = Some(s);
                }
            }
        });
        ui.add_space(6.);
        divider(&mut ui, p);
        ui.add_space(10.);

        if go_back {
            self.desktop.anime.full_sort = None;
            return;
        }

        if !self.desktop.anime.full_pages.contains_key(&sort) {
            self.fetch_next_anime_full_page(ctx, sort, false);
        }
        let (items, is_loading, has_next, err) = self
            .desktop
            .anime
            .full_pages
            .get(&sort)
            .map(|st| (st.items.clone(), st.loading, st.has_next, st.error.clone()))
            .unwrap_or((Vec::new(), false, true, None));

        let mut load_more = false;
        ScrollArea::vertical()
            .id_salt(("anime_full_scroll", sort))
            .auto_shrink([false, false])
            .show(&mut ui, |ui| {
                if items.is_empty() && is_loading {
                    ui.add_space(64.);
                    ui.vertical_centered(|ui| {
                        ui.spinner();
                    });
                } else if let Some(e) = err {
                    text(ui, &e, 14., p.error);
                } else {
                    self.render_anime_grid(
                        ui,
                        ctx,
                        p,
                        &items,
                        "anime_full",
                        &mut clicked_item,
                    );
                    if has_next {
                        ui.add_space(12.);
                        ui.vertical_centered(|ui| {
                            if is_loading {
                                ui.spinner();
                            } else if m3_button(
                                ui,
                                p,
                                ButtonKind::Tonal,
                                "Load more",
                                None,
                                true,
                            )
                            .clicked()
                            {
                                load_more = true;
                            }
                        });
                    }
                }
            });

        if load_more {
            self.fetch_next_anime_full_page(ctx, sort, false);
        }
        if let Some(item) = clicked_item {
            self.open_anime_details(ctx, item);
        }
    }

    // ---------------------------------------------------------------- Anime Watchlist & History

    fn anime_watchlist_screen(&mut self, ui: &mut Ui, ctx: &Context, p: &Palette) {
        let rect = ui.available_rect_before_wrap();
        let pad_x = ((rect.width() - 1220.) / 2.).max(24.);
        let content_rect = Rect::from_min_max(
            egui::pos2(rect.left() + pad_x, rect.top() + 18.),
            egui::pos2(rect.right() - pad_x, rect.bottom()),
        );
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(content_rect));

        ui.label(
            RichText::new("Watchlist")
                .font(font_bold(26.))
                .color(p.on_surface),
        );
        ui.add_space(6.);
        divider(&mut ui, p);
        ui.add_space(12.);

        let mut entries: Vec<AnimeLibraryEntry> =
            self.desktop.anime.library.values().cloned().collect();
        entries.sort_by(|a, b| b.added_at.cmp(&a.added_at));
        let items: Vec<AnimeItem> = entries
            .into_iter()
            .map(|e| AnimeItem {
                anilist_id: e.anilist_id,
                title: e.title,
                alt_title: e.alt_title,
                cover_url: e.cover_url,
                banner_url: None,
                score: e.score,
                episodes: e.episodes,
                status: e.status,
                description: e.description,
            })
            .collect();

        let mut clicked: Option<AnimeItem> = None;
        ScrollArea::vertical()
            .id_salt("anime_watchlist_scroll")
            .auto_shrink([false, false])
            .show(&mut ui, |ui| {
                if items.is_empty() {
                    ui.add_space(64.);
                    ui.vertical_centered(|ui| {
                        text(
                            ui,
                            "Your Anime Watchlist is empty. Open any anime from Home and click 'Add to Watchlist'.",
                            14.5,
                            p.on_surface_variant,
                        );
                    });
                } else {
                    self.render_anime_grid(ui, ctx, p, &items, "anime_wl", &mut clicked);
                }
            });
        if let Some(item) = clicked {
            self.open_anime_details(ctx, item);
        }
    }

    fn anime_updates_screen(&mut self, ui: &mut Ui, ctx: &Context, p: &Palette) {
        self.fetch_anime_updates(ctx, false);

        let rect = ui.available_rect_before_wrap();
        let pad_x = ((rect.width() - 1060.) / 2.).max(24.);
        let content_rect = Rect::from_min_max(
            egui::pos2(rect.left() + pad_x, rect.top() + 18.),
            egui::pos2(rect.right() - pad_x, rect.bottom()),
        );
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(content_rect));

        let mut refresh_now = false;
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Updates")
                    .font(font_bold(26.))
                    .color(p.on_surface),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icon_button(ui, p, Icon::Refresh, "Refresh watchlist updates").clicked() {
                    refresh_now = true;
                }
            });
        });
        ui.add_space(6.);
        divider(&mut ui, p);
        ui.add_space(12.);

        if refresh_now {
            self.fetch_anime_updates(ctx, true);
        }

        if self.desktop.anime.library.is_empty() {
            ui.add_space(64.);
            ui.vertical_centered(|ui| {
                text(
                    ui,
                    "Add anime to your Watchlist to track new episode releases and airing countdowns here.",
                    14.5,
                    p.on_surface_variant,
                );
            });
            return;
        }

        let loading = self.desktop.anime.updates_loading;
        let err = self.desktop.anime.updates_error.clone();
        let updates = self.desktop.anime.updates.clone();

        // Compute highest watched/started numeric episode per anime
        let mut max_watched_ep: HashMap<u64, u32> = HashMap::new();
        for pr in self.desktop.anime.progress.values() {
            if let Ok(ep_n) = pr.episode.trim().parse::<u32>() {
                let entry = max_watched_ep.entry(pr.anilist_id).or_insert(0);
                if ep_n > *entry {
                    *entry = ep_n;
                }
            }
        }

        let mut new_eps: Vec<(AnimeUpdateEntry, u32, u32)> = Vec::new();
        let mut up_to_date: Vec<(AnimeUpdateEntry, u32)> = Vec::new();
        for u in updates {
            let watched = max_watched_ep.get(&u.anilist_id).copied().unwrap_or(0);
            if let Some(latest) = u.latest_aired_ep {
                if latest > watched {
                    new_eps.push((u, latest, watched));
                    continue;
                }
            }
            up_to_date.push((u, watched));
        }
        // Sort airing soonest first in up_to_date
        up_to_date.sort_by_key(|(u, _)| u.time_until_next_secs.unwrap_or(i64::MAX));

        let mut open_id: Option<u64> = None;

        ScrollArea::vertical()
            .id_salt("anime_updates_scroll")
            .auto_shrink([false, false])
            .show(&mut ui, |ui| {
                if loading && new_eps.is_empty() && up_to_date.is_empty() {
                    ui.add_space(64.);
                    ui.vertical_centered(|ui| {
                        ui.spinner();
                        ui.add_space(10.);
                        text(ui, "Checking for new episodes…", 14.5, p.on_surface_variant);
                    });
                    return;
                }
                if let Some(e) = &err {
                    text(ui, e, 14., p.error);
                    ui.add_space(10.);
                }

                if !new_eps.is_empty() {
                    ui.label(
                        RichText::new(format!("New Episodes Available ({})", new_eps.len()))
                            .font(font_bold(17.))
                            .color(p.on_surface),
                    );
                    ui.add_space(8.);
                    for (entry, latest, watched) in &new_eps {
                        let cover = self.url_cover(ctx, &entry.cover_url);
                        egui::Frame::none()
                            .fill(p.surface_low)
                            .stroke(egui::Stroke::new(1.0, Palette::alpha(p.primary, 95)))
                            .rounding(12.)
                            .inner_margin(egui::Margin::symmetric(12., 10.))
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    let (thumb, _) = ui.allocate_exact_size(vec2(48., 68.), Sense::hover());
                                    ui_theme::paint_cover(ui, p, thumb, cover.as_ref(), &entry.title, 7.);
                                    ui.add_space(12.);
                                    ui.vertical(|ui| {
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new(&entry.title)
                                                    .font(font_bold(15.5))
                                                    .color(p.on_surface),
                                            );
                                            ui.add_space(6.);
                                            egui::Frame::none()
                                                .fill(Palette::alpha(p.primary, 42))
                                                .stroke(egui::Stroke::new(1.0, Palette::alpha(p.primary, 130)))
                                                .rounding(6.)
                                                .inner_margin(egui::Margin::symmetric(7., 2.))
                                                .show(ui, |ui| {
                                                    ui.label(
                                                        RichText::new(format!("NEW · EP {latest}"))
                                                            .font(font_bold(11.))
                                                            .color(p.primary),
                                                    );
                                                });
                                        });
                                        ui.add_space(3.);
                                        let sub = if *watched > 0 {
                                            let behind = latest.saturating_sub(*watched);
                                            if behind == 1 {
                                                format!("1 new episode · Watched up to EP {watched}")
                                            } else {
                                                format!("{behind} new episodes · Watched up to EP {watched}")
                                            }
                                        } else {
                                            format!("{latest} aired episodes · Not started yet")
                                        };
                                        text(ui, &sub, 13., p.on_surface_variant);
                                        if let (Some(nep), Some(secs)) = (entry.next_ep, entry.time_until_next_secs) {
                                            text(
                                                ui,
                                                &format!("Next EP {nep} airs in {}", fmt_countdown(secs)),
                                                12.,
                                                p.primary,
                                            );
                                        }
                                    });
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if m3_button(
                                            ui,
                                            p,
                                            ButtonKind::Filled,
                                            "Watch",
                                            Some(Icon::Play),
                                            true,
                                        )
                                        .clicked()
                                        {
                                            open_id = Some(entry.anilist_id);
                                        }
                                    });
                                });
                            });
                        ui.add_space(8.);
                    }
                    ui.add_space(12.);
                }

                if !up_to_date.is_empty() {
                    ui.label(
                        RichText::new(format!("Airing & Up to Date ({})", up_to_date.len()))
                            .font(font_bold(17.))
                            .color(p.on_surface),
                    );
                    ui.add_space(8.);
                    for (entry, watched) in &up_to_date {
                        let cover = self.url_cover(ctx, &entry.cover_url);
                        egui::Frame::none()
                            .fill(p.surface_low)
                            .stroke(egui::Stroke::new(1.0, Palette::alpha(p.outline_variant, 120)))
                            .rounding(12.)
                            .inner_margin(egui::Margin::symmetric(12., 10.))
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    let (thumb, _) = ui.allocate_exact_size(vec2(44., 62.), Sense::hover());
                                    ui_theme::paint_cover(ui, p, thumb, cover.as_ref(), &entry.title, 7.);
                                    ui.add_space(12.);
                                    ui.vertical(|ui| {
                                        ui.label(
                                            RichText::new(&entry.title)
                                                .font(font_bold(15.))
                                                .color(p.on_surface),
                                        );
                                        ui.add_space(2.);
                                        let status_line = if let (Some(nep), Some(secs)) =
                                            (entry.next_ep, entry.time_until_next_secs)
                                        {
                                            format!(
                                                "Airing · Next EP {nep} in {}",
                                                fmt_countdown(secs)
                                            )
                                        } else if *watched > 0 {
                                            format!("Up to date · Watched EP {watched} · {}", entry.status)
                                        } else {
                                            entry.status.clone()
                                        };
                                        text(ui, &status_line, 13., p.on_surface_variant);
                                    });
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if m3_button(
                                            ui,
                                            p,
                                            ButtonKind::Tonal,
                                            "Open",
                                            None,
                                            true,
                                        )
                                        .clicked()
                                        {
                                            open_id = Some(entry.anilist_id);
                                        }
                                    });
                                });
                            });
                        ui.add_space(6.);
                    }
                }
            });

        if let Some(id) = open_id {
            if let Some(lib) = self.desktop.anime.library.get(&id).cloned() {
                let item = AnimeItem {
                    anilist_id: lib.anilist_id,
                    title: lib.title,
                    alt_title: lib.alt_title,
                    cover_url: lib.cover_url,
                    banner_url: None,
                    score: lib.score,
                    episodes: lib.episodes,
                    status: lib.status,
                    description: lib.description,
                };
                self.open_anime_details(ctx, item);
            }
        }
    }

    fn currently_watching_overlay(&mut self, ctx: &Context, p: &Palette) {
        if self.desktop.anime.mode != AppMode::Anime
            || self.desktop.anime.show_startup_chooser
            || self.desktop.anime.player_view.is_some()
        {
            return;
        }
        let Some(entry) = self
            .desktop
            .anime
            .progress
            .values()
            .max_by_key(|e| e.updated_at)
            .cloned()
        else {
            return;
        };
        if self.desktop.anime.currently_watching_dismissed_at == Some(entry.updated_at) {
            return;
        }

        let cover = self.url_cover(ctx, &entry.cover_url);
        let mut open_now = false;
        let mut dismiss_now = false;
        let card_w = 324.0_f32;
        let card_h = 74.0_f32;

        egui::Area::new("currently_watching_pill".into())
            .order(egui::Order::Foreground)
            .anchor(Align2::RIGHT_BOTTOM, vec2(-22., -20.))
            .show(ctx, |ui| {
                let (outer, _) =
                    ui.allocate_exact_size(vec2(card_w + 10., card_h + 10.), Sense::hover());
                let card_rect = Rect::from_min_size(
                    egui::pos2(outer.left(), outer.bottom() - card_h),
                    vec2(card_w, card_h),
                );
                let close_center = egui::pos2(card_rect.right() - 4., card_rect.top() + 4.);
                let close_rect = Rect::from_center_size(close_center, vec2(24., 24.));

                let pointer_pos = ctx.input(|i| i.pointer.hover_pos());
                let hovering_zone = pointer_pos.is_some_and(|pos| {
                    card_rect.expand(4.).contains(pos) || close_rect.contains(pos)
                });

                let card_resp = ui.interact(
                    card_rect,
                    ui.id().with("currently_watching_btn"),
                    Sense::click(),
                );
                let close_resp = if hovering_zone {
                    Some(ui.interact(
                        close_rect,
                        ui.id().with("currently_watching_close"),
                        Sense::click(),
                    ))
                } else {
                    None
                };

                let bg = if card_resp.hovered() {
                    p.surface_highest
                } else {
                    p.surface_container
                };
                ui.painter().rect_filled(
                    card_rect.translate(vec2(0., 3.)),
                    14.,
                    Color32::from_black_alpha(95),
                );
                ui.painter().rect_filled(card_rect, 14., bg);
                ui.painter().rect_stroke(
                    card_rect.shrink(0.5),
                    14.,
                    egui::Stroke::new(
                        1.0_f32,
                        if card_resp.hovered() {
                            p.primary
                        } else {
                            Palette::alpha(p.outline_variant, 200)
                        },
                    ),
                );

                let thumb = Rect::from_min_size(card_rect.min + vec2(10., 9.), vec2(40., 56.));
                ui_theme::paint_cover(ui, p, thumb, cover.as_ref(), &entry.title, 7.);

                let pill_label = if entry.watched {
                    "Watched".to_string()
                } else {
                    fmt_time(entry.position_secs)
                };
                let pill_w = (pill_label.len() as f32 * 7.2 + 18.).clamp(54., 86.);
                let pill_rect = Rect::from_center_size(
                    egui::pos2(card_rect.right() - 12. - pill_w / 2., card_rect.center().y),
                    vec2(pill_w, 26.),
                );
                ui.painter()
                    .rect_filled(pill_rect, 13., Palette::alpha(p.primary, 36));
                ui.painter().rect_stroke(
                    pill_rect.shrink(0.5),
                    13.,
                    egui::Stroke::new(1.0_f32, Palette::alpha(p.primary, 110)),
                );
                ui.painter().text(
                    pill_rect.center(),
                    Align2::CENTER_CENTER,
                    pill_label,
                    font_medium(12.),
                    p.primary,
                );

                let tx = thumb.right() + 11.;
                let max_text_w = (pill_rect.left() - tx - 10.).max(40.);
                ui.painter().text(
                    egui::pos2(tx, card_rect.top() + 15.),
                    Align2::LEFT_CENTER,
                    tr("ŞU AN İZLENİYOR", "CURRENTLY WATCHING"),
                    font_bold(10.),
                    p.primary,
                );
                let title_shown =
                    ui_theme::ellipsize(ctx, &entry.title, &font_bold(14.), max_text_w);
                ui.painter().text(
                    egui::pos2(tx, card_rect.top() + 35.),
                    Align2::LEFT_CENTER,
                    title_shown,
                    font_bold(14.),
                    p.on_surface,
                );
                let mode_str = if entry.dub { "Dub" } else { "Sub" };
                let ep_sub = if anime::is_special_episode(&entry.episode, None) {
                    format!("Special {} · {mode_str}", entry.episode)
                } else {
                    format!("Episode {} · {mode_str}", entry.episode)
                };
                let ep_shown =
                    ui_theme::ellipsize(ctx, &ep_sub, &font_regular(12.5), max_text_w);
                ui.painter().text(
                    egui::pos2(tx, card_rect.top() + 55.),
                    Align2::LEFT_CENTER,
                    ep_shown,
                    font_regular(12.5),
                    p.on_surface_variant,
                );

                if let Some(cr) = close_resp {
                    let c_bg = if cr.hovered() {
                        p.error
                    } else {
                        p.surface_highest
                    };
                    let c_fg = if cr.hovered() {
                        Color32::WHITE
                    } else {
                        p.on_surface
                    };
                    ui.painter().circle_filled(close_center, 11., c_bg);
                    ui.painter().circle_stroke(
                        close_center,
                        11.,
                        egui::Stroke::new(1.0_f32, Palette::alpha(p.outline_variant, 200)),
                    );
                    paint_icon(
                        ui.painter(),
                        Rect::from_center_size(close_center, vec2(12., 12.)),
                        Icon::Close,
                        c_fg,
                        2.0,
                    );
                    if cr
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(tr("Kapat", "Dismiss"))
                        .clicked()
                    {
                        dismiss_now = true;
                    }
                }

                if !dismiss_now
                    && card_resp
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                {
                    open_now = true;
                }
            });

        if dismiss_now {
            self.desktop.anime.currently_watching_dismissed_at = Some(entry.updated_at);
        } else if open_now {
            let cached_mid = self
                .desktop
                .anime
                .library
                .get(&entry.anilist_id)
                .and_then(|e| e.miruro_id.clone());
            let item = self
                .desktop
                .anime
                .library
                .get(&entry.anilist_id)
                .map(|e| AnimeItem {
                    anilist_id: e.anilist_id,
                    title: e.title.clone(),
                    alt_title: e.alt_title.clone(),
                    cover_url: e.cover_url.clone(),
                    banner_url: None,
                    score: e.score,
                    episodes: e.episodes,
                    status: e.status.clone(),
                    description: e.description.clone(),
                })
                .unwrap_or(AnimeItem {
                    anilist_id: entry.anilist_id,
                    title: entry.title.clone(),
                    alt_title: None,
                    cover_url: entry.cover_url.clone(),
                    banner_url: None,
                    score: None,
                    episodes: None,
                    status: String::new(),
                    description: String::new(),
                });
            let was_in_details = self.desktop.anime.details.is_some();
            if let Some(mid) = cached_mid {
                self.start_anime_episode(
                    ctx,
                    item.clone(),
                    mid,
                    vec![entry.episode.clone()],
                    entry.episode.clone(),
                    entry.dub,
                );
                if let Some(pv) = self.desktop.anime.player_view.as_mut() {
                    pv.opened_from_details = was_in_details;
                }
                let tx_m = self.desktop.anime.tx.clone();
                let ctx_m = ctx.clone();
                let al_id = item.anilist_id;
                let title_m = item.title.clone();
                thread::spawn(move || {
                    if let Some(full_item) = anime::fetch_anime_item_by_id(al_id) {
                        let _ = tx_m.send(AnimeMsg::ItemMetaLoaded { gen: 0, item: full_item });
                    }
                    let bundle = anime::fetch_show_metadata_with_title(al_id, Some(&title_m));
                    let _ = tx_m.send(AnimeMsg::ShowMetaLoaded { gen: 0, bundle });
                    ctx_m.request_repaint();
                });
            } else {
                // Open player immediately and resolve miruro_id -> episodes -> streams in background
                let existing_player = self
                    .desktop
                    .anime
                    .player_view
                    .as_mut()
                    .and_then(|pv| pv.player.take());
                let gen = self
                    .desktop
                    .anime
                    .player_view
                    .as_ref()
                    .map(|pv| pv.gen + 1)
                    .unwrap_or(1);
                let now = ctx.input(|i| i.time);
                let ep_no = entry.episode.clone();
                let dub = entry.dub;
                let al_id = item.anilist_id;
                let title_c = item.title.clone();
                let alt_c = item.alt_title.clone();
                self.desktop.anime.player_view = Some(AnimePlayerView {
                    item,
                    miruro_id: String::new(),
                    episodes: vec![ep_no.clone()],
                    current_episode: ep_no.clone(),
                    episode_title: None,
                    dub,
                    streams: Vec::new(),
                    selected_stream: 0,
                    loading_stream: true,
                    error: None,
                    status: Some("Resolving stream…".to_string()),
                    gen,
                    player: existing_player,
                    texture: None,
                    last_frame_seq: 0,
                    last_video_size: (0, 0),
                    last_mouse_move: now,
                    last_progress_save: now,
                    seek_drag: None,
                    osd_toast: None,
                    stream_menu_open: false,
                    imdb_id: None,
                    is_movie: false,
                    season_num: 1,
                    sub_menu_open: false,
                    sub_loading: false,
                    sub_results: Vec::new(),
                    sub_error: None,
                    sub_filter: String::new(),
                    sub_active_id: None,
                    custom_sub_url: String::new(),
                    sub_gen: 0,
                    resume_pos_override: None,
                    prev_dub_on_switch: None,
                    opened_from_details: was_in_details,
                    fullscreen: false,
                    active_sub_path: None,
                    local_sub_rx: None,
                    sub_browser_open: false,
                    sub_browser_dir: default_sub_browser_dir(),
                    sub_browser_filter: String::new(),
                    external_active: false,
                    external_player_label: String::new(),
                    auto_ext_launched: false,
                });
                let tx = self.desktop.anime.tx.clone();
                let ctx2 = ctx.clone();
                thread::spawn(move || {
                    if let Some(full_item) = anime::fetch_anime_item_by_id(al_id) {
                        let _ = tx.send(AnimeMsg::ItemMetaLoaded { gen, item: full_item });
                    }
                    let bundle = anime::fetch_show_metadata_with_title(al_id, Some(&title_c));
                    let _ = tx.send(AnimeMsg::ShowMetaLoaded { gen, bundle });
                    match anime::miruro_resolve_show(al_id, &title_c, alt_c.as_deref()) {
                        Ok(mid) => {
                            let eps = anime::miruro_episodes(&mid).unwrap_or_default();
                            let res = anime::miruro_streams(&mid, &ep_no, dub);
                            let _ = tx.send(AnimeMsg::DirectStreamResolved {
                                gen,
                                miruro_id: mid,
                                episodes: eps,
                                episode: ep_no,
                                dub,
                                result: res,
                            });
                        }
                        Err(e) => {
                            let _ = tx.send(AnimeMsg::DirectStreamResolved {
                                gen,
                                miruro_id: String::new(),
                                episodes: Vec::new(),
                                episode: ep_no,
                                dub,
                                result: Err(e),
                            });
                        }
                    }
                    ctx2.request_repaint();
                });
            }
        }
    }

    fn anime_history_screen(&mut self, ui: &mut Ui, ctx: &Context, p: &Palette) {
        let rect = ui.available_rect_before_wrap();
        let pad_x = ((rect.width() - 1020.) / 2.).max(24.);
        let content_rect = Rect::from_min_max(
            egui::pos2(rect.left() + pad_x, rect.top() + 18.),
            egui::pos2(rect.right() - pad_x, rect.bottom()),
        );
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(content_rect));

        ui.label(
            RichText::new("Watch History")
                .font(font_bold(26.))
                .color(p.on_surface),
        );
        ui.add_space(6.);
        divider(&mut ui, p);
        ui.add_space(12.);

        let mut entries: Vec<AnimeProgressEntry> =
            self.desktop.anime.progress.values().cloned().collect();
        entries.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));

        let mut open_entry: Option<AnimeProgressEntry> = None;
        ScrollArea::vertical()
            .id_salt("anime_history_scroll")
            .auto_shrink([false, false])
            .show(&mut ui, |ui| {
                if entries.is_empty() {
                    ui.add_space(64.);
                    ui.vertical_centered(|ui| {
                        text(
                            ui,
                            "No watch history yet.",
                            14.5,
                            p.on_surface_variant,
                        );
                    });
                } else {
                    for entry in &entries {
                        egui::Frame::none()
                            .fill(p.surface_low)
                            .rounding(10.)
                            .inner_margin(egui::Margin::symmetric(14., 10.))
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.vertical(|ui| {
                                        ui.label(
                                            RichText::new(&entry.title)
                                                .font(font_bold(15.))
                                                .color(p.on_surface),
                                        );
                                        let mode = if entry.dub { "Dub" } else { "Sub" };
                                        let status = if entry.watched {
                                            format!("Episode {} ({mode}) · Watched", entry.episode)
                                        } else {
                                            format!(
                                                "Episode {} ({mode}) · {} / {}",
                                                entry.episode,
                                                fmt_time(entry.position_secs),
                                                fmt_time(entry.duration_secs)
                                            )
                                        };
                                        text(ui, &status, 13., p.on_surface_variant);
                                    });
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if m3_button(
                                            ui,
                                            p,
                                            ButtonKind::Tonal,
                                            "Open",
                                            Some(Icon::Play),
                                            true,
                                        )
                                        .clicked()
                                        {
                                            open_entry = Some(entry.clone());
                                        }
                                    });
                                });
                            });
                        ui.add_space(6.);
                    }
                }
            });

        if let Some(entry) = open_entry {
            let item = self
                .desktop
                .anime
                .library
                .get(&entry.anilist_id)
                .map(|e| AnimeItem {
                    anilist_id: e.anilist_id,
                    title: e.title.clone(),
                    alt_title: e.alt_title.clone(),
                    cover_url: e.cover_url.clone(),
                    banner_url: None,
                    score: e.score,
                    episodes: e.episodes,
                    status: e.status.clone(),
                    description: e.description.clone(),
                })
                .unwrap_or(AnimeItem {
                    anilist_id: entry.anilist_id,
                    title: entry.title,
                    alt_title: None,
                    cover_url: entry.cover_url,
                    banner_url: None,
                    score: None,
                    episodes: None,
                    status: String::new(),
                    description: String::new(),
                });
            self.open_anime_details(ctx, item);
        }
    }

    // ---------------------------------------------------------------- Anime Details & Episodes

    fn anime_details_screen(&mut self, ui: &mut Ui, ctx: &Context, p: &Palette) {
        let Some(det_snap) = self.desktop.anime.details.as_ref().map(|d| {
            (
                d.item.clone(),
                d.miruro_id.clone(),
                d.episodes.clone(),
                d.loading_episodes,
                d.seasons.clone(),
                d.loading_seasons,
                d.episode_meta.clone(),
                d.imdb_rating.clone(),
                d.ep_filter,
                d.error.clone(),
                d.dub,
            )
        }) else {
            return;
        };
        let (
            item,
            miruro_id,
            episodes,
            loading_eps,
            seasons,
            loading_seasons,
            episode_meta,
            imdb_rating,
            mut ep_filter,
            err_msg,
            mut dub,
        ) = det_snap;

        let rect = ui.available_rect_before_wrap();
        let pad_x = ((rect.width() - 1100.) / 2.).max(24.);
        let content_rect = Rect::from_min_max(
            egui::pos2(rect.left() + pad_x, rect.top() + 18.),
            egui::pos2(rect.right() - pad_x, rect.bottom()),
        );
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(content_rect));

        let mut go_back = false;
        let mut toggle_watchlist = false;
        let mut play_ep: Option<String> = None;
        let mut select_season: Option<AnimeSeason> = None;
        let in_watchlist = self.desktop.anime.library.contains_key(&item.anilist_id);

        ui.horizontal(|ui| {
            if icon_button(ui, p, Icon::Back, "Back").clicked() {
                go_back = true;
            }
            ui.add_space(8.);
            ui.label(
                RichText::new(&item.title)
                    .font(font_bold(22.))
                    .color(p.on_surface),
            );
        });
        ui.add_space(10.);

        let cover = self.url_cover(ctx, &item.cover_url);
        ui.horizontal(|ui| {
            let (art, _) = ui.allocate_exact_size(vec2(146., 208.), Sense::hover());
            ui_theme::paint_cover(ui, p, art, cover.as_ref(), &item.title, 12.);
            ui.add_space(18.);
            ui.vertical(|ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.;
                    if let Some(ref ir) = imdb_rating {
                        egui::Frame::none()
                            .fill(Color32::from_rgb(245, 197, 24))
                            .rounding(5.)
                            .inner_margin(egui::Margin::symmetric(7., 2.))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(format!("IMDb ★ {ir}"))
                                        .font(font_bold(12.))
                                        .color(Color32::from_rgb(18, 18, 22)),
                                );
                            });
                    }
                    let mut meta_parts = Vec::new();
                    if let Some(sc) = item.score {
                        if imdb_rating.is_some() {
                            meta_parts.push(format!("AniList {sc}%"));
                        } else {
                            meta_parts.push(format!("Score: {sc}%"));
                        }
                    }
                    if let Some(eps) = item.episodes {
                        meta_parts.push(format!("{eps} episodes"));
                    }
                    if !item.status.is_empty() {
                        meta_parts.push(item.status.clone());
                    }
                    if !meta_parts.is_empty() {
                        text(ui, &meta_parts.join("  ·  "), 13.5, p.primary);
                    }
                });
                ui.add_space(6.);
                if !item.description.is_empty() {
                    let desc = if item.description.chars().count() > 340 {
                        let clipped: String = item.description.chars().take(340).collect();
                        format!("{clipped}…")
                    } else {
                        item.description.clone()
                    };
                    text(ui, &desc, 13.5, p.on_surface_variant);
                    ui.add_space(10.);
                }
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.;
                    if m3_button(
                        ui,
                        p,
                        if in_watchlist {
                            ButtonKind::Tonal
                        } else {
                            ButtonKind::Filled
                        },
                        if in_watchlist {
                            "In Watchlist"
                        } else {
                            "Add to Watchlist"
                        },
                        Some(if in_watchlist { Icon::Check } else { Icon::Plus }),
                        true,
                    )
                    .clicked()
                    {
                        toggle_watchlist = true;
                    }
                    // Sub / Dub toggle
                    for (is_dub, lbl) in [(false, "Sub"), (true, "Dub")] {
                        let active = dub == is_dub;
                        let btn = egui::Button::new(
                            RichText::new(lbl).font(font_bold(13.)).color(if active {
                                p.on_primary_container
                            } else {
                                p.on_surface_variant
                            }),
                        )
                        .fill(if active {
                            p.primary_container
                        } else {
                            p.surface_high
                        })
                        .rounding(8.)
                        .min_size(vec2(54., 32.));
                        if ui.add(btn).clicked() {
                            dub = is_dub;
                        }
                    }
                });
            });
        });

        ui.add_space(12.);
        divider(&mut ui, p);
        ui.add_space(10.);

        // Season selector bar (shown when multiple seasons/movies exist in AniList chain)
        if seasons.len() > 1 {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Seasons")
                        .font(font_bold(15.))
                        .color(p.on_surface),
                );
                ui.add_space(8.);
                ScrollArea::horizontal()
                    .id_salt(("anime_seasons_bar", item.anilist_id))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.;
                            for s_item in &seasons {
                                let active = s_item.anilist_id == item.anilist_id;
                                let lbl = match s_item.episodes {
                                    Some(n) if s_item.format != "MOVIE" => {
                                        format!("{} ({n} ep)", s_item.short_label)
                                    }
                                    _ => s_item.short_label.clone(),
                                };
                                let btn = egui::Button::new(
                                    RichText::new(lbl).font(font_bold(13.)).color(if active {
                                        p.on_primary_container
                                    } else {
                                        p.on_surface_variant
                                    }),
                                )
                                .fill(if active {
                                    p.primary_container
                                } else {
                                    p.surface_high
                                })
                                .stroke(if active {
                                    egui::Stroke::new(1.0, p.primary)
                                } else {
                                    egui::Stroke::NONE
                                })
                                .rounding(9.)
                                .min_size(vec2(88., 32.));
                                let resp = ui.add(btn).on_hover_text(&s_item.title);
                                if resp.clicked() && !active {
                                    select_season = Some(s_item.clone());
                                }
                            }
                        });
                    });
            });
            ui.add_space(10.);
        } else if loading_seasons {
            ui.horizontal(|ui| {
                ui.spinner();
                text(ui, "Checking seasons…", 12.5, p.on_surface_variant);
            });
            ui.add_space(6.);
        }

        // Determine active season tag (e.g. "S1") for IMDb-style "S1 · E1" headers
        let season_tag = seasons
            .iter()
            .find(|s| s.anilist_id == item.anilist_id)
            .and_then(|s| {
                s.short_label
                    .strip_prefix("Season ")
                    .map(|n| format!("S{n}"))
            });

        let special_count = episodes
            .iter()
            .filter(|ep| anime::is_special_episode(ep, episode_meta.get(*ep)))
            .count();
        let regular_count = episodes.len().saturating_sub(special_count);
        if special_count == 0 {
            ep_filter = 0;
        }
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!("Episodes ({})", episodes.len()))
                    .font(font_bold(17.))
                    .color(p.on_surface),
            );
            if special_count > 0 {
                ui.add_space(12.);
                let tabs = [
                    (0u8, format!("All ({})", episodes.len())),
                    (1u8, format!("Episodes ({regular_count})")),
                    (2u8, format!("Specials ({special_count})")),
                ];
                for (code, lbl) in tabs {
                    let active = ep_filter == code;
                    let is_sp_tab = code == 2;
                    let fill = if active {
                        if is_sp_tab {
                            Color32::from_rgba_unmultiplied(217, 119, 6, 65)
                        } else {
                            p.primary_container
                        }
                    } else {
                        p.surface_high
                    };
                    let fg = if active {
                        if is_sp_tab {
                            Color32::from_rgb(251, 191, 36)
                        } else {
                            p.on_primary_container
                        }
                    } else {
                        p.on_surface_variant
                    };
                    let btn = egui::Button::new(RichText::new(lbl).font(font_bold(12.)).color(fg))
                        .fill(fill)
                        .rounding(8.)
                        .min_size(vec2(64., 26.));
                    if ui.add(btn).clicked() {
                        ep_filter = code;
                    }
                }
            }
        });
        ui.add_space(8.);

        ScrollArea::vertical()
            .id_salt(("anime_episodes_scroll", item.anilist_id))
            .auto_shrink([false, false])
            .show(&mut ui, |ui| {
                if loading_eps {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        text(
                            ui,
                            "Finding episodes via Miruro…",
                            14.,
                            p.on_surface_variant,
                        );
                    });
                } else if let Some(err) = err_msg {
                    text(ui, &err, 14., p.error);
                } else if episodes.is_empty() {
                    text(ui, "No episodes available yet.", 14., p.on_surface_variant);
                } else {
                    let row_w = ui.available_width().max(420.);
                    let thumb_w = 208.0_f32;
                    let thumb_h = 117.0_f32;
                    let card_h = thumb_h + 20.0;

                    for ep in &episodes {
                        let meta = episode_meta.get(ep);
                        let is_special = anime::is_special_episode(ep, meta);
                        if (ep_filter == 1 && is_special) || (ep_filter == 2 && !is_special) {
                            continue;
                        }
                        let prog = self
                            .desktop
                            .anime
                            .progress
                            .get(&(item.anilist_id, ep.clone()))
                            .cloned();
                        let watched = prog.as_ref().map(|pr| pr.watched).unwrap_or(false);

                        let (card_rect, resp) =
                            ui.allocate_exact_size(vec2(row_w, card_h), Sense::click());
                        if !ui.is_rect_visible(card_rect) {
                            ui.add_space(10.);
                            continue;
                        }
                        let hovered = resp.hovered();

                        // Card container (IMDb-style horizontal episode row)
                        let card_fill = if hovered {
                            p.surface_high
                        } else {
                            p.surface_low
                        };
                        let card_stroke = if hovered {
                            egui::Stroke::new(1.2, if is_special { Color32::from_rgb(245, 158, 11) } else { p.primary })
                        } else if is_special {
                            egui::Stroke::new(1.0, Color32::from_rgba_unmultiplied(245, 158, 11, 120))
                        } else {
                            egui::Stroke::new(1.0, Palette::alpha(p.outline_variant, 130))
                        };
                        ui.painter().rect_filled(card_rect, 11., card_fill);
                        ui.painter().rect_stroke(card_rect, 11., card_stroke);

                        // Left: 16:9 Episode Thumbnail
                        let thumb_rect = Rect::from_min_size(
                            card_rect.min + vec2(10., 10.),
                            vec2(thumb_w, thumb_h),
                        );
                        let thumb_url: &str = meta
                            .map(|m| m.thumbnail.as_str())
                            .filter(|u| !u.is_empty())
                            .unwrap_or(item.cover_url.as_str());
                        let thumb_tex = self.url_cover(ctx, thumb_url);
                        ui_theme::paint_cover(
                            ui,
                            p,
                            thumb_rect,
                            thumb_tex.as_ref(),
                            &format!("Ep {ep}"),
                            8.,
                        );

                        // Top-left EP / SPECIAL badge on thumbnail
                        let ep_pill_txt = if is_special {
                            if ep == "0" {
                                "SPECIAL".to_string()
                            } else {
                                format!("SPECIAL · {ep}")
                            }
                        } else {
                            format!("EP {ep}")
                        };
                        let ep_pill = Rect::from_min_size(
                            thumb_rect.min + vec2(6., 6.),
                            vec2((ep_pill_txt.len() as f32 * 7.0 + 14.).max(44.), 20.),
                        );
                        ui.painter().rect_filled(
                            ep_pill,
                            5.,
                            if is_special {
                                Color32::from_rgba_unmultiplied(180, 95, 10, 232)
                            } else {
                                Color32::from_black_alpha(195)
                            },
                        );
                        ui.painter().text(
                            ep_pill.center(),
                            Align2::CENTER_CENTER,
                            ep_pill_txt,
                            font_bold(10.5),
                            Color32::WHITE,
                        );

                        // Bottom-right runtime pill (e.g. "24m")
                        if let Some(mins) = meta.and_then(|m| m.runtime_mins) {
                            let dur_txt = format!("{mins}m");
                            let dur_pill = Rect::from_min_size(
                                egui::pos2(thumb_rect.right() - 42., thumb_rect.bottom() - 25.),
                                vec2(36., 19.),
                            );
                            ui.painter()
                                .rect_filled(dur_pill, 5., Color32::from_black_alpha(195));
                            ui.painter().text(
                                dur_pill.center(),
                                Align2::CENTER_CENTER,
                                dur_txt,
                                font_medium(10.5),
                                Color32::WHITE,
                            );
                        }

                        // Hover play overlay on thumbnail
                        if hovered {
                            ui.painter()
                                .rect_filled(thumb_rect, 8., Color32::from_black_alpha(85));
                            ui.painter().circle_filled(
                                thumb_rect.center(),
                                20.,
                                Palette::alpha(p.primary, 230),
                            );
                            paint_icon(
                                ui.painter(),
                                Rect::from_center_size(
                                    thumb_rect.center() + vec2(1.5, 0.),
                                    vec2(18., 18.),
                                ),
                                Icon::Play,
                                p.on_primary,
                                2.0,
                            );
                        }

                        // Bottom progress bar on thumbnail if partially watched
                        if let Some(pr) = &prog {
                            if pr.duration_secs > 1.0 && (pr.position_secs > 5.0 || pr.watched) {
                                let frac = if pr.watched {
                                    1.0
                                } else {
                                    (pr.position_secs / pr.duration_secs).clamp(0.02, 1.0) as f32
                                };
                                let bar_bg = Rect::from_min_max(
                                    egui::pos2(thumb_rect.left(), thumb_rect.bottom() - 4.),
                                    thumb_rect.max,
                                );
                                ui.painter()
                                    .rect_filled(bar_bg, 2., Color32::from_black_alpha(160));
                                let bar_fg = Rect::from_min_size(
                                    bar_bg.min,
                                    vec2(bar_bg.width() * frac, 4.),
                                );
                                ui.painter().rect_filled(bar_fg, 2., p.primary);
                            }
                        }

                        // Right: IMDb-style Episode Info (Title, Rating, Air Date, Synopsis, Status)
                        let info_left = thumb_rect.right() + 16.;
                        let info_right = card_rect.right() - 14.;
                        let info_w = (info_right - info_left).max(120.);

                        let ep_heading = if is_special {
                            match meta.map(|m| m.title.as_str()).filter(|t| !t.is_empty()) {
                                Some(t) => format!("Special Episode · {t}"),
                                None => format!("Special Episode {ep}"),
                            }
                        } else {
                            let prefix = match &season_tag {
                                Some(st) => format!("{st}.E{ep}"),
                                None => format!("E{ep}"),
                            };
                            match meta.map(|m| m.title.as_str()).filter(|t| !t.is_empty()) {
                                Some(t) => format!("{prefix} · {t}"),
                                None => format!("{prefix} · Episode {ep}"),
                            }
                        };

                        // Right-aligned air date & rating on the top line
                        let mut right_cursor = info_right;
                        if let Some(date) = meta.map(|m| m.air_date.as_str()).filter(|d| !d.is_empty()) {
                            let g = ctx.fonts(|f| {
                                f.layout_no_wrap(
                                    date.to_string(),
                                    font_regular(12.),
                                    p.on_surface_variant,
                                )
                            });
                            let w = g.size().x;
                            ui.painter().galley(
                                egui::pos2(right_cursor - w, card_rect.top() + 14.),
                                g,
                                p.on_surface_variant,
                            );
                            right_cursor -= w + 12.;
                        }
                        if let Some(rating) = meta.and_then(|m| m.rating.as_deref()) {
                            let star_txt = format!("★ {rating}");
                            let amber = Color32::from_rgb(245, 197, 24);
                            let g = ctx.fonts(|f| {
                                f.layout_no_wrap(star_txt, font_bold(12.5), amber)
                            });
                            let w = g.size().x;
                            ui.painter().galley(
                                egui::pos2(right_cursor - w, card_rect.top() + 13.5),
                                g,
                                amber,
                            );
                            right_cursor -= w + 12.;
                        }

                        // Episode title (clipped cleanly before rating/date)
                        let title_max_w = (right_cursor - info_left - 8.).max(80.);
                        let title_font = font_bold(15.5);
                        let clipped_title =
                            ui_theme::ellipsize(ctx, &ep_heading, &title_font, title_max_w);
                        ui.painter().text(
                            egui::pos2(info_left, card_rect.top() + 13.),
                            Align2::LEFT_TOP,
                            clipped_title,
                            title_font,
                            if watched {
                                p.on_surface_variant
                            } else {
                                p.on_surface
                            },
                        );

                        // Episode overview / synopsis (wrapped cleanly to 3 lines)
                        let overview_txt: &str = meta
                            .map(|m| m.overview.as_str())
                            .filter(|o| !o.is_empty())
                            .unwrap_or("Click to play this episode.");
                        let syn_rect = Rect::from_min_max(
                            egui::pos2(info_left, card_rect.top() + 38.),
                            egui::pos2(info_right, card_rect.bottom() - 28.),
                        );
                        let mut syn_job = egui::text::LayoutJob::simple(
                            overview_txt.to_string(),
                            font_regular(13.),
                            p.on_surface_variant,
                            info_w,
                        );
                        syn_job.wrap.max_rows = 3;
                        syn_job.wrap.overflow_character = Some('…');
                        let syn_galley = ctx.fonts(|f| f.layout_job(syn_job));
                        ui.painter()
                            .with_clip_rect(syn_rect)
                            .galley(syn_rect.min, syn_galley, p.on_surface_variant);

                        // Bottom status line (Watched / Resume time / Sub or Dub)
                        let status_txt = if watched {
                            "Watched".to_string()
                        } else if let Some(pr) = prog.as_ref().filter(|pr| pr.position_secs > 5.0) {
                            format!(
                                "Resume from {} / {}",
                                fmt_time(pr.position_secs),
                                fmt_time(pr.duration_secs)
                            )
                        } else {
                            if dub { "English Dub" } else { "Japanese Sub" }.to_string()
                        };
                        ui.painter().text(
                            egui::pos2(info_left, card_rect.bottom() - 22.),
                            Align2::LEFT_TOP,
                            status_txt,
                            font_medium(12.),
                            if watched || prog.as_ref().map_or(false, |pr| pr.position_secs > 5.0) {
                                p.primary
                            } else {
                                p.on_surface_variant
                            },
                        );

                        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            play_ep = Some(ep.clone());
                        }
                        ui.add_space(10.);
                    }
                }
            });

        if let Some(det) = self.desktop.anime.details.as_mut() {
            det.dub = dub;
            det.ep_filter = ep_filter;
        }
        if toggle_watchlist {
            if in_watchlist {
                self.desktop.anime.library.remove(&item.anilist_id);
            } else {
                self.desktop.anime.library.insert(
                    item.anilist_id,
                    AnimeLibraryEntry {
                        anilist_id: item.anilist_id,
                        title: item.title.clone(),
                        alt_title: item.alt_title.clone(),
                        cover_url: item.cover_url.clone(),
                        score: item.score,
                        episodes: item.episodes,
                        status: item.status.clone(),
                        description: item.description.clone(),
                        miruro_id: miruro_id.clone(),
                        added_at: anime::now_unix_ms(),
                    },
                );
            }
            anime::save_anime_library(&self.desktop.anime.library);
        }
        if let Some(season) = select_season {
            self.switch_anime_season(ctx, season);
        } else if let Some(ep) = play_ep {
            if let Some(mid) = miruro_id {
                self.start_anime_episode(ctx, item, mid, episodes, ep, dub);
            }
        }
        if go_back {
            self.desktop.anime.details = None;
        }
    }

    // ---------------------------------------------------------------- Embedded libmpv Video Player

    fn anime_player_screen(&mut self, ui: &mut Ui, ctx: &Context, p: &Palette) {
        let now = ctx.input(|i| i.time);
        let full_rect = ui.available_rect_before_wrap();
        ui.painter().rect_filled(full_rect, 0., Color32::BLACK);

        // Keyboard shortcuts (disabled while typing into subtitle search / URL field)
        let typing = ctx.wants_keyboard_input();
        let key_space = !typing && ctx.input(|i| i.key_pressed(egui::Key::Space) || i.key_pressed(egui::Key::K));
        let key_left = !typing && ctx.input(|i| i.key_pressed(egui::Key::ArrowLeft));
        let key_right = !typing && ctx.input(|i| i.key_pressed(egui::Key::ArrowRight));
        let key_j = !typing && ctx.input(|i| i.key_pressed(egui::Key::J));
        let key_l = !typing && ctx.input(|i| i.key_pressed(egui::Key::L));
        let key_m = !typing && ctx.input(|i| i.key_pressed(egui::Key::M));
        let key_c = !typing && ctx.input(|i| i.key_pressed(egui::Key::C));
        let key_s = !typing && ctx.input(|i| i.key_pressed(egui::Key::S));
        let key_f = !typing && ctx.input(|i| i.key_pressed(egui::Key::F));
        let key_esc = ctx.input(|i| i.key_pressed(egui::Key::Escape));

        if ctx.input(|i| i.pointer.delta().length_sq() > 1.0 || i.pointer.any_click()) {
            if let Some(pv) = self.desktop.anime.player_view.as_mut() {
                pv.last_mouse_move = now;
            }
        }

        let mut close_player = false;
        let mut open_ep_selector = false;
        let mut switch_ep: Option<String> = None;
        let mut switch_quality: Option<usize> = None;
        let mut switch_audio_mode: Option<bool> = None;
        let mut open_external = false;
        let ext_player_pref = self.settings.external_video_player;
        let mut search_ext_subs = false;
        let mut progress_to_save: Option<AnimeProgressEntry> = None;

        if let Some(pv) = self.desktop.anime.player_view.as_mut() {
            // Respect Low-Spec Mode (cap to 720p) or render up to native 1080p
            let low_spec = self.settings.video_low_spec;
            let hwdec_on = self.settings.video_hwdec;
            let ppp = ctx.pixels_per_point().max(1.0);
            let max_vw = if low_spec { 1280 } else { 1920 };
            let max_vh = if low_spec { 720 } else { 1080 };
            let vw = (((full_rect.width() * ppp) as usize).clamp(640, max_vw)) & !1;
            let vh = (((vw * 9) / 16).clamp(360, max_vh)) & !1;

            if let Some(player) = &pv.player {
                player.set_hwdec(hwdec_on);
                player.set_low_spec(low_spec);
                if pv.last_video_size != (vw, vh) {
                    pv.last_video_size = (vw, vh);
                    player.resize(vw, vh);
                }
                if key_space {
                    player.toggle_pause();
                    pv.last_mouse_move = now;
                }
                if key_left {
                    player.seek_rel(-5.0);
                    pv.osd_toast = Some(("-5s".to_string(), now));
                }
                if key_right {
                    player.seek_rel(5.0);
                    pv.osd_toast = Some(("+5s".to_string(), now));
                }
                if key_j {
                    player.seek_rel(-10.0);
                    pv.osd_toast = Some(("-10s".to_string(), now));
                }
                if key_l {
                    player.seek_rel(10.0);
                    pv.osd_toast = Some(("+10s".to_string(), now));
                }
                if key_s {
                    player.seek_rel(85.0);
                    pv.osd_toast = Some(("Skip OP (+85s)".to_string(), now));
                }
                if key_m {
                    player.toggle_mute();
                    pv.osd_toast = Some(("Toggle Mute".to_string(), now));
                }
                if key_c {
                    player.toggle_subtitles();
                    pv.osd_toast = Some(("Toggle Subtitles".to_string(), now));
                }
                if let Some(frame) = player.take_latest_frame(pv.last_frame_seq) {
                    if frame.width > 0
                        && frame.height > 0
                        && frame.rgba.len() == frame.width * frame.height * 4
                    {
                        pv.last_frame_seq = frame.seq;
                        // libmpv SW RGBA frames are opaque (alpha=255), so premultiplied avoids per-pixel math
                        let img = egui::ColorImage::from_rgba_premultiplied(
                            [frame.width, frame.height],
                            &frame.rgba,
                        );
                        if let Some(tex) = pv.texture.as_mut() {
                            tex.set(img, egui::TextureOptions::LINEAR);
                        } else {
                            pv.texture = Some(ctx.load_texture(
                                "comichut_mpv_frame",
                                img,
                                egui::TextureOptions::LINEAR,
                            ));
                        }
                    }
                    player.recycle_buffer(frame.rgba);
                }
            }
            if key_f {
                pv.fullscreen = !pv.fullscreen;
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(pv.fullscreen));
            }
            if key_esc {
                if pv.sub_menu_open {
                    pv.sub_menu_open = false;
                } else if pv.stream_menu_open {
                    pv.stream_menu_open = false;
                } else if pv.fullscreen {
                    pv.fullscreen = false;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                } else {
                    close_player = true;
                }
            }

            let snap = pv
                .player
                .as_ref()
                .map(|pl| pl.snapshot())
                .unwrap_or_default();

            // Paint video texture centered with aspect ratio preserved
            if let Some(tex) = &pv.texture {
                let ts = tex.size_vec2();
                let scale = (full_rect.width() / ts.x).min(full_rect.height() / ts.y);
                let draw_size = ts * scale;
                let draw_rect = Rect::from_center_size(full_rect.center(), draw_size);
                ui.painter().image(
                    tex.id(),
                    draw_rect,
                    Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                    Color32::WHITE,
                );
            }

            // Click video surface to toggle pause (or close stream menu; double-click toggles fullscreen)
            let surface_rect = Rect::from_min_max(
                egui::pos2(full_rect.left(), full_rect.top() + 56.),
                egui::pos2(full_rect.right(), full_rect.bottom() - 108.),
            );
            let bg_resp = ui.interact(
                surface_rect,
                ui.id().with("mpv_video_surface"),
                Sense::click(),
            );
            if bg_resp.double_clicked() {
                pv.stream_menu_open = false;
                pv.sub_menu_open = false;
                pv.fullscreen = !pv.fullscreen;
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(pv.fullscreen));
            } else if bg_resp.clicked() {
                if pv.stream_menu_open || pv.sub_menu_open {
                    pv.stream_menu_open = false;
                    pv.sub_menu_open = false;
                } else if let Some(pl) = &pv.player {
                    pl.toggle_pause();
                    pv.last_mouse_move = now;
                }
            }

            // Center loading / error overlay
            if pv.loading_stream || snap.buffering {
                egui::Area::new(egui::Id::new("mpv_center_loading"))
                    .anchor(Align2::CENTER_CENTER, vec2(0., 0.))
                    .order(egui::Order::Foreground)
                    .show(ctx, |ui| {
                        egui::Frame::none()
                            .fill(Color32::from_rgba_unmultiplied(12, 14, 18, 200))
                            .stroke(egui::Stroke::new(1., Color32::from_white_alpha(28)))
                            .rounding(24.)
                            .inner_margin(egui::Margin::symmetric(20., 11.))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spinner();
                                    ui.add_space(8.);
                                    let msg = if pv.loading_stream {
                                        "Resolving stream…".to_string()
                                    } else if snap.cache_duration > 0.2 {
                                        format!("Buffering… ({:.0}s)", snap.cache_duration)
                                    } else {
                                        "Buffering…".to_string()
                                    };
                                    text(ui, &msg, 13.5, Color32::WHITE);
                                });
                            });
                    });
            } else if let Some(err) = pv.error.clone().or_else(|| snap.error.clone()) {
                egui::Area::new(egui::Id::new("mpv_center_err"))
                    .anchor(Align2::CENTER_CENTER, vec2(0., 0.))
                    .order(egui::Order::Foreground)
                    .show(ctx, |ui| {
                        egui::Frame::none()
                            .fill(Color32::from_rgba_unmultiplied(16, 17, 22, 235))
                            .stroke(egui::Stroke::new(1., Palette::alpha(p.error, 140)))
                            .rounding(16.)
                            .inner_margin(egui::Margin::same(22.))
                            .show(ui, |ui| {
                                ui.set_max_width(460.);
                                text(ui, &err, 14., p.error);
                                ui.add_space(12.);
                                ui.horizontal(|ui| {
                                    if !pv.streams.is_empty()
                                        && m3_button(
                                            ui,
                                            p,
                                            ButtonKind::Filled,
                                            "Open in external mpv / VLC",
                                            Some(Icon::Play),
                                            true,
                                        )
                                        .clicked()
                                    {
                                        open_external = true;
                                    }
                                    if m3_button(ui, p, ButtonKind::Tonal, "Back", None, true)
                                        .clicked()
                                    {
                                        close_player = true;
                                    }
                                });
                            });
                    });
            }

            // Brief OSD action toast
            if let Some((toast_txt, t0)) = &pv.osd_toast {
                let elapsed = now - *t0;
                if elapsed < 1.1 {
                    let alpha = ((1.0 - (elapsed / 1.1).powi(3)).clamp(0.0, 1.0) * 205.0) as u8;
                    let pill_pos = egui::pos2(full_rect.center().x, full_rect.top() + 54.);
                    let g = ctx.fonts(|f| {
                        f.layout_no_wrap(toast_txt.clone(), font_bold(13.5), Color32::WHITE)
                    });
                    let sz = g.size() + vec2(26., 12.);
                    let r = Rect::from_center_size(pill_pos, sz);
                    ui.painter()
                        .rect_filled(r, 14., Color32::from_black_alpha(alpha));
                    ui.painter().galley(
                        r.center() - g.size() * 0.5,
                        g,
                        Color32::from_white_alpha(alpha.saturating_add(45)),
                    );
                } else {
                    pv.osd_toast = None;
                }
            }

            // Periodically persist watch progress (every 5s)
            if snap.duration > 10.0 && now - pv.last_progress_save >= 5.0 {
                pv.last_progress_save = now;
                let watched = snap.position / snap.duration >= 0.85 || snap.eof_reached;
                progress_to_save = Some(AnimeProgressEntry {
                    anilist_id: pv.item.anilist_id,
                    title: pv.item.title.clone(),
                    cover_url: pv.item.cover_url.clone(),
                    episode: pv.current_episode.clone(),
                    position_secs: snap.position,
                    duration_secs: snap.duration,
                    watched,
                    dub: pv.dub,
                    updated_at: anime::now_unix_ms(),
                });
            }

            let show_osd = snap.paused
                || pv.loading_stream
                || pv.error.is_some()
                || pv.seek_drag.is_some()
                || pv.stream_menu_open
                || pv.sub_menu_open
                || (now - pv.last_mouse_move) < 2.8;

            // Poll native subtitle file picker if one was opened
            if let Some(rx) = &pv.local_sub_rx {
                if let Ok(picked) = rx.try_recv() {
                    pv.local_sub_rx = None;
                    if let Some(p_str) = picked {
                        let clean = mpv_player::resolve_local_sub_path(&p_str);
                        let fname = std::path::Path::new(&clean)
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("subtitle")
                            .to_string();
                        if let Some(pl) = &pv.player {
                            pl.add_subtitle(clean.clone());
                            pv.active_sub_path = Some(clean);
                            pv.sub_active_id = Some("local".to_string());
                            pv.osd_toast = Some((format!("Loaded subtitle: {fname}"), now));
                            pv.sub_menu_open = false;
                        }
                    }
                }
            }

            // Drag-and-drop subtitle file loading (painted on Foreground so it always sits above video/OSD)
            let (hovered_files, dropped_files) = ctx.input(|i| {
                (i.raw.hovered_files.clone(), i.raw.dropped_files.clone())
            });
            if !hovered_files.is_empty() {
                let fg = ctx.layer_painter(egui::LayerId::new(
                    egui::Order::Foreground,
                    egui::Id::new("mpv_sub_drop_overlay"),
                ));
                fg.rect_filled(full_rect, 0.0, Color32::from_black_alpha(120));
                fg.rect_stroke(
                    full_rect.shrink(14.0),
                    14.0,
                    egui::Stroke::new(2.5, Palette::alpha(p.primary, 220)),
                );
                let dz_r = Rect::from_center_size(full_rect.center(), vec2(380.0, 62.0));
                fg.rect_filled(dz_r, 12.0, Color32::from_rgba_unmultiplied(15, 17, 23, 240));
                fg.rect_stroke(dz_r, 12.0, egui::Stroke::new(1.2, p.primary));
                fg.text(
                    dz_r.center(),
                    Align2::CENTER_CENTER,
                    "Drop subtitle file (.srt, .ass, .vtt, .sub) to load",
                    font_medium(14.0),
                    Color32::WHITE,
                );
            }
            for df in dropped_files {
                let resolved: Option<(String, String, String)> = if let Some(path) = df.path {
                    let raw = path.to_string_lossy().into_owned();
                    let clean = mpv_player::resolve_local_sub_path(&raw);
                    let pb = std::path::PathBuf::from(&clean);
                    let ext = pb
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(|s| s.to_ascii_lowercase())
                        .unwrap_or_default();
                    let fname = pb
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("subtitle")
                        .to_string();
                    Some((clean, ext, fname))
                } else if let Some(bytes) = df.bytes {
                    let fname = if df.name.is_empty() {
                        "subtitle.srt".to_string()
                    } else {
                        df.name.clone()
                    };
                    let ext = std::path::Path::new(&fname)
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(|s| s.to_ascii_lowercase())
                        .unwrap_or_else(|| "srt".to_string());
                    let ts = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_millis())
                        .unwrap_or(0);
                    let tmp_path = std::env::temp_dir().join(format!("comichut_drop_{ts}.{ext}"));
                    if std::fs::write(&tmp_path, bytes.as_ref()).is_ok() {
                        Some((tmp_path.to_string_lossy().into_owned(), ext, fname))
                    } else {
                        None
                    }
                } else {
                    None
                };

                if let Some((p_str, ext, fname)) = resolved {
                    if matches!(ext.as_str(), "srt" | "ass" | "ssa" | "vtt" | "sub" | "idx") {
                        if let Some(pl) = &pv.player {
                            pl.add_subtitle(p_str.clone());
                            pv.active_sub_path = Some(p_str);
                            pv.sub_active_id = Some("dropped".to_string());
                            pv.osd_toast = Some((format!("Loaded subtitle: {fname}"), now));
                        } else {
                            pv.osd_toast = Some(("Player is still initializing…".to_string(), now));
                        }
                    } else {
                        pv.osd_toast = Some((
                            format!("Unsupported subtitle format (.{ext})"),
                            now,
                        ));
                    }
                }
            }

            if show_osd {
                // Minimal floating Back button on top-left (returns to previous screen)
                let back_rect = Rect::from_min_size(full_rect.min + vec2(16., 14.), vec2(34., 34.));
                let back_resp = ui.interact(back_rect, ui.id().with("mpv_back_btn"), Sense::click());
                ui.painter().circle_filled(
                    back_rect.center(),
                    17.,
                    if back_resp.hovered() {
                        Color32::from_black_alpha(155)
                    } else {
                        Color32::from_black_alpha(95)
                    },
                );
                paint_icon(
                    ui.painter(),
                    Rect::from_center_size(back_rect.center(), vec2(17., 17.)),
                    Icon::Back,
                    Color32::WHITE,
                    1.9,
                );
                if back_resp
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(if pv.opened_from_details {
                        "Back to episodes (Esc)"
                    } else {
                        "Back (Esc)"
                    })
                    .clicked()
                {
                    close_player = true;
                }

                // Clickable anime title & episode badge in top-left corner (opens episode selector)
                let mode_tag = if pv.dub { "DUB" } else { "SUB" };
                let full_title = match &pv.episode_title {
                    Some(ep_t) => format!("{}  ·  EP {} — {}  [{}]", pv.item.title, pv.current_episode, ep_t, mode_tag),
                    None => format!("{}  ·  Episode {}  [{}]", pv.item.title, pv.current_episode, mode_tag),
                };
                let title_font = font_medium(15.5);
                let max_top_w = (full_rect.width() - 120.0).max(160.0);
                let clipped_title = ui_theme::ellipsize(ctx, &full_title, &title_font, max_top_w);
                let title_galley = ctx.fonts(|f| f.layout_no_wrap(clipped_title.clone(), title_font.clone(), Color32::WHITE));
                let title_pill = Rect::from_min_size(
                    egui::pos2(back_rect.right() + 10.0, back_rect.center().y - 17.0),
                    vec2((title_galley.size().x + 24.0).min(max_top_w + 24.0), 34.0),
                );
                let title_resp = ui.interact(title_pill, ui.id().with("mpv_top_title_btn"), Sense::click());
                ui.painter().rect_filled(
                    title_pill,
                    10.0,
                    if title_resp.hovered() {
                        Color32::from_black_alpha(155)
                    } else {
                        Color32::from_black_alpha(80)
                    },
                );
                if title_resp.hovered() {
                    ui.painter().rect_stroke(
                        title_pill,
                        10.0,
                        egui::Stroke::new(1.0, Palette::alpha(p.primary, 160)),
                    );
                }
                ui.painter().galley(
                    egui::pos2(
                        title_pill.left() + 12.0,
                        title_pill.center().y - title_galley.size().y * 0.5,
                    ),
                    title_galley,
                    if title_resp.hovered() { p.primary } else { Color32::WHITE },
                );
                if title_resp
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text("Open episode selector")
                    .clicked()
                {
                    open_ep_selector = true;
                }

                // Bottom clean minimalist HUD (NO dark shadow / scrim, matching reference player!)
                let pad_x = 22.0_f32;
                let bar_left = full_rect.left() + pad_x;
                let bar_right = full_rect.right() - pad_x;
                let bar_w = (bar_right - bar_left).max(160.0);

                let controls_y = full_rect.bottom() - 26.0;
                let time_y = full_rect.bottom() - 50.0;
                let seek_y = full_rect.bottom() - 64.0;

                // Ultra-slim full-width Seek Bar (2.5px normal, 4.5px hover, accent fill + crisp circular dot)
                let dur = snap.duration.max(1.0);
                let cur_pos = pv.seek_drag.unwrap_or(snap.position).clamp(0.0, dur);
                let seek_hit = Rect::from_min_max(
                    egui::pos2(bar_left, seek_y - 10.0),
                    egui::pos2(bar_right, seek_y + 10.0),
                );
                let bar_resp = ui.interact(seek_hit, ui.id().with("mpv_seek_bar"), Sense::click_and_drag());
                let bar_active = bar_resp.hovered() || bar_resp.dragged();
                let track_h = if bar_active { 4.5 } else { 2.5 };
                let track_rect = Rect::from_center_size(
                    egui::pos2((bar_left + bar_right) * 0.5, seek_y),
                    vec2(bar_w, track_h),
                );
                let rad = track_h * 0.5;

                // Subtle hairline track
                ui.painter()
                    .rect_filled(track_rect, rad, Color32::from_white_alpha(70));

                // Buffered-ahead segment
                let buf_frac = (snap.cache_time / dur).clamp(0.0, 1.0) as f32;
                if buf_frac > 0.002 {
                    ui.painter().rect_filled(
                        Rect::from_min_size(track_rect.min, vec2(bar_w * buf_frac, track_h)),
                        rad,
                        Color32::from_white_alpha(120),
                    );
                }

                // Played segment
                let play_frac = (cur_pos / dur).clamp(0.0, 1.0) as f32;
                let play_w = bar_w * play_frac;
                if play_w > 0.5 {
                    ui.painter().rect_filled(
                        Rect::from_min_size(track_rect.min, vec2(play_w, track_h)),
                        rad,
                        p.primary,
                    );
                }

                // Crisp circular scrubber thumb (always visible like reference, slightly larger on hover)
                let knob_c = egui::pos2(bar_left + play_w, seek_y);
                let knob_r = if bar_active { 6.5 } else { 5.0 };
                ui.painter().circle_filled(knob_c, knob_r, p.primary);

                // Floating hover timestamp pill
                if let Some(hover_pos) = bar_resp.hover_pos() {
                    let hf = ((hover_pos.x - bar_left) / bar_w).clamp(0.0, 1.0);
                    let tip_txt = fmt_time(hf as f64 * dur);
                    let g = ctx.fonts(|f| f.layout_no_wrap(tip_txt, font_bold(11.5), Color32::WHITE));
                    let tip_sz = g.size() + vec2(14., 7.);
                    let tip_x = hover_pos
                        .x
                        .clamp(bar_left + tip_sz.x * 0.5, bar_right - tip_sz.x * 0.5);
                    let tip_rect = Rect::from_center_size(egui::pos2(tip_x, seek_y - 18.), tip_sz);
                    ui.painter().rect_filled(tip_rect, 6., Color32::from_rgba_unmultiplied(15, 16, 20, 225));
                    ui.painter().galley(tip_rect.center() - g.size() * 0.5, g, Color32::WHITE);
                }

                if bar_resp.dragged() {
                    if let Some(pt) = bar_resp.interact_pointer_pos() {
                        let f = ((pt.x - bar_left) / bar_w).clamp(0.0, 1.0);
                        pv.seek_drag = Some(f as f64 * dur);
                    }
                }
                if bar_resp.drag_stopped() {
                    if let Some(target) = pv.seek_drag.take() {
                        if let Some(pl) = &pv.player {
                            pl.seek_abs(target);
                        }
                    }
                } else if bar_resp.clicked() {
                    if let Some(pt) = bar_resp.interact_pointer_pos() {
                        let f = ((pt.x - bar_left) / bar_w).clamp(0.0, 1.0);
                        pv.seek_drag = None;
                        if let Some(pl) = &pv.player {
                            pl.seek_abs(f as f64 * dur);
                        }
                    }
                }
                let _ = bar_resp.on_hover_cursor(egui::CursorIcon::PointingHand);

                // Left & Right timestamps right underneath seek bar (like reference)
                let t_cur = fmt_time(cur_pos);
                let t_dur = fmt_time(snap.duration);
                let t_font = font_regular(11.0);
                ui.painter().text(
                    egui::pos2(bar_left + 1.0, time_y + 1.0),
                    Align2::LEFT_CENTER,
                    &t_cur,
                    t_font.clone(),
                    Color32::from_black_alpha(170),
                );
                ui.painter().text(
                    egui::pos2(bar_left, time_y),
                    Align2::LEFT_CENTER,
                    t_cur,
                    t_font.clone(),
                    Color32::from_white_alpha(230),
                );
                ui.painter().text(
                    egui::pos2(bar_right + 1.0, time_y + 1.0),
                    Align2::RIGHT_CENTER,
                    &t_dur,
                    t_font.clone(),
                    Color32::from_black_alpha(170),
                );
                ui.painter().text(
                    egui::pos2(bar_right, time_y),
                    Align2::RIGHT_CENTER,
                    t_dur,
                    t_font,
                    Color32::from_white_alpha(230),
                );

                // Helper for subtle hover glow on borderless vector icon buttons
                let icon_hit = |ui: &mut Ui, id_salt: &str, center: egui::Pos2, sz: f32, tip: &str| -> egui::Response {
                    let r = Rect::from_center_size(center, vec2(sz, sz));
                    let resp = ui.interact(r, ui.id().with(id_salt), Sense::click());
                    if resp.hovered() {
                        ui.painter()
                            .circle_filled(center, sz * 0.5, Color32::from_white_alpha(32));
                    }
                    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(tip)
                };

                // ---------------- LEFT CLUSTER: CC, Speaker + slim white volume bar, Skip OP
                let mut lx = bar_left + 14.0;

                // CC button (clean rounded-rect border icon like reference)
                let cc_resp = icon_hit(ui, "mpv_cc", egui::pos2(lx, controls_y), 30.0, "Toggle subtitles (C)");
                let cc_col = if snap.sub_visible { p.primary } else { Color32::from_white_alpha(200) };
                let cc_box = Rect::from_center_size(egui::pos2(lx, controls_y), vec2(20.0, 15.0));
                ui.painter().rect_stroke(cc_box, 3.0, egui::Stroke::new(1.5, cc_col));
                ui.painter().text(
                    cc_box.center(),
                    Align2::CENTER_CENTER,
                    "CC",
                    font_bold(9.0),
                    cc_col,
                );
                if cc_resp.clicked() {
                    if let Some(pl) = &pv.player {
                        pl.toggle_subtitles();
                        pv.osd_toast = Some((
                            if snap.sub_visible { "Subtitles Off".to_string() } else { "Subtitles On".to_string() },
                            now,
                        ));
                    }
                }
                lx += 28.0;

                // External Subtitles picker trigger (+Sub -> OpenSubtitles search & custom URL)
                let sub_btn_anchor_x = lx;
                let sub_r = Rect::from_center_size(egui::pos2(lx + 18.0, controls_y), vec2(44.0, 22.0));
                let sub_resp = ui.interact(sub_r, ui.id().with("mpv_ext_subs_btn"), Sense::click());
                let sub_bg = if pv.sub_menu_open {
                    Palette::alpha(p.primary, 75)
                } else if sub_resp.hovered() {
                    Color32::from_white_alpha(32)
                } else {
                    Color32::TRANSPARENT
                };
                if sub_bg != Color32::TRANSPARENT {
                    ui.painter().rect_filled(sub_r, 6.0, sub_bg);
                }
                ui.painter().rect_stroke(
                    sub_r,
                    6.0,
                    egui::Stroke::new(
                        1.0,
                        if pv.sub_menu_open || pv.sub_active_id.is_some() {
                            p.primary
                        } else {
                            Color32::from_white_alpha(65)
                        },
                    ),
                );
                ui.painter().text(
                    sub_r.center(),
                    Align2::CENTER_CENTER,
                    "+Sub",
                    font_bold(10.5),
                    if pv.sub_menu_open || pv.sub_active_id.is_some() {
                        p.primary
                    } else {
                        Color32::from_white_alpha(225)
                    },
                );
                if sub_resp
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text("Search external subtitles (OpenSubtitles) or load .srt/.ass URL")
                    .clicked()
                {
                    pv.sub_menu_open = !pv.sub_menu_open;
                    if pv.sub_menu_open {
                        pv.stream_menu_open = false;
                        if pv.sub_results.is_empty() && !pv.sub_loading {
                            search_ext_subs = true;
                        }
                    }
                }
                lx += 54.0;

                // Speaker / Mute vector icon
                let vol_icon_resp = icon_hit(ui, "mpv_mute", egui::pos2(lx, controls_y), 30.0, "Mute / Unmute (M)");
                let vc = egui::pos2(lx, controls_y);
                let spk_col = if snap.muted { Color32::from_white_alpha(140) } else { Color32::WHITE };
                // Speaker trapezoid body
                ui.painter().rect_filled(
                    Rect::from_center_size(vc - vec2(4.5, 0.0), vec2(4.0, 6.0)),
                    0.5,
                    spk_col,
                );
                ui.painter().add(egui::Shape::convex_polygon(
                    vec![
                        vc + vec2(-3.0, -3.0),
                        vc + vec2(2.0, -6.5),
                        vc + vec2(2.0, 6.5),
                        vc + vec2(-3.0, 3.0),
                    ],
                    spk_col,
                    egui::Stroke::NONE,
                ));
                if snap.muted {
                    ui.painter().line_segment(
                        [vc + vec2(4.5, -3.5), vc + vec2(9.5, 3.5)],
                        egui::Stroke::new(1.6, p.error),
                    );
                    ui.painter().line_segment(
                        [vc + vec2(9.5, -3.5), vc + vec2(4.5, 3.5)],
                        egui::Stroke::new(1.6, p.error),
                    );
                } else {
                    ui.painter().line_segment(
                        [vc + vec2(5.0, -3.5), vc + vec2(6.5, 0.0)],
                        egui::Stroke::new(1.4, spk_col),
                    );
                    ui.painter().line_segment(
                        [vc + vec2(6.5, 0.0), vc + vec2(5.0, 3.5)],
                        egui::Stroke::new(1.4, spk_col),
                    );
                }
                if vol_icon_resp.clicked() {
                    if let Some(pl) = &pv.player {
                        pl.toggle_mute();
                    }
                }
                lx += 20.0;

                // Slim white volume bar with small white dot (exact match to reference!)
                let vol_w = 78.0_f32;
                let vol_hit = Rect::from_min_max(
                    egui::pos2(lx, controls_y - 10.0),
                    egui::pos2(lx + vol_w, controls_y + 10.0),
                );
                let vol_resp = ui.interact(vol_hit, ui.id().with("mpv_vol_bar"), Sense::click_and_drag());
                let vol_track = Rect::from_min_size(egui::pos2(lx, controls_y - 1.25), vec2(vol_w, 2.5));
                ui.painter()
                    .rect_filled(vol_track, 1.5, Color32::from_white_alpha(80));
                let v_frac = if snap.muted {
                    0.0
                } else {
                    (snap.volume as f32 / 100.0).clamp(0.0, 1.0)
                };
                ui.painter().rect_filled(
                    Rect::from_min_size(vol_track.min, vec2(vol_w * v_frac, 2.5)),
                    1.5,
                    Color32::WHITE,
                );
                ui.painter().circle_filled(
                    egui::pos2(lx + vol_w * v_frac, controls_y),
                    if vol_resp.hovered() || vol_resp.dragged() { 4.8 } else { 3.8 },
                    Color32::WHITE,
                );
                if vol_resp.clicked() || vol_resp.dragged() {
                    if let Some(pt) = vol_resp.interact_pointer_pos() {
                        let nf = ((pt.x - lx) / vol_w).clamp(0.0, 1.0);
                        if let Some(pl) = &pv.player {
                            pl.set_volume((nf * 100.0) as f64);
                        }
                    }
                }
                let _ = vol_resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                lx += vol_w + 18.0;

                // Discreet Skip OP (+85s) text trigger
                let skip_r = Rect::from_center_size(egui::pos2(lx + 26.0, controls_y), vec2(58.0, 24.0));
                let skip_resp = ui.interact(skip_r, ui.id().with("mpv_skip_op"), Sense::click());
                if skip_resp.hovered() {
                    ui.painter().rect_filled(skip_r, 6.0, Color32::from_white_alpha(28));
                }
                ui.painter().text(
                    skip_r.center(),
                    Align2::CENTER_CENTER,
                    "+85s OP",
                    font_medium(11.5),
                    if skip_resp.hovered() { p.primary } else { Color32::from_white_alpha(210) },
                );
                if skip_resp
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text("Skip intro / opening (S)")
                    .clicked()
                {
                    if let Some(pl) = &pv.player {
                        pl.seek_rel(85.0);
                        pv.osd_toast = Some(("Skip OP (+85s)".to_string(), now));
                    }
                }

                // ---------------- CENTER CLUSTER: |<   <<   ▶/||   >>   >|  (exact reference layout!)
                let cx = full_rect.center().x;
                let cur_ep_idx = pv.episodes.iter().position(|e| e == &pv.current_episode);
                let prev_ep = cur_ep_idx
                    .and_then(|i| i.checked_sub(1))
                    .and_then(|i| pv.episodes.get(i))
                    .cloned();
                let next_ep = cur_ep_idx
                    .and_then(|i| pv.episodes.get(i + 1))
                    .cloned();

                // Prev Ep (|<)
                let prev_c = egui::pos2(cx - 88.0, controls_y);
                let prev_col = if prev_ep.is_some() { Color32::WHITE } else { Color32::from_white_alpha(80) };
                let prev_resp = icon_hit(ui, "mpv_prev_ep", prev_c, 32.0, "Previous episode");
                ui.painter().rect_filled(
                    Rect::from_center_size(prev_c - vec2(4.5, 0.0), vec2(2.0, 11.0)),
                    0.5,
                    prev_col,
                );
                ui.painter().add(egui::Shape::convex_polygon(
                    vec![
                        prev_c + vec2(-2.5, 0.0),
                        prev_c + vec2(5.0, -5.5),
                        prev_c + vec2(5.0, 5.5),
                    ],
                    prev_col,
                    egui::Stroke::NONE,
                ));
                if prev_resp.clicked() {
                    if let Some(ep) = prev_ep {
                        switch_ep = Some(ep);
                    }
                }

                // Rewind -10s (<<)
                let rew_c = egui::pos2(cx - 44.0, controls_y);
                let rew_resp = icon_hit(ui, "mpv_rew", rew_c, 32.0, "Rewind 10s (J)");
                for dx in [-4.5_f32, 2.5_f32] {
                    ui.painter().add(egui::Shape::convex_polygon(
                        vec![
                            rew_c + vec2(dx - 3.5, 0.0),
                            rew_c + vec2(dx + 3.0, -5.0),
                            rew_c + vec2(dx + 3.0, 5.0),
                        ],
                        Color32::WHITE,
                        egui::Stroke::NONE,
                    ));
                }
                if rew_resp.clicked() {
                    if let Some(pl) = &pv.player {
                        pl.seek_rel(-10.0);
                        pv.osd_toast = Some(("-10s".to_string(), now));
                    }
                }

                // Play / Pause (center hero icon, pure white like reference)
                let pp_c = egui::pos2(cx, controls_y);
                let pp_resp = icon_hit(ui, "mpv_play_pause", pp_c, 36.0, "Play / Pause (Space)");
                if snap.paused {
                    ui.painter().add(egui::Shape::convex_polygon(
                        vec![
                            pp_c + vec2(-5.5, -8.5),
                            pp_c + vec2(8.5, 0.0),
                            pp_c + vec2(-5.5, 8.5),
                        ],
                        Color32::WHITE,
                        egui::Stroke::NONE,
                    ));
                } else {
                    ui.painter().rect_filled(
                        Rect::from_center_size(pp_c - vec2(4.2, 0.0), vec2(3.8, 15.0)),
                        1.0,
                        Color32::WHITE,
                    );
                    ui.painter().rect_filled(
                        Rect::from_center_size(pp_c + vec2(4.2, 0.0), vec2(3.8, 15.0)),
                        1.0,
                        Color32::WHITE,
                    );
                }
                if pp_resp.clicked() {
                    if let Some(pl) = &pv.player {
                        pl.toggle_pause();
                    }
                }

                // Forward +10s (>>)
                let fwd_c = egui::pos2(cx + 44.0, controls_y);
                let fwd_resp = icon_hit(ui, "mpv_fwd", fwd_c, 32.0, "Forward 10s (L)");
                for dx in [-2.5_f32, 4.5_f32] {
                    ui.painter().add(egui::Shape::convex_polygon(
                        vec![
                            fwd_c + vec2(dx + 3.5, 0.0),
                            fwd_c + vec2(dx - 3.0, -5.0),
                            fwd_c + vec2(dx - 3.0, 5.0),
                        ],
                        Color32::WHITE,
                        egui::Stroke::NONE,
                    ));
                }
                if fwd_resp.clicked() {
                    if let Some(pl) = &pv.player {
                        pl.seek_rel(10.0);
                        pv.osd_toast = Some(("+10s".to_string(), now));
                    }
                }

                // Next Ep (>|)
                let next_c = egui::pos2(cx + 88.0, controls_y);
                let next_col = if next_ep.is_some() { Color32::WHITE } else { Color32::from_white_alpha(80) };
                let next_resp = icon_hit(ui, "mpv_next_ep", next_c, 32.0, "Next episode");
                ui.painter().add(egui::Shape::convex_polygon(
                    vec![
                        next_c + vec2(2.5, 0.0),
                        next_c + vec2(-5.0, -5.5),
                        next_c + vec2(-5.0, 5.5),
                    ],
                    next_col,
                    egui::Stroke::NONE,
                ));
                ui.painter().rect_filled(
                    Rect::from_center_size(next_c + vec2(4.5, 0.0), vec2(2.0, 11.0)),
                    0.5,
                    next_col,
                );
                if next_resp.clicked() {
                    if let Some(ep) = next_ep {
                        switch_ep = Some(ep);
                    }
                }

                // ---------------- RIGHT CLUSTER: Speed, Sleek Stream Selector Trigger, Fullscreen ([ ])
                let mut rx = bar_right - 14.0;

                // Fullscreen 4-corner vector icon
                let fs_c = egui::pos2(rx, controls_y);
                let fs_resp = icon_hit(
                    ui,
                    "mpv_fs",
                    fs_c,
                    30.0,
                    if pv.fullscreen { "Exit fullscreen (F)" } else { "Fullscreen (F)" },
                );
                let st = egui::Stroke::new(1.7, Color32::WHITE);
                let d = 6.5_f32;
                let l = 4.0_f32;
                // 4 corners
                for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                    let corner = fs_c + vec2(sx * d, sy * d);
                    ui.painter().line_segment([corner, corner - vec2(sx * l, 0.0)], st);
                    ui.painter().line_segment([corner, corner - vec2(0.0, sy * l)], st);
                }
                if fs_resp.clicked() {
                    pv.fullscreen = !pv.fullscreen;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(pv.fullscreen));
                }
                rx -= 36.0;

                // Sleek Stream / Quality Selector trigger pill (opens custom floating frosted menu upward!)
                let stream_btn_anchor_x = rx;
                if !pv.streams.is_empty() {
                    let cur_st = pv.streams.get(pv.selected_stream);
                    let q_txt = cur_st.map(|s| s.quality.as_str()).unwrap_or("Auto");
                    let srv_txt = cur_st.map(|s| s.server.as_str()).unwrap_or("");
                    let trigger_lbl = if srv_txt.is_empty() {
                        format!("{q_txt}  v")
                    } else {
                        format!("{q_txt} · {srv_txt}  ^")
                    };
                    let g = ctx.fonts(|f| f.layout_no_wrap(trigger_lbl.clone(), font_medium(12.0), Color32::WHITE));
                    let pill_w = (g.size().x + 22.0).max(74.0);
                    let pill_r = Rect::from_min_size(
                        egui::pos2(rx - pill_w + 10.0, controls_y - 13.0),
                        vec2(pill_w, 26.0),
                    );
                    let st_resp = ui.interact(pill_r, ui.id().with("mpv_stream_trigger"), Sense::click());
                    let bg = if pv.stream_menu_open {
                        Palette::alpha(p.primary, 75)
                    } else if st_resp.hovered() {
                        Color32::from_white_alpha(38)
                    } else {
                        Color32::from_black_alpha(105)
                    };
                    let stroke = if pv.stream_menu_open {
                        egui::Stroke::new(1.0, p.primary)
                    } else {
                        egui::Stroke::new(1.0, Color32::from_white_alpha(45))
                    };
                    ui.painter().rect_filled(pill_r, 8.0, bg);
                    ui.painter().rect_stroke(pill_r, 8.0, stroke);
                    ui.painter().galley(pill_r.center() - g.size() * 0.5, g, Color32::WHITE);
                    if st_resp
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text("Select quality / server")
                        .clicked()
                    {
                        pv.stream_menu_open = !pv.stream_menu_open;
                        if pv.stream_menu_open {
                            pv.sub_menu_open = false;
                        }
                    }
                    rx -= pill_w + 6.0;
                }

                // Mid-stream SUB / DUB segmented toggle pill
                {
                    let seg_w = 78.0_f32;
                    let seg_h = 24.0_f32;
                    let seg_r = Rect::from_min_size(
                        egui::pos2(rx - seg_w + 10.0, controls_y - seg_h * 0.5),
                        vec2(seg_w, seg_h),
                    );
                    ui.painter().rect_filled(seg_r, 8.0, Color32::from_black_alpha(120));
                    ui.painter().rect_stroke(
                        seg_r,
                        8.0,
                        egui::Stroke::new(1.0, Color32::from_white_alpha(45)),
                    );
                    let half_w = (seg_w - 4.0) * 0.5;
                    let sub_r = Rect::from_min_size(
                        egui::pos2(seg_r.left() + 2.0, seg_r.top() + 2.0),
                        vec2(half_w, seg_h - 4.0),
                    );
                    let dub_r = Rect::from_min_size(
                        egui::pos2(sub_r.right(), seg_r.top() + 2.0),
                        vec2(half_w, seg_h - 4.0),
                    );
                    let sub_resp = ui.interact(sub_r, ui.id().with("mpv_mode_sub"), Sense::click());
                    let dub_resp = ui.interact(dub_r, ui.id().with("mpv_mode_dub"), Sense::click());
                    if !pv.dub {
                        ui.painter().rect_filled(sub_r, 6.0, p.primary);
                    } else if sub_resp.hovered() {
                        ui.painter().rect_filled(sub_r, 6.0, Color32::from_white_alpha(28));
                    }
                    if pv.dub {
                        ui.painter().rect_filled(dub_r, 6.0, p.primary);
                    } else if dub_resp.hovered() {
                        ui.painter().rect_filled(dub_r, 6.0, Color32::from_white_alpha(28));
                    }
                    ui.painter().text(
                        sub_r.center(),
                        Align2::CENTER_CENTER,
                        "SUB",
                        font_bold(10.0),
                        if !pv.dub { p.on_primary } else { Color32::from_white_alpha(210) },
                    );
                    ui.painter().text(
                        dub_r.center(),
                        Align2::CENTER_CENTER,
                        "DUB",
                        font_bold(10.0),
                        if pv.dub { p.on_primary } else { Color32::from_white_alpha(210) },
                    );
                    if sub_resp
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text("Switch to SUB (keeps playback position)")
                        .clicked()
                        && pv.dub
                        && !pv.loading_stream
                    {
                        switch_audio_mode = Some(false);
                    }
                    if dub_resp
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text("Switch to DUB (keeps playback position)")
                        .clicked()
                        && !pv.dub
                        && !pv.loading_stream
                    {
                        switch_audio_mode = Some(true);
                    }
                    rx -= seg_w + 8.0;
                }

                // Playback speed cycler
                let spd_lbl = if (snap.speed - 1.0).abs() < 0.01 {
                    "1x".to_string()
                } else {
                    format!("{:.2}", snap.speed)
                        .trim_end_matches('0')
                        .trim_end_matches('.')
                        .to_string()
                        + "x"
                };
                let spd_r = Rect::from_center_size(egui::pos2(rx - 12.0, controls_y), vec2(38.0, 26.0));
                let spd_resp = ui.interact(spd_r, ui.id().with("mpv_speed"), Sense::click());
                if spd_resp.hovered() {
                    ui.painter().rect_filled(spd_r, 6.0, Color32::from_white_alpha(28));
                }
                ui.painter().text(
                    spd_r.center(),
                    Align2::CENTER_CENTER,
                    spd_lbl,
                    font_medium(12.0),
                    if (snap.speed - 1.0).abs() >= 0.01 { p.primary } else { Color32::from_white_alpha(225) },
                );
                if spd_resp
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text("Cycle playback speed")
                    .clicked()
                {
                    let speeds = [0.75, 1.0, 1.25, 1.5, 2.0];
                    let next_s = speeds
                        .iter()
                        .copied()
                        .find(|&sp| sp > snap.speed + 0.05)
                        .unwrap_or(speeds[0]);
                    if let Some(pl) = &pv.player {
                        pl.set_speed(next_s);
                        pv.osd_toast = Some((format!("Speed {next_s}x"), now));
                    }
                }

                // Custom Floating Glassmorphic External Subtitles Popover (OpenSubtitles + custom URL)
                if pv.sub_menu_open {
                    let menu_w = 340.0_f32;
                    let menu_h = 330.0_f32;
                    let menu_pos = egui::pos2(
                        sub_btn_anchor_x.min(bar_right - menu_w).max(bar_left),
                        (controls_y - 22.0 - menu_h).max(full_rect.top() + 16.0),
                    );
                    egui::Area::new(egui::Id::new("mpv_ext_subs_popover"))
                        .fixed_pos(menu_pos)
                        .order(egui::Order::Foreground)
                        .show(ctx, |ui| {
                            egui::Frame::none()
                                .fill(Color32::from_rgba_unmultiplied(15, 17, 23, 244))
                                .stroke(egui::Stroke::new(1.0, Color32::from_white_alpha(40)))
                                .rounding(12.0)
                                .inner_margin(egui::Margin::same(11.0))
                                .show(ui, |ui| {
                                    ui.set_width(menu_w - 22.0);
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new("External Subtitles")
                                                .font(font_bold(13.0))
                                                .color(Color32::WHITE),
                                        );
                                        ui.add_space(4.0);
                                        ui.label(
                                            RichText::new("OpenSubtitles")
                                                .font(font_regular(11.0))
                                                .color(p.primary),
                                        );
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            if ui
                                                .add(
                                                    egui::Button::new(
                                                        RichText::new("Search")
                                                            .font(font_bold(11.0))
                                                            .color(Color32::WHITE),
                                                    )
                                                    .fill(Color32::from_white_alpha(26))
                                                    .rounding(6.0),
                                                )
                                                .clicked()
                                            {
                                                search_ext_subs = true;
                                            }
                                        });
                                    });
                                    ui.add_space(6.0);
                                    ui.add(
                                        egui::TextEdit::singleline(&mut pv.sub_filter)
                                            .desired_width(ui.available_width())
                                            .hint_text("Filter language (e.g. English, Spanish)…"),
                                    );
                                    ui.add_space(6.0);

                                    let filter_q = pv.sub_filter.trim().to_lowercase();
                                    let mut chosen_sub: Option<(String, String, String)> = None;

                                    egui::ScrollArea::vertical()
                                        .id_salt("mpv_ext_subs_list")
                                        .max_height(180.0)
                                        .show(ui, |ui| {
                                            if pv.sub_loading {
                                                ui.horizontal(|ui| {
                                                    ui.spinner();
                                                    ui.add_space(6.0);
                                                    text(ui, "Searching OpenSubtitles…", 12.5, Color32::from_white_alpha(200));
                                                });
                                            } else if let Some(ref e) = pv.sub_error {
                                                text(ui, e, 12.0, p.error);
                                            } else if pv.sub_results.is_empty() {
                                                text(ui, "Click Search to find subtitles for this episode.", 12.0, Color32::from_white_alpha(180));
                                            } else {
                                                let mut shown = 0usize;
                                                for sub in &pv.sub_results {
                                                    if !filter_q.is_empty()
                                                        && !sub.lang_label.to_lowercase().contains(&filter_q)
                                                        && !sub.lang.to_lowercase().contains(&filter_q)
                                                        && !sub.release.to_lowercase().contains(&filter_q)
                                                    {
                                                        continue;
                                                    }
                                                    shown += 1;
                                                    let active = pv.sub_active_id.as_deref() == Some(sub.id.as_str());
                                                    let (rr, rresp) = ui.allocate_exact_size(
                                                        vec2(ui.available_width(), 34.0),
                                                        Sense::click(),
                                                    );
                                                    let rfill = if active {
                                                        Palette::alpha(p.primary, 52)
                                                    } else if rresp.hovered() {
                                                        Color32::from_white_alpha(22)
                                                    } else {
                                                        Color32::TRANSPARENT
                                                    };
                                                    ui.painter().rect_filled(rr, 7.0, rfill);
                                                    if active {
                                                        ui.painter().rect_stroke(
                                                            rr,
                                                            7.0,
                                                            egui::Stroke::new(1.0, Palette::alpha(p.primary, 150)),
                                                        );
                                                    }
                                                    let lp = Rect::from_min_size(
                                                        egui::pos2(rr.left() + 6.0, rr.center().y - 9.5),
                                                        vec2(66.0, 19.0),
                                                    );
                                                    ui.painter().rect_filled(
                                                        lp,
                                                        5.0,
                                                        if active { p.primary } else { Color32::from_white_alpha(28) },
                                                    );
                                                    ui.painter().text(
                                                        lp.center(),
                                                        Align2::CENTER_CENTER,
                                                        ui_theme::ellipsize(ctx, &sub.lang_label, &font_bold(10.5), 60.0),
                                                        font_bold(10.5),
                                                        if active { p.on_primary } else { Color32::WHITE },
                                                    );
                                                    let rel_w = (rr.right() - lp.right() - 24.0).max(60.0);
                                                    let rel_shown = ui_theme::ellipsize(
                                                        ctx,
                                                        &sub.release,
                                                        &font_regular(11.5),
                                                        rel_w,
                                                    );
                                                    ui.painter().text(
                                                        egui::pos2(lp.right() + 8.0, rr.center().y),
                                                        Align2::LEFT_CENTER,
                                                        rel_shown,
                                                        font_regular(11.5),
                                                        if active { Color32::WHITE } else { Color32::from_white_alpha(210) },
                                                    );
                                                    if active {
                                                        ui.painter().circle_filled(
                                                            egui::pos2(rr.right() - 10.0, rr.center().y),
                                                            3.5,
                                                            p.primary,
                                                        );
                                                    }
                                                    if rresp
                                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                        .on_hover_text(&sub.release)
                                                        .clicked()
                                                    {
                                                        chosen_sub = Some((
                                                            sub.id.clone(),
                                                            sub.lang_label.clone(),
                                                            sub.url.clone(),
                                                        ));
                                                    }
                                                    ui.add_space(2.0);
                                                }
                                                if shown == 0 {
                                                    text(ui, "No subtitles match that language filter.", 12.0, Color32::from_white_alpha(180));
                                                }
                                            }
                                        });

                                    if let Some((sid, lang_lbl, sub_url)) = chosen_sub {
                                        if let Some(pl) = &pv.player {
                                            pl.add_subtitle(sub_url.clone());
                                            pv.active_sub_path = Some(sub_url);
                                            pv.sub_active_id = Some(sid);
                                            pv.osd_toast = Some((format!("Subtitle loaded ({lang_lbl})"), now));
                                            pv.sub_menu_open = false;
                                        }
                                    }

                                    ui.add_space(6.0);
                                    ui.separator();
                                    ui.add_space(5.0);
                                    ui.label(
                                        RichText::new("Or paste .srt / .ass / .vtt URL or local path")
                                            .font(font_regular(11.0))
                                            .color(Color32::from_white_alpha(175)),
                                    );
                                    ui.add_space(3.0);
                                    ui.horizontal(|ui| {
                                        let w = (ui.available_width() - 122.0).max(90.0);
                                        let edit_resp = ui.add(
                                            egui::TextEdit::singleline(&mut pv.custom_sub_url)
                                                .desired_width(w)
                                                .hint_text("https://… or /path/to/sub.srt"),
                                        );
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new("Browse")
                                                        .font(font_medium(11.5))
                                                        .color(Color32::WHITE),
                                                )
                                                .fill(Color32::from_white_alpha(26))
                                                .rounding(6.0),
                                            )
                                            .on_hover_text("Browse local .srt/.ass/.vtt files (works on Wayland/Niri & X11)")
                                            .clicked()
                                        {
                                            pv.sub_browser_open = true;
                                            pv.sub_menu_open = false;
                                        }
                                        let load_clicked = ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new("Load")
                                                        .font(font_bold(11.5))
                                                        .color(p.on_primary),
                                                )
                                                .fill(p.primary)
                                                .rounding(6.0),
                                            )
                                            .clicked()
                                            || (edit_resp.lost_focus()
                                                && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                                        if load_clicked {
                                            let u = pv.custom_sub_url.trim().to_string();
                                            if !u.is_empty() {
                                                if let Some(pl) = &pv.player {
                                                    pl.add_subtitle(u.clone());
                                                    pv.active_sub_path = Some(u);
                                                    pv.sub_active_id = Some("custom".to_string());
                                                    pv.osd_toast = Some(("Custom subtitle loaded".to_string(), now));
                                                    pv.sub_menu_open = false;
                                                }
                                            }
                                        }
                                    });
                                });
                        });
                }

                // Custom Floating Glassmorphic Stream Selector Popover (replaces ugly ComboBox!)
                if pv.stream_menu_open && !pv.streams.is_empty() {
                    let max_srv_w = pv
                        .streams
                        .iter()
                        .map(|s| {
                            ctx.fonts(|f| {
                                f.layout_no_wrap(s.server.clone(), font_medium(12.5), Color32::WHITE)
                                    .size()
                                    .x
                            })
                        })
                        .fold(0.0_f32, f32::max);
                    let menu_w = (max_srv_w + 118.0).clamp(264.0, 460.0);
                    let row_h = 34.0_f32;
                    let visible_rows = pv.streams.len().min(8);
                    let menu_h = 40.0 + (visible_rows as f32) * row_h + 44.0;
                    let menu_pos = egui::pos2(
                        (stream_btn_anchor_x + 12.0 - menu_w).max(bar_left),
                        (controls_y - 22.0 - menu_h).max(full_rect.top() + 16.0),
                    );
                    egui::Area::new(egui::Id::new("mpv_stream_popover"))
                        .fixed_pos(menu_pos)
                        .order(egui::Order::Foreground)
                        .show(ctx, |ui| {
                            egui::Frame::none()
                                .fill(Color32::from_rgba_unmultiplied(15, 17, 23, 242))
                                .stroke(egui::Stroke::new(1.0, Color32::from_white_alpha(38)))
                                .rounding(12.0)
                                .inner_margin(egui::Margin::same(10.0))
                                .show(ui, |ui| {
                                    ui.set_width(menu_w - 20.0);
                                    // Header + buffer badge
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new("Streams & Quality")
                                                .font(font_bold(12.5))
                                                .color(Color32::from_white_alpha(230)),
                                        );
                                        if snap.cache_duration > 0.5 {
                                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                ui.label(
                                                    RichText::new(format!("{:.0}s buf", snap.cache_duration))
                                                        .font(font_regular(11.0))
                                                        .color(Color32::from_rgb(100, 225, 155)),
                                                );
                                            });
                                        }
                                    });
                                    ui.add_space(6.0);

                                    egui::ScrollArea::vertical()
                                        .max_height((visible_rows as f32) * row_h)
                                        .show(ui, |ui| {
                                            for (idx, st) in pv.streams.iter().enumerate() {
                                                let active = idx == pv.selected_stream;
                                                let (rr, rresp) = ui.allocate_exact_size(
                                                    vec2(ui.available_width(), row_h - 2.0),
                                                    Sense::click(),
                                                );
                                                let rfill = if active {
                                                    Palette::alpha(p.primary, 52)
                                                } else if rresp.hovered() {
                                                    Color32::from_white_alpha(20)
                                                } else {
                                                    Color32::TRANSPARENT
                                                };
                                                ui.painter().rect_filled(rr, 7.0, rfill);
                                                if active {
                                                    ui.painter().rect_stroke(
                                                        rr,
                                                        7.0,
                                                        egui::Stroke::new(1.0, Palette::alpha(p.primary, 150)),
                                                    );
                                                }
                                                // Quality badge
                                                let q_pill = Rect::from_min_size(
                                                    egui::pos2(rr.left() + 8.0, rr.center().y - 9.5),
                                                    vec2(52.0, 19.0),
                                                );
                                                ui.painter().rect_filled(
                                                    q_pill,
                                                    5.0,
                                                    if active { p.primary } else { Color32::from_white_alpha(28) },
                                                );
                                                ui.painter().text(
                                                    q_pill.center(),
                                                    Align2::CENTER_CENTER,
                                                    &st.quality,
                                                    font_bold(10.5),
                                                    if active { p.on_primary } else { Color32::WHITE },
                                                );
                                                // Server name
                                                ui.painter().text(
                                                    egui::pos2(q_pill.right() + 10.0, rr.center().y),
                                                    Align2::LEFT_CENTER,
                                                    &st.server,
                                                    font_medium(12.5),
                                                    if active { Color32::WHITE } else { Color32::from_white_alpha(205) },
                                                );
                                                // Active indicator dot
                                                if active {
                                                    ui.painter().circle_filled(
                                                        egui::pos2(rr.right() - 12.0, rr.center().y),
                                                        3.5,
                                                        p.primary,
                                                    );
                                                }
                                                if rresp
                                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                    .clicked()
                                                {
                                                    if !active {
                                                        switch_quality = Some(idx);
                                                    }
                                                    pv.stream_menu_open = false;
                                                }
                                                ui.add_space(2.0);
                                            }
                                        });

                                    ui.add_space(4.0);
                                    ui.separator();
                                    ui.add_space(4.0);
                                    let (er, eresp) = ui.allocate_exact_size(
                                        vec2(ui.available_width(), 28.0),
                                        Sense::click(),
                                    );
                                    if eresp.hovered() {
                                        ui.painter().rect_filled(er, 7.0, Color32::from_white_alpha(20));
                                    }
                                    let ext_label = match ext_player_pref {
                                        crate::settings::ExternalVideoPlayer::Mpv => "Open in External MPV",
                                        crate::settings::ExternalVideoPlayer::Vlc => "Open in External VLC",
                                        crate::settings::ExternalVideoPlayer::Auto => "Open in External MPV / VLC",
                                    };
                                    ui.painter().text(
                                        er.center(),
                                        Align2::CENTER_CENTER,
                                        ext_label,
                                        font_medium(12.0),
                                        Color32::from_white_alpha(210),
                                    );
                                    if eresp
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        open_external = true;
                                        pv.stream_menu_open = false;
                                    }
                                });
                        });
                }
            }

            // Built-in Subtitle File Browser modal (zero external dependencies — works on Niri/Wayland & X11)
            if pv.sub_browser_open {
                if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                    pv.sub_browser_open = false;
                }
                let modal_w = (full_rect.width() - 64.0).clamp(380.0, 560.0);
                let modal_h = (full_rect.height() - 96.0).clamp(320.0, 480.0);
                let mut picked_file: Option<std::path::PathBuf> = None;
                let mut nav_dir: Option<std::path::PathBuf> = None;
                let mut close_browser = false;

                egui::Area::new(egui::Id::new("mpv_sub_browser_modal"))
                    .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
                    .order(egui::Order::Foreground)
                    .show(ctx, |ui| {
                        egui::Frame::none()
                            .fill(Color32::from_rgba_unmultiplied(15, 17, 23, 248))
                            .stroke(egui::Stroke::new(1.0_f32, Color32::from_white_alpha(45)))
                            .rounding(14.0)
                            .inner_margin(egui::Margin::same(14.0))
                            .show(ui, |ui| {
                                ui.set_width(modal_w);
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new("Select Subtitle File")
                                            .font(font_bold(15.0))
                                            .color(Color32::WHITE),
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new("×").font(font_bold(15.0)).color(Color32::WHITE),
                                                )
                                                .fill(Color32::from_white_alpha(20))
                                                .rounding(6.0),
                                            )
                                            .clicked()
                                        {
                                            close_browser = true;
                                        }
                                    });
                                });
                                ui.add_space(6.0);

                                // Quick-jump location chips
                                ui.horizontal_wrapped(|ui| {
                                    if let Some(parent) = pv.sub_browser_dir.parent() {
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new("⬆ Up").font(font_medium(11.5)).color(Color32::WHITE),
                                                )
                                                .fill(Color32::from_white_alpha(24))
                                                .rounding(6.0),
                                            )
                                            .clicked()
                                        {
                                            nav_dir = Some(parent.to_path_buf());
                                        }
                                    }
                                    if let Ok(home) = std::env::var("HOME") {
                                        let h = std::path::PathBuf::from(&home);
                                        for (label, sub) in [
                                            ("Downloads", Some("Downloads")),
                                            ("Videos", Some("Videos")),
                                            ("Desktop", Some("Desktop")),
                                            ("Home", None),
                                        ] {
                                            let target = match sub {
                                                Some(s) => h.join(s),
                                                None => h.clone(),
                                            };
                                            if target.is_dir() {
                                                let active = pv.sub_browser_dir == target;
                                                if ui
                                                    .add(
                                                        egui::Button::new(
                                                            RichText::new(label)
                                                                .font(font_medium(11.5))
                                                                .color(if active { p.on_primary } else { Color32::WHITE }),
                                                        )
                                                        .fill(if active { p.primary } else { Color32::from_white_alpha(18) })
                                                        .rounding(6.0),
                                                    )
                                                    .clicked()
                                                {
                                                    nav_dir = Some(target);
                                                }
                                            }
                                        }
                                    }
                                });

                                ui.add_space(5.0);
                                ui.label(
                                    RichText::new(pv.sub_browser_dir.to_string_lossy().as_ref())
                                        .font(font_regular(11.5))
                                        .color(Color32::from_white_alpha(160)),
                                );
                                ui.add_space(4.0);
                                ui.add(
                                    egui::TextEdit::singleline(&mut pv.sub_browser_filter)
                                        .desired_width(ui.available_width())
                                        .hint_text("Filter folders or .srt / .ass / .vtt files…"),
                                );
                                ui.add_space(6.0);

                                let mut dirs: Vec<std::path::PathBuf> = Vec::new();
                                let mut files: Vec<std::path::PathBuf> = Vec::new();
                                let flt = pv.sub_browser_filter.trim().to_ascii_lowercase();
                                if let Ok(rd) = std::fs::read_dir(&pv.sub_browser_dir) {
                                    for entry in rd.flatten() {
                                        let path = entry.path();
                                        let name = entry.file_name().to_string_lossy().into_owned();
                                        if name.starts_with('.') {
                                            continue;
                                        }
                                        if !flt.is_empty() && !name.to_ascii_lowercase().contains(&flt) {
                                            continue;
                                        }
                                        if path.is_dir() {
                                            dirs.push(path);
                                        } else if let Some(ext) = path
                                            .extension()
                                            .and_then(|e| e.to_str())
                                            .map(|s| s.to_ascii_lowercase())
                                        {
                                            if matches!(ext.as_str(), "srt" | "ass" | "ssa" | "vtt" | "sub" | "idx") {
                                                files.push(path);
                                            }
                                        }
                                    }
                                }
                                dirs.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
                                files.sort_by(|a, b| a.file_name().cmp(&b.file_name()));

                                let list_h = (modal_h - 155.0).max(160.0);
                                egui::ScrollArea::vertical()
                                    .id_salt("mpv_sub_browser_scroll")
                                    .max_height(list_h)
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        if dirs.is_empty() && files.is_empty() {
                                            ui.add_space(16.0);
                                            ui.label(
                                                RichText::new("No folders or subtitle files (.srt, .ass, .vtt, .sub) here.")
                                                    .font(font_regular(12.5))
                                                    .color(Color32::from_white_alpha(150)),
                                            );
                                        }
                                        for d in dirs {
                                            let dname = d
                                                .file_name()
                                                .and_then(|n| n.to_str())
                                                .unwrap_or("folder");
                                            let (rr, rresp) = ui.allocate_exact_size(
                                                vec2(ui.available_width(), 30.0),
                                                Sense::click(),
                                            );
                                            if rresp.hovered() {
                                                ui.painter().rect_filled(rr, 6.0, Color32::from_white_alpha(18));
                                            }
                                            ui.painter().text(
                                                egui::pos2(rr.left() + 10.0, rr.center().y),
                                                Align2::LEFT_CENTER,
                                                format!("📁  {dname}"),
                                                font_medium(12.5),
                                                Color32::from_rgb(160, 200, 255),
                                            );
                                            if rresp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                                nav_dir = Some(d);
                                            }
                                        }
                                        for f in files {
                                            let fname = f
                                                .file_name()
                                                .and_then(|n| n.to_str())
                                                .unwrap_or("subtitle");
                                            let (rr, rresp) = ui.allocate_exact_size(
                                                vec2(ui.available_width(), 30.0),
                                                Sense::click(),
                                            );
                                            if rresp.hovered() {
                                                ui.painter().rect_filled(rr, 6.0, Palette::alpha(p.primary, 48));
                                            }
                                            ui.painter().text(
                                                egui::pos2(rr.left() + 10.0, rr.center().y),
                                                Align2::LEFT_CENTER,
                                                format!("💬  {fname}"),
                                                font_regular(12.5),
                                                Color32::WHITE,
                                            );
                                            if rresp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                                picked_file = Some(f);
                                            }
                                        }
                                    });
                            });
                    });

                if close_browser {
                    pv.sub_browser_open = false;
                }
                if let Some(nd) = nav_dir {
                    pv.sub_browser_dir = nd;
                    pv.sub_browser_filter.clear();
                }
                if let Some(pf) = picked_file {
                    let p_str = pf.to_string_lossy().into_owned();
                    let fname = pf
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("subtitle")
                        .to_string();
                    if let Some(pl) = &pv.player {
                        pl.add_subtitle(p_str.clone());
                        pv.active_sub_path = Some(p_str);
                        pv.sub_active_id = Some("local".to_string());
                        pv.osd_toast = Some((format!("Loaded subtitle: {fname}"), now));
                    }
                    pv.sub_browser_open = false;
                }
            }

            let next_ms = if pv.loading_stream || snap.buffering || pv.osd_toast.is_some() {
                100
            } else if show_osd {
                250
            } else {
                500
            };
            ctx.request_repaint_after(std::time::Duration::from_millis(next_ms));
        }

        if let Some(entry) = progress_to_save {
            self.desktop
                .anime
                .progress
                .insert((entry.anilist_id, entry.episode.clone()), entry);
            anime::save_anime_progress(&self.desktop.anime.progress);
        }
        if search_ext_subs {
            self.trigger_external_sub_search(ctx);
        }
        // Auto-open in external player when "Always open in external player" is enabled
        let always_ext = self.settings.always_external_player;
        let should_auto_ext = always_ext
            && self
                .desktop
                .anime
                .player_view
                .as_ref()
                .map(|pv| !pv.auto_ext_launched && !pv.external_active && !pv.loading_stream && !pv.streams.is_empty())
                .unwrap_or(false);
        if should_auto_ext {
            if let Some(pv) = self.desktop.anime.player_view.as_mut() {
                pv.auto_ext_launched = true;
            }
        }
        let open_external = open_external || should_auto_ext;

        // Poll MPV Lua keybind signal file (Shift+N / > = next episode, Shift+P / < = prev episode)
        let mut ext_nav_action: Option<String> = None;
        let ext_is_on = self
            .desktop
            .anime
            .player_view
            .as_ref()
            .map(|pv| pv.external_active)
            .unwrap_or(false);
        if ext_is_on {
            if let Some(cmd) = mpv_player::take_external_nav_cmd() {
                ext_nav_action = Some(cmd);
            }
            // Centered overlay card: "Playing on external player — Restore here? [Yes]" + Prev/Next Episode
            let mut restore_here = false;
            let mut nav_prev = false;
            let mut nav_next = false;
            let mut back_out = false;
            let (ep_title_disp, ext_lbl, has_prev, has_next) = {
                let pv = self.desktop.anime.player_view.as_ref().unwrap();
                let idx = pv.episodes.iter().position(|e| e == &pv.current_episode);
                let hp = idx.map(|i| i > 0).unwrap_or(false);
                let hn = idx.map(|i| i + 1 < pv.episodes.len()).unwrap_or(false);
                let title = if pv.is_movie {
                    pv.item.title.clone()
                } else {
                    format!("{} — {}", pv.item.title, pv.current_episode)
                };
                (title, pv.external_player_label.clone(), hp, hn)
            };
            egui::Area::new(egui::Id::new("comichut_ext_player_overlay"))
                .order(egui::Order::Foreground)
                .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
                .show(ctx, |ui| {
                    egui::Frame::none()
                        .fill(Color32::from_rgba_unmultiplied(16, 18, 24, 248))
                        .stroke(egui::Stroke::new(1.0, p.outline_variant))
                        .rounding(18.0)
                        .inner_margin(egui::Margin::symmetric(34.0, 28.0))
                        .shadow(egui::epaint::Shadow {
                            offset: vec2(0.0, 12.0),
                            blur: 32.0,
                            spread: 0.0,
                            color: Color32::from_black_alpha(180),
                        })
                        .show(ui, |ui| {
                            ui.set_min_width(340.0);
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    RichText::new("Playing on external player")
                                        .font(font_bold(20.0))
                                        .color(Color32::WHITE),
                                );
                                ui.add_space(6.0);
                                ui.label(
                                    RichText::new(ep_title_disp)
                                        .font(font_medium(14.0))
                                        .color(p.primary),
                                );
                                if !ext_lbl.is_empty() {
                                    ui.add_space(4.0);
                                    ui.label(
                                        RichText::new(ext_lbl)
                                            .font(font_regular(12.0))
                                            .color(p.on_surface_variant),
                                    );
                                }
                                ui.add_space(16.0);
                                ui.label(
                                    RichText::new("Restore here?")
                                        .font(font_bold(15.0))
                                        .color(p.on_surface),
                                );
                                ui.add_space(10.0);
                                ui.horizontal(|ui| {
                                    ui.add_space(46.0);
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("Yes")
                                                    .font(font_bold(13.5))
                                                    .color(p.on_primary),
                                            )
                                            .fill(p.primary)
                                            .rounding(999.0)
                                            .min_size(vec2(110.0, 36.0)),
                                        )
                                        .clicked()
                                    {
                                        restore_here = true;
                                    }
                                    ui.add_space(10.0);
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("Back")
                                                    .font(font_bold(13.5))
                                                    .color(p.on_surface),
                                            )
                                            .fill(p.surface_high)
                                            .stroke(egui::Stroke::new(1.0, p.outline_variant))
                                            .rounding(999.0)
                                            .min_size(vec2(100.0, 36.0)),
                                        )
                                        .clicked()
                                    {
                                        back_out = true;
                                    }
                                });
                                if has_prev || has_next {
                                    ui.add_space(16.0);
                                    ui.horizontal(|ui| {
                                        ui.add_space(28.0);
                                        if ui
                                            .add_enabled(
                                                has_prev,
                                                egui::Button::new(
                                                    RichText::new("< Prev Episode")
                                                        .font(font_bold(12.0))
                                                        .color(p.on_surface),
                                                )
                                                .fill(p.surface_high)
                                                .rounding(10.0)
                                                .min_size(vec2(126.0, 30.0)),
                                            )
                                            .clicked()
                                        {
                                            nav_prev = true;
                                        }
                                        ui.add_space(8.0);
                                        if ui
                                            .add_enabled(
                                                has_next,
                                                egui::Button::new(
                                                    RichText::new("Next Episode >")
                                                        .font(font_bold(12.0))
                                                        .color(p.on_surface),
                                                )
                                                .fill(p.surface_high)
                                                .rounding(10.0)
                                                .min_size(vec2(126.0, 30.0)),
                                            )
                                            .clicked()
                                        {
                                            nav_next = true;
                                        }
                                    });
                                    ui.add_space(6.0);
                                    ui.label(
                                        RichText::new("In MPV: press Shift+N (>) for next, Shift+P (<) for previous")
                                            .font(font_regular(10.5))
                                            .color(p.on_surface_variant),
                                    );
                                }
                            });
                        });
                });

            if restore_here {
                if let Some(pv) = self.desktop.anime.player_view.as_mut() {
                    pv.external_active = false;
                    if let Some(pl) = &pv.player {
                        pl.set_paused(false);
                    }
                }
            } else if back_out {
                close_player = true;
            } else if nav_next {
                ext_nav_action = Some("next".to_string());
            } else if nav_prev {
                ext_nav_action = Some("prev".to_string());
            }
        }
        if let Some(nav) = ext_nav_action {
            if let Some(pv) = self.desktop.anime.player_view.as_ref() {
                if let Some(idx) = pv.episodes.iter().position(|e| e == &pv.current_episode) {
                    if nav == "next" && idx + 1 < pv.episodes.len() {
                        switch_ep = Some(pv.episodes[idx + 1].clone());
                    } else if nav == "prev" && idx > 0 {
                        switch_ep = Some(pv.episodes[idx - 1].clone());
                    }
                }
            }
        }
        if open_external {
            let now_ext = ctx.input(|i| i.time);
            if let Some(pv) = self.desktop.anime.player_view.as_mut() {
                if let Some(st) = pv.streams.get(pv.selected_stream).cloned() {
                    let title = format!("{} — Episode {}", pv.item.title, pv.current_episode);
                    let cur_pos = pv
                        .player
                        .as_ref()
                        .map(|pl| pl.snapshot().position)
                        .unwrap_or(0.0);
                    let extra_sub = pv.active_sub_path.as_deref();
                    match mpv_player::launch_external_player(&st, &title, cur_pos, extra_sub, ext_player_pref) {
                        Ok(msg) => {
                            if let Some(pl) = &pv.player {
                                pl.set_paused(true);
                            }
                            pv.external_active = true;
                            pv.external_player_label = msg.clone();
                            pv.osd_toast = Some((msg.clone(), now_ext));
                            pv.status = Some(msg);
                        }
                        Err(e) => {
                            pv.osd_toast = Some((e.clone(), now_ext));
                            pv.error = Some(e);
                        }
                    }
                }
            }
        }
        if let Some(idx) = switch_quality {
            if let Some(pv) = self.desktop.anime.player_view.as_mut() {
                let cur_pos = pv
                    .player
                    .as_ref()
                    .map(|pl| pl.snapshot().position)
                    .unwrap_or(0.0);
                pv.selected_stream = idx;
                if let (Some(pl), Some(st)) = (&pv.player, pv.streams.get(idx).cloned()) {
                    let label = format!("Switched to {} · {}", st.quality, st.server);
                    pl.load_stream(st, cur_pos);
                    pv.osd_toast = Some((label, now));
                }
            }
        }
        if let Some(new_dub) = switch_audio_mode {
            let task = self.desktop.anime.player_view.as_mut().map(|pv| {
                let cur_pos = pv
                    .player
                    .as_ref()
                    .map(|pl| pl.snapshot().position)
                    .unwrap_or(0.0);
                pv.gen += 1;
                let gen = pv.gen;
                pv.prev_dub_on_switch = Some(pv.dub);
                pv.resume_pos_override = Some(cur_pos);
                pv.loading_stream = true;
                let label = if new_dub { "DUB" } else { "SUB" };
                pv.status = Some(format!("Switching to {label}…"));
                let now = ctx.input(|i| i.time);
                pv.osd_toast = Some((format!("Switching to {label}…"), now));
                (gen, pv.miruro_id.clone(), pv.current_episode.clone())
            });
            if let Some((gen, mid_c, ep_c)) = task {
                let tx = self.desktop.anime.tx.clone();
                let ctx2 = ctx.clone();
                thread::spawn(move || {
                    let res = anime::miruro_streams(&mid_c, &ep_c, new_dub);
                    let _ = tx.send(AnimeMsg::StreamsLoaded {
                        gen,
                        episode: ep_c,
                        dub: new_dub,
                        result: res,
                    });
                    ctx2.request_repaint();
                });
            }
        }
        if let Some(ep) = switch_ep {
            if let Some(pv) = self.desktop.anime.player_view.as_ref() {
                let item = pv.item.clone();
                let mid = pv.miruro_id.clone();
                let eps = pv.episodes.clone();
                let dub = pv.dub;
                self.start_anime_episode(ctx, item, mid, eps, ep, dub);
            }
        }
        if open_ep_selector {
            let item = self.desktop.anime.player_view.as_ref().map(|pv| pv.item.clone());
            self.close_anime_player(Some(ctx));
            if let Some(it) = item {
                let already_open = self
                    .desktop
                    .anime
                    .details
                    .as_ref()
                    .map(|d| d.item.anilist_id == it.anilist_id)
                    .unwrap_or(false);
                if !already_open {
                    self.open_anime_details(ctx, it);
                }
            }
        } else if close_player {
            let keep_details = self
                .desktop
                .anime
                .player_view
                .as_ref()
                .map(|pv| pv.opened_from_details)
                .unwrap_or(true);
            self.close_anime_player(Some(ctx));
            if !keep_details {
                self.desktop.anime.details = None;
            }
        }
    }
}

fn fmt_countdown(secs: i64) -> String {
    let s = secs.max(0);
    let days = s / 86400;
    let hours = (s % 86400) / 3600;
    let mins = (s % 3600) / 60;
    if days > 0 {
        format!("{days}d {hours}h")
    } else if hours > 0 {
        format!("{hours}h {mins}m")
    } else {
        format!("{}m", mins.max(1))
    }
}

fn fmt_time(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    let h = s / 3600;
    let m = (s % 3600) / 60;
    let r = s % 60;
    if h > 0 {
        format!("{h}:{m:02}:{r:02}")
    } else {
        format!("{m:02}:{r:02}")
    }
}

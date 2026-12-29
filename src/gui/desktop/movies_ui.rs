//! Movies & Series workspace (same dark aesthetic as Anime UI):
//! - Catalogs & IMDb ratings from Cinemeta (zero API keys)
//! - Direct MovieBox stream + subtitle resolution (no Stremio/Nuvio server)
//! - "Wrong video?" MovieBox match switcher
//! - Reusable Search History dropdown widget & smooth rounded-corner hero card shadow helper

use super::*;
use crate::anime::{AnimeItem, AnimeStream, ExternalSubtitle};
use crate::movies::{
    self, MediaEpisode, MediaFilter, MediaItem, MediaLibraryEntry, MediaMeta, MediaProgressEntry,
    MediaSort, MovieBoxCandidate, MovieBoxStream, MovieBoxSubtitle,
};
use crate::mpv_player::EmbeddedMpvPlayer;
use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

// ---------------------------------------------------------------- Shared UI Helpers

/// Draw a smooth left, bottom, and right edge vignette over a rounded hero banner
/// extending ALL the way to `hero_r.right()` without clipping or abrupt seams on corners.
pub(in crate::gui) fn paint_hero_scrim_smooth(
    painter: &egui::Painter,
    hero_r: Rect,
    radius: f32,
) {
    let r = radius.clamp(0.0, hero_r.height() * 0.5).min(hero_r.width() * 0.5);
    let yt = hero_r.top();
    let yb = hero_r.bottom();
    let xl = hero_r.left();
    let xr = hero_r.right();

    // Left strong gradient fade (for hero title & description readability)
    let scrim_l = Color32::from_rgba_unmultiplied(10, 12, 18, 245);
    let scrim_m = Color32::from_rgba_unmultiplied(10, 12, 18, 188);
    let scrim_zero = Color32::from_rgba_unmultiplied(10, 12, 18, 0);

    // Helper: horizontal span inset at vertical coordinate y so rounded corners never bleed outside
    let corner_inset = |y: f32| -> f32 {
        let dy_top = (yt + r) - y;
        let dy_bot = y - (yb - r);
        let dy = dy_top.max(dy_bot);
        if dy <= 0.0 || r <= 0.0 {
            0.0
        } else {
            let clamped = dy.min(r);
            r - (r * r - clamped * clamped).max(0.0).sqrt()
        }
    };

    // Sample Y bands finely in the rounded top/bottom zones so the mesh hugs the exact 16px arc
    let mut ys: Vec<f32> = Vec::with_capacity(20);
    let corner_steps = 6;
    for i in 0..=corner_steps {
        ys.push(yt + r * (i as f32 / corner_steps as f32));
    }
    let bv_top = (yb - 88.0).max(yt + r + 1.0);
    if bv_top < yb - r {
        ys.push(bv_top);
    }
    for i in 0..=corner_steps {
        let y = (yb - r) + r * (i as f32 / corner_steps as f32);
        if ys.last().copied().unwrap_or(-1.0) < y - 0.1 {
            ys.push(y);
        }
    }

    let lerp_c = |a: Color32, b: Color32, t: f32| -> Color32 {
        let t = t.clamp(0.0, 1.0);
        Color32::from_rgba_unmultiplied(
            (a.r() as f32 + (b.r() as f32 - a.r() as f32) * t) as u8,
            (a.g() as f32 + (b.g() as f32 - a.g() as f32) * t) as u8,
            (a.b() as f32 + (b.b() as f32 - a.b() as f32) * t) as u8,
            (a.a() as f32 + (b.a() as f32 - a.a() as f32) * t) as u8,
        )
    };

    // Horizontal color function combining left scrim + soft right-edge shadow all the way to xr
    let w = (xr - xl).max(1.0);
    let x_stops: [f32; 5] = [
        xl,
        xl + w * 0.46,
        xl + w * 0.80,
        (xr - 76.0).max(xl + w * 0.82),
        xr,
    ];
    let h_alpha = |x: f32| -> u8 {
        let t_left = if x <= x_stops[1] {
            let f = ((x - x_stops[0]) / (x_stops[1] - x_stops[0]).max(1.0)).clamp(0.0, 1.0);
            245.0 + (188.0 - 245.0) * f
        } else if x <= x_stops[2] {
            let f = ((x - x_stops[1]) / (x_stops[2] - x_stops[1]).max(1.0)).clamp(0.0, 1.0);
            188.0 * (1.0 - f)
        } else {
            0.0
        };
        let t_right = if x >= x_stops[3] {
            let f = ((x - x_stops[3]) / (x_stops[4] - x_stops[3]).max(1.0)).clamp(0.0, 1.0);
            115.0 * f * f
        } else {
            0.0
        };
        // Porter-Duff over
        let al = t_left / 255.0;
        let ar = t_right / 255.0;
        ((al + ar * (1.0 - al)).clamp(0.0, 1.0) * 255.0) as u8
    };
    let v_alpha = |y: f32| -> u8 {
        if y <= bv_top {
            0
        } else {
            let f = ((y - bv_top) / (yb - bv_top).max(1.0)).clamp(0.0, 1.0);
            (165.0 * f * f) as u8
        }
    };
    let combined = |x: f32, y: f32| -> Color32 {
        let ah = h_alpha(x) as f32 / 255.0;
        let av = v_alpha(y) as f32 / 255.0;
        let a = ((ah + av * (1.0 - ah)).clamp(0.0, 1.0) * 255.0) as u8;
        let _ = (scrim_l, scrim_m, scrim_zero, &lerp_c);
        Color32::from_rgba_unmultiplied(10, 12, 18, a)
    };

    let mut mesh = egui::epaint::Mesh::default();
    let cols = x_stops.len();
    for &y in &ys {
        let ins = corner_inset(y);
        let row_l = xl + ins;
        let row_r = xr - ins;
        for (ci, &x_raw) in x_stops.iter().enumerate() {
            let x = if ci == 0 {
                row_l
            } else if ci == cols - 1 {
                row_r
            } else {
                x_raw.clamp(row_l, row_r)
            };
            mesh.colored_vertex(egui::pos2(x, y), combined(x, y));
        }
    }
    let rows = ys.len();
    for ry in 0..rows.saturating_sub(1) {
        for cx in 0..cols.saturating_sub(1) {
            let i00 = (ry * cols + cx) as u32;
            let i10 = i00 + 1;
            let i01 = ((ry + 1) * cols + cx) as u32;
            let i11 = i01 + 1;
            mesh.add_triangle(i00, i10, i11);
            mesh.add_triangle(i00, i11, i01);
        }
    }
    painter.add(egui::Shape::mesh(mesh));
}

/// Reusable Search History popup dropdown rendered right below a search bar.
/// Returns `Some(selected_query)` if the user clicked a history entry.
pub(in crate::gui) fn show_search_history_dropdown(
    ctx: &Context,
    p: &Palette,
    anchor_rect: Rect,
    id_salt: &str,
    section: &str,
    open: &mut bool,
    items: &mut Vec<String>,
) -> Option<String> {
    if !*open || items.is_empty() {
        return None;
    }
    let mut picked: Option<String> = None;
    let mut remove_item: Option<String> = None;
    let mut clear_all = false;
    let width = anchor_rect.width().max(220.0).min(460.0);
    let pos = egui::pos2(anchor_rect.left(), anchor_rect.bottom() + 4.0);

    let area_resp = egui::Area::new(egui::Id::new(("search_hist_popup", id_salt)))
        .order(egui::Order::Foreground)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            egui::Frame::none()
                .fill(p.surface_high)
                .stroke(egui::Stroke::new(1.0, p.outline_variant))
                .rounding(12.0)
                .inner_margin(egui::Margin::symmetric(6.0, 6.0))
                .shadow(egui::epaint::Shadow {
                    offset: vec2(0.0, 8.0),
                    blur: 20.0,
                    spread: 0.0,
                    color: Color32::from_black_alpha(120),
                })
                .show(ui, |ui| {
                    ui.set_width(width - 12.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Recent searches")
                                .font(font_bold(11.0))
                                .color(p.on_surface_variant),
                        );
                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Clear history")
                                            .font(font_bold(10.5))
                                            .color(p.primary),
                                    )
                                    .frame(false),
                                )
                                .clicked()
                            {
                                clear_all = true;
                            }
                        });
                    });
                    ui.add_space(3.0);
                    for entry in items.iter() {
                        ui.horizontal(|ui| {
                            let row_w = (ui.available_width() - 26.0).max(100.0);
                            let btn = egui::Button::new(
                                RichText::new(entry)
                                    .font(font_regular(12.5))
                                    .color(p.on_surface),
                            )
                            .fill(Color32::TRANSPARENT)
                            .rounding(7.0)
                            .min_size(vec2(row_w, 26.0));
                            let r = ui.add(btn);
                            if r.hovered() {
                                ui.painter().rect_filled(r.rect, 7.0, p.surface_highest);
                                ui.painter().text(
                                    egui::pos2(r.rect.left() + 8.0, r.rect.center().y),
                                    Align2::LEFT_CENTER,
                                    entry,
                                    font_regular(12.5),
                                    p.on_surface,
                                );
                            }
                            if r.clicked() {
                                picked = Some(entry.clone());
                            }
                            let x_btn = egui::Button::new(
                                RichText::new("×")
                                    .font(font_bold(13.0))
                                    .color(p.on_surface_variant),
                            )
                            .fill(Color32::TRANSPARENT)
                            .rounding(6.0)
                            .min_size(vec2(22.0, 22.0));
                            if ui.add(x_btn).on_hover_text("Remove").clicked() {
                                remove_item = Some(entry.clone());
                            }
                        });
                    }
                });
        });

    if clear_all {
        movies::clear_search_history(section);
        items.clear();
        *open = false;
    } else if let Some(rem) = remove_item {
        movies::remove_search_history_item(section, &rem);
        items.retain(|s| s != &rem);
        if items.is_empty() {
            *open = false;
        }
    }

    if picked.is_some() {
        *open = false;
    } else if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        *open = false;
    } else if ctx.input(|i| i.pointer.any_pressed()) {
        if let Some(pp) = ctx.input(|i| i.pointer.interact_pos()) {
            let popup_r = area_resp.response.rect;
            if !popup_r.contains(pp) && !anchor_rect.contains(pp) {
                *open = false;
            }
        }
    }
    picked
}

// ---------------------------------------------------------------- Movies/Series State

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoviesTab {
    Home,
    Watchlist,
    History,
}

enum MoviesMsg {
    CatalogLoaded {
        gen: u64,
        append: bool,
        result: Result<Vec<MediaItem>, String>,
    },
    SearchLoaded {
        gen: u64,
        result: Result<Vec<MediaItem>, String>,
    },
    MetaLoaded {
        gen: u64,
        result: Result<MediaMeta, String>,
    },
    CandidatesLoaded {
        gen: u64,
        result: Result<Vec<MovieBoxCandidate>, String>,
    },
    StreamsLoaded {
        gen: u64,
        title: String,
        imdb_id: String,
        media_type: String,
        poster_url: String,
        season: Option<u32>,
        episode: Option<u32>,
        ep_title: Option<String>,
        start_secs: f64,
        matched_subject: String,
        matched_title: String,
        result: Result<(Vec<MovieBoxStream>, Vec<MovieBoxSubtitle>), String>,
    },
}

pub(in crate::gui) struct MoviesDetailView {
    pub item: MediaItem,
    pub meta: Option<MediaMeta>,
    pub loading: bool,
    pub error: Option<String>,
    pub selected_season: u32,
    pub gen: u64,
    // MovieBox matching / "Wrong video?" switcher
    pub candidates: Vec<MovieBoxCandidate>,
    pub candidates_loading: bool,
    pub candidates_error: Option<String>,
    pub matcher_open: bool,
    pub active_subject_id: Option<String>,
    pub active_subject_title: Option<String>,
    // Stream resolution status
    pub resolving_play: bool,
    pub play_error: Option<String>,
    pub last_streams: Vec<MovieBoxStream>,
    pub last_subs: Vec<MovieBoxSubtitle>,
    pub selected_stream: usize,
    pub selected_sub: Option<usize>,
}

pub(in crate::gui) struct MoviesUiState {
    pub tab: MoviesTab,
    pub filter: MediaFilter,
    pub sort: MediaSort,
    pub catalog: Vec<MediaItem>,
    pub catalog_loading: bool,
    pub catalog_error: Option<String>,
    pub catalog_skip: usize,
    pub catalog_gen: u64,
    pub catalog_initialized: bool,
    // Search
    pub search_query: String,
    pub search_results: Vec<MediaItem>,
    pub search_active: bool,
    pub search_loading: bool,
    pub search_error: Option<String>,
    pub search_gen: u64,
    pub search_hist_open: bool,
    pub search_history: Vec<String>,
    // Details
    pub details: Option<MoviesDetailView>,
    // Persistence
    pub library: Vec<MediaLibraryEntry>,
    pub progress: Vec<MediaProgressEntry>,
    pub match_overrides: HashMap<String, String>,
    // Playback channel
    tx: Sender<MoviesMsg>,
    rx: Receiver<MoviesMsg>,
    pub stream_gen: u64,
    pub status_toast: Option<(String, f64)>,
}

impl Default for MoviesUiState {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            tab: MoviesTab::Home,
            filter: MediaFilter::All,
            sort: MediaSort::Popular,
            catalog: Vec::new(),
            catalog_loading: false,
            catalog_error: None,
            catalog_skip: 0,
            catalog_gen: 0,
            catalog_initialized: false,
            search_query: String::new(),
            search_results: Vec::new(),
            search_active: false,
            search_loading: false,
            search_error: None,
            search_gen: 0,
            search_hist_open: false,
            search_history: movies::load_search_history("movies"),
            details: None,
            library: movies::load_library(),
            progress: movies::load_progress(),
            match_overrides: movies::load_match_overrides(),
            tx,
            rx,
            stream_gen: 0,
            status_toast: None,
        }
    }
}

impl ReaderApp {
    pub(in crate::gui) fn movies_start_catalog_load(&mut self, append: bool) {
        let st = &mut self.desktop.movies;
        st.catalog_initialized = true;
        st.catalog_gen = st.catalog_gen.wrapping_add(1);
        let gen = st.catalog_gen;
        let filter = st.filter;
        let sort = st.sort;
        let skip = if append { st.catalog_skip } else { 0 };
        st.catalog_loading = true;
        st.catalog_error = None;
        if !append {
            st.catalog_skip = 0;
        }
        let tx = st.tx.clone();
        thread::spawn(move || {
            let result = movies::fetch_catalog(filter, sort, skip);
            let _ = tx.send(MoviesMsg::CatalogLoaded { gen, append, result });
        });
    }

    fn movies_run_search(&mut self, query: String) {
        let q = query.trim().to_string();
        if q.is_empty() {
            self.desktop.movies.search_active = false;
            self.desktop.movies.search_results.clear();
            self.desktop.movies.search_error = None;
            return;
        }
        movies::add_search_history("movies", &q);
        self.desktop.movies.search_history = movies::load_search_history("movies");
        self.desktop.movies.search_query = q.clone();
        self.desktop.movies.search_active = true;
        self.desktop.movies.search_loading = true;
        self.desktop.movies.search_error = None;
        self.desktop.movies.search_gen = self.desktop.movies.search_gen.wrapping_add(1);
        let gen = self.desktop.movies.search_gen;
        let filter = self.desktop.movies.filter;
        let tx = self.desktop.movies.tx.clone();
        thread::spawn(move || {
            let result = movies::search_catalog(&q, filter);
            let _ = tx.send(MoviesMsg::SearchLoaded { gen, result });
        });
    }

    pub(in crate::gui) fn movies_open_details(&mut self, item: MediaItem) {
        self.desktop.movies.stream_gen = self.desktop.movies.stream_gen.wrapping_add(1);
        let gen = self.desktop.movies.stream_gen;
        let override_sid = self.desktop.movies.match_overrides.get(&item.imdb_id).cloned();
        let tx = self.desktop.movies.tx.clone();
        let mtype = item.media_type.clone();
        let imdb = item.imdb_id.clone();
        let title_for_mb = item.title.clone();
        let year_for_mb = item.year;
        let is_series = item.is_series();

        self.desktop.movies.details = Some(MoviesDetailView {
            item,
            meta: None,
            loading: true,
            error: None,
            selected_season: 1,
            gen,
            candidates: Vec::new(),
            candidates_loading: true,
            candidates_error: None,
            matcher_open: false,
            active_subject_id: override_sid,
            active_subject_title: None,
            resolving_play: false,
            play_error: None,
            last_streams: Vec::new(),
            last_subs: Vec::new(),
            selected_stream: 0,
            selected_sub: None,
        });

        let tx2 = tx.clone();
        thread::spawn(move || {
            let result = movies::fetch_meta(&mtype, &imdb);
            let _ = tx.send(MoviesMsg::MetaLoaded { gen, result });
        });
        thread::spawn(move || {
            let result = movies::search_moviebox_candidates(&title_for_mb, year_for_mb, is_series);
            let _ = tx2.send(MoviesMsg::CandidatesLoaded { gen, result });
        });
    }

    fn movies_play_target(
        &mut self,
        season: Option<u32>,
        episode: Option<u32>,
        ep_title: Option<String>,
        start_secs: f64,
    ) {
        let Some(det) = self.desktop.movies.details.as_mut() else {
            return;
        };
        let sid = det
            .active_subject_id
            .clone()
            .or_else(|| det.candidates.first().map(|c| c.subject_id.clone()));
        let Some(subject_id) = sid else {
            if det.candidates_loading {
                det.play_error = Some("Still matching on MovieBox — try again in a second.".to_string());
            } else {
                det.play_error = Some("No MovieBox match found. Click 'Wrong video?' to check.".to_string());
            }
            return;
        };
        let matched_title = det
            .active_subject_title
            .clone()
            .or_else(|| {
                det.candidates
                    .iter()
                    .find(|c| c.subject_id == subject_id)
                    .map(|c| c.title.clone())
            })
            .unwrap_or_else(|| det.item.title.clone());

        det.resolving_play = true;
        det.play_error = None;
        self.desktop.movies.stream_gen = self.desktop.movies.stream_gen.wrapping_add(1);
        let gen = self.desktop.movies.stream_gen;
        let title = det.item.title.clone();
        let imdb_id = det.item.imdb_id.clone();
        let media_type = det.item.media_type.clone();
        let poster_url = det.item.poster_url.clone();
        let tx = self.desktop.movies.tx.clone();

        thread::spawn(move || {
            let result = movies::fetch_streams_and_subs(&subject_id, season, episode);
            let _ = tx.send(MoviesMsg::StreamsLoaded {
                gen,
                title,
                imdb_id,
                media_type,
                poster_url,
                season,
                episode,
                ep_title,
                start_secs,
                matched_subject: subject_id,
                matched_title,
                result,
            });
        });
    }

    pub(in crate::gui) fn poll_movies_messages(&mut self, ctx: &Context) {
        let msgs: Vec<MoviesMsg> = self.desktop.movies.rx.try_iter().collect();
        for msg in msgs {
            match msg {
                MoviesMsg::CatalogLoaded { gen, append, result } => {
                    let st = &mut self.desktop.movies;
                    if gen != st.catalog_gen {
                        continue;
                    }
                    st.catalog_loading = false;
                    match result {
                        Ok(items) => {
                            if append {
                                for it in items {
                                    if !st.catalog.iter().any(|x| x.imdb_id == it.imdb_id) {
                                        st.catalog.push(it);
                                    }
                                }
                            } else {
                                st.catalog = items;
                            }
                            st.catalog_skip = st.catalog.len();
                        }
                        Err(e) => st.catalog_error = Some(e),
                    }
                    ctx.request_repaint();
                }
                MoviesMsg::SearchLoaded { gen, result } => {
                    let st = &mut self.desktop.movies;
                    if gen != st.search_gen {
                        continue;
                    }
                    st.search_loading = false;
                    match result {
                        Ok(items) => st.search_results = items,
                        Err(e) => st.search_error = Some(e),
                    }
                    ctx.request_repaint();
                }
                MoviesMsg::MetaLoaded { gen, result } => {
                    if let Some(det) = self.desktop.movies.details.as_mut() {
                        if det.gen == gen {
                            det.loading = false;
                            match result {
                                Ok(meta) => {
                                    if let Some(&first_s) = meta.seasons.first() {
                                        det.selected_season = first_s;
                                    }
                                    det.item = meta.item.clone();
                                    det.meta = Some(meta);
                                }
                                Err(e) => det.error = Some(e),
                            }
                            ctx.request_repaint();
                        }
                    }
                }
                MoviesMsg::CandidatesLoaded { gen, result } => {
                    if let Some(det) = self.desktop.movies.details.as_mut() {
                        if det.gen == gen {
                            det.candidates_loading = false;
                            match result {
                                Ok(cands) => {
                                    if det.active_subject_id.is_none() {
                                        if let Some(first) = cands.first() {
                                            det.active_subject_id = Some(first.subject_id.clone());
                                            det.active_subject_title = Some(first.title.clone());
                                        }
                                    } else if let Some(ref sid) = det.active_subject_id {
                                        if let Some(found) = cands.iter().find(|c| &c.subject_id == sid) {
                                            det.active_subject_title = Some(found.title.clone());
                                        }
                                    }
                                    det.candidates = cands;
                                }
                                Err(e) => det.candidates_error = Some(e),
                            }
                            ctx.request_repaint();
                        }
                    }
                }
                MoviesMsg::StreamsLoaded {
                    gen,
                    title,
                    imdb_id,
                    media_type,
                    poster_url,
                    season,
                    episode,
                    ep_title,
                    start_secs,
                    matched_subject,
                    matched_title,
                    result,
                } => {
                    if gen != self.desktop.movies.stream_gen {
                        continue;
                    }
                    let pref_q = self.settings.default_stream_quality.clone();
                    let pref_sub = self.settings.default_subtitle_lang.clone();

                    if let Some(det) = self.desktop.movies.details.as_mut() {
                        det.resolving_play = false;
                        match result {
                            Ok((streams, subs)) => {
                                let s_idx = movies::pick_best_stream_index(&streams, &pref_q);
                                let sub_idx = movies::pick_best_subtitle(&subs, &pref_sub);
                                det.active_subject_id = Some(matched_subject);
                                det.active_subject_title = Some(matched_title);
                                det.last_streams = streams.clone();
                                det.last_subs = subs.clone();
                                det.selected_stream = s_idx;
                                det.selected_sub = sub_idx;

                                // Record progress entry
                                movies::record_progress(MediaProgressEntry {
                                    imdb_id: imdb_id.clone(),
                                    media_type: media_type.clone(),
                                    title: title.clone(),
                                    poster_url: poster_url.clone(),
                                    season,
                                    episode,
                                    episode_title: ep_title.clone(),
                                    position_secs: start_secs,
                                    duration_secs: 0.0,
                                    updated_at: movies::now_secs(),
                                });
                                self.desktop.movies.progress = movies::load_progress();

                                // Convert & launch inside existing embedded libmpv player!
                                let chosen_sub = sub_idx.and_then(|i| subs.get(i)).map(|s| s.url.clone());
                                let anime_streams: Vec<AnimeStream> = streams
                                    .iter()
                                    .map(|s| s.to_anime_stream(chosen_sub.clone()))
                                    .collect();
                                let ext_subs: Vec<ExternalSubtitle> = subs
                                    .iter()
                                    .enumerate()
                                    .map(|(i, s)| ExternalSubtitle {
                                        id: format!("mb_{i}"),
                                        lang: s.language.clone(),
                                        lang_label: s.label.clone(),
                                        release: s.label.clone(),
                                        source: "MovieBox".to_string(),
                                        url: s.url.clone(),
                                    })
                                    .collect();
                                let display_ep = match (season, episode) {
                                    (Some(se), Some(ep)) => format!("S{se}E{ep}"),
                                    _ => "Movie".to_string(),
                                };
                                let fake_item = AnimeItem {
                                    anilist_id: 0,
                                    title: title.clone(),
                                    alt_title: None,
                                    cover_url: poster_url.clone(),
                                    banner_url: None,
                                    score: None,
                                    episodes: None,
                                    status: media_type.to_ascii_uppercase(),
                                    description: String::new(),
                                };

                                let player_opt = EmbeddedMpvPlayer::start(ctx.clone()).ok();
                                if let Some(ref p) = player_opt {
                                    if let Some(active_stream) = anime_streams.get(s_idx).cloned() {
                                        p.load_stream(active_stream, start_secs);
                                    }
                                }
                                let chosen_sub_id = sub_idx.map(|i| format!("mb_{i}"));

                                self.desktop.anime.player_view = Some(crate::gui::desktop::anime_ui::AnimePlayerView {
                                    item: fake_item,
                                    miruro_id: String::new(),
                                    episodes: vec![display_ep.clone()],
                                    current_episode: display_ep,
                                    episode_title: ep_title,
                                    dub: false,
                                    streams: anime_streams,
                                    selected_stream: s_idx,
                                    loading_stream: false,
                                    error: None,
                                    status: Some(format!("Playing via MovieBox ({})", pref_q)),
                                    gen,
                                    player: player_opt,
                                    texture: None,
                                    last_frame_seq: 0,
                                    last_video_size: (0, 0),
                                    last_mouse_move: ctx.input(|i| i.time),
                                    last_progress_save: ctx.input(|i| i.time),
                                    seek_drag: None,
                                    osd_toast: None,
                                    stream_menu_open: false,
                                    imdb_id: Some(imdb_id),
                                    is_movie: !media_type.eq_ignore_ascii_case("series"),
                                    season_num: season.unwrap_or(1),
                                    sub_menu_open: false,
                                    sub_loading: false,
                                    sub_results: ext_subs,
                                    sub_error: None,
                                    sub_filter: String::new(),
                                    sub_active_id: chosen_sub_id,
                                    custom_sub_url: String::new(),
                                    sub_gen: 0,
                                    resume_pos_override: if start_secs > 2.0 { Some(start_secs) } else { None },
                                    prev_dub_on_switch: None,
                                    opened_from_details: true,
                                    fullscreen: false,
                                    active_sub_path: None,
                                    local_sub_rx: None,
                                    sub_browser_open: false,
                                    sub_browser_dir: dirs_home_fallback(),
                                    sub_browser_filter: String::new(),
                                    external_active: false,
                                    external_player_label: String::new(),
                                    auto_ext_launched: false,
                                });
                            }
                            Err(e) => {
                                det.play_error = Some(e);
                            }
                        }
                        ctx.request_repaint();
                    }
                }
            }
        }
    }

    pub(in crate::gui) fn movies_workspace_screen(&mut self, ui: &mut Ui, ctx: &Context) {
        let p = palette(&self.settings);
        if !self.desktop.movies.catalog_initialized {
            self.movies_start_catalog_load(false);
        }

        // If viewing a title's detail page
        if self.desktop.movies.details.is_some() {
            self.movies_details_screen(ui, ctx, &p);
            return;
        }

        let top_pad = 14.0;
        egui::ScrollArea::vertical()
            .id_salt("movies_main_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add_space(top_pad);
                ui.horizontal(|ui| {
                    ui.add_space(20.0);
                    ui.vertical(|ui| {
                        let content_w = (ui.available_width() - 20.0).max(320.0);
                        ui.set_max_width(content_w);

                        // Top Search Bar + Filter Pills (same clean row as Anime UI)
                        self.movies_top_bar(ui, ctx, &p);
                        ui.add_space(16.0);

                        match self.desktop.movies.tab {
                            MoviesTab::Home => {
                                if self.desktop.movies.search_active {
                                    self.movies_search_results_view(ui, ctx, &p);
                                } else {
                                    self.movies_home_view(ui, ctx, &p);
                                }
                            }
                            MoviesTab::Watchlist => {
                                self.movies_watchlist_view(ui, ctx, &p);
                            }
                            MoviesTab::History => {
                                self.movies_history_view(ui, ctx, &p);
                            }
                        }
                        ui.add_space(36.0);
                    });
                });
            });
    }

    fn movies_top_bar(&mut self, ui: &mut Ui, ctx: &Context, p: &Palette) {
        let mut run_query: Option<String> = None;
        let mut clear_search = false;
        let mut filter_changed = false;

        ui.horizontal(|ui| {
            // Search box
            let box_w = (ui.available_width() * 0.42).clamp(240.0, 420.0);
            let frame_resp = egui::Frame::none()
                .fill(p.surface_low)
                .stroke(egui::Stroke::new(1.0, p.outline_variant))
                .rounding(12.0)
                .inner_margin(egui::Margin::symmetric(12.0, 6.0))
                .show(ui, |ui| {
                    ui.set_width(box_w);
                    ui.horizontal(|ui| {
                        let (ir, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover()); ui_theme::paint_icon(ui.painter(), ir, Icon::Search, p.on_surface_variant, 1.8);
                        let te = egui::TextEdit::singleline(&mut self.desktop.movies.search_query)
                            .hint_text("Search movies & series...")
                            .frame(false)
                            .desired_width(box_w - 58.0);
                        let resp = ui.add(te);
                        if resp.gained_focus() || (resp.clicked() && !self.desktop.movies.search_history.is_empty()) {
                            self.desktop.movies.search_hist_open = true;
                        }
                        if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            run_query = Some(self.desktop.movies.search_query.clone());
                            self.desktop.movies.search_hist_open = false;
                        }
                        if !self.desktop.movies.search_query.is_empty() {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("×")
                                            .font(font_bold(14.0))
                                            .color(p.on_surface_variant),
                                    )
                                    .frame(false),
                                )
                                .clicked()
                            {
                                clear_search = true;
                            }
                        }
                    });
                });

            if let Some(picked) = show_search_history_dropdown(
                ctx,
                p,
                frame_resp.response.rect,
                "movies_search",
                "movies",
                &mut self.desktop.movies.search_hist_open,
                &mut self.desktop.movies.search_history,
            ) {
                run_query = Some(picked);
            }

            ui.add_space(12.0);

            // All | Movies | Series filter pills
            for f in [MediaFilter::All, MediaFilter::Movie, MediaFilter::Series] {
                let active = self.desktop.movies.filter == f;
                let btn = egui::Button::new(
                    RichText::new(f.label())
                        .font(font_bold(12.0))
                        .color(if active { p.on_primary_container } else { p.on_surface_variant }),
                )
                .fill(if active { p.primary_container } else { p.surface_low })
                .stroke(egui::Stroke::new(1.0, if active { p.primary } else { p.outline_variant }))
                .rounding(999.0)
                .min_size(vec2(58.0, 30.0));
                if ui.add(btn).clicked() && !active {
                    self.desktop.movies.filter = f;
                    filter_changed = true;
                }
            }

            ui.add_space(8.0);

            // Popular | Top Rated pills
            for s in [MediaSort::Popular, MediaSort::TopRated] {
                let active = self.desktop.movies.sort == s;
                let btn = egui::Button::new(
                    RichText::new(s.label())
                        .font(font_bold(12.0))
                        .color(if active { p.on_primary } else { p.on_surface_variant }),
                )
                .fill(if active { p.primary } else { p.surface_low })
                .stroke(egui::Stroke::new(1.0, if active { p.primary } else { p.outline_variant }))
                .rounding(999.0)
                .min_size(vec2(70.0, 30.0));
                if ui.add(btn).clicked() && !active {
                    self.desktop.movies.sort = s;
                    filter_changed = true;
                }
            }
        });

        if clear_search {
            self.desktop.movies.search_query.clear();
            self.desktop.movies.search_active = false;
            self.desktop.movies.search_results.clear();
            self.desktop.movies.search_error = None;
        } else if let Some(q) = run_query {
            self.movies_run_search(q);
        } else if filter_changed {
            if self.desktop.movies.search_active {
                let q = self.desktop.movies.search_query.clone();
                self.movies_run_search(q);
            } else {
                self.movies_start_catalog_load(false);
            }
        }
    }

    fn movies_home_view(&mut self, ui: &mut Ui, ctx: &Context, p: &Palette) {
        if self.desktop.movies.catalog_loading && self.desktop.movies.catalog.is_empty() {
            ui.add_space(40.0);
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new("Loading Movies & Series catalog...").color(p.on_surface_variant));
            });
            return;
        }
        if let Some(err) = self.desktop.movies.catalog_error.clone() {
            if self.desktop.movies.catalog.is_empty() {
                ui.label(RichText::new(format!("Could not load catalog: {err}")).color(Color32::from_rgb(248, 113, 113)));
                if ui.button("Retry").clicked() {
                    self.movies_start_catalog_load(false);
                }
                return;
            }
        }

        // Featured Hero Banner (same layout & smooth rounded shadow as Anime hero card!)
        if let Some(hero) = self.desktop.movies.catalog.first().cloned() {
            let hero_w = ui.available_width().max(320.0);
            let hero_h = 280.0;
            let (hero_r, _) = ui.allocate_exact_size(vec2(hero_w, hero_h), Sense::hover());
            let rounding = 16.0_f32;
            let painter = ui.painter_at(hero_r);
            painter.rect_filled(hero_r, rounding, Color32::from_rgb(13, 15, 20));

            let raw_bg = hero.background_url.as_deref().unwrap_or(&hero.poster_url);
            let bg_url = raw_bg
                .replace("/background/small/", "/background/large/")
                .replace("/background/medium/", "/background/large/")
                .replace("/poster/small/", "/poster/large/")
                .replace("/poster/medium/", "/poster/large/");
            if !bg_url.is_empty() {
                if let Some(tex) = self.url_banner(ctx, &bg_url) {
                    let tsize = tex.size_vec2();
                    let aspect_img = (tsize.x / tsize.y.max(1.0)).max(0.1);
                    let aspect_box = (hero_r.width() / hero_r.height().max(1.0)).max(0.1);
                    let uv = if aspect_img > aspect_box {
                        let w = aspect_box / aspect_img;
                        let x0 = (1.0 - w) * 0.5;
                        Rect::from_min_max(egui::pos2(x0, 0.0), egui::pos2(x0 + w, 1.0))
                    } else {
                        let h = aspect_img / aspect_box;
                        let y0 = (1.0 - h) * 0.3;
                        Rect::from_min_max(egui::pos2(0.0, y0), egui::pos2(1.0, (y0 + h).min(1.0)))
                    };
                    egui::Image::new((tex.id(), tsize))
                        .uv(uv)
                        .rounding(rounding)
                        .paint_at(ui, hero_r);
                }
            }

            paint_hero_scrim_smooth(&painter, hero_r, rounding);
            painter.rect_stroke(hero_r, rounding, egui::Stroke::new(1.0, Color32::from_white_alpha(12)));

            let lx = hero_r.left() + 30.0;
            let kicker = if hero.is_series() { "FEATURED SERIES" } else { "FEATURED MOVIE" };
            painter.text(
                egui::pos2(lx, hero_r.top() + 36.0),
                Align2::LEFT_CENTER,
                kicker,
                font_bold(11.0),
                p.primary,
            );
            painter.text(
                egui::pos2(lx, hero_r.top() + 74.0),
                Align2::LEFT_CENTER,
                &hero.title,
                font_bold(28.0),
                Color32::WHITE,
            );

            let mut meta_parts = Vec::new();
            if let Some(ref rating) = hero.imdb_rating {
                meta_parts.push(format!("IMDb {rating}"));
            }
            if let Some(y) = hero.year {
                meta_parts.push(y.to_string());
            }
            if let Some(ref rt) = hero.runtime {
                meta_parts.push(rt.clone());
            }
            if !hero.genres.is_empty() {
                meta_parts.push(hero.genres.iter().take(3).cloned().collect::<Vec<_>>().join(" · "));
            }
            painter.text(
                egui::pos2(lx, hero_r.top() + 108.0),
                Align2::LEFT_CENTER,
                meta_parts.join("   •   "),
                font_regular(12.5),
                Color32::from_white_alpha(205),
            );
            if let Some(ref desc) = hero.description {
                let short: String = desc.chars().take(190).collect();
                let suffix = if desc.chars().count() > 190 { "..." } else { "" };
                let galley = painter.layout(
                    format!("{short}{suffix}"),
                    font_regular(13.0),
                    Color32::from_white_alpha(190),
                    (hero_w * 0.48).clamp(240.0, 520.0),
                );
                painter.galley(egui::pos2(lx, hero_r.top() + 128.0), galley, Color32::WHITE);
            }

            let btn_r = Rect::from_min_size(egui::pos2(lx, hero_r.bottom() - 56.0), vec2(138.0, 36.0));
            let btn_resp = ui.interact(btn_r, ui.id().with("movies_hero_open"), Sense::click());
            let btn_fill = if btn_resp.hovered() { p.primary } else { p.primary_container };
            let btn_fg = if btn_resp.hovered() { p.on_primary } else { p.on_primary_container };
            painter.rect_filled(btn_r, 999.0, btn_fill);
            painter.text(btn_r.center(), Align2::CENTER_CENTER, "View & Watch", font_bold(13.0), btn_fg);
            if btn_resp.clicked() {
                self.movies_open_details(hero);
            }
            ui.add_space(20.0);
        }

        // Continue Watching row (shown whenever the user has watched something)
        if !self.desktop.movies.progress.is_empty() {
            ui.label(
                RichText::new("Continue Watching")
                    .font(font_bold(17.0))
                    .color(p.on_surface),
            );
            ui.add_space(10.0);
            let mut cw_open: Option<MediaItem> = None;
            egui::ScrollArea::horizontal()
                .id_salt("movies_cw_strip")
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 12.0;
                        let cw_items: Vec<MediaProgressEntry> = self.desktop.movies.progress.iter().take(12).cloned().collect();
                        for entry in cw_items {
                            let card_w = 230.0_f32;
                            let card_h = 84.0_f32;
                            let (cr, cresp) = ui.allocate_exact_size(vec2(card_w, card_h), Sense::click());
                            let bg = if cresp.hovered() { p.surface_high } else { p.surface_low };
                            let stroke = if cresp.hovered() { p.primary } else { p.outline_variant };
                            ui.painter().rect_filled(cr, 12.0, bg);
                            ui.painter().rect_stroke(cr, 12.0, egui::Stroke::new(1.0, stroke));

                            let pr = Rect::from_min_size(egui::pos2(cr.left() + 8.0, cr.top() + 8.0), vec2(48.0, 68.0));
                            ui.painter().rect_filled(pr, 7.0, p.surface_highest);
                            if !entry.poster_url.is_empty() {
                                let hi_p = entry.poster_url.replace("/poster/small/", "/poster/medium/");
                                if let Some(tex) = self.url_cover(ctx, &hi_p) {
                                    egui::Image::new((tex.id(), tex.size_vec2())).rounding(7.0).paint_at(ui, pr);
                                }
                            }
                            let title_short: String = entry.title.chars().take(20).collect();
                            let title_lbl = if entry.title.chars().count() > 20 { format!("{title_short}...") } else { title_short };
                            ui.painter().text(
                                egui::pos2(pr.right() + 10.0, cr.top() + 26.0),
                                Align2::LEFT_CENTER,
                                title_lbl,
                                font_bold(12.5),
                                p.on_surface,
                            );
                            let sub = match (entry.season, entry.episode) {
                                (Some(se), Some(ep)) => format!("S{se}E{ep}"),
                                _ => "Resume Movie".to_string(),
                            };
                            ui.painter().text(
                                egui::pos2(pr.right() + 10.0, cr.top() + 48.0),
                                Align2::LEFT_CENTER,
                                sub,
                                font_medium(11.5),
                                p.primary,
                            );
                            if cresp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                cw_open = Some(MediaItem {
                                    imdb_id: entry.imdb_id.clone(),
                                    media_type: entry.media_type.clone(),
                                    title: entry.title.clone(),
                                    poster_url: entry.poster_url.clone(),
                                    background_url: None,
                                    description: None,
                                    genres: Vec::new(),
                                    year: None,
                                    release_info: String::new(),
                                    imdb_rating: None,
                                    runtime: None,
                                });
                            }
                        }
                    });
                });
            ui.add_space(20.0);
            if let Some(it) = cw_open {
                self.movies_open_details(it);
                return;
            }
        }

        // Catalog Poster Grid
        ui.label(
            RichText::new(format!("{} {}", self.desktop.movies.sort.label(), self.desktop.movies.filter.label()))
                .font(font_bold(17.0))
                .color(p.on_surface),
        );
        ui.add_space(10.0);

        let items = self.desktop.movies.catalog.clone();
        if let Some(clicked) = self.movies_poster_grid(ui, ctx, p, &items, "movies_cat_grid") {
            self.movies_open_details(clicked);
        }

        ui.add_space(16.0);
        if !self.desktop.movies.catalog_loading && !self.desktop.movies.catalog.is_empty() {
            if ui
                .add(
                    egui::Button::new(RichText::new("Load more").font(font_bold(13.0)).color(p.on_surface))
                        .fill(p.surface_low)
                        .stroke(egui::Stroke::new(1.0, p.outline_variant))
                        .rounding(10.0)
                        .min_size(vec2(140.0, 36.0)),
                )
                .clicked()
            {
                self.movies_start_catalog_load(true);
            }
        } else if self.desktop.movies.catalog_loading {
            ui.spinner();
        }
    }

    fn movies_search_results_view(&mut self, ui: &mut Ui, ctx: &Context, p: &Palette) {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!("Results for \"{}\"", self.desktop.movies.search_query))
                    .font(font_bold(17.0))
                    .color(p.on_surface),
            );
            if self.desktop.movies.search_loading {
                ui.spinner();
            }
        });
        ui.add_space(10.0);
        if let Some(ref err) = self.desktop.movies.search_error {
            ui.label(RichText::new(err).color(Color32::from_rgb(248, 113, 113)));
            return;
        }
        if !self.desktop.movies.search_loading && self.desktop.movies.search_results.is_empty() {
            ui.label(RichText::new("No movies or series matched that search.").color(p.on_surface_variant));
            return;
        }
        let items = self.desktop.movies.search_results.clone();
        if let Some(clicked) = self.movies_poster_grid(ui, ctx, p, &items, "movies_search_grid") {
            self.movies_open_details(clicked);
        }
    }

    fn movies_watchlist_view(&mut self, ui: &mut Ui, ctx: &Context, p: &Palette) {
        ui.label(RichText::new("Watchlist").font(font_bold(20.0)).color(p.on_surface));
        ui.add_space(10.0);
        if self.desktop.movies.library.is_empty() {
            ui.label(RichText::new("Your watchlist is empty. Open any movie or series and click Bookmark.").color(p.on_surface_variant));
            return;
        }
        let items: Vec<MediaItem> = self
            .desktop
            .movies
            .library
            .iter()
            .map(|e| MediaItem {
                imdb_id: e.imdb_id.clone(),
                media_type: e.media_type.clone(),
                title: e.title.clone(),
                poster_url: e.poster_url.clone(),
                background_url: None,
                description: None,
                genres: Vec::new(),
                year: e.year,
                release_info: e.year.map(|y| y.to_string()).unwrap_or_default(),
                imdb_rating: e.imdb_rating.clone(),
                runtime: None,
            })
            .collect();
        if let Some(clicked) = self.movies_poster_grid(ui, ctx, p, &items, "movies_wl_grid") {
            self.movies_open_details(clicked);
        }
    }

    fn movies_history_view(&mut self, ui: &mut Ui, ctx: &Context, p: &Palette) {
        ui.label(RichText::new("Continue Watching").font(font_bold(20.0)).color(p.on_surface));
        ui.add_space(10.0);
        if self.desktop.movies.progress.is_empty() {
            ui.label(RichText::new("Nothing watched yet.").color(p.on_surface_variant));
            return;
        }
        let mut open_item: Option<MediaItem> = None;
        for entry in self.desktop.movies.progress.clone() {
            egui::Frame::none()
                .fill(p.surface_low)
                .stroke(egui::Stroke::new(1.0, p.outline_variant))
                .rounding(12.0)
                .inner_margin(egui::Margin::same(10.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(48.0, 68.0), Sense::hover());
                        if let Some(tex) = self.url_cover(ctx, &entry.poster_url) {
                            egui::Image::new((tex.id(), tex.size_vec2())).rounding(6.0).paint_at(ui, r);
                        } else {
                            ui.painter().rect_filled(r, 6.0, p.surface_highest);
                        }
                        ui.add_space(10.0);
                        ui.vertical(|ui| {
                            ui.label(RichText::new(&entry.title).font(font_bold(14.0)).color(p.on_surface));
                            let sub = match (entry.season, entry.episode) {
                                (Some(se), Some(ep)) => format!(
                                    "S{se}E{ep}{}",
                                    entry.episode_title.as_deref().map(|t| format!(" · {t}")).unwrap_or_default()
                                ),
                                _ => "Movie".to_string(),
                            };
                            ui.label(RichText::new(sub).font(font_regular(12.0)).color(p.on_surface_variant));
                        });
                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .add(
                                    egui::Button::new(RichText::new("Open").font(font_bold(12.0)).color(p.on_primary))
                                        .fill(p.primary)
                                        .rounding(8.0)
                                        .min_size(vec2(72.0, 30.0)),
                                )
                                .clicked()
                            {
                                open_item = Some(MediaItem {
                                    imdb_id: entry.imdb_id,
                                    media_type: entry.media_type,
                                    title: entry.title,
                                    poster_url: entry.poster_url,
                                    background_url: None,
                                    description: None,
                                    genres: Vec::new(),
                                    year: None,
                                    release_info: String::new(),
                                    imdb_rating: None,
                                    runtime: None,
                                });
                            }
                        });
                    });
                });
            ui.add_space(6.0);
        }
        if let Some(it) = open_item {
            self.movies_open_details(it);
        }
    }

    fn movies_poster_grid(
        &mut self,
        ui: &mut Ui,
        ctx: &Context,
        p: &Palette,
        items: &[MediaItem],
        id_salt: &str,
    ) -> Option<MediaItem> {
        let avail = ui.available_width().max(320.0);
        let gap = 14.0_f32;
        let card_w = 156.0_f32;
        let cols = ((avail + gap) / (card_w + gap)).floor().max(2.0) as usize;
        let actual_w = ((avail - gap * (cols as f32 - 1.0)) / cols as f32).max(120.0);
        let img_h = actual_w * 1.48;
        let mut clicked = None;

        for (row_idx, chunk) in items.chunks(cols).enumerate() {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for (col_idx, item) in chunk.iter().enumerate() {
                    let (rect, resp) = ui.allocate_exact_size(
                        vec2(actual_w, img_h + 44.0),
                        Sense::click(),
                    );
                    let poster_r = Rect::from_min_size(rect.min, vec2(actual_w, img_h));
                    let rounding = 11.0_f32;
                    let painter = ui.painter();
                    painter.rect_filled(poster_r, rounding, p.surface_high);

                    if !item.poster_url.is_empty() {
                        let hi_poster = item
                            .poster_url
                            .replace("/poster/small/", "/poster/medium/");
                        if let Some(tex) = self.url_cover(ctx, &hi_poster) {
                            let tsize = tex.size_vec2();
                            let aspect_img = (tsize.x / tsize.y.max(1.0)).max(0.1);
                            let aspect_box = (poster_r.width() / poster_r.height().max(1.0)).max(0.1);
                            let uv = if aspect_img > aspect_box {
                                let w = aspect_box / aspect_img;
                                let x0 = (1.0 - w) * 0.5;
                                Rect::from_min_max(egui::pos2(x0, 0.0), egui::pos2(x0 + w, 1.0))
                            } else {
                                let h = aspect_img / aspect_box;
                                let y0 = (1.0 - h) * 0.5;
                                Rect::from_min_max(egui::pos2(0.0, y0), egui::pos2(1.0, (y0 + h).min(1.0)))
                            };
                            egui::Image::new((tex.id(), tsize))
                                .uv(uv)
                                .rounding(rounding)
                                .paint_at(ui, poster_r);
                        }
                    }

                    if resp.hovered() {
                        painter.rect_stroke(poster_r, rounding, egui::Stroke::new(2.0, p.primary));
                    } else {
                        painter.rect_stroke(poster_r, rounding, egui::Stroke::new(1.0, Color32::from_white_alpha(14)));
                    }

                    // IMDb rating badge (top-right)
                    if let Some(ref rating) = item.imdb_rating {
                        let badge_text = format!("{rating}");
                        let br = Rect::from_min_size(
                            egui::pos2(poster_r.right() - 42.0, poster_r.top() + 7.0),
                            vec2(35.0, 20.0),
                        );
                        painter.rect_filled(br, 6.0, Color32::from_black_alpha(190));
                        painter.text(
                            br.center(),
                            Align2::CENTER_CENTER,
                            badge_text,
                            font_bold(10.5),
                            Color32::from_rgb(250, 204, 21),
                        );
                    }

                    // Type pill (top-left)
                    let t_label = if item.is_series() { "TV" } else { "MOVIE" };
                    let tr_r = Rect::from_min_size(
                        egui::pos2(poster_r.left() + 7.0, poster_r.top() + 7.0),
                        vec2(if item.is_series() { 28.0 } else { 46.0 }, 19.0),
                    );
                    painter.rect_filled(tr_r, 5.0, Color32::from_black_alpha(175));
                    painter.text(tr_r.center(), Align2::CENTER_CENTER, t_label, font_bold(9.5), Color32::WHITE);

                    // Title + year below poster
                    let title_clip: String = item.title.chars().take(24).collect();
                    let title_disp = if item.title.chars().count() > 24 {
                        format!("{title_clip}…")
                    } else {
                        title_clip
                    };
                    painter.text(
                        egui::pos2(rect.left() + 2.0, poster_r.bottom() + 14.0),
                        Align2::LEFT_CENTER,
                        title_disp,
                        font_bold(12.5),
                        p.on_surface,
                    );
                    let meta_line = item.year.map(|y| y.to_string()).unwrap_or_else(|| item.release_info.clone());
                    painter.text(
                        egui::pos2(rect.left() + 2.0, poster_r.bottom() + 31.0),
                        Align2::LEFT_CENTER,
                        meta_line,
                        font_regular(11.0),
                        p.on_surface_variant,
                    );

                    let _ = (id_salt, row_idx, col_idx);
                    if resp.clicked() {
                        clicked = Some(item.clone());
                    }
                }
            });
            ui.add_space(12.0);
        }
        clicked
    }

    fn movies_details_screen(&mut self, ui: &mut Ui, ctx: &Context, p: &Palette) {
        let mut go_back = false;
        let mut trigger_play: Option<(Option<u32>, Option<u32>, Option<String>, f64)> = None;
        let mut toggle_bookmark = false;
        let mut pick_override: Option<(String, String)> = None;

        let is_saved = self
            .desktop
            .movies
            .details
            .as_ref()
            .map(|d| self.desktop.movies.library.iter().any(|e| e.imdb_id == d.item.imdb_id))
            .unwrap_or(false);

        let det_snapshot = match self.desktop.movies.details.as_ref() {
            Some(d) => (
                d.item.clone(),
                d.meta.clone(),
                d.loading,
                d.error.clone(),
                d.selected_season,
                d.candidates.clone(),
                d.candidates_loading,
                d.candidates_error.clone(),
                d.matcher_open,
                d.active_subject_id.clone(),
                d.active_subject_title.clone(),
                d.resolving_play,
                d.play_error.clone(),
            ),
            None => return,
        };
        let (
            item,
            meta_opt,
            loading,
            err_opt,
            selected_season,
            candidates,
            cands_loading,
            cands_err,
            matcher_open,
            active_sid,
            active_stitle,
            resolving_play,
            play_err,
        ) = det_snapshot;

        egui::ScrollArea::vertical()
            .id_salt("movies_detail_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    ui.add_space(20.0);
                    ui.vertical(|ui| {
                        let cw = (ui.available_width() - 20.0).max(320.0);
                        ui.set_max_width(cw);

                        if ui
                            .add(
                                egui::Button::new(RichText::new("<  Back").font(font_bold(13.0)).color(p.on_surface))
                                    .fill(p.surface_low)
                                    .rounding(8.0)
                                    .min_size(vec2(82.0, 30.0)),
                            )
                            .clicked()
                        {
                            go_back = true;
                        }
                        ui.add_space(14.0);

                        // Top detail header (poster + metadata + actions)
                        ui.horizontal_top(|ui| {
                            let (pr, _) = ui.allocate_exact_size(vec2(170.0, 250.0), Sense::hover());
                            ui.painter().rect_filled(pr, 12.0, p.surface_high);
                            if !item.poster_url.is_empty() {
                                let hi_p = item
                                    .poster_url
                                    .replace("/poster/small/", "/poster/medium/");
                                if let Some(tex) = self.url_cover(ctx, &hi_p) {
                                    let tsize = tex.size_vec2();
                                    let aspect_img = (tsize.x / tsize.y.max(1.0)).max(0.1);
                                    let aspect_box = (pr.width() / pr.height().max(1.0)).max(0.1);
                                    let uv = if aspect_img > aspect_box {
                                        let w = aspect_box / aspect_img;
                                        let x0 = (1.0 - w) * 0.5;
                                        Rect::from_min_max(egui::pos2(x0, 0.0), egui::pos2(x0 + w, 1.0))
                                    } else {
                                        let h = aspect_img / aspect_box;
                                        let y0 = (1.0 - h) * 0.5;
                                        Rect::from_min_max(egui::pos2(0.0, y0), egui::pos2(1.0, (y0 + h).min(1.0)))
                                    };
                                    egui::Image::new((tex.id(), tsize))
                                        .uv(uv)
                                        .rounding(12.0)
                                        .paint_at(ui, pr);
                                }
                            }
                            ui.add_space(20.0);
                            ui.vertical(|ui| {
                                ui.label(RichText::new(&item.title).font(font_bold(26.0)).color(p.on_surface));
                                ui.add_space(4.0);
                                let mut chips = Vec::new();
                                if let Some(ref r) = item.imdb_rating {
                                    chips.push(format!("IMDb {r}"));
                                }
                                if let Some(y) = item.year {
                                    chips.push(y.to_string());
                                }
                                if let Some(ref rt) = item.runtime {
                                    chips.push(rt.clone());
                                }
                                chips.push(if item.is_series() { "Series".to_string() } else { "Movie".to_string() });
                                ui.label(RichText::new(chips.join("  •  ")).font(font_bold(13.0)).color(p.primary));
                                if !item.genres.is_empty() {
                                    ui.add_space(4.0);
                                    ui.label(RichText::new(item.genres.join(" · ")).font(font_regular(12.5)).color(p.on_surface_variant));
                                }
                                ui.add_space(10.0);
                                if let Some(ref desc) = item.description {
                                    ui.label(RichText::new(desc).font(font_regular(13.5)).color(p.on_surface));
                                }
                                ui.add_space(14.0);

                                // Action buttons
                                ui.horizontal_wrapped(|ui| {
                                    if !item.is_series() {
                                        let play_label = if resolving_play { "Resolving stream..." } else { "▶ Play Movie" };
                                        if ui
                                            .add_enabled(
                                                !resolving_play,
                                                egui::Button::new(RichText::new(play_label).font(font_bold(13.5)).color(p.on_primary))
                                                    .fill(p.primary)
                                                    .rounding(999.0)
                                                    .min_size(vec2(142.0, 38.0)),
                                            )
                                            .clicked()
                                        {
                                            trigger_play = Some((None, None, None, 0.0));
                                        }
                                    }

                                    let wl_text = if is_saved { "✓ In Watchlist" } else { "+ Watchlist" };
                                    if ui
                                        .add(
                                            egui::Button::new(RichText::new(wl_text).font(font_bold(12.5)).color(p.on_surface))
                                                .fill(p.surface_low)
                                                .stroke(egui::Stroke::new(1.0, p.outline_variant))
                                                .rounding(999.0)
                                                .min_size(vec2(118.0, 36.0)),
                                        )
                                        .clicked()
                                    {
                                        toggle_bookmark = true;
                                    }

                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("Wrong video?")
                                                    .font(font_bold(12.0))
                                                    .color(p.on_surface_variant),
                                            )
                                            .fill(p.surface_low)
                                            .stroke(egui::Stroke::new(1.0, p.outline_variant))
                                            .rounding(999.0)
                                            .min_size(vec2(110.0, 34.0)),
                                        )
                                        .clicked()
                                    {
                                        if let Some(d) = self.desktop.movies.details.as_mut() {
                                            d.matcher_open = !d.matcher_open;
                                        }
                                    }
                                });

                                ui.add_space(6.0);
                                let match_status = if cands_loading {
                                    "Matching on MovieBox...".to_string()
                                } else if let Some(ref mt) = active_stitle {
                                    format!("MovieBox match: {mt}")
                                } else if let Some(ref ce) = cands_err {
                                    format!("MovieBox error: {ce}")
                                } else {
                                    "No MovieBox match found.".to_string()
                                };
                                ui.label(RichText::new(match_status).font(font_regular(11.5)).color(p.on_surface_variant));

                                if let Some(ref pe) = play_err {
                                    ui.add_space(4.0);
                                    ui.label(RichText::new(pe).font(font_regular(12.0)).color(Color32::from_rgb(248, 113, 113)));
                                }
                            });
                        });

                        // "Wrong video?" MovieBox candidate picker
                        if matcher_open {
                            ui.add_space(12.0);
                            egui::Frame::none()
                                .fill(p.surface_low)
                                .stroke(egui::Stroke::new(1.0, p.outline_variant))
                                .rounding(12.0)
                                .inner_margin(egui::Margin::same(12.0))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new("Select the correct MovieBox release")
                                            .font(font_bold(13.5))
                                            .color(p.on_surface),
                                    );
                                    ui.add_space(6.0);
                                    if candidates.is_empty() {
                                        ui.label(RichText::new("No alternate candidates returned.").color(p.on_surface_variant));
                                    } else {
                                        for cand in &candidates {
                                            let is_cur = active_sid.as_deref() == Some(cand.subject_id.as_str());
                                            let yr = cand.year.map(|y| format!(" ({y})")).unwrap_or_default();
                                            let kind = if cand.is_series { "Series" } else { "Movie" };
                                            let label = format!("{}{} · {}", cand.title, yr, kind);
                                            let btn = egui::Button::new(
                                                RichText::new(label)
                                                    .font(font_regular(12.5))
                                                    .color(if is_cur { p.on_primary_container } else { p.on_surface }),
                                            )
                                            .fill(if is_cur { p.primary_container } else { Color32::TRANSPARENT })
                                            .rounding(8.0);
                                            if ui.add(btn).clicked() {
                                                pick_override = Some((cand.subject_id.clone(), cand.title.clone()));
                                            }
                                        }
                                    }
                                });
                        }

                        if loading {
                            ui.add_space(16.0);
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(RichText::new("Loading details & episodes...").color(p.on_surface_variant));
                            });
                        } else if let Some(ref e) = err_opt {
                            ui.add_space(12.0);
                            ui.label(RichText::new(e).color(Color32::from_rgb(248, 113, 113)));
                        }

                        // Seasons & Episodes grid (for Series)
                        if let Some(meta) = meta_opt {
                            if !meta.seasons.is_empty() {
                                ui.add_space(20.0);
                                ui.label(RichText::new("Episodes").font(font_bold(17.0)).color(p.on_surface));
                                ui.add_space(8.0);
                                ui.horizontal_wrapped(|ui| {
                                    for &s in &meta.seasons {
                                        let active = selected_season == s;
                                        let s_label = if s == 0 { "Specials".to_string() } else { format!("Season {s}") };
                                        let btn = egui::Button::new(
                                            RichText::new(s_label)
                                                .font(font_bold(12.0))
                                                .color(if active { p.on_primary } else { p.on_surface_variant }),
                                        )
                                        .fill(if active { p.primary } else { p.surface_low })
                                        .rounding(999.0)
                                        .min_size(vec2(78.0, 28.0));
                                        if ui.add(btn).clicked() {
                                            if let Some(d) = self.desktop.movies.details.as_mut() {
                                                d.selected_season = s;
                                            }
                                        }
                                    }
                                });
                                ui.add_space(10.0);

                                let eps: Vec<&MediaEpisode> = meta
                                    .episodes
                                    .iter()
                                    .filter(|e| e.season == selected_season)
                                    .collect();
                                for ep in eps {
                                    egui::Frame::none()
                                        .fill(p.surface_low)
                                        .stroke(egui::Stroke::new(1.0, p.outline_variant))
                                        .rounding(10.0)
                                        .inner_margin(egui::Margin::symmetric(12.0, 9.0))
                                        .show(ui, |ui| {
                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    RichText::new(format!("E{:02}", ep.episode))
                                                        .font(font_bold(13.0))
                                                        .color(p.primary),
                                                );
                                                ui.add_space(8.0);
                                                ui.vertical(|ui| {
                                                    ui.label(RichText::new(&ep.title).font(font_bold(13.0)).color(p.on_surface));
                                                    if let Some(ref ov) = ep.overview {
                                                        let short: String = ov.chars().take(120).collect();
                                                        ui.label(RichText::new(short).font(font_regular(11.5)).color(p.on_surface_variant));
                                                    }
                                                });
                                                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                                    if ui
                                                        .add_enabled(
                                                            !resolving_play,
                                                            egui::Button::new(
                                                                RichText::new("Play")
                                                                    .font(font_bold(12.0))
                                                                    .color(p.on_primary),
                                                            )
                                                            .fill(p.primary)
                                                            .rounding(8.0)
                                                            .min_size(vec2(72.0, 28.0)),
                                                        )
                                                        .clicked()
                                                    {
                                                        trigger_play = Some((
                                                            Some(ep.season),
                                                            Some(ep.episode),
                                                            Some(ep.title.clone()),
                                                            0.0,
                                                        ));
                                                    }
                                                });
                                            });
                                        });
                                    ui.add_space(5.0);
                                }
                            }
                        }

                        ui.add_space(32.0);
                    });
                });
            });

        if go_back {
            self.desktop.movies.details = None;
            return;
        }
        if toggle_bookmark {
            if is_saved {
                self.desktop.movies.library.retain(|e| e.imdb_id != item.imdb_id);
            } else {
                self.desktop.movies.library.insert(
                    0,
                    MediaLibraryEntry {
                        imdb_id: item.imdb_id.clone(),
                        media_type: item.media_type.clone(),
                        title: item.title.clone(),
                        poster_url: item.poster_url.clone(),
                        year: item.year,
                        imdb_rating: item.imdb_rating.clone(),
                        added_at: movies::now_secs(),
                    },
                );
            }
            movies::save_library(&self.desktop.movies.library);
        }
        if let Some((sid, stitle)) = pick_override {
            movies::save_match_override(&item.imdb_id, &sid);
            self.desktop.movies.match_overrides.insert(item.imdb_id.clone(), sid.clone());
            if let Some(d) = self.desktop.movies.details.as_mut() {
                d.active_subject_id = Some(sid);
                d.active_subject_title = Some(stitle);
                d.matcher_open = false;
            }
        }
        if let Some((se, ep, ep_title, start_secs)) = trigger_play {
            self.movies_play_target(se, ep, ep_title, start_secs);
        }
    }
}

fn dirs_home_fallback() -> std::path::PathBuf {
    std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from("."))
}

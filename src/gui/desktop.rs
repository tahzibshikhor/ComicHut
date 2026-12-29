//! Optional desktop layout. The reader, catalog and library state live in ReaderApp.
use super::*;
use egui::{vec2, Align, Align2, Color32, Context, Layout, Rect, RichText, ScrollArea, Sense, Ui};
use ui_theme::{font_bold, font_medium, font_regular, icon_button, m3_button, paint_icon};

mod addons;
pub(super) mod anime_ui;
pub(super) mod movies_ui;
pub(super) mod backup_ui;
mod catalog;
mod continuation;
mod home;
mod library;
pub(super) mod library_ops;
mod empty;
mod history;
pub(super) mod details;
mod reading;
mod options;
mod preferences;

#[derive(Default)]
pub(super) struct Desktop {
    pub home: home::HomeState,
    pub(super) anime: anime_ui::AnimeUiState,
    pub(super) movies: movies_ui::MoviesUiState,
    pub preferences: usize,
    library: library::LibraryView,
    pub categories: library_ops::CategoryStore,
    pub(super) category_picker: Option<library_ops::CategoryPickerState>,
    pub(super) manage_categories: Option<library_ops::ManageCategoriesState>,
    pub(super) migrate_modal: Option<library_ops::MigrateModalState>,
    pub(super) backup_modal: Option<backup_ui::BackupModalState>,
    pub(super) extension_settings: Option<backup_ui::ExtensionSettingsState>,
    pub(super) last_backup_notice: Option<String>,
    pub library_select_mode: bool,
    pub selected_library_mangas: HashSet<usize>,
    pub visible_library_indices: Vec<usize>,
    pub pending_migration_progress: HashMap<(String, String), library_ops::PendingMigrationProgress>,
    focus_files: Option<f64>,
    carousel: continuation::Carousel,
    language_open: bool,
    route: Option<Route>,
    pub chapters: details::ChapterList,
    pub excluded_scanlators: HashMap<String, HashSet<String>>,
    pub preferred_scanlator: HashMap<String, String>,
    pub chapter_select_mode: bool,
    pub reader_entered_directly: bool,
    pub selected_chapters: HashSet<usize>,
    pub chapter_range_input: String,
    pub select_manga: Option<usize>,
    pub history_select_mode: bool,
    pub selected_history_titles: HashSet<String>,
    pub selected_history_entries: HashSet<(String, String)>,
    oldest_first: bool,
    changed_at: f64,
    pane_changed_at: f64,
    history_query: String,
    history_view: history::HistoryView,
    history_sections: HashMap<String, history::Expansion>,
    collapsed: bool,
    pub extensions_page: Option<ExtensionsPage>,
    flags: Option<egui::TextureHandle>,
    installed_filter: PackageFilter,
    catalog_filter: PackageFilter,
    reset_packages: bool,
    repo_filter: addons::filters::RepoFilter,
    pub adding_repo: bool,
    pub kotatsu_sources_query: String,
    pub kotatsu_sources_pinned_only: bool,
    pub kotatsu_sources_all_langs: bool,
    pub pin_picker_pkg: Option<String>,
}

#[derive(Default)]
pub(super) struct DetailActions {
    pub open: Option<(usize, usize)>,
    pub download: Option<usize>,
    pub delete: Option<usize>,
    pub translate: Option<usize>,
    pub delete_translation: Option<usize>,
    pub add: bool,
    pub remove: bool,
    pub delete_all: bool,
    pub mark_read: Vec<usize>,
    pub mark_unread: Vec<usize>,
    pub batch_download: Vec<usize>,
}

#[derive(PartialEq)]
struct Route {
    tab: Tab,
    page: MorePage,
    source: Option<usize>,
    title: Option<usize>,
    extensions: bool,
}

pub(super) fn tr(turkish: &'static str, english: &'static str) -> &'static str {
    if crate::i18n::is_english() {
        english
    } else {
        turkish
    }
}

pub(super) fn palette(settings: &AppSettings) -> Palette {
    colors(settings, settings.dark_theme)
}

pub(super) fn reader_palette(settings: &AppSettings) -> Palette {
    colors(settings, true)
}

fn colors(settings: &AppSettings, dark: bool) -> Palette {
    let mut p = Palette::for_theme(dark, settings.accent, settings.oled_black);
    if !settings.desktop {
        return p;
    }
    p.desktop = true;
    let rgb = |(r, g, b)| Color32::from_rgb(r, g, b);
    let (surf, cont, on_surf, on_var, out_var) = settings.theme_preset.surface_rgb(dark);
    if dark && settings.oled_black {
        p.surface = Color32::BLACK;
        p.surface_container = Color32::from_rgb(16, 17, 22);
    } else {
        p.surface = rgb(surf);
        p.surface_container = rgb(cont);
    }
    p.on_surface = rgb(on_surf);
    p.on_surface_variant = rgb(on_var);
    p.outline_variant = rgb(out_var);
    if let Some((r, g, b)) = settings.custom_bg_color.as_deref().and_then(crate::settings::parse_hex_color) {
        let bg = Color32::from_rgb(r, g, b);
        let luma = 0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32;
        p.surface = bg;
        p.is_dark = luma < 128.0;
        if p.is_dark {
            p.surface_container = Palette::mix(bg, Color32::WHITE, 0.045);
            p.on_surface = Palette::mix(Color32::WHITE, bg, 0.06);
            p.on_surface_variant = Palette::mix(Color32::WHITE, bg, 0.34);
            p.outline_variant = Palette::mix(bg, Color32::WHITE, 0.16);
        } else {
            p.surface_container = Palette::mix(bg, Color32::BLACK, 0.055);
            p.on_surface = Palette::mix(Color32::BLACK, bg, 0.10);
            p.on_surface_variant = Palette::mix(Color32::BLACK, bg, 0.38);
            p.outline_variant = Palette::mix(bg, Color32::BLACK, 0.18);
        }
    }
    if let Some(rgb_acc) = settings.custom_accent_color.as_deref().and_then(crate::settings::parse_hex_color) {
        p.apply_custom_accent(rgb_acc);
        p.primary = Color32::from_rgb(rgb_acc.0, rgb_acc.1, rgb_acc.2);
    }
    let blur_t = (settings.bg_blur_pct.clamp(0, 100) as f32) / 100.0;
    let base_surface = if blur_t > 0.0 {
        let frost = if p.is_dark { Color32::from_rgb(200, 210, 230) } else { Color32::WHITE };
        Palette::mix(p.surface, frost, blur_t * 0.12)
    } else {
        p.surface
    };
    let op_a = ((settings.bg_opacity_pct.clamp(20, 100) as f32) / 100.0 * 255.0).round() as u8;
    p.surface = Palette::alpha(base_surface, op_a);
    p.background = p.surface;
    p.surface_container = Palette::alpha(p.surface_container, op_a);
    p.surface_low = Palette::alpha(Palette::mix(base_surface, p.on_surface, 0.035), op_a);
    p.surface_high = Palette::alpha(Palette::mix(base_surface, p.on_surface, 0.07), op_a);
    p.surface_highest = Palette::alpha(Palette::mix(base_surface, p.on_surface, 0.11), op_a);
    p.primary_container = Palette::mix(p.surface_container, p.primary, 0.16);
    p.on_primary_container = p.primary;
    p
}

// Change paint only: the header, scroll origin, and pointer targets never move.
impl Desktop {
    pub(super) fn load_saved_categories(&mut self) {
        self.categories = library_ops::CategoryStore::load();
        self.library.category = match &self.categories.last_active {
            None => library::CategoryFilter::All,
            Some(s) if s.is_empty() => library::CategoryFilter::Uncategorized,
            Some(name) => library::CategoryFilter::Named(name.clone()),
        };
    }

    pub(super) fn reset_continue(&mut self) {
        self.carousel = continuation::Carousel::default();
    }
}

fn fade(ui: &mut Ui, started: f64, reduce: bool) {
    if reduce {
        return;
    }
    let t = ((ui.input(|i| i.time) - started) / 0.16).clamp(0., 1.) as f32;
    if t < 1. {
        ui.multiply_opacity(1. - 0.46 * (1. - t).powi(3));
        ui.ctx().request_repaint();
    }
}

fn clipped(ui: &Ui, at: egui::Pos2, width: f32, name: &str, font: egui::FontId, color: Color32) {
    let label = ui_theme::ellipsize(ui.ctx(), name, &font, width.max(10.));
    let truncated = label != name;
    let rect = ui
        .painter()
        .text(at, Align2::LEFT_CENTER, label, font, color);
    if truncated {
        ui.interact(
            rect,
            ui.id().with(("full", at.x.to_bits(), at.y.to_bits())),
            Sense::hover(),
        )
        .on_hover_text(name);
    }
}

fn text(ui: &mut Ui, s: &str, size: f32, color: Color32) {
    ui.label(RichText::new(s).font(font_regular(size)).color(color));
}

fn tab(ui: &mut Ui, p: &Palette, label: &str, active: bool, reduce: bool) -> bool {
    let font = font_medium(14.);
    let width = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), p.on_surface)
        .size()
        .x
        + 12.;
    let (rect, r) = ui.allocate_exact_size(vec2(width, 37.), Sense::click());
    let amount = if reduce {
        active as u8 as f32
    } else {
        ui.ctx().animate_bool_with_time(r.id, active, 0.14)
    };
    let color = if active {
        p.primary
    } else if r.hovered() {
        p.on_surface
    } else {
        p.on_surface_variant
    };
    ui.painter().text(
        rect.center() - vec2(0., 2.),
        Align2::CENTER_CENTER,
        label,
        font,
        color,
    );
    if amount > 0. {
        ui.painter().rect_filled(
            Rect::from_center_size(
                rect.center_bottom() - vec2(0., 1.5),
                vec2(width * amount, 3.),
            ),
            2.,
            p.primary,
        );
    }
    r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

fn divider(ui: &mut Ui, p: &Palette) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.), Sense::hover());
    ui.painter().rect_filled(r, 0., p.outline_variant);
}

impl Desktop {
    pub(super) fn reset_history(&mut self) {
        self.history_query.clear();
        self.history_sections.clear();
    }
}

fn nav_item(
    ui: &mut Ui,
    p: &Palette,
    icon: Icon,
    texture: Option<&egui::TextureHandle>,
    label: &str,
    active: bool,
    reduce: bool,
) -> bool {
    let (r, res) = ui.allocate_exact_size(vec2(ui.available_width(), 39.), Sense::click());
    let hover = if reduce {
        res.hovered() as u8 as f32
    } else {
        ui.ctx().animate_bool_with_time(res.id, res.hovered(), 0.12)
    };
    let bg = if active {
        p.primary_container
    } else {
        Palette::mix(p.surface_container, p.surface_highest, hover)
    };
    let fg = if active {
        p.primary
    } else if res.hovered() {
        p.on_surface
    } else {
        p.on_surface_variant
    };
    ui.painter().rect_filled(r, 9., bg);
    if active {
        ui.painter().rect_stroke(
            r.shrink(0.5),
            9.,
            egui::Stroke::new(1.0, Palette::alpha(p.primary, if p.is_dark { 58 } else { 70 })),
        );
        let indicator = Rect::from_center_size(r.left_center() + vec2(3., 0.), vec2(3., 18.));
        ui.painter().rect_filled(indicator, 2., p.primary);
    }
    let area = Rect::from_center_size(r.left_center() + vec2(21., 0.), vec2(20., 20.));
    if texture.is_some() {
        ui_theme::paint_extension_icon(ui, p, area, texture, 4.)
    } else {
        paint_icon(ui.painter(), area, icon, fg, 1.8)
    }
    if r.width() > 76. {
        let alpha = ((r.width() - 76.) / 48.).clamp(0., 1.);
        let font = if active {
            font_medium(14.)
        } else {
            font_regular(15.)
        };
        let visible = ui_theme::ellipsize(ui.ctx(), label, &font, (r.width() - 48.).max(1.));
        ui.painter().text(
            r.left_center() + vec2(42., 0.),
            Align2::LEFT_CENTER,
            visible,
            font,
            Palette::alpha(fg, (alpha * 255.) as u8),
        );
    }
    res.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(label)
        .clicked()
}

fn source_nav_item(
    ui: &mut Ui,
    p: &Palette,
    icon: Icon,
    texture: Option<&egui::TextureHandle>,
    label: &str,
    active: bool,
    reduce: bool,
    update_tooltip: Option<&str>,
    installing: bool,
) -> (bool, bool) {
    let show_update = update_tooltip.is_some();
    if !show_update {
        return (nav_item(ui, p, icon, texture, label, active, reduce), false);
    }
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 39.), Sense::hover());
    let has_btn_room = r.width() > 110.;
    let btn_w = 50.;
    let btn_h = 22.;
    let btn_rect = Rect::from_center_size(
        egui::pos2(r.right() - 8. - btn_w / 2., r.center().y),
        vec2(btn_w, btn_h),
    );
    let row_hit_rect = if has_btn_room {
        Rect::from_min_max(r.min, egui::pos2((btn_rect.left() - 4.).max(r.left() + 1.), r.max.y))
    } else {
        r
    };
    let row_res = ui.interact(
        row_hit_rect,
        ui.id().with(("source_nav_row", label, r.top() as i32)),
        Sense::click(),
    );
    let btn_res = if has_btn_room {
        Some(ui.interact(
            btn_rect,
            ui.id().with(("source_nav_upd", label, r.top() as i32)),
            if installing { Sense::hover() } else { Sense::click() },
        ))
    } else {
        None
    };

    let hover = if reduce {
        row_res.hovered() as u8 as f32
    } else {
        ui.ctx().animate_bool_with_time(row_res.id, row_res.hovered(), 0.12)
    };
    let bg = if active {
        p.primary_container
    } else {
        Palette::mix(p.surface_container, p.surface_highest, hover)
    };
    let fg = if active {
        p.primary
    } else if row_res.hovered() {
        p.on_surface
    } else {
        p.on_surface_variant
    };
    ui.painter().rect_filled(r, 9., bg);
    if active {
        ui.painter().rect_stroke(
            r.shrink(0.5),
            9.,
            egui::Stroke::new(1.0, Palette::alpha(p.primary, if p.is_dark { 58 } else { 70 })),
        );
        let indicator = Rect::from_center_size(r.left_center() + vec2(3., 0.), vec2(3., 18.));
        ui.painter().rect_filled(indicator, 2., p.primary);
    }
    let area = Rect::from_center_size(r.left_center() + vec2(21., 0.), vec2(20., 20.));
    if texture.is_some() {
        ui_theme::paint_extension_icon(ui, p, area, texture, 4.)
    } else {
        paint_icon(ui.painter(), area, icon, fg, 1.8)
    }
    if r.width() > 76. {
        let alpha = ((r.width() - 76.) / 48.).clamp(0., 1.);
        let font = if active {
            font_medium(14.)
        } else {
            font_regular(15.)
        };
        let max_text_w = if has_btn_room {
            (btn_rect.left() - r.left() - 48.).max(1.)
        } else {
            (r.width() - 48.).max(1.)
        };
        let visible = ui_theme::ellipsize(ui.ctx(), label, &font, max_text_w);
        ui.painter().text(
            r.left_center() + vec2(42., 0.),
            Align2::LEFT_CENTER,
            visible,
            font,
            Palette::alpha(fg, (alpha * 255.) as u8),
        );
    }

    let mut update_clicked = false;
    if let Some(bres) = btn_res {
        let b_hover = !installing && bres.hovered();
        let b_fill = if installing {
            Palette::alpha(p.surface_highest, 180)
        } else if b_hover {
            p.primary
        } else {
            p.primary_container
        };
        let b_fg = if installing {
            p.on_surface_variant
        } else if b_hover {
            p.on_primary
        } else {
            p.primary
        };
        ui.painter().rect_filled(btn_rect, 6., b_fill);
        if !installing {
            ui.painter().rect_stroke(
                btn_rect.shrink(0.5),
                6.,
                egui::Stroke::new(1.0, Palette::alpha(p.primary, if p.is_dark { 110 } else { 130 })),
            );
        }
        let b_label = if installing { "..." } else { tr("Güncelle", "Update") };
        ui.painter().text(
            btn_rect.center(),
            Align2::CENTER_CENTER,
            b_label,
            font_medium(11.),
            b_fg,
        );
        let tip = update_tooltip.unwrap_or(b_label);
        let bres = if installing {
            bres.on_hover_text(tip)
        } else {
            bres.on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(tip)
        };
        update_clicked = !installing && bres.clicked();
    }

    let row_clicked = row_res
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(label)
        .clicked();
    (row_clicked, update_clicked)
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum ExtensionsPage {
    Installed,
    Catalog,
    Repositories,
}

impl ReaderApp {
    pub(super) fn extensions_tabs(&mut self, ui: &mut Ui, p: &Palette) -> ExtensionsPage {
        use ExtensionsPage::*;
        let page = self
            .desktop
            .extensions_page
            .get_or_insert(if !self.installed.is_empty() {
                Installed
            } else if self.repos.is_empty() {
                Repositories
            } else {
                Catalog
            });
        ui.horizontal_wrapped(|ui| {
            for (value, name) in [
                (Installed, crate::i18n::t("Yüklü")),
                (Catalog, tr("Katalog", "Catalog")),
                (Repositories, crate::i18n::t("Depolar")),
            ] {
                if tab(ui, p, name, value == *page, self.settings.reduce_motion) && *page != value {
                    *page = value;
                    self.desktop.pane_changed_at = ui.input(|i| i.time);
                    self.ext_lang_open = false;
                }
            }
        });
        divider(ui, p);
        ui.add_space(8.);
        fade(
            ui,
            self.desktop.pane_changed_at,
            self.settings.reduce_motion,
        );
        if let Some((message, error)) = &self.ext_status {
            text(ui, message, 14., if *error { p.error } else { p.primary })
        }
        if *page != Repositories {
            if !self.repo_errors.is_empty() {
                text(
                    ui,
                    tr(
                        "Depolar yüklenemedi. Ayrıntılar için Depolar sekmesine bakın.",
                        "Some catalogs failed to load. See Repositories for details.",
                    ),
                    14.,
                    p.error,
                )
            }
        }
        *page
    }
}

impl ReaderApp {
    pub(super) fn navigate(
        &mut self,
        ctx: &Context,
        tab: Tab,
        page: MorePage,
        source: Option<usize>,
    ) {
        self.pending_history_open = None;
        if self.selected_manga.is_some() {
            self.close_details(ctx)
        }
        self.history_error = None;
        self.key_capture = None;
        self.browse_extensions_open = false;
        self.browse_lang_open = false;
        self.ext_lang_open = false;
        self.desktop.language_open = false;
        self.tab = tab;
        self.more_page = page;
        if tab == Tab::Browse {
            if let Some(i) = source {
                if self.online_source != source {
                    self.select_source(ctx, i)
                }
            } else {
                self.online_source = None;
                self.refresh_apk_sources(ctx);
                if self.settings.manga_backend != settings::MangaBackend::Suwayomi
                    && self.kotatsu_sources.is_empty()
                    && !self.kotatsu_listing
                    && self.kotatsu_error.is_none()
                {
                    self.refresh_kotatsu_sources(ctx);
                }
            }
        }
    }

    #[allow(dead_code)]
    fn busy(&self) -> bool {
        self.updates_checking
            || self.online_searching
            || self.global_searching
            || self.feeds.loading()
            || self.online_loading_chapters.is_some()
            || self.loading_pages.is_some()
            || self.page_loading
            || !self.installing.is_empty()
            || !self.repo_loading.is_empty()
            || !self.apk_listing.is_empty()
            || !self.download_active.is_empty()
    }

    pub(super) fn desktop_nav(&mut self, ctx: &Context, blocked: bool) {
        if self.desktop.route.is_none() {
            self.refresh_apk_sources(ctx);
        }
        let p = self.pal();
        let small = ctx.screen_rect().width() < 940.;
        let target_expanded = !(small || self.desktop.collapsed);
        let reduce = self.settings.reduce_motion;
        let raw_t = if reduce {
            target_expanded as u8 as f32
        } else {
            ctx.animate_bool_with_time(egui::Id::new("desktop_nav_expand"), target_expanded, 0.22)
        };
        let expand_t = if raw_t < 0.5 {
            4.0 * raw_t * raw_t * raw_t
        } else {
            1.0 - (-2.0 * raw_t + 2.0).powi(3) / 2.0
        };
        let width = egui::lerp(64.0..=260.0, expand_t);
        let narrow = expand_t <= 0.35;
        let mut target = None;
        let mut install_update: Option<AvailableExtension> = None;
        let panel_resp = egui::SidePanel::left("desktop_nav")
            .resizable(false)
            .exact_width(width)
            .show_separator_line(false)
            .frame(
                egui::Frame::none()
                    .fill(p.surface_container)
                    .inner_margin(10.),
            )
            .show(ctx, |ui| {
                if blocked {
                    ui.disable();
                }
                ui.spacing_mut().item_spacing.y = 3.;
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 52.), Sense::hover());
                let logo = self.app_logo(ctx);
                let uv = Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.));

                // Smoothly glide logo between centered (collapsed) and left-aligned (expanded),
                // with hover transition from transparent ComicHut logo -> sidebar icon in BOTH modes.
                let logo_x = egui::lerp(r.center().x..=(r.left() + 20.), expand_t);
                let logo_y = r.top() + 26.;
                let btn_rect = Rect::from_center_size(egui::pos2(logo_x, logo_y), vec2(40., 40.));
                let btn_res = ui.interact(
                    btn_rect,
                    ui.id().with("sidebar_logo_toggle_btn"),
                    if small { Sense::hover() } else { Sense::click() },
                );
                let hover_t = if small {
                    0.0
                } else if reduce {
                    btn_res.hovered() as u8 as f32
                } else {
                    ctx.animate_bool_with_time(
                        btn_res.id.with("logo_to_sidebar"),
                        btn_res.hovered(),
                        0.15,
                    )
                };
                if hover_t > 0.01 {
                    let pill = Rect::from_center_size(btn_rect.center(), vec2(38., 38.));
                    ui.painter().rect_filled(
                        pill,
                        9.,
                        Palette::alpha(p.surface_highest, (hover_t * 235.) as u8),
                    );
                    ui.painter().rect_stroke(
                        pill.shrink(0.5),
                        9.,
                        egui::Stroke::new(
                            1.0_f32,
                            Palette::alpha(p.outline_variant, (hover_t * 170.) as u8),
                        ),
                    );
                }
                let logo_alpha = ((1.0 - hover_t) * 255.) as u8;
                if logo_alpha > 2 {
                    let base_sz = egui::lerp(32.0..=34.0, expand_t);
                    let logo_sz = egui::lerp(base_sz..=24.0, hover_t);
                    let logo_tint = if let Some((r, g, b)) = self
                        .settings
                        .custom_logo_color
                        .as_deref()
                        .and_then(crate::settings::parse_hex_color)
                    {
                        Color32::from_rgba_unmultiplied(r, g, b, logo_alpha)
                    } else {
                        Color32::from_white_alpha(logo_alpha)
                    };
                    ui.painter().image(
                        logo.id(),
                        Rect::from_center_size(btn_rect.center(), vec2(logo_sz, logo_sz)),
                        uv,
                        logo_tint,
                    );
                }
                let icon_alpha = (hover_t * 255.) as u8;
                if icon_alpha > 2 {
                    paint_icon(
                        ui.painter(),
                        Rect::from_center_size(btn_rect.center(), vec2(20., 20.)),
                        Icon::Sidebar,
                        Palette::alpha(p.on_surface, icon_alpha),
                        1.75,
                    );
                }
                if !small {
                    let tip = if self.desktop.collapsed {
                        tr("Kenar çubuğunu genişlet", "Expand sidebar")
                    } else {
                        tr("Kenar çubuğunu daralt", "Collapse sidebar")
                    };
                    if btn_res
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(tip)
                        .clicked()
                    {
                        self.desktop.collapsed = !self.desktop.collapsed;
                    }
                }

                if !narrow {
                    let text_alpha = ((expand_t - 0.35) / 0.65).clamp(0., 1.);
                    let text_x = r.left() + 46.;
                    let title_y = r.top() + 17.;
                    let sub_y = r.top() + 36.;
                    let a = (text_alpha * 255.) as u8;
                    ui.painter().text(
                        egui::pos2(text_x, title_y),
                        Align2::LEFT_CENTER,
                        "ComicHut",
                        font_bold(19.),
                        Palette::alpha(p.on_surface, a),
                    );
                    let sub_font = font_regular(11.);
                    let sub_text = ui_theme::ellipsize(
                        ui.ctx(),
                        "This app is all you need for comics.",
                        &sub_font,
                        (r.width() - 48.).max(1.),
                    );
                    ui.painter().text(
                        egui::pos2(text_x, sub_y),
                        Align2::LEFT_CENTER,
                        sub_text,
                        sub_font,
                        Palette::alpha(p.on_surface_variant, a),
                    );
                }
                ui.add_space(6.);
                self.sidebar_mode_switcher(ui, &p, narrow);
                ui.add_space(6.);
                let footer = if ui.available_height() > 280. {
                    91.
                } else {
                    0.
                };
                ScrollArea::vertical()
                    .id_salt("nav_links")
                    .max_height(ui.available_height() - footer)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if self.desktop.anime.mode == anime_ui::AppMode::Movies {
                            let in_shared_more = self.tab == Tab::More
                                && matches!(self.more_page, MorePage::Settings | MorePage::About);
                            for (icon, label, mtab) in [
                                (Icon::Home, tr("Ana Sayfa", "Home"), movies_ui::MoviesTab::Home),
                                (Icon::Bookmark, tr("İzleme Listesi", "Watchlist"), movies_ui::MoviesTab::Watchlist),
                                (Icon::History, tr("Geçmiş", "History"), movies_ui::MoviesTab::History),
                            ] {
                                let active = !in_shared_more && self.desktop.movies.tab == mtab;
                                if nav_item(ui, &p, icon, None, label, active, reduce) {
                                    self.close_anime_player(Some(ctx));
                                    self.desktop.movies.tab = mtab;
                                    self.desktop.movies.details = None;
                                    if in_shared_more {
                                        self.tab = Tab::Home;
                                        self.more_page = MorePage::Root;
                                    }
                                }
                            }
                            ui.add_space(10.);
                            divider(ui, &p);
                            ui.add_space(8.);
                            if !narrow {
                                ui.horizontal(|ui| {
                                    ui.add_space(9.);
                                    text(ui, tr("Kaynak", "Stream Source"), 13., p.on_surface_variant);
                                });
                                ui.add_space(3.);
                                ui.horizontal(|ui| {
                                    ui.add_space(9.);
                                    text(ui, "Cinemeta + MovieBox", 12., p.primary);
                                });
                            }
                            if footer == 0. {
                                target = target.or_else(|| self.nav_footer(ui, &p))
                            }
                            return;
                        } else if self.desktop.anime.mode == anime_ui::AppMode::Anime {
                            let in_shared_more = self.tab == Tab::More
                                && matches!(self.more_page, MorePage::Settings | MorePage::About);
                            for (icon, label, atab) in [
                                (Icon::Home, tr("Ana Sayfa", "Home"), anime_ui::AnimeTab::Home),
                                (Icon::Bookmark, tr("İzleme Listesi", "Watchlist"), anime_ui::AnimeTab::Watchlist),
                                (Icon::Updates, tr("Güncellemeler", "Updates"), anime_ui::AnimeTab::Updates),
                                (Icon::History, tr("Geçmiş", "History"), anime_ui::AnimeTab::History),
                            ] {
                                let active = !in_shared_more && self.desktop.anime.tab == atab;
                                if nav_item(ui, &p, icon, None, label, active, reduce) {
                                    self.close_anime_player(Some(ctx));
                                    self.desktop.anime.tab = atab;
                                    self.desktop.anime.details = None;
                                    self.desktop.anime.full_sort = None;
                                    if in_shared_more {
                                        self.tab = Tab::Home;
                                        self.more_page = MorePage::Root;
                                    }
                                }
                            }
                            ui.add_space(10.);
                            divider(ui, &p);
                            ui.add_space(8.);
                            if !narrow {
                                ui.horizontal(|ui| {
                                    ui.add_space(9.);
                                    text(ui, tr("Kaynak", "Stream Source"), 13., p.on_surface_variant);
                                });
                                ui.add_space(3.);
                                ui.horizontal(|ui| {
                                    ui.add_space(9.);
                                    text(ui, "AniList + Miruro (ani-cli)", 12., p.primary);
                                });
                            }
                            if footer == 0. {
                                target = target.or_else(|| self.nav_footer(ui, &p))
                            }
                            return;
                        }
                        let pending = self.pending_update_count();
                        for (icon, label, tab, page) in [
                            (
                                Icon::Home,
                                tr("Ana Sayfa", "Home"),
                                Tab::Home,
                                MorePage::Root,
                            ),
                            (
                                Icon::MenuBook,
                                crate::i18n::t("Kitaplık"),
                                Tab::Library,
                                MorePage::Root,
                            ),
                            (
                                Icon::History,
                                crate::i18n::t("Geçmiş"),
                                Tab::History,
                                MorePage::Root,
                            ),
                            (
                                Icon::Updates,
                                crate::i18n::t("Güncellemeler"),
                                Tab::Updates,
                                MorePage::Root,
                            ),
                            (
                                Icon::Download,
                                crate::i18n::t("İndirilenler"),
                                Tab::More,
                                MorePage::Downloads,
                            ),
                            (
                                Icon::Explore,
                                tr("Keşfet", "Discover"),
                                Tab::Browse,
                                MorePage::Root,
                            ),
                        ] {
                            let active = self.tab == tab
                                && match tab {
                                    Tab::Browse => {
                                        self.online_source.is_none() && !self.browse_extensions_open
                                    }
                                    Tab::More => self.more_page == page,
                                    _ => true,
                                };
                            let counted;
                            let label = if tab == Tab::Updates && pending > 0 {
                                counted = format!("{label}  ({pending})");
                                &counted
                            } else {
                                label
                            };
                            if nav_item(ui, &p, icon, None, label, active, reduce) {
                                target = Some((tab, page, None))
                            }
                        }
                        // Backend-aware Extensions / Kotatsu Sources tabs
                        let show_tachiyomi_tab = self.settings.manga_backend != settings::MangaBackend::Kotatsu;
                        let show_kotatsu_tab = self.settings.manga_backend != settings::MangaBackend::Suwayomi;
                        if show_tachiyomi_tab {
                            let active = self.tab == Tab::More && self.more_page == MorePage::Extensions;
                            if nav_item(
                                ui,
                                &p,
                                Icon::Extension,
                                None,
                                tr("Tachiyomi Uzantıları", "Tachiyomi Extensions"),
                                active,
                                reduce,
                            ) {
                                target = Some((Tab::More, MorePage::Extensions, None));
                            }
                        }
                        if show_kotatsu_tab {
                            let active = self.tab == Tab::More && self.more_page == MorePage::KotatsuSources;
                            if nav_item(
                                ui,
                                &p,
                                Icon::Cloud,
                                None,
                                tr("Kotatsu Kaynakları", "Kotatsu Sources"),
                                active,
                                reduce,
                            ) {
                                target = Some((Tab::More, MorePage::KotatsuSources, None));
                            }
                        }
                        ui.add_space(10.);
                        divider(ui, &p);
                        ui.add_space(8.);
                        let kotatsu_active = show_kotatsu_tab;
                        if kotatsu_active && self.kotatsu_sources.is_empty() && !self.kotatsu_listing && self.kotatsu_error.is_none() {
                            self.refresh_kotatsu_sources(ctx);
                        }
                        if !narrow {
                            ui.horizontal(|ui| {
                                ui.add_space(9.);
                                let header = match self.settings.manga_backend {
                                    settings::MangaBackend::Suwayomi => tr("Sabitlenmiş Kaynaklar", "Pinned Sources"),
                                    settings::MangaBackend::Kotatsu => tr("Sabitlenmiş · Kotatsu", "Pinned · Kotatsu"),
                                    settings::MangaBackend::Both => tr("Sabitlenmiş Kaynaklar", "Pinned Sources"),
                                };
                                text(ui, header, 13., p.on_surface_variant);
                            });
                            ui.add_space(3.);
                        }
                        if kotatsu_active && self.kotatsu_listing && !narrow {
                            ui.horizontal(|ui| {
                                ui.add_space(9.);
                                text(ui, tr("Kotatsu yükleniyor...", "Loading Kotatsu..."), 12., p.on_surface_variant);
                            });
                        }
                        let languages = self.settings.reading_languages();
                        let mut tachiyomi_pinned_idx: Vec<usize> = Vec::new();
                        let mut kotatsu_pinned_idx: Vec<usize> = Vec::new();
                        for (i, source) in self.online_sources.iter().enumerate() {
                            if !self.source_enabled_by_backend(source) {
                                continue;
                            }
                            if !self.is_source_pinned(source) {
                                continue;
                            }
                            match &source.kind {
                                OnlineSourceKind::Kotatsu { .. } => {
                                    if show_kotatsu_tab {
                                        kotatsu_pinned_idx.push(i);
                                    }
                                }
                                _ => {
                                    if show_tachiyomi_tab {
                                        tachiyomi_pinned_idx.push(i);
                                    }
                                }
                            }
                        }
                        let show_group_headers = !narrow
                            && self.settings.manga_backend == settings::MangaBackend::Both
                            && !tachiyomi_pinned_idx.is_empty()
                            && !kotatsu_pinned_idx.is_empty();

                        if show_group_headers {
                            ui.horizontal(|ui| {
                                ui.add_space(9.);
                                text(ui, "Tachiyomi", 11.5, Palette::alpha(p.on_surface_variant, 185));
                            });
                            ui.add_space(2.);
                        }
                        let mut base_name_counts: HashMap<String, usize> = HashMap::new();
                        for &i in &tachiyomi_pinned_idx {
                            let disp = display_source_name(&self.online_sources[i].name);
                            let base = disp.rsplit_once(" (").map_or(disp.as_str(), |(b, _)| b);
                            *base_name_counts.entry(base.to_lowercase()).or_default() += 1;
                        }
                        for &i in &tachiyomi_pinned_idx {
                            let source = &self.online_sources[i];
                            let disp_name = display_source_name(&source.name);
                            let stripped = disp_name
                                .rsplit_once(" (")
                                .map_or(disp_name.as_str(), |(base, _)| base);
                            let has_dupes = base_name_counts
                                .get(&stripped.to_lowercase())
                                .copied()
                                .unwrap_or(0)
                                > 1;
                            let base_name = if languages.len() == 1 && !has_dupes {
                                stripped
                            } else {
                                disp_name.as_str()
                            };
                            let (texture, update_ext, installing) = match &source.kind {
                                OnlineSourceKind::Apk { pkg, .. } => {
                                    let pkg_owned = pkg.clone();
                                    let upd = self.available_extension_update(&pkg_owned);
                                    let inst = self.installing.contains(&pkg_owned);
                                    let tex = self.extension_icon_texture(ctx, &pkg_owned, None);
                                    (tex, upd, inst)
                                }
                                _ => (None, None, false),
                            };
                            let update_tip = update_ext
                                .as_ref()
                                .map(|ext| format!("Update {} to v{}", ext.name, ext.version_name));
                            let (row_clicked, update_clicked) = source_nav_item(
                                ui,
                                &p,
                                Icon::Cloud,
                                texture.as_ref(),
                                base_name,
                                self.tab == Tab::Browse && self.online_source == Some(i),
                                reduce,
                                update_tip.as_deref(),
                                installing,
                            );
                            if update_clicked {
                                install_update = update_ext;
                            } else if row_clicked {
                                target = Some((Tab::Browse, MorePage::Root, Some(i)));
                            }
                        }

                        if show_group_headers {
                            ui.add_space(6.);
                            ui.horizontal(|ui| {
                                ui.add_space(9.);
                                text(ui, "Kotatsu", 11.5, Palette::alpha(p.on_surface_variant, 185));
                            });
                            ui.add_space(2.);
                        }
                        for &i in &kotatsu_pinned_idx {
                            let source = &self.online_sources[i];
                            let base_name = display_source_name(&source.name);
                            let (row_clicked, _) = source_nav_item(
                                ui,
                                &p,
                                Icon::Cloud,
                                None,
                                &base_name,
                                self.tab == Tab::Browse && self.online_source == Some(i),
                                reduce,
                                None,
                                false,
                            );
                            if row_clicked {
                                target = Some((Tab::Browse, MorePage::Root, Some(i)));
                            }
                        }

                        if tachiyomi_pinned_idx.is_empty() && kotatsu_pinned_idx.is_empty() && !narrow {
                            ui.add_space(4.);
                            ui.horizontal(|ui| {
                                ui.add_space(9.);
                                let hint = match self.settings.manga_backend {
                                    settings::MangaBackend::Suwayomi => tr(
                                        "Tachiyomi Uzantıları'ndan sabitleyin.",
                                        "Pin from Tachiyomi Extensions.",
                                    ),
                                    settings::MangaBackend::Kotatsu => tr(
                                        "Kotatsu Kaynakları'ndan sabitleyin.",
                                        "Pin from Kotatsu Sources.",
                                    ),
                                    settings::MangaBackend::Both => tr(
                                        "Uzantı veya kaynakları sabitleyin.",
                                        "Pin extensions or sources to show here.",
                                    ),
                                };
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(hint)
                                            .font(font_regular(12.))
                                            .color(Palette::alpha(p.on_surface_variant, 175)),
                                    )
                                    .wrap(),
                                );
                            });
                        }
                        if footer == 0. {
                            target = target.or_else(|| self.nav_footer(ui, &p))
                        }
                    });
                if footer > 0. {
                    target = target.or_else(|| self.nav_footer(ui, &p))
                }
            });
        let pr = panel_resp.response.rect;
        let sep_color = if p.is_dark {
            Palette::alpha(p.outline_variant, 235)
        } else {
            p.outline_variant
        };
        ctx.layer_painter(panel_resp.response.layer_id).line_segment(
            [
                egui::pos2(pr.right() - 0.5, pr.top()),
                egui::pos2(pr.right() - 0.5, pr.bottom()),
            ],
            egui::Stroke::new(1.0, sep_color),
        );
        if let Some(ext) = install_update {
            self.install_extension(ctx, &ext);
        }
        if let Some((tab, page, source)) = target {
            self.navigate(ctx, tab, page, source)
        }
    }

    fn nav_footer(&self, ui: &mut Ui, p: &Palette) -> Option<(Tab, MorePage, Option<usize>)> {
        divider(ui, p);
        for (icon, label, page) in [
            (
                Icon::Settings,
                crate::i18n::t("Ayarlar"),
                MorePage::Settings,
            ),
            (Icon::Info, crate::i18n::t("Hakkında"), MorePage::About),
        ] {
            if nav_item(
                ui,
                p,
                icon,
                None,
                label,
                self.tab == Tab::More && self.more_page == page,
                self.settings.reduce_motion,
            ) {
                return Some((Tab::More, page, None));
            }
        }
        None
    }

    pub(super) fn desktop_transition(&mut self, ui: &mut Ui) {
        let route = Route {
            tab: self.tab,
            page: self.more_page,
            source: self.online_source,
            title: self.selected_manga,
            extensions: self.browse_extensions_open,
        };
        let now = ui.input(|i| i.time);
        if self.desktop.route.as_ref() != Some(&route) {
            self.desktop.route = Some(route);
            self.desktop.changed_at = now;
        }
        fade(ui, self.desktop.changed_at, self.settings.reduce_motion);
    }
}

pub(super) enum Shelf<'a> {
    Library(&'a [usize], &'a HashMap<usize, (String, ProgressEntry)>),
    Catalog(&'a [SearchResult], usize),
}

impl ReaderApp {
    pub(super) fn empty_library(&mut self, ui: &mut Ui, ctx: &Context, p: &Palette) {
        self.empty_state(
            ui,
            p,
            Icon::MenuBook,
            crate::i18n::t("Kitaplığınız boş"),
            tr(
                "Bir kaynaktan seri ekleyin veya dosyaları buraya sürükleyin.",
                "Save a series from a source or drop local files here.",
            ),
        );
        ui.vertical_centered(|ui| {
            ui.add_space(14.);
            if m3_button(
                ui,
                p,
                ButtonKind::Filled,
                tr("Kaynaklara göz at", "Browse sources"),
                Some(Icon::Explore),
                true,
            )
            .clicked()
            {
                self.navigate(ctx, Tab::Browse, MorePage::Root, None);
            }
        });
    }
}

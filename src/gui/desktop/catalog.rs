use super::*;

fn grid_size(available: f32, compact: bool) -> (usize, f32, f32) {
    let gap = if compact { 13. } else { 20. };
    let target = if compact { 125. } else { 171. };
    let cols = ((available + gap) / (target + gap)).round().max(1.) as usize;
    (cols, ((available + gap) / cols as f32 - gap).max(1.), gap)
}

pub(super) fn heading(
    ui: &mut Ui,
    p: &Palette,
    title: &str,
    query: &mut String,
    hint: &str,
) -> (egui::Response, bool) {
    let mut submit = false;
    ui.add_space(12.);
    let field = ui
        .horizontal(|ui| {
            let w = ui.available_width();
            let search_width = (w * 0.39).clamp(160., 360.);
            let font = font_bold(if w > 640. { 26. } else { 20. });
            let short =
                ui_theme::ellipsize(ui.ctx(), title, &font, (w - search_width - 38.).max(50.));
            ui.label(RichText::new(short).font(font).color(p.on_surface))
                .on_hover_text(title);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                // Text fields use left-to-right layout, even when aligned to the right.
                ui.allocate_ui_with_layout(
                    vec2(search_width, 42.),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        let hint = if search_width < 310. {
                            tr("Ara", "Search")
                        } else {
                            hint
                        };
                        let response = ui_theme::search_field(ui, p, query, hint, search_width);
                        submit = (response.has_focus() || response.lost_focus())
                            && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        let hist_open_id = ui.id().with(("manga_hist_open", title));
                        let mut hist_open: bool = ui.ctx().data_mut(|d| d.get_temp(hist_open_id).unwrap_or(false));
                        if response.gained_focus() || response.clicked() {
                            hist_open = true;
                        }
                        if submit {
                            crate::movies::add_search_history("manga", query);
                            hist_open = false;
                        }
                        if hist_open {
                            let mut hist_items = crate::movies::load_search_history("manga");
                            if let Some(picked) = super::movies_ui::show_search_history_dropdown(
                                ui.ctx(),
                                p,
                                response.rect,
                                "manga_search",
                                "manga",
                                &mut hist_open,
                                &mut hist_items,
                            ) {
                                *query = picked;
                                submit = true;
                            }
                        }
                        ui.ctx().data_mut(|d| d.insert_temp(hist_open_id, hist_open));
                        response
                    },
                )
                .inner
            })
            .inner
        })
        .inner;
    ui.add_space(6.);
    (field, submit)
}

impl ReaderApp {
    pub(super) fn grid_controls(&mut self, ui: &mut Ui, p: &Palette) -> bool {
        self.grid_controls_with_web(ui, p, None)
    }

    pub(super) fn grid_controls_with_web(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        web_url: Option<&str>,
    ) -> bool {
        let mut reload = false;
        let mut open_src_settings = false;
        let is_apk_source = self
            .online_source
            .and_then(|idx| self.online_sources.get(idx))
            .is_some_and(|src| matches!(src.kind, OnlineSourceKind::Apk { .. } | OnlineSourceKind::Kotatsu { .. }));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            reload = icon_button(ui, p, Icon::Refresh, crate::i18n::t("Yenile")).clicked();
            if is_apk_source
                && icon_button(
                    ui,
                    p,
                    Icon::Settings,
                    tr("Uzantı ayarları", "Extension settings"),
                )
                .clicked()
            {
                open_src_settings = true;
            }
            let dense = self.settings.compact_covers;
            let (r, res) = ui.allocate_exact_size(vec2(34., 34.), Sense::click());
            if res.hovered() {
                ui.painter().rect_filled(r, 6., p.surface_highest);
            }
            let count = if dense { 3 } else { 2 };
            let step = 18. / count as f32;
            for y in 0..count {
                for x in 0..count {
                    let rect = Rect::from_min_size(
                        r.min + vec2(8. + step * x as f32, 8. + step * y as f32),
                        vec2(step, step),
                    )
                    .shrink(1.);
                    ui.painter().rect_filled(rect, 1., p.on_surface_variant);
                }
            }
            if res
                .on_hover_text(tr("Kapak boyutunu değiştir", "Toggle cover size"))
                .clicked()
            {
                self.settings.compact_covers = !dense;
                self.settings.save();
            }
            let kotatsu_parser = self
                .online_source
                .and_then(|idx| self.online_sources.get(idx))
                .and_then(|src| match &src.kind {
                    OnlineSourceKind::Kotatsu { parser_name } => Some(parser_name.clone()),
                    _ => None,
                });
            let has_web = web_url.is_some_and(|u| !u.trim().is_empty()) || kotatsu_parser.is_some();
            if has_web {
                let (wr, wres) = ui.allocate_exact_size(vec2(34., 34.), Sense::click());
                if wres.hovered() {
                    ui.painter().rect_filled(wr, 6., p.surface_highest);
                }
                paint_icon(
                    ui.painter(),
                    Rect::from_center_size(wr.center(), vec2(18., 18.)),
                    Icon::Globe,
                    if wres.hovered() { p.on_surface } else { p.on_surface_variant },
                    1.7,
                );
                if wres
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(tr("WebView'da aç", "Open in WebView"))
                    .clicked()
                {
                    if let Some(parser_name) = kotatsu_parser {
                        let target_url = web_url
                            .filter(|u| !u.trim().is_empty())
                            .map(str::to_string);
                        let repaint_ctx = ui.ctx().clone();
                        std::thread::spawn(move || {
                            match crate::kotatsu_bridge::open_webview(
                                &parser_name,
                                target_url.as_deref(),
                            ) {
                                Ok(_) => {
                                    repaint_ctx.request_repaint();
                                }
                                Err(_) => {
                                    if let Some(url) = target_url {
                                        open_source_in_browser(&url);
                                    } else if let Ok(url) =
                                        crate::kotatsu_bridge::source_base_url(&parser_name)
                                    {
                                        open_source_in_browser(&url);
                                    }
                                }
                            }
                        });
                    } else if let Some(url) = web_url.filter(|u| !u.trim().is_empty()) {
                        open_source_in_browser(url);
                    }
                }
            }
        });
        if open_src_settings {
            if let Some(src) = self
                .online_source
                .and_then(|idx| self.online_sources.get(idx))
                .cloned()
            {
                self.open_extension_settings_for_source(ui.ctx(), &src);
            }
        }
        reload
    }

    pub(in crate::gui) fn desktop_source(
        &mut self,
        ui: &mut Ui,
        ctx: &Context,
        p: &Palette,
        title: &str,
    ) {
        let (field, submit) = heading(
            ui,
            p,
            title,
            &mut self.online_query,
            tr("Kaynakta ara  ·  Ctrl+F", "Search this source  ·  Ctrl+F"),
        );
        let mut next = None;
        let mut refresh = false;
        ui.horizontal(|ui| {
            for (v, label) in [
                (BrowseView::Popular, tr("Popüler", "Popular")),
                (BrowseView::Latest, tr("Yeni", "Latest")),
            ] {
                if tab(
                    ui,
                    p,
                    label,
                    self.browse_view == v,
                    self.settings.reduce_motion,
                ) {
                    next = Some(v)
                }
            }
            let source_url = self
                .online_source
                .and_then(|i| self.online_sources.get(i))
                .map(|src| src.base_url.clone())
                .filter(|u| !u.trim().is_empty());
            refresh = self.grid_controls_with_web(ui, p, source_url.as_deref());
            if refresh {
                next = Some(self.browse_view)
            }
        });
        divider(ui, p);
        ui.add_space(10.);
        if submit {
            next = Some(BrowseView::Search)
        }
        if next.is_some_and(|v| v != self.browse_view) {
            self.desktop.pane_changed_at = ui.input(|i| i.time);
        }
        fade(
            ui,
            self.desktop.pane_changed_at,
            self.settings.reduce_motion,
        );
        match next {
            Some(BrowseView::Popular) => {
                self.request_suggestions(ctx, SuggestKind::Popular, 1, refresh)
            }
            Some(BrowseView::Latest) => {
                self.request_suggestions(ctx, SuggestKind::Latest, 1, refresh)
            }
            Some(BrowseView::Search) if self.online_query.trim().is_empty() => {
                field.request_focus()
            }
            Some(BrowseView::Search) => self.start_online_search(ctx),
            None => {}
        }
        match self.browse_view {
            BrowseView::Search => self.browse_search_results_ui(ui, ctx, p),
            _ => self.browse_suggestions_ui(ui, ctx, p),
        }
    }

    pub(in crate::gui) fn desktop_grid(
        &mut self,
        ui: &mut Ui,
        ctx: &Context,
        p: &Palette,
        shelf: Shelf,
    ) -> Option<usize> {
        let total = match shelf {
            Shelf::Library(ids, latest) => {
                if self.filter.trim().is_empty() {
                    self.continue_reading(ui, ctx, p, latest);
                }
                ids.len()
            }
            Shelf::Catalog(items, _) => items.len(),
        };
        let available = ui.available_width() - 8.;
        // Ease the old covers inward, swap layouts at the midpoint, then settle the new ones.
        // The scroll area only ever lays out one grid and loads only visible covers.
        let density = if self.settings.reduce_motion {
            self.settings.compact_covers as u8 as f32
        } else {
            ctx.animate_bool_with_time(ui.id().with("density"), self.settings.compact_covers, 0.19)
        };
        let compact = density >= 0.5;
        let transition = 1. - (2. * density - 1.).abs();
        ui.multiply_opacity(1. - 0.77 * transition);
        let (cols, width, gap) = grid_size(available, compact);
        let h = width * 1.42;
        let show_authors = self.settings.show_authors && !compact;
        let library = matches!(shelf, Shelf::Library(..));
        let row_h = h + if show_authors { 78. } else { 61. } + if library { 26. } else { 0. };
        let mut open = None;
        let mut ctx_remove: Option<usize> = None;
        let mut ctx_migrate: Option<usize> = None;
        let mut ctx_change_cat: Option<usize> = None;
        let mut ctx_select: Option<usize> = None;
        let mut ctx_unselect: Option<usize> = None;
        for row in 0..total.div_ceil(cols) {
            let (area, _) = ui.allocate_exact_size(vec2(available, row_h), Sense::hover());
            if !ui.is_rect_visible(area) {
                continue;
            }
            for n in row * cols..((row + 1) * cols).min(total) {
                let origin = area.min + vec2((n % cols) as f32 * (width + gap), 0.);
                let item = Rect::from_min_size(origin, vec2(width, row_h - 12.));
                let response = ui.interact(item, ui.id().with(("book", n)), Sense::click());
                let hover_t = if self.settings.reduce_motion {
                    response.hovered() as u8 as f32
                } else {
                    ctx.animate_bool_with_time(response.id, response.hovered(), 0.14)
                };
                let lift = hover_t * 6.;
                let cover = Rect::from_min_size(origin - vec2(0., lift), vec2(width, h))
                    .shrink2(vec2(width, h) * (0.04 * transition));
                let (key, texture, title, author) = match shelf {
                    Shelf::Library(ids, _) => {
                        let i = ids[n];
                        let tex = self.cover_texture(ctx, i);
                        let m = &self.mangas[i];
                        (i, tex, &m.name, &m.author)
                    }
                    Shelf::Catalog(items, source) => {
                        let book = &items[n];
                        (
                            n,
                            self.result_cover(ctx, source, book),
                            &book.title,
                            &book.author,
                        )
                    }
                };
                ui_theme::paint_cover(ui, p, cover, texture.as_ref(), title, 10.);
                if hover_t > 0.01 {
                    let ring_r = (10. * ui_theme::cover_corner_scale())
                        .clamp(0.0, cover.width().min(cover.height()) * 0.5);
                    ui.painter().rect_stroke(
                        cover.expand(1.0),
                        egui::Rounding::same(ring_r + 1.0),
                        egui::Stroke::new(1.8, Palette::alpha(p.primary, (hover_t * 210.) as u8)),
                    );
                }
                let color = if response.hovered() {
                    p.primary
                } else {
                    p.on_surface
                };
                let font = font_medium(if compact {
                    13.
                } else if library {
                    15.
                } else {
                    14.
                });
                let mut at = origin + vec2(0., h + if library { 14. } else { 9. });
                for line in ui_theme::wrap_lines(ctx, title, &font, width, 2) {
                    ui.painter()
                        .text(at, Align2::LEFT_TOP, line, font.clone(), color);
                    at.y += 18.;
                }
                if show_authors && !author.is_empty() {
                    let font = font_regular(12.);
                    let line = ui_theme::ellipsize(ctx, author, &font, width);
                    ui.painter().text(
                        at + vec2(0., 3.),
                        Align2::LEFT_TOP,
                        line,
                        font,
                        p.on_surface_variant,
                    );
                }
                if let Shelf::Library(_, latest) = shelf {
                    if show_authors && !author.is_empty() {
                        at.y += 18.;
                    }
                    let mut meta =
                        crate::trf!("{} bölüm", "{} chapters", self.mangas[key].chapter_count);
                    if let Some((chapter, last)) = latest.get(&key) {
                        history::progress_line(
                            ui,
                            p,
                            Rect::from_min_size(
                                cover.left_bottom() + vec2(0., 5.),
                                vec2(width, 3.),
                            ),
                            last.page + 1,
                            last.total,
                        );
                        meta = if progress_is_completed(last) {
                            format!("{}  ·  {}", tr("Okundu", "Read"), chapter)
                        } else {
                            chapter.clone()
                        };
                    }
                    let font = font_regular(12.5);
                    ui.painter().text(
                        at + vec2(0., 5.),
                        Align2::LEFT_TOP,
                        ui_theme::ellipsize(ctx, &meta, &font, width),
                        font,
                        if latest.contains_key(&key) {
                            p.primary
                        } else {
                            p.on_surface_variant
                        },
                    );
                    if let Some(entry) = self
                        .online_library
                        .get(title)
                        .filter(|e| !e.new_chapters.is_empty())
                    {
                        let r = Rect::from_min_size(cover.min + vec2(7., 7.), vec2(36., 22.));
                        ui.painter().rect_filled(
                            r.translate(vec2(0., 1.5)),
                            11.,
                            Palette::alpha(Color32::BLACK, 90),
                        );
                        ui.painter().rect_filled(r, 11., p.primary);
                        ui.painter().text(
                            r.center(),
                            Align2::CENTER_CENTER,
                            entry.new_chapters.len(),
                            font_bold(12.),
                            p.on_primary,
                        );
                    }
                }
                if library && self.desktop.library_select_mode {
                    let is_sel = self.desktop.selected_library_mangas.contains(&key);
                    let ring_r = (10. * ui_theme::cover_corner_scale())
                        .clamp(0.0, cover.width().min(cover.height()) * 0.5);
                    if is_sel {
                        ui.painter().rect_filled(
                            cover,
                            egui::Rounding::same(ring_r),
                            Palette::alpha(p.primary, 45),
                        );
                        ui.painter().rect_stroke(
                            cover.expand(1.0),
                            egui::Rounding::same(ring_r + 1.0),
                            egui::Stroke::new(2.5, p.primary),
                        );
                    }
                    let badge_center = cover.right_top() + vec2(-18.0, 18.0);
                    let badge_bg = if is_sel {
                        p.primary
                    } else {
                        Color32::from_black_alpha(150)
                    };
                    ui.painter().circle_filled(badge_center, 11.5, badge_bg);
                    ui.painter().circle_stroke(
                        badge_center,
                        11.5,
                        egui::Stroke::new(
                            1.5,
                            if is_sel { p.on_primary } else { Color32::from_white_alpha(200) },
                        ),
                    );
                    if is_sel {
                        ui.painter().text(
                            badge_center,
                            Align2::CENTER_CENTER,
                            "✓",
                            font_bold(13.0),
                            p.on_primary,
                        );
                    }
                }
                let response = response
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(title);
                if library {
                    let is_sel_ctx = self.desktop.library_select_mode
                        && self.desktop.selected_library_mangas.contains(&key);
                    response.context_menu(|ui| {
                        options::context_menu_body(ui, 188.0, |ui| {
                            let (sel_icon, sel_label) = if is_sel_ctx {
                                (Icon::Close, tr("Seçimi kaldır", "Unselect"))
                            } else {
                                (Icon::Check, tr("Seç", "Select"))
                            };
                            if options::menu_item(ui, p, sel_icon, sel_label, false, true) {
                                if is_sel_ctx {
                                    ctx_unselect = Some(key);
                                } else {
                                    ctx_select = Some(key);
                                }
                                ui.close_menu();
                            }
                            if options::menu_item(ui, p, Icon::Folder, tr("Kategori değiştir", "Change category"), false, true) {
                                ctx_change_cat = Some(key);
                                ui.close_menu();
                            }
                            if options::menu_item(ui, p, Icon::Refresh, tr("Taşı", "Migrate"), false, true) {
                                ctx_migrate = Some(key);
                                ui.close_menu();
                            }
                            options::menu_divider(ui, p);
                            if options::menu_item(ui, p, Icon::Trash, tr("Kitaplıktan kaldır", "Remove from library"), true, true) {
                                ctx_remove = Some(key);
                                ui.close_menu();
                            }
                        });
                    });
                }
                if response.clicked() {
                    if library && self.desktop.library_select_mode {
                        if !self.desktop.selected_library_mangas.remove(&key) {
                            self.desktop.selected_library_mangas.insert(key);
                        }
                    } else {
                        open = Some(key)
                    }
                }
            }
        }
        if let Some(idx) = ctx_select {
            self.desktop.library_select_mode = true;
            self.desktop.selected_library_mangas.insert(idx);
        }
        if let Some(idx) = ctx_unselect {
            self.desktop.selected_library_mangas.remove(&idx);
        }
        if let Some(idx) = ctx_change_cat {
            self.open_category_picker(ctx, idx);
        }
        if let Some(idx) = ctx_migrate {
            self.open_migrate_modal(ctx, vec![idx]);
        }
        if let Some(idx) = ctx_remove {
            if let Some(name) = self.mangas.get(idx).map(|m| m.name.clone()) {
                self.desktop.categories.remove_manga(&name);
            }
            self.remove_from_library(idx);
        }
        open
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn find_shortcut_focuses_search_even_if_modifier_released_in_same_frame() {
        let ctx = Context::default();
        ui_theme::install_fonts(&ctx);
        let p = palette(&AppSettings {
            desktop: true,
            ..AppSettings::default()
        });
        let mut query = String::new();
        let mut frame = |events| {
            let _ = ctx.run(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        heading(ui, &p, "Library", &mut query, "Filter");
                    });
                },
            );
        };
        frame(vec![]);
        frame(vec![egui::Event::Key {
            key: egui::Key::F,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND | egui::Modifiers::CTRL,
        }]);
        frame(vec![egui::Event::Text("sample".into())]);
        assert_eq!(query, "sample");
    }

    #[test]
    fn grids_fit_without_horizontal_overflow() {
        for width in [135., 376., 816., 1300., 2400.] {
            for compact in [false, true] {
                let (n, w, gap) = grid_size(width, compact);
                assert!(n >= 1 && w > 0.);
                assert!((n as f32 * (w + gap) - gap - width).abs() < 0.01);
            }
            if width > 800. {
                assert!(grid_size(width, true).0 > grid_size(width, false).0)
            }
        }
    }
}

pub(super) fn resolve_web_url(base_url: Option<&str>, target: Option<&str>) -> Option<String> {
    let raw = target.map(str::trim).filter(|u| !u.is_empty());
    if let Some(u) = raw {
        if u.starts_with("http://") || u.starts_with("https://") {
            return Some(u.to_string());
        }
        if let Some(base) = base_url.map(str::trim).filter(|b| !b.is_empty()) {
            let b = base.trim_end_matches('/');
            if u.starts_with('/') {
                return Some(format!("{b}{u}"));
            }
            return Some(format!("{b}/{u}"));
        }
    }
    base_url
        .map(str::trim)
        .filter(|b| b.starts_with("http://") || b.starts_with("https://"))
        .map(str::to_string)
}

pub(super) fn open_source_in_browser(url: &str) {
    #[cfg(target_os = "linux")]
    {
        let _ = std::process::Command::new("xdg-open")
            .arg(url)
            .env_remove("LD_LIBRARY_PATH")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(url).spawn();
    }
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .spawn();
    }
}

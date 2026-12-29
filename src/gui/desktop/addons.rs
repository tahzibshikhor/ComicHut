//! Desktop extension browser. One selection, one set of actions and two presentations.
use super::*;
use crate::extensions::ContentWarning;
use egui::{pos2, Pos2, Stroke, UiBuilder};

pub(super) mod filters;
mod flags;

const GAP: f32 = 14.;

fn columns(width: f32, grid: bool) -> usize {
    if grid {
        ((width + GAP) / (282. + GAP)).floor().max(1.) as usize
    } else {
        1
    }
}

fn surface(ui: &Ui, p: &Palette, r: Rect, grid: bool) {
    let hover = ui.rect_contains_pointer(r);
    let pen = ui.painter();
    if grid {
        pen.rect_filled(
            r,
            10.,
            if hover {
                p.surface_high
            } else {
                p.surface_container
            },
        );
        pen.rect_stroke(
            r,
            10.,
            Stroke::new(1., if hover { p.outline } else { p.outline_variant }),
        );
    } else {
        if hover {
            pen.rect_filled(r.shrink2(vec2(0., 3.)), 7., p.surface_high);
        }
        pen.line_segment(
            [r.left_bottom(), r.right_bottom()],
            Stroke::new(1., Palette::alpha(p.outline_variant, 160)),
        );
    }
}

fn rating(ui: &Ui, p: &Palette, at: Pos2, warning: Option<ContentWarning>) {
    let pen = ui.painter();
    let (color, label) = match warning {
        Some(ContentWarning::Nsfw) => (
            if p.is_dark {
                Color32::from_rgb(255, 138, 151)
            } else {
                Color32::from_rgb(178, 29, 59)
            },
            "NSFW",
        ),
        Some(ContentWarning::Mixed) => (
            if p.is_dark {
                Color32::from_rgb(232, 187, 123)
            } else {
                Color32::from_rgb(142, 83, 15)
            },
            tr("Karışık", "Mixed"),
        ),
        Some(ContentWarning::Safe) => (p.on_surface_variant, tr("Güvenli", "Safe")),
        None => (p.on_surface_variant, tr("Bilinmiyor", "Unknown")),
    };
    let center = at + vec2(10., 0.);
    match warning {
        Some(ContentWarning::Nsfw) => {
            let r = Rect::from_center_size(at + vec2(38., 0.), vec2(84., 26.));
            pen.rect_filled(r, 5., Palette::mix(p.surface, color, 0.14));
            pen.add(egui::Shape::convex_polygon(
                vec![
                    center + vec2(0., -8.),
                    center + vec2(8., 7.),
                    center + vec2(-8., 7.),
                ],
                color,
                Stroke::NONE,
            ));
            pen.text(
                center + vec2(0., 1.5),
                Align2::CENTER_CENTER,
                "!",
                font_bold(11.),
                p.surface,
            );
        }
        Some(ContentWarning::Mixed) => {
            pen.circle_stroke(center, 6.6, Stroke::new(1.6, color));
            pen.with_clip_rect(Rect::from_min_max(
                center - vec2(7., 7.),
                center + vec2(0., 7.),
            ))
            .circle_filled(center, 6.5, color);
        }
        Some(ContentWarning::Safe) => paint_icon(
            pen,
            Rect::from_center_size(center, vec2(17., 17.)),
            Icon::Check,
            color,
            1.9,
        ),
        None => paint_icon(
            pen,
            Rect::from_center_size(center, vec2(16., 16.)),
            Icon::Info,
            color,
            1.6,
        ),
    }

    pen.text(
        at + vec2(24., 0.),
        Align2::LEFT_CENTER,
        label,
        if warning == Some(ContentWarning::Nsfw) {
            font_medium(12.)
        } else {
            font_regular(13.)
        },
        color,
    );
}

impl ReaderApp {
    pub(in crate::gui) fn extension_view_switch(&mut self, ui: &mut Ui, p: &Palette) {
        let labels = ui.available_width() > 600.;
        let w = if labels { 87. } else { 39. };
        let (bar, resp) = ui.allocate_exact_size(vec2(w * 2. + 6., 38.), Sense::hover());
        let pen = ui.painter();
        pen.rect_filled(bar, 8., p.surface_high);
        for (grid, label) in [(false, tr("Liste", "List")), (true, tr("Izgara", "Grid"))] {
            let r = Rect::from_min_size(
                bar.min + vec2(if grid { w + 3. } else { 3. }, 3.),
                vec2(w, 32.),
            );
            let button = ui
                .interact(r, resp.id.with(grid), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(label);
            if button.clicked() && self.settings.extension_grid != grid {
                self.settings.extension_grid = grid;
                self.settings.save();
                self.desktop.pane_changed_at = ui.input(|i| i.time);
            }
            let active = grid == self.settings.extension_grid;
            let ink = if active {
                p.primary
            } else {
                p.on_surface_variant
            };
            if active || button.hovered() {
                pen.rect_filled(
                    r,
                    5.,
                    if active {
                        p.primary_container
                    } else {
                        p.surface_highest
                    },
                );
            }
            let c = r.left_center() + vec2(20., 0.);
            if grid {
                for x in [-4.5, 4.5] {
                    for y in [-4.5, 4.5] {
                        pen.rect_filled(
                            Rect::from_center_size(c + vec2(x, y), vec2(7., 7.)),
                            1.3,
                            ink,
                        );
                    }
                }
            } else {
                for y in [-5., 0., 5.] {
                    pen.circle_filled(c + vec2(-7., y), 1.35, ink);
                    pen.line_segment([c + vec2(-3., y), c + vec2(8., y)], Stroke::new(1.65, ink));
                }
            }
            if labels {
                pen.text(
                    c + vec2(15., 0.),
                    Align2::LEFT_CENTER,
                    label,
                    font_medium(13.),
                    ink,
                );
            }
        }
    }

    pub(in crate::gui) fn desktop_packages(
        &mut self,
        ui: &mut Ui,
        ctx: &Context,
        p: &Palette,
        entries: &[CatalogRow],
        selected: &[String],
        installed: bool,
    ) -> (Option<AvailableExtension>, Option<String>) {
        let grid = self.settings.extension_grid;
        let width = ui.available_width() - 10.;
        let cols = columns(width, grid);
        let cell_width = (width - GAP * (cols - 1) as f32) / cols as f32;
        let count = entries.len();
        let mut summary = if installed {
            crate::trf!("{count} yüklü", "{count} installed")
        } else {
            crate::trf!("{count} uzantı", "{count} extensions")
        };
        if !self.repo_loading.is_empty() {
            summary.push_str(tr("  ·  Yenileniyor…", "  ·  Refreshing…"));
        }
        let (header, _) = ui.allocate_exact_size(vec2(width, 29.), Sense::hover());
        let pen = ui.painter();
        pen.text(
            header.left_center() + vec2(if grid { 0. } else { 13. }, 0.),
            Align2::LEFT_CENTER,
            summary,
            font_regular(13.),
            p.on_surface_variant,
        );
        if !grid && count > 0 {
            if width >= 880. {
                pen.text(
                    header.right_center() - vec2(552., 0.),
                    Align2::LEFT_CENTER,
                    tr("Depo", "Repository"),
                    font_regular(13.),
                    p.on_surface_variant,
                );
            }
            pen.text(
                header.right_center() - vec2(if width < 640. { 232. } else { 392. }, 0.),
                Align2::CENTER_CENTER,
                crate::i18n::t("Dil"),
                font_regular(13.),
                p.on_surface_variant,
            );
            if width >= 640. {
                pen.text(
                    header.right_center() - vec2(322., 0.),
                    Align2::LEFT_CENTER,
                    crate::i18n::t("İçerik"),
                    font_regular(13.),
                    p.on_surface_variant,
                );
            }
            pen.line_segment(
                [header.left_bottom(), header.right_bottom()],
                Stroke::new(1., p.outline_variant),
            );
        }
        if count == 0 {
            let (title, hint) = if !self.repo_loading.is_empty() {
                (tr("Yükleniyor…", "Loading extensions…"), "")
            } else if installed && self.installed.is_empty() {
                (
                    tr("Yüklü uzantı yok", "No extensions installed"),
                    tr(
                        "Katalogdan bir uzantı yükleyin.",
                        "Choose an extension from Catalog.",
                    ),
                )
            } else if self.repos.is_empty() && !installed {
                (
                    tr("Depo yok", "No repositories"),
                    tr(
                        "Depolar sekmesinden bir depo ekleyin.",
                        "Add a repository in Repositories.",
                    ),
                )
            } else {
                (
                    crate::i18n::t("Sonuç bulunamadı"),
                    tr(
                        "Aramayı veya filtreleri değiştirin.",
                        "Try a different search or filter.",
                    ),
                )
            };
            self.empty_state(ui, p, Icon::Extension, title, hint);
            return (None, None);
        }
        if grid {
            ui.add_space(6.);
        }
        let atlas = self
            .desktop
            .flags
            .get_or_insert_with(|| flags::atlas(ctx))
            .clone();
        let height = if grid {
            168.
        } else if width < 590. {
            98.
        } else {
            84.
        };
        ui.spacing_mut().item_spacing.y = if grid { GAP } else { 0. };
        let mut scroll = ScrollArea::vertical().id_salt(("desktop_packages", installed, grid));
        if self.desktop.reset_packages {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        let res = scroll
            .auto_shrink([false, false])
            .show_rows(ui, height, count.div_ceil(cols), |ui, range| {
                let mut install = None;
                let mut uninstall = None;
                for row in range {
                    let (area, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
                    for (col, item) in entries[row * cols..((row + 1) * cols).min(count)]
                        .iter()
                        .enumerate()
                    {
                        let r = Rect::from_min_size(
                            area.min + vec2(col as f32 * (cell_width + GAP), 0.),
                            vec2(cell_width, height),
                        );
                        let (add, remove) = self.package_cell(ui, p, r, item, selected, &atlas);
                        install = install.or(add);
                        uninstall = uninstall.or(remove);
                    }
                }
                (install, uninstall)
            })
            .inner;
        self.pin_picker_modal(ctx, p);
        res
    }

    fn package_cell(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        r: Rect,
        item: &CatalogRow,
        selected: &[String],
        atlas: &egui::TextureHandle,
    ) -> (Option<AvailableExtension>, Option<String>) {
        let grid = self.settings.extension_grid;
        surface(ui, p, r, grid);
        let texture =
            self.extension_icon_texture(ui.ctx(), &item.pkg_name, item.icon_url.as_deref());
        let ext = item.package(&self.repos, &self.catalogs);
        let repo = item
            .source
            .map(|(i, _)| self.repos[i].name.as_str())
            .unwrap_or(tr("Yerel", "Local"));
        let compact = !grid && r.width() < 640.;
        let top = if grid { r.top() + 42. } else { r.center().y };
        let logo = Rect::from_center_size(pos2(r.left() + 41., top), vec2(49., 49.));
        if let Some(tex) = texture {
            egui::Image::new(&tex).rounding(9.).paint_at(ui, logo);
        } else {
            ui_theme::paint_extension_icon(ui, p, logo, None, 9.);
        }
        let name_x = r.left() + 79.;
        let lang_x = r.right()
            - if grid {
                38.
            } else if compact {
                232.
            } else {
                392.
            };
        let name_width = if !grid && r.width() >= 880. {
            r.right() - 568. - name_x
        } else {
            lang_x - name_x - 40.
        };
        let installed = self.desktop.extensions_page == Some(ExtensionsPage::Installed);
        let (version, code) = match &item.installed {
            Some((code, version)) if installed => (version, *code),
            _ => (&item.version_name, item.version_code),
        };
        let mut meta = match self.desktop.packages().order {
            PackageOrder::Sources => ext
                .map(|e| crate::trf!("Toplam {} kaynak", "{} sources total", e.sources.len()))
                .unwrap_or_else(|| "—".into()),
            PackageOrder::InstalledAt => self
                .installed
                .iter()
                .find(|i| i.pkg_name == item.pkg_name && i.installed_at != 0)
                .map(|i| format_ago(now_ms(), i.installed_at))
                .unwrap_or_else(|| "—".into()),
            PackageOrder::Package => item.pkg_name.clone(),
            PackageOrder::Version => format!("{code}   ·   v{version}"),
            _ => format!("v{version}"),
        };
        if !grid && r.width() < 880. {
            meta.push_str("   ·   ");
            meta.push_str(repo);
        }
        let baseline = if compact { top - 13. } else { top };
        clipped(
            ui,
            pos2(name_x, baseline - 11.),
            name_width,
            &item.name,
            font_medium(15.),
            p.on_surface,
        );
        clipped(
            ui,
            pos2(name_x, baseline + 12.),
            name_width,
            &meta,
            font_regular(13.),
            p.on_surface_variant,
        );
        flags::language(
            ui,
            p,
            atlas,
            pos2(lang_x, top),
            ext,
            selected,
            &item.pkg_name,
        );
        if grid {
            clipped(
                ui,
                r.min + vec2(17., 85.),
                r.width() - 34.,
                repo,
                font_regular(13.),
                p.on_surface_variant,
            );
            ui.painter().line_segment(
                [r.min + vec2(15., 105.), r.right_top() + vec2(-15., 105.)],
                Stroke::new(1., p.outline_variant),
            );
        } else if r.width() >= 880. {
            clipped(
                ui,
                r.right_center() - vec2(552., 0.),
                121.,
                repo,
                font_regular(14.),
                p.on_surface_variant,
            );
        }
        let action_y = if grid { r.bottom() - 31. } else { top };
        let content = if grid {
            pos2(r.left() + 16., action_y)
        } else if compact {
            pos2(name_x, top + 26.)
        } else {
            pos2(r.right() - 328., top)
        };
        rating(ui, p, content, ext.map(|e| e.content_warning));
        let mut actions = ui.new_child(
            UiBuilder::new()
                .id_salt(&item.pkg_name)
                .max_rect(Rect::from_center_size(
                    pos2(r.right() - 120., action_y),
                    vec2(226., 42.),
                ))
                .layout(Layout::right_to_left(Align::Center)),
        );
        let busy = self.installing.contains(&item.pkg_name);
        let updated = matches!(item.state(), InstallState::Local | InstallState::Current);
        let mut open_ext_settings = false;
        let mut toggle_ext_pin = false;
        if item.installed.is_some() {
            if icon_button(&mut actions, p, Icon::Trash, crate::i18n::t("Kaldır")).clicked() {
                return (None, Some(item.pkg_name.clone()));
            }
            if icon_button(
                &mut actions,
                p,
                Icon::Settings,
                tr("Uzantı ayarları", "Extension settings"),
            )
            .clicked()
            {
                open_ext_settings = true;
            }
            let (pin_cnt, total_cnt) = self.extension_source_pin_counts(&item.pkg_name);
            let pinned = pin_cnt > 0
                || (total_cnt == 0 && self.settings.is_suwayomi_pinned(&item.pkg_name));
            let (pr, presp) = actions.allocate_exact_size(vec2(34., 34.), Sense::click());
            let p_bg = if pinned {
                p.primary_container
            } else if presp.hovered() {
                p.surface_highest
            } else {
                Color32::TRANSPARENT
            };
            if p_bg != Color32::TRANSPARENT {
                actions.painter().rect_filled(pr, 8., p_bg);
            }
            let star_color = if pinned {
                Color32::from_rgb(255, 204, 77)
            } else if presp.hovered() {
                p.on_surface
            } else {
                p.on_surface_variant
            };
            actions.painter().text(
                pr.center(),
                Align2::CENTER_CENTER,
                if pinned { "★" } else { "☆" },
                font_bold(16.),
                star_color,
            );
            let tip = if total_cnt > 1 {
                if pin_cnt > 0 {
                    format!(
                        "{pin_cnt}/{total_cnt} {} — {}",
                        tr("kaynak sabitli", "sources pinned"),
                        tr("dilleri seçmek için tıkla", "click to configure languages")
                    )
                } else {
                    format!(
                        "{} ({total_cnt} {})",
                        tr("Kenar çubuğuna sabitle", "Pin to sidebar — choose languages"),
                        tr("kaynak", "sources")
                    )
                }
            } else if pinned {
                tr("Kenar çubuğundan kaldır", "Unpin from sidebar").to_string()
            } else {
                tr("Kenar çubuğuna sabitle", "Pin to sidebar").to_string()
            };
            if presp
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(tip)
                .clicked()
            {
                toggle_ext_pin = true;
            }
        }
        if updated {
            let label = crate::i18n::t("Yüklü");
            let right = actions.available_rect_before_wrap().right_center() - vec2(2., 0.);
            let bounds = actions.painter().text(
                right,
                Align2::RIGHT_CENTER,
                label,
                font_medium(13.),
                p.primary,
            );
            paint_icon(
                actions.painter(),
                Rect::from_center_size(bounds.left_center() - vec2(13., 0.), vec2(16., 16.)),
                Icon::Check,
                p.primary,
                1.8,
            );
        } else {
            let label = if busy {
                "…"
            } else if item.installed.is_some() {
                crate::i18n::t("Güncelle")
            } else {
                crate::i18n::t("Yükle")
            };
            let btn = m3_button(
                &mut actions,
                p,
                ButtonKind::Tonal,
                label,
                if item.installed.is_none() && !busy {
                    Some(Icon::Plus)
                } else {
                    None
                },
                !busy,
            );
            if btn
                .on_hover_text(format!("{} v{}", item.name, item.version_name))
                .clicked()
            {
                return (ext.cloned(), None);
            }
        }
        if toggle_ext_pin {
            let pkg_sources: Vec<String> = self
                .online_sources
                .iter()
                .filter_map(|src| match &src.kind {
                    OnlineSourceKind::Apk { pkg, .. } if pkg == &item.pkg_name => Some(src.id.clone()),
                    _ => None,
                })
                .collect();
            if pkg_sources.len() > 1 {
                self.desktop.pin_picker_pkg = Some(item.pkg_name.clone());
            } else if let Some(only_id) = pkg_sources.first() {
                let was_pinned = self.settings.is_suwayomi_pinned(only_id)
                    || self.settings.is_suwayomi_pinned(&item.pkg_name);
                // Clean up any legacy pkg-level pin first
                self.settings
                    .suwayomi_pinned
                    .retain(|x| !x.eq_ignore_ascii_case(&item.pkg_name) && !x.eq_ignore_ascii_case(only_id));
                if !was_pinned {
                    self.settings.suwayomi_pinned.push(only_id.clone());
                }
                self.settings.save();
                self.rebuild_online_sources();
            } else {
                self.settings.toggle_suwayomi_pin(&item.pkg_name);
                self.settings.save();
                self.rebuild_online_sources();
            }
        }
        if open_ext_settings {
            self.open_extension_settings(ui.ctx(), &item.pkg_name);
        }
        (None, None)
    }

    pub(in crate::gui) fn desktop_repositories(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        url: &mut String,
    ) -> (Option<String>, Option<String>) {
        let mut add = None;
        let mut remove = None;
        let grid = self.settings.extension_grid;
        ui.add_space(6.);
        let repos = if self.repos.is_empty() {
            Vec::new()
        } else {
            self.filtered_repos(ui, p)
        };
        if self.repos.is_empty() || self.desktop.adding_repo {
            ui.add_space(6.);
            ui.horizontal(|ui| {
                let w = ui.available_width() - 193.;
                rounded_input(
                    ui,
                    p,
                    url,
                    crate::i18n::t("Depo URL'si (index.json / index.pb)"),
                    w,
                );
                if m3_button(
                    ui,
                    p,
                    ButtonKind::Tonal,
                    crate::i18n::t("Depo ekle"),
                    Some(Icon::Plus),
                    !url.trim().is_empty(),
                )
                .clicked()
                {
                    add = Some(url.trim().to_owned());
                }
            });
            ui.add_space(16.);
        }
        if self.repos.is_empty() {
            self.empty_state(
                ui,
                p,
                Icon::Cloud,
                tr("Depo yok", "No repositories"),
                tr(
                    "Yukarıya bir depo URL’si girin.",
                    "Enter a repository URL above to load its extensions.",
                ),
            );
        } else {
            if repos.is_empty() {
                self.empty_state(
                    ui,
                    p,
                    Icon::Cloud,
                    crate::i18n::t("Sonuç bulunamadı"),
                    tr(
                        "Aramayı veya filtreleri değiştirin.",
                        "Try a different search or filter.",
                    ),
                );
                return (add, remove);
            }
            ui.add_space(8.);
            let w = ui.available_width() - 10.;
            let cols = columns(w, grid);
            let cell = (w - GAP * (cols - 1) as f32) / cols as f32;
            let h = if grid { 156. } else { 99. };
            ui.spacing_mut().item_spacing.y = if grid { GAP } else { 0. };
            ScrollArea::vertical()
                .id_salt(("stores", grid))
                .show(ui, |ui| {
                    for chunk in repos.chunks(cols) {
                        let (area, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
                        for (col, &i) in chunk.iter().enumerate() {
                            let repo = &self.repos[i];
                            let r = Rect::from_min_size(
                                area.min + vec2(col as f32 * (cell + GAP), 0.),
                                vec2(cell, h),
                            );
                            surface(ui, p, r, grid);
                            let icon = Rect::from_center_size(
                                r.min + vec2(39., if grid { 38. } else { 49. }),
                                vec2(46., 46.),
                            );
                            ui.painter().rect_filled(icon, 9., p.primary_container);
                            paint_icon(ui.painter(), icon.shrink(10.), Icon::Cloud, p.primary, 1.8);
                            let title = r.min + vec2(77., if grid { 38. } else { 26. });
                            let line = if grid {
                                r.min + vec2(17., 83.)
                            } else {
                                title + vec2(0., 24.)
                            };
                            clipped(
                                ui,
                                title,
                                cell - 142.,
                                &repo.name,
                                font_medium(16.),
                                p.on_surface,
                            );
                            clipped(
                                ui,
                                line,
                                cell - if grid { 34. } else { 150. },
                                &repo.index_url,
                                font_regular(13.),
                                p.on_surface_variant,
                            );
                            let error = self.repo_errors.get(&repo.index_url);
                            let status = if let Some(msg) = error {
                                msg.clone()
                            } else if self.repo_loading.contains(&repo.index_url) {
                                tr("Yenileniyor…", "Refreshing…").into()
                            } else if let Some(items) = self.catalogs.get(&repo.index_url) {
                                crate::trf!("{} uzantı", "{} extensions", items.len())
                            } else {
                                tr("Yüklenmedi", "Not loaded").into()
                            };
                            clipped(
                                ui,
                                line + vec2(0., if grid { 42. } else { 23. }),
                                cell - if grid { 34. } else { 150. },
                                &status,
                                font_regular(13.),
                                if error.is_some() { p.error } else { p.primary },
                            );
                            let right = r.right_top() + vec2(-35., if grid { 38. } else { 49. });
                            let mut actions = ui.new_child(
                                UiBuilder::new()
                                    .id_salt(&repo.index_url)
                                    .max_rect(Rect::from_center_size(right, vec2(40., 40.)))
                                    .layout(Layout::left_to_right(Align::Center)),
                            );
                            if icon_button(
                                &mut actions,
                                p,
                                Icon::Trash,
                                crate::i18n::t("Depoyu kaldır"),
                            )
                            .clicked()
                            {
                                remove = Some(repo.index_url.clone())
                            }
                        }
                    }
                });
        }
        (add, remove)
    }
}

impl ReaderApp {
    pub(in crate::gui) fn kotatsu_sources_screen(&mut self, ui: &mut Ui, ctx: &Context) {
        let p = self.pal();
        if self.kotatsu_sources.is_empty()
            && !self.kotatsu_listing
            && self.kotatsu_error.is_none()
        {
            self.refresh_kotatsu_sources(ctx);
        }

        let mut do_refresh = false;
        let back = screen_top_bar(
            ui,
            &p,
            tr("Kotatsu Kaynakları", "Kotatsu Sources"),
            !p.desktop,
            |ui| {
                if icon_button(ui, &p, Icon::Refresh, tr("Kaynakları yenile", "Refresh sources"))
                    .clicked()
                {
                    do_refresh = true;
                }
            },
        );
        if back {
            self.more_page = MorePage::Root;
            return;
        }
        if do_refresh {
            self.kotatsu_sources.clear();
            self.kotatsu_error = None;
            self.refresh_kotatsu_sources(ctx);
        }

        let languages = self.settings.reading_languages();
        let mut toggle_pin: Option<String> = None;
        let mut explore_idx: Option<usize> = None;
        let mut open_settings: Option<(String, String)> = None;

        // Build filtered list of (online_source_idx, parser_name, title, lang, content_type, nsfw, pinned)
        let query = self.desktop.kotatsu_sources_query.trim().to_ascii_lowercase();
        let pinned_only = self.desktop.kotatsu_sources_pinned_only;
        let all_langs = self.desktop.kotatsu_sources_all_langs;
        let show_nsfw = self.settings.kotatsu_show_nsfw;

        let mut total_kotatsu = 0usize;
        let mut pinned_count = 0usize;
        let mut rows: Vec<(usize, String, String, String, String, bool, bool)> = Vec::new();

        for (i, src) in self.online_sources.iter().enumerate() {
            let OnlineSourceKind::Kotatsu { parser_name } = &src.kind else {
                continue;
            };
            if src.nsfw && !show_nsfw {
                continue;
            }
            total_kotatsu += 1;
            let is_pinned = self.settings.is_kotatsu_pinned(parser_name);
            if is_pinned {
                pinned_count += 1;
            }
            if pinned_only && !is_pinned {
                continue;
            }
            if !all_langs && !pinned_only && !language_matches(&languages, &src.lang) {
                continue;
            }
            if !query.is_empty()
                && !src.name.to_ascii_lowercase().contains(&query)
                && !parser_name.to_ascii_lowercase().contains(&query)
                && !src.lang.to_ascii_lowercase().contains(&query)
            {
                continue;
            }
            rows.push((
                i,
                parser_name.clone(),
                display_source_name(&src.name),
                src.lang.clone(),
                src.version.clone(),
                src.nsfw,
                is_pinned,
            ));
        }

        // Sort pinned first, then alphabetical by display name
        rows.sort_by(|a, b| {
            b.6.cmp(&a.6)
                .then_with(|| a.2.to_ascii_lowercase().cmp(&b.2.to_ascii_lowercase()))
        });

        let pad_x = if p.desktop { 24. } else { 14. };
        egui::Frame::none()
            .inner_margin(egui::Margin::symmetric(pad_x, 10.))
            .show(ui, |ui| {
                // Search & filter bar
                ui.horizontal_wrapped(|ui| {
                    let search_w = (ui.available_width() * 0.42).clamp(180., 360.);
                    ui_theme::search_field(
                        ui,
                        &p,
                        &mut self.desktop.kotatsu_sources_query,
                        tr("Kotatsu kaynaklarında ara...", "Search Kotatsu sources..."),
                        search_w,
                    );
                    ui.add_space(8.);

                    let all_btn = m3_button(
                        ui,
                        &p,
                        if !self.desktop.kotatsu_sources_pinned_only {
                            ButtonKind::Filled
                        } else {
                            ButtonKind::Tonal
                        },
                        &format!("{} ({})", tr("Tümü", "All"), total_kotatsu),
                        None,
                        true,
                    );
                    if all_btn.clicked() {
                        self.desktop.kotatsu_sources_pinned_only = false;
                    }

                    let pin_btn = m3_button(
                        ui,
                        &p,
                        if self.desktop.kotatsu_sources_pinned_only {
                            ButtonKind::Filled
                        } else {
                            ButtonKind::Tonal
                        },
                        &format!("★ {} ({})", tr("Sabitli", "Pinned"), pinned_count),
                        None,
                        true,
                    );
                    if pin_btn.clicked() {
                        self.desktop.kotatsu_sources_pinned_only = true;
                    }

                    let lang_btn = m3_button(
                        ui,
                        &p,
                        if self.desktop.kotatsu_sources_all_langs {
                            ButtonKind::Filled
                        } else {
                            ButtonKind::Tonal
                        },
                        if self.desktop.kotatsu_sources_all_langs {
                            tr("Tüm Diller", "All Languages")
                        } else {
                            tr("Okuma Dilleri", "Reading Languages")
                        },
                        None,
                        true,
                    );
                    if lang_btn.clicked() {
                        self.desktop.kotatsu_sources_all_langs = !self.desktop.kotatsu_sources_all_langs;
                    }
                });

                ui.add_space(8.);
                ui.horizontal(|ui| {
                    let info = if self.kotatsu_listing {
                        tr("Kotatsu-Redo kaynakları yükleniyor…", "Loading Kotatsu-Redo sources…").to_string()
                    } else {
                        format!(
                            "{} {}  ·  {} {}",
                            rows.len(),
                            tr("kaynak gösteriliyor", "sources shown"),
                            pinned_count,
                            tr("sabitli", "pinned"),
                        )
                    };
                    text(ui, &info, 13., p.on_surface_variant);
                });
                ui.add_space(6.);
                divider(ui, &p);
                ui.add_space(6.);

                if let Some(err) = self.kotatsu_error.clone() {
                    self.empty_state(
                        ui,
                        &p,
                        Icon::Cloud,
                        tr("Kotatsu kaynakları yüklenemedi", "Could not load Kotatsu sources"),
                        &err,
                    );
                    return;
                }

                if self.kotatsu_listing && rows.is_empty() {
                    self.empty_state(
                        ui,
                        &p,
                        Icon::Cloud,
                        tr("Kotatsu kaynakları yükleniyor…", "Loading Kotatsu sources…"),
                        tr("Yerleşik 991 kaynak listesi hazırlanıyor.", "Preparing the 991 built-in sources."),
                    );
                    ctx.request_repaint_after(std::time::Duration::from_millis(120));
                    return;
                }

                if rows.is_empty() {
                    let hint = if pinned_only {
                        tr(
                            "Henüz sabitlenmiş Kotatsu kaynağı yok. 'Tümü' sekmesinden kaynak sabitleyin.",
                            "No pinned Kotatsu sources yet. Switch to 'All' and pin your favorite sources.",
                        )
                    } else {
                        tr(
                            "Eşleşen kaynak yok. Aramayı veya dil filtresini değiştirin.",
                            "No matching sources. Try changing your search or toggling 'All Languages'.",
                        )
                    };
                    self.empty_state(
                        ui,
                        &p,
                        Icon::Cloud,
                        tr("Sonuç bulunamadı", "No sources found"),
                        hint,
                    );
                    return;
                }

                let row_h = 68.0;
                let width = (ui.available_width() - 10.).max(260.);
                ui.spacing_mut().item_spacing.y = 4.;
                ScrollArea::vertical()
                    .id_salt(("kotatsu_sources_list", pinned_only, all_langs))
                    .auto_shrink([false, false])
                    .show_rows(ui, row_h, rows.len(), |ui, range| {
                        for row_i in range {
                            let (orig_idx, parser_name, title, lang, content_type, nsfw, is_pinned) =
                                &rows[row_i];
                            let (r, _) = ui.allocate_exact_size(vec2(width, row_h), Sense::hover());

                            // Action button rects on the right
                            let explore_w = 88.0;
                            let pin_w = 84.0;
                            let btn_h = 32.0;
                            let explore_rect = Rect::from_center_size(
                                pos2(r.right() - 12. - explore_w / 2., r.center().y),
                                vec2(explore_w, btn_h),
                            );
                            let pin_rect = Rect::from_center_size(
                                pos2(explore_rect.left() - 8. - pin_w / 2., r.center().y),
                                vec2(pin_w, btn_h),
                            );
                            let settings_rect = Rect::from_center_size(
                                pos2(pin_rect.left() - 8. - btn_h / 2., r.center().y),
                                vec2(btn_h, btn_h),
                            );
                            let body_rect = Rect::from_min_max(
                                r.min,
                                pos2((settings_rect.left() - 8.).max(r.left() + 1.), r.max.y),
                            );

                            let body_resp = ui.interact(
                                body_rect,
                                ui.id().with(("ks_body", *orig_idx)),
                                Sense::click(),
                            );
                            let settings_resp = ui.interact(
                                settings_rect,
                                ui.id().with(("ks_settings", *orig_idx)),
                                Sense::click(),
                            );
                            let pin_resp = ui.interact(
                                pin_rect,
                                ui.id().with(("ks_pin", *orig_idx)),
                                Sense::click(),
                            );
                            let explore_resp = ui.interact(
                                explore_rect,
                                ui.id().with(("ks_explore", *orig_idx)),
                                Sense::click(),
                            );

                            let hovered = body_resp.hovered()
                                || settings_resp.hovered()
                                || pin_resp.hovered()
                                || explore_resp.hovered();
                            let bg = if hovered {
                                p.surface_high
                            } else {
                                p.surface_container
                            };
                            ui.painter().rect_filled(r, 10., bg);
                            ui.painter().rect_stroke(
                                r.shrink(0.5),
                                10.,
                                Stroke::new(
                                    1.,
                                    if hovered {
                                        p.outline
                                    } else {
                                        Palette::alpha(p.outline_variant, 150)
                                    },
                                ),
                            );

                            // Language badge circle
                            let badge_center = pos2(r.left() + 34., r.center().y);
                            ui.painter().circle_filled(
                                badge_center,
                                20.,
                                if *is_pinned {
                                    p.primary_container
                                } else {
                                    p.surface_highest
                                },
                            );
                            let lang_code = language_badge(lang);
                            ui.painter().text(
                                badge_center,
                                Align2::CENTER_CENTER,
                                &lang_code,
                                if lang_code.chars().count() > 3 {
                                    font_bold(8.5)
                                } else {
                                    font_bold(11.)
                                },
                                if *is_pinned {
                                    p.primary
                                } else {
                                    p.on_surface_variant
                                },
                            );

                            // Title + subtitle
                            let text_x = r.left() + 66.;
                            let max_text_w = (settings_rect.left() - text_x - if *nsfw { 74. } else { 14. }).max(60.);
                            let title_shown = ui_theme::ellipsize(ctx, title, &font_medium(15.), max_text_w);
                            ui.painter().text(
                                pos2(text_x, r.center().y - 10.),
                                Align2::LEFT_CENTER,
                                title_shown,
                                font_medium(15.),
                                if body_resp.hovered() { p.primary } else { p.on_surface },
                            );
                            let sub = format!(
                                "{}  ·  {}  ·  Kotatsu-Redo",
                                language_display_name(lang),
                                content_type
                            );
                            let sub_shown = ui_theme::ellipsize(ctx, &sub, &font_regular(12.5), max_text_w);
                            ui.painter().text(
                                pos2(text_x, r.center().y + 11.),
                                Align2::LEFT_CENTER,
                                sub_shown,
                                font_regular(12.5),
                                p.on_surface_variant,
                            );

                            if *nsfw {
                                let _ = ui_theme::paint_badge(
                                    ui.painter(),
                                    ctx,
                                    pos2(settings_rect.left() - 64., r.center().y - 10.),
                                    "NSFW",
                                    p.error_container,
                                    p.on_error_container,
                                );
                            }

                            // Settings button
                            let set_bg = if settings_resp.hovered() {
                                p.surface_highest
                            } else {
                                p.surface_low
                            };
                            ui.painter().rect_filled(settings_rect, 8., set_bg);
                            ui.painter().rect_stroke(
                                settings_rect.shrink(0.5),
                                8.,
                                Stroke::new(1., Palette::alpha(p.outline_variant, 160)),
                            );
                            paint_icon(
                                ui.painter(),
                                Rect::from_center_size(settings_rect.center(), vec2(16., 16.)),
                                Icon::Settings,
                                if settings_resp.hovered() {
                                    p.on_surface
                                } else {
                                    p.on_surface_variant
                                },
                                1.6,
                            );

                            // Pin button
                            let pin_bg = if *is_pinned {
                                if pin_resp.hovered() {
                                    Palette::mix(p.primary_container, p.primary, 0.2)
                                } else {
                                    p.primary_container
                                }
                            } else if pin_resp.hovered() {
                                p.surface_highest
                            } else {
                                p.surface_low
                            };
                            let pin_fg = if *is_pinned {
                                p.primary
                            } else if pin_resp.hovered() {
                                p.on_surface
                            } else {
                                p.on_surface_variant
                            };
                            ui.painter().rect_filled(pin_rect, 8., pin_bg);
                            ui.painter().rect_stroke(
                                pin_rect.shrink(0.5),
                                8.,
                                Stroke::new(
                                    1.,
                                    if *is_pinned {
                                        Palette::alpha(p.primary, 120)
                                    } else {
                                        Palette::alpha(p.outline_variant, 160)
                                    },
                                ),
                            );
                            ui.painter().text(
                                pin_rect.center(),
                                Align2::CENTER_CENTER,
                                if *is_pinned {
                                    tr("★ Sabitli", "★ Pinned")
                                } else {
                                    tr("☆ Sabitle", "☆ Pin")
                                },
                                font_medium(12.5),
                                pin_fg,
                            );

                            // Explore button
                            let exp_bg = if explore_resp.hovered() {
                                p.primary
                            } else {
                                p.primary_container
                            };
                            let exp_fg = if explore_resp.hovered() {
                                p.on_primary
                            } else {
                                p.primary
                            };
                            ui.painter().rect_filled(explore_rect, 8., exp_bg);
                            ui.painter().text(
                                explore_rect.center(),
                                Align2::CENTER_CENTER,
                                tr("Keşfet", "Explore"),
                                font_medium(12.5),
                                exp_fg,
                            );

                            if settings_resp
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(tr("Kaynak ayarları", "Source settings"))
                                .clicked()
                            {
                                open_settings = Some((parser_name.clone(), title.clone()));
                            } else if pin_resp
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                toggle_pin = Some(parser_name.clone());
                            } else if explore_resp
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                                || body_resp
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .clicked()
                            {
                                explore_idx = Some(*orig_idx);
                            }
                        }
                    });
            });

        if let Some(pn) = toggle_pin {
            self.settings.toggle_kotatsu_pin(&pn);
            self.settings.save();
            self.rebuild_online_sources();
        }
        if let Some((pn, title)) = open_settings {
            self.open_kotatsu_source_settings(ctx, &pn, &title);
        }
        if let Some(idx) = explore_idx {
            self.navigate(ctx, Tab::Browse, MorePage::Root, Some(idx));
        }
    }
}

impl ReaderApp {
    pub(super) fn pin_picker_modal(&mut self, ctx: &Context, p: &Palette) {
        let Some(pkg_name) = self.desktop.pin_picker_pkg.clone() else {
            return;
        };
        let screen = ctx.screen_rect();
        let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));

        // Gather all sub-sources belonging to this extension package
        let sub_sources: Vec<(String, String, String, bool)> = self
            .online_sources
            .iter()
            .filter_map(|src| match &src.kind {
                OnlineSourceKind::Apk { pkg, .. } if pkg == &pkg_name => Some((
                    src.id.clone(),
                    display_source_name(&src.name),
                    src.lang.clone(),
                    self.is_source_pinned(src),
                )),
                _ => None,
            })
            .collect();

        let ext_title = self
            .installed
            .iter()
            .find(|e| e.pkg_name == pkg_name)
            .map(|e| e.name.clone())
            .unwrap_or_else(|| pkg_name.clone());

        let mut toggle_id: Option<String> = None;
        let mut pin_reading_langs = false;
        let mut pin_all = false;
        let mut unpin_all = false;

        egui::Area::new("ext_pin_picker_backdrop".into())
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (r, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter()
                    .rect_filled(r, 0., Color32::from_black_alpha(164));
                if resp.clicked() {
                    close = true;
                }
            });

        egui::Area::new("ext_pin_picker_dialog".into())
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_CENTER, vec2(0., 0.))
            .show(ctx, |ui| {
                let modal_w = (screen.width() * 0.42).clamp(380., 500.);
                egui::Frame::none()
                    .fill(p.surface_container)
                    .stroke(Stroke::new(1.0_f32, Palette::alpha(p.outline_variant, 190)))
                    .inner_margin(20.)
                    .rounding(16.)
                    .show(ui, |ui| {
                        ui.set_width(modal_w);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!(
                                    "{} — {}",
                                    tr("Sabitlenecek dilleri seç", "Pin sources"),
                                    ext_title
                                ))
                                .font(font_bold(18.))
                                .color(p.on_surface),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                close |= icon_button(ui, p, Icon::Close, tr("Kapat", "Close"))
                                    .clicked();
                            });
                        });
                        ui.add_space(6.);
                        text(
                            ui,
                            tr(
                                "Bu uzantı birden fazla dil içeriyor. Kenar çubuğunda görünecek kaynakları seçin.",
                                "This multi-language extension has multiple sources. Pick which ones appear in your sidebar.",
                            ),
                            12.5,
                            p.on_surface_variant,
                        );
                        ui.add_space(10.);

                        ui.horizontal_wrapped(|ui| {
                            if m3_button(
                                ui,
                                p,
                                ButtonKind::Tonal,
                                tr("Okuma dillerini sabitle", "Pin reading languages"),
                                None,
                                true,
                            )
                            .clicked()
                            {
                                pin_reading_langs = true;
                            }
                            if m3_button(
                                ui,
                                p,
                                ButtonKind::Tonal,
                                tr("Tümünü sabitle", "Pin all"),
                                None,
                                true,
                            )
                            .clicked()
                            {
                                pin_all = true;
                            }
                            if m3_button(
                                ui,
                                p,
                                ButtonKind::Tonal,
                                tr("Tümünü kaldır", "Unpin all"),
                                None,
                                true,
                            )
                            .clicked()
                            {
                                unpin_all = true;
                            }
                        });

                        ui.add_space(10.);
                        divider(ui, p);
                        ui.add_space(8.);

                        ScrollArea::vertical()
                            .id_salt(("ext_pin_picker_list", &pkg_name))
                            .max_height((screen.height() * 0.48).clamp(180., 380.))
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing.y = 5.;
                                for (src_id, disp_name, lang, is_pinned) in &sub_sources {
                                    let (r, resp) = ui.allocate_exact_size(
                                        vec2(ui.available_width(), 44.),
                                        Sense::click(),
                                    );
                                    let bg = if resp.hovered() {
                                        p.surface_highest
                                    } else if *is_pinned {
                                        p.surface_high
                                    } else {
                                        Palette::alpha(p.surface, 130)
                                    };
                                    ui.painter().rect_filled(r, 9., bg);
                                    if *is_pinned {
                                        ui.painter().rect_stroke(
                                            r.shrink(0.5),
                                            9.,
                                            Stroke::new(1.0_f32, Palette::alpha(p.primary, 110)),
                                        );
                                    }
                                    let badge_c = pos2(r.left() + 24., r.center().y);
                                    ui.painter().circle_filled(
                                        badge_c,
                                        15.,
                                        if *is_pinned {
                                            p.primary_container
                                        } else {
                                            p.surface_highest
                                        },
                                    );
                                    let code = language_badge(lang);
                                    ui.painter().text(
                                        badge_c,
                                        Align2::CENTER_CENTER,
                                        &code,
                                        if code.chars().count() > 3 {
                                            font_bold(8.)
                                        } else {
                                            font_bold(10.)
                                        },
                                        if *is_pinned {
                                            p.primary
                                        } else {
                                            p.on_surface_variant
                                        },
                                    );
                                    let label = format!("{}  ·  {}", disp_name, language_display_name(lang));
                                    let max_w = (r.width() - 104.).max(60.);
                                    let shown = ui_theme::ellipsize(ctx, &label, &font_medium(14.), max_w);
                                    ui.painter().text(
                                        pos2(r.left() + 48., r.center().y),
                                        Align2::LEFT_CENTER,
                                        shown,
                                        font_medium(14.),
                                        p.on_surface,
                                    );
                                    ui.painter().text(
                                        pos2(r.right() - 16., r.center().y),
                                        Align2::RIGHT_CENTER,
                                        if *is_pinned { "★" } else { "☆" },
                                        font_bold(16.),
                                        if *is_pinned {
                                            Color32::from_rgb(255, 204, 77)
                                        } else {
                                            p.on_surface_variant
                                        },
                                    );
                                    if resp
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        toggle_id = Some(src_id.clone());
                                    }
                                }
                            });

                        ui.add_space(10.);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if m3_button(
                                ui,
                                p,
                                ButtonKind::Filled,
                                tr("Tamam", "Done"),
                                None,
                                true,
                            )
                            .clicked()
                            {
                                close = true;
                            }
                        });
                    });
            });

        let mut changed = false;
        let all_ids: Vec<String> = sub_sources.iter().map(|(id, _, _, _)| id.clone()).collect();
        if pin_reading_langs {
            let langs = self.settings.reading_languages();
            self.settings.suwayomi_pinned.retain(|x| {
                !x.eq_ignore_ascii_case(&pkg_name)
                    && !all_ids.iter().any(|id| id.eq_ignore_ascii_case(x))
            });
            for (id, _, lang, _) in &sub_sources {
                if language_matches(&langs, lang) {
                    self.settings.suwayomi_pinned.push(id.clone());
                }
            }
            changed = true;
        } else if pin_all {
            self.settings.suwayomi_pinned.retain(|x| {
                !x.eq_ignore_ascii_case(&pkg_name)
                    && !all_ids.iter().any(|id| id.eq_ignore_ascii_case(x))
            });
            for id in &all_ids {
                self.settings.suwayomi_pinned.push(id.clone());
            }
            changed = true;
        } else if unpin_all {
            self.settings.suwayomi_pinned.retain(|x| {
                !x.eq_ignore_ascii_case(&pkg_name)
                    && !all_ids.iter().any(|id| id.eq_ignore_ascii_case(x))
            });
            changed = true;
        } else if let Some(tid) = toggle_id {
            // Migrate any legacy pkg-level pin into explicit currently-pinned sub-source IDs
            if self.settings.is_suwayomi_pinned(&pkg_name) {
                self.settings
                    .suwayomi_pinned
                    .retain(|x| !x.eq_ignore_ascii_case(&pkg_name));
                for (id, _, _, is_pinned) in &sub_sources {
                    if *is_pinned && !self.settings.is_suwayomi_pinned(id) {
                        self.settings.suwayomi_pinned.push(id.clone());
                    }
                }
            }
            self.settings.toggle_suwayomi_pin(&tid);
            changed = true;
        }

        if changed {
            self.settings.save();
            self.rebuild_online_sources();
        }
        if close {
            self.desktop.pin_picker_pkg = None;
        }
    }
}

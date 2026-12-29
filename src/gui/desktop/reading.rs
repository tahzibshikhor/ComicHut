use super::*;

fn paint_shadowed_text(
    painter: &egui::Painter,
    pos: egui::Pos2,
    align: Align2,
    text: impl ToString,
    font: egui::FontId,
    color: Color32,
) -> Rect {
    let s = text.to_string();
    painter.text(
        pos + vec2(0.0, 1.0),
        align,
        &s,
        font.clone(),
        Color32::from_black_alpha(185),
    );
    painter.text(pos, align, s, font, color)
}

fn bare_icon_button(ui: &mut Ui, icon: Icon, color: Color32, hover_color: Color32, tip: &str) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(34.0, 34.0), Sense::click());
    let c = if resp.hovered() { hover_color } else { color };
    let icon_rect = Rect::from_center_size(r.center(), vec2(20.0, 20.0));
    paint_icon(
        ui.painter(),
        icon_rect.translate(vec2(0.0, 1.0)),
        icon,
        Color32::from_black_alpha(180),
        2.1,
    );
    paint_icon(ui.painter(), icon_rect, icon, c, 2.0);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tip)
}

fn floating_island_frame(p: &Palette, alpha: u8) -> egui::Frame {
    egui::Frame::none()
        .fill(Palette::alpha(p.surface_container, alpha))
        .stroke(egui::Stroke::new(
            1.0,
            Palette::alpha(p.outline_variant, (alpha as f32 * 0.78) as u8),
        ))
        .rounding(egui::Rounding::same(22.0))
        .inner_margin(egui::Margin::symmetric(12.0, 6.0))
}

impl ReaderApp {
    pub(in crate::gui) fn desktop_reader_overlays(&mut self, ctx: &Context, p: &Palette) {
        let screen = ctx.screen_rect();
        let hover = ctx.input(|i| i.pointer.hover_pos());
        let pointer_down = ctx.input(|i| i.pointer.any_down());

        let scrolling_now = ctx.input(|i| {
            i.raw_scroll_delta.length_sq() > 0.0 || i.smooth_scroll_delta.length_sq() > 0.0
        });
        let bottom_was_open = ctx.memory(|m| {
            m.data
                .get_temp::<bool>(egui::Id::new("reader_fs_bottom_open"))
                .unwrap_or(false)
        });
        let (want_top, want_bottom) = if self.reader_fullscreen {
            if scrolling_now {
                (false, false)
            } else {
                let near_top = !pointer_down && hover.is_some_and(|pos| pos.y <= screen.top() + 72.0);
                let near_bottom = if bottom_was_open {
                    hover.is_some_and(|pos| pos.y >= screen.bottom() - 120.0)
                } else {
                    !pointer_down && hover.is_some_and(|pos| pos.y >= screen.bottom() - 76.0)
                };
                (near_top, near_bottom)
            }
        } else {
            (true, true)
        };
        ctx.memory_mut(|m| {
            m.data
                .insert_temp(egui::Id::new("reader_fs_bottom_open"), want_bottom);
        });

        let anim_dur = if self.settings.reduce_motion { 0.0 } else { 0.22 };
        let top_raw = if self.reader_fullscreen {
            ctx.animate_bool_with_time(egui::Id::new("reader_top_slide"), want_top, anim_dur)
        } else {
            1.0
        };
        let bottom_raw = if self.reader_fullscreen {
            ctx.animate_bool_with_time(egui::Id::new("reader_bottom_slide"), want_bottom, anim_dur)
        } else {
            1.0
        };

        // Smooth cubic ease-out for slide animations
        let top_t = 1.0 - (1.0 - top_raw).powi(3);
        let bottom_t = 1.0 - (1.0 - bottom_raw).powi(3);

        let top_y = screen.top() - 56.0 + 70.0 * top_t; // slides from -56px to +14px
        let bottom_y = screen.bottom() + 56.0 - 112.0 * bottom_t; // slides from +56px to bottom - 56px

        let island_alpha = (228.0 * top_t.max(0.0)).round() as u8;
        let bottom_island_alpha = (228.0 * bottom_t.max(0.0)).round() as u8;

        let mut exit_back = false;
        let mut exit_to_chapters = false;
        let mut jump = 0i32;

        // Gather metadata once before painting overlays
        let (manga_name, chapter_name, reader_web_url) = self
            .selected_manga
            .and_then(|idx| self.mangas.get(idx))
            .map(|m| {
                let ch = self
                    .chapter()
                    .map(|c| c.name.clone())
                    .or_else(|| self.pending_history_open.as_ref().map(|(_, name, _)| name.clone()))
                    .unwrap_or_default();
                let source_base = m
                    .online_source
                    .as_deref()
                    .and_then(|sid| self.online_sources.iter().find(|s| s.id == sid))
                    .map(|s| s.base_url.as_str());
                let ch_url = self.chapter().and_then(|c| c.online_url.as_deref());
                let web = super::catalog::resolve_web_url(source_base, ch_url)
                    .or_else(|| super::catalog::resolve_web_url(source_base, m.online_url.as_deref()));
                (m.name.clone(), ch, web)
            })
            .unwrap_or_default();

        // ============================ TOP OVERLAYS ============================
        if top_raw > 0.01 {
            // 1. Top-Left: Back icon + Comic Name > Chapter Name (NO background)
            egui::Area::new(egui::Id::new("reader_float_top_left"))
                .order(egui::Order::Foreground)
                .fixed_pos(egui::pos2(screen.left() + 14.0, top_y))
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let back_tip = if self.desktop.reader_entered_directly {
                            tr("Önceki sayfaya dön", "Back to previous page")
                        } else {
                            tr("Bölümlere dön", "Back to chapters")
                        };
                        if bare_icon_button(
                            ui,
                            Icon::Back,
                            p.on_surface,
                            p.primary,
                            back_tip,
                        )
                        .clicked()
                        {
                            exit_back = true;
                        }
                        if !manga_name.is_empty() {
                            let total_max_w = ((screen.width() * 0.36) - 48.0).max(140.0);
                            let name_font = font_bold(15.0);
                            let chap_font = font_medium(15.0);
                            let name_max_w = if chapter_name.is_empty() {
                                total_max_w
                            } else {
                                (total_max_w * 0.56).max(80.0)
                            };
                            let shown_name = ui_theme::ellipsize(ctx, &manga_name, &name_font, name_max_w);
                            let name_galley = ui.painter().layout_no_wrap(shown_name.clone(), name_font.clone(), p.on_surface);
                            let (name_rect, name_resp) = ui.allocate_exact_size(
                                vec2(name_galley.size().x + 2.0, 34.0),
                                Sense::click(),
                            );
                            let name_col = if name_resp.hovered() { p.primary } else { p.on_surface };
                            paint_shadowed_text(
                                ui.painter(),
                                name_rect.left_center(),
                                Align2::LEFT_CENTER,
                                shown_name,
                                name_font,
                                name_col,
                            );
                            if name_resp
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(tr("Bölüm listesine git", "Go to chapter list"))
                                .clicked()
                            {
                                exit_to_chapters = true;
                            }
                            if !chapter_name.is_empty() {
                                let rem_w = (total_max_w - name_rect.width() - 8.0).max(60.0);
                                let chap_full = format!("›  {chapter_name}");
                                let shown_chap = ui_theme::ellipsize(ctx, &chap_full, &chap_font, rem_w);
                                let chap_galley = ui.painter().layout_no_wrap(shown_chap.clone(), chap_font.clone(), p.on_surface_variant);
                                let (chap_rect, _) = ui.allocate_exact_size(
                                    vec2(chap_galley.size().x, 34.0),
                                    Sense::hover(),
                                );
                                paint_shadowed_text(
                                    ui.painter(),
                                    chap_rect.left_center(),
                                    Align2::LEFT_CENTER,
                                    shown_chap,
                                    chap_font,
                                    p.on_surface_variant,
                                );
                            }
                        }
                    });
                });

            // 2. Top-Center: Zoom Percentage Floating Island (- | 80% | +)
            egui::Area::new(egui::Id::new("reader_float_top_center"))
                .order(egui::Order::Foreground)
                .anchor(
                    Align2::CENTER_TOP,
                    vec2(0.0, (top_y - screen.top())),
                )
                .show(ctx, |ui| {
                    floating_island_frame(p, island_alpha)
                        .inner_margin(egui::Margin::symmetric(6.0, 4.0))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 2.0;
                                let (mr, mres) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
                                if mres.hovered() {
                                    ui.painter().circle_filled(mr.center(), 12.0, p.surface_highest);
                                }
                                ui.painter().text(
                                    mr.center() + vec2(0.0, -0.5),
                                    Align2::CENTER_CENTER,
                                    "−",
                                    font_medium(15.0),
                                    if mres.hovered() { p.on_surface } else { p.on_surface_variant },
                                );
                                if mres
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .on_hover_text(tr("Uzaklaştır (Ctrl−)", "Zoom out (Ctrl−)"))
                                    .clicked()
                                {
                                    self.active_reader_zoom_by(-0.1);
                                }

                                let (zr, zres) = ui.allocate_exact_size(vec2(48.0, 26.0), Sense::click());
                                if zres.hovered() {
                                    ui.painter().rect_filled(zr.shrink2(vec2(1.0, 2.0)), 10.0, p.surface_highest);
                                }
                                ui.painter().text(
                                    zr.center(),
                                    Align2::CENTER_CENTER,
                                    format!("{:.0}%", self.active_reader_zoom() * 100.0),
                                    font_medium(13.0),
                                    p.on_surface,
                                );
                                if zres
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .on_hover_text(tr("Yakınlaştırmayı sıfırla (Ctrl+0)", "Reset zoom (Ctrl+0)"))
                                    .clicked()
                                {
                                    self.set_active_reader_zoom(1.0);
                                }

                                let (pr, pres) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
                                if pres.hovered() {
                                    ui.painter().circle_filled(pr.center(), 12.0, p.surface_highest);
                                }
                                ui.painter().text(
                                    pr.center() + vec2(0.0, -0.5),
                                    Align2::CENTER_CENTER,
                                    "+",
                                    font_medium(15.0),
                                    if pres.hovered() { p.on_surface } else { p.on_surface_variant },
                                );
                                if pres
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .on_hover_text(tr("Yakınlaştır (Ctrl+)", "Zoom in (Ctrl+)"))
                                    .clicked()
                                {
                                    self.active_reader_zoom_by(0.1);
                                }
                            });
                        });
                });

            // 3. Top-Right: LTR / RTL / Webtoon pure text buttons (NO background)
            egui::Area::new(egui::Id::new("reader_float_top_right"))
                .order(egui::Order::Foreground)
                .anchor(Align2::RIGHT_TOP, vec2(-18.0, top_y - screen.top()))
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 14.0;
                        for (mode, name) in [
                            (ReadingMode::Ltr, "LTR"),
                            (ReadingMode::Rtl, "RTL"),
                            (ReadingMode::Webtoon, "Webtoon"),
                        ] {
                            let active = self.reading_mode == mode;
                            let font = if active { font_bold(14.0) } else { font_medium(14.0) };
                            let galley = ui.painter().layout_no_wrap(
                                name.to_owned(),
                                font.clone(),
                                p.on_surface,
                            );
                            let (r, resp) = ui.allocate_exact_size(
                                vec2(galley.size().x + 6.0, 34.0),
                                Sense::click(),
                            );
                            let col = if active {
                                p.primary
                            } else if resp.hovered() {
                                p.on_surface
                            } else {
                                p.on_surface_variant
                            };
                            paint_shadowed_text(
                                ui.painter(),
                                r.center(),
                                Align2::CENTER_CENTER,
                                name,
                                font,
                                col,
                            );
                            if active {
                                ui.painter().line_segment(
                                    [
                                        egui::pos2(r.left() + 2.0, r.bottom() - 4.0),
                                        egui::pos2(r.right() - 2.0, r.bottom() - 4.0),
                                    ],
                                    egui::Stroke::new(2.0, p.primary),
                                );
                            }
                            if resp
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                self.set_reading_mode(ctx, mode);
                            }
                        }
                        if self.reading_mode != ReadingMode::Webtoon {
                            let sep_x = ui.cursor().left();
                            let sep_y = ui.cursor().top() + 17.0;
                            ui.painter().line_segment(
                                [egui::pos2(sep_x, sep_y - 8.0), egui::pos2(sep_x, sep_y + 8.0)],
                                egui::Stroke::new(1.0, Palette::alpha(p.outline_variant, 180)),
                            );
                            ui.add_space(2.0);
                            let checked = self.settings.book_mode;
                            let font = if checked { font_bold(13.5) } else { font_medium(13.5) };
                            let label = tr("Kitap", "Book");
                            let galley = ui.painter().layout_no_wrap(
                                label.to_owned(),
                                font.clone(),
                                p.on_surface,
                            );
                            let (r, resp) = ui.allocate_exact_size(
                                vec2(22.0 + galley.size().x + 6.0, 34.0),
                                Sense::click(),
                            );
                            let box_rect = Rect::from_center_size(
                                egui::pos2(r.left() + 9.0, r.center().y),
                                vec2(15.0, 15.0),
                            );
                            if checked {
                                ui.painter().rect_filled(box_rect, 4.0, p.primary);
                                paint_icon(
                                    ui.painter(),
                                    Rect::from_center_size(box_rect.center(), vec2(11.0, 11.0)),
                                    Icon::Check,
                                    p.on_primary,
                                    2.1,
                                );
                            } else {
                                ui.painter().rect_stroke(
                                    box_rect,
                                    4.0,
                                    egui::Stroke::new(
                                        1.5,
                                        if resp.hovered() { p.primary } else { p.on_surface_variant },
                                    ),
                                );
                            }
                            let col = if checked {
                                p.primary
                            } else if resp.hovered() {
                                p.on_surface
                            } else {
                                p.on_surface_variant
                            };
                            paint_shadowed_text(
                                ui.painter(),
                                egui::pos2(r.left() + 22.0, r.center().y),
                                Align2::LEFT_CENTER,
                                label,
                                font,
                                col,
                            );
                            if resp
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(tr(
                                    "Kitap modu (yan yana iki sayfa)",
                                    "Book mode (two pages side by side)",
                                ))
                                .clicked()
                            {
                                self.settings.book_mode = !self.settings.book_mode;
                                self.settings.save();
                                self.book_flip = None;
                                self.paged_pan = egui::Vec2::ZERO;
                                self.load_page(ctx);
                            }
                        }
                    });
                });
        }

        // ============================ BOTTOM OVERLAYS ============================
        if bottom_raw > 0.01 && self.selected_chapter.is_some() {
            let has_prev = self.next_chapter_target(-1).is_some();
            let has_next = self.next_chapter_target(1).is_some();
            let total = self.chapter().map_or(0, |c| c.pages.len());
            let current_page = if total == 0 {
                0
            } else if self.reading_mode == ReadingMode::Webtoon {
                (self.webtoon_focus + 1).min(total)
            } else {
                (self.page + 1).min(total)
            };

            let bottom_offset = bottom_y - screen.bottom(); // negative when visible (~ -56)

            // 1. Bottom-Left Corner: WebView symbol only (NO background)
            if let Some(url) = reader_web_url.as_deref() {
                egui::Area::new(egui::Id::new("reader_float_bottom_left"))
                    .order(egui::Order::Foreground)
                    .fixed_pos(egui::pos2(screen.left() + 14.0, bottom_y + 4.0))
                    .show(ctx, |ui| {
                        if bare_icon_button(
                            ui,
                            Icon::Globe,
                            p.on_surface,
                            p.primary,
                            tr("WebView'da aç", "Open in WebView"),
                        )
                        .clicked()
                        {
                            super::catalog::open_source_in_browser(url);
                        }
                    });
            }

            // 2. Bottom-Center: [Prev island]  [current | 40% slider | total island]  [Next island]
            let slider_w = (screen.width() * 0.40).clamp(180.0, 760.0);
            egui::Area::new(egui::Id::new("reader_float_bottom_center"))
                .order(egui::Order::Foreground)
                .anchor(Align2::CENTER_BOTTOM, vec2(0.0, bottom_offset + 42.0))
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;

                        // Previous Chapter Floating Island
                        floating_island_frame(p, bottom_island_alpha)
                            .inner_margin(egui::Margin::symmetric(12.0, 7.0))
                            .show(ui, |ui| {
                                let col = if has_prev {
                                    p.on_surface
                                } else {
                                    Palette::alpha(p.on_surface_variant, 100)
                                };
                                let (r, resp) = ui.allocate_exact_size(
                                    vec2(22.0, 24.0),
                                    if has_prev { Sense::click() } else { Sense::hover() },
                                );
                                let c = if has_prev && resp.hovered() { p.primary } else { col };
                                paint_icon(
                                    ui.painter(),
                                    Rect::from_center_size(r.center(), vec2(18.0, 18.0)),
                                    Icon::Back,
                                    c,
                                    2.0,
                                );
                                let resp = if has_prev {
                                    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .on_hover_text(tr("Önceki bölüm", "Previous chapter"))
                                } else {
                                    resp
                                };
                                if has_prev && resp.clicked() {
                                    jump = -1;
                                }
                            });

                        // Slider + Page Count Floating Island (40% screen width slider)
                        floating_island_frame(p, bottom_island_alpha)
                            .inner_margin(egui::Margin::symmetric(16.0, 7.0))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 12.0;
                                    let cur_str = if self.is_book_mode() && current_page > 0 && current_page < total {
                                        format!("{current_page}–{}", current_page + 1)
                                    } else {
                                        format!("{current_page}")
                                    };
                                    ui.label(
                                        RichText::new(cur_str)
                                            .font(font_medium(13.5))
                                            .color(p.on_surface),
                                    );
                                    if total > 1 {
                                        let mut val = current_page.max(1);
                                        ui.spacing_mut().slider_width = slider_w;
                                        let slider = egui::Slider::new(&mut val, 1..=total)
                                            .show_value(false)
                                            .trailing_fill(true);
                                        if ui.add(slider).changed() {
                                            self.jump_to_page(ctx, val.saturating_sub(1));
                                        }
                                    } else {
                                        let (sr, _) = ui.allocate_exact_size(
                                            vec2(slider_w, 20.0),
                                            Sense::hover(),
                                        );
                                        ui.painter().line_segment(
                                            [sr.left_center(), sr.right_center()],
                                            egui::Stroke::new(3.0, p.outline_variant),
                                        );
                                    }
                                    let tot_str = format!("{total}");
                                    ui.label(
                                        RichText::new(tot_str)
                                            .font(font_medium(13.5))
                                            .color(p.on_surface_variant),
                                    );
                                });
                            });

                        // Next Chapter Floating Island
                        floating_island_frame(p, bottom_island_alpha)
                            .inner_margin(egui::Margin::symmetric(12.0, 7.0))
                            .show(ui, |ui| {
                                let col = if has_next {
                                    p.on_surface
                                } else {
                                    Palette::alpha(p.on_surface_variant, 100)
                                };
                                let (r, resp) = ui.allocate_exact_size(
                                    vec2(22.0, 24.0),
                                    if has_next { Sense::click() } else { Sense::hover() },
                                );
                                let c = if has_next && resp.hovered() { p.primary } else { col };
                                paint_icon(
                                    ui.painter(),
                                    Rect::from_center_size(r.center(), vec2(18.0, 18.0)),
                                    Icon::ArrowRight,
                                    c,
                                    2.0,
                                );
                                let resp = if has_next {
                                    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .on_hover_text(tr("Sonraki bölüm", "Next chapter"))
                                } else {
                                    resp
                                };
                                if has_next && resp.clicked() {
                                    jump = 1;
                                }
                            });
                    });
                });

            // 3. Bottom-Right Corner: Fullscreen symbol only (NO background)
            egui::Area::new(egui::Id::new("reader_float_bottom_right"))
                .order(egui::Order::Foreground)
                .fixed_pos(egui::pos2(screen.right() - 48.0, bottom_y + 4.0))
                .show(ctx, |ui| {
                    let fs_icon = if self.reader_fullscreen {
                        Icon::FullscreenExit
                    } else {
                        Icon::Fullscreen
                    };
                    let fs_tip = if self.reader_fullscreen {
                        tr("Tam ekrandan çık (F11)", "Exit fullscreen (F11)")
                    } else {
                        tr("Tam ekran (F11)", "Fullscreen (F11)")
                    };
                    if bare_icon_button(ui, fs_icon, p.on_surface, p.primary, fs_tip).clicked() {
                        self.reader_fullscreen = !self.reader_fullscreen;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(
                            self.reader_fullscreen,
                        ));
                    }
                });
        }

        if exit_to_chapters {
            if self.reader_fullscreen {
                self.reader_fullscreen = false;
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            }
            self.pending_history_open = None;
            self.reader_open = false;
            self.desktop.reader_entered_directly = false;
            let title = self
                .selected_manga
                .map(|i| format!("{} | ComicHut", self.mangas[i].name))
                .unwrap_or_else(|| "ComicHut".to_owned());
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
        } else if exit_back {
            if self.reader_fullscreen {
                self.reader_fullscreen = false;
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            }
            if self.desktop.reader_entered_directly {
                self.close_details(ctx);
            } else {
                self.pending_history_open = None;
                self.reader_open = false;
                let title = self
                    .selected_manga
                    .map(|i| format!("{} | ComicHut", self.mangas[i].name))
                    .unwrap_or_else(|| "ComicHut".to_owned());
                ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
            }
        } else if jump != 0 {
            self.jump_chapter(ctx, jump);
        }
    }
}

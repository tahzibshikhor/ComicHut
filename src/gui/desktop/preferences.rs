use super::*;
use settings::{AccentColor, CoverCorners, UiLanguage};

fn section(ui: &mut Ui, p: &Palette, name: &str) {
    ui.add_space(21.);
    ui.label(RichText::new(name).font(font_bold(16.)).color(p.primary));
    ui.add_space(8.);
    divider(ui, p);
}

fn row(ui: &mut Ui, p: &Palette, name: &str, control: impl FnOnce(&mut Ui)) {
    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), 46.),
        Layout::left_to_right(Align::Center),
        |ui| {
            text(ui, name, 15., p.on_surface);
            ui.with_layout(Layout::right_to_left(Align::Center), control);
        },
    );
}

pub(super) fn choices<T: Copy + Eq>(
    ui: &mut Ui,
    p: &Palette,
    selected: &mut T,
    options: &[(T, &str)],
) {
    let font = font_regular(14.);
    let widths: Vec<_> = options
        .iter()
        .map(|(_, name)| {
            (ui.painter()
                .layout_no_wrap(name.to_string(), font.clone(), p.on_surface)
                .size()
                .x
                + 24.)
                .max(41.)
        })
        .collect();
    let (bar, response) =
        ui.allocate_exact_size(vec2(widths.iter().sum::<f32>() + 6., 36.), Sense::hover());
    ui.painter().rect_filled(bar, 7., p.surface_high);
    let mut x = bar.left() + 3.;
    for (index, (&(value, label), w)) in options.iter().zip(widths).enumerate() {
        let rect = Rect::from_min_size(egui::pos2(x, bar.top() + 3.), vec2(w, 30.));
        let r = ui
            .interact(rect, response.id.with(index), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if r.clicked() {
            *selected = value;
        }
        let active = *selected == value;
        if active || r.hovered() {
            ui.painter().rect_filled(
                rect,
                5.,
                if active {
                    p.primary_container
                } else {
                    p.surface_highest
                },
            );
        }
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            label,
            font.clone(),
            if active { p.primary } else { p.on_surface },
        );
        x += w;
    }
}

fn switch(ui: &mut Ui, p: &Palette, name: &str, value: &mut bool, reduce: bool) {
    row(ui, p, name, |ui| {
        let (r, response) = ui.allocate_exact_size(vec2(41., 24.), Sense::click());
        if response
            .clone()
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            *value = !*value;
        }
        let t = if reduce {
            *value as u8 as f32
        } else {
            ui.ctx().animate_bool_with_time(response.id, *value, 0.12)
        };
        ui.painter()
            .rect_filled(r, 12., Palette::mix(p.outline, p.primary, t));
        ui.painter().circle_filled(
            r.left_center() + vec2(12. + 17. * t, 0.),
            8.5,
            Palette::mix(p.surface, p.on_primary, t),
        );
    });
}

fn appearance(
    ui: &mut Ui,
    p: &Palette,
    s: &mut AppSettings,
    kotatsu_count: usize,
    kotatsu_loading: bool,
    kotatsu_available: bool,
    kotatsu_error: Option<&str>,
    kotatsu_updating: bool,
    kotatsu_update_status: Option<&str>,
    trigger_kotatsu_update: &mut bool,
) {
    section(ui, p, tr("Manga Kaynak Motoru", "Manga Source Engine"));
    row(ui, p, tr("Kaynak altyapısı", "Source backend"), |ui| {
        choices(
            ui,
            p,
            &mut s.manga_backend,
            &[
                (settings::MangaBackend::Suwayomi, "Suwayomi"),
                (settings::MangaBackend::Kotatsu, "Kotatsu-Redo"),
                (settings::MangaBackend::Both, tr("İkisi de", "Both")),
            ],
        );
    });
    if s.manga_backend != settings::MangaBackend::Suwayomi {
        switch(
            ui,
            p,
            tr("Kotatsu +18 (NSFW) kaynakları göster", "Show Kotatsu NSFW sources"),
            &mut s.kotatsu_show_nsfw,
            s.reduce_motion,
        );
    }
    let status_text = if !kotatsu_available {
        tr(
            "Kotatsu-Redo motoru bulunamadı (bridge/kotatsu eksik).",
            "Kotatsu-Redo engine files not found (bridge/kotatsu missing).",
        )
        .to_string()
    } else if kotatsu_loading {
        tr("Kotatsu-Redo kaynakları yükleniyor...", "Loading Kotatsu-Redo sources...").to_string()
    } else if let Some(err) = kotatsu_error {
        format!("Kotatsu-Redo error: {err}")
    } else if kotatsu_count > 0 {
        format!(
            "Kotatsu-Redo ready ({kotatsu_count} built-in sources). Existing Suwayomi library items remain playable regardless of selection."
        )
    } else {
        tr(
            "Kotatsu-Redo hazır (seçildiğinde 900+ yerleşik kaynak yüklenir). Kütüphanenizdeki mevcut Suwayomi mangaları çalışmaya devam eder.",
            "Kotatsu-Redo ready (loads 900+ built-in sources on switch). Existing Suwayomi library items remain playable regardless of selection.",
        )
        .to_string()
    };
    ui.add_space(2.);
    ui.label(
        RichText::new(status_text)
            .font(font_regular(12.5))
            .color(p.on_surface_variant),
    );
    if kotatsu_available {
        ui.add_space(4.);
        row(ui, p, tr("Kotatsu ayrıştırıcıları", "Kotatsu parsers"), |ui| {
            let label = if kotatsu_updating {
                tr("Güncelleniyor...", "Updating...")
            } else {
                tr("Ayrıştırıcıları Güncelle", "Update Kotatsu Parsers")
            };
            let btn = egui::Button::new(
                RichText::new(label)
                    .font(font_medium(12.5))
                    .color(p.on_surface),
            )
            .fill(p.surface_high)
            .rounding(8.0);
            if ui.add_enabled(!kotatsu_updating, btn).clicked() {
                *trigger_kotatsu_update = true;
            }
        });
        if let Some(ustatus) = kotatsu_update_status {
            ui.label(
                RichText::new(ustatus)
                    .font(font_regular(12.0))
                    .color(p.on_surface_variant),
            );
        }
    }
    section(ui, p, tr("Arayüz", "Interface"));
    row(ui, p, tr("Başlangıç alanı", "Startup workspace"), |ui| {
        let mut sm = match s.startup_mode.as_str() {
            "manga" => 1usize,
            "anime" => 2,
            "movies" => 3,
            _ => 0,
        };
        choices(
            ui,
            p,
            &mut sm,
            &[
                (0, tr("Son kullanılan", "Last used")),
                (1, "Manga"),
                (2, "Anime"),
                (3, "Movies/Series"),
            ],
        );
        s.startup_mode = match sm {
            1 => "manga",
            2 => "anime",
            3 => "movies",
            _ => "last_used",
        }
        .to_string();
    });
    row(ui, p, tr("Mod", "Mode"), |ui| {
        let mut theme = (s.dark_theme, s.dark_theme && s.oled_black);
        choices(
            ui,
            p,
            &mut theme,
            &[
                ((false, false), tr("Açık", "Light")),
                ((true, false), tr("Koyu", "Dark")),
                ((true, true), "OLED"),
            ],
        );
        if theme.0 != s.dark_theme || theme.0 && theme.1 != s.oled_black {
            (s.dark_theme, s.oled_black) = theme;
        }
    });
    ui.add_space(6.);
    ui.label(
        RichText::new(tr("Tema paketi", "Theme"))
            .font(font_medium(14.))
            .color(p.on_surface),
    );
    ui.add_space(6.);
    let avail_w = ui.available_width().max(260.);
    let cols = if avail_w >= 540. { 5 } else if avail_w >= 360. { 3 } else { 2 };
    let gap = 8.;
    let card_w = ((avail_w - gap * (cols - 1) as f32) / cols as f32).floor();
    for chunk in settings::ThemePreset::ALL.chunks(cols) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for &preset in chunk {
                let selected = s.theme_preset == preset;
                let (surf, cont, on_s, _, _) = preset.surface_rgb(s.dark_theme);
                let accent_c = Palette::accent_swatch(preset.suggested_accent());
                let (r, resp) = ui.allocate_exact_size(vec2(card_w, 54.), Sense::click());
                let pen = ui.painter();
                pen.rect_filled(
                    r,
                    10.,
                    if selected {
                        p.primary_container
                    } else if resp.hovered() {
                        p.surface_highest
                    } else {
                        p.surface_low
                    },
                );
                pen.rect_stroke(
                    r,
                    10.,
                    egui::Stroke::new(
                        if selected { 1.6 } else { 1.0 },
                        if selected { p.primary } else { p.outline_variant },
                    ),
                );
                // Mini preview pill showing theme surface, container, and accent
                let prev = Rect::from_min_size(r.min + vec2(10., 10.), vec2(r.width() - 20., 16.));
                pen.rect_filled(prev, 5., Color32::from_rgb(surf.0, surf.1, surf.2));
                let side = Rect::from_min_size(prev.min, vec2(prev.width() * 0.34, prev.height()));
                pen.rect_filled(side, 5., Color32::from_rgb(cont.0, cont.1, cont.2));
                pen.circle_filled(prev.right_center() - vec2(9., 0.), 4.5, accent_c);
                pen.circle_filled(
                    prev.right_center() - vec2(21., 0.),
                    3.0,
                    Color32::from_rgb(on_s.0, on_s.1, on_s.2),
                );
                pen.rect_stroke(prev, 5., egui::Stroke::new(0.8, p.outline_variant));
                clipped(
                    ui,
                    egui::pos2(r.min.x + 10., r.max.y - 14.),
                    r.width() - 20.,
                    preset.label(),
                    font_medium(12.2),
                    if selected { p.primary } else { p.on_surface },
                );
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    s.theme_preset = preset;
                    s.accent = preset.suggested_accent();
                    s.custom_bg_color = None;
                    s.custom_accent_color = None;
                }
            }
        });
        ui.add_space(6.);
    }
    row(ui, p, crate::i18n::t("Vurgu rengi"), |ui| {
        ui.spacing_mut().item_spacing.x = 4.;
        for option in AccentColor::ALL.into_iter().rev() {
            let (r, response) = ui.allocate_exact_size(vec2(28., 30.), Sense::click());
            let color = Palette::accent_swatch(option);
            ui.painter().circle_filled(r.center(), 10., color);
            if option == s.accent {
                ui.painter()
                    .circle_stroke(r.center(), 13.2, egui::Stroke::new(1.8, p.primary));
                paint_icon(
                    ui.painter(),
                    Rect::from_center_size(r.center(), vec2(12., 12.)),
                    Icon::Check,
                    Color32::WHITE,
                    2.,
                );
            } else if response.hovered() {
                ui.painter()
                    .circle_stroke(r.center(), 13., egui::Stroke::new(1., color));
            }
            if response
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(option.label())
                .clicked()
            {
                s.accent = option;
                s.custom_accent_color = None;
            }
        }
    });
    section(ui, p, tr("Özel Renkler", "Custom Colors"));
    custom_color_row(
        ui,
        p,
        "custom_accent",
        tr("Özel vurgu rengi", "Accent color"),
        &mut s.custom_accent_color,
        Palette::accent_swatch(s.accent),
    );
    custom_color_row(
        ui,
        p,
        "custom_bg",
        tr("Ana arayüz arka planı", "Main UI background"),
        &mut s.custom_bg_color,
        p.surface,
    );
    custom_color_row(
        ui,
        p,
        "custom_reader_bg",
        tr("Okuyucu arka planı", "Reader background"),
        &mut s.custom_reader_bg_color,
        Color32::from_rgb(8, 8, 10),
    );
    custom_color_row(
        ui,
        p,
        "custom_logo",
        tr("Logo rengi", "Logo color"),
        &mut s.custom_logo_color,
        Color32::WHITE,
    );
    section(ui, p, tr("Arka Plan ve Bulanıklık", "Background & Glass"));
    row(ui, p, tr("Arka plan opaklığı", "Background opacity"), |ui| {
        ui.horizontal(|ui| {
            let mut op = s.bg_opacity_pct as f32;
            let sl = egui::Slider::new(&mut op, 20.0..=100.0)
                .step_by(1.0)
                .suffix("%");
            if ui.add(sl).changed() {
                s.bg_opacity_pct = op.round().clamp(20.0, 100.0) as u8;
            }
            if s.bg_opacity_pct != 100
                && ui.small_button(tr("Sıfırla", "Reset")).clicked()
            {
                s.bg_opacity_pct = 100;
            }
        });
    });
    row(ui, p, tr("Arka plan bulanıklığı", "Background blur"), |ui| {
        ui.horizontal(|ui| {
            let mut bl = s.bg_blur_pct as f32;
            let sl = egui::Slider::new(&mut bl, 0.0..=100.0)
                .step_by(1.0)
                .suffix("%");
            if ui.add(sl).changed() {
                s.bg_blur_pct = bl.round().clamp(0.0, 100.0) as u8;
            }
            if s.bg_blur_pct != 0
                && ui.small_button(tr("Sıfırla", "Reset")).clicked()
            {
                s.bg_blur_pct = 0;
            }
        });
    });
    ui.label(
        egui::RichText::new(tr(
            "Not: Pencere arkası gerçek bulanıklık, Linux birleştiricinize (KWin, Hyprland, Picom) bağlıdır. Bu ayar uygulama içi buzlu cam tonunu uygular.",
            "Note: True behind-window blur depends on your Linux compositor (KWin, Hyprland, Picom). This also applies an in-app frosted glass tint.",
        ))
        .size(11.5)
        .color(p.on_surface_variant),
    );
    ui.add_space(6.0);
    section(ui, p, tr("Video Oynatıcı (Performans)", "Video Player (Performance)"));
    switch(
        ui,
        p,
        tr("Donanım kod çözme (auto-copy)", "Hardware decoding (auto-copy)"),
        &mut s.video_hwdec,
        true,
    );
    switch(
        ui,
        p,
        tr("Düşük sistem modu (en fazla 720p)", "Low-Spec Mode (cap render to 720p)"),
        &mut s.video_low_spec,
        false,
    );
    row(ui, p, tr("Harici video oynatıcı", "External video player"), |ui| {
        choices(
            ui,
            p,
            &mut s.external_video_player,
            &[
                (settings::ExternalVideoPlayer::Auto, tr("Otomatik", "Auto")),
                (settings::ExternalVideoPlayer::Mpv, "MPV"),
                (settings::ExternalVideoPlayer::Vlc, "VLC"),
            ],
        );
    });
    switch(
        ui,
        p,
        tr("Her zaman harici oynatıcıda aç", "Always open in external player"),
        &mut s.always_external_player,
        false,
    );
    row(ui, p, tr("Varsayılan video kalitesi", "Default stream quality"), |ui| {
        let mut q = s.default_stream_quality.clone();
        egui::ComboBox::from_id_salt("pref_stream_quality")
            .selected_text(q.to_uppercase())
            .show_ui(ui, |ui| {
                for opt in ["best", "1080p", "720p", "480p", "360p"] {
                    ui.selectable_value(&mut q, opt.to_string(), opt.to_uppercase());
                }
            });
        s.default_stream_quality = q;
    });
    row(ui, p, tr("Varsayılan altyazı dili", "Default subtitle language"), |ui| {
        let mut lang = s.default_subtitle_lang.clone();
        egui::ComboBox::from_id_salt("pref_sub_lang")
            .selected_text(lang.to_uppercase())
            .show_ui(ui, |ui| {
                for (code, label) in [
                    ("en", "English (en)"),
                    ("es", "Spanish (es)"),
                    ("fr", "French (fr)"),
                    ("hi", "Hindi (hi)"),
                    ("bn", "Bengali (bn)"),
                    ("ja", "Japanese (ja)"),
                    ("off", "Off"),
                ] {
                    ui.selectable_value(&mut lang, code.to_string(), label);
                }
            });
        s.default_subtitle_lang = lang;
    });
    row(ui, p, crate::i18n::t("Arayüz ölçeği"), |ui| {
        choices(
            ui,
            p,
            &mut s.ui_scale_percent,
            &[
                (90, "90%"),
                (100, "100%"),
                (110, "110%"),
                (120, "120%"),
                (130, "130%"),
            ],
        )
    });
    switch(
        ui,
        p,
        tr("Hareketi azalt", "Reduce motion"),
        &mut s.reduce_motion,
        true,
    );
    ui.add_enabled_ui(!s.reduce_motion, |ui| {
        switch(
            ui,
            p,
            tr(
                "Okumaya devam et bölümünü otomatik döndür",
                "Auto-rotate Continue reading",
            ),
            &mut s.auto_rotate_continue,
            s.reduce_motion,
        );
    });
    section(ui, p, tr("Okuyucu", "Reader"));
    switch(
        ui,
        p,
        tr(
            "Kitap modu (LTR / RTL için çift sayfa)",
            "Book mode (two pages side by side for LTR / RTL)",
        ),
        &mut s.book_mode,
        s.reduce_motion,
    );
    switch(
        ui,
        p,
        tr("Sayfa çevirme animasyonu", "Page flip animation"),
        &mut s.book_page_flip_animation,
        s.reduce_motion,
    );
    switch(
        ui,
        p,
        tr("Kitap modu orta gölgesi", "Book mode center shadow"),
        &mut s.book_spine_shadow,
        s.reduce_motion,
    );
    section(ui, p, tr("Kapaklar", "Covers"));
    row(ui, p, tr("Boyut", "Size"), |ui| {
        choices(
            ui,
            p,
            &mut s.compact_covers,
            &[
                (false, tr("Standart", "Standard")),
                (true, tr("Küçük", "Compact")),
            ],
        )
    });
    row(ui, p, tr("Köşeler", "Corners"), |ui| {
        choices(
            ui,
            p,
            &mut s.cover_corners,
            &CoverCorners::ALL.map(|v| (v, v.label())),
        )
    });
    switch(
        ui,
        p,
        tr(
            "Standart boyutta yazarları göster",
            "Show authors on standard covers",
        ),
        &mut s.show_authors,
        s.reduce_motion,
    );
    ui.add_space(14.);
    if m3_button(
        ui,
        p,
        ButtonKind::Text,
        tr("Görünümü sıfırla", "Reset appearance"),
        Some(Icon::Refresh),
        true,
    )
    .clicked()
    {
        let defaults = AppSettings::default();
        s.accent = defaults.accent;
        s.dark_theme = defaults.dark_theme;
        s.oled_black = defaults.oled_black;
        s.cover_corners = defaults.cover_corners;
        s.ui_scale_percent = defaults.ui_scale_percent;
        s.compact_covers = defaults.compact_covers;
        s.reduce_motion = defaults.reduce_motion;
        s.auto_rotate_continue = defaults.auto_rotate_continue;
        s.show_authors = defaults.show_authors;
        s.book_mode = defaults.book_mode;
        s.book_page_flip_animation = defaults.book_page_flip_animation;
        s.book_spine_shadow = defaults.book_spine_shadow;
    }
}

impl ReaderApp {
    pub(in crate::gui) fn desktop_settings(&mut self, ui: &mut Ui, ctx: &Context, p: &Palette) {
        let mut draft = self.settings.clone();
        draft.show_nsfw = self.show_nsfw;
        let width = ui.available_width().min(824.);
        ui.vertical_centered(|ui| {
            ui.allocate_ui_with_layout(
                vec2(width, ui.available_height()),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(width);
                    ui.add_space(12.);
                    ui.label(
                        RichText::new(crate::i18n::t("Ayarlar"))
                            .font(font_bold(26.))
                            .color(p.on_surface),
                    );
                    ui.add_space(13.);
                    ui.horizontal_wrapped(|ui| {
                        for (idx, label) in [
                            crate::i18n::t("Görünüm"),
                            tr("Diller", "Languages"),
                            crate::i18n::t("İndirilenler"),
                            tr("Kısayollar", "Shortcuts"),
                            tr("Yedekleme", "Backup"),
                            tr("Dosyalar", "Files"),
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            if tab(
                                ui,
                                p,
                                label,
                                self.desktop.preferences == idx,
                                draft.reduce_motion,
                            ) && idx != self.desktop.preferences
                            {
                                self.desktop.preferences = idx;
                                self.desktop.focus_files = None;
                                self.desktop.language_open = false;
                                self.key_capture = None;
                                self.desktop.pane_changed_at = ui.input(|i| i.time);
                            }
                        }
                    });
                    divider(ui, p);
                    fade(ui, self.desktop.pane_changed_at, draft.reduce_motion);
                    ScrollArea::vertical()
                        .id_salt(("desktop_settings", self.desktop.preferences))
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.set_width(width - 14.);
                            ui.spacing_mut().item_spacing.y = 2.;
                            match self.desktop.preferences {
                                0 => {
                                    let mut trigger_update = false;
                                    appearance(
                                        ui,
                                        p,
                                        &mut draft,
                                        self.kotatsu_sources.len(),
                                        self.kotatsu_listing,
                                        crate::kotatsu_bridge::is_available(),
                                        self.kotatsu_error.as_deref(),
                                        self.kotatsu_updating,
                                        self.kotatsu_update_status.as_deref(),
                                        &mut trigger_update,
                                    );
                                    if trigger_update {
                                        self.start_kotatsu_parsers_update(ui.ctx());
                                    }
                                }
                                1 => self.languages(ui, p, &mut draft),
                                2 => {
                                    section(ui, p, tr("Paralel indirme", "Parallel downloads"));
                                    row(
                                        ui,
                                        p,
                                        tr("Aynı anda indirilen bölümler", "Chapters at once"),
                                        |ui| {
                                            choices(
                                                ui,
                                                p,
                                                &mut draft.download_concurrency,
                                                &[
                                                    (1, "1"),
                                                    (2, "2"),
                                                    (3, "3"),
                                                    (4, "4"),
                                                    (6, "6"),
                                                    (8, "8"),
                                                ],
                                            )
                                        },
                                    );
                                    row(
                                        ui,
                                        p,
                                        tr("Dosya başına bağlantı", "Connections per file"),
                                        |ui| {
                                            choices(
                                                ui,
                                                p,
                                                &mut draft.download_connections,
                                                &[(1, "1"), (4, "4"), (8, "8"), (16, "16")],
                                            )
                                        },
                                    );
                                    text(
                                        ui,
                                        tr(
                                            "Sunucu desteklemiyorsa tek bağlantı kullanılır.",
                                            "Servers without range support use one connection.",
                                        ),
                                        13.,
                                        p.on_surface_variant,
                                    );
                                    section(ui, p, tr("İndirme klasörü", "Download folder"));
                                    ui.add_space(8.);
                                    self.folder_controls(ui, p);
                                }
                                3 => self.shortcuts(ui, p, &mut draft),
                                4 => self.backup_settings_tab(ui, ctx, p),
                                _ => self.local_files(ui, p),
                            }
                            ui.add_space(20.);
                        });
                },
            );
        });
        #[cfg(translation)]
        let translation_languages_changed = draft.translation_source
            != self.settings.translation_source
            || draft.translation_target != self.settings.translation_target;
        if draft != self.settings {
            let backend_changed = draft.manga_backend != self.settings.manga_backend
                || draft.kotatsu_show_nsfw != self.settings.kotatsu_show_nsfw;
            if draft.show_nsfw != self.settings.show_nsfw {
                self.desktop.catalog_filter.content = None;
            }
            if draft.reading_languages() != self.settings.reading_languages() {
                self.desktop.catalog_filter.languages = None;
            }
            self.settings = draft;
            self.settings.save();
            if backend_changed {
                if self.settings.manga_backend != settings::MangaBackend::Suwayomi
                    && self.kotatsu_sources.is_empty()
                {
                    self.refresh_kotatsu_sources(ctx);
                }
                self.rebuild_online_sources();
            }
            #[cfg(translation)]
            if translation_languages_changed {
                self.cancel_stale_translation_jobs();
            }
            self.show_nsfw = self.settings.show_nsfw;
            self.dark_theme = self.settings.dark_theme;
            crate::i18n::set_language(self.settings.language);
            ui_theme::set_cover_corner_scale(self.settings.cover_corners.scale());
            ui_theme::apply_visuals(ctx, &self.pal());
            ctx.set_zoom_factor(self.settings.ui_scale_percent as f32 / 100.);
            ctx.request_repaint();
        }
    }

    fn languages(&mut self, ui: &mut Ui, p: &Palette, s: &mut AppSettings) {
        section(ui, p, tr("Uygulama", "Application"));
        row(ui, p, crate::i18n::t("Arayüz dili"), |ui| {
            choices(
                ui,
                p,
                &mut s.language,
                &UiLanguage::ALL.map(|lang| (lang, lang.native_name())),
            )
        });
        section(
            ui,
            p,
            tr("Kaynaklar ve uzantılar", "Sources and extensions"),
        );
        row(ui, p, tr("Okuma dilleri", "Reading languages"), |ui| {
            let mut selected = s.reading_languages();
            if language_select(
                ui,
                p,
                "settings",
                &mut selected,
                &mut self.desktop.language_open,
                || {
                    let mut counts = HashMap::new();
                    for source in &self.online_sources {
                        *counts
                            .entry(source.lang.trim().to_ascii_lowercase())
                            .or_default() += 1;
                    }
                    (self.online_sources.len(), counts)
                },
            ) {
                s.reading_languages = Some(selected);
            }
        });
        text(
            ui,
            tr(
                "Kenar çubuğu, arama ve katalog için geçerlidir.",
                "Applies to the sidebar, search and extension catalog.",
            ),
            13.,
            p.on_surface_variant,
        );
        ui.add_space(10.);
        switch(
            ui,
            p,
            crate::i18n::t("NSFW kaynaklarını göster"),
            &mut s.show_nsfw,
            s.reduce_motion,
        );
        #[cfg(translation)]
        {
            section(ui, p, tr("Çeviri", "Translation"));
            ui.add_space(8.);
            text(
                ui,
                tr(
                    "Sayfa çevirisi yalnızca indirilmiş bölümlerde kullanılabilir. Kaynak ve hedef dili seçin; okuyucudaki Çevir düğmesiyle sayfayı çevirin.",
                    "Page translation is available only for downloaded chapters. Pick source and target languages, then translate pages with the Translate button in the reader.",
                ),
                13.,
                p.on_surface_variant,
            );
            ui.add_space(10.);
            text(ui, tr("Kaynak dil", "Source language"), 15., p.on_surface);
            ui.add_space(6.);
            let mut source = s.translation_source.clone();
            ui.horizontal_wrapped(|ui| {
                for &code in crate::translation::SOURCE_LANGS {
                    if ui_theme::chip(
                        ui,
                        p,
                        crate::translation::language_label(code),
                        source == code,
                    )
                    .clicked()
                    {
                        source = code.to_string();
                    }
                    ui.add_space(4.);
                }
            });
            if source != s.translation_source && crate::translation::is_source_lang(&source) {
                s.translation_source = source;
            }
            ui.add_space(10.);
            text(ui, tr("Hedef dil", "Target language"), 15., p.on_surface);
            ui.add_space(6.);
            let mut target = s.translation_target.clone();
            ui.horizontal_wrapped(|ui| {
                for &code in crate::translation::TARGET_LANGS {
                    if ui_theme::chip(
                        ui,
                        p,
                        crate::translation::language_label(code),
                        target == code,
                    )
                    .clicked()
                    {
                        target = code.to_string();
                    }
                    ui.add_space(4.);
                }
            });
            if target != s.translation_target && crate::translation::is_target_lang(&target) {
                s.translation_target = target;
            }
            ui.add_space(10.);
            text(
                ui,
                tr(
                    "Çeviri için internet bağlantısı gerekir (Google çeviri). Modeller ilk kullanımda yüklenir.",
                    "Translation needs an internet connection (Google Translate). Models load on first use.",
                ),
                12.5,
                p.on_surface_variant,
            );
        }
    }

    fn shortcuts(&mut self, ui: &mut Ui, p: &Palette, s: &mut AppSettings) {
        section(ui, p, tr("Okuyucu", "Reader"));
        ui.add_space(8.);
        text(
            ui,
            tr(
                "Bir tuş seçin. Backspace siler, Esc iptal eder.",
                "Select a key to reassign it. Backspace clears it and Esc cancels.",
            ),
            14.,
            p.on_surface_variant,
        );
        ui.add_space(12.);
        for action in BindAction::ALL {
            row(ui, p, action.label(), |ui| {
                for slot in [1, 0] {
                    let active = self.key_capture == Some((action, slot));
                    let label = if active {
                        tr("Tuşa basın", "Press a key").to_owned()
                    } else {
                        s.key_bindings.slots[action.index()][slot]
                            .map(settings::key_label)
                            .unwrap_or_else(|| "—".into())
                    };
                    let (r, response) = ui.allocate_exact_size(vec2(110., 34.), Sense::click());
                    ui.painter().rect_filled(
                        r,
                        6.,
                        if active {
                            p.primary_container
                        } else if response.hovered() {
                            p.surface_highest
                        } else {
                            p.surface_high
                        },
                    );
                    ui.painter().text(
                        r.center(),
                        Align2::CENTER_CENTER,
                        label,
                        font_regular(14.),
                        if active { p.primary } else { p.on_surface },
                    );
                    if response.clicked() {
                        self.key_capture = Some((action, slot));
                    }
                }
            });
        }
        if s.key_bindings != KeyBindings::default()
            && m3_button(
                ui,
                p,
                ButtonKind::Text,
                crate::i18n::t("Varsayılan tuşlara dön"),
                Some(Icon::Refresh),
                true,
            )
            .clicked()
        {
            self.key_capture = None;
            s.key_bindings = KeyBindings::default();
        }
        section(ui, p, tr("Arama", "Search"));
        row(ui, p, tr("Arama alanına git", "Focus search field"), |ui| {
            text(ui, "Ctrl + F", 14., p.on_surface_variant)
        });
    }

    fn local_files(&mut self, ui: &mut Ui, p: &Palette) {
        section(ui, p, crate::i18n::t("Yerel kitaplık klasörü"));
        row(ui, p, &self.library.display().to_string(), |ui| {
            if m3_button(
                ui,
                p,
                ButtonKind::Tonal,
                tr("Tara", "Rescan"),
                Some(Icon::Refresh),
                true,
            )
            .clicked()
            {
                self.reload_library()
            }
        });
        if let Some(message) = &self.library_error {
            text(ui, message, 14., p.error)
        }
        section(ui, p, tr("Yerel kaynaklar", "Local sources"));
        ui.add_space(9.);
        let actions = ui.horizontal_wrapped(|ui| {
            for (mode, name, icon) in [
                (
                    LocalPickerMode::File,
                    crate::i18n::t("Yerel dosya ekle"),
                    Icon::File,
                ),
                (
                    LocalPickerMode::Folder,
                    crate::i18n::t("Klasör ekle"),
                    Icon::Folder,
                ),
            ] {
                if m3_button(ui, p, ButtonKind::Tonal, name, Some(icon), true).clicked() {
                    self.open_local_picker(mode)
                }
            }
        });
        if let Some(started) = self.desktop.focus_files {
            let elapsed = ui.input(|i| i.time) - started;
            if elapsed < 0.2 && !ui.clip_rect().contains_rect(actions.response.rect) {
                actions.response.scroll_to_me(Some(Align::Center));
            }
            if elapsed < 1.35 {
                let opacity = if self.settings.reduce_motion {
                    1.
                } else {
                    ((1.35 - elapsed) / 0.7).min(1.)
                };
                let color = Palette::alpha(p.primary, (opacity * 180.) as u8);
                ui.painter().rect_stroke(
                    actions.response.rect.expand(4.).intersect(ui.max_rect()),
                    10.,
                    egui::Stroke::new(1.5, color),
                );
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(if elapsed < 0.65 {
                        100
                    } else {
                        16
                    }));
            } else {
                self.desktop.focus_files = None;
            }
        }
        ui.add_space(12.);
        if self.local_paths.is_empty() {
            text(
                ui,
                crate::i18n::t("Henüz eklenen yerel dosya veya klasör yok."),
                14.,
                p.on_surface_variant,
            );
        }
        let mut remove = None;
        for (index, path) in self.local_paths.iter().enumerate() {
            let full = path.display().to_string();
            let short = ui_theme::ellipsize(
                ui.ctx(),
                &full,
                &font_regular(15.),
                ui.available_width() - 72.,
            );
            row(ui, p, &short, |ui| {
                if icon_button(ui, p, Icon::Close, crate::i18n::t("Kaldır"))
                    .on_hover_text(&full)
                    .clicked()
                {
                    remove = Some(index)
                }
            });
        }
        if let Some(index) = remove {
            self.remove_local_source(index)
        }
    }
}

fn custom_color_row(
    ui: &mut Ui,
    p: &Palette,
    id_key: &str,
    label: &str,
    slot: &mut Option<String>,
    fallback: Color32,
) {
    let open_id = egui::Id::new(("color_picker_open", id_key));
    let mut is_open = ui.data_mut(|d| d.get_temp::<bool>(open_id).unwrap_or(false));
    let active_rgb = slot
        .as_deref()
        .and_then(settings::parse_hex_color)
        .unwrap_or((fallback.r(), fallback.g(), fallback.b()));
    let active_col = Color32::from_rgb(active_rgb.0, active_rgb.1, active_rgb.2);
    let hex_str = settings::format_hex_color(active_rgb.0, active_rgb.1, active_rgb.2);

    row(ui, p, label, |ui| {
        ui.spacing_mut().item_spacing.x = 8.;
        if slot.is_some()
            && ui
                .add(
                    egui::Button::new(
                        RichText::new(tr("Sıfırla", "Reset"))
                            .font(font_medium(12.))
                            .color(p.on_surface_variant),
                    )
                    .fill(p.surface_high)
                    .rounding(7.),
                )
                .clicked()
        {
            *slot = None;
        }
        let pick_lbl = if is_open {
            tr("Kapat", "Done")
        } else {
            tr("Seç", "Pick")
        };
        if ui
            .add(
                egui::Button::new(
                    RichText::new(pick_lbl)
                        .font(font_medium(12.))
                        .color(if is_open { p.on_primary } else { p.on_surface }),
                )
                .fill(if is_open { p.primary } else { p.surface_high })
                .rounding(7.),
            )
            .clicked()
        {
            is_open = !is_open;
        }
        ui.label(
            RichText::new(if slot.is_some() { hex_str.as_str() } else { "Default" })
                .font(font_medium(12.))
                .color(p.on_surface_variant),
        );
        let (sw, sw_resp) = ui.allocate_exact_size(vec2(26., 22.), Sense::click());
        ui.painter().rect_filled(sw, 6., active_col);
        ui.painter().rect_stroke(
            sw,
            6.,
            egui::Stroke::new(1.0_f32, Palette::alpha(p.outline_variant, 200)),
        );
        if sw_resp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            is_open = !is_open;
        }
    });

    ui.data_mut(|d| d.insert_temp(open_id, is_open));

    if !is_open {
        return;
    }

    // Store persistent HSV state per picker so Hue stays stable even at black/white/grey!
    let hsv_id = egui::Id::new(("color_picker_hsv", id_key));
    let hex_buf_id = egui::Id::new(("color_picker_hex", id_key));
    let (mut hue, mut sat, mut val) = ui.data_mut(|d| {
        d.get_temp::<(f32, f32, f32)>(hsv_id)
            .unwrap_or_else(|| ui_theme::rgb_to_hsv(active_rgb.0, active_rgb.1, active_rgb.2))
    });

    let mut changed = false;

    egui::Frame::none()
        .fill(p.surface_container)
        .stroke(egui::Stroke::new(1.0_f32, p.outline_variant))
        .rounding(12.)
        .inner_margin(egui::Margin::same(12.))
        .show(ui, |ui| {
            let total_w = ui.available_width().clamp(260., 460.);
            ui.set_width(total_w);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("Colour picker  ·  {label}"))
                        .font(font_medium(13.5))
                        .color(p.on_surface),
                );
            });
            ui.add_space(8.);

            // Main row: Left live color preview block + Right 2D Saturation/Value gradient square
            let box_h = 152.0_f32;
            let preview_w = (total_w * 0.30).clamp(84., 140.);
            let sv_w = (total_w - preview_w).max(140.);
            let (full_rect, _) = ui.allocate_exact_size(vec2(preview_w + sv_w, box_h), Sense::hover());

            let preview_rect = Rect::from_min_size(full_rect.min, vec2(preview_w, box_h));
            let sv_rect = Rect::from_min_size(
                egui::pos2(preview_rect.right(), full_rect.top()),
                vec2(sv_w, box_h),
            );

            // Paint solid left preview swatch
            let cur_rgb = ui_theme::hsv_to_rgb(hue, sat, val);
            let cur_col = Color32::from_rgb(cur_rgb.0, cur_rgb.1, cur_rgb.2);
            ui.painter().rect_filled(preview_rect, 0., cur_col);

            // Paint 2D Saturation/Value gradient mesh on the right
            let hue_rgb = ui_theme::hsv_to_rgb(hue, 1.0, 1.0);
            let hue_col = Color32::from_rgb(hue_rgb.0, hue_rgb.1, hue_rgb.2);
            let cols = 16usize;
            let rows = 12usize;
            let mut mesh = egui::epaint::Mesh::default();
            for iy in 0..=rows {
                let fy = iy as f32 / rows as f32;
                let v = 1.0 - fy;
                for ix in 0..=cols {
                    let fx = ix as f32 / cols as f32;
                    let s = fx;
                    let (r, g, b) = ui_theme::hsv_to_rgb(hue, s, v);
                    mesh.colored_vertex(
                        egui::pos2(sv_rect.left() + fx * sv_rect.width(), sv_rect.top() + fy * sv_rect.height()),
                        Color32::from_rgb(r, g, b),
                    );
                }
            }
            for iy in 0..rows {
                for ix in 0..cols {
                    let i0 = (iy * (cols + 1) + ix) as u32;
                    let i1 = i0 + 1;
                    let i2 = i0 + (cols + 1) as u32;
                    let i3 = i2 + 1;
                    mesh.add_triangle(i0, i1, i3);
                    mesh.add_triangle(i0, i3, i2);
                }
            }
            ui.painter().add(egui::Shape::mesh(mesh));

            // Interact with SV gradient
            let sv_resp = ui.interact(sv_rect, ui.id().with(("sv_pad", id_key)), Sense::click_and_drag());
            if sv_resp.dragged() || sv_resp.clicked() {
                if let Some(pos) = sv_resp.interact_pointer_pos() {
                    sat = ((pos.x - sv_rect.left()) / sv_rect.width()).clamp(0.0, 1.0);
                    val = (1.0 - (pos.y - sv_rect.top()) / sv_rect.height()).clamp(0.0, 1.0);
                    changed = true;
                }
            }
            let _ = sv_resp.on_hover_cursor(egui::CursorIcon::Crosshair);

            // White circular selector ring inside SV gradient
            let sel_pos = egui::pos2(
                sv_rect.left() + sat * sv_rect.width(),
                sv_rect.top() + (1.0 - val) * sv_rect.height(),
            );
            ui.painter()
                .circle_stroke(sel_pos, 9.0, egui::Stroke::new(1.5_f32, Color32::from_black_alpha(150)));
            ui.painter()
                .circle_stroke(sel_pos, 8.0, egui::Stroke::new(2.0_f32, Color32::WHITE));

            ui.add_space(12.);

            // Bottom rainbow Hue slider bar with circular pure-hue thumb (matching reference!)
            let slider_h = 22.0_f32;
            let (slider_outer, slider_resp) =
                ui.allocate_exact_size(vec2(total_w, slider_h), Sense::click_and_drag());
            let track_h = 6.0_f32;
            let track_pad = 10.0_f32;
            let track_rect = Rect::from_min_max(
                egui::pos2(slider_outer.left() + track_pad, slider_outer.center().y - track_h * 0.5),
                egui::pos2(slider_outer.right() - track_pad, slider_outer.center().y + track_h * 0.5),
            );
            let mut h_mesh = egui::epaint::Mesh::default();
            let stops = [
                (0.00_f32, Color32::from_rgb(255, 0, 0)),
                (0.166, Color32::from_rgb(255, 255, 0)),
                (0.333, Color32::from_rgb(0, 255, 0)),
                (0.500, Color32::from_rgb(0, 255, 255)),
                (0.666, Color32::from_rgb(0, 0, 255)),
                (0.833, Color32::from_rgb(255, 0, 255)),
                (1.000, Color32::from_rgb(255, 0, 0)),
            ];
            for (i, (t, col)) in stops.iter().enumerate() {
                let x = track_rect.left() + t * track_rect.width();
                h_mesh.colored_vertex(egui::pos2(x, track_rect.top()), *col);
                h_mesh.colored_vertex(egui::pos2(x, track_rect.bottom()), *col);
                if i > 0 {
                    let b = (i as u32 - 1) * 2;
                    h_mesh.add_triangle(b, b + 2, b + 3);
                    h_mesh.add_triangle(b, b + 3, b + 1);
                }
            }
            ui.painter().add(egui::Shape::mesh(h_mesh));

            if slider_resp.dragged() || slider_resp.clicked() {
                if let Some(pos) = slider_resp.interact_pointer_pos() {
                    let t = ((pos.x - track_rect.left()) / track_rect.width()).clamp(0.0, 1.0);
                    hue = t * 360.0;
                    changed = true;
                }
            }
            let _ = slider_resp.on_hover_cursor(egui::CursorIcon::PointingHand);

            let thumb_x = track_rect.left() + (hue / 360.0).clamp(0.0, 1.0) * track_rect.width();
            let thumb_c = egui::pos2(thumb_x, slider_outer.center().y);
            ui.painter().circle_filled(thumb_c, 9.5, hue_col);
            ui.painter()
                .circle_stroke(thumb_c, 9.5, egui::Stroke::new(2.0_f32, Color32::WHITE));

            ui.add_space(6.);

            // Hex input row
            let mut hex_buf = ui.data_mut(|d| {
                if changed {
                    let (r, g, b) = ui_theme::hsv_to_rgb(hue, sat, val);
                    settings::format_hex_color(r, g, b)
                } else {
                    d.get_temp::<String>(hex_buf_id).unwrap_or_else(|| hex_str.clone())
                }
            });
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("HEX")
                        .font(font_bold(11.5))
                        .color(p.on_surface_variant),
                );
                let te = ui.add(
                    egui::TextEdit::singleline(&mut hex_buf)
                        .desired_width(92.0)
                        .hint_text("#RRGGBB"),
                );
                if te.changed() {
                    if let Some((r, g, b)) = settings::parse_hex_color(&hex_buf) {
                        (hue, sat, val) = ui_theme::rgb_to_hsv(r, g, b);
                        *slot = Some(settings::format_hex_color(r, g, b));
                    }
                }
                if changed {
                    let (r, g, b) = ui_theme::hsv_to_rgb(hue, sat, val);
                    let f = settings::format_hex_color(r, g, b);
                    hex_buf = f.clone();
                    *slot = Some(f);
                }
            });
            ui.data_mut(|d| {
                d.insert_temp(hsv_id, (hue, sat, val));
                d.insert_temp(hex_buf_id, hex_buf);
            });
        });
    ui.add_space(6.);
}

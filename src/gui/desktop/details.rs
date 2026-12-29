use super::*;

// Preserve original indices so filtered chapter actions always address the right file.
fn chapter_indices<'a>(
    names: impl Iterator<Item = &'a str>,
    query: &str,
    oldest_first: bool,
    mut include: impl FnMut(&str) -> bool,
) -> Vec<usize> {
    let needle = query.trim().to_lowercase();
    let mut ids: Vec<_> = names
        .enumerate()
        .filter(|(_, name)| {
            (needle.is_empty() || name.to_lowercase().contains(&needle)) && include(name)
        })
        .map(|(idx, _)| idx)
        .collect();
    if !oldest_first {
        ids.reverse()
    }
    ids
}

#[derive(Default, PartialEq, Eq, Clone, Copy)]
enum Filter {
    #[default]
    All,
    Unread,
    Read,
    Downloaded,
}

#[derive(Default)]
pub(in crate::gui) struct ChapterList {
    query: String,
    filter: Filter,
    synopsis: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Start {
    First,
    Resume(usize, usize),
    Next(usize),
    Reread,
}

impl Start {
    fn target(self) -> (usize, usize) {
        match self {
            Self::First | Self::Reread => (0, 0),
            Self::Resume(i, page) => (i, page),
            Self::Next(i) => (i, 0),
        }
    }
}

// The primary action always follows reading order, independent of visible rows.
fn reading_start(progress: &[Option<&ProgressEntry>]) -> Start {
    let Some((i, entry)) = progress
        .iter()
        .enumerate()
        .filter_map(|(i, e)| e.map(|e| (i, e)))
        .max_by_key(|(_, e)| e.at)
    else {
        return Start::First;
    };
    if !progress_is_completed(entry) {
        return Start::Resume(i, entry.page);
    }
    for j in (i + 1..progress.len()).chain(0..i) {
        match progress[j] {
            Some(e) if progress_is_completed(e) => continue,
            Some(e) => return Start::Resume(j, e.page),
            None => return Start::Next(j),
        }
    }
    Start::Reread
}

fn chapter_title(name: &str) -> &str {
    // Webtoons sometimes repeats the same number, e.g. "Episode 7 (ch. 7)".
    if let Some((label, number)) = name.strip_suffix(')').and_then(|n| n.rsplit_once(" (ch. ")) {
        if !number.is_empty()
            && label.split_whitespace().last() == Some(number)
            && number.parse::<f64>().is_ok()
        {
            return label;
        }
    }
    name
}

fn is_markdown_rule(line: &str) -> bool {
    let t = line.trim();
    t.len() >= 3 && (t.chars().all(|c| c == '-') || t.chars().all(|c| c == '*') || t.chars().all(|c| c == '_'))
}

fn append_markdown_inline(
    job: &mut egui::text::LayoutJob,
    text: &str,
    size: f32,
    line_height: f32,
    p: &Palette,
) {
    let reg = egui::TextFormat {
        font_id: font_regular(size),
        color: p.on_surface,
        line_height: Some(line_height),
        ..Default::default()
    };
    let bold = egui::TextFormat {
        font_id: font_bold(size),
        color: p.on_surface,
        line_height: Some(line_height),
        ..Default::default()
    };
    let italic = egui::TextFormat {
        font_id: font_regular(size),
        color: p.on_surface_variant,
        italics: true,
        line_height: Some(line_height),
        ..Default::default()
    };
    let link = egui::TextFormat {
        font_id: font_medium(size),
        color: p.primary,
        line_height: Some(line_height),
        ..Default::default()
    };

    let mut rest = text;
    while !rest.is_empty() {
        // Bold: **text** or __text__
        if let Some(after) = rest.strip_prefix("**").or_else(|| rest.strip_prefix("__")) {
            let delim = if rest.starts_with("**") { "**" } else { "__" };
            if let Some(end) = after.find(delim) {
                let inner = &after[..end];
                if !inner.is_empty() {
                    job.append(inner, 0.0, bold.clone());
                }
                rest = &after[end + 2..];
                continue;
            }
        }
        // Markdown link: [label](url)
        if let Some(after_open) = rest.strip_prefix('[') {
            if let Some(close_br) = after_open.find("](") {
                let after_mid = &after_open[close_br + 2..];
                if let Some(close_paren) = after_mid.find(')') {
                    let label = &after_open[..close_br];
                    if !label.is_empty() {
                        job.append(label, 0.0, link.clone());
                    }
                    rest = &after_mid[close_paren + 1..];
                    continue;
                }
            }
        }
        // Italic: *text* (single asterisk not followed by space)
        if let Some(after) = rest.strip_prefix('*') {
            if !after.starts_with(' ') && !after.starts_with('*') {
                if let Some(end) = after.find('*') {
                    let inner = &after[..end];
                    if !inner.is_empty() {
                        job.append(inner, 0.0, italic.clone());
                        rest = &after[end + 1..];
                        continue;
                    }
                }
            }
        }
        // Consume plain text up to the next special character (UTF-8 char-boundary safe)
        let first_len = rest.chars().next().map_or(1, char::len_utf8);
        let next_special = rest[first_len..]
            .find(|c| c == '*' || c == '_' || c == '[')
            .map(|i| i + first_len)
            .unwrap_or(rest.len());
        job.append(&rest[..next_special], 0.0, reg.clone());
        rest = &rest[next_special..];
    }
}

fn build_markdown_preview_job(
    description: &str,
    size: f32,
    line_height: f32,
    wrap_width: f32,
    max_rows: usize,
    p: &Palette,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = wrap_width;
    job.wrap.max_rows = max_rows.max(1);
    let mut first = true;
    for raw_line in description.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || is_markdown_rule(trimmed) {
            continue;
        }
        if !first {
            job.append(
                "\n",
                0.0,
                egui::TextFormat {
                    font_id: font_regular(size),
                    color: p.on_surface,
                    line_height: Some(line_height),
                    ..Default::default()
                },
            );
        }
        first = false;
        let cleaned = trimmed
            .strip_prefix("### ")
            .or_else(|| trimmed.strip_prefix("## "))
            .or_else(|| trimmed.strip_prefix("# "))
            .unwrap_or(trimmed);
        if let Some(item) = cleaned.strip_prefix("- ").or_else(|| cleaned.strip_prefix("* ")) {
            job.append(
                "• ",
                0.0,
                egui::TextFormat {
                    font_id: font_bold(size),
                    color: p.primary,
                    line_height: Some(line_height),
                    ..Default::default()
                },
            );
            append_markdown_inline(&mut job, item, size, line_height, p);
        } else {
            append_markdown_inline(&mut job, cleaned, size, line_height, p);
        }
    }
    job
}

// Keep long descriptions readable without pushing the actions or chapters off screen.
fn show_synopsis(ctx: &Context, p: &Palette, description: &str) -> bool {
    let screen = ctx.screen_rect();
    let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
    egui::Area::new("synopsis_backdrop".into())
        .order(egui::Order::Middle)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let (r, response) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter()
                .rect_filled(r, 0., Color32::from_black_alpha(164));
            close |= response.clicked();
        });
    egui::Area::new("synopsis_body".into())
        .order(egui::Order::Foreground)
        .anchor(Align2::CENTER_CENTER, vec2(0., 0.))
        .show(ctx, |ui| {
            let modal_w = (screen.width() * 0.64).clamp(620., 920.);
            egui::Frame::none()
                .fill(p.surface_container)
                .stroke(egui::Stroke::new(1.0, Palette::alpha(p.outline_variant, 180)))
                .inner_margin(28.)
                .rounding(16.)
                .show(ui, |ui| {
                    ui.set_width(modal_w);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(tr("Özet", "Synopsis"))
                                .font(font_bold(22.))
                                .color(p.on_surface),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            close |=
                                icon_button(ui, p, Icon::Close, tr("Kapat", "Close")).clicked();
                        });
                    });
                    ui.add_space(12.);
                    ScrollArea::vertical()
                        .max_height(screen.height() * 0.78)
                        .show(ui, |ui| {
                            let wrap_w = (ui.available_width() - 14.).max(200.);
                            let mut prev_blank = false;
                            for raw_line in description.lines() {
                                let trimmed = raw_line.trim();
                                if trimmed.is_empty() {
                                    if !prev_blank {
                                        ui.add_space(8.);
                                        prev_blank = true;
                                    }
                                    continue;
                                }
                                prev_blank = false;
                                if is_markdown_rule(trimmed) {
                                    ui.add_space(6.);
                                    divider(ui, p);
                                    ui.add_space(6.);
                                    continue;
                                }
                                let (heading, content) = if let Some(h) = trimmed.strip_prefix("### ") {
                                    (Some(16.5), h)
                                } else if let Some(h) = trimmed.strip_prefix("## ") {
                                    (Some(18.), h)
                                } else if let Some(h) = trimmed.strip_prefix("# ") {
                                    (Some(19.5), h)
                                } else {
                                    (None, trimmed)
                                };
                                let mut job = egui::text::LayoutJob::default();
                                job.wrap.max_width = wrap_w;
                                if let Some(hsize) = heading {
                                    job.append(
                                        content,
                                        0.0,
                                        egui::TextFormat {
                                            font_id: font_bold(hsize),
                                            color: p.on_surface,
                                            line_height: Some(hsize + 8.),
                                            ..Default::default()
                                        },
                                    );
                                } else if let Some(item) = content
                                    .strip_prefix("- ")
                                    .or_else(|| content.strip_prefix("* "))
                                {
                                    job.append(
                                        "  •  ",
                                        0.0,
                                        egui::TextFormat {
                                            font_id: font_bold(15.5),
                                            color: p.primary,
                                            line_height: Some(24.),
                                            ..Default::default()
                                        },
                                    );
                                    append_markdown_inline(&mut job, item, 15.5, 24., p);
                                } else {
                                    append_markdown_inline(&mut job, content, 15.5, 24., p);
                                }
                                ui.label(job);
                            }
                        });
                });
        });
    !close
}

impl ChapterList {
    fn toolbar(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        downloads: bool,
        oldest: &mut bool,
        available_sources: &[String],
        excluded_sources: &mut HashSet<String>,
        reduce: bool,
    ) -> bool {
        let before = (self.filter, *oldest);
        let before_excluded = excluded_sources.len();
        let mut changed = false;
        ui.horizontal(|ui| {
            for (filter, label) in [
                (Filter::All, tr("Tüm bölümler", "All chapters")),
                (Filter::Unread, tr("Okunmamış", "Unread")),
                (Filter::Read, tr("Okundu", "Read")),
                (Filter::Downloaded, tr("İndirilen", "Downloaded")),
            ] {
                if filter == Filter::Downloaded && !downloads {
                    continue;
                }
                if tab(ui, p, label, self.filter == filter, reduce) {
                    self.filter = filter
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let order = if *oldest {
                    tr("Önce eski", "Oldest first")
                } else {
                    tr("Önce yeni", "Newest first")
                };
                let width = if ui.available_width() < 384. {
                    42.
                } else {
                    169.
                };
                options::panel(ui, p, Icon::Sort, order, false, width, 218., |ui| {
                    options::choices(
                        ui,
                        p,
                        tr("Sıralama", "Chapter order"),
                        oldest,
                        &[
                            (false, tr("Önce yeni", "Newest first")),
                            (true, tr("Önce eski", "Oldest first")),
                        ],
                        1,
                    );
                });
                if before.1 != *oldest {
                    ui.memory_mut(|m| m.close_popup());
                }
                if !available_sources.is_empty() {
                    let excluded_count = available_sources
                        .iter()
                        .filter(|s| excluded_sources.contains(s.as_str()))
                        .count();
                    let sources_label = if excluded_count > 0 {
                        crate::trf!("Kaynaklar ({excluded_count})", "Sources ({excluded_count})")
                    } else {
                        tr("Kaynaklar", "Sources").to_owned()
                    };
                    let sw = if ui.available_width() < 420. {
                        42.
                    } else if excluded_count > 0 {
                        148.
                    } else {
                        128.
                    };
                    options::panel(
                        ui,
                        p,
                        Icon::Filter,
                        &sources_label,
                        excluded_count > 0,
                        sw,
                        248.,
                        |ui| {
                            ui.add_space(4.);
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(tr("Kaynaklar", "Sources"))
                                        .font(font_medium(14.))
                                        .color(p.on_surface),
                                );
                                if excluded_count > 0 {
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        let (rr, rresp) = ui.allocate_exact_size(
                                            vec2(54., 22.),
                                            Sense::click(),
                                        );
                                        ui.painter().text(
                                            rr.center(),
                                            Align2::CENTER_CENTER,
                                            tr("Sıfırla", "Reset"),
                                            font_medium(12.),
                                            if rresp.hovered() { p.primary } else { p.on_surface_variant },
                                        );
                                        if rresp
                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                            .clicked()
                                        {
                                            excluded_sources.clear();
                                            changed = true;
                                        }
                                    });
                                }
                            });
                            ui.add_space(4.);
                            for source in available_sources {
                                let is_excluded = excluded_sources.contains(source.as_str());
                                let w = ui.available_width();
                                let (r, resp) =
                                    ui.allocate_exact_size(vec2(w, 32.), Sense::click());
                                if resp.hovered() {
                                    ui.painter().rect_filled(r, 6., p.surface_highest);
                                }
                                let box_rect = Rect::from_center_size(
                                    r.left_center() + vec2(14., 0.),
                                    vec2(16., 16.),
                                );
                                if is_excluded {
                                    ui.painter().rect_filled(
                                        box_rect,
                                        3.5,
                                        Palette::alpha(p.error, 45),
                                    );
                                    ui.painter().rect_stroke(
                                        box_rect,
                                        3.5,
                                        egui::Stroke::new(1.5, p.error),
                                    );
                                    let d = 3.8;
                                    let c = box_rect.center();
                                    ui.painter().line_segment(
                                        [c + vec2(-d, -d), c + vec2(d, d)],
                                        egui::Stroke::new(1.7, p.error),
                                    );
                                    ui.painter().line_segment(
                                        [c + vec2(d, -d), c + vec2(-d, d)],
                                        egui::Stroke::new(1.7, p.error),
                                    );
                                } else {
                                    ui.painter().rect_stroke(
                                        box_rect,
                                        3.5,
                                        egui::Stroke::new(1.4, p.outline_variant),
                                    );
                                }
                                let text_rect = Rect::from_min_max(
                                    egui::pos2(r.left() + 30., r.top()),
                                    egui::pos2(r.right() - 6., r.bottom()),
                                );
                                let shown = ui_theme::ellipsize(
                                    ui.ctx(),
                                    source,
                                    &font_regular(13.5),
                                    text_rect.width().max(24.),
                                );
                                let galley = ui.painter().layout_no_wrap(
                                    shown,
                                    font_regular(13.5),
                                    if is_excluded {
                                        p.on_surface_variant
                                    } else {
                                        p.on_surface
                                    },
                                );
                                let text_pos = egui::pos2(
                                    text_rect.left(),
                                    r.center().y - galley.size().y / 2.,
                                );
                                let galley_w = galley.size().x;
                                ui.painter().galley(text_pos, galley, Color32::TRANSPARENT);
                                if is_excluded {
                                    ui.painter().line_segment(
                                        [
                                            egui::pos2(text_rect.left(), r.center().y),
                                            egui::pos2(text_rect.left() + galley_w, r.center().y),
                                        ],
                                        egui::Stroke::new(1.2, p.on_surface_variant),
                                    );
                                }
                                if resp
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .on_hover_text(if is_excluded {
                                        tr("Göstermek için tıkla", "Click to include source")
                                    } else {
                                        tr("Gizlemek için tıkla", "Click to exclude source")
                                    })
                                    .clicked()
                                {
                                    if is_excluded {
                                        excluded_sources.remove(source.as_str());
                                    } else {
                                        excluded_sources.insert(source.clone());
                                    }
                                    changed = true;
                                }
                            }
                        },
                    );
                }
                let w = ui.available_width().min(296.) - 6.;
                ui.allocate_ui_with_layout(
                    vec2(w, 42.),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        changed = ui_theme::search_field(
                            ui,
                            p,
                            &mut self.query,
                            if w < 220. {
                                tr("Ara", "Search")
                            } else {
                                tr("Bölüm ara", "Search chapters")
                            },
                            w,
                        )
                        .changed();
                    },
                );
            });
        });
        ui.add_space(4.);
        divider(ui, p);
        changed || before != (self.filter, *oldest) || before_excluded != excluded_sources.len()
    }

    fn summary(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        manga: &MangaUi,
        cover: Option<&egui::TextureHandle>,
        start: Start,
        finished: usize,
        ordered_total: usize,
        first_chapter_idx: usize,
        loading: bool,
        saved: bool,
        web_url: Option<&str>,
        actions: &mut DetailActions,
    ) {
        let chapters = manga.chapters.as_deref().unwrap_or_default();
        let can_read = !loading && ordered_total > 0;
        let short = ui.available_height() < 525.;
        let h = if short {
            172.
        } else {
            (ui.available_height() * 0.36).clamp(218., 274.)
        };
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
        let hero_bg = r.expand2(vec2(16., 12.));
        ui_theme::paint_hero_backdrop(ui, p, hero_bg, None);
        let art = Rect::from_min_size(r.min, vec2(h / 1.42, h));
        ui_theme::paint_cover(ui, p, art, cover, &manga.name, 12.);
        let x = art.right() + if short { 20. } else { 28. };
        let width = r.right() - x;
        let at = |y| egui::pos2(x, r.top() + y);
        let title_size = if short || width < 520. { 25. } else { 32. };
        clipped(
            ui,
            at(title_size * 0.55),
            width,
            &manga.name,
            font_bold(title_size),
            p.on_surface,
        );
        let source = display_source_label(manga.source_label.trim_end_matches(" [APK]"));
        let byline = if manga.author.is_empty() {
            source
        } else {
            format!("{}   ·   {}", source, manga.author.replace(" ,", ","))
        };
        clipped(
            ui,
            at(title_size + 17.),
            width,
            &byline,
            font_regular(14.5),
            p.on_surface_variant,
        );
        let local = manga.path.to_string_lossy();
        let description = if manga.description.is_empty() {
            local.as_ref()
        } else {
            manga.description.trim()
        };
        let summary_y = title_size + if short { 32. } else { 40. };
        let lines = (((h - summary_y - 98.) / 19.).floor() as usize).min(4);
        if !description.is_empty() {
            let job = build_markdown_preview_job(
                description,
                15.,
                19.,
                width.min(755.),
                lines.max(1),
                p,
            );
            let body = ui.painter().layout_job(job);
            let more = body.elided || lines == 0;
            let mut y = summary_y;
            if lines > 0 {
                y += body.size().y + 3.;
                ui.painter().galley(at(summary_y), body, p.on_surface);
            }
            if more {
                let label = if lines == 0 {
                    tr("Özet", "Synopsis")
                } else {
                    tr("Devamını göster", "Show more")
                };
                let link =
                    ui.painter()
                        .text(at(y), Align2::LEFT_TOP, label, font_medium(13.5), p.primary);
                if ui
                    .interact(link.expand(3.), ui.id().with("synopsis"), Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    self.synopsis = true;
                }
            }
            if self.synopsis {
                self.synopsis = show_synopsis(ui.ctx(), p, description);
            }
        }
        if can_read || (loading && manga.chapter_count > 0) {
            let total = if loading {
                manga.chapter_count
            } else {
                ordered_total
            };
            let status = if finished == 0 && start == Start::First {
                chapters_total_label(total)
            } else {
                crate::trf!(
                    "{total} bölümden {finished} okundu",
                    "{finished} of {total} chapters read"
                )
            };
            let label = ui.painter().text(
                at(h - 69.),
                Align2::LEFT_CENTER,
                status,
                font_medium(13.),
                p.on_surface_variant,
            );
            if finished > 0 {
                let bar = Rect::from_min_size(
                    label.right_center() + vec2(14., -2.),
                    vec2((r.right() - label.right() - 16.).min(220.), 4.),
                );
                history::progress_line(ui, p, bar, finished, total);
            }
        }
        let (i, page) = match start {
            Start::First | Start::Reread => (first_chapter_idx, 0),
            Start::Resume(i, page) => (i, page),
            Start::Next(i) => (i, 0),
        };
        let chapter = chapters.get(i).map_or("", |c| chapter_title(&c.name));
        let label = match start {
            Start::First => tr("Okumaya başla", "Start reading").to_owned(),
            Start::Reread => tr("Yeniden oku", "Read again").to_owned(),
            Start::Resume(..) => crate::trf!("Devam et · {chapter}", "Continue · {chapter}"),
            Start::Next(_) => crate::trf!("Sıradaki · {chapter}", "Next · {chapter}"),
        };
        let mut buttons = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(Rect::from_min_max(at(h - 40.), r.max))
                .layout(Layout::left_to_right(Align::Center)),
        );
        let restart = matches!(start, Start::Resume(..) | Start::Next(_));
        let show_restart = restart && width > 604.;
        let max = width
            - if show_restart {
                401.
            } else if restart {
                310.
            } else {
                266.
            };
        let label = ui_theme::ellipsize(ui.ctx(), &label, &font_medium(14.), max.min(325.));
        if m3_button(
            &mut buttons,
            p,
            ButtonKind::Filled,
            &label,
            Some(Icon::Play),
            can_read,
        )
        .on_hover_text(chapter)
        .clicked()
        {
            actions.open = Some((i, page))
        }
        if saved {
            actions.remove = m3_button(
                &mut buttons,
                p,
                ButtonKind::Tonal,
                tr("Kitaplıkta", "In library"),
                Some(Icon::Check),
                true,
            )
            .on_hover_text(tr("Kitaplıktan çıkar", "Remove from library"))
            .clicked();
        } else {
            actions.add = m3_button(
                &mut buttons,
                p,
                ButtonKind::Tonal,
                tr("Kitaplığa ekle", "Add to library"),
                Some(Icon::Plus),
                true,
            )
            .clicked();
        }
        if restart {
            let reset = tr("Baştan oku", "Start over");
            let response = if show_restart {
                m3_button(&mut buttons, p, ButtonKind::Text, reset, None, true)
            } else {
                icon_button(&mut buttons, p, Icon::Refresh, reset)
            };
            if response.clicked() {
                actions.open = Some((first_chapter_idx, 0))
            }
        }
        if let Some(url) = web_url.filter(|u| !u.trim().is_empty()) {
            if m3_button(
                &mut buttons,
                p,
                ButtonKind::Text,
                "WebView",
                Some(Icon::Globe),
                true,
            )
            .on_hover_text(tr("WebView'da aç", "Open in WebView"))
            .clicked()
            {
                super::catalog::open_source_in_browser(url);
            }
        }
    }
}

impl ReaderApp {
    pub(in crate::gui) fn desktop_details(&mut self, ui: &mut Ui, ctx: &Context, idx: usize) {
        #[cfg(translation)]
        self.ensure_manga_chapter_translations(idx);
        if self.desktop.select_manga != Some(idx) {
            self.desktop.select_manga = Some(idx);
            self.desktop.chapter_select_mode = false;
            self.desktop.selected_chapters.clear();
        }
        if self.desktop.chapter_select_mode
            && !self.desktop.chapters.synopsis
            && ctx.input(|i| i.key_pressed(egui::Key::Escape))
        {
            self.desktop.chapter_select_mode = false;
            self.desktop.selected_chapters.clear();
        }
        let p = self.pal();
        let cover = self.cover_texture(ctx, idx);
        let manga = &self.mangas[idx];
        let saved = self.manga_in_library(manga);
        let loading = self.online_loading_chapters == Some(idx);
        let chapters = manga.chapters.as_deref().unwrap_or_default();
        let online = manga
            .online_source
            .as_deref()
            .is_some_and(|id| !id.is_empty());
        let downloads: HashSet<_> = self
            .downloaded
            .keys()
            .filter(|(title, _)| title == &manga.name)
            .map(|(_, n)| n.as_str())
            .collect();
        let history: HashMap<_, _> = self
            .progress
            .entries
            .iter()
            .filter(|((title, _), e)| {
                title == &manga.name && progress_entry_is_started(e.page, e.total)
            })
            .map(|((_, name), e)| (name.as_str(), e))
            .collect();
        let mut completed_by_number: HashMap<i64, &ProgressEntry> = HashMap::new();
        for ch in chapters {
            if ch.number_value.is_finite() && ch.number_value >= 0.0 {
                if let Some(e) = history.get(ch.name.as_str()).copied() {
                    if progress_is_completed(e) {
                        let key = chapter_number_key(ch.number_value);
                        completed_by_number
                            .entry(key)
                            .and_modify(|prev| {
                                if e.at > prev.at {
                                    *prev = e;
                                }
                            })
                            .or_insert(e);
                    }
                }
            }
        }
        let progress: Vec<_> = chapters
            .iter()
            .map(|c| {
                let exact = history.get(c.name.as_str()).copied();
                if exact.is_some_and(progress_is_completed) {
                    return exact;
                }
                if c.number_value.is_finite() && c.number_value >= 0.0 {
                    if let Some(&done) = completed_by_number.get(&chapter_number_key(c.number_value)) {
                        return Some(done);
                    }
                }
                exact
            })
            .collect();
        let manga_name = manga.name.clone();
        let mut available_sources: Vec<String> = {
            let mut set = HashSet::new();
            for ch in chapters {
                if let Some(s) = ch.scanlator.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    set.insert(s.to_string());
                }
            }
            let mut v: Vec<String> = set.into_iter().collect();
            v.sort_by_key(|s| s.to_lowercase());
            v
        };
        let ordered_ids = self.dedup_chapter_indices(idx);
        let ordered_progress: Vec<Option<&ProgressEntry>> =
            ordered_ids.iter().map(|&i| progress[i]).collect();
        let finished = ordered_progress
            .iter()
            .flatten()
            .filter(|e| progress_is_completed(e))
            .count();
        let first_chapter_idx = ordered_ids.first().copied().unwrap_or(0);
        let start = match reading_start(&ordered_progress) {
            Start::First => Start::First,
            Start::Reread => Start::Reread,
            Start::Resume(pos, page) => Start::Resume(ordered_ids[pos], page),
            Start::Next(pos) => Start::Next(ordered_ids[pos]),
        };
        let mut actions = DetailActions::default();
        let mut back = false;
        let mut retry = false;
        let rect = ui.available_rect_before_wrap();
        let mut ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect.shrink2(vec2(((rect.width() - 1100.) / 2.).max(0.), 0.))),
        );
        ui.horizontal(|ui| {
            let dest = match self.tab {
                Tab::Home => tr("Ana Sayfa", "Home"),
                Tab::Library => tr("Kitaplık", "Library"),
                Tab::Updates => tr("Güncellemeler", "Updates"),
                Tab::History => tr("Geçmiş", "History"),
                Tab::More | Tab::Browse => tr("Geri", "Back"),
            };
            back = m3_button(ui, &p, ButtonKind::Text, dest, Some(Icon::Back), true).clicked();
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if online
                    && m3_button(
                        ui,
                        &p,
                        ButtonKind::Text,
                        tr("Bölümleri indir", "Download chapters"),
                        Some(Icon::Download),
                        !loading && !chapters.is_empty(),
                    )
                    .clicked()
                {
                    self.batch_dialog = Some(idx);
                    self.batch_confirm = None;
                }
                if !chapters.is_empty()
                    && m3_button(
                        ui,
                        &p,
                        if self.desktop.chapter_select_mode {
                            ButtonKind::Tonal
                        } else {
                            ButtonKind::Text
                        },
                        if self.desktop.chapter_select_mode {
                            tr("Seçimi bitir", "Cancel selection")
                        } else {
                            tr("Bölüm seç", "Select chapters")
                        },
                        Some(if self.desktop.chapter_select_mode {
                            Icon::Close
                        } else {
                            Icon::Check
                        }),
                        !loading,
                    )
                    .clicked()
                {
                    self.desktop.chapter_select_mode = !self.desktop.chapter_select_mode;
                    if !self.desktop.chapter_select_mode {
                        self.desktop.selected_chapters.clear();
                    }
                }
                if !downloads.is_empty() {
                    actions.delete_all = m3_button(
                        ui,
                        &p,
                        ButtonKind::Text,
                        tr("İndirilenleri sil", "Delete downloads"),
                        Some(Icon::Trash),
                        true,
                    )
                    .clicked();
                }
            });
        });
        if back {
            self.close_details(ctx);
            return;
        }
        let source_base = manga
            .online_source
            .as_deref()
            .and_then(|sid| self.online_sources.iter().find(|s| s.id == sid))
            .map(|s| s.base_url.as_str());
        let manga_web_url =
            super::catalog::resolve_web_url(source_base, manga.online_url.as_deref());
        let choosing_order = ui.memory(|m| m.any_popup_open());
        let avail_h = ui.available_height();
        let download_states: Vec<Option<DownloadUiState>> = chapters
            .iter()
            .map(|ch| self.chapter_download_state(manga, ch))
            .collect();
        #[cfg(translation)]
        let translations: Vec<Option<ChapterTranslationInfo>> = chapters
            .iter()
            .map(|ch| self.chapter_translation_info_for(manga, ch))
            .collect();
        let page_error = self.page_error.clone();
        let loading_pages = self.loading_pages;
        let reduce_motion = self.settings.reduce_motion;
        let desktop = &mut self.desktop;
        ui.add_space(6.);
        ScrollArea::vertical()
            .id_salt(("details_unified", idx, &manga.name))
            .auto_shrink([false, false])
            .show(&mut ui, |ui| {
                let list = &mut desktop.chapters;
                ui.add_space(4.);
                list.summary(
                    ui,
                    &p,
                    manga,
                    cover.as_ref(),
                    start,
                    finished,
                    ordered_ids.len(),
                    first_chapter_idx,
                    loading,
                    saved,
                    manga_web_url.as_deref(),
                    &mut actions,
                );
                ui.add_space(if avail_h < 270. { 10. } else { 20. });
                let excluded_for_manga = desktop
                    .excluded_scanlators
                    .entry(manga_name.clone())
                    .or_default();
                let _reset = list.toolbar(
                    ui,
                    &p,
                    online || !downloads.is_empty() || list.filter == Filter::Downloaded,
                    &mut desktop.oldest_first,
                    &available_sources,
                    excluded_for_manga,
                    reduce_motion,
                );
                let _ = &mut available_sources;
                if loading {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        text(
                            ui,
                            tr("Bölümler yükleniyor…", "Loading chapters…"),
                            14.,
                            p.on_surface_variant,
                        );
                    });
                } else {
                    if let Some(error) = &page_error {
                        ui.add_space(8.);
                        text(ui, error, 14., p.error);
                        if online && chapters.is_empty() {
                            retry = m3_button(
                                ui,
                                &p,
                                ButtonKind::Tonal,
                                tr("Tekrar dene", "Retry"),
                                Some(Icon::Refresh),
                                true,
                            )
                            .clicked();
                        }
                    }
                    let all_source_ids = filtered_sorted_chapters(
                        chapters,
                        desktop.excluded_scanlators.get(&manga_name),
                    );
                    let needle = list.query.trim().to_lowercase();
                    let mut ids: Vec<usize> = all_source_ids
                        .into_iter()
                        .filter(|&i| {
                            let name = chapters[i].name.as_str();
                            let matches_query = needle.is_empty()
                                || name.to_lowercase().contains(&needle)
                                || chapters[i]
                                    .scanlator
                                    .as_deref()
                                    .is_some_and(|s| s.to_lowercase().contains(&needle));
                            let matches_filter = match list.filter {
                                Filter::All => true,
                                Filter::Read | Filter::Unread => {
                                    progress[i].is_some_and(progress_is_completed)
                                        == (list.filter == Filter::Read)
                                }
                                Filter::Downloaded => downloads.contains(name),
                            };
                            matches_query && matches_filter
                        })
                        .collect();
                    if !desktop.oldest_first {
                        ids.reverse();
                    }
                    if desktop.chapter_select_mode {
                        let visible_selected = ids
                            .iter()
                            .filter(|i| desktop.selected_chapters.contains(i))
                            .count();
                        let all_visible_selected = !ids.is_empty() && visible_selected == ids.len();
                        let total_selected = desktop.selected_chapters.len();
                        let has_selected_read = desktop.selected_chapters.iter().any(|&ci| {
                            progress
                                .get(ci)
                                .copied()
                                .flatten()
                                .is_some_and(progress_is_completed)
                        });
                        let has_selected_unread = desktop.selected_chapters.iter().any(|&ci| {
                            !progress
                                .get(ci)
                                .copied()
                                .flatten()
                                .is_some_and(progress_is_completed)
                        });
                        ui.add_space(6.);
                        egui::Frame::none()
                            .fill(p.surface_container)
                            .stroke(egui::Stroke::new(
                                1.0,
                                Palette::alpha(p.outline_variant, 160),
                            ))
                            .rounding(10.)
                            .inner_margin(egui::Margin::symmetric(12., 8.))
                            .show(ui, |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = vec2(8., 6.);
                                    let count_text = crate::trf!(
                                        "{total_selected} seçildi",
                                        "{total_selected} selected"
                                    );
                                    options::selection_count(ui, &p, &count_text, total_selected > 0);
                                    ui.add_space(4.);
                                    let sel_label = if all_visible_selected {
                                        tr("Tüm seçimi kaldır", "Unselect all")
                                    } else {
                                        tr("Tümünü seç", "Select all")
                                    };
                                    if m3_button(
                                        ui,
                                        &p,
                                        ButtonKind::Tonal,
                                        sel_label,
                                        None,
                                        !ids.is_empty(),
                                    )
                                    .clicked()
                                    {
                                        if all_visible_selected {
                                            for &i in &ids {
                                                desktop.selected_chapters.remove(&i);
                                            }
                                        } else {
                                            for &i in &ids {
                                                desktop.selected_chapters.insert(i);
                                            }
                                        }
                                    }
                                    if m3_button(
                                        ui,
                                        &p,
                                        ButtonKind::Tonal,
                                        tr("Seçimi tersine çevir", "Invert selection"),
                                        None,
                                        !ids.is_empty(),
                                    )
                                    .clicked()
                                    {
                                        for &i in &ids {
                                            if !desktop.selected_chapters.remove(&i) {
                                                desktop.selected_chapters.insert(i);
                                            }
                                        }
                                    }
                                    let mut apply_range = false;
                                    egui::Frame::none()
                                        .fill(p.surface_low)
                                        .stroke(egui::Stroke::new(1.0, p.outline_variant))
                                        .rounding(10.)
                                        .inner_margin(egui::Margin::symmetric(10., 0.))
                                        .show(ui, |ui| {
                                            ui.allocate_ui_with_layout(
                                                vec2(132., 38.),
                                                Layout::left_to_right(Align::Center),
                                                |ui| {
                                                    let te = ui.add(
                                                        egui::TextEdit::singleline(
                                                            &mut desktop.chapter_range_input,
                                                        )
                                                        .hint_text(
                                                            RichText::new("e.g. 1,13,45-60")
                                                                .color(Palette::alpha(p.on_surface_variant, 175)),
                                                        )
                                                        .desired_width(132.)
                                                        .frame(false)
                                                        .font(font_regular(13.5)),
                                                    );
                                                    if te.lost_focus()
                                                        && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                                    {
                                                        apply_range = true;
                                                    }
                                                },
                                            );
                                        });
                                    let has_range = !desktop.chapter_range_input.trim().is_empty();
                                    if m3_button(
                                        ui,
                                        &p,
                                        ButtonKind::Tonal,
                                        tr("Seç", "Select"),
                                        None,
                                        has_range && !ids.is_empty(),
                                    )
                                    .clicked()
                                    {
                                        apply_range = true;
                                    }
                                    if apply_range {
                                        let ranges = parse_chapter_ranges(&desktop.chapter_range_input);
                                        if !ranges.is_empty() {
                                            for &i in &ids {
                                                let num = chapters[i].number_value;
                                                if num.is_finite()
                                                    && num >= 0.0
                                                    && ranges.iter().any(|&(lo, hi)| {
                                                        num >= lo - 1e-6 && num <= hi + 1e-6
                                                    })
                                                {
                                                    desktop.selected_chapters.insert(i);
                                                }
                                            }
                                            desktop.chapter_range_input.clear();
                                        }
                                    }
                                    if total_selected == 0 || has_selected_unread {
                                        if m3_button(
                                            ui,
                                            &p,
                                            ButtonKind::Filled,
                                            tr("Okundu işaretle", "Mark as read"),
                                            Some(Icon::Check),
                                            has_selected_unread,
                                        )
                                        .clicked()
                                        {
                                            let mut chosen: Vec<usize> =
                                                desktop.selected_chapters.iter().copied().collect();
                                            chosen.sort_unstable();
                                            actions.mark_read = chosen;
                                            desktop.selected_chapters.clear();
                                            desktop.chapter_select_mode = false;
                                        }
                                    }
                                    if has_selected_read {
                                        if m3_button(
                                            ui,
                                            &p,
                                            ButtonKind::Filled,
                                            tr("Okunmadı işaretle", "Mark as unread"),
                                            Some(Icon::Close),
                                            true,
                                        )
                                        .clicked()
                                        {
                                            let mut chosen: Vec<usize> =
                                                desktop.selected_chapters.iter().copied().collect();
                                            chosen.sort_unstable();
                                            actions.mark_unread = chosen;
                                            desktop.selected_chapters.clear();
                                            desktop.chapter_select_mode = false;
                                        }
                                    }
                                    if online
                                        && m3_button(
                                            ui,
                                            &p,
                                            ButtonKind::Filled,
                                            tr("İndir", "Download"),
                                            Some(Icon::Download),
                                            total_selected > 0,
                                        )
                                        .clicked()
                                    {
                                        let mut chosen: Vec<usize> =
                                            desktop.selected_chapters.iter().copied().collect();
                                        chosen.sort_unstable();
                                        actions.batch_download = chosen;
                                        desktop.selected_chapters.clear();
                                        desktop.chapter_select_mode = false;
                                    }
                                    ui.with_layout(
                                        Layout::right_to_left(Align::Center),
                                        |ui| {
                                            if icon_button(
                                                ui,
                                                &p,
                                                Icon::Close,
                                                tr("Seçimden çık", "Exit selection"),
                                            )
                                            .clicked()
                                            {
                                                desktop.selected_chapters.clear();
                                                desktop.chapter_select_mode = false;
                                            }
                                        },
                                    );
                                });
                            });
                        ui.add_space(4.);
                    }
                    if ids.is_empty() && page_error.is_none() {
                        ui.add_space(18.);
                        ui.vertical_centered(|ui| {
                            let msg = if chapters.is_empty() {
                                tr("Bölüm yok", "No chapters available")
                            } else if list.query.trim().is_empty() && list.filter == Filter::Downloaded {
                                tr("İndirilmiş bölüm yok", "No downloaded chapters")
                            } else {
                                tr("Eşleşme yok", "No matching chapters")
                            };
                            text(ui, msg, 15., p.on_surface_variant);
                            if !chapters.is_empty()
                                && m3_button(
                                    ui,
                                    &p,
                                    ButtonKind::Text,
                                    tr("Tüm bölümler", "Show all chapters"),
                                    None,
                                    true,
                                )
                                .clicked()
                            {
                                list.query.clear();
                                list.filter = Filter::All;
                                if let Some(ex) = desktop.excluded_scanlators.get_mut(&manga_name) {
                                    ex.clear();
                                }
                            }
                        });
                    }
                    ui.spacing_mut().item_spacing.y = 0.;
                    let list_top = ui.cursor().top();
                    let clip = ui.clip_rect();
                    let first_row = (((clip.min.y - list_top) / ROW_HEIGHT).floor().max(0.0) as usize)
                        .min(ids.len());
                    let last_row = (((clip.max.y - list_top) / ROW_HEIGHT).ceil().max(0.0) as usize)
                        .min(ids.len());
                    if first_row > 0 {
                        ui.add_space(first_row as f32 * ROW_HEIGHT);
                    }
                    for &i in &ids[first_row..last_row] {
                        let chapter = &chapters[i];
                        #[cfg(translation)]
                        let translation = translations[i];
                        #[cfg(not(translation))]
                        let translation = None;
                        let selection = if desktop.chapter_select_mode {
                            Some(desktop.selected_chapters.contains(&i))
                        } else {
                            None
                        };
                        let (open, action, row_resp) = chapter_row(
                            ui,
                            &p,
                            chapter,
                            progress[i],
                            loading_pages == Some((idx, i)),
                            i,
                            download_states[i],
                            translation,
                            selection,
                        );
                        let is_read = progress[i].is_some_and(progress_is_completed);
                        let can_dl = online
                            && matches!(
                                download_states[i],
                                Some(DownloadUiState::Available) | Some(DownloadUiState::Failed)
                            );
                        let is_row_selected = desktop.chapter_select_mode
                            && desktop.selected_chapters.contains(&i);
                        row_resp.context_menu(|ui| {
                            options::context_menu_body(ui, 168.0, |ui| {
                                let (sel_icon, sel_label) = if is_row_selected {
                                    (Icon::Close, tr("Seçimi kaldır", "Unselect"))
                                } else {
                                    (Icon::Check, tr("Seç", "Select"))
                                };
                                if options::menu_item(ui, &p, sel_icon, sel_label, false, true) {
                                    if is_row_selected {
                                        desktop.selected_chapters.remove(&i);
                                    } else {
                                        desktop.chapter_select_mode = true;
                                        desktop.selected_chapters.insert(i);
                                    }
                                    ui.close_menu();
                                }
                                let (m_icon, m_label) = if is_read {
                                    (Icon::Close, tr("Okunmadı işaretle", "Mark as unread"))
                                } else {
                                    (Icon::Check, tr("Okundu işaretle", "Mark as read"))
                                };
                                if options::menu_item(ui, &p, m_icon, m_label, false, true) {
                                    if is_read {
                                        actions.mark_unread.push(i);
                                    } else {
                                        actions.mark_read.push(i);
                                    }
                                    ui.close_menu();
                                }
                                if online {
                                    if options::menu_item(
                                        ui,
                                        &p,
                                        Icon::Download,
                                        tr("İndir", "Download"),
                                        false,
                                        can_dl,
                                    ) {
                                        actions.download = Some(i);
                                        ui.close_menu();
                                    }
                                }
                            });
                        });
                        if choosing_order {
                            continue;
                        }
                        if desktop.chapter_select_mode {
                            if open {
                                if !desktop.selected_chapters.remove(&i) {
                                    desktop.selected_chapters.insert(i);
                                }
                            }
                        } else {
                            match action {
                                Some(ChapterRowAction::Download) => actions.download = Some(i),
                                Some(ChapterRowAction::Delete) => actions.delete = Some(i),
                                Some(ChapterRowAction::Translate) => actions.translate = Some(i),
                                Some(ChapterRowAction::DeleteTranslation) => {
                                    actions.delete_translation = Some(i)
                                }
                                None => {}
                            }
                            if open {
                                actions.open = Some((
                                    i,
                                    progress[i]
                                        .filter(|e| !progress_is_completed(e))
                                        .map_or(0, |e| e.page),
                                ))
                            }
                        }
                    }
                    if last_row < ids.len() {
                        ui.add_space((ids.len() - last_row) as f32 * ROW_HEIGHT);
                    }
                    ui.add_space(16.);
                }
            });
        if retry {
            self.page_error = None;
            self.mangas[idx].chapters = None;
            self.ensure_online_chapters(ctx, idx);
        }
        self.finish_details(ctx, idx, actions);
    }
}


fn parse_chapter_ranges(input: &str) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    for part in input.split([',', ';']) {
        let token = part.trim();
        if token.is_empty() {
            continue;
        }
        let normalized = token.replace('–', "-");
        if let Some((a, b)) = normalized.split_once('-') {
            if let (Ok(lo), Ok(hi)) = (a.trim().parse::<f64>(), b.trim().parse::<f64>()) {
                if lo.is_finite() && hi.is_finite() {
                    out.push((lo.min(hi), lo.max(hi)));
                }
            }
        } else if let Ok(n) = normalized.parse::<f64>() {
            if n.is_finite() {
                out.push((n, n));
            }
        }
    }
    out
}

pub(in crate::gui) const ROW_HEIGHT: f32 = 48.;

pub(in crate::gui) fn chapter_content(
    ui: &Ui,
    p: &Palette,
    rect: Rect,
    chapter: &ChapterUi,
    entry: Option<&ProgressEntry>,
    loading: bool,
    download: Option<DownloadUiState>,
    translation: Option<ChapterTranslationInfo>,
    response: &egui::Response,
    selection: Option<bool>,
) {
    let pen = ui.painter();
    let complete = entry.is_some_and(progress_is_completed);
    let partial = entry.filter(|_| !complete);
    let active = response.hovered() || response.has_focus();
    let y = rect.center().y;
    let leading = Rect::from_center_size(rect.left_center() + vec2(20., 0.), vec2(19., 19.));
    if let Some(checked) = selection {
        let box_rect = Rect::from_center_size(leading.center(), vec2(18., 18.));
        if checked {
            pen.rect_filled(box_rect, 4.5, p.primary);
            paint_icon(
                pen,
                Rect::from_center_size(box_rect.center(), vec2(13., 13.)),
                Icon::Check,
                p.on_primary,
                2.2,
            );
        } else {
            pen.rect_stroke(
                box_rect,
                4.5,
                egui::Stroke::new(
                    1.6,
                    if active { p.primary } else { p.outline_variant },
                ),
            );
        }
    } else if active || partial.is_some() {
        paint_icon(pen, leading, Icon::Play, p.primary, 2.);
    } else if complete {
        paint_icon(pen, leading, Icon::Check, p.on_surface_variant, 2.);
    } else {
        pen.circle_filled(leading.center(), 3.5, p.primary);
    }
    let mut right = rect.right() - 12.;
    let mut label = |s: &str, color| {
        let r = pen.text(
            egui::pos2(right, y),
            Align2::RIGHT_CENTER,
            s,
            font_regular(13.5),
            color,
        );
        right = r.left() - 22.;
    };
    match download {
        Some(DownloadUiState::Done) => label(tr("İndirildi", "Downloaded"), p.primary),
        Some(DownloadUiState::Queued) => label(tr("Sırada", "Queued"), p.on_surface_variant),
        Some(DownloadUiState::Failed) => label(tr("Tekrar dene", "Retry"), p.error),
        Some(DownloadUiState::Downloading(..)) => {
            label(tr("İndiriliyor", "Downloading"), p.primary)
        }
        _ => {}
    }
    if let Some(info) = translation.filter(|info| {
        info.total > 0 && (info.translated > 0 || info.active || info.failed > 0)
    }) {
        let text = if info.failed > 0 {
            crate::trf!(
                "{}/{} çevrildi · {} kaldı · {} hata",
                "{}/{} translated · {} left · {} failed",
                info.translated,
                info.total,
                info.remaining(),
                info.failed
            )
        } else {
            crate::trf!(
                "{}/{} çevrildi · {} kaldı",
                "{}/{} translated · {} left",
                info.translated,
                info.total,
                info.remaining()
            )
        };
        label(&text, p.on_surface_variant);
    }
    if loading {
        label(tr("Yükleniyor…", "Loading…"), p.primary)
    } else if chapter.error.is_some() {
        label(crate::i18n::t("okunamıyor"), p.error)
    } else if chapter.pages_loaded && chapter.pages.is_empty() {
        label(crate::i18n::t("sayfa yok"), p.error)
    } else if let Some(e) = partial {
        label(
            &crate::trf!("Sayfa {} / {}", "Page {} / {}", e.page + 1, e.total),
            p.primary,
        );
        if right - rect.left() > 372. {
            right -= 88.;
            history::progress_line(
                ui,
                p,
                Rect::from_min_size(egui::pos2(right, y - 2.), vec2(96., 4.)),
                e.page + 1,
                e.total,
            );
            right -= 16.;
        }
    } else if complete {
        label(tr("Okundu", "Read"), p.on_surface_variant)
    } else if chapter.pages_loaded {
        label(
            &crate::trf!("{} sayfa", "{} pages", chapter.pages.len()),
            p.on_surface_variant,
        )
    }
    if let Some(scan) = chapter
        .scanlator
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if right - rect.left() > 320. {
            let short_scan = ui_theme::ellipsize(ui.ctx(), scan, &font_regular(12.5), 140.);
            let r = pen.text(
                egui::pos2(right, y),
                Align2::RIGHT_CENTER,
                short_scan,
                font_regular(12.5),
                Palette::alpha(p.on_surface_variant, 185),
            );
            right = r.left() - 18.;
        }
    }
    let title = chapter_title(&chapter.name);
    let font = if complete {
        font_regular(15.)
    } else {
        font_medium(15.)
    };
    let color = if active || partial.is_some() {
        p.primary
    } else if complete {
        p.on_surface_variant
    } else {
        p.on_surface
    };
    let shown = ui_theme::ellipsize(ui.ctx(), title, &font, (right - rect.left() - 42.).max(16.));
    if shown != title || chapter.error.is_some() {
        response
            .clone()
            .on_hover_text(chapter.error.as_ref().unwrap_or(&chapter.name));
    }
    pen.text(
        rect.left_center() + vec2(42., 0.),
        Align2::LEFT_CENTER,
        shown,
        font,
        color,
    );
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filtering_and_reordering_keep_chapter_identity() {
        let titles = ["Vol 1", "Extra", "Vol 2", "Vol 3"];
        let visible = chapter_indices(titles.into_iter(), " vOL ", false, |name| name != "Vol 2");
        assert_eq!(visible, [3, 0]);
        assert_eq!(
            chapter_indices(titles.into_iter(), "vol", true, |_| true),
            [0, 2, 3]
        );
    }

    #[test]
    fn primary_action_follows_progress_even_when_reading_out_of_order() {
        let done = ProgressEntry {
            page: 11,
            total: 12,
            at: 20,
        };
        let partial = ProgressEntry {
            page: 3,
            total: 12,
            at: 30,
        };
        let earlier = ProgressEntry { at: 10, ..done };
        assert_eq!(reading_start(&[None, None]), Start::First);
        assert_eq!(
            reading_start(&[Some(&done), Some(&partial), None]),
            Start::Resume(1, 3)
        );
        assert_eq!(
            reading_start(&[Some(&done), Some(&earlier), None]),
            Start::Next(2)
        );
        assert_eq!(
            reading_start(&[Some(&earlier), None, Some(&done)]),
            Start::Next(1)
        );
        assert_eq!(
            reading_start(&[Some(&partial), Some(&ProgressEntry { at: 40, ..done })]),
            Start::Resume(0, 3)
        );
        assert_eq!(reading_start(&[Some(&earlier), Some(&done)]), Start::Reread);
    }

    #[test]
    fn retains_distinct_episode_and_chapter_numbers() {
        assert_eq!(chapter_title("Episode 7 (ch. 7)"), "Episode 7");
        for name in [
            "Special (ch. 0)",
            "Episode 17 (ch. 7)",
            "Episode 1 (ch. 1.5)",
            "Intro",
        ] {
            assert_eq!(chapter_title(name), name);
        }
    }

    #[test]
    fn find_shortcut_filters_chapters_in_the_toolbar() {
        let ctx = Context::default();
        ui_theme::install_fonts(&ctx);
        let p = palette(&AppSettings {
            desktop: true,
            ..Default::default()
        });
        let mut list = ChapterList::default();
        let mut oldest = false;
        let mut frame = |events| {
            let _ = ctx.run(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let mut excl = HashSet::new();
                        list.toolbar(ui, &p, true, &mut oldest, &[], &mut excl, true);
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
        frame(vec![egui::Event::Text("52".into())]);
        assert_eq!(list.query, "52");
    }

    #[test]
    fn markdown_synopsis_handles_multibyte_utf8() {
        let p = palette(&AppSettings {
            desktop: true,
            ..Default::default()
        });
        let text = "★★★★☆ 8.55\n**Year:** 2018 · **Views:** 7.9M\n---\n- 일렉시드\n*Italic* [Link](https://example.com)";
        let job = build_markdown_preview_job(text, 15., 19., 400., 4, &p);
        assert!(job.text.contains("★★★★☆ 8.55"));
        assert!(job.text.contains("Year: 2018"));
        assert!(!job.text.contains("**"));
        assert!(!job.text.contains("---"));
    }

    #[test]
    fn dedup_orders_decimals_and_respects_excluded_scanlators() {
        let mk = |name: &str, num: f64, scan: &str| ChapterUi {
            path: PathBuf::new(),
            name: name.to_string(),
            pages: Vec::new(),
            error: None,
            online_url: None,
            online_memo: String::new(),
            pages_loaded: false,
            volume: None,
            number: Some(num.to_string()),
            number_value: num,
            scanlator: Some(scan.to_string()),
        };
        let chapters = vec![
            mk("Ch 3 (A)", 3.0, "GroupA"),
            mk("Ch 1 (A)", 1.0, "GroupA"),
            mk("Ch 1 (B)", 1.0, "GroupB"),
            mk("Ch 1.5 (A)", 1.5, "GroupA"),
            mk("Ch 1.1 (B)", 1.1, "GroupB"),
            mk("Ch 2 (A)", 2.0, "GroupA"),
            mk("Ch 2 (B)", 2.0, "GroupB"),
            mk("Ch 1.2 (A)", 1.2, "GroupA"),
            mk("Ch 3 (B)", 3.0, "GroupB"),
        ];
        let dl = HashSet::new();
        let started = HashSet::new();
        // List shows all chapters from all non-excluded sources
        let all_shown = filtered_sorted_chapters(&chapters, None);
        assert_eq!(all_shown.len(), chapters.len());

        // Reading deduplicates decimals in exact order & sticks to preferred scanlator ("GroupB")
        // until GroupB runs out, then falls back to GroupA for 1.2 / 1.5.
        let ordered_b = dedup_ordered_chapters(&chapters, None, Some("GroupB"), &started, &dl);
        let names_b: Vec<&str> = ordered_b.iter().map(|&i| chapters[i].name.as_str()).collect();
        assert_eq!(
            names_b,
            vec!["Ch 1 (B)", "Ch 1.1 (B)", "Ch 1.2 (A)", "Ch 1.5 (A)", "Ch 2 (B)", "Ch 3 (B)"]
        );

        let mut excluded = HashSet::new();
        excluded.insert("GroupA".to_string());
        let filtered = dedup_ordered_chapters(&chapters, Some(&excluded), None, &started, &dl);
        let names: Vec<&str> = filtered.iter().map(|&i| chapters[i].name.as_str()).collect();
        assert_eq!(names, vec!["Ch 1 (B)", "Ch 1.1 (B)", "Ch 2 (B)", "Ch 3 (B)"]);
    }
}

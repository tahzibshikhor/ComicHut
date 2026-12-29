use super::*;
use egui::{pos2, Stroke};

pub(super) enum TitleAction {
    Continue,
    Remove,
    ToggleSelect,
    EnterSelect,
}

pub(super) fn title_card(
    ui: &mut Ui,
    p: &Palette,
    r: Rect,
    rows: &[Reading<'_>],
    source: &str,
    now: u64,
    selection: Option<bool>,
) -> Option<TitleAction> {
    let row = &rows[0];
    let id = ui.id().with(("series_card", row.title));
    let select_mode = selection.is_some();
    let is_selected = selection == Some(true);

    let pen = ui.painter();
    let remove_rect = Rect::from_center_size(r.right_center() - vec2(26., 0.), vec2(36., 36.));
    let cont_w = 108.;
    let cont_h = 34.;
    let cont_rect = Rect::from_center_size(
        pos2(remove_rect.left() - 10. - cont_w / 2., r.center().y),
        vec2(cont_w, cont_h),
    );

    let (card_resp, cont_resp, del_resp) = if select_mode {
        let resp = ui
            .interact(r, id.with("sel"), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        (resp, None, None)
    } else {
        let main_rect = Rect::from_min_max(r.min, pos2((cont_rect.left() - 8.).max(r.left() + 1.), r.max.y));
        let card_resp = ui
            .interact(main_rect, id.with("main"), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let cont_resp = ui
            .interact(cont_rect, id.with("cont"), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let del_resp = ui
            .interact(remove_rect, id.with("del"), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        (card_resp, Some(cont_resp), Some(del_resp))
    };

    let hovered = card_resp.hovered()
        || cont_resp.as_ref().is_some_and(|x| x.hovered())
        || del_resp.as_ref().is_some_and(|x| x.hovered());
    let bg = if is_selected {
        Palette::alpha(p.primary_container, if hovered { 215 } else { 175 })
    } else if hovered {
        p.surface_high
    } else {
        p.surface_container
    };
    pen.rect_filled(r, 10., bg);
    if is_selected {
        pen.rect_stroke(r.shrink(0.5), 10., Stroke::new(1.5, p.primary));
    }

    let text_left_offset = if select_mode { 108. } else { 79. };
    if let Some(checked) = selection {
        let box_rect = Rect::from_center_size(r.left_center() + vec2(22., 0.), vec2(20., 20.));
        if checked {
            pen.rect_filled(box_rect, 5., p.primary);
            paint_icon(
                pen,
                Rect::from_center_size(box_rect.center(), vec2(14., 14.)),
                Icon::Check,
                p.on_primary,
                2.2,
            );
        } else {
            pen.rect_stroke(
                box_rect,
                5.,
                Stroke::new(1.6, if hovered { p.primary } else { p.outline_variant }),
            );
        }
    }

    let finished = progress_is_completed(row.entry);
    let shown = row.entry.page.saturating_add(1).min(row.entry.total);
    let prog_text = if finished {
        tr("Tamamlandı", "Finished").to_owned()
    } else {
        crate::trf!("Sayfa {} / {}", "Page {} / {}", shown, row.entry.total)
    };
    let read_ago = age(now, row.entry.at);
    let source_clean = source.split(" [").next().unwrap_or(source);
    let meta = if source_clean.is_empty() {
        format!("{prog_text}  ·  {read_ago}")
    } else {
        format!("{source_clean}  ·  {prog_text}  ·  {read_ago}")
    };

    let right_limit = if select_mode {
        r.right() - 18.
    } else {
        cont_rect.left() - 16.
    };
    let start_x = r.left() + text_left_offset;
    let avail_w = (right_limit - start_x).max(40.);

    let title_font = font_bold(16.5);
    pen.text(
        pos2(start_x, r.center().y - 21.),
        Align2::LEFT_CENTER,
        ui_theme::ellipsize(ui.ctx(), row.title, &title_font, avail_w),
        title_font,
        p.on_surface,
    );
    let ch_font = font_medium(13.5);
    pen.text(
        pos2(start_x, r.center().y + 1.),
        Align2::LEFT_CENTER,
        ui_theme::ellipsize(ui.ctx(), row.chapter, &ch_font, avail_w),
        ch_font,
        p.primary,
    );
    let meta_font = font_regular(12.5);
    pen.text(
        pos2(start_x, r.center().y + 21.),
        Align2::LEFT_CENTER,
        ui_theme::ellipsize(ui.ctx(), &meta, &meta_font, avail_w),
        meta_font,
        p.on_surface_variant,
    );

    let mut action = None;
    if let (Some(cresp), Some(dresp)) = (cont_resp, del_resp) {
        let c_bg = if cresp.hovered() {
            Palette::mix(p.primary, Color32::WHITE, if p.is_dark { 0.12 } else { 0.08 })
        } else {
            p.primary
        };
        pen.rect_filled(cont_rect, 8., c_bg);
        paint_icon(
            pen,
            Rect::from_center_size(cont_rect.left_center() + vec2(18., 0.), vec2(15., 15.)),
            Icon::Play,
            p.on_primary,
            2.0,
        );
        pen.text(
            cont_rect.left_center() + vec2(32., 0.),
            Align2::LEFT_CENTER,
            tr("Devam et", "Continue"),
            font_medium(13.5),
            p.on_primary,
        );
        if dresp.hovered() {
            pen.circle_filled(remove_rect.center(), 17., Palette::alpha(p.error, 30));
        }
        paint_icon(
            pen,
            Rect::from_center_size(remove_rect.center(), vec2(17., 17.)),
            Icon::Trash,
            if dresp.hovered() {
                p.error
            } else {
                p.on_surface_variant
            },
            1.7,
        );
        if dresp
            .on_hover_text(tr("Geçmişten kaldır", "Remove from history"))
            .clicked()
        {
            action = Some(TitleAction::Remove);
        } else if cresp
            .on_hover_text(crate::trf!("Devam et · {}", "Continue · {}", row.chapter))
            .clicked()
            || card_resp.clicked()
        {
            action = Some(TitleAction::Continue);
        }
    } else if card_resp.clicked() {
        action = Some(TitleAction::ToggleSelect);
    }

    card_resp.context_menu(|ui| {
        options::context_menu_body(ui, 192.0, |ui| {
                let (sel_icon, sel_label) = if is_selected {
                    (Icon::Close, tr("Seçimi kaldır", "Unselect"))
                } else {
                    (Icon::Check, tr("Seç", "Select"))
                };
                if options::menu_item(ui, p, sel_icon, sel_label, false, true) {
                    action = Some(if select_mode {
                        TitleAction::ToggleSelect
                    } else {
                        TitleAction::EnterSelect
                    });
                    ui.close_menu();
                }
                if options::menu_item(ui, p, Icon::Play, tr("Devam et", "Continue"), false, true) {
                    action = Some(TitleAction::Continue);
                    ui.close_menu();
                }
                options::menu_divider(ui, p);
                if options::menu_item(
                    ui,
                    p,
                    Icon::Trash,
                    tr("Geçmişten kaldır", "Remove from history"),
                    true,
                    true,
                ) {
                    action = Some(TitleAction::Remove);
                    ui.close_menu();
                }
        });
    });

    action
}

pub(super) enum Action {
    Open,
    Remove,
    ToggleSelect,
    EnterSelect,
}

pub(super) fn chapter_row(
    ui: &mut Ui,
    p: &Palette,
    r: Rect,
    row: &Reading<'_>,
    grouping: HistoryGrouping,
    view: HistoryView,
    now: u64,
    selection: Option<bool>,
) -> Option<Action> {
    let id = ui.id().with((row.title, row.chapter));
    let select_mode = selection.is_some();
    let is_selected = selection == Some(true);
    let remove = Rect::from_center_size(r.right_center() - vec2(22., 0.), vec2(40., 40.));
    let read = if select_mode {
        r
    } else {
        Rect::from_min_max(r.min, pos2(remove.left() - 2., r.bottom()))
    };
    let open = ui
        .interact(read, id.with("read"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let delete = if select_mode {
        None
    } else {
        Some(
            ui.interact(remove, id.with("remove"), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand),
        )
    };
    let pen = ui.painter();
    let finished = progress_is_completed(row.entry);
    let grouped = grouping == HistoryGrouping::Title;
    let first = r.left() + if select_mode { 42. } else if grouped { 79. } else { 13. };
    let y = r.center().y;
    let row_hovered = open.hovered() || delete.as_ref().is_some_and(|d| d.hovered());
    if is_selected {
        pen.rect_filled(
            r.shrink2(vec2(0., 1.)),
            6.,
            Palette::alpha(p.primary_container, if row_hovered { 190 } else { 140 }),
        );
    } else if row_hovered {
        pen.rect_filled(r.shrink2(vec2(0., 1.)), 6., p.surface_high);
    }
    if let Some(checked) = selection {
        let box_rect = Rect::from_center_size(r.left_center() + vec2(20., 0.), vec2(18., 18.));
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
                Stroke::new(1.6, if row_hovered { p.primary } else { p.outline_variant }),
            );
        }
    }
    pen.line_segment(
        [pos2(first, r.bottom()), r.right_bottom()],
        Stroke::new(1., Palette::alpha(p.outline_variant, 150)),
    );
    let when = r.right() - 111.;
    let progress = when
        - if grouping == HistoryGrouping::Date {
            85.
        } else {
            153.
        };
    let end = progress
        - if view != HistoryView::Finished && (grouped || r.width() > 780.) {
            161.
        } else {
            102.
        };
    let room = end - first;
    let chapter_x = if grouped { first } else { first + room * 0.46 };
    if !grouped {
        let font = font_medium(14.);
        pen.text(
            pos2(first, y),
            Align2::LEFT_CENTER,
            ui_theme::ellipsize(ui.ctx(), row.title, &font, chapter_x - first - 16.),
            font,
            p.on_surface,
        );
    }
    let font = font_regular(14.);
    pen.text(
        pos2(chapter_x, y),
        Align2::LEFT_CENTER,
        ui_theme::ellipsize(ui.ctx(), row.chapter, &font, end - chapter_x),
        font,
        if open.hovered() {
            p.primary
        } else {
            p.on_surface
        },
    );
    let shown = row.entry.page.saturating_add(1).min(row.entry.total);
    let label = if finished && view == HistoryView::Finished {
        crate::trf!("{} sayfa", "{} pages", row.entry.total)
    } else if finished {
        tr("Tamamlandı", "Finished").to_owned()
    } else {
        format!("{shown} / {}", row.entry.total)
    };
    let status = pen.text(
        pos2(progress, y),
        Align2::RIGHT_CENTER,
        label,
        font_regular(13.),
        if finished {
            p.on_surface_variant
        } else {
            p.primary
        },
    );
    if !finished && (grouped || r.width() > 780.) {
        progress_line(
            ui,
            p,
            Rect::from_center_size(pos2(status.left() - 41., y), vec2(58., 3.)),
            shown,
            row.entry.total,
        );
    }

    let date = if grouping == HistoryGrouping::Date {
        local_time(row.entry.at)
            .map(|dt| dt.format("%H:%M").to_string())
            .unwrap_or_else(|| "—".into())
    } else {
        age(now, row.entry.at)
    };
    pen.text(
        pos2(when, y),
        Align2::RIGHT_CENTER,
        date,
        font_regular(13.),
        p.on_surface_variant,
    );
    if !select_mode {
        paint_icon(
            pen,
            Rect::from_center_size(read.right_center() - vec2(21., 0.), vec2(19., 19.)),
            if finished { Icon::Refresh } else { Icon::Play },
            p.primary,
            1.9,
        );
        paint_icon(
            pen,
            Rect::from_center_size(remove.center(), vec2(17., 17.)),
            Icon::Trash,
            if delete.as_ref().is_some_and(|d| d.hovered()) {
                p.error
            } else {
                p.on_surface_variant
            },
            1.7,
        );
    }
    let verb = if finished {
        tr("Tekrar oku", "Read again")
    } else {
        tr("Devam et", "Continue")
    };
    let mut action = None;
    if let Some(d) = delete {
        if d.on_hover_text(tr("Geçmişten kaldır", "Remove from history"))
            .clicked()
        {
            action = Some(Action::Remove);
        }
    }
    if action.is_none()
        && open
            .clone()
            .on_hover_ui(|ui| {
                let timestamp = local_time(row.entry.at)
                    .map(|dt| dt.format("%Y-%m-%d  %H:%M").to_string())
                    .unwrap_or_else(|| "—".into());
                ui.label(format!(
                    "{}\n{}\n{timestamp}   ·   {verb}",
                    row.title, row.chapter
                ));
            })
            .clicked()
    {
        action = Some(if select_mode {
            Action::ToggleSelect
        } else {
            Action::Open
        });
    }
    open.context_menu(|ui| {
        options::context_menu_body(ui, 192.0, |ui| {
                let (sel_icon, sel_label) = if is_selected {
                    (Icon::Close, tr("Seçimi kaldır", "Unselect"))
                } else {
                    (Icon::Check, tr("Seç", "Select"))
                };
                if options::menu_item(ui, p, sel_icon, sel_label, false, true) {
                    action = Some(if select_mode {
                        Action::ToggleSelect
                    } else {
                        Action::EnterSelect
                    });
                    ui.close_menu();
                }
                if options::menu_item(ui, p, Icon::Play, verb, false, true) {
                    action = Some(Action::Open);
                    ui.close_menu();
                }
                options::menu_divider(ui, p);
                if options::menu_item(
                    ui,
                    p,
                    Icon::Trash,
                    tr("Geçmişten kaldır", "Remove from history"),
                    true,
                    true,
                ) {
                    action = Some(Action::Remove);
                    ui.close_menu();
                }
        });
    });
    action
}

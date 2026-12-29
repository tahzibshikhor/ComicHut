use super::*;
use egui::Stroke;

pub(super) fn action_button(
    ui: &mut Ui,
    p: &Palette,
    icon: Option<Icon>,
    label: &str,
    active: bool,
) -> egui::Response {
    let text_galley = ui.painter().layout_no_wrap(
        label.to_owned(),
        font_medium(13.5),
        if active { p.primary } else { p.on_surface },
    );
    let pad_l = if icon.is_some() { 38. } else { 15. };
    let width = (pad_l + text_galley.size().x + 15.).max(76.);
    let (r, response) = ui.allocate_exact_size(vec2(width, 41.), Sense::click());
    let pen = ui.painter();
    let color = if active { p.primary } else { p.on_surface };
    pen.rect_filled(
        r,
        8.,
        if active {
            p.primary_container
        } else if response.hovered() {
            p.surface_highest
        } else {
            p.surface_low
        },
    );
    pen.rect_stroke(
        r,
        8.,
        Stroke::new(1., if active { p.primary } else { p.outline_variant }),
    );
    if let Some(ic) = icon {
        paint_icon(
            pen,
            Rect::from_center_size(r.left_center() + vec2(20., 0.), vec2(18., 18.)),
            ic,
            color,
            1.85,
        );
    }
    pen.galley(
        egui::pos2(r.min.x + pad_l, r.center().y - text_galley.size().y * 0.5),
        text_galley,
        color,
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub(super) fn panel(
    ui: &mut Ui,
    p: &Palette,
    icon: Icon,
    label: &str,
    active: bool,
    width: f32,
    popup_width: f32,
    body: impl FnOnce(&mut Ui),
) {
    let (r, mut response) = ui.allocate_exact_size(vec2(width, 41.), Sense::click());
    let id = response.id.with("options");
    if response.clicked() {
        ui.memory_mut(|m| m.toggle_popup(id));
    }
    let open = ui.memory(|m| m.is_popup_open(id));
    let pen = ui.painter();
    let color = if active || open {
        p.primary
    } else {
        p.on_surface
    };
    pen.rect_filled(
        r,
        8.,
        if active || open {
            p.primary_container
        } else if response.hovered() {
            p.surface_highest
        } else {
            p.surface_low
        },
    );
    pen.rect_stroke(
        r,
        8.,
        Stroke::new(1., if open { p.primary } else { p.outline_variant }),
    );
    paint_icon(
        pen,
        Rect::from_center_size(r.left_center() + vec2(21., 0.), vec2(20., 20.)),
        icon,
        color,
        1.9,
    );
    if width > 50. {
        clipped(
            ui,
            r.left_center() + vec2(39., 0.),
            width - 66.,
            label,
            font_medium(13.5),
            color,
        );
        let c = r.right_center() - vec2(16., 0.);
        let d = if open { -1. } else { 1. };
        pen.add(egui::Shape::line(
            vec![
                c + vec2(-4., -2. * d),
                c + vec2(0., 2. * d),
                c + vec2(4., -2. * d),
            ],
            Stroke::new(1.7, p.on_surface_variant),
        ));
    }
    response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if !open {
        response.on_hover_text(label);
        return;
    }
    let height = (ui.ctx().screen_rect().bottom() - r.bottom() - 44.).max(125.);
    response.rect = Rect::from_min_size(
        r.right_bottom() + vec2(-popup_width, 6.),
        vec2(popup_width, 0.),
    );
    egui::popup::popup_below_widget(
        ui,
        id,
        &response,
        egui::popup::PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            ui.set_max_height(height);
            ui.spacing_mut().scroll.floating = false;
            ui.spacing_mut().item_spacing = vec2(6., 3.);
            ScrollArea::vertical()
                .id_salt(id)
                .max_height(height)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    egui::Frame::none().inner_margin(8.).show(ui, body);
                });
        },
    );
}

pub(super) fn choices<T: PartialEq + Clone>(
    ui: &mut Ui,
    p: &Palette,
    heading: &str,
    value: &mut T,
    options: &[(T, &str)],
    columns: usize,
) {
    if !heading.is_empty() {
        ui.add_space(5.);
        ui.label(
            RichText::new(heading)
                .font(font_medium(14.))
                .color(p.on_surface),
        );
        ui.add_space(3.);
    }
    let width = (ui.available_width() - 6. * (columns - 1) as f32) / columns as f32;
    for row in options.chunks(columns) {
        ui.horizontal(|ui| {
            for (key, label) in row {
                let (r, resp) = ui.allocate_exact_size(vec2(width, 32.), Sense::click());
                if resp.clicked() {
                    *value = key.clone();
                }
                let selected = *key == *value;
                let color = if selected {
                    p.primary
                } else if resp.hovered() {
                    p.on_surface
                } else {
                    p.on_surface_variant
                };
                if selected || resp.hovered() {
                    ui.painter().rect_filled(
                        r,
                        6.,
                        if selected {
                            p.primary_container
                        } else {
                            p.surface_highest
                        },
                    );
                }
                if selected {
                    paint_icon(
                        ui.painter(),
                        Rect::from_center_size(r.right_center() - vec2(16., 0.), vec2(17., 17.)),
                        Icon::Check,
                        color,
                        2.,
                    );
                }
                clipped(
                    ui,
                    r.left_center() + vec2(10., 0.),
                    width - 39.,
                    label,
                    font_regular(13.5),
                    color,
                );
                resp.on_hover_cursor(egui::CursorIcon::PointingHand);
            }
        });
    }
    ui.add_space(6.);
}

pub(super) fn sorting<T: PartialEq + Clone>(
    ui: &mut Ui,
    p: &Palette,
    width: f32,
    order: &mut T,
    descending: &mut bool,
    options: &[(T, &str)],
) {
    let key = options
        .iter()
        .find(|(key, _)| key == order)
        .map_or("", |(_, label)| *label);
    let label = if *order == options[0].0 {
        let direction = if *descending { "Z–A" } else { "A–Z" };
        if width < 160. {
            direction.into()
        } else {
            format!("{key}  {direction}")
        }
    } else {
        format!("{key}  {}", if *descending { "↓" } else { "↑" })
    };
    panel(
        ui,
        p,
        Icon::Sort,
        &label,
        *descending || *order != options[0].0,
        width,
        254.,
        |ui| {
            choices(ui, p, tr("Sırala", "Sort by"), order, options, 1);
            divider(ui, p);
            choices(
                ui,
                p,
                "",
                descending,
                &[
                    (false, tr("Artan", "Ascending")),
                    (true, tr("Azalan", "Descending")),
                ],
                1,
            );
        },
    );
}

pub(super) fn remove_filter(ui: &mut Ui, p: &Palette, label: &str) -> bool {
    let font = font_medium(13.);
    let galley = ui.painter().layout_no_wrap(
        ui_theme::ellipsize(ui.ctx(), label, &font, 155.),
        font,
        p.primary,
    );
    let (r, resp) = ui.allocate_exact_size(vec2(galley.size().x + 28., 25.), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(r, 5., p.primary_container);
    }
    ui.painter().galley(
        r.left_center() + vec2(4., -galley.size().y * 0.5),
        galley,
        p.primary,
    );
    paint_icon(
        ui.painter(),
        Rect::from_center_size(r.right_center() - vec2(11., 0.), vec2(15., 15.)),
        Icon::Close,
        p.primary,
        1.8,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

pub(super) fn selection_count(ui: &mut Ui, p: &Palette, text: &str, active: bool) {
    let color = if active {
        p.primary
    } else {
        p.on_surface_variant
    };
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font_medium(13.5), color);
    let (r, _) = ui.allocate_exact_size(vec2(galley.size().x + 4., 40.), Sense::hover());
    ui.painter().galley(
        egui::pos2(r.left(), r.center().y - galley.size().y * 0.5),
        galley,
        color,
    );
}

pub(super) fn context_menu_body(ui: &mut Ui, width: f32, body: impl FnOnce(&mut Ui)) {
    ui.set_min_width(width);
    ui.set_max_width(width);
    ui.set_width(width);
    ui.spacing_mut().item_spacing = vec2(0., 2.);
    egui::Frame::none()
        .inner_margin(egui::Margin::same(4.))
        .show(ui, |ui| {
            let inner = (width - 8.).max(100.);
            ui.set_min_width(inner);
            ui.set_max_width(inner);
            ui.set_width(inner);
            body(ui);
        });
}

pub(super) fn menu_item(
    ui: &mut Ui,
    p: &Palette,
    icon: Icon,
    label: &str,
    danger: bool,
    enabled: bool,
) -> bool {
    let w = ui.available_width();
    let (r, resp) = ui.allocate_exact_size(
        vec2(w, 34.),
        if enabled { Sense::click() } else { Sense::hover() },
    );
    let hovered = enabled && resp.hovered();
    if hovered {
        let bg = if danger {
            Palette::alpha(p.error, if p.is_dark { 38 } else { 26 })
        } else {
            p.surface_highest
        };
        ui.painter().rect_filled(r, 7., bg);
    }
    let icon_color = if !enabled {
        Palette::alpha(p.on_surface_variant, 110)
    } else if danger {
        p.error
    } else if hovered {
        p.primary
    } else {
        p.on_surface_variant
    };
    let text_color = if !enabled {
        Palette::alpha(p.on_surface_variant, 110)
    } else if danger {
        p.error
    } else {
        p.on_surface
    };
    paint_icon(
        ui.painter(),
        Rect::from_center_size(r.left_center() + vec2(18., 0.), vec2(16., 16.)),
        icon,
        icon_color,
        1.8,
    );
    ui.painter().text(
        r.left_center() + vec2(36., 0.),
        Align2::LEFT_CENTER,
        label,
        font_medium(13.5),
        text_color,
    );
    if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
    } else {
        false
    }
}

pub(super) fn menu_divider(ui: &mut Ui, p: &Palette) {
    ui.add_space(3.);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.), Sense::hover());
    ui.painter().rect_filled(r.shrink2(vec2(6., 0.)), 0., Palette::alpha(p.outline_variant, 160));
    ui.add_space(3.);
}

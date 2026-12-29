//! Library categories, Add-to-Library category picker, and Mihon-style source migration.
use super::*;
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

fn categories_path() -> Option<PathBuf> {
    progress_path().map(|p| p.with_file_name("categories.tsv"))
}

#[derive(Default, Clone)]
pub(in crate::gui) struct CategoryStore {
    pub names: Vec<String>,
    pub assignments: HashMap<String, Vec<String>>,
    /// Persisted active tab: None = All, Some("") = Uncategorized, Some(name) = Named(name)
    pub last_active: Option<String>,
}

impl CategoryStore {
    pub fn load() -> Self {
        let mut store = Self::default();
        let Some(path) = categories_path() else {
            return store;
        };
        let Ok(text) = fs::read_to_string(path) else {
            return store;
        };
        for line in text.lines() {
            if let Some(cat) = line.strip_prefix("CAT\t") {
                let c = cat.trim();
                if !c.is_empty() && !store.names.iter().any(|x| x.eq_ignore_ascii_case(c)) {
                    store.names.push(c.to_string());
                }
            } else if let Some(rest) = line.strip_prefix("MAP\t") {
                let mut parts = rest.splitn(2, '\t');
                let Some(manga) = parts.next().map(str::trim).filter(|s| !s.is_empty()) else {
                    continue;
                };
                let cats: Vec<String> = parts
                    .next()
                    .unwrap_or("")
                    .split('\u{1f}')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect();
                if !cats.is_empty() {
                    store.assignments.insert(manga.to_string(), cats);
                }
            } else if let Some(rest) = line.strip_prefix("ACTIVE\t") {
                if rest == "UNCATEGORIZED" {
                    store.last_active = Some(String::new());
                } else if let Some(cat_name) = rest.strip_prefix("CAT\t") {
                    let c = cat_name.trim();
                    if !c.is_empty() {
                        store.last_active = Some(c.to_string());
                    }
                } else {
                    store.last_active = None;
                }
            }
        }
        if let Some(active) = &store.last_active {
            if !active.is_empty() && !store.names.iter().any(|c| c == active) {
                store.last_active = None;
            }
        }
        store
    }

    pub fn save(&self) {
        let Some(path) = categories_path() else {
            return;
        };
        let mut out = String::new();
        for name in &self.names {
            let clean = name.replace(['\t', '\r', '\n', '\u{1f}'], " ");
            out.push_str("CAT\t");
            out.push_str(clean.trim());
            out.push('\n');
        }
        let mut keys: Vec<&String> = self.assignments.keys().collect();
        keys.sort();
        for manga in keys {
            if let Some(cats) = self.assignments.get(manga) {
                if cats.is_empty() {
                    continue;
                }
                let clean_m = manga.replace(['\t', '\r', '\n'], " ");
                out.push_str("MAP\t");
                out.push_str(clean_m.trim());
                out.push('\t');
                out.push_str(&cats.join("\u{1f}"));
                out.push('\n');
            }
        }
        match &self.last_active {
            None => out.push_str("ACTIVE\tALL\n"),
            Some(s) if s.is_empty() => out.push_str("ACTIVE\tUNCATEGORIZED\n"),
            Some(cat) => {
                out.push_str("ACTIVE\tCAT\t");
                out.push_str(cat.replace(['\t', '\r', '\n'], " ").trim());
                out.push('\n');
            }
        }
        if let Err(err) = storage::replace(&path, &out) {
            eprintln!("Cannot save {}: {err}", path.display());
        }
    }

    pub fn create(&mut self, raw: &str) -> Option<String> {
        let name = raw.replace(['\t', '\r', '\n', '\u{1f}'], " ");
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(existing) = self.names.iter().find(|c| c.eq_ignore_ascii_case(trimmed)) {
            return Some(existing.clone());
        }
        let created = trimmed.to_string();
        self.names.push(created.clone());
        self.save();
        Some(created)
    }

    pub fn delete(&mut self, name: &str) {
        self.names.retain(|c| c != name);
        for cats in self.assignments.values_mut() {
            cats.retain(|c| c != name);
        }
        self.assignments.retain(|_, cats| !cats.is_empty());
        if self.last_active.as_deref() == Some(name) {
            self.last_active = None;
        }
        self.save();
    }

    pub fn set_last_active(&mut self, active: Option<String>) {
        if self.last_active != active {
            self.last_active = active;
            self.save();
        }
    }

    pub fn set_for_manga(&mut self, manga_name: &str, mut cats: Vec<String>) {
        cats.retain(|c| self.names.iter().any(|existing| existing == c));
        cats.sort();
        cats.dedup();
        if cats.is_empty() {
            self.assignments.remove(manga_name);
        } else {
            self.assignments.insert(manga_name.to_string(), cats);
        }
        self.save();
    }

    pub fn get_for_manga(&self, manga_name: &str) -> Vec<String> {
        self.assignments.get(manga_name).cloned().unwrap_or_default()
    }

    pub fn has_category(&self, manga_name: &str, cat: &str) -> bool {
        self.assignments
            .get(manga_name)
            .is_some_and(|list| list.iter().any(|c| c == cat))
    }

    pub fn is_uncategorized(&self, manga_name: &str) -> bool {
        self.assignments
            .get(manga_name)
            .is_none_or(|list| list.is_empty())
    }

    pub fn remove_manga(&mut self, manga_name: &str) {
        if self.assignments.remove(manga_name).is_some() {
            self.save();
        }
    }

    pub fn count_in_category(&self, cat: &str) -> usize {
        self.assignments
            .values()
            .filter(|list| list.iter().any(|c| c == cat))
            .count()
    }
}

pub(super) struct CategoryPickerState {
    pub manga_indices: Vec<usize>,
    pub selected: HashSet<String>,
    pub new_name: String,
    pub opened_frame: u64,
    pub clear_select_on_save: bool,
}

pub(super) struct ManageCategoriesState {
    pub new_name: String,
    pub opened_frame: u64,
}

#[derive(Clone)]
pub(in crate::gui) struct PendingMigrationProgress {
    pub read_numbers: Vec<(f32, ProgressEntry)>,
    pub read_names: HashMap<String, ProgressEntry>,
}

pub(super) enum MigrateSearchStatus {
    Searching,
    Found {
        matches: Vec<crate::script::SearchResult>,
        chosen: usize,
    },
    NotFound,
    Error(String),
}

pub(super) struct MigrateItem {
    pub old_manga_idx: usize,
    pub old_name: String,
    pub old_source_label: String,
    pub status: MigrateSearchStatus,
}

pub(super) enum MigrateStep {
    SelectSource,
    Review {
        target_source_idx: usize,
        target_source_id: String,
        target_source_label: String,
        items: Vec<MigrateItem>,
        include_chapters: bool,
        include_category: bool,
        rx: Receiver<(usize, Result<Vec<crate::script::SearchResult>, String>)>,
        tx: Sender<(usize, Result<Vec<crate::script::SearchResult>, String>)>,
    },
}

pub(super) struct MigrateModalState {
    pub selected_indices: Vec<usize>,
    pub opened_frame: u64,
    pub step: MigrateStep,
}

/// Extract the primary numeric chapter number from a chapter title (e.g. "Chapter 42.5 - Foo" -> Some(42.5)).
pub(in crate::gui) fn extract_chapter_number(name: &str) -> Option<f32> {
    let lower = name.to_lowercase();
    for marker in [
        "chapter", "ch.", "ch ", "episode", "ep.", "ep ", "bölüm", "bolum", "#",
    ] {
        if let Some(pos) = lower.find(marker) {
            let after = &lower[pos + marker.len()..];
            if let Some(num) = first_number_in(after) {
                return Some(num);
            }
        }
    }
    first_number_in(&lower)
}

fn first_number_in(s: &str) -> Option<f32> {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() && !bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i >= bytes.len() {
        return None;
    }
    let start = i;
    let mut seen_dot = false;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_digit() {
            i += 1;
        } else if b == b'.' && !seen_dot && i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit() {
            seen_dot = true;
            i += 1;
        } else {
            break;
        }
    }
    s[start..i].parse::<f32>().ok()
}

fn rank_migration_matches(mut list: Vec<crate::script::SearchResult>, query: &str) -> Vec<crate::script::SearchResult> {
    let norm = |s: &str| -> String {
        s.chars()
            .filter(|c| c.is_alphanumeric() || c.is_whitespace())
            .flat_map(|c| c.to_lowercase())
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    let q = norm(query);
    list.sort_by_key(|item| {
        let t = norm(&item.title);
        if t == q {
            0usize
        } else if t.starts_with(&q) || q.starts_with(&t) {
            1
        } else if t.contains(&q) || q.contains(&t) {
            2
        } else {
            3
        }
    });
    list
}

impl ReaderApp {
    pub(in crate::gui) fn open_category_picker(&mut self, ctx: &Context, manga_idx: usize) {
        self.open_category_picker_many(ctx, vec![manga_idx], false);
    }

    pub(in crate::gui) fn open_category_picker_many(
        &mut self,
        ctx: &Context,
        manga_indices: Vec<usize>,
        clear_select_on_save: bool,
    ) {
        if manga_indices.is_empty() {
            return;
        }
        // Pre-select categories present on all selected comics (exact list when 1 comic)
        let mut iter = manga_indices.iter().filter_map(|&idx| {
            self.mangas.get(idx).map(|m| {
                self.desktop
                    .categories
                    .get_for_manga(&m.name)
                    .into_iter()
                    .collect::<HashSet<String>>()
            })
        });
        let selected = match iter.next() {
            Some(first) => iter.fold(first, |acc, set| acc.intersection(&set).cloned().collect()),
            None => HashSet::new(),
        };
        self.desktop.category_picker = Some(CategoryPickerState {
            manga_indices,
            selected,
            new_name: String::new(),
            opened_frame: ctx.cumulative_pass_nr(),
            clear_select_on_save,
        });
    }

    pub(in crate::gui) fn open_manage_categories(&mut self, ctx: &Context) {
        self.desktop.manage_categories = Some(ManageCategoriesState {
            new_name: String::new(),
            opened_frame: ctx.cumulative_pass_nr(),
        });
    }

    pub(in crate::gui) fn open_migrate_modal(&mut self, ctx: &Context, selected_indices: Vec<usize>) {
        if selected_indices.is_empty() {
            return;
        }
        self.desktop.migrate_modal = Some(MigrateModalState {
            selected_indices,
            opened_frame: ctx.cumulative_pass_nr(),
            step: MigrateStep::SelectSource,
        });
    }

    pub(in crate::gui) fn delete_selected_library_mangas(&mut self) {
        let selected: Vec<usize> = self.desktop.selected_library_mangas.iter().copied().collect();
        for idx in selected {
            if let Some(name) = self.mangas.get(idx).map(|m| m.name.clone()) {
                self.desktop.categories.remove_manga(&name);
            }
            self.remove_from_library(idx);
        }
        self.desktop.selected_library_mangas.clear();
        self.desktop.library_select_mode = false;
    }

    pub(in crate::gui) fn apply_pending_migration_progress(&mut self, manga_idx: usize) {
        let Some((name, key, chapters)) = self.mangas.get(manga_idx).and_then(|m| {
            let src = m.online_source.clone()?;
            let url = m.online_url.clone()?;
            let chs: Vec<(String, usize)> = m
                .chapters
                .as_ref()?
                .iter()
                .map(|c| (c.name.clone(), c.pages.len().max(1)))
                .collect();
            Some((m.name.clone(), (src, url), chs))
        }) else {
            return;
        };
        let Some(pending) = self.desktop.pending_migration_progress.remove(&key) else {
            return;
        };
        let mut applied = false;
        for (ch_name, ch_total) in chapters {
            if let Some(entry) = pending.read_names.get(&ch_name) {
                let total = entry.total.max(ch_total).max(1);
                let page = if progress_is_completed(entry) {
                    total.saturating_sub(1)
                } else {
                    entry.page.min(total.saturating_sub(1))
                };
                self.progress.set(&name, &ch_name, page, total);
                applied = true;
                continue;
            }
            if let Some(num) = extract_chapter_number(&ch_name) {
                if let Some((_, entry)) = pending
                    .read_numbers
                    .iter()
                    .find(|(n, _)| (*n - num).abs() < 0.001)
                {
                    let total = entry.total.max(ch_total).max(1);
                    let page = if progress_is_completed(entry) {
                        total.saturating_sub(1)
                    } else {
                        entry.page.min(total.saturating_sub(1))
                    };
                    self.progress.set(&name, &ch_name, page, total);
                    applied = true;
                }
            }
        }
        if applied {
            self.remember_source(manga_idx);
        }
    }

    pub(in crate::gui) fn library_ops_modals(&mut self, ctx: &Context, p: &Palette) {
        self.backup_and_ext_modals(ctx, p);
        self.draw_category_picker_modal(ctx, p);
        self.draw_manage_categories_modal(ctx, p);
        self.draw_migrate_modal(ctx, p);
    }

    fn draw_category_picker_modal(&mut self, ctx: &Context, p: &Palette) {
        let Some(mut state) = self.desktop.category_picker.take() else {
            return;
        };
        let targets: Vec<(usize, String, bool)> = state
            .manga_indices
            .iter()
            .filter_map(|&idx| {
                self.mangas
                    .get(idx)
                    .map(|m| (idx, m.name.clone(), self.manga_in_library(m)))
            })
            .collect();
        if targets.is_empty() {
            return;
        }
        let all_in_library = targets.iter().all(|(_, _, in_lib)| *in_lib);
        let subtitle = if targets.len() == 1 {
            targets[0].1.clone()
        } else {
            crate::trf!("{} seri seçili", "{} comics selected", targets.len())
        };

        let screen = ctx.screen_rect();
        let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let mut confirm = false;
        let can_dismiss = ctx.cumulative_pass_nr() > state.opened_frame + 1;

        egui::Area::new(egui::Id::new("category-picker-backdrop"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (rect, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter()
                    .rect_filled(rect, 0.0, Color32::from_black_alpha(150));
                if can_dismiss && resp.clicked() {
                    close = true;
                }
            });

        let dialog_w = (screen.width() - 48.0).clamp(320.0, 440.0);
        egui::Area::new(egui::Id::new("category-picker-dialog"))
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(p.surface_container)
                    .stroke(egui::Stroke::new(1.0, p.outline_variant))
                    .rounding(egui::Rounding::same(16.0))
                    .inner_margin(egui::Margin::same(20.0))
                    .show(ui, |ui| {
                        ui.set_width(dialog_w);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(tr("Kategori seç", "Select categories"))
                                    .font(font_bold(18.0))
                                    .color(p.on_surface),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if icon_button(ui, p, Icon::Close, tr("Kapat", "Close")).clicked() {
                                    close = true;
                                }
                            });
                        });
                        ui.label(
                            RichText::new(&subtitle)
                                .font(font_regular(13.0))
                                .color(p.on_surface_variant),
                        );
                        ui.add_space(12.0);

                        if self.desktop.categories.names.is_empty() {
                            ui.label(
                                RichText::new(tr(
                                    "Henüz kategori yok. Aşağıdan oluşturabilir veya doğrudan kitaplığa ekleyebilirsiniz.",
                                    "No categories yet. Create one below or add directly to Library.",
                                ))
                                .font(font_regular(13.0))
                                .color(p.on_surface_variant),
                            );
                        } else {
                            ScrollArea::vertical()
                                .id_salt("category_picker_scroll")
                                .max_height(220.0)
                                .show(ui, |ui| {
                                    for cat in self.desktop.categories.names.clone() {
                                        let mut checked = state.selected.contains(&cat);
                                        let resp = ui.checkbox(
                                            &mut checked,
                                            RichText::new(&cat)
                                                .font(font_medium(14.0))
                                                .color(p.on_surface),
                                        );
                                        if resp.changed() {
                                            if checked {
                                                state.selected.insert(cat);
                                            } else {
                                                state.selected.remove(&cat);
                                            }
                                        }
                                        ui.add_space(4.0);
                                    }
                                });
                        }

                        ui.add_space(12.0);
                        divider(ui, p);
                        ui.add_space(10.0);

                        ui.horizontal(|ui| {
                            let input_w = (ui.available_width() - 96.0).max(140.0);
                            let edit = ui.add_sized(
                                vec2(input_w, 34.0),
                                egui::TextEdit::singleline(&mut state.new_name)
                                    .hint_text(tr("Yeni kategori...", "New category..."))
                                    .margin(egui::Margin::symmetric(10.0, 7.0)),
                            );
                            let enter =
                                edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                            let can_create = !state.new_name.trim().is_empty();
                            if (m3_button(
                                ui,
                                p,
                                ButtonKind::Tonal,
                                tr("Oluştur", "Create"),
                                Some(Icon::Plus),
                                can_create,
                            )
                            .clicked()
                                || (enter && can_create))
                            {
                                if let Some(created) =
                                    self.desktop.categories.create(&state.new_name)
                                {
                                    state.selected.insert(created);
                                    state.new_name.clear();
                                }
                            }
                        });

                        ui.add_space(16.0);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let primary_label = if all_in_library {
                                tr("Kaydet", "Save")
                            } else {
                                tr("Kitaplığa ekle", "Add to library")
                            };
                            if m3_button(
                                ui,
                                p,
                                ButtonKind::Filled,
                                primary_label,
                                None,
                                true,
                            )
                            .clicked()
                            {
                                confirm = true;
                            }
                            ui.add_space(8.0);
                            if m3_button(
                                ui,
                                p,
                                ButtonKind::Tonal,
                                tr("İptal", "Cancel"),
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

        if confirm {
            let cats: Vec<String> = state.selected.into_iter().collect();
            for (idx, name, in_lib) in targets {
                if !in_lib {
                    self.add_to_library(ctx, idx);
                }
                self.desktop.categories.set_for_manga(&name, cats.clone());
            }
            if state.clear_select_on_save {
                self.desktop.selected_library_mangas.clear();
                self.desktop.library_select_mode = false;
            }
            return;
        }
        if !close {
            self.desktop.category_picker = Some(state);
        }
    }

    fn draw_manage_categories_modal(&mut self, ctx: &Context, p: &Palette) {
        let Some(mut state) = self.desktop.manage_categories.take() else {
            return;
        };

        let screen = ctx.screen_rect();
        let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let can_dismiss = ctx.cumulative_pass_nr() > state.opened_frame + 1;

        egui::Area::new(egui::Id::new("manage-categories-backdrop"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (rect, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter()
                    .rect_filled(rect, 0.0, Color32::from_black_alpha(150));
                if can_dismiss && resp.clicked() {
                    close = true;
                }
            });

        let dialog_w = (screen.width() - 48.0).clamp(340.0, 460.0);
        let mut to_delete: Option<String> = None;

        egui::Area::new(egui::Id::new("manage-categories-dialog"))
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(p.surface_container)
                    .stroke(egui::Stroke::new(1.0, p.outline_variant))
                    .rounding(egui::Rounding::same(16.0))
                    .inner_margin(egui::Margin::same(20.0))
                    .show(ui, |ui| {
                        ui.set_width(dialog_w);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(tr("Kategoriler", "Categories"))
                                    .font(font_bold(18.0))
                                    .color(p.on_surface),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if icon_button(ui, p, Icon::Close, tr("Kapat", "Close")).clicked() {
                                    close = true;
                                }
                            });
                        });
                        ui.add_space(10.0);

                        ui.horizontal(|ui| {
                            let input_w = (ui.available_width() - 96.0).max(150.0);
                            let edit = ui.add_sized(
                                vec2(input_w, 34.0),
                                egui::TextEdit::singleline(&mut state.new_name)
                                    .hint_text(tr("Kategori adı...", "Category name..."))
                                    .margin(egui::Margin::symmetric(10.0, 7.0)),
                            );
                            let enter =
                                edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                            let can_create = !state.new_name.trim().is_empty();
                            if (m3_button(
                                ui,
                                p,
                                ButtonKind::Filled,
                                tr("Oluştur", "Create"),
                                Some(Icon::Plus),
                                can_create,
                            )
                            .clicked()
                                || (enter && can_create))
                            {
                                if self.desktop.categories.create(&state.new_name).is_some() {
                                    state.new_name.clear();
                                }
                            }
                        });

                        ui.add_space(12.0);
                        divider(ui, p);
                        ui.add_space(10.0);

                        if self.desktop.categories.names.is_empty() {
                            ui.label(
                                RichText::new(tr(
                                    "Henüz kategori oluşturulmadı.",
                                    "No categories created yet.",
                                ))
                                .font(font_regular(13.5))
                                .color(p.on_surface_variant),
                            );
                        } else {
                            ScrollArea::vertical()
                                .id_salt("manage_categories_scroll")
                                .max_height(260.0)
                                .show(ui, |ui| {
                                    for cat in self.desktop.categories.names.clone() {
                                        let count = self.desktop.categories.count_in_category(&cat);
                                        egui::Frame::none()
                                            .fill(p.surface_low)
                                            .rounding(egui::Rounding::same(10.0))
                                            .inner_margin(egui::Margin::symmetric(12.0, 8.0))
                                            .show(ui, |ui| {
                                                ui.horizontal(|ui| {
                                                    ui.label(
                                                        RichText::new(&cat)
                                                            .font(font_medium(14.0))
                                                            .color(p.on_surface),
                                                    );
                                                    ui.label(
                                                        RichText::new(format!("({count})"))
                                                            .font(font_regular(12.5))
                                                            .color(p.on_surface_variant),
                                                    );
                                                    ui.with_layout(
                                                        Layout::right_to_left(Align::Center),
                                                        |ui| {
                                                            if icon_button(
                                                                ui,
                                                                p,
                                                                Icon::Trash,
                                                                tr("Sil", "Delete"),
                                                            )
                                                            .clicked()
                                                            {
                                                                to_delete = Some(cat.clone());
                                                            }
                                                        },
                                                    );
                                                });
                                            });
                                        ui.add_space(6.0);
                                    }
                                });
                        }

                        ui.add_space(14.0);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if m3_button(
                                ui,
                                p,
                                ButtonKind::Tonal,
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

        if let Some(del) = to_delete {
            self.desktop.categories.delete(&del);
            self.desktop.library.clear_deleted_category(&del);
        }
        if !close {
            self.desktop.manage_categories = Some(state);
        }
    }

    fn draw_migrate_modal(&mut self, ctx: &Context, p: &Palette) {
        let Some(mut state) = self.desktop.migrate_modal.take() else {
            return;
        };

        // Poll background search results if in Review step
        if let MigrateStep::Review { items, rx, .. } = &mut state.step {
            let mut got_any = false;
            while let Ok((idx, res)) = rx.try_recv() {
                got_any = true;
                if let Some(item) = items.get_mut(idx) {
                    item.status = match res {
                        Ok(list) if !list.is_empty() => MigrateSearchStatus::Found {
                            matches: list,
                            chosen: 0,
                        },
                        Ok(_) => MigrateSearchStatus::NotFound,
                        Err(err) => MigrateSearchStatus::Error(err),
                    };
                }
            }
            if got_any {
                ctx.request_repaint();
            }
            if items
                .iter()
                .any(|it| matches!(it.status, MigrateSearchStatus::Searching))
            {
                ctx.request_repaint_after(Duration::from_millis(120));
            }
        }

        let screen = ctx.screen_rect();
        let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let can_dismiss = ctx.cumulative_pass_nr() > state.opened_frame + 1;
        let mut chosen_source: Option<usize> = None;
        let mut go_back = false;
        let mut execute_migration = false;

        egui::Area::new(egui::Id::new("migrate-modal-backdrop"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (rect, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter()
                    .rect_filled(rect, 0.0, Color32::from_black_alpha(160));
                if can_dismiss && resp.clicked() {
                    close = true;
                }
            });

        let dialog_w = (screen.width() - 48.0).clamp(380.0, 560.0);
        let selected_count = state.selected_indices.len();

        egui::Area::new(egui::Id::new("migrate-modal-dialog"))
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(p.surface_container)
                    .stroke(egui::Stroke::new(1.0, p.outline_variant))
                    .rounding(egui::Rounding::same(16.0))
                    .inner_margin(egui::Margin::same(22.0))
                    .show(ui, |ui| {
                        ui.set_width(dialog_w);
                        ui.horizontal(|ui| {
                            let heading = match &state.step {
                                MigrateStep::SelectSource => crate::trf!(
                                    "Kaynak taşı ({} seri)",
                                    "Migrate source ({} selected)",
                                    selected_count
                                ),
                                MigrateStep::Review {
                                    target_source_label,
                                    ..
                                } => crate::trf!(
                                    "{} kaynağına taşı",
                                    "Migrate to {}",
                                    target_source_label
                                ),
                            };
                            ui.label(
                                RichText::new(heading)
                                    .font(font_bold(18.0))
                                    .color(p.on_surface),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if icon_button(ui, p, Icon::Close, tr("Kapat", "Close")).clicked() {
                                    close = true;
                                }
                            });
                        });
                        ui.add_space(6.0);

                        match &mut state.step {
                            MigrateStep::SelectSource => {
                                ui.label(
                                    RichText::new(tr(
                                        "Hedef kaynağı seçin:",
                                        "Select a target source to migrate to:",
                                    ))
                                    .font(font_regular(13.5))
                                    .color(p.on_surface_variant),
                                );
                                ui.add_space(10.0);
                                if self.online_sources.is_empty() {
                                    ui.label(
                                        RichText::new(tr(
                                            "Yüklü çevrimiçi kaynak yok.",
                                            "No installed online sources found.",
                                        ))
                                        .font(font_regular(13.5))
                                        .color(p.error),
                                    );
                                } else {
                                    ScrollArea::vertical()
                                        .id_salt("migrate_sources_scroll")
                                        .max_height(320.0)
                                        .show(ui, |ui| {
                                            for (s_idx, src) in
                                                self.online_sources.iter().enumerate()
                                            {
                                                let display = display_source_name(&src.name);
                                                let (rect, resp) = ui.allocate_exact_size(
                                                    vec2(ui.available_width(), 44.0),
                                                    Sense::click(),
                                                );
                                                let bg = if resp.hovered() {
                                                    p.surface_high
                                                } else {
                                                    p.surface_low
                                                };
                                                ui.painter().rect_filled(rect, 10.0, bg);
                                                ui.painter().text(
                                                    rect.left_center() + vec2(14.0, 0.0),
                                                    Align2::LEFT_CENTER,
                                                    display,
                                                    font_medium(14.0),
                                                    p.on_surface,
                                                );
                                                ui.painter().text(
                                                    rect.right_center() - vec2(14.0, 0.0),
                                                    Align2::RIGHT_CENTER,
                                                    "›",
                                                    font_bold(18.0),
                                                    p.on_surface_variant,
                                                );
                                                if resp
                                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                    .clicked()
                                                {
                                                    chosen_source = Some(s_idx);
                                                }
                                                ui.add_space(6.0);
                                            }
                                        });
                                }
                                ui.add_space(12.0);
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if m3_button(
                                        ui,
                                        p,
                                        ButtonKind::Tonal,
                                        tr("İptal", "Cancel"),
                                        None,
                                        true,
                                    )
                                    .clicked()
                                    {
                                        close = true;
                                    }
                                });
                            }
                            MigrateStep::Review {
                                items,
                                include_chapters,
                                include_category,
                                ..
                            } => {
                                // What to include options (Mihon-style)
                                egui::Frame::none()
                                    .fill(p.surface_low)
                                    .rounding(egui::Rounding::same(12.0))
                                    .inner_margin(egui::Margin::same(12.0))
                                    .show(ui, |ui| {
                                        ui.label(
                                            RichText::new(tr(
                                                "Taşımaya ne dahil edilsin?",
                                                "What to include in migration?",
                                            ))
                                            .font(font_medium(14.0))
                                            .color(p.on_surface),
                                        );
                                        ui.add_space(6.0);
                                        ui.checkbox(
                                            include_chapters,
                                            RichText::new(tr(
                                                "Bölümler (okuduğunuz bölümler okundu olarak işaretlenir)",
                                                "Chapters (chapters you've read will show as read)",
                                            ))
                                            .font(font_regular(13.5))
                                            .color(p.on_surface),
                                        );
                                        ui.add_space(3.0);
                                        ui.checkbox(
                                            include_category,
                                            RichText::new(tr(
                                                "Kategori (mevcut kitaplık kategorilerini koru)",
                                                "Category (keep assigned library categories)",
                                            ))
                                            .font(font_regular(13.5))
                                            .color(p.on_surface),
                                        );
                                    });

                                ui.add_space(12.0);
                                ui.label(
                                    RichText::new(tr("Eşleşmeler", "Matches on target source"))
                                        .font(font_medium(13.5))
                                        .color(p.on_surface_variant),
                                );
                                ui.add_space(6.0);

                                ScrollArea::vertical()
                                    .id_salt("migrate_matches_scroll")
                                    .max_height(240.0)
                                    .show(ui, |ui| {
                                        for item in items.iter_mut() {
                                            egui::Frame::none()
                                                .fill(p.surface_low)
                                                .rounding(egui::Rounding::same(10.0))
                                                .inner_margin(egui::Margin::symmetric(12.0, 9.0))
                                                .show(ui, |ui| {
                                                    ui.horizontal(|ui| {
                                                        ui.vertical(|ui| {
                                                            ui.label(
                                                                RichText::new(&item.old_name)
                                                                    .font(font_medium(13.5))
                                                                    .color(p.on_surface),
                                                            );
                                                            match &mut item.status {
                                                                MigrateSearchStatus::Searching => {
                                                                    ui.label(
                                                                        RichText::new(tr(
                                                                            "Aranıyor...",
                                                                            "Searching...",
                                                                        ))
                                                                        .font(font_regular(12.0))
                                                                        .color(p.on_surface_variant),
                                                                    );
                                                                }
                                                                MigrateSearchStatus::Found {
                                                                    matches,
                                                                    chosen,
                                                                } => {
                                                                    let m = &matches[*chosen];
                                                                    ui.label(
                                                                        RichText::new(format!(
                                                                            "→ {}",
                                                                            m.title
                                                                        ))
                                                                        .font(font_regular(12.5))
                                                                        .color(p.primary),
                                                                    );
                                                                }
                                                                MigrateSearchStatus::NotFound => {
                                                                    ui.label(
                                                                        RichText::new(tr(
                                                                            "Eşleşme bulunamadı",
                                                                            "No match found",
                                                                        ))
                                                                        .font(font_regular(12.0))
                                                                        .color(p.error),
                                                                    );
                                                                }
                                                                MigrateSearchStatus::Error(err) => {
                                                                    ui.label(
                                                                        RichText::new(format!(
                                                                            "Error: {err}"
                                                                        ))
                                                                        .font(font_regular(12.0))
                                                                        .color(p.error),
                                                                    );
                                                                }
                                                            }
                                                        });
                                                        if let MigrateSearchStatus::Found {
                                                            matches,
                                                            chosen,
                                                        } = &mut item.status
                                                        {
                                                            if matches.len() > 1 {
                                                                ui.with_layout(
                                                                    Layout::right_to_left(
                                                                        Align::Center,
                                                                    ),
                                                                    |ui| {
                                                                        if ui
                                                                            .small_button(format!(
                                                                                "{}/{} ↻",
                                                                                *chosen + 1,
                                                                                matches.len()
                                                                            ))
                                                                            .on_hover_text(tr(
                                                                                "Başka eşleşme seç",
                                                                                "Switch match",
                                                                            ))
                                                                            .clicked()
                                                                        {
                                                                            *chosen = (*chosen + 1)
                                                                                % matches.len();
                                                                        }
                                                                    },
                                                                );
                                                            }
                                                        }
                                                    });
                                                });
                                            ui.add_space(6.0);
                                        }
                                    });

                                let ready_count = items
                                    .iter()
                                    .filter(|i| matches!(i.status, MigrateSearchStatus::Found { .. }))
                                    .count();
                                ui.add_space(14.0);
                                ui.horizontal(|ui| {
                                    if m3_button(
                                        ui,
                                        p,
                                        ButtonKind::Tonal,
                                        tr("Geri", "Back"),
                                        Some(Icon::Back),
                                        true,
                                    )
                                    .clicked()
                                    {
                                        go_back = true;
                                    }
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        let label = if ready_count > 0 {
                                            crate::trf!(
                                                "Taşı ({})",
                                                "Migrate ({})",
                                                ready_count
                                            )
                                        } else {
                                            tr("Taşı", "Migrate").to_string()
                                        };
                                        if m3_button(
                                            ui,
                                            p,
                                            ButtonKind::Filled,
                                            &label,
                                            None,
                                            ready_count > 0,
                                        )
                                        .clicked()
                                        {
                                            execute_migration = true;
                                        }
                                        ui.add_space(8.0);
                                        if m3_button(
                                            ui,
                                            p,
                                            ButtonKind::Tonal,
                                            tr("İptal", "Cancel"),
                                            None,
                                            true,
                                        )
                                        .clicked()
                                        {
                                            close = true;
                                        }
                                    });
                                });
                            }
                        }
                    });
            });

        if let Some(s_idx) = chosen_source {
            if let Some(source) = self.online_sources.get(s_idx).cloned() {
                let (tx, rx) = mpsc::channel();
                let mut items = Vec::new();
                for (pos, &m_idx) in state.selected_indices.iter().enumerate() {
                    let Some(m) = self.mangas.get(m_idx) else {
                        continue;
                    };
                    let title = m.name.clone();
                    items.push(MigrateItem {
                        old_manga_idx: m_idx,
                        old_name: title.clone(),
                        old_source_label: m.source_label.clone(),
                        status: MigrateSearchStatus::Searching,
                    });
                    let src_clone = source.clone();
                    let tx_clone = tx.clone();
                    let ctx2 = ctx.clone();
                    thread::spawn(move || {
                        let res = online_search(&src_clone, &title)
                            .map(|list| rank_migration_matches(list, &title));
                        let _ = tx_clone.send((pos, res));
                        ctx2.request_repaint();
                    });
                }
                state.step = MigrateStep::Review {
                    target_source_idx: s_idx,
                    target_source_id: source.id.clone(),
                    target_source_label: display_source_name(&source.name).to_string(),
                    items,
                    include_chapters: true,
                    include_category: true,
                    rx,
                    tx,
                };
            }
        } else if go_back {
            state.step = MigrateStep::SelectSource;
        } else if execute_migration {
            if let MigrateStep::Review {
                target_source_idx,
                target_source_id,
                items,
                include_chapters,
                include_category,
                ..
            } = state.step
            {
                let target_source_name = self
                    .online_sources
                    .get(target_source_idx)
                    .map(|s| s.name.clone())
                    .unwrap_or_else(|| target_source_id.clone());
                let mut migrated_indices = Vec::new();
                for item in items {
                    let MigrateSearchStatus::Found { matches, chosen } = item.status else {
                        continue;
                    };
                    let Some(picked) = matches.get(chosen).cloned() else {
                        continue;
                    };
                    let old_name = item.old_name.clone();
                    let new_name = picked.title.clone();

                    // 1. Collect read chapter progress from old comic if Chapters option is checked
                    let mut read_numbers: Vec<(f32, ProgressEntry)> = Vec::new();
                    let mut read_names: HashMap<String, ProgressEntry> = HashMap::new();
                    if include_chapters {
                        for ((m_name, ch_name), entry) in &self.progress.entries {
                            if m_name == &old_name
                                && progress_entry_is_started(entry.page, entry.total)
                            {
                                read_names.insert(ch_name.clone(), *entry);
                                if let Some(num) = extract_chapter_number(ch_name) {
                                    read_numbers.push((num, *entry));
                                }
                            }
                        }
                        if new_name != old_name {
                            for (ch_name, entry) in &read_names {
                                self.progress
                                    .set(&new_name, ch_name, entry.page, entry.total);
                            }
                        }
                        if !read_names.is_empty() || !read_numbers.is_empty() {
                            self.desktop.pending_migration_progress.insert(
                                (target_source_id.clone(), picked.url.clone()),
                                PendingMigrationProgress {
                                    read_numbers,
                                    read_names,
                                },
                            );
                        }
                    }

                    // 2. Transfer or clear categories
                    let old_cats = self.desktop.categories.get_for_manga(&old_name);
                    if new_name != old_name {
                        self.desktop.categories.remove_manga(&old_name);
                    }
                    if include_category {
                        if !old_cats.is_empty() {
                            self.desktop.categories.set_for_manga(&new_name, old_cats);
                        }
                    } else {
                        self.desktop.categories.remove_manga(&new_name);
                    }

                    // 3. Replace library entry
                    self.remove_from_library(item.old_manga_idx);
                    self.online_library.insert(
                        new_name.clone(),
                        LibraryManga {
                            source_id: target_source_id.clone(),
                            online_url: picked.url.clone(),
                            author: picked.author.clone(),
                            thumbnail: picked.thumbnail.clone(),
                            description: String::new(),
                            source_label: target_source_name.clone(),
                            chapter_count: 0,
                            latest_chapter_seen: String::new(),
                            new_chapters: Vec::new(),
                            added_at: now_ms(),
                        },
                    );
                    save_online_library(&self.online_library);

                    // 4. Upsert Manga in self.mangas and fetch chapters so migrated read progress applies immediately
                    let new_idx = if let Some(existing) = self.mangas.iter().position(|m| {
                        m.online_source.as_deref() == Some(target_source_id.as_str())
                            && m.online_url.as_deref() == Some(picked.url.as_str())
                    }) {
                        if let Some(m) = self.mangas.get_mut(existing) {
                            m.name = new_name.clone();
                            m.source_label = target_source_name.clone();
                            m.chapters = None;
                        }
                        existing
                    } else {
                        self.mangas.push(MangaUi {
                            name: new_name.clone(),
                            path: PathBuf::new(),
                            chapter_count: 0,
                            chapters: None,
                            online_source: Some(target_source_id.clone()),
                            online_url: Some(picked.url.clone()),
                            author: picked.author.clone(),
                            thumbnail: picked.thumbnail.clone(),
                            description: String::new(),
                            source_label: target_source_name.clone(),
                        });
                        self.mangas.len() - 1
                    };
                    migrated_indices.push(new_idx);
                }
                for idx in migrated_indices {
                    self.ensure_online_chapters(ctx, idx);
                }
                self.desktop.selected_library_mangas.clear();
                self.desktop.library_select_mode = false;
                return;
            }
        }

        if !close {
            self.desktop.migrate_modal = Some(state);
        }
    }
}

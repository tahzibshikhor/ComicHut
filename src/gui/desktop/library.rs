use super::*;
use options::{action_button, choices, panel, remove_filter, sorting};

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
enum Page {
    #[default]
    All,
    Reading,
    Unread,
    CaughtUp,
}

#[derive(Clone, Default, PartialEq)]
enum Source {
    #[default]
    Any,
    Local,
    Online,
    Named(String),
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) enum CategoryFilter {
    #[default]
    All,
    Uncategorized,
    Named(String),
}

#[derive(Clone, Default, PartialEq)]
pub(super) struct LibraryView {
    page: Page,
    pub(super) category: CategoryFilter,
    source: Source,
    downloaded: Option<bool>,
    updates: bool,
}

impl LibraryView {
    pub(super) fn clear_deleted_category(&mut self, name: &str) {
        if matches!(&self.category, CategoryFilter::Named(c) if c == name) {
            self.category = CategoryFilter::All;
        }
    }
    pub(super) fn filtered(&self) -> bool {
        self.page != Page::All || self.category != CategoryFilter::All || self.has_filters()
    }
    fn has_filters(&self) -> bool {
        self.page != Page::All || self.source != Source::Any || self.downloaded.is_some() || self.updates
    }
    fn matches(&self, page: Page, source: Option<&str>, downloaded: bool, updates: bool) -> bool {
        let source_ok = match &self.source {
            Source::Any => true,
            Source::Local => source.is_none_or(str::is_empty),
            Source::Online => source.is_some_and(|s| !s.is_empty()),
            Source::Named(id) => Some(id.as_str()) == source,
        };
        source_ok
            && (self.page == Page::All || self.page == page)
            && self.downloaded.is_none_or(|wanted| wanted == downloaded)
            && (!self.updates || updates)
    }

    fn filters(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        library: &HashMap<String, LibraryManga>,
        width: f32,
    ) {
        panel(
            ui,
            p,
            Icon::Filter,
            tr("Filtreler", "Filters"),
            self.has_filters(),
            width,
            294.,
            |ui| {
                choices(
                    ui,
                    p,
                    tr("Durum", "Status"),
                    &mut self.page,
                    &[
                        (Page::All, tr("Tümü", "All")),
                        (Page::Reading, tr("Okunuyor", "Reading")),
                        (Page::Unread, tr("Okunmadı", "Unread")),
                        (Page::CaughtUp, tr("Güncel", "Caught up")),
                    ],
                    1,
                );
                divider(ui, p);
                choices(
                    ui,
                    p,
                    tr("İndirmeler", "Downloads"),
                    &mut self.downloaded,
                    &[
                        (None, tr("Tümü", "Any")),
                        (Some(true), tr("İndirilen", "Has downloads")),
                        (Some(false), tr("İndirilmedi", "No downloads")),
                    ],
                    1,
                );
                divider(ui, p);
                choices(
                    ui,
                    p,
                    tr("Güncellemeler", "Updates"),
                    &mut self.updates,
                    &[
                        (false, tr("Tümü", "Any")),
                        (true, tr("Yeni bölümler", "New chapters")),
                    ],
                    1,
                );
                divider(ui, p);
                let mut sources: Vec<_> = library
                    .values()
                    .filter(|m| !m.source_id.is_empty())
                    .map(|m| {
                        (
                            m.source_label.split(" [").next().unwrap_or_default(),
                            m.source_id.as_str(),
                        )
                    })
                    .collect();
                sources.sort_unstable();
                sources.dedup();
                let mut options = vec![
                    (Source::Any, tr("Tümü", "All sources")),
                    (Source::Local, tr("Yerel dosyalar", "Local files")),
                    (Source::Online, tr("Çevrimiçi", "Online")),
                ];
                options.extend(sources.into_iter().map(|(label, id)| {
                    (
                        Source::Named(id.to_owned()),
                        if label.is_empty() { id } else { label },
                    )
                }));
                choices(ui, p, tr("Kaynak", "Source"), &mut self.source, &options, 1);
            },
        );
    }

    fn applied(&mut self, ui: &mut Ui, p: &Palette, library: &HashMap<String, LibraryManga>) {
        if !self.has_filters() {
            return;
        }
        ui.add_space(4.);
        ui.horizontal_wrapped(|ui| {
            let status = match self.page {
                Page::All => None,
                Page::Reading => Some(tr("Okunuyor", "Reading")),
                Page::Unread => Some(tr("Okunmadı", "Unread")),
                Page::CaughtUp => Some(tr("Güncel", "Caught up")),
            };
            if status.is_some_and(|name| remove_filter(ui, p, name)) {
                self.page = Page::All;
            }
            let source = match &self.source {
                Source::Any => None,
                Source::Local => Some(tr("Yerel dosyalar", "Local files")),
                Source::Online => Some(tr("Çevrimiçi", "Online")),
                Source::Named(id) => Some(
                    library
                        .values()
                        .find(|m| m.source_id == *id)
                        .and_then(|m| m.source_label.split(" [").next())
                        .filter(|s| !s.is_empty())
                        .unwrap_or(id),
                ),
            };
            if source.is_some_and(|name| remove_filter(ui, p, name)) {
                self.source = Source::Any;
            }
            if let Some(has) = self.downloaded {
                if remove_filter(
                    ui,
                    p,
                    if has {
                        tr("İndirilen", "Has downloads")
                    } else {
                        tr("İndirilmedi", "No downloads")
                    },
                ) {
                    self.downloaded = None;
                }
            }
            if self.updates && remove_filter(ui, p, tr("Yeni bölümler", "New chapters")) {
                self.updates = false;
            }
        });
    }
}

#[derive(Default)]
struct Activity<'a> {
    latest: Option<(&'a str, ProgressEntry)>,
    finished: usize,
    partial: bool,
}

impl<'a> Activity<'a> {
    fn record(&mut self, chapter: &'a str, entry: ProgressEntry) {
        if !progress_entry_is_started(entry.page, entry.total) {
            return;
        }
        if progress_is_completed(&entry) {
            self.finished += 1;
        } else {
            self.partial = true;
        }
        if self
            .latest
            .is_none_or(|(c, e)| (entry.at, chapter) > (e.at, c))
        {
            self.latest = Some((chapter, entry));
        }
    }
    fn page(&self, total: usize, updates: bool) -> Page {
        if self.latest.is_none() {
            Page::Unread
        } else if !self.partial && !updates && total > 0 && self.finished >= total {
            Page::CaughtUp
        } else {
            Page::Reading
        }
    }
}

impl ReaderApp {
    pub(in crate::gui) fn library_restricted(&self) -> bool {
        self.desktop.library.filtered() || !self.filter.trim().is_empty()
    }

    pub(in crate::gui) fn filter_library(
        &self,
        ids: &mut Vec<usize>,
    ) -> HashMap<usize, (String, ProgressEntry)> {
        let mut activity: HashMap<_, _> = ids
            .iter()
            .map(|&i| (self.mangas[i].name.as_str(), Activity::default()))
            .collect();
        for ((name, chapter), entry) in &self.progress.entries {
            if let Some(state) = activity.get_mut(name.as_str()) {
                state.record(chapter, *entry);
            }
        }
        let view = &self.desktop.library;
        let downloaded: HashSet<_> = if view.downloaded.is_some() {
            self.downloaded.keys().map(|(m, _)| m.as_str()).collect()
        } else {
            HashSet::new()
        };
        let mut latest = HashMap::new();
        ids.retain(|&i| {
            let m = &self.mangas[i];
            let name = m.name.as_str();
            let state = &activity[name];
            let updates = m.online_source.is_some()
                && self
                    .online_library
                    .get(name)
                    .is_some_and(|e| !e.new_chapters.is_empty());
            if !view.matches(
                state.page(m.chapter_count, updates),
                m.online_source.as_deref(),
                downloaded.contains(name),
                updates,
            ) {
                return false;
            }
            let cat_ok = match &view.category {
                CategoryFilter::All => true,
                CategoryFilter::Uncategorized => self.desktop.categories.is_uncategorized(name),
                CategoryFilter::Named(cat) => self.desktop.categories.has_category(name, cat),
            };
            if !cat_ok {
                return false;
            }
            if let Some((chapter, entry)) = state.latest {
                latest.insert(i, (chapter.to_owned(), entry));
            }
            true
        });
        latest
    }

    pub(in crate::gui) fn desktop_library_header(
        &mut self,
        ui: &mut Ui,
        ctx: &Context,
        p: &Palette,
    ) -> bool {
        let previous = self.desktop.library.clone();
        let old_sort = (self.library_sort, self.settings.library_sort_reversed);
        let mut changed = false;
        ui.horizontal(|ui| {
            ui.allocate_ui_with_layout(
                vec2((ui.available_width() - 56.).max(200.), 60.),
                Layout::top_down(Align::Min),
                |ui| {
                    changed = catalog::heading(
                        ui,
                        p,
                        crate::i18n::t("Kitaplık"),
                        &mut self.filter,
                        tr("Başlık veya yazar ara", "Search title or author  ·  Ctrl+F"),
                    )
                    .0
                    .changed();
                },
            );
            if icon_button(ui, p, Icon::Refresh, crate::i18n::t("Yenile")).clicked() {
                self.reload_library();
                self.refresh_apk_sources(ctx);
            }
        });
        let mut open_categories = false;
        let mut toggle_select_mode = false;
        let mut open_change_category = false;
        let mut open_migrate = false;
        let mut do_delete_selected = false;
        let select_mode = self.desktop.library_select_mode;
        let visible_ids = self.desktop.visible_library_indices.clone();
        let all_selected = !visible_ids.is_empty()
            && visible_ids
                .iter()
                .all(|id| self.desktop.selected_library_mangas.contains(id));
        let selected_count = self.desktop.selected_library_mangas.len();
        let cat_names = self.desktop.categories.names.clone();

        ui.horizontal(|ui| {
            let reduce = self.settings.reduce_motion;
            if tab(
                ui,
                p,
                tr("Tümü", "All"),
                self.desktop.library.category == CategoryFilter::All,
                reduce,
            ) {
                self.desktop.library.category = CategoryFilter::All;
                self.desktop.categories.set_last_active(None);
            }
            if !cat_names.is_empty() {
                if tab(
                    ui,
                    p,
                    tr("Kategorisiz", "Uncategorized"),
                    self.desktop.library.category == CategoryFilter::Uncategorized,
                    reduce,
                ) {
                    self.desktop.library.category = CategoryFilter::Uncategorized;
                    self.desktop.categories.set_last_active(Some(String::new()));
                }
                for cat in &cat_names {
                    let active = matches!(&self.desktop.library.category, CategoryFilter::Named(c) if c == cat);
                    if tab(ui, p, cat, active, reduce) {
                        self.desktop.library.category = CategoryFilter::Named(cat.clone());
                        self.desktop.categories.set_last_active(Some(cat.clone()));
                    }
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let space = ui.available_width();
                self.desktop.library.filters(
                    ui,
                    p,
                    &self.online_library,
                    if space >= 440. { 112. } else { 42. },
                );
                let mut descending = (self.library_sort != LibrarySort::Alphabetical)
                    ^ self.settings.library_sort_reversed;
                let w = if ui.available_width() >= 340. {
                    150.
                } else if ui.available_width() >= 260. {
                    124.
                } else {
                    42.
                };
                sorting(
                    ui,
                    p,
                    w,
                    &mut self.library_sort,
                    &mut descending,
                    &[
                        (LibrarySort::Alphabetical, tr("Başlık", "Title")),
                        (LibrarySort::DateAdded, tr("Son eklenen", "Last added")),
                        (LibrarySort::Recent, tr("Son okunan", "Last read")),
                        (LibrarySort::Chapters, tr("Bölümler", "Chapters")),
                    ],
                );
                self.settings.library_sort_reversed = self.library_sort == old_sort.0
                    && (descending ^ (self.library_sort != LibrarySort::Alphabetical));

                if action_button(
                    ui,
                    p,
                    Some(Icon::Folder),
                    tr("Kategoriler", "Categories"),
                    false,
                )
                .clicked()
                {
                    open_categories = true;
                }
                if action_button(
                    ui,
                    p,
                    Some(Icon::Check),
                    if select_mode {
                        tr("Tamam", "Done")
                    } else {
                        tr("Seç", "Select")
                    },
                    select_mode,
                )
                .clicked()
                {
                    toggle_select_mode = true;
                }
            });
        });

        // Library selection action bar
        if select_mode {
            ui.add_space(6.0);
            egui::Frame::none()
                .fill(p.surface_container)
                .stroke(egui::Stroke::new(1.0, Palette::alpha(p.primary, 120)))
                .rounding(egui::Rounding::same(12.0))
                .inner_margin(egui::Margin::symmetric(12.0, 8.0))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let count_text = crate::trf!(
                            "{} seçili",
                            "{} selected",
                            selected_count
                        );
                        options::selection_count(ui, p, &count_text, selected_count > 0);
                        ui.add_space(8.0);
                        let toggle_label = if all_selected {
                            tr("Tüm seçimi kaldır", "Unselect all")
                        } else {
                            tr("Tümünü seç", "Select all")
                        };
                        if m3_button(
                            ui,
                            p,
                            ButtonKind::Tonal,
                            toggle_label,
                            None,
                            !visible_ids.is_empty(),
                        )
                        .clicked()
                        {
                            if all_selected {
                                self.desktop.selected_library_mangas.clear();
                            } else {
                                for id in &visible_ids {
                                    self.desktop.selected_library_mangas.insert(*id);
                                }
                            }
                        }
                        if selected_count > 0 {
                            ui.add_space(6.0);
                            if m3_button(
                                ui,
                                p,
                                ButtonKind::Tonal,
                                tr("Kategori değiştir", "Change category"),
                                Some(Icon::Folder),
                                true,
                            )
                            .clicked()
                            {
                                open_change_category = true;
                            }
                            ui.add_space(6.0);
                            if m3_button(
                                ui,
                                p,
                                ButtonKind::Tonal,
                                tr("Sil", "Delete"),
                                Some(Icon::Trash),
                                true,
                            )
                            .clicked()
                            {
                                do_delete_selected = true;
                            }
                            ui.add_space(6.0);
                            if m3_button(
                                ui,
                                p,
                                ButtonKind::Filled,
                                tr("Taşı", "Migrate"),
                                Some(Icon::Refresh),
                                true,
                            )
                            .clicked()
                            {
                                open_migrate = true;
                            }
                        }
                    });
                });
        }

        ui.add_space(5.);
        divider(ui, p);
        self.desktop.library.applied(ui, p, &self.online_library);

        if open_categories {
            self.open_manage_categories(ctx);
        }
        if toggle_select_mode {
            self.desktop.library_select_mode = !self.desktop.library_select_mode;
            if !self.desktop.library_select_mode {
                self.desktop.selected_library_mangas.clear();
            }
        }
        if do_delete_selected {
            self.delete_selected_library_mangas();
        }
        if open_change_category {
            let mut ids: Vec<usize> = self.desktop.selected_library_mangas.iter().copied().collect();
            ids.sort_unstable();
            self.open_category_picker_many(ctx, ids, true);
        }
        if open_migrate {
            let mut ids: Vec<usize> = self.desktop.selected_library_mangas.iter().copied().collect();
            ids.sort_unstable();
            self.open_migrate_modal(ctx, ids);
        }
        changed |= previous != self.desktop.library;
        if old_sort != (self.library_sort, self.settings.library_sort_reversed) {
            self.save_library_sort();
            changed = true;
        }
        if let Some(error) = &self.history_error {
            text(ui, error, 14., p.error);
        }
        changed
    }

    pub(in crate::gui) fn empty_shelf(&mut self, ui: &mut Ui, p: &Palette) {
        let view = &self.desktop.library;
        let title = if view.has_filters() || !self.filter.trim().is_empty() {
            tr("Sonuç bulunamadı", "No matching titles")
        } else {
            match view.page {
                Page::Reading => tr("Okunan seri yok", "No series in progress"),
                Page::Unread => tr("Okunmamış seri yok", "No unread series"),
                Page::CaughtUp => tr("Güncel seri yok", "No series caught up yet"),
                Page::All => tr("Sonuç bulunamadı", "No matching titles"),
            }
        };
        self.empty_state(ui, p, Icon::MenuBook, title, "");
        ui.vertical_centered(|ui| {
            if m3_button(
                ui,
                p,
                ButtonKind::Tonal,
                tr("Tüm kitaplığı göster", "Show full library"),
                None,
                true,
            )
            .clicked()
            {
                self.filter.clear();
                self.desktop.library = LibraryView::default();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caught_up_requires_all_known_chapters_and_no_pending_releases() {
        let mut activity = Activity::default();
        activity.record(
            "opened",
            ProgressEntry {
                page: 0,
                total: 12,
                at: 10,
            },
        );
        assert_eq!(activity.page(2, false), Page::Unread);
        activity.record(
            "second",
            ProgressEntry {
                page: 11,
                total: 12,
                at: 9,
            },
        );
        assert_eq!(activity.page(2, false), Page::Reading);
        activity.record(
            "first",
            ProgressEntry {
                page: 0,
                total: 1,
                at: 2,
            },
        );
        assert_eq!(activity.latest.unwrap().0, "second");
        assert_eq!(activity.page(2, false), Page::CaughtUp);
        assert_eq!(activity.page(2, true), Page::Reading);
        assert_eq!(activity.page(0, false), Page::Reading);
        activity.record(
            "partial",
            ProgressEntry {
                page: 1,
                total: 10,
                at: 20,
            },
        );
        assert_eq!(activity.page(2, false), Page::Reading);
    }

    #[test]
    fn library_filters_narrow_the_selected_tab_together() {
        let mut view = LibraryView {
            page: Page::Unread,
            category: CategoryFilter::All,
            source: Source::Named("a".into()),
            downloaded: Some(true),
            updates: true,
        };
        assert!(view.matches(Page::Unread, Some("a"), true, true));
        assert!(!view.matches(Page::Reading, Some("a"), true, true));
        assert!(!view.matches(Page::Unread, Some("b"), true, true));
        assert!(!view.matches(Page::Unread, Some("a"), false, true));
        assert!(!view.matches(Page::Unread, Some("a"), true, false));
        view.source = Source::Local;
        assert!(view.matches(Page::Unread, None, true, true));
        assert!(view.matches(Page::Unread, Some(""), true, true));
        assert!(!view.matches(Page::Unread, Some("a"), true, true));
        view.source = Source::Online;
        assert!(!view.matches(Page::Unread, Some(""), true, true));
        assert!(view.matches(Page::Unread, Some("b"), true, true));
    }
}

//! Backup & Restore (`.tachibk` Mihon-compatible) modals and Extension Settings modal.

use super::*;
use crate::apk_bridge::{
    self, ExportedSourcePrefs, ExtensionPref, ExtensionPrefKind, ExtensionPrefValue,
    SourcePreferencesScreen,
};
use crate::backup::{
    self, BackupCategory, BackupChapter, BackupData, BackupExtensionRepo, BackupHistory,
    BackupManga, BackupOptions, BackupSource,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, Receiver};
use std::thread;

// ---------------------------------------------------------------- native file pickers

fn default_backup_dir() -> PathBuf {
    crate::app_paths::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("backups")
}

fn default_backup_filename() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // Format YYYY-MM-DD_HH-MM in UTC (simple civil date conversion)
    let days = (secs / 86400) as i64;
    let rem = secs % 86400;
    let hour = rem / 3600;
    let min = (rem % 3600) / 60;
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("comichut_{y:04}-{m:02}-{d:02}_{hour:02}-{min:02}.tachibk")
}

pub(in crate::gui) enum PickResult {
    Selected(PathBuf),
    Cancelled,
    Unavailable,
    Err(String),
}

fn try_run_picker(candidates: &[(&str, Vec<String>)]) -> Result<Option<std::process::Output>, std::io::Error> {
    for (bin, args) in candidates {
        match Command::new(bin).args(args).output() {
            Ok(out) => return Ok(Some(out)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(None)
}

fn pick_open_tachibk(start_dir: &Path) -> PickResult {
    let start = start_dir.to_string_lossy().into_owned();
    let start_slash = if start.ends_with('/') { start.clone() } else { format!("{start}/") };
    let candidates: Vec<(&str, Vec<String>)> = vec![
        (
            "kdialog",
            vec![
                "--getopenfilename".into(),
                start.clone(),
                "*.tachibk *.proto.gz|Mihon Backup (*.tachibk)".into(),
            ],
        ),
        (
            "zenity",
            vec![
                "--file-selection".into(),
                "--title=Select Mihon Backup (.tachibk)".into(),
                format!("--filename={start_slash}"),
                "--file-filter=Mihon Backup (*.tachibk *.proto.gz) | *.tachibk *.proto.gz".into(),
                "--file-filter=All files | *".into(),
            ],
        ),
        (
            "qarma",
            vec![
                "--file-selection".into(),
                "--title=Select Mihon Backup (.tachibk)".into(),
                format!("--filename={start_slash}"),
                "--file-filter=Mihon Backup (*.tachibk *.proto.gz) | *.tachibk *.proto.gz".into(),
            ],
        ),
        (
            "yad",
            vec![
                "--file-selection".into(),
                "--title=Select Mihon Backup (.tachibk)".into(),
                format!("--filename={start_slash}"),
                "--file-filter=Mihon Backup | *.tachibk *.proto.gz".into(),
            ],
        ),
    ];
    let out = match try_run_picker(&candidates) {
        Ok(Some(out)) => out,
        Ok(None) => return PickResult::Unavailable,
        Err(e) => return PickResult::Err(format!("File picker error: {e}")),
    };
    if out.status.code() == Some(1) || out.status.code() == Some(252) {
        return PickResult::Cancelled;
    }
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        if err.is_empty() {
            return PickResult::Unavailable;
        }
        return PickResult::Err(err);
    }
    let s = String::from_utf8_lossy(&out.stdout)
        .trim_end_matches(['\r', '\n'])
        .to_string();
    if s.is_empty() {
        PickResult::Cancelled
    } else {
        PickResult::Selected(PathBuf::from(s))
    }
}

fn pick_save_tachibk(default_path: &Path) -> PickResult {
    let target = default_path.to_string_lossy().into_owned();
    let candidates: Vec<(&str, Vec<String>)> = vec![
        (
            "kdialog",
            vec![
                "--getsavefilename".into(),
                target.clone(),
                "*.tachibk|Mihon Backup (*.tachibk)".into(),
            ],
        ),
        (
            "zenity",
            vec![
                "--file-selection".into(),
                "--save".into(),
                "--confirm-overwrite".into(),
                format!("--filename={target}"),
                "--title=Save Mihon Backup (.tachibk)".into(),
            ],
        ),
        (
            "qarma",
            vec![
                "--file-selection".into(),
                "--save".into(),
                "--confirm-overwrite".into(),
                format!("--filename={target}"),
                "--title=Save Mihon Backup (.tachibk)".into(),
            ],
        ),
        (
            "yad",
            vec![
                "--file-selection".into(),
                "--save".into(),
                "--confirm-overwrite".into(),
                format!("--filename={target}"),
                "--title=Save Mihon Backup (.tachibk)".into(),
            ],
        ),
    ];
    let out = match try_run_picker(&candidates) {
        Ok(Some(out)) => out,
        Ok(None) => return PickResult::Unavailable,
        Err(e) => return PickResult::Err(format!("Save dialog error: {e}")),
    };
    if out.status.code() == Some(1) || out.status.code() == Some(252) {
        return PickResult::Cancelled;
    }
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        if err.is_empty() {
            return PickResult::Unavailable;
        }
        return PickResult::Err(err);
    }
    let mut s = String::from_utf8_lossy(&out.stdout)
        .trim_end_matches(['\r', '\n'])
        .to_string();
    if s.is_empty() {
        return PickResult::Cancelled;
    }
    if !s.ends_with(".tachibk") && !s.ends_with(".proto.gz") {
        s.push_str(".tachibk");
    }
    PickResult::Selected(PathBuf::from(s))
}

// ---------------------------------------------------------------- Built-in in-app file picker

#[derive(Clone)]
pub(in crate::gui) struct InAppFilePicker {
    pub save_mode: bool,
    pub current_dir: PathBuf,
    pub dir_input: String,
    pub selected_file: Option<PathBuf>,
    pub file_name_input: String,
    pub show_hidden: bool,
    pub only_backups: bool,
    pub entries: Vec<(String, PathBuf, bool, u64)>,
    pub error: Option<String>,
}

impl InAppFilePicker {
    pub fn open_mode(start: PathBuf) -> Self {
        let dir = if start.is_dir() {
            start
        } else {
            user_home_dir().join("Downloads")
        };
        let dir = if dir.is_dir() { dir } else { user_home_dir() };
        let mut s = Self {
            save_mode: false,
            dir_input: dir.to_string_lossy().into_owned(),
            current_dir: dir,
            selected_file: None,
            file_name_input: String::new(),
            show_hidden: false,
            only_backups: true,
            entries: Vec::new(),
            error: None,
        };
        s.refresh();
        s
    }

    pub fn save_mode(default_path: PathBuf) -> Self {
        let dir = default_path
            .parent()
            .filter(|p| p.is_dir())
            .map(Path::to_path_buf)
            .unwrap_or_else(default_backup_dir);
        let _ = fs::create_dir_all(&dir);
        let fname = default_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(default_backup_filename);
        let mut s = Self {
            save_mode: true,
            dir_input: dir.to_string_lossy().into_owned(),
            current_dir: dir,
            selected_file: None,
            file_name_input: fname,
            show_hidden: false,
            only_backups: true,
            entries: Vec::new(),
            error: None,
        };
        s.refresh();
        s
    }

    pub fn navigate(&mut self, dir: PathBuf) {
        if dir.is_dir() {
            self.current_dir = dir;
            self.dir_input = self.current_dir.to_string_lossy().into_owned();
            self.selected_file = None;
            self.refresh();
        }
    }

    pub fn refresh(&mut self) {
        self.entries.clear();
        self.error = None;
        match fs::read_dir(&self.current_dir) {
            Ok(rd) => {
                let mut dirs = Vec::new();
                let mut files = Vec::new();
                for entry in rd.flatten() {
                    let path = entry.path();
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if !self.show_hidden && name.starts_with('.') {
                        continue;
                    }
                    let meta = entry.metadata().ok();
                    let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
                    if is_dir {
                        dirs.push((name, path, true, 0u64));
                    } else {
                        let lower = name.to_lowercase();
                        if self.only_backups
                            && !lower.ends_with(".tachibk")
                            && !lower.ends_with(".proto.gz")
                        {
                            continue;
                        }
                        let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
                        files.push((name, path, false, size));
                    }
                }
                dirs.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
                files.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
                self.entries.extend(dirs);
                self.entries.extend(files);
            }
            Err(e) => {
                self.error = Some(format!("Cannot read folder: {e}"));
            }
        }
    }
}

fn user_home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

fn format_bytes_short(n: u64) -> String {
    if n < 1024 {
        format!("{n} B")
    } else if n < 1024 * 1024 {
        format!("{:.1} KB", n as f64 / 1024.0)
    } else {
        format!("{:.1} MB", n as f64 / (1024.0 * 1024.0))
    }
}

/// Renders the built-in file picker inside a modal. Returns `Some(Ok(path))` on confirm,
/// `Some(Err(()))` on cancel, or `None` while still browsing.
fn render_in_app_file_picker(
    ui: &mut Ui,
    p: &Palette,
    picker: &mut InAppFilePicker,
) -> Option<Result<PathBuf, ()>> {
    let mut outcome: Option<Result<PathBuf, ()>> = None;
    let home = user_home_dir();
    let places: Vec<(&str, PathBuf)> = [
        ("Downloads", home.join("Downloads")),
        ("Home", home.clone()),
        ("Documents", home.join("Documents")),
        ("Desktop", home.join("Desktop")),
        ("Backups", default_backup_dir()),
    ]
    .into_iter()
    .filter(|(_, d)| d.is_dir())
    .collect();

    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 6.;
        for (label, dir) in places {
            let active = picker.current_dir == dir;
            let fill = if active { p.primary_container } else { p.surface_high };
            let fg = if active { p.on_primary_container } else { p.on_surface };
            let btn = egui::Button::new(RichText::new(label).font(font_medium(12.5)).color(fg))
                .fill(fill)
                .rounding(8.);
            if ui.add(btn).clicked() {
                picker.navigate(dir);
            }
        }
    });
    ui.add_space(6.);

    ui.horizontal(|ui| {
        let has_parent = picker.current_dir.parent().is_some();
        if m3_button(ui, p, ButtonKind::Tonal, "Up", None, has_parent).clicked() {
            if let Some(parent) = picker.current_dir.parent().map(Path::to_path_buf) {
                picker.navigate(parent);
            }
        }
        let resp = ui.add(
            egui::TextEdit::singleline(&mut picker.dir_input)
                .desired_width(ui.available_width() - 64.),
        );
        if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            let candidate = PathBuf::from(picker.dir_input.trim());
            if candidate.is_dir() {
                picker.navigate(candidate);
            }
        }
        if m3_button(ui, p, ButtonKind::Text, "Go", None, true).clicked() {
            let candidate = PathBuf::from(picker.dir_input.trim());
            if candidate.is_dir() {
                picker.navigate(candidate);
            }
        }
    });
    ui.add_space(4.);

    ui.horizontal(|ui| {
        let mut changed = false;
        if ui.checkbox(&mut picker.only_backups, ".tachibk only").changed() {
            changed = true;
        }
        ui.add_space(8.);
        if ui.checkbox(&mut picker.show_hidden, "Hidden files").changed() {
            changed = true;
        }
        if changed {
            picker.refresh();
        }
    });
    ui.add_space(4.);

    if let Some(err) = &picker.error {
        text(ui, err, 12.5, p.error);
    }

    let mut nav_to: Option<PathBuf> = None;
    let mut double_clicked_file: Option<PathBuf> = None;

    egui::Frame::none()
        .fill(p.surface_low)
        .stroke(egui::Stroke::new(1., p.outline_variant))
        .rounding(10.)
        .inner_margin(egui::Margin::same(6.))
        .show(ui, |ui| {
            ScrollArea::vertical()
                .id_salt("in_app_file_picker_list")
                .max_height(240.)
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width() - 4.);
                    if picker.entries.is_empty() {
                        ui.add_space(16.);
                        text(
                            ui,
                            if picker.only_backups {
                                "No folders or .tachibk files in this directory."
                            } else {
                                "Empty folder."
                            },
                            13.,
                            p.on_surface_variant,
                        );
                        ui.add_space(16.);
                    }
                    for (name, path, is_dir, size) in &picker.entries {
                        let is_selected = picker.selected_file.as_ref() == Some(path);
                        let row_fill = if is_selected {
                            p.primary_container
                        } else {
                            Color32::TRANSPARENT
                        };
                        let fg = if is_selected {
                            p.on_primary_container
                        } else if *is_dir {
                            p.primary
                        } else {
                            p.on_surface
                        };
                        let label = if *is_dir {
                            format!("[DIR]  {name}/")
                        } else {
                            format!("{name}   ({})", format_bytes_short(*size))
                        };
                        let resp = egui::Frame::none()
                            .fill(row_fill)
                            .rounding(6.)
                            .inner_margin(egui::Margin::symmetric(8., 5.))
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(label).font(font_regular(13.5)).color(fg),
                                    )
                                    .sense(Sense::click()),
                                )
                            })
                            .inner;
                        if resp.double_clicked() {
                            if *is_dir {
                                nav_to = Some(path.clone());
                            } else {
                                double_clicked_file = Some(path.clone());
                            }
                        } else if resp.clicked() {
                            if *is_dir {
                                nav_to = Some(path.clone());
                            } else {
                                picker.selected_file = Some(path.clone());
                                if picker.save_mode {
                                    picker.file_name_input = name.clone();
                                }
                            }
                        }
                    }
                });
        });

    if let Some(dir) = nav_to {
        picker.navigate(dir);
    }
    if let Some(file) = double_clicked_file {
        outcome = Some(Ok(file));
    }

    ui.add_space(8.);
    if picker.save_mode {
        ui.horizontal(|ui| {
            text(ui, "File name:", 13., p.on_surface_variant);
            ui.add(
                egui::TextEdit::singleline(&mut picker.file_name_input)
                    .desired_width(ui.available_width()),
            );
        });
        ui.add_space(8.);
    }

    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if picker.save_mode {
            let can_save = !picker.file_name_input.trim().is_empty();
            if m3_button(ui, p, ButtonKind::Filled, "Save here", Some(Icon::Check), can_save)
                .clicked()
            {
                let mut fname = picker.file_name_input.trim().to_string();
                if !fname.ends_with(".tachibk") && !fname.ends_with(".proto.gz") {
                    fname.push_str(".tachibk");
                }
                outcome = Some(Ok(picker.current_dir.join(fname)));
            }
        } else {
            let can_sel = picker.selected_file.is_some();
            if m3_button(ui, p, ButtonKind::Filled, "Select file", Some(Icon::Check), can_sel)
                .clicked()
            {
                if let Some(f) = picker.selected_file.clone() {
                    outcome = Some(Ok(f));
                }
            }
        }
        if m3_button(ui, p, ButtonKind::Text, "Cancel", None, true).clicked() {
            outcome = Some(Err(()));
        }
    });

    outcome
}

// ---------------------------------------------------------------- Backup modal state

pub(in crate::gui) enum BackupModalState {
    Export(ExportModal),
    Import(ImportModal),
}

pub(in crate::gui) struct ExportModal {
    pub options: BackupOptions,
    pub path_input: String,
    pub picking: Option<Receiver<PickResult>>,
    pub in_app_picker: Option<InAppFilePicker>,
    pub worker: Option<Receiver<Result<String, String>>>,
    pub status: Option<String>,
    pub error: Option<String>,
}

pub(in crate::gui) struct ImportModal {
    pub options: BackupOptions,
    pub path_input: String,
    pub parsed: Option<BackupData>,
    /// Selected category orders from `parsed.categories`.
    pub selected_categories: HashSet<i64>,
    pub include_uncategorized: bool,
    pub picking: Option<Receiver<PickResult>>,
    pub in_app_picker: Option<InAppFilePicker>,
    pub parsing: Option<Receiver<Result<(PathBuf, BackupData), String>>>,
    pub prefs_worker: Option<Receiver<Result<(usize, usize), String>>>,
    pub status: Option<String>,
    pub error: Option<String>,
}

// ---------------------------------------------------------------- Extension settings modal state

pub(in crate::gui) struct ExtensionSettingsState {
    pub pkg_name: String,
    pub ext_name: String,
    pub jar: PathBuf,
    pub kotatsu_parser: Option<String>,
    /// `(source_index, display_name)`
    pub sources: Vec<(usize, String)>,
    pub selected_pos: usize,
    pub screen: Option<SourcePreferencesScreen>,
    pub edit_drafts: HashMap<String, String>,
    pub loading: bool,
    pub error: Option<String>,
    pub status: Option<String>,
    pub rx: Option<Receiver<Result<SourcePreferencesScreen, String>>>,
}

// ---------------------------------------------------------------- Settings tab UI

impl ReaderApp {
    pub(in crate::gui) fn backup_settings_tab(&mut self, ui: &mut Ui, ctx: &Context, p: &Palette) {
        ui.add_space(21.);
        ui.label(
            RichText::new(tr("Yedekleme ve geri yükleme", "Backup and restore"))
                .font(font_bold(16.))
                .color(p.primary),
        );
        ui.add_space(8.);
        divider(ui, p);
        ui.add_space(10.);
        text(
            ui,
            tr(
                "Mihon (.tachibk) uyumlu yedekler oluşturun veya mevcut bir Mihon yedeğini kitaplığınıza aktarın.",
                "Create Mihon-compatible (.tachibk) backups or restore a backup from Mihon or ComicHut.",
            ),
            14.,
            p.on_surface_variant,
        );
        ui.add_space(14.);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 10.;
            if m3_button(
                ui,
                p,
                ButtonKind::Filled,
                tr("Yedek oluştur", "Create backup"),
                Some(Icon::Download),
                true,
            )
            .clicked()
            {
                self.open_create_backup_modal();
            }
            if m3_button(
                ui,
                p,
                ButtonKind::Tonal,
                tr("Yedekten geri yükle", "Restore backup"),
                Some(Icon::Folder),
                true,
            )
            .clicked()
            {
                self.open_restore_backup_modal(ctx);
            }
        });
        ui.add_space(16.);
        let dir = default_backup_dir();
        text(
            ui,
            &format!(
                "{}: {}",
                tr("Varsayılan yedek klasörü", "Default backup folder"),
                dir.display()
            ),
            13.,
            p.on_surface_variant,
        );
        if let Some(msg) = &self.desktop.last_backup_notice {
            ui.add_space(10.);
            text(ui, msg, 14., p.primary);
        }
    }

    pub(in crate::gui) fn open_create_backup_modal(&mut self) {
        let default_path = default_backup_dir().join(default_backup_filename());
        self.desktop.backup_modal = Some(BackupModalState::Export(ExportModal {
            options: BackupOptions::default(),
            path_input: default_path.to_string_lossy().into_owned(),
            picking: None,
            in_app_picker: None,
            worker: None,
            status: None,
            error: None,
        }));
    }

    pub(in crate::gui) fn open_restore_backup_modal(&mut self, ctx: &Context) {
        let start = {
            let dl = user_home_dir().join("Downloads");
            if dl.is_dir() { dl } else { default_backup_dir() }
        };
        let _ = fs::create_dir_all(default_backup_dir());
        let (tx, rx) = mpsc::channel();
        let ctx_c = ctx.clone();
        thread::spawn(move || {
            let _ = tx.send(pick_open_tachibk(&start));
            ctx_c.request_repaint();
        });
        self.desktop.backup_modal = Some(BackupModalState::Import(ImportModal {
            options: BackupOptions::default(),
            path_input: String::new(),
            parsed: None,
            selected_categories: HashSet::new(),
            include_uncategorized: true,
            picking: Some(rx),
            in_app_picker: None,
            parsing: None,
            prefs_worker: None,
            status: None,
            error: None,
        }));
    }

    pub(in crate::gui) fn open_extension_settings(&mut self, ctx: &Context, pkg_name: &str) {
        let Some(inst) = self
            .installed
            .iter()
            .find(|i| i.pkg_name == pkg_name)
            .cloned()
        else {
            return;
        };
        let jar = crate::extensions::installed_jar_path(&inst);
        let mut sources: Vec<(usize, String)> = self
            .online_sources
            .iter()
            .filter_map(|s| match &s.kind {
                OnlineSourceKind::Apk { pkg, index, .. } if pkg == pkg_name => {
                    let clean_name = s.name.trim_end_matches(" [APK]").to_string();
                    let label = if s.lang.is_empty() {
                        clean_name
                    } else {
                        format!("{clean_name} ({})", s.lang.to_uppercase())
                    };
                    Some((*index, label))
                }
                _ => None,
            })
            .collect();
        sources.sort_by_key(|(idx, _)| *idx);
        sources.dedup_by_key(|(idx, _)| *idx);
        if sources.is_empty() {
            sources.push((0, inst.name.clone()));
        }
        let first_idx = sources[0].0;
        let (tx, rx) = mpsc::channel();
        let jar_c = jar.clone();
        let ctx_c = ctx.clone();
        thread::spawn(move || {
            let _ = tx.send(apk_bridge::get_preferences(&jar_c, first_idx));
            ctx_c.request_repaint();
        });
        self.desktop.extension_settings = Some(ExtensionSettingsState {
            pkg_name: pkg_name.to_string(),
            ext_name: inst.name.clone(),
            jar,
            kotatsu_parser: None,
            sources,
            selected_pos: 0,
            screen: None,
            edit_drafts: HashMap::new(),
            loading: true,
            error: None,
            status: None,
            rx: Some(rx),
        });
    }

    pub(in crate::gui) fn open_kotatsu_source_settings(
        &mut self,
        ctx: &Context,
        parser_name: &str,
        display_name: &str,
    ) {
        let (tx, rx) = mpsc::channel();
        let parser_c = parser_name.to_string();
        let ctx_c = ctx.clone();
        thread::spawn(move || {
            let _ = tx.send(crate::kotatsu_bridge::get_preferences(&parser_c));
            ctx_c.request_repaint();
        });
        self.desktop.extension_settings = Some(ExtensionSettingsState {
            pkg_name: format!("kotatsu:{parser_name}"),
            ext_name: display_name.to_string(),
            jar: PathBuf::new(),
            kotatsu_parser: Some(parser_name.to_string()),
            sources: vec![(0, display_name.to_string())],
            selected_pos: 0,
            screen: None,
            edit_drafts: HashMap::new(),
            loading: true,
            error: None,
            status: None,
            rx: Some(rx),
        });
    }

    pub(in crate::gui) fn open_extension_settings_for_source(
        &mut self,
        ctx: &Context,
        source: &OnlineSource,
    ) {
        if let OnlineSourceKind::Kotatsu { parser_name } = &source.kind {
            self.open_kotatsu_source_settings(ctx, parser_name, &display_source_name(&source.name));
            return;
        }
        if let OnlineSourceKind::Apk { pkg, index, .. } = &source.kind {
            self.open_extension_settings(ctx, pkg);
            if let Some(st) = self.desktop.extension_settings.as_mut() {
                if let Some(pos) = st.sources.iter().position(|(idx, _)| idx == index) {
                    if pos != st.selected_pos {
                        st.selected_pos = pos;
                        let jar_c = st.jar.clone();
                        let target_idx = *index;
                        let (tx, rx) = mpsc::channel();
                        let ctx_c = ctx.clone();
                        thread::spawn(move || {
                            let _ = tx.send(apk_bridge::get_preferences(&jar_c, target_idx));
                            ctx_c.request_repaint();
                        });
                        st.rx = Some(rx);
                        st.loading = true;
                        st.screen = None;
                    }
                }
            }
        }
    }

    // ---------------------------------------------------------------- modal rendering

    pub(in crate::gui) fn backup_and_ext_modals(&mut self, ctx: &Context, p: &Palette) {
        self.render_backup_modal(ctx, p);
        self.render_extension_settings_modal(ctx, p);
    }

    fn render_backup_modal(&mut self, ctx: &Context, p: &Palette) {
        if self.desktop.backup_modal.is_none() {
            return;
        }
        let is_export = matches!(self.desktop.backup_modal, Some(BackupModalState::Export(_)));
        if is_export {
            self.render_export_modal(ctx, p);
        } else {
            self.render_import_modal(ctx, p);
        }
    }

    fn render_export_modal(&mut self, ctx: &Context, p: &Palette) {
        let mut close = false;
        let mut trigger_pick = false;
        let mut trigger_export = false;

        if let Some(BackupModalState::Export(st)) = self.desktop.backup_modal.as_mut() {
            if let Some(rx) = &st.picking {
                if let Ok(res) = rx.try_recv() {
                    st.picking = None;
                    match res {
                        PickResult::Selected(path) => {
                            st.path_input = path.to_string_lossy().into_owned();
                            st.error = None;
                        }
                        PickResult::Cancelled => {}
                        PickResult::Unavailable => {
                            st.in_app_picker = Some(InAppFilePicker::save_mode(PathBuf::from(
                                st.path_input.trim(),
                            )));
                            st.error = None;
                        }
                        PickResult::Err(e) => st.error = Some(e),
                    }
                }
            }
            if let Some(rx) = &st.worker {
                if let Ok(res) = rx.try_recv() {
                    st.worker = None;
                    match res {
                        Ok(msg) => {
                            st.status = Some(msg.clone());
                            st.error = None;
                            self.desktop.last_backup_notice = Some(msg);
                        }
                        Err(e) => {
                            st.error = Some(e);
                            st.status = None;
                        }
                    }
                }
            }
        }

        let screen = ctx.screen_rect();
        egui::Area::new(egui::Id::new("backup_export_backdrop"))
            .fixed_pos(screen.min)
            .order(egui::Order::Middle)
            .show(ctx, |ui| {
                let resp = ui.allocate_response(screen.size(), Sense::click());
                ui.painter()
                    .rect_filled(screen, 0., Color32::from_black_alpha(150));
                if resp.clicked() {
                    close = true;
                }
            });

        egui::Window::new(tr("Yedek oluştur (.tachibk)", "Create backup (.tachibk)"))
            .id(egui::Id::new("backup_export_modal"))
            .collapsible(false)
            .resizable(false)
            .title_bar(false)
            .anchor(Align2::CENTER_CENTER, vec2(0., 0.))
            .fixed_size(vec2(520., 500.))
            .order(egui::Order::Foreground)
            .frame(
                egui::Frame::window(&ctx.style())
                    .fill(p.surface_container)
                    .stroke(egui::Stroke::new(1., p.outline_variant))
                    .rounding(14.)
                    .inner_margin(egui::Margin::same(20.)),
            )
            .show(ctx, |ui| {
                let Some(BackupModalState::Export(st)) = self.desktop.backup_modal.as_mut() else {
                    return;
                };
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(tr("Yedek oluştur", "Create backup"))
                            .font(font_bold(19.))
                            .color(p.on_surface),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icon_button(ui, p, Icon::Close, tr("Kapat", "Close")).clicked() {
                            close = true;
                        }
                    });
                });
                if let Some(picker) = st.in_app_picker.as_mut() {
                    ui.add_space(8.);
                    if let Some(res) = render_in_app_file_picker(ui, p, picker) {
                        st.in_app_picker = None;
                        if let Ok(path) = res {
                            st.path_input = path.to_string_lossy().into_owned();
                            st.error = None;
                        }
                    }
                    return;
                }
                ui.add_space(6.);
                text(
                    ui,
                    tr(
                        "Yedeğe dahil edilecek verileri seçin:",
                        "Select what to include in the backup:",
                    ),
                    13.5,
                    p.on_surface_variant,
                );
                ui.add_space(10.);
                ui.horizontal(|ui| {
                    if m3_button(ui, p, ButtonKind::Text, tr("Tümünü seç", "Select all"), None, true)
                        .clicked()
                    {
                        st.options = BackupOptions::default();
                    }
                    if m3_button(ui, p, ButtonKind::Text, tr("Hiçbiri", "Select none"), None, true)
                        .clicked()
                    {
                        st.options = BackupOptions {
                            library_entries: false,
                            chapters: false,
                            tracking: false,
                            history: false,
                            categories: false,
                            read_entries: false,
                            extensions: false,
                            extension_settings: false,
                        };
                    }
                });
                ui.add_space(6.);
                egui::Frame::none()
                    .fill(p.surface_low)
                    .rounding(10.)
                    .inner_margin(egui::Margin::same(12.))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.checkbox(&mut st.options.library_entries, tr("Kitaplık girdileri", "Library entries"));
                        ui.checkbox(&mut st.options.chapters, tr("Bölümler ve okuma durumu", "Chapters"));
                        ui.checkbox(&mut st.options.tracking, tr("Takip (Tracking)", "Tracking"));
                        ui.checkbox(&mut st.options.history, tr("Geçmiş", "History"));
                        ui.checkbox(&mut st.options.categories, tr("Kategoriler", "Categories"));
                        ui.checkbox(&mut st.options.read_entries, tr("Okunan tüm girdiler (kitaplık dışı dahil)", "All read entries"));
                        ui.checkbox(&mut st.options.extensions, tr("Uzantılar ve depolar", "Extensions & repositories"));
                        ui.checkbox(&mut st.options.extension_settings, tr("Uzantı ayarları", "Extension settings"));
                    });
                ui.add_space(12.);
                text(ui, tr("Hedef dosya", "Backup file"), 13.5, p.on_surface_variant);
                ui.add_space(4.);
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut st.path_input)
                            .desired_width(ui.available_width() - 108.),
                    );
                    if m3_button(
                        ui,
                        p,
                        ButtonKind::Tonal,
                        tr("Gözat…", "Browse…"),
                        None,
                        st.picking.is_none() && st.worker.is_none(),
                    )
                    .clicked()
                    {
                        trigger_pick = true;
                    }
                });
                ui.add_space(10.);
                if st.worker.is_some() {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        text(ui, tr("Yedek oluşturuluyor…", "Creating backup…"), 13.5, p.on_surface);
                    });
                }
                if let Some(err) = &st.error {
                    text(ui, err, 13., p.error);
                }
                if let Some(ok) = &st.status {
                    text(ui, ok, 13.5, p.primary);
                }
                ui.add_space(12.);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let any_selected = st.options.library_entries
                        || st.options.chapters
                        || st.options.tracking
                        || st.options.history
                        || st.options.categories
                        || st.options.read_entries
                        || st.options.extensions
                        || st.options.extension_settings;
                    if m3_button(
                        ui,
                        p,
                        ButtonKind::Filled,
                        tr("Yedek oluştur", "Create backup"),
                        Some(Icon::Check),
                        any_selected && !st.path_input.trim().is_empty() && st.worker.is_none(),
                    )
                    .clicked()
                    {
                        trigger_export = true;
                    }
                    if m3_button(ui, p, ButtonKind::Text, tr("Kapat", "Close"), None, true).clicked()
                    {
                        close = true;
                    }
                });
            });

        if trigger_pick {
            if let Some(BackupModalState::Export(st)) = self.desktop.backup_modal.as_mut() {
                let current = PathBuf::from(st.path_input.trim());
                let (tx, rx) = mpsc::channel();
                let ctx_c = ctx.clone();
                thread::spawn(move || {
                    let _ = tx.send(pick_save_tachibk(&current));
                    ctx_c.request_repaint();
                });
                st.picking = Some(rx);
            }
        }
        if trigger_export {
            self.start_backup_export(ctx);
        }
        if close {
            self.desktop.backup_modal = None;
        }
    }

    fn start_backup_export(&mut self, ctx: &Context) {
        let (opts, target_path) = {
            let Some(BackupModalState::Export(st)) = self.desktop.backup_modal.as_ref() else {
                return;
            };
            (st.options.clone(), PathBuf::from(st.path_input.trim()))
        };
        let data = self.build_backup_data(&opts);
        let export_prefs = opts.extension_settings;
        let jars: Vec<PathBuf> = self
            .installed
            .iter()
            .map(crate::extensions::installed_jar_path)
            .collect();
        let (tx, rx) = mpsc::channel();
        let ctx_c = ctx.clone();
        thread::spawn(move || {
            let mut data = data;
            if export_prefs && !jars.is_empty() {
                if let Ok(prefs) = apk_bridge::export_source_preferences(&jars) {
                    data.source_preferences = prefs;
                }
            }
            let res = backup::write_tachibk(&target_path, &data).map(|()| {
                format!(
                    "Backup saved to {} ({} titles, {} categories, {} repos, {} extension settings)",
                    target_path.display(),
                    data.manga.len(),
                    data.categories.len(),
                    data.extension_repos.len(),
                    data.source_preferences.len()
                )
            });
            let _ = tx.send(res);
            ctx_c.request_repaint();
        });
        if let Some(BackupModalState::Export(st)) = self.desktop.backup_modal.as_mut() {
            st.worker = Some(rx);
            st.error = None;
            st.status = None;
        }
    }

    fn build_backup_data(&self, opts: &BackupOptions) -> BackupData {
        let mut data = BackupData::default();
        let mut source_num_by_id: HashMap<String, (i64, String)> = HashMap::new();
        let mut seen_sources: HashSet<i64> = HashSet::new();

        for src in &self.online_sources {
            let num_id = match &src.kind {
                OnlineSourceKind::Apk { source_id_num, .. } if *source_id_num != 0 => {
                    *source_id_num
                }
                _ => stable_hash_i64(&src.id),
            };
            let clean_name = src.name.trim_end_matches(" [APK]").to_string();
            source_num_by_id.insert(src.id.clone(), (num_id, clean_name.clone()));
            if seen_sources.insert(num_id) {
                data.sources.push(BackupSource {
                    name: clean_name,
                    source_id: num_id,
                });
            }
        }

        // Categories
        let mut cat_order_by_name: HashMap<String, i64> = HashMap::new();
        if opts.categories {
            for (i, name) in self.desktop.categories.names.iter().enumerate() {
                let order = i as i64;
                cat_order_by_name.insert(name.clone(), order);
                data.categories.push(BackupCategory {
                    name: name.clone(),
                    order,
                    id: order + 1,
                    flags: 0,
                });
            }
        }

        let tracking_map = if opts.tracking {
            backup::load_tracking()
        } else {
            HashMap::new()
        };

        // Group progress by manga title
        let mut progress_by_manga: HashMap<&str, Vec<(&str, &ProgressEntry)>> = HashMap::new();
        for ((manga, chapter), entry) in &self.progress.entries {
            progress_by_manga
                .entry(manga.as_str())
                .or_default()
                .push((chapter.as_str(), entry));
        }

        let mut exported_titles: HashSet<String> = HashSet::new();

        // 1. Library entries (favorite = true)
        if opts.library_entries {
            for (title, entry) in &self.online_library {
                exported_titles.insert(title.clone());
                let (src_num, src_name) = source_num_by_id
                    .get(&entry.source_id)
                    .cloned()
                    .unwrap_or_else(|| {
                        let parsed = entry
                            .source_id
                            .strip_prefix("mihon:")
                            .and_then(|s| s.parse::<i64>().ok())
                            .unwrap_or_else(|| stable_hash_i64(&entry.source_id));
                        (parsed, entry.source_label.clone())
                    });
                if seen_sources.insert(src_num) {
                    data.sources.push(BackupSource {
                        name: src_name,
                        source_id: src_num,
                    });
                }
                let mut m = BackupManga {
                    source: src_num,
                    url: entry.online_url.clone(),
                    title: title.clone(),
                    author: entry.author.clone(),
                    description: entry.description.clone(),
                    thumbnail_url: entry.thumbnail.clone(),
                    date_added: entry.added_at as i64,
                    favorite: true,
                    ..Default::default()
                };
                if opts.categories {
                    for cat_name in self.desktop.categories.get_for_manga(title) {
                        if let Some(&ord) = cat_order_by_name.get(&cat_name) {
                            m.categories.push(ord);
                        }
                    }
                }
                if opts.tracking {
                    if let Some(tr_list) = tracking_map.get(title) {
                        m.tracking = tr_list.clone();
                    }
                }
                if let Some(ch_list) = progress_by_manga.get(title.as_str()) {
                    for &(ch_name, pe) in ch_list {
                        let ch_url = format!("comichut://chapter/{ch_name}");
                        if opts.chapters {
                            m.chapters.push(BackupChapter {
                                url: ch_url.clone(),
                                name: ch_name.to_string(),
                                read: progress_is_completed(pe),
                                last_page_read: pe.page as i64,
                                chapter_number: library_ops::extract_chapter_number(ch_name)
                                    .unwrap_or(-1.0),
                                ..Default::default()
                            });
                        }
                        if opts.history && pe.at > 0 {
                            m.history.push(BackupHistory {
                                url: ch_url,
                                last_read: pe.at as i64,
                                read_duration: 0,
                            });
                        }
                    }
                }
                data.manga.push(m);
            }
        }

        // 2. All read entries (non-library manga present in progress / history_meta)
        if opts.read_entries {
            for (title, ch_list) in &progress_by_manga {
                if exported_titles.contains(*title) {
                    continue;
                }
                let meta = self.history_meta.get(*title);
                let (src_num, url, author, thumb, desc) = if let Some(hm) = meta {
                    let (sn, sn_name) = source_num_by_id
                        .get(&hm.source_id)
                        .cloned()
                        .unwrap_or_else(|| {
                            let parsed = hm
                                .source_id
                                .strip_prefix("mihon:")
                                .and_then(|s| s.parse::<i64>().ok())
                                .unwrap_or_else(|| stable_hash_i64(&hm.source_id));
                            (parsed, hm.source_label.clone())
                        });
                    if seen_sources.insert(sn) {
                        data.sources.push(BackupSource {
                            name: sn_name,
                            source_id: sn,
                        });
                    }
                    (
                        sn,
                        hm.online_url.clone(),
                        hm.author.clone(),
                        hm.thumbnail.clone(),
                        hm.description.clone(),
                    )
                } else {
                    (0, String::new(), String::new(), String::new(), String::new())
                };
                let mut m = BackupManga {
                    source: src_num,
                    url,
                    title: (*title).to_string(),
                    author,
                    thumbnail_url: thumb,
                    description: desc,
                    favorite: false,
                    ..Default::default()
                };
                for &(ch_name, pe) in ch_list {
                    let ch_url = format!("comichut://chapter/{ch_name}");
                    if opts.chapters {
                        m.chapters.push(BackupChapter {
                            url: ch_url.clone(),
                            name: ch_name.to_string(),
                            read: progress_is_completed(pe),
                            last_page_read: pe.page as i64,
                            chapter_number: library_ops::extract_chapter_number(ch_name)
                                .unwrap_or(-1.0),
                            ..Default::default()
                        });
                    }
                    if opts.history && pe.at > 0 {
                        m.history.push(BackupHistory {
                            url: ch_url,
                            last_read: pe.at as i64,
                            read_duration: 0,
                        });
                    }
                }
                data.manga.push(m);
            }
        }

        // 3. Extension repositories
        if opts.extensions {
            for repo in &self.repos {
                let base_url = repo
                    .index_url
                    .trim_end_matches("/index.min.json")
                    .trim_end_matches("/index.json")
                    .trim_end_matches("/index.pb")
                    .to_string();
                data.extension_repos.push(BackupExtensionRepo {
                    base_url,
                    name: repo.name.clone(),
                    short_name: repo.badge_label.clone(),
                    website: repo.contact_website.clone(),
                    signing_key_fingerprint: repo.signing_key.clone(),
                });
            }
        }

        data
    }

    // ---------------------------------------------------------------- Import modal

    fn render_import_modal(&mut self, ctx: &Context, p: &Palette) {
        let mut close = false;
        let mut trigger_pick = false;
        let mut trigger_parse: Option<PathBuf> = None;
        let mut trigger_restore = false;

        if let Some(BackupModalState::Import(st)) = self.desktop.backup_modal.as_mut() {
            if let Some(rx) = &st.picking {
                if let Ok(res) = rx.try_recv() {
                    st.picking = None;
                    match res {
                        PickResult::Selected(path) => {
                            st.path_input = path.to_string_lossy().into_owned();
                            st.error = None;
                            trigger_parse = Some(path);
                        }
                        PickResult::Cancelled => {
                            if st.parsed.is_none() && st.path_input.is_empty() {
                                close = true;
                            }
                        }
                        PickResult::Unavailable => {
                            let start = {
                                let dl = user_home_dir().join("Downloads");
                                if dl.is_dir() { dl } else { default_backup_dir() }
                            };
                            st.in_app_picker = Some(InAppFilePicker::open_mode(start));
                            st.error = None;
                        }
                        PickResult::Err(e) => st.error = Some(e),
                    }
                }
            }
            if let Some(rx) = &st.parsing {
                if let Ok(res) = rx.try_recv() {
                    st.parsing = None;
                    match res {
                        Ok((path, data)) => {
                            st.path_input = path.to_string_lossy().into_owned();
                            st.selected_categories =
                                data.categories.iter().map(|c| c.order).collect();
                            st.include_uncategorized = true;
                            st.parsed = Some(data);
                            st.error = None;
                        }
                        Err(e) => {
                            st.error = Some(e);
                            st.parsed = None;
                        }
                    }
                }
            }
            if let Some(rx) = &st.prefs_worker {
                if let Ok(res) = rx.try_recv() {
                    st.prefs_worker = None;
                    match res {
                        Ok((sources, prefs)) => {
                            let suffix = format!(
                                " Restored {prefs} extension settings across {sources} sources."
                            );
                            if let Some(s) = st.status.as_mut() {
                                s.push_str(&suffix);
                                self.desktop.last_backup_notice = Some(s.clone());
                            }
                        }
                        Err(e) => {
                            st.error = Some(format!("Extension settings import warning: {e}"));
                        }
                    }
                }
            }
        }

        if let Some(path) = trigger_parse.take() {
            if let Some(BackupModalState::Import(st)) = self.desktop.backup_modal.as_mut() {
                let (tx, rx) = mpsc::channel();
                let ctx_c = ctx.clone();
                thread::spawn(move || {
                    let res = backup::read_tachibk(&path).map(|d| (path, d));
                    let _ = tx.send(res);
                    ctx_c.request_repaint();
                });
                st.parsing = Some(rx);
            }
        }

        if close {
            self.desktop.backup_modal = None;
            return;
        }

        let screen = ctx.screen_rect();
        egui::Area::new(egui::Id::new("backup_import_backdrop"))
            .fixed_pos(screen.min)
            .order(egui::Order::Middle)
            .show(ctx, |ui| {
                let resp = ui.allocate_response(screen.size(), Sense::click());
                ui.painter()
                    .rect_filled(screen, 0., Color32::from_black_alpha(150));
                if resp.clicked() {
                    close = true;
                }
            });

        egui::Window::new(tr("Yedekten geri yükle (.tachibk)", "Restore backup (.tachibk)"))
            .id(egui::Id::new("backup_import_modal"))
            .collapsible(false)
            .resizable(false)
            .title_bar(false)
            .anchor(Align2::CENTER_CENTER, vec2(0., 0.))
            .default_width(560.)
            .min_width(560.)
            .max_width(560.)
            .order(egui::Order::Foreground)
            .frame(
                egui::Frame::window(&ctx.style())
                    .fill(p.surface_container)
                    .stroke(egui::Stroke::new(1., p.outline_variant))
                    .rounding(14.)
                    .inner_margin(egui::Margin::same(20.)),
            )
            .show(ctx, |ui| {
                let Some(BackupModalState::Import(st)) = self.desktop.backup_modal.as_mut() else {
                    return;
                };
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(tr("Yedekten geri yükle", "Restore backup"))
                            .font(font_bold(19.))
                            .color(p.on_surface),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icon_button(ui, p, Icon::Close, tr("Kapat", "Close")).clicked() {
                            close = true;
                        }
                    });
                });
                if let Some(picker) = st.in_app_picker.as_mut() {
                    ui.add_space(8.);
                    if let Some(res) = render_in_app_file_picker(ui, p, picker) {
                        st.in_app_picker = None;
                        if let Ok(path) = res {
                            st.path_input = path.to_string_lossy().into_owned();
                            st.error = None;
                            trigger_parse = Some(path);
                        }
                    }
                    return;
                }
                ui.add_space(8.);
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut st.path_input)
                            .hint_text(tr(".tachibk dosya yolu…", "Path to .tachibk file…"))
                            .desired_width(ui.available_width() - 180.),
                    );
                    if m3_button(
                        ui,
                        p,
                        ButtonKind::Tonal,
                        tr("Gözat…", "Browse…"),
                        None,
                        st.picking.is_none() && st.parsing.is_none(),
                    )
                    .clicked()
                    {
                        trigger_pick = true;
                    }
                    if m3_button(
                        ui,
                        p,
                        ButtonKind::Text,
                        tr("Oku", "Load"),
                        None,
                        !st.path_input.trim().is_empty() && st.parsing.is_none(),
                    )
                    .clicked()
                    {
                        trigger_parse = Some(PathBuf::from(st.path_input.trim()));
                    }
                });
                ui.add_space(8.);
                if st.picking.is_some() || st.parsing.is_some() {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        text(
                            ui,
                            if st.picking.is_some() {
                                tr("Dosya seçiliyor…", "Selecting backup file…")
                            } else {
                                tr("Yedek okunuyor…", "Reading backup file…")
                            },
                            13.5,
                            p.on_surface_variant,
                        );
                    });
                }
                if let Some(err) = &st.error {
                    text(ui, err, 13., p.error);
                }
                if let Some(ok) = &st.status {
                    text(ui, ok, 13.5, p.primary);
                }
                if let Some(data) = &st.parsed {
                    let lib_count = data.manga.iter().filter(|m| m.favorite).count();
                    let read_only_count = data.manga.iter().filter(|m| !m.favorite).count();
                    let ch_count: usize = data.manga.iter().map(|m| m.chapters.len()).sum();
                    let hist_count: usize = data.manga.iter().map(|m| m.history.len()).sum();
                    let track_count: usize = data.manga.iter().map(|m| m.tracking.len()).sum();
                    let cat_count = data.categories.len();
                    let repo_count = data.extension_repos.len();
                    let pref_count = data.source_preferences.len();

                    ScrollArea::vertical()
                        .id_salt("backup_import_scroll")
                        .max_height(415.)
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width() - 8.);
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(tr("Geri yüklenecek veriler", "What to restore"))
                                        .font(font_medium(14.5))
                                        .color(p.primary),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if m3_button(ui, p, ButtonKind::Text, tr("Hiçbiri", "None"), None, true)
                                        .clicked()
                                    {
                                        st.options = BackupOptions {
                                            library_entries: false,
                                            chapters: false,
                                            tracking: false,
                                            history: false,
                                            categories: false,
                                            read_entries: false,
                                            extensions: false,
                                            extension_settings: false,
                                        };
                                    }
                                    if m3_button(ui, p, ButtonKind::Text, tr("Tümü", "All"), None, true)
                                        .clicked()
                                    {
                                        st.options = BackupOptions::default();
                                    }
                                });
                            });
                            egui::Frame::none()
                                .fill(p.surface_low)
                                .rounding(10.)
                                .inner_margin(egui::Margin::same(10.))
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.checkbox(
                                        &mut st.options.library_entries,
                                        format!("{} ({lib_count})", tr("Kitaplık girdileri", "Library entries")),
                                    );
                                    ui.checkbox(
                                        &mut st.options.chapters,
                                        format!("{} ({ch_count})", tr("Bölümler ve okuma durumu", "Chapters")),
                                    );
                                    ui.checkbox(
                                        &mut st.options.tracking,
                                        format!("{} ({track_count})", tr("Takip (Tracking)", "Tracking")),
                                    );
                                    ui.checkbox(
                                        &mut st.options.history,
                                        format!("{} ({hist_count})", tr("Geçmiş", "History")),
                                    );
                                    ui.checkbox(
                                        &mut st.options.categories,
                                        format!("{} ({cat_count})", tr("Kategoriler", "Categories")),
                                    );
                                    ui.checkbox(
                                        &mut st.options.read_entries,
                                        format!("{} ({read_only_count})", tr("Okunan tüm girdiler", "All read entries")),
                                    );
                                    ui.checkbox(
                                        &mut st.options.extensions,
                                        format!("{} ({repo_count})", tr("Uzantılar ve depolar", "Extensions & repositories")),
                                    );
                                    ui.checkbox(
                                        &mut st.options.extension_settings,
                                        format!("{} ({pref_count})", tr("Uzantı ayarları", "Extension settings")),
                                    );
                                });

                            // Category selection
                            if st.options.library_entries || st.options.categories {
                                ui.add_space(12.);
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(tr(
                                            "Geri yüklenecek kategoriler",
                                            "Categories to restore",
                                        ))
                                        .font(font_medium(14.5))
                                        .color(p.primary),
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if m3_button(ui, p, ButtonKind::Text, tr("Hiçbiri", "None"), None, true)
                                            .clicked()
                                        {
                                            st.selected_categories.clear();
                                            st.include_uncategorized = false;
                                        }
                                        if m3_button(ui, p, ButtonKind::Text, tr("Tümü", "All"), None, true)
                                            .clicked()
                                        {
                                            st.selected_categories =
                                                data.categories.iter().map(|c| c.order).collect();
                                            st.include_uncategorized = true;
                                        }
                                    });
                                });
                                egui::Frame::none()
                                    .fill(p.surface_low)
                                    .rounding(10.)
                                    .inner_margin(egui::Margin::same(10.))
                                    .show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        let uncat_count = data
                                            .manga
                                            .iter()
                                            .filter(|m| m.favorite && m.categories.is_empty())
                                            .count();
                                        ui.checkbox(
                                            &mut st.include_uncategorized,
                                            format!(
                                                "{} ({uncat_count})",
                                                tr("Kategorisiz", "Uncategorized")
                                            ),
                                        );
                                        for cat in &data.categories {
                                            let c_count = data
                                                .manga
                                                .iter()
                                                .filter(|m| {
                                                    m.favorite && m.categories.contains(&cat.order)
                                                })
                                                .count();
                                            let mut checked =
                                                st.selected_categories.contains(&cat.order);
                                            if ui
                                                .checkbox(
                                                    &mut checked,
                                                    format!("{} ({c_count})", cat.name),
                                                )
                                                .changed()
                                            {
                                                if checked {
                                                    st.selected_categories.insert(cat.order);
                                                } else {
                                                    st.selected_categories.remove(&cat.order);
                                                }
                                            }
                                        }
                                    });
                            }
                        });
                }

                ui.add_space(12.);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let can_restore = st.parsed.is_some()
                        && st.parsing.is_none()
                        && st.prefs_worker.is_none();
                    if m3_button(
                        ui,
                        p,
                        ButtonKind::Filled,
                        tr("Geri yükle", "Restore"),
                        Some(Icon::Check),
                        can_restore,
                    )
                    .clicked()
                    {
                        trigger_restore = true;
                    }
                    if m3_button(ui, p, ButtonKind::Text, tr("Kapat", "Close"), None, true).clicked()
                    {
                        close = true;
                    }
                });
            });

        if trigger_pick {
            if let Some(BackupModalState::Import(st)) = self.desktop.backup_modal.as_mut() {
                let start = default_backup_dir();
                let (tx, rx) = mpsc::channel();
                let ctx_c = ctx.clone();
                thread::spawn(move || {
                    let _ = tx.send(pick_open_tachibk(&start));
                    ctx_c.request_repaint();
                });
                st.picking = Some(rx);
            }
        }
        if let Some(path) = trigger_parse.take() {
            if let Some(BackupModalState::Import(st)) = self.desktop.backup_modal.as_mut() {
                let (tx, rx) = mpsc::channel();
                let ctx_c = ctx.clone();
                thread::spawn(move || {
                    let res = backup::read_tachibk(&path).map(|d| (path, d));
                    let _ = tx.send(res);
                    ctx_c.request_repaint();
                });
                st.parsing = Some(rx);
            }
        }
        if trigger_restore {
            self.apply_backup_restore(ctx);
        }
        if close {
            self.desktop.backup_modal = None;
        }
    }

    fn apply_backup_restore(&mut self, ctx: &Context) {
        let (data, opts, selected_cats, include_uncat) = {
            let Some(BackupModalState::Import(st)) = self.desktop.backup_modal.as_ref() else {
                return;
            };
            let Some(data) = st.parsed.clone() else {
                return;
            };
            (
                data,
                st.options.clone(),
                st.selected_categories.clone(),
                st.include_uncategorized,
            )
        };

        // Map BackupSource source_id -> name
        let backup_source_names: HashMap<i64, String> = data
            .sources
            .iter()
            .map(|s| (s.source_id, s.name.clone()))
            .collect();

        // Map installed numeric source_id and lowercase source name -> ComicHut OnlineSource
        let mut by_num: HashMap<i64, (String, String)> = HashMap::new();
        let mut by_name: HashMap<String, (String, String)> = HashMap::new();
        for src in &self.online_sources {
            let clean = src.name.trim_end_matches(" [APK]").to_string();
            if let OnlineSourceKind::Apk { source_id_num, .. } = &src.kind {
                if *source_id_num != 0 {
                    by_num.insert(*source_id_num, (src.id.clone(), clean.clone()));
                }
            }
            by_name
                .entry(clean.to_ascii_lowercase())
                .or_insert_with(|| (src.id.clone(), clean));
        }

        let resolve_source = |source_num: i64| -> (String, String) {
            if let Some(hit) = by_num.get(&source_num) {
                return hit.clone();
            }
            if let Some(bname) = backup_source_names.get(&source_num) {
                if let Some(hit) = by_name.get(&bname.to_ascii_lowercase()) {
                    return hit.clone();
                }
                return (format!("mihon:{source_num}"), bname.clone());
            }
            (format!("mihon:{source_num}"), format!("Source {source_num}"))
        };

        // 1. Categories
        let mut cat_name_by_order: HashMap<i64, String> = HashMap::new();
        let mut restored_cats = 0usize;
        if opts.categories {
            for cat in &data.categories {
                if selected_cats.contains(&cat.order) {
                    if let Some(created) = self.desktop.categories.create(&cat.name) {
                        cat_name_by_order.insert(cat.order, created);
                        restored_cats += 1;
                    }
                }
            }
        }

        // 2. Manga, Chapters, History, Tracking
        let mut restored_lib = 0usize;
        let mut restored_read = 0usize;
        let mut restored_chapters = 0usize;
        let mut restored_tracking = 0usize;
        let mut tracking_map = if opts.tracking {
            backup::load_tracking()
        } else {
            HashMap::new()
        };

        for m in &data.manga {
            if m.title.trim().is_empty() {
                continue;
            }
            let is_lib = m.favorite;
            if is_lib {
                if !opts.library_entries {
                    // Still allow read/chapter/history restore if user asked only for chapters/history
                    if !opts.chapters && !opts.history && !opts.tracking {
                        continue;
                    }
                } else {
                    let cat_ok = if m.categories.is_empty() {
                        include_uncat
                    } else {
                        m.categories.iter().any(|c| selected_cats.contains(c))
                    };
                    if !cat_ok {
                        continue;
                    }
                }
            } else if !opts.read_entries {
                continue;
            }

            let (source_id, source_label) = resolve_source(m.source);

            if is_lib && opts.library_entries {
                let latest_seen = m
                    .chapters
                    .first()
                    .map(|c| c.name.clone())
                    .unwrap_or_default();
                self.online_library
                    .entry(m.title.clone())
                    .or_insert_with(|| LibraryManga {
                        source_id: source_id.clone(),
                        online_url: m.url.clone(),
                        author: if !m.author.is_empty() {
                            m.author.clone()
                        } else {
                            m.artist.clone()
                        },
                        thumbnail: m.thumbnail_url.clone(),
                        description: m.description.clone(),
                        source_label: source_label.clone(),
                        chapter_count: m.chapters.len(),
                        latest_chapter_seen: latest_seen,
                        new_chapters: Vec::new(),
                        added_at: if m.date_added > 0 {
                            m.date_added as u64
                        } else {
                            now_ms()
                        },
                    });
                restored_lib += 1;

                if opts.categories && !m.categories.is_empty() {
                    let mut cats: Vec<String> = self.desktop.categories.get_for_manga(&m.title);
                    for ord in &m.categories {
                        if let Some(cname) = cat_name_by_order.get(ord) {
                            cats.push(cname.clone());
                        }
                    }
                    self.desktop.categories.set_for_manga(&m.title, cats);
                }
            } else if !is_lib && opts.read_entries {
                restored_read += 1;
            }

            // Build chapter url -> last_read map from BackupHistory
            let hist_by_url: HashMap<&str, u64> = m
                .history
                .iter()
                .map(|h| (h.url.as_str(), h.last_read.max(0) as u64))
                .collect();

            if opts.chapters || opts.history {
                let mut any_hist = false;
                for ch in &m.chapters {
                    let at = hist_by_url
                        .get(ch.url.as_str())
                        .copied()
                        .unwrap_or(0);
                    let include_ch = (opts.chapters && (ch.read || ch.last_page_read > 0))
                        || (opts.history && at > 0);
                    if !include_ch || ch.name.trim().is_empty() {
                        continue;
                    }
                    let (page, total) = if ch.read {
                        let p = ch.last_page_read.max(1) as usize;
                        (p, p + 1)
                    } else {
                        let p = ch.last_page_read.max(1) as usize;
                        (p, p + 10)
                    };
                    let key = (m.title.clone(), ch.name.clone());
                    let existing_at = self.progress.entries.get(&key).map(|e| e.at).unwrap_or(0);
                    let final_at = if opts.history && at > 0 {
                        at.max(existing_at)
                    } else if existing_at > 0 {
                        existing_at
                    } else {
                        1
                    };
                    self.progress.entries.insert(
                        key,
                        ProgressEntry {
                            page,
                            total,
                            at: final_at,
                        },
                    );
                    restored_chapters += 1;
                    if at > 0 {
                        any_hist = true;
                    }
                }
                if (any_hist || !is_lib) && !m.url.is_empty() {
                    self.history_meta
                        .entry(m.title.clone())
                        .or_insert_with(|| HistoryManga {
                            source_id: source_id.clone(),
                            online_url: m.url.clone(),
                            author: m.author.clone(),
                            thumbnail: m.thumbnail_url.clone(),
                            description: m.description.clone(),
                            source_label: source_label.clone(),
                        });
                }
            }

            if opts.tracking && !m.tracking.is_empty() {
                tracking_map.insert(m.title.clone(), m.tracking.clone());
                restored_tracking += m.tracking.len();
            }
        }

        if opts.library_entries {
            save_online_library(&self.online_library);
            self.reload_library();
        }
        if opts.chapters || opts.history || opts.read_entries {
            self.progress.save();
            save_history_meta(&self.history_meta);
        }
        if opts.tracking && restored_tracking > 0 {
            backup::save_tracking(&tracking_map);
        }

        // 3. Extension repos
        let mut restored_repos = 0usize;
        if opts.extensions {
            for r in &data.extension_repos {
                let raw = r.base_url.trim();
                if raw.is_empty() {
                    continue;
                }
                let index_url = if raw.ends_with(".json") || raw.ends_with(".pb") {
                    raw.to_string()
                } else {
                    format!("{}/index.min.json", raw.trim_end_matches('/'))
                };
                if !self
                    .repos
                    .iter()
                    .any(|existing| existing.index_url.eq_ignore_ascii_case(&index_url))
                {
                    let name = if !r.name.is_empty() {
                        r.name.clone()
                    } else if !r.short_name.is_empty() {
                        r.short_name.clone()
                    } else {
                        index_url.clone()
                    };
                    self.repos.push(extensions::ExtensionStore {
                        index_url: index_url.clone(),
                        name,
                        badge_label: r.short_name.clone(),
                        signing_key: r.signing_key_fingerprint.clone(),
                        contact_website: r.website.clone(),
                        contact_discord: None,
                        is_legacy: false,
                        extension_list_url: None,
                        icon_url: None,
                    });
                    restored_repos += 1;
                }
            }
            if restored_repos > 0 {
                let _ = extensions::save_repos(&self.repos);
                self.refresh_repos(ctx);
            }
        }

        // 4. Extension settings (async via Java bridge)
        let mut prefs_rx = None;
        if opts.extension_settings && !data.source_preferences.is_empty() {
            let entries: Vec<ExportedSourcePrefs> = data.source_preferences.clone();
            let (tx, rx) = mpsc::channel();
            let ctx_c = ctx.clone();
            thread::spawn(move || {
                let _ = tx.send(apk_bridge::import_source_preferences(&entries));
                ctx_c.request_repaint();
            });
            prefs_rx = Some(rx);
        }

        let summary = format!(
            "Restored {restored_lib} library entries, {restored_read} read entries, {restored_cats} categories, {restored_chapters} chapter states, {restored_tracking} tracking items, {restored_repos} repos."
        );
        self.desktop.last_backup_notice = Some(summary.clone());
        if let Some(BackupModalState::Import(st)) = self.desktop.backup_modal.as_mut() {
            st.status = Some(summary);
            st.error = None;
            st.prefs_worker = prefs_rx;
        }
    }

    // ---------------------------------------------------------------- Extension Settings modal

    fn render_extension_settings_modal(&mut self, ctx: &Context, p: &Palette) {
        if self.desktop.extension_settings.is_none() {
            return;
        }
        let mut close = false;
        let mut switch_source_pos: Option<usize> = None;
        let mut pending_save: Option<(String, ExtensionPrefKind, ExtensionPrefValue)> = None;

        if let Some(st) = self.desktop.extension_settings.as_mut() {
            if let Some(rx) = &st.rx {
                if let Ok(res) = rx.try_recv() {
                    st.rx = None;
                    st.loading = false;
                    match res {
                        Ok(screen) => {
                            st.edit_drafts.clear();
                            for pref in &screen.prefs {
                                if let ExtensionPrefValue::String(v) = &pref.value {
                                    if pref.kind == ExtensionPrefKind::EditText {
                                        st.edit_drafts.insert(pref.key.clone(), v.clone());
                                    }
                                }
                            }
                            st.screen = Some(screen);
                            st.error = None;
                            if st.status.is_some() {
                                st.status = Some(tr("Kaydedildi.", "Saved.").to_string());
                            }
                        }
                        Err(e) => {
                            st.error = Some(e);
                            st.status = None;
                        }
                    }
                }
            }
        }

        let screen = ctx.screen_rect();
        egui::Area::new(egui::Id::new("ext_settings_backdrop"))
            .fixed_pos(screen.min)
            .order(egui::Order::Middle)
            .show(ctx, |ui| {
                let resp = ui.allocate_response(screen.size(), Sense::click());
                ui.painter()
                    .rect_filled(screen, 0., Color32::from_black_alpha(150));
                if resp.clicked() {
                    close = true;
                }
            });

        egui::Window::new(tr("Uzantı ayarları", "Extension settings"))
            .id(egui::Id::new("ext_settings_modal"))
            .collapsible(false)
            .resizable(false)
            .title_bar(false)
            .anchor(Align2::CENTER_CENTER, vec2(0., 0.))
            .fixed_size(vec2(540., 540.))
            .order(egui::Order::Foreground)
            .frame(
                egui::Frame::window(&ctx.style())
                    .fill(p.surface_container)
                    .stroke(egui::Stroke::new(1., p.outline_variant))
                    .rounding(14.)
                    .inner_margin(egui::Margin::same(20.)),
            )
            .show(ctx, |ui| {
                let Some(st) = self.desktop.extension_settings.as_mut() else {
                    return;
                };
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "{} — {}",
                            st.ext_name,
                            tr("Uzantı ayarları", "Settings")
                        ))
                        .font(font_bold(18.))
                        .color(p.on_surface),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icon_button(ui, p, Icon::Close, tr("Kapat", "Close")).clicked() {
                            close = true;
                        }
                    });
                });
                ui.add_space(6.);

                if st.sources.len() > 1 {
                    ui.horizontal(|ui| {
                        text(ui, tr("Kaynak:", "Source:"), 13.5, p.on_surface_variant);
                        let current_label = st
                            .sources
                            .get(st.selected_pos)
                            .map(|(_, l)| l.as_str())
                            .unwrap_or("");
                        egui::ComboBox::from_id_salt("ext_settings_source_pick")
                            .selected_text(current_label)
                            .width(260.)
                            .show_ui(ui, |ui| {
                                for (i, (_, label)) in st.sources.iter().enumerate() {
                                    if ui.selectable_label(st.selected_pos == i, label).clicked()
                                        && i != st.selected_pos
                                    {
                                        switch_source_pos = Some(i);
                                    }
                                }
                            });
                    });
                    ui.add_space(8.);
                }

                divider(ui, p);
                ui.add_space(8.);

                if st.loading {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        text(
                            ui,
                            tr("Uzantı ayarları yükleniyor…", "Loading extension settings…"),
                            14.,
                            p.on_surface_variant,
                        );
                    });
                } else if let Some(err) = &st.error {
                    text(ui, err, 13.5, p.error);
                } else if let Some(scr) = st.screen.clone() {
                    if !scr.configurable || scr.prefs.is_empty() {
                        text(
                            ui,
                            tr(
                                "Bu uzantı yapılandırılabilir ayar sunmuyor.",
                                "This extension does not provide any configurable settings.",
                            ),
                            14.,
                            p.on_surface_variant,
                        );
                    } else {
                        ScrollArea::vertical()
                            .id_salt("ext_settings_scroll")
                            .max_height(400.)
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width() - 8.);
                                for pref in &scr.prefs {
                                    if let Some(change) = render_ext_pref_row(
                                        ui,
                                        p,
                                        pref,
                                        &mut st.edit_drafts,
                                    ) {
                                        pending_save = Some(change);
                                    }
                                    ui.add_space(6.);
                                }
                            });
                    }
                }
                if let Some(msg) = &st.status {
                    ui.add_space(6.);
                    text(ui, msg, 12.5, p.primary);
                }
                ui.add_space(10.);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if m3_button(ui, p, ButtonKind::Tonal, tr("Kapat", "Close"), None, true)
                        .clicked()
                    {
                        close = true;
                    }
                });
            });

        if let Some(pos) = switch_source_pos {
            if let Some(st) = self.desktop.extension_settings.as_mut() {
                if let Some(src_idx) = st.sources.get(pos).map(|(i, _)| *i) {
                    st.selected_pos = pos;
                    st.loading = true;
                    st.error = None;
                    st.status = None;
                    let jar_c = st.jar.clone();
                    let (tx, rx) = mpsc::channel();
                    let ctx_c = ctx.clone();
                    thread::spawn(move || {
                        let _ = tx.send(apk_bridge::get_preferences(&jar_c, src_idx));
                        ctx_c.request_repaint();
                    });
                    st.rx = Some(rx);
                }
            }
        }
        if let Some((key, kind, value)) = pending_save {
            if let Some(st) = self.desktop.extension_settings.as_mut() {
                // Optimistically update the visible preference immediately (no spinner blank-out)
                if let Some(scr) = st.screen.as_mut() {
                    if let Some(p_item) = scr.prefs.iter_mut().find(|p| p.key == key) {
                        p_item.value = value.clone();
                    }
                }
                let src_idx = st.sources.get(st.selected_pos).map(|(i, _)| *i).unwrap_or(0);
                let jar_c = st.jar.clone();
                let kotatsu_c = st.kotatsu_parser.clone();
                st.error = None;
                st.status = Some(tr("Kaydediliyor…", "Saving…").to_string());
                let (tx, rx) = mpsc::channel();
                let ctx_c = ctx.clone();
                thread::spawn(move || {
                    let res = if let Some(pn) = kotatsu_c {
                        crate::kotatsu_bridge::set_preference(&pn, &key, &kind, &value)
                    } else {
                        apk_bridge::set_preference(&jar_c, src_idx, &key, &kind, &value)
                    };
                    let _ = tx.send(res);
                    ctx_c.request_repaint();
                });
                st.rx = Some(rx);
            }
        }
        if close {
            self.desktop.extension_settings = None;
        }
    }
}

fn render_ext_pref_row(
    ui: &mut Ui,
    p: &Palette,
    pref: &ExtensionPref,
    edit_drafts: &mut HashMap<String, String>,
) -> Option<(String, ExtensionPrefKind, ExtensionPrefValue)> {
    let mut changed = None;
    egui::Frame::none()
        .fill(p.surface_low)
        .rounding(9.)
        .inner_margin(egui::Margin::symmetric(12., 9.))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.add_enabled_ui(pref.enabled, |ui| match pref.kind {
                ExtensionPrefKind::Switch | ExtensionPrefKind::CheckBox => {
                    let mut cur = matches!(pref.value, ExtensionPrefValue::Bool(true));
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.set_max_width(ui.available_width() - 56.);
                            ui.label(
                                RichText::new(&pref.title)
                                    .font(font_medium(14.))
                                    .color(p.on_surface),
                            );
                            if !pref.summary.is_empty() {
                                ui.label(
                                    RichText::new(&pref.summary)
                                        .font(font_regular(12.5))
                                        .color(p.on_surface_variant),
                                );
                            }
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.checkbox(&mut cur, "").changed() {
                                changed = Some((
                                    pref.key.clone(),
                                    pref.kind.clone(),
                                    ExtensionPrefValue::Bool(cur),
                                ));
                            }
                        });
                    });
                }
                ExtensionPrefKind::List => {
                    let cur_val = match &pref.value {
                        ExtensionPrefValue::String(s) => s.as_str(),
                        _ => "",
                    };
                    let cur_label = pref
                        .entry_values
                        .iter()
                        .position(|v| v == cur_val)
                        .and_then(|i| pref.entries.get(i))
                        .map(String::as_str)
                        .unwrap_or(cur_val);
                    ui.label(
                        RichText::new(&pref.title)
                            .font(font_medium(14.))
                            .color(p.on_surface),
                    );
                    if !pref.summary.is_empty() {
                        ui.label(
                            RichText::new(&pref.summary)
                                .font(font_regular(12.5))
                                .color(p.on_surface_variant),
                        );
                    }
                    ui.add_space(4.);
                    egui::ComboBox::from_id_salt(("ext_pref_list", &pref.key))
                        .selected_text(cur_label)
                        .width(280.)
                        .show_ui(ui, |ui| {
                            for (label, val) in
                                pref.entries.iter().zip(pref.entry_values.iter())
                            {
                                if ui.selectable_label(val == cur_val, label).clicked()
                                    && val != cur_val
                                {
                                    changed = Some((
                                        pref.key.clone(),
                                        ExtensionPrefKind::List,
                                        ExtensionPrefValue::String(val.clone()),
                                    ));
                                }
                            }
                        });
                }
                ExtensionPrefKind::MultiSelect => {
                    let mut cur_set: HashSet<String> = match &pref.value {
                        ExtensionPrefValue::StringSet(v) => v.iter().cloned().collect(),
                        _ => HashSet::new(),
                    };
                    ui.label(
                        RichText::new(&pref.title)
                            .font(font_medium(14.))
                            .color(p.on_surface),
                    );
                    if !pref.summary.is_empty() {
                        ui.label(
                            RichText::new(&pref.summary)
                                .font(font_regular(12.5))
                                .color(p.on_surface_variant),
                        );
                    }
                    ui.add_space(4.);
                    let mut modified = false;
                    if pref.entries.len() > 8 {
                        let sel_summary = if cur_set.is_empty() {
                            "None selected".to_string()
                        } else {
                            format!("{} selected", cur_set.len())
                        };
                        egui::CollapsingHeader::new(
                            RichText::new(sel_summary)
                                .font(font_medium(12.5))
                                .color(p.primary),
                        )
                        .id_salt(("ext_pref_multi", &pref.key))
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                for (label, val) in
                                    pref.entries.iter().zip(pref.entry_values.iter())
                                {
                                    let mut checked = cur_set.contains(val);
                                    if ui.checkbox(&mut checked, label).changed() {
                                        if checked {
                                            cur_set.insert(val.clone());
                                        } else {
                                            cur_set.remove(val);
                                        }
                                        modified = true;
                                    }
                                }
                            });
                        });
                    } else {
                        ui.horizontal_wrapped(|ui| {
                            for (label, val) in pref.entries.iter().zip(pref.entry_values.iter()) {
                                let mut checked = cur_set.contains(val);
                                if ui.checkbox(&mut checked, label).changed() {
                                    if checked {
                                        cur_set.insert(val.clone());
                                    } else {
                                        cur_set.remove(val);
                                    }
                                    modified = true;
                                }
                            }
                        });
                    }
                    if modified {
                        let mut list: Vec<String> = cur_set.into_iter().collect();
                        list.sort();
                        changed = Some((
                            pref.key.clone(),
                            ExtensionPrefKind::MultiSelect,
                            ExtensionPrefValue::StringSet(list),
                        ));
                    }
                }
                ExtensionPrefKind::EditText => {
                    ui.label(
                        RichText::new(&pref.title)
                            .font(font_medium(14.))
                            .color(p.on_surface),
                    );
                    if !pref.summary.is_empty() {
                        ui.label(
                            RichText::new(&pref.summary)
                                .font(font_regular(12.5))
                                .color(p.on_surface_variant),
                        );
                    }
                    ui.add_space(4.);
                    let draft = edit_drafts.entry(pref.key.clone()).or_insert_with(|| {
                        match &pref.value {
                            ExtensionPrefValue::String(s) => s.clone(),
                            _ => String::new(),
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(draft)
                                .desired_width(ui.available_width() - 84.),
                        );
                        if m3_button(ui, p, ButtonKind::Tonal, tr("Kaydet", "Save"), None, true)
                            .clicked()
                        {
                            changed = Some((
                                pref.key.clone(),
                                ExtensionPrefKind::EditText,
                                ExtensionPrefValue::String(draft.clone()),
                            ));
                        }
                    });
                }
            });
        });
    changed
}

fn stable_hash_i64(s: &str) -> i64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    (h & 0x7fff_ffff_ffff_ffff) as i64
}

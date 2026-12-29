use super::*;

impl ReaderApp {
    pub(in crate::gui) fn empty_state(
        &self,
        ui: &mut Ui,
        p: &Palette,
        icon: Icon,
        title: &str,
        subtitle: &str,
    ) {
        ui_theme::empty_state(ui, p, icon, title, subtitle);
    }
}

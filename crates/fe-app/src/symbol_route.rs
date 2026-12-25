//! Shared Quick Access → exact selected editor view navigation. Discovery
//! never opens a file, changes the selected tab, or writes document content.
use super::*;

#[derive(Clone, Copy)]
struct Origin {
    index: usize,
    widget: egui::Id,
    group: Option<group_workspace::ViewToken>,
}
impl Origin {
    fn capture(app: &App) -> Option<Self> {
        let index = app.checked_focused_copy().ok()??;
        let group = match app.groups.as_ref() {
            Some(g) => Some(g.focused_token(&app.tabs).ok()??),
            None => None,
        };
        Some(Self {
            index,
            widget: app.focused_editor_widget()?,
            group,
        })
    }
    fn current(self, copies: &[Tab]) -> Option<symbol_quick::Current<'_>> {
        let tab = copies.get(self.index)?;
        Some(symbol_quick::Current {
            copy: tab.id,
            widget: self.widget,
            group: self.group,
            path: tab.path.as_deref()?,
            doc: &tab.model.doc,
        })
    }
}

impl App {
    pub(super) fn quick_symbol_rows(&mut self, ui: &mut egui::Ui, enter: bool) {
        let origin = Origin::capture(self);
        let current = origin.and_then(|o| o.current(&self.tabs));
        let pick = self.quick_symbols.show(
            ui,
            &mut self.outline,
            current,
            &self.query,
            &mut self.selection_row,
            enter,
        );
        let Some(pick) = pick else { return };
        let Some(fresh) = Origin::capture(self) else {
            return;
        };
        if let Some(token) = fresh.group {
            if !self
                .groups
                .as_ref()
                .is_some_and(|g| g.token_is_current(&self.tabs, token, true))
            {
                return;
            }
        }
        let Some(current) = fresh.current(&self.tabs) else {
            return;
        };
        if let Some(selection) =
            self.quick_symbols
                .resolve(&pick, current, &self.query, &self.outline)
        {
            self.select = Some(selection);
            self.focus_editor = true;
            self.palette = None;
        }
    }
}

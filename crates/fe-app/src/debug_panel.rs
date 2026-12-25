//! Native Run and Debug view, read-only Debug Console, explicit adapter and
//! one-source breakpoint/inspection approvals and reviewed local-native launch.
//! No automatic config execution, attach, or expression evaluation.
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod native;
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod inspection;
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod target;
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod launch_catalog;
pub(crate) mod ui;
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub use native::DebugPanel;

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
#[derive(Default)]
pub struct DebugPanel;
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
impl DebugPanel {
    pub fn sync_source(&mut self, _: Option<&crate::model::Tab>, _: Option<&std::sync::Arc<fe_workspace::Workspace>>) {}
    pub fn toggle_local_breakpoint(&mut self,_:Option<&crate::model::Tab>,_:Option<&std::sync::Arc<fe_workspace::Workspace>>,_:usize)->Result<bool,String>{Err("Local debug breakpoints are unavailable on this platform.".into())}
    #[cfg(test)]
    pub fn draft_breakpoint_lines(&self,_:u64,_:u64,_:u64)->&[u32]{&[]}
    pub(crate) fn gutter_source(&self)->Option<crate::breakpoint_gutter::Source>{None}
    pub fn poll(&mut self, _: &eframe::egui::Context) {}
    pub fn show_sidebar(&mut self, ui: &mut eframe::egui::Ui) { self.show(ui); }
    pub fn show_overlays(&mut self, _: &eframe::egui::Context) {}
    pub fn show(&mut self, ui: &mut eframe::egui::Ui) {
        ui.label("Local debug-adapter transport is not available on this platform.");
    }
}

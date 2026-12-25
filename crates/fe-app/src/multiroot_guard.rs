//! Check that a side-panel operation still names the deliberately selected root.
use crate::multiroot_ui::MultiRootUi;
use std::path::Path;
pub fn verify(model: &MultiRootUi, requested: &Path) -> Result<(), String> {
    if !model.is_active() {
        return Ok(());
    }
    match model.workspace_for_path(requested)? {
        Some(scope) if scope.root() == requested => Ok(()),
        _ => Err("Workspace folder changed or is not approved. Select the folder again.".into()),
    }
}

/// Before an explicitly confirmed single-folder process launch, make sure the
/// name still resolves to the same selected directory, not its replacement.
pub fn verify_terminal(
    current: Option<&fe_workspace::Workspace>,
    requested: &Path,
) -> Result<(), String> {
    let current = current
        .filter(|w| w.root() == requested)
        .ok_or_else(|| "Terminal folder changed. Select the folder again.".to_owned())?;
    let (device, inode) = current.root_identity().map_err(|e| e.to_string())?;
    fe_scm_write::RootIdentity { device, inode }
        .verify(requested)
        .map_err(|e| e.to_string())
}

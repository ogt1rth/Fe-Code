//! Explicit local profile transfer, off the native paint path.
use eframe::egui;
use fe_settings::{ImportedProfile, SessionOverrides};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        mpsc::{self, Receiver, TryRecvError},
    },
};

enum Reply {
    Import(Result<ImportedProfile, String>),
    Export(Result<(), String>),
}

struct Pending {
    path: PathBuf,
    importing: bool,
    baseline: Arc<SessionOverrides>,
    rx: Receiver<Reply>,
}

#[derive(Default)]
pub(super) struct ProfileTransfer {
    pending: Option<Pending>,
    pub(super) message: Option<String>,
    pub(super) diagnostics: Vec<String>,
}

impl ProfileTransfer {
    pub(super) fn busy(&self) -> bool { self.pending.is_some() }
    pub(super) fn cancel_import(&mut self) {
        if self.pending.as_ref().is_some_and(|job| job.importing) {
            // The selected read may complete, but no closed editor can
            // install its result. An approved new-file export may finish.
            self.pending = None;
            self.message = Some("Profile import canceled.".into());
        }
    }

    pub(super) fn start(&mut self, path: PathBuf, baseline: Arc<SessionOverrides>, importing: bool, ctx: egui::Context) {
        if self.busy() { return; }
        let (tx, rx) = mpsc::sync_channel(1);
        let worker_path = path.clone();
        let snapshot = baseline.clone();
        match std::thread::Builder::new().name("fe-settings-profile".into()).spawn(move || {
            let reply = if importing {
                Reply::Import(fe_settings::import_profile(&worker_path).map_err(|e| e.to_string()))
            } else {
                Reply::Export(fe_settings::export_profile(&worker_path, &snapshot).map_err(|e| e.to_string()))
            };
            let _ = tx.send(reply);
            ctx.request_repaint();
        }) {
            Ok(_) => {
                self.pending = Some(Pending { path, importing, baseline, rx });
                self.diagnostics.clear();
                self.message = Some(if importing { "Reading selected profile…" } else { "Exporting selected settings snapshot…" }.into());
            }
            Err(e) => self.message = Some(format!("Could not start profile transfer: {e}")),
        }
    }

    pub(super) fn poll(&mut self, current: &Arc<SessionOverrides>) -> Option<SessionOverrides> {
        let pending = self.pending.as_ref()?;
        let reply = match pending.rx.try_recv() {
            Ok(reply) => reply,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => {
                self.pending = None;
                self.message = Some("Profile transfer worker stopped.".into());
                return None;
            }
        };
        let job = self.pending.take().expect("active profile transfer");
        match reply {
            Reply::Import(Ok(imported)) if Arc::ptr_eq(&job.baseline, current) => {
                self.message = Some(format!("Imported {} · {} diagnostics; language groups excluded.",
                    job.path.display(), imported.diagnostics.len()));
                self.diagnostics = imported.diagnostics.into_iter().take(8).map(|d| format!("{}: {}", d.key.as_deref().unwrap_or("Settings"), d.message)).collect();
                Some(imported.user)
            }
            Reply::Import(Ok(_)) => {
                self.message = Some("User settings changed since import started. Select the profile again.".into());
                None
            }
            Reply::Import(Err(e)) => {
                self.message = Some(format!("Profile not imported: {e}"));
                None
            }
            Reply::Export(Ok(())) => {
                self.message = Some(format!("Exported new profile: {}", job.path.display()));
                None
            }
            Reply::Export(Err(e)) => {
                self.message = Some(format!("Profile export not confirmed: {e}"));
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fe_settings::SettingValue;
    #[cfg(unix)]
    #[test]
    fn transfer_is_explicit_and_import_cannot_replace_a_new_user_layer() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().canonicalize().unwrap().join("profile.json");
        let c = egui::Context::default();
        let mut user = SessionOverrides::default();
        user.set("editor.tabSize", SettingValue::Integer(2)).unwrap();
        let user = Arc::new(user);
        let mut transfer = ProfileTransfer::default();
        let finish = |job: &mut ProfileTransfer, layer: &Arc<SessionOverrides>| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
            loop {
                let reply = job.poll(layer);
                if !job.busy() { return reply; }
                assert!(std::time::Instant::now() < deadline);
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        };
        assert!(!path.exists());
        transfer.start(path.clone(), user.clone(), false, c.clone());
        assert!(finish(&mut transfer, &user).is_none());
        assert!(path.exists());
        transfer.start(path.clone(), user.clone(), true, c.clone());
        let replacement = Arc::new(SessionOverrides::default());
        assert!(finish(&mut transfer, &replacement).is_none());
        assert!(transfer.message.as_deref().unwrap().contains("changed"));
        transfer.start(path.clone(), replacement.clone(), true, c.clone());
        assert_eq!(finish(&mut transfer, &replacement).unwrap().values().tab_size, 2);
        transfer.start(path, replacement.clone(), true, c);
        transfer.cancel_import();
        assert!(!transfer.busy());
        assert!(transfer.poll(&replacement).is_none());
    }
}

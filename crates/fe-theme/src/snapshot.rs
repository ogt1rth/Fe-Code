//! Rendering identity for resolved immutable color-theme snapshots.
//! Built-ins are immutable pinned assets. Every accepted local import mints
//! a distinct process-local identity, even for the same path, name or bytes.
use super::{Builtin, Error, Kind, Theme};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeKey {
    Builtin(Builtin),
    Local(u64),
}
static NEXT_LOCAL: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug)]
pub struct ThemeSnapshot {
    key: ThemeKey,
    resolved: Arc<Theme>,
}

impl ThemeSnapshot {
    pub fn builtin(theme: Builtin) -> Result<Self, Error> {
        Ok(Self { key: ThemeKey::Builtin(theme), resolved: Arc::new(theme.load()?) })
    }

    /// Construct only after the user-approved declarative source is resolved.
    /// The ID comes from this process, not from extension-supplied metadata.
    pub fn imported(theme: Theme) -> Self {
        let id = NEXT_LOCAL.fetch_update(Ordering::Relaxed, Ordering::Relaxed,
            |n| n.checked_add(1)).expect("local theme generations exhausted");
        Self { key: ThemeKey::Local(id), resolved: Arc::new(theme) }
    }

    pub fn key(&self) -> ThemeKey { self.key }
    pub fn resolved(&self) -> &Theme { &self.resolved }
    pub fn kind(&self) -> Kind { self.resolved.kind }
    pub fn label(&self) -> &str { &self.resolved.label }
    pub fn builtin_id(&self) -> Option<Builtin> {
        match self.key { ThemeKey::Builtin(which) => Some(which), ThemeKey::Local(_) => None }
    }
}

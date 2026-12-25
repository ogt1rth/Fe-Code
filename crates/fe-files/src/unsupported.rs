//! No fallback with unverified symlink/overwrite semantics.
use super::*;
#[derive(Debug)]
pub(super) struct Disk;
fn unsupported<T>() -> io::Result<T> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Workspace explorer mutations are not implemented for this platform.",
    ))
}
impl Disk {
    pub(super) fn open(_: &Path) -> io::Result<Self> {
        unsupported()
    }
    pub(super) fn open_expected(_: &Path, _: DirectoryIdentity) -> io::Result<Self> {
        unsupported()
    }
    pub(super) fn verify_root(&self) -> io::Result<()> {
        unsupported()
    }
    pub(super) fn parent_identity(&self, _: &Path) -> io::Result<DirectoryIdentity> {
        unsupported()
    }
    pub(super) fn inspect(&self, _: &Path) -> io::Result<EntryIdentity> {
        unsupported()
    }
    pub(super) fn create_file(
        &self,
        _: &Path,
        _: &str,
        _: Option<DirectoryIdentity>,
    ) -> io::Result<()> {
        unsupported()
    }
    pub(super) fn create_dir(&self, _: &Path, _: Option<DirectoryIdentity>) -> io::Result<()> {
        unsupported()
    }
    pub(super) fn rename(
        &self,
        _: &Path,
        _: &Path,
        _: Option<RenameIdentity>,
    ) -> io::Result<EntryKind> {
        unsupported()
    }
}

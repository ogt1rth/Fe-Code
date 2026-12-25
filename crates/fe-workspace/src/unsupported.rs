// Readers and writers are enabled only where we have a descriptor-anchored backend.
use super::*;
#[derive(Debug)]
pub(super) struct Disk;
fn unsupported<T>() -> io::Result<T> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Native workspace I/O has not been implemented for this OS.",
    ))
}
impl Disk {
    pub(super) fn hold_folder(&self,_:&Path)->io::Result<Self>{unsupported()}

    pub(super) fn verify_display_name(&self, _root: &Path) -> io::Result<()> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "Root identity unavailable."))
    }

    pub(super) fn open(_: &Path) -> io::Result<Self> {
        unsupported()
    }
    pub(super) fn root_identity(&self) -> io::Result<(u64, u64)> {
        unsupported()
    }
    pub(super) fn list(&self, _: &Path) -> io::Result<Vec<Entry>> {
        unsupported()
    }
    pub(super) fn read(&self, _: &Path, _: usize) -> io::Result<String> {
        unsupported()
    }
    pub(super) fn read_counted(&self, _: &Path, _: usize, _: &mut usize) -> io::Result<String> {
        unsupported()
    }
    pub(super) fn create(&self, _: &Path, _: &str) -> io::Result<()> {
        unsupported()
    }
    pub(super) fn save(
        &self,
        _: &Path,
        _: Option<(u64, u64)>,
        _: impl FnOnce(&str) -> bool,
        _: &str,
    ) -> io::Result<()> {
        unsupported()
    }
}
impl Disk {
    pub(super) fn stamp(&self, _: &Path) -> io::Result<FileStamp> {
        unsupported()
    }
    pub(super) fn document(&self, _: &Path) -> io::Result<OpenedText> {
        unsupported()
    }
    pub(super) fn document_bounded(
        &self,
        _: &Path,
        _: usize,
        _: Option<&FileStamp>,
    ) -> io::Result<OpenedText> {
        unsupported()
    }
}

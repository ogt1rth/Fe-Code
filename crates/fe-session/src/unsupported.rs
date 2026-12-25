use super::*;
#[derive(Debug)]
pub(super) struct Disk;
fn unsupported<T>() -> io::Result<T> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Private atomic session storage not yet implemented for this OS.",
    ))
}
impl Disk {
    pub(super) fn open(_: &Path) -> io::Result<Self> {
        unsupported()
    }
    pub(super) fn read(&self) -> io::Result<Option<Record>> {
        unsupported()
    }
    pub(super) fn write(&self, _: &[u8], _: Option<Stamp>) -> io::Result<()> {
        unsupported()
    }
}

use super::*;
pub(super) struct Disk;
impl Disk {
    pub(super) fn open(_: &Path) -> io::Result<Self> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Scoped metadata watcher is not implemented for this OS.",
        ))
    }
    pub(super) fn open_expected(_: &Path, _: RootIdentity) -> io::Result<Self> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Scoped metadata watcher is not implemented for this OS.",
        ))
    }
    pub(super) fn scan(&self, _: &WatchTargets, _: usize, _: &AtomicBool) -> Scan {
        Scan::RootUnavailable
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expected_root_remains_unsupported_without_path_access() {
        let result = Watcher::start_expected(
            Path::new("unavailable"),
            (1, 2),
            WatchTargets::default(),
            DEFAULT_INTERVAL,
        );
        assert_eq!(result.err().unwrap().kind(), io::ErrorKind::Unsupported);
    }
}

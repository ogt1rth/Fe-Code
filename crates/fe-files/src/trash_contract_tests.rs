//! Fake-only specification checks. Nothing here is compiled into production
//! or calls macOS Trash. The provider can move only synthetic fixture data.
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
trait FakeProvider {
    fn move_item(&self, source: &File, name: &OsStr) -> io::Result<()>;
}
struct ConfinedFake {
    bin: File,
    calls: AtomicUsize,
    refuse: bool,
}
impl FakeProvider for ConfinedFake {
    fn move_item(&self, source: &File, name: &OsStr) -> io::Result<()> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        if self.refuse {
            return Err(io::Error::other("Fake provider unavailable."));
        }
        fsx::renameat_with(source, name, &self.bin, "item", RenameFlags::NOREPLACE)?;
        Ok(())
    }
}
/// Future provider preflight contract, tested against descriptor-relative
/// fake moves only. A real path-based OS adapter cannot inherit this
/// confinement guarantee merely by using the same checks.
fn exercise(
    disk: &Disk,
    path: &Path,
    confirmed: bool,
    provider: &impl FakeProvider,
) -> io::Result<()> {
    if !confirmed {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Not confirmed.",
        ));
    }
    let path = normalized(path)?;
    let (parent, name) = disk.parent(&path)?;
    let before = fsx::statat(&parent, name, AtFlags::SYMLINK_NOFOLLOW)?;
    disk.regular_kind(&before)?;
    disk.ensure_parent(&path, &parent)?;
    let live = fsx::statat(&parent, name, AtFlags::SYMLINK_NOFOLLOW)?;
    if (before.st_dev, before.st_ino, before.st_mode) != (live.st_dev, live.st_ino, live.st_mode) {
        return Err(io::Error::other("Source changed."));
    }
    provider.move_item(&parent, name)
}
fn fixture() -> (tempfile::TempDir, PathBuf, PathBuf, Disk, ConfinedFake) {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("selected");
    let bin = t.path().join("fake-provider-bin");
    std::fs::create_dir(&root).unwrap();
    std::fs::create_dir(&bin).unwrap();
    let root = root.canonicalize().unwrap();
    let disk = Disk::open(&root).unwrap();
    let provider = ConfinedFake {
        bin: File::open(&bin).unwrap(),
        calls: AtomicUsize::new(0),
        refuse: false,
    };
    (t, root, bin, disk, provider)
}
#[test]
fn fake_confirmed_move_and_restore_protect_existing_destination() {
    let (_t, root, bin, disk, provider) = fixture();
    std::fs::write(root.join("a"), b"data").unwrap();
    assert!(exercise(&disk, Path::new("a"), false, &provider).is_err());
    assert_eq!(provider.calls.load(Ordering::Relaxed), 0);
    exercise(&disk, Path::new("a"), true, &provider).unwrap();
    assert!(!root.join("a").exists());
    assert_eq!(std::fs::read(bin.join("item")).unwrap(), b"data");
    let (parent, name) = disk.parent(Path::new("a")).unwrap();
    std::fs::write(root.join("a"), b"conflict").unwrap();
    assert!(
        fsx::renameat_with(&provider.bin, "item", &parent, name, RenameFlags::NOREPLACE).is_err()
    );
    assert_eq!(std::fs::read(root.join("a")).unwrap(), b"conflict");
    assert_eq!(std::fs::read(bin.join("item")).unwrap(), b"data");
    // Remove only our synthetic conflict fixture, then demonstrate the
    // fake provider's explicit no-overwrite restoration.
    std::fs::remove_file(root.join("a")).unwrap();
    fsx::renameat_with(&provider.bin, "item", &parent, name, RenameFlags::NOREPLACE).unwrap();
    assert_eq!(std::fs::read(root.join("a")).unwrap(), b"data");
    assert!(!bin.join("item").exists());
}
#[test]
fn denied_paths_and_provider_failure_have_no_destructive_fallback() {
    let (t, root, bin, disk, mut provider) = fixture();
    let outside = t.path().join("outside");
    std::fs::write(&outside, b"outside").unwrap();
    std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();
    for path in [
        Path::new("../outside"),
        Path::new("link"),
        outside.as_path(),
        Path::new("missing"),
    ] {
        assert!(exercise(&disk, path, true, &provider).is_err());
    }
    assert_eq!(provider.calls.load(Ordering::Relaxed), 0);
    provider.refuse = true;
    std::fs::write(root.join("a"), b"safe").unwrap();
    assert!(exercise(&disk, Path::new("a"), true, &provider).is_err());
    assert_eq!(provider.calls.load(Ordering::Relaxed), 1);
    assert_eq!(std::fs::read(root.join("a")).unwrap(), b"safe");
    assert_eq!(std::fs::read(outside).unwrap(), b"outside");
    assert!(!bin.join("item").exists());
}
#[test]
fn production_system_trash_remains_unsupported_and_creates_nothing() {
    let (_t, root, _bin, _disk, _provider) = fixture();
    std::fs::write(root.join("a"), b"untouched").unwrap();
    let ops = FileOps::open(&root).unwrap();
    assert!(!FileOps::system_trash_available());
    assert_eq!(
        ops.move_to_system_trash("a", false).unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
    assert_eq!(
        ops.move_to_system_trash("a", true).unwrap_err().kind(),
        io::ErrorKind::Unsupported
    );
    assert_eq!(std::fs::read(root.join("a")).unwrap(), b"untouched");
    assert_eq!(std::fs::read_dir(root).unwrap().count(), 1);
}

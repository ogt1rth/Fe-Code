use super::*;
use rustix::fs::{self as fsx, AtFlags, Dir, FileType, Mode, OFlags};
use std::{
    ffi::OsStr,
    fs::File,
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
};
const DIR: OFlags = OFlags::NOFOLLOW
    .union(OFlags::NONBLOCK)
    .union(OFlags::CLOEXEC)
    .union(OFlags::RDONLY)
    .union(OFlags::DIRECTORY);
#[derive(Debug)]
pub(super) struct Disk {
    root: File,
    path: PathBuf,
    dev: u64,
    ino: u64,
}
#[derive(Debug)]
enum ScanErr {
    Incomplete,
    Cancelled,
}
fn missing(e: &rustix::io::Errno) -> bool {
    matches!(
        *e,
        rustix::io::Errno::NOENT | rustix::io::Errno::NOTDIR | rustix::io::Errno::LOOP
    )
}
fn hide(name: &OsStr) -> bool {
    let n = name.to_string_lossy();
    matches!(
        n.to_ascii_lowercase().as_str(),
        ".git" | ".hg" | ".svn" | ".ds_store"
    ) || n.starts_with(".fe-files-create-")
        || n.starts_with(".fe-save-")
}
fn bulky(name: &OsStr) -> bool {
    matches!(
        name.to_str(),
        Some("node_modules" | "target" | ".venv" | "__pycache__" | ".next")
    )
}
// rustix::Stat field widths differ between supported Unix targets.
#[allow(clippy::unnecessary_cast)]
fn from_stat(st: &fsx::Stat) -> EntryMeta {
    EntryMeta {
        dev: st.st_dev as u64,
        ino: st.st_ino as u64,
        mode: st.st_mode as u64,
        is_dir: FileType::from_raw_mode(st.st_mode) == FileType::Directory,
        len: st.st_size as i64,
        mtime: (st.st_mtime as i64, st.st_mtime_nsec as i64),
        ctime: (st.st_ctime as i64, st.st_ctime_nsec as i64),
    }
}
/// The expected path is the already approved canonical absolute root.
/// Walk every ancestor without following links: checking only the last
/// component would allow a newly substituted ancestor to redirect startup
/// or a later scan, even if it pointed back to the old directory inode.
fn open_absolute_directory(path: &Path) -> io::Result<File> {
    let mut components = path.components();
    if components.next() != Some(Component::RootDir) {
        return Err(invalid(
            "Expected watcher root must be an absolute directory.",
        ));
    }
    let mut dir: File = fsx::open("/", DIR, Mode::empty())?.into();
    for component in components {
        let Component::Normal(name) = component else {
            return Err(invalid(
                "Expected watcher root must use canonical directory components.",
            ));
        };
        dir = fsx::openat(&dir, name, DIR, Mode::empty())?.into();
    }
    Ok(dir)
}

impl Disk {
    pub(super) fn open(path: &Path) -> io::Result<Self> {
        Self::open_bound(path, None)
    }

    pub(super) fn open_expected(path: &Path, expected: RootIdentity) -> io::Result<Self> {
        Self::open_bound(path, Some(expected))
    }

    fn open_bound(path: &Path, expected: Option<RootIdentity>) -> io::Result<Self> {
        let root = open_absolute_directory(path)?;
        // Compare the actual held FD metadata, never a prior stat of the
        // pathname. No child enumeration occurs before this succeeds.
        let md = root.metadata()?;
        let identity = (md.dev(), md.ino());
        if !md.is_dir() || expected.is_some_and(|approved| approved != identity) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Selected workspace identity changed; open the folder again.",
            ));
        }
        Ok(Self {
            root,
            path: path.to_path_buf(),
            dev: identity.0,
            ino: identity.1,
        })
    }

    fn still_selected(&self) -> bool {
        open_absolute_directory(&self.path)
            .ok()
            .and_then(|p| p.metadata().ok())
            .is_some_and(|m| m.is_dir() && (m.dev(), m.ino()) == (self.dev, self.ino))
    }
    fn directory(&self, path: &Path) -> Result<Option<File>, ScanErr> {
        let mut dir = self.root.try_clone().map_err(|_| ScanErr::Incomplete)?;
        for part in path.components() {
            let Component::Normal(name) = part else {
                return Err(ScanErr::Incomplete);
            };
            dir = match fsx::openat(&dir, name, DIR, Mode::empty()) {
                Ok(fd) => fd.into(),
                Err(e) if missing(&e) => return Ok(None),
                Err(_) => return Err(ScanErr::Incomplete),
            };
            if dir.metadata().map_err(|_| ScanErr::Incomplete)?.dev() != self.dev {
                return Ok(None);
            }
        }
        Ok(Some(dir))
    }
    fn stat(&self, parent: &File, name: &OsStr) -> Result<Option<(EntryMeta, FileType)>, ScanErr> {
        match fsx::statat(parent, name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(st) => {
                let kind = FileType::from_raw_mode(st.st_mode);
                let meta = from_stat(&st);
                if !matches!(kind, FileType::RegularFile | FileType::Directory)
                    || meta.dev != self.dev
                {
                    return Ok(None);
                }
                Ok(Some((meta, kind)))
            }
            Err(e) if missing(&e) => Ok(None),
            Err(_) => Err(ScanErr::Incomplete),
        }
    }
    fn charge(visits: &mut usize, cap: usize, stop: &AtomicBool) -> Result<(), ScanErr> {
        if stop.load(Ordering::Relaxed) {
            return Err(ScanErr::Cancelled);
        }
        *visits += 1;
        if *visits > cap {
            Err(ScanErr::Incomplete)
        } else {
            Ok(())
        }
    }
    fn snapshot(
        &self,
        targets: &WatchTargets,
        cap: usize,
        stop: &AtomicBool,
    ) -> Result<Snapshot, ScanErr> {
        let mut snapshot = Snapshot::new();
        let mut visits = 0usize;
        // Read explicit documents first, including those outside expanded
        // dirs. Do not open document contents or follow link substitutions.
        for path in &targets.documents {
            Self::charge(&mut visits, cap, stop)?;
            let Some(parent) = path.parent() else {
                continue;
            };
            let Some(dir) = self.directory(parent)? else {
                continue;
            };
            if let Some((meta, FileType::RegularFile)) =
                self.stat(&dir, path.file_name().ok_or(ScanErr::Incomplete)?)?
            {
                snapshot.insert(path.clone(), meta);
            }
        }
        let root = Path::new("");
        for path in std::iter::once(root).chain(targets.directories.iter().map(PathBuf::as_path)) {
            Self::charge(&mut visits, cap, stop)?;
            let Some(dir) = self.directory(path)? else {
                continue;
            };
            // The expanded directory itself is watched even if its parent is
            // not expanded. This lets deletion/replacement be noticed.
            if !path.as_os_str().is_empty() {
                let stat = fsx::fstat(&dir).map_err(|_| ScanErr::Incomplete)?;
                snapshot.insert(path.to_owned(), from_stat(&stat));
            }
            let iter = Dir::read_from(&dir).map_err(|_| ScanErr::Incomplete)?;
            for ent in iter {
                let ent = ent.map_err(|_| ScanErr::Incomplete)?;
                let name = OsStr::from_bytes(ent.file_name().to_bytes());
                if name == "." || name == ".." {
                    continue;
                }
                Self::charge(&mut visits, cap, stop)?;
                if hide(name) {
                    continue;
                }
                if let Some((meta, kind)) = self.stat(&dir, name)? {
                    if kind == FileType::Directory && bulky(name) {
                        continue;
                    }
                    snapshot.insert(path.join(name), meta);
                }
            }
        }
        Ok(snapshot)
    }
    pub(super) fn scan(&self, targets: &WatchTargets, cap: usize, stop: &AtomicBool) -> Scan {
        if stop.load(Ordering::Relaxed) {
            return Scan::Cancelled;
        }
        if !self.still_selected() {
            return Scan::RootUnavailable;
        }
        let snapshot = self.snapshot(targets, cap, stop);
        if stop.load(Ordering::Relaxed) || matches!(&snapshot, Err(ScanErr::Cancelled)) {
            return Scan::Cancelled;
        }
        // Even an incomplete scan must not mask a changed root as ordinary
        // overflow. Discard every row when the selected path is no longer
        // the exact no-follow chain to the held descriptor.
        if !self.still_selected() {
            return Scan::RootUnavailable;
        }
        match snapshot {
            Ok(snapshot) => Scan::Complete(snapshot),
            Err(ScanErr::Incomplete) => Scan::Incomplete,
            Err(ScanErr::Cancelled) => Scan::Cancelled,
        }
    }
}

use super::*;
use rustix::fs::{self as fsx, AtFlags, Dir, FileType, Mode, OFlags};
use std::fs::File;
use std::io::{Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::sync::atomic::AtomicU64;

#[derive(Debug)]
pub(super) struct Disk(File, (u64, u64));
const NOFOLLOW: OFlags = OFlags::NOFOLLOW
    .union(OFlags::CLOEXEC)
    .union(OFlags::NONBLOCK);
const DIR: OFlags = NOFOLLOW.union(OFlags::RDONLY).union(OFlags::DIRECTORY);
static ID: AtomicU64 = AtomicU64::new(0);

impl Disk {
    pub(super) fn open(root: &Path) -> io::Result<Self> {
        let file: File = fsx::open(root, DIR, Mode::empty())?.into();
        // Take physical identity from the actual held descriptor. A later
        // pathname replacement cannot alter this root's identity or reads.
        let metadata = file.metadata()?;
        if !metadata.is_dir() {
            return Err(invalid("Workspace root must be a directory."));
        }
        Ok(Self(file, (metadata.dev(), metadata.ino())))
    }
    pub(super) fn root_identity(&self) -> io::Result<(u64, u64)> {
        // Stable descriptor identity cached at open; no per-frame syscall.
        Ok(self.1)
    }
    /// Verify the original absolute display path one non-symlink directory
    /// component at a time. Use this temporary descriptor for identity only:
    /// all content reads still use the original held root.
    pub(super) fn verify_display_name(&self, root: &Path) -> io::Result<()> {
        let mut current: File = fsx::open("/", DIR, Mode::empty())?.into();
        let mut components = root.components();
        if components.next() != Some(Component::RootDir) {
            return Err(invalid("Expected a canonical workspace folder."));
        }
        for component in components {
            let Component::Normal(name) = component else {
                return Err(invalid("Invalid canonical workspace folder."));
            };
            current = fsx::openat(&current, name, DIR, Mode::empty())?.into();
        }
        let meta = current.metadata()?;
        if (meta.dev(), meta.ino()) != self.1 {
            return Err(io::Error::other("Workspace folder was replaced; select it again."));
        }
        Ok(())
    }
    pub(super) fn hold_folder(&self,path:&Path)->io::Result<Self>{
        let dir=self.dir(path)?;
        let md=dir.metadata()?;
        Ok(Self(dir,(md.dev(),md.ino())))
    }
    fn dir(&self, path: &Path) -> io::Result<File> {
        let mut f = self.0.try_clone()?;
        for part in path.components() {
            match part {
                Component::CurDir => {}
                Component::Normal(name) => {
                    f = fsx::openat(&f, name, DIR, Mode::empty())?.into();
                }
                _ => return Err(invalid("Non-relative workspace path.")),
            }
        }
        Ok(f)
    }
    fn parent<'a>(&self, path: &'a Path) -> io::Result<(File, &'a OsStr)> {
        let name = path
            .file_name()
            .ok_or_else(|| invalid("Select a regular file."))?;
        let p = path
            .parent()
            .ok_or_else(|| invalid("Missing parent directory."))?;
        Ok((self.dir(p)?, name))
    }
    pub(super) fn list(&self, path: &Path) -> io::Result<Vec<Entry>> {
        let handle = self.dir(path)?;
        let mut entries = Vec::new();
        for (i, next) in Dir::read_from(&handle)?.enumerate() {
            if i >= MAX_DIR + 2 {
                return Err(data("Directory exceeds the 8192-entry navigation limit."));
            }
            let ent = next?;
            let name = OsStr::from_bytes(ent.file_name().to_bytes());
            if name == "." || name == ".." || always_hidden(name) {
                continue;
            }
            let kind = if ent.file_type() == FileType::Unknown {
                FileType::from_raw_mode(
                    fsx::statat(&handle, name, AtFlags::SYMLINK_NOFOLLOW)?.st_mode,
                )
            } else {
                ent.file_type()
            };
            let is_dir = kind == FileType::Directory;
            if (is_dir && bulky_dir(name)) || (!is_dir && kind != FileType::RegularFile) {
                continue;
            }
            entries.push(Entry {
                path: path.join(name),
                is_dir,
            });
        }
        entries.sort_unstable_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.path.cmp(&b.path)));
        Ok(entries)
    }
    pub(super) fn read(&self, path: &Path, cap: usize) -> io::Result<String> {
        self.read_counted(path, cap, &mut { usize::MAX })
    }
    pub(super) fn read_counted(
        &self,
        path: &Path,
        cap: usize,
        budget: &mut usize,
    ) -> io::Result<String> {
        let (dir, name) = self.parent(path)?;
        let file = open_regular(&dir, name, OFlags::RDONLY)?;
        read_file(file, cap, budget)
    }
    pub(super) fn create(&self, path: &Path, edited: &str) -> io::Result<()> {
        let (parent, name) = self.parent(path)?;
        let (tmpname, mut temp) = temp_file(&parent)?;
        let result = (|| -> io::Result<()> {
            temp.write_all(edited.as_bytes())?;
            temp.sync_all()?;
            // POSIX hard-link publication is exclusive and same-directory.
            fsx::linkat(&parent, tmpname.as_str(), &parent, name, AtFlags::empty())?;
            Ok(())
        })();
        let cleanup = fsx::unlinkat(&parent, tmpname.as_str(), AtFlags::empty());
        result?;
        cleanup?;
        Ok(())
    }
    pub(super) fn save(
        &self,
        path: &Path,
        expected_identity: Option<(u64, u64)>,
        matches_baseline: impl FnOnce(&str) -> bool,
        edited: &str,
    ) -> io::Result<()> {
        let (parent, name) = self.parent(path)?;
        // Require write permission on the actual target, not merely its parent.
        let source = open_regular(&parent, name, OFlags::RDWR)?;
        let before = source.metadata()?;
        // The supplied identity comes from the previously opened working
        // copy. Compare the writable descriptor before consuming any bytes
        // or allocating a temp file; matching text alone is insufficient.
        if expected_identity.is_some_and(|id| id != (before.dev(), before.ino())) {
            return Err(io::Error::other(
                "File identity changed on disk; reopen or merge before saving.",
            ));
        }
        if before.nlink() != 1 || before.permissions().readonly() || before.mode() & 0o7000 != 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Cannot replace a read-only, hard-linked or special-mode file.",
            ));
        }
        let current = read_file(source.try_clone()?, MAX_EDIT_BYTES, &mut { usize::MAX })?;
        if !matches_baseline(&current) {
            return Err(io::Error::other(
                "File changed on disk; reopen or merge before saving.",
            ));
        }
        if current == edited {
            return Ok(());
        }
        let (tmpname, mut temp) = temp_file(&parent)?;
        let result = (|| -> io::Result<()> {
            temp.write_all(edited.as_bytes())?;
            preserve_metadata(&source, &temp)?;
            temp.sync_all()?;
            // This rejects common external edits while preparing the replacement.
            // POSIX rename has no compare-and-swap against a non-cooperating writer.
            let live = open_regular(&parent, name, OFlags::RDONLY)?.metadata()?;
            if (
                before.dev(),
                before.ino(),
                before.ctime(),
                before.ctime_nsec(),
                before.len(),
            ) != (
                live.dev(),
                live.ino(),
                live.ctime(),
                live.ctime_nsec(),
                live.len(),
            ) {
                return Err(io::Error::other("File changed during save."));
            }
            fsx::renameat(&parent, tmpname.as_str(), &parent, name)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fsx::unlinkat(&parent, tmpname.as_str(), AtFlags::empty());
        }
        result
    }
}
fn temp_file(parent: &File) -> io::Result<(String, File)> {
    (0..32)
        .find_map(|_| {
            let tmpname = format!(
                ".fe-save-{}-{}",
                std::process::id(),
                ID.fetch_add(1, Ordering::Relaxed)
            );
            match fsx::openat(
                parent,
                tmpname.as_str(),
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | NOFOLLOW,
                Mode::RUSR | Mode::WUSR,
            ) {
                Ok(fd) => Some(Ok((tmpname, File::from(fd)))),
                Err(rustix::io::Errno::EXIST) => None,
                Err(e) => Some(Err(io::Error::from(e))),
            }
        })
        .unwrap_or_else(|| Err(io::Error::other("Cannot allocate private save file.")))
}
fn open_regular(parent: &File, name: &OsStr, flags: OFlags) -> io::Result<File> {
    if FileType::from_raw_mode(fsx::statat(parent, name, AtFlags::SYMLINK_NOFOLLOW)?.st_mode)
        != FileType::RegularFile
    {
        return Err(invalid("Not a regular workspace file."));
    }
    let f: File = fsx::openat(parent, name, flags | NOFOLLOW, Mode::empty())?.into();
    if !f.metadata()?.is_file() {
        return Err(invalid("Not a regular workspace file."));
    }
    Ok(f)
}
fn read_file(file: File, cap: usize, budget: &mut usize) -> io::Result<String> {
    let len = file.metadata()?.len();
    if len > cap as u64 || len > *budget as u64 {
        return Err(data("File exceeds the read limit."));
    }
    let mut bytes = Vec::with_capacity(len as usize);
    let n = file
        .take((cap as u64 + 1).min(*budget as u64))
        .read_to_end(&mut bytes);
    *budget = budget.saturating_sub(bytes.len());
    n?;
    if bytes.len() > cap || bytes.contains(&0) {
        return Err(data("Not bounded UTF-8 text."));
    }
    String::from_utf8(bytes).map_err(|_| data("Unsupported file encoding."))
}
fn preserve_metadata(source: &File, dest: &File) -> io::Result<()> {
    let md = source.metadata()?;
    let dm = dest.metadata()?;
    if md.uid() != dm.uid() || md.gid() != dm.gid() {
        return Err(io::Error::other(
            "Cannot preserve file ownership; save cancelled.",
        ));
    }
    #[cfg(target_vendor = "apple")]
    {
        // Copy ACLs and extended attributes, but not data or obsolete timestamps.
        let state = fsx::copyfile_state_alloc()?;
        // SAFETY: state is non-null and freshly allocated, used here on this
        // thread and freed exactly once after fcopyfile returns.
        let copied = unsafe {
            fsx::fcopyfile(
                source,
                dest,
                state,
                fsx::CopyfileFlags::ACL | fsx::CopyfileFlags::XATTR,
            )
        };
        let released = unsafe { fsx::copyfile_state_free(state) };
        copied?;
        released?;
    }
    #[cfg(any(target_os = "linux", target_os = "android"))]
    if fsx::flistxattr_query(source)? != 0 {
        return Err(io::Error::other(
            "Cannot preserve extended file metadata on this platform.",
        ));
    }
    fsx::fchmod(dest, Mode::from_raw_mode((md.mode() & 0o777) as _))?;
    Ok(())
}

impl Disk {
    pub(super) fn stamp(&self, path: &Path) -> io::Result<FileStamp> {
        let (dir, name) = self.parent(path)?;
        Ok(stamp_from(
            &open_regular(&dir, name, OFlags::RDONLY)?.metadata()?,
        ))
    }
    pub(super) fn document(&self, path: &Path) -> io::Result<OpenedText> {
        self.document_bounded(path, MAX_EDIT_BYTES, None)
    }
    pub(super) fn document_bounded(
        &self,
        path: &Path,
        cap: usize,
        expected: Option<&FileStamp>,
    ) -> io::Result<OpenedText> {
        let (dir, name) = self.parent(path)?;
        let f = open_regular(&dir, name, OFlags::RDONLY)?;
        let stamp = stamp_from(&f.metadata()?);
        // Compare from this opened handle before reading any content; if the
        // path changed since the metadata probe, never read the replacement.
        if expected.is_some_and(|known| known != &stamp) {
            return Err(io::Error::other(
                "File identity or version changed before reading; retry.",
            ));
        }
        // A probed size is also a work bound. A growing file cannot consume
        // the rest of a background monitor's aggregate byte budget (there
        // is at most one sentinel byte to detect an over-limit read).
        let cap = cap.min(usize::try_from(stamp.len).unwrap_or(cap));
        let text = read_file(f.try_clone()?, cap, &mut { usize::MAX })?;
        if stamp != stamp_from(&f.metadata()?) {
            return Err(io::Error::other("File changed while reading; retry."));
        }
        Ok(OpenedText { text, stamp })
    }
}
fn stamp_from(md: &std::fs::Metadata) -> FileStamp {
    FileStamp {
        dev: md.dev(),
        ino: md.ino(),
        len: md.len(),
        ctime: (md.ctime(), md.ctime_nsec()),
        mtime: (md.mtime(), md.mtime_nsec()),
    }
}

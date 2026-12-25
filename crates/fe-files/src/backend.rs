// Darwin's dev_t is signed and narrower than Linux's u64. Preserve the
// same bit conversion as MetadataExt::dev without casting a Linux u64
// to itself. Never truncate the high device bits on either platform.
#[inline]
fn native_device_number(stat: &rustix::fs::Stat) -> u64 {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        stat.st_dev
    }
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    {
        stat.st_dev as u64
    }
}

use super::*;
use rustix::fs::{self as fsx, AtFlags, Dir, FileType, Mode, OFlags, RenameFlags};
use std::ffi::OsStr;
use std::fs::File;
use std::io::Write;
use std::os::unix::{ffi::OsStrExt, fs::MetadataExt};

const NOFOLLOW: OFlags = OFlags::NOFOLLOW
    .union(OFlags::NONBLOCK)
    .union(OFlags::CLOEXEC);
const DIRECTORY: OFlags = NOFOLLOW.union(OFlags::DIRECTORY).union(OFlags::RDONLY);
const FILE_MODE: Mode = Mode::RUSR.union(Mode::WUSR);
const DIR_MODE: Mode = FILE_MODE.union(Mode::XUSR);
#[derive(Debug)]
pub(super) struct Disk {
    root: File,
    root_path: PathBuf,
    dev: u64,
    strict: bool,
}
fn directory_identity(file: &File) -> io::Result<DirectoryIdentity> {
    let meta = file.metadata()?;
    Ok((meta.dev(), meta.ino()))
}
fn open_absolute_directory(path: &Path) -> io::Result<File> {
    let mut components = path.components();
    if components.next() != Some(Component::RootDir) {
        return Err(invalid("Expected an approved absolute workspace root."));
    }
    let mut dir: File = fsx::open("/", DIRECTORY, Mode::empty())?.into();
    for component in components {
        let Component::Normal(name) = component else {
            return Err(invalid("Workspace root must be normalized."));
        };
        dir = fsx::openat(&dir, name, DIRECTORY, Mode::empty())?.into();
    }
    Ok(dir)
}
impl Disk {
    pub(super) fn open(root: &Path) -> io::Result<Self> {
        let opened: File = fsx::open(root, DIRECTORY, Mode::empty())?.into();
        let dev = opened.metadata()?.dev();
        Ok(Self {
            root: opened,
            root_path: root.to_owned(),
            dev,
            strict: false,
        })
    }
    pub(super) fn open_expected(root: &Path, expected: DirectoryIdentity) -> io::Result<Self> {
        let opened = open_absolute_directory(root)?;
        if directory_identity(&opened)? != expected {
            return Err(io::Error::other(
                "Approved workspace root changed; select it again.",
            ));
        }
        let disk = Self {
            root: opened,
            root_path: root.to_owned(),
            dev: expected.0,
            strict: true,
        };
        disk.verify_root()?;
        Ok(disk)
    }
    pub(super) fn verify_root(&self) -> io::Result<()> {
        let observed = open_absolute_directory(&self.root_path)?;
        if directory_identity(&self.root)? != directory_identity(&observed)? {
            return Err(io::Error::other(
                "Workspace root moved or changed; reopen it.",
            ));
        }
        Ok(())
    }
    fn exact_entry(parent: &File, name: &OsStr) -> io::Result<()> {
        for (i, entry) in Dir::read_from(parent)?.enumerate() {
            if i >= 8194 {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "Directory spelling verification limit.",
                ));
            }
            if entry?.file_name().to_bytes() == name.as_bytes() {
                return Ok(());
            }
        }
        Err(invalid(
            "Use the exact existing stored path spelling; aliases are not mutation targets.",
        ))
    }
    fn directory(&self, path: &Path) -> io::Result<File> {
        self.verify_root()?;
        let mut dir = self.root.try_clone()?;
        for component in path.components() {
            let Component::Normal(name) = component else {
                return Err(invalid("Invalid relative parent."));
            };
            if self.strict {
                Self::exact_entry(&dir, name)?;
            }
            dir = fsx::openat(&dir, name, DIRECTORY, Mode::empty())?.into();
            if dir.metadata()?.dev() != self.dev {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "Mutation across mounted volumes is unsupported.",
                ));
            }
        }
        Ok(dir)
    }
    fn check_parent_identity(parent: &File, expected: Option<DirectoryIdentity>) -> io::Result<()> {
        if let Some(expected) = expected {
            if directory_identity(parent)? != expected {
                return Err(io::Error::other(
                    "Parent directory changed; refresh before retrying.",
                ));
            }
        }
        Ok(())
    }
    fn stat_identity(&self, stat: &fsx::Stat) -> io::Result<EntryIdentity> {
        let kind = self.regular_kind(stat)?;
        if self.strict && kind == EntryKind::File && stat.st_nlink != 1 {
            return Err(invalid(
                "Linked file aliases are not approved mutation targets.",
            ));
        }
        Ok(EntryIdentity {
            kind,
            device: native_device_number(stat),
            inode: stat.st_ino,
        })
    }
    pub(super) fn parent_identity(&self, path: &Path) -> io::Result<DirectoryIdentity> {
        let (parent, _) = self.parent(path)?;
        let id = directory_identity(&parent)?;
        self.ensure_parent(path, &parent)?;
        Ok(id)
    }
    pub(super) fn inspect(&self, path: &Path) -> io::Result<EntryIdentity> {
        let (parent, name) = self.parent(path)?;
        if self.strict {
            Self::exact_entry(&parent, name)?;
        }
        let stat = fsx::statat(&parent, name, AtFlags::SYMLINK_NOFOLLOW)?;
        let id = self.stat_identity(&stat)?;
        self.ensure_parent(path, &parent)?;
        let live = fsx::statat(&parent, name, AtFlags::SYMLINK_NOFOLLOW)?;
        if self.stat_identity(&live)? != id {
            return Err(io::Error::other(
                "Source changed; refresh before trying again.",
            ));
        }
        Ok(id)
    }
    fn parent<'p>(&self, path: &'p Path) -> io::Result<(File, &'p OsStr)> {
        let parent = path
            .parent()
            .ok_or_else(|| invalid("Root cannot be changed."))?;
        let name = path
            .file_name()
            .ok_or_else(|| invalid("Missing operation filename."))?;
        Ok((self.directory(parent)?, name))
    }
    fn absent(parent: &File, name: &OsStr) -> io::Result<()> {
        match fsx::statat(parent, name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(_) => Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "Destination exists; overwrite is disabled.",
            )),
            Err(rustix::io::Errno::NOENT) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }
    fn regular_kind(&self, stat: &fsx::Stat) -> io::Result<EntryKind> {
        if native_device_number(stat) != self.dev {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Mutation across mounted volumes is unsupported.",
            ));
        }
        match FileType::from_raw_mode(stat.st_mode) {
            FileType::RegularFile => Ok(EntryKind::File),
            FileType::Directory => Ok(EntryKind::Directory),
            _ => Err(invalid(
                "Symlinks and special nodes cannot be mutation targets.",
            )),
        }
    }
    fn ensure_parent(&self, path: &Path, opened: &File) -> io::Result<()> {
        // Re-resolve the parent before publication, rejecting ordinary
        // concurrent rename/replacement. This is not a sandbox against
        // actively hostile processes changing ancestry at syscall granularity.
        let now = self
            .directory(path.parent().ok_or_else(|| invalid("Missing parent."))?)?
            .metadata()?;
        let before = opened.metadata()?;
        if (now.dev(), now.ino()) != (before.dev(), before.ino()) {
            return Err(io::Error::other("Directory changed on disk; retry."));
        }
        Ok(())
    }
    pub(super) fn create_dir(
        &self,
        path: &Path,
        expected: Option<DirectoryIdentity>,
    ) -> io::Result<()> {
        let (parent, name) = self.parent(path)?;
        Self::check_parent_identity(&parent, expected)?;
        Self::absent(&parent, name)?;
        self.ensure_parent(path, &parent)?;
        fsx::mkdirat(&parent, name, DIR_MODE)?;
        Ok(())
    }
    pub(super) fn create_file(
        &self,
        path: &Path,
        text: &str,
        expected: Option<DirectoryIdentity>,
    ) -> io::Result<()> {
        let (parent, name) = self.parent(path)?;
        Self::check_parent_identity(&parent, expected)?;
        Self::absent(&parent, name)?;
        // Stage under a random exclusive name in the same opened parent.
        // Nothing is published to the target until the bytes are synced.
        let mut nonce = [0u8; 16];
        getrandom::fill(&mut nonce).map_err(io::Error::other)?;
        let suffix = nonce.iter().map(|b| format!("{b:02x}")).collect::<String>();
        let tempname = format!(".fe-files-create-{suffix}");
        let mut f: File = fsx::openat(
            &parent,
            tempname.as_str(),
            NOFOLLOW | OFlags::CREATE | OFlags::EXCL | OFlags::WRONLY,
            FILE_MODE,
        )?
        .into();
        let identity = f.metadata()?;
        let result = (|| {
            f.write_all(text.as_bytes())?;
            f.sync_all()?;
            self.ensure_parent(path, &parent)?;
            // Verify that the exclusive staging name still refers to the
            // file created here (not an externally substituted entry).
            let live = fsx::statat(&parent, tempname.as_str(), AtFlags::SYMLINK_NOFOLLOW)?;
            if native_device_number(&live) != identity.dev() || live.st_ino != identity.ino() {
                return Err(io::Error::other("Staging file changed unexpectedly."));
            }
            Self::absent(&parent, name)?;
            fsx::renameat_with(
                &parent,
                tempname.as_str(),
                &parent,
                name,
                RenameFlags::NOREPLACE,
            )?;
            Ok(())
        })();
        if result.is_err() {
            // Never unlink a replacement owned by another process.
            if let Ok(live) = fsx::statat(&parent, tempname.as_str(), AtFlags::SYMLINK_NOFOLLOW) {
                if native_device_number(&live) == identity.dev() && live.st_ino == identity.ino() {
                    let _ = fsx::unlinkat(&parent, tempname.as_str(), AtFlags::empty());
                }
            }
        }
        result
    }
    // Verify exact stored spelling, not only case-folded lookup. Bounded so
    // a huge directory cannot turn a rename into an unbounded scan.
    fn exact_spellings(parent: &File, source: &OsStr, target: &OsStr) -> io::Result<(bool, bool)> {
        let mut source_seen = false;
        let mut target_seen = false;
        for (i, entry) in Dir::read_from(parent)?.enumerate() {
            if i >= 8194 {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "Case-only rename exceeds the spelling verification limit.",
                ));
            }
            let entry = entry?;
            let name = entry.file_name().to_bytes();
            source_seen |= name == source.as_bytes();
            target_seen |= name == target.as_bytes();
        }
        Ok((source_seen, target_seen))
    }
    pub(super) fn rename(
        &self,
        from: &Path,
        to: &Path,
        expected: Option<RenameIdentity>,
    ) -> io::Result<EntryKind> {
        let (src, name) = self.parent(from)?;
        Self::check_parent_identity(&src, expected.map(|e| e.from_parent))?;
        if self.strict {
            Self::exact_entry(&src, name)?;
        }
        let original = fsx::statat(&src, name, AtFlags::SYMLINK_NOFOLLOW)?;
        let id = self.stat_identity(&original)?;
        if expected.is_some_and(|e| e.source != id) {
            return Err(io::Error::other(
                "Source changed; refresh before trying again.",
            ));
        }
        let kind = id.kind;
        if from == to {
            return Ok(kind);
        }
        if kind == EntryKind::Directory && to.starts_with(from) {
            return Err(invalid("Cannot move a directory inside itself."));
        }
        let (dst, target) = self.parent(to)?;
        Self::check_parent_identity(&dst, expected.map(|e| e.to_parent))?;
        // On a case-insensitive filesystem, a requested case-only spelling
        // may resolve to the very same inode. Only allow the native exclusive
        // rename when there is exactly one stored spelling and the parent is
        // the same lexical directory. Existing hardlink names on sensitive
        // filesystems remain conflicts. Never fall back to ordinary rename.
        let case_alias = match Self::absent(&dst, target) {
            Ok(()) => false,
            Err(e)
                if e.kind() == io::ErrorKind::AlreadyExists
                    && from.parent() == to.parent()
                    && name.as_bytes() != target.as_bytes()
                    && name.as_bytes().is_ascii()
                    && target.as_bytes().is_ascii()
                    && name.as_bytes().eq_ignore_ascii_case(target.as_bytes()) =>
            {
                let alias = fsx::statat(&dst, target, AtFlags::SYMLINK_NOFOLLOW)?;
                if (alias.st_dev, alias.st_ino, alias.st_mode)
                    != (original.st_dev, original.st_ino, original.st_mode)
                    || Self::exact_spellings(&src, name, target)? != (true, false)
                {
                    return Err(e);
                }
                true
            }
            Err(e) => return Err(e),
        };
        self.ensure_parent(from, &src)?;
        self.ensure_parent(to, &dst)?;
        let live = fsx::statat(&src, name, AtFlags::SYMLINK_NOFOLLOW)?;
        if self.stat_identity(&live)? != id || live.st_mode != original.st_mode {
            return Err(io::Error::other("Source changed; retry after refresh."));
        }
        // The OS refuses collisions atomically, even if the destination is
        // created after stat. No fallback that deletes/replaces a target,
        // copies to another mount, or follows a link.
        fsx::renameat_with(&src, name, &dst, target, RenameFlags::NOREPLACE)?;
        if case_alias && Self::exact_spellings(&dst, name, target)? != (false, true) {
            return Err(io::Error::other(
                "Native rename did not confirm the requested spelling; refresh Explorer.",
            ));
        }
        Ok(kind)
    }
}

#[cfg(test)]
#[path = "trash_contract_tests.rs"]
mod trash_contract_tests;

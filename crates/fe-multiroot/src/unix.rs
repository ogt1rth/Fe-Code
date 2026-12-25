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
use rustix::fs::{self as fsx, AtFlags, Mode, OFlags};
use std::{
    fs::{File, Metadata},
    io::Read,
    os::unix::fs::MetadataExt,
};

const SAFE: OFlags = OFlags::NOFOLLOW
    .union(OFlags::NONBLOCK)
    .union(OFlags::CLOEXEC);
const DIRECTORY: OFlags = SAFE.union(OFlags::DIRECTORY).union(OFlags::RDONLY);
const FILE_READ: OFlags = SAFE.union(OFlags::RDONLY);

fn identity(meta: &Metadata) -> RootIdentity {
    RootIdentity {
        device: meta.dev(),
        inode: meta.ino(),
    }
}
fn same_file(a: &Metadata, b: &Metadata) -> bool {
    identity(a) == identity(b)
        && a.len() == b.len()
        && a.mode() == b.mode()
        && a.mtime() == b.mtime()
        && a.mtime_nsec() == b.mtime_nsec()
        && a.ctime() == b.ctime()
        && a.ctime_nsec() == b.ctime_nsec()
}
fn invalid(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, reason)
}
fn open_absolute_directory(path: &Path) -> io::Result<File> {
    let mut components = path.components();
    if components.next() != Some(Component::RootDir) {
        return Err(invalid("Expected an absolute local directory."));
    }
    let mut directory: File = fsx::open("/", DIRECTORY, Mode::empty())?.into();
    for component in components {
        let Component::Normal(name) = component else {
            return Err(invalid("Directory must be normalized."));
        };
        directory = fsx::openat(&directory, name, DIRECTORY, Mode::empty())?.into();
    }
    Ok(directory)
}

pub(super) fn read_selected(path: &Path) -> Result<(PathBuf, String), Error> {
    // The person selected this file itself. Resolve its existing parent to
    // a canonical path for relative folder previews; no declared roots are
    // evaluated at this point. The final config file is never a symlink.
    let parent = path
        .parent()
        .ok_or(Error::InvalidConfigPath)?
        .canonicalize()?;
    let name = path.file_name().ok_or(Error::InvalidConfigPath)?;
    let canonical = parent.join(name);
    check_config_path(&canonical)?;
    let opened = open_absolute_directory(&parent)?;
    let mut file: File = fsx::openat(&opened, name, FILE_READ, Mode::empty())
        .map_err(io::Error::from)?
        .into();
    let before = file.metadata()?;
    if !before.is_file() {
        return Err(Error::Io(invalid(
            "Selected workspace configuration is not a regular file.",
        )));
    }
    if before.len() > MAX_CONFIG_BYTES as u64 {
        return Err(Error::ConfigTooLarge);
    }
    let mut bytes = Vec::new();
    (&mut file)
        .take(MAX_CONFIG_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_CONFIG_BYTES {
        return Err(Error::ConfigTooLarge);
    }
    let after = file.metadata()?;
    let current: File = fsx::openat(&opened, name, FILE_READ, Mode::empty())
        .map_err(io::Error::from)?
        .into();
    let actual_parent = open_absolute_directory(&parent)?;
    if !same_file(&before, &after)
        || !same_file(&before, &current.metadata()?)
        || bytes.len() as u64 != before.len()
        || identity(&actual_parent.metadata()?) != identity(&opened.metadata()?)
    {
        return Err(Error::Io(io::Error::other(
            "Workspace configuration changed while reading; reopen it.",
        )));
    }
    let text = String::from_utf8(bytes)
        .map_err(|_| Error::Jsonc("Workspace configuration must be UTF-8.".into()))?;
    Ok((canonical, text))
}

#[derive(Debug)]
pub(super) struct ApprovedRoot {
    path: PathBuf,
    id: RootIdentity,
    directory: File,
}
impl ApprovedRoot {
    pub(super) fn open(path: &Path) -> io::Result<Self> {
        let directory = open_absolute_directory(path)?;
        let id = identity(&directory.metadata()?);
        // Canonicalize only AFTER explicit approval and nofollow traversal.
        // Compare descriptor identities so ordinary workspace rename or
        // replacement during approval is declined, not silently redirected.
        let canonical = path.canonicalize()?;
        if !canonical.to_str().is_some_and(safe_path_text) || canonical.file_name().is_none() {
            return Err(invalid("Canonical root is ambiguous or too broad."));
        }
        let actual = open_absolute_directory(&canonical)?;
        let original = open_absolute_directory(path)?;
        if identity(&actual.metadata()?) != id || identity(&original.metadata()?) != id {
            return Err(io::Error::other("Folder changed during approval."));
        }
        Ok(Self {
            path: canonical,
            id,
            directory,
        })
    }
    pub(super) fn path(&self) -> &Path {
        &self.path
    }
    pub(super) fn identity(&self) -> RootIdentity {
        self.id
    }
    fn verify(&self) -> Result<(), Error> {
        let current = open_absolute_directory(&self.path)
            .map_err(|_| Error::ChangedRoot(self.path.clone()))?;
        if identity(&current.metadata()?) != self.id
            || identity(&self.directory.metadata()?) != self.id
        {
            return Err(Error::ChangedRoot(self.path.clone()));
        }
        Ok(())
    }
    pub(super) fn check_existing(&self, relative: &Path) -> Result<ResourceKind, Error> {
        self.verify()?;
        if relative.as_os_str().is_empty() {
            return Ok(ResourceKind::Directory);
        }
        let (file, kind) = self.open_resource(relative)?;
        let (current, current_kind) = self.open_resource(relative)?;
        if current_kind != kind || identity(&file.metadata()?) != identity(&current.metadata()?) {
            return Err(Error::InvalidResource);
        }
        self.verify()?;
        Ok(kind)
    }
    fn open_resource(&self, relative: &Path) -> Result<(File, ResourceKind), Error> {
        let mut parent = self.directory.try_clone()?;
        let mut components = relative.components().peekable();
        while let Some(component) = components.next() {
            let Component::Normal(name) = component else {
                return Err(Error::InvalidResource);
            };
            if components.peek().is_some() {
                let dir: File = fsx::openat(&parent, name, DIRECTORY, Mode::empty())
                    .map_err(io::Error::from)?
                    .into();
                if dir.metadata()?.dev() != self.id.device {
                    return Err(Error::InvalidResource);
                }
                parent = dir;
                continue;
            }
            let stat =
                fsx::statat(&parent, name, AtFlags::SYMLINK_NOFOLLOW).map_err(io::Error::from)?;
            if native_device_number(&stat) != self.id.device {
                return Err(Error::InvalidResource);
            }
            use rustix::fs::FileType;
            let kind = match FileType::from_raw_mode(stat.st_mode) {
                FileType::Directory => ResourceKind::Directory,
                FileType::RegularFile => ResourceKind::File,
                _ => return Err(Error::InvalidResource),
            };
            let flags = if kind == ResourceKind::Directory {
                DIRECTORY
            } else {
                FILE_READ
            };
            let opened: File = fsx::openat(&parent, name, flags, Mode::empty())
                .map_err(io::Error::from)?
                .into();
            let meta = opened.metadata()?;
            if meta.dev() != self.id.device
                || meta.ino() != stat.st_ino
                || (kind == ResourceKind::Directory && !meta.is_dir())
                || (kind == ResourceKind::File && !meta.is_file())
            {
                return Err(Error::InvalidResource);
            }
            return Ok((opened, kind));
        }
        Err(Error::InvalidResource)
    }
}

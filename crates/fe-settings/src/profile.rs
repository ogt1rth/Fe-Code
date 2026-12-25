//! Explicit local session profile transfer. No profile discovery, background
//! polling, overwrites, directory creation, or workspace mutation on import.
use super::{Diagnostic, SessionOverrides};
use std::{io, path::Path};

/// Only explicit chooser inputs; never called by workspace config resolution.
pub const MAX_IMPORTED_FONT_BYTES: usize = 4 * 1024 * 1024;
pub fn read_selected_font(path: &Path) -> io::Result<Vec<u8>> { io_impl::font_bytes(path) }

pub struct ImportedProfile {
    pub user: SessionOverrides,
    pub diagnostics: Vec<Diagnostic>,
}

/// Only called with a path supplied by an explicit file chooser. The result
/// contains recognized inert base settings, not the source's arbitrary keys.
pub fn import_profile(path: &Path) -> io::Result<ImportedProfile> {
    let text = io_impl::read(path)?;
    let mut user = SessionOverrides::default();
    let diagnostics = user
        .import_jsonc(&text)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    Ok(ImportedProfile { user, diagnostics })
}

/// Publish only a new file from the caller's immutable user snapshot.
/// Existing regular files, symlinks and directories are never overwritten.
pub fn export_profile(path: &Path, user: &SessionOverrides) -> io::Result<()> {
    io_impl::create(path, user.json().as_bytes())
}

#[cfg(unix)]
mod io_impl {
    use super::*;
    use rustix::fs::{open, openat, linkat, unlinkat, AtFlags, Mode, OFlags};
    use std::{
        fs::File,
        ffi::OsStr,
        io::Write,
        os::unix::fs::MetadataExt,
        path::{Component, PathBuf},
        sync::atomic::{AtomicU64, Ordering},
    };

    static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);
    const DIR_FLAGS: OFlags = OFlags::RDONLY.union(OFlags::DIRECTORY).union(OFlags::NOFOLLOW).union(OFlags::CLOEXEC);

    fn invalid(message: &'static str) -> io::Error { io::Error::new(io::ErrorKind::InvalidInput, message) }

    fn open_directory(path: &Path) -> io::Result<File> {
        let mut components = path.components();
        if components.next() != Some(Component::RootDir) {
            return Err(invalid("Select an absolute local directory"));
        }
        let mut dir = open("/", DIR_FLAGS, Mode::empty())?;
        for component in components {
            let Component::Normal(name) = component else {
                return Err(invalid("Traversing local paths are not permitted"));
            };
            dir = openat(&dir, name, DIR_FLAGS, Mode::empty())?;
        }
        Ok(File::from(dir))
    }

    struct Selected<'a> {
        path: PathBuf,
        parent: File,
        name: &'a OsStr,
    }
    impl<'a> Selected<'a> {
        fn open(path: &'a Path) -> io::Result<Self> {
            if !matches!(path.extension().and_then(|e| e.to_str()), Some("json" | "jsonc")) {
                return Err(invalid("Select a .json or .jsonc profile"));
            }
            Self::open_local(path)
        }
        fn open_local(path: &'a Path) -> io::Result<Self> {
            if !path.is_absolute() || path.components().any(|c| matches!(c, Component::ParentDir)) {
                return Err(invalid("Select an absolute local path without parent traversal"));
            }
            let name = path.file_name().ok_or_else(|| invalid("Select an ordinary file"))?;
            let parent_path = path.parent().ok_or_else(|| invalid("Select an existing local directory"))?;
            let parent = open_directory(parent_path)?;
            Ok(Self { path: parent_path.into(), parent, name })
        }

        fn verify_parent(&self) -> io::Result<()> {
            let held = self.parent.metadata()?;
            let named = open_directory(&self.path)?.metadata()?;
            if (held.dev(), held.ino()) != (named.dev(), named.ino()) {
                return Err(invalid("Selected directory changed"));
            }
            Ok(())
        }
    }

    pub(super) fn font_bytes(path: &Path) -> io::Result<Vec<u8>> {
        use std::io::Read;
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        if !["ttf","ttc","otf"].iter().any(|e|ext.eq_ignore_ascii_case(e)) {
            return Err(invalid("Select a .ttf, .otf or .ttc font"));
        }
        let selected = Selected::open_local(path)?;
        let open_file = || -> io::Result<File> {
            Ok(openat(&selected.parent, selected.name, OFlags::RDONLY | OFlags::NOFOLLOW |
                OFlags::NONBLOCK | OFlags::CLOEXEC, Mode::empty())?.into())
        };
        let mut file = open_file()?;
        let before = file.metadata()?;
        if !before.is_file() || before.len()==0 || before.len()>MAX_IMPORTED_FONT_BYTES as u64 {
            return Err(invalid("Choose an ordinary, nonempty font file no larger than 4 MiB"));
        }
        let stamp = |m: &std::fs::Metadata| (m.dev(),m.ino(),m.len(),m.mtime(),m.mtime_nsec(),m.ctime(),m.ctime_nsec());
        let mut data = Vec::with_capacity(before.len() as usize);
        (&mut file).take((MAX_IMPORTED_FONT_BYTES+1) as u64).read_to_end(&mut data)?;
        if data.len() as u64 != before.len() || stamp(&before)!=stamp(&file.metadata()?) ||
                stamp(&before)!=stamp(&open_file()?.metadata()?) {
            return Err(invalid("Selected font changed while reading; choose it again"));
        }
        selected.verify_parent()?;
        Ok(data)
    }

    pub(super) fn read(path: &Path) -> io::Result<String> {
        let selected = Selected::open(path)?;
        let file = openat(&selected.parent, selected.name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC, Mode::empty())?;
        let text = crate::read_regular(File::from(file))?
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Selected profile is missing"))?;
        selected.verify_parent()?;
        Ok(text)
    }

    fn temp_file(dir: &File) -> io::Result<(String, File)> {
        for _ in 0..32 {
            let name = format!(".fe-profile-{}-{}", std::process::id(), TEMP_SEQ.fetch_add(1, Ordering::Relaxed));
            let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
            match openat(dir, name.as_str(), flags, Mode::RUSR | Mode::WUSR) {
                Ok(fd) => return Ok((name, fd.into())),
                Err(rustix::io::Errno::EXIST) => continue,
                Err(e) => return Err(e.into()),
            }
        }
        Err(io::Error::other("Could not allocate a private profile transfer file"))
    }

    pub(super) fn create(path: &Path, data: &[u8]) -> io::Result<()> {
        let selected = Selected::open(path)?;
        let (temp_name, mut file) = temp_file(&selected.parent)?;
        let result = (|| {
            file.write_all(data)?;
            file.write_all(b"\n")?;
            file.sync_all()?;
            selected.verify_parent()?;
            // Publish a complete synced file exclusively. No existing final
            // path can be replaced. Both names are scoped to this held dir.
            linkat(&selected.parent, temp_name.as_str(), &selected.parent, selected.name, AtFlags::empty())?;
            selected.verify_parent()?;
            Ok::<_, io::Error>(())
        })();
        let cleanup = unlinkat(&selected.parent, temp_name.as_str(), AtFlags::empty());
        result?;
        cleanup?;
        Ok(())
    }
    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn held_profile_directory_refuses_replacement_at_same_display_path() {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().canonicalize().unwrap();
            let original = root.join("original");
            std::fs::create_dir(&original).unwrap();
            let file = original.join("settings.json");
            let selected = Selected::open(&file).unwrap();
            assert!(selected.verify_parent().is_ok());
            std::fs::rename(&original, root.join("previous")).unwrap();
            std::fs::create_dir(&original).unwrap();
            assert!(selected.verify_parent().is_err());
            assert!(!file.exists());
        }
    }

}

#[cfg(not(unix))]
mod io_impl {
    use super::*;

    pub(super) fn font_bytes(_path: &Path) -> io::Result<Vec<u8>> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "Secure font selection is unavailable on this platform"))
    }
    pub(super) fn read(_path: &Path) -> io::Result<String> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "Secure profile import is not implemented on this platform"))
    }
    pub(super) fn create(_path: &Path, _data: &[u8]) -> io::Result<()> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "Secure profile export is not implemented on this platform"))
    }
}

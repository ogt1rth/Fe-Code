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
use rustix::fs::{self as fsx, AtFlags, FileType, Mode, OFlags, RenameFlags};
use std::{
    fs::{File, Metadata},
    io::{Read, Write},
    os::unix::fs::MetadataExt,
};

const NOFOLLOW: OFlags = OFlags::NOFOLLOW
    .union(OFlags::NONBLOCK)
    .union(OFlags::CLOEXEC);
const DIR: OFlags = NOFOLLOW.union(OFlags::RDONLY).union(OFlags::DIRECTORY);
const PRIVATE_MODE: Mode = Mode::RUSR.union(Mode::WUSR);
#[derive(Debug)]
pub(super) struct Disk {
    dir: File,
    path: PathBuf,
}
fn stamp(md: &Metadata) -> Stamp {
    Stamp {
        dev: md.dev(),
        ino: md.ino(),
        len: md.len(),
        ctime: (md.ctime(), md.ctime_nsec()),
        mtime: (md.mtime(), md.mtime_nsec()),
    }
}
fn rejected(s: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, s)
}
impl Disk {
    pub(super) fn open(path: &Path) -> io::Result<Self> {
        let dir: File = fsx::open(path, DIR, Mode::empty())?.into();
        if dir.metadata()?.mode() & 0o022 != 0 {
            return Err(rejected(
                "App-data directory must not be writable by group or others.",
            ));
        }
        Ok(Self {
            dir,
            path: path.to_path_buf(),
        })
    }
    fn ensure_root(&self) -> io::Result<()> {
        let probe: File = fsx::open(&self.path, DIR, Mode::empty())?.into();
        let (a, b) = (self.dir.metadata()?, probe.metadata()?);
        if (a.dev(), a.ino()) != (b.dev(), b.ino()) {
            return Err(rejected(
                "App-data directory changed; reopen session store.",
            ));
        }
        Ok(())
    }
    fn open_existing(&self) -> io::Result<Option<File>> {
        match fsx::statat(&self.dir, SESSION_FILENAME, AtFlags::SYMLINK_NOFOLLOW) {
            Err(rustix::io::Errno::NOENT) => return Ok(None),
            Err(e) => return Err(e.into()),
            Ok(st) if FileType::from_raw_mode(st.st_mode) != FileType::RegularFile => {
                return Err(rejected("Session must be a regular app-data file."))
            }
            Ok(_) => {}
        }
        let f: File = fsx::openat(
            &self.dir,
            SESSION_FILENAME,
            NOFOLLOW | OFlags::RDONLY,
            Mode::empty(),
        )?
        .into();
        let m = f.metadata()?;
        if !m.is_file()
            || m.nlink() != 1
            || m.mode() & 0o077 != 0
            || m.uid() != self.dir.metadata()?.uid()
        {
            return Err(rejected("Session must be private, unlinked to other paths and owned with the app-data directory."));
        }
        Ok(Some(f))
    }
    pub(super) fn read(&self) -> io::Result<Option<Record>> {
        self.ensure_root()?;
        let Some(f) = self.open_existing()? else {
            return Ok(None);
        };
        let before = stamp(&f.metadata()?);
        if before.len > MAX_SESSION_BYTES as u64 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Session exceeds the storage limit.",
            ));
        }
        let mut bytes = Vec::with_capacity(before.len as usize);
        f.try_clone()?
            .take(MAX_SESSION_BYTES as u64 + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() > MAX_SESSION_BYTES || before != stamp(&f.metadata()?) {
            return Err(io::Error::other(
                "Session changed or exceeded size limit during read.",
            ));
        }
        Ok(Some(Record {
            bytes,
            stamp: before,
        }))
    }
    pub(super) fn write(&self, bytes: &[u8], prior: Option<Stamp>) -> io::Result<()> {
        self.ensure_root()?;
        let mut nonce = [0; 16];
        getrandom::fill(&mut nonce).map_err(io::Error::other)?;
        let suffix = nonce.iter().map(|b| format!("{b:02x}")).collect::<String>();
        let name = format!(".fe-session-{suffix}");
        let mut tmp: File = fsx::openat(
            &self.dir,
            name.as_str(),
            NOFOLLOW | OFlags::CREATE | OFlags::EXCL | OFlags::WRONLY,
            PRIVATE_MODE,
        )?
        .into();
        let identity = tmp.metadata()?;
        let result = (|| {
            if identity.uid() != self.dir.metadata()?.uid() {
                return Err(rejected(
                    "Session staging owner differs from app-data owner.",
                ));
            }
            tmp.write_all(bytes)?;
            tmp.sync_all()?;
            self.ensure_root()?;
            let live = self
                .open_existing()?
                .map(|f| f.metadata().map(|md| stamp(&md)))
                .transpose()?;
            if prior != live {
                return Err(io::Error::other(
                    "Session changed while saving; reload before retrying.",
                ));
            }
            let live_temp = fsx::statat(&self.dir, name.as_str(), AtFlags::SYMLINK_NOFOLLOW)?;
            if native_device_number(&live_temp) != identity.dev()
                || live_temp.st_ino != identity.ino()
            {
                return Err(rejected("Session staging path changed unexpectedly."));
            }
            if prior.is_none() {
                fsx::renameat_with(
                    &self.dir,
                    name.as_str(),
                    &self.dir,
                    SESSION_FILENAME,
                    RenameFlags::NOREPLACE,
                )?;
            } else {
                fsx::renameat(&self.dir, name.as_str(), &self.dir, SESSION_FILENAME)?;
            }
            Ok(())
        })();
        if result.is_err() {
            if let Ok(st) = fsx::statat(&self.dir, name.as_str(), AtFlags::SYMLINK_NOFOLLOW) {
                if native_device_number(&st) == identity.dev() && st.st_ino == identity.ino() {
                    let _ = fsx::unlinkat(&self.dir, name.as_str(), AtFlags::empty());
                }
            }
        }
        result
    }
}

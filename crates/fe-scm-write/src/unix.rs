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
use flate2::{write::ZlibEncoder, Compression};
use git2::{AttrCheckFlags, AttrValue, Index, IndexEntry, IndexTime, ObjectType, Oid, Repository};
use rustix::fs::{self as fsx, AtFlags, Dir, Mode, OFlags, RenameFlags};
use rustix::io::Errno;
use std::{
    ffi::OsStr,
    fs::{self, File, Metadata},
    io::{Read, Write},
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::Component,
};
use unicode_normalization::UnicodeNormalization;

const SAFE: OFlags = OFlags::NOFOLLOW
    .union(OFlags::CLOEXEC)
    .union(OFlags::NONBLOCK);
const DIRECTORY: OFlags = SAFE.union(OFlags::RDONLY).union(OFlags::DIRECTORY);
const READ: OFlags = SAFE.union(OFlags::RDONLY);
const EXCLUSIVE: OFlags = SAFE
    .union(OFlags::WRONLY)
    .union(OFlags::CREATE)
    .union(OFlags::EXCL);
const PRIVATE: Mode = Mode::RUSR.union(Mode::WUSR);
const MAX_METADATA_NODES: usize = 250_000;
const MAX_CONFIG_BYTES: u64 = 1024 * 1024;

impl From<Errno> for Error {
    fn from(e: Errno) -> Self {
        Self::Io(io::Error::from(e))
    }
}

fn unsupported(reason: &'static str) -> Error {
    Error::Unsupported(reason)
}
fn metadata_identity(meta: &Metadata) -> RootIdentity {
    RootIdentity {
        device: meta.dev(),
        inode: meta.ino(),
    }
}
fn identity(a: &Metadata, b: &Metadata) -> bool {
    metadata_identity(a) == metadata_identity(b)
}
fn file_version(meta: &Metadata) -> FileVersion {
    FileVersion {
        identity: metadata_identity(meta),
        len: meta.len(),
        mode: meta.mode(),
        mtime: (meta.mtime(), meta.mtime_nsec()),
        ctime: (meta.ctime(), meta.ctime_nsec()),
    }
}
/// Approved paths are canonical absolute paths. Never follow a symlink in
/// the expected identity path, including an ancestor substituted later.
fn open_absolute_directory(path: &Path) -> Result<File, Error> {
    let mut parts = path.components();
    if parts.next() != Some(Component::RootDir) {
        return Err(Error::InvalidPath);
    }
    let mut dir: File = fsx::open("/", DIRECTORY, Mode::empty())?.into();
    for part in parts {
        let Component::Normal(name) = part else {
            return Err(Error::InvalidPath);
        };
        dir = fsx::openat(&dir, name, DIRECTORY, Mode::empty())?.into();
    }
    Ok(dir)
}
pub(super) fn capture_root_identity(root: &Path) -> Result<RootIdentity, Error> {
    Ok(metadata_identity(
        &open_absolute_directory(root)?.metadata()?,
    ))
}
pub(super) fn capture_repository(
    root: &Path,
    expected: RootIdentity,
) -> Result<RepositoryIdentity, Error> {
    let root = Root::open(root, Some(expected))?;
    root.repository_identity()
}
pub(super) fn capture_target(
    root: &Path,
    relative: &Path,
    repository: RepositoryIdentity,
) -> Result<FileTarget, Error> {
    path_names(relative)?;
    let root = Root::open(root, Some(repository.root))?;
    if root.repository_identity()? != repository {
        return Err(Error::ChangedOnDisk);
    }
    let file = root.file(relative)?;
    let version = file_version(&ensure_regular(&file, root.dev)?);
    root.verify()?;
    if version != file_version(&root.file(relative)?.metadata()?) {
        return Err(Error::ChangedOnDisk);
    }
    Ok(FileTarget {
        repository,
        relative: relative.to_owned(),
        version,
    })
}
fn same(a: &Metadata, b: &Metadata) -> bool {
    identity(a, b)
        && a.len() == b.len()
        && a.mode() == b.mode()
        && a.mtime() == b.mtime()
        && a.mtime_nsec() == b.mtime_nsec()
        && a.ctime() == b.ctime()
        && a.ctime_nsec() == b.ctime_nsec()
}
fn ensure_regular(f: &File, dev: u64) -> Result<Metadata, Error> {
    let meta = f.metadata()?;
    if !meta.is_file() || meta.dev() != dev || meta.nlink() != 1 {
        return Err(unsupported("linked, special, or cross-volume file"));
    }
    Ok(meta)
}
fn read_bounded(f: &mut File, dev: u64, limit: u64) -> Result<(Vec<u8>, Metadata), Error> {
    let before = ensure_regular(f, dev)?;
    if before.len() > limit {
        return Err(unsupported("file exceeds action size limit"));
    }
    let mut out = Vec::new();
    (&mut *f).take(limit + 1).read_to_end(&mut out)?;
    if out.len() as u64 > limit {
        return Err(unsupported("file exceeds action size limit"));
    }
    if !same(&before, &f.metadata()?) || out.len() as u64 != before.len() {
        return Err(Error::ChangedOnDisk);
    }
    Ok((out, before))
}
fn directory(parent: &File, name: &OsStr, dev: u64) -> Result<File, Error> {
    let f: File = fsx::openat(parent, name, DIRECTORY, Mode::empty())?.into();
    if f.metadata()?.dev() != dev {
        return Err(unsupported("cross-volume directory"));
    }
    Ok(f)
}
fn open_file(parent: &File, name: &OsStr) -> Result<File, Error> {
    Ok(fsx::openat(parent, name, READ, Mode::empty())?.into())
}
fn present(parent: &File, name: &OsStr) -> Result<bool, Error> {
    match fsx::statat(parent, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(_) => Ok(true),
        Err(Errno::NOENT) => Ok(false),
        Err(e) => Err(e.into()),
    }
}
fn optional_regular(parent: &File, name: &OsStr, dev: u64) -> Result<(), Error> {
    if present(parent, name)? {
        ensure_regular(&open_file(parent, name)?, dev)?;
    }
    Ok(())
}
fn absent(parent: &File, name: &str) -> Result<(), Error> {
    if present(parent, OsStr::new(name))? {
        return Err(unsupported(
            "shared, linked, sparse, or alternate Git metadata",
        ));
    }
    Ok(())
}

// Exact stored bytes matter on case-insensitive volumes. Do not let a file
// selected under a different spelling become a second Git index entry.
fn exact(parent: &File, name: &OsStr) -> Result<(), Error> {
    for (i, item) in Dir::read_from(parent)?.enumerate() {
        if i >= MAX_METADATA_NODES {
            return Err(unsupported("directory spelling verification limit"));
        }
        if item?.file_name().to_bytes() == name.as_bytes() {
            return Ok(());
        }
    }
    Err(Error::InvalidPath)
}
fn path_names(path: &Path) -> Result<Vec<&OsStr>, Error> {
    let raw = path.as_os_str().as_bytes();
    if raw.is_empty()
        || raw.len() > 4096
        || raw.contains(&0)
        || raw
            .split(|&b| b == b'/')
            .any(|part| part.is_empty() || part == b"." || part == b"..")
    {
        return Err(Error::InvalidPath);
    }
    let mut out = Vec::new();
    for part in path.components() {
        let Component::Normal(name) = part else {
            return Err(Error::InvalidPath);
        };
        if name.as_bytes().eq_ignore_ascii_case(b".git") {
            return Err(Error::InvalidPath);
        }
        out.push(name);
    }
    if out.is_empty() || out.len() > 64 {
        return Err(Error::InvalidPath);
    }
    Ok(out)
}

struct Root {
    path: PathBuf,
    dir: File,
    git: File,
    dev: u64,
}
impl Root {
    fn open(path: &Path, expected: Option<RootIdentity>) -> Result<Self, Error> {
        let dir: File = if expected.is_some() {
            open_absolute_directory(path).map_err(|_| Error::RootChanged)?
        } else {
            fsx::open(path, DIRECTORY, Mode::empty())?.into()
        };
        let original = dir.metadata()?;
        // Reject a replacement before touching its .git directory, index,
        // rules, or selected file.
        if expected.is_some_and(|identity| identity != metadata_identity(&original)) {
            return Err(Error::RootChanged);
        }
        let canonical = path.canonicalize()?;
        let current = open_absolute_directory(&canonical)?;
        if !identity(&original, &current.metadata()?) {
            return Err(Error::RootChanged);
        }
        if expected.is_some() && !identity(&original, &open_absolute_directory(path)?.metadata()?) {
            return Err(Error::RootChanged);
        }
        let dev = original.dev();
        exact(&dir, OsStr::new(".git"))?;
        let git = directory(&dir, OsStr::new(".git"), dev)?;
        let out = Self {
            path: canonical,
            dir,
            git,
            dev,
        };
        out.verify()?;
        Ok(out)
    }
    fn repository_identity(&self) -> Result<RepositoryIdentity, Error> {
        Ok(RepositoryIdentity {
            root: metadata_identity(&self.dir.metadata()?),
            metadata: metadata_identity(&self.git.metadata()?),
        })
    }
    fn verify(&self) -> Result<(), Error> {
        let current = open_absolute_directory(&self.path).map_err(|_| Error::RootChanged)?;
        if !identity(&self.dir.metadata()?, &current.metadata()?) {
            return Err(Error::RootChanged);
        }
        let g = directory(&current, OsStr::new(".git"), self.dev)?;
        if !identity(&self.git.metadata()?, &g.metadata()?) {
            return Err(Error::ChangedOnDisk);
        }
        Ok(())
    }
    fn file(&self, relative: &Path) -> Result<File, Error> {
        let names = path_names(relative)?;
        let (name, parents) = names.split_last().ok_or(Error::InvalidPath)?;
        let mut parent = self.dir.try_clone()?;
        for part in parents {
            exact(&parent, part)?;
            parent = directory(&parent, part, self.dev)?;
            if present(&parent, OsStr::new(".git"))? {
                return Err(unsupported("nested Git repository or submodule"));
            }
            self.check_rules(&parent)?;
        }
        self.check_rules(&self.dir)?;
        exact(&parent, name)?;
        let file = open_file(&parent, name)?;
        ensure_regular(&file, self.dev)?;
        Ok(file)
    }
    fn check_rules(&self, dir: &File) -> Result<(), Error> {
        for name in [".gitignore", ".gitattributes"] {
            self.check_rule(dir, name)?;
        }
        Ok(())
    }
    fn check_rule(&self, dir: &File, name: &str) -> Result<(), Error> {
        if present(dir, OsStr::new(name))? {
            let m = ensure_regular(&open_file(dir, OsStr::new(name))?, self.dev)?;
            if m.len() > MAX_CONFIG_BYTES {
                return Err(unsupported("Git rules exceed action size limit"));
            }
        }
        Ok(())
    }
    fn check_metadata(&self) -> Result<(), Error> {
        for name in [
            "commondir",
            "gitdir",
            "config.worktree",
            "shallow",
            "MERGE_HEAD",
            "CHERRY_PICK_HEAD",
            "REVERT_HEAD",
            "rebase-apply",
            "rebase-merge",
            "sequencer",
            "BISECT_START",
        ] {
            absent(&self.git, name)?;
        }
        for (i, item) in Dir::read_from(&self.git)?.enumerate() {
            if i >= MAX_METADATA_NODES {
                return Err(unsupported("Git metadata scan limit"));
            }
            let item = item?;
            if item.file_name().to_bytes().starts_with(b"sharedindex.") {
                return Err(unsupported("split index"));
            }
        }
        for name in ["HEAD", "config", "index", "packed-refs"] {
            optional_regular(&self.git, OsStr::new(name), self.dev)?;
        }
        let info = directory(&self.git, OsStr::new("info"), self.dev)?;
        for name in ["exclude", "attributes"] {
            self.check_rule(&info, name)?;
        }
        absent(&info, "sparse-checkout")?;
        absent(&info, "grafts")?;
        let objects = directory(&self.git, OsStr::new("objects"), self.dev)?;
        let object_info = directory(&objects, OsStr::new("info"), self.dev)?;
        absent(&object_info, "alternates")?;
        absent(&object_info, "http-alternates")?;
        // Git's read-only object/ref lookup is path-based. Reject symlink,
        // hardlink, metadata nodes, or mount redirects before opening.
        let refs = directory(&self.git, OsStr::new("refs"), self.dev)?;
        let mut seen = 0;
        validate_tree(&objects, self.dev, 0, &mut seen)?;
        validate_tree(&refs, self.dev, 0, &mut seen)?;
        Ok(())
    }
}
fn validate_tree(dir: &File, dev: u64, depth: usize, count: &mut usize) -> Result<(), Error> {
    if depth > 32 {
        return Err(unsupported("Git metadata nesting limit"));
    }
    use rustix::fs::FileType;
    for item in Dir::read_from(dir)? {
        let entry = item?;
        let bytes = entry.file_name().to_bytes();
        if bytes == b"." || bytes == b".." {
            continue;
        }
        *count += 1;
        if *count > MAX_METADATA_NODES {
            return Err(unsupported("Git metadata scan limit"));
        }
        let name = OsStr::from_bytes(bytes);
        let st = fsx::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW)?;
        if native_device_number(&st) != dev {
            return Err(unsupported("cross-volume Git metadata"));
        }
        match FileType::from_raw_mode(st.st_mode) {
            FileType::Directory => {
                validate_tree(&directory(dir, name, dev)?, dev, depth + 1, count)?
            }
            FileType::RegularFile if st.st_nlink == 1 => {}
            _ => return Err(unsupported("linked or special Git metadata")),
        }
    }
    Ok(())
}

// Native Git's lock protocol, with a descriptor-held metadata directory.
// Index changes are prepared in a private scratch copy and only published
// after validating the original bytes again. No libgit2 write is pointed at
// a path in the user's checkout.
struct IndexLock<'a> {
    root: &'a Root,
    file: File,
    published: bool,
}
impl<'a> IndexLock<'a> {
    fn acquire(root: &'a Root) -> Result<Self, Error> {
        root.verify()?;
        let file: File = match fsx::openat(&root.git, "index.lock", EXCLUSIVE, PRIVATE) {
            Ok(fd) => fd.into(),
            Err(Errno::EXIST) => return Err(Error::IndexBusy),
            Err(e) => return Err(e.into()),
        };
        Ok(Self {
            root,
            file,
            published: false,
        })
    }
    fn owned(&self) -> Result<bool, Error> {
        let m = self.file.metadata()?;
        match fsx::statat(&self.root.git, "index.lock", AtFlags::SYMLINK_NOFOLLOW) {
            Ok(s) => {
                Ok(native_device_number(&s) == m.dev() && s.st_ino == m.ino() && s.st_nlink == 1)
            }
            Err(Errno::NOENT) => Ok(false),
            Err(e) => Err(e.into()),
        }
    }
    fn publish(mut self, bytes: &[u8], before: &[u8], meta: &Metadata) -> Result<(), Error> {
        self.root.verify()?;
        let mut old = open_file(&self.root.git, OsStr::new("index"))?;
        let (observed, m) = read_bounded(&mut old, self.root.dev, MAX_INDEX_BYTES)?;
        if observed != before || !same(&m, meta) || !self.owned()? {
            return Err(Error::ChangedOnDisk);
        }
        self.file.write_all(bytes)?;
        fsx::fchmod(&self.file, Mode::from_raw_mode((meta.mode() & 0o777) as _))?;
        self.file.sync_all()?;
        self.root.verify()?;
        let now = open_file(&self.root.git, OsStr::new("index"))?.metadata()?;
        if !same(&now, meta) || !self.owned()? {
            return Err(Error::ChangedOnDisk);
        }
        fsx::renameat(&self.root.git, "index.lock", &self.root.git, "index")?;
        self.published = true;
        // Publication already happened. A directory fsync failure must not
        // be reported as "no index change" and encourage a blind retry.
        let _ = self.root.git.sync_all();
        Ok(())
    }
}
impl Drop for IndexLock<'_> {
    fn drop(&mut self) {
        if !self.published && self.owned().unwrap_or(false) {
            let _ = fsx::unlinkat(&self.root.git, "index.lock", AtFlags::empty());
        }
    }
}

// Use a private copy of the selected repository's local config. Before
// parsing, conservatively reject includes and continuations; libgit2
// must not be allowed to follow arbitrary include paths.
fn verified_config(path: &Path, bytes: &[u8]) -> Result<git2::Config, Error> {
    let s = std::str::from_utf8(bytes).map_err(|_| unsupported("non-UTF-8 Git config"))?;
    if s.as_bytes().contains(&0)
        || s.contains('\r')
        || s.contains('\\')
        || s.starts_with('\u{feff}')
    {
        return Err(unsupported("escaped or multiline Git config"));
    }
    for line in s.lines().map(str::trim_start) {
        if let Some(section) = line.strip_prefix('[') {
            let key = section
                .split(|c: char| c == ']' || c == '.' || c.is_ascii_whitespace())
                .next()
                .unwrap_or("");
            if !["core", "remote", "branch", "user"]
                .iter()
                .any(|safe| key.eq_ignore_ascii_case(safe))
            {
                return Err(unsupported("Git config includes or special sections"));
            }
        }
    }
    fs::write(path, bytes)?;
    let cfg = git2::Config::open(path)?;
    let mut entries = cfg.entries(None)?;
    while let Some(item) = entries.next() {
        let item = item?;
        let key = item
            .name()
            .map_err(|_| unsupported("non-UTF-8 Git config key"))?;
        let val = item
            .value()
            .map_err(|_| unsupported("non-UTF-8 Git config value"))?;
        let lower = key.to_ascii_lowercase();
        let allowed = match lower.as_str() {
            "core.repositoryformatversion" => val == "0",
            "core.bare" | "core.autocrlf" => ["false", "no", "off", "0"]
                .iter()
                .any(|v| val.eq_ignore_ascii_case(v)),
            "core.filemode"
            | "core.logallrefupdates"
            | "core.ignorecase"
            | "core.precomposeunicode"
            | "core.protecthfs"
            | "core.protectntfs"
            | "core.symlinks" => ["true", "yes", "on", "1", "false", "no", "off", "0"]
                .iter()
                .any(|v| val.eq_ignore_ascii_case(v)),
            // Inert when no commit, transport, or fetch is performed.
            _ => {
                !lower.ends_with(".promisor")
                    && ["remote.", "branch.", "user."]
                        .iter()
                        .any(|prefix| lower.starts_with(prefix))
            }
        };
        if !allowed {
            return Err(unsupported("special Git configuration or transformations"));
        }
    }
    drop(entries);
    Ok(cfg)
}
fn regular_mode(mode: u32) -> bool {
    matches!(mode, 0o100644 | 0o100755)
}
fn fresh_entry(path: &Path, id: Oid, mode: u32) -> IndexEntry {
    IndexEntry {
        ctime: IndexTime::new(0, 0),
        mtime: IndexTime::new(0, 0),
        dev: 0,
        ino: 0,
        mode,
        uid: 0,
        gid: 0,
        file_size: 0,
        id,
        flags: 0,
        flags_extended: 0,
        path: path.as_os_str().as_bytes().to_vec(),
    }
}
fn same_entry(old: Option<&IndexEntry>, id: Oid, mode: u32) -> bool {
    old.is_some_and(|e| e.id == id && e.mode == mode)
}
fn folded(path: &[u8]) -> Vec<u8> {
    match std::str::from_utf8(path) {
        Ok(s) => s
            .nfd()
            .flat_map(char::to_lowercase)
            .collect::<String>()
            .into_bytes(),
        Err(_) => path.to_ascii_lowercase(),
    }
}
fn collides(a: &[u8], b: &[u8]) -> bool {
    a == b
        || (a.starts_with(b) && a.get(b.len()) == Some(&b'/'))
        || (b.starts_with(a) && b.get(a.len()) == Some(&b'/'))
}
fn check_index(index: &Index, path: &Path) -> Result<(), Error> {
    if index.has_conflicts() {
        return Err(unsupported("unmerged index"));
    }
    let selected = path.as_os_str().as_bytes();
    let selected_folded = folded(selected);
    for entry in index.iter() {
        if entry.flags_extended != 0 || entry.flags & 0x8000 != 0 {
            return Err(unsupported("extended or assume-unchanged index entries"));
        }
        let p = &entry.path;
        if p == selected {
            if !regular_mode(entry.mode) {
                return Err(unsupported("selected index entry is not a regular file"));
            }
        } else if collides(&folded(p), &selected_folded) {
            return Err(unsupported(
                "ambiguous index spelling or file/directory collision",
            ));
        }
    }
    Ok(())
}
fn check_attributes(repo: &Repository, path: &Path) -> Result<(), Error> {
    for name in [
        "filter",
        "eol",
        "text",
        "crlf",
        "ident",
        "working-tree-encoding",
    ] {
        let value = repo.get_attr_bytes(path, name, AttrCheckFlags::FILE_THEN_INDEX)?;
        if !matches!(
            AttrValue::from_bytes(value),
            AttrValue::Unspecified | AttrValue::False
        ) {
            return Err(unsupported(
                "selected path has content-transforming Git attributes",
            ));
        }
    }
    Ok(())
}

fn publish_blob(root: &Root, repo: &Repository, id: Oid, bytes: &[u8]) -> Result<(),Error> {
    publish_object(root,repo,ObjectType::Blob,id,bytes)
}
fn publish_object(root:&Root,repo:&Repository,kind:ObjectType,id:Oid,bytes:&[u8])->Result<(),Error>{
    root.verify()?;
    let type_name=match kind{ObjectType::Blob=>"blob",ObjectType::Tree=>"tree",ObjectType::Commit=>"commit",
        _=>return Err(unsupported("unsupported Git object publication type"))};
    if Oid::hash_object(kind,bytes)?!=id{return Err(unsupported("object bytes do not match identifier"));}
    let odb=repo.odb()?;
    if odb.exists(id) {
        let object=odb.read(id)?;
        if object.kind()==kind && object.data()==bytes{return Ok(());}
        return Err(unsupported("existing Git object does not match its identifier"));
    }
    let hex = id.to_string();
    let (prefix, name) = hex.split_at(2);
    let objects = directory(&root.git, OsStr::new("objects"), root.dev)?;
    match fsx::mkdirat(&objects, prefix, Mode::from_raw_mode(0o755)) {
        Ok(()) | Err(Errno::EXIST) => {}
        Err(e) => return Err(e.into()),
    }
    let bucket = directory(&objects, OsStr::new(prefix), root.dev)?;
    if present(&bucket, OsStr::new(name))? {
        return Err(unsupported("unexpected existing Git object"));
    }
    let mut random = [0u8; 16];
    getrandom::fill(&mut random).map_err(io::Error::other)?;
    let unique = random
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let temp = format!(".fe-object-{unique}");
    let file: File = fsx::openat(&bucket, temp.as_str(), EXCLUSIVE, PRIVATE)?.into();
    let m = file.metadata()?;
    let owned = || {
        fsx::statat(&bucket, temp.as_str(), AtFlags::SYMLINK_NOFOLLOW).is_ok_and(|s| {
            native_device_number(&s) == m.dev() && s.st_ino == m.ino() && s.st_nlink == 1
        })
    };
    let result = (|| {
        let mut z = ZlibEncoder::new(&file, Compression::default());
        write!(z, "{type_name} {}\0", bytes.len())?;
        z.write_all(bytes)?;
        z.finish()?;
        fsx::fchmod(&file, Mode::from_raw_mode(0o444))?;
        file.sync_all()?;
        root.verify()?;
        let live_objects = directory(&root.git, OsStr::new("objects"), root.dev)?;
        let live_bucket = directory(&live_objects, OsStr::new(prefix), root.dev)?;
        if !identity(&live_objects.metadata()?, &objects.metadata()?)
            || !identity(&live_bucket.metadata()?, &bucket.metadata()?)
            || !owned()
        {
            return Err(Error::ChangedOnDisk);
        }
        fsx::renameat_with(
            &bucket,
            temp.as_str(),
            &bucket,
            name,
            RenameFlags::NOREPLACE,
        )?;
        let _ = bucket.sync_all();
        Ok(())
    })();
    if result.is_err() && owned() {
        let _ = fsx::unlinkat(&bucket, temp.as_str(), AtFlags::empty());
    }
    result
}

mod hunks;
mod commit;
pub(super) use commit::{review as review_commit, publish as commit_reviewed};

enum HunkAction<'a> {
    Review(usize),
    Publish(&'a HunkTarget),
}
enum TransactionResult {
    Review(Box<HunkReview>),
    Mutation(Outcome),
}
pub(super) fn apply(
    root: &Path, relative: &Path, action: Action, expected: Expected<'_>,
) -> Result<Outcome, Error> {
    match transact(root, relative, action, expected, None)? {
        TransactionResult::Mutation(outcome) => Ok(outcome),
        TransactionResult::Review(_) => unreachable!("ordinary action never reviews hunk"),
    }
}
pub(super) fn review_hunk(
    root: &Path, relative: &Path, target: &FileTarget, ordinal: usize, side:HunkSide,
) -> Result<HunkReview, Error> {
    match transact(root, relative, side.action(), Expected::Target(target), Some(HunkAction::Review(ordinal)))? {
        TransactionResult::Review(review) => Ok(*review),
        TransactionResult::Mutation(_) => unreachable!("review never publishes index"),
    }
}
pub(super) fn stage_hunk(
    root: &Path, relative: &Path, target: &HunkTarget,
) -> Result<Outcome, Error> {
    match transact(root, relative, target.side.action(), Expected::Target(&target.file), Some(HunkAction::Publish(target)))? {
        TransactionResult::Mutation(outcome) => Ok(outcome),
        TransactionResult::Review(_) => unreachable!("hunk stage never reviews"),
    }
}
fn transact(
    root: &Path,
    relative: &Path,
    action: Action,
    expected: Expected<'_>,
    hunk_action: Option<HunkAction<'_>>,
) -> Result<TransactionResult, Error> {
    path_names(relative)?;
    let root = Root::open(root, expected.root())?;
    if let Expected::Target(target) = expected {
        if target.relative != relative || root.repository_identity()? != target.repository {
            return Err(Error::ChangedOnDisk);
        }
    }
    let mut selected = root.file(relative)?;
    let selected_before = ensure_regular(&selected, root.dev)?;
    // The file may have changed while the confirmation was displayed or
    // before this background operation began. No index lock on mismatch.
    if let Expected::Target(target) = expected {
        if file_version(&selected_before) != target.version {
            return Err(Error::ChangedOnDisk);
        }
    }
    root.check_metadata()?;
    root.verify()?;
    // Lock before reading the original index; descriptor identity is checked
    // again inside acquisition and before index publication.
    let lock = if matches!(hunk_action, Some(HunkAction::Review(_))) {
        None
    } else {
        Some(IndexLock::acquire(&root)?)
    };
    let (bytes, selected_meta) = read_bounded(&mut selected, root.dev, MAX_FILE_BYTES)?;
    if !same(&selected_before, &selected_meta) {
        return Err(Error::ChangedOnDisk);
    }
    let mut config_file = open_file(&root.git, OsStr::new("config"))?;
    let (config_bytes, config_meta) = read_bounded(&mut config_file, root.dev, MAX_CONFIG_BYTES)?;
    let scratch = tempfile::tempdir()?;
    if scratch.path().canonicalize()?.starts_with(&root.path) {
        return Err(unsupported(
            "temporary directory inside selected repository",
        ));
    }
    let cfg = verified_config(&scratch.path().join("config"), &config_bytes)?;
    let filemode = cfg.get_bool("core.filemode").unwrap_or(true);
    root.verify()?;
    let mut config_now = open_file(&root.git, OsStr::new("config"))?;
    let (observed_config, observed_meta) =
        read_bounded(&mut config_now, root.dev, MAX_CONFIG_BYTES)?;
    if observed_config != config_bytes || !same(&observed_meta, &config_meta) {
        return Err(Error::ChangedOnDisk);
    }
    let mut repo = Repository::open_ext(
        root.path.join(".git"),
        git2::RepositoryOpenFlags::NO_SEARCH
            | git2::RepositoryOpenFlags::NO_DOTGIT
            | git2::RepositoryOpenFlags::BARE,
        std::iter::empty::<&Path>(),
    )?;
    if repo.path().canonicalize()? != root.path.join(".git") {
        return Err(unsupported("Git metadata outside selected root"));
    }
    repo.set_config(&cfg)?;
    if repo.object_format() != git2::ObjectFormat::Sha1
        || repo.state() != git2::RepositoryState::Clean
    {
        return Err(unsupported(
            "non-SHA1 repository or in-progress Git operation",
        ));
    }
    repo.set_workdir(&root.path, false)?;
    let head = repo.head().map_err(|e| {
        if e.code() == git2::ErrorCode::UnbornBranch {
            unsupported("unborn HEAD")
        } else {
            e.into()
        }
    })?;
    let head_oid = head
        .target()
        .ok_or_else(|| unsupported("unresolved HEAD"))?;
    let tree = head.peel_to_tree()?;
    let mut original = open_file(&root.git, OsStr::new("index"))?;
    let (before, index_meta) = read_bounded(&mut original, root.dev, MAX_INDEX_BYTES)?;
    let index_path = scratch.path().join("index");
    fs::write(&index_path, &before)?;
    let mut index = Index::open(&index_path)?;
    check_index(&index, relative)?;
    // Give libgit2 a separate copy for attribute/ignore lookup. Keep the
    // writable scratch index detached from the worktree so serialization
    // cannot perform an unrelated worktree refresh.
    let mut lookup_index = Index::open(&index_path)?;
    repo.set_index(&mut lookup_index)?;
    let old = index.get_path(relative, 0);
    let head_entry = match tree.get_path(relative) {
        Ok(e) if e.kind() == Some(ObjectType::Blob) && regular_mode(e.filemode_raw() as u32) => {
            Some((e.id(), e.filemode_raw() as u32))
        }
        Ok(_) => return Err(unsupported("HEAD contains a non-regular selected entry")),
        Err(e) if e.code() == git2::ErrorCode::NotFound => None,
        Err(e) => return Err(e.into()),
    };
    let stage_mode = if !filemode {
        old.as_ref().map(|e| e.mode).or(head_entry.map(|(_, mode)| mode)).unwrap_or(0o100644)
    } else if selected_meta.mode() & 0o100 != 0 { 0o100755 } else { 0o100644 };
    let hunk_bytes = if let Some(hunk_action) = hunk_action {
        let Expected::Target(file) = expected else { return Err(Error::InvalidPath); };
        let Some(old) = old.as_ref() else { return Err(unsupported("hunks require a tracked index entry")); };
        let Some((head_id, head_mode)) = head_entry else { return Err(unsupported("hunks require a tracked HEAD entry")); };
        if old.mode != stage_mode || head_mode != old.mode {
            return Err(unsupported("hunks do not include file mode changes"));
        }
        check_attributes(&repo, relative)?;
        let (size, kind) = repo.odb()?.read_header(old.id)?;
        if kind != ObjectType::Blob || size > hunks::MAX_TEXT_BYTES {
            return Err(unsupported("indexed hunk base exceeds text limit"));
        }
        let blob = repo.find_blob(old.id)?;
        let ordinal = match &hunk_action { HunkAction::Review(i) => *i, HunkAction::Publish(target) => target.ordinal };
        let side=if matches!(action,Action::Stage){HunkSide::Unstaged}else{HunkSide::Staged};
        let generated = match side{
            HunkSide::Unstaged=>hunks::generate(blob.content(),&bytes,relative,ordinal,false)?,
            HunkSide::Staged=>{
                let (size,kind)=repo.odb()?.read_header(head_id)?;
                if kind!=ObjectType::Blob || size>hunks::MAX_TEXT_BYTES{
                    return Err(unsupported("HEAD hunk base exceeds text limit"));
                }
                let head_blob=repo.find_blob(head_id)?;
                hunks::generate(head_blob.content(),blob.content(),relative,ordinal,true)?
            }
        };
        let target = HunkTarget {
            file: file.clone(), side, ordinal,
            index_version: file_version(&index_meta), index_digest: Oid::hash_object(ObjectType::Blob, &before)?,
            config_version: file_version(&config_meta), config_digest: Oid::hash_object(ObjectType::Blob, &config_bytes)?,
            head: head_oid, worktree_digest: Oid::hash_object(ObjectType::Blob, &bytes)?,
            result_digest: Oid::hash_object(ObjectType::Blob, &generated.result)?,
        };
        match hunk_action {
            HunkAction::Publish(expected) => {
                if target != *expected { return Err(Error::ChangedOnDisk); }
            }
            HunkAction::Review(_) => {
                // No lock was taken. Verify that the index/config/file/HEAD
                // read together are still the current selected versions.
                root.verify()?;
                let mut live_index = open_file(&root.git, OsStr::new("index"))?;
                let (live_bytes, live_meta) = read_bounded(&mut live_index, root.dev, MAX_INDEX_BYTES)?;
                let mut live_cfg = open_file(&root.git, OsStr::new("config"))?;
                let (live_config, live_config_meta) = read_bounded(&mut live_cfg, root.dev, MAX_CONFIG_BYTES)?;
                if live_bytes != before || !same(&live_meta, &index_meta)
                    || live_config != config_bytes || !same(&live_config_meta, &config_meta)
                    || !same(&selected_meta, &root.file(relative)?.metadata()?)
                    || repo.head()?.target() != Some(head_oid) {
                    return Err(Error::ChangedOnDisk);
                }
                root.verify()?;
                return Ok(TransactionResult::Review(Box::new(HunkReview {
                    target, side, ordinal, count: generated.count, preview: generated.preview,
                })));
            }
        }
        Some(generated.result)
    } else { None };
    let changed = match (action,hunk_bytes.is_some()) {
        (Action::Stage,_) | (Action::Unstage,true) => {
            if old.is_none() && repo.status_should_ignore(relative)? {
                return Err(unsupported("ignored untracked file"));
            }
            check_attributes(&repo, relative)?;
            let mode = stage_mode;
            let bytes = hunk_bytes.as_deref().unwrap_or(&bytes);
            let id = Oid::hash_object(ObjectType::Blob, bytes)?;
            if same_entry(old.as_ref(), id, mode) {
                false
            } else {
                // All Git object writes are anchored to opened directories;
                // libgit2 computes the id and operates on the scratch index.
                publish_blob(&root, &repo, id, bytes)?;
                // A new index must never reference an inaccessible object.
                let verified_blob = repo.find_blob(id)?;
                if verified_blob.content() != bytes {
                    return Err(unsupported("published Git object failed verification"));
                }
                index.add(&fresh_entry(relative, id, mode))?;
                true
            }
        }
        (Action::Unstage,false) => match head_entry {
            Some((id, mode)) if !same_entry(old.as_ref(), id, mode) => {
                index.add(&fresh_entry(relative, id, mode))?;
                true
            }
            None if old.is_some() => {
                index.remove_path(relative)?;
                true
            }
            _ => false,
        },
    };
    if changed {
        index.write()?;
        let out = fs::read(&index_path)?;
        if out.len() as u64 > MAX_INDEX_BYTES {
            return Err(unsupported("new index exceeds action size limit"));
        }
        let selected_now = root.file(relative)?.metadata()?;
        let config_now = open_file(&root.git, OsStr::new("config"))?.metadata()?;
        if !same(&selected_meta, &selected_now)
            || !same(&config_meta, &config_now)
            || repo.head()?.target() != Some(head_oid)
        {
            return Err(Error::ChangedOnDisk);
        }
        lock.ok_or_else(|| unsupported("missing index publication lock"))?.publish(&out, &before, &index_meta)?;
    }
    Ok(TransactionResult::Mutation(Outcome {
        path: relative.to_path_buf(),
        changed,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn index_lock_refuses_stale_publication_and_does_not_remove_another_lock() {
        let tmp = tempfile::tempdir().unwrap();
        let git = Repository::init(tmp.path()).unwrap();
        let mut index = git.index().unwrap();
        index.write().unwrap();
        let root = Root::open(tmp.path(), None).unwrap();
        let lock = IndexLock::acquire(&root).unwrap();
        let path = tmp.path().join(".git/index");
        let meta = fs::metadata(&path).unwrap();
        let before = fs::read(&path).unwrap();
        fs::write(&path, b"external index replacement").unwrap();
        assert!(matches!(
            lock.publish(b"new", &before, &meta),
            Err(Error::ChangedOnDisk)
        ));
        assert_eq!(fs::read(&path).unwrap(), b"external index replacement");
        assert!(!tmp.path().join(".git/index.lock").exists());
        let lock = IndexLock::acquire(&root).unwrap();
        let lock_path = tmp.path().join(".git/index.lock");
        fs::rename(&lock_path, tmp.path().join(".git/held.lock")).unwrap();
        fs::write(&lock_path, b"new owner").unwrap();
        drop(lock);
        assert_eq!(fs::read(&lock_path).unwrap(), b"new owner");
    }

    #[test]
    fn folded_unicode_and_directory_prefix_are_conservatively_rejected() {
        let a = folded("É/foo".as_bytes());
        let b = folded("e\u{301}/FOO".as_bytes());
        assert_eq!(a, b);
        assert!(collides(&a, &b));
        assert!(collides(b"a/b", b"a/b/c"));
        assert!(!collides(b"a/b", b"a/bell"));
    }
}

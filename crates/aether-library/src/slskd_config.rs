//! The Aether-managed local slskd configuration file (M7, D-307): the only place the Soulseek
//! network account is written. slskd 0.26.2 offers no API-key route that sets the account
//! (`OptionsOverlay` has no username/password), so the managed engine's own configuration file is
//! edited instead and slskd's config watch reloads it.
//!
//! Boundary, deliberately narrow:
//!
//! - **Which file.** Only the deployment-configured absolute path (`AETHER_SLSKD_MANAGED_CONFIG`).
//!   Its folder is opened once with `openat2(RESOLVE_NO_SYMLINKS)` over the whole path and must be
//!   owned by this process's user and not writable by group or others (the trusted deployment
//!   folder). Every later operation is relative to that descriptor.
//! - **Which bytes.** A regular file, owned by this user, mode without group/other bits, one link,
//!   at most [`MAX_FILE`] bytes, in Aether's JSON form (JSON is valid YAML 1.2 and slskd loads it).
//!   Anything else — YAML, comments, duplicate keys, case variants of the edited keys, numbers that
//!   would not survive a rewrite — is refused, never rewritten.
//! - **Which fields.** Only `soulseek.username` and `soulseek.password`; all other keys and values
//!   are kept (key order is not: the file is re-serialized).
//! - **How.** The previous bytes go to `<file>.aether-prev` (0600, one rolling copy that holds the
//!   previous credentials and the other secrets of the file; a foreign or linked backup name is
//!   refused); the new bytes to an exclusively created 0600 temporary, fsynced; then, immediately
//!   before the rename, the file is re-opened and compared (inode, size, mtime and SHA-256): any
//!   change is a [`FileError::Conflict`] and nothing is replaced. A writer that changes the file in
//!   the microseconds between that comparison and the rename still loses its edit; slskd itself
//!   writes the file only through `PUT /options/yaml`, which needs `remote_configuration`.
//! - **After the rename** the file is committed: a failed folder fsync is reported as
//!   [`Published::durable`] `false`, never as "not saved".
//! - **Deployment.** slskd must see the configuration through its *folder* (a directory bind
//!   mount, or the same filesystem). A single-file bind mount pins the old inode inside the
//!   container: the rename is invisible there and slskd keeps the previous account. This cannot
//!   be detected from here, so single-file mounts are unsupported (documented in D-307), and a
//!   password-only change is never reported as loaded.
//! - **Refused files** (see [`Loaded::safety`]): `debug` on, the config watch off, or
//!   `flags.no_connect` not explicitly `true`.
//!
//! The password never appears in `Debug` output or errors.
#![cfg(target_os = "linux")]

use std::collections::HashSet;
use std::ffi::CString;
use std::fmt;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path};

use serde::Deserialize;
use serde::de::{self, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

/// The largest configuration file read.
pub const MAX_FILE: u64 = 1024 * 1024;
/// Bounds of the account fields, in UTF-8 bytes (DoS limits, not the Soulseek server's rules).
pub const MAX_USERNAME_BYTES: usize = 64;
pub const MAX_PASSWORD_BYTES: usize = 256;
const BACKUP_SUFFIX: &str = ".aether-prev";
const TEMP_MARK: &str = ".aether-tmp-";

/// A Soulseek username: 1..=64 bytes, no control characters, no surrounding whitespace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Username(String);

impl Username {
    pub fn parse(raw: &str) -> Result<Username, InputError> {
        let ok = !raw.is_empty()
            && raw.len() <= MAX_USERNAME_BYTES
            && raw.trim() == raw
            && !raw.chars().any(char::is_control);
        ok.then(|| Username(raw.to_owned()))
            .ok_or(InputError::Username)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A Soulseek password typed by the administrator: 1..=256 bytes, no control characters, kept
/// exactly (not trimmed). Never formatted.
pub struct Password(String);

impl Password {
    pub fn parse(raw: &str) -> Result<Password, InputError> {
        let ok = !raw.is_empty()
            && raw.len() <= MAX_PASSWORD_BYTES
            && !raw.chars().any(char::is_control);
        ok.then(|| Password(raw.to_owned()))
            .ok_or(InputError::Password)
    }
}

impl fmt::Debug for Password {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Password(..)")
    }
}

/// `Keep` is allowed only for the same username with a stored password.
pub enum PasswordChange {
    Keep,
    Set(Password),
}

impl fmt::Debug for PasswordChange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            PasswordChange::Keep => "Keep",
            PasswordChange::Set(_) => "Set(..)",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputError {
    Username,
    Password,
}

/// Why the managed file was not read or written. Carries no path, content or secret.
#[derive(Debug)]
pub enum FileError {
    /// `openat2` is unavailable (old kernel, seccomp): fail closed.
    Unsupported,
    /// Not an absolute path to an existing file, or a symlink somewhere on it.
    Path,
    /// Wrong owner, permissions, link count, file type or size, of the file or its folder.
    Unsafe,
    /// Not Aether's JSON form, or ambiguous keys.
    Format,
    /// `debug` is on: slskd would log the old and new password.
    DebugOn,
    /// `flags.no_config_watch` is on: slskd would not notice the change.
    ConfigWatchOff,
    /// `flags.no_connect` is not explicitly `true`: slskd would log in by itself at its next start.
    AutoConnect,
    /// A new username needs a fresh password; there is no stored password to keep.
    PasswordRequired,
    /// The backup name is taken by something Aether did not write.
    ForeignBackup,
    /// The file changed after it was read; nothing was replaced.
    Conflict,
    Io(io::ErrorKind),
}

impl From<io::Error> for FileError {
    fn from(e: io::Error) -> Self {
        match e.raw_os_error() {
            Some(libc::ELOOP) | Some(libc::ENOENT) | Some(libc::ENOTDIR) | Some(libc::EXDEV) => {
                FileError::Path
            }
            Some(libc::ENOSYS) => FileError::Unsupported,
            _ => FileError::Io(e.kind()),
        }
    }
}

/// The account as the file states it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    /// The configured username, when it is a usable string.
    pub username: Option<String>,
    /// A non-empty password string is configured.
    pub has_password: bool,
}

/// The managed file's folder, pinned by descriptor, and the file's name in it.
pub struct ManagedFile {
    dir: OwnedFd,
    name: CString,
    backup: CString,
}

/// What [`ManagedFile::read`] found: the bytes, their identity and the parsed document.
pub struct Loaded {
    identity: Identity,
    doc: Map<String, Value>,
    bytes: Vec<u8>,
}

/// The file's content holds every secret of the engine: only the type is ever formatted.
impl fmt::Debug for Loaded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Loaded(..)")
    }
}

impl fmt::Debug for ManagedFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ManagedFile(..)")
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Identity {
    dev: u64,
    ino: u64,
    size: u64,
    mtime: (i64, i64),
    sha256: [u8; 32],
}

/// A replacement written and synced under a temporary name, not yet published. Dropping it
/// removes the temporary.
pub struct Prepared<'a> {
    file: &'a ManagedFile,
    expect: Identity,
    temp: CString,
    live: bool,
}

/// The file was replaced. `durable` is false when the folder fsync failed afterwards (the new
/// file is in place but may not survive a crash).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Published {
    pub durable: bool,
}

// ---- syscalls ---------------------------------------------------------------------------------

const RESOLVE_NO_MAGICLINKS: u64 = 0x02;
const RESOLVE_NO_SYMLINKS: u64 = 0x04;
const RESOLVE_BENEATH: u64 = 0x08;

#[repr(C)]
struct OpenHow {
    flags: u64,
    mode: u64,
    resolve: u64,
}

fn openat2(dir: RawFd, path: &CString, flags: i32, resolve: u64) -> io::Result<OwnedFd> {
    let how = OpenHow {
        flags: (flags | libc::O_CLOEXEC) as u64,
        mode: 0,
        resolve,
    };
    for _ in 0..16 {
        // SAFETY: `path` and `how` are valid for the call; the size matches the struct passed.
        let fd = unsafe {
            libc::syscall(
                libc::SYS_openat2,
                dir,
                path.as_ptr(),
                &how,
                std::mem::size_of::<OpenHow>(),
            )
        };
        if fd >= 0 {
            // SAFETY: a successful openat2 returns a fresh descriptor that we now own.
            return Ok(unsafe { OwnedFd::from_raw_fd(fd as RawFd) });
        }
        let e = io::Error::last_os_error();
        if !matches!(e.raw_os_error(), Some(libc::EINTR) | Some(libc::EAGAIN)) {
            return Err(e);
        }
    }
    Err(io::Error::from_raw_os_error(libc::EAGAIN))
}

fn cvt(r: libc::c_int) -> io::Result<()> {
    if r == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn euid() -> u32 {
    // SAFETY: geteuid has no preconditions.
    unsafe { libc::geteuid() }
}

/// `fstatat(dir, name, AT_SYMLINK_NOFOLLOW)`: `None` when the name does not exist.
fn lstat_at(dir: RawFd, name: &CString) -> io::Result<Option<libc::stat>> {
    let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: valid descriptor, NUL-terminated name and a buffer of the right type.
    let r = unsafe {
        libc::fstatat(
            dir,
            name.as_ptr(),
            st.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    if r == 0 {
        // SAFETY: fstatat filled the buffer.
        return Ok(Some(unsafe { st.assume_init() }));
    }
    let e = io::Error::last_os_error();
    if e.raw_os_error() == Some(libc::ENOENT) {
        Ok(None)
    } else {
        Err(e)
    }
}

/// Creates `name` exclusively (never through a link) with mode 0600, writes `bytes`, fsyncs.
fn create_exclusive(dir: RawFd, name: &CString, bytes: &[u8]) -> io::Result<()> {
    // SAFETY: valid descriptor and NUL-terminated name; O_CREAT|O_EXCL never follows.
    let fd = unsafe {
        libc::openat(
            dir,
            name.as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            0o600 as libc::c_uint,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: fresh descriptor we own.
    let mut file = File::from(unsafe { OwnedFd::from_raw_fd(fd) });
    let written = (|| {
        // The umask can only remove bits; make the mode exact.
        // SAFETY: a descriptor we own.
        cvt(unsafe { libc::fchmod(file.as_raw_fd(), 0o600) })?;
        file.write_all(bytes)?;
        file.sync_all()
    })();
    if written.is_err() {
        unlink(dir, name);
    }
    written
}

fn unlink(dir: RawFd, name: &CString) {
    // SAFETY: valid descriptor and NUL-terminated name. Best effort: the name is ours.
    unsafe { libc::unlinkat(dir, name.as_ptr(), 0) };
}

fn rename(dir: RawFd, from: &CString, to: &CString) -> io::Result<()> {
    // SAFETY: valid descriptor and NUL-terminated names; renameat replaces the entry, never
    // following a link at the destination.
    cvt(unsafe { libc::renameat(dir, from.as_ptr(), dir, to.as_ptr()) })
}

fn temp_name(base: &CString) -> CString {
    let mut name = b".".to_vec();
    name.extend_from_slice(base.as_bytes());
    name.extend_from_slice(format!("{TEMP_MARK}{}", uuid::Uuid::new_v4().simple()).as_bytes());
    CString::new(name).expect("no NUL in a file name and a uuid")
}

// ---- strict JSON ------------------------------------------------------------------------------

/// Walks a JSON document refusing duplicate object keys and numbers that are not integers.
struct Strict;

impl<'de> Deserialize<'de> for Strict {
    fn deserialize<D: de::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(StrictVisitor)
    }
}

struct StrictVisitor;

impl<'de> Visitor<'de> for StrictVisitor {
    type Value = Strict;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("JSON")
    }
    fn visit_bool<E>(self, _: bool) -> Result<Strict, E> {
        Ok(Strict)
    }
    fn visit_i64<E>(self, _: i64) -> Result<Strict, E> {
        Ok(Strict)
    }
    fn visit_u64<E>(self, _: u64) -> Result<Strict, E> {
        Ok(Strict)
    }
    fn visit_f64<E: de::Error>(self, _: f64) -> Result<Strict, E> {
        Err(E::custom("fraction"))
    }
    fn visit_str<E>(self, _: &str) -> Result<Strict, E> {
        Ok(Strict)
    }
    fn visit_unit<E>(self) -> Result<Strict, E> {
        Ok(Strict)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Strict, A::Error> {
        while seq.next_element::<Strict>()?.is_some() {}
        Ok(Strict)
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Strict, A::Error> {
        let mut seen = HashSet::new();
        while let Some(key) = map.next_key::<String>()? {
            if !seen.insert(key) {
                return Err(de::Error::custom("duplicate key"));
            }
            map.next_value::<Strict>()?;
        }
        Ok(Strict)
    }
}

/// .NET configuration keys are case-insensitive and slskd's YAML names drop `_`: these spellings
/// all mean the same option.
fn fold(key: &str) -> String {
    key.chars()
        .filter(|c| !matches!(c, '_' | '-'))
        .flat_map(char::to_lowercase)
        .collect()
}

/// The value under exactly `canonical`, refusing any other spelling of the same option.
fn entry<'a>(obj: &'a Map<String, Value>, canonical: &str) -> Result<Option<&'a Value>, FileError> {
    let want = fold(canonical);
    if obj.keys().any(|k| k != canonical && fold(k) == want) {
        return Err(FileError::Format);
    }
    Ok(obj.get(canonical))
}

/// Absent, `false` or the string "false" (any case): what the .NET binder reads as false.
fn is_false(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) | Some(Value::Bool(false)) => true,
        Some(Value::String(s)) => s.eq_ignore_ascii_case("false"),
        _ => false,
    }
}

fn usable_username(v: &Value) -> Option<String> {
    v.as_str()
        .filter(|s| Username::parse(s).is_ok())
        .map(str::to_owned)
}

// ---- the file ---------------------------------------------------------------------------------

impl ManagedFile {
    /// Pins the folder of `path` (absolute, no symlink anywhere, owned by this user, not writable
    /// by group or others). The file itself is checked by [`ManagedFile::read`].
    pub fn open(path: &Path) -> Result<ManagedFile, FileError> {
        let (Some(parent), Some(Component::Normal(leaf))) =
            (path.parent(), path.components().next_back())
        else {
            return Err(FileError::Path);
        };
        if !path.is_absolute() {
            return Err(FileError::Path);
        }
        let parent = CString::new(parent.as_os_str().as_bytes()).map_err(|_| FileError::Path)?;
        let name = CString::new(leaf.as_bytes()).map_err(|_| FileError::Path)?;
        let mut backup = name.as_bytes().to_vec();
        backup.extend_from_slice(BACKUP_SUFFIX.as_bytes());
        let backup = CString::new(backup).map_err(|_| FileError::Path)?;
        let dir = openat2(
            libc::AT_FDCWD,
            &parent,
            libc::O_RDONLY | libc::O_DIRECTORY,
            RESOLVE_NO_SYMLINKS | RESOLVE_NO_MAGICLINKS,
        )?;
        let meta = File::from(dir.try_clone()?).metadata()?;
        if meta.uid() != euid() || meta.mode() & 0o022 != 0 {
            return Err(FileError::Unsafe);
        }
        Ok(ManagedFile { dir, name, backup })
    }

    fn open_file(&self) -> Result<File, FileError> {
        let fd = openat2(
            self.dir.as_raw_fd(),
            &self.name,
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY,
            RESOLVE_BENEATH | RESOLVE_NO_SYMLINKS | RESOLVE_NO_MAGICLINKS,
        )?;
        Ok(File::from(fd))
    }

    /// Reads and identifies the file under the safety rules, then parses it.
    pub fn read(&self) -> Result<Loaded, FileError> {
        let (identity, bytes) = self.snapshot()?;
        let strict = serde_json::from_slice::<Strict>(&bytes);
        let doc = match (strict, serde_json::from_slice::<Value>(&bytes)) {
            (Ok(Strict), Ok(Value::Object(doc))) => doc,
            _ => return Err(FileError::Format),
        };
        Ok(Loaded {
            identity,
            doc,
            bytes,
        })
    }

    fn snapshot(&self) -> Result<(Identity, Vec<u8>), FileError> {
        let mut file = self.open_file()?;
        let meta = file.metadata()?;
        if !meta.file_type().is_file()
            || meta.uid() != euid()
            || meta.mode() & 0o7077 != 0
            || meta.nlink() != 1
            || meta.len() > MAX_FILE
        {
            return Err(FileError::Unsafe);
        }
        let mut bytes = Vec::new();
        (&mut file).take(MAX_FILE + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_FILE {
            return Err(FileError::Unsafe);
        }
        let identity = Identity {
            dev: meta.dev(),
            ino: meta.ino(),
            size: meta.len(),
            mtime: (meta.mtime(), meta.mtime_nsec()),
            sha256: Sha256::digest(&bytes).into(),
        };
        Ok((identity, bytes))
    }

    /// Writes the rolling backup of `loaded` and the synced replacement under a temporary name.
    pub fn prepare(&self, loaded: &Loaded, content: Vec<u8>) -> Result<Prepared<'_>, FileError> {
        let dir = self.dir.as_raw_fd();
        // Our own earlier backup (a lone 0600 regular file of this user) may be replaced;
        // anything else under that name is left alone.
        if let Some(st) = lstat_at(dir, &self.backup)? {
            let ours = st.st_mode & libc::S_IFMT == libc::S_IFREG
                && st.st_uid == euid()
                && st.st_mode & 0o7777 == 0o600
                && st.st_nlink == 1;
            if !ours {
                return Err(FileError::ForeignBackup);
            }
        }
        let backup_temp = temp_name(&self.backup);
        create_exclusive(dir, &backup_temp, &loaded.bytes)?;
        if let Err(e) = rename(dir, &backup_temp, &self.backup) {
            unlink(dir, &backup_temp);
            return Err(e.into());
        }
        let temp = temp_name(&self.name);
        create_exclusive(dir, &temp, &content)?;
        Ok(Prepared {
            file: self,
            expect: loaded.identity,
            temp,
            live: true,
        })
    }
}

impl Prepared<'_> {
    /// Re-reads the file and, only when it is still exactly what was read, renames the
    /// replacement over it and fsyncs the folder.
    pub fn publish(mut self) -> Result<Published, FileError> {
        let current = self.file.snapshot().map(|(identity, _)| identity);
        if !matches!(current, Ok(identity) if identity == self.expect) {
            return Err(FileError::Conflict);
        }
        let dir = self.file.dir.as_raw_fd();
        rename(dir, &self.temp, &self.file.name)?;
        // Committed: nothing below undoes it.
        self.live = false;
        // SAFETY: the descriptor stays owned by `self.file`; fsync does not take it.
        let durable = cvt(unsafe { libc::fsync(dir) }).is_ok();
        Ok(Published { durable })
    }
}

impl Drop for Prepared<'_> {
    fn drop(&mut self) {
        if self.live {
            unlink(self.file.dir.as_raw_fd(), &self.temp);
        }
    }
}

impl Loaded {
    fn soulseek(&self) -> Result<Option<&Map<String, Value>>, FileError> {
        match entry(&self.doc, "soulseek")? {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Object(s)) => Ok(Some(s)),
            Some(_) => Err(FileError::Format),
        }
    }

    /// The account as the file states it (blank when the file is not in the expected form).
    pub fn account(&self) -> Account {
        let section = self.soulseek().ok().flatten();
        let field = |k: &str| section.and_then(|s| entry(s, k).ok().flatten());
        Account {
            username: field("username").and_then(usable_username),
            has_password: field("password")
                .and_then(Value::as_str)
                .is_some_and(|p| !p.is_empty()),
        }
    }

    /// Refuses a file whose own settings make an edit unsafe: `debug` (slskd logs changed option
    /// values, the password included), a disabled config watch, or `flags.no_connect` not
    /// explicitly `true` (slskd would log in with the new account by itself at its next start;
    /// a missing flag means false). Only the JSON literal `true` counts.
    pub fn safety(&self) -> Result<(), FileError> {
        if !is_false(entry(&self.doc, "debug")?) {
            return Err(FileError::DebugOn);
        }
        let flags = match entry(&self.doc, "flags")? {
            None | Some(Value::Null) => return Err(FileError::AutoConnect),
            Some(Value::Object(flags)) => flags,
            Some(_) => return Err(FileError::Format),
        };
        let watch_off = !is_false(entry(flags, "no_config_watch")?);
        let no_connect = entry(flags, "no_connect")?;
        if watch_off {
            return Err(FileError::ConfigWatchOff);
        }
        if no_connect != Some(&Value::Bool(true)) {
            return Err(FileError::AutoConnect);
        }
        Ok(())
    }

    /// Whether `key` is one of the file's own API keys (`web.authentication.api_key` or any
    /// `web.authentication.api_keys.*.key`): the stored key then belongs to this instance.
    pub fn holds_api_key(&self, key: &str) -> bool {
        if key.is_empty() {
            return false;
        }
        let auth = entry(&self.doc, "web")
            .ok()
            .flatten()
            .and_then(Value::as_object)
            .and_then(|w| entry(w, "authentication").ok().flatten())
            .and_then(Value::as_object);
        let Some(auth) = auth else {
            return false;
        };
        let primary = entry(auth, "api_key")
            .ok()
            .flatten()
            .and_then(Value::as_str)
            == Some(key);
        let listed = entry(auth, "api_keys")
            .ok()
            .flatten()
            .and_then(Value::as_object)
            .is_some_and(|keys| {
                keys.values().any(|k| {
                    k.as_object()
                        .and_then(|k| entry(k, "key").ok().flatten())
                        .and_then(Value::as_str)
                        == Some(key)
                })
            });
        primary || listed
    }

    /// The file's bytes with the new account, or `None` when nothing would change.
    pub fn patch(
        &self,
        username: &Username,
        password: &PasswordChange,
    ) -> Result<Option<Vec<u8>>, FileError> {
        let section = self.soulseek()?;
        let mut account = Map::new();
        if let Some(section) = section {
            for k in ["username", "password"] {
                match entry(section, k)? {
                    None | Some(Value::Null) | Some(Value::String(_)) => {}
                    Some(_) => return Err(FileError::Format),
                }
            }
            account = section.clone();
        }
        let current = self.account();
        let password = match password {
            PasswordChange::Set(p) => p.0.clone(),
            PasswordChange::Keep => {
                if !current.has_password || current.username.as_deref() != Some(username.as_str()) {
                    return Err(FileError::PasswordRequired);
                }
                account
                    .get("password")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned()
            }
        };
        account.insert("username".into(), Value::String(username.0.clone()));
        account.insert("password".into(), Value::String(password));
        let mut doc = self.doc.clone();
        doc.insert("soulseek".into(), Value::Object(account));
        if doc == self.doc {
            return Ok(None);
        }
        let mut bytes = serde_json::to_vec_pretty(&doc).map_err(|_| FileError::Format)?;
        bytes.push(b'\n');
        Ok(Some(bytes))
    }
}

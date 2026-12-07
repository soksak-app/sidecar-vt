//! The private files of the service on macOS and Linux: folders of mode 0700 and files of mode 0600 that only the user of
//! the process opens, the advisory lock of the service folder (`flock`), and the stamp of a file by its inode.

use std::fs::{File, OpenOptions};
use std::io::Result;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::io::AsRawFd;
use std::path::Path;

/// Creates the folder at `path` and its missing parents with mode 0700. An existing folder keeps its mode.
pub fn create_private_directories(path: &Path) -> Result<()> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
}

/// Creates the folder at `path` with mode 0700; its parent must exist. An existing folder is an `AlreadyExists` error.
pub fn create_private_directory(path: &Path) -> Result<()> {
    std::fs::DirBuilder::new().mode(0o700).create(path)
}

/// Sets the mode of the existing folder at `path` to 0700, so only the user of the process opens it.
pub fn make_private_directory(path: &Path) -> Result<()> {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
}

/// Why the folder of `metadata` is not private: it belongs to another user, or a group or other users can open it.
pub fn private_directory_fault(_path: &Path, metadata: &std::fs::Metadata) -> Option<String> {
    if metadata.uid() != unsafe { libc::getuid() } {
        return Some("has another owner".to_string());
    }
    if metadata.permissions().mode() & 0o077 != 0 {
        return Some("is accessible to other users".to_string());
    }
    None
}

/// Opens the file at `path` to append, close-on-exec, and creates it with mode 0600 when it does not exist.
pub fn open_private_append(path: &Path) -> Result<File> {
    OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .custom_flags(libc::O_CLOEXEC)
        .open(path)
}

/// Creates the new file at `path` with mode 0600 and opens it to write. An existing file is an `AlreadyExists` error.
pub fn create_private_file(path: &Path) -> Result<File> {
    OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(path)
}

/// Who may use a private file of the user of the process: read and write it, or also run it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// Mode 0600.
    Private,
    /// Mode 0700.
    Executable,
}

impl Access {
    /// The permission bits of the access.
    fn mode(self) -> u32 {
        match self {
            Access::Private => 0o600,
            Access::Executable => 0o700,
        }
    }
}

/// True when the permission bits of the file at `_path`, which `metadata` describes, are those of `access`.
pub fn has_access(_path: &Path, metadata: &std::fs::Metadata, access: Access) -> bool {
    metadata.permissions().mode() & 0o777 == access.mode()
}

/// A new temporary file with the mode of `access` in the folder `folder`, which a caller persists under its name.
pub fn private_temporary_file_in(folder: &Path, access: Access) -> Result<tempfile::NamedTempFile> {
    tempfile::Builder::new()
        .permissions(std::fs::Permissions::from_mode(access.mode()))
        .tempfile_in(folder)
}

/// Moves the file at `from` to `to` and replaces a file at `to` in one step: `rename` of POSIX, after which the name `to`
/// names the moved file and a reader that holds the replaced file open keeps reading the replaced content.
pub fn replace(from: &Path, to: &Path) -> Result<()> {
    std::fs::rename(from, to)
}

/// Opens the lock file at `path` to read and write, and creates it with mode 0600 when it does not exist.
pub fn open_private_lock(path: &Path) -> Result<File> {
    OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .mode(0o600)
        .open(path)
}

/// Takes the exclusive lock of `file` without waiting (`flock` with `LOCK_EX | LOCK_NB`). A lock that another open file
/// holds answers false; the lock ends with the close of the file or with `unlock`.
pub fn try_lock(file: &File) -> Result<bool> {
    match nix::fcntl::flock(
        file.as_raw_fd(),
        nix::fcntl::FlockArg::LockExclusiveNonblock,
    ) {
        Ok(()) => Ok(true),
        Err(error)
            if error == nix::errno::Errno::EAGAIN || error == nix::errno::Errno::EWOULDBLOCK =>
        {
            Ok(false)
        }
        Err(error) => Err(error.into()),
    }
}

/// Releases the lock that `try_lock` took on `file`.
pub fn unlock(file: &File) -> Result<()> {
    nix::fcntl::flock(file.as_raw_fd(), nix::fcntl::FlockArg::Unlock).map_err(Into::into)
}

/// The identity of a file as last seen: its inode, its length and the time of its last change in seconds and nanoseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    inode: u64,
    length: u64,
    modified: (i64, i64),
}

/// The stamp of the regular file at `path`, read without following a symbolic link. A path that is no file or cannot be
/// described has none.
pub fn stamp(path: &Path) -> Option<Stamp> {
    // silent: a file that cannot be described is absent, which the caller reports as removed when it was known.
    let metadata = std::fs::symlink_metadata(path).ok()?;
    metadata.is_file().then(|| Stamp {
        inode: metadata.ino(),
        length: metadata.len(),
        modified: (metadata.mtime(), metadata.mtime_nsec()),
    })
}

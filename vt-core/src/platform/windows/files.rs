//! The private files of the service on Windows: folders and files whose protected access list (DACL) allows the user of
//! the process alone, which is the Windows form of the modes 0700 and 0600 of `platform/unix/files.rs`; the lock of the
//! service folder (`LockFileEx`), and the stamp of a file by its volume and file index. The calls mirror
//! `platform/windows/private_files.rs` of the host of core.

use std::ffi::c_void;
use std::fs::File;
use std::io::{ErrorKind, Result};
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::path::Path;

use super::security::{
    User, access_list, attributes_of, free_local, io_error, sid_text, wide, with_descriptor,
};
use windows::Win32::Foundation::{ERROR_LOCK_VIOLATION, GENERIC_READ, GENERIC_WRITE, HANDLE};
use windows::Win32::Security::Authorization::{GetSecurityInfo, SE_FILE_OBJECT};
use windows::Win32::Security::{
    ACCESS_ALLOWED_ACE, DACL_SECURITY_INFORMATION, EqualSid, GetAce, GetSecurityDescriptorOwner,
    OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES,
    SetKernelObjectSecurity,
};
use windows::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, CREATE_NEW, CreateDirectoryW, CreateFileW, DELETE,
    FILE_ATTRIBUTE_NORMAL, FILE_CREATION_DISPOSITION, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_FLAGS_AND_ATTRIBUTES, FILE_GENERIC_WRITE,
    FILE_READ_ATTRIBUTES, FILE_RENAME_INFO, FILE_SHARE_DELETE, FILE_SHARE_MODE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, FILE_WRITE_DATA, FileRenameInfoEx, GetFileInformationByHandle,
    LOCKFILE_EXCLUSIVE_LOCK, LOCKFILE_FAIL_IMMEDIATELY, LockFileEx, OPEN_ALWAYS, OPEN_EXISTING,
    READ_CONTROL, SYNCHRONIZE, SetFileInformationByHandle, UnlockFileEx, WRITE_DAC, WRITE_OWNER,
};
use windows::Win32::System::IO::OVERLAPPED;
use windows::Win32::System::SystemServices::{ACCESS_ALLOWED_ACE_TYPE, ACCESS_DENIED_ACE_TYPE};
use windows::core::{BOOL, PCWSTR};

/// The security descriptor of a private folder in SDDL: the owner, a protected list (P), and one entry that allows all file
/// access (FA) and passes to the files (OI) and folders (CI) that are created in the folder, so a file that another call
/// creates there is private as well.
fn private_directory_access(user: &str) -> String {
    format!("O:{user}D:P(A;OICI;FA;;;{user})")
}

/// The security descriptor of a private file in SDDL.
fn private_file_access(user: &str) -> String {
    format!("O:{user}D:P(A;;FA;;;{user})")
}

/// Runs body with the security attributes of a new private folder or file of the user of the process.
fn with_private_attributes<T>(
    directory: bool,
    body: impl FnOnce(&SECURITY_ATTRIBUTES) -> T,
) -> Result<T> {
    let user = User::current()
        .and_then(|user| user.text())
        .map_err(std::io::Error::other)?;
    let sddl = if directory {
        private_directory_access(&user)
    } else {
        private_file_access(&user)
    };
    with_descriptor(&sddl, |descriptor| Ok(attributes_of(descriptor, body)))
        .map_err(std::io::Error::other)
}

/// Creates the folder path with attributes.
fn create_directory(path: &Path, attributes: &SECURITY_ATTRIBUTES) -> Result<()> {
    let name = wide(path);
    // SAFETY: name is a NUL-terminated path, and attributes holds a valid descriptor during the call.
    unsafe { CreateDirectoryW(PCWSTR(name.as_ptr()), Some(attributes)) }.map_err(io_error)
}

/// Creates the missing folders of path with attributes, the first missing one first. An existing folder is not changed.
fn create_directories(path: &Path, attributes: &SECURITY_ATTRIBUTES) -> Result<()> {
    match std::fs::metadata(path) {
        Ok(metadata) if metadata.is_dir() => return Ok(()),
        Ok(_) => {
            return Err(std::io::Error::new(
                ErrorKind::AlreadyExists,
                format!("{} is not a folder", path.display()),
            ));
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        create_directories(parent, attributes)?;
    }
    match create_directory(path, attributes) {
        // A folder that another process created after the check above is the folder that was asked for.
        Err(_) if path.is_dir() => Ok(()),
        result => result,
    }
}

/// Creates the folder at `path` and its missing parents with the private access list. An existing folder keeps its access.
pub fn create_private_directories(path: &Path) -> Result<()> {
    with_private_attributes(true, |attributes| create_directories(path, attributes))?
}

/// Creates the folder at `path` with the private access list; its parent must exist. An existing folder is an
/// `AlreadyExists` error.
pub fn create_private_directory(path: &Path) -> Result<()> {
    with_private_attributes(true, |attributes| create_directory(path, attributes))?
}

/// Replaces the access list of the existing folder at `path` with the private access list, as chmod 0700 replaces the mode
/// of the folder alone. The files and folders created in it afterwards inherit the private entry.
///
/// The list is written to the folder through a handle of this module, which shares read, write and delete, with
/// SetKernelObjectSecurity, which sets the descriptor of that one object (S331). SetNamedSecurityInfoW and SetSecurityInfo
/// also pass the inheritable entries to the existing files of the folder and open each of them for it with a share mode
/// that the caller cannot choose, which refuses a replace of such a file by a running service at that moment, as the
/// `endpoint.json` of the service folder. The service needs no such pass: the files that it creates in these folders
/// (`endpoint.json`, `service.lock`, the event files) carry the private list of their own creation, and a file created after
/// this call inherits the private entry. The protection of the list comes from the control of the descriptor, `P` of its
/// SDDL, which the system takes with the list, so the folder inherits no entry of its parent.
///
/// A private folder is owned by the user of the process, as the folder that a Unix process creates is owned by its user
/// and chmod 0700 leaves that owner. The owner of a new object on Windows is the default owner of the token of its creator,
/// which for an elevated administrator is the group of the administrators (BUILTIN\Administrators) and not the user, so
/// the call also makes the user the owner of a folder that another holds (S332-6). The user of the token may always be
/// set as an owner.
pub fn make_private_directory(path: &Path) -> Result<()> {
    let user = User::current().map_err(std::io::Error::other)?;
    let text = user.text().map_err(std::io::Error::other)?;
    // The owner is written only when another holds it: the owner of an object may always write its access list, but
    // WRITE_OWNER needs an entry of the list that allows it, so a folder of the user is opened with WRITE_DAC alone.
    let (access, information) = if owned_by(path, user.sid())? {
        (WRITE_DAC.0, DACL_SECURITY_INFORMATION)
    } else {
        (
            WRITE_DAC.0 | WRITE_OWNER.0,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
        )
    };
    // FILE_FLAG_BACKUP_SEMANTICS opens a folder.
    let folder = open_file(
        path,
        access,
        OPEN_EXISTING,
        FILE_FLAG_BACKUP_SEMANTICS,
        None,
    )?;
    with_descriptor(&private_directory_access(&text), |descriptor| {
        // SAFETY: the handle of folder is open with the access that information needs, and descriptor is valid during the
        // call.
        unsafe { SetKernelObjectSecurity(HANDLE(folder.as_raw_handle()), information, descriptor) }
            .map_err(|error| io_error(error).to_string())
    })
    .map_err(std::io::Error::other)
}

/// Whether the owner of the object at path is user, read through a handle of this module that shares read, write and
/// delete.
fn owned_by(path: &Path, user: PSID) -> Result<bool> {
    // FILE_FLAG_BACKUP_SEMANTICS opens a folder as well as a file.
    let object = open_file(
        path,
        READ_CONTROL.0,
        OPEN_EXISTING,
        FILE_FLAG_BACKUP_SEMANTICS,
        None,
    )?;
    let mut owner = PSID::default();
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: the handle of object is open with READ_CONTROL; owner points into descriptor, which the call allocates and
    // LocalFree releases after the last read of owner.
    unsafe {
        GetSecurityInfo(
            HANDLE(object.as_raw_handle()),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            Some(&mut owner),
            None,
            None,
            None,
            Some(&mut descriptor),
        )
    }
    // silent: ok turns the status of GetSecurityInfo into the Result returned on the next line.
    .ok()
    .map_err(io_error)?;
    // EqualSid answers FALSE for two different SIDs, which the crate gives as an error.
    // SAFETY: both SIDs are valid for the call.
    let owned = !owner.is_invalid() && unsafe { EqualSid(owner, user) }.is_ok();
    free_local(descriptor.0).map_err(std::io::Error::other)?;
    Ok(owned)
}

/// Why the object at path is not private, read from its owner and its access list: it belongs to another user, or an
/// entry of its list allows another user. An entry that denies access takes nothing from the check.
///
/// The descriptor is read through a handle of this module, which shares read, write and delete (S331). GetNamedSecurityInfoW
/// opens the object itself with a share mode that its caller cannot choose and that does not share delete (the open of
/// `get_security_file` of Wine shares read and write only), and a replace of the file while such an open is held fails with
/// ERROR_ACCESS_DENIED: the install of the shell integration checks the access of a file that the install of another session
/// replaces at the same moment, and that check was the one open of the install whose share mode this module did not set.
fn access_fault(path: &Path) -> std::result::Result<Option<String>, String> {
    // FILE_FLAG_BACKUP_SEMANTICS opens a folder as well as a file.
    let object = open_file(
        path,
        READ_CONTROL.0,
        OPEN_EXISTING,
        FILE_FLAG_BACKUP_SEMANTICS,
        None,
    )
    .map_err(|error| format!("read the access list: {error}"))?;
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: the handle of object is open with READ_CONTROL, and the call stores an allocation in descriptor.
    unsafe {
        GetSecurityInfo(
            HANDLE(object.as_raw_handle()),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            None,
            None,
            None,
            None,
            Some(&mut descriptor),
        )
    }
    // silent: ok turns the status of GetSecurityInfo into the Result reported on the next line.
    .ok()
    .map_err(|error| format!("read the access list: {}", io_error(error)))?;
    let fault = User::current().and_then(|user| descriptor_fault(descriptor, user.sid()));
    free_local(descriptor.0)?;
    fault
}

/// Why descriptor is not the descriptor of a private object of user.
fn descriptor_fault(
    descriptor: PSECURITY_DESCRIPTOR,
    user: PSID,
) -> std::result::Result<Option<String>, String> {
    let mut owner = PSID::default();
    let mut defaulted = BOOL::default();
    // SAFETY: descriptor is a valid descriptor, and the call stores a pointer into it.
    unsafe { GetSecurityDescriptorOwner(descriptor, &mut owner, &mut defaulted) }
        .map_err(|error| format!("read the owner: {error}"))?;
    // EqualSid answers FALSE for two different SIDs, which the crate gives as an error.
    // SAFETY: both SIDs are valid for the call.
    if owner.is_invalid() || unsafe { EqualSid(owner, user) }.is_err() {
        return Ok(Some("has another owner".to_string()));
    }
    let dacl = access_list(descriptor)
        .map_err(|error| format!("read the access list: {error}"))?
        .ok_or("read the access list: the descriptor has none")?;
    // A NULL list allows every access to everyone.
    if dacl.is_null() {
        return Ok(Some("is accessible to other users".to_string()));
    }
    // SAFETY: dacl points to a valid list inside descriptor.
    let count = unsafe { (*dacl).AceCount };
    for index in 0..u32::from(count) {
        let mut entry = std::ptr::null_mut::<c_void>();
        // SAFETY: index is below the entry count of the list, and the call stores a pointer into it.
        unsafe { GetAce(dacl, index, &mut entry) }
            .map_err(|error| format!("read access entry {index}: {error}"))?;
        let entry = entry.cast::<ACCESS_ALLOWED_ACE>();
        // SAFETY: every entry starts with its header.
        let kind = u32::from(unsafe { (*entry).Header.AceType });
        match kind {
            ACCESS_DENIED_ACE_TYPE => {}
            ACCESS_ALLOWED_ACE_TYPE => {
                // SAFETY: an allowing entry holds its SID from SidStart on.
                let sid = PSID(unsafe { std::ptr::addr_of_mut!((*entry).SidStart) }.cast());
                // SAFETY: both SIDs are valid for the call.
                if unsafe { EqualSid(sid, user) }.is_err() {
                    return Ok(Some(format!(
                        "is accessible to other users ({})",
                        sid_text(sid)?
                    )));
                }
            }
            other => {
                return Ok(Some(format!(
                    "has an access entry of type {other}, which this check does not read"
                )));
            }
        }
    }
    Ok(None)
}

/// Why the folder at `path` is not private: it belongs to another user, or its access list allows another user. A folder
/// whose access list cannot be read is not private, and the reason names the failed read.
pub fn private_directory_fault(path: &Path, _metadata: &std::fs::Metadata) -> Option<String> {
    access_fault(path)
        // default: a folder whose access list cannot be read is not private, and the failed read is the reason.
        .unwrap_or_else(Some)
}

/// Who may use a private file of the user of the process: read and write it, or also run it. Windows decides from the
/// name of a file whether it runs, so both are the private access list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Private,
    Executable,
}

/// True when the file at `path` has the private access list of `access`. A file whose access list cannot be read is
/// written again by the caller.
pub fn has_access(path: &Path, _metadata: &std::fs::Metadata, _access: Access) -> bool {
    matches!(access_fault(path), Ok(None))
}

/// The share mode of a private file: other opens read, write and remove it while it is open, as Unix allows them. The
/// access list decides who opens the file.
fn private_share() -> FILE_SHARE_MODE {
    FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE
}

/// Opens path with access, disposition and flags through CreateFileW. Windows applies attributes only to a file that the
/// call creates, so an existing file keeps its access list.
fn open_file(
    path: &Path,
    access: u32,
    disposition: FILE_CREATION_DISPOSITION,
    flags: FILE_FLAGS_AND_ATTRIBUTES,
    attributes: Option<&SECURITY_ATTRIBUTES>,
) -> Result<File> {
    let name = wide(path);
    // SAFETY: name is a NUL-terminated path, and attributes holds a valid descriptor during the call.
    let handle = unsafe {
        CreateFileW(
            PCWSTR(name.as_ptr()),
            access,
            private_share(),
            attributes.map(|attributes| attributes as *const SECURITY_ATTRIBUTES),
            disposition,
            flags,
            None,
        )
    }
    .map_err(io_error)?;
    // SAFETY: handle is the open handle that CreateFileW returned, and the file owns it from here.
    Ok(unsafe { File::from_raw_handle(handle.0) })
}

/// Opens path with access and disposition and gives a file that the call creates the private access list.
fn open_private(path: &Path, access: u32, disposition: FILE_CREATION_DISPOSITION) -> Result<File> {
    with_private_attributes(false, |attributes| {
        open_file(
            path,
            access,
            disposition,
            FILE_ATTRIBUTE_NORMAL,
            Some(attributes),
        )
    })?
}

/// Opens the file at `path` to append, and creates it with the private access list when it does not exist. The access has
/// no FILE_WRITE_DATA, so each write goes to the end of the file. Windows does not pass the handle to a child process.
pub fn open_private_append(path: &Path) -> Result<File> {
    open_private(path, FILE_GENERIC_WRITE.0 & !FILE_WRITE_DATA.0, OPEN_ALWAYS)
}

/// Creates the new file at `path` with the private access list and opens it to write. An existing file is an
/// `AlreadyExists` error.
pub fn create_private_file(path: &Path) -> Result<File> {
    open_private(path, GENERIC_WRITE.0, CREATE_NEW)
}

/// A new temporary file with the private access list in the folder `folder`, which a caller persists under its name.
pub fn private_temporary_file_in(
    folder: &Path,
    _access: Access,
) -> Result<tempfile::NamedTempFile> {
    // The path is made before the file, so a file that the open created is removed with the path when a later step fails.
    let path = tempfile::TempPath::try_from_path(
        folder.join(format!(".tmp{}", uuid::Uuid::new_v4().simple())),
    )?;
    let file = open_private(&path, GENERIC_READ.0 | GENERIC_WRITE.0, CREATE_NEW)?;
    Ok(tempfile::NamedTempFile::from_parts(file, path))
}

/// The flags of FILE_RENAME_INFO for the class FileRenameInfoEx (Windows 10 1709 and later).
const FILE_RENAME_FLAG_REPLACE_IF_EXISTS: u32 = 0x1;
const FILE_RENAME_FLAG_POSIX_SEMANTICS: u32 = 0x2;

/// Moves the file at `from` to `to` and replaces a file at `to` with POSIX semantics, as `rename` of Unix does: the name
/// `to` names the moved file at once, even while another open holds the replaced file with FILE_SHARE_DELETE, as every open
/// of this module and of std does, and that open keeps reading the replaced content. MoveFileExW, which the persist of
/// tempfile calls, fails with ERROR_ACCESS_DENIED while any handle to the replaced file is open, and std::fs::rename falls
/// back to it on a file system without these semantics. This call does not fall back: a file system that refuses POSIX
/// semantics, such as FAT, fails the replace with its error, so a replace that a reader can break is not hidden. The same
/// call replaces the files of sidecar-files on Windows.
pub fn replace(from: &Path, to: &Path) -> Result<()> {
    let target = std::path::absolute(to)?;
    let name = wide(&target);
    // The source is opened for deletion, which a rename needs, and shares everything, so the open stops no reader of it. A
    // symbolic link is moved itself, as std::fs::rename moves it.
    let source = open_file(
        from,
        DELETE.0 | SYNCHRONIZE.0,
        OPEN_EXISTING,
        FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS,
        None,
    )?;
    let header = std::mem::offset_of!(FILE_RENAME_INFO, FileName);
    // The name keeps its NUL, which FileNameLength does not count.
    let size = header + name.len() * size_of::<u16>();
    // The buffer of u64 aligns the structure, whose RootDirectory is a pointer.
    let mut buffer = vec![0u64; size.div_ceil(size_of::<u64>())];
    let info = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    // SAFETY: the buffer holds the header and the name, is aligned to 8 bytes and is zeroed, so the fields written here are
    // inside it and RootDirectory stays null.
    unsafe {
        (*info).Anonymous.Flags =
            FILE_RENAME_FLAG_REPLACE_IF_EXISTS | FILE_RENAME_FLAG_POSIX_SEMANTICS;
        (*info).FileNameLength = ((name.len() - 1) * size_of::<u16>()) as u32;
        std::ptr::copy_nonoverlapping(
            name.as_ptr(),
            (&raw mut (*info).FileName).cast::<u16>(),
            name.len(),
        );
    }
    // SAFETY: the handle of source is open with DELETE, and the buffer of size bytes holds a FILE_RENAME_INFO with its name.
    unsafe {
        SetFileInformationByHandle(
            HANDLE(source.as_raw_handle()),
            FileRenameInfoEx,
            buffer.as_ptr().cast(),
            size as u32,
        )
    }
    .map_err(io_error)
}

/// Opens the lock file at `path` to read and write, and creates it with the private access list when it does not exist.
pub fn open_private_lock(path: &Path) -> Result<File> {
    open_private(path, GENERIC_READ.0 | GENERIC_WRITE.0, OPEN_ALWAYS)
}

/// The offset of the one byte that `try_lock` locks, the largest offset below the end of the signed 64-bit range. A lock
/// of LockFileEx refuses the reads and writes of other opens in its range, while flock of Unix refuses nothing, so the lock
/// covers a byte after the end of any content and other opens still read the content of a held lock file. The hosts of
/// core lock the same byte.
const LOCK_OFFSET: u64 = (1 << 63) - 2;

/// The OVERLAPPED structure that names the byte at LOCK_OFFSET.
fn lock_range() -> OVERLAPPED {
    let mut overlapped = OVERLAPPED::default();
    overlapped.Anonymous.Anonymous.Offset = LOCK_OFFSET as u32;
    overlapped.Anonymous.Anonymous.OffsetHigh = (LOCK_OFFSET >> 32) as u32;
    overlapped
}

/// Takes the exclusive lock of `file` without waiting (`LockFileEx` with `LOCKFILE_FAIL_IMMEDIATELY` on the byte at
/// LOCK_OFFSET). A lock that another open file holds answers false; the lock ends with the close of the file or with
/// `unlock`.
pub fn try_lock(file: &File) -> Result<bool> {
    let mut overlapped = lock_range();
    // SAFETY: the handle of file is open, and overlapped lives until the call returns, which it does at once.
    match unsafe {
        LockFileEx(
            HANDLE(file.as_raw_handle()),
            LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY,
            None,
            1,
            0,
            &mut overlapped,
        )
    } {
        Ok(()) => Ok(true),
        Err(error) if error.code() == ERROR_LOCK_VIOLATION.to_hresult() => Ok(false),
        Err(error) => Err(io_error(error)),
    }
}

/// Releases the lock that `try_lock` took on `file`.
pub fn unlock(file: &File) -> Result<()> {
    let mut overlapped = lock_range();
    // SAFETY: the handle of file is open, and overlapped lives until the call returns.
    unsafe { UnlockFileEx(HANDLE(file.as_raw_handle()), None, 1, 0, &mut overlapped) }
        .map_err(io_error)
}

/// The identity of a file as last seen: its volume and file index, its length and the time of its last write in units of
/// 100 ns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    volume: u32,
    index: u64,
    length: u64,
    modified: u64,
}

/// The stamp of the regular file at `path`, read without following a symbolic link. A path that is no file or cannot be
/// described has none.
pub fn stamp(path: &Path) -> Option<Stamp> {
    // silent: a file that cannot be described is absent, which the caller reports as removed when it was known.
    let metadata = std::fs::symlink_metadata(path).ok()?;
    if !metadata.is_file() {
        return None;
    }
    let file = open_file(
        path,
        FILE_READ_ATTRIBUTES.0,
        OPEN_EXISTING,
        FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS,
        None,
    )
    // silent: a file that was removed after the check above is absent, as for the check.
    .ok()?;
    let mut information = BY_HANDLE_FILE_INFORMATION::default();
    // silent: a file whose information cannot be read is absent, as for the check above.
    // SAFETY: the handle of file is open, and the call writes information.
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut information) }.ok()?;
    let join = |high: u32, low: u32| (u64::from(high) << 32) | u64::from(low);
    Some(Stamp {
        volume: information.dwVolumeSerialNumber,
        index: join(information.nFileIndexHigh, information.nFileIndexLow),
        length: join(information.nFileSizeHigh, information.nFileSizeLow),
        modified: join(
            information.ftLastWriteTime.dwHighDateTime,
            information.ftLastWriteTime.dwLowDateTime,
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn a_private_folder_and_its_files_allow_the_user_alone() {
        let root = tempfile::tempdir().expect("a temporary folder");
        let folder = root.path().join("a").join("b");
        create_private_directories(&folder).expect("the private folders are created");
        let metadata = std::fs::metadata(&folder).expect("the folder exists");
        assert_eq!(private_directory_fault(&folder, &metadata), None);
        let file = folder.join("endpoint.json");
        create_private_file(&file)
            .and_then(|mut file| file.write_all(b"{}"))
            .expect("the private file is written");
        let metadata = std::fs::metadata(&file).expect("the file exists");
        assert!(has_access(&file, &metadata, Access::Private));
        assert_eq!(
            create_private_file(&file)
                .map(|_| ())
                .map_err(|error| error.kind()),
            Err(ErrorKind::AlreadyExists)
        );
    }

    #[test]
    fn a_folder_that_inherits_its_access_is_not_private_until_it_is_made_private() {
        let root = tempfile::tempdir().expect("a temporary folder");
        let folder = root.path().join("shared");
        std::fs::create_dir(&folder).expect("the folder is created");
        let metadata = std::fs::metadata(&folder).expect("the folder exists");
        assert!(
            private_directory_fault(&folder, &metadata).is_some(),
            "a folder with the inherited access list of the temporary folder is private"
        );
        make_private_directory(&folder).expect("the folder is made private");
        assert_eq!(private_directory_fault(&folder, &metadata), None);
    }

    #[test]
    fn a_held_lock_refuses_a_second_open_until_it_is_released() {
        let root = tempfile::tempdir().expect("a temporary folder");
        let path = root.path().join("service.lock");
        let first = open_private_lock(&path).expect("the lock file opens");
        let second = open_private_lock(&path).expect("the lock file opens again");
        assert!(try_lock(&first).expect("the first lock"));
        assert!(!try_lock(&second).expect("the second lock"));
        unlock(&first).expect("the lock is released");
        assert!(try_lock(&second).expect("the lock after the release"));
    }

    #[test]
    fn a_temporary_file_is_private_and_persists_under_its_name() {
        let root = tempfile::tempdir().expect("a temporary folder");
        let mut staged =
            private_temporary_file_in(root.path(), Access::Executable).expect("a temporary file");
        staged
            .write_all(b"echo")
            .expect("the temporary file is written");
        let path = root.path().join("open.cmd");
        staged.persist(&path).expect("the temporary file persists");
        let metadata = std::fs::metadata(&path).expect("the file exists");
        assert!(has_access(&path, &metadata, Access::Executable));
        assert_eq!(std::fs::read(&path).expect("the file reads"), b"echo");
    }

    // A reader that holds the file open does not stop its replace, and keeps reading the replaced content (S331).
    #[test]
    fn a_replace_over_a_file_that_a_reader_holds_succeeds() {
        use std::io::Read;
        let root = tempfile::tempdir().expect("a temporary folder");
        let path = root.path().join(".zshenv");
        std::fs::write(&path, b"old").expect("the file is written");
        let mut reader = File::open(&path).expect("a reader opens the file");
        let staged = root.path().join("staged");
        std::fs::write(&staged, b"new").expect("the staged file is written");
        replace(&staged, &path).expect("the replace succeeds while the reader holds the file");
        assert_eq!(std::fs::read(&path).expect("the file reads"), b"new");
        assert!(!staged.exists(), "the staged name is gone");
        let mut held = Vec::new();
        reader.read_to_end(&mut held).expect("the reader reads");
        assert_eq!(held, b"old");
    }

    #[test]
    fn the_stamp_changes_with_a_write_and_a_replacement() {
        let root = tempfile::tempdir().expect("a temporary folder");
        let path = root.path().join("message");
        std::fs::write(&path, b"one").expect("the file is written");
        let first = stamp(&path).expect("the stamp of the file");
        assert_eq!(stamp(&path), Some(first));
        std::fs::write(root.path().join("other"), b"two!").expect("the other file is written");
        std::fs::rename(root.path().join("other"), &path).expect("the file is replaced");
        assert_ne!(stamp(&path), Some(first));
        assert_eq!(stamp(&root.path().join("missing")), None);
        assert_eq!(stamp(root.path()), None);
    }
}

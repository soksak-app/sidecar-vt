//! The user of the process and the security descriptors that limit an object to that user on Windows. The Unix modes 0700
//! and 0600 of the other systems are a protected access list (DACL) here: the list takes no entry from its parent, and its
//! one entry allows the user of the process all access. The functions mirror `platform/windows/private_files.rs` of the host
//! of core, because sidecar-vt does not depend on a crate of core. That module of core is the source of truth: until the copy
//! is removed (the item S329 of docs/features.md), a change to one is made to the other.

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows::Win32::Foundation::{
    CloseHandle, ERROR_INSUFFICIENT_BUFFER, HANDLE, HLOCAL, LocalFree,
};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{
    ACL, GetSecurityDescriptorDacl, GetTokenInformation, PSECURITY_DESCRIPTOR, PSID,
    SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::core::{BOOL, PCWSTR, PWSTR};

/// The I/O error of a failed Win32 call. The crate carries the Win32 code inside an HRESULT, and std reads the error kind
/// only from the Win32 code.
pub(crate) fn io_error(error: windows::core::Error) -> std::io::Error {
    let code = error.code().0 as u32;
    if code & 0xFFFF_0000 == 0x8007_0000 {
        std::io::Error::from_raw_os_error((code & 0xFFFF) as i32)
    } else {
        std::io::Error::other(error)
    }
}

/// The path as a NUL-terminated wide string.
pub(crate) fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// Frees memory that the system allocated with LocalAlloc for a conversion or a query.
pub(crate) fn free_local(memory: *mut c_void) -> Result<(), String> {
    // SAFETY: memory is the allocation that the system returned, and nothing reads it after this call.
    let left = unsafe { LocalFree(Some(HLOCAL(memory))) };
    if left.0.is_null() {
        Ok(())
    } else {
        Err(format!("LocalFree: {}", std::io::Error::last_os_error()))
    }
}

/// The text of a SID, such as `S-1-5-21-…`.
pub(crate) fn sid_text(sid: PSID) -> Result<String, String> {
    let mut text = PWSTR::null();
    // SAFETY: sid is a valid SID, and the call stores an allocation in text.
    unsafe { ConvertSidToStringSidW(sid, &mut text) }.map_err(|error| format!("SID: {error}"))?;
    // SAFETY: text is the NUL-terminated string that the call allocated.
    let value = unsafe { text.to_string() }.map_err(|error| format!("SID: {error}"));
    free_local(text.0.cast())?;
    value
}

/// The user of the process token: the TOKEN_USER structure in a buffer that the SID it points to is part of.
pub(crate) struct User(Vec<u64>);

impl User {
    /// The user of this process.
    pub(crate) fn current() -> Result<User, String> {
        let mut token = HANDLE::default();
        // SAFETY: the pseudo handle of the current process needs no close, and the call stores the token in token.
        unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }
            .map_err(|error| format!("current user: {error}"))?;
        let user = Self::read(token);
        // SAFETY: token is the handle that OpenProcessToken opened, and nothing uses it after this call.
        let closed =
            unsafe { CloseHandle(token) }.map_err(|error| format!("current user: {error}"));
        let user = user?;
        closed?;
        Ok(user)
    }

    fn read(token: HANDLE) -> Result<User, String> {
        let mut size = 0u32;
        // SAFETY: a query without a buffer stores the size that the information needs.
        match unsafe { GetTokenInformation(token, TokenUser, None, 0, &mut size) } {
            Err(error) if error.code() == ERROR_INSUFFICIENT_BUFFER.to_hresult() => {}
            Err(error) => return Err(format!("current user: {error}")),
            Ok(()) => return Err("current user: the token user has no size".to_string()),
        }
        let mut buffer = vec![0u64; (size as usize).div_ceil(size_of::<u64>())];
        // SAFETY: buffer holds size bytes, aligned for TOKEN_USER.
        unsafe {
            GetTokenInformation(
                token,
                TokenUser,
                Some(buffer.as_mut_ptr().cast()),
                size,
                &mut size,
            )
        }
        .map_err(|error| format!("current user: {error}"))?;
        Ok(User(buffer))
    }

    /// The SID of the user, which points into the buffer of self.
    pub(crate) fn sid(&self) -> PSID {
        // SAFETY: the buffer holds the TOKEN_USER structure that GetTokenInformation wrote.
        unsafe { (*self.0.as_ptr().cast::<TOKEN_USER>()).User.Sid }
    }

    /// The SID of the user as text.
    pub(crate) fn text(&self) -> Result<String, String> {
        sid_text(self.sid())
    }
}

/// Runs body with the security descriptor that sddl states, and frees the descriptor after it.
pub(crate) fn with_descriptor<T>(
    sddl: &str,
    body: impl FnOnce(PSECURITY_DESCRIPTOR) -> Result<T, String>,
) -> Result<T, String> {
    let text: Vec<u16> = sddl.encode_utf16().chain(std::iter::once(0)).collect();
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: text is a NUL-terminated string, and the call stores an allocation in descriptor.
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(text.as_ptr()),
            SDDL_REVISION_1,
            &mut descriptor,
            None,
        )
    }
    .map_err(|error| format!("private access list: {error}"))?;
    let result = body(descriptor);
    free_local(descriptor.0)?;
    result
}

/// Runs body with the security attributes of descriptor, whose handles are not inherited.
pub(crate) fn attributes_of<T>(
    descriptor: PSECURITY_DESCRIPTOR,
    body: impl FnOnce(&SECURITY_ATTRIBUTES) -> T,
) -> T {
    body(&SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: BOOL::from(false),
    })
}

/// The access list of descriptor. It is null for a NULL list, which allows every access to everyone.
pub(crate) fn access_list(
    descriptor: PSECURITY_DESCRIPTOR,
) -> windows::core::Result<Option<*mut ACL>> {
    let (mut present, mut defaulted) = (BOOL::default(), BOOL::default());
    let mut dacl = std::ptr::null_mut();
    // SAFETY: descriptor is a valid descriptor, and the call stores a pointer into it.
    unsafe { GetSecurityDescriptorDacl(descriptor, &mut present, &mut dacl, &mut defaulted) }?;
    Ok(present.as_bool().then_some(dacl))
}

#[cfg(test)]
mod tests {
    use super::User;

    #[test]
    fn the_user_of_the_process_has_a_sid() {
        let text = User::current()
            .and_then(|user| user.text())
            .expect("the user of the process must have a SID");
        assert!(text.starts_with("S-1-"), "the SID is {text}");
    }
}

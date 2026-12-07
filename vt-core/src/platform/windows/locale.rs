//! Reads the language and region codes of the locale of the user, and checks whether Windows knows a locale name.

use windows::Win32::Foundation::LPARAM;
use windows::Win32::Globalization::{
    EnumSystemLocalesEx, GetUserDefaultLocaleName, LOCALE_SUPPLEMENTAL, LOCALE_WINDOWS,
};
use windows::core::{BOOL, PCWSTR};

/// The value of `LC_CTYPE` that selects the UTF-8 character type without a region, which the programs of the C library of
/// a terminal on Windows, such as those of Git for Windows, read.
pub const UTF8_CTYPE: &str = "C.UTF-8";

/// The longest locale name with its NUL (LOCALE_NAME_MAX_LENGTH).
const LOCALE_NAME_MAX_LENGTH: usize = 85;

/// Language code (`ko`) and region code (`KR`) of the locale of the user (`GetUserDefaultLocaleName`, such as `ko-KR`). A
/// name without the form `<language>-<region>` gives no codes; a failed read is an error.
pub fn codes() -> Result<(Option<String>, Option<String>), String> {
    let mut name = [0u16; LOCALE_NAME_MAX_LENGTH];
    // SAFETY: the buffer holds LOCALE_NAME_MAX_LENGTH characters, and the call writes the name with its NUL.
    let length = unsafe { GetUserDefaultLocaleName(&mut name) };
    if length == 0 {
        return Err(format!(
            "read the locale of the user: {}",
            std::io::Error::last_os_error()
        ));
    }
    let name = String::from_utf16(&name[..length as usize - 1])
        .map_err(|error| format!("read the locale of the user: {error}"))?;
    Ok(name_codes(&name))
}

/// The codes of a locale name of Windows: `<language>[-<script>]-<region>`, such as `ko-KR` or `sr-Latn-RS`.
fn name_codes(name: &str) -> (Option<String>, Option<String>) {
    let parts: Vec<&str> = name.split('-').collect();
    match parts.as_slice() {
        [language, .., region]
            if parts.len() >= 2
                && !language.is_empty()
                && region.len() == 2
                && region.chars().all(|c| c.is_ascii_uppercase()) =>
        {
            (Some(language.to_string()), Some(region.to_string()))
        }
        _ => (None, None),
    }
}

/// Adds each locale name that `EnumSystemLocalesEx` reports to the list that `names` points to, and asks for the next.
unsafe extern "system" fn add_locale(name: PCWSTR, _flags: u32, names: LPARAM) -> BOOL {
    // SAFETY: names is the address of the list that `system_locales` passes, which lives during the enumeration.
    let names = unsafe { &mut *(names.0 as *mut Vec<String>) };
    // SAFETY: the system passes a NUL-terminated name.
    if let Ok(name) = unsafe { name.to_string() } {
        names.push(name.to_lowercase());
    }
    true.into()
}

/// The names of the locales that Windows has data for, the locales of Windows and the supplemental ones, in lower case.
fn system_locales() -> windows::core::Result<Vec<String>> {
    let mut names: Vec<String> = Vec::new();
    // SAFETY: the callback receives the address of names, which lives until the call returns.
    unsafe {
        EnumSystemLocalesEx(
            Some(add_locale),
            LOCALE_WINDOWS | LOCALE_SUPPLEMENTAL,
            LPARAM((&raw mut names) as isize),
            None,
        )
    }?;
    Ok(names)
}

/// True when Windows has the locale of `name`, the `<language>_<region>.UTF-8` of the rules of the terminal locale: its
/// `<language>-<region>` is a locale that `EnumSystemLocalesEx` lists. `IsValidLocaleName` is not used, because
/// Windows 10 and later accept every well-formed name as a locale of their own without data.
pub fn installed(name: &str) -> bool {
    let base = name
        .split(['.', '@'])
        .next()
        // default: split yields at least one item, the whole name when it has no separator.
        .unwrap_or(name);
    let windows_name = base.replace('_', "-").to_lowercase();
    system_locales()
        .map(|names| names.contains(&windows_name))
        // default: a locale that the system cannot list is not installed, so the session takes the UTF-8 character type
        // alone, as for a missing locale of the C library.
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::{codes, installed, name_codes};

    #[test]
    fn the_codes_come_from_the_language_and_the_region_of_the_name() {
        assert_eq!(
            name_codes("ko-KR"),
            (Some("ko".to_string()), Some("KR".to_string()))
        );
        assert_eq!(
            name_codes("sr-Latn-RS"),
            (Some("sr".to_string()), Some("RS".to_string()))
        );
        assert_eq!(name_codes("en"), (None, None));
        assert_eq!(name_codes(""), (None, None));
    }

    #[test]
    fn the_locale_of_the_user_is_read_and_known() {
        let (language, region) = codes().expect("the locale of the user");
        if let (Some(language), Some(region)) = (language, region) {
            assert!(installed(&format!("{language}_{region}.UTF-8")));
        }
        assert!(installed("en_US.UTF-8"));
        assert!(!installed("xx_QQ.UTF-8"));
    }
}

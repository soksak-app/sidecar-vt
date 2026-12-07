//! Reads the language and region codes of the locale of the user, and checks whether Windows knows a locale name.

use windows::Win32::Globalization::{GetUserDefaultLocaleName, IsValidLocaleName};
use windows::core::PCWSTR;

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

/// True when Windows knows the locale of `name`, the `<language>_<region>.UTF-8` of the rules of the terminal locale: its
/// `<language>-<region>` is a valid locale name. Windows has every locale, so no locale is missing as on the C library.
pub fn installed(name: &str) -> bool {
    let base = name
        .split(['.', '@'])
        .next()
        // default: split yields at least one item, the whole name when it has no separator.
        .unwrap_or(name);
    let windows_name: Vec<u16> = base
        .replace('_', "-")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: windows_name is a NUL-terminated string.
    unsafe { IsValidLocaleName(PCWSTR(windows_name.as_ptr())) }.as_bool()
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

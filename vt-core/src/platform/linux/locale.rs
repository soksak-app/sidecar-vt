//! Reads the language and region codes of the locale of the system, and checks whether the C library recognizes a
//! locale name.

use std::ffi::CString;

/// The value of `LC_CTYPE` that selects the UTF-8 character type without a region: the GNU C library defines the
/// locale `C.UTF-8` and has no locale named `UTF-8`.
pub const UTF8_CTYPE: &str = "C.UTF-8";

/// The file of the locale of the system that systemd-localed writes (locale.conf(5)); Debian links /etc/default/locale
/// to it.
const LOCALE_CONF: &str = "/etc/locale.conf";

/// Language code (`ko`) and region code (`KR`) of `LANG` in the locale of the system. A file without `LANG`, a value
/// without the form `<language>_<region>`, and a missing file give no codes; a file that cannot be read is an error.
pub fn codes() -> Result<(Option<String>, Option<String>), String> {
    let text = match std::fs::read_to_string(LOCALE_CONF) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok((None, None)),
        Err(error) => return Err(format!("read {LOCALE_CONF}: {error}")),
    };
    Ok(lang_codes(&text))
}

/// The codes of the last `LANG` assignment of a locale.conf text.
fn lang_codes(text: &str) -> (Option<String>, Option<String>) {
    let Some(value) = text
        .lines()
        .rev()
        .find_map(|line| line.trim().strip_prefix("LANG="))
    else {
        return (None, None);
    };
    let value = value
        .trim()
        .trim_matches(|quote| quote == '"' || quote == '\'');
    // The name of a locale is <language>_<region>[.<charset>][@<modifier>].
    let name = value
        .split(['.', '@'])
        .next()
        // default: split yields at least one item, the whole value when it has no separator.
        .unwrap_or(value);
    match name.split_once('_') {
        Some((language, region)) if !language.is_empty() && !region.is_empty() => {
            (Some(language.to_string()), Some(region.to_string()))
        }
        _ => (None, None),
    }
}

/// True when the C library can create the LC_CTYPE for `name`. `newlocale` does not change the process locale.
pub fn installed(name: &str) -> bool {
    let Ok(name) = CString::new(name) else {
        return false;
    };
    let locale =
        unsafe { libc::newlocale(libc::LC_CTYPE_MASK, name.as_ptr(), std::ptr::null_mut()) };
    if locale.is_null() {
        return false;
    }
    unsafe { libc::freelocale(locale) };
    true
}

#[cfg(test)]
mod tests {
    use super::lang_codes;

    #[test]
    fn the_codes_come_from_the_last_lang_of_the_file() {
        assert_eq!(
            lang_codes("# generated\nLANG=en_US.UTF-8\nLC_TIME=C\nLANG=\"ko_KR.UTF-8@x\"\n"),
            (Some("ko".to_string()), Some("KR".to_string()))
        );
    }

    #[test]
    fn a_lang_without_a_region_gives_no_codes() {
        assert_eq!(lang_codes("LANG=C.UTF-8\n"), (None, None));
        assert_eq!(lang_codes("LC_ALL=C\n"), (None, None));
    }
}

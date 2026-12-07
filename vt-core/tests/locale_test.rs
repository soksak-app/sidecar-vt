// Terminal locale rule (core docs/spec/terminal-runtime.md): when the service environment has none
// of LANG, LC_ALL, and LC_CTYPE, PTY children run in a UTF-8 locale. Only one test in this binary
// changes the process environment, and the other tests do not read the process environment.

#[path = "support/events_test.rs"]
mod events_test;

use std::ffi::OsStr;

#[cfg(unix)]
use soksak_sidecar_vt_core::DaemonEvent;
use soksak_sidecar_vt_core::locale::{ShellLocale, shell_locale};
#[cfg(unix)]
use soksak_sidecar_vt_core::platform::locale::UTF8_CTYPE;
use soksak_sidecar_vt_core::platform::locale::installed;
#[cfg(unix)]
use soksak_sidecar_vt_core::pty::PtyService;
#[cfg(unix)]
use tokio::time::{Duration, timeout};

// Unix only: the child is zsh and reads the locale with the locale program, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_shell_without_locale_variables_runs_in_a_utf8_locale() {
    let service = PtyService::new(events_test::TestEvents::new().handle()).with_environment(
        ["LANG", "LC_ALL", "LC_CTYPE"]
            .map(|name| (name.to_string(), None))
            .to_vec(),
    );
    let (events, mut received) = soksak_sidecar_vt_core::pty::output_channel();
    service
        .open(
            "/bin/zsh",
            &[
                "-f".into(),
                "-c".into(),
                "word=한; print -r -- \"charmap=$(locale charmap) length=${#word}\"".into(),
            ],
            None,
            80,
            24,
            events,
        )
        .expect("the PTY session must open");
    let mut output = Vec::new();
    let finished = timeout(Duration::from_secs(5), async {
        while let Some(event) = received.recv().await {
            match event {
                DaemonEvent::Output { data, .. } => output.extend_from_slice(&data),
                DaemonEvent::InputHeld { .. } => panic!("no input was queued"),
                DaemonEvent::Replay { .. } => panic!("a PTY session sends no replay"),
                DaemonEvent::Program { .. } => panic!("a PTY session sends no program status"),
                DaemonEvent::Exit { .. } => break,
                DaemonEvent::Error { error, .. } => panic!("the PTY session failed: {error}"),
            }
        }
    })
    .await;
    let text = String::from_utf8_lossy(&output);
    assert!(
        finished.is_ok(),
        "the shell did not exit within 5 s; output so far: {text:?}"
    );
    assert!(
        text.contains("charmap=UTF-8 length=1"),
        "the shell must run in a UTF-8 locale and count one character; output: {text:?}"
    );
}

fn environment<'a>(values: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<&'a OsStr> {
    move |name| {
        values
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| OsStr::new(*value))
    }
}

#[test]
fn a_non_empty_locale_variable_is_kept() {
    for name in ["LANG", "LC_ALL", "LC_CTYPE"] {
        let values = [(name, "C")];
        assert_eq!(
            shell_locale(environment(&values), Some("ko"), Some("KR"), |_| true),
            ShellLocale::Kept,
            "{name}"
        );
    }
}

#[test]
fn empty_locale_variables_set_the_installed_regional_locale() {
    let values = [("LANG", ""), ("LC_ALL", ""), ("LC_CTYPE", "")];
    assert_eq!(
        shell_locale(environment(&values), Some("ko"), Some("KR"), |name| name
            == "ko_KR.UTF-8"),
        ShellLocale::Lang("ko_KR.UTF-8".into())
    );
    assert_eq!(
        shell_locale(environment(&[]), Some("zh"), Some("CN"), |name| name
            == "zh_CN.UTF-8"),
        ShellLocale::Lang("zh_CN.UTF-8".into())
    );
}

#[test]
fn a_regional_locale_that_is_not_installed_sets_lc_ctype() {
    assert_eq!(
        shell_locale(environment(&[]), Some("en"), Some("KR"), |_| false),
        ShellLocale::CtypeUtf8 {
            name: "en_KR.UTF-8".into()
        }
    );
}

#[test]
fn a_macos_locale_without_a_language_or_region_sets_lc_ctype() {
    assert_eq!(
        shell_locale(environment(&[]), Some("en"), None, |_| true),
        ShellLocale::CtypeUtf8 {
            name: "en_.UTF-8".into()
        }
    );
    assert_eq!(
        shell_locale(environment(&[]), None, None, |_| true),
        ShellLocale::CtypeUtf8 {
            name: "_.UTF-8".into()
        }
    );
}

#[cfg(unix)]
#[test]
fn the_c_library_knows_installed_locales_only() {
    assert!(installed(UTF8_CTYPE));
    assert!(installed("en_US.UTF-8"));
    assert!(!installed("xx_XX.UTF-8"));
    assert!(!installed("en_US.UTF-8\0"));
}

// Windows knows a locale when EnumSystemLocalesEx lists its <language>-<region>; C.UTF-8 is the character type of the C
// library, which Windows does not list, and the name is not passed to a C library there (S331).
#[cfg(windows)]
#[test]
fn the_system_knows_installed_locales_only() {
    assert!(installed("en_US.UTF-8"));
    assert!(!installed("xx_XX.UTF-8"));
}

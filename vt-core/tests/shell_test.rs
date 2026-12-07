// The shell that a terminal session opens: the setting value login is the login shell of the
// account, and the shell starts as a login shell. The sessions of these tests run sh, zsh and bash, which Windows does not
// have, so they run on Unix; the choice of the shell and of the start directory has a form of each platform (S331).
#[path = "support/events_test.rs"]
mod events_test;

#[cfg(unix)]
use std::fs::OpenOptions;
#[cfg(unix)]
use std::sync::{Mutex, OnceLock};

#[cfg(unix)]
use soksak_sidecar_vt_core::DaemonEvent;
#[cfg(unix)]
use soksak_sidecar_vt_core::pty::{PtyService, ShellOwner};
use soksak_sidecar_vt_core::pty::{resolve_directory, resolve_shell};
#[cfg(unix)]
use tokio::time::{Duration, timeout};

// Runs one at a time with the other PTY checks of the same workspace.
#[cfg(unix)]
fn native_pty_test_lock() -> std::fs::File {
    static LOCAL: OnceLock<Mutex<()>> = OnceLock::new();
    let _local = LOCAL.get_or_init(|| Mutex::new(())).lock().unwrap();
    let path = std::env::temp_dir().join("soksak-vt-core-pty-tests.lock");
    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(path)
        .expect("open native PTY test lock");
    file.lock().expect("lock native PTY tests");
    file
}

#[cfg(unix)]
#[test]
fn login_resolves_to_the_account_login_shell() {
    use std::ffi::CStr;
    let entry = unsafe { libc::getpwuid(libc::getuid()) };
    assert!(
        !entry.is_null(),
        "the test account has no user database entry"
    );
    let expected = unsafe { CStr::from_ptr((*entry).pw_shell) }
        .to_str()
        .unwrap()
        .to_string();
    assert_eq!(resolve_shell("login").unwrap(), expected);
}

// Windows keeps no shell in the account: the login shell is the command interpreter that ComSpec names (S331).
#[cfg(windows)]
#[test]
fn login_resolves_to_the_command_interpreter() {
    let expected = std::env::var("ComSpec").expect("ComSpec names the command interpreter");
    assert_eq!(resolve_shell("login").unwrap(), expected);
}

#[cfg(unix)]
#[test]
fn an_explicit_shell_must_be_an_executable_absolute_path() {
    assert_eq!(resolve_shell("/bin/sh").unwrap(), "/bin/sh");
    for invalid in ["", "sh", "bin/sh", "/nonexistent/shell", "/etc/hosts"] {
        let error = resolve_shell(invalid).unwrap_err();
        assert!(
            error.contains("terminal shell"),
            "{invalid:?} was not rejected with a terminal shell error: {error}"
        );
    }
}

// On Windows a shell runs when its extension is one of PATHEXT, so a file of another extension is not a shell (S331).
#[cfg(windows)]
#[test]
fn an_explicit_shell_must_be_an_executable_absolute_path() {
    let interpreter = std::env::var("ComSpec").expect("ComSpec names the command interpreter");
    assert_eq!(resolve_shell(&interpreter).unwrap(), interpreter);
    let text = tempfile::Builder::new()
        .suffix(".txt")
        .tempfile()
        .expect("create a text file");
    let text = text.path().to_str().unwrap().to_string();
    for invalid in [
        "",
        "cmd.exe",
        r"System32\cmd.exe",
        r"C:\nonexistent\shell.exe",
        text.as_str(),
    ] {
        let error = resolve_shell(invalid).unwrap_err();
        assert!(
            error.contains("terminal shell"),
            "{invalid:?} was not rejected with a terminal shell error: {error}"
        );
    }
}

// Unix only: the session runs sh, zsh or bash, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_session_shell_starts_as_a_login_shell() {
    let _lock = native_pty_test_lock();
    let service = PtyService::new(events_test::TestEvents::new().handle());
    let (tx, mut rx) = soksak_sidecar_vt_core::pty::output_channel();
    let session = service
        .open_shell(
            ShellOwner {
                env: &[],
                owner: "",
                surface: "",
            },
            "/bin/sh",
            None,
            80,
            24,
            tx,
        )
        .expect("open a login shell session");
    service
        .write(
            &session,
            soksak_sidecar_vt_core::pty::WriteOrigin::Person,
            &b"printf 'ARGV0=%s\\n' \"$0\"\n"[..],
        )
        .expect("write to the shell");
    let mut output = String::new();
    let found = timeout(Duration::from_secs(10), async {
        while let Some(event) = rx.recv().await {
            if let DaemonEvent::Output { data, .. } = event {
                output.push_str(&String::from_utf8_lossy(&data));
                if output.contains("ARGV0=-sh\r\n") {
                    return true;
                }
            }
        }
        false
    })
    .await
    .unwrap_or(false);
    let _ = service.close(&session);
    assert!(found, "the shell did not report argv0 -sh: {output:?}");
}

/// Collects output until it satisfies the predicate. If it is not satisfied in time, returns false
/// with the output collected so far.
#[cfg(unix)]
async fn collect_until(
    rx: &mut tokio::sync::mpsc::Receiver<DaemonEvent>,
    output: &mut String,
    predicate: impl Fn(&str) -> bool,
) -> bool {
    if predicate(output) {
        return true;
    }
    timeout(Duration::from_secs(10), async {
        while let Some(event) = rx.recv().await {
            if let DaemonEvent::Output { data, .. } = event {
                output.push_str(&String::from_utf8_lossy(&data));
                if predicate(output) {
                    return true;
                }
            }
        }
        false
    })
    .await
    .unwrap_or(false)
}

/// Checks whether the needles appear in the output in this order.
#[cfg(unix)]
fn in_order(output: &str, needles: &[&str]) -> bool {
    let mut rest = output;
    for needle in needles {
        match rest.find(needle) {
            Some(index) => rest = &rest[index + needle.len()..],
            None => return false,
        }
    }
    true
}

#[cfg(unix)]
fn startup_directory(name: &str, files: &[(&str, &str)]) -> std::path::PathBuf {
    let directory = std::env::temp_dir().join(format!("{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).unwrap();
    for (file, content) in files {
        std::fs::write(directory.join(file), content).unwrap();
    }
    directory
}

// Unix only: the session runs sh, zsh or bash, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_zsh_session_reads_the_user_startup_files_and_reports_prompt_and_command_marks() {
    let _lock = native_pty_test_lock();
    let home = startup_directory(
        "soksak-zsh-integration-test",
        &[
            (".zshenv", "export ZSHENV_READ=1\n"),
            (".zprofile", "ZPROFILE_READ=1\n"),
            (".zshrc", "ZSHRC_READ=1\nPS1='T> '\n"),
            (".zlogin", "ZLOGIN_READ=1\n"),
        ],
    );
    // This check sets ZDOTDIR in the session environment.
    let service =
        PtyService::new(events_test::TestEvents::new().handle()).with_environment(vec![(
            "ZDOTDIR".to_string(),
            Some(home.clone().into_os_string()),
        )]);
    let (tx, mut rx) = soksak_sidecar_vt_core::pty::output_channel();
    let opened = service.open_shell(
        ShellOwner {
            env: &[],
            owner: "",
            surface: "",
        },
        "/bin/zsh",
        None,
        80,
        24,
        tx,
    );
    let session = opened.expect("open a zsh session");
    let mut output = String::new();
    let prompted =
        collect_until(&mut rx, &mut output, |text| text.contains("\x1b]133;A\x07")).await;
    assert!(prompted, "zsh did not report a prompt start: {output:?}");
    output.clear();
    service
        .write(
            &session,
            soksak_sidecar_vt_core::pty::WriteOrigin::Person,
            &b"print -r -- \"STATE=$ZDOTDIR|$ZSHENV_READ$ZPROFILE_READ$ZSHRC_READ$ZLOGIN_READ|${SOKSAK_ZSH_ZDOTDIR-unset}\"\n"[..]
        )
        .unwrap();
    let state = format!("STATE={}|1111|unset\r\n", home.display());
    let expected = [
        "\x1b]133;C\x07",
        state.as_str(),
        "\x1b]133;D;0\x07",
        "\x1b]133;A\x07",
    ];
    let reported = collect_until(&mut rx, &mut output, |text| in_order(text, &expected)).await;
    assert!(
        reported,
        "zsh did not report {expected:?} in order: {output:?}"
    );
    output.clear();
    service
        .write(
            &session,
            soksak_sidecar_vt_core::pty::WriteOrigin::Person,
            &b"false\n"[..],
        )
        .unwrap();
    let failed = collect_until(&mut rx, &mut output, |text| {
        in_order(
            text,
            &["\x1b]133;C\x07", "\x1b]133;D;1\x07", "\x1b]133;A\x07"],
        )
    })
    .await;
    let _ = service.close(&session);
    let _ = std::fs::remove_dir_all(&home);
    assert!(
        failed,
        "zsh did not report the failed command status: {output:?}"
    );
}

// Unix only: the session runs sh, zsh or bash, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_bash_session_stays_a_login_shell_keeps_the_user_prompt_command_and_reports_marks() {
    let _lock = native_pty_test_lock();
    // Appends the user's PROMPT_COMMAND, as macOS recommends.
    let home = startup_directory(
        "soksak-bash-integration-test",
        &[(
            ".bash_profile",
            "export PROFILE_READ=1\nuser_hook() { USER_HOOK_RAN=1; }\nPROMPT_COMMAND=\"${PROMPT_COMMAND:+$PROMPT_COMMAND; }user_hook\"\nPS1='T> '\n",
        )],
    );
    let service =
        PtyService::new(events_test::TestEvents::new().handle()).with_environment(vec![(
            "HOME".to_string(),
            Some(home.clone().into_os_string()),
        )]);
    let (tx, mut rx) = soksak_sidecar_vt_core::pty::output_channel();
    let opened = service.open_shell(
        ShellOwner {
            env: &[],
            owner: "",
            surface: "",
        },
        "/bin/bash",
        None,
        80,
        24,
        tx,
    );
    let session = opened.expect("open a bash session");
    let mut output = String::new();
    let prompted = collect_until(&mut rx, &mut output, |text| {
        text.contains("\x1b]133;A;redraw=last\x07")
    })
    .await;
    assert!(prompted, "bash did not report a prompt start: {output:?}");
    // The user PROMPT_COMMAND entry at the first prompt is not a command.
    assert!(
        !output.contains("\x1b]133;C\x07"),
        "the first prompt reported a command start: {output:?}"
    );
    output.clear();
    service
        .write(
            &session,
            soksak_sidecar_vt_core::pty::WriteOrigin::Person,
            &b"printf 'STATE=%s|%s|%s|%s\\n' \"$0\" \"$PROFILE_READ$USER_HOOK_RAN\" \"${SOKSAK_BASH_INTEGRATION-unset}\" \"$(env | grep -c '^PROMPT_COMMAND=')\"\n"[..]
        )
        .unwrap();
    let expected = [
        "\x1b]133;C\x07",
        "STATE=-bash|11|unset|0\r\n",
        "\x1b]133;D;0\x07",
        "\x1b]133;A;redraw=last\x07",
    ];
    let reported = collect_until(&mut rx, &mut output, |text| in_order(text, &expected)).await;
    assert!(
        reported,
        "bash did not report {expected:?} in order: {output:?}"
    );
    output.clear();
    service
        .write(
            &session,
            soksak_sidecar_vt_core::pty::WriteOrigin::Person,
            &b"false\n"[..],
        )
        .unwrap();
    let failed = collect_until(&mut rx, &mut output, |text| {
        in_order(
            text,
            &[
                "\x1b]133;C\x07",
                "\x1b]133;D;1\x07",
                "\x1b]133;A;redraw=last\x07",
            ],
        )
    })
    .await;
    assert!(
        failed,
        "bash did not report the failed command status: {output:?}"
    );
    output.clear();
    // The trap does not change the last argument ($_) of the previous command.
    service
        .write(
            &session,
            soksak_sidecar_vt_core::pty::WriteOrigin::Person,
            &b"true last-argument\n"[..],
        )
        .unwrap();
    service
        .write(
            &session,
            soksak_sidecar_vt_core::pty::WriteOrigin::Person,
            &b"printf 'LAST=%s\\n' \"$_\"\n"[..],
        )
        .unwrap();
    let kept = collect_until(&mut rx, &mut output, |text| {
        in_order(
            text,
            &["LAST=last-argument\r\n", "\x1b]133;A;redraw=last\x07"],
        )
    })
    .await;
    assert!(kept, "the trap changed $_: {output:?}");
    output.clear();
    // An empty input line is not a command.
    service
        .write(
            &session,
            soksak_sidecar_vt_core::pty::WriteOrigin::Person,
            &b"\n"[..],
        )
        .unwrap();
    let empty = collect_until(&mut rx, &mut output, |text| {
        text.contains("\x1b]133;A;redraw=last\x07")
    })
    .await;
    let _ = service.close(&session);
    let _ = std::fs::remove_dir_all(&home);
    assert!(
        empty,
        "bash did not show a prompt after an empty line: {output:?}"
    );
    assert!(
        !output.contains("\x1b]133;C\x07") && !output.contains("\x1b]133;D"),
        "an empty line reported a command: {output:?}"
    );
}

// Unix only: the session runs sh, zsh or bash, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_bash_debug_trap_from_the_startup_files_is_kept_and_no_marks_are_reported() {
    let _lock = native_pty_test_lock();
    let home = startup_directory(
        "soksak-bash-debug-trap-test",
        &[(".bash_profile", "trap 'USER_TRAP=1' DEBUG\nPS1='T> '\n")],
    );
    let service =
        PtyService::new(events_test::TestEvents::new().handle()).with_environment(vec![(
            "HOME".to_string(),
            Some(home.clone().into_os_string()),
        )]);
    let (tx, mut rx) = soksak_sidecar_vt_core::pty::output_channel();
    let opened = service.open_shell(
        ShellOwner {
            env: &[],
            owner: "",
            surface: "",
        },
        "/bin/bash",
        None,
        80,
        24,
        tx,
    );
    let session = opened.expect("open a bash session");
    service
        .write(
            &session,
            soksak_sidecar_vt_core::pty::WriteOrigin::Person,
            &b"printf 'TRAP=%s\\n' \"$(trap -p DEBUG)\"\n"[..],
        )
        .unwrap();
    let mut output = String::new();
    let shown = collect_until(&mut rx, &mut output, |text| {
        in_order(text, &["TRAP=trap -- 'USER_TRAP=1' DEBUG\r\n", "T> "])
    })
    .await;
    let _ = service.close(&session);
    let _ = std::fs::remove_dir_all(&home);
    assert!(shown, "the user DEBUG trap was not kept: {output:?}");
    assert!(
        !output.contains("\x1b]133;"),
        "bash reported marks without a command start: {output:?}"
    );
}

// Unix only: the session runs sh, zsh or bash, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_resize_during_bash_startup_does_not_report_a_command_at_the_first_prompt() {
    let _lock = native_pty_test_lock();
    let home = startup_directory(
        "soksak-bash-startup-resize-test",
        &[(".bash_profile", "PS1='T> '\n")],
    );
    let service =
        PtyService::new(events_test::TestEvents::new().handle()).with_environment(vec![(
            "HOME".to_string(),
            Some(home.clone().into_os_string()),
        )]);
    let (tx, mut rx) = soksak_sidecar_vt_core::pty::output_channel();
    let opened = service.open_shell(
        ShellOwner {
            env: &[],
            owner: "",
            surface: "",
        },
        "/bin/bash",
        None,
        80,
        24,
        tx,
    );
    let session = opened.expect("open a bash session");
    // The app sends the surface size right after it opens the session. SIGWINCH arrives while the
    // shell reads its startup files.
    service.resize(&session, 79, 24).unwrap();
    service.resize(&session, 80, 24).unwrap();
    let mut output = String::new();
    let prompted = collect_until(&mut rx, &mut output, |text| {
        in_order(text, &["\x1b]133;A;redraw=last\x07", "T> "])
    })
    .await;
    let _ = service.close(&session);
    let _ = std::fs::remove_dir_all(&home);
    assert!(prompted, "bash did not show its first prompt: {output:?}");
    assert!(
        !output.contains("\x1b]133;C\x07"),
        "the first prompt reported a command start: {output:?}"
    );
}

/// Opens `shell` with the startup files in a folder that `variable` names, and returns the
/// service, the session and its output channel.
#[cfg(unix)]
fn open_marked_shell(
    shell: &str,
    variable: &str,
    home: &std::path::Path,
) -> (PtyService, String, tokio::sync::mpsc::Receiver<DaemonEvent>) {
    let service =
        PtyService::new(events_test::TestEvents::new().handle()).with_environment(vec![(
            variable.to_string(),
            Some(home.to_path_buf().into_os_string()),
        )]);
    let (tx, rx) = soksak_sidecar_vt_core::pty::output_channel();
    let session = service
        .open_shell(
            ShellOwner {
                env: &[],
                owner: "",
                surface: "",
            },
            shell,
            None,
            80,
            24,
            tx,
        )
        .expect("open a shell session");
    (service, session, rx)
}

// Unix only: the session runs sh, zsh or bash, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn zsh_marks_each_line_of_its_prompts_and_keeps_the_user_prompts_for_commands() {
    let _lock = native_pty_test_lock();
    let home = startup_directory(
        "soksak-zsh-prompt-marks-test",
        &[(".zshrc", "PS1='T> '\nPS2='C> '\n")],
    );
    let (service, session, mut rx) = open_marked_shell("/bin/zsh", "ZDOTDIR", &home);
    let mut output = String::new();
    // core docs/spec/terminal-state.md#prompt-region: A from precmd, then PS1 between P;k=i and B.
    let first = [
        "\x1b]133;A\x07",
        "\x1b]133;P;k=i\x07",
        "T> ",
        "\x1b]133;B\x07",
    ];
    let prompted = collect_until(&mut rx, &mut output, |text| in_order(text, &first)).await;
    assert!(
        prompted,
        "zsh did not mark its prompt {first:?}: {output:?}"
    );
    output.clear();
    service
        .write(
            &session,
            soksak_sidecar_vt_core::pty::WriteOrigin::Person,
            &b"\nfor word in a\n"[..],
        )
        .unwrap();
    let continued = ["\x1b]133;P;k=s\x07", "C> ", "\x1b]133;B\x07"];
    let marked = collect_until(&mut rx, &mut output, |text| in_order(text, &continued)).await;
    assert!(
        marked,
        "zsh did not mark its continuation prompt {continued:?}: {output:?}"
    );
    // An empty line runs precmd without preexec, and its prompt carries one mark.
    assert_eq!(
        output.matches("\x1b]133;P;k=i\x07").count(),
        1,
        "the prompt after the empty line must carry one mark: {output:?}"
    );
    output.clear();
    service
        .write(
            &session,
            soksak_sidecar_vt_core::pty::WriteOrigin::Person,
            &b"do print -r -- \"PROMPTS=[$PS1][$PS2]\"; done\n"[..],
        )
        .unwrap();
    // A command sees the prompts of the startup files, and the next prompt is marked once.
    let expected = [
        "\x1b]133;C\x07",
        "PROMPTS=[T> ][C> ]\r\n",
        "\x1b]133;D;0\x07",
        "\x1b]133;A\x07",
        "\x1b]133;P;k=i\x07",
        "T> ",
        "\x1b]133;B\x07",
    ];
    let reported = collect_until(&mut rx, &mut output, |text| in_order(text, &expected)).await;
    let _ = service.close(&session);
    let _ = std::fs::remove_dir_all(&home);
    assert!(
        reported,
        "zsh did not report {expected:?} in order: {output:?}"
    );
    assert_eq!(
        output.matches("\x1b]133;P;k=i\x07").count(),
        1,
        "the prompt after the command must carry one mark: {output:?}"
    );
}

// Unix only: the session runs sh, zsh or bash, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bash_marks_each_line_break_of_its_prompt_and_keeps_the_user_prompt_for_commands() {
    let _lock = native_pty_test_lock();
    let home = startup_directory(
        "soksak-bash-prompt-marks-test",
        &[(
            ".bash_profile",
            "export BASH_SILENCE_DEPRECATION_WARNING=1\nPS1='L1\\nT> '\n",
        )],
    );
    let (service, session, mut rx) = open_marked_shell("/bin/bash", "HOME", &home);
    let mut output = String::new();
    // core docs/spec/terminal-state.md#prompt-region: A;redraw=last, then P;k=s after the line
    // break of PS1.
    let first = [
        "\x1b]133;A;redraw=last\x07",
        "L1",
        "\x1b]133;P;k=s\x07",
        "T> ",
    ];
    let prompted = collect_until(&mut rx, &mut output, |text| in_order(text, &first)).await;
    assert!(
        prompted,
        "bash did not mark its prompt {first:?}: {output:?}"
    );
    output.clear();
    // An empty line runs the prompt commands without a command; the prompt stays marked once.
    service
        .write(
            &session,
            soksak_sidecar_vt_core::pty::WriteOrigin::Person,
            &b"\nprintf 'PROMPT=[%s]\\n' \"$PS1\"\n"[..],
        )
        .unwrap();
    let expected = [
        "\x1b]133;C\x07",
        "PROMPT=[L1\\nT> ]\r\n",
        "\x1b]133;D;0\x07",
        "\x1b]133;A;redraw=last\x07",
        "L1",
        "\x1b]133;P;k=s\x07",
        "T> ",
    ];
    let reported = collect_until(&mut rx, &mut output, |text| in_order(text, &expected)).await;
    let _ = service.close(&session);
    let _ = std::fs::remove_dir_all(&home);
    assert!(
        reported,
        "bash did not report {expected:?} in order: {output:?}"
    );
    assert_eq!(
        output.matches("\x1b]133;P;k=s\x07").count(),
        2,
        "the prompt after the empty line and the prompt after the command must carry one mark each: {output:?}"
    );
}

#[cfg(unix)]
#[test]
fn a_start_directory_must_be_an_existing_absolute_directory() {
    assert_eq!(resolve_directory("/tmp").unwrap(), "/tmp");
    for invalid in ["", "tmp", "/nonexistent/directory", "/etc/hosts"] {
        let error = resolve_directory(invalid).unwrap_err();
        assert!(
            error.contains("terminal directory"),
            "{invalid:?} was not rejected with a terminal directory error: {error}"
        );
    }
}

// The same rule with the paths of Windows (S331).
#[cfg(windows)]
#[test]
fn a_start_directory_must_be_an_existing_absolute_directory() {
    let folder = tempfile::tempdir().expect("create a folder");
    let start = folder.path().to_str().unwrap().to_string();
    assert_eq!(resolve_directory(&start).unwrap(), start);
    let file = folder.path().join("file.txt");
    std::fs::write(&file, "").expect("create a file");
    let file = file.to_str().unwrap().to_string();
    for invalid in ["", "tmp", r"C:\nonexistent\directory", file.as_str()] {
        let error = resolve_directory(invalid).unwrap_err();
        assert!(
            error.contains("terminal directory"),
            "{invalid:?} was not rejected with a terminal directory error: {error}"
        );
    }
}

// Unix only: the session runs sh, zsh or bash, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_session_starts_in_the_requested_directory() {
    let _lock = native_pty_test_lock();
    let directory = startup_directory("soksak-start-directory-test", &[]);
    let directory = std::fs::canonicalize(&directory).unwrap();
    let service = PtyService::new(events_test::TestEvents::new().handle());
    let (tx, mut rx) = soksak_sidecar_vt_core::pty::output_channel();
    let session = service
        .open_shell(
            ShellOwner {
                env: &[],
                owner: "",
                surface: "",
            },
            "/bin/sh",
            Some(directory.to_str().unwrap()),
            80,
            24,
            tx,
        )
        .expect("open a shell session");
    service
        .write(
            &session,
            soksak_sidecar_vt_core::pty::WriteOrigin::Person,
            &b"printf 'PWD=%s\\n' \"$(pwd -P)\"\n"[..],
        )
        .unwrap();
    let mut output = String::new();
    let expected = format!("PWD={}\r\n", directory.display());
    let found = collect_until(&mut rx, &mut output, |text| text.contains(&expected)).await;
    let _ = service.close(&session);
    let _ = std::fs::remove_dir_all(&directory);
    assert!(
        found,
        "the shell did not start in {}: {output:?}",
        directory.display()
    );
}

/// The directory URI that the shell reports: percent-encodes each byte that is not an unreserved
/// character or `/`.
#[cfg(unix)]
fn directory_uri(path: &std::path::Path) -> String {
    let host = soksak_sidecar_vt_core::directory_uri::host_name().unwrap();
    let mut encoded = String::new();
    for byte in path.to_str().unwrap().bytes() {
        if byte.is_ascii_alphanumeric() || b"._~/-".contains(&byte) {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    format!("\x1b]7;file://{host}{encoded}\x07")
}

#[cfg(unix)]
async fn reports_its_directory(shell: &str, variable: &str, files: &[(&str, &str)]) {
    let _lock = native_pty_test_lock();
    let home = startup_directory(&format!("soksak-{variable}-osc7-test"), files);
    let start = home.join("a b-한글%");
    std::fs::create_dir_all(&start).unwrap();
    let start = std::fs::canonicalize(&start).unwrap();
    let service =
        PtyService::new(events_test::TestEvents::new().handle()).with_environment(vec![(
            variable.to_string(),
            Some(home.clone().into_os_string()),
        )]);
    let (tx, mut rx) = soksak_sidecar_vt_core::pty::output_channel();
    let opened = service.open_shell(
        ShellOwner {
            env: &[],
            owner: "",
            surface: "",
        },
        shell,
        Some(start.to_str().unwrap()),
        80,
        24,
        tx,
    );
    let session = opened.expect("open a shell session");
    let expected = directory_uri(&start);
    let mut output = String::new();
    let first = collect_until(&mut rx, &mut output, |text| text.contains(&expected)).await;
    // After a directory change, the shell reports the new directory before the next prompt.
    service
        .write(
            &session,
            soksak_sidecar_vt_core::pty::WriteOrigin::Person,
            &b"cd /\n"[..],
        )
        .unwrap();
    let changed = collect_until(&mut rx, &mut output, |text| {
        in_order(
            text,
            &[expected.as_str(), &directory_uri(std::path::Path::new("/"))],
        )
    })
    .await;
    let _ = service.close(&session);
    let _ = std::fs::remove_dir_all(&home);
    assert!(first, "{shell} did not report {expected:?}: {output:?}");
    assert!(changed, "{shell} did not report / after cd: {output:?}");
}

// Unix only: the session runs sh, zsh or bash, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn zsh_reports_its_working_directory_before_each_prompt() {
    reports_its_directory("/bin/zsh", "ZDOTDIR", &[(".zshrc", "PS1='T> '\n")]).await;
}

// Unix only: the session runs sh, zsh or bash, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bash_reports_its_working_directory_before_each_prompt() {
    reports_its_directory("/bin/bash", "HOME", &[(".bash_profile", "PS1='T> '\n")]).await;
}

// Reads the output of a session until it contains `needle`, or reports the output that it read.
#[cfg(unix)]
async fn output_until(
    rx: &mut tokio::sync::mpsc::Receiver<DaemonEvent>,
    needle: &str,
) -> (bool, String) {
    let mut output = String::new();
    let found = timeout(Duration::from_secs(10), async {
        while let Some(event) = rx.recv().await {
            if let DaemonEvent::Output { data, .. } = event {
                output.push_str(&String::from_utf8_lossy(&data));
                if output.contains(needle) {
                    return true;
                }
            }
        }
        false
    })
    .await
    .unwrap_or(false);
    (found, output)
}

// Unix only: the session runs sh, zsh or bash, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_session_shell_names_its_surface_and_config_directory() {
    let _lock = native_pty_test_lock();
    let service = PtyService::new(events_test::TestEvents::new().handle()).with_environment(vec![
        (
            "SOKSAK_SURFACE".to_string(),
            Some(std::ffi::OsString::from("inherited-surface")),
        ),
        (
            "SOKSAK_CONFIG_DIR".to_string(),
            Some(std::ffi::OsString::from("/inherited/config")),
        ),
    ]);
    let (tx, mut rx) = soksak_sidecar_vt_core::pty::output_channel();
    let session = service
        .open_shell(
            ShellOwner {
                env: &[],
                owner: "/fixture/config",
                surface: "surf-1",
            },
            "/bin/sh",
            None,
            80,
            24,
            tx,
        )
        .expect("open a session shell");
    service
        .write(
            &session,
            soksak_sidecar_vt_core::pty::WriteOrigin::Person,
            &b"printf 'ENV=%s|%s\\n' \"$SOKSAK_SURFACE\" \"$SOKSAK_CONFIG_DIR\"\n"[..],
        )
        .expect("write to the shell");
    let (found, output) = output_until(&mut rx, "ENV=surf-1|/fixture/config\r\n").await;
    let _ = service.close(&session);
    assert!(found, "the session did not name its surface: {output:?}");
}

// Unix only: the session runs sh, zsh or bash, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_session_shell_without_a_surface_has_no_surface_variable() {
    let _lock = native_pty_test_lock();
    let service = PtyService::new(events_test::TestEvents::new().handle()).with_environment(vec![
        (
            "SOKSAK_SURFACE".to_string(),
            Some(std::ffi::OsString::from("inherited-surface")),
        ),
        (
            "SOKSAK_CONFIG_DIR".to_string(),
            Some(std::ffi::OsString::from("/inherited/config")),
        ),
    ]);
    let (tx, mut rx) = soksak_sidecar_vt_core::pty::output_channel();
    let session = service
        .open_shell(
            ShellOwner {
                env: &[],
                owner: "",
                surface: "",
            },
            "/bin/sh",
            None,
            80,
            24,
            tx,
        )
        .expect("open a session shell");
    service
        .write(
            &session,
            soksak_sidecar_vt_core::pty::WriteOrigin::Person,
            &b"printf 'ENV=%s|%s\\n' \"${SOKSAK_SURFACE-unset}\" \"$SOKSAK_CONFIG_DIR\"\n"[..],
        )
        .expect("write to the shell");
    let (found, output) = output_until(&mut rx, "ENV=unset|/inherited/config\r\n").await;
    let _ = service.close(&session);
    assert!(found, "the session named a surface without one: {output:?}");
}

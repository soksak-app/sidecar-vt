// The shell integration files that the sessions of one service install at the same time.

use soksak_sidecar_vt_core::shell_integration::install_in;
use std::sync::{Arc, Barrier};

// Sessions that start at the same time in one process each install the same files, and each
// install succeeds.
#[test]
fn sessions_that_start_together_each_install_the_shell_integration() {
    const SESSIONS: usize = 8;
    for round in 0..50 {
        let temporary = tempfile::tempdir().unwrap();
        let barrier = Arc::new(Barrier::new(SESSIONS));
        let threads: Vec<_> = (0..SESSIONS)
            .map(|_| {
                let barrier = barrier.clone();
                let temporary = temporary.path().to_path_buf();
                std::thread::spawn(move || {
                    barrier.wait();
                    install_in(&temporary)
                })
            })
            .collect();
        for thread in threads {
            let root = thread.join().unwrap().unwrap_or_else(|error| {
                panic!("round {round}: an install of a session failed: {error}")
            });
            assert!(root.join("zsh/.zshenv").is_file(), "round {round}");
            assert!(
                root.join("bash-integration.bash").is_file(),
                "round {round}"
            );
        }
    }
}

// The browser folder (docs/spec/vt-core.md, browser): the install writes `soksak-browser` and `open` as executables of the account
// into `browser/` of the integration folder. Their behaviour is run with /bin/sh on copies whose system opener is a script that logs its calls,
// so no test starts the opener of the system. The scripts are sh, bash and zsh, which Windows does not run, so their tests run
// on Unix (S331); the access of the installed files has a form of each platform.

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
#[cfg(unix)]
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::process::Command;

#[cfg(unix)]
const SYSTEM_OPEN: &str = "/usr/bin/open";

/// A folder with the two scripts of an install, the system opener replaced by `system-open` of the folder, a logging `sok` in `bin/`,
/// and the log of both.
#[cfg(unix)]
struct Scripts {
    folder: tempfile::TempDir,
}

#[cfg(unix)]
impl Scripts {
    fn new() -> Self {
        let temporary = tempfile::tempdir().unwrap();
        let root = install_in(temporary.path()).expect("install the integration");
        let folder = tempfile::tempdir().unwrap();
        let log = folder.path().join("log");
        let record_calls = |path: &Path, name: &str| {
            std::fs::write(
                path,
                format!(
                    "#!/bin/sh\nprintf '{name}' >> '{log}'\nfor a in \"$@\"; do printf ' [%s]' \"$a\" >> '{log}'; done\nprintf '\\n' >> '{log}'\nexit {exit}\n",
                    log = log.display(),
                    exit = if name == "sok" { "\"${SOK_STATUS:-0}\"" } else { "0" }
                ),
            )
            .unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
        };
        let opener = folder.path().join("system-open");
        record_calls(&opener, "system-open");
        std::fs::create_dir(folder.path().join("bin")).unwrap();
        record_calls(&folder.path().join("bin/sok"), "sok");
        for name in ["soksak-browser", "open"] {
            let text = std::fs::read_to_string(root.join("browser").join(name)).unwrap();
            assert!(
                text.contains("exec /usr/bin/open \"$@\""),
                "{name} passes every other call to the system opener unchanged"
            );
            let copy = folder.path().join(name);
            std::fs::write(&copy, text.replace(SYSTEM_OPEN, opener.to_str().unwrap())).unwrap();
            std::fs::set_permissions(&copy, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        Scripts { folder }
    }

    /// Runs the script name with args, with `sok` on PATH when sok is true and the logging sok ending with status; returns the exit
    /// status, the standard error and the log lines.
    fn run(&self, name: &str, args: &[&str], sok: Option<i32>) -> (i32, String, Vec<String>) {
        let log = self.folder.path().join("log");
        let _ = std::fs::remove_file(&log);
        let path = match sok {
            Some(_) => format!("{}:/usr/bin:/bin", self.folder.path().join("bin").display()),
            None => "/usr/bin:/bin".to_string(),
        };
        let output = Command::new("/bin/sh")
            .arg(self.folder.path().join(name))
            .args(args)
            .env_clear()
            .env("PATH", path)
            .env("SOK_STATUS", sok.unwrap_or(0).to_string())
            .env("SOKSAK_BROWSER_DIR", self.folder.path())
            .output()
            .unwrap();
        let lines = std::fs::read_to_string(&log)
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect();
        (
            output.status.code().unwrap(),
            String::from_utf8_lossy(&output.stderr).to_string(),
            lines,
        )
    }

    fn path(&self) -> PathBuf {
        self.folder.path().to_path_buf()
    }
}

#[test]
fn the_install_writes_the_browser_scripts_as_executables_of_the_account() {
    let temporary = tempfile::tempdir().unwrap();
    let root = install_in(temporary.path()).expect("install the integration");
    for name in ["soksak-browser", "open"] {
        let path = root.join("browser").join(name);
        let metadata = std::fs::metadata(&path).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(metadata.permissions().mode() & 0o777, 0o700, "{name}");
        }
        // Windows has no mode bits: an executable of the account has the private access list (S331).
        #[cfg(windows)]
        {
            use soksak_sidecar_vt_core::platform::files::{Access, has_access};
            assert!(has_access(&path, &metadata, Access::Executable), "{name}");
        }
    }
}

// Unix only: the test runs the scripts with sh, bash or zsh, which Windows does not have (S331).
#[cfg(unix)]
#[test]
fn an_address_opens_through_sok_open_and_nothing_else_opens() {
    let scripts = Scripts::new();
    let url = "https://example.com/a?b=$(touch x)&c='d'";
    let (status, _, log) = scripts.run("soksak-browser", &[url], Some(0));
    assert_eq!(status, 0);
    assert_eq!(log, vec![format!("sok [open] [{url}]")]);
    assert!(
        !scripts.path().join("x").exists(),
        "the address ran as a command"
    );
}

// Unix only: the test runs the scripts with sh, bash or zsh, which Windows does not have (S331).
#[cfg(unix)]
#[test]
fn a_usage_error_of_sok_open_ends_with_its_status_and_opens_nothing() {
    let scripts = Scripts::new();
    let (status, _, log) = scripts.run("soksak-browser", &["http://127.0.0.1:9/x"], Some(2));
    assert_eq!(status, 2);
    assert_eq!(log, vec!["sok [open] [http://127.0.0.1:9/x]".to_string()]);
}

// Unix only: the test runs the scripts with sh, bash or zsh, which Windows does not have (S331).
#[cfg(unix)]
#[test]
fn a_failed_sok_open_and_a_missing_sok_open_the_address_in_the_system_browser() {
    let scripts = Scripts::new();
    let (status, error, log) = scripts.run("soksak-browser", &["https://example.com/"], Some(1));
    assert_eq!(status, 0);
    assert_eq!(
        error,
        "soksak: https://example.com/ opens in the browser of the system\n"
    );
    assert_eq!(
        log,
        vec![
            "sok [open] [https://example.com/]".to_string(),
            "system-open [https://example.com/]".to_string()
        ]
    );
    let (status, error, log) = scripts.run("soksak-browser", &["https://example.com/"], None);
    assert_eq!(status, 0);
    assert_eq!(
        error,
        "soksak: https://example.com/ opens in the browser of the system\n"
    );
    assert_eq!(log, vec!["system-open [https://example.com/]".to_string()]);
}

// Unix only: the test runs the scripts with sh, bash or zsh, which Windows does not have (S331).
#[cfg(unix)]
#[test]
fn every_other_call_goes_to_the_system_opener_unchanged() {
    let scripts = Scripts::new();
    for name in ["soksak-browser", "open"] {
        for args in [
            vec!["/tmp/report.html"],
            vec!["-a", "Preview", "https://example.com/"],
            vec!["https://a/", "https://b/"],
            vec![],
        ] {
            let (status, _, log) = scripts.run(name, &args, Some(0));
            assert_eq!(status, 0, "{name} {args:?}");
            let expected: String = args.iter().map(|arg| format!(" [{arg}]")).collect();
            assert_eq!(
                log,
                vec![format!("system-open{expected}")],
                "{name} {args:?}"
            );
        }
    }
}

// Unix only: the test runs the scripts with sh, bash or zsh, which Windows does not have (S331).
#[cfg(unix)]
#[test]
fn the_open_of_one_address_goes_to_the_browser_script() {
    let scripts = Scripts::new();
    let (status, _, log) = scripts.run("open", &["http://localhost:3000/"], Some(0));
    assert_eq!(status, 0);
    assert_eq!(log, vec!["sok [open] [http://localhost:3000/]".to_string()]);
}

/// The startup files of a shell put their own folders first on PATH, so the integration puts the browser folder first again at the
/// first prompt, and changes nothing without it.
// Unix only: the test runs the scripts with sh, bash or zsh, which Windows does not have (S331).
#[cfg(unix)]
#[test]
fn the_first_prompt_of_bash_puts_the_browser_folder_first_on_path() {
    let temporary = tempfile::tempdir().unwrap();
    let root = install_in(temporary.path()).expect("install the integration");
    let script = root.join("bash-integration.bash");
    for (folder, expected) in [(Some("/b"), "/b:/usr/bin:/bin"), (None, "/usr/bin:/b:/bin")] {
        let mut command = Command::new("/bin/bash");
        command
            .args(["--noprofile", "--norc", "-c"])
            .arg("_soksak_debug_trap=kept; PROMPT_COMMAND=; builtin source \"$SOKSAK_BASH_INTEGRATION\"; printf '%s' \"$PATH\"")
            .env_clear()
            .env("PATH", "/usr/bin:/b:/bin")
            .env("SOKSAK_BASH_INTEGRATION", &script);
        if let Some(folder) = folder {
            command.env("SOKSAK_BROWSER_DIR", folder);
        }
        let output = command.output().unwrap();
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            expected,
            "folder {folder:?}"
        );
    }
}

// Unix only: the test runs the scripts with sh, bash or zsh, which Windows does not have (S331).
#[cfg(unix)]
#[test]
fn the_first_prompt_of_zsh_puts_the_browser_folder_first_on_path() {
    if !Path::new("/bin/zsh").exists() {
        return;
    }
    let temporary = tempfile::tempdir().unwrap();
    let root = install_in(temporary.path()).expect("install the integration");
    let home = tempfile::tempdir().unwrap();
    for (folder, expected) in [(Some("/b"), "/b:/usr/bin:/bin"), (None, "/usr/bin:/b:/bin")] {
        let mut command = Command::new("/bin/zsh");
        command
            .args(["-i", "-d"])
            .env_clear()
            .env("HOME", home.path())
            .env("PATH", "/usr/bin:/b:/bin")
            .env("ZDOTDIR", root.join("zsh"))
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        if let Some(folder) = folder {
            command.env("SOKSAK_BROWSER_DIR", folder);
        }
        let mut child = command.spawn().unwrap();
        use std::io::Write;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(b"print -r -- \"PATH<$PATH>\"\nexit\n")
            .unwrap();
        let output = child.wait_with_output().unwrap();
        let text = String::from_utf8_lossy(&output.stdout).to_string()
            + &String::from_utf8_lossy(&output.stderr);
        assert!(
            text.contains(&format!("PATH<{expected}>")),
            "folder {folder:?}: {text}"
        );
    }
}

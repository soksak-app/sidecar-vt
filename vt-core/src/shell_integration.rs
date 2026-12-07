//! Shell integration: sets the startup environment so that zsh and bash send OSC 133 marks, without
//! changing the user's files. The scripts are included in the executable and are written to a
//! temporary directory named by the content hash before a session starts.

use crate::platform::files::{self, Access};
use portable_pty::CommandBuilder;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

const ZSH_ENV: &str = include_str!("shell-integration/zshenv");
const BASH_INTEGRATION: &str = include_str!("shell-integration/bash-integration.bash");
/// The BROWSER of a session that opens addresses in the window of the session (docs/spec/vt-core.md, browser).
const BROWSER_SCRIPT: &str = include_str!("shell-integration/soksak-browser");
/// The open of a session, first on its PATH, that gives one address to the BROWSER of the session.
const OPEN_SCRIPT: &str = include_str!("shell-integration/open");

/// The PROMPT_COMMAND entry that bash runs at the first prompt. The script finds the same string
/// and removes it. A DEBUG trap is not visible inside a file read with source, so the user's trap
/// is recorded first. The parent's trap is shown in a command substitution only when the
/// substituted command is trap, so no builtin is attached.
const BASH_ENTRY: &str =
    "_soksak_debug_trap=$(trap -p DEBUG); builtin source \"$SOKSAK_BASH_INTEGRATION\"";

/// FNV-1a 64 hash of the script contents. When the executable changes and the contents differ,
/// another directory is used.
fn content_hash() -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let scripts = [ZSH_ENV, BASH_INTEGRATION, BROWSER_SCRIPT, OPEN_SCRIPT];
    for byte in scripts
        .iter()
        .enumerate()
        .flat_map(|(index, script)| (index > 0).then_some(0).into_iter().chain(script.bytes()))
    {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Checks that the directory is a private directory owned by this account, of mode 0700 on macOS and Linux. Another owner
/// or a symbolic link is not used.
fn check_private_directory(path: &Path) -> Result<(), String> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| format!("shell integration directory {}: {error}", path.display()))?;
    if !metadata.is_dir() {
        return Err(format!(
            "shell integration path {} is not a directory",
            path.display()
        ));
    }
    // The platform states why a folder is not private: another owner, or access of other users.
    match crate::platform::files::private_directory_fault(path, &metadata) {
        Some(fault) => Err(format!(
            "shell integration directory {} {fault}",
            path.display()
        )),
        None => Ok(()),
    }
}

fn private_directory(path: &Path) -> Result<(), String> {
    match crate::platform::files::create_private_directory(path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => {
            return Err(format!(
                "create shell integration directory {}: {error}",
                path.display()
            ));
        }
    }
    check_private_directory(path)
}

/// Leaves a file whose contents are the same as it is. A different or missing file is written to a
/// temporary file of its own and then renamed, so the replacement happens in one step and sessions
/// that write it at the same time each rename their own file.
fn write_file(path: &Path, content: &str) -> Result<(), String> {
    write_file_with_access(path, content, Access::Private)
}

/// Writes the file as write_file does, with the access access; a file with the same contents and another access is written
/// again, so an executable keeps its access.
fn write_file_with_access(path: &Path, content: &str, access: Access) -> Result<(), String> {
    // silent: a file that cannot be read is written again below, and a failed write is an error.
    let same = fs::read(path).ok().as_deref() == Some(content.as_bytes())
        // silent: a file whose metadata cannot be read is written again.
        && fs::metadata(path).is_ok_and(|metadata| files::has_access(path, &metadata, access));
    if same {
        return Ok(());
    }
    // default: install_in names a file inside the integration directory, so the path has a parent.
    let directory = path.parent().unwrap_or(Path::new("."));
    let mut file = files::private_temporary_file_in(directory, access)
        .map_err(|error| format!("write shell integration file {}: {error}", path.display()))?;
    file.write_all(content.as_bytes())
        .map_err(|error| format!("write shell integration file {}: {error}", path.display()))?;
    match file.persist(path) {
        Ok(_) => Ok(()),
        // Windows refuses a rename onto a file that another session renames or reads at the same moment
        // (ERROR_ACCESS_DENIED), where a POSIX rename replaces the name. The file is put in place whole by its rename, so
        // when the path now holds these contents with this access, another session installed the same file, which is the
        // aim of this write (S331).
        Err(_)
            // silent: a file that cannot be read is not the same file, and the refusal of the rename is the error.
            if fs::read(path).ok().as_deref() == Some(content.as_bytes())
                // silent: as above.
                && fs::metadata(path).is_ok_and(|metadata| files::has_access(path, &metadata, access)) =>
        {
            Ok(())
        }
        Err(error) => Err(format!(
            "install shell integration file {}: {}",
            path.display(),
            error.error
        )),
    }
}

/// Prepares the integration directory in the temporary directory of the account and returns its
/// path.
pub fn install() -> Result<PathBuf, String> {
    install_in(&std::env::temp_dir())
}

/// Prepares the integration directory in temporary and returns its path. Sessions that start at the
/// same time call it at the same time.
pub fn install_in(temporary: &Path) -> Result<PathBuf, String> {
    let root = temporary.join(format!("soksak-shell-{:016x}", content_hash()));
    private_directory(&root)?;
    let zsh = root.join("zsh");
    private_directory(&zsh)?;
    write_file(&zsh.join(".zshenv"), ZSH_ENV)?;
    write_file(&root.join("bash-integration.bash"), BASH_INTEGRATION)?;
    let browser = root.join("browser");
    private_directory(&browser)?;
    write_file_with_access(
        &browser.join("soksak-browser"),
        BROWSER_SCRIPT,
        Access::Executable,
    )?;
    write_file_with_access(&browser.join("open"), OPEN_SCRIPT, Access::Executable)?;
    Ok(root)
}

/// The variables that give a session the browser folder of the integration root (docs/spec/vt-core.md, browser): `BROWSER` names
/// its script, `SOKSAK_BROWSER_DIR` the folder, and `PATH` starts with the folder before `path`, the PATH that the session would
/// get otherwise.
pub fn browser_environment(root: &Path, path: Option<&str>) -> Vec<(String, String)> {
    let folder = root.join("browser");
    let folder_text = folder.display().to_string();
    let path = match path {
        Some(path) if !path.is_empty() => format!(
            "{folder_text}{}{path}",
            crate::platform::system::PATH_LIST_SEPARATOR
        ),
        // default: a session without PATH gets the browser folder alone.
        _ => folder_text.clone(),
    };
    vec![
        (
            "BROWSER".to_string(),
            folder.join("soksak-browser").display().to_string(),
        ),
        ("SOKSAK_BROWSER_DIR".to_string(), folder_text),
        ("PATH".to_string(), path),
    ]
}

/// Adds the integration environment for the shell name to command. A shell other than zsh and bash
/// is not changed.
pub fn apply(
    shell: &str,
    command: &mut CommandBuilder,
    log: &crate::events::Events,
) -> Result<(), String> {
    let name = Path::new(shell)
        .file_name()
        .and_then(|name| name.to_str())
        // default: a shell whose name cannot be read is neither zsh nor bash, so it gets no
        // integration.
        .unwrap_or_default();
    match name {
        "zsh" => {
            let root = install()?;
            if let Some(original) = command.get_env("ZDOTDIR").map(|value| value.to_owned()) {
                command.env("SOKSAK_ZSH_ZDOTDIR", original);
            }
            command.env("ZDOTDIR", root.join("zsh"));
        }
        "bash" => {
            let root = install()?;
            command.env(
                "SOKSAK_BASH_INTEGRATION",
                root.join("bash-integration.bash"),
            );
            let inherited = match command.get_env("PROMPT_COMMAND") {
                None => String::new(),
                Some(value) => value
                    .to_str()
                    .ok_or("the inherited PROMPT_COMMAND is not UTF-8")?
                    .to_string(),
            };
            // No separator is placed after the entry. The syntax stays valid when a startup file
            // appends "$PROMPT_COMMAND; x".
            let value = if inherited.is_empty() {
                BASH_ENTRY.to_string()
            } else {
                format!("{BASH_ENTRY}\n{inherited}")
            };
            command.env("PROMPT_COMMAND", value);
        }
        other => log.record_info(
            "shell integration",
            format!("{other} has no shell integration; the session starts without it"),
        ),
    }
    Ok(())
}

//! Account information of the user of the process on Windows. Windows keeps no shell in the account of a user, as the
//! user database of Unix does: the login shell is the command interpreter that the variable `ComSpec` of the environment
//! names, which the system sets in the environment of every logon (core docs/spec/host-contract.md, case
//! `platform.windows.login-shell.is-the-command-interpreter`).

/// The value of `ComSpec`, which must be an absolute path.
pub fn login_shell() -> Result<String, String> {
    let shell = std::env::var("ComSpec").map_err(|error| {
        format!("terminal shell login: the environment names no ComSpec: {error}")
    })?;
    if shell.is_empty() {
        return Err("terminal shell login: the environment names no ComSpec".into());
    }
    if !std::path::Path::new(&shell).is_absolute() {
        return Err(format!(
            "terminal shell login: ComSpec {shell} is not an absolute path"
        ));
    }
    Ok(shell)
}

/// The home directory of the user: the HOME variable of the environment, as on macOS and Linux, else `USERPROFILE`, the
/// profile folder that the system sets in the environment of every logon. A session starts in it when its open names no
/// directory, so a relative program path resolves from it.
pub fn home_directory() -> Result<String, String> {
    for name in ["HOME", "USERPROFILE"] {
        if let Some(home) = std::env::var_os(name).filter(|home| !home.is_empty()) {
            return home
                .into_string()
                .map_err(|_| format!("terminal home directory: {name} is not UTF-8"));
        }
    }
    Err("terminal home directory: the environment names neither HOME nor USERPROFILE".into())
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_login_shell_is_the_command_interpreter_of_comspec() {
        let shell = super::login_shell().expect("the login shell");
        assert_eq!(shell, std::env::var("ComSpec").unwrap());
        assert!(std::path::Path::new(&shell).is_file(), "{shell}");
    }

    #[test]
    fn the_home_directory_is_a_folder() {
        let home = super::home_directory().expect("the home directory");
        assert!(std::path::Path::new(&home).is_dir(), "{home}");
    }
}

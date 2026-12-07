//! Account information of the user of the process: the login shell and the home directory, which each platform reads from
//! its own records (`crate::platform::account`).

pub use crate::platform::account::{home_directory, login_shell};

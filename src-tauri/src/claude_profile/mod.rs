//! Locates Claude Code's global file for a settings directory.
use std::path::{Path, PathBuf};

/// Claude Code's global file for the settings directory `home`: beside the
/// default directory, inside any other. A directory named `.claude` that has
/// no such file while its parent does is the default directory of another
/// user, as a server finds it when it manages the client that user runs.
pub(crate) fn global_file(home: &Path, user_home: Option<&Path>) -> PathBuf {
    let beside = |home: &Path| home.parent().map(|parent| parent.join(".claude.json"));
    if user_home.is_some_and(|user| home == user.join(".claude")) {
        return beside(home).unwrap_or_else(|| home.join(".claude.json"));
    }
    let inside = home.join(".claude.json");
    if inside.exists() || home.file_name() != Some(std::ffi::OsStr::new(".claude")) {
        return inside;
    }
    beside(home)
        .filter(|beside| beside.is_file())
        .unwrap_or(inside)
}

#[cfg(test)]
mod tests;

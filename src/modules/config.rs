//! Startup file and history file locations.
use std::{env, fs, path::PathBuf};

fn home_file(name: &str) -> Option<PathBuf> {
    env::var_os("HOME").map(|h| PathBuf::from(h).join(name))
}

pub fn history_path() -> Option<PathBuf> {
    home_file(".rustyshell_history")
}

/// Lines of ~/.rustyshellrc, or nothing if the file does not exist.
pub fn startup_lines() -> Vec<String> {
    home_file(".rustyshellrc")
        .and_then(|p| fs::read_to_string(p).ok())
        .map(|s| s.lines().map(str::to_string).collect())
        .unwrap_or_default()
}

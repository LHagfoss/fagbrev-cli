//! Where this machine's Fagbrev data lives.

use std::{env, path::PathBuf};

use anyhow::{Context, Result};
use directories::ProjectDirs;

/// The OS application-data directory. The `fagbrev-mcp` name predates the CLI
/// and stays: existing logins and drafts live there.
pub fn data_dir() -> Result<PathBuf> {
    if let Some(directory) = env::var_os("FAGBREV_DATA_DIR").filter(|value| !value.is_empty()) {
        return std::path::absolute(PathBuf::from(directory))
            .context("FAGBREV_DATA_DIR is not a usable path");
    }
    Ok(ProjectDirs::from("io", "fagbrev", "fagbrev-mcp")
        .context("could not determine an OS application-data directory")?
        .data_dir()
        .to_path_buf())
}

pub fn profile_dir() -> Result<PathBuf> {
    Ok(data_dir()?.join("browser-profile"))
}

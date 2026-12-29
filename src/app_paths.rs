//! Platform-specific application data locations.
//!
//! Windows keeps the historical layout `%LOCALAPPDATA%\comichut`.
//! Linux and other Unix systems use the XDG base directory
//! (`$XDG_DATA_HOME/comichut`, defaulting to `~/.local/share/comichut`).

use std::path::PathBuf;

/// Returns the per-user application data directory for comichut.
pub fn data_dir() -> Option<PathBuf> {
    if cfg!(windows) {
        return std::env::var_os("LOCALAPPDATA")
            .filter(|value| !value.is_empty())
            .map(|base| PathBuf::from(base).join("comichut"));
    }
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME").filter(|value| !value.is_empty()) {
        return Some(PathBuf::from(xdg).join("comichut"));
    }
    std::env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .map(|home| {
            PathBuf::from(home)
                .join(".local")
                .join("share")
                .join("comichut")
        })
}

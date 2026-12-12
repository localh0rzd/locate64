//! The file that remembers the Details column widths the user dragged
//! (`column-widths.json` next to the config file).

use crate::fsio::write_atomic;
use crate::render::DraggedWidths;
use std::path::{Path, PathBuf};

fn file(config_dir: &Path) -> PathBuf {
    config_dir.join("column-widths.json")
}

/// The dragged widths stored in `config_dir`; a missing or unreadable file,
/// and widths that are not finite and positive, are left out.
pub fn load(config_dir: &Path) -> DraggedWidths {
    let mut widths: DraggedWidths = std::fs::read_to_string(file(config_dir))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    widths.retain(|_, w| w.is_finite() && *w > 0.0);
    widths
}

/// Stores `widths` in `config_dir`.
pub fn store(config_dir: &Path, widths: &DraggedWidths) -> std::io::Result<()> {
    let text = serde_json::to_string(widths).map_err(std::io::Error::other)?;
    write_atomic(&file(config_dir), text.as_bytes())
}

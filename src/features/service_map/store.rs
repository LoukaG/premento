//! Saved service maps: one JSON file per map in the config folder (they are user data, not a
//! cache).

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::Result;

use super::graph::ServiceMap;
use crate::core::paths::app_config_dir;

/// Where the app keeps its maps.
pub fn maps_dir() -> PathBuf {
    app_config_dir().join("maps")
}

fn path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.json"))
}

/// Every map saved in `dir`, sorted by name. Files that do not parse are skipped.
pub fn load_all(dir: &Path) -> Vec<ServiceMap> {
    let Ok(entries) = std::fs::read_dir(dir) else { return vec![] };
    let mut maps: Vec<ServiceMap> = entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| serde_json::from_str(&std::fs::read_to_string(e.path()).ok()?).ok())
        .filter(|m: &ServiceMap| !m.id.is_empty())
        .collect();
    maps.sort_by_key(|m| m.name.to_ascii_lowercase());
    maps
}

pub fn save(dir: &Path, map: &ServiceMap) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    std::fs::write(path(dir, &map.id), serde_json::to_string_pretty(map)?)?;
    Ok(())
}

/// Deletes the map `id`; one whose file is already gone counts as deleted.
pub fn delete(dir: &Path, id: &str) -> Result<()> {
    match std::fs::remove_file(path(dir, id)) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

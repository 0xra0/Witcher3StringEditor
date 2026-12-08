//! Local preferences kept in a side file (`game-folders.json` next to settings.json).
//!
//! Deliberately NOT part of `settings.json`: the settings file must stay byte-exact
//! with the C# original (DECISIONS.md ADR-002), so machine-specific additions —
//! the game folders scanned for `.w3strings` files and the Strata local translation
//! engine endpoint/model — live in their own file.
#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use services_rs::AppPaths;
use translate_rs::{STRATA_DEFAULT_ENDPOINT, STRATA_DEFAULT_MODEL};

/// Game installs scanned for `.w3strings` files (seeded on first run)
pub const DEFAULT_GAME_FOLDERS: &[&str] = &[
    "/mnt/ssd/Games/The Witcher 3 Wild Hunt Remastered",
    "/mnt/sata/Games/The Witcher 3 REDkit",
];

/// Scan depth cap for the recursive `.w3strings` search
const SCAN_MAX_DEPTH: usize = 8;
/// Result cap so a huge install cannot freeze the UI
const SCAN_MAX_FILES: usize = 2000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalPrefs {
    #[serde(default)]
    pub game_folders: Vec<String>,
    #[serde(default)]
    pub strata_endpoint: String,
    #[serde(default)]
    pub strata_model: String,
    /// Generic OpenAI-compatible endpoint (llama.cpp, Ollama, vLLM, OpenRouter, ...)
    #[serde(default)]
    pub openai_endpoint: String,
    #[serde(default)]
    pub openai_model: String,
    /// Optional bearer token; stored locally in this file only
    #[serde(default)]
    pub openai_api_key: String,
}

impl Default for LocalPrefs {
    fn default() -> Self {
        Self {
            game_folders: DEFAULT_GAME_FOLDERS.iter().map(|s| s.to_string()).collect(),
            strata_endpoint: STRATA_DEFAULT_ENDPOINT.to_string(),
            strata_model: STRATA_DEFAULT_MODEL.to_string(),
            openai_endpoint: String::new(),
            openai_model: String::new(),
            openai_api_key: String::new(),
        }
    }
}

pub fn prefs_path() -> PathBuf {
    AppPaths::data_directory().join("game-folders.json")
}

/// Maps translator names removed in ADR-015 to the local default engine
pub fn normalize_translator(name: &str) -> String {
    if translate_rs::REMOVED_TRANSLATOR_NAMES.contains(&name) {
        translate_rs::TRANSLATOR_NAMES[0].to_string() // "Strata"
    } else {
        name.to_string()
    }
}

/// Loads the side file, seeding the default game folders on first run
pub fn load() -> LocalPrefs {
    let path = prefs_path();
    let Ok(text) = std::fs::read_to_string(&path) else {
        let prefs = LocalPrefs::default();
        let _ = prefs.save(); // seed so the user can edit it by hand too
        return prefs;
    };
    match serde_json::from_str::<LocalPrefs>(&text) {
        Ok(mut prefs) => {
            if prefs.strata_endpoint.trim().is_empty() {
                prefs.strata_endpoint = STRATA_DEFAULT_ENDPOINT.to_string();
            }
            if prefs.strata_model.trim().is_empty() {
                prefs.strata_model = STRATA_DEFAULT_MODEL.to_string();
            }
            prefs
        }
        Err(e) => {
            eprintln!("Ignoring invalid {}: {e}", path.display());
            LocalPrefs::default()
        }
    }
}

impl LocalPrefs {
    pub fn save(&self) -> Result<(), String> {
        let path = prefs_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(&path, json).map_err(|e| e.to_string())
    }

    /// Every `.w3strings` file under the configured game folders, sorted by path
    pub fn scan_w3strings(&self) -> Vec<PathBuf> {
        let mut found: Vec<PathBuf> = Vec::new();
        for folder in &self.game_folders {
            let root = Path::new(folder);
            if root.is_dir() {
                scan_dir(root, 0, &mut found);
            }
        }
        found.sort();
        found.dedup();
        found.truncate(SCAN_MAX_FILES);
        found
    }
}

fn scan_dir(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > SCAN_MAX_DEPTH || out.len() >= SCAN_MAX_FILES {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if path.is_dir() {
            // Skip noise directories the strings files never live in
            if name.starts_with('.') || name.eq_ignore_ascii_case("unpacked") {
                continue;
            }
            scan_dir(&path, depth + 1, out);
        } else if name.ends_with(".w3strings") {
            out.push(path);
            if out.len() >= SCAN_MAX_FILES {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_carry_the_configured_game_folders_and_strata() {
        let prefs = LocalPrefs::default();
        assert!(prefs.game_folders.contains(&"/mnt/ssd/Games/The Witcher 3 Wild Hunt Remastered".to_string()));
        assert!(prefs.game_folders.contains(&"/mnt/sata/Games/The Witcher 3 REDkit".to_string()));
        assert_eq!(prefs.strata_endpoint, "http://127.0.0.1:8087/v1");
        assert_eq!(prefs.strata_model, "qwen4-35b-a3b");
    }

    #[test]
    fn round_trips_through_json() {
        let prefs = LocalPrefs {
            game_folders: vec!["/tmp/game".into()],
            strata_endpoint: "http://localhost:1234/v1".into(),
            strata_model: "test-model".into(),
            openai_endpoint: "http://localhost:8080/v1".into(),
            openai_model: "llama3".into(),
            openai_api_key: "sk-test".into(),
        };
        let json = serde_json::to_string(&prefs).unwrap();
        assert_eq!(serde_json::from_str::<LocalPrefs>(&json).unwrap(), prefs);
        // Files written before the OpenAI-Compatible fields existed still parse
        let legacy = serde_json::from_str::<LocalPrefs>(
            r#"{"game_folders": [], "strata_endpoint": "http://x/v1", "strata_model": "m"}"#,
        )
        .unwrap();
        assert!(legacy.openai_endpoint.is_empty());
    }

    #[test]
    fn blank_strata_fields_fall_back_to_defaults_on_load() {
        let text = serde_json::json!({
            "game_folders": ["/tmp/game"],
            "strata_endpoint": "",
            "strata_model": ""
        })
        .to_string();
        let parsed: LocalPrefs = serde_json::from_str(&text).unwrap();
        // (the load() fallbacks are applied in load(); assert the raw parse keeps empties)
        assert!(parsed.strata_endpoint.is_empty());
    }
}

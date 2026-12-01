//! Durable conversation records, with background loading and Codex ID discovery.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use eframe::egui;
use serde::{Deserialize, Serialize};

use crate::features::providers::{
    ProviderConfig,
    session::{Agent, find_codex_session},
};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SavedSession {
    pub pr_key: String,
    pub provider: ProviderConfig,
    pub model: Option<String>,
    pub dir: PathBuf,
    pub created_at: i64,
    pub session_id: Option<String>,
    pub resume_options: Option<Vec<String>>,
    pub codex_home: Option<PathBuf>,
    /// Set only after the terminal process has successfully been launched.
    pub launched: bool,
    #[serde(skip)]
    pub capture_error: Option<String>,
}

impl SavedSession {
    pub fn label(&self) -> String {
        self.provider.label(self.model.as_deref())
    }

    pub fn can_resume(&self) -> bool {
        self.launched && self.session_id.is_some() && self.resume_options.is_some()
    }

    pub fn save(&self) -> Result<()> {
        let path = self.dir.join("session.json");
        let temp = self.dir.join(format!(".session-{}.tmp", uuid::Uuid::new_v4()));
        std::fs::write(&temp, serde_json::to_vec_pretty(self)?)
            .with_context(|| format!("Saving conversation to {}", path.display()))?;
        let result =
            std::fs::rename(&temp, &path).with_context(|| format!("Saving conversation to {}", path.display()));
        if result.is_err() {
            let _ = std::fs::remove_file(temp);
        }
        result
    }
}

struct Loaded {
    key: String,
    result: Result<Vec<SavedSession>>,
}

pub struct History {
    pub records: HashMap<String, Vec<SavedSession>>,
    pub errors: HashMap<String, String>,
    refreshed: HashMap<String, Instant>,
    loading: HashSet<String>,
    tx: Sender<Loaded>,
    rx: Receiver<Loaded>,
}

impl Default for History {
    fn default() -> Self {
        let (tx, rx) = channel();
        Self {
            records: HashMap::new(),
            errors: HashMap::new(),
            refreshed: HashMap::new(),
            loading: HashSet::new(),
            tx,
            rx,
        }
    }
}

impl History {
    pub fn invalidate(&mut self, key: &str) {
        self.refreshed.remove(key);
    }

    /// Called for the visible PR. Disk I/O and native session discovery stay off the UI thread.
    pub fn refresh(&mut self, ctx: &egui::Context, key: &str) {
        while let Ok(Loaded { key, result }) = self.rx.try_recv() {
            self.loading.remove(&key);
            match result {
                Ok(records) => {
                    self.records.insert(key.clone(), records);
                    self.errors.remove(&key);
                }
                Err(e) => {
                    self.errors.insert(key, format!("Could not load saved conversations: {e:#}"));
                }
            }
        }
        ctx.request_repaint_after(Duration::from_secs(2));
        if self.loading.contains(key) || self.refreshed.get(key).is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
            return;
        }
        self.loading.insert(key.to_owned());
        self.refreshed.insert(key.to_owned(), Instant::now());
        let (key, tx, ctx) = (key.to_owned(), self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let result = load(&super::session::folder(&key), &key);
            let _ = tx.send(Loaded { key, result });
            ctx.request_repaint();
        });
    }
}

fn load(folder: &Path, key: &str) -> Result<Vec<SavedSession>> {
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(e.into()),
    };
    let mut records = vec![];
    for entry in entries {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let path = entry.path().join("session.json");
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        };
        let mut record: SavedSession =
            serde_json::from_slice(&bytes).with_context(|| format!("Reading {}", path.display()))?;
        if record.pr_key != key || (record.dir != entry.path() && record.dir != std::fs::canonicalize(entry.path())?) {
            continue;
        }
        if record.launched
            && record.session_id.is_none()
            && record.resume_options.is_some()
            && Agent::for_provider(&record.provider) == Some(Agent::Codex)
            && let Some(home) = &record.codex_home
        {
            match find_codex_session(home, &record.dir, record.created_at) {
                Ok(Some(id)) => {
                    record.session_id = Some(id);
                    record.save()?;
                }
                Ok(None) => {}
                Err(e) => record.capture_error = Some(format!("Could not capture session ID: {e:#}")),
            }
        }
        records.push(record);
    }
    records.sort_by(|a, b| b.created_at.cmp(&a.created_at).then_with(|| b.dir.cmp(&a.dir)));
    Ok(records)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::providers::config::default_providers;

    #[test]
    fn history_survives_reload_and_keeps_previous_conversations() {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let mut record = SavedSession {
            pr_key: "owner/repo#12".into(),
            provider: default_providers().remove(0),
            model: Some("haiku".into()),
            dir: root.join("one"),
            created_at: 1,
            session_id: Some(uuid::Uuid::new_v4().to_string()),
            resume_options: Some(vec![]),
            codex_home: None,
            launched: true,
            capture_error: None,
        };
        std::fs::create_dir_all(&record.dir).unwrap();
        record.save().unwrap();
        let first_id = record.session_id.clone();
        record.dir = root.join("two");
        record.created_at = 2;
        record.launched = false;
        std::fs::create_dir_all(&record.dir).unwrap();
        record.save().unwrap();
        let restored = load(&root, &record.pr_key).unwrap();
        assert_eq!(restored.len(), 2);
        assert!(!restored[0].can_resume(), "A failed/unstarted launch is not resumable");
        assert!(restored[1].can_resume());
        assert_eq!(restored[1].session_id, first_id);
        assert_eq!(restored[1].model.as_deref(), Some("haiku"));
        assert!(load(&root, "another/pr#12").unwrap().is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn discovers_and_persists_codex_id_after_app_restart() {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let folder = root.join("ask");
        let record = SavedSession {
            pr_key: "owner/repo#12".into(),
            provider: default_providers().remove(1),
            model: None,
            dir: folder.join("conversation"),
            created_at: 1,
            session_id: None,
            resume_options: Some(vec!["--sandbox".into(), "read-only".into()]),
            codex_home: Some(root.join("codex")),
            launched: true,
            capture_error: None,
        };
        std::fs::create_dir_all(&record.dir).unwrap();
        record.save().unwrap();
        assert!(!load(&folder, &record.pr_key).unwrap()[0].can_resume());
        let day = root.join("codex/sessions/2026/12/01");
        std::fs::create_dir_all(&day).unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        std::fs::write(
            day.join("session.jsonl"),
            serde_json::json!({
                "type":"session_meta", "payload": {"id": id, "cwd": record.dir, "source":"cli"}
            })
            .to_string()
                + "\n",
        )
        .unwrap();
        let restored = load(&folder, &record.pr_key).unwrap().remove(0);
        assert_eq!(restored.session_id.as_ref(), Some(&id));
        assert!(restored.can_resume());
        // Once captured, resuming no longer depends on discovering native logs again.
        std::fs::remove_dir_all(root.join("codex")).unwrap();
        assert_eq!(load(&folder, &record.pr_key).unwrap()[0].session_id.as_ref(), Some(&id));
        std::fs::remove_dir_all(root).unwrap();
    }
}

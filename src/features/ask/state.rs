//! Ask sessions per PR: being prepared, running in the embedded terminal, or failed.

use std::collections::HashMap;
use std::path::PathBuf;

use anyhow::Result;
use chrono::Local;
use eframe::egui;

use super::history::History;
use super::session::{self, Session};
use super::view::Launch;
use crate::features::analysis::StoredAnalysis;
use crate::features::providers::Selection;
use crate::features::pull_requests::PullRequest;
use crate::features::terminal::Terminal;

/// State of the Ask tab's embedded terminal for one PR.
pub enum AskState {
    Preparing(String),
    Running { label: String, dir: PathBuf, term: Terminal },
    Failed(String),
}

/// A prepared Ask session; `external` when it goes to a separate terminal app.
pub struct Ready {
    pub key: String,
    session: Result<Session>,
    external: bool,
    request_id: String,
}

#[derive(Default)]
pub struct AskSessions {
    pub sessions: HashMap<String, AskState>,
    /// Status of the last "Open in Terminal app" per PR.
    pub notes: HashMap<String, String>,
    pub history: History,
    requests: HashMap<String, String>,
}

impl AskSessions {
    /// Prepares the PR's Ask folder in the background, then (in [`Self::on_ready`]) starts the
    /// session in the embedded terminal or, with `external`, in a separate terminal app.
    pub fn start(
        &mut self,
        selection: Selection,
        pr: &PullRequest,
        review: &StoredAnalysis,
        launch: Launch,
        max_diff: usize,
        emit: impl FnOnce(Ready) + Send + 'static,
    ) {
        let key = pr.key();
        let Selection { provider, model, label } = selection;
        let (external, saved) = match launch {
            Launch::Here => (false, None),
            Launch::TerminalApp => (true, None),
            Launch::Resume { session, external } => (external, Some(session)),
        };
        let label = saved.as_ref().map_or(label, |s| s.label());
        let request_id = uuid::Uuid::new_v4().to_string();
        // Only embedded preparations replace each other. External launches are independent.
        if !external {
            self.requests.insert(key.clone(), request_id.clone());
        }
        if external {
            self.notes.insert(key.clone(), format!("Opening {label} in a terminal app…"));
        } else {
            self.sessions.insert(key.clone(), AskState::Preparing(label));
        }
        let (pr, review) = (pr.clone(), review.clone());
        std::thread::spawn(move || {
            let session = match saved {
                Some(saved) => session::resume(&saved, &key),
                None => session::prepare(&provider, model.as_deref(), &pr, &review, max_diff),
            };
            emit(Ready { key, session, external, request_id });
        });
    }

    /// `pr` is the PR the session is for, if it is still listed.
    pub fn on_ready(&mut self, ctx: &egui::Context, ready: Ready, pr: Option<&PullRequest>, terminal: &[String]) {
        let Ready { key, session, external, request_id } = ready;
        if external {
            let note = session
                .and_then(|mut s| {
                    let pr = pr.ok_or_else(|| anyhow::anyhow!("PR {key} is no longer listed"))?;
                    s.saved.save()?;
                    session::open_external(&s, pr, terminal)?;
                    s.saved.launched = true;
                    if let Err(e) = s.saved.save() {
                        return Ok(format!("{} opened, but its launch status could not be saved: {e:#}", s.label));
                    }
                    Ok(format!("{} opened in a terminal app at {}.", s.label, Local::now().format("%H:%M")))
                })
                .unwrap_or_else(|e| format!("Could not open a terminal app: {e:#}"));
            self.history.invalidate(&key);
            self.notes.insert(key, note);
            return;
        }
        // Started, then ended or restarted before it was ready: ignore the stale result.
        if self.requests.get(&key) != Some(&request_id)
            || !matches!(self.sessions.get(&key), Some(AskState::Preparing(_)))
        {
            return;
        }
        let state = session
            .and_then(|mut s| {
                s.saved.save()?;
                let term = Terminal::spawn(ctx, &s.program, s.args, &s.dir)?;
                s.saved.launched = true;
                s.saved.save()?;
                term.request_focus(ctx);
                Ok(AskState::Running { label: s.label, dir: s.dir, term })
            })
            .unwrap_or_else(|e| AskState::Failed(format!("{e:#}")));
        self.history.invalidate(&key);
        self.sessions.insert(key, state);
    }

    /// Processes the output of every running terminal, including ones not on screen.
    pub fn pump(&mut self, ctx: &egui::Context) {
        for state in self.sessions.values_mut() {
            if let AskState::Running { term, .. } = state {
                term.pump(ctx);
            }
        }
        // Capture IDs even when the terminal is hidden or runs in an external app.
        let keys: std::collections::HashSet<_> = self.sessions.keys().chain(self.notes.keys()).cloned().collect();
        for key in keys {
            self.history.refresh(ctx, &key);
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::super::history::SavedSession;
    use super::*;
    use crate::features::providers::config::default_providers;
    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, Instant};

    struct Fixture {
        root: PathBuf,
        saved: SavedSession,
    }

    impl Fixture {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!("memento's test {}", uuid::Uuid::new_v4()));
            let dir = root.join("conversation");
            std::fs::create_dir_all(&dir).unwrap();
            let command = root.join("claude");
            std::fs::write(&command, "#!/bin/sh\nprintf '%s\\n' \"$@\" > args.txt\n").unwrap();
            std::fs::set_permissions(&command, std::fs::Permissions::from_mode(0o755)).unwrap();
            let mut provider = default_providers().remove(0);
            provider.command = command.to_string_lossy().into_owned();
            let saved = SavedSession {
                pr_key: "owner/repo#1".into(),
                provider,
                model: Some("haiku".into()),
                dir,
                created_at: 1,
                session_id: Some(uuid::Uuid::new_v4().to_string()),
                resume_options: Some(vec!["--model".into(), "haiku".into()]),
                codex_home: None,
                launched: true,
                capture_error: None,
            };
            Self { root, saved }
        }

        fn wait_for_args(&self) -> String {
            let start = Instant::now();
            loop {
                if let Ok(args) = std::fs::read_to_string(self.saved.dir.join("args.txt"))
                    && args.ends_with('\n')
                {
                    return args;
                }
                assert!(start.elapsed() < Duration::from_secs(5), "CLI did not run");
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn ready(session: Session, external: bool, request_id: &str) -> Ready {
        Ready { key: session.saved.pr_key.clone(), session: Ok(session), external, request_id: request_id.into() }
    }

    #[test]
    fn resumes_saved_conversation_in_embedded_and_external_terminals() {
        for external in [false, true] {
            let fixture = Fixture::new();
            fixture.saved.save().unwrap();
            // Re-read from disk to exercise the same path as restarting the app.
            let restored: SavedSession =
                serde_json::from_slice(&std::fs::read(fixture.saved.dir.join("session.json")).unwrap()).unwrap();
            let session = session::resume(&restored, &restored.pr_key).unwrap();
            let mut asks = AskSessions::default();
            asks.requests.insert(restored.pr_key.clone(), "current".into());
            asks.sessions.insert(restored.pr_key.clone(), AskState::Preparing(restored.label()));
            let pr = PullRequest { repo: "owner/repo".into(), number: 1, ..Default::default() };
            asks.on_ready(
                &egui::Context::default(),
                ready(session, external, "current"),
                Some(&pr),
                &["/bin/bash".into(), "{script}".into()],
            );
            let args = fixture.wait_for_args();
            assert_eq!(args, format!("--model\nhaiku\n--resume\n{}\n", restored.session_id.unwrap()));
            assert!(fixture.saved.dir.join("session.json").exists());
        }
    }

    #[test]
    fn failed_launch_is_not_resumable_and_stale_preparation_is_ignored() {
        let fixture = Fixture::new();
        let ctx = egui::Context::default();
        let mut asks = AskSessions::default();
        asks.requests.insert(fixture.saved.pr_key.clone(), "current".into());
        asks.sessions.insert(fixture.saved.pr_key.clone(), AskState::Preparing(fixture.saved.label()));
        let stale = session::resume(&fixture.saved, &fixture.saved.pr_key).unwrap();
        asks.on_ready(&ctx, ready(stale, false, "old"), None, &[]);
        assert!(!fixture.saved.dir.join("session.json").exists());
        let mut failing = session::resume(&fixture.saved, &fixture.saved.pr_key).unwrap();
        failing.program = fixture.root.join("nonexistent-program");
        failing.saved.launched = false;
        asks.on_ready(&ctx, ready(failing, false, "current"), None, &[]);
        let saved: SavedSession =
            serde_json::from_slice(&std::fs::read(fixture.saved.dir.join("session.json")).unwrap()).unwrap();
        assert!(!saved.can_resume());
        assert!(matches!(asks.sessions.get(&saved.pr_key), Some(AskState::Failed(_))));
    }
}

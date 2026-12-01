//! The Ask tab: start, show and control the Ask session of the selected PR.

use eframe::egui::{self, Align, Layout, RichText, Sense, vec2};

use super::history::SavedSession;
use super::session;
use super::state::{AskSessions, AskState};
use crate::features::providers::ProviderPicker;
use crate::ui::blocks::banner;
use crate::ui::theme::{pal, severity_color};
use crate::ui::widgets::{body, card, ghost_button, muted, primary_button, section_title};

/// Where the user asked to start a session.
#[derive(Clone)]
pub enum Launch {
    Here,
    TerminalApp,
    Resume { session: Box<SavedSession>, external: bool },
}

/// Draws the tab for PR `key`. Ending a session and showing its folder are handled here;
/// starting one is returned, since the app runs the background work.
pub fn show(ui: &mut egui::Ui, asks: &mut AskSessions, picker: &ProviderPicker, key: &str) -> Option<Launch> {
    asks.history.refresh(ui.ctx(), key);
    let p = pal(ui);
    let provider = picker.provider();
    let label = picker.selection().label;
    let can_start = provider.supports_chat() && picker.is_available();
    let unsupported = (!provider.supports_chat()).then(|| {
        format!(
            "{} can't be used for questions. Pick Claude Code or Codex above, or set `chat_args` for it in config.toml.",
            provider.name
        )
    });

    #[derive(PartialEq)]
    enum Action {
        None,
        Start,
        External,
        End,
        Reveal,
    }
    let mut action = Action::None;
    ui.add_space(4.0);

    if let Some(error) = asks.history.errors.get(key) {
        banner(ui, error);
    }
    let busy = match asks.sessions.get(key) {
        Some(AskState::Preparing(_)) => true,
        Some(AskState::Running { term, .. }) => term.exit().is_none(),
        _ => false,
    };
    if let Some(launch) =
        show_history(ui, asks.history.records.get(key).map(Vec::as_slice).unwrap_or_default(), busy, key)
    {
        return Some(launch);
    }

    match asks.sessions.get_mut(key) {
        Some(AskState::Running { label: running, dir, term }) => {
            ui.horizontal(|ui| {
                let (dot, status) = match term.exit() {
                    None => (severity_color("low"), "running".to_owned()),
                    Some(Some(code)) => (p.faint, format!("ended (exit code {code})")),
                    Some(None) => (p.faint, "ended".to_owned()),
                };
                let (r, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 4.0, dot);
                ui.label(RichText::new(running.as_str()).strong().color(p.text));
                ui.label(muted(ui, status));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ghost_button(ui, "End").on_hover_text("Stop the session").clicked() {
                        action = Action::End;
                    }
                    let restart = ui.add_enabled_ui(can_start, |ui| {
                        ghost_button(ui, "Start new").on_hover_text(format!("Start a new session with {label}"))
                    });
                    if restart.inner.clicked() {
                        action = Action::Start;
                    }
                    if ghost_button(ui, "Show folder").on_hover_text(dir.display().to_string()).clicked() {
                        action = Action::Reveal;
                    }
                    if ghost_button(ui, "Open in Terminal app  ↗").clicked() {
                        action = Action::External;
                    }
                });
            });
            if let Some(note) = asks.notes.get(key) {
                ui.label(muted(ui, note).size(12.0));
            }
            ui.add_space(4.0);
            term.show(ui);
        }
        state => {
            let preparing = matches!(state, Some(AskState::Preparing(_)));
            card(ui, |ui| {
                section_title(ui, "Ask about this PR");
                body(
                    ui,
                    &format!(
                        "Starts {label} here, in a folder holding this PR (description, commits, discussion \
and diff, fetched now) and this review, so you can ask questions about it."
                    ),
                );
                ui.add_space(6.0);
                if let Some(msg) = &unsupported {
                    ui.label(muted(ui, msg));
                    ui.add_space(4.0);
                }
                ui.horizontal(|ui| {
                    if primary_button(ui, &format!("💬  Start new {label}"), can_start && !preparing).clicked() {
                        action = Action::Start;
                    }
                    let external = ui.add_enabled_ui(can_start, |ui| ghost_button(ui, "Open in Terminal app  ↗"));
                    if external.inner.clicked() {
                        action = Action::External;
                    }
                });
                if let Some(note) = asks.notes.get(key) {
                    ui.label(muted(ui, note).size(12.0));
                }
            });
            match state {
                Some(AskState::Preparing(label)) => {
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(16.0).color(p.accent_text));
                        ui.label(RichText::new(format!("Fetching the PR and starting {label}…")).color(p.text));
                    });
                }
                Some(AskState::Failed(err)) => {
                    ui.add_space(8.0);
                    banner(ui, err);
                }
                _ => {}
            }
        }
    }

    match action {
        Action::Start => return Some(Launch::Here),
        Action::External => return Some(Launch::TerminalApp),
        Action::End => {
            asks.sessions.remove(key);
        }
        Action::Reveal => {
            let dir = match asks.sessions.get(key) {
                Some(AskState::Running { dir, .. }) => dir.clone(),
                _ => session::folder(key),
            };
            session::reveal(&dir);
        }
        Action::None => {}
    }
    None
}

fn show_history(ui: &mut egui::Ui, records: &[SavedSession], busy: bool, key: &str) -> Option<Launch> {
    let mut resume = None;
    if !records.is_empty() {
        egui::CollapsingHeader::new(format!("Saved conversations ({})", records.len()))
            .id_salt(("ask-history", key))
            .default_open(!busy)
            .show(ui, |ui| {
                egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                    for record in records {
                        ui.push_id(&record.dir, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new(record.label()).strong());
                                if let Some(date) = chrono::DateTime::from_timestamp(record.created_at, 0) {
                                    ui.label(muted(
                                        ui,
                                        date.with_timezone(&chrono::Local).format("%b %d, %Y %H:%M:%S").to_string(),
                                    ));
                                }
                                let available = record.can_resume() && !busy;
                                if ui.add_enabled_ui(available, |ui| ghost_button(ui, "Resume")).inner.clicked() {
                                    resume =
                                        Some(Launch::Resume { session: Box::new(record.clone()), external: false });
                                }
                                if ui
                                    .add_enabled_ui(available, |ui| ghost_button(ui, "Resume in Terminal app"))
                                    .inner
                                    .clicked()
                                {
                                    resume = Some(Launch::Resume { session: Box::new(record.clone()), external: true });
                                }
                                if let Some(id) = &record.session_id {
                                    if ghost_button(ui, "Copy ID").on_hover_text(id).clicked() {
                                        ui.ctx().copy_text(id.clone());
                                    }
                                } else if record.resume_options.is_none() {
                                    ui.label(muted(ui, "Resume unavailable for this command"));
                                } else {
                                    ui.label(muted(ui, "Session ID not available yet"));
                                }
                                if !record.launched {
                                    ui.label(muted(ui, "Launch did not complete"));
                                }
                            });
                            if let Some(error) = &record.capture_error {
                                ui.label(muted(ui, error));
                            }
                        });
                    }
                });
                if busy {
                    ui.label(muted(ui, "End the running session before resuming a saved conversation."));
                }
            });
    }
    resume
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::providers::config::default_providers;
    use egui_kittest::{Harness, kittest::Queryable};

    fn saved() -> SavedSession {
        SavedSession {
            pr_key: "owner/repo#1".into(),
            provider: default_providers().remove(0),
            model: Some("haiku".into()),
            dir: "/example/conversation".into(),
            created_at: 1_796_148_000,
            session_id: Some(uuid::Uuid::new_v4().to_string()),
            resume_options: Some(vec![]),
            codex_home: None,
            launched: true,
            capture_error: None,
        }
    }

    #[test]
    fn history_actions_return_the_selected_conversation() {
        for (label, external) in [("Resume", false), ("Resume in Terminal app", true)] {
            let record = saved();
            let expected_id = record.session_id.clone();
            let mut h = Harness::builder()
                .with_size(vec2(1000.0, 400.0))
                .with_context_setup(crate::ui::theme::install)
                .build_ui_state(
                    |ui, selected: &mut Option<Launch>| {
                        if let Some(launch) = show_history(ui, std::slice::from_ref(&record), false, &record.pr_key) {
                            *selected = Some(launch);
                        }
                    },
                    None,
                );
            h.get_by_label(label).click();
            h.run();
            let Some(Launch::Resume { session, external: actual }) = h.state() else { panic!("Expected resume") };
            assert_eq!(*actual, external);
            assert_eq!(session.session_id, expected_id);
            assert_eq!(session.model.as_deref(), Some("haiku"));
        }
    }

    #[test]
    fn render_saved_conversations() {
        let Ok(dir) = std::env::var("MEMENTO_SNAPSHOT_DIR") else { return };
        for (theme, name) in [(egui::Theme::Dark, "dark"), (egui::Theme::Light, "light")] {
            let record = saved();
            let mut h = Harness::builder()
                .with_size(vec2(1000.0, 240.0))
                .with_theme(theme)
                .with_context_setup(crate::ui::theme::install)
                .wgpu()
                .build_ui(|ui| {
                    show_history(ui, std::slice::from_ref(&record), false, &record.pr_key);
                });
            h.run_steps(2);
            h.render().unwrap().save(format!("{dir}/{name}-saved-conversations.png")).unwrap();
        }
    }
}

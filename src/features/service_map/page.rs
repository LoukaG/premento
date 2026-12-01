//! Managing the service maps, in the settings: generating one from a folder, viewing, generating
//! again and deleting the saved ones.

use std::path::PathBuf;

use eframe::egui::{self, Align, Label, Layout, RichText};

use super::graph::ServiceMap;
use super::state::{Job, ServiceMaps};
use super::view;
use crate::core::format::ago_str;
use crate::features::providers::ProviderPicker;
use crate::ui::blocks::banner;
use crate::ui::theme::pal;
use crate::ui::widgets::{card, ghost_button, muted, primary_button};

/// What the page asks the app to do.
pub enum Action {
    /// Generate (or regenerate) the map of this folder.
    Generate(PathBuf),
    Cancel,
}

/// What the page shows.
#[derive(Debug, Clone, Default)]
pub struct State {
    /// Id of the map drawn in place of the list.
    pub viewing: Option<String>,
    /// Id of the map whose deletion waits for a confirmation.
    confirming: Option<String>,
}

impl State {
    pub fn viewed<'a>(&self, maps: &'a ServiceMaps) -> Option<&'a ServiceMap> {
        let id = self.viewing.as_ref()?;
        maps.maps.iter().find(|m| m.id == *id)
    }
}

fn pick_folder() -> Option<PathBuf> {
    rfd::FileDialog::new().set_title("Folder holding your repositories").pick_folder()
}

pub fn show(
    ui: &mut egui::Ui,
    state: &mut State,
    maps: &mut ServiceMaps,
    picker: &mut ProviderPicker,
) -> Option<Action> {
    if let Some(map) = state.viewed(maps) {
        if drawing(ui, map) {
            state.viewing = None;
        }
        return None;
    }

    let mut action = None;
    ui.label(muted(
        ui,
        "Pick a folder holding your repositories: the selected tool maps their services and connections. \
Changes here apply right away, without Save.",
    ));
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| picker.show(ui));
    ui.add_space(2.0);
    let blocked = blocked(maps, picker);
    let new = primary_button(ui, "  New map from folder…  ", blocked.is_none());
    if new.on_disabled_hover_text(blocked.unwrap_or_default()).clicked()
        && let Some(folder) = pick_folder()
    {
        action = Some(Action::Generate(folder));
    }
    ui.add_space(8.0);

    if let Some(job) = &maps.job {
        if progress(ui, job) {
            action = Some(Action::Cancel);
        }
        ui.add_space(4.0);
    }
    if let Some(err) = &maps.error {
        banner(ui, err);
        ui.add_space(4.0);
    }
    if maps.maps.is_empty() && maps.job.is_none() {
        empty_state(ui);
    }

    let mut delete = None;
    for map in &maps.maps {
        ui.push_id(&map.id, |ui| {
            let confirming = state.confirming.as_ref() == Some(&map.id);
            match map_card(ui, map, maps.regenerating(&map.id), blocked, confirming) {
                Some(Click::View) => state.viewing = Some(map.id.clone()),
                Some(Click::Regenerate) => action = Some(Action::Generate(map.folder.clone())),
                Some(Click::Delete) => state.confirming = Some(map.id.clone()),
                Some(Click::Keep) => state.confirming = None,
                Some(Click::ConfirmDelete) => delete = Some(map.id.clone()),
                None => {}
            }
        });
    }
    if let Some(id) = delete {
        state.confirming = None;
        maps.remove(&id);
    }
    action
}

/// Why no map can be generated now.
fn blocked(maps: &ServiceMaps, picker: &ProviderPicker) -> Option<&'static str> {
    if maps.job.is_some() {
        Some("A map is already being generated.")
    } else if !picker.is_available() {
        Some("The selected tool is not installed.")
    } else {
        None
    }
}

/// The running job; returns whether Cancel was clicked.
fn progress(ui: &mut egui::Ui, job: &Job) -> bool {
    let p = pal(ui);
    card(ui, |ui| {
        let cancel = ui
            .horizontal(|ui| {
                ui.spinner();
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let cancel = ghost_button(ui, "Cancel generation")
                        .on_hover_text(format!("Stop {} mapping the folder.", job.provider))
                        .clicked();
                    ui.label(RichText::new(format!("{}s", job.started.elapsed().as_secs())).color(p.faint));
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add(Label::new(RichText::new(&job.stage).color(p.accent_text)).truncate());
                    });
                    cancel
                })
                .inner
            })
            .inner;
        folder_line(ui, job.folder.display().to_string());
        cancel
    })
}

fn folder_line(ui: &mut egui::Ui, folder: String) {
    let color = pal(ui).muted;
    ui.add(Label::new(RichText::new(folder).monospace().size(11.5).color(color)).truncate());
}

enum Click {
    View,
    Regenerate,
    Delete,
    Keep,
    ConfirmDelete,
}

/// `blocked`: why no map can be generated now.
fn map_card(
    ui: &mut egui::Ui,
    map: &ServiceMap,
    regenerating: bool,
    blocked: Option<&'static str>,
    confirming: bool,
) -> Option<Click> {
    let p = pal(ui);
    let mut click = None;
    card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if confirming && !regenerating {
                    if ghost_button(ui, "Keep").clicked() {
                        click = Some(Click::Keep);
                    }
                    if ui.button(RichText::new("Confirm delete").color(p.danger)).clicked() {
                        click = Some(Click::ConfirmDelete);
                    }
                } else {
                    let delete = ui.add_enabled_ui(!regenerating, |ui| ghost_button(ui, "Delete")).inner;
                    if delete.on_disabled_hover_text("This map is being generated again.").clicked() {
                        click = Some(Click::Delete);
                    }
                    let blocked =
                        blocked.or_else(|| (!map.folder.is_dir()).then_some("The folder of this map no longer exists."));
                    let again = ui.add_enabled_ui(blocked.is_none(), |ui| ghost_button(ui, "⟳  Regenerate")).inner;
                    if again
                        .on_hover_text("Map the same folder again with the selected tool.")
                        .on_disabled_hover_text(blocked.unwrap_or_default())
                        .clicked()
                    {
                        click = Some(Click::Regenerate);
                    }
                    if ghost_button(ui, "View").clicked() {
                        click = Some(Click::View);
                    }
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(Label::new(RichText::new(&map.name).strong().color(p.text)).truncate());
                });
            });
        });
        ui.label(RichText::new(summary(map)).size(12.5).color(p.muted));
        folder_line(ui, map.folder.display().to_string());
    });
    click
}

/// E.g. "12 services · 14 connections · by Claude Code, 2d ago".
fn summary(map: &ServiceMap) -> String {
    let when = chrono::DateTime::from_timestamp(map.created_at, 0).map(|t| ago_str(&t.to_rfc3339()));
    format!(
        "{} services · {} connections · by {}{}",
        map.nodes.len(),
        map.edges.len(),
        map.provider,
        when.map(|w| format!(", {w}")).unwrap_or_default()
    )
}

/// One map; returns whether to go back to the list.
fn drawing(ui: &mut egui::Ui, map: &ServiceMap) -> bool {
    let p = pal(ui);
    let back = ui
        .horizontal(|ui| {
            let back = ghost_button(ui, "⬅  All maps").clicked();
            ui.label(RichText::new(&map.name).size(16.0).strong().color(p.text));
            ui.add(Label::new(RichText::new(summary(map)).size(12.5).color(p.muted)).truncate());
            back
        })
        .inner;
    ui.add_space(4.0);
    card(ui, |ui| view::draw(ui, map, &[]));
    for note in &map.notes {
        ui.label(muted(ui, format!("› {note}")).size(12.5));
    }
    back
}

fn empty_state(ui: &mut egui::Ui) {
    let p = pal(ui);
    ui.add_space(30.0);
    ui.vertical_centered(|ui| {
        ui.label(RichText::new("🗺").size(32.0).color(p.accent_text));
        ui.label(RichText::new("No service map yet").size(18.0).strong().color(p.text));
        ui.label(muted(ui, "A workspace holding your repos (subfolders or submodules) works best."));
    });
}

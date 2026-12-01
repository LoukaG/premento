//! The settings dialog.

use eframe::egui::{self, Align, DragValue, Frame, Id, Key, Layout, Margin, Modal, Modifiers, RichText, ScrollArea, vec2};

use super::state::{Settings, Tab};
use super::tool_form;
use crate::core::config::{Config, Theme};
use crate::features::providers::ProviderPicker;
use crate::features::service_map::{ServiceMaps, page};
use crate::ui::blocks::banner;
use crate::ui::theme::{self, pal};
use crate::ui::widgets::{card, ghost_button, muted, primary_button, segmented, tabs};

const WIDTH: f32 = 600.0;
const BODY_HEIGHT: f32 = 420.0;
/// Size while a service map is drawn.
const MAP_WIDTH: f32 = 1100.0;
const MAP_HEIGHT: f32 = 620.0;
const LABEL_WIDTH: f32 = 130.0;

/// What the dialog asks the app to do.
pub enum Outcome {
    /// The dialog ended, with this config saved.
    Saved(Config),
    /// The dialog ended. Edits are discarded.
    Closed,
    /// The dialog stays open.
    Map(page::Action),
}

pub fn show(
    ctx: &egui::Context,
    settings: &mut Settings,
    maps: &mut ServiceMaps,
    picker: &mut ProviderPicker,
) -> Option<Outcome> {
    let mut outcome = None;
    let drawing_map = settings.tab == Tab::Maps && settings.maps.viewed(maps).is_some();
    let (width, height) = if drawing_map { (MAP_WIDTH, MAP_HEIGHT) } else { (WIDTH, BODY_HEIGHT) };
    let modal = Modal::new(Id::unique("settings"))
        .frame(Frame::popup(&ctx.global_style()).inner_margin(Margin::same(20)))
        .show(ctx, |ui| {
            ui.set_width(width.min(ctx.content_rect().width() - 80.0));
            if header(ui) {
                outcome = Some(Outcome::Closed);
            }
            ui.add_space(8.0);
            let before = settings.tab;
            tabs(
                ui,
                &mut settings.tab,
                &[(Tab::General, "General"), (Tab::Tools, "Tools"), (Tab::Maps, "Service maps")],
            );
            if settings.tab != before {
                close_form(settings);
                settings.maps = page::State::default();
            }
            for error in [&settings.load_error, &settings.error].into_iter().flatten() {
                banner(ui, error);
            }
            if let Some(action) = body(ui, settings, maps, picker, height) {
                outcome = Some(Outcome::Map(action));
            }
            ui.add_space(8.0);
            if let Some(end) = footer(ui, settings) {
                outcome = Some(end);
            }
        });
    // A click outside does not close the dialog: it would lose the edits.
    let escaped = modal.is_top_modal
        && !modal.any_popup_open
        && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
    if escaped && outcome.is_none() {
        outcome = Some(Outcome::Closed);
    }
    outcome
}

/// The title; returns whether the dialog was closed.
fn header(ui: &mut egui::Ui) -> bool {
    let p = pal(ui);
    ui.horizontal(|ui| {
        ui.label(RichText::new("Settings").size(20.0).strong().color(p.text));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ghost_button(ui, "✖").on_hover_text("Close without saving").clicked()
        })
        .inner
    })
    .inner
}

fn body(
    ui: &mut egui::Ui,
    settings: &mut Settings,
    maps: &mut ServiceMaps,
    picker: &mut ProviderPicker,
    height: f32,
) -> Option<page::Action> {
    let mut action = None;
    let height = height.min(ui.ctx().content_rect().height() - 260.0);
    ScrollArea::vertical()
        .id_salt((settings.tab, settings.editing, settings.maps.viewed(maps).map(|m| m.id.clone())))
        .auto_shrink(false)
        .max_height(height)
        .min_scrolled_height(height)
        .show(ui, |ui| {
            // Leaves room for the floating scroll bar.
            ui.set_width(ui.available_width() - 10.0);
            // Maps are not in the config file: they work even when it can't be read.
            let enabled = settings.load_error.is_none() || settings.tab == Tab::Maps;
            ui.add_enabled_ui(enabled, |ui| match (settings.tab, settings.editing) {
                (Tab::General, _) => general(ui, settings),
                (Tab::Tools, None) => tools(ui, settings),
                (Tab::Tools, Some(i)) => {
                    if ghost_button(ui, "⬅  All tools").clicked() {
                        close_form(settings);
                    }
                    ui.add_space(4.0);
                    tool_form::show(ui, &mut settings.tools[i]);
                }
                (Tab::Maps, _) => action = page::show(ui, &mut settings.maps, maps, picker),
            });
        });
    action
}

fn close_form(settings: &mut Settings) {
    if let Some(i) = settings.editing.take() {
        settings.tools[i].check_installed();
    }
}

fn general(ui: &mut egui::Ui, settings: &mut Settings) {
    field(ui, "Theme", |ui| {
        let before = settings.config.theme;
        segmented(
            ui,
            &mut settings.config.theme,
            &[(Theme::System, "System"), (Theme::Light, "Light"), (Theme::Dark, "Dark")],
        );
        if settings.config.theme != before {
            ui.ctx().set_theme(theme::preference(settings.config.theme));
        }
    });
    field(ui, "Animations", |ui| {
        segmented(ui, &mut settings.config.animations, &[(true, "On"), (false, "Off")]);
        hint(ui, "The moving logo shown while no pull request is selected.");
    });
    field(ui, "Default tool", |ui| {
        let name = |i: usize| display_name(&settings.tools[i].name);
        let selected = settings.default_tool.map_or("First installed", name);
        let mut picked = settings.default_tool;
        egui::ComboBox::from_id_salt("settings-default-tool")
            .selected_text(selected)
            .width(ui.available_width())
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut picked, None, "First installed");
                for i in 0..settings.tools.len() {
                    ui.selectable_value(&mut picked, Some(i), name(i));
                }
            });
        settings.default_tool = picked;
    });
    let config = &mut settings.config;
    field(ui, "Timeout", |ui| {
        number(ui, DragValue::new(&mut config.timeout_secs).range(10..=86_400).suffix(" s"));
        hint(ui, "A tool still running after this is stopped.");
    });
    field(ui, "Max diff size", |ui| {
        number(
            ui,
            DragValue::new(&mut config.max_diff_chars).range(1_000..=10_000_000).speed(500).suffix(" characters"),
        );
        hint(ui, "The diff sent to the tool is cut beyond this.");
    });
    field(ui, "PRs per search", |ui| {
        number(ui, DragValue::new(&mut config.search_limit).range(1..=1_000));
        hint(ui, "Used from the next refresh.");
    });
    field(ui, "Terminal command", |ui| {
        tool_form::lines(ui, &mut settings.terminal, 3);
        hint(ui, "For Open in Terminal app. One argument per line, with {script}. Empty: the system's terminal.");
    });
}

fn number(ui: &mut egui::Ui, value: DragValue<'_>) {
    // A value out of range set by hand is kept until it is edited.
    ui.add(value.clamp_existing_to_range(false));
}

fn tools(ui: &mut egui::Ui, settings: &mut Settings) {
    let p = pal(ui);
    let (mut edit, mut remove) = (None, None);
    for (i, tool) in settings.tools.iter().enumerate() {
        ui.push_id(i, |ui| {
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ghost_button(ui, "✖").on_hover_text("Remove").clicked() {
                            remove = Some(i);
                        }
                        if ghost_button(ui, "Edit").clicked() {
                            edit = Some(i);
                        }
                        if !tool.installed && !tool.command.trim().is_empty() {
                            ui.label(RichText::new("not installed").size(12.0).color(p.faint));
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            let name = RichText::new(display_name(&tool.name)).strong().color(p.text);
                            ui.add(egui::Label::new(name).truncate());
                            let command = RichText::new(&tool.command).monospace().color(p.muted);
                            ui.add(egui::Label::new(command).truncate());
                        });
                    });
                });
            });
        });
    }
    if ghost_button(ui, "+  Add tool").clicked() {
        settings.add_tool();
    }
    if let Some(i) = edit {
        settings.editing = Some(i);
    }
    if let Some(i) = remove {
        settings.remove_tool(i);
    }
}

fn display_name(name: &str) -> &str {
    if name.trim().is_empty() { "(no name)" } else { name }
}

fn footer(ui: &mut egui::Ui, settings: &mut Settings) -> Option<Outcome> {
    let p = pal(ui);
    let mut outcome = None;
    ui.horizontal(|ui| {
        if ghost_button(ui, "Open config file").on_hover_text("Open config.toml in a text editor").clicked() {
            settings.open_file();
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if primary_button(ui, "  Save  ", settings.can_save()).clicked() {
                outcome = settings.save().map(Outcome::Saved);
            }
            if ghost_button(ui, "Cancel").clicked() {
                outcome = Some(Outcome::Closed);
            }
            if let Some(problem) = settings.problem() {
                ui.add(egui::Label::new(RichText::new(problem).size(12.0).color(p.danger)).truncate());
            }
        });
    });
    outcome
}

/// A labelled row of the form.
pub fn field(ui: &mut egui::Ui, label: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(vec2(LABEL_WIDTH, 30.0), Layout::left_to_right(Align::Center), |ui| {
            ui.set_min_width(LABEL_WIDTH);
            ui.label(muted(ui, label));
        });
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            add(ui);
        });
    });
    ui.add_space(4.0);
}

pub fn hint(ui: &mut egui::Ui, text: &str) {
    let color = pal(ui).faint;
    ui.label(RichText::new(text).size(12.0).color(color));
}

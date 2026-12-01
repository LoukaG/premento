//! The form for one tool.

use eframe::egui::{self, TextEdit, TextStyle};

use super::state::{Chat, Lines, Tool};
use super::view::{field, hint};

pub fn show(ui: &mut egui::Ui, tool: &mut Tool) {
    field(ui, "Name", |ui| {
        ui.add(TextEdit::singleline(&mut tool.name).hint_text("My tool").desired_width(f32::INFINITY));
    });
    field(ui, "Command", |ui| {
        ui.add(
            TextEdit::singleline(&mut tool.command)
                .font(TextStyle::Monospace)
                .hint_text("my-tool")
                .desired_width(f32::INFINITY),
        );
    });
    field(ui, "Arguments", |ui| {
        lines(ui, &mut tool.args, 3);
        hint(ui, "One per line. Placeholders: {prompt_file}, {output_file}, {model_args}.");
    });
    field(ui, "Prompt", |ui| {
        ui.checkbox(&mut tool.stdin, "Send it on stdin");
    });
    field(ui, "Model arguments", |ui| {
        lines(ui, &mut tool.model_args, 2);
        hint(ui, "One per line, with {model} for the model. Empty: no model choice.");
    });
    field(ui, "Models", |ui| {
        lines(ui, &mut tool.models, 2);
        hint(ui, "One per line, offered in the Model picker.");
    });
    field(ui, "Default model", |ui| {
        ui.add(
            TextEdit::singleline(&mut tool.default_model)
                .hint_text("the tool's own default")
                .desired_width(f32::INFINITY),
        );
    });
    field(ui, "Ask tab", |ui| {
        ui.horizontal(|ui| {
            ui.radio_value(&mut tool.chat, Chat::BuiltIn, "Built-in default");
            ui.radio_value(&mut tool.chat, Chat::Custom, "Custom arguments");
            ui.radio_value(&mut tool.chat, Chat::Off, "Off");
        });
        match tool.chat {
            Chat::BuiltIn => hint(ui, "Only claude and codex have one; other tools are left out of the Ask tab."),
            Chat::Custom => {
                lines(ui, &mut tool.chat_args, 2);
                hint(ui, "One per line. Placeholders: {prompt}, {model_args}.");
            }
            Chat::Off => {}
        }
    });
}

pub fn lines(ui: &mut egui::Ui, lines: &mut Lines, rows: usize) {
    ui.add(
        TextEdit::multiline(&mut lines.text)
            .font(TextStyle::Monospace)
            .desired_rows(rows)
            .desired_width(f32::INFINITY),
    );
}

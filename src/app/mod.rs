//! The app shell: holds each feature's state, routes background events to it and lays out
//! the three panels.

mod details;
mod messages;
mod top_bar;

#[cfg(test)]
mod snapshots;

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use eframe::egui::{self, Margin};

pub use details::Tab;
use messages::Msg;

use crate::core::config::Config;
use crate::core::paths::config_path;
use crate::features::analysis::{Analyses, StoredAnalysis};
use crate::features::ask::AskSessions;
use crate::features::home::Home;
use crate::features::providers::ProviderPicker;
use crate::features::pull_requests::{PrList, PullRequest, list_view};
use crate::features::related::Relations;
use crate::features::service_map::page::Action;
use crate::features::service_map::{self, ServiceMaps};
use crate::features::settings::{self, Settings, view::Outcome};
use crate::ui::theme::{self, pal};

pub struct PRementoApp {
    logo: Option<egui::TextureHandle>,
    config: Config,
    config_error: Option<String>,
    picker: ProviderPicker,
    prs: PrList,
    analyses: Analyses,
    asks: AskSessions,
    relations: Relations,
    maps: ServiceMaps,
    home: Home,
    /// The settings dialog, while it is open.
    settings: Option<Settings>,
    pub tab: Tab,

    tx: Sender<Msg>,
    rx: Receiver<Msg>,
}

impl PRementoApp {
    pub fn new(cc: &eframe::CreationContext<'_>, config: Config, config_error: Option<String>) -> Self {
        theme::install(&cc.egui_ctx);
        cc.egui_ctx.set_theme(theme::preference(config.theme));
        egui_extras::install_image_loaders(&cc.egui_ctx);
        let mut app = Self::build(config, config_error);
        app.maps = ServiceMaps::load();
        app.refresh(&cc.egui_ctx);
        app
    }

    fn build(config: Config, config_error: Option<String>) -> Self {
        let picker = ProviderPicker::new(config.providers.clone(), config.default_provider.as_deref());
        let (tx, rx) = channel();
        Self {
            logo: None,
            config,
            config_error,
            picker,
            prs: PrList::default(),
            analyses: Analyses::default(),
            asks: AskSessions::default(),
            relations: Relations::default(),
            maps: ServiceMaps::default(),
            home: Home::default(),
            settings: None,
            tab: Tab::Overview,
            tx,
            rx,
        }
    }

    /// A callback for a feature's background thread: wraps its event in a [`Msg`], sends it to
    /// the UI thread and wakes the UI up.
    fn emitter<E: 'static>(&self, ctx: &egui::Context, wrap: fn(E) -> Msg) -> impl Fn(E) + Send + 'static {
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        move |event| {
            let _ = tx.send(wrap(event));
            ctx.request_repaint();
        }
    }

    fn refresh(&mut self, ctx: &egui::Context) {
        let emit = self.emitter(ctx, Msg::Prs);
        self.prs.refresh(self.config.search_limit, emit);
    }

    fn start_analysis(&mut self, ctx: &egui::Context, pr: &PullRequest) {
        let emit = self.emitter(ctx, Msg::Analysis);
        let timeout = Duration::from_secs(self.config.timeout_secs);
        let map = self.maps.for_repo(&pr.repo).map(|m| service_map::prompt_section(m, &pr.repo));
        self.analyses.start(pr, self.picker.selection(), map, self.config.max_diff_chars, timeout, emit);
    }

    /// Generates the service map of `folder` with the picked provider.
    fn start_map(&mut self, ctx: &egui::Context, folder: PathBuf) {
        let emit = self.emitter(ctx, Msg::Map);
        let timeout = Duration::from_secs(self.config.timeout_secs);
        self.maps.start(folder, self.picker.selection(), timeout, emit);
    }

    /// Asks the picked provider which listed PRs belong together, or cancels that.
    fn start_relations(&mut self, ctx: &egui::Context) {
        let emit = self.emitter(ctx, Msg::Related);
        let timeout = Duration::from_secs(self.config.timeout_secs);
        let briefs = self
            .analyses
            .results
            .iter()
            .filter_map(|(k, s)| Some((k.clone(), s.analysis.as_ref()?.brief.what.clone())))
            .collect();
        self.relations.start_or_cancel(&self.prs.prs, briefs, self.picker.selection(), timeout, emit);
    }

    fn start_ask(&mut self, ctx: &egui::Context, pr: &PullRequest, review: &StoredAnalysis, launch: crate::features::ask::Launch) {
        let emit = self.emitter(ctx, Msg::Ask);
        self.asks.start(self.picker.selection(), pr, review, launch, self.config.max_diff_chars, emit);
    }

    fn open_settings(&mut self, ctx: &egui::Context, tab: settings::state::Tab) {
        // Keystrokes must not keep going to a terminal behind the dialog.
        ctx.memory_mut(|m| {
            if let Some(id) = m.focused() {
                m.surrender_focus(id);
            }
        });
        let mut settings = Settings::open(config_path(), &self.config);
        settings.tab = tab;
        self.settings = Some(settings);
    }

    fn settings_dialog(&mut self, ctx: &egui::Context) {
        let Some(settings) = &mut self.settings else { return };
        match settings::view::show(ctx, settings, &mut self.maps, &mut self.picker) {
            Some(Outcome::Saved(config)) => self.apply_config(config),
            Some(Outcome::Closed) => {}
            // The dialog stays open.
            Some(Outcome::Map(Action::Generate(folder))) => return self.start_map(ctx, folder),
            Some(Outcome::Map(Action::Cancel)) => return self.maps.cancel(),
            None => return,
        }
        self.settings = None;
        // Applies the saved theme, or undoes the preview of one that was not saved.
        ctx.set_theme(theme::preference(self.config.theme));
    }

    fn apply_config(&mut self, config: Config) {
        let switch = config.default_provider != self.config.default_provider;
        self.picker.set_providers(config.providers.clone(), config.default_provider.as_deref(), switch);
        self.config = config;
        self.config_error = None;
    }
}

impl eframe::App for PRementoApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.handle_messages(&ctx);
        self.asks.pump(&ctx);
        self.relations.update(&self.prs.prs);
        if !self.analyses.jobs.is_empty() || self.relations.job.is_some() || self.maps.job.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(500));
        }
        let p = pal(ui);

        egui::Panel::top("top")
            .frame(
                egui::Frame::new()
                    .fill(p.sidebar)
                    .inner_margin(Margin::symmetric(18, 12)),
            )
            .show(ui, |ui| self.top_bar(ui));

        egui::Panel::left("prs")
            .resizable(true)
            .default_size(420.0)
            .size_range(300.0..=640.0)
            .frame(
                egui::Frame::new()
                    .fill(p.sidebar)
                    .inner_margin(Margin::symmetric(12, 14)),
            )
            .show(ui, |ui| {
                if list_view::show(ui, &mut self.prs, &self.analyses, &self.relations, &self.maps) {
                    self.start_relations(ui.ctx());
                }
            });

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(p.bg)
                    .inner_margin(Margin::symmetric(32, 24)),
            )
            .show(ui, |ui| self.details(ui));

        self.settings_dialog(&ctx);
    }
}

//! The central panel: the selected PR with its analysis tabs, or a short intro when none is.

use eframe::egui::{self, RichText};

use super::PRementoApp;
use crate::features::analysis::views::{self, action_bar};
use crate::features::ask;
use crate::features::pull_requests::header;
use crate::features::related;
use crate::features::{service_map, settings};
use crate::ui::blocks::banner;
use crate::ui::theme::pal;
use crate::ui::widgets::{self, card, ghost_button, muted};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Overview,
    Risk,
    Intent,
    Impact,
    Map,
    Ask,
}

impl Tab {
    /// PRs whose repo is on a service map get the map in place of the generic impact analysis.
    pub fn for_pr(on_map: bool) -> [(Tab, &'static str); 5] {
        [
            (Tab::Overview, "Overview"),
            (Tab::Risk, "Risk Review"),
            (Tab::Intent, "Intent & Decisions"),
            if on_map { (Tab::Map, "Service Map") } else { (Tab::Impact, "Impact") },
            (Tab::Ask, "Ask"),
        ]
    }
}

impl PRementoApp {
    /// Shown while no PR is selected.
    fn no_pr(&mut self, ui: &mut egui::Ui) {
        let p = pal(ui);
        ui.vertical_centered(|ui| {
            ui.add_space(120.0);
            ui.label(RichText::new("🗺").size(32.0).color(p.accent_text));
            ui.label(RichText::new("Select a pull request to review it").size(18.0).strong().color(p.text));
            ui.label(muted(ui, "PRs from a repo on a service map also show which services they impact."));
            ui.add_space(10.0);
            if ghost_button(ui, "Manage service maps").clicked() {
                self.open_settings(ui.ctx(), settings::state::Tab::Maps);
            }
        });
    }

    pub(super) fn details(&mut self, ui: &mut egui::Ui) {
        let Some(pr) = self.prs.selected_pr().cloned() else {
            self.no_pr(ui);
            return;
        };
        let key = pr.key();

        header::show(ui, &pr);
        if let Some(group) = self.relations.group_of(&key) {
            ui.add_space(4.0);
            let prs = &self.prs;
            if let Some(k) = related::view::header_line(ui, group, &key, &|k| prs.find(k).map(|p| p.title.clone())) {
                self.prs.selected = Some(k);
            }
        }
        ui.add_space(10.0);

        if action_bar::show(ui, &mut self.picker, &self.analyses, &key, pr.head_sha.as_deref()) {
            self.start_analysis(ui.ctx(), &pr);
        }

        if let Some(err) = self.analyses.errors.get(&key) {
            ui.add_space(8.0);
            banner(ui, err);
        }
        ui.add_space(14.0);

        let Some(stored) = self.analyses.results.get(&key).cloned() else {
            if !self.analyses.jobs.contains_key(&key) {
                views::intro(ui);
            }
            return;
        };

        let map = self.maps.for_repo(&pr.repo).cloned();
        let on_map = map.is_some();
        match (self.tab, on_map) {
            (Tab::Impact, true) => self.tab = Tab::Map,
            (Tab::Map, false) => self.tab = Tab::Impact,
            _ => {}
        }
        widgets::tabs(ui, &mut self.tab, &Tab::for_pr(on_map));
        if self.tab == Tab::Ask {
            if let Some(launch) = ask::view::show(ui, &mut self.asks, &self.picker, &key) {
                self.start_ask(ui.ctx(), &pr, &stored, launch);
            }
            return;
        }

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 10.0;
                match (&stored.analysis, self.tab) {
                    (None, _) => views::raw_response(ui, &stored.raw),
                    (Some(a), Tab::Overview) => views::overview(ui, a, &pr.repo, map.as_ref()),
                    (Some(a), Tab::Risk) => views::risk(ui, a),
                    (Some(a), Tab::Intent) => views::intent(ui, a),
                    (Some(a), Tab::Impact) => views::impact(ui, a),
                    (Some(_), Tab::Ask) => {} // drawn before the scroll area
                    (Some(a), Tab::Map) => {
                        let Some(map) = &map else { return };
                        let (impacts, from_ai) = service_map::resolve_impact(map, &pr.repo, &a.service_impact);
                        card(ui, |ui| {
                            service_map::view::legend(ui, !from_ai);
                            ui.add_space(4.0);
                            service_map::view::draw(ui, map, &impacts);
                        });
                        service_map::view::impact_list(ui, map, &impacts);
                    }
                }
                ui.add_space(20.0);
            });
    }
}

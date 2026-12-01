//! Renders the UI with demo data to PNGs. Run with:
//! `MEMENTO_SNAPSHOT_DIR=/some/dir cargo test snapshots -- --nocapture`

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use chrono::{Local, Utc};
use eframe::egui::{self, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use super::{PRementoApp, Tab};
use crate::core::config::Config;
use crate::features::analysis::state::Job;
use crate::features::analysis::{Analysis, StoredAnalysis};
use crate::features::ask::session;
use crate::features::ask::state::AskState;
use crate::features::pull_requests::{PullRequest, Role};
use crate::features::service_map::{ServiceMap, graph::map_id, state::Job as MapJob, store};
use crate::features::related::model::{Link, LinkKind, OutsidePr, PrState, Source, StoredRelations};
use crate::features::settings::{Settings, state::Tab as SettingsTab};
use crate::features::terminal::Terminal;
use crate::ui::theme;

const DEMO: &str = include_str!("demo_analysis.json");
const DEMO_MAP: &str = include_str!("demo_service_map.json");

/// Every file that draws UI text; checked by [`all_ui_glyphs_exist`].
const UI_SOURCES: &[&str] = &[
    include_str!("mod.rs"),
    include_str!("details.rs"),
    include_str!("messages.rs"),
    include_str!("top_bar.rs"),
    include_str!("../core/format.rs"),
    include_str!("../ui/theme.rs"),
    include_str!("../ui/widgets.rs"),
    include_str!("../ui/blocks.rs"),
    include_str!("../features/analysis/state.rs"),
    include_str!("../features/analysis/views/mod.rs"),
    include_str!("../features/analysis/views/action_bar.rs"),
    include_str!("../features/analysis/views/overview.rs"),
    include_str!("../features/analysis/views/risk.rs"),
    include_str!("../features/analysis/views/intent.rs"),
    include_str!("../features/analysis/views/impact.rs"),
    include_str!("../features/analysis/views/intro.rs"),
    include_str!("../features/ask/state.rs"),
    include_str!("../features/ask/view.rs"),
    include_str!("../features/home/logo.rs"),
    include_str!("../features/home/view.rs"),
    include_str!("../features/providers/picker.rs"),
    include_str!("../features/pull_requests/state.rs"),
    include_str!("../features/pull_requests/header.rs"),
    include_str!("../features/pull_requests/list_view.rs"),
    include_str!("../features/related/view.rs"),
    include_str!("../features/service_map/graph.rs"),
    include_str!("../features/service_map/impact.rs"),
    include_str!("../features/service_map/page.rs"),
    include_str!("../features/service_map/state.rs"),
    include_str!("../features/service_map/view.rs"),
    include_str!("../features/settings/state.rs"),
    include_str!("../features/settings/tool_form.rs"),
    include_str!("../features/settings/view.rs"),
];


fn demo_app() -> PRementoApp {
    let mut app = PRementoApp::build(Config::default(), None);
    app.prs.user = Some("octocat".into());

    app.prs.last_refresh = Some(Local::now());
    let now = Utc::now();
    let mut map: ServiceMap = serde_json::from_str(DEMO_MAP).unwrap();
    map.created_at = (now - chrono::Duration::days(2)).timestamp();
    app.maps.maps = vec![map];
    app.maps.dir = std::env::temp_dir().join(format!("premento-no-maps-{}", std::process::id()));
    let pr = |repo: &str, n: u64, title: &str, author: &str, hours: i64, roles: Vec<Role>, draft: bool| PullRequest {
        repo: repo.into(),
        number: n,
        title: title.into(),
        url: format!("https://github.com/{repo}/pull/{n}"),
        author: author.into(),
        is_draft: draft,
        updated_at: (now - chrono::Duration::hours(hours)).to_rfc3339(),
        labels: if n == 412 { vec!["auth".into(), "backend".into()] } else { vec![] },
        roles,
        ..Default::default()
    };
    app.prs.prs = vec![
        pr("attraction-inc/fibra", 412, "Rotate refresh tokens on every use and revoke reused tokens", "mira", 2, vec![Role::ReviewRequested], false),
        pr("attraction-inc/studio-frontend", 1288, "Migrate settings page to the new design system", "jonas", 5, vec![Role::Assignee, Role::Reviewed], false),
        pr("attraction-inc/workspace", 77, "Bump Node to 24 LTS across services", "sam", 26, vec![Role::Assignee], false),
        pr("attraction-inc/fibra", 415, "WIP: batch webhook deliveries", "lee", 50, vec![Role::ReviewRequested], true),
        pr("octo-org/mobile", 903, "Fix crash when opening deep links while logged out", "ana", 72, vec![Role::Reviewed], false),
        pr("octo-org/mobile", 907, "Ask to log in when a deep link needs an account", "ana", 80, vec![Role::ReviewRequested], false),
    ];
    // A stack across two repos, built on a merged PR outside the list, and an AI suggestion.
    let link = |from: &str, to: &str, kind, source, reason: Option<&str>| Link {
        from: from.into(),
        to: to.into(),
        kind,
        source,
        reason: reason.map(Into::into),
    };
    app.relations.body_links = vec![
        link("attraction-inc/fibra#412", "attraction-inc/fibra#410", LinkKind::DependsOn, Source::Body, None),
        link("attraction-inc/studio-frontend#1288", "attraction-inc/fibra#412", LinkKind::DependsOn, Source::Body, None),
        link("attraction-inc/fibra#415", "attraction-inc/fibra#412", LinkKind::DependsOn, Source::Body, None),
    ];
    app.relations.outside.insert("attraction-inc/fibra#410".into(), OutsidePr {
        key: "attraction-inc/fibra#410".into(),
        title: "Add token family table and migration".into(),
        url: "https://github.com/attraction-inc/fibra/pull/410".into(),
        state: PrState::Merged,
    });
    app.relations.ai = Some(StoredRelations {
        fingerprint: String::new(),
        provider: "Claude Code".into(),
        created_at: (now - chrono::Duration::minutes(30)).timestamp(),
        links: vec![link("octo-org/mobile#907", "octo-org/mobile#903", LinkKind::DependsOn, Source::Ai, Some("Login prompt reuses the logged-out deep link fix"))],
    });
    let analysis: Analysis = serde_json::from_str(DEMO).unwrap();
    let mut stored = |key: &str, complexity: f32, tier: &str, facing: &str| {
        let mut a = analysis.clone();
        a.risk.complexity.score = complexity;
        a.risk.worst_case.tier = tier.into();
        a.risk.audience.facing = facing.into();
        a.risk.compute();
        app.analyses.results.insert(key.into(), StoredAnalysis {
            provider: "Claude Code".into(),
            head_sha: "9f2c1e7ab".into(),
            created_at: (now - chrono::Duration::minutes(12)).timestamp(),
            duration_secs: 94,
            analysis: Some(a),
            parse_error: None,
            raw: DEMO.into(),
        });
    };
    stored("attraction-inc/fibra#412", 7.0, "system_wide", "customer");
    stored("attraction-inc/workspace#77", 4.0, "core_flow", "internal");
    stored("octo-org/mobile#903", 2.0, "feature", "customer");
    app.analyses.jobs.insert("attraction-inc/studio-frontend#1288".into(), Job {
        started: Instant::now(),
        provider: "Codex".into(),
        stage: "Codex is reviewing the changes…".into(),
        cancel: Default::default(),
    });
    app.prs.selected = Some("attraction-inc/fibra#412".into());
    app
}

/// Every non-ASCII character in the UI source must exist in the bundled fonts,
/// otherwise it renders as an empty box.
#[test]
fn all_ui_glyphs_exist() {
    let h = Harness::new_ui(|_ui| {});
    let mut missing: Vec<char> = UI_SOURCES
        .concat()
        .chars()
        .filter(|c| !c.is_ascii())
        .filter(|&c| {
            !h.ctx
                .fonts_mut(|f| f.has_glyph(&egui::FontId::proportional(14.0), c))
        })
        .collect();
    missing.sort();
    missing.dedup();
    assert!(missing.is_empty(), "missing glyphs: {missing:?}");
}

/// Opens the settings with the ⚙ button, on a config path that has no file.
fn open_settings(h: &mut Harness<'_, PRementoApp>) {
    h.get_by_label("⚙").click();
    h.run_steps(3);
    assert!(h.state().settings.is_some(), "⚙ opens the settings");
    let path = std::env::temp_dir().join(format!("premento-dialog-{}.toml", std::process::id()));
    h.state_mut().settings = Some(Settings::open(path, &Config::default()));
    h.run_steps(3);
}

#[test]
fn settings_dialog_previews_discards_and_saves() {
    use crate::core::config::Theme;
    let file = std::env::temp_dir().join(format!("premento-dialog-{}.toml", std::process::id()));
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).build_eframe(|cc| {
        theme::install(&cc.egui_ctx);
        demo_app()
    });
    let preference = |h: &Harness<'_, PRementoApp>| h.ctx.options(|o| o.theme_preference);

    for close in ["Cancel", "✖", "Esc"] {
        open_settings(&mut h);
        h.get_by_label("Light").click();
        h.run_steps(3);
        assert_eq!(preference(&h), egui::ThemePreference::Light, "previewed");
        match close {
            "Esc" => h.key_press(egui::Key::Escape),
            label => h.get_by_label(label).click(),
        }
        h.run_steps(3);
        assert!(h.state().settings.is_none(), "{close} closes the dialog");
        assert_eq!(preference(&h), egui::ThemePreference::System, "{close} undoes the preview");
        assert!(!file.exists());
    }

    // A click outside keeps the dialog, and its edits.
    open_settings(&mut h);
    h.get_by_label("Dark").click();
    h.run_steps(3);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: egui::pos2(20.0, 500.0),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        });
        h.run_steps(2);
    }
    assert!(h.state().settings.is_some());

    h.state_mut().config_error = Some("was invalid at startup".into());
    h.get_by_label_contains("Save").click();
    h.run_steps(3);
    let saved = std::fs::read_to_string(&file);
    let _ = std::fs::remove_file(&file);
    assert!(h.state().settings.is_none() && h.state().config_error.is_none());
    assert_eq!(h.state().config.theme, Theme::Dark);
    assert_eq!(preference(&h), egui::ThemePreference::Dark);
    assert_eq!(Config::parse(&saved.unwrap()).unwrap().0, h.state().config);
}

/// A job generating the map of `folder`, as if started from the settings.
fn map_job(folder: &str) -> MapJob {
    MapJob {
        started: Instant::now(),
        provider: "Claude Code".into(),
        folder: folder.into(),
        stage: "Claude Code is mapping 9 repositories…".into(),
        cancel: Default::default(),
    }
}

#[test]
fn service_maps_are_managed_in_the_settings() {
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).build_eframe(|cc| {
        theme::install(&cc.egui_ctx);
        demo_app()
    });
    let click = |h: &mut Harness<'_, PRementoApp>, label: &str| {
        h.get_by_label_contains(label).click();
        h.run_steps(4);
    };
    let dir = h.state().maps.dir.clone();
    std::fs::create_dir_all(&dir).unwrap();
    for map in &h.state().maps.maps {
        store::save(&dir, map).unwrap();
    }

    // Reachable with no PR selected, and whatever the config file holds.
    h.state_mut().prs.selected = None;
    h.run_steps(3);
    click(&mut h, "⚙");
    click(&mut h, "Service maps");
    assert_eq!(h.state().settings.as_ref().unwrap().tab, SettingsTab::Maps);
    let config = dir.join("invalid.toml");
    std::fs::write(&config, "timeout_secs = oops").unwrap();
    let mut settings = Settings::open(config, &Config::default());
    assert!(settings.load_error.is_some());
    settings.tab = SettingsTab::Maps;
    h.state_mut().settings = Some(settings);
    h.run_steps(3);

    click(&mut h, "View");
    assert!(h.state().settings.as_ref().unwrap().maps.viewing.is_some());
    click(&mut h, "All maps");
    assert!(h.state().settings.as_ref().unwrap().maps.viewing.is_none());

    click(&mut h, "Delete");
    click(&mut h, "Keep");
    assert_eq!(store::load_all(&dir).len(), 1);

    // A job outlives the dialog, and the map it generates again can't be deleted meanwhile.
    let folder = "/work/system";
    h.state_mut().maps.maps[0].id = map_id(folder.as_ref());
    h.state_mut().maps.job = Some(map_job(folder));
    h.run_steps(3);
    click(&mut h, "Delete");
    assert!(h.query_by_label("Confirm delete").is_none());
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.state().settings.is_none() && h.state().maps.job.is_some());
    assert!(!h.state().maps.job.as_ref().unwrap().cancel.load(Ordering::Relaxed));
    open_settings(&mut h);
    click(&mut h, "Service maps");
    click(&mut h, "Cancel generation");
    assert!(h.state().maps.job.as_ref().unwrap().cancel.load(Ordering::Relaxed));
    assert!(h.state().settings.is_some());
    h.state_mut().maps.job = None;
    h.state_mut().maps.maps = store::load_all(&dir);
    h.run_steps(3);

    click(&mut h, "Delete");
    click(&mut h, "Confirm delete");
    assert!(h.state().maps.maps.is_empty());
    assert!(store::load_all(&dir).is_empty());
    // Not an edit of the settings: closing the dialog does not bring it back.
    h.get_by_label("Cancel").click();
    h.run_steps(3);
    assert!(h.state().settings.is_none() && h.state().maps.maps.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_logo_leads_back_to_the_home_page() {
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).build_eframe(|cc| {
        theme::install(&cc.egui_ctx);
        demo_app()
    });
    h.run_steps(2);
    assert!(h.query_by_label("Select a pull request to review it").is_none());
    h.get_by_label("Home").click();
    h.run_steps(4);
    assert!(h.state().prs.selected.is_none());
    h.get_by_label("Select a pull request to review it");
    h.get_by_label("6 open PRs · 1 critical · 1 being analyzed · 2 not analyzed");
    // Small windows, and without animations.
    h.state_mut().config.animations = false;
    h.set_size(vec2(700.0, 320.0));
    h.run_steps(4);
    h.get_by_label("Select a pull request to review it");
}

/// Frames of the home page's loop.
#[test]
fn render_home() {
    let Ok(dir) = std::env::var("MEMENTO_SNAPSHOT_DIR") else { return };
    for (theme, tname) in [(egui::Theme::Dark, "dark"), (egui::Theme::Light, "light")] {
        let mut h = Harness::builder()
            .with_size(vec2(1440.0, 900.0))
            .with_theme(theme)
            .with_step_dt(0.05)
            .wgpu()
            .build_eframe(|cc| {
                theme::install(&cc.egui_ctx);
                let mut app = demo_app();
                app.prs.selected = None;
                app
            });
        let mut now = 0.0;
        for at in [0.3, 0.7, 2.0, 3.8] {
            h.run_steps(((at - now) / 0.05_f32).round() as usize);
            now = at;
            h.render().unwrap().save(format!("{dir}/{tname}-home-{at:04.1}.png")).unwrap();
        }
        // With the mouse on it.
        h.hover_at(egui::pos2(1080.0, 400.0));
        h.run_steps(8);
        h.render().unwrap().save(format!("{dir}/{tname}-home-touched.png")).unwrap();
        h.set_size(vec2(900.0, 600.0));
        h.run_steps(60);
        h.render().unwrap().save(format!("{dir}/{tname}-home-small.png")).unwrap();
    }
}

#[test]
fn render_screens() {
    let Ok(dir) = std::env::var("MEMENTO_SNAPSHOT_DIR") else { return };
    for (theme, tname) in [(egui::Theme::Dark, "dark"), (egui::Theme::Light, "light")] {
        let mut h = Harness::builder()
            .with_size(vec2(1440.0, 900.0))
            .with_pixels_per_point(1.0)
            .with_theme(theme)
            .wgpu()
            .build_eframe(|cc| {
                theme::install(&cc.egui_ctx);
                demo_app()
            });
        for (tab, name) in Tab::for_pr(true) {
            h.state_mut().tab = tab;
            h.run_steps(4);
            let img = h.render().unwrap();
            img.save(format!("{dir}/{tname}-{name}.png").replace(' ', "_")).unwrap();
        }
        h.state_mut().prs.selected = Some("attraction-inc/studio-frontend#1288".into());
        h.run_steps(4);
        h.render().unwrap().save(format!("{dir}/{tname}-running.png")).unwrap();
        h.state_mut().prs.selected = None;
        h.run_steps(4);
        h.render().unwrap().save(format!("{dir}/{tname}-empty.png")).unwrap();
        // A PR whose repo is on no map keeps the generic Impact tab.
        h.state_mut().prs.selected = Some("octo-org/mobile#903".into());
        h.state_mut().tab = Tab::Impact;
        h.run_steps(4);
        h.render().unwrap().save(format!("{dir}/{tname}-other-org-impact.png")).unwrap();
        // Ask tab with a session running (a shell standing in for Claude Code).
        let key = "attraction-inc/fibra#412".to_owned();
        let term = Terminal::spawn(
            &h.ctx,
            std::path::Path::new("/bin/sh"),
            vec!["-c".into(), "printf '\\033[1;35m> Claude Code\\033[0m\\n\\nThe PR rotates refresh tokens. Risk: \\033[31mcritical\\033[0m.\\n\\n> '; cat".into()],
            std::path::Path::new("/"),
        )
        .unwrap();
        h.state_mut().asks.sessions.insert(key.clone(), AskState::Running { label: "Claude Code · haiku".into(), dir: session::folder(&key), term });
        h.state_mut().prs.selected = Some(key);
        h.state_mut().tab = Tab::Ask;
        for _ in 0..10 {
            h.run_steps(1);
            std::thread::sleep(Duration::from_millis(50));
        }
        h.render().unwrap().save(format!("{dir}/{tname}-ask-running.png")).unwrap();
        h.state_mut().asks.sessions.clear();
        // The PR got new commits after its analysis.
        h.state_mut().prs.set_head("attraction-inc/fibra#412", "c0ffee1234");
        h.state_mut().tab = Tab::Overview;
        h.run_steps(4);
        h.render().unwrap().save(format!("{dir}/{tname}-outdated.png")).unwrap();
        // Groups under a filter: members it hides stay as slim rows, plus the AI's suggestion.
        h.state_mut().prs.filter = crate::features::pull_requests::Filter::Reviewer;
        h.state_mut().prs.selected = Some("octo-org/mobile#907".into());
        h.run_steps(4);
        h.render().unwrap().save(format!("{dir}/{tname}-related-filtered.png")).unwrap();
        h.state_mut().prs.filter = crate::features::pull_requests::Filter::All;
        // Settings: both tabs, a tool's form, and what blocks saving.
        let mut settings = Settings::open(std::env::temp_dir().join("premento-no-such-config.toml"), &Config::default());
        h.state_mut().settings = Some(settings.clone());
        h.run_steps(4);
        h.render().unwrap().save(format!("{dir}/{tname}-settings-general.png")).unwrap();
        settings.tab = SettingsTab::Tools;
        h.state_mut().settings = Some(settings.clone());
        h.run_steps(4);
        h.render().unwrap().save(format!("{dir}/{tname}-settings-tools.png")).unwrap();
        settings.editing = Some(0);
        h.state_mut().settings = Some(settings.clone());
        h.run_steps(4);
        h.render().unwrap().save(format!("{dir}/{tname}-settings-tool.png")).unwrap();
        settings.add_tool();
        settings.editing = None;
        h.state_mut().settings = Some(settings.clone());
        h.run_steps(4);
        h.render().unwrap().save(format!("{dir}/{tname}-settings-invalid.png")).unwrap();
        // Service maps: none, the list, one being generated again, a delete to confirm, a drawing.
        settings = Settings::open(std::env::temp_dir().join("premento-no-such-config.toml"), &Config::default());
        settings.tab = SettingsTab::Maps;
        let maps = std::mem::take(&mut h.state_mut().maps.maps);
        h.state_mut().settings = Some(settings.clone());
        h.run_steps(4);
        h.render().unwrap().save(format!("{dir}/{tname}-settings-maps-none.png")).unwrap();
        let id = maps[0].id.clone();
        let mut other = maps[0].clone();
        other.id = "other".into();
        other.name = "A second workspace with a rather long name that does not fit".into();
        other.folder = std::env::temp_dir();
        h.state_mut().maps.maps = vec![maps[0].clone(), other];
        h.run_steps(4);
        h.render().unwrap().save(format!("{dir}/{tname}-settings-maps.png")).unwrap();
        h.state_mut().maps.job = Some(map_job("/Users/me/work/a-workspace"));
        h.state_mut().maps.error = Some("Could not delete the map: Permission denied (os error 13)".into());
        h.run_steps(4);
        h.render().unwrap().save(format!("{dir}/{tname}-settings-maps-job.png")).unwrap();
        h.state_mut().maps.job = None;
        h.state_mut().maps.error = None;
        h.run_steps(2);
        h.get_all_by_label("Delete").next().unwrap().click();
        h.run_steps(4);
        h.render().unwrap().save(format!("{dir}/{tname}-settings-maps-delete.png")).unwrap();
        settings.maps.viewing = Some(id);
        h.state_mut().settings = Some(settings);
        h.run_steps(4);
        h.render().unwrap().save(format!("{dir}/{tname}-settings-maps-view.png")).unwrap();
        h.state_mut().maps.maps = maps;
        h.state_mut().settings = None;
    }
}

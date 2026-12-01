//! Draws the home page and makes its characters react to the mouse.

use std::f32::consts::TAU;
use std::sync::Arc;
use std::time::Duration;

use eframe::egui::{
    self, Color32, FontId, Galley, Mesh, Painter, Pos2, Rect, RichText, Sense, Vec2, pos2, vec2,
};

use super::logo::{self, ASPECT, COLUMNS, Particle, rand};
use crate::features::analysis::Analyses;
use crate::features::pull_requests::PrList;
use crate::ui::theme::{Palette, pal, severity_color, severity_rank};
use crate::ui::widgets::muted;

const FRAME: Duration = Duration::from_millis(33);
/// A pause (the window was in the background) does not make the animation jump.
const MAX_STEP: f32 = 0.05;
/// Seconds after which the animation repeats, and what happens how often meanwhile.
const PERIOD: f32 = 12.0;
const COMMITS: f32 = 4.0;
const SWEEPS: f32 = 2.0;
/// Seconds the logo takes to appear, and one character of it.
const REVEAL: f32 = 1.2;
const REVEAL_ONE: f32 = 0.4;

const GLYPHS: &[u8] = b"+-+-@#{}<>/=*;:01&%$";
const NODE_GLYPH: usize = 4;

/// How far the mouse pushes characters away, in logo widths.
const REACH: f32 = 0.13;
const PUSH: f32 = 6.0;
const SPRING: f32 = 55.0;
const DAMPING: f32 = 8.0;

/// A particle's distance from its place, and its speed.
#[derive(Clone, Copy, Default)]
struct Push {
    offset: Vec2,
    speed: Vec2,
}

#[derive(Default)]
pub struct Home {
    particles: Vec<Particle>,
    pushes: Vec<Push>,
    /// Seconds into the loop, and since the page was opened.
    clock: f32,
    age: f32,
    last_frame: Option<f64>,
}

impl Home {
    /// Starts the animation over.
    pub fn restart(&mut self) {
        self.clock = 0.0;
        self.age = 0.0;
        self.last_frame = None;
        self.pushes.fill(Push::default());
    }

    /// Advances by the time since the last frame.
    fn step(&mut self, now: f64, mouse: Option<Vec2>) {
        let dt = self.last_frame.map_or(0.0, |last| (now - last) as f32).clamp(0.0, MAX_STEP);
        self.last_frame = Some(now);
        self.clock = (self.clock + dt).rem_euclid(PERIOD);
        self.age += dt;
        for (p, push) in self.particles.iter().zip(&mut self.pushes) {
            let mut force = -push.offset * SPRING - push.speed * DAMPING;
            if let Some(mouse) = mouse {
                let away = p.pos + push.offset - mouse;
                force += away.normalized() * (1.0 - away.length() / REACH).max(0.0) * PUSH;
            }
            push.speed += force * dt;
            push.offset += push.speed * dt;
        }
    }
}

fn smooth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// How far into the current one of `times` per loop, from 0 to 1.
fn phase(clock: f32, times: f32) -> f32 {
    (clock / PERIOD * times).fract()
}

/// Fills the panel. With `animate` off, the logo stands still.
pub fn show(ui: &mut egui::Ui, home: &mut Home, prs: &PrList, analyses: &Analyses, animate: bool) {
    let p = pal(ui);
    let rect = ui.available_rect_before_wrap();
    let unit = (rect.width() * 0.74).min((rect.height() - 130.0) * 0.78 / ASPECT).max(120.0);
    let center = rect.center() - vec2(0.0, 34.0);
    let response = ui.interact(rect, ui.scope_id().with("home"), Sense::hover());

    if home.particles.is_empty() {
        home.particles = logo::particles();
        home.pushes = vec![Push::default(); home.particles.len()];
    }
    if animate {
        let (now, focused) = ui.input(|i| (i.time, i.focused));
        if focused {
            home.step(now, response.hover_pos().map(|pos| (pos - center) / unit));
            ui.ctx().request_repaint_after(FRAME);
        }
    } else {
        home.restart();
        home.age = REVEAL;
    }

    let worst = prs.prs.iter().filter_map(|pr| risk(analyses, &pr.key())).max_by_key(|level| severity_rank(level));
    // Only serious risks change the mood.
    let glow = worst.filter(|w| severity_rank(w) >= 3).map_or(p.accent, severity_color);
    let font = FontId::monospace((unit / COLUMNS as f32 / 0.602 * 2.0).round().max(8.0) / 2.0);
    let painter = ui.painter().clone();
    let scene = Scene {
        glyphs: GLYPHS
            .iter()
            .map(|&c| painter.layout_no_wrap((c as char).to_string(), font.clone(), Color32::PLACEHOLDER))
            .collect(),
        painter,
        center,
        unit,
        glow,
        p,
        dark: ui.visuals().dark_mode,
        fade: smooth(home.age / REVEAL),
    };
    scene.light(center, unit * 0.72, p.accent.lerp_to_gamma(glow, 0.3), if scene.dark { 0.18 } else { 0.08 });
    scene.particles(home);
    scene.branch(home.clock, animate);
    caption(ui, rect, center.y + unit * ASPECT / 2.0, &status(prs, analyses));
}

fn risk<'a>(analyses: &'a Analyses, key: &str) -> Option<&'a str> {
    Some(analyses.results.get(key)?.analysis.as_ref()?.risk.level.as_str())
}

/// "6 open PRs · 1 critical · 2 not analyzed"
fn status(prs: &PrList, analyses: &Analyses) -> String {
    if prs.prs.is_empty() {
        return match (prs.loading, &prs.error) {
            (true, _) => "Loading pull requests…",
            (false, Some(_)) => "Could not load pull requests",
            (false, None) if prs.last_refresh.is_some() => "All caught up",
            (false, None) => "",
        }
        .into();
    }
    let count = |keep: &dyn Fn(&str) -> bool| prs.prs.iter().filter(|pr| keep(&pr.key())).count();
    let critical = count(&|key| risk(analyses, key).is_some_and(|level| severity_rank(level) == 4));
    let running = count(&|key| analyses.jobs.contains_key(key));
    let waiting = count(&|key| risk(analyses, key).is_none() && !analyses.jobs.contains_key(key));
    let total = prs.prs.len();
    let mut parts = vec![format!("{total} open {}", if total == 1 { "PR" } else { "PRs" })];
    for (n, what) in [(critical, "critical"), (running, "being analyzed"), (waiting, "not analyzed")] {
        if n > 0 {
            parts.push(format!("{n} {what}"));
        }
    }
    parts.join(" · ")
}

fn caption(ui: &mut egui::Ui, rect: Rect, top: f32, status: &str) {
    let p = pal(ui);
    let area = Rect::from_min_max(pos2(rect.left(), (top + 46.0).min(rect.bottom() - 60.0)), rect.max);
    ui.scope_builder(egui::UiBuilder::new().max_rect(area), |ui| {
        ui.vertical_centered(|ui| {
            if !status.is_empty() {
                ui.add(egui::Label::new(RichText::new(status).size(17.0).strong().color(p.text)).selectable(false));
            }
            ui.add(egui::Label::new(muted(ui, "Select a pull request to review it")).selectable(false));
        });
    });
}

/// What drawing one frame needs.
struct Scene {
    glyphs: Vec<Arc<Galley>>,
    painter: Painter,
    center: Pos2,
    unit: f32,
    glow: Color32,
    p: Palette,
    dark: bool,
    /// The lights fade in when the page opens.
    fade: f32,
}

impl Scene {
    fn at(&self, pos: Vec2) -> Pos2 {
        self.center + pos * self.unit
    }

    fn glyph(&self, glyph: usize, at: Pos2, color: Color32, alpha: f32) {
        if alpha > 0.02 {
            let galley = &self.glyphs[glyph % self.glyphs.len()];
            self.painter.galley(at - galley.size() / 2.0, galley.clone(), color.gamma_multiply(alpha.clamp(0.0, 1.0)));
        }
    }

    /// A soft light. It adds to what is below on a dark background.
    fn light(&self, at: Pos2, radius: f32, color: Color32, alpha: f32) {
        const SIDES: u32 = 40;
        let c = color.gamma_multiply((alpha * self.fade).clamp(0.0, 1.0));
        let c = if self.dark { Color32::from_rgba_premultiplied(c.r(), c.g(), c.b(), 0) } else { c };
        // Rings that fall off smoothly: one linear ramp would show its edge.
        let mut mesh = Mesh::default();
        mesh.colored_vertex(at, c);
        const RINGS: u32 = 6;
        for ring in 1..=RINGS {
            let r = ring as f32 / RINGS as f32;
            let falloff = (1.0 - r * r).powi(2);
            for side in 0..SIDES {
                let a = side as f32 / SIDES as f32 * TAU;
                mesh.colored_vertex(at + Vec2::angled(a) * radius * r, c.gamma_multiply(falloff));
            }
        }
        for side in 0..SIDES {
            let next = (side + 1) % SIDES;
            mesh.add_triangle(0, 1 + side, 1 + next);
            for ring in 0..RINGS - 1 {
                let (a, b) = (1 + ring * SIDES, 1 + (ring + 1) * SIDES);
                mesh.add_triangle(a + side, b + side, b + next);
                mesh.add_triangle(a + side, b + next, a + next);
            }
        }
        self.painter.add(mesh);
    }

    fn particles(&self, home: &Home) {
        // A band of light crosses the logo diagonally.
        let sweep = phase(home.clock, SWEEPS) * 2.6 - 1.3;
        let bright = if self.dark { Color32::WHITE } else { self.p.text };
        for (p, push) in home.particles.iter().zip(&home.pushes) {
            let glyph = if p.node { NODE_GLYPH } else { flicker(p.seed, home.clock) };
            let band = (1.0 - (p.pos.x + p.pos.y * 0.6 - sweep).abs() / 0.14).max(0.0);
            let moved = (push.offset.length() / 0.05).min(1.0);
            let ink = if p.node {
                self.glow.lerp_to_gamma(bright, 0.35)
            } else {
                self.p.accent.lerp_to_gamma(self.p.accent_text, (p.pos.y / ASPECT + 0.5).clamp(0.0, 1.0))
            };
            let color = ink.lerp_to_gamma(bright, band * band * 0.75).lerp_to_gamma(self.glow, moved * 0.8);
            let shimmer = 0.82 + 0.18 * (phase(home.clock, 8.0) * TAU + rand(p.seed, 21) * TAU).sin();
            let shown = smooth((home.age - p.order * (REVEAL - REVEAL_ONE)) / REVEAL_ONE);
            self.glyph(glyph, self.at(p.pos + push.offset), color, shimmer * shown);
        }
    }

    /// Commits travel up the branch and light the node they reach.
    fn branch(&self, clock: f32, animate: bool) {
        /// Characters in a commit and its trail, and the gap between them along the branch.
        const TAIL: u32 = 9;
        const TAIL_GAP: f32 = 0.034;
        let bright = if self.dark { Color32::WHITE } else { self.p.text };
        let t = if animate { phase(clock, COMMITS) } else { 1.0 };
        // The commit arrives when the next one leaves.
        let beat = if animate { (1.0 - t * 4.0).max(0.0) } else { 0.0 };
        self.light(self.at(logo::node()), self.unit * (0.10 + 0.08 * beat), self.glow, 0.35 + 0.4 * beat);
        if !animate {
            return;
        }
        let head = smooth_travel(t);
        for tail in 0..TAIL {
            let back = head - tail as f32 * TAIL_GAP;
            if back <= 0.0 {
                break;
            }
            let pos = self.at(logo::on_branch(back));
            let alpha = (1.0 - tail as f32 / TAIL as f32) * smooth(back / 0.08) * self.fade;
            if tail == 0 {
                self.light(pos, self.unit * 0.05, self.glow, 0.5 * alpha);
                self.glyph(NODE_GLYPH, pos, self.glow.lerp_to_gamma(bright, 0.5), alpha);
            } else {
                self.glyph(flicker(tail, clock), pos, self.glow, alpha);
            }
        }
    }
}

fn smooth_travel(t: f32) -> f32 {
    1.0 - (1.0 - t) * (1.0 - t)
}

/// The character a particle shows now; it changes now and then.
fn flicker(seed: u32, clock: f32) -> usize {
    let speed = if rand(seed, 30) < 0.12 { 72.0 } else { 6.0 };
    let tick = (clock / PERIOD * speed + rand(seed, 31)).floor() as u32 % speed as u32;
    (rand(seed, 32 + tick) * GLYPHS.len() as f32) as usize
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::pull_requests::PullRequest;

    fn home() -> Home {
        let particles = logo::particles();
        let pushes = vec![Push::default(); particles.len()];
        Home { particles, pushes, ..Default::default() }
    }

    fn farthest(home: &Home) -> f32 {
        home.pushes.iter().map(|p| p.offset.length()).fold(0.0, f32::max)
    }

    #[test]
    fn characters_flee_the_mouse_and_come_back() {
        let mut h = home();
        let mut now = 0.0;
        let mut run = |h: &mut Home, frames: u32, mouse| {
            for _ in 0..frames {
                now += 0.033;
                h.step(now, mouse);
            }
        };
        run(&mut h, 30, Some(vec2(0.3, -0.2)));
        assert!(farthest(&h) > 0.02, "{}", farthest(&h));
        run(&mut h, 120, None);
        assert!(farthest(&h) < 0.001, "{}", farthest(&h));
    }

    #[test]
    fn a_pause_does_not_make_it_jump() {
        let mut h = home();
        h.step(1.0, None);
        let before = h.clock;
        h.step(500.0, None);
        assert!(h.clock - before <= MAX_STEP + 1e-4);
    }

    #[test]
    fn status_says_what_is_waiting() {
        let mut prs = PrList { loading: true, ..Default::default() };
        let analyses = Analyses::default();
        assert_eq!(status(&prs, &analyses), "Loading pull requests…");
        prs.loading = false;
        prs.last_refresh = Some(chrono::Local::now());
        assert_eq!(status(&prs, &analyses), "All caught up");
        prs.prs = vec![PullRequest { repo: "o/r".into(), number: 1, ..Default::default() }];
        assert_eq!(status(&prs, &analyses), "1 open PR · 1 not analyzed");
    }
}

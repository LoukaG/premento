//! The logo as characters. Positions are relative to its center, in logo widths.

use eframe::egui::{Pos2, Rect, Vec2, pos2, vec2};

use crate::ui::icon;

/// Part of the icon the logo fills, as fractions of the image.
const LOGO: Rect = Rect { min: pos2(0.02, 0.165), max: pos2(0.98, 0.835) };
/// The logo's height over its width.
pub const ASPECT: f32 = (0.835 - 0.165) / (0.98 - 0.02);
/// Characters across the logo, and the height of one over its width.
pub const COLUMNS: usize = 88;
const CELL_ASPECT: f32 = 1.55;
/// Cells covered less than this stay empty.
const MIN_COVERAGE: f32 = 0.45;

/// The commit in the P, and the branch that leads to it (as fractions of the image).
const NODE: Pos2 = pos2(0.2545, 0.3535);
const NODE_RADIUS: f32 = 0.05;
const BRANCH: [Pos2; 4] = [pos2(0.1064, 0.833), pos2(0.1064, 0.497), pos2(0.197, 0.406), NODE];

/// One character of the logo.
pub struct Particle {
    pub pos: Vec2,
    /// When it appears, from 0 (first) to 1. The logo grows out of the commit.
    pub order: f32,
    /// It is part of the commit.
    pub node: bool,
    pub seed: u32,
}

/// A pseudo-random number, at least 0 and below 1.
pub fn rand(seed: u32, salt: u32) -> f32 {
    let mut h = seed.wrapping_mul(0x9E37_79B1) ^ salt.wrapping_mul(0x85EB_CA77);
    h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    h = (h ^ (h >> 12)).wrapping_mul(0x297A_2D39);
    // 24 bits are exact in an f32, so this stays below 1.
    ((h ^ (h >> 15)) >> 8) as f32 / (1 << 24) as f32
}

fn from_image(p: Pos2) -> Vec2 {
    (p - LOGO.center()) / LOGO.width()
}

pub fn node() -> Vec2 {
    from_image(NODE)
}

/// The point at `t` (0 to 1) of the branch, from its root to the commit.
pub fn on_branch(t: f32) -> Vec2 {
    let length: f32 = BRANCH.windows(2).map(|s| s[0].distance(s[1])).sum();
    let mut left = t.clamp(0.0, 1.0) * length;
    for s in BRANCH.windows(2) {
        let len = s[0].distance(s[1]);
        if left <= len {
            return from_image(s[0].lerp(s[1], left / len));
        }
        left -= len;
    }
    node()
}

pub fn particles() -> Vec<Particle> {
    let cell_w = LOGO.width() / COLUMNS as f32;
    let cell_h = cell_w * CELL_ASPECT;
    let rows = (LOGO.height() / cell_h).floor() as usize;
    let mut all = vec![];
    for row in 0..rows {
        for col in 0..COLUMNS {
            let min = LOGO.min + vec2(col as f32 * cell_w, row as f32 * cell_h);
            let cell = Rect::from_min_size(min, vec2(cell_w, cell_h));
            if icon::coverage(cell) < MIN_COVERAGE {
                continue;
            }
            let seed = (row * COLUMNS + col) as u32;
            let far = cell.center().distance(NODE);
            all.push(Particle {
                pos: from_image(cell.center()),
                order: ((far / 0.85).min(1.0) * 0.8 + rand(seed, 1) * 0.2).min(1.0),
                node: far < NODE_RADIUS,
                seed,
            });
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_logo_is_made_of_particles_including_the_commit() {
        let all = particles();
        assert!((1_000..3_000).contains(&all.len()), "{}", all.len());
        assert!(all.iter().any(|p| p.node));
        assert!(all.iter().all(|p| p.pos.x.abs() <= 0.5 && p.pos.y.abs() <= ASPECT / 2.0));
        // The branch is a gap in the P that commits travel through.
        for step in 0..8 {
            let at = on_branch(step as f32 / 10.0);
            assert!(all.iter().all(|p| (p.pos - at).length() > 0.008), "branch blocked at {step}");
        }
    }
}

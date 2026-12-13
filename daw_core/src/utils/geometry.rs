//! Points, offsets and rectangles in window points, for the editor's state and handlers.
//! The method names follow egui's, whose types the UI draws with; `opentone_ui::ui::geometry`
//! converts between the two at the drawing edge, so nothing in `daw_core` needs egui.

use std::ops::{Add, Sub};

/// A position in window points.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Pos {
    pub x: f32,
    pub y: f32,
}

/// Alias for [`Pos`].
pub type Point = Pos;

/// A distance between two positions.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}

/// A rectangle from `min` (top left) to `max` (bottom right).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub min: Pos,
    pub max: Pos,
}

pub const fn pos(x: f32, y: f32) -> Pos {
    Pos { x, y }
}

pub const fn vec2(x: f32, y: f32) -> Vec2 {
    Vec2 { x, y }
}

impl Vec2 {
    pub const ZERO: Self = vec2(0.0, 0.0);
}

impl Sub for Pos {
    type Output = Vec2;
    fn sub(self, other: Pos) -> Vec2 {
        vec2(self.x - other.x, self.y - other.y)
    }
}

impl Sub<Vec2> for Pos {
    type Output = Pos;
    fn sub(self, by: Vec2) -> Pos {
        pos(self.x - by.x, self.y - by.y)
    }
}

impl Add<Vec2> for Pos {
    type Output = Pos;
    fn add(self, by: Vec2) -> Pos {
        pos(self.x + by.x, self.y + by.y)
    }
}

impl Rect {
    /// Contains nothing: `min` is past `max` on both axes (egui's `Rect::NOTHING`).
    pub const NOTHING: Self = Self {
        min: pos(f32::INFINITY, f32::INFINITY),
        max: pos(f32::NEG_INFINITY, f32::NEG_INFINITY),
    };

    pub const fn from_min_max(min: Pos, max: Pos) -> Self {
        Self { min, max }
    }

    pub fn from_min_size(min: Pos, size: Vec2) -> Self {
        Self::from_min_max(min, min + size)
    }

    pub fn left(&self) -> f32 {
        self.min.x
    }

    pub fn right(&self) -> f32 {
        self.max.x
    }

    pub fn top(&self) -> f32 {
        self.min.y
    }

    pub fn bottom(&self) -> f32 {
        self.max.y
    }

    pub fn width(&self) -> f32 {
        self.max.x - self.min.x
    }

    pub fn height(&self) -> f32 {
        self.max.y - self.min.y
    }

    /// Whether `p` is inside, edges included.
    pub fn contains(&self, p: Pos) -> bool {
        (self.min.x..=self.max.x).contains(&p.x) && (self.min.y..=self.max.y).contains(&p.y)
    }

    /// Grown by `by` on every side.
    pub fn expand(&self, by: f32) -> Self {
        Self::from_min_max(
            pos(self.min.x - by, self.min.y - by),
            pos(self.max.x + by, self.max.y + by),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rect_holds_its_edges_and_nothing_holds_nothing() {
        let r = Rect::from_min_size(pos(10.0, 20.0), vec2(30.0, 40.0));
        assert_eq!(
            (r.right(), r.bottom(), r.width(), r.height()),
            (40.0, 60.0, 30.0, 40.0)
        );
        assert!(r.contains(pos(10.0, 60.0)));
        assert!(!r.contains(pos(9.9, 30.0)));
        assert!(r.expand(1.0).contains(pos(9.5, 30.0)));
        assert!(!Rect::NOTHING.contains(pos(0.0, 0.0)));
        assert_eq!(pos(5.0, 5.0) - pos(2.0, 1.0), vec2(3.0, 4.0));
        assert_eq!(pos(5.0, 5.0) - vec2(2.0, 1.0), pos(3.0, 4.0));
    }
}

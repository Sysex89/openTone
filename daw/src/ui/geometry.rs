//! Conversions between the state's geometry (`utils::geometry`) and egui's, for where the
//! UI hands positions to handlers or draws rectangles the state computed.

use crate::utils::geometry::{Pos, Rect, Vec2};
use eframe::egui;

impl From<egui::Pos2> for Pos {
    fn from(p: egui::Pos2) -> Self {
        Pos { x: p.x, y: p.y }
    }
}

impl From<Pos> for egui::Pos2 {
    fn from(p: Pos) -> Self {
        egui::pos2(p.x, p.y)
    }
}

impl From<egui::Vec2> for Vec2 {
    fn from(v: egui::Vec2) -> Self {
        Vec2 { x: v.x, y: v.y }
    }
}

impl From<Vec2> for egui::Vec2 {
    fn from(v: Vec2) -> Self {
        egui::vec2(v.x, v.y)
    }
}

impl From<egui::Rect> for Rect {
    fn from(r: egui::Rect) -> Self {
        Rect::from_min_max(r.min.into(), r.max.into())
    }
}

impl From<Rect> for egui::Rect {
    fn from(r: Rect) -> Self {
        egui::Rect::from_min_max(r.min.into(), r.max.into())
    }
}

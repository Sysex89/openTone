//! Conversions between the state's geometry (`daw_core::utils::geometry`) and egui's, for
//! where the UI hands positions to handlers or draws rectangles the state computed. The two
//! sets of types live in different crates, so these are traits of the UI's own rather than
//! `From` impls.

use daw_core::utils::geometry::{Pos, Rect, Vec2};
use eframe::egui;

/// A value of the state's geometry, as egui's.
pub trait ToEgui {
    type Egui;
    fn to_egui(self) -> Self::Egui;
}

/// A value of egui's geometry, as the state's.
pub trait ToCore {
    type Core;
    fn to_core(self) -> Self::Core;
}

impl ToCore for egui::Pos2 {
    type Core = Pos;
    fn to_core(self) -> Pos {
        Pos {
            x: self.x,
            y: self.y,
        }
    }
}

impl ToEgui for Pos {
    type Egui = egui::Pos2;
    fn to_egui(self) -> egui::Pos2 {
        egui::pos2(self.x, self.y)
    }
}

impl ToCore for egui::Vec2 {
    type Core = Vec2;
    fn to_core(self) -> Vec2 {
        Vec2 {
            x: self.x,
            y: self.y,
        }
    }
}

impl ToEgui for Vec2 {
    type Egui = egui::Vec2;
    fn to_egui(self) -> egui::Vec2 {
        egui::vec2(self.x, self.y)
    }
}

impl ToCore for egui::Rect {
    type Core = Rect;
    fn to_core(self) -> Rect {
        Rect::from_min_max(self.min.to_core(), self.max.to_core())
    }
}

impl ToEgui for Rect {
    type Egui = egui::Rect;
    fn to_egui(self) -> egui::Rect {
        egui::Rect::from_min_max(self.min.to_egui(), self.max.to_egui())
    }
}

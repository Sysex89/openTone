//! The editor's semantic colour palette.
//!
//! By default [`for_ui`] and [`of`] derive a palette from the host's [`egui::Visuals`] via
//! [`Theme::from_visuals`], so an embedded editor matches its host's light or dark theme
//! automatically. A host can also install an explicit palette for its `egui::Context` with
//! [`set`] (as `daw_app` does with [`Theme::windows95`]), and clear it with [`clear`].
//! The palette belongs to the UI alone; `daw_core`'s state never holds colours.

use egui::Color32;

const THEME_ID: &str = "opentone_daw_ui_theme";

/// Install an explicit [`Theme`] override on `ctx`.
pub fn set(ctx: &egui::Context, theme: Theme) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique(THEME_ID), theme));
}

/// Remove any explicit [`Theme`] override on `ctx` so the editor follows `egui::Visuals`.
pub fn clear(ctx: &egui::Context) {
    ctx.data_mut(|d| d.remove_temp::<Theme>(egui::Id::unique(THEME_ID)));
}

/// The active [`Theme`] for `ctx`: the override installed with [`set`], or one derived from
/// `ctx`'s global [`egui::Visuals`].
pub fn of(ctx: &egui::Context) -> Theme {
    if let Some(theme) = ctx.data(|d| d.get_temp::<Theme>(egui::Id::unique(THEME_ID))) {
        return theme;
    }
    Theme::from_visuals(&ctx.global_style().visuals)
}

/// The active [`Theme`] for `ui`: the override installed with [`set`] on its context, or one
/// derived from `ui.visuals()`.
pub fn for_ui(ui: &egui::Ui) -> Theme {
    if let Some(theme) = ui
        .ctx()
        .data(|d| d.get_temp::<Theme>(egui::Id::unique(THEME_ID)))
    {
        return theme;
    }
    Theme::from_visuals(ui.visuals())
}

/// What each part of the editor is drawn in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Theme {
    pub track_bg_primary: Color32,
    pub track_bg_secondary: Color32,
    pub track_separator: Color32,
    pub element_bg: Color32,
    pub element_bg_selected: Color32,
    pub element_text_selected: Color32,
    pub element_bg_multi: Color32,
    pub clip_bg: Color32,
    pub clip_bg_selected: Color32,
    pub playhead: Color32,
    pub ruler_text: Color32,
    pub ruler_lines: Color32,
    // New semantic colors for centralized usage
    pub timeline_bg: Color32,
    pub dnd_hover_overlay: Color32,
    pub element_name_text: Color32,
    pub element_type_text: Color32,
    pub stack_indicator_text: Color32,
    pub lane_divider: Color32,
    pub clip_text: Color32,
    /// The waveform drawn inside a clip, over its fill.
    pub clip_waveform: Color32,
    /// Fill of a clip whose audio file is missing.
    pub clip_missing_bg: Color32,
    /// Outline of the clips an element is choosing in playback.
    pub clip_playing_stroke: Color32,
    /// An element's pass number.
    pub pass_text: Color32,
    pub clip_stroke: Color32,
    pub clip_dragging_stroke: Color32,
    pub cue_indicator_text: Color32,
    pub empty_cue_bg: Color32,
    pub empty_cue_text: Color32,
    /// Markers on the ruler, and their lines down through the lanes.
    pub marker: Color32,
    pub marker_line: Color32,
    /// Jump regions on the ruler.
    pub jump_region: Color32,
    /// What is selected on the ruler.
    pub mark_selected: Color32,
    /// A volume curve and the point handle under the pointer, over the graph's background
    /// (`egui::Visuals::extreme_bg_color`).
    pub curve: Color32,
}

impl Default for Theme {
    fn default() -> Self {
        Self::windows95()
    }
}

impl Theme {
    /// Classic Windows 95 inspired palette (medium-light greys with blue selection).
    pub fn windows95() -> Self {
        Self {
            track_bg_primary: Color32::from_rgb(195, 195, 195), // slightly lighter
            track_bg_secondary: Color32::from_rgb(185, 185, 185),
            track_separator: Color32::from_rgb(128, 128, 128), // dark shadow line
            element_bg: Color32::from_rgb(214, 211, 206),      // window face (#D6D3CE)
            element_bg_selected: Color32::from_rgb(0, 0, 128), // classic navy selection
            element_text_selected: Color32::from_rgb(255, 255, 255),
            element_bg_multi: Color32::from_rgb(170, 170, 180), // subtle multi-select
            clip_bg: Color32::from_rgb(0, 128, 128),            // teal accent (Win95 logo color)
            clip_bg_selected: Color32::from_rgb(0, 0, 160),     // deeper blue
            playhead: Color32::from_rgb(200, 0, 0),             // red for visibility
            ruler_text: Color32::from_rgb(0, 0, 0),             // black text
            ruler_lines: Color32::from_rgb(110, 110, 110),      // subtle darker tick lines
            timeline_bg: Color32::from_rgb(180, 180, 180),      // base workspace grey
            dnd_hover_overlay: Color32::from_rgba_unmultiplied(80, 100, 80, 128),
            element_name_text: Color32::from_rgb(32, 32, 32),
            element_type_text: Color32::from_rgb(60, 60, 60),
            stack_indicator_text: Color32::from_rgb(100, 100, 60),
            lane_divider: Color32::from_rgb(140, 140, 140),
            clip_text: Color32::from_rgb(255, 255, 255),
            clip_waveform: Color32::from_rgba_unmultiplied(255, 255, 255, 150),
            clip_playing_stroke: Color32::from_rgb(255, 200, 0),
            clip_missing_bg: Color32::from_rgb(140, 30, 30),
            pass_text: Color32::from_rgb(120, 40, 0),
            clip_stroke: Color32::from_rgb(0, 0, 0),
            clip_dragging_stroke: Color32::from_rgb(255, 255, 255),
            cue_indicator_text: Color32::from_rgb(50, 50, 50),
            empty_cue_bg: Color32::from_rgb(170, 170, 170),
            empty_cue_text: Color32::from_rgb(70, 70, 70),
            marker: Color32::from_rgb(150, 60, 0),
            marker_line: Color32::from_rgba_unmultiplied(150, 60, 0, 70),
            jump_region: Color32::from_rgb(0, 110, 90),
            mark_selected: Color32::from_rgb(0, 0, 160),
            curve: Color32::from_rgb(0, 0, 160),
        }
    }

    /// Derive a semantic palette from a host's [`egui::Visuals`] (light or dark).
    pub fn from_visuals(visuals: &egui::Visuals) -> Self {
        let dark = visuals.dark_mode;
        let panel = visuals.panel_fill;
        let extreme = visuals.extreme_bg_color;
        let border = visuals.widgets.noninteractive.bg_stroke.color;
        let text = visuals.text_color();
        let weak = visuals.weak_text_color();
        let selection = visuals.selection.bg_fill;

        let timeline_bg = blend(panel, extreme, 0.35);
        let track_bg_primary = blend(panel, extreme, 0.15);
        let track_bg_secondary = blend(panel, extreme, 0.45);
        let element_bg = visuals.widgets.inactive.bg_fill;
        let element_bg_multi = blend(element_bg, selection, 0.35);

        let (clip_bg, clip_bg_selected, marker, jump_region, mark_selected) = if dark {
            (
                Color32::from_rgb(28, 110, 118),
                Color32::from_rgb(52, 108, 196),
                Color32::from_rgb(230, 145, 70),
                Color32::from_rgb(42, 148, 126),
                Color32::from_rgb(105, 165, 255),
            )
        } else {
            (
                Color32::from_rgb(0, 122, 128),
                Color32::from_rgb(30, 82, 178),
                Color32::from_rgb(165, 72, 10),
                Color32::from_rgb(0, 116, 94),
                Color32::from_rgb(24, 72, 175),
            )
        };
        let marker_line = Color32::from_rgba_unmultiplied(marker.r(), marker.g(), marker.b(), 80);

        Self {
            track_bg_primary,
            track_bg_secondary,
            track_separator: border,
            element_bg,
            element_bg_selected: selection,
            element_text_selected: if dark {
                Color32::WHITE
            } else {
                visuals.selection.stroke.color
            },
            element_bg_multi,
            clip_bg,
            clip_bg_selected,
            playhead: if dark {
                Color32::from_rgb(235, 75, 75)
            } else {
                Color32::from_rgb(200, 30, 30)
            },
            ruler_text: text,
            ruler_lines: border,
            timeline_bg,
            dnd_hover_overlay: Color32::from_rgba_unmultiplied(80, 140, 100, 110),
            element_name_text: text,
            element_type_text: weak,
            stack_indicator_text: visuals.warn_fg_color,
            lane_divider: blend(border, panel, 0.35),
            clip_text: Color32::WHITE,
            clip_waveform: Color32::from_rgba_unmultiplied(255, 255, 255, 160),
            clip_playing_stroke: Color32::from_rgb(255, 200, 0),
            clip_missing_bg: Color32::from_rgb(150, 38, 38),
            pass_text: visuals.warn_fg_color,
            clip_stroke: if dark {
                Color32::from_rgb(18, 18, 22)
            } else {
                Color32::from_rgb(35, 35, 35)
            },
            clip_dragging_stroke: Color32::WHITE,
            cue_indicator_text: weak,
            empty_cue_bg: timeline_bg,
            empty_cue_text: weak,
            marker,
            marker_line,
            jump_region,
            mark_selected,
            // The same blue: it stands out from both the panels and the graph's background.
            curve: mark_selected,
        }
    }
}

/// Linear RGB blend between opaque colours `a` (`t = 0`) and `b` (`t = 1`).
fn blend(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| (f32::from(x) * (1.0 - t) + f32::from(y) * t).round() as u8;
    Color32::from_rgb(mix(a.r(), b.r()), mix(a.g(), b.g()), mix(a.b(), b.b()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_visuals_adapts_to_dark_and_light_modes() {
        let dark = Theme::from_visuals(&egui::Visuals::dark());
        let light = Theme::from_visuals(&egui::Visuals::light());
        assert!(
            dark.timeline_bg.r() < 80 && light.timeline_bg.r() > 180,
            "dark={:?}, light={:?}",
            dark.timeline_bg,
            light.timeline_bg
        );
        assert_ne!(dark, light);
    }

    #[test]
    fn context_theme_override_is_scoped_and_clearable() {
        let ctx_a = egui::Context::default();
        let ctx_b = egui::Context::default();
        let custom = Theme::windows95();
        set(&ctx_a, custom.clone());
        assert_eq!(of(&ctx_a), custom);
        assert_ne!(of(&ctx_b), custom, "other contexts keep host visuals");
        clear(&ctx_a);
        assert_eq!(
            of(&ctx_a),
            Theme::from_visuals(&ctx_a.global_style().visuals)
        );
    }
}

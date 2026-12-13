//! The desktop `eframe` application hosting [`opentone_ui`].

use crate::dialogs::SystemDialogs;
use crate::platform;
use opentone_core::state::DawState;
use opentone_runtime::AudioEngineHandle;
use opentone_ui::app::{HostHints, draw_ui_with};

/// Main DAW desktop application.
pub struct DawApp {
    engine_handle: AudioEngineHandle,
    state: DawState,
}

impl DawApp {
    pub fn new(cc: &eframe::CreationContext<'_>, engine_handle: AudioEngineHandle) -> Self {
        let sample_rate = engine_handle.sample_rate;
        let mut state = DawState::new(sample_rate);
        state.recent = opentone_core::recent::RecentProjects::default_file()
            .map(opentone_core::recent::RecentProjects::load);
        opentone_core::handlers::project::reopen_last_project(&mut state, &engine_handle);

        // Apply Windows 95 style visuals and editor palette once at startup
        let theme = opentone_ui::ui::theme::Theme::windows95();
        opentone_ui::ui::theme::set(&cc.egui_ctx, theme.clone());
        apply_windows95_style(&cc.egui_ctx, &theme);

        Self {
            engine_handle,
            state,
        }
    }
}

impl eframe::App for DawApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let file_drops_unavailable = platform::file_drops_unavailable().then(|| {
            (
                format!("Dropping files needs {}=1 under Wayland", platform::X11_ENV),
                "The windowing library cannot receive drag and drop on Wayland; \
                 with this set the editor runs through XWayland."
                    .to_string(),
            )
        });
        let hints = HostHints {
            pointer_in_window: pointer_for_drops(ui.ctx(), platform::pointer_in_window),
            file_drops_unavailable,
        };
        draw_ui_with(
            &mut self.state,
            &mut self.engine_handle,
            &SystemDialogs,
            &hints,
            ui,
        );

        // Request repaint to keep playhead updated
        ui.ctx().request_repaint();
    }
}

/// Where files dropped this frame landed, from `query` (which asks the system, so a round
/// trip to the display server on Linux); not asked when nothing was dropped.
fn pointer_for_drops(
    ctx: &egui::Context,
    query: impl FnOnce(&egui::Context) -> Option<egui::Pos2>,
) -> Option<egui::Pos2> {
    let dropped = ctx.input(|i| !i.raw.dropped_files.is_empty());
    if dropped { query(ctx) } else { None }
}

/// Apply a Windows95 inspired egui style (three-tone greys, inset/outset look)
pub fn apply_windows95_style(ctx: &egui::Context, theme: &opentone_ui::ui::theme::Theme) {
    use egui::{Stroke, Visuals, style::Selection};
    let mut style = (*ctx.global_style()).clone();

    // Base greys
    let light = egui::Color32::from_rgb(240, 240, 240); // button highlight
    let mid = egui::Color32::from_rgb(214, 211, 206); // face
    let dark = egui::Color32::from_rgb(128, 128, 128); // shadow
    let darker = egui::Color32::from_rgb(64, 64, 64); // deep shadow

    let mut visuals = Visuals::light();
    visuals.panel_fill = mid; // background panels
    visuals.window_fill = mid;
    visuals.widgets.noninteractive.bg_fill = mid;
    visuals.widgets.inactive.bg_fill = mid;
    visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(222, 219, 214);
    visuals.widgets.active.bg_fill = egui::Color32::from_rgb(200, 197, 192);
    visuals.widgets.open.bg_fill = visuals.widgets.active.bg_fill;
    // Black text in every state. Not through `override_text_color`: that would also win over
    // `selection.stroke`, leaving selected (navy) toggles and labels with black text.
    for widget in [
        &mut visuals.widgets.noninteractive,
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.active,
        &mut visuals.widgets.open,
    ] {
        widget.fg_stroke = Stroke::new(1.0_f32, egui::Color32::BLACK);
    }
    visuals.window_stroke = Stroke::new(1.0_f32, dark);
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, dark);
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, darker);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, darker);
    visuals.selection = Selection {
        bg_fill: theme.clip_bg_selected, // navy-ish
        stroke: Stroke::new(1.0_f32, light),
    };
    visuals.extreme_bg_color = light; // used for sunken panels
    visuals.code_bg_color = egui::Color32::from_rgb(235, 235, 235);
    // Current egui version removed direct rounding fields or changed them; rely on square defaults.

    style.visuals = visuals;
    style.spacing.button_padding = egui::vec2(6.0, 2.0);
    style.spacing.item_spacing = egui::vec2(6.0, 4.0);
    // Adjust window margins (convert to i8 bounds if needed by API). Here we just tweak existing margins.
    // window_margin fields are i8 in this egui version
    style.spacing.window_margin.left = 6;
    style.spacing.window_margin.right = 6;
    style.spacing.window_margin.top = 6;
    style.spacing.window_margin.bottom = 6;
    style.visuals.indent_has_left_vline = false; // cleaner retro look
    // The same look whichever theme the system asks for.
    ctx.set_style_of(egui::Theme::Light, style.clone());
    ctx.set_style_of(egui::Theme::Dark, style);
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentone_ui::ui::curve_editor::curve_editor;
    use opentone_ui::ui::theme::{self, Theme};

    /// WCAG contrast ratio of two opaque colours: 1 (the same) to 21 (black on white).
    fn contrast(a: egui::Color32, b: egui::Color32) -> f32 {
        let luminance = |c: egui::Color32| {
            let [r, g, b, _] = egui::Rgba::from(c).to_array();
            0.2126 * r + 0.7152 * g + 0.0722 * b
        };
        let (la, lb) = (luminance(a), luminance(b));
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    }

    #[derive(Debug)]
    struct Dropped;

    impl egui::DroppedFile for Dropped {
        fn path(&self) -> &std::path::Path {
            "/audio/kick.wav".as_ref()
        }
        fn bytes(&self) -> Result<Vec<u8>, String> {
            Ok(Vec::new())
        }
    }

    #[test]
    fn the_system_is_asked_for_the_pointer_only_when_files_are_dropped() {
        let ctx = egui::Context::default();
        let queries = std::cell::Cell::new(0);
        let frame = |input: egui::RawInput| {
            let mut output = ctx.run_ui(input, |ui| {
                pointer_for_drops(ui.ctx(), |_| {
                    queries.set(queries.get() + 1);
                    Some(egui::pos2(1.0, 2.0))
                });
            });
            output.textures_delta.clear();
        };
        frame(egui::RawInput::default());
        frame(egui::RawInput::default());
        assert_eq!(queries.get(), 0);
        frame(egui::RawInput {
            dropped_files: vec![std::sync::Arc::new(Dropped) as egui::DroppedFileHandle],
            ..Default::default()
        });
        assert_eq!(queries.get(), 1);
    }

    #[test]
    fn the_volume_curve_stands_out_from_its_background_in_the_desktop_style() {
        let ctx = egui::Context::default();
        theme::set(&ctx, Theme::windows95());
        apply_windows95_style(&ctx, &Theme::windows95());
        let points = [(0.0, 0.0), (1.0, -24.0)];
        let mut background = None;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            background = Some(ui.visuals().extreme_bg_color);
            curve_editor(ui, &points, (0.0, 1.0), None);
        });
        output.textures_delta.clear();
        // The curve is the only line of more than two points.
        let curve = output
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Path(path) if path.points.len() > 2 => Some(path.stroke.color.clone()),
                _ => None,
            })
            .expect("a curve is drawn");
        let egui::epaint::ColorMode::Solid(curve) = curve else {
            panic!("a solid curve");
        };
        let ratio = contrast(curve, background.unwrap());
        assert!(ratio >= 3.0, "contrast {ratio}");
    }
}

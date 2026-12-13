//! The desktop `eframe` application hosting [`daw_ui`].

use crate::dialogs::SystemDialogs;
use crate::platform;
use daw_core::state::DawState;
use daw_ui::app::{HostHints, draw_ui_with};
use runtime::AudioEngineHandle;

/// Main DAW desktop application.
pub struct DawApp {
    engine_handle: AudioEngineHandle,
    state: DawState,
}

impl DawApp {
    pub fn new(cc: &eframe::CreationContext<'_>, engine_handle: AudioEngineHandle) -> Self {
        let sample_rate = engine_handle.sample_rate;
        let mut state = DawState::new(sample_rate);
        state.recent = daw_core::recent::RecentProjects::default_file()
            .map(daw_core::recent::RecentProjects::load);
        daw_core::handlers::project::reopen_last_project(&mut state, &engine_handle);

        // Apply Windows 95 style visuals and editor palette once at startup
        let theme = daw_ui::ui::theme::Theme::windows95();
        daw_ui::ui::theme::set(&cc.egui_ctx, theme.clone());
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
            pointer_in_window: platform::pointer_in_window(ui.ctx()),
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

/// Apply a Windows95 inspired egui style (three-tone greys, inset/outset look)
pub fn apply_windows95_style(ctx: &egui::Context, theme: &daw_ui::ui::theme::Theme) {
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

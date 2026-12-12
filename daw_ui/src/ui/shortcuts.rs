//! The list of keyboard and mouse shortcuts, shown with `?`.

use daw_core::state::DawState;
use eframe::egui;

/// Every shortcut, by section: (keys or gesture, what it does). Keep in step with
/// `app::handle_shortcuts` and the timeline's mouse handling.
pub const SHORTCUTS: &[(&str, &[(&str, &str)])] = &[
    (
        "Keyboard (Cmd for Ctrl on macOS)",
        &[
            ("Space", "Play or pause"),
            ("Home or Enter", "Back to the start"),
            (
                "Delete or Backspace",
                "Delete the selected clip or elements",
            ),
            ("Ctrl+D", "Duplicate the selected elements"),
            ("Ctrl+Shift+D", "Duplicate them as links"),
            ("M", "Add a marker at the playhead"),
            ("Ctrl+C / Ctrl+X", "Copy / cut the selected elements"),
            (
                "Ctrl+V",
                "Paste them at the playhead, on the selected element's track",
            ),
            ("Ctrl+Shift+V", "Paste them as links of the copied elements"),
            ("Ctrl+Z", "Undo"),
            ("Ctrl+Shift+Z or Ctrl+Y", "Redo"),
            ("Ctrl+S", "Save"),
            ("Ctrl+Shift+S", "Save as"),
            ("Escape", "Close a menu, this list or the save prompt"),
            ("?", "Show or hide this list"),
        ],
    ),
    (
        "Timeline",
        &[
            ("Wheel, Ctrl+wheel or pinch", "Zoom around the pointer"),
            (
                "Shift+wheel, sideways swipe or middle-drag",
                "Scroll through time",
            ),
            (
                "Drag a clip",
                "Move it; pulled past its element's edge, the edge follows",
            ),
            ("Alt+drag a clip up or down", "Set its gain"),
            ("Drag a clip's left or right edge", "Trim it"),
            (
                "Drag a handle at a clip's top corner",
                "Set its fade in or fade out",
            ),
            (
                "Click a track's header",
                "Select the track, to edit its settings",
            ),
            ("Drag an element", "Move it, with the rest of the selection"),
            (
                "Ctrl+click an element",
                "Add it to or take it from the selection",
            ),
            ("Right-click", "Menu for what is under the pointer"),
            ("Click or drag on the ruler", "Move the playhead"),
            ("Shift+drag on the ruler", "Loop over the range dragged"),
            (
                "Drag a marker or a jump region on the ruler",
                "Move it (a region's edges resize it)",
            ),
            (
                "Drag a loop end, or Alt+click the ruler",
                "Move the loop's start or end",
            ),
        ],
    ),
    (
        "Assets",
        &[
            ("Drag an asset onto a track", "Place it there"),
            ("Drop files or folders on the window", "Add them to Assets"),
            ("The play button beside an asset", "Listen to it"),
        ],
    ),
];

/// Show the list while it is open; Escape or a click outside closes it.
pub fn show(state: &mut DawState, ctx: &egui::Context) {
    if !state.shortcuts_open {
        return;
    }
    let modal = egui::Modal::new(egui::Id::unique("shortcuts")).show(ctx, |ui| {
        ui.heading("Shortcuts");
        for (section, entries) in SHORTCUTS {
            ui.add_space(6.0);
            ui.strong(*section);
            egui::Grid::new(section)
                .num_columns(2)
                .spacing([16.0, 2.0])
                .show(ui, |ui| {
                    for (keys, action) in *entries {
                        ui.monospace(*keys);
                        ui.label(*action);
                        ui.end_row();
                    }
                });
        }
    });
    if modal.should_close() {
        state.shortcuts_open = false;
    }
}

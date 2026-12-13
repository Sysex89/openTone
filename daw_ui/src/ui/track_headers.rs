use crate::ui::context_menu::ContextMenu;
use crate::ui::icons::Icon;
use crate::{AudioEngineHandle, ui::name_field::name_field};
use opentone_core::{
    handlers::commands,
    handlers::cue_edits::{CueEdits, LayerMix},
    state::{DawState, MenuTarget},
};
use opentone_runtime::LayerInfo;

/// The column left of the timeline's lanes: the master fader beside the ruler, then a header
/// beside each track with its name and mix controls (mute / solo / volume / pan), and
/// buttons to move it up or down or delete it. Right-clicking a header opens the track's
/// menu.
///
/// A narrow column gets compact headers: the name has the top row to itself, volume and pan
/// are number fields named by their hover text, and moving and deleting the track are left
/// to its menu.
pub struct TrackHeaders;

/// A change to the order or set of tracks, applied after the headers are drawn.
enum TrackEdit {
    Move { layer_id: u64, new_index: usize },
    Delete { layer_id: u64 },
}

/// Space around the controls inside a header.
const MARGIN: f32 = 4.0;

/// Narrowest width inside a header (less its margins) that holds the full layout.
const FULL_WIDTH: f32 = 170.0;

/// Narrowest a mix slider's rail gets; with less room it is left out (its number field can
/// be dragged too).
const MIN_SLIDER_WIDTH: f32 = 30.0;

impl TrackHeaders {
    /// Draw the column in `column`, whose top is level with the top of the ruler. Track
    /// `i`'s header is level with lane `i`.
    pub fn show(
        state: &mut DawState,
        engine_handle: &mut AudioEngineHandle,
        ui: &mut egui::Ui,
        column: egui::Rect,
    ) {
        let (ruler_height, track_height) = (state.config.ruler_height, state.config.track_height);
        let master_cell =
            egui::Rect::from_min_size(column.min, egui::vec2(column.width(), ruler_height));
        Self::show_master(state, engine_handle, ui, master_cell);

        let (Some(bank_id), Some(cue_id)) = (state.current_bank_id, state.current_cue_id) else {
            return;
        };
        let Some(cue) = state.current_cue() else {
            return;
        };
        let compact = column.width() - 2.0 * MARGIN < FULL_WIDTH;
        let mut track_edit = None;
        let mut menu = None;
        let mut picked = None;
        let selected = state.selection.selected_layer_id;
        let accent = crate::ui::theme::for_ui(ui).clip_playing_stroke;
        let last = cue.layers.len().saturating_sub(1);
        for (index, layer) in cue.layers.iter().enumerate() {
            let rect = egui::Rect::from_min_size(
                egui::pos2(
                    column.left(),
                    master_cell.bottom() + index as f32 * track_height,
                ),
                egui::vec2(column.width(), track_height),
            );
            let painter = ui.painter();
            // The panel's dark ground keeps the controls legible; every other header is
            // shaded, as the lanes alternate.
            if index % 2 == 1 {
                painter.rect_filled(rect, 0.0, ui.visuals().faint_bg_color);
            }
            painter.line_segment(
                [rect.left_top(), rect.right_top()],
                egui::Stroke::new(1.0, crate::ui::theme::for_ui(ui).track_separator),
            );
            // Sensed before the controls, so they keep their own clicks.
            let background = ui.interact(
                rect,
                ui.scope_id().with(("track_header_menu", layer.id)),
                egui::Sense::click(),
            );
            if background.clicked_by(egui::PointerButton::Secondary)
                && let Some(pos) = background.interact_pointer_pos()
            {
                menu = Some((pos, layer.id));
            }
            if background.clicked() {
                picked = Some(layer.id);
            }
            // A bar down the left edge: the volume follows a parameter.
            if let Some(curve) = &layer.volume_curve {
                let bar = egui::Rect::from_min_size(rect.min, egui::vec2(3.0, rect.height()));
                ui.painter().rect_filled(bar, 0.0, accent);
                background.on_hover_text(format!(
                    "Volume follows {} (select the track to edit the curve)",
                    curve.parameter
                ));
            } else {
                background.on_hover_text("Click to select the track");
            }
            if selected == Some(layer.id) {
                ui.painter().rect_stroke(
                    rect.shrink(1.0),
                    0.0,
                    egui::Stroke::new(1.5, accent),
                    egui::StrokeKind::Inside,
                );
            }
            let mut header = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt(("track_header", layer.id))
                    .max_rect(rect.shrink(MARGIN)),
            );
            header.set_clip_rect(rect.intersect(ui.clip_rect()));
            let place = (index, last);
            let ids = (bank_id, cue_id);
            if let Some(edit) = Self::header(&mut header, engine_handle, ids, layer, place, compact)
            {
                track_edit = Some(edit);
            }
        }
        // The line between the headers and the lanes.
        ui.painter().line_segment(
            [column.right_top(), column.right_bottom()],
            egui::Stroke::new(1.0, crate::ui::theme::for_ui(ui).track_separator),
        );
        if let Some(layer_id) = picked {
            state.select_layer(layer_id);
        }
        if let Some((pos, layer_id)) = menu {
            let time = state.playhead_position;
            ContextMenu::open(state, pos, MenuTarget::Track { layer_id, time });
        }
        match track_edit {
            Some(TrackEdit::Move {
                layer_id,
                new_index,
            }) => commands::move_track(state, engine_handle, layer_id, new_index),
            Some(TrackEdit::Delete { layer_id }) => {
                commands::delete_track(state, engine_handle, layer_id)
            }
            None => {}
        }
    }

    /// The master fader, in the cell beside the ruler.
    fn show_master(
        state: &DawState,
        engine_handle: &mut AudioEngineHandle,
        ui: &mut egui::Ui,
        cell: egui::Rect,
    ) {
        let Some(session) = &state.session else {
            return;
        };
        let mut volume = session.global_settings.master_volume;
        let mut row = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("master_fader")
                .max_rect(cell.shrink2(egui::vec2(MARGIN, 0.0)))
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        row.set_clip_rect(cell.intersect(ui.clip_rect()));
        let label = row
            .label("Master")
            .on_hover_text("Level of everything the session plays");
        if mix_slider(&mut row, &mut volume, 0.0..=2.0, Label::Of(label.id)).changed() {
            opentone_core::handlers::session::set_master_volume(
                engine_handle,
                volume,
                crate::ui::drag::drag_under_way(&row),
            );
        }
    }

    /// One track's controls, laid out in `ui` (the header less its margin). Returns a move
    /// or deletion asked for.
    fn header(
        ui: &mut egui::Ui,
        engine_handle: &mut AudioEngineHandle,
        (bank_id, cue_id): (opentone_runtime::BankId, opentone_runtime::CueId),
        layer: &LayerInfo,
        (index, last): (usize, usize),
        compact: bool,
    ) -> Option<TrackEdit> {
        let mut edit = None;
        let (mut volume, mut pan, mut mute, mut solo) =
            (layer.volume, layer.pan, layer.mute, layer.solo);
        let mut changed = false;
        let (vol_label, pan_label) = if compact {
            (Label::Hover("Volume"), Label::Hover("Pan"))
        } else {
            (Label::After("Vol"), Label::After("Pan"))
        };
        // Right to left: the buttons take the room they need, the name field the rest. One
        // row high (a layout of its own would otherwise take the header's whole height).
        let row = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
        let layout = egui::Layout::right_to_left(egui::Align::Center);
        ui.allocate_ui_with_layout(row, layout, |ui| {
            let layer_id = layer.id;
            if !compact {
                edit = track_buttons(ui, layer, index, last);
            }
            let id = egui::Id::unique(("layer_name", bank_id, cue_id, layer_id));
            let (field, renamed) = name_field(ui, id, &layer.name, ui.available_width());
            field.on_hover_text(if compact {
                "Track name (right-click the header to move or delete the track)"
            } else {
                "Track name"
            });
            if let Some(new_name) = renamed {
                CueEdits::new(engine_handle, bank_id, cue_id).rename_layer(layer_id, new_name);
            }
        });
        ui.horizontal(|ui| {
            changed |= ui
                .toggle_value(&mut mute, "M")
                .on_hover_text("Mute")
                .changed();
            changed |= ui
                .toggle_value(&mut solo, "S")
                .on_hover_text("Solo")
                .changed();
            changed |= mix_slider(ui, &mut volume, 0.0..=2.0, vol_label).changed();
        });
        // Right to left: the "C" button, then the slider in the rest.
        let row = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
        ui.allocate_ui_with_layout(row, layout, |ui| {
            if ui.small_button("C").on_hover_text("Center pan").clicked() {
                pan = 0.0;
                changed = true;
            }
            changed |= mix_slider(ui, &mut pan, -1.0..=1.0, pan_label).changed();
        });
        if changed {
            let mix = LayerMix {
                volume,
                pan,
                mute,
                solo,
            };
            CueEdits::new(engine_handle, bank_id, cue_id)
                .during_drag(crate::ui::drag::drag_under_way(ui))
                .set_layer_mix(layer.id, mix);
        }
        edit
    }
}

/// Delete, move down and move up, added right to left. Returns the one clicked.
fn track_buttons(
    ui: &mut egui::Ui,
    layer: &LayerInfo,
    index: usize,
    last: usize,
) -> Option<TrackEdit> {
    let layer_id = layer.id;
    let mut edit = None;
    if ui
        .add(Icon::Delete.button(ui, "Delete track").small())
        .on_hover_text(match layer.elements.len() {
            0 => "Delete track".to_string(),
            n => format!("Delete track and its {n} element(s)"),
        })
        .clicked()
    {
        edit = Some(TrackEdit::Delete { layer_id });
    }
    if ui
        .add_enabled(
            index < last,
            Icon::ArrowDown.button(ui, "Move track down").small(),
        )
        .on_hover_text("Move track down")
        .clicked()
    {
        edit = Some(TrackEdit::Move {
            layer_id,
            new_index: index + 1,
        });
    }
    if ui
        .add_enabled(index > 0, Icon::ArrowUp.button(ui, "Move track up").small())
        .on_hover_text("Move track up")
        .clicked()
    {
        edit = Some(TrackEdit::Move {
            layer_id,
            new_index: index - 1,
        });
    }
    edit
}

/// What names a mix slider.
enum Label<'a> {
    /// Text shown after the slider's value.
    After(&'a str),
    /// Hover text only, where there is no room to show it.
    Hover(&'a str),
    /// A label shown elsewhere.
    Of(egui::Id),
}

/// A slider filling the rest of the row (left out if that is under [`MIN_SLIDER_WIDTH`]),
/// then a two-decimal field holding its value, then the label if it is `After`. Laid out
/// from the right, so whatever the field's width the slider takes exactly the room left and
/// nothing spills past the row's end.
fn mix_slider(
    ui: &mut egui::Ui,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    label: Label<'_>,
) -> egui::Response {
    let size = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
    let layout = egui::Layout::right_to_left(egui::Align::Center);
    ui.allocate_ui_with_layout(size, layout, |ui| {
        let (label_id, hover) = match label {
            Label::After(text) => (Some(ui.label(text).id), None),
            Label::Hover(text) => (None, Some(text)),
            Label::Of(id) => (Some(id), None),
        };
        let name = |response: egui::Response| {
            let response = match label_id {
                Some(id) => response.labelled_by(id),
                None => response,
            };
            match hover {
                Some(text) => response.on_hover_text(text),
                None => response,
            }
        };
        let field = name(
            ui.add(
                egui::DragValue::new(value)
                    .range(range.clone())
                    .speed(0.01)
                    .fixed_decimals(2),
            ),
        );
        let room = ui.available_width() - ui.spacing().item_spacing.x;
        if room < MIN_SLIDER_WIDTH {
            return field;
        }
        ui.spacing_mut().slider_width = room;
        let slider = name(ui.add(egui::Slider::new(value, range).show_value(false)));
        slider.union(field)
    })
    .inner
}

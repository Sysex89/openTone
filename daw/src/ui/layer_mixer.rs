use crate::ui::icons::Icon;
use crate::{
    AudioEngineHandle, handlers::commands, state::DawState, utils::name_field::name_field,
};
use eframe::egui;
use runtime::EngineMessage;

/// The current cue's tracks: name, mix controls (mute / solo / volume / pan), moving a
/// track up or down, and deleting it.
pub struct LayerMixer;

/// A change to the order or set of tracks, applied after the list is drawn.
enum TrackEdit {
    Move { layer_id: u64, new_index: usize },
    Delete { layer_id: u64 },
}

impl LayerMixer {
    pub fn show(state: &mut DawState, engine_handle: &mut AudioEngineHandle, ui: &mut egui::Ui) {
        let (Some(bank_id), Some(cue_id)) = (state.current_bank_id, state.current_cue_id) else {
            return;
        };
        let Some(cue) = state.current_cue() else {
            return;
        };
        if cue.layers.is_empty() {
            return;
        }
        let mut track_edit = None;
        egui::CollapsingHeader::new("Tracks")
            .default_open(true)
            .show(ui, |ui| {
                let last = cue.layers.len() - 1;
                for (index, layer) in cue.layers.iter().enumerate() {
                    let (mut volume, mut pan, mut mute, mut solo) =
                        (layer.volume, layer.pan, layer.mute, layer.solo);
                    let mut changed = false;
                    ui.horizontal(|ui| {
                        let id = egui::Id::unique(("layer_name", bank_id, cue_id, layer.id));
                        let (field, renamed) = name_field(ui, id, &layer.name, 90.0);
                        field.on_hover_text("Track name");
                        if let Some(new_name) = renamed {
                            engine_handle.send(EngineMessage::RenameLayer {
                                bank_id,
                                cue_id,
                                layer_id: layer.id,
                                new_name,
                            });
                        }
                        changed |= ui
                            .toggle_value(&mut mute, "M")
                            .on_hover_text("Mute")
                            .changed();
                        changed |= ui
                            .toggle_value(&mut solo, "S")
                            .on_hover_text("Solo")
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(&mut volume, 0.0..=2.0)
                                    .text("Vol")
                                    .fixed_decimals(2),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(&mut pan, -1.0..=1.0)
                                    .text("Pan")
                                    .fixed_decimals(2),
                            )
                            .changed();
                        if ui.small_button("C").on_hover_text("Center pan").clicked() {
                            pan = 0.0;
                            changed = true;
                        }
                        ui.separator();
                        let layer_id = layer.id;
                        if ui
                            .add_enabled(
                                index > 0,
                                Icon::ArrowUp.button(ui, "Move track up").small(),
                            )
                            .on_hover_text("Move track up")
                            .clicked()
                        {
                            track_edit = Some(TrackEdit::Move {
                                layer_id,
                                new_index: index - 1,
                            });
                        }
                        if ui
                            .add_enabled(
                                index < last,
                                Icon::ArrowDown.button(ui, "Move track down").small(),
                            )
                            .on_hover_text("Move track down")
                            .clicked()
                        {
                            track_edit = Some(TrackEdit::Move {
                                layer_id,
                                new_index: index + 1,
                            });
                        }
                        let elements = layer.elements.len();
                        if ui
                            .add(Icon::Delete.button(ui, "Delete track").small())
                            .on_hover_text(match elements {
                                0 => "Delete track".to_string(),
                                n => format!("Delete track and its {n} element(s)"),
                            })
                            .clicked()
                        {
                            track_edit = Some(TrackEdit::Delete { layer_id });
                        }
                    });
                    if changed {
                        engine_handle.send(EngineMessage::SetLayerMix {
                            bank_id,
                            cue_id,
                            layer_id: layer.id,
                            volume,
                            pan,
                            mute,
                            solo,
                        });
                    }
                }
            });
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
}

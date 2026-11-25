use crate::{AudioEngineHandle, state::DawState};
use eframe::egui;
use runtime::EngineMessage;

/// Per-track mix controls (mute / solo / volume / pan) for the current cue.
pub struct LayerMixer;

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
        egui::CollapsingHeader::new("Tracks")
            .default_open(true)
            .show(ui, |ui| {
                for layer in &cue.layers {
                    let (mut volume, mut pan, mut mute, mut solo) =
                        (layer.volume, layer.pan, layer.mute, layer.solo);
                    let mut changed = false;
                    ui.horizontal(|ui| {
                        ui.add_sized([90.0, 18.0], egui::Label::new(&layer.name).truncate());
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
    }
}

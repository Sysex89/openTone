use eframe::egui;
use crate::state::DawState;
use file_format::export::build::{build_export, ExportOptions};
use crate::project_util::build_project_from_state;
use std::fs;
use anyhow::Result;
use crate::utils::time_format::format_time;
use runtime::EngineMessage;

/// Status panel showing selected item and playhead position
pub struct StatusPanel;

impl StatusPanel {
    pub fn show(state: &mut DawState, engine_handle: &mut runtime::AudioEngineHandle, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("status_panel").show(ctx, |ui| {
            ui.horizontal(|ui| {
                // Show selected item
                ui.label(state.get_selected_path());
                
                ui.separator();
                
                // Show playhead position
                ui.label(format!(
                    "Playhead: {}", 
                    format_time(state.playhead_position, state.sample_rate)
                ));
                ui.separator();
                if ui.button("New Project").clicked() {
                    state.imported_assets.clear();
                    engine_handle.send(EngineMessage::NewProject { name: "Untitled".to_string(), sample_rate: None });
                }
                if ui.button("Save Project").clicked() {
                    if let Err(e) = save_project_logic(state) { eprintln!("Save failed: {e}"); }
                }
                if ui.button("Load Project").clicked() {
                    if let Some(path) = rfd::FileDialog::new().add_filter("Regxis Project", &["rgxproj"]).pick_file() {
                        engine_handle.send(EngineMessage::LoadProject { path });
                    }
                }
                if ui.button("Export Runtime").clicked() {
                    if let Err(e) = attempt_export(state) {
                        eprintln!("Export failed: {e}");
                    }
                }
                ui.separator();
                ui.checkbox(&mut state.snap_enabled, "Snap");
                if state.snap_enabled {
                    // Display interval in ms and allow editing
                    let mut interval_ms: f32 = (state.snap_interval_samples as f32 / state.sample_rate as f32) * 1000.0;
                    let slider = egui::Slider::new(&mut interval_ms, 5.0..=1000.0).logarithmic(true).text("ms");
                    if ui.add(slider).changed() {
                        interval_ms = interval_ms.max(1.0);
                        state.snap_interval_samples = ((interval_ms / 1000.0) * state.sample_rate as f32) as u64;
                        state.snap_interval_samples = state.snap_interval_samples.max(1);
                    }
                }
            });
        });
    }
}

fn attempt_export(state: &DawState) -> Result<()> {
    let project = if let Some(p) = build_project_from_state(state) { p } else { return Ok(()); };
    let artifact = build_export(&project, &ExportOptions::default())?;
    fs::create_dir_all("build/export")?;
    let bytes = file_format::export::serialize::serialize_runtime(&artifact.session, file_format::export::serialize::RuntimeEncoding::Bincode)?;
    fs::write("build/export/session.otex", bytes)?;
    // Write diagnostics as JSON for inspection
    let diag_json = serde_json::to_string_pretty(&artifact.diagnostics)?;
    fs::write("build/export/diagnostics.json", diag_json)?;
    Ok(())
}

fn save_project_logic(state: &DawState) -> Result<()> {
    // Choose a file path
    if let Some(path) = rfd::FileDialog::new().set_file_name("untitled.rgxproj").save_file() {
        let project = if let Some(p) = build_project_from_state(state) { p } else { return Ok(()); };
        let json = serde_json::to_string_pretty(&project)?;
        fs::write(&path, json)?;
        // Notify engine of project path (placeholder persistence)
        // Inform engine of path (placeholder implementation)
        // Need engine handle to send message; currently omitted here due to signature limits.
    }
    Ok(())
}
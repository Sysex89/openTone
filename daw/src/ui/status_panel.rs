use eframe::egui;
use crate::state::DawState;
use file_format::{export::build::{build_export, ExportOptions}, project::model::*};
use runtime::ElementType;
use std::fs;
use anyhow::Result;
use crate::utils::time_format::format_time;

/// Status panel showing selected item and playhead position
pub struct StatusPanel;

impl StatusPanel {
    pub fn show(state: &DawState, ctx: &egui::Context) {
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
                if ui.button("Export Runtime").clicked() {
                    if let Err(e) = attempt_export(state) {
                        eprintln!("Export failed: {e}");
                    }
                }
            });
        });
    }
}

fn attempt_export(state: &DawState) -> Result<()> {
    // Build a minimal Project from DawState (current session snapshot only)
    let session_info = if let Some(s) = &state.session { s } else { return Ok(()); };
    let mut banks: Vec<ProjectBank> = Vec::new();
    for b in &session_info.banks {
        let mut cues = Vec::new();
        for c in &b.cue_infos {
            let mut layers = Vec::new();
            for l in &c.layers {
                let mut elements = Vec::new();
                for e in &l.elements {
                    let clips = e.clips.iter().map(|clip| ProjectClip {
                        name: clip.name.clone(),
                        asset_path: clip.asset_id.clone(),
                        element_offset_samples: clip.element_offset_samples,
                        length_samples: clip.length_samples,
                        gain_db: None,
                    }).collect();
                    let behavior = match e.element_type {
                        ElementType::Sequential => ElementPlaybackMode::Sequential,
                        ElementType::RoundRobin => ElementPlaybackMode::RoundRobin,
                        ElementType::Random => ElementPlaybackMode::Random,
                        // For element types not representable yet in project schema
                        ElementType::Conditional | ElementType::Crossfade => ElementPlaybackMode::Sequential,
                    };
                    elements.push(ProjectElement {
                        name: e.name.clone(),
                        behavior,
                        start_time_samples: e.start_time_samples,
                        duration_samples: e.duration_samples,
                        clips,
                    });
                }
                layers.push(ProjectLayer { elements });
            }
            cues.push(ProjectCue { name: c.name.clone(), layers, loop_enabled: Some(c.loop_enabled), loop_start: Some(c.loop_start), loop_end: Some(c.loop_end) });
        }
        banks.push(ProjectBank { name: b.name.clone(), cues });
    }
    let project = Project {
        version: file_format::CURRENT_PROJECT_VERSION,
        session: ProjectSession { sample_rate: state.sample_rate, banks },
        ui_state: None,
        metadata: None,
        assets: state.imported_assets.iter().cloned().map(|path| ProjectAsset { path }).collect(),
        extras: None,
    };
    let artifact = build_export(&project, &ExportOptions::default())?;
    fs::create_dir_all("build/export")?;
    let bytes = file_format::export::serialize::serialize_runtime(&artifact.session, file_format::export::serialize::RuntimeEncoding::Bincode)?;
    fs::write("build/export/session.otex", bytes)?;
    // Write diagnostics as JSON for inspection
    let diag_json = serde_json::to_string_pretty(&artifact.diagnostics)?;
    fs::write("build/export/diagnostics.json", diag_json)?;
    Ok(())
}
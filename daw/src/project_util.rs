use crate::state::DawState;
use file_format::project::model::*;
use runtime::ElementType;

/// Build a Project object snapshot from current DawState / SessionInfo.
/// Returns None if no session loaded yet.
pub fn build_project_from_state(state: &DawState) -> Option<Project> {
    let session_info = state.session.as_ref()?;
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
                layers.push(ProjectLayer { 
                    elements,
                    volume: Some(l.volume),
                    pan: Some(l.pan),
                    mute: Some(l.mute),
                    solo: Some(l.solo),
                });
            }
            cues.push(ProjectCue { name: c.name.clone(), layers, loop_enabled: Some(c.loop_enabled), loop_start: Some(c.loop_start), loop_end: Some(c.loop_end) });
        }
        banks.push(ProjectBank { name: b.name.clone(), cues });
    }
    let ui_state = UiState {
        last_selected_cue: state.current_cue().map(|c| c.name.clone()),
        zoom: Some(state.viewport.zoom),
        snap_enabled: Some(state.snap_enabled),
        snap_interval_samples: Some(state.snap_interval_samples),
    };
    // Pull runtime metadata if later integrated; for now synthesize minimal placeholder.
    let metadata = Some(ProjectMetadata { 
        title: Some(session_info.name.clone()),
        version: Some("0.1.0".to_string()),
        author: None,
        description: None,
        created_date: None,
        modified_date: None,
        tags: None,
    });
    let project = Project {
        version: file_format::CURRENT_PROJECT_VERSION,
        session: ProjectSession { sample_rate: state.sample_rate, banks },
        ui_state: Some(ui_state),
        metadata,
        assets: state.imported_assets.iter().cloned().map(|path| ProjectAsset { path }).collect(),
        extras: None,
    };
    Some(project)
}
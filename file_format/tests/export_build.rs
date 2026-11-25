use file_format::export::build::{ExportOptions, build_export};
use file_format::project::model::*;

fn demo_project() -> Project {
    Project {
        version: file_format::CURRENT_PROJECT_VERSION,
        session: ProjectSession {
            sample_rate: 48000,
            banks: vec![ProjectBank {
                name: "BankA".into(),
                cues: vec![ProjectCue {
                    name: "Cue1".into(),
                    layers: vec![ProjectLayer {
                        elements: vec![ProjectElement {
                            name: "Elem1".into(),
                            behavior: ElementPlaybackMode::Sequential,
                            start_time_samples: 0,
                            duration_samples: 48000,
                            clips: vec![
                                ProjectClip {
                                    name: "ClipA".into(),
                                    asset_path: "assets/a.wav".into(),
                                    element_offset_samples: 0,
                                    length_samples: 24000,
                                    gain_db: Some(-3.0),
                                },
                                ProjectClip {
                                    name: "ClipB".into(),
                                    asset_path: "assets/b.wav".into(),
                                    element_offset_samples: 24000,
                                    length_samples: 30000,
                                    gain_db: None,
                                },
                            ],
                        }],
                        ..Default::default()
                    }],
                    loop_enabled: None,
                    loop_start: None,
                    loop_end: None,
                }],
            }],
        },
        ui_state: None,
        metadata: None,
        assets: vec![],
        extras: None,
    }
}

#[test]
fn export_build_basic() {
    let project = demo_project();
    let artifact = build_export(&project, &ExportOptions::default()).expect("export");
    assert_eq!(artifact.session.cues.len(), 1);
    let cue = &artifact.session.cues[0];
    assert_eq!(cue.layers.len(), 1);
    let layer = &cue.layers[0];
    assert_eq!(layer.elements.len(), 1);
    let element = &layer.elements[0];
    assert_eq!(element.clips.len(), 2);
    // second clip trimmed since element duration = 48000 and clip would extend to 24000 + 30000 = 54000
    let second = &element.clips[1];
    assert_eq!(second.length_samples, 24000); // trimmed to fit
    assert!(
        artifact
            .diagnostics
            .iter()
            .any(|d| d.code == "CLIP_TRIMMED")
    );
}

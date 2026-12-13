use opentone_format::{
    export::build::{ExportOptions, build_export},
    project::model::*,
};

#[test]
fn export_conditional_element_json_structure() {
    let project = Project {
        version: opentone_format::version::CURRENT_PROJECT_VERSION,
        session: ProjectSession {
            sample_rate: 48000,
            master_volume: 1.0,
            fade_ms: 100,
            buses: default_project_buses(),
            banks: vec![ProjectBank {
                name: "Bank".into(),
                load_priority: opentone_format::LoadPriority::Essential,
                cues: vec![ProjectCue {
                    tempo: Vec::new(),
                    bus: default_bus_name(),
                    sfx: Default::default(),
                    name: "Cue".into(),
                    layers: vec![ProjectLayer {
                        effects: Vec::new(),
                        elements: vec![ProjectElement {
                            random: None,
                            link: None,
                            name: "Cond".into(),
                            behavior: ElementPlaybackMode::Conditional(ConditionalSpec {
                                strategy: ConditionStrategy::FirstMatch,
                                default_clip: Some(1),
                                rules: vec![ConditionRule {
                                    predicate: ConditionPredicate::PlayheadRange {
                                        start: 0,
                                        end: 1000,
                                    },
                                    target_clip: 0,
                                    weight: None,
                                    priority: Some(1),
                                }],
                                switch: Default::default(),
                            }),
                            start_time_samples: 0,
                            duration_samples: 10_000,
                            clips: vec![
                                ProjectClip {
                                    name: "A".into(),
                                    asset_path: "a.wav".into(),
                                    element_offset_samples: 0,
                                    length_samples: 1000,
                                    gain_db: None,
                                    silent: false,
                                    source_offset_samples: 0,
                                    fade_in_samples: 0,
                                    fade_out_samples: 0,
                                    fade_curve: None,
                                },
                                ProjectClip {
                                    name: "B".into(),
                                    asset_path: "b.wav".into(),
                                    element_offset_samples: 1000,
                                    length_samples: 1000,
                                    gain_db: None,
                                    silent: false,
                                    source_offset_samples: 0,
                                    fade_in_samples: 0,
                                    fade_out_samples: 0,
                                    fade_curve: None,
                                },
                            ],
                        }],
                        ..Default::default()
                    }],
                    loop_enabled: None,
                    loop_start: None,
                    loop_end: None,
                    markers: Vec::new(),
                    jumps: Vec::new(),
                    exit: Default::default(),
                    entry: Default::default(),
                    leave: Default::default(),
                    enter: Default::default(),
                    stinger: Default::default(),
                    rules: Vec::new(),
                }],
            }],
            parameters: vec![],
            duck: Default::default(),
            parameter_labels: Vec::new(),
            state_groups: Vec::new(),
        },
        ui_state: None,
        metadata: None,
        assets: vec![
            ProjectAsset {
                path: "a.wav".into(),
            },
            ProjectAsset {
                path: "b.wav".into(),
            },
        ],
        extras: None,
    };

    let artifact =
        build_export(&project, &ExportOptions::default()).expect("export should succeed");
    let session = artifact.session;
    assert_eq!(session.cues.len(), 1);
    let cue = &session.cues[0];
    let el = &cue.layers[0].elements[0];
    assert!(matches!(
        el.behavior,
        opentone_format::export::model::RuntimePlaybackMode::Conditional
    ));
    let params = el.params.as_ref().expect("params present");
    // Basic structural assertions
    let strategy = params.get("strategy").and_then(|v| v.as_str()).unwrap();
    assert_eq!(strategy, "FirstMatch");
    assert_eq!(params.get("default_clip").and_then(|v| v.as_u64()), Some(1));
    let rules = params
        .get("rules")
        .and_then(|v| v.as_array())
        .expect("rules array");
    assert_eq!(rules.len(), 1);
    let rule0 = &rules[0];
    assert_eq!(rule0.get("target_clip").and_then(|v| v.as_u64()), Some(0));
    let pred = rule0.get("predicate").expect("predicate");
    assert_eq!(
        pred.get("kind").and_then(|v| v.as_str()),
        Some("PlayheadRange")
    );
}

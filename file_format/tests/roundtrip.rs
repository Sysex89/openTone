use file_format::behavior::{behavior_from_params, behavior_params};
use file_format::project::load::load_project_from_reader;
use file_format::project::model::*;
use file_format::project::save::save_project_to_writer;

fn kind_name(mode: &ElementPlaybackMode) -> &'static str {
    match mode {
        ElementPlaybackMode::Sequential => "Sequential",
        ElementPlaybackMode::RoundRobin => "RoundRobin",
        ElementPlaybackMode::Random => "Random",
        ElementPlaybackMode::Crossfade(_) => "Crossfade",
        ElementPlaybackMode::Conditional(_) => "Conditional",
        ElementPlaybackMode::Unknown => "Unknown",
    }
}

fn all_behaviors() -> Vec<ElementPlaybackMode> {
    vec![
        ElementPlaybackMode::Sequential,
        ElementPlaybackMode::RoundRobin,
        ElementPlaybackMode::Random,
        ElementPlaybackMode::Crossfade(CrossfadeSpec {
            curve: Some("EqualPower".into()),
        }),
        ElementPlaybackMode::Conditional(ConditionalSpec {
            strategy: ConditionStrategy::Weighted,
            default_clip: Some(2),
            rules: vec![
                ConditionRule {
                    predicate: ConditionPredicate::Always,
                    target_clip: 0,
                    weight: Some(0.25),
                    priority: Some(3),
                },
                ConditionRule {
                    predicate: ConditionPredicate::PlayheadRange { start: 10, end: 20 },
                    target_clip: 1,
                    weight: None,
                    priority: None,
                },
                ConditionRule {
                    predicate: ConditionPredicate::LoopCountModulo {
                        modulo: 4,
                        equals: 1,
                    },
                    target_clip: 2,
                    weight: None,
                    priority: None,
                },
                ConditionRule {
                    predicate: ConditionPredicate::RandomChance { probability: 0.5 },
                    target_clip: 0,
                    weight: None,
                    priority: None,
                },
                ConditionRule {
                    predicate: ConditionPredicate::ExternalParamCmp {
                        key: "health".into(),
                        op: CmpOp::Le,
                        value: 0.25,
                    },
                    target_clip: 1,
                    weight: None,
                    priority: None,
                },
            ],
            switch: file_format::project::model::SwitchSpec {
                fade_ms: Some(50),
                curve: Some("Linear".into()),
                on: Some(file_format::project::model::SwitchOn::NextPass),
            },
        }),
    ]
}

#[test]
fn behavior_params_round_trip() {
    for mode in all_behaviors() {
        let params = behavior_params(&mode);
        let back = behavior_from_params(kind_name(&mode), params.as_ref());
        // Debug output is a convenient structural equality check (the model has no PartialEq).
        assert_eq!(format!("{mode:?}"), format!("{back:?}"));
    }
}

fn sample_project() -> Project {
    let elements = all_behaviors()
        .into_iter()
        .enumerate()
        .map(|(i, behavior)| ProjectElement {
            random: matches!(behavior, ElementPlaybackMode::Random).then(|| {
                file_format::project::model::RandomSpec {
                    shuffle: true,
                    avoid_last: Some(3),
                    weights: vec![2.0, 0.5],
                    remember: true,
                }
            }),
            link: (i < 2).then_some(0),
            name: format!("E{i}"),
            behavior,
            start_time_samples: i as u64 * 1000,
            duration_samples: 1000,
            clips: vec![ProjectClip {
                name: "a".into(),
                asset_path: "a.wav".into(),
                element_offset_samples: 5,
                length_samples: 900,
                gain_db: Some(-6.0),
                silent: false,
                source_offset_samples: 300,
                fade_in_samples: 10,
                fade_out_samples: 20,
                fade_curve: Some(file_format::project::model::FadeCurve::EqualPower),
            }],
        })
        .collect();
    Project {
        version: file_format::CURRENT_PROJECT_VERSION,
        session: ProjectSession {
            sample_rate: 44_100,
            master_volume: 1.0,
            fade_ms: 100,
            banks: vec![ProjectBank {
                name: "B".into(),
                load_priority: file_format::LoadPriority::Essential,
                cues: vec![ProjectCue {
                    tempo: vec![file_format::project::model::CueTempo {
                        position: 441,
                        bpm: 97.25,
                        beats_per_bar: 7,
                        beat_unit: 8,
                    }],
                    name: "C".into(),
                    layers: vec![ProjectLayer {
                        effects: vec![
                            file_format::project::model::TrackEffect {
                                kind: file_format::project::model::EffectSpec::LowPass {
                                    cutoff_hz: 800.0,
                                    q: 0.707,
                                },
                                enabled: true,
                                follow: vec![file_format::project::model::EffectFollow {
                                    setting: "cutoff_hz".into(),
                                    parameter: "tension".into(),
                                    points: vec![(0.0, 800.0), (2.0, 12_000.0)],
                                }],
                            },
                            file_format::project::model::TrackEffect {
                                kind: file_format::project::model::EffectSpec::Reverb {
                                    size: 0.7,
                                    damping: 0.4,
                                    mix: 0.25,
                                },
                                enabled: false,
                                follow: Vec::new(),
                            },
                        ],
                        name: Some("Drums".into()),
                        elements,
                        volume: Some(0.5),
                        pan: Some(-0.25),
                        mute: Some(true),
                        solo: Some(false),
                        volume_curve: Some(file_format::project::model::ProjectVolumeCurve::new(
                            "tension",
                            [(0.0, f32::NEG_INFINITY), (1.0, -3.0)],
                        )),
                    }],
                    loop_enabled: Some(true),
                    loop_start: Some(100),
                    loop_end: Some(900),
                    markers: vec![file_format::project::model::CueMarker {
                        name: "exit".into(),
                        position: 600,
                    }],
                    jumps: vec![file_format::project::model::CueJump {
                        start: 200,
                        end: 800,
                        condition: Some(file_format::project::model::JumpCondition {
                            key: "tension".into(),
                            op: file_format::project::model::CmpOp::Lt,
                            value: 0.5,
                        }),
                        at: file_format::project::model::JumpAt::NextMarker {
                            named: Some("exit".into()),
                        },
                        to: file_format::project::model::JumpTo::Start,
                    }],
                    exit: Default::default(),
                    entry: Default::default(),
                    leave: file_format::project::model::CueLeave {
                        exit: file_format::project::model::ExitAt::LoopEnd,
                        fade_out_ms: Some(300),
                        fade_out_curve: file_format::project::model::FadeCurve::EqualPower,
                        tail_ms: 800,
                    },
                    enter: file_format::project::model::CueEnter {
                        entry: file_format::project::model::EnterAt::SamePosition,
                        pickup_from: Some("exit".into()),
                        fade_in_ms: 40,
                        fade_in_curve: file_format::project::model::FadeCurve::Linear,
                    },
                    stinger: file_format::project::model::CueStinger {
                        at: file_format::project::model::StingerAt::NextMarker {
                            named: Some("exit".into()),
                        },
                        not_within_ms: 250,
                    },
                    rules: vec![file_format::project::model::ProjectCueRule {
                        to: file_format::project::model::CueRef {
                            bank: "B".into(),
                            cue: "C".into(),
                        },
                        leave: Some(Default::default()),
                        enter: None,
                        bridge: Some(file_format::project::model::CueRef {
                            bank: "B".into(),
                            cue: "C".into(),
                        }),
                    }],
                }],
            }],
            parameters: vec![ProjectParameter {
                name: "tension".into(),
                default: 0.25,
                min: 0.0,
                max: 2.0,
                rise: 0.5,
                fall: 0.25,
            }],
            duck: file_format::project::model::DuckingSettings {
                depth_db: -9.0,
                attack_ms: 80,
                release_ms: 900,
            },
            parameter_labels: vec![file_format::project::model::ParameterLabels {
                name: "tension".into(),
                labels: vec![("calm".into(), 0.0), ("tense".into(), 2.0)],
            }],
            state_groups: vec![file_format::project::model::ProjectStateGroup {
                name: "Music".into(),
                voice: file_format::project::model::StateVoiceFile::Bed("rain".into()),
                states: vec![file_format::project::model::ProjectNamedState {
                    name: "explore".into(),
                    cue: Some(file_format::project::model::CueRef {
                        bank: "B".into(),
                        cue: "C".into(),
                    }),
                }],
            }],
        },
        ui_state: Some(UiState {
            last_selected_cue: Some("C".into()),
            last_selected_bank: Some("B".into()),
            zoom: Some(150.0),
            snap_enabled: Some(false),
            snap_interval_samples: Some(441),
            parameter_values: [("tension".to_string(), 1.5)].into(),
        }),
        metadata: None,
        assets: vec![ProjectAsset {
            path: "a.wav".into(),
        }],
        extras: None,
    }
}

#[test]
fn project_save_load_round_trip() {
    let project = sample_project();
    let mut bytes = Vec::new();
    save_project_to_writer(&mut bytes, &project).unwrap();
    let loaded = load_project_from_reader(bytes.as_slice()).unwrap();
    assert_eq!(format!("{project:?}"), format!("{loaded:?}"));
}

#[test]
fn legacy_string_behaviors_are_migrated() {
    let json = r#"{
        "version": {"major": 1, "minor": 0},
        "session": {"sample_rate": 48000, "banks": [{"name": "B", "cues": [{"name": "C", "layers": [{"elements": [
            {"name": "a", "behavior": "RoundRobin", "start_time_samples": 0, "duration_samples": 10, "clips": []},
            {"name": "b", "behavior": "SomethingNew", "start_time_samples": 0, "duration_samples": 10, "clips": []}
        ]}]}]}]},
        "ui_state": null, "metadata": null, "assets": [], "extras": null
    }"#;
    let project = load_project_from_reader(json.as_bytes()).unwrap();
    let layer = &project.session.banks[0].cues[0].layers[0];
    assert!(layer.name.is_none(), "files without layer names still load");
    // Settings added since read as the behavior the file was made with.
    assert_eq!(project.session.master_volume, 1.0);
    assert_eq!(project.session.fade_ms, 100);
    let cue = &project.session.banks[0].cues[0];
    assert!(cue.markers.is_empty() && cue.jumps.is_empty());
    assert_eq!(
        (&cue.exit, &cue.entry),
        (
            &file_format::project::model::ExitAt::Now,
            &file_format::project::model::EnterAt::Start
        ),
        "cues of older files change at once and enter at the start"
    );
    assert_eq!(
        project.session.banks[0].load_priority,
        file_format::LoadPriority::Essential
    );
    assert!(matches!(
        layer.elements[0].behavior,
        ElementPlaybackMode::RoundRobin
    ));
    assert!(matches!(
        layer.elements[1].behavior,
        ElementPlaybackMode::Unknown
    ));
}

#[test]
fn a_project_from_format_1_10_keeps_its_exit_and_entry() {
    let json = r#"{
        "version": {"major": 1, "minor": 10},
        "session": {"sample_rate": 48000, "banks": [{"name": "B", "cues": [{"name": "C",
            "layers": [], "loop_enabled": null, "loop_start": null, "loop_end": null,
            "exit": "LoopEnd", "entry": "SamePosition"}]}]},
        "ui_state": null, "metadata": null, "assets": [], "extras": null
    }"#;
    let project = load_project_from_reader(json.as_bytes()).unwrap();
    let cue = &project.session.banks[0].cues[0];
    assert_eq!(
        cue.effective_leave().exit,
        file_format::project::model::ExitAt::LoopEnd
    );
    assert_eq!(
        cue.effective_enter().entry,
        file_format::project::model::EnterAt::SamePosition
    );
    assert_eq!(cue.effective_leave().tail_ms, 0, "no tail, as before");

    // Saved again (in the current format, which writes only `leave` and `enter`), it keeps
    // them; and so it does with another part of `leave` changed.
    let mut project = project;
    let mut saved = Vec::new();
    save_project_to_writer(&mut saved, &project).unwrap();
    let again = load_project_from_reader(saved.as_slice()).unwrap();
    let cue_again = &again.session.banks[0].cues[0];
    assert_eq!(cue_again.effective_leave().exit, ExitAt::LoopEnd);
    assert_eq!(cue_again.effective_enter().entry, EnterAt::SamePosition);
    let cue = &mut project.session.banks[0].cues[0];
    cue.leave.tail_ms = 100;
    assert_eq!(cue.effective_leave().exit, ExitAt::LoopEnd);
}

#[test]
fn random_settings_go_to_parameters_and_back() {
    use file_format::behavior::{random_params, random_spec};
    use file_format::project::model::RandomSpec;
    assert_eq!(
        random_params(&RandomSpec::default()),
        None,
        "defaults write nothing"
    );
    let spec = RandomSpec {
        shuffle: true,
        avoid_last: Some(4),
        weights: vec![1.0, 2.5],
        remember: true,
    };
    let params = random_params(&spec);
    assert_eq!(random_spec(params.as_ref()), Some(spec));
    // Out of range or unset values read as the defaults.
    let odd = serde_json::json!({ "avoid_last": 40, "shuffle": "yes" });
    assert_eq!(random_spec(Some(&odd)).unwrap().avoid_last, Some(8));
}

#[test]
fn a_project_from_format_1_12_has_no_tempo_effects_or_links() {
    let json = r#"{
        "version": {"major": 1, "minor": 12},
        "session": {"sample_rate": 48000, "banks": [{"name": "B", "cues": [{"name": "C",
            "layers": [{"name": "T", "volume": null, "pan": null, "mute": null, "solo": null,
            "elements": [{"name": "a", "behavior": {"type": "Random"},
                "start_time_samples": 0, "duration_samples": 10, "clips": []}]}],
            "loop_enabled": null, "loop_start": null, "loop_end": null}]}]},
        "ui_state": null, "metadata": null, "assets": [], "extras": null
    }"#;
    let project = load_project_from_reader(json.as_bytes()).unwrap();
    let cue = &project.session.banks[0].cues[0];
    assert!(cue.tempo.is_empty() && cue.layers[0].effects.is_empty());
    let element = &cue.layers[0].elements[0];
    assert!(element.random.is_none() && element.link.is_none());
}

#[test]
fn a_project_from_a_newer_major_format_is_refused() {
    let json = r#"{
        "version": {"major": 99, "minor": 0},
        "session": {"sample_rate": 48000, "banks": []},
        "ui_state": null, "metadata": null, "assets": [], "extras": null
    }"#;
    let refused = load_project_from_reader(json.as_bytes()).err();
    assert!(
        refused.is_some_and(|e| e.to_string().contains("newer")),
        "its contents may mean something else"
    );
}

#[test]
fn a_project_upgraded_from_an_older_format_carries_the_current_version() {
    let json = r#"{
        "version": {"major": 1, "minor": 0},
        "session": {"sample_rate": 48000, "banks": []},
        "ui_state": null, "metadata": null, "assets": [], "extras": null
    }"#;
    let project = load_project_from_reader(json.as_bytes()).unwrap();
    assert_eq!(project.version, file_format::CURRENT_PROJECT_VERSION);
}

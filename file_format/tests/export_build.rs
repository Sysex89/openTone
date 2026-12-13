use opentone_format::export::build::{ExportOptions, build_export};
use opentone_format::project::model::*;

fn demo_project() -> Project {
    Project {
        version: opentone_format::CURRENT_PROJECT_VERSION,
        session: ProjectSession {
            sample_rate: 48000,
            master_volume: 1.0,
            fade_ms: 100,
            buses: default_project_buses(),
            banks: vec![ProjectBank {
                name: "BankA".into(),
                load_priority: opentone_format::LoadPriority::Essential,
                cues: vec![ProjectCue {
                    tempo: Vec::new(),
                    bus: default_bus_name(),
                    sfx: Default::default(),
                    name: "Cue1".into(),
                    layers: vec![ProjectLayer {
                        effects: Vec::new(),
                        elements: vec![ProjectElement {
                            random: None,
                            link: None,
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
                                    silent: false,
                                    source_offset_samples: 0,
                                    fade_in_samples: 0,
                                    fade_out_samples: 0,
                                    fade_curve: None,
                                },
                                ProjectClip {
                                    name: "ClipB".into(),
                                    asset_path: "assets/b.wav".into(),
                                    element_offset_samples: 24000,
                                    length_samples: 30000,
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
    // The second clip runs past the element's end (24000 + 30000 > 48000): playback cuts it
    // off there, and the export warns, but keeps its whole length so a fade-out stays put.
    let second = &element.clips[1];
    assert_eq!(second.length_samples, 30000);
    assert!(
        artifact
            .diagnostics
            .iter()
            .any(|d| d.code == "CLIP_TRIMMED")
    );
}

#[test]
fn a_silent_clip_exports_silent_and_old_files_read_as_audible() {
    let mut project = demo_project();
    project.session.banks[0].cues[0].layers[0].elements[0].clips[0].silent = true;
    let session = build_export(&project, &ExportOptions::default())
        .expect("export")
        .session;
    let decoded = opentone_format::export::serialize::deserialize_runtime(
        &opentone_format::export::serialize::serialize_runtime(&session).unwrap(),
    )
    .unwrap();
    let clips = &decoded.cues[0].layers[0].elements[0].clips;
    assert_eq!(clips[0].gain_db, f32::NEG_INFINITY);
    assert_eq!(clips[1].gain_db, 0.0, "the other clip is untouched");

    // A clip written before `silent` existed reads as not silent.
    let old: ProjectClip = serde_json::from_str(
        r#"{"name":"a","asset_path":"a.wav","element_offset_samples":0,"length_samples":10,"gain_db":-3.0}"#,
    )
    .unwrap();
    assert!(!old.silent);
    assert_eq!(old.gain_db, Some(-3.0));
}

#[test]
fn export_survives_the_file_encoding() {
    use opentone_format::export::serialize::{deserialize_runtime, serialize_runtime};
    let mut project = demo_project();
    project.session.banks[0].cues[0].layers[0].elements[0].behavior =
        ElementPlaybackMode::Crossfade(CrossfadeSpec {
            curve: Some("EqualPower".into()),
        });
    project.session.banks[0].cues[0].layers[0].pan = Some(-0.5);
    project.session.banks[0].cues[0].layers[0].name = Some("Pads".into());
    project.session.banks[0].cues[0].layers[0].volume_curve =
        Some(opentone_format::project::model::ProjectVolumeCurve::new(
            "tension",
            [(0.0, f32::NEG_INFINITY), (2.0, 0.0)],
        ));
    project.session.banks[0].load_priority = opentone_format::LoadPriority::Background;
    project.session.master_volume = 0.7;
    project.session.fade_ms = 250;
    project.session.parameters = vec![
        ProjectParameter {
            name: "tension".into(),
            default: 0.25,
            min: 0.0,
            max: 2.0,
            rise: 0.5,
            fall: 2.0,
        },
        ProjectParameter {
            name: "danger".into(),
            default: -1.0,
            min: -1.0,
            max: 1.0,
            rise: 0.0,
            fall: 0.0,
        },
    ];
    let session = build_export(&project, &ExportOptions::default())
        .expect("export")
        .session;
    let bytes = serialize_runtime(&session).expect("encode");
    assert_eq!(&bytes[..4], b"OTEX");
    let decoded = deserialize_runtime(&bytes).expect("decode");
    assert_eq!(format!("{session:?}"), format!("{decoded:?}"));
    let element = &decoded.cues[0].layers[0].elements[0];
    assert_eq!(
        element.params.as_ref().and_then(|p| p.get("curve")),
        Some(&serde_json::json!("EqualPower"))
    );
    assert_eq!(decoded.cues[0].name.as_deref(), Some("Cue1"));
    assert_eq!((decoded.master_volume, decoded.fade_ms), (0.7, 250));
    assert_eq!(
        decoded.banks[0].load_priority,
        opentone_format::LoadPriority::Background
    );
    assert_eq!(decoded.cues[0].layers[0].name.as_deref(), Some("Pads"));
    assert_eq!(
        decoded.cues[0].layers[0].volume_curve,
        Some(opentone_format::export::model::RuntimeVolumeCurve {
            parameter: "tension".into(),
            points: vec![(0.0, f32::NEG_INFINITY), (2.0, 0.0)],
        }),
        "silence survives the encoding"
    );
    assert_eq!(element.name.as_deref(), Some("Elem1"));
    let parameters: Vec<_> = decoded
        .parameters
        .iter()
        .map(|p| (p.name.as_str(), p.default, p.min, p.max, p.rise, p.fall))
        .collect();
    assert_eq!(
        parameters,
        [
            ("danger", -1.0, -1.0, 1.0, 0.0, 0.0),
            ("tension", 0.25, 0.0, 2.0, 0.5, 2.0)
        ],
        "parameter definitions, by name"
    );

    // Without debug names, no names are written.
    let unnamed = build_export(
        &project,
        &ExportOptions {
            include_debug_names: false,
            ..ExportOptions::default()
        },
    )
    .expect("export")
    .session;
    let layer = &unnamed.cues[0].layers[0];
    assert!(layer.name.is_none() && layer.elements[0].name.is_none());
    assert_eq!(decoded.cues[0].layers[0].pan, -0.5);
    assert_eq!(decoded.assets.len(), 2);
    assert!(decoded.assets.iter().any(|a| a.path == "assets/a.wav"));

    // Files from earlier major versions (2.0 without names, 5.0 without parameter speeds,
    // 6.0 without markers, 7.0 without voices' settings, 8.0 without states, 9.0 without
    // tempo maps and effects) are refused clearly.
    for major in [2u8, 5, 6, 7, 8, 9] {
        let mut old = bytes.clone();
        old[4..8].copy_from_slice(&[major, 0, 0, 0]);
        let error = deserialize_runtime(&old).unwrap_err().to_string();
        assert!(
            error.contains(&format!("export format {major}.0 cannot be read")),
            "{error}"
        );
    }
    assert!(deserialize_runtime(b"RIFF....WAVE").is_err());
    assert!(deserialize_runtime(&bytes[..bytes.len() / 2]).is_err());
}

#[test]
fn export_converts_positions_to_the_target_rate() {
    let mut project = demo_project();
    project.session.sample_rate = 24_000;
    let cue = &mut project.session.banks[0].cues[0];
    cue.loop_start = Some(12_000);
    cue.loop_end = Some(24_000);
    cue.layers[0].elements[0].behavior = ElementPlaybackMode::Conditional(ConditionalSpec {
        strategy: ConditionStrategy::FirstMatch,
        default_clip: None,
        rules: vec![ConditionRule {
            predicate: ConditionPredicate::PlayheadRange {
                start: 100,
                end: 200,
            },
            target_clip: 0,
            weight: None,
            priority: None,
        }],
        switch: Default::default(),
    });
    let session = build_export(&project, &ExportOptions::default())
        .expect("export")
        .session;
    assert_eq!(session.sample_rate, 48_000);
    let cue = &session.cues[0];
    assert_eq!((cue.loop_start, cue.loop_end), (24_000, 48_000));
    let element = &cue.layers[0].elements[0];
    assert_eq!(element.duration_samples, 96_000);
    assert_eq!(element.clips[1].element_offset_samples, 48_000);
    assert_eq!(element.clips[1].length_samples, 60_000, "rescaled whole");
    let predicate = &element.params.as_ref().unwrap()["rules"][0]["predicate"];
    assert_eq!(
        (predicate["start"].as_u64(), predicate["end"].as_u64()),
        (Some(200), Some(400))
    );
}

#[test]
fn export_keeps_tempo_effects_and_random_settings_and_drops_links() {
    let mut project = demo_project();
    project.session.sample_rate = 24_000;
    let cue = &mut project.session.banks[0].cues[0];
    cue.tempo = vec![CueTempo {
        position: 12_000,
        bpm: 133.5,
        beats_per_bar: 5,
        beat_unit: 8,
    }];
    let effect = TrackEffect {
        kind: EffectSpec::Delay {
            time_ms: 250.0,
            feedback: 0.4,
            mix: 0.3,
        },
        enabled: true,
        follow: vec![EffectFollow {
            setting: "mix".into(),
            parameter: "space".into(),
            points: vec![(0.0, 0.0), (1.0, 0.6)],
        }],
    };
    cue.layers[0].effects = vec![effect.clone()];
    let element = &mut cue.layers[0].elements[0];
    element.behavior = ElementPlaybackMode::Random;
    element.random = Some(RandomSpec {
        shuffle: true,
        avoid_last: None,
        weights: vec![3.0],
        remember: false,
    });
    element.link = Some(4);
    let session = build_export(&project, &ExportOptions::default())
        .expect("export")
        .session;
    let tempo = &session.cues[0].tempo;
    assert_eq!(tempo.len(), 1);
    assert_eq!(tempo[0].position, 24_000, "positions at the export's rate");
    assert_eq!((tempo[0].bpm, tempo[0].beats_per_bar), (133.5, 5));
    assert_eq!(
        session.cues[0].layers[0].effects,
        vec![opentone_format::export::model::RuntimeEffect::from(&effect)]
    );
    let encoded = opentone_format::export::serialize::serialize_runtime(&session).expect("encode");
    let decoded =
        opentone_format::export::serialize::deserialize_runtime(&encoded).expect("decode");
    assert_eq!(
        decoded.cues[0].layers[0].effects,
        session.cues[0].layers[0].effects
    );
    let params = session.cues[0].layers[0].elements[0]
        .params
        .clone()
        .unwrap();
    assert_eq!(params["shuffle"], true);
    assert_eq!(params["weights"][0], 3.0);
}

#[test]
fn export_with_every_track_effect_round_trips_through_otex() {
    use opentone_format::export::model::RuntimeEffect;
    use opentone_format::export::serialize::{deserialize_runtime, serialize_runtime};

    let mut project = demo_project();
    let effects = vec![
        TrackEffect {
            kind: EffectSpec::LowPass {
                cutoff_hz: 800.0,
                q: 1.2,
            },
            enabled: true,
            follow: Vec::new(),
        },
        TrackEffect {
            kind: EffectSpec::HighPass {
                cutoff_hz: 150.0,
                q: 0.707,
            },
            enabled: false,
            follow: vec![EffectFollow {
                setting: "cutoff_hz".into(),
                parameter: "wind".into(),
                points: vec![(0.0, 100.0), (1.0, 1200.0)],
            }],
        },
        TrackEffect {
            kind: EffectSpec::Eq3 {
                low_db: -3.0,
                mid_db: 2.5,
                mid_hz: 1200.0,
                high_db: 4.0,
            },
            enabled: true,
            follow: Vec::new(),
        },
        TrackEffect {
            kind: EffectSpec::Delay {
                time_ms: 375.0,
                feedback: 0.35,
                mix: 0.3,
            },
            enabled: true,
            follow: vec![EffectFollow {
                setting: "mix".into(),
                parameter: "cave".into(),
                points: vec![(0.0, 0.0), (1.0, 0.5)],
            }],
        },
        TrackEffect {
            kind: EffectSpec::Reverb {
                size: 0.7,
                damping: 0.4,
                mix: 0.25,
            },
            enabled: false,
            follow: Vec::new(),
        },
    ];
    project.session.banks[0].cues[0].layers[0].effects = effects.clone();

    let session = build_export(&project, &ExportOptions::default())
        .expect("export")
        .session;
    let bytes = serialize_runtime(&session).expect("serialize");
    let decoded = deserialize_runtime(&bytes).expect("deserialize");
    let expected: Vec<RuntimeEffect> = effects.iter().map(RuntimeEffect::from).collect();
    assert_eq!(decoded.cues[0].layers[0].effects, expected);
    let back: Vec<TrackEffect> = decoded.cues[0].layers[0]
        .effects
        .iter()
        .map(RuntimeEffect::to_track_effect)
        .collect();
    assert_eq!(back, effects);
}

#[test]
fn an_empty_loop_is_no_loop_and_past_end_clips_add_no_length() {
    let mut project = demo_project();
    let cue = &mut project.session.banks[0].cues[0];
    cue.loop_enabled = Some(true);
    // A clip starting past its element's end (48000) plays nothing.
    let mut late = cue.layers[0].elements[0].clips[0].clone();
    late.element_offset_samples = 90_000;
    cue.layers[0].elements[0].clips.push(late);
    let mut empty = cue.clone();
    empty.name = "Empty".into();
    empty.layers.clear();
    project.session.banks[0].cues.push(empty);
    let session = build_export(&project, &ExportOptions::default())
        .expect("export")
        .session;
    let cue = &session.cues[0];
    assert_eq!(cue.max_length_samples, 48_000);
    assert_eq!(
        (cue.loop_enabled, cue.loop_start, cue.loop_end),
        (true, 0, 48_000)
    );
    let empty = &session.cues[1];
    assert_eq!(
        (empty.loop_enabled, empty.loop_start, empty.loop_end),
        (false, 0, 0),
        "no one-sample loop made up"
    );
}

#[test]
fn a_target_sample_rate_of_zero_is_refused() {
    let opts = ExportOptions {
        target_sample_rate: 0,
        ..Default::default()
    };
    let refused = build_export(&demo_project(), &opts).err();
    assert!(
        refused.is_some_and(|e| e.to_string().contains("sample rate")),
        "every timing would be zero"
    );
}

#[test]
fn diagnostics_written_out_read_back() {
    use opentone_format::diagnostics::ExportDiagnostic;
    let written = vec![ExportDiagnostic::warning("CLIP_TRIMMED", "trimmed")];
    let json = serde_json::to_vec(&written).unwrap();
    // From a file, say: not borrowed from text that lives for ever.
    let read: Vec<ExportDiagnostic> = serde_json::from_reader(json.as_slice()).unwrap();
    assert_eq!(read[0].code, "CLIP_TRIMMED");
    assert_eq!(read[0].message, "trimmed");
}

#[test]
fn elements_and_clips_of_same_named_cues_in_two_banks_get_their_own_keys() {
    let mut project = demo_project();
    let mut second = project.session.banks[0].clone();
    second.name = "BankB".into();
    project.session.banks.push(second);
    let session = build_export(&project, &ExportOptions::default())
        .unwrap()
        .session;
    let elements: Vec<_> = session
        .cues
        .iter()
        .flat_map(|c| c.layers.iter())
        .flat_map(|l| l.elements.iter())
        .collect();
    assert_eq!(elements.len(), 2);
    assert_ne!(elements[0].key, elements[1].key);
    let clips: std::collections::HashSet<_> = elements
        .iter()
        .flat_map(|e| e.clips.iter().map(|c| c.key))
        .collect();
    assert_eq!(clips.len(), 4, "every clip its own key");
}

#[test]
fn references_to_cues_that_are_not_there_are_reported() {
    let mut project = demo_project();
    let gone = |cue: &str| CueRef {
        bank: "BankA".into(),
        cue: cue.into(),
    };
    let here = gone("Cue1");
    project.session.banks[0].cues[0].rules = vec![
        ProjectCueRule {
            to: gone("Nowhere"),
            leave: None,
            enter: None,
            bridge: None,
        },
        ProjectCueRule {
            to: here.clone(),
            leave: None,
            enter: None,
            bridge: Some(gone("Lost bridge")),
        },
    ];
    project.session.state_groups = vec![ProjectStateGroup {
        name: "Weather".into(),
        voice: Default::default(),
        states: vec![
            ProjectNamedState {
                name: "rain".into(),
                cue: Some(gone("Rain")),
            },
            ProjectNamedState {
                name: "clear".into(),
                cue: Some(here),
            },
        ],
    }];
    let artifact = build_export(&project, &ExportOptions::default()).unwrap();
    let warned = |code: &str, about: &str| {
        artifact
            .diagnostics
            .iter()
            .any(|d| d.code == code && d.message.contains(about))
    };
    assert!(
        warned("RULE_TO_MISSING_CUE", "Nowhere"),
        "{:#?}",
        artifact.diagnostics
    );
    assert!(warned("BRIDGE_TO_MISSING_CUE", "Lost bridge"));
    assert!(warned("STATE_TO_MISSING_CUE", "Rain"));
    assert_eq!(
        artifact
            .diagnostics
            .iter()
            .filter(|d| d.code.ends_with("MISSING_CUE"))
            .count(),
        3,
        "the references that are there are not reported"
    );
}

#[test]
fn positions_too_far_to_count_at_a_higher_rate_are_the_furthest_there_are() {
    let mut project = demo_project();
    project.session.sample_rate = 24_000;
    let far = u64::MAX / 2 + 1; // 2^64 at twice the rate
    let element = &mut project.session.banks[0].cues[0].layers[0].elements[0];
    element.start_time_samples = far;
    let opts = ExportOptions::default(); // 48 kHz
    let session = build_export(&project, &opts).unwrap().session;
    assert_eq!(
        session.cues[0].layers[0].elements[0].start_samples,
        u64::MAX
    );

    let mut params = serde_json::json!({"rules": [{"target_clip": 0, "predicate":
        {"kind": "PlayheadRange", "start": far, "end": far}}]});
    opentone_format::behavior::rescale_params(&mut params, 24_000, 48_000);
    assert_eq!(params["rules"][0]["predicate"]["start"], u64::MAX);
}

#[test]
fn numbers_too_large_for_a_rule_do_not_wrap_round() {
    use opentone_format::behavior::behavior_from_params;
    let beyond = 1u64 << 32;
    let params = serde_json::json!({
        "default_clip": beyond,
        "rules": [
            {"target_clip": beyond, "predicate": {"kind": "Always"}},
            {"target_clip": 1, "predicate": {"kind": "LoopCountModulo", "modulo": beyond, "equals": 0}},
            {"target_clip": 1, "priority": 256, "predicate": {"kind": "Always"}},
        ]
    });
    let ElementPlaybackMode::Conditional(spec) = behavior_from_params("Conditional", Some(&params))
    else {
        panic!("conditional");
    };
    assert_eq!(spec.default_clip, None, "no clip 0 by wrapping round");
    assert_eq!(
        spec.rules.len(),
        1,
        "rules naming what cannot be are left out"
    );
    assert_eq!(
        spec.rules[0].priority,
        Some(u8::MAX),
        "the highest there is"
    );
}

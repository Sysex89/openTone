//! A project exported by the editor's pipeline (`build_export` → `bundle_assets` →
//! `serialize_runtime`) loads in the runtime and plays what the project describes.

use std::path::{Path, PathBuf};

use opentone_format::export::build::{ExportOptions, build_export};
use opentone_format::export::bundle::bundle_assets;
use opentone_format::export::serialize::{deserialize_runtime, serialize_runtime};
use opentone_format::project::model::*;
use opentone_runtime::{EngineMessage, create_engine, load_export};

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("opentone_export_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Write a mono 16-bit WAV holding a constant `level`.
fn write_wav(path: &Path, rate: u32, frames: usize, level: f32) {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut w = hound::WavWriter::create(path, spec).unwrap();
    for _ in 0..frames {
        w.write_sample((level * 32_768.0) as i16).unwrap();
    }
    w.finalize().unwrap();
}

fn clip(path: &Path, offset: u64, length: u64, gain_db: Option<f32>) -> ProjectClip {
    ProjectClip {
        name: path.file_name().unwrap().to_string_lossy().into_owned(),
        asset_path: path.to_string_lossy().into_owned(),
        element_offset_samples: offset,
        length_samples: length,
        gain_db,
        silent: false,
        source_offset_samples: 0,
        fade_in_samples: 0,
        fade_out_samples: 0,
        fade_curve: None,
    }
}

/// One bank "Music" with a cue "Theme" at `rate`:
/// - layer 0 (volume 0.5): a Sequential element at 1 s holding a 0.5 clip at -6 dB;
/// - layer 1: a Conditional element at 0 s for 1 s: clip `b` (0.25) when the parameter
///   `tension` is above 0.5, else clip `a` (0.5).
fn project(dir: &Path, rate: u32) -> Project {
    let (a, b) = (dir.join("a.wav"), dir.join("b.wav"));
    let len = rate as usize / 2;
    write_wav(&a, rate, len, 0.5);
    write_wav(&b, rate, len, 0.25);
    let second = rate as u64;
    Project {
        version: opentone_format::CURRENT_PROJECT_VERSION,
        session: ProjectSession {
            sample_rate: rate,
            master_volume: 1.0,
            fade_ms: 100,
            buses: default_project_buses(),
            banks: vec![ProjectBank {
                name: "Music".into(),
                load_priority: opentone_format::LoadPriority::Essential,
                cues: vec![ProjectCue {
                    tempo: Vec::new(),
                    bus: default_bus_name(),
                    sfx: Default::default(),
                    name: "Theme".into(),
                    layers: vec![
                        ProjectLayer {
                            effects: Vec::new(),
                            name: Some("Low".into()),
                            volume: Some(0.5),
                            elements: vec![ProjectElement {
                                random: None,
                                link: None,
                                name: "Late".into(),
                                behavior: ElementPlaybackMode::Sequential,
                                start_time_samples: second,
                                duration_samples: second,
                                clips: vec![clip(&a, 0, len as u64, Some(-6.0))],
                            }],
                            ..Default::default()
                        },
                        ProjectLayer {
                            effects: Vec::new(),
                            elements: vec![ProjectElement {
                                random: None,
                                link: None,
                                name: "Choice".into(),
                                behavior: ElementPlaybackMode::Conditional(ConditionalSpec {
                                    strategy: ConditionStrategy::FirstMatch,
                                    default_clip: Some(0),
                                    rules: vec![ConditionRule {
                                        predicate: ConditionPredicate::ExternalParamCmp {
                                            key: "tension".into(),
                                            op: CmpOp::Gt,
                                            value: 0.5,
                                        },
                                        target_clip: 1,
                                        weight: None,
                                        priority: None,
                                    }],
                                    switch: Default::default(),
                                }),
                                start_time_samples: 0,
                                duration_samples: second,
                                clips: vec![
                                    clip(&a, 0, len as u64, None),
                                    clip(&b, 0, len as u64, None),
                                ],
                            }],
                            ..Default::default()
                        },
                    ],
                    loop_enabled: Some(true),
                    loop_start: Some(0),
                    loop_end: Some(2 * second),
                    markers: vec![opentone_format::project::model::CueMarker {
                        name: "exit".into(),
                        position: second,
                    }],
                    jumps: vec![opentone_format::project::model::CueJump {
                        start: second / 2,
                        end: second,
                        // Never holds (the parameter's range is 0 to 1).
                        condition: Some(opentone_format::project::model::JumpCondition {
                            key: "tension".into(),
                            op: opentone_format::project::model::CmpOp::Gt,
                            value: 2.0,
                        }),
                        at: opentone_format::project::model::JumpAt::End,
                        to: opentone_format::project::model::JumpTo::Start,
                    }],
                    exit: opentone_format::project::model::ExitAt::NextMarker { named: None },
                    entry: opentone_format::project::model::EnterAt::Marker("exit".into()),
                    leave: Default::default(),
                    enter: Default::default(),
                    stinger: Default::default(),
                    rules: Vec::new(),
                }],
            }],
            parameters: vec![ProjectParameter {
                name: "tension".into(),
                default: 0.2,
                min: 0.0,
                max: 1.0,
                rise: 0.0,
                fall: 0.0,
            }],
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

/// Export `project` to `<dir>/out/music.otex` with its audio bundled.
fn export(project: &Project, dir: &Path) -> PathBuf {
    let out = dir.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let path = out.join("music.otex");
    let mut artifact = build_export(
        project,
        &ExportOptions {
            target_sample_rate: project.session.sample_rate,
            ..ExportOptions::default()
        },
    )
    .unwrap();
    let problems = bundle_assets(&mut artifact.session, &path);
    assert!(problems.is_empty(), "{problems:?}");
    std::fs::write(&path, serialize_runtime(&artifact.session).unwrap()).unwrap();
    path
}

#[test]
fn an_export_loads_and_plays_after_being_moved() {
    const SR: u32 = 48_000;
    let dir = temp_dir("plays");
    let path = export(&project(&dir, SR), &dir);
    // The export must stand on its own: remove the source audio and move the export.
    std::fs::remove_file(dir.join("a.wav")).unwrap();
    std::fs::remove_file(dir.join("b.wav")).unwrap();
    let moved = dir.join("shipped");
    std::fs::rename(dir.join("out"), &moved).unwrap();
    let path = moved.join(path.file_name().unwrap());

    let (mut handle, mut engine) = create_engine(SR, 2);
    let loaded = load_export(&path, &handle.loader()).unwrap();
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    assert_eq!(loaded.session.name, "music");
    let cue = loaded.cue("Music", "Theme");
    assert_eq!(cue, Some((0, 0)));
    assert_eq!(loaded.first_cue, cue);
    // Track and element names come through; an unnamed track gets a numbered one.
    let theme = loaded.session.get_bank(0).unwrap().get_cue(0).unwrap();
    let names: Vec<(&str, Vec<&str>)> = theme
        .layers
        .iter()
        .map(|l| {
            let elements = l.elements.iter().map(|e| e.name.as_str()).collect();
            (l.name.as_str(), elements)
        })
        .collect();
    assert_eq!(names, [("Low", vec!["Late"]), ("Layer 1", vec!["Choice"])]);
    // Clips keep their original file names, not the bundle's hashed ones.
    assert_eq!(theme.layers[0].elements[0].clips[0].name, "a.wav");
    // Markers, jump regions and change-of-cue settings come through.
    assert_eq!(
        theme
            .markers
            .iter()
            .map(|m| (m.name.as_str(), m.position))
            .collect::<Vec<_>>(),
        [("exit", SR as u64)]
    );
    assert_eq!(
        (theme.jumps[0].start, theme.jumps[0].end),
        (SR as u64 / 2, SR as u64)
    );
    assert_eq!(
        theme.leave.exit,
        opentone_runtime::ExitAt::NextMarker { named: None }
    );
    assert_eq!(
        theme.enter.entry,
        opentone_runtime::EnterAt::Marker("exit".into())
    );
    assert_eq!(
        loaded.session.parameters.get("tension"),
        Some(&opentone_runtime::ParameterDef::new(0.2, 0.0, 1.0)),
        "parameter definitions come through"
    );
    handle.replace_session(loaded.session, cue);
    handle.send(EngineMessage::Play);

    let mut render =
        |handle: &mut opentone_runtime::AudioEngineHandle, frames: usize| -> Vec<f32> {
            let mut buf = vec![0.0f32; frames * 2];
            handle.poll_events().for_each(drop);
            engine.process_block(&mut buf);
            buf.iter().step_by(2).copied().collect()
        };
    let near = |a: f32, b: f32| (a - b).abs() < 1e-3;

    assert_eq!(
        handle.parameter("tension"),
        0.2,
        "unset, it reads its default"
    );
    // First second: the conditional element; `tension` is below the rule's 0.5, so the
    // default clip.
    let out = render(&mut handle, SR as usize);
    assert!(near(out[100], 0.5), "{}", out[100]);
    assert_eq!(out[30_000], 0.0, "the half-second clip has ended");
    // Second second: the late element, clip at -6 dB on a layer at volume 0.5.
    let out = render(&mut handle, SR as usize);
    let expected = 0.5 * 10f32.powf(-6.0 / 20.0) * 0.5;
    assert!(near(out[100], expected), "{} vs {expected}", out[100]);
    // The loop wraps to the start; with the parameter raised the rule picks the other clip.
    handle.set_parameter("tension", 0.9);
    let out = render(&mut handle, SR as usize);
    assert!(near(out[100], 0.25), "{}", out[100]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn positions_follow_the_engine_rate() {
    // A 44.1 kHz project played by a 48 kHz engine: one second stays one second.
    let dir = temp_dir("rates");
    let path = export(&project(&dir, 44_100), &dir);
    let (handle, _engine) = create_engine(48_000, 2);
    let loaded = load_export(&path, &handle.loader()).unwrap();
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    let cue = loaded.session.get_bank(0).unwrap().get_cue(0).unwrap();
    assert_eq!((cue.loop_start, cue.loop_end), (0, 96_000));
    let late = &cue.layers[0].elements[0];
    assert_eq!(
        (late.start_time_samples, late.duration_samples),
        (48_000, 48_000)
    );
    assert_eq!(late.clips[0].len_samples(), 24_000);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn missing_audio_and_bad_files_are_reported() {
    let dir = temp_dir("missing");
    let path = export(&project(&dir, 48_000), &dir);
    std::fs::remove_dir_all(dir.join("out/music_assets")).unwrap();
    let (handle, _engine) = create_engine(48_000, 2);
    let loaded = load_export(&path, &handle.loader()).unwrap();
    assert_eq!(
        loaded.warnings.len(),
        3,
        "one per clip: {:?}",
        loaded.warnings
    );
    let cue = loaded.session.get_bank(0).unwrap().get_cue(0).unwrap();
    assert_eq!(cue.layers.len(), 2, "the structure survives");
    assert_eq!(
        cue.layers[1].elements[0].clips.len(),
        2,
        "missing clips keep their slots so conditional indices stay valid"
    );

    let not_export = dir.join("notes.otex");
    std::fs::write(&not_export, b"just some text").unwrap();
    let err = load_export(&not_export, &handle.loader()).err().unwrap();
    assert!(
        format!("{err:#}").contains("not a runtime export"),
        "{err:#}"
    );
    assert!(load_export(&dir.join("absent.otex"), &handle.loader()).is_err());

    // A file from a newer major version of the format is refused, not misread.
    let mut bytes = std::fs::read(&path).unwrap();
    bytes[4] = bytes[4].wrapping_add(1);
    let err = deserialize_runtime(&bytes).unwrap_err().to_string();
    assert!(err.contains("cannot be read"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn banks_load_when_their_priority_says() {
    use opentone_format::LoadPriority;
    const SR: u32 = 48_000;
    let dir = temp_dir("priority");
    let mut project = project(&dir, SR);
    project.session.master_volume = 0.5;
    project.session.fade_ms = 30;
    let music = project.session.banks[0].clone();
    for (name, load_priority) in [
        ("Later", LoadPriority::OnDemand),
        ("Ambient", LoadPriority::Background),
    ] {
        project.session.banks.push(ProjectBank {
            name: name.into(),
            load_priority,
            ..music.clone()
        });
    }
    let path = export(&project, &dir);
    let (mut handle, mut engine) = create_engine(SR, 2);
    let loaded = load_export(&path, &handle.loader()).unwrap();
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    let settings = &loaded.session.global_settings;
    assert_eq!((settings.master_volume, settings.fade_ms), (0.5, 30));

    // Only the Essential bank's audio is read before `load_export` returns; the others keep
    // their clips' places and lengths.
    for (bank_id, essential) in [(0, true), (1, false), (2, false)] {
        let bank = loaded.session.get_bank(bank_id).unwrap();
        assert_eq!(bank.is_loaded, essential, "bank {bank_id}");
        assert_eq!(bank.memory_usage() > 0, essential, "bank {bank_id}");
        let clip = &bank.get_cue(0).unwrap().layers[0].elements[0].clips[0];
        assert_eq!(clip.len_samples(), SR as u64 / 2, "bank {bank_id}");
    }

    let wait_for_bank = |handle: &mut opentone_runtime::AudioEngineHandle, bank_id: u64| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            let arrived = handle
                .poll_events()
                .any(|e| matches!(e, opentone_runtime::UIEvent::BankLoaded(b) if b == bank_id));
            if arrived {
                return;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "bank {bank_id} never loaded"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    // Handing the session over loads the Background bank without being asked.
    handle.replace_session(loaded.session, loaded.first_cue);
    wait_for_bank(&mut handle, 2);
    assert!(handle.session().get_bank(2).unwrap().memory_usage() > 0);
    assert!(!handle.session().get_bank(1).unwrap().is_loaded);

    // Selecting a cue of the OnDemand bank loads it; it then plays at the master volume.
    handle.send(EngineMessage::SelectCue {
        bank_id: 1,
        cue_id: 0,
    });
    wait_for_bank(&mut handle, 1);
    handle.send(EngineMessage::Play);
    let mut buf = vec![0.0f32; SR as usize / 2 * 2];
    handle.poll_events().for_each(drop);
    engine.process_block(&mut buf);
    let level = buf[2 * 20_000];
    assert!((level - 0.25).abs() < 1e-3, "{level}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_cue_handed_over_gets_its_bank_loaded() {
    use opentone_format::LoadPriority;
    let dir = temp_dir("active_on_demand");
    let mut project = project(&dir, 48_000);
    project.session.banks[0].load_priority = LoadPriority::OnDemand;
    let path = export(&project, &dir);
    let (mut handle, _engine) = create_engine(48_000, 2);
    let loaded = load_export(&path, &handle.loader()).unwrap();
    assert!(!loaded.session.get_bank(0).unwrap().is_loaded);
    let cue = loaded.cue("Music", "Theme");
    handle.replace_session(loaded.session, cue);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while handle.session().get_bank(0).unwrap().memory_usage() == 0 {
        assert!(
            std::time::Instant::now() < deadline,
            "the bank never loaded"
        );
        handle.poll_events().for_each(drop);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn missing_first_clip_in_essential_bank_keeps_conditional_indices_aligned() {
    const SR: u32 = 48_000;
    let dir = temp_dir("missing_index");
    let mut proj = project(&dir, SR);
    proj.session.fade_ms = 0;
    let path = export(&proj, &dir);
    // Remove only `a.wav` (clip 0 in the Conditional element); `b.wav` (clip 1) stays.
    let asset_key =
        opentone_format::keys::AssetKey::from_path(&dir.join("a.wav").to_string_lossy());
    std::fs::remove_file(
        dir.join("out")
            .join("music_assets")
            .join(format!("{:016x}.wav", asset_key.0)),
    )
    .unwrap();

    let (mut handle, mut engine) = create_engine(SR, 2);
    let loaded = load_export(&path, &handle.loader()).unwrap();
    assert_eq!(loaded.warnings.len(), 2, "{:?}", loaded.warnings);
    let cue = loaded.cue("Music", "Theme");
    let choice = &loaded
        .session
        .get_bank(0)
        .unwrap()
        .get_cue(0)
        .unwrap()
        .layers[1]
        .elements[0];
    assert_eq!(choice.clips.len(), 2);
    assert!(choice.clips[0].data.is_none());
    assert!(choice.clips[1].data.is_some());

    handle.replace_session(loaded.session, cue);
    handle.send(EngineMessage::Play);

    // Default clip is 0 (missing): must play silence, not shift clip 1 into slot 0.
    let mut buf = vec![0.0f32; 1024 * 2];
    handle.poll_events().for_each(drop);
    engine.process_block(&mut buf);
    assert_eq!(buf[200], 0.0, "missing clip 0 plays silence");

    // Raising tension > 0.5 selects target_clip 1 (`b.wav` = 0.25), still at index 1.
    handle.send(EngineMessage::Stop);
    handle.set_parameter("tension", 0.9);
    handle.send(EngineMessage::Play);
    handle.poll_events().for_each(drop);
    engine.process_block(&mut buf);
    assert!(
        (buf[200] - 0.25).abs() < 1e-3,
        "clip 1 still plays at index 1: {}",
        buf[200]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Bundling an export whose audio already is its bundled copies (exported again over
/// itself) keeps the audio: copying a file onto itself would empty it.
#[test]
fn bundling_again_in_place_keeps_the_audio() {
    let dir = temp_dir("in_place");
    let project = project(&dir, 48_000);
    let path = dir.join("out").join("music.otex");
    std::fs::create_dir_all(dir.join("out")).unwrap();
    let mut artifact = build_export(
        &project,
        &ExportOptions {
            target_sample_rate: project.session.sample_rate,
            ..ExportOptions::default()
        },
    )
    .unwrap();
    assert!(bundle_assets(&mut artifact.session, &path).is_empty());
    let sizes = |session: &opentone_format::export::model::RuntimeSession| -> Vec<u64> {
        session
            .assets
            .iter()
            .map(|a| {
                std::fs::metadata(dir.join("out").join(&a.path))
                    .unwrap()
                    .len()
            })
            .collect()
    };
    let before = sizes(&artifact.session);
    assert!(before.iter().all(|&n| n > 0));

    // The bundled copies, by absolute path, and through a link to one of them.
    for asset in &mut artifact.session.assets {
        asset.path = dir
            .join("out")
            .join(&asset.path)
            .to_string_lossy()
            .into_owned();
    }
    #[cfg(unix)]
    {
        let link = dir.join("link.wav");
        std::os::unix::fs::symlink(&artifact.session.assets[0].path, &link).unwrap();
        artifact.session.assets[0].path = link.to_string_lossy().into_owned();
    }
    let problems = bundle_assets(&mut artifact.session, &path);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(sizes(&artifact.session), before);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ogg_vorbis_assets_bundle_compressed_and_roundtrip_through_export_and_playback() {
    let dir = temp_dir("ogg_export");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tone.ogg");
    let ogg_copy = dir.join("tone.ogg");
    std::fs::copy(&fixture, &ogg_copy).unwrap();
    let ogg_len = std::fs::metadata(&ogg_copy).unwrap().len();
    let info = opentone_runtime::assets::probe_audio(&ogg_copy).unwrap();
    let ogg_str = ogg_copy.to_string_lossy().into_owned();

    let proj = Project {
        version: opentone_format::CURRENT_PROJECT_VERSION,
        session: ProjectSession {
            sample_rate: 48_000,
            buses: default_project_buses(),
            banks: vec![ProjectBank {
                name: "Music".into(),
                load_priority: opentone_format::LoadPriority::Essential,
                cues: vec![ProjectCue {
                    name: "OggCue".into(),
                    bus: default_bus_name(),
                    sfx: Default::default(),
                    loop_enabled: Some(false),
                    loop_start: Some(0),
                    loop_end: Some(4800),
                    markers: Vec::new(),
                    jumps: Vec::new(),
                    leave: Default::default(),
                    enter: Default::default(),
                    exit: Default::default(),
                    entry: Default::default(),
                    stinger: Default::default(),
                    rules: Vec::new(),
                    tempo: Vec::new(),
                    layers: vec![ProjectLayer {
                        name: Some("Main".into()),
                        volume: Some(1.0),
                        elements: vec![ProjectElement {
                            name: "Tone".into(),
                            behavior: ElementPlaybackMode::Sequential,
                            start_time_samples: 0,
                            duration_samples: 4800,
                            clips: vec![clip(&ogg_copy, 0, info.frames, None)],
                            random: None,
                            link: None,
                        }],
                        ..Default::default()
                    }],
                }],
            }],
            parameters: Vec::new(),
            master_volume: 1.0,
            fade_ms: 0,
            duck: Default::default(),
            parameter_labels: Vec::new(),
            state_groups: Vec::new(),
        },
        ui_state: None,
        metadata: None,
        assets: vec![ProjectAsset { path: ogg_str }],
        extras: None,
    };

    let export_path = export(&proj, &dir);
    let bundled_dir = dir.join("out").join("music_assets");
    let bundled_files: Vec<_> = std::fs::read_dir(&bundled_dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(bundled_files.len(), 1);
    assert_eq!(
        bundled_files[0].extension().and_then(|e| e.to_str()),
        Some("ogg"),
        "bundled asset preserves .ogg extension"
    );
    assert_eq!(
        std::fs::metadata(&bundled_files[0]).unwrap().len(),
        ogg_len,
        "bundled .ogg stays compressed byte-for-byte"
    );

    // Load and render from the exported bundle.
    let (mut handle, mut engine) = create_engine(48_000, 2);
    let loaded = load_export(&export_path, &handle.loader()).unwrap();
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    let cue = loaded.cue("Music", "OggCue");
    handle.replace_session(loaded.session, cue);
    handle.send(EngineMessage::Play);
    handle.poll_events().for_each(drop);

    let mut buf = vec![0.0f32; 1024 * 2];
    engine.process_block(&mut buf);
    let peak = buf.iter().fold(0.0f32, |m, &v| m.max(v.abs()));
    assert!(peak > 0.3, "expected audible Ogg playback, peak={peak}");
    let _ = std::fs::remove_dir_all(&dir);
}

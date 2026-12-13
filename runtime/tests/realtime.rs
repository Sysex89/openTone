//! The audio thread must never allocate or free memory: either can block on a lock inside
//! the allocator and make the output glitch. This test counts every allocator call made while
//! the engine renders, across a session that exercises every edit, behavior and transport path.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::Arc;

use opentone_runtime::{
    AudioData, AudioEngine, AudioEngineHandle, Clip, ElementType, EngineMessage, LoadPriority,
    create_engine,
};
use serde_json::json;

struct CountingAllocator;

thread_local! {
    /// Set while this thread is "the audio thread".
    static ARMED: Cell<bool> = const { Cell::new(false) };
    static CALLS: Cell<usize> = const { Cell::new(0) };
}

fn note() {
    let _ = ARMED.try_with(|armed| {
        if armed.get() {
            let _ = CALLS.try_with(|c| c.set(c.get() + 1));
        }
    });
}

unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        note();
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        note();
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        note();
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        note();
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

/// Allocator calls made by `f` on this thread.
fn allocations_in(f: impl FnOnce()) -> usize {
    CALLS.with(|c| c.set(0));
    ARMED.with(|a| a.set(true));
    f();
    ARMED.with(|a| a.set(false));
    CALLS.with(|c| c.get())
}

const SR: u32 = 48_000;

struct Rig {
    handle: AudioEngineHandle,
    engine: AudioEngine,
    buf: Vec<f32>,
    allocations: usize,
    blocks: usize,
}

impl Rig {
    fn send(&mut self, m: EngineMessage) {
        self.handle.send(m);
    }

    /// Render `n` blocks of `frames` frames, counting allocations inside the engine only.
    fn render(&mut self, n: usize, frames: usize) {
        self.buf.resize(frames * 2, 0.0);
        for _ in 0..n {
            self.handle.poll_events().for_each(drop);
            let (engine, buf) = (&mut self.engine, &mut self.buf);
            self.allocations += allocations_in(|| engine.process_block(buf));
            self.blocks += 1;
        }
    }

    /// Render blocks until background loads are done.
    fn until_loaded(&mut self) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while self.handle.loads_in_progress() > 0 {
            assert!(
                std::time::Instant::now() < deadline,
                "a load never finished"
            );
            std::thread::sleep(std::time::Duration::from_millis(2));
            self.render(1, 512);
        }
    }

    fn element(&mut self, layer_id: u64, element_type: ElementType, start: u64, dur: u64) {
        self.send(EngineMessage::AddElementToCue {
            bank_id: 0,
            cue_id: 0,
            layer_id,
            element_type,
            name: format!("{element_type:?}"),
            start_time_samples: start,
            duration_samples: dur,
        });
    }

    fn clip(&mut self, element_id: u64, value: f32, frames: usize, offset: u64) {
        let channels = if value > 0.5 { 2 } else { 1 };
        let data = AudioData::new("c", "c.wav", SR, vec![vec![value; frames]; channels]).unwrap();
        self.send(EngineMessage::AddClip {
            bank_id: 0,
            cue_id: 0,
            element_id,
            clip: Clip::new(Arc::new(data), offset),
        });
    }
}

/// Write a mono WAV of `frames` frames at a quarter of full scale.
fn write_wav(path: &std::path::Path, frames: usize) {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: SR,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut w = hound::WavWriter::create(path, spec).unwrap();
    for _ in 0..frames {
        w.write_sample(8_192i16).unwrap();
    }
    w.finalize().unwrap();
}

#[test]
fn the_counter_sees_allocations() {
    let calls = allocations_in(|| drop(std::hint::black_box(vec![1u8; 64])));
    assert_eq!(calls, 2, "one allocation and one free");
}

#[test]
fn the_audio_thread_never_allocates() {
    let (handle, engine) = create_engine(SR, 2);
    let mut rig = Rig {
        handle,
        engine,
        buf: Vec::new(),
        allocations: 0,
        blocks: 0,
    };

    // Two layers with every element type, overlapping clips, mono and stereo audio.
    for _ in 0..2 {
        rig.send(EngineMessage::AddLayerToCue {
            bank_id: 0,
            cue_id: 0,
        });
    }
    let types = [
        ElementType::Sequential,
        ElementType::RoundRobin,
        ElementType::Random,
        ElementType::Conditional,
        ElementType::Crossfade,
    ];
    for (i, t) in types.iter().enumerate() {
        rig.element((i % 2) as u64, *t, i as u64 * 700, 1500);
    }
    for element in 0..types.len() as u64 {
        for k in 0..3 {
            rig.clip(element, 0.1 * (k + 1) as f32, 900 + 250 * k, 37 * k as u64);
        }
    }
    let conditional = json!({
        "strategy": "Weighted",
        "default_clip": 0,
        "rules": [
            {"target_clip": 1, "weight": 2.0, "predicate": {"kind": "RandomChance", "probability": 0.5}},
            {"target_clip": 2, "predicate": {"kind": "LoopCountModulo", "modulo": 2, "equals": 1}},
            {"target_clip": 0, "predicate": {"kind": "PlayheadRange", "start": 2100, "end": 2900}}
        ]
    });
    // Behavior parameters are set when sessions are built; exercise them through one.
    let mut session = rig.handle.session().clone();
    for element in session
        .get_bank_mut(0)
        .unwrap()
        .get_cue_mut(0)
        .unwrap()
        .layers
        .iter_mut()
        .flat_map(|l| l.elements.iter_mut())
    {
        match element.element_type {
            ElementType::Conditional => element.set_behavior_params(Some(conditional.clone())),
            ElementType::Crossfade => {
                element.set_behavior_params(Some(json!({"curve": "EqualPower"})))
            }
            _ => {}
        }
    }
    rig.handle.replace_session(session, Some((0, 0)));

    // Loop range not a multiple of any block size used: wraps land mid-block.
    rig.send(EngineMessage::SetLoopEnabled { enabled: true });
    rig.send(EngineMessage::SetLoopRange {
        start: 300,
        end: 3_777,
    });
    rig.send(EngineMessage::Play);
    for frames in [64, 256, 512, 1000, 4096, 9000] {
        rig.render(20, frames);
    }

    // Edits while playing.
    rig.send(EngineMessage::SetLayerMix {
        bank_id: 0,
        cue_id: 0,
        layer_id: 0,
        volume: 0.3,
        pan: -0.5,
        mute: false,
        solo: false,
    });
    rig.render(5, 512);
    rig.send(EngineMessage::SetLayerMix {
        bank_id: 0,
        cue_id: 0,
        layer_id: 1,
        volume: 1.0,
        pan: 0.0,
        mute: false,
        solo: true,
    });
    rig.render(5, 512);
    rig.send(EngineMessage::MoveElementInCue {
        bank_id: 0,
        cue_id: 0,
        element_id: 0,
        new_layer_id: 1,
        new_start_time_samples: 100,
        new_duration_samples: 3000,
    });
    rig.render(5, 512);
    rig.send(EngineMessage::DuplicateElementInCue {
        bank_id: 0,
        cue_id: 0,
        element_id: 2,
        offset_samples: None,
        linked: false,
    });
    rig.render(5, 512);
    let first_clip = rig
        .handle
        .session()
        .get_bank(0)
        .unwrap()
        .get_cue(0)
        .unwrap()
        .layers[0]
        .elements[0]
        .clips[0]
        .id;
    rig.send(EngineMessage::MoveClip {
        clip_id: first_clip,
        new_element_offset_samples: 10,
        new_element_id: 3,
    });
    rig.render(5, 512);
    rig.send(EngineMessage::DeleteClip(first_clip));
    rig.send(EngineMessage::DeleteElementInCue {
        bank_id: 0,
        cue_id: 0,
        element_id: 4,
    });
    rig.send(EngineMessage::SetElementTypeInCue {
        bank_id: 0,
        cue_id: 0,
        element_id: 1,
        element_type: ElementType::Random,
    });
    rig.render(5, 512);

    // Parameter rules, parameter changes, clip gain, undo and redo while playing.
    rig.send(EngineMessage::SetElementBehaviorParams {
        bank_id: 0,
        cue_id: 0,
        element_id: 3,
        params: Some(json!({
            "strategy": "AllPass",
            "default_clip": 0,
            "rules": [
                {"target_clip": 1, "predicate":
                    {"kind": "ExternalParamCmp", "key": "tension", "op": "Gt", "value": 0.5}},
                {"target_clip": 2, "predicate":
                    {"kind": "ExternalParamCmp", "key": "calm", "op": "Le", "value": 0.0}},
                {"target_clip": 0, "predicate": {"kind": "RandomChance", "probability": 0.5}}
            ]
        })),
    });
    rig.render(5, 512);
    for value in [0.9, 0.1, 0.7] {
        rig.handle.set_parameter("tension", value);
        rig.handle.set_parameter("unused", value);
        rig.render(5, 512);
    }
    // A layer following a parameter along a curve, while that parameter glides.
    rig.send(EngineMessage::SetLayerVolumeCurve {
        bank_id: 0,
        cue_id: 0,
        layer_id: 0,
        curve: Some(opentone_runtime::VolumeCurve::new(
            "tension",
            [(0.0, f32::NEG_INFINITY), (0.5, -6.0), (1.0, 0.0)],
        )),
    });
    rig.render(3, 512);
    // Gliding parameters: set while gliding, set at once, and a definition changed midway.
    rig.send(EngineMessage::DefineParameter {
        name: "tension".into(),
        definition: Some(opentone_runtime::ParameterDef::default().with_speed(2.0, 4.0)),
    });
    for value in [1.0, 0.0, 0.6] {
        rig.handle.set_parameter("tension", value);
        rig.render(4, 512);
    }
    rig.handle.set_parameter_now("tension", 0.2);
    rig.render(2, 512);
    // The element hearing changes at the next pass, with a long switch fade.
    rig.send(EngineMessage::SetElementBehaviorParams {
        bank_id: 0,
        cue_id: 0,
        element_id: 3,
        params: Some(json!({
            "strategy": "FirstMatch",
            "switch_on": "NextPass",
            "switch_fade_ms": 500,
            "rules": [
                {"target_clip": 1, "predicate":
                    {"kind": "ExternalParamCmp", "key": "tension", "op": "Gt", "value": 0.5}},
                {"target_clip": 2, "predicate": {"kind": "PlayheadRange", "start": 0, "end": 2500}}
            ]
        })),
    });
    rig.render(3, 512);
    rig.handle.set_parameter_now("tension", 0.9);
    rig.render(10, 512);
    rig.handle.set_parameter("tension", 1.0);
    rig.render(2, 512);
    rig.send(EngineMessage::DefineParameter {
        name: "tension".into(),
        definition: Some(opentone_runtime::ParameterDef::default().with_speed(0.5, 0.5)),
    });
    rig.render(4, 512);
    rig.send(EngineMessage::SetClipGain {
        clip_id: 4,
        gain_db: -9.0,
    });
    rig.render(3, 512);
    // Trims and fades, some reaching past the audio.
    for (clip_id, offset, length) in [(4, 100, 600), (5, 0, 5000), (6, 700, 400)] {
        rig.send(EngineMessage::SetClipTrim {
            clip_id,
            element_offset_samples: 20,
            source_offset_samples: offset,
            length_samples: length,
        });
        rig.send(EngineMessage::SetClipFades {
            clip_id,
            fade_in_samples: 150,
            fade_out_samples: 300,
            curve: opentone_runtime::CrossfadeCurve::EqualPower,
        });
        rig.render(3, 512);
    }
    for message in [
        EngineMessage::Undo,
        EngineMessage::Undo,
        EngineMessage::Redo,
    ] {
        rig.send(message);
        rig.render(3, 512);
    }

    // Markers, a jump region that loops while a parameter holds, and changes of cue that
    // wait for a marker, back and forth.
    for (name, position) in [("bar", 900), ("bar", 1800), ("exit", 2600)] {
        rig.send(EngineMessage::AddMarker {
            bank_id: 0,
            cue_id: 0,
            name: name.into(),
            position,
        });
    }
    rig.send(EngineMessage::AddJump {
        bank_id: 0,
        cue_id: 0,
        start: 500,
        end: 2000,
    });
    rig.render(3, 512);
    let mut jump = rig
        .handle
        .session()
        .get_bank(0)
        .unwrap()
        .get_cue(0)
        .unwrap()
        .jumps[0]
        .clone();
    jump.condition = Some(opentone_runtime::ParamCondition {
        key: "tension".into(),
        op: opentone_runtime::CmpOp::Lt,
        value: 0.5,
    });
    jump.at = opentone_runtime::JumpAt::NextMarker {
        named: Some("bar".into()),
    };
    rig.send(EngineMessage::SetJump {
        bank_id: 0,
        cue_id: 0,
        jump,
    });
    rig.send(EngineMessage::SetCueLeave {
        bank_id: 0,
        cue_id: 0,
        leave: opentone_runtime::Leave {
            exit: opentone_runtime::ExitAt::NextMarker {
                named: Some("exit".into()),
            },
            ..Default::default()
        },
    });
    rig.send(EngineMessage::SetCueEnter {
        bank_id: 0,
        cue_id: 0,
        enter: opentone_runtime::Enter {
            entry: opentone_runtime::EnterAt::SamePosition,
            ..Default::default()
        },
    });
    rig.send(EngineMessage::CreateCue {
        bank_id: 0,
        name: "Other".into(),
    });
    rig.handle.set_parameter_now("tension", 0.0);
    rig.render(10, 512);
    rig.handle.set_parameter_now("tension", 0.9);
    rig.handle.transition_to(0, 1);
    rig.render(20, 256);
    rig.handle.transition_to(0, 0);
    rig.render(5, 512);
    rig.handle.transition_to(0, 1);
    rig.handle.transition_to(0, 0);
    rig.render(10, 512);

    // Several voices: beds (more than there are slots), stingers on the beat and too soon,
    // changes of cue with tails and pickups, and one through a bridge.
    rig.send(EngineMessage::SetCueStinger {
        bank_id: 0,
        cue_id: 1,
        stinger: opentone_runtime::StingerSettings {
            at: opentone_runtime::StingerAt::NextMarker { named: None },
            not_within_ms: 50,
        },
    });
    rig.send(EngineMessage::SetCueLeave {
        bank_id: 0,
        cue_id: 0,
        leave: opentone_runtime::Leave {
            exit: opentone_runtime::ExitAt::NextMarker { named: None },
            fade_out_ms: Some(30),
            tail_ms: 40,
            ..Default::default()
        },
    });
    rig.send(EngineMessage::SetCueEnter {
        bank_id: 0,
        cue_id: 0,
        enter: opentone_runtime::Enter {
            pickup_from: Some("bar".into()),
            entry: opentone_runtime::EnterAt::Marker("exit".into()),
            fade_in_ms: 20,
            ..Default::default()
        },
    });
    rig.render(3, 512);
    let mut beds = Vec::new();
    for _ in 0..20 {
        beds.push(rig.handle.play_alongside(0, 0));
    }
    rig.render(5, 512);
    for _ in 0..4 {
        rig.handle.play_stinger(0, 1);
        rig.render(2, 256);
    }
    for bed in beds.drain(..10) {
        rig.handle.stop_voice(bed);
    }
    rig.render(5, 512);
    rig.handle.transition_to(0, 1);
    rig.render(10, 512);
    rig.handle.transition_to(0, 0);
    rig.render(20, 512);
    rig.send(EngineMessage::AddCueRule {
        bank_id: 0,
        cue_id: 0,
        to: (0, 1),
    });
    rig.send(EngineMessage::SetCueRule {
        bank_id: 0,
        cue_id: 0,
        index: 0,
        rule: opentone_runtime::CueRule {
            to: (0, 1),
            leave: None,
            enter: None,
            bridge: Some((0, 0)),
        },
    });
    rig.render(2, 512);
    rig.handle.transition_to(0, 1);
    rig.render(30, 512);
    for bed in beds.drain(..) {
        rig.handle.stop_voice(bed);
    }
    rig.render(10, 512);

    // Ducking while beds and stingers play, with nested calls and its shape changed midway.
    let bed = rig.handle.play_alongside(0, 0);
    rig.handle.duck();
    rig.render(5, 512);
    rig.handle.play_stinger(0, 1);
    rig.handle.duck();
    rig.send(EngineMessage::SetDucking {
        duck: opentone_runtime::Ducking {
            depth_db: -20.0,
            attack_ms: 5,
            release_ms: 50,
        },
    });
    rig.render(5, 256);
    rig.handle.unduck();
    rig.handle.unduck();
    rig.render(10, 512);
    rig.handle.stop_voice(bed);
    rig.render(5, 512);

    // A tempo map: beats reported, a stinger on the next beat, a change of cue on the bar.
    for cue_id in [0, 1] {
        rig.send(EngineMessage::AddTempoMarker {
            bank_id: 0,
            cue_id,
            position: 300,
            bpm: 1437.5,
            beats_per_bar: 7,
            beat_unit: 8,
        });
    }
    rig.send(EngineMessage::SetCueStinger {
        bank_id: 0,
        cue_id: 1,
        stinger: opentone_runtime::StingerSettings {
            at: opentone_runtime::StingerAt::NextBeat,
            not_within_ms: 0,
        },
    });
    rig.send(EngineMessage::SetCueLeave {
        bank_id: 0,
        cue_id: 0,
        leave: opentone_runtime::Leave {
            exit: opentone_runtime::ExitAt::NextBar,
            ..Default::default()
        },
    });
    rig.render(3, 512);
    rig.handle.play_stinger(0, 1);
    rig.render(10, 256);
    rig.handle.transition_to(0, 1);
    rig.render(20, 512);
    rig.handle.transition_to(0, 0);
    rig.render(20, 512);

    // Effects of every kind on both tracks, each with a setting following a parameter that
    // moves, then edited while they ring.
    let effects: Vec<opentone_runtime::Effect> = opentone_runtime::EffectKind::all()
        .into_iter()
        .map(|kind| {
            let mut effect = opentone_runtime::Effect::new(kind.clone());
            effect.follow.push(opentone_runtime::Follow {
                setting: kind.setting_names()[0].into(),
                parameter: "tension".into(),
                points: vec![(0.0, kind.values()[0]), (1.0, kind.values()[0] * 0.5)],
            });
            effect
        })
        .collect();
    for layer_id in [0, 1] {
        rig.send(EngineMessage::SetLayerEffects {
            bank_id: 0,
            cue_id: 0,
            layer_id,
            effects: effects.clone(),
        });
    }
    rig.render(5, 512);
    rig.handle.set_parameter("tension", 0.1);
    rig.render(10, 256);
    let mut edited = effects.clone();
    edited[3].enabled = false;
    edited.swap(0, 4);
    rig.send(EngineMessage::SetLayerEffects {
        bank_id: 0,
        cue_id: 0,
        layer_id: 0,
        effects: edited,
    });
    rig.render(10, 512);

    // A Random element shuffling, weighted and remembering across a stop.
    rig.send(EngineMessage::SetElementBehaviorParams {
        bank_id: 0,
        cue_id: 0,
        element_id: 2,
        params: Some(json!({ "shuffle": true, "avoid_last": 2, "weights": [1.0, 3.0, 0.5], "remember": true })),
    });
    rig.render(10, 512);
    rig.send(EngineMessage::Stop);
    rig.send(EngineMessage::Play);
    rig.render(10, 512);

    // Linked elements edited while playing, then unlinked.
    rig.send(EngineMessage::DuplicateElementInCue {
        bank_id: 0,
        cue_id: 0,
        element_id: 2,
        offset_samples: Some(3000),
        linked: true,
    });
    rig.render(3, 512);
    rig.clip(2, 0.3, 800, 0);
    rig.render(3, 512);
    rig.send(EngineMessage::UnlinkElement {
        bank_id: 0,
        cue_id: 0,
        element_id: 2,
    });
    rig.render(5, 512);

    // A burst of edits between two blocks (more graphs than may be in flight).
    for i in 0..50 {
        rig.send(EngineMessage::MoveElementInCue {
            bank_id: 0,
            cue_id: 0,
            element_id: 1,
            new_layer_id: 0,
            new_start_time_samples: i * 10,
            new_duration_samples: 2000,
        });
    }
    rig.render(20, 256);

    // The master volume gliding, and the fade length changed, while playing.
    rig.send(EngineMessage::SetMasterVolume { volume: 0.4 });
    rig.render(3, 512);
    rig.send(EngineMessage::SetFadeTime { ms: 5 });
    rig.render(2, 512);
    rig.send(EngineMessage::SetFadeTime { ms: 100 });
    rig.send(EngineMessage::SetMasterVolume { volume: 1.0 });
    rig.render(2, 512);

    // Mixer buses, per-bus gain smoothing, per-bus ducking, SFX pitch-shifted rendering,
    // voice stealing (Oldest / Quietest / Reject), cooldown, looping SFX, and ResumePosition.
    rig.send(EngineMessage::SetCueBus {
        bank_id: 0,
        cue_id: 1,
        bus: "SFX".into(),
    });
    rig.handle.set_bus_volume("Music", 0.7);
    rig.handle.set_bus_volume("SFX", 0.8);
    rig.handle.duck();
    rig.render(4, 512);
    rig.handle.set_bus_mute("SFX", true);
    rig.render(2, 512);
    rig.handle.set_bus_mute("SFX", false);
    rig.handle.unduck();
    rig.render(4, 512);

    // SFX with pitch/gain scatter, stealing, cooldown, and looping.
    for steal in [
        opentone_runtime::VoiceSteal::Oldest,
        opentone_runtime::VoiceSteal::Quietest,
        opentone_runtime::VoiceSteal::Reject,
    ] {
        rig.send(EngineMessage::SetCueSfx {
            bank_id: 0,
            cue_id: 1,
            sfx: opentone_runtime::SfxSettings {
                max_instances: 3,
                steal,
                cooldown_ms: 10,
                pitch_range_semitones: (-4.0, 4.0),
                gain_range_db: (-6.0, 0.0),
            },
        });
        for i in 0..8 {
            rig.handle.play_sfx(
                0,
                1,
                opentone_runtime::PlayOptions {
                    gain: 0.5 + (i as f32) * 0.1,
                    pan: ((i as f32) / 4.0) - 1.0,
                    pitch_semitones: if i % 2 == 0 { 5.5 } else { -7.0 },
                    bus: Some("SFX"),
                    looping: Some(i == 0),
                },
            );
            rig.render(2, 256);
        }
    }
    let loop_sfx = rig
        .handle
        .play_sfx(
            0,
            1,
            opentone_runtime::PlayOptions {
                pitch_semitones: 3.25,
                looping: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
    rig.render(4, 512);
    rig.handle.stop_voice_immediate(loop_sfx);
    rig.render(2, 512);

    // EnterAt::ResumePosition: leave cue 0 -> play cue 1 -> resume cue 0 -> clear_resume_position.
    rig.send(EngineMessage::SetCueEnter {
        bank_id: 0,
        cue_id: 0,
        enter: opentone_runtime::Enter {
            entry: opentone_runtime::EnterAt::ResumePosition,
            ..Default::default()
        },
    });
    rig.send(EngineMessage::SetCueLeave {
        bank_id: 0,
        cue_id: 0,
        leave: opentone_runtime::Leave {
            exit: opentone_runtime::ExitAt::Now,
            ..Default::default()
        },
    });
    rig.send(EngineMessage::SetCueLeave {
        bank_id: 0,
        cue_id: 1,
        leave: opentone_runtime::Leave {
            exit: opentone_runtime::ExitAt::Now,
            ..Default::default()
        },
    });
    rig.render(4, 512);
    rig.handle.transition_to(0, 1);
    rig.render(4, 512);
    rig.handle.transition_to(0, 0);
    rig.render(4, 512);
    rig.handle.clear_resume_position(0, 0);
    rig.handle.transition_to(0, 1);
    rig.render(2, 512);
    rig.handle.transition_to(0, 0);
    rig.render(4, 512);

    // Transport, and stepping through passes while playing and while paused. With the
    // 100 ms fade, Pause, Stop and switching cue wait for the cue to fade out (longer than
    // a few blocks), with the commands after them queued behind.
    rig.send(EngineMessage::Seek(2_000));
    rig.render(5, 512);
    for _ in 0..3 {
        rig.send(EngineMessage::NextPass);
        rig.render(2, 512);
    }
    rig.send(EngineMessage::Pause);
    rig.render(3, 512);
    rig.send(EngineMessage::NextPass);
    rig.render(2, 512);
    rig.send(EngineMessage::Play);
    rig.render(3, 512);
    rig.send(EngineMessage::SetLoopEnabled { enabled: false });
    rig.render(10, 512);
    rig.send(EngineMessage::Stop);
    rig.send(EngineMessage::Play);
    rig.render(5, 512);

    // Auditioning while the cue plays: a preview loaded in the background, replaced by
    // another that plays to its end, a burst of requests, and a stop.
    let dir = std::env::temp_dir().join(format!("opentone_realtime_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (long, short) = (dir.join("long.wav"), dir.join("short.wav"));
    write_wav(&long, 20_000);
    write_wav(&short, 700);
    let (long, short) = (long.to_string_lossy(), short.to_string_lossy());
    rig.handle.preview(&long);
    rig.until_loaded();
    rig.render(5, 512);
    rig.handle.preview(&short);
    rig.until_loaded();
    rig.render(5, 512);
    assert_eq!(rig.handle.previewing(), None, "the short preview ended");
    for _ in 0..20 {
        rig.handle.preview(&short);
    }
    rig.render(3, 256);
    rig.handle.preview(&long);
    rig.until_loaded();
    rig.render(3, 512);
    rig.handle.stop_preview();
    rig.render(3, 512);
    let _ = std::fs::remove_dir_all(&dir);

    // Switching cues, deleting the active cue, replacing the whole session.
    rig.send(EngineMessage::CreateCue {
        bank_id: 0,
        name: "other".into(),
    });
    rig.send(EngineMessage::SelectCue {
        bank_id: 0,
        cue_id: 1,
    });
    rig.send(EngineMessage::Play);
    rig.render(5, 512);
    rig.send(EngineMessage::SelectCue {
        bank_id: 0,
        cue_id: 0,
    });
    rig.send(EngineMessage::Play);
    rig.render(5, 512);
    rig.send(EngineMessage::DuplicateCue {
        bank_id: 0,
        cue_id: 0,
    });
    rig.send(EngineMessage::SelectCue {
        bank_id: 0,
        cue_id: 2,
    });
    rig.send(EngineMessage::Play);
    rig.render(5, 512);
    // Unloading a bank that is not playing, while another plays.
    rig.send(EngineMessage::CreateBank {
        name: "idle".into(),
        load_priority: LoadPriority::OnDemand,
    });
    rig.send(EngineMessage::UnloadBank(1));
    rig.render(3, 512);
    rig.send(EngineMessage::LoadBank(1));
    rig.render(3, 512);
    rig.send(EngineMessage::DeleteCue {
        bank_id: 0,
        cue_id: 1,
    });
    rig.send(EngineMessage::CreateBank {
        name: "B".into(),
        load_priority: LoadPriority::OnDemand,
    });
    rig.render(5, 512);
    rig.send(EngineMessage::DeleteCue {
        bank_id: 0,
        cue_id: 0,
    });
    rig.render(5, 512);
    rig.send(EngineMessage::NewProject {
        name: "new".into(),
        sample_rate: None,
    });
    rig.send(EngineMessage::Play);
    rig.render(5, 512);

    assert!(rig.blocks > 150);
    assert_eq!(
        rig.allocations, 0,
        "the audio thread allocated or freed memory {} times",
        rig.allocations
    );
}

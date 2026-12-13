//! The engine driven through its handle, as the editor uses it, checked on the rendered audio.

use std::sync::Arc;
use std::time::{Duration, Instant};

use opentone_runtime::{
    AudioData, AudioEngine, AudioEngineHandle, Clip, ElementType, EngineMessage, LoadPriority,
    ParameterDef, Session, SessionInfo, UIEvent, create_engine,
};

const SR: u32 = 48_000;
const BLOCK: usize = 512;

struct Rig {
    handle: AudioEngineHandle,
    engine: AudioEngine,
    events: Vec<UIEvent>,
}

impl Rig {
    /// An engine with the default session (bank 0 holding cue 0), but with the transport
    /// fade off so stopping and switching cue take effect at once; the fade has tests of its
    /// own.
    fn new() -> Self {
        let (mut handle, engine) = create_engine(SR, 2);
        let mut session = Session::new("Test".into());
        session.global_settings.fade_ms = 0;
        let mut bank =
            opentone_runtime::Bank::new(0, "Default Bank".into(), LoadPriority::Essential);
        bank.add_cue(opentone_runtime::Cue::new(0, "Default Cue".into(), SR));
        session.add_bank(bank);
        let _ = session.load_bank(0);
        handle.replace_session(session, Some((0, 0)));
        let mut rig = Self {
            handle,
            engine,
            events: Vec::new(),
        };
        // Let the audio thread take the session, so its graph is not still in flight.
        rig.block();
        rig.events.clear();
        rig
    }

    fn send(&mut self, m: EngineMessage) {
        self.handle.send(m);
    }

    /// Render `frames` frames; returns interleaved stereo output.
    fn render(&mut self, frames: usize) -> Vec<f32> {
        self.events.extend(self.handle.poll_events());
        let mut buf = vec![0.0f32; frames * 2];
        self.engine.process_block(&mut buf);
        self.events.extend(self.handle.poll_events());
        buf
    }

    fn block(&mut self) -> Vec<f32> {
        self.render(BLOCK)
    }

    fn last_session(&mut self) -> Option<SessionInfo> {
        self.events.extend(self.handle.poll_events());
        self.events.iter().rev().find_map(|e| match e {
            UIEvent::SessionUpdated(s) => Some(s.clone()),
            _ => None,
        })
    }

    fn last_playhead(&self) -> Option<u64> {
        self.events.iter().rev().find_map(|e| match e {
            UIEvent::UpdatePlayhead(p) => Some(*p),
            _ => None,
        })
    }

    fn add_layer(&mut self) {
        self.send(EngineMessage::AddLayerToCue {
            bank_id: 0,
            cue_id: 0,
        });
    }

    fn add_element(&mut self, layer_id: u64, element_type: ElementType, start: u64, dur: u64) {
        self.send(EngineMessage::AddElementToCue {
            bank_id: 0,
            cue_id: 0,
            layer_id,
            element_type,
            name: "e".into(),
            start_time_samples: start,
            duration_samples: dur,
        });
    }

    /// Layer 0 with one element (id 0) spanning `[start, start+dur)`.
    fn with_element(mut self, element_type: ElementType, start: u64, dur: u64) -> Self {
        self.add_layer();
        self.add_element(0, element_type, start, dur);
        self
    }

    fn add_clip(&mut self, element_id: u64, clip: Clip) {
        self.send(EngineMessage::AddClip {
            bank_id: 0,
            cue_id: 0,
            element_id,
            clip,
        });
    }

    fn set_loop(&mut self, start: u64, end: u64) {
        self.send(EngineMessage::SetLoopEnabled { enabled: true });
        self.send(EngineMessage::SetLoopRange { start, end });
    }

    fn set_layer_mix(&mut self, layer_id: u64, volume: f32, pan: f32, mute: bool, solo: bool) {
        self.send(EngineMessage::SetLayerMix {
            bank_id: 0,
            cue_id: 0,
            layer_id,
            volume,
            pan,
            mute,
            solo,
        });
    }
}

fn audio(channels: Vec<Vec<f32>>) -> Arc<AudioData> {
    Arc::new(AudioData::new("test", "test.wav", SR, channels).unwrap())
}

/// A clip holding a constant (DC) signal.
fn dc_clip(channels: usize, frames: usize, value: f32) -> Clip {
    Clip::new(audio(vec![vec![value; frames]; channels]), 0)
}

/// A mono clip whose sample `i` is `i / 1e6`, so the output shows which frame played.
fn ramp_clip(frames: usize) -> Clip {
    Clip::new(
        audio(vec![(0..frames).map(|i| i as f32 / 1e6).collect()]),
        0,
    )
}

fn left(buf: &[f32]) -> Vec<f32> {
    buf.iter().step_by(2).copied().collect()
}

fn peak(buf: &[f32]) -> f32 {
    buf.iter().fold(0.0, |a, b| a.max(b.abs()))
}

/// Frame index a ramp clip sample stands for.
fn frame_of(sample: f32) -> i64 {
    (sample * 1e6).round() as i64
}

#[test]
fn mono_clip_plays_on_both_channels() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, SR as u64);
    rig.add_clip(0, dc_clip(1, SR as usize, 0.5));
    rig.send(EngineMessage::Play);
    let out = rig.block();
    let right: Vec<f32> = out.iter().skip(1).step_by(2).copied().collect();
    assert_eq!(peak(&left(&out)), 0.5);
    assert_eq!(peak(&right), 0.5);
}

#[test]
fn add_clip_publishes_session_update() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, SR as u64);
    rig.add_clip(0, dc_clip(2, 1000, 0.5));
    let session = rig.last_session().expect("SessionUpdated after AddClip");
    let clip = &session.banks[0].cue_infos[0].layers[0].elements[0].clips[0];
    assert_eq!(clip.length_samples, 1000);
    assert_eq!(session.active_cue, Some((0, 0)));
}

#[test]
fn clip_timing_is_sample_exact() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 100, SR as u64);
    let mut clip = ramp_clip(1500);
    clip.element_offset_samples = 50;
    rig.add_clip(0, clip);
    rig.send(EngineMessage::Play);
    let out = left(&rig.render(4 * BLOCK));
    assert_eq!(peak(&out[..150]), 0.0, "silent before the clip starts");
    for t in [150, 151, 700, 1649] {
        assert_eq!(frame_of(out[t]), t as i64 - 150, "timeline frame {t}");
    }
    assert_eq!(peak(&out[1650..]), 0.0, "silent after the clip ends");
}

#[test]
fn a_trimmed_clip_plays_its_part_of_the_file() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, SR as u64);
    rig.add_clip(0, ramp_clip(1500));
    rig.block(); // its own undo step
    let clip_id = rig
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
    // Placed at 100, playing frames 300 to 800 of the file.
    rig.send(EngineMessage::SetClipTrim {
        clip_id,
        element_offset_samples: 100,
        source_offset_samples: 300,
        length_samples: 500,
    });
    rig.send(EngineMessage::Play);
    let out = left(&rig.render(4 * BLOCK));
    assert_eq!(peak(&out[..100]), 0.0);
    assert_eq!(frame_of(out[100]), 300);
    assert_eq!(frame_of(out[599]), 799);
    assert_eq!(peak(&out[600..]), 0.0);

    // A trim past the file's end is brought back inside it.
    rig.send(EngineMessage::Stop);
    rig.send(EngineMessage::SetClipTrim {
        clip_id,
        element_offset_samples: 0,
        source_offset_samples: 1400,
        length_samples: 1000,
    });
    let info = rig.last_session().unwrap();
    let clip = &info.banks[0].cue_infos[0].layers[0].elements[0].clips[0];
    assert_eq!(
        (clip.source_offset_samples, clip.length_samples),
        (1400, 100)
    );
    rig.send(EngineMessage::Play);
    let out = left(&rig.render(2 * BLOCK));
    assert_eq!(frame_of(out[99]), 1499);
    assert_eq!(peak(&out[100..]), 0.0);
}

#[test]
fn clip_fades_shape_its_start_and_end() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, SR as u64);
    rig.add_clip(0, dc_clip(1, 1000, 0.5));
    let clip_id = 0;
    rig.send(EngineMessage::SetClipFades {
        clip_id,
        fade_in_samples: 100,
        fade_out_samples: 200,
        curve: opentone_runtime::CrossfadeCurve::Linear,
    });
    rig.send(EngineMessage::Play);
    let out = left(&rig.render(4 * BLOCK));
    assert_eq!(out[0], 0.0, "from silence");
    assert!((out[50] - 0.25).abs() < 1e-6, "halfway in: {}", out[50]);
    assert_eq!(out[100], 0.5);
    assert_eq!(out[799], 0.5);
    assert!((out[900] - 0.25).abs() < 1e-6, "halfway out: {}", out[900]);
    assert!(out[999] > 0.0 && out[999] < 0.01);
    assert_eq!(out[1000], 0.0);

    // Fades longer than the clip shorten to fit it.
    rig.send(EngineMessage::SetClipFades {
        clip_id,
        fade_in_samples: 800,
        fade_out_samples: 800,
        curve: opentone_runtime::CrossfadeCurve::EqualPower,
    });
    let info = rig.last_session().unwrap();
    let clip = &info.banks[0].cue_infos[0].layers[0].elements[0].clips[0];
    assert_eq!((clip.fade_in_samples, clip.fade_out_samples), (800, 200));
    assert_eq!(
        clip.fade_curve,
        opentone_runtime::CrossfadeCurve::EqualPower
    );
}

#[test]
fn element_end_cuts_the_clip_off() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, 300);
    rig.add_clip(0, dc_clip(1, 1000, 0.5));
    rig.send(EngineMessage::Play);
    let out = left(&rig.block());
    assert_eq!(out[299], 0.5);
    assert_eq!(out[300], 0.0);
}

#[test]
fn loop_wraps_on_the_exact_frame() {
    // A loop length that is not a multiple of the block size: the wrap lands mid-block.
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, SR as u64);
    rig.add_clip(0, ramp_clip(SR as usize));
    rig.set_loop(200, 1000);
    rig.send(EngineMessage::Play);
    let out = left(&rig.render(4 * BLOCK));
    // Frames 0..1000 play straight; then each pass plays 200..1000 again.
    let expected: Vec<i64> = (0..1000)
        .chain((0..).flat_map(|_| 200..1000))
        .take(out.len())
        .collect();
    let got: Vec<i64> = out.iter().map(|&s| frame_of(s)).collect();
    assert_eq!(got, expected);
}

#[test]
fn loop_wraps_with_any_block_size() {
    for block in [1, 7, 333, 1000, 5000, 10_000] {
        let mut rig = Rig::new().with_element(ElementType::Sequential, 0, SR as u64);
        rig.add_clip(0, ramp_clip(SR as usize));
        rig.set_loop(100, 900);
        rig.send(EngineMessage::Play);
        let mut got = Vec::new();
        while got.len() < 4000 {
            got.extend(left(&rig.render(block)).iter().map(|&s| frame_of(s)));
        }
        let expected: Vec<i64> = (0..900)
            .chain((0..).flat_map(|_| 100..900))
            .take(got.len())
            .collect();
        assert_eq!(got, expected, "block size {block}");
    }
}

#[test]
fn round_robin_advances_each_loop_pass() {
    let mut rig = Rig::new().with_element(ElementType::RoundRobin, 0, 1000);
    rig.add_clip(0, dc_clip(1, 1000, 0.25));
    rig.add_clip(0, dc_clip(1, 1000, 0.5));
    rig.set_loop(0, 1000);
    rig.send(EngineMessage::Play);
    let out = left(&rig.render(4000));
    let per_pass: Vec<f32> = out.chunks(1000).map(|pass| pass[500]).collect();
    assert_eq!(per_pass, [0.25, 0.5, 0.25, 0.5]);
}

#[test]
fn sequential_restarts_after_stop() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, 1000);
    rig.add_clip(0, dc_clip(1, 1000, 0.25));
    rig.add_clip(0, dc_clip(1, 1000, 0.5));
    rig.set_loop(0, 1000);
    rig.send(EngineMessage::Play);
    let out = left(&rig.render(3000));
    assert_eq!(out[2500], 0.5, "second pass onwards holds the last clip");
    rig.send(EngineMessage::Stop);
    rig.send(EngineMessage::Play);
    assert_eq!(
        left(&rig.block())[10],
        0.25,
        "stop rewinds the behavior too"
    );
}

#[test]
fn edits_during_playback_do_not_interrupt_it() {
    let mut rig = Rig::new().with_element(ElementType::RoundRobin, 0, 1000);
    rig.add_clip(0, dc_clip(1, 1000, 0.25));
    rig.add_clip(0, dc_clip(1, 1000, 0.5));
    rig.set_loop(0, 1000);
    rig.send(EngineMessage::Play);
    rig.render(1500); // into the second pass, which plays clip 1
    // Unrelated edits: a new layer and element.
    rig.add_layer();
    rig.add_element(1, ElementType::Sequential, 5000, 100);
    let out = left(&rig.render(100));
    assert_eq!(rig.last_playhead(), Some(600), "the playhead kept going");
    assert_eq!(out[0], 0.5, "the element kept its place in its round robin");
}

#[test]
fn seek_plays_from_the_new_position() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, SR as u64);
    rig.add_clip(0, ramp_clip(SR as usize));
    rig.send(EngineMessage::Seek(12_345));
    rig.send(EngineMessage::Play);
    let out = left(&rig.block());
    assert_eq!(frame_of(out[0]), 12_345);
    assert_eq!(frame_of(out[BLOCK - 1]), 12_345 + BLOCK as i64 - 1);
}

#[test]
fn layer_volume_mute_and_solo_glide_without_steps() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, SR as u64);
    rig.add_clip(0, dc_clip(2, SR as usize, 0.5));
    rig.send(EngineMessage::Play);
    assert_eq!(peak(&rig.block()), 0.5);

    rig.set_layer_mix(0, 0.5, 0.0, false, false);
    let glide = left(&rig.block());
    assert!(
        glide.windows(2).all(|w| (w[0] - w[1]).abs() < 0.01),
        "the change is smoothed, not a step"
    );
    rig.render(SR as usize / 10);
    assert!(
        (peak(&rig.block()) - 0.25).abs() < 1e-4,
        "settles at half volume"
    );

    rig.set_layer_mix(0, 1.0, 0.0, true, false);
    rig.render(SR as usize / 10);
    assert_eq!(peak(&rig.block()), 0.0, "muted layer is silent");

    // Soloing another layer silences this one.
    rig.set_layer_mix(0, 1.0, 0.0, false, false);
    rig.add_layer();
    rig.set_layer_mix(1, 1.0, 0.0, false, true);
    rig.render(SR as usize / 10);
    assert_eq!(peak(&rig.block()), 0.0, "non-soloed layer is silent");
}

#[test]
fn hard_pan_left_silences_right() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, SR as u64);
    rig.add_clip(0, dc_clip(2, SR as usize, 0.5));
    rig.set_layer_mix(0, 1.0, -1.0, false, false);
    rig.send(EngineMessage::Play);
    let out = rig.block();
    let right: Vec<f32> = out.iter().skip(1).step_by(2).copied().collect();
    assert_eq!(peak(&out), 0.5);
    assert_eq!(peak(&right), 0.0);
}

#[test]
fn crossfade_blends_smoothly_across_the_element() {
    let mut rig = Rig::new().with_element(ElementType::Crossfade, 0, 4096);
    rig.add_clip(0, dc_clip(1, 4096, 0.0));
    rig.add_clip(0, dc_clip(1, 4096, 1.0));
    rig.send(EngineMessage::Play);
    let out = left(&rig.render(4096));
    assert_eq!(out[0], 0.0);
    assert!(
        (out[1024] - 0.5).abs() < 1e-3,
        "a quarter in: half way to clip 1"
    );
    assert!((out[2048] - 1.0).abs() < 1e-3, "half way: all clip 1");
    let max_step = out
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0, f32::max);
    assert!(
        max_step < 1e-3,
        "weights change per sample, not per block ({max_step})"
    );
}

#[test]
fn element_starting_mid_block_is_not_skipped() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 100, SR as u64);
    rig.add_clip(0, dc_clip(2, SR as usize, 0.5));
    rig.send(EngineMessage::Play);
    let first = left(&rig.block());
    assert_eq!(peak(&first[..100]), 0.0, "nothing before the element start");
    assert_eq!(first[100], 0.5);
}

#[test]
fn duplicating_an_element_copies_its_clips_after_it() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 100, 1000);
    rig.add_clip(0, dc_clip(1, 1000, 0.25));
    rig.send(EngineMessage::DuplicateElementInCue {
        bank_id: 0,
        cue_id: 0,
        element_id: 0,
        offset_samples: None,
        linked: false,
    });
    let session = rig.last_session().unwrap();
    let elements = &session.banks[0].cue_infos[0].layers[0].elements;
    assert_eq!(elements.len(), 2);
    assert_eq!(
        elements[1].start_time_samples, 1100,
        "where the original ends"
    );
    assert_eq!(elements[1].duration_samples, 1000);
    assert_eq!(elements[1].clips.len(), 1);
    assert_ne!(elements[1].clips[0].id, elements[0].clips[0].id);
    rig.send(EngineMessage::Play);
    let out = left(&rig.render(4096));
    assert_eq!(out[1099], 0.25);
    assert_eq!(out[1100], 0.25, "the copy plays on from there");
    assert_eq!(out[2099], 0.25);
    assert_eq!(out[2100], 0.0);

    // Several elements are copied by the span they cover, keeping their spacing.
    rig.send(EngineMessage::DuplicateElementInCue {
        bank_id: 0,
        cue_id: 0,
        element_id: 0,
        offset_samples: Some(5000),
        linked: false,
    });
    let session = rig.last_session().unwrap();
    let elements = &session.banks[0].cue_infos[0].layers[0].elements;
    assert_eq!(elements[2].start_time_samples, 5100);
}

#[test]
fn bank_and_cue_ids_are_not_reused() {
    let mut rig = Rig::new();
    for name in ["A", "B"] {
        rig.send(EngineMessage::CreateBank {
            name: name.into(),
            load_priority: LoadPriority::OnDemand,
        });
    }
    rig.send(EngineMessage::DeleteBank(1));
    rig.send(EngineMessage::CreateBank {
        name: "C".into(),
        load_priority: LoadPriority::OnDemand,
    });
    rig.send(EngineMessage::CreateCue {
        bank_id: 0,
        name: "c1".into(),
    });
    rig.send(EngineMessage::DeleteCue {
        bank_id: 0,
        cue_id: 1,
    });
    rig.send(EngineMessage::CreateCue {
        bank_id: 0,
        name: "c2".into(),
    });
    let s = rig.last_session().unwrap();
    let banks: Vec<(u64, &str)> = s.banks.iter().map(|b| (b.id, b.name.as_str())).collect();
    assert_eq!(banks, vec![(0, "Default Bank"), (2, "B"), (3, "C")]);
    let cues: Vec<(u64, &str)> = s.banks[0]
        .cue_infos
        .iter()
        .map(|c| (c.id, c.name.as_str()))
        .collect();
    assert_eq!(cues, vec![(0, "Default Cue"), (2, "c2")]);
}

#[test]
fn deleting_a_bank_forgets_the_rules_and_states_leading_into_it() {
    let mut rig = two_cue_rig(0);
    rig.send(EngineMessage::CreateBank {
        name: "Bridges".into(),
        load_priority: LoadPriority::Essential,
    });
    rig.send(EngineMessage::CreateCue {
        bank_id: 1,
        name: "Bridge".into(),
    });
    // Cue 0 changes to cue 1 through a bridge in bank 1, and a state plays the bridge.
    rig.send(EngineMessage::AddCueRule {
        bank_id: 0,
        cue_id: 0,
        to: (0, 1),
    });
    rig.send(EngineMessage::AddCueRule {
        bank_id: 0,
        cue_id: 0,
        to: (1, 0),
    });
    rig.send(EngineMessage::SetCueRule {
        bank_id: 0,
        cue_id: 0,
        index: 0,
        rule: opentone_runtime::CueRule {
            to: (0, 1),
            leave: None,
            enter: None,
            bridge: Some((1, 0)),
        },
    });
    let mut group = opentone_runtime::StateGroup::new("Mood");
    group.states.push(opentone_runtime::NamedState {
        name: "Bridging".into(),
        cue: Some((1, 0)),
    });
    rig.send(EngineMessage::AddStateGroup {
        name: "Mood".into(),
    });
    rig.send(EngineMessage::SetStateGroup { index: 0, group });

    rig.send(EngineMessage::DeleteBank(1));
    let session = rig.handle.session();
    let rules = &session.get_bank(0).unwrap().get_cue(0).unwrap().rules;
    assert_eq!(
        rules.len(),
        1,
        "the rule changing to the bank's cue is gone"
    );
    assert_eq!(rules[0].to, (0, 1));
    assert_eq!(rules[0].bridge, None, "the bridge through it is gone");
    assert_eq!(session.state_groups[0].states[0].cue, None);

    // The change of cue happens, straight to its cue.
    rig.send(EngineMessage::Play);
    rig.block();
    rig.handle.transition_to(0, 1);
    play_frames(&mut rig, 2048);
    assert_eq!(rig.handle.active_cue(), Some((0, 1)));
}

#[test]
fn a_duplicated_cue_is_not_linked_to_the_original() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, 1000);
    rig.send(EngineMessage::DuplicateElementInCue {
        bank_id: 0,
        cue_id: 0,
        element_id: 0,
        offset_samples: None,
        linked: true,
    });
    rig.send(EngineMessage::DuplicateCue {
        bank_id: 0,
        cue_id: 0,
    });
    rig.send(EngineMessage::RenameElementInCue {
        bank_id: 0,
        cue_id: 1,
        element_id: 0,
        new_name: "Renamed".into(),
    });
    let elements = |cue_id| {
        rig.handle
            .session()
            .get_bank(0)
            .unwrap()
            .get_cue(cue_id)
            .unwrap()
            .layers[0]
            .elements
            .iter()
            .map(|e| (e.name.clone(), e.link))
            .collect::<Vec<_>>()
    };
    let (original, copy) = (elements(0), elements(1));
    assert!(
        original[0].1.is_some(),
        "the original's elements stay linked"
    );
    assert_eq!(original[0].1, original[1].1);
    assert_ne!(
        original[0].0, "Renamed",
        "an edit of the copy stays in the copy"
    );
    assert_eq!(copy[0], ("Renamed".to_string(), None));
    assert_eq!(copy[1].1, None);
}

#[test]
fn deleting_the_active_cue_stops_playback() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, SR as u64);
    rig.add_clip(0, dc_clip(1, SR as usize, 0.5));
    rig.send(EngineMessage::Play);
    assert!(peak(&rig.block()) > 0.0);
    rig.send(EngineMessage::DeleteCue {
        bank_id: 0,
        cue_id: 0,
    });
    assert_eq!(peak(&rig.block()), 0.0);
    assert_eq!(rig.last_session().unwrap().active_cue, None);
    assert!(!rig.handle.is_playing());
}

#[test]
fn selecting_another_cue_stops_and_rewinds() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, SR as u64);
    rig.add_clip(0, dc_clip(1, SR as usize, 0.5));
    rig.send(EngineMessage::Play);
    rig.render(2000);
    rig.send(EngineMessage::CreateCue {
        bank_id: 0,
        name: "other".into(),
    });
    rig.send(EngineMessage::SelectCue {
        bank_id: 0,
        cue_id: 1,
    });
    assert_eq!(peak(&rig.block()), 0.0);
    assert_eq!(rig.last_playhead(), Some(0));
}

#[test]
fn replace_session_plays_the_new_session() {
    let mut rig = Rig::new();
    let mut session = Session::new("Loaded".into());
    let mut bank = opentone_runtime::Bank::new(5, "Loaded Bank".into(), LoadPriority::Essential);
    let mut cue = opentone_runtime::Cue::new(7, "Loaded Cue".into(), SR);
    let mut layer = opentone_runtime::Layer::new(cue.next_layer_id(), "L".into());
    let mut element = opentone_runtime::Element::new(
        cue.next_element_id(),
        0,
        ElementType::Sequential,
        "E".into(),
        0,
        1000,
    );
    element.add_clip(dc_clip(1, 1000, 0.75));
    layer.add_element(element);
    cue.add_layer(layer);
    bank.add_cue(cue);
    session.add_bank(bank);
    rig.handle.replace_session(session, Some((5, 7)));
    let s = rig.last_session().unwrap();
    assert_eq!(s.name, "Loaded");
    assert_eq!(s.active_cue, Some((5, 7)));
    rig.send(EngineMessage::Play);
    assert_eq!(left(&rig.block())[0], 0.75);
}

#[test]
fn device_buffers_larger_than_the_internal_block_are_rendered_whole() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, SR as u64);
    rig.add_clip(0, ramp_clip(SR as usize));
    rig.send(EngineMessage::Play);
    let out = left(&rig.render(opentone_runtime::engine::MAX_BLOCK_FRAMES * 3 + 17));
    assert!(
        out.iter()
            .enumerate()
            .all(|(i, &s)| frame_of(s) == i as i64)
    );
}

#[test]
fn non_stereo_devices_are_supported() {
    for channels in [1usize, 6] {
        let (mut handle, mut engine) = create_engine(SR, channels);
        handle.send(EngineMessage::AddLayerToCue {
            bank_id: 0,
            cue_id: 0,
        });
        handle.send(EngineMessage::AddElementToCue {
            bank_id: 0,
            cue_id: 0,
            layer_id: 0,
            element_type: ElementType::Sequential,
            name: "e".into(),
            start_time_samples: 0,
            duration_samples: 1000,
        });
        handle.send(EngineMessage::AddClip {
            bank_id: 0,
            cue_id: 0,
            element_id: 0,
            clip: dc_clip(1, 1000, 0.5),
        });
        handle.send(EngineMessage::Play);
        let mut buf = vec![1.0f32; 256 * channels];
        engine.process_block(&mut buf);
        for frame in buf.chunks(channels) {
            assert_eq!(frame[0], 0.5, "{channels} channels");
            if channels > 1 {
                assert_eq!(frame[1], 0.5);
                assert!(
                    frame[2..].iter().all(|&s| s == 0.0),
                    "extra channels are silent"
                );
            }
        }
    }
}

#[test]
fn many_edits_while_the_engine_is_not_running_are_not_lost() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, SR as u64);
    // Far more graphs than may be in flight, with no audio thread consuming them.
    for i in 0..200 {
        rig.handle.send(EngineMessage::MoveElementInCue {
            bank_id: 0,
            cue_id: 0,
            element_id: 0,
            new_layer_id: 0,
            new_start_time_samples: i,
            new_duration_samples: SR as u64,
        });
    }
    rig.add_clip(0, dc_clip(1, SR as usize, 0.5));
    rig.send(EngineMessage::Play);
    for _ in 0..20 {
        rig.block(); // the engine catches up
    }
    rig.send(EngineMessage::Stop);
    rig.send(EngineMessage::Play);
    let out = left(&rig.block());
    assert_eq!(peak(&out[..199]), 0.0, "the last move (start 199) won");
    assert_eq!(out[199], 0.5);
}

/// Write a mono 16-bit WAV of `frames` frames at `rate`.
fn temp_wav(name: &str, rate: u32, frames: usize) -> String {
    let dir = std::env::temp_dir().join(format!("opentone_engine_test_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut w = hound::WavWriter::create(&path, spec).unwrap();
    for _ in 0..frames {
        w.write_sample(16_384i16).unwrap();
    }
    w.finalize().unwrap();
    path.to_string_lossy().into_owned()
}

/// Poll until `pred` holds or a few seconds pass.
fn wait_until(rig: &mut Rig, mut pred: impl FnMut(&[UIEvent]) -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        rig.events.extend(rig.handle.poll_events());
        if pred(&rig.events) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    false
}

#[test]
fn clips_load_in_the_background() {
    let path = temp_wav("bg.wav", 44_100, 4410);
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, SR as u64);
    rig.handle.load_clip(0, 0, 0, &path, 0);
    assert_eq!(rig.handle.loads_in_progress(), 1);
    let loaded = wait_until(&mut rig, |events| {
        events.iter().any(|e| {
            matches!(e, UIEvent::SessionUpdated(s)
            if s.banks[0].cue_infos[0].layers.first()
                .and_then(|l| l.elements.first())
                .is_some_and(|el| el.clips.len() == 1))
        })
    });
    assert!(loaded, "the clip never arrived");
    assert_eq!(rig.handle.loads_in_progress(), 0);
    let clip = &rig.last_session().unwrap().banks[0].cue_infos[0].layers[0].elements[0].clips[0];
    assert_eq!(clip.length_samples, 4800, "converted to the engine rate");
    rig.send(EngineMessage::Play);
    assert!((left(&rig.block())[100] - 0.5).abs() < 1e-3);
}

#[test]
fn failed_background_loads_are_reported() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, SR as u64);
    rig.handle.load_clip(0, 0, 0, "/definitely/missing.wav", 0);
    let failed = wait_until(&mut rig, |events| {
        events.iter().any(|e| {
            matches!(e, UIEvent::ClipLoadFailed { path, .. }
            if path == "/definitely/missing.wav")
        })
    });
    assert!(failed);
    assert_eq!(rig.handle.loads_in_progress(), 0);
}

#[test]
fn loads_aimed_at_a_replaced_session_are_dropped() {
    let path = temp_wav("stale.wav", SR, 100);
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, SR as u64);
    rig.handle.load_clip(0, 0, 0, &path, 0);
    rig.send(EngineMessage::NewProject {
        name: "New".into(),
        sample_rate: None,
    });
    rig.add_layer();
    rig.add_element(0, ElementType::Sequential, 0, SR as u64);
    std::thread::sleep(Duration::from_millis(300));
    let s = rig.last_session().unwrap();
    assert_eq!(s.name, "New");
    assert!(
        s.banks[0].cue_infos[0].layers[0].elements[0]
            .clips
            .is_empty(),
        "the old session's clip must not land in the new session's element 0"
    );
}

// ---------- Conditional rules: parameters and chance ----------

/// Element 0 with two DC clips (0.25, 0.5) and the given conditional rules, looping.
/// A Conditional element (frames 0 to 1000, looped) with clips at 0.25 and 0.5, and the
/// behavior `params`. Changes of clip cut unless `params` sets a switch fade, so tests of
/// the rules can read the result straight away.
fn conditional_rig(mut params: serde_json::Value) -> Rig {
    if params.get("switch_fade_ms").is_none() {
        params["switch_fade_ms"] = 0.into();
    }
    let mut rig = Rig::new().with_element(ElementType::Conditional, 0, 1000);
    rig.add_clip(0, dc_clip(1, 1000, 0.25));
    rig.add_clip(0, dc_clip(1, 1000, 0.5));
    rig.send(EngineMessage::SetElementBehaviorParams {
        bank_id: 0,
        cue_id: 0,
        element_id: 0,
        params: Some(params),
    });
    rig.set_loop(0, 1000);
    rig
}

#[test]
fn parameter_rules_follow_set_parameter() {
    let mut rig = conditional_rig(serde_json::json!({
        "default_clip": 0,
        "rules": [{"target_clip": 1, "predicate":
            {"kind": "ExternalParamCmp", "key": "tension", "op": "Gt", "value": 0.5}}]
    }));
    let session = rig.last_session().unwrap();
    let names: Vec<_> = session
        .parameters
        .iter()
        .map(|p| (p.name.as_str(), p.value))
        .collect();
    assert_eq!(names, [("tension", 0.0)]);
    assert!(session.parameters[0].is_read);
    assert!(!session.parameters[0].is_set);
    rig.send(EngineMessage::Play);
    assert_eq!(left(&rig.block())[100], 0.25, "unset parameters read as 0");
    rig.handle.set_parameter("tension", 0.8);
    assert_eq!(
        left(&rig.block())[100],
        0.5,
        "takes effect at the next block"
    );
    rig.handle.set_parameter("tension", 0.2);
    assert_eq!(left(&rig.block())[100], 0.25);

    // A value set before the rule exists (or while another cue plays) still applies.
    rig.handle.set_parameter("later", 3.0);
    rig.send(EngineMessage::SetElementBehaviorParams {
        bank_id: 0,
        cue_id: 0,
        element_id: 0,
        params: Some(serde_json::json!({
            "default_clip": 0,
            "switch_fade_ms": 0,
            "rules": [{"target_clip": 1, "predicate":
                {"kind": "ExternalParamCmp", "key": "later", "op": "Eq", "value": 3.0}}]
        })),
    });
    assert_eq!(left(&rig.block())[100], 0.5);
    assert_eq!(rig.handle.parameter("later"), 3.0);
}

#[test]
fn a_change_of_clip_fades_over_20_ms_by_default() {
    let mut rig = Rig::new().with_element(ElementType::Conditional, 0, 4 * SR as u64);
    rig.add_clip(0, dc_clip(1, 4 * SR as usize, 0.25));
    rig.add_clip(0, dc_clip(1, 4 * SR as usize, 0.5));
    rig.send(EngineMessage::SetElementBehaviorParams {
        bank_id: 0,
        cue_id: 0,
        element_id: 0,
        params: Some(serde_json::json!({
            "default_clip": 0,
            "rules": [{"target_clip": 1, "predicate":
                {"kind": "ExternalParamCmp", "key": "tension", "op": "Gt", "value": 0.5}}]
        })),
    });
    rig.send(EngineMessage::Play);
    rig.block();
    rig.handle.set_parameter("tension", 1.0);
    let mut out = left(&rig.block());
    out.extend(left(&rig.block()));
    // Equal power: the old clip's gain falls along a cosine as the new one's rises along a
    // sine, a step of at most a few thousandths per frame, with no click.
    let fade = SR as usize / 50;
    assert!(out[1] > 0.25 && out[fade - 1] != 0.5, "under way");
    let steepest = out
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0, f32::max);
    assert!(steepest < 0.002, "{steepest}");
    assert!(out[fade..].iter().all(|&s| s == 0.5), "done after 20 ms");
}

#[test]
fn a_parameter_set_just_before_the_session_is_replaced_stays_with_the_old_one() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, 4 * SR as u64);
    rig.add_clip(0, dc_clip(1, 4 * SR as usize, 0.5));
    // Silent while "intensity" is at its default, 0.
    rig.send(EngineMessage::SetLayerVolumeCurve {
        bank_id: 0,
        cue_id: 0,
        layer_id: 0,
        curve: Some(opentone_runtime::VolumeCurve::new(
            "intensity",
            [(0.0, f32::NEG_INFINITY), (1.0, 0.0)],
        )),
    });
    rig.block();
    let session = rig.handle.session().clone();
    // Between two blocks: edits enough to fill what may be in flight to the audio thread,
    // so the last one's graph waits to be sent; the parameter set, waiting behind it; then
    // the session replaced, which leaves every parameter unset.
    for position in 0..60 {
        rig.send(EngineMessage::AddMarker {
            bank_id: 0,
            cue_id: 0,
            name: "m".into(),
            position,
        });
    }
    rig.handle.set_parameter("intensity", 1.0);
    rig.handle.replace_session(session, Some((0, 0)));
    rig.send(EngineMessage::Play);
    for _ in 0..10 {
        rig.block();
    }
    assert_eq!(rig.handle.parameter("intensity"), 0.0);
    assert_eq!(
        peak(&rig.block()),
        0.0,
        "the new session's music at intensity 0"
    );
}

#[test]
fn a_layer_volume_follows_its_curve() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, 4 * SR as u64);
    rig.add_clip(0, dc_clip(1, 4 * SR as usize, 0.5));
    rig.block(); // its own undo step
    // Silent at 0, -20 dB at 0.5, full at 1; the layer's own volume applies on top.
    let curve = opentone_runtime::VolumeCurve::new(
        "intensity",
        [(0.0, f32::NEG_INFINITY), (0.5, -20.0), (1.0, 0.0)],
    );
    rig.send(EngineMessage::SetLayerVolumeCurve {
        bank_id: 0,
        cue_id: 0,
        layer_id: 0,
        curve: Some(curve.clone()),
    });
    let session = rig.last_session().unwrap();
    assert_eq!(
        session.banks[0].cue_infos[0].layers[0].volume_curve,
        Some(curve)
    );
    let intensity = session.parameters.iter().find(|p| p.name == "intensity");
    assert!(intensity.unwrap().is_read, "a curve reads its parameter");

    // Where the layer gain has settled (it glides over a few milliseconds).
    let settled = |rig: &mut Rig| {
        for _ in 0..10 {
            rig.block();
        }
        *left(&rig.block()).last().unwrap()
    };
    rig.send(EngineMessage::Play);
    assert_eq!(peak(&rig.block()), 0.0, "silent at 0");
    rig.handle.set_parameter("intensity", 1.0);
    assert!((settled(&mut rig) - 0.5).abs() < 1e-4);
    rig.handle.set_parameter("intensity", 0.5);
    assert!((settled(&mut rig) - 0.05).abs() < 1e-4);
    rig.set_layer_mix(0, 0.5, 0.0, false, false);
    assert!((settled(&mut rig) - 0.025).abs() < 1e-4);

    // Undone in one step; then the volume no longer follows the parameter.
    rig.send(EngineMessage::Undo);
    rig.send(EngineMessage::Undo);
    assert_eq!(settled(&mut rig), 0.5);
}

/// One cue whose layer plays DC 0.5 at a volume following "intensity": silent at 0, full
/// at 1. The parameter is defined, defaulting to 1, and not set.
fn intensity_rig() -> Rig {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, 4 * SR as u64);
    rig.add_clip(0, dc_clip(1, 4 * SR as usize, 0.5));
    rig.send(EngineMessage::SetLayerVolumeCurve {
        bank_id: 0,
        cue_id: 0,
        layer_id: 0,
        curve: Some(opentone_runtime::VolumeCurve::new(
            "intensity",
            [(0.0, f32::NEG_INFINITY), (1.0, 0.0)],
        )),
    });
    rig.send(define_intensity(Some(1.0)));
    rig
}

fn define_intensity(default: Option<f32>) -> EngineMessage {
    EngineMessage::DefineParameter {
        name: "intensity".into(),
        definition: default.map(|d| ParameterDef::new(d, 0.0, 1.0)),
    }
}

/// The level once the layer gain has settled.
fn settled(rig: &mut Rig) -> f32 {
    for _ in 0..10 {
        rig.block();
    }
    *left(&rig.block()).last().unwrap()
}

#[test]
fn a_bed_follows_a_new_default_of_a_parameter_not_set() {
    let mut rig = intensity_rig();
    rig.handle.play_alongside(0, 0);
    assert_eq!(settled(&mut rig), 0.5);
    rig.send(define_intensity(Some(0.0)));
    assert_eq!(settled(&mut rig), 0.0, "the new default");
    rig.send(define_intensity(Some(1.0)));
    assert_eq!(settled(&mut rig), 0.5);
    rig.send(define_intensity(None));
    assert_eq!(settled(&mut rig), 0.0, "undefined: 0");
    rig.send(EngineMessage::Undo);
    assert_eq!(settled(&mut rig), 0.5, "defined again by undo");
}

#[test]
fn paused_music_resumes_at_a_new_default_of_a_parameter_not_set() {
    let mut rig = intensity_rig();
    rig.send(EngineMessage::Play);
    assert_eq!(settled(&mut rig), 0.5);
    rig.send(EngineMessage::Pause);
    rig.block();
    rig.send(define_intensity(Some(0.0)));
    rig.block();
    rig.send(EngineMessage::Play);
    assert_eq!(peak(&rig.block()), 0.0, "silent from the start");
}

#[test]
fn a_fade_too_long_to_count_in_frames_is_the_longest_there_is() {
    // 89 478 486 ms at 48 kHz is 2^32 + 32 frames.
    let mut rig = dc_rig(89_478_486);
    rig.send(EngineMessage::Play);
    rig.block();
    rig.send(EngineMessage::Stop);
    rig.block();
    assert!(
        peak(&rig.block()) > 0.49,
        "still fading, not over in 32 frames"
    );
}

#[test]
fn a_cue_that_is_not_there_is_not_selected() {
    let mut rig = two_cue_rig(0);
    rig.send(EngineMessage::SelectCue {
        bank_id: 0,
        cue_id: 99,
    });
    assert_eq!(rig.handle.active_cue(), Some((0, 0)));
}

#[test]
fn parameters_glide_at_their_speeds() {
    let mut rig = conditional_rig(serde_json::json!({
        "default_clip": 0,
        "switch_fade_ms": 0,
        "rules": [{"target_clip": 1, "predicate":
            {"kind": "ExternalParamCmp", "key": "tension", "op": "Gt", "value": 0.5}}]
    }));
    // Up at 1 unit a second, down at 2.
    rig.send(EngineMessage::DefineParameter {
        name: "tension".into(),
        definition: Some(ParameterDef::new(0.0, 0.0, 1.0).with_speed(1.0, 2.0)),
    });
    let seconds = |blocks: usize| (blocks * BLOCK) as f32 / SR as f32;
    let blocks_for = |s: f32| (s * SR as f32 / BLOCK as f32).ceil() as usize;

    // While stopped a value set is reached at once: nothing glides while nothing plays.
    rig.handle.set_parameter("tension", 0.3);
    rig.block();
    assert_eq!(rig.handle.parameter_now("tension"), 0.3);
    rig.handle.set_parameter_now("tension", 0.0);

    rig.send(EngineMessage::Play);
    rig.block();
    rig.handle.set_parameter("tension", 0.8);
    rig.block();
    let now = rig.handle.parameter_now("tension");
    assert!((now - seconds(1)).abs() < 1e-4, "one block on: {now}");
    assert_eq!(rig.handle.parameter("tension"), 0.8, "where it is heading");

    // The rule holds once the value read passes 0.5, half a second after it was set.
    let crossing = blocks_for(0.5);
    for _ in 1..crossing - 1 {
        assert_eq!(*left(&rig.block()).last().unwrap(), 0.25);
    }
    for _ in 0..2 {
        rig.block();
    }
    assert_eq!(*left(&rig.block()).last().unwrap(), 0.5);
    for _ in 0..blocks_for(0.3) {
        rig.block();
    }
    assert_eq!(rig.handle.parameter_now("tension"), 0.8, "arrived");

    // Down at twice the speed: below 0.5 after 0.15 s, there after 0.4 s.
    rig.handle.set_parameter("tension", 0.0);
    for _ in 0..blocks_for(0.15) + 1 {
        rig.block();
    }
    assert_eq!(*left(&rig.block()).last().unwrap(), 0.25);
    assert!(rig.handle.parameter_now("tension") > 0.0);
    for _ in 0..blocks_for(0.25) {
        rig.block();
    }
    assert_eq!(rig.handle.parameter_now("tension"), 0.0);

    // Set now, it jumps; stopping lands a glide at once.
    rig.handle.set_parameter_now("tension", 1.0);
    assert_eq!(*left(&rig.block()).last().unwrap(), 0.5);
    assert_eq!(rig.handle.parameter_now("tension"), 1.0);
    rig.handle.set_parameter("tension", 0.0);
    rig.block();
    assert!(rig.handle.parameter_now("tension") > 0.9);
    rig.send(EngineMessage::Stop);
    rig.block();
    assert_eq!(rig.handle.parameter_now("tension"), 0.0);
}

#[test]
fn defined_parameters_start_at_their_default_and_stay_in_range() {
    let mut rig = conditional_rig(serde_json::json!({
        "default_clip": 0,
        "rules": [{"target_clip": 1, "predicate":
            {"kind": "ExternalParamCmp", "key": "tension", "op": "Gt", "value": 0.5}}]
    }));
    rig.send(EngineMessage::Play);
    assert_eq!(left(&rig.block())[100], 0.25);

    rig.send(EngineMessage::SaveProject {
        path: "song.rgxproj".into(),
    });

    // A default above the threshold switches the rule on while nothing is set.
    rig.send(EngineMessage::DefineParameter {
        name: "tension".into(),
        definition: Some(ParameterDef::new(0.75, 0.0, 1.0)),
    });
    assert_eq!(rig.handle.parameter("tension"), 0.75);
    assert_eq!(
        left(&rig.block())[100],
        0.5,
        "the default reaches the audio thread"
    );
    let info = rig.last_session().unwrap().parameters[0].clone();
    assert_eq!(info.definition, Some(ParameterDef::new(0.75, 0.0, 1.0)));
    assert!(!info.is_set);
    assert!(rig.handle.is_modified(), "a definition is an edit");

    // Set values are kept in the range.
    rig.handle.set_parameter("tension", 7.0);
    assert_eq!(rig.handle.parameter("tension"), 1.0);
    rig.handle.set_parameter("tension", 0.1);
    assert_eq!(left(&rig.block())[100], 0.25);
    assert_eq!(
        rig.handle.parameters_set(),
        [("tension".to_string(), 0.1)].into()
    );
    rig.handle.reset_parameter("tension");
    assert_eq!(rig.handle.parameter("tension"), 0.75);
    assert_eq!(left(&rig.block())[100], 0.5);
    assert!(rig.handle.parameters_set().is_empty());

    // Undo takes the definition back; the parameter reads 0 again.
    rig.send(EngineMessage::Undo);
    assert_eq!(rig.handle.parameter("tension"), 0.0);
    assert_eq!(left(&rig.block())[100], 0.25);
    assert!(!rig.handle.is_modified());
    rig.send(EngineMessage::Redo);
    assert_eq!(rig.handle.parameter("tension"), 0.75);

    // A definition no rule reads is still listed; values set for names nobody defines or
    // reads are not.
    rig.send(EngineMessage::DefineParameter {
        name: "calm".into(),
        definition: Some(ParameterDef::default()),
    });
    rig.handle.set_parameter("stray", 2.0);
    rig.handle.set_parameter("calm", 0.5);
    let listed: Vec<_> = rig
        .last_session()
        .unwrap()
        .parameters
        .iter()
        .map(|p| (p.name.clone(), p.is_read))
        .collect();
    assert_eq!(listed, [("calm".into(), false), ("tension".into(), true)]);
    assert_eq!(
        rig.handle.parameters_set(),
        [("calm".to_string(), 0.5)].into()
    );
    rig.send(EngineMessage::DefineParameter {
        name: "calm".into(),
        definition: None,
    });
    assert_eq!(rig.last_session().unwrap().parameters.len(), 1);

    // A new session starts with nothing set.
    rig.handle.set_parameter("tension", 0.2);
    let session = rig.handle.session().clone();
    rig.handle.replace_session(session, Some((0, 0)));
    assert_eq!(rig.handle.parameter("tension"), 0.75);
    assert!(rig.handle.parameters_set().is_empty());
}

/// Clip level heard on each of `passes` loop passes of a 50% RandomChance rule.
fn chance_passes(seed: Option<u64>, passes: usize) -> Vec<f32> {
    let mut rig = Rig::new();
    if let Some(seed) = seed {
        rig.handle.set_random_seed(seed);
    }
    rig.add_layer();
    rig.add_element(0, ElementType::Conditional, 0, 1000);
    rig.add_clip(0, dc_clip(1, 1000, 0.25));
    rig.add_clip(0, dc_clip(1, 1000, 0.5));
    rig.send(EngineMessage::SetElementBehaviorParams {
        bank_id: 0,
        cue_id: 0,
        element_id: 0,
        params: Some(serde_json::json!({
            "default_clip": 0,
            "rules": [{"target_clip": 1,
                       "predicate": {"kind": "RandomChance", "probability": 0.5}}]
        })),
    });
    rig.set_loop(0, 1000);
    rig.send(EngineMessage::Play);
    let out = left(&rig.render(passes * 1000));
    for pass in out.chunks(1000) {
        assert!(
            pass.iter().all(|&v| v == pass[0]),
            "a pass keeps the clip it drew"
        );
    }
    out.chunks(1000).map(|pass| pass[0]).collect()
}

#[test]
fn random_chance_differs_between_runs_unless_seeded() {
    let a = chance_passes(None, 64);
    assert!(a.contains(&0.25) && a.contains(&0.5), "{a:?}");
    assert_ne!(
        a,
        chance_passes(None, 64),
        "two runs make different choices"
    );
    assert_eq!(
        chance_passes(Some(7), 64),
        chance_passes(Some(7), 64),
        "a set seed makes a run repeatable"
    );
}

// ---------- Clip gain, cue rename and duplicate ----------

#[test]
fn clip_gain_is_set_in_decibels() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, SR as u64);
    rig.add_clip(0, dc_clip(1, SR as usize, 0.5));
    rig.send(EngineMessage::SetClipGain {
        clip_id: 0,
        gain_db: -6.0,
    });
    rig.send(EngineMessage::Play);
    let expected = 0.5 * 10f32.powf(-6.0 / 20.0);
    assert!((left(&rig.block())[100] - expected).abs() < 1e-6);
    let clip = &rig.last_session().unwrap().banks[0].cue_infos[0].layers[0].elements[0].clips[0];
    assert!((clip.gain_db + 6.0).abs() < 1e-4);
    rig.send(EngineMessage::SetClipGain {
        clip_id: 0,
        gain_db: f32::NEG_INFINITY,
    });
    assert_eq!(peak(&rig.block()), 0.0);
}

#[test]
fn cues_can_be_renamed_and_duplicated() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, SR as u64);
    rig.add_clip(0, dc_clip(1, 1000, 0.5));
    rig.send(EngineMessage::RenameCue {
        bank_id: 0,
        cue_id: 0,
        new_name: "Theme".into(),
    });
    rig.send(EngineMessage::DuplicateCue {
        bank_id: 0,
        cue_id: 0,
    });
    let cues = rig.last_session().unwrap().banks[0].cue_infos.clone();
    assert_eq!(cues.len(), 2);
    assert_eq!(
        (cues[0].name.as_str(), cues[1].name.as_str()),
        ("Theme", "Theme Copy")
    );
    assert_ne!(cues[0].id, cues[1].id);
    assert_eq!(cues[1].layers[0].elements[0].clips.len(), 1);
    rig.send(EngineMessage::SelectCue {
        bank_id: 0,
        cue_id: cues[1].id,
    });
    rig.send(EngineMessage::Play);
    assert_eq!(
        left(&rig.block())[100],
        0.5,
        "the copy plays the same audio"
    );
}

// ---------- Undo ----------

impl Rig {
    /// One editor frame without audio: collect events (this ends the current undo step).
    fn frame(&mut self) {
        self.events.extend(self.handle.poll_events());
    }

    fn element_count(&mut self) -> usize {
        self.last_session().unwrap().banks[0].cue_infos[0]
            .layers
            .iter()
            .map(|l| l.elements.len())
            .sum()
    }
}

#[test]
fn undo_and_redo_step_through_edits() {
    let mut rig = Rig::new();
    assert!(!rig.handle.can_undo());
    rig.add_layer();
    rig.frame();
    rig.add_element(0, ElementType::Sequential, 0, 1000);
    rig.frame();
    rig.add_element(0, ElementType::Sequential, 2000, 1000);
    rig.frame();
    assert_eq!(rig.element_count(), 2);

    rig.send(EngineMessage::Undo);
    assert_eq!(rig.element_count(), 1);
    rig.send(EngineMessage::Undo);
    assert_eq!(rig.element_count(), 0);
    let session = rig.last_session().unwrap();
    assert!(session.can_undo && session.can_redo);
    rig.send(EngineMessage::Redo);
    rig.send(EngineMessage::Redo);
    assert_eq!(rig.element_count(), 2);
    assert!(!rig.handle.can_redo());

    // A new edit after an undo discards what could have been redone.
    rig.send(EngineMessage::Undo);
    rig.frame();
    rig.add_element(0, ElementType::Random, 5000, 10);
    assert!(!rig.handle.can_redo());
    assert_eq!(rig.element_count(), 2);

    // Undoing everything leaves the session as it started.
    for _ in 0..10 {
        rig.send(EngineMessage::Undo);
    }
    assert!(
        rig.last_session().unwrap().banks[0].cue_infos[0]
            .layers
            .is_empty()
    );
    assert!(!rig.handle.can_undo());
}

#[test]
fn edits_in_one_frame_and_runs_of_the_same_edit_undo_together() {
    let mut rig = Rig::new();
    // Three edits before the editor's next frame: one step.
    rig.add_layer();
    rig.add_element(0, ElementType::Sequential, 0, 1000);
    rig.add_element(0, ElementType::Sequential, 2000, 1000);
    rig.frame();
    // A drag: the same element moved a little every frame.
    for start in [10, 20, 30, 40] {
        rig.send(EngineMessage::MoveElementInCue {
            bank_id: 0,
            cue_id: 0,
            element_id: 0,
            new_layer_id: 0,
            new_start_time_samples: start,
            new_duration_samples: 1000,
        });
        rig.frame();
    }
    let start_of_0 = |rig: &mut Rig| {
        rig.last_session().unwrap().banks[0].cue_infos[0].layers[0]
            .elements
            .iter()
            .find(|e| e.id == 0)
            .map(|e| e.start_time_samples)
    };
    assert_eq!(start_of_0(&mut rig), Some(40));
    rig.send(EngineMessage::Undo);
    assert_eq!(start_of_0(&mut rig), Some(0), "the whole drag is one step");
    rig.send(EngineMessage::Undo);
    assert!(
        rig.last_session().unwrap().banks[0].cue_infos[0]
            .layers
            .is_empty()
    );
}

#[test]
fn moves_of_different_elements_or_clips_are_steps_of_their_own() {
    let mut rig = Rig::new();
    rig.add_layer();
    rig.add_element(0, ElementType::Sequential, 0, 1000);
    rig.add_element(0, ElementType::Sequential, 2000, 1000);
    rig.frame();
    let mv = |element_id, start| EngineMessage::MoveElementInCue {
        bank_id: 0,
        cue_id: 0,
        element_id,
        new_layer_id: 0,
        new_start_time_samples: start,
        new_duration_samples: 1000,
    };
    // One element, then the other, within a second of each other.
    rig.send(mv(0, 10));
    rig.frame();
    rig.send(mv(1, 2010));
    rig.frame();
    // By element ID: a move puts the element last in its track's list.
    let starts = |rig: &mut Rig| -> Vec<u64> {
        let mut elements = rig.last_session().unwrap().banks[0].cue_infos[0].layers[0]
            .elements
            .clone();
        elements.sort_by_key(|e| e.id);
        elements.iter().map(|e| e.start_time_samples).collect()
    };
    rig.send(EngineMessage::Undo);
    assert_eq!(
        starts(&mut rig),
        [10, 2000],
        "only the second move is undone"
    );

    // The same for clips.
    for element_id in [0, 1] {
        let data = AudioData::new("a", "/a.wav", 48_000, vec![vec![0.0; 100]]).unwrap();
        rig.add_clip(element_id, Clip::new(Arc::new(data), 0));
    }
    rig.frame();
    let mut ids: Vec<(u64, u64)> = rig.last_session().unwrap().banks[0].cue_infos[0].layers[0]
        .elements
        .iter()
        .flat_map(|e| e.clips.iter().map(|c| (c.id, e.id)))
        .collect();
    ids.sort();
    for (clip_id, element_id) in ids {
        rig.send(EngineMessage::MoveClip {
            clip_id,
            new_element_offset_samples: 50,
            new_element_id: element_id,
        });
        rig.frame();
    }
    rig.send(EngineMessage::Undo);
    let mut clips: Vec<(u64, u64)> = rig.last_session().unwrap().banks[0].cue_infos[0].layers[0]
        .elements
        .iter()
        .flat_map(|e| e.clips.iter().map(|c| (c.id, c.element_offset_samples)))
        .collect();
    clips.sort();
    let offsets: Vec<u64> = clips.iter().map(|c| c.1).collect();
    assert_eq!(offsets, [50, 0], "only the second clip's move is undone");
}

#[test]
fn adding_or_removing_part_of_a_thing_is_a_step_of_its_own() {
    let mut rig = Rig::new();
    let define = |max: Option<f32>| EngineMessage::DefineParameter {
        name: "tension".into(),
        definition: max.map(|max| ParameterDef::new(0.0, 0.0, max)),
    };
    let max = |rig: &mut Rig| {
        rig.handle
            .session()
            .parameters
            .get("tension")
            .map(|d| d.max)
    };
    // Defined, its range dragged (one run), then the definition removed: all within a
    // second, three steps.
    rig.send(define(Some(1.0)));
    rig.frame();
    for top in [2.0, 3.0, 4.0] {
        rig.send(define(Some(top)));
        rig.frame();
    }
    rig.send(define(None));
    rig.frame();
    rig.send(EngineMessage::Undo);
    assert_eq!(max(&mut rig), Some(4.0), "the removal alone is undone");
    rig.send(EngineMessage::Undo);
    assert_eq!(max(&mut rig), Some(1.0), "then the drag, as one step");
    rig.send(EngineMessage::Undo);
    assert_eq!(max(&mut rig), None, "then the definition");
}

#[test]
fn the_state_set_on_a_group_stays_set_through_renames() {
    use opentone_runtime::{NamedState, StateGroup, StateVoice};
    let mut rig = Rig::new();
    let group = |name: &str, states: &[&str]| StateGroup {
        name: name.into(),
        voice: StateVoice::Music,
        states: states
            .iter()
            .map(|s| NamedState {
                name: s.to_string(),
                cue: None,
            })
            .collect(),
    };
    rig.send(EngineMessage::AddStateGroup {
        name: "mood".into(),
    });
    let set_group = |g| EngineMessage::SetStateGroup { index: 0, group: g };
    rig.send(set_group(group("mood", &["calm", "tense"])));
    rig.handle.set_state("mood", "tense");
    rig.frame();
    rig.send(set_group(group("area", &["calm", "tense"])));
    assert_eq!(
        rig.handle.state("area"),
        Some("tense"),
        "through the group's rename"
    );
    assert_eq!(
        rig.handle.state("mood"),
        None,
        "nothing left under the old name"
    );
    rig.send(set_group(group("area", &["calm", "danger"])));
    assert_eq!(
        rig.handle.state("area"),
        Some("danger"),
        "through the state's rename"
    );
    rig.send(set_group(group("area", &["calm"])));
    assert_eq!(rig.handle.state("area"), None, "the state taken out");
    rig.send(set_group(group("area", &["calm", "danger"])));
    rig.handle.set_state("area", "calm");
    rig.frame();
    rig.send(EngineMessage::DeleteStateGroup { index: 0 });
    assert!(rig.handle.states().is_empty(), "the group deleted");
}

#[test]
fn banks_added_together_keep_the_rules_and_links_between_them() {
    use opentone_runtime::{Bank, Cue, CueRule, Element, Layer};
    let mut rig = Rig::new();
    // Two banks of another session, IDs 0 and 1: a rule (through a bridge) from the first's
    // cue to the second's, and an element in each sharing link 7.
    let bank = |id: u64, link_to: Option<(u64, u64)>| {
        let mut bank = Bank::new(id, format!("b{id}"), LoadPriority::Essential);
        let mut cue = Cue::new(0, "c".into(), SR);
        if let Some(to) = link_to {
            cue.rules.push(CueRule {
                to,
                leave: None,
                enter: None,
                bridge: Some(to),
            });
        }
        let mut layer = Layer::new(0, "l".into());
        let mut element = Element::new(0, 0, ElementType::Sequential, "e".into(), 0, 100);
        element.link = Some(7);
        layer.add_element(element);
        cue.layers.push(layer);
        bank.add_cue(cue);
        bank
    };
    rig.send(EngineMessage::AddBanks(vec![
        bank(0, Some((1, 0))),
        bank(1, None),
    ]));
    let session = rig.handle.session().clone();
    let mut ids: Vec<u64> = session.banks.keys().copied().collect();
    ids.sort();
    let (first, second) = (ids[ids.len() - 2], ids[ids.len() - 1]);
    let rule = &session.get_bank(first).unwrap().get_cue(0).unwrap().rules[0];
    assert_eq!((rule.to, rule.bridge), ((second, 0), Some((second, 0))));
    let link =
        |bank: u64| session.get_bank(bank).unwrap().get_cue(0).unwrap().layers[0].elements[0].link;
    assert!(link(first).is_some());
    assert_eq!(link(first), link(second), "still linked to each other");
    assert_ne!(link(first), Some(7), "under a link ID of this session's");
}

#[test]
fn banks_added_together_with_the_same_id_are_all_kept() {
    use opentone_runtime::{Bank, Cue, CueRule};
    let mut rig = Rig::new();
    // Banks from two other projects, both ID 0, each with a rule to its own cue.
    let bank = |name: &str| {
        let mut bank = Bank::new(0, name.into(), LoadPriority::Essential);
        let mut cue = Cue::new(0, "c".into(), SR);
        cue.rules.push(CueRule {
            to: (0, 0),
            leave: None,
            enter: None,
            bridge: None,
        });
        bank.add_cue(cue);
        bank
    };
    let before = rig.handle.session().banks.len();
    rig.send(EngineMessage::AddBanks(vec![bank("a"), bank("b")]));
    let session = rig.handle.session();
    assert_eq!(session.banks.len(), before + 2, "both added");
    for name in ["a", "b"] {
        let added = session.banks.values().find(|b| b.name == name).unwrap();
        let rule = &added.get_cue(0).unwrap().rules[0];
        assert_eq!(rule.to, (added.id, 0), "{name}'s rule to its own cue");
    }
}

#[test]
fn names_a_game_looks_things_up_by_are_never_shared() {
    use opentone_runtime::{NamedState, StateGroup, StateVoice};
    let mut rig = Rig::new();
    let bank_names = |rig: &Rig| -> Vec<String> {
        let mut banks: Vec<_> = rig.handle.session().banks.values().cloned().collect();
        banks.sort_by_key(|b| b.id);
        banks.iter().map(|b| b.name.clone()).collect()
    };
    let first = bank_names(&rig)[0].clone();
    rig.send(EngineMessage::CreateBank {
        name: first.clone(),
        load_priority: LoadPriority::Essential,
    });
    rig.send(EngineMessage::CreateBank {
        name: "Other".into(),
        load_priority: LoadPriority::Essential,
    });
    rig.send(EngineMessage::RenameBank {
        bank_id: 2,
        new_name: first.clone(),
    });
    assert_eq!(
        bank_names(&rig),
        [first.clone(), format!("{first} 2"), format!("{first} 3")]
    );

    // Cues within a bank: renamed onto another's name, and copies of copies.
    let cue_names = |rig: &Rig| -> Vec<String> {
        let mut cues: Vec<_> = rig
            .handle
            .session()
            .get_bank(0)
            .unwrap()
            .cues
            .values()
            .cloned()
            .collect();
        cues.sort_by_key(|c| c.id);
        cues.iter().map(|c| c.name.clone()).collect()
    };
    rig.send(EngineMessage::RenameCue {
        bank_id: 0,
        cue_id: 0,
        new_name: "Intro".into(),
    });
    rig.send(EngineMessage::DuplicateCue {
        bank_id: 0,
        cue_id: 0,
    });
    rig.send(EngineMessage::DuplicateCue {
        bank_id: 0,
        cue_id: 0,
    });
    rig.send(EngineMessage::RenameCue {
        bank_id: 0,
        cue_id: 2,
        new_name: "Intro".into(),
    });
    assert_eq!(cue_names(&rig), ["Intro", "Intro Copy", "Intro 2"]);

    // State groups, and the states of one.
    rig.send(EngineMessage::AddStateGroup {
        name: "mood".into(),
    });
    rig.send(EngineMessage::AddStateGroup {
        name: "mood".into(),
    });
    let state = |name: &str| NamedState {
        name: name.into(),
        cue: None,
    };
    rig.send(EngineMessage::SetStateGroup {
        index: 1,
        group: StateGroup {
            name: "mood".into(),
            voice: StateVoice::Music,
            states: vec![state("calm"), state("calm")],
        },
    });
    let groups = rig.handle.session().state_groups.clone();
    assert_eq!(
        (groups[0].name.as_str(), groups[1].name.as_str()),
        ("mood", "mood 2")
    );
    let states: Vec<&str> = groups[1].states.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(states, ["calm", "calm 2"]);
}

#[test]
fn undo_keeps_playing_and_restores_deleted_audio() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, SR as u64);
    rig.add_clip(0, dc_clip(1, SR as usize, 0.5));
    rig.send(EngineMessage::Play);
    assert_eq!(left(&rig.block())[100], 0.5);
    rig.send(EngineMessage::DeleteElementInCue {
        bank_id: 0,
        cue_id: 0,
        element_id: 0,
    });
    assert_eq!(peak(&rig.block()), 0.0);
    rig.send(EngineMessage::Undo);
    let out = rig.block();
    assert_eq!(left(&out)[100], 0.5, "the clip and its audio are back");
    assert_eq!(
        rig.last_playhead(),
        Some(3 * BLOCK as u64),
        "playback went on"
    );
}

#[test]
fn undoing_the_creation_of_the_active_cue_moves_to_the_previous_one() {
    let mut rig = Rig::new();
    rig.send(EngineMessage::CreateCue {
        bank_id: 0,
        name: "second".into(),
    });
    rig.frame();
    rig.send(EngineMessage::SelectCue {
        bank_id: 0,
        cue_id: 1,
    });
    rig.frame();
    rig.send(EngineMessage::Undo);
    let session = rig.last_session().unwrap();
    assert_eq!(session.banks[0].cue_infos.len(), 1);
    assert_eq!(session.active_cue, Some((0, 0)));
}

#[test]
fn a_new_project_clears_the_undo_history() {
    let mut rig = Rig::new();
    rig.add_layer();
    rig.frame();
    rig.send(EngineMessage::NewProject {
        name: "New".into(),
        sample_rate: None,
    });
    assert!(!rig.handle.can_undo());
    rig.send(EngineMessage::Undo);
    assert_eq!(rig.last_session().unwrap().name, "New");
}

#[test]
fn the_session_is_modified_until_saved_or_undone_back_to_the_save() {
    let mut rig = Rig::new();
    // Reads the handle without polling, which would end the open undo step.
    let modified = |rig: &mut Rig| rig.handle.is_modified();
    assert!(!modified(&mut rig), "a fresh session");
    rig.add_layer();
    rig.frame();
    assert!(modified(&mut rig));
    assert!(
        rig.last_session().unwrap().modified,
        "SessionInfo says so too"
    );
    rig.send(EngineMessage::Undo);
    assert!(!modified(&mut rig), "undone back to the start");
    rig.send(EngineMessage::Redo);
    assert!(modified(&mut rig));

    // Saved between two edits of one undo step: the second edit still changes what was
    // saved, and undoing the step goes back past the save.
    rig.add_element(0, ElementType::Sequential, 0, 1000);
    rig.send(EngineMessage::SaveProject {
        path: "/tmp/song.rgxproj".into(),
    });
    assert!(!modified(&mut rig), "saved");
    rig.add_element(0, ElementType::Sequential, 2000, 1000);
    assert!(modified(&mut rig));
    rig.frame();
    rig.send(EngineMessage::Undo);
    assert_eq!(rig.element_count(), 0, "one step");
    assert!(modified(&mut rig), "undone past the save");

    // Undo and redo across a save land on it again.
    rig.send(EngineMessage::Redo);
    rig.send(EngineMessage::SaveProject {
        path: "/tmp/song.rgxproj".into(),
    });
    rig.send(EngineMessage::Undo);
    assert!(modified(&mut rig));
    rig.send(EngineMessage::Redo);
    assert!(!modified(&mut rig), "redone back to the save");
    assert!(!rig.last_session().unwrap().modified);

    // Selecting a cue or (un)loading a bank is not an edit.
    rig.send(EngineMessage::SelectCue {
        bank_id: 0,
        cue_id: 0,
    });
    assert!(!modified(&mut rig));
    rig.add_layer();
    rig.send(EngineMessage::NewProject {
        name: "New".into(),
        sample_rate: None,
    });
    assert!(!modified(&mut rig), "a new project starts unmodified");
}

#[test]
fn layers_and_elements_are_renamed_reordered_and_deleted() {
    let mut rig = Rig::new();
    for _ in 0..3 {
        rig.add_layer();
    }
    rig.add_element(1, ElementType::Sequential, 0, 1000);
    rig.frame();
    let layers = |rig: &mut Rig| -> Vec<(u64, String, usize)> {
        rig.last_session().unwrap().banks[0].cue_infos[0]
            .layers
            .iter()
            .map(|l| (l.id, l.name.clone(), l.elements.len()))
            .collect()
    };
    let edit = |rig: &mut Rig, m| {
        rig.send(m);
        rig.frame();
    };
    edit(
        &mut rig,
        EngineMessage::RenameLayer {
            bank_id: 0,
            cue_id: 0,
            layer_id: 1,
            new_name: "Drums".into(),
        },
    );
    edit(
        &mut rig,
        EngineMessage::RenameElementInCue {
            bank_id: 0,
            cue_id: 0,
            element_id: 0,
            new_name: "Groove".into(),
        },
    );
    assert_eq!(
        rig.last_session().unwrap().banks[0].cue_infos[0].layers[1].elements[0].name,
        "Groove"
    );
    // To the top, then past the end (clamped).
    edit(
        &mut rig,
        EngineMessage::MoveLayer {
            bank_id: 0,
            cue_id: 0,
            layer_id: 1,
            new_index: 0,
        },
    );
    let ids = |rig: &mut Rig| layers(rig).iter().map(|l| l.0).collect::<Vec<_>>();
    assert_eq!(ids(&mut rig), [1, 0, 2]);
    edit(
        &mut rig,
        EngineMessage::MoveLayer {
            bank_id: 0,
            cue_id: 0,
            layer_id: 0,
            new_index: 99,
        },
    );
    assert_eq!(ids(&mut rig), [1, 2, 0]);

    edit(
        &mut rig,
        EngineMessage::DeleteLayer {
            bank_id: 0,
            cue_id: 0,
            layer_id: 1,
        },
    );
    assert_eq!(ids(&mut rig), [2, 0], "the layer and its element are gone");
    rig.send(EngineMessage::Undo);
    assert_eq!(
        layers(&mut rig)[0],
        (1, "Drums".into(), 1),
        "undo brings it back in place, element included"
    );
}

#[test]
fn a_dropped_asset_undoes_in_one_step() {
    // The editor's asset drop: a layer, then (next frame) an element, then (when the file
    // has loaded) the clip.
    let path = temp_wav("drop.wav", SR, 100);
    let mut rig = Rig::new();
    rig.add_layer();
    rig.frame();
    rig.handle.continue_undo_step();
    rig.add_element(0, ElementType::Sequential, 0, 1000);
    rig.frame();
    rig.handle.continue_undo_step();
    rig.handle.load_clip(0, 0, 0, &path, 0);
    let loaded = wait_until(&mut rig, |events| {
        events.iter().any(|e| {
            matches!(e, UIEvent::SessionUpdated(s)
            if s.banks[0].cue_infos[0].layers.first()
                .and_then(|l| l.elements.first())
                .is_some_and(|el| el.clips.len() == 1))
        })
    });
    assert!(loaded);
    rig.send(EngineMessage::Undo);
    assert!(
        rig.last_session().unwrap().banks[0].cue_infos[0]
            .layers
            .is_empty()
    );
    assert!(!rig.handle.can_undo());
}

// ---------- Bank loading ----------

/// A second bank (id 1) with one cue holding one clip loaded from `path`.
fn rig_with_file_bank(path: &str) -> Rig {
    let mut rig = Rig::new();
    rig.send(EngineMessage::CreateBank {
        name: "Files".into(),
        load_priority: LoadPriority::OnDemand,
    });
    rig.send(EngineMessage::CreateCue {
        bank_id: 1,
        name: "cue".into(),
    });
    rig.send(EngineMessage::AddLayerToCue {
        bank_id: 1,
        cue_id: 0,
    });
    rig.send(EngineMessage::AddElementToCue {
        bank_id: 1,
        cue_id: 0,
        layer_id: 0,
        element_type: ElementType::Sequential,
        name: "e".into(),
        start_time_samples: 0,
        duration_samples: SR as u64,
    });
    let clip = rig.handle.loader().clip(path, 0).unwrap();
    rig.send(EngineMessage::AddClip {
        bank_id: 1,
        cue_id: 0,
        element_id: 0,
        clip,
    });
    rig.frame();
    rig
}

fn bank_info(rig: &mut Rig, bank_id: u64) -> opentone_runtime::BankInfo {
    rig.last_session()
        .unwrap()
        .banks
        .into_iter()
        .find(|b| b.id == bank_id)
        .unwrap()
}

#[test]
fn unloading_a_bank_frees_its_audio_and_loading_reads_it_back() {
    let path = temp_wav("bank.wav", SR, 4800);
    let mut rig = rig_with_file_bank(&path);
    let loader = rig.handle.loader();
    let bank = bank_info(&mut rig, 1);
    assert!(bank.is_loaded);
    assert_eq!(bank.memory_usage, 4800 * 4, "mono f32 samples");
    assert!(loader.loaded(&path).is_some());

    rig.send(EngineMessage::UnloadBank(1));
    rig.frame();
    assert!(
        rig.events
            .iter()
            .any(|e| matches!(e, UIEvent::BankUnloaded(1)))
    );
    let bank = bank_info(&mut rig, 1);
    assert!(!bank.is_loaded);
    assert_eq!(bank.memory_usage, 0);
    assert!(
        loader.loaded(&path).is_none(),
        "nothing holds the audio any more, undo history included"
    );
    let clip = &bank.cue_infos[0].layers[0].elements[0].clips[0];
    assert!(!clip.is_loaded);
    assert_eq!(
        clip.length_samples, 4800,
        "the clip keeps its place and length"
    );

    rig.send(EngineMessage::LoadBank(1));
    assert!(wait_until(&mut rig, |events| events
        .iter()
        .any(|e| matches!(e, UIEvent::BankLoaded(1)))));
    assert_eq!(bank_info(&mut rig, 1).memory_usage, 4800 * 4);
    // Let the audio thread catch up with the edits so far (it has not run yet).
    rig.block();
    rig.send(EngineMessage::SelectCue {
        bank_id: 1,
        cue_id: 0,
    });
    rig.send(EngineMessage::Play);
    assert!((left(&rig.block())[100] - 0.5).abs() < 1e-3);
}

#[test]
fn selecting_a_cue_loads_its_bank_and_the_active_bank_stays_loaded() {
    let path = temp_wav("select.wav", SR, 4800);
    let mut rig = rig_with_file_bank(&path);
    rig.send(EngineMessage::UnloadBank(1));
    assert!(!bank_info(&mut rig, 1).is_loaded);
    rig.send(EngineMessage::SelectCue {
        bank_id: 1,
        cue_id: 0,
    });
    assert!(wait_until(&mut rig, |events| events
        .iter()
        .any(|e| matches!(e, UIEvent::BankLoaded(1)))));
    // Let the audio thread take the edits: more graphs than may be in flight at once were
    // sent while it was not running.
    rig.block();
    rig.send(EngineMessage::Play);
    assert!((left(&rig.block())[100] - 0.5).abs() < 1e-3);

    rig.send(EngineMessage::UnloadBank(1));
    assert!(
        bank_info(&mut rig, 1).is_loaded,
        "the bank of the active cue cannot be unloaded"
    );
    assert!((left(&rig.block())[100] - 0.5).abs() < 1e-3);
}

#[test]
fn a_clip_added_to_an_unloaded_bank_gets_its_audio_when_the_bank_loads() {
    let path = temp_wav("late.wav", SR, 4800);
    let mut rig = rig_with_file_bank(&path);
    rig.send(EngineMessage::UnloadBank(1));
    let clip = rig.handle.loader().clip(&path, 0).unwrap();
    rig.send(EngineMessage::AddClip {
        bank_id: 1,
        cue_id: 0,
        element_id: 0,
        clip,
    });
    let bank = bank_info(&mut rig, 1);
    assert_eq!(bank.memory_usage, 0, "an unloaded bank holds no audio");
    assert_eq!(bank.cue_infos[0].layers[0].elements[0].clips.len(), 2);
    rig.send(EngineMessage::LoadBank(1));
    assert!(wait_until(&mut rig, |events| events
        .iter()
        .any(|e| matches!(e, UIEvent::BankLoaded(1)))));
    let bank = bank_info(&mut rig, 1);
    assert!(
        bank.cue_infos[0].layers[0].elements[0]
            .clips
            .iter()
            .all(|c| c.is_loaded)
    );
    assert_eq!(bank.memory_usage, 4800 * 4, "both clips share one copy");
}

// ---------- Auditioning ----------

/// Render blocks until sound appears (a preview loads in the background first); returns
/// that block.
fn first_sound(rig: &mut Rig) -> Vec<f32> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let out = rig.block();
        if peak(&out) > 0.0 {
            return out;
        }
        assert!(Instant::now() < deadline, "the preview never sounded");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn a_preview_plays_with_the_transport_stopped_and_ends_by_itself() {
    let path = temp_wav("preview.wav", SR, 700);
    let mut rig = Rig::new();
    rig.handle.preview(&path);
    assert_eq!(rig.handle.previewing(), Some(path.as_str()));
    let out = first_sound(&mut rig);
    // Mono at unity on both channels, from the block where it arrived.
    assert!(out.iter().all(|&s| (s - 0.5).abs() < 1e-3));
    let out = rig.block();
    let frames_left = 700 - BLOCK;
    assert!((left(&out)[frames_left - 1] - 0.5).abs() < 1e-3);
    assert_eq!(left(&out)[frames_left], 0.0, "it stops at its end");
    rig.block();
    assert_eq!(rig.handle.previewing(), None);
    assert_eq!(
        rig.last_playhead().unwrap_or(0),
        0,
        "the transport never moved"
    );
}

#[test]
fn a_new_preview_replaces_the_old_and_stop_silences_it() {
    let long = temp_wav("long.wav", SR, 20 * BLOCK);
    let short = temp_wav("short.wav", SR, BLOCK + 100);
    let mut rig = Rig::new();
    rig.handle.preview(&long);
    first_sound(&mut rig);
    rig.handle.preview(&short);
    // The long one keeps playing until the short one has loaded, then gives way to it.
    let out = first_sound(&mut rig);
    assert!(peak(&out) > 0.0);
    let deadline = Instant::now() + Duration::from_secs(10);
    while rig.handle.previewing() == Some(short.as_str()) {
        assert!(Instant::now() < deadline);
        rig.block();
    }
    assert_eq!(rig.handle.previewing(), None);
    assert_eq!(peak(&rig.block()), 0.0, "the long one did not come back");

    rig.handle.preview(&long);
    first_sound(&mut rig);
    rig.handle.stop_preview();
    assert_eq!(rig.handle.previewing(), None);
    assert_eq!(peak(&rig.block()), 0.0);
}

#[test]
fn auditioning_again_and_again_never_jams() {
    // Every preview sound comes back from the audio thread; if one were not counted back,
    // the eighth would wait forever.
    let path = temp_wav("again.wav", SR, BLOCK / 2);
    let mut rig = Rig::new();
    for round in 0..12 {
        rig.handle.preview(&path);
        let out = first_sound(&mut rig);
        assert!((left(&out)[0] - 0.5).abs() < 1e-3, "round {round}");
        rig.block();
        assert_eq!(rig.handle.previewing(), None, "round {round}");
    }
}

#[test]
fn a_missing_file_is_reported_and_not_auditioned() {
    let mut rig = Rig::new();
    rig.handle.preview("/definitely/missing.wav");
    let failed = wait_until(&mut rig, |events| {
        events
            .iter()
            .any(|e| matches!(e, UIEvent::ClipLoadFailed { .. }))
    });
    assert!(failed);
    assert_eq!(rig.handle.previewing(), None);
}

// ---------- What behaviors choose, as reported to the editor ----------

impl Rig {
    /// (pass, clip bits) of element `id` of cue 0/0, after the handle took in the reports.
    fn activity(&mut self, id: u64) -> (u32, u64) {
        self.events.extend(self.handle.poll_events());
        let a = self.handle.element_activity(0, 0, id);
        (a.pass, a.clips)
    }
}

#[test]
fn each_pass_reports_the_clip_it_plays() {
    // Round Robin of three clips (levels 0.1, 0.2, 0.3) looping on itself.
    let mut rig = Rig::new().with_element(ElementType::RoundRobin, 0, 1000);
    for level in [0.1, 0.2, 0.3] {
        rig.add_clip(0, dc_clip(1, 1000, level));
    }
    rig.set_loop(0, 1000);
    assert_eq!(rig.activity(0), (0, 0), "nothing before it plays");
    rig.send(EngineMessage::Play);
    let mut seen = Vec::new();
    for _ in 0..4 {
        let out = left(&rig.render(1000));
        seen.push((rig.activity(0), out[500]));
    }
    // The report matches what is heard: clip k plays at level 0.1 * (k + 1).
    assert_eq!(
        seen,
        [
            ((1, 0b001), 0.1),
            ((2, 0b010), 0.2),
            ((3, 0b100), 0.3),
            ((4, 0b001), 0.1)
        ]
    );

    rig.send(EngineMessage::Pause);
    rig.block();
    assert_eq!(rig.activity(0), (4, 0b001), "kept while paused");
    rig.send(EngineMessage::Stop);
    rig.block();
    assert_eq!(rig.activity(0), (0, 0), "cleared by stop");
}

#[test]
fn leaving_an_element_keeps_its_pass_but_not_its_clip() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, 1000);
    rig.add_clip(0, dc_clip(1, 1000, 0.5));
    rig.send(EngineMessage::Play);
    rig.render(500);
    assert_eq!(rig.activity(0), (1, 1));
    // Choices are made per block, at its start: the block after leaving sees it.
    rig.render(1000);
    rig.block();
    assert_eq!(rig.activity(0), (1, 0));
}

#[test]
fn conditional_and_crossfade_report_every_clip_they_mix() {
    let mut rig = Rig::new().with_element(ElementType::Conditional, 0, 1000);
    rig.add_element(0, ElementType::Crossfade, 2000, 3000);
    for element in [0, 1] {
        for level in [0.1, 0.2, 0.3] {
            rig.add_clip(element, dc_clip(1, 4000, level));
        }
    }
    rig.send(EngineMessage::SetElementBehaviorParams {
        bank_id: 0,
        cue_id: 0,
        element_id: 0,
        params: Some(serde_json::json!({
            "strategy": "AllPass",
            "rules": [
                {"target_clip": 0, "predicate": {"kind": "Always"}},
                {"target_clip": 2, "predicate": {"kind": "Always"}}
            ]
        })),
    });
    // Ten edits are more graphs than may be in flight: let the engine take them first.
    rig.render(0);
    rig.send(EngineMessage::Play);
    rig.render(500);
    assert_eq!(rig.activity(0), (1, 0b101), "both rules' clips");
    // A three-clip crossfade from 2000 to 5000; each block is judged at its first frame.
    // A sixth of the way in (2500), clips 0 and 1 share the output...
    rig.render(2000);
    rig.render(10);
    assert_eq!(rig.activity(1).1, 0b011);
    // ...and a third of the way in (3000), clip 1 has it alone.
    rig.render(490);
    rig.render(10);
    assert_eq!(rig.activity(1).1, 0b010);
}

#[test]
fn next_pass_moves_to_the_next_choice_at_once_even_when_stopped() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, 1000);
    for level in [0.1, 0.2] {
        rig.add_clip(0, dc_clip(1, 1000, level));
    }
    // Seeking into the element shows its current choice: the first pass, first clip.
    rig.send(EngineMessage::Seek(500));
    rig.block();
    assert_eq!(rig.activity(0), (1, 0b01));
    rig.send(EngineMessage::NextPass);
    rig.block();
    assert_eq!(rig.activity(0), (2, 0b10), "the next choice, while stopped");
    rig.send(EngineMessage::NextPass);
    rig.block();
    assert_eq!(rig.activity(0), (3, 0b10), "Sequential holds its last clip");
    rig.send(EngineMessage::Play);
    let out = left(&rig.block());
    assert!((out[0] - 0.2).abs() < 1e-6, "and that is what plays");
    assert_eq!(rig.activity(0), (3, 0b10));
}

#[test]
fn activity_belongs_to_its_cue_and_goes_with_its_element() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, 1000);
    rig.add_clip(0, dc_clip(1, 1000, 0.5));
    rig.send(EngineMessage::Play);
    rig.block();
    assert_eq!(rig.activity(0), (1, 1));
    // Another cue has an element 0 too; it is not this one.
    rig.send(EngineMessage::CreateCue {
        bank_id: 0,
        name: "other".into(),
    });
    rig.send(EngineMessage::SelectCue {
        bank_id: 0,
        cue_id: 1,
    });
    rig.block();
    assert_eq!(
        rig.activity(0),
        (0, 0),
        "switching cue clears the old one's"
    );
    assert_eq!(rig.handle.element_activity(0, 1, 0), Default::default());

    rig.send(EngineMessage::SelectCue {
        bank_id: 0,
        cue_id: 0,
    });
    rig.send(EngineMessage::Play);
    rig.block();
    assert_eq!(rig.activity(0), (1, 1));
    rig.send(EngineMessage::DeleteElementInCue {
        bank_id: 0,
        cue_id: 0,
        element_id: 0,
    });
    assert_eq!(rig.activity(0), (0, 0), "a deleted element has none");
}

// ---------- Missing audio ----------

#[test]
fn a_missing_file_keeps_its_clip_and_relinking_brings_the_audio() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, SR as u64);
    let mut session = rig.handle.session().clone();
    let element = &mut session
        .get_bank_mut(0)
        .unwrap()
        .get_cue_mut(0)
        .unwrap()
        .layers[0]
        .elements[0];
    element.add_clip(Clip::missing("/gone/cello.wav", "cello.wav", 100, 4800));
    rig.handle.replace_session(session, Some((0, 0)));
    let missing = |events: &[UIEvent]| {
        events.iter().rev().find_map(|e| match e {
            UIEvent::SessionUpdated(s) => Some(s.missing_files.clone()),
            _ => None,
        })
    };
    assert!(wait_until(&mut rig, |events| {
        missing(events) == Some(vec!["/gone/cello.wav".to_string()])
    }));
    let clip =
        rig.last_session().unwrap().banks[0].cue_infos[0].layers[0].elements[0].clips[0].clone();
    assert_eq!(
        (
            clip.element_offset_samples,
            clip.length_samples,
            clip.is_loaded
        ),
        (100, 4800, false),
        "kept in place, silent"
    );

    let found = temp_wav("found.wav", SR, 2400);
    rig.send(EngineMessage::RelinkAudio {
        from: "/gone/cello.wav".into(),
        to: found.clone(),
    });
    assert!(wait_until(&mut rig, |events| {
        events.iter().rev().find_map(|e| match e {
            UIEvent::SessionUpdated(s) => Some(
                s.banks[0].cue_infos[0].layers[0].elements[0].clips[0].is_loaded
                    && s.missing_files.is_empty(),
            ),
            _ => None,
        }) == Some(true)
    }));
    let clip =
        rig.last_session().unwrap().banks[0].cue_infos[0].layers[0].elements[0].clips[0].clone();
    assert_eq!(clip.asset_id, found);
    assert_eq!(clip.name, "found.wav");
    assert_eq!(
        (clip.element_offset_samples, clip.length_samples),
        (100, 2400)
    );
    rig.send(EngineMessage::Play);
    let out = left(&rig.block());
    assert_eq!(out[99], 0.0);
    assert!(
        (out[110] - 0.5).abs() < 1e-3,
        "the found audio plays where the clip was"
    );

    // Undo puts the old path back, which is missing again.
    rig.send(EngineMessage::Undo);
    rig.events.clear();
    assert!(wait_until(&mut rig, |events| {
        missing(events) == Some(vec!["/gone/cello.wav".to_string()])
    }));
}

#[test]
fn relinking_several_files_at_once_leaves_no_stale_reports() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, SR as u64);
    let mut session = rig.handle.session().clone();
    let element = &mut session
        .get_bank_mut(0)
        .unwrap()
        .get_cue_mut(0)
        .unwrap()
        .layers[0]
        .elements[0];
    for (i, name) in ["x.wav", "y.wav"].iter().enumerate() {
        let mut clip = Clip::missing(format!("/gone/{name}"), *name, 0, 100);
        clip.id = i as u64;
        element.add_clip(clip);
    }
    rig.handle.replace_session(session, Some((0, 0)));
    assert!(wait_until(&mut rig, |events| {
        events.iter().rev().find_map(|e| match e {
            UIEvent::SessionUpdated(s) => Some(s.missing_files.len()),
            _ => None,
        }) == Some(2)
    }));
    rig.events.clear();
    // Relinking the first asks for the bank's audio again, the second's old path included.
    for name in ["x.wav", "y.wav"] {
        rig.send(EngineMessage::RelinkAudio {
            from: format!("/gone/{name}"),
            to: temp_wav(name, SR, 100),
        });
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        rig.events.extend(rig.handle.poll_events());
        if rig.handle.loads_in_progress() == 0 {
            break;
        }
        assert!(Instant::now() < deadline, "the loads never finished");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(rig.last_session().unwrap().missing_files.is_empty());
    let stale = rig
        .events
        .iter()
        .any(|e| matches!(e, UIEvent::ClipLoadFailed { path, .. } if path.starts_with("/gone")));
    assert!(!stale, "no failure reported for a path no clip uses");
}

// ---------- Master volume and transport fade ----------

/// A rig playing a constant 0.5 on cue 0 for two seconds, with the transport fade set to
/// `fade_ms`.
fn dc_rig(fade_ms: u32) -> Rig {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, 2 * SR as u64);
    rig.add_clip(0, dc_clip(1, 2 * SR as usize, 0.5));
    rig.send(EngineMessage::SetFadeTime { ms: fade_ms });
    rig
}

/// Largest difference between neighbouring frames of the left channel.
fn largest_step(buf: &[f32]) -> f32 {
    left(buf)
        .windows(2)
        .fold(0.0, |a, w| a.max((w[1] - w[0]).abs()))
}

#[test]
fn master_volume_scales_the_output_and_glides_there() {
    let mut rig = dc_rig(0);
    rig.send(EngineMessage::Play);
    let out = rig.block();
    assert!((out[0] - 0.5).abs() < 1e-6);
    rig.send(EngineMessage::SetMasterVolume { volume: 0.5 });
    let out = rig.render(SR as usize / 10);
    assert!(largest_step(&out) < 0.01, "glides: {}", largest_step(&out));
    let settled = *left(&out).last().unwrap();
    assert!((settled - 0.25).abs() < 1e-4, "{settled}");
    assert_eq!(
        rig.last_session().unwrap().global_settings.master_volume,
        0.5
    );
    // It is an edit: undo brings the old level back.
    rig.send(EngineMessage::Undo);
    let out = rig.render(SR as usize / 10);
    assert!((*left(&out).last().unwrap() - 0.5).abs() < 1e-4);
    assert_eq!(
        rig.last_session().unwrap().global_settings.master_volume,
        1.0
    );
}

/// An infinite volume is refused: the old one stays, and the output stays a number (gliding
/// to infinity and back would leave it not a number for good).
#[test]
fn infinite_volumes_are_refused() {
    let mut rig = dc_rig(0);
    rig.send(EngineMessage::Play);
    rig.block();
    rig.send(EngineMessage::SetMasterVolume {
        volume: f32::INFINITY,
    });
    rig.set_layer_mix(0, f32::INFINITY, 0.0, false, false);
    let out = rig.render(SR as usize / 10);
    assert!(out.iter().all(|s| s.is_finite()));
    let session = rig.last_session().unwrap();
    assert_eq!(session.global_settings.master_volume, 1.0);
    let bank = rig.handle.session().get_bank(0).unwrap();
    assert_eq!(bank.get_cue(0).unwrap().layers[0].volume, 1.0);
    assert!((*left(&out).last().unwrap() - 0.5).abs() < 1e-4);
}

/// Cue 0 playing a constant 0.5, cue 1 (for a bed) 0.25, and cue 2 silence, ten seconds
/// each, with the transport fade set to `fade_ms`.
fn level_cues_rig(fade_ms: u32) -> Rig {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, 10 * SR as u64);
    rig.add_clip(0, dc_clip(1, 10 * SR as usize, 0.5));
    for (cue_id, level) in [(1, 0.25), (2, 0.0)] {
        rig.send(EngineMessage::CreateCue {
            bank_id: 0,
            name: format!("Cue {cue_id}"),
        });
        rig.send(EngineMessage::AddLayerToCue { bank_id: 0, cue_id });
        rig.send(EngineMessage::AddElementToCue {
            bank_id: 0,
            cue_id,
            layer_id: 0,
            element_type: ElementType::Sequential,
            name: "e".into(),
            start_time_samples: 0,
            duration_samples: 10 * SR as u64,
        });
        rig.send(EngineMessage::AddClip {
            bank_id: 0,
            cue_id,
            element_id: 0,
            clip: dc_clip(1, 10 * SR as usize, level),
        });
    }
    rig.send(EngineMessage::SetFadeTime { ms: fade_ms });
    rig.block();
    rig
}

#[test]
fn resuming_fades_in_the_music_and_leaves_a_bed_playing_alone() {
    let fade_frames = SR as usize / 100; // 10 ms
    let mut rig = level_cues_rig(10);
    rig.send(EngineMessage::Play);
    rig.render(SR as usize / 10);
    rig.send(EngineMessage::Pause);
    rig.render(SR as usize / 10);
    // A bed set off while the music is paused.
    rig.handle.play_alongside(0, 1);
    let before = *left(&rig.render(SR as usize / 20)).last().unwrap();
    assert!((before - 0.25).abs() < 1e-6, "the bed alone: {before}");
    rig.send(EngineMessage::Play);
    let out = rig.render(2 * fade_frames);
    let first = left(&out)[0];
    assert!(
        (first - before).abs() < 0.01,
        "the bed goes on: {before} then {first}"
    );
    assert!(
        largest_step(&out) < 0.01,
        "no click: {}",
        largest_step(&out)
    );
    let last = *left(&out).last().unwrap();
    assert!(
        (last - 0.75).abs() < 1e-6,
        "the music faded in over the bed: {last}"
    );
}

#[test]
fn a_bed_coming_back_after_its_music_was_deleted_glides_on_through_a_change_of_cue() {
    let mut rig = level_cues_rig(100);
    rig.send(EngineMessage::Play);
    rig.handle.play_alongside(0, 1);
    rig.render(SR as usize / 5);
    // The music's cue deleted: everything fades out over 100 ms, then the bed comes back up.
    rig.send(EngineMessage::DeleteCue {
        bank_id: 0,
        cue_id: 0,
    });
    let out = play_frames(&mut rig, SR as usize * 16 / 100);
    let before = *out.last().unwrap();
    assert!(
        before > 0.0 && before < 0.2,
        "the bed coming back: {before}"
    );
    // A new (silent) cue for the music while it does: the bed glides on.
    rig.handle.transition_to(0, 2);
    let out = play_frames(&mut rig, SR as usize / 50);
    assert!(
        (out[0] - before).abs() < 0.01,
        "no jump: {before} then {}",
        out[0]
    );
    let step = out
        .windows(2)
        .fold(0.0f32, |a, w| a.max((w[1] - w[0]).abs()));
    assert!(step < 0.01, "no click: {step}");
}

#[test]
fn stop_fades_out_over_the_fade_time_then_rewinds() {
    let fade_frames = SR as usize / 100; // 10 ms
    let mut rig = dc_rig(10);
    rig.send(EngineMessage::Play);
    rig.render(SR as usize / 10);
    rig.send(EngineMessage::Stop);
    assert!(
        !rig.handle.is_playing(),
        "the handle reports the stop at once"
    );
    let out = left(&rig.render(2 * fade_frames));
    assert!(out[0] > 0.49, "starts from full level: {}", out[0]);
    assert!(
        out[fade_frames / 2] > 0.2 && out[fade_frames / 2] < 0.3,
        "halfway: {}",
        out[fade_frames / 2]
    );
    assert!(out[fade_frames..].iter().all(|&s| s == 0.0), "silent after");
    let step = out
        .windows(2)
        .fold(0.0f32, |a, w| a.max((w[1] - w[0]).abs()));
    assert!(step < 0.5 / fade_frames as f32 * 1.01, "no jump: {step}");
    assert_eq!(rig.last_playhead(), Some(0), "rewound once faded");
}

#[test]
fn without_a_fade_stop_cuts_at_once() {
    let mut rig = dc_rig(0);
    rig.send(EngineMessage::Play);
    rig.block();
    rig.send(EngineMessage::Stop);
    assert_eq!(peak(&rig.block()), 0.0);
}

#[test]
fn resuming_partway_fades_in_but_starting_from_the_top_does_not() {
    let fade_frames = SR as usize / 100;
    let mut rig = dc_rig(10);
    rig.send(EngineMessage::Play);
    let out = left(&rig.block());
    assert!(
        (out[0] - 0.5).abs() < 1e-6,
        "the opening is kept: {}",
        out[0]
    );
    rig.send(EngineMessage::Pause);
    rig.render(2 * fade_frames);
    rig.send(EngineMessage::Play);
    let out = left(&rig.render(2 * fade_frames));
    assert!(out[0] < 0.01, "fades in: {}", out[0]);
    assert!((out[fade_frames + 10] - 0.5).abs() < 1e-6);
    // Stop rewinds, so playing again starts from the top at full level.
    rig.send(EngineMessage::Stop);
    rig.render(2 * fade_frames);
    rig.send(EngineMessage::Play);
    let out = left(&rig.block());
    assert!((out[0] - 0.5).abs() < 1e-6, "{}", out[0]);
}

#[test]
fn switching_cue_fades_the_old_one_out() {
    let fade_frames = SR as usize / 100;
    let mut rig = dc_rig(10);
    rig.send(EngineMessage::CreateCue {
        bank_id: 0,
        name: "Other".into(),
    });
    rig.send(EngineMessage::Play);
    rig.render(SR as usize / 10);
    rig.send(EngineMessage::SelectCue {
        bank_id: 0,
        cue_id: 1,
    });
    let out = left(&rig.render(2 * fade_frames));
    assert!(out[0] > 0.49, "{}", out[0]);
    assert!(out[fade_frames..].iter().all(|&s| s == 0.0));
    let step = out
        .windows(2)
        .fold(0.0f32, |a, w| a.max((w[1] - w[0]).abs()));
    assert!(step < 0.5 / fade_frames as f32 * 1.01, "no jump: {step}");
    assert_eq!(
        rig.last_playhead(),
        Some(0),
        "the new cue waits at its start"
    );
    assert_eq!(rig.last_session().unwrap().global_settings.fade_ms, 10);
}

// ---------- Markers, changes of cue and jumps ----------

/// Cue 0 holds a constant 0.5 (element 0, 10 s); cue 1 (in bank 0 too) holds a ramp, so its
/// frames show where it entered. The transport fade is `fade_ms`.
fn two_cue_rig(fade_ms: u32) -> Rig {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, 10 * SR as u64);
    rig.add_clip(0, dc_clip(1, 10 * SR as usize, 0.5));
    rig.send(EngineMessage::CreateCue {
        bank_id: 0,
        name: "Second".into(),
    });
    rig.send(EngineMessage::AddLayerToCue {
        bank_id: 0,
        cue_id: 1,
    });
    rig.send(EngineMessage::AddElementToCue {
        bank_id: 0,
        cue_id: 1,
        layer_id: 0,
        element_type: ElementType::Sequential,
        name: "e".into(),
        start_time_samples: 0,
        duration_samples: 10 * SR as u64,
    });
    rig.send(EngineMessage::AddClip {
        bank_id: 0,
        cue_id: 1,
        element_id: 0,
        clip: ramp_clip(10 * SR as usize),
    });
    rig.send(EngineMessage::SetFadeTime { ms: fade_ms });
    rig.block();
    rig
}

fn marker(rig: &mut Rig, cue_id: u64, name: &str, position: u64) {
    rig.send(EngineMessage::AddMarker {
        bank_id: 0,
        cue_id,
        name: name.into(),
        position,
    });
}

fn transition(
    rig: &mut Rig,
    cue_id: u64,
    exit: opentone_runtime::ExitAt,
    entry: opentone_runtime::EnterAt,
) {
    rig.send(EngineMessage::SetCueLeave {
        bank_id: 0,
        cue_id,
        leave: opentone_runtime::Leave {
            exit,
            ..Default::default()
        },
    });
    rig.send(EngineMessage::SetCueEnter {
        bank_id: 0,
        cue_id,
        enter: opentone_runtime::Enter {
            entry,
            ..Default::default()
        },
    });
}

/// Render `frames` frames in blocks; returns the left channel.
fn play_frames(rig: &mut Rig, frames: usize) -> Vec<f32> {
    let mut out = Vec::new();
    while out.len() < frames {
        out.extend(left(&rig.block()));
    }
    out.truncate(frames);
    out
}

#[test]
fn a_change_of_cue_waits_for_its_marker_and_fades_to_silence_there() {
    let mut rig = two_cue_rig(10); // 480 frames
    marker(&mut rig, 0, "other", 1500);
    marker(&mut rig, 0, "exit", 2000);
    marker(&mut rig, 1, "in", 300);
    transition(
        &mut rig,
        0,
        opentone_runtime::ExitAt::NextMarker {
            named: Some("exit".into()),
        },
        opentone_runtime::EnterAt::Start,
    );
    transition(
        &mut rig,
        1,
        opentone_runtime::ExitAt::Now,
        opentone_runtime::EnterAt::Marker("in".into()),
    );
    rig.send(EngineMessage::Play);
    rig.block(); // frames 0 to 512
    rig.events.clear();
    rig.handle.transition_to(0, 1);
    assert_eq!(rig.handle.pending_cue(), Some((0, 1)));
    let out = play_frames(&mut rig, 3000 - 512);
    let at = |frame: usize| out[frame - 512];
    assert_eq!(
        at(1519),
        0.5,
        "the other marker is passed by; the fade has not begun"
    );
    assert!(at(1520) < 0.5 && at(1760) > 0.2 && at(1760) < 0.3, "fading");
    assert_eq!(at(1999), 0.0, "silent on the frame before the exit");
    assert_eq!(
        frame_of(at(2000)),
        300,
        "the new cue starts at its entry marker"
    );
    assert_eq!(frame_of(at(2999)), 1299);
    let changed = rig.events.iter().find_map(|e| match e {
        UIEvent::CueChanged {
            bank_id: 0,
            cue_id,
            position,
            ..
        } => Some((*cue_id, *position)),
        _ => None,
    });
    assert_eq!(changed, Some((1, 300)));
    assert_eq!(rig.handle.pending_cue(), None);
    assert_eq!(rig.handle.active_cue(), Some((0, 1)));
    let reached: Vec<_> = rig
        .events
        .iter()
        .filter_map(|e| match e {
            UIEvent::MarkerReached {
                cue_id,
                name,
                position,
                ..
            } => Some((*cue_id, name.clone(), *position)),
            _ => None,
        })
        .collect();
    assert_eq!(
        reached,
        [
            (0, "other".to_string(), 1500),
            (0, "exit".to_string(), 2000),
            (1, "in".to_string(), 300)
        ]
    );
}

#[test]
fn a_late_request_fades_over_the_time_left() {
    let mut rig = two_cue_rig(100); // 4800 frames
    marker(&mut rig, 0, "exit", 2000);
    transition(
        &mut rig,
        0,
        opentone_runtime::ExitAt::NextMarker { named: None },
        opentone_runtime::EnterAt::Start,
    );
    rig.send(EngineMessage::Play);
    rig.block();
    rig.handle.transition_to(0, 1);
    let out = play_frames(&mut rig, 2000 - 512);
    // From full at the request, down to silence at the marker, in even steps.
    assert!(out[0] < 0.5 && out[0] > 0.49);
    let steps: Vec<f32> = out.windows(2).map(|w| w[0] - w[1]).collect();
    assert!(steps.iter().all(|&s| (s - steps[0]).abs() < 1e-5), "even");
    assert_eq!(*out.last().unwrap(), 0.0);
}

#[test]
fn changing_now_keeps_the_fade_and_same_position_enters_where_it_was() {
    let mut rig = two_cue_rig(10);
    transition(
        &mut rig,
        1,
        opentone_runtime::ExitAt::Now,
        opentone_runtime::EnterAt::SamePosition,
    );
    rig.send(EngineMessage::Play);
    rig.block();
    rig.handle.transition_to(0, 1);
    let out = play_frames(&mut rig, 1024);
    assert_eq!(out[479], 0.0, "faded out over 10 ms");
    assert_eq!(
        frame_of(out[480]),
        512 + 480,
        "entered at the same position"
    );
}

#[test]
fn without_a_matching_marker_the_change_is_at_once_and_loop_end_waits_for_the_loop() {
    let mut rig = two_cue_rig(0);
    transition(
        &mut rig,
        0,
        opentone_runtime::ExitAt::NextMarker {
            named: Some("nowhere".into()),
        },
        opentone_runtime::EnterAt::Start,
    );
    rig.send(EngineMessage::Play);
    rig.block();
    rig.handle.transition_to(0, 1);
    assert_eq!(frame_of(left(&rig.block())[0]), 0, "the new cue at once");

    // Back to cue 0, which loops 0 to 3000 and leaves at the loop's end.
    rig.send(EngineMessage::SelectCue {
        bank_id: 0,
        cue_id: 0,
    });
    rig.set_loop(0, 3000);
    transition(
        &mut rig,
        0,
        opentone_runtime::ExitAt::LoopEnd,
        opentone_runtime::EnterAt::Start,
    );
    rig.send(EngineMessage::Play);
    rig.block();
    rig.handle.transition_to(0, 1);
    let out = play_frames(&mut rig, 4000 - 512);
    assert_eq!(out[2999 - 512], 0.5);
    assert_eq!(frame_of(out[3000 - 512]), 0, "changed at the loop's end");
}

#[test]
fn with_nothing_playing_a_change_starts_the_cue_at_its_entry() {
    let mut rig = two_cue_rig(100);
    marker(&mut rig, 1, "in", 700);
    transition(
        &mut rig,
        1,
        opentone_runtime::ExitAt::Now,
        opentone_runtime::EnterAt::Marker("in".into()),
    );
    rig.handle.transition_to(0, 1);
    assert_eq!(frame_of(left(&rig.block())[0]), 700);
}

#[test]
fn stopping_cancels_a_waiting_change() {
    let mut rig = two_cue_rig(0);
    marker(&mut rig, 0, "exit", 5000);
    transition(
        &mut rig,
        0,
        opentone_runtime::ExitAt::NextMarker { named: None },
        opentone_runtime::EnterAt::Start,
    );
    rig.send(EngineMessage::Play);
    rig.block();
    rig.handle.transition_to(0, 1);
    rig.block();
    rig.send(EngineMessage::Stop);
    rig.send(EngineMessage::Play);
    let out = play_frames(&mut rig, 6000);
    assert!(
        out.iter().all(|&s| s == 0.5),
        "cue 0 plays on past its exit"
    );
    assert_eq!(rig.handle.pending_cue(), None);
}

#[test]
fn an_edit_just_before_a_change_does_not_stop_playback() {
    let mut rig = two_cue_rig(0);
    rig.send(EngineMessage::Play);
    rig.block();
    rig.handle.transition_to(0, 1);
    // The audio thread changes cue, but the handle has not heard yet when the next edit of
    // the old cue goes out.
    let mut buf = vec![0.0; BLOCK * 2];
    rig.engine.process_block(&mut buf);
    rig.handle.send(EngineMessage::RenameCue {
        bank_id: 0,
        cue_id: 0,
        new_name: "Renamed".into(),
    });
    rig.engine.process_block(&mut buf);
    assert_eq!(frame_of(left(&buf)[0]), BLOCK as i64, "cue 1 plays on");
}

#[test]
fn a_jump_region_loops_while_its_condition_holds() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, SR as u64);
    rig.add_clip(0, ramp_clip(SR as usize));
    rig.send(EngineMessage::AddJump {
        bank_id: 0,
        cue_id: 0,
        start: 1000,
        end: 2000,
    });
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
        key: "progress".into(),
        op: opentone_runtime::CmpOp::Lt,
        value: 1.0,
    });
    rig.send(EngineMessage::SetJump {
        bank_id: 0,
        cue_id: 0,
        jump,
    });
    rig.send(EngineMessage::Play);
    let out = play_frames(&mut rig, 4000);
    let frames: Vec<i64> = out.iter().map(|&s| frame_of(s)).collect();
    let expected: Vec<i64> = (0..2000).chain(1000..2000).chain(1000..2000).collect();
    assert_eq!(frames, expected);
    let jumps = rig
        .events
        .iter()
        .filter(|e| {
            matches!(
                e,
                UIEvent::Jumped {
                    from: 2000,
                    to: 1000,
                    ..
                }
            )
        })
        .count();
    assert_eq!(
        jumps, 3,
        "after 2000, 3000 and 4000 frames (whole blocks are rendered)"
    );

    // Once the parameter rises, it plays on at the end of the region.
    rig.handle.set_parameter("progress", 1.0);
    let out = play_frames(&mut rig, 3000);
    let past = out.iter().map(|&s| frame_of(s)).max().unwrap();
    assert!(past > 2500, "played on past the region: {past}");
}

#[test]
fn a_jump_region_jumps_to_a_marker_at_the_next_named_marker() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, SR as u64);
    rig.add_clip(0, ramp_clip(SR as usize));
    for (name, position) in [("bar", 500), ("beat", 700), ("bar", 1000), ("coda", 5000)] {
        marker(&mut rig, 0, name, position);
    }
    rig.send(EngineMessage::AddJump {
        bank_id: 0,
        cue_id: 0,
        start: 0,
        end: 3000,
    });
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
        key: "go".into(),
        op: opentone_runtime::CmpOp::Eq,
        value: 1.0,
    });
    jump.at = opentone_runtime::JumpAt::NextMarker {
        named: Some("bar".into()),
    };
    jump.to = opentone_runtime::JumpTo::Marker("coda".into());
    rig.send(EngineMessage::SetJump {
        bank_id: 0,
        cue_id: 0,
        jump,
    });
    rig.block(); // the edits reach the audio thread (graphs queue behind each other)
    rig.send(EngineMessage::Play);
    rig.block(); // to 512: the bar at 500 has passed
    rig.handle.set_parameter("go", 1.0);
    let out = play_frames(&mut rig, 1000);
    assert_eq!(
        frame_of(out[999 - 512]),
        999,
        "the beat at 700 does not count"
    );
    assert_eq!(frame_of(out[1000 - 512]), 5000, "jumped at the next bar");
}

#[test]
fn loops_and_the_end_of_the_cue_are_reported() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, 1000);
    rig.add_clip(0, dc_clip(1, 1000, 0.5));
    rig.send(EngineMessage::Play);
    play_frames(&mut rig, 1500);
    assert!(rig.events.iter().any(|e| matches!(
        e,
        UIEvent::CueEnded {
            bank_id: 0,
            cue_id: 0,
            ..
        }
    )));
    rig.set_loop(0, 600);
    rig.send(EngineMessage::Seek(0));
    rig.events.clear();
    play_frames(&mut rig, 1300);
    let loops = rig
        .events
        .iter()
        .filter(|e| {
            matches!(
                e,
                UIEvent::Looped {
                    from: 600,
                    to: 0,
                    ..
                }
            )
        })
        .count();
    assert_eq!(loops, 2);
}

// ---------- Several pieces at once ----------

/// Add a cue to bank 0 holding `clip` in one element of `len` frames; returns its ID.
fn add_cue(rig: &mut Rig, name: &str, clip: Clip, len: u64) -> u64 {
    rig.send(EngineMessage::CreateCue {
        bank_id: 0,
        name: name.into(),
    });
    let cue_id = rig
        .handle
        .session()
        .get_bank(0)
        .unwrap()
        .cues
        .keys()
        .max()
        .copied()
        .unwrap();
    rig.send(EngineMessage::AddLayerToCue { bank_id: 0, cue_id });
    rig.send(EngineMessage::AddElementToCue {
        bank_id: 0,
        cue_id,
        layer_id: 0,
        element_type: ElementType::Sequential,
        name: "e".into(),
        start_time_samples: 0,
        duration_samples: len,
    });
    rig.send(EngineMessage::AddClip {
        bank_id: 0,
        cue_id,
        element_id: 0,
        clip,
    });
    rig.block();
    cue_id
}

fn leave(rig: &mut Rig, cue_id: u64, leave: opentone_runtime::Leave) {
    rig.send(EngineMessage::SetCueLeave {
        bank_id: 0,
        cue_id,
        leave,
    });
}

fn enter(rig: &mut Rig, cue_id: u64, enter: opentone_runtime::Enter) {
    rig.send(EngineMessage::SetCueEnter {
        bank_id: 0,
        cue_id,
        enter,
    });
}

fn events_of<T>(rig: &Rig, pick: impl Fn(&UIEvent) -> Option<T>) -> Vec<T> {
    rig.events.iter().filter_map(pick).collect()
}

#[test]
fn a_tail_rings_on_past_the_exit_point_under_the_new_cue() {
    let mut rig = two_cue_rig(0);
    marker(&mut rig, 0, "exit", 2000);
    // Rings on 20 ms (960 frames) past the exit, fading out over those 20 ms.
    leave(
        &mut rig,
        0,
        opentone_runtime::Leave {
            exit: opentone_runtime::ExitAt::NextMarker { named: None },
            fade_out_ms: Some(20),
            tail_ms: 20,
            ..Default::default()
        },
    );
    rig.block();
    rig.send(EngineMessage::Play);
    rig.block();
    rig.handle.transition_to(0, 1);
    let out = play_frames(&mut rig, 3500 - 512);
    let at = |frame: usize| out[frame - 512];
    assert_eq!(at(1999), 0.5, "the old cue in full up to its exit point");
    // From the exit point both sound: the new cue (frame 0 of its ramp) and the old fading.
    assert!(at(2000) > 0.49 && at(2000) < 0.5, "{}", at(2000));
    let tail_mid = at(2480) - 480e-6;
    assert!(
        (tail_mid - 0.25).abs() < 0.01,
        "halfway through the tail: {tail_mid}"
    );
    assert_eq!(
        frame_of(at(2960)),
        960,
        "the tail is over: the new cue alone"
    );
    assert_eq!(frame_of(at(3499)), 1499);
}

#[test]
fn a_pickup_starts_the_new_cue_early_so_its_entry_lands_on_the_exit_point() {
    let mut rig = two_cue_rig(0);
    marker(&mut rig, 0, "exit", 2000);
    marker(&mut rig, 1, "up", 300);
    marker(&mut rig, 1, "in", 700);
    transition(
        &mut rig,
        0,
        opentone_runtime::ExitAt::NextMarker { named: None },
        opentone_runtime::EnterAt::Start,
    );
    enter(
        &mut rig,
        1,
        opentone_runtime::Enter {
            entry: opentone_runtime::EnterAt::Marker("in".into()),
            pickup_from: Some("up".into()),
            ..Default::default()
        },
    );
    rig.block();
    rig.send(EngineMessage::Play);
    rig.block();
    rig.handle.transition_to(0, 1);
    let out = play_frames(&mut rig, 2500 - 512);
    let at = |frame: usize| out[frame - 512];
    assert_eq!(at(1599), 0.5, "before the pickup, the old cue alone");
    // The pickup (frames 300 to 700 of the new cue) plays over the end of the old one.
    assert_eq!(frame_of(at(1600) - 0.5), 300);
    assert_eq!(frame_of(at(1999) - 0.5), 699);
    assert_eq!(
        frame_of(at(2000)),
        700,
        "the entry on the exit point, the old cue gone"
    );
    let changed = events_of(&rig, |e| match e {
        UIEvent::CueChanged {
            voice: 0,
            cue_id,
            position,
            ..
        } => Some((*cue_id, *position)),
        _ => None,
    });
    assert_eq!(changed, [(1, 700)]);
}

#[test]
fn a_seek_during_a_pickup_starts_it_again_so_its_entry_still_lands_on_the_exit_point() {
    let mut rig = two_cue_rig(0);
    marker(&mut rig, 0, "exit", 2000);
    marker(&mut rig, 1, "up", 300);
    marker(&mut rig, 1, "in", 700);
    transition(
        &mut rig,
        0,
        opentone_runtime::ExitAt::NextMarker { named: None },
        opentone_runtime::EnterAt::Start,
    );
    enter(
        &mut rig,
        1,
        opentone_runtime::Enter {
            entry: opentone_runtime::EnterAt::Marker("in".into()),
            pickup_from: Some("up".into()),
            ..Default::default()
        },
    );
    rig.block();
    rig.send(EngineMessage::Play);
    rig.block();
    rig.handle.transition_to(0, 1);
    // To frame 1800: the pickup (from 1600) is under way.
    rig.render(1800 - BLOCK);
    rig.send(EngineMessage::Seek(1000));
    let out = left(&rig.render(1100));
    assert_eq!(out[599], 0.5, "before the pickup again, the old cue alone");
    assert_eq!(
        frame_of(out[600] - 0.5),
        300,
        "the pickup again from its start"
    );
    assert_eq!(frame_of(out[1000]), 700, "the entry on the exit point");
}

#[test]
fn a_jump_during_a_pickup_starts_it_again_so_its_entry_still_lands_on_the_exit_point() {
    let mut rig = two_cue_rig(0);
    marker(&mut rig, 0, "exit", 2000);
    marker(&mut rig, 1, "up", 300);
    marker(&mut rig, 1, "in", 700);
    transition(
        &mut rig,
        0,
        opentone_runtime::ExitAt::NextMarker { named: None },
        opentone_runtime::EnterAt::Start,
    );
    enter(
        &mut rig,
        1,
        opentone_runtime::Enter {
            entry: opentone_runtime::EnterAt::Marker("in".into()),
            pickup_from: Some("up".into()),
            ..Default::default()
        },
    );
    // From 1800 back to 1000, while "again" is below 1.
    rig.send(EngineMessage::AddJump {
        bank_id: 0,
        cue_id: 0,
        start: 1000,
        end: 1800,
    });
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
        key: "again".into(),
        op: opentone_runtime::CmpOp::Lt,
        value: 1.0,
    });
    rig.send(EngineMessage::SetJump {
        bank_id: 0,
        cue_id: 0,
        jump,
    });
    rig.block();
    rig.send(EngineMessage::Play);
    rig.block();
    rig.handle.transition_to(0, 1);
    // Past the jump, made during the pickup (from 1600): back to 1000, and 10 frames on.
    rig.render(1800 + 10 - BLOCK);
    rig.send(EngineMessage::SetParameter {
        name: "again".into(),
        value: 1.0,
        immediate: true,
    });
    let out = left(&rig.render(1000));
    assert_eq!(out[589], 0.5, "before the pickup again, the old cue alone");
    assert_eq!(
        frame_of(out[590] - 0.5),
        300,
        "the pickup again from its start"
    );
    assert_eq!(frame_of(out[990]), 700, "the entry on the exit point");
}

#[test]
fn a_bed_plays_alongside_the_music_and_stops_on_its_own() {
    let mut rig = two_cue_rig(0);
    rig.send(EngineMessage::Play);
    rig.block();
    let bed = rig.handle.play_alongside(0, 1);
    let out = left(&rig.block());
    assert_eq!(
        frame_of(out[100] - 0.5),
        100,
        "the music and the bed, summed"
    );
    assert_eq!(rig.handle.voices().get(&bed), Some(&(0, 1)));
    rig.handle.stop_voice(bed);
    rig.block();
    assert!(
        left(&rig.block()).iter().all(|&s| s == 0.5),
        "the music alone"
    );
    assert!(rig.handle.voices().is_empty());
    assert!(
        rig.events
            .iter()
            .any(|e| matches!(e, UIEvent::VoiceEnded { voice } if *voice == bed))
    );
}

#[test]
fn stingers_wait_for_the_beat_and_keep_their_distance() {
    let mut rig = two_cue_rig(0);
    for position in [1000, 2000, 3000] {
        marker(&mut rig, 0, "beat", position);
    }
    let stinger = add_cue(&mut rig, "Hit", dc_clip(1, 500, 0.25), 500);
    rig.send(EngineMessage::SetCueStinger {
        bank_id: 0,
        cue_id: stinger,
        stinger: opentone_runtime::StingerSettings {
            at: opentone_runtime::StingerAt::NextMarker {
                named: Some("beat".into()),
            },
            not_within_ms: 100,
        },
    });
    rig.send(EngineMessage::Play);
    rig.block(); // frames 0 to 512
    let first = rig.handle.play_stinger(0, stinger);
    let out = play_frames(&mut rig, 1600 - 512);
    let at = |frame: usize| out[frame - 512];
    assert_eq!(at(999), 0.5, "it waits for the beat");
    assert_eq!(at(1000), 0.75, "on the beat, over the music");
    assert_eq!(at(1499), 0.75);
    assert_eq!(at(1500), 0.5, "played once");
    // Asked for again within 100 ms of the first: refused.
    let second = rig.handle.play_stinger(0, stinger);
    play_frames(&mut rig, 1500);
    let ended: Vec<u32> = events_of(&rig, |e| match e {
        UIEvent::VoiceEnded { voice } => Some(*voice),
        _ => None,
    });
    assert!(ended.contains(&first) && ended.contains(&second));
    let started: Vec<u32> = events_of(&rig, |e| match e {
        UIEvent::VoiceStarted { voice, .. } => Some(*voice),
        _ => None,
    });
    assert_eq!(started, [first], "the second never started");
}

#[test]
fn a_stinger_plays_through_a_loop_once() {
    let mut rig = two_cue_rig(0);
    let stinger = add_cue(&mut rig, "Hit", dc_clip(1, 500, 0.25), 500);
    // Its loop ends before the cue does: a stinger plays through it to the end.
    rig.send(EngineMessage::SelectCue {
        bank_id: 0,
        cue_id: stinger,
    });
    rig.set_loop(0, 200);
    rig.send(EngineMessage::SelectCue {
        bank_id: 0,
        cue_id: 0,
    });
    rig.send(EngineMessage::Play);
    rig.block(); // frames 0 to 512
    let voice = rig.handle.play_stinger(0, stinger);
    let out = play_frames(&mut rig, 1024);
    assert_eq!(out[499], 0.75, "the stinger over the music");
    assert_eq!(out[500], 0.5, "then the music alone");
    assert!(
        rig.events
            .iter()
            .any(|e| matches!(e, UIEvent::VoiceEnded { voice: v } if *v == voice))
    );
}

#[test]
fn a_stinger_with_variations_varies() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, 10 * SR as u64);
    rig.add_clip(0, dc_clip(1, 10 * SR as usize, 0.5));
    rig.send(EngineMessage::CreateCue {
        bank_id: 0,
        name: "Hit".into(),
    });
    rig.send(EngineMessage::AddLayerToCue {
        bank_id: 0,
        cue_id: 1,
    });
    rig.send(EngineMessage::AddElementToCue {
        bank_id: 0,
        cue_id: 1,
        layer_id: 0,
        element_type: ElementType::Random,
        name: "e".into(),
        start_time_samples: 0,
        duration_samples: 100,
    });
    for level in [0.1, 0.2, 0.3] {
        rig.send(EngineMessage::AddClip {
            bank_id: 0,
            cue_id: 1,
            element_id: 0,
            clip: dc_clip(1, 100, level),
        });
    }
    rig.block();
    rig.send(EngineMessage::Play);
    let mut levels = Vec::new();
    for _ in 0..12 {
        rig.handle.play_stinger(0, 1);
        let out = left(&rig.block());
        levels.push(((out[50] - 0.5) * 10.0).round() as i32);
        rig.block();
    }
    levels.sort();
    levels.dedup();
    assert!(levels.len() > 1, "always the same variation: {levels:?}");
}

#[test]
fn a_bridge_plays_between_two_cues_and_a_pair_rule_overrides_the_exit() {
    let mut rig = two_cue_rig(0);
    let bridge = add_cue(&mut rig, "Bridge", dc_clip(1, 1000, 0.25), 1000);
    marker(&mut rig, 0, "exit", 2000);
    // Cue 0 leaves at once on its own, but changes to cue 1 at its marker, through the bridge.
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
            leave: Some(opentone_runtime::Leave {
                exit: opentone_runtime::ExitAt::NextMarker { named: None },
                fade_out_ms: Some(0),
                ..Default::default()
            }),
            enter: None,
            bridge: Some((0, bridge)),
        },
    });
    rig.block();
    rig.send(EngineMessage::Play);
    rig.block();
    rig.handle.transition_to(0, 1);
    let out = play_frames(&mut rig, 4000 - 512);
    let at = |frame: usize| out[frame - 512];
    assert_eq!(at(1999), 0.5, "the rule's exit: the marker");
    assert_eq!(at(2000), 0.25, "the bridge");
    assert_eq!(at(2999), 0.25);
    assert_eq!(
        frame_of(at(3000)),
        0,
        "then the cue changed to, from its start"
    );
    let changed = events_of(&rig, |e| match e {
        UIEvent::CueChanged { cue_id, .. } => Some(*cue_id),
        _ => None,
    });
    assert_eq!(changed, [bridge, 1]);
    assert_eq!(rig.handle.active_cue(), Some((0, 1)));
}

/// The voices reported ended, in order.
fn ended_voices(rig: &Rig) -> Vec<opentone_runtime::VoiceId> {
    events_of(rig, |e| match e {
        UIEvent::VoiceEnded { voice } => Some(*voice),
        _ => None,
    })
}

#[test]
fn a_bed_whose_cue_is_deleted_ends_once() {
    let mut rig = two_cue_rig(0);
    rig.send(EngineMessage::Play);
    rig.block();
    let bed = rig.handle.play_alongside(0, 1);
    rig.block();
    // Set off for cue 0, then its own cue deleted before it gets there.
    rig.handle.transition_voice(bed, 0, 0);
    rig.events.clear();
    rig.send(EngineMessage::DeleteCue {
        bank_id: 0,
        cue_id: 1,
    });
    for _ in 0..4 {
        rig.block();
    }
    assert_eq!(ended_voices(&rig), [bed]);
}

#[test]
fn a_bed_on_a_cue_undone_away_ends() {
    let mut rig = two_cue_rig(0);
    let cue = add_cue(&mut rig, "Bed", dc_clip(1, 4000, 0.25), 4000);
    rig.send(EngineMessage::Play);
    rig.block();
    let bed = rig.handle.play_alongside(0, cue);
    rig.block();
    rig.events.clear();
    while rig
        .handle
        .session()
        .get_bank(0)
        .unwrap()
        .get_cue(cue)
        .is_some()
    {
        rig.send(EngineMessage::Undo);
    }
    for _ in 0..4 {
        rig.block();
    }
    assert_eq!(ended_voices(&rig), [bed]);
    let voices = rig.handle.live_snapshot().voices;
    assert!(voices.iter().all(|v| v.voice != bed), "no longer listed");
}

#[test]
fn a_change_through_a_bridge_redone_away_is_called_off() {
    let mut rig = two_cue_rig(0);
    let then = add_cue(&mut rig, "Then", dc_clip(1, 1000, 0.125), 1000);
    let bridge = add_cue(&mut rig, "Bridge", dc_clip(1, 1000, 0.25), 1000);
    marker(&mut rig, 0, "exit", 2000);
    rig.send(EngineMessage::AddCueRule {
        bank_id: 0,
        cue_id: 0,
        to: (0, then),
    });
    rig.send(EngineMessage::SetCueRule {
        bank_id: 0,
        cue_id: 0,
        index: 0,
        rule: opentone_runtime::CueRule {
            to: (0, then),
            leave: Some(opentone_runtime::Leave {
                exit: opentone_runtime::ExitAt::NextMarker { named: None },
                fade_out_ms: Some(0),
                ..Default::default()
            }),
            enter: None,
            bridge: Some((0, bridge)),
        },
    });
    // Deleted (a step of its own) and brought back, so that redoing takes it away while the
    // music heads for it.
    rig.block();
    rig.send(EngineMessage::DeleteCue {
        bank_id: 0,
        cue_id: bridge,
    });
    rig.send(EngineMessage::Undo);
    rig.block();
    rig.send(EngineMessage::Play);
    rig.block();
    rig.handle.transition_to(0, then);
    rig.block();
    rig.send(EngineMessage::Redo);
    assert!(
        rig.handle
            .session()
            .get_bank(0)
            .unwrap()
            .get_cue(bridge)
            .is_none()
    );
    rig.events.clear();
    play_frames(&mut rig, 4000);
    let changed = events_of(&rig, |e| match e {
        UIEvent::CueChanged { cue_id, .. } => Some(*cue_id),
        _ => None,
    });
    assert_eq!(
        changed,
        [] as [u64; 0],
        "called off, as deleting the cue calls it off"
    );
    assert_eq!(rig.handle.active_cue(), Some((0, 0)));
}

#[test]
fn a_bed_started_just_as_its_cue_is_deleted_is_not_listed_again() {
    let mut rig = two_cue_rig(0);
    rig.send(EngineMessage::Play);
    rig.block();
    let bed = rig.handle.play_alongside(0, 1);
    // The audio thread starts it, and has said so, before the handle hears of it.
    rig.events.extend(rig.handle.poll_events());
    let mut buf = vec![0.0f32; BLOCK * 2];
    rig.engine.process_block(&mut buf);
    rig.send(EngineMessage::DeleteCue {
        bank_id: 0,
        cue_id: 1,
    });
    rig.events.extend(rig.handle.poll_events());
    assert!(
        !rig.handle.voices().contains_key(&bed),
        "listed under a cue gone: {:?}",
        rig.handle.voices()
    );
    for _ in 0..4 {
        rig.block();
    }
    assert_eq!(ended_voices(&rig), [bed]);
    let started_late = rig
        .events
        .iter()
        .rev()
        .take_while(|e| !matches!(e, UIEvent::VoiceEnded { voice } if *voice == bed));
    assert_eq!(
        started_late
            .filter(|e| matches!(e, UIEvent::VoiceStarted { voice, .. } if *voice == bed))
            .count(),
        0,
        "no start reported after its end"
    );
}

#[test]
fn voices_set_off_just_before_the_session_is_replaced_end_with_it() {
    let mut rig = level_cues_rig(0);
    let session = rig.handle.session().clone();
    rig.send(EngineMessage::Play);
    rig.block();
    // Set off, but not yet reported started by the audio thread.
    let bed = rig.handle.play_alongside(0, 1);
    let stinger = rig.handle.play_stinger(0, 1);
    rig.handle.replace_session(session, Some((0, 0)));
    for _ in 0..4 {
        rig.block();
    }
    assert_eq!(
        peak(&rig.block()),
        0.0,
        "nothing plays on into the new session"
    );
    assert!(rig.handle.voices().is_empty(), "{:?}", rig.handle.voices());
    let ended = ended_voices(&rig);
    assert!(
        ended.contains(&bed) && ended.contains(&stinger),
        "{ended:?}"
    );
}

#[test]
fn a_bed_stopped_as_soon_as_it_is_set_off_fades_out_as_its_cue_says() {
    let mut rig = level_cues_rig(0);
    rig.send(EngineMessage::SetCueLeave {
        bank_id: 0,
        cue_id: 1,
        leave: opentone_runtime::Leave {
            fade_out_ms: Some(100),
            ..Default::default()
        },
    });
    rig.block();
    // Stopped before the audio thread has reported it started.
    let bed = rig.handle.play_alongside(0, 1);
    rig.handle.stop_voice(bed);
    let out = play_frames(&mut rig, SR as usize / 50);
    assert!(
        out[480] > 0.2 && out[480] < 0.25,
        "10 ms into a 100 ms fade from 0.25: {}",
        out[480]
    );
}

#[test]
fn the_music_is_not_a_voice_to_stop_and_its_transport_goes_on_working() {
    let mut rig = level_cues_rig(0);
    rig.send(EngineMessage::Play);
    rig.block();
    rig.handle.stop_voice(opentone_runtime::MAIN_VOICE);
    for _ in 0..4 {
        rig.block();
    }
    assert_eq!(left(&rig.block())[0], 0.5, "the music plays on");
    rig.send(EngineMessage::Pause);
    rig.block();
    assert_eq!(peak(&rig.block()), 0.0, "and pauses");
    rig.send(EngineMessage::Play);
    rig.block();
    assert_eq!(left(&rig.block())[0], 0.5, "and plays again");
}

#[test]
fn a_change_of_cue_called_off_is_not_taken_for_a_later_one_to_the_same_cue() {
    let mut rig = level_cues_rig(0);
    rig.send(EngineMessage::Play);
    rig.block();
    // A change to cue 1, at once: the audio thread makes it and says so, but the handle has
    // not read that when Stop calls the change off. Then cue 0 is set to leave only at a
    // marker 9 s in, and a second change to cue 1 waits for it.
    rig.handle.transition_to(0, 1);
    rig.events.extend(rig.handle.poll_events());
    let mut buf = vec![0.0f32; BLOCK * 2];
    rig.engine.process_block(&mut buf);
    rig.send(EngineMessage::Stop);
    marker(&mut rig, 0, "far", 9 * SR as u64);
    rig.send(EngineMessage::SetCueLeave {
        bank_id: 0,
        cue_id: 0,
        leave: opentone_runtime::Leave {
            exit: opentone_runtime::ExitAt::NextMarker {
                named: Some("far".into()),
            },
            ..Default::default()
        },
    });
    rig.send(EngineMessage::Play);
    rig.handle.transition_to(0, 1);
    for _ in 0..4 {
        rig.block();
    }
    assert_eq!(left(&rig.block())[0], 0.5, "cue 0 plays on");
    assert_eq!(
        rig.handle.active_cue(),
        Some((0, 0)),
        "and is the cue edited"
    );
    assert_eq!(
        rig.handle.pending_cue(),
        Some((0, 1)),
        "cue 1 still to come"
    );
}

#[test]
fn stopping_ends_every_voice() {
    let mut rig = two_cue_rig(0);
    rig.send(EngineMessage::Play);
    rig.block();
    let bed = rig.handle.play_alongside(0, 1);
    rig.block();
    rig.send(EngineMessage::Stop);
    rig.block();
    assert!(rig.handle.voices().is_empty());
    assert!(
        rig.events
            .iter()
            .any(|e| matches!(e, UIEvent::VoiceEnded { voice } if *voice == bed))
    );
    assert_eq!(peak(&rig.block()), 0.0);
}

// ---------- The game's side ----------

fn state_group(rig: &mut Rig, index: usize, group: opentone_runtime::StateGroup) {
    rig.send(EngineMessage::AddStateGroup {
        name: group.name.clone(),
    });
    rig.send(EngineMessage::SetStateGroup { index, group });
}

#[test]
fn a_music_state_changes_cue_by_the_cues_settings() {
    let mut rig = two_cue_rig(0);
    marker(&mut rig, 0, "exit", 2000);
    transition(
        &mut rig,
        0,
        opentone_runtime::ExitAt::NextMarker { named: None },
        opentone_runtime::EnterAt::Start,
    );
    state_group(
        &mut rig,
        0,
        opentone_runtime::StateGroup {
            name: "Music".into(),
            voice: opentone_runtime::StateVoice::Music,
            states: vec![
                opentone_runtime::NamedState {
                    name: "explore".into(),
                    cue: Some((0, 0)),
                },
                opentone_runtime::NamedState {
                    name: "combat".into(),
                    cue: Some((0, 1)),
                },
            ],
        },
    );
    rig.block();
    rig.send(EngineMessage::Play);
    rig.block();
    rig.handle.set_state("Music", "combat");
    rig.handle.set_state("Music", "nowhere"); // ignored
    rig.handle.set_state("Nothing", "combat"); // ignored
    assert_eq!(rig.handle.state("Music"), Some("combat"));
    let out = play_frames(&mut rig, 2500 - 512);
    assert_eq!(out[1999 - 512], 0.5, "waits for the exit point");
    assert_eq!(frame_of(out[2000 - 512]), 0, "then the combat cue");
    assert!(rig.events.iter().any(
        |e| matches!(e, UIEvent::StateChanged { group, state } if group == "Music" && state == "combat")
    ));
}

#[test]
fn a_bed_state_starts_changes_and_stops_its_bed() {
    let mut rig = two_cue_rig(0);
    let rain = add_cue(
        &mut rig,
        "Rain",
        dc_clip(1, 10 * SR as usize, 0.125),
        10 * SR as u64,
    );
    state_group(
        &mut rig,
        0,
        opentone_runtime::StateGroup {
            name: "Weather".into(),
            voice: opentone_runtime::StateVoice::Bed("ambience".into()),
            states: vec![
                opentone_runtime::NamedState {
                    name: "rain".into(),
                    cue: Some((0, rain)),
                },
                opentone_runtime::NamedState {
                    name: "storm".into(),
                    cue: Some((0, 1)),
                },
                opentone_runtime::NamedState {
                    name: "clear".into(),
                    cue: None,
                },
            ],
        },
    );
    rig.block();
    rig.send(EngineMessage::Play);
    rig.block();
    rig.handle.set_state("Weather", "rain");
    rig.block();
    let out = left(&rig.block());
    assert_eq!(out[10], 0.625, "music and rain");
    let bed = *rig.handle.voices().keys().next().unwrap();
    assert!(
        rig.handle.playhead(bed).is_some_and(|p| p > 0),
        "its playhead is reported"
    );
    rig.handle.set_state("Weather", "storm");
    rig.block();
    let out = left(&rig.block());
    assert!(
        out[10] > 0.5 && out[10] != 0.625,
        "the bed changed cue: {}",
        out[10]
    );
    assert_eq!(
        rig.handle.voices().keys().copied().collect::<Vec<_>>(),
        [bed]
    );
    rig.handle.set_state("Weather", "clear");
    rig.block();
    rig.block();
    assert!(rig.handle.voices().is_empty(), "the bed stopped");
}

#[test]
fn a_bed_changing_to_a_cue_deleted_meanwhile_stops() {
    let mut rig = two_cue_rig(0);
    let rain = add_cue(
        &mut rig,
        "Rain",
        dc_clip(1, 10 * SR as usize, 0.125),
        10 * SR as u64,
    );
    let state = |name: &str, cue| opentone_runtime::NamedState {
        name: name.into(),
        cue: Some(cue),
    };
    state_group(
        &mut rig,
        0,
        opentone_runtime::StateGroup {
            name: "Weather".into(),
            voice: opentone_runtime::StateVoice::Bed("ambience".into()),
            states: vec![state("rain", (0, rain)), state("storm", (0, 1))],
        },
    );
    rig.block();
    rig.send(EngineMessage::Play);
    rig.block();
    rig.handle.set_state("Weather", "rain");
    rig.block();
    assert_eq!(left(&rig.block())[10], 0.625, "music and rain");
    // The bed sets off for the storm cue, which is deleted before it gets there.
    rig.handle.set_state("Weather", "storm");
    rig.send(EngineMessage::DeleteCue {
        bank_id: 0,
        cue_id: 1,
    });
    assert!(
        rig.handle.voices().is_empty(),
        "no voice listed under a cue gone"
    );
    rig.render(SR as usize);
    let out = left(&rig.block());
    assert_eq!(out[10], 0.5, "the music alone, the bed faded out");
}

#[test]
fn labels_set_parameters_by_name() {
    let mut rig = conditional_rig(serde_json::json!({
        "default_clip": 0,
        "rules": [{"target_clip": 1, "predicate":
            {"kind": "ExternalParamCmp", "key": "tension", "op": "Gt", "value": 0.5}}]
    }));
    rig.send(EngineMessage::SetParameterLabels {
        name: "tension".into(),
        labels: vec![("calm".into(), 0.0), ("tense".into(), 1.0)],
    });
    let info = rig.last_session().unwrap();
    assert_eq!(info.parameters[0].labels.len(), 2);
    rig.send(EngineMessage::Play);
    rig.handle.set_parameter_label("tension", "tense");
    assert_eq!(rig.handle.parameter("tension"), 1.0);
    assert_eq!(left(&rig.block())[100], 0.5);
    rig.handle.set_parameter_label("tension", "furious"); // no such label
    assert_eq!(rig.handle.parameter("tension"), 1.0);
    rig.handle.set_parameter_label("tension", "calm");
    assert_eq!(left(&rig.block())[100], 0.25);
}

#[test]
fn elements_are_found_by_name_with_the_clips_they_chose() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, SR as u64);
    rig.add_clip(0, dc_clip(1, 1000, 0.5));
    rig.send(EngineMessage::RenameElementInCue {
        bank_id: 0,
        cue_id: 0,
        element_id: 0,
        new_name: "Drums".into(),
    });
    rig.send(EngineMessage::Play);
    rig.block();
    let id = rig.handle.find_element(0, 0, "Drums");
    assert_eq!(id, Some(0));
    assert_eq!(rig.handle.find_element(0, 0, "Bass"), None);
    assert_eq!(rig.handle.chosen_clips(0, 0, 0), ["test"]);
}

#[test]
fn ducking_dips_the_music_but_not_stingers() {
    let mut rig = two_cue_rig(0);
    let hit = add_cue(&mut rig, "Hit", dc_clip(1, SR as usize, 0.25), SR as u64);
    rig.send(EngineMessage::SetCueBus {
        bank_id: 0,
        cue_id: hit,
        bus: "SFX".into(),
    });
    // Down 6 dB over 10 ms, back over 20 ms.
    rig.send(EngineMessage::SetDucking {
        duck: opentone_runtime::Ducking {
            depth_db: -6.0,
            attack_ms: 10,
            release_ms: 20,
        },
    });
    rig.send(EngineMessage::Play);
    rig.block();
    rig.handle.duck();
    rig.handle.duck(); // nested
    rig.block();
    let ducked = 0.5 * 10f32.powf(-6.0 / 20.0);
    let out = left(&rig.block());
    assert!(
        (out[0] - ducked).abs() < 1e-4,
        "down after the attack: {}",
        out[0]
    );
    rig.handle.play_stinger(0, hit);
    let out = left(&rig.block());
    assert!(
        (out[10] - (ducked + 0.25)).abs() < 1e-4,
        "the stinger at full level"
    );
    rig.handle.unduck();
    let out = left(&rig.block());
    assert!(
        (out[10] - (ducked + 0.25)).abs() < 1e-4,
        "still ducked: one duck left"
    );
    rig.handle.unduck();
    rig.block();
    rig.block();
    let out = left(&rig.block());
    assert!((out[10] - 0.75).abs() < 1e-4, "back up: {}", out[10]);
    assert!(!rig.handle.is_ducked());
}

/// Add a tempo marker to cue `cue_id` of bank 0.
fn tempo(rig: &mut Rig, cue_id: u64, position: u64, bpm: f64, beats_per_bar: u32) {
    rig.send(EngineMessage::AddTempoMarker {
        bank_id: 0,
        cue_id,
        position,
        bpm,
        beats_per_bar,
        beat_unit: 4,
    });
}

#[test]
fn a_remembering_shuffled_stinger_plays_every_variation_before_any_again() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, 10 * SR as u64);
    rig.add_clip(0, dc_clip(1, 10 * SR as usize, 0.5));
    let hit = add_cue(&mut rig, "Hit", dc_clip(1, 100, 0.1), 100);
    rig.send(EngineMessage::SetElementTypeInCue {
        bank_id: 0,
        cue_id: hit,
        element_id: 0,
        element_type: ElementType::Random,
    });
    for level in [0.2, 0.3, 0.4] {
        rig.send(EngineMessage::AddClip {
            bank_id: 0,
            cue_id: hit,
            element_id: 0,
            clip: dc_clip(1, 100, level),
        });
    }
    rig.send(EngineMessage::SetElementBehaviorParams {
        bank_id: 0,
        cue_id: hit,
        element_id: 0,
        params: Some(serde_json::json!({ "shuffle": true, "remember": true })),
    });
    rig.block();
    rig.send(EngineMessage::Play);
    let mut levels = Vec::new();
    for _ in 0..12 {
        rig.handle.play_stinger(0, hit);
        let out = left(&rig.block());
        levels.push(((out[50] - 0.5) * 10.0).round() as i32);
        rig.block();
    }
    for round in levels.chunks(4) {
        let mut sorted = round.to_vec();
        sorted.sort();
        assert_eq!(sorted, [1, 2, 3, 4], "each stinger a new voice: {levels:?}");
    }
}

/// A cue with one remembering Random element at [1024, 2048) of clips at levels 0.1, 0.2 and
/// 0.3, never choosing the clip it chose last; played into the element and stopped, so its
/// history is remembered. Returns the rig and the level it played.
fn remembered_random() -> (Rig, f32) {
    let mut rig = Rig::new().with_element(ElementType::Random, 1024, 1024);
    for level in [0.1, 0.2, 0.3] {
        rig.add_clip(0, dc_clip(1, 1024, level));
    }
    rig.send(EngineMessage::SetElementBehaviorParams {
        bank_id: 0,
        cue_id: 0,
        element_id: 0,
        params: Some(serde_json::json!({ "remember": true, "avoid_last": 1 })),
    });
    rig.send(EngineMessage::Play);
    rig.render(1024);
    let level = left(&rig.block())[100];
    rig.send(EngineMessage::Stop);
    rig.block();
    (rig, level)
}

#[test]
fn a_remembered_history_carries_on_from_the_next_play_s_first_pass() {
    let (mut rig, first) = remembered_random();
    rig.send(EngineMessage::Play);
    rig.block();
    assert_eq!(rig.activity(0), (0, 0), "not entered yet");
    // Landing inside it before its first pass starts that pass, avoiding the last clip.
    rig.send(EngineMessage::Seek(1200));
    let level = left(&rig.block())[100];
    assert!((level - first).abs() > 0.05, "{first} again");
    assert_eq!(rig.activity(0).0, 1, "the first pass of this play");
}

#[test]
fn a_remembered_history_is_not_carried_into_an_element_no_longer_random() {
    let (mut rig, _) = remembered_random();
    rig.send(EngineMessage::SetElementTypeInCue {
        bank_id: 0,
        cue_id: 0,
        element_id: 0,
        element_type: ElementType::Sequential,
    });
    rig.send(EngineMessage::Play);
    rig.render(1024);
    let level = left(&rig.block())[100];
    assert!(
        (level - 0.1).abs() < 1e-6,
        "starts on its first clip: {level}"
    );
}

#[test]
fn linked_elements_share_their_contents_until_unlinked() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, 1000);
    rig.add_clip(0, dc_clip(1, 1000, 0.25));
    rig.frame();
    rig.send(EngineMessage::DuplicateElementInCue {
        bank_id: 0,
        cue_id: 0,
        element_id: 0,
        offset_samples: Some(5000),
        linked: true,
    });
    rig.frame();
    let elements = |rig: &mut Rig| {
        rig.last_session().unwrap().banks[0].cue_infos[0].layers[0]
            .elements
            .clone()
    };
    let both = elements(&mut rig);
    assert_eq!(both.len(), 2);
    assert!(both[0].link.is_some() && both[0].link == both[1].link);
    assert_eq!(both[1].name, both[0].name, "a link keeps the name");
    assert_eq!(both[1].start_time_samples, 5000, "but has its own place");

    // A clip added to one appears in the other, with its own ID.
    rig.add_clip(0, dc_clip(1, 500, 0.5));
    rig.frame();
    let after = elements(&mut rig);
    assert_eq!(after[1].clips.len(), 2);
    assert_ne!(after[1].clips[1].id, after[0].clips[1].id);
    // A gain set on the copy's clip reaches the original's.
    rig.send(EngineMessage::SetClipGain {
        clip_id: after[1].clips[0].id,
        gain_db: -6.0,
    });
    rig.frame();
    let after = elements(&mut rig);
    assert_eq!(after[0].clips[0].gain_db, -6.0);
    rig.send(EngineMessage::Play);
    let out = left(&rig.render(6000));
    assert_eq!(out[100], out[5100], "both play the same");

    // One undo takes the edit back from both.
    rig.send(EngineMessage::Undo);
    let undone = elements(&mut rig);
    assert_eq!(undone[0].clips[0].gain_db, 0.0);
    assert_eq!(undone[1].clips[0].gain_db, 0.0);
    rig.frame();

    // Unlinked, edits stay where they are made; the lone survivor drops its link.
    rig.send(EngineMessage::UnlinkElement {
        bank_id: 0,
        cue_id: 0,
        element_id: 1,
    });
    rig.frame();
    rig.add_clip(0, dc_clip(1, 200, 0.5));
    rig.frame();
    let apart = elements(&mut rig);
    assert_eq!((apart[0].clips.len(), apart[1].clips.len()), (3, 2));
    assert_eq!((apart[0].link, apart[1].link), (None, None));
}

#[test]
fn moving_a_clip_into_a_linked_copy_moves_it_within_both() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, 1000);
    rig.add_clip(0, dc_clip(1, 1000, 0.25));
    rig.add_clip(0, dc_clip(1, 500, 0.5));
    rig.send(EngineMessage::DuplicateElementInCue {
        bank_id: 0,
        cue_id: 0,
        element_id: 0,
        offset_samples: Some(5000),
        linked: true,
    });
    rig.frame();
    let elements = |rig: &mut Rig| {
        rig.last_session().unwrap().banks[0].cue_infos[0].layers[0]
            .elements
            .clone()
    };
    let before = elements(&mut rig);
    let moved = before[0].clips[1].id;
    rig.send(EngineMessage::MoveClip {
        clip_id: moved,
        new_element_offset_samples: 300,
        new_element_id: before[1].id,
    });
    rig.frame();
    let after = elements(&mut rig);
    for element in &after {
        assert_eq!(element.clips.len(), 2, "{element:?}");
        let offsets: Vec<u64> = element
            .clips
            .iter()
            .map(|c| c.element_offset_samples)
            .collect();
        assert!(offsets.contains(&300), "{offsets:?}");
    }
    assert!(after[0].clips.iter().any(|c| c.id == moved));
    assert_eq!(after[0].link, after[1].link);
}

#[test]
fn an_added_bank_keeps_its_links_to_itself() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, 1000);
    rig.add_clip(0, dc_clip(1, 1000, 0.25));
    rig.send(EngineMessage::DuplicateElementInCue {
        bank_id: 0,
        cue_id: 0,
        element_id: 0,
        offset_samples: Some(5000),
        linked: true,
    });
    // The bank again, as if saved and imported: its elements carry the same link IDs.
    let copy = rig.handle.session().get_bank(0).unwrap().clone();
    rig.send(EngineMessage::AddBank(Box::new(copy)));
    let session = rig.handle.session();
    let links = |bank: u64| -> Vec<Option<u64>> {
        session.get_bank(bank).unwrap().cues[&0].layers[0]
            .elements
            .iter()
            .map(|e| e.link)
            .collect()
    };
    let (original, imported) = (links(0), links(1));
    assert!(
        imported[0].is_some() && imported[0] == imported[1],
        "{imported:?}"
    );
    assert!(
        !original.contains(&imported[0]),
        "{original:?} {imported:?}"
    );
    rig.send(EngineMessage::RenameElementInCue {
        bank_id: 1,
        cue_id: 0,
        element_id: 0,
        new_name: "Imported".into(),
    });
    let session = rig.handle.session();
    let names = |bank: u64| -> Vec<String> {
        session.get_bank(bank).unwrap().cues[&0].layers[0]
            .elements
            .iter()
            .map(|e| e.name.clone())
            .collect()
    };
    assert_eq!(names(1), ["Imported", "Imported"]);
    assert!(!names(0).contains(&"Imported".to_string()));
}

#[test]
fn a_change_of_cue_on_the_next_bar_lands_on_the_bar_line() {
    let mut rig = two_cue_rig(0);
    // 1440 BPM: a beat every 2000 frames, a bar of four every 8000.
    tempo(&mut rig, 0, 0, 1440.0, 4);
    transition(
        &mut rig,
        0,
        opentone_runtime::ExitAt::NextBar,
        opentone_runtime::EnterAt::Start,
    );
    rig.send(EngineMessage::Play);
    rig.block(); // frames 0 to 512
    rig.handle.transition_to(0, 1);
    let out = play_frames(&mut rig, 9000 - 512);
    let at = |frame: usize| out[frame - 512];
    assert_eq!(at(7999), 0.5, "the old cue plays to the bar line");
    assert_eq!(frame_of(at(8000)), 0, "the new cue starts on it");

    // On the next beat instead: from frame 9000, the beat at 10000.
    let mut rig = two_cue_rig(0);
    tempo(&mut rig, 0, 0, 1440.0, 4);
    transition(
        &mut rig,
        0,
        opentone_runtime::ExitAt::NextBeat,
        opentone_runtime::EnterAt::Start,
    );
    rig.send(EngineMessage::Play);
    play_frames(&mut rig, 2560);
    rig.handle.transition_to(0, 1);
    let out = play_frames(&mut rig, 5000 - 2560);
    assert_eq!(out[3999 - 2560], 0.5);
    assert_eq!(frame_of(out[4000 - 2560]), 0, "on the beat at 4000");
}

#[test]
fn a_stinger_on_the_next_beat_starts_on_the_beat() {
    let mut rig = two_cue_rig(0);
    tempo(&mut rig, 0, 1000, 1440.0, 4);
    let hit = add_cue(&mut rig, "Hit", dc_clip(1, 500, 0.25), 500);
    rig.send(EngineMessage::SetCueStinger {
        bank_id: 0,
        cue_id: hit,
        stinger: opentone_runtime::StingerSettings {
            at: opentone_runtime::StingerAt::NextBeat,
            not_within_ms: 0,
        },
    });
    rig.send(EngineMessage::Play);
    rig.block(); // frames 0 to 512
    rig.handle.play_stinger(0, hit);
    let out = play_frames(&mut rig, 1600 - 512);
    assert_eq!(out[999 - 512], 0.5, "it waits for the beat");
    assert_eq!(out[1000 - 512], 0.75, "the first beat, at the tempo marker");
}

#[test]
fn beats_are_reported_with_their_bar_and_beat() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, SR as u64);
    rig.add_clip(0, dc_clip(1, SR as usize, 0.5));
    // 3/4 at 1440 BPM from frame 1000: beats every 2000.
    tempo(&mut rig, 0, 1000, 1440.0, 3);
    rig.block();
    rig.events.clear();
    rig.send(EngineMessage::Play);
    play_frames(&mut rig, 8000);
    let beats = events_of(&rig, |e| match e {
        UIEvent::Beat {
            voice: opentone_runtime::MAIN_VOICE,
            bar,
            beat,
            position,
            ..
        } => Some((*bar, *beat, *position)),
        _ => None,
    });
    assert_eq!(
        beats,
        [(1, 1, 1000), (1, 2, 3000), (1, 3, 5000), (2, 1, 7000)]
    );
}

#[test]
fn a_jump_region_can_jump_on_its_next_bar() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, SR as u64);
    rig.add_clip(0, ramp_clip(SR as usize));
    tempo(&mut rig, 0, 0, 1440.0, 4); // bars every 8000
    rig.send(EngineMessage::AddJump {
        bank_id: 0,
        cue_id: 0,
        start: 1000,
        end: 9500,
    });
    let mut jump = rig
        .handle
        .session()
        .get_bank(0)
        .unwrap()
        .get_cue(0)
        .unwrap()
        .jumps[0]
        .clone();
    jump.at = opentone_runtime::JumpAt::NextBar;
    rig.send(EngineMessage::SetJump {
        bank_id: 0,
        cue_id: 0,
        jump,
    });
    rig.send(EngineMessage::Play);
    let out = play_frames(&mut rig, 15_000);
    let frames: Vec<i64> = out.iter().map(|&s| frame_of(s)).collect();
    let expected: Vec<i64> = (0..8000).chain(1000..8000).collect();
    assert_eq!(
        frames, expected,
        "back to the region's start from the bar line"
    );
}

/// A sine of `hz` lasting `frames`.
fn sine_clip(hz: f32, frames: usize) -> Clip {
    let wave = (0..frames)
        .map(|i| (2.0 * std::f32::consts::PI * hz * i as f32 / SR as f32).sin() * 0.5)
        .collect();
    Clip::new(audio(vec![wave]), 0)
}

fn rms(buf: &[f32]) -> f32 {
    (buf.iter().map(|s| s * s).sum::<f32>() / buf.len().max(1) as f32).sqrt()
}

fn set_effects(rig: &mut Rig, effects: Vec<opentone_runtime::Effect>) {
    rig.send(EngineMessage::SetLayerEffects {
        bank_id: 0,
        cue_id: 0,
        layer_id: 0,
        effects,
    });
}

#[test]
fn a_low_pass_cuts_highs_and_can_follow_a_parameter() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, 4 * SR as u64);
    rig.add_clip(0, sine_clip(5000.0, 4 * SR as usize));
    rig.send(EngineMessage::Play);
    let dry = rms(&play_frames(&mut rig, 9600)[4800..]);
    let mut low_pass = opentone_runtime::Effect::new(opentone_runtime::EffectKind::LowPass {
        cutoff_hz: 200.0,
        q: 0.707,
    });
    set_effects(&mut rig, vec![low_pass.clone()]);
    let wet = rms(&play_frames(&mut rig, 9600)[4800..]);
    let db = 20.0 * (wet / dry).log10();
    assert!(
        db < -40.0,
        "a 5 kHz sine through a 200 Hz low-pass: {db} dB"
    );

    // Following a parameter, the filter opens as it rises.
    low_pass.follow.push(opentone_runtime::Follow {
        setting: "cutoff_hz".into(),
        parameter: "open".into(),
        points: vec![(0.0, 200.0), (1.0, 20_000.0)],
    });
    set_effects(&mut rig, vec![low_pass]);
    rig.handle.set_parameter("open", 1.0);
    let open = rms(&play_frames(&mut rig, 9600)[4800..]);
    let db = 20.0 * (open / dry).log10();
    assert!(db > -1.0, "opened to 20 kHz: {db} dB");
}

#[test]
fn a_delay_echoes_after_its_time() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, SR as u64);
    let mut impulse = vec![0.0; 100];
    impulse[0] = 1.0;
    rig.add_clip(0, Clip::new(audio(vec![impulse]), 0));
    set_effects(
        &mut rig,
        vec![opentone_runtime::Effect::new(
            opentone_runtime::EffectKind::Delay {
                time_ms: 100.0,
                feedback: 0.5,
                mix: 0.5,
            },
        )],
    );
    rig.block();
    rig.send(EngineMessage::Play);
    let out = play_frames(&mut rig, 12_000);
    assert_eq!(out[0], 0.5, "the dry impulse, at half");
    assert!((out[4800] - 0.5).abs() < 1e-6, "the echo after 100 ms");
    assert!(
        (out[9600] - 0.25).abs() < 1e-6,
        "and again, fed back by half"
    );
    assert!(out[1..4800].iter().all(|&s| s == 0.0));
}

#[test]
fn a_layer_muted_and_brought_back_does_not_play_an_echo_held_meanwhile() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, SR as u64);
    let mut impulse = vec![0.0; 100];
    impulse[0] = 1.0;
    rig.add_clip(0, Clip::new(audio(vec![impulse]), 0));
    set_effects(
        &mut rig,
        vec![opentone_runtime::Effect::new(
            opentone_runtime::EffectKind::Delay {
                time_ms: 100.0,
                feedback: 0.5,
                mix: 0.5,
            },
        )],
    );
    rig.block();
    rig.send(EngineMessage::Play);
    // Muted 10 ms in, before the echo (due at 100 ms) comes round: it is cut with the
    // layer, whose gain glides to nothing within 60 ms. Brought back at 93 ms.
    play_frames(&mut rig, 480);
    rig.set_layer_mix(0, 1.0, 0.0, true, false);
    play_frames(&mut rig, 4000);
    rig.set_layer_mix(0, 1.0, 0.0, false, false);
    let after = play_frames(&mut rig, 12_000);
    let loudest = after.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    assert!(
        loudest < 1e-6,
        "an echo held while muted came out: {loudest}"
    );
}

#[test]
fn a_reverb_tail_outlasts_its_clip_and_an_edit() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, SR as u64);
    rig.add_clip(0, sine_clip(440.0, 2400));
    set_effects(
        &mut rig,
        vec![opentone_runtime::Effect::new(
            opentone_runtime::EffectKind::Reverb {
                size: 0.8,
                damping: 0.3,
                mix: 0.5,
            },
        )],
    );
    rig.block();
    rig.send(EngineMessage::Play);
    let out = play_frames(&mut rig, 12_288);
    let before = rms(&out[11_776..]);
    assert!(
        before > 1e-3,
        "still ringing 200 ms after the clip: {before}"
    );
    // An edit to the cue rebuilds its graph; the tail rings on through it.
    rig.send(EngineMessage::AddMarker {
        bank_id: 0,
        cue_id: 0,
        name: "m".into(),
        position: 40_000,
    });
    let after = rms(&play_frames(&mut rig, 512));
    assert!(
        after > before * 0.5,
        "the tail carries on through the edit: {before} then {after}"
    );
}

#[test]
fn loop_end_and_cue_end_exit_on_time_when_fade_exceeds_remaining() {
    // Looping cue with LoopEnd exit and 500 ms fade (24_000 frames), requested 8_000 frames
    // before loop_end (48_000): must hand over at 48_000, not play another full loop.
    let mut rig = two_cue_rig(0);
    rig.set_loop(0, 48_000);
    rig.send(EngineMessage::SetCueLeave {
        bank_id: 0,
        cue_id: 0,
        leave: opentone_runtime::Leave {
            exit: opentone_runtime::ExitAt::LoopEnd,
            fade_out_ms: Some(500),
            tail_ms: 0,
            ..Default::default()
        },
    });
    rig.send(EngineMessage::Play);
    let _ = rig.render(40_000);
    rig.handle.transition_to(0, 1);
    let out = play_frames(&mut rig, 10_000);
    assert_eq!(
        frame_of(out[8_000]),
        0,
        "hands over at loop_end (48_000), not a full loop later"
    );
    assert_eq!(rig.handle.active_cue(), Some((0, 1)));

    // Non-looping cue with CueEnd exit and fade longer than remaining time: must hand over at
    // cue_end (10_000), not after extra silence.
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, 10_000);
    rig.add_clip(0, dc_clip(1, 10_000, 0.5));
    let second = add_cue(&mut rig, "Second", ramp_clip(20_000), 20_000);
    rig.send(EngineMessage::SetCueLeave {
        bank_id: 0,
        cue_id: 0,
        leave: opentone_runtime::Leave {
            exit: opentone_runtime::ExitAt::CueEnd,
            fade_out_ms: Some(500),
            tail_ms: 0,
            ..Default::default()
        },
    });
    rig.send(EngineMessage::Play);
    let _ = rig.render(8_000);
    rig.handle.transition_to(0, second);
    let out = play_frames(&mut rig, 4_000);
    assert_eq!(
        frame_of(out[2_000]),
        0,
        "hands over at cue_end (10_000), not after fade_out_ms"
    );
    assert_eq!(rig.handle.active_cue(), Some((0, second)));
}

#[test]
fn exit_at_next_marker_wraps_across_loop_end_and_matches_loop_start() {
    // Marker at 12_000 inside loop (0, 48_000); transition requested at 20_000 (past marker).
    // Must wrap around loop_end (48_000 -> 0) and hand over at 12_000, not hard-cut at 48_000.
    let mut rig = two_cue_rig(0);
    rig.set_loop(0, 48_000);
    marker(&mut rig, 0, "exit", 12_000);
    rig.send(EngineMessage::SetCueLeave {
        bank_id: 0,
        cue_id: 0,
        leave: opentone_runtime::Leave {
            exit: opentone_runtime::ExitAt::NextMarker {
                named: Some("exit".into()),
            },
            fade_out_ms: Some(100),
            tail_ms: 0,
            ..Default::default()
        },
    });
    rig.send(EngineMessage::Play);
    let _ = rig.render(20_000);
    rig.handle.transition_to(0, 1);
    // 28_000 frames to loop_end + 12_000 frames to marker = 40_000 frames away.
    let out = play_frames(&mut rig, 42_000);
    assert_eq!(
        out[28_500], 0.5,
        "old cue is still playing after wrapping past loop_end"
    );
    assert_eq!(
        frame_of(out[40_000]),
        0,
        "hands over at marker 12_000 after wrapping"
    );

    // Marker right at loop_start (0): both transitions and stingers must wait for the wrap to 0.
    let mut rig = two_cue_rig(0);
    rig.set_loop(0, 24_000);
    marker(&mut rig, 0, "downbeat", 0);
    transition(
        &mut rig,
        0,
        opentone_runtime::ExitAt::NextMarker {
            named: Some("downbeat".into()),
        },
        opentone_runtime::EnterAt::Start,
    );
    let hit = add_cue(&mut rig, "Hit", dc_clip(1, 500, 0.25), 500);
    rig.send(EngineMessage::SetCueStinger {
        bank_id: 0,
        cue_id: hit,
        stinger: opentone_runtime::StingerSettings {
            at: opentone_runtime::StingerAt::NextMarker {
                named: Some("downbeat".into()),
            },
            not_within_ms: 0,
        },
    });
    rig.send(EngineMessage::Play);
    let _ = rig.render(10_000);
    rig.handle.play_stinger(0, hit);
    let out = play_frames(&mut rig, 15_000);
    assert_eq!(out[13_999], 0.5, "stinger waits for marker at loop_start");
    assert_eq!(out[14_000], 0.75, "stinger fires right at loop_start wrap");

    // And transition waits for marker at loop_start too.
    let _ = rig.render(4_000); // now at playhead 5_360? Wait: play_frames(15_000) rendered 30*512=15_360 -> playhead 1_360!
    // Use exact render to reach playhead 5_000:
    rig.send(EngineMessage::Seek(5_000));
    rig.handle.transition_to(0, 1);
    let out = play_frames(&mut rig, 20_000);
    assert_eq!(out[18_999], 0.5, "transition waits for loop_start marker");
    assert_eq!(frame_of(out[19_000]), 0, "hands over at loop_start wrap");
}

#[test]
fn added_bank_remaps_intra_bank_rules_and_drops_foreign_rules() {
    let mut rig = two_cue_rig(0);
    let bridge = add_cue(&mut rig, "Bridge", dc_clip(1, 1000, 0.25), 1000);
    rig.send(EngineMessage::CreateBank {
        name: "Other".into(),
        load_priority: LoadPriority::Essential,
    });
    rig.send(EngineMessage::CreateCue {
        bank_id: 1,
        name: "OtherCue".into(),
    });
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
            bridge: Some((0, bridge)),
        },
    });
    rig.send(EngineMessage::AddCueRule {
        bank_id: 0,
        cue_id: 0,
        to: (1, 0),
    });
    let imported = rig.handle.session().get_bank(0).unwrap().clone();
    rig.send(EngineMessage::AddBank(Box::new(imported)));
    // Bank 0 and Bank 1 already existed, so the imported bank gets BankId = 2.
    let new_bank = rig.handle.session().get_bank(2).unwrap();
    let rules = &new_bank.get_cue(0).unwrap().rules;
    assert_eq!(rules.len(), 1, "foreign-bank rule dropped");
    assert_eq!(rules[0].to, (2, 1), "intra-bank target remapped to bank 2");
    assert_eq!(
        rules[0].bridge,
        Some((2, bridge)),
        "intra-bank bridge remapped to bank 2"
    );
}

#[test]
fn moving_a_clip_within_its_element_keeps_clip_indices_in_order() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, 10_000);
    rig.add_clip(0, dc_clip(1, 1000, 0.25));
    rig.add_clip(0, dc_clip(1, 1000, 0.75));
    rig.block();
    let ids_before: Vec<u64> = rig.handle.session().get_bank(0).unwrap().cues[&0].layers[0]
        .elements[0]
        .clips
        .iter()
        .map(|c| c.id)
        .collect();
    assert_eq!(ids_before.len(), 2);

    rig.send(EngineMessage::MoveClip {
        clip_id: ids_before[0],
        new_element_offset_samples: 500,
        new_element_id: 0,
    });
    let clips_after =
        &rig.handle.session().get_bank(0).unwrap().cues[&0].layers[0].elements[0].clips;
    let ids_after: Vec<u64> = clips_after.iter().map(|c| c.id).collect();
    assert_eq!(ids_after, ids_before, "clip order did not scramble");
    assert_eq!(clips_after[0].element_offset_samples, 500);
}

#[test]
fn linked_edits_across_loaded_and_unloaded_banks_keep_audio_state_valid() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, 4000);
    rig.add_clip(0, dc_clip(1, 4000, 0.5));
    rig.send(EngineMessage::CreateBank {
        name: "Bank 2".into(),
        load_priority: LoadPriority::Essential,
    });
    rig.send(EngineMessage::CreateCue {
        bank_id: 1,
        name: "Cue 2".into(),
    });
    let source = rig.handle.session().get_bank(0).unwrap().cues[&0].layers[0].elements[0].clone();
    rig.send(EngineMessage::PasteElements {
        bank_id: 1,
        cue_id: 0,
        elements: vec![opentone_runtime::PastedElement {
            track: 0,
            start_time_samples: 0,
            element: source,
            link_to: Some((0, 0, 0)),
        }],
    });
    rig.send(EngineMessage::UnloadBank(1));
    assert!(!rig.handle.session().get_bank(1).unwrap().is_loaded);
    assert_eq!(rig.handle.session().get_bank(1).unwrap().memory_usage(), 0);

    // Editing the linked element in the unloaded bank must NOT strip audio from bank 0.
    rig.send(EngineMessage::RenameElementInCue {
        bank_id: 1,
        cue_id: 0,
        element_id: 0,
        new_name: "Renamed".into(),
    });
    assert!(
        rig.handle.session().get_bank(0).unwrap().cues[&0].layers[0].elements[0].clips[0]
            .data
            .is_some(),
        "loaded bank kept its audio"
    );
    assert_eq!(
        rig.handle.session().get_bank(1).unwrap().memory_usage(),
        0,
        "unloaded bank stays unloaded"
    );

    // Editing in the loaded bank must NOT leak audio memory into the unloaded bank.
    rig.send(EngineMessage::RenameElementInCue {
        bank_id: 0,
        cue_id: 0,
        element_id: 0,
        new_name: "Again".into(),
    });
    assert_eq!(
        rig.handle.session().get_bank(1).unwrap().memory_usage(),
        0,
        "unloaded bank still holds no audio"
    );
}

#[test]
fn setting_ducking_depth_to_zero_while_ducked_releases_and_reengages_cleanly() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, 2 * SR as u64);
    rig.add_clip(0, dc_clip(1, 2 * SR as usize, 1.0));
    rig.send(EngineMessage::SetDucking {
        duck: opentone_runtime::Ducking {
            depth_db: -12.0,
            attack_ms: 10,
            release_ms: 10,
        },
    });
    rig.send(EngineMessage::Play);
    rig.handle.duck();
    let ducked = play_frames(&mut rig, 2048);
    assert!(*ducked.last().unwrap() < 0.3, "ducked down to ~-12 dB");

    // Raise depth to 0 dB while still ducked: gain must recover back to 1.0, not wedge.
    rig.send(EngineMessage::SetDucking {
        duck: opentone_runtime::Ducking {
            depth_db: 0.0,
            attack_ms: 10,
            release_ms: 10,
        },
    });
    let recovered = play_frames(&mut rig, 2048);
    assert!(
        (*recovered.last().unwrap() - 1.0).abs() < 1e-3,
        "recovered to 1.0: {}",
        recovered.last().unwrap()
    );

    // Lower depth back to -12 dB while still ducked: must duck again.
    rig.send(EngineMessage::SetDucking {
        duck: opentone_runtime::Ducking {
            depth_db: -12.0,
            attack_ms: 10,
            release_ms: 10,
        },
    });
    let reducked = play_frames(&mut rig, 2048);
    assert!(
        *reducked.last().unwrap() < 0.3,
        "re-engaged ducking: {}",
        reducked.last().unwrap()
    );
}

/// A bed's bridge that has played through and ended by the time the handle hears it began
/// leaves the bed ended: the change on from it does not start the bed again.
#[test]
fn a_bed_whose_bridge_ended_unheard_stays_ended() {
    let mut rig = two_cue_rig(0);
    let bridge = add_cue(&mut rig, "Bridge", dc_clip(1, 100, 0.25), 100);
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
            leave: Some(opentone_runtime::Leave {
                exit: opentone_runtime::ExitAt::Now,
                fade_out_ms: Some(0),
                ..Default::default()
            }),
            enter: None,
            bridge: Some((0, bridge)),
        },
    });
    rig.block();
    let bed = rig.handle.play_alongside(0, 0);
    rig.block();
    rig.handle.transition_voice(bed, 0, 1);
    // The bridge starts and ends within this render.
    rig.render(4 * BLOCK);
    let ended = rig
        .events
        .iter()
        .position(|e| matches!(e, UIEvent::VoiceEnded { voice } if *voice == bed))
        .expect("the bridge ends the bed");
    rig.render(4 * BLOCK);
    let after: Vec<_> = rig.events[ended + 1..]
        .iter()
        .filter(|e| match e {
            UIEvent::VoiceStarted { voice, .. }
            | UIEvent::CueChanged { voice, .. }
            | UIEvent::VoiceEnded { voice } => *voice == bed,
            _ => false,
        })
        .collect();
    assert!(after.is_empty(), "{after:?}");
}

/// With every voice slot taken and each voice waiting to change cue, paused, the audio
/// thread holds as much as it ever can; a stinger asked for then must not hold up the
/// commands behind it.
#[test]
fn a_full_engine_paused_still_takes_play() {
    let mut rig = two_cue_rig(0);
    // Far off, so every change waits.
    marker(&mut rig, 0, "exit", 9 * SR as u64);
    transition(
        &mut rig,
        0,
        opentone_runtime::ExitAt::NextMarker { named: None },
        opentone_runtime::EnterAt::Start,
    );
    rig.send(EngineMessage::Play);
    rig.block();
    let beds: Vec<_> = (1..opentone_runtime::engine::MAX_VOICES)
        .map(|_| rig.handle.play_alongside(0, 0))
        .collect();
    rig.block();
    rig.handle.transition_to(0, 1);
    for &bed in &beds {
        rig.handle.transition_voice(bed, 0, 1);
    }
    rig.block();
    rig.send(EngineMessage::Pause);
    rig.block();
    rig.handle.play_stinger(0, 1);
    rig.send(EngineMessage::Play);
    for _ in 0..10 {
        rig.block();
    }
    let out = left(&rig.block());
    assert!(out[0] > 0.0, "playing again");
}

#[test]
fn bridge_transition_keeps_rule_enter_and_caller_entry_for_destination() {
    let mut rig = two_cue_rig(0);
    let bridge = add_cue(&mut rig, "Bridge", dc_clip(1, 1000, 0.25), 1000);
    marker(&mut rig, 1, "chorus", 4000);
    marker(&mut rig, bridge, "chorus", 600);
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
            enter: Some(opentone_runtime::Enter {
                entry: opentone_runtime::EnterAt::Marker("chorus".into()),
                ..Default::default()
            }),
            bridge: Some((0, bridge)),
        },
    });
    rig.send(EngineMessage::Play);
    rig.block();
    rig.handle.transition_to(0, 1);
    let out = play_frames(&mut rig, 3000);
    // Bridge starts at 0 (not its "chorus" marker at 600), plays all 1000 frames.
    assert_eq!(out[0], 0.25, "bridge starts at 0");
    assert_eq!(out[999], 0.25, "bridge plays its full 1000 frames");
    // Destination cue 1 enters at its "chorus" marker (frame 4000) from rule.enter.
    assert_eq!(
        frame_of(out[1000]),
        4000,
        "destination cue enters at rule.enter's marker"
    );
}

#[test]
fn newly_started_voice_in_reused_lower_slot_renders_in_the_same_block() {
    let mut rig = two_cue_rig(0);
    // Put a short stinger in slot 0? First start a bed in slot 0? Actually main voice starts
    // in slot 0; move main voice to slot 1 by starting a bed first or by doing a handover!
    // Cue 0 (slot 0) hands over to Cue 1 (slot 1) with a 100-frame tail on slot 0.
    // During the next 512-frame block:
    //   - slot 0 (Cue 0 tail) ends at frame 100 -> frees slot 0 (rendered[0] == true).
    //   - slot 1 (Cue 1, now MAIN_VOICE) triggers a stinger at beat/marker frame 200 ->
    //     installs stinger into free slot 0!
    // Slot 0's new stinger MUST render frames 200..512 in that same block.
    rig.send(EngineMessage::SetCueLeave {
        bank_id: 0,
        cue_id: 0,
        leave: opentone_runtime::Leave {
            exit: opentone_runtime::ExitAt::Now,
            fade_out_ms: Some(0),
            tail_ms: 0,
            ..Default::default()
        },
    });
    marker(&mut rig, 1, "hit", 200);
    let stinger = add_cue(&mut rig, "Stinger", dc_clip(1, 500, 0.25), 500);
    rig.send(EngineMessage::SetCueStinger {
        bank_id: 0,
        cue_id: stinger,
        stinger: opentone_runtime::StingerSettings {
            at: opentone_runtime::StingerAt::NextMarker {
                named: Some("hit".into()),
            },
            not_within_ms: 0,
        },
    });
    // Give Cue 0 a 100-frame tail (2 ms ≈ 96 frames) so slot 0 finishes partway through block 1.
    rig.send(EngineMessage::SetCueLeave {
        bank_id: 0,
        cue_id: 0,
        leave: opentone_runtime::Leave {
            exit: opentone_runtime::ExitAt::Now,
            fade_out_ms: Some(0),
            tail_ms: 2,
            ..Default::default()
        },
    });
    rig.send(EngineMessage::Play);
    rig.handle.transition_to(0, 1);
    // Queue stinger on Cue 1 after Cue 1 takes MAIN_VOICE at frame 0? No, render 1 frame first?
    // Wait: let's hand over at frame 0 of a tiny 10-frame block, then queue stinger on Cue 1!
    let _ = rig.render(10);
    assert_eq!(rig.handle.active_cue(), Some((0, 1)));
    rig.handle.play_stinger(0, stinger);
    // In this 512-frame block: slot 0 (tail) ends at ~86 frames; slot 1 (Cue 1, at playhead 10)
    // hits marker "hit" at playhead 200 (190 frames into this block) and spawns stinger in slot 0.
    let block = left(&rig.block());
    // Cue 1 is a ramp (frame 200 ≈ 0.0004); stinger adds +0.25 starting at index 190.
    assert!(block[189] < 0.05, "before stinger marker: {}", block[189]);
    assert!(
        block[200] > 0.2,
        "stinger in reused slot 0 rendered in the same block: {}",
        block[200]
    );
}

#[test]
fn transition_handover_copies_parameter_updates_made_while_waiting() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, 10_000);
    rig.add_clip(0, dc_clip(1, 10_000, 0.5));
    marker(&mut rig, 0, "go", 2000);
    transition(
        &mut rig,
        0,
        opentone_runtime::ExitAt::NextMarker {
            named: Some("go".into()),
        },
        opentone_runtime::EnterAt::Start,
    );
    // Cue 1 has a Conditional element choosing clip 0 (0.2) vs clip 1 (0.8) on `intensity > 0.5`.
    rig.send(EngineMessage::CreateCue {
        bank_id: 0,
        name: "Second".into(),
    });
    rig.send(EngineMessage::AddLayerToCue {
        bank_id: 0,
        cue_id: 1,
    });
    rig.send(EngineMessage::AddElementToCue {
        bank_id: 0,
        cue_id: 1,
        layer_id: 0,
        element_type: ElementType::Conditional,
        name: "cond".into(),
        start_time_samples: 0,
        duration_samples: 10_000,
    });
    rig.send(EngineMessage::AddClip {
        bank_id: 0,
        cue_id: 1,
        element_id: 0,
        clip: dc_clip(1, 10_000, 0.2),
    });
    rig.send(EngineMessage::AddClip {
        bank_id: 0,
        cue_id: 1,
        element_id: 0,
        clip: dc_clip(1, 10_000, 0.8),
    });
    rig.send(EngineMessage::SetElementBehaviorParams {
        bank_id: 0,
        cue_id: 1,
        element_id: 0,
        params: Some(serde_json::json!({
            "strategy": "FirstMatch",
            "default_clip": 0,
            "rules": [{
                "target_clip": 1,
                "predicate": {
                    "kind": "ExternalParamCmp",
                    "key": "intensity",
                    "op": "Gt",
                    "value": 0.5
                }
            }]
        })),
    });
    // Also read `intensity` on Cue 0 so the audio thread tracks it on Cue 0's graph.
    rig.send(EngineMessage::SetLayerVolumeCurve {
        bank_id: 0,
        cue_id: 0,
        layer_id: 0,
        curve: Some(opentone_runtime::VolumeCurve::new(
            "intensity",
            [(0.0, 0.0), (1.0, 0.0)],
        )),
    });
    rig.handle.set_parameter("intensity", 0.0);
    rig.send(EngineMessage::Play);
    rig.block(); // 0..512
    // Queue transition while intensity == 0.0.
    rig.handle.transition_to(0, 1);
    rig.block(); // 512..1024
    // Raise intensity to 1.0 BEFORE the exit marker at 2000.
    rig.handle.set_parameter("intensity", 1.0);
    let out = play_frames(&mut rig, 2000);
    assert!(
        (out[1200] - 0.8).abs() < 1e-3,
        "entering cue received updated intensity=1.0: {}",
        out[1200]
    );
}

/// Markers in a pickup are the entering cue's lead-in, not yet the music; from the entry on
/// they are. That holds whichever voice slot the entering cue took: the first change below
/// starts it in a slot after the music's, the second (back) in one before.
#[test]
fn a_pickup_reports_its_markers_from_the_entry_on_whatever_slot_it_took() {
    let mut rig = two_cue_rig(0);
    // There and back: 0 leaves at 2000 for 1 at 700 (picked up from 300); 1 leaves at 3000
    // for 0 at 5000 (picked up from 4600). "lead" lies in each pickup, "after" just past
    // each entry, in the block of the change.
    for (name, position) in [
        ("exit", 2000),
        ("up", 4600),
        ("lead", 4800),
        ("in", 5000),
        ("after", 5020),
    ] {
        marker(&mut rig, 0, name, position);
    }
    for (name, position) in [
        ("up", 300),
        ("lead", 500),
        ("in", 700),
        ("after", 720),
        ("exit", 3000),
    ] {
        marker(&mut rig, 1, name, position);
    }
    for cue in [0, 1] {
        rig.send(EngineMessage::SetCueLeave {
            bank_id: 0,
            cue_id: cue,
            leave: opentone_runtime::Leave {
                exit: opentone_runtime::ExitAt::NextMarker {
                    named: Some("exit".into()),
                },
                ..Default::default()
            },
        });
        enter(
            &mut rig,
            cue,
            opentone_runtime::Enter {
                entry: opentone_runtime::EnterAt::Marker("in".into()),
                pickup_from: Some("up".into()),
                ..Default::default()
            },
        );
    }
    rig.block();
    rig.send(EngineMessage::Play);
    rig.block();
    rig.handle.transition_to(0, 1);
    play_frames(&mut rig, 2560 - 512);
    rig.handle.transition_to(0, 0);
    play_frames(&mut rig, 5120 - 2560);
    let reached = events_of(&rig, |e| match e {
        UIEvent::MarkerReached {
            voice: 0,
            cue_id,
            name,
            ..
        } => Some((*cue_id, name.clone())),
        _ => None,
    });
    let expected = [
        (0, "exit"),
        (1, "in"),
        (1, "after"),
        (1, "exit"),
        (0, "in"),
        (0, "after"),
    ]
    .map(|(cue, name)| (cue, name.to_string()));
    assert_eq!(reached, expected);
}

#[test]
fn deleting_the_active_cue_cancels_an_entering_pickup_voice() {
    let mut rig = two_cue_rig(0);
    marker(&mut rig, 0, "exit", 4000);
    marker(&mut rig, 1, "pickup", 0);
    marker(&mut rig, 1, "entry", 2000);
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
        cue_id: 1,
        enter: opentone_runtime::Enter {
            entry: opentone_runtime::EnterAt::Marker("entry".into()),
            pickup_from: Some("pickup".into()),
            ..Default::default()
        },
    });
    rig.send(EngineMessage::Play);
    rig.handle.transition_to(0, 1);
    // Advance into the pickup window (2000..4000): Cue 1 is now running as Role::Entering.
    play_frames(&mut rig, 2560);
    // Delete both cues so ClearGraph runs while Role::Entering is active.
    rig.send(EngineMessage::DeleteCue {
        bank_id: 0,
        cue_id: 0,
    });
    rig.send(EngineMessage::DeleteCue {
        bank_id: 0,
        cue_id: 1,
    });
    let after = play_frames(&mut rig, 1024);
    assert_eq!(
        peak(&after),
        0.0,
        "pickup voice stopped with the cleared cue, not orphaned"
    );
}

#[test]
fn jump_region_starting_mid_block_still_jumps_in_that_block() {
    let mut rig = Rig::new().with_element(ElementType::Sequential, 0, 10_000);
    rig.add_clip(0, ramp_clip(10_000));
    rig.send(EngineMessage::AddJump {
        bank_id: 0,
        cue_id: 0,
        start: 100,
        end: 300,
    });
    rig.send(EngineMessage::Play);
    // One 512-frame block starting at 0 completely spans [100, 300): must jump at 300 -> 100.
    let block = left(&rig.block());
    assert_eq!(frame_of(block[299]), 299);
    assert_eq!(
        frame_of(block[300]),
        100,
        "jumped back to region start 100 within the same 512-frame block"
    );
}

#[test]
fn stop_followed_by_set_state_before_poll_events_keeps_new_bed_tracked() {
    let mut rig = two_cue_rig(0);
    let rain = add_cue(&mut rig, "Rain", dc_clip(1, 20_000, 0.25), 20_000);
    rig.send(EngineMessage::AddStateGroup {
        name: "Weather".into(),
    });
    rig.send(EngineMessage::SetStateGroup {
        index: 0,
        group: opentone_runtime::StateGroup {
            name: "Weather".into(),
            voice: opentone_runtime::StateVoice::Bed("weather".into()),
            states: vec![
                opentone_runtime::NamedState {
                    name: "Rain".into(),
                    cue: Some((0, rain)),
                },
                opentone_runtime::NamedState {
                    name: "Off".into(),
                    cue: None,
                },
            ],
        },
    });
    rig.handle.set_state("Weather", "Rain");
    play_frames(&mut rig, 512);
    assert!(!rig.handle.voices().is_empty(), "bed is playing");

    // Stop and immediately re-activate the bed BEFORE poll_events().
    rig.handle.send(EngineMessage::Stop);
    rig.handle.set_state("Weather", "Rain");
    let during = play_frames(&mut rig, 512);
    assert!((during[100] - 0.25).abs() < 1e-3, "new bed plays");

    // Turning the bed Off must stop the new bed cleanly (not orphaned).
    rig.handle.set_state("Weather", "Off");
    let after = play_frames(&mut rig, 1024);
    assert_eq!(peak(&after), 0.0, "bed stopped cleanly via set_state Off");
}

#[test]
fn an_edit_of_the_cue_just_left_does_not_dip_the_music() {
    let mut rig = two_cue_rig(10); // 480 frames
    transition(
        &mut rig,
        0,
        opentone_runtime::ExitAt::Now,
        opentone_runtime::EnterAt::Start,
    );
    rig.send(EngineMessage::Play);
    rig.block();
    rig.handle.transition_to(0, 1);
    // The audio thread changes cue before the handle hears of it...
    let mut buf = vec![0.0f32; BLOCK * 2];
    rig.engine.process_block(&mut buf);
    // ...so this edit is of the cue no longer playing, and is dropped.
    rig.set_layer_mix(0, 0.9, 0.0, false, false);
    let out = play_frames(&mut rig, 2 * BLOCK);
    assert!(
        out.iter().all(|&s| s > 0.0),
        "the music faded out for an edit that does nothing"
    );
}

#[test]
fn a_waiting_stinger_starts_when_the_music_changes_cue_and_ends_when_it_stops() {
    let mut rig = two_cue_rig(0);
    marker(&mut rig, 0, "beat", 5000);
    transition(
        &mut rig,
        0,
        opentone_runtime::ExitAt::Now,
        opentone_runtime::EnterAt::Start,
    );
    let stinger = add_cue(&mut rig, "Hit", dc_clip(1, 500, 0.25), 500);
    rig.send(EngineMessage::SetCueStinger {
        bank_id: 0,
        cue_id: stinger,
        stinger: opentone_runtime::StingerSettings {
            at: opentone_runtime::StingerAt::NextMarker {
                named: Some("beat".into()),
            },
            not_within_ms: 0,
        },
    });
    rig.send(EngineMessage::Play);
    rig.block();
    let voice = rig.handle.play_stinger(0, stinger);
    rig.block();
    rig.events.clear();
    // The beat it waits for is the old cue's: it plays as the new cue starts.
    rig.handle.transition_to(0, 1);
    let out = play_frames(&mut rig, BLOCK);
    let started = events_of(&rig, |e| match e {
        UIEvent::VoiceStarted { voice: v, .. } if *v == voice => Some(()),
        _ => None,
    });
    assert_eq!(started.len(), 1, "it started with the new cue");
    assert!(out[100] > 0.25, "over the new cue: {}", out[100]);

    // Stopping refuses one still waiting.
    marker(&mut rig, 1, "beat", 50_000);
    let waiting = rig.handle.play_stinger(0, stinger);
    rig.block();
    rig.send(EngineMessage::Stop);
    rig.block();
    let ended = events_of(&rig, |e| match e {
        UIEvent::VoiceEnded { voice: v } if *v == waiting => Some(()),
        _ => None,
    });
    assert_eq!(ended.len(), 1, "refused at the stop");
}

#[test]
fn jump_conditions_count_as_parameters_read() {
    let mut rig = Rig::new();
    rig.send(EngineMessage::AddJump {
        bank_id: 0,
        cue_id: 0,
        start: 1000,
        end: 2000,
    });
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
        key: "progress".into(),
        op: opentone_runtime::CmpOp::Lt,
        value: 1.0,
    });
    rig.send(EngineMessage::SetJump {
        bank_id: 0,
        cue_id: 0,
        jump,
    });
    let session = rig.last_session().unwrap();
    let progress = session.parameters.iter().find(|p| p.name == "progress");
    assert!(
        progress.is_some_and(|p| p.is_read),
        "{:?}",
        session.parameters
    );
    rig.handle.set_parameter("progress", 0.5);
    assert_eq!(rig.handle.parameters_set().get("progress"), Some(&0.5));
}

#[test]
fn a_glide_no_longer_read_does_not_stick() {
    let mut rig = conditional_rig(serde_json::json!({
        "default_clip": 0,
        "rules": [{"target_clip": 1, "predicate":
            {"kind": "ExternalParamCmp", "key": "tension", "op": "Gt", "value": 0.5}}]
    }));
    rig.send(EngineMessage::DefineParameter {
        name: "tension".into(),
        definition: Some(ParameterDef::new(0.0, 0.0, 1.0).with_speed(0.1, 0.1)),
    });
    rig.send(EngineMessage::Play);
    rig.block();
    rig.handle.set_parameter("tension", 0.8);
    rig.block();
    assert!(rig.handle.parameter_now("tension") < 0.8, "gliding");
    // The rule goes: nothing reads the parameter, and nothing reports it again.
    rig.send(EngineMessage::SetElementBehaviorParams {
        bank_id: 0,
        cue_id: 0,
        element_id: 0,
        params: Some(serde_json::json!({"default_clip": 0, "rules": []})),
    });
    rig.block();
    assert_eq!(rig.handle.parameter_now("tension"), 0.8);
}

#[test]
fn a_change_of_cue_called_off_is_not_believed_when_reported() {
    let mut rig = two_cue_rig(0);
    transition(
        &mut rig,
        0,
        opentone_runtime::ExitAt::Now,
        opentone_runtime::EnterAt::Start,
    );
    rig.send(EngineMessage::CreateCue {
        bank_id: 0,
        name: "Third".into(),
    });
    rig.send(EngineMessage::Play);
    rig.block();
    rig.handle.transition_to(0, 1);
    // The audio thread makes the change before the handle hears of it...
    let mut buf = vec![0.0f32; BLOCK * 2];
    rig.engine.process_block(&mut buf);
    // ...and the editor selects another cue meanwhile.
    rig.send(EngineMessage::SelectCue {
        bank_id: 0,
        cue_id: 2,
    });
    rig.block();
    assert_eq!(rig.handle.active_cue(), Some((0, 2)));
    assert!(!rig.handle.is_playing());
    assert_eq!(rig.handle.pending_cue(), None);
}

#[test]
fn stopping_after_a_change_the_handle_has_not_heard_of_stays_on_the_cue_edited() {
    let mut rig = two_cue_rig(0);
    transition(
        &mut rig,
        0,
        opentone_runtime::ExitAt::Now,
        opentone_runtime::EnterAt::Start,
    );
    rig.send(EngineMessage::Play);
    rig.block();
    rig.handle.transition_to(0, 1);
    let mut buf = vec![0.0f32; BLOCK * 2];
    rig.engine.process_block(&mut buf);
    rig.send(EngineMessage::Stop);
    rig.block();
    assert_eq!(rig.handle.active_cue(), Some((0, 0)));
    assert!(!rig.handle.is_playing());
    // Edits reach the audio thread: it plays the cue edited.
    rig.send(EngineMessage::Play);
    assert_eq!(left(&rig.block())[10], 0.5, "cue 0, not cue 1's ramp");
}

#[test]
fn deleting_the_cue_a_change_heads_for_calls_the_change_off() {
    let mut rig = two_cue_rig(0);
    marker(&mut rig, 0, "exit", 40_000);
    transition(
        &mut rig,
        0,
        opentone_runtime::ExitAt::NextMarker { named: None },
        opentone_runtime::EnterAt::Start,
    );
    rig.send(EngineMessage::Play);
    rig.block();
    rig.handle.transition_to(0, 1);
    assert_eq!(rig.handle.pending_cue(), Some((0, 1)));
    rig.send(EngineMessage::DeleteCue {
        bank_id: 0,
        cue_id: 1,
    });
    assert_eq!(rig.handle.pending_cue(), None);
    assert_eq!(rig.handle.active_cue(), Some((0, 0)));
    rig.send(EngineMessage::Play);
    let out = play_frames(&mut rig, 41_000);
    assert_eq!(out[40_500], 0.5, "no change at the marker");
}

#[test]
fn an_edit_right_after_undo_is_a_step_of_its_own() {
    let mut rig = Rig::new();
    let layers = |rig: &Rig| {
        rig.handle
            .session()
            .get_bank(0)
            .unwrap()
            .get_cue(0)
            .unwrap()
            .layers
            .len()
    };
    rig.add_layer();
    rig.block();
    // In one frame: an edit, Undo, and another edit.
    rig.add_layer();
    rig.send(EngineMessage::Undo);
    assert_eq!(layers(&rig), 1);
    rig.add_layer();
    assert_eq!(layers(&rig), 2);
    rig.send(EngineMessage::Undo);
    assert_eq!(layers(&rig), 1, "undoes the last edit only");
}

#[test]
fn a_graph_sent_after_play_does_not_overtake_it() {
    let mut rig = two_cue_rig(0);
    // Hold the audio thread's command queue back: commands wait in the handle's outbox.
    for _ in 0..2000 {
        rig.handle.set_parameter("filler", 0.0);
    }
    rig.send(EngineMessage::SelectCue {
        bank_id: 0,
        cue_id: 0,
    });
    rig.send(EngineMessage::Play);
    rig.send(EngineMessage::SelectCue {
        bank_id: 0,
        cue_id: 1,
    });
    for _ in 0..20 {
        rig.block();
    }
    assert_eq!(rig.handle.active_cue(), Some((0, 1)));
    let out = left(&rig.block());
    assert!(
        out.iter().all(|&s| s == 0.0),
        "the cue selected after Play is stopped"
    );
}

#[test]
fn infinite_parameters_are_kept_finite() {
    let mut rig = Rig::new();
    rig.handle.set_parameter("anything", f32::INFINITY);
    assert_eq!(rig.handle.parameter("anything"), f32::MAX);
    rig.handle.set_parameter("anything", f32::NEG_INFINITY);
    assert_eq!(rig.handle.parameter("anything"), f32::MIN);
}

#[test]
fn a_new_session_is_not_ducked() {
    let mut rig = Rig::new();
    rig.handle.duck();
    assert!(rig.handle.is_ducked());
    rig.handle
        .replace_session(Session::new("Next".into()), None);
    assert!(!rig.handle.is_ducked());
}

#[test]
fn settings_that_are_not_numbers_do_not_reach_the_mix() {
    let mut rig = Rig::new();
    rig.add_layer();
    rig.set_layer_mix(0, 0.5, 0.25, false, false);
    rig.set_layer_mix(0, f32::NAN, f32::NAN, false, false);
    let layer = |rig: &Rig| {
        rig.handle
            .session()
            .get_bank(0)
            .unwrap()
            .get_cue(0)
            .unwrap()
            .layers[0]
            .clone()
    };
    assert_eq!((layer(&rig).volume, layer(&rig).pan), (0.5, 0.25));
    let mut effect = opentone_runtime::Effect::new(opentone_runtime::EffectKind::Delay {
        time_ms: f32::NAN,
        feedback: 0.5,
        mix: f32::INFINITY,
    });
    effect.follow.push(opentone_runtime::Follow {
        setting: "mix".into(),
        parameter: "wet".into(),
        points: vec![(0.0, 0.0), (f32::NAN, 1.0), (1.0, 1.0)],
    });
    rig.send(EngineMessage::SetLayerEffects {
        bank_id: 0,
        cue_id: 0,
        layer_id: 0,
        effects: vec![effect],
    });
    let effect = &layer(&rig).effects[0];
    assert!(
        effect.kind.values().iter().all(|v| v.is_finite()),
        "{effect:?}"
    );
    assert_eq!(effect.follow[0].points, [(0.0, 0.0), (1.0, 1.0)]);
}

#[test]
fn an_imported_bank_reports_its_missing_audio() {
    let mut rig = Rig::new();
    let mut bank = opentone_runtime::Bank::new(7, "Imported".into(), LoadPriority::Essential);
    let mut cue = opentone_runtime::Cue::new(0, "Cue".into(), SR);
    let mut layer = opentone_runtime::Layer::new(0, "l".into());
    let mut element =
        opentone_runtime::Element::new(0, 0, ElementType::Sequential, "e".into(), 0, 100);
    element.add_clip(Clip::missing("/nowhere/gone.wav", "gone.wav", 0, 100));
    layer.add_element(element);
    cue.add_layer(layer);
    bank.add_cue(cue);
    bank.is_loaded = true;
    rig.send(EngineMessage::AddBank(Box::new(bank)));
    assert!(
        wait_until(&mut rig, |events| events.iter().any(|e| matches!(
            e,
            UIEvent::SessionUpdated(s) if s.missing_files == ["/nowhere/gone.wav"]
        ))),
        "the Locate bar never heard of it"
    );
}

#[test]
fn the_live_snapshot_shows_paused_voices_paused() {
    let mut rig = two_cue_rig(0);
    rig.send(EngineMessage::Play);
    let bed = rig.handle.play_alongside(0, 1);
    rig.block();
    rig.send(EngineMessage::Pause);
    let later = rig.handle.play_alongside(0, 1);
    rig.block();
    let playing = |rig: &Rig, voice| {
        rig.handle
            .live_snapshot()
            .voices
            .iter()
            .find(|v| v.voice == voice)
            .map(|v| v.playing)
    };
    assert_eq!(playing(&rig, 0), Some(false), "the music");
    assert_eq!(playing(&rig, bed), Some(false), "paused with the music");
    assert_eq!(playing(&rig, later), Some(true), "started after the pause");
    rig.send(EngineMessage::Play);
    assert_eq!(playing(&rig, bed), Some(true));

    // Paused again before Play: what started meanwhile is paused too.
    rig.send(EngineMessage::Pause);
    let between = rig.handle.play_alongside(0, 1);
    rig.block();
    rig.send(EngineMessage::Pause);
    rig.block();
    assert_eq!(
        playing(&rig, between),
        Some(false),
        "paused by the second pause"
    );
}

#[test]
fn mixer_buses_scale_mute_and_duck_independently() {
    let mut rig = two_cue_rig(0);
    // Cue 0 (level 0.5) defaults to "Music" (ducks: true).
    // Add an SFX cue (level 0.25) routed to "SFX" (ducks: false).
    let sfx_cue = add_cue(
        &mut rig,
        "Sfx",
        dc_clip(1, 10 * SR as usize, 0.25),
        10 * SR as u64,
    );
    rig.send(EngineMessage::SetCueBus {
        bank_id: 0,
        cue_id: sfx_cue,
        bus: "SFX".into(),
    });
    rig.send(EngineMessage::SetDucking {
        duck: opentone_runtime::Ducking {
            depth_db: -6.0,
            attack_ms: 1,
            release_ms: 1,
        },
    });
    rig.send(EngineMessage::Play);
    let _sfx_voice = rig.handle.play_alongside(0, sfx_cue);
    // Settle initial gains.
    rig.block();
    let out = left(&rig.block());
    assert!(
        (out[100] - 0.75).abs() < 1e-3,
        "Music (0.5) + SFX (0.25) = 0.75, got {}",
        out[100]
    );

    // Runtime bus volume scales only Music.
    rig.handle.set_bus_volume("Music", 0.5);
    for _ in 0..4 {
        rig.block();
    }
    let out = left(&rig.block());
    assert!(
        (out[100] - 0.5).abs() < 1e-3,
        "Music (0.25) + SFX (0.25) = 0.5, got {}",
        out[100]
    );

    // Runtime bus mute silences only SFX.
    rig.handle.set_bus_mute("SFX", true);
    for _ in 0..4 {
        rig.block();
    }
    let out = left(&rig.block());
    assert!(
        (out[100] - 0.25).abs() < 1e-3,
        "SFX muted, Music only = 0.25, got {}",
        out[100]
    );

    // Unmute SFX and engage ducking: Music ducks, SFX does not.
    rig.handle.set_bus_mute("SFX", false);
    rig.handle.duck();
    for _ in 0..4 {
        rig.block();
    }
    let out = left(&rig.block());
    let expected = 0.25 * 10f32.powf(-6.0 / 20.0) + 0.25;
    assert!(
        (out[100] - expected).abs() < 1e-3,
        "Music ducked + SFX unducked = {expected}, got {}",
        out[100]
    );

    // Toggle SFX bus `ducks` on: now SFX ducks too.
    let sfx_id = rig.handle.session().find_bus("SFX").expect("SFX bus").id;
    rig.send(EngineMessage::SetBusDucks {
        bus_id: sfx_id,
        ducks: true,
    });
    rig.block();
    let out = left(&rig.block());
    let both_ducked = (0.25 + 0.25) * 10f32.powf(-6.0 / 20.0);
    assert!(
        (out[100] - both_ducked).abs() < 1e-3,
        "both buses ducked = {both_ducked}, got {}",
        out[100]
    );
}

#[test]
fn bus_crud_updates_cues_and_undoes_cleanly() {
    let mut rig = two_cue_rig(0);
    assert_eq!(rig.handle.session().buses.len(), 2);
    assert_eq!(rig.handle.session().buses[0].name, "Music");
    assert!(rig.handle.session().buses[0].ducks);
    assert_eq!(rig.handle.session().buses[1].name, "SFX");
    assert!(!rig.handle.session().buses[1].ducks);

    rig.send(EngineMessage::AddBus { name: "VO".into() });
    rig.handle.poll_events().for_each(drop);
    let vo_id = rig.handle.session().find_bus("VO").unwrap().id;
    rig.send(EngineMessage::SetCueBus {
        bank_id: 0,
        cue_id: 1,
        bus: "VO".into(),
    });
    rig.handle.poll_events().for_each(drop);
    assert_eq!(
        rig.handle
            .session()
            .get_bank(0)
            .unwrap()
            .get_cue(1)
            .unwrap()
            .bus,
        "VO"
    );

    // Renaming the bus updates cues pointing to it.
    rig.send(EngineMessage::RenameBus {
        bus_id: vo_id,
        name: "Dialogue".into(),
    });
    rig.handle.poll_events().for_each(drop);
    assert_eq!(
        rig.handle
            .session()
            .get_bank(0)
            .unwrap()
            .get_cue(1)
            .unwrap()
            .bus,
        "Dialogue"
    );

    // Deleting the bus reassigns its cues to the first remaining bus.
    rig.send(EngineMessage::DeleteBus { bus_id: vo_id });
    rig.handle.poll_events().for_each(drop);
    assert_eq!(
        rig.handle
            .session()
            .get_bank(0)
            .unwrap()
            .get_cue(1)
            .unwrap()
            .bus,
        "Music"
    );

    // Undo restores the bus and cue assignment.
    rig.send(EngineMessage::Undo);
    assert_eq!(
        rig.handle
            .session()
            .get_bank(0)
            .unwrap()
            .get_cue(1)
            .unwrap()
            .bus,
        "Dialogue"
    );
}

#[test]
fn play_sfx_runs_decoupled_from_transport_with_gain_pan_and_looping() {
    let mut rig = two_cue_rig(0);
    let sfx = add_cue(&mut rig, "Step", dc_clip(1, 2000, 0.5), 2000);
    rig.send(EngineMessage::SetCueBus {
        bank_id: 0,
        cue_id: sfx,
        bus: "SFX".into(),
    });
    // Music is stopped: SFX still fires immediately, with gain & pan applied.
    let v = rig
        .handle
        .play_sfx(
            0,
            sfx,
            opentone_runtime::PlayOptions {
                gain: 0.5,
                pan: -1.0, // hard left
                ..Default::default()
            },
        )
        .expect("sfx voice");
    let block = rig.block();
    assert!((block[0] - 0.25).abs() < 1e-4, "left={}", block[0]);
    assert!(block[1].abs() < 1e-4, "right={}", block[1]);
    rig.handle.stop_voice_immediate(v);
    rig.block();

    // Pausing or stopping music does NOT pause or stop a looping SFX.
    rig.send(EngineMessage::Play);
    rig.block();
    let loop_v = rig
        .handle
        .play_sfx(
            0,
            sfx,
            opentone_runtime::PlayOptions {
                looping: Some(true),
                ..Default::default()
            },
        )
        .expect("looping sfx");
    rig.send(EngineMessage::Pause);
    for _ in 0..5 {
        let out = left(&rig.block());
        assert!(
            (out[100] - 0.5).abs() < 1e-3,
            "looping SFX keeps playing while music is paused: {}",
            out[100]
        );
    }
    rig.send(EngineMessage::Stop);
    let out = left(&rig.block());
    assert!(
        (out[100] - 0.5).abs() < 1e-3,
        "looping SFX keeps playing after music Stop: {}",
        out[100]
    );
    // stop_voice_immediate cuts it immediately.
    rig.handle.stop_voice_immediate(loop_v);
    let out = left(&rig.block());
    assert!(
        out[0].abs() < 1e-4,
        "stop_voice_immediate silences immediately: {}",
        out[0]
    );
    let _ = v;
}

#[test]
fn play_sfx_pitch_shifting_changes_playback_speed_and_interpolates() {
    let mut rig = two_cue_rig(0);
    // Ramp clip: sample n has value n / 2000.0 for 2000 frames.
    let samples: Vec<f32> = (0..2000).map(|i| i as f32 / 2000.0).collect();
    let audio = std::sync::Arc::new(
        opentone_runtime::AudioData::new("ramp", "ramp.wav", SR, vec![samples]).unwrap(),
    );
    let sfx = add_cue(&mut rig, "Pitch", Clip::new(audio, 0), 2000);
    rig.send(EngineMessage::SetCueBus {
        bank_id: 0,
        cue_id: sfx,
        bus: "SFX".into(),
    });

    // +12 semitones = 2.0x speed -> finishes in ~1000 frames instead of 2000, reading sample 2*i.
    let v = rig
        .handle
        .play_sfx(
            0,
            sfx,
            opentone_runtime::PlayOptions {
                pitch_semitones: 12.0,
                ..Default::default()
            },
        )
        .unwrap();
    let out = left(&rig.block()); // 512 frames
    assert!(
        (out[100] - (200.0 / 2000.0)).abs() < 1e-3,
        "at 2x speed, output frame 100 reads source frame 200: {}",
        out[100]
    );
    // Render 2 more blocks (total 1536 output frames > 1000 frames needed at 2x): voice ends.
    rig.block();
    rig.block();
    let ended: Vec<_> = rig
        .events
        .iter()
        .filter(|e| matches!(e, UIEvent::VoiceEnded { voice } if *voice == v))
        .collect();
    assert_eq!(ended.len(), 1, "2x pitched SFX ended after ~1000 frames");
}

#[test]
fn play_sfx_enforces_max_instances_stealing_cooldown_and_scatter() {
    let mut rig = two_cue_rig(0);
    let sfx = add_cue(&mut rig, "Shot", dc_clip(1, SR as usize, 0.2), SR as u64);
    rig.send(EngineMessage::SetCueBus {
        bank_id: 0,
        cue_id: sfx,
        bus: "SFX".into(),
    });

    // 1. max_instances = 2 with Reject refuses the 3rd.
    rig.send(EngineMessage::SetCueSfx {
        bank_id: 0,
        cue_id: sfx,
        sfx: opentone_runtime::SfxSettings {
            max_instances: 2,
            steal: opentone_runtime::VoiceSteal::Reject,
            ..Default::default()
        },
    });
    let v1 = rig.handle.play_sfx(0, sfx, Default::default()).unwrap();
    let v2 = rig.handle.play_sfx(0, sfx, Default::default()).unwrap();
    let v3 = rig.handle.play_sfx(0, sfx, Default::default()).unwrap();
    let out = left(&rig.block());
    assert!(
        (out[10] - 0.4).abs() < 1e-3,
        "only 2 instances: {}",
        out[10]
    );
    assert!(
        rig.events
            .iter()
            .any(|e| matches!(e, UIEvent::VoiceEnded { voice } if *voice == v3)),
        "3rd voice rejected"
    );
    rig.handle.stop_voice_immediate(v1);
    rig.handle.stop_voice_immediate(v2);
    rig.block();

    // 2. Quietest stealing replaces the quieter voice, keeping the louder one.
    rig.send(EngineMessage::SetCueSfx {
        bank_id: 0,
        cue_id: sfx,
        sfx: opentone_runtime::SfxSettings {
            max_instances: 2,
            steal: opentone_runtime::VoiceSteal::Quietest,
            ..Default::default()
        },
    });
    let loud = rig
        .handle
        .play_sfx(
            0,
            sfx,
            opentone_runtime::PlayOptions {
                gain: 2.0,
                ..Default::default()
            },
        )
        .unwrap();
    let quiet = rig
        .handle
        .play_sfx(
            0,
            sfx,
            opentone_runtime::PlayOptions {
                gain: 0.25,
                ..Default::default()
            },
        )
        .unwrap();
    rig.block();
    let newest = rig
        .handle
        .play_sfx(
            0,
            sfx,
            opentone_runtime::PlayOptions {
                gain: 1.0,
                ..Default::default()
            },
        )
        .unwrap();
    let out = left(&rig.block());
    // Loud (0.2 * 2.0 = 0.4) + Newest (0.2 * 1.0 = 0.2) = 0.6; quiet was stolen!
    assert!(
        (out[10] - 0.6).abs() < 1e-3,
        "quietest stolen, loud+newest=0.6, got {}",
        out[10]
    );
    assert!(
        rig.events
            .iter()
            .any(|e| matches!(e, UIEvent::VoiceEnded { voice } if *voice == quiet)),
        "quiet voice stolen"
    );
    rig.handle.stop_voice_immediate(loud);
    rig.handle.stop_voice_immediate(newest);
    rig.block();

    // 3. Cooldown rejects rapid triggers within cooldown_ms and allows after it passes.
    rig.send(EngineMessage::SetCueSfx {
        bank_id: 0,
        cue_id: sfx,
        sfx: opentone_runtime::SfxSettings {
            cooldown_ms: 50,
            ..Default::default()
        },
    });
    let first = rig.handle.play_sfx(0, sfx, Default::default()).unwrap();
    let too_soon = rig.handle.play_sfx(0, sfx, Default::default()).unwrap();
    rig.block();
    assert!(
        rig.events
            .iter()
            .any(|e| matches!(e, UIEvent::VoiceEnded { voice } if *voice == too_soon)),
        "second trigger within cooldown rejected"
    );
    // Advance > 50 ms (> 2400 frames = 5 blocks of 512 frames).
    for _ in 0..6 {
        rig.block();
    }
    let after = rig.handle.play_sfx(0, sfx, Default::default()).unwrap();
    rig.block();
    assert!(
        rig.events
            .iter()
            .any(|e| matches!(e, UIEvent::VoiceStarted { voice, .. } if *voice == after)),
        "trigger after cooldown accepted"
    );
    rig.handle.stop_voice_immediate(first);
    rig.handle.stop_voice_immediate(after);
    rig.block();

    // 4. Flooding > 48 SFX never drops music playing in slots 0..16.
    rig.send(EngineMessage::SetCueSfx {
        bank_id: 0,
        cue_id: sfx,
        sfx: opentone_runtime::SfxSettings {
            max_instances: 0,
            steal: opentone_runtime::VoiceSteal::Oldest,
            cooldown_ms: 0,
            pitch_range_semitones: (-2.0, 2.0),
            gain_range_db: (-3.0, 0.0),
        },
    });
    rig.send(EngineMessage::Play);
    rig.block();
    for _ in 0..60 {
        rig.handle.play_sfx(0, sfx, Default::default());
    }
    rig.block();
    // Mute SFX bus so only music remains; music must still be playing at 0.5!
    rig.handle.set_bus_mute("SFX", true);
    for _ in 0..8 {
        rig.block();
    }
    let out = left(&rig.block());
    assert!(
        (out[100] - 0.5).abs() < 1e-3,
        "music survived 60 rapid SFX triggers: {}",
        out[100]
    );
}

#[test]
fn resume_position_remembers_exit_playhead_and_clears_on_stop_or_explicit_clear() {
    let mut rig = two_cue_rig(0);
    // Cue 0 (Surface) enters with ResumePosition; Cue 1 (Combat) enters from Start.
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

    // Play Surface for 4 blocks (2048 frames), then transition to Combat.
    rig.send(EngineMessage::Play);
    for _ in 0..4 {
        rig.block();
    }
    let left_surface_at = rig.last_playhead().unwrap();
    assert_eq!(left_surface_at, 4 * BLOCK as u64);

    rig.handle.transition_to(0, 1);
    rig.block(); // hands over to Combat at 0 and advances 1 block
    rig.block(); // Combat plays on

    // Return to Surface: must resume right at `left_surface_at` (2048), not 0!
    rig.events.clear();
    rig.handle.transition_to(0, 0);
    rig.block();
    let resumed_at = rig.events.iter().find_map(|e| match e {
        UIEvent::CueChanged {
            voice: 0,
            bank_id: 0,
            cue_id: 0,
            position,
        } => Some(*position),
        _ => None,
    });
    assert_eq!(
        resumed_at,
        Some(left_surface_at),
        "Surface resumed where it left off before Combat"
    );

    // Explicit clear_resume_position resets only that cue back to 0.
    rig.handle.transition_to(0, 1);
    rig.block();
    rig.handle.clear_resume_position(0, 0);
    rig.events.clear();
    rig.handle.transition_to(0, 0);
    rig.block();
    let after_clear = rig.events.iter().find_map(|e| match e {
        UIEvent::CueChanged {
            voice: 0,
            bank_id: 0,
            cue_id: 0,
            position,
        } => Some(*position),
        _ => None,
    });
    assert_eq!(
        after_clear,
        Some(0),
        "explicit clear resets resume position"
    );

    // Stop also clears all remembered resume positions.
    rig.block();
    rig.handle.transition_to(0, 1);
    rig.block();
    rig.send(EngineMessage::Stop);
    rig.block();
    rig.events.clear();
    rig.handle.transition_to(0, 0);
    rig.block();
    let after_stop = rig.events.iter().find_map(|e| match e {
        UIEvent::CueChanged {
            voice: 0,
            bank_id: 0,
            cue_id: 0,
            position,
        } => Some(*position),
        _ => None,
    });
    assert_eq!(after_stop, Some(0), "Stop clears resume positions");
}

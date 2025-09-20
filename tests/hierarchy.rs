use runtime::session::session::Session; // adjust path if re-exported differently
use runtime::bank::bank::{Bank, LoadPriority};
use runtime::cue::cue::{Cue, PlaybackState};
use runtime::layer::layer::Layer;
use runtime::element::element::{Element, ElementType, SoundClip};
use runtime::asset_manager::SharedClipData;
use runtime::sound::{SoundSource, SoundFormat};
use rubato::{SincFixedIn, SincInterpolationParameters, SincInterpolationType};
use serde_json::json;

// ---------- Helpers ----------

fn make_shared(len: usize, sample_rate: u32, channels: usize) -> SharedClipData {
    let format = SoundFormat { sample_rate, channels: channels as u16, bits_per_sample: 16 };
    let source = SoundSource::new("dummy.wav".into(), format.clone(), true, "dummy.wav".into(), len as u64, vec![]);
    let mut resampler_input = vec![Vec::with_capacity(len); channels];
    for c in 0..channels { resampler_input[c].resize(len, 0.0); }
    SharedClipData { source, resampler_input }
}

fn make_clip(id: u64, element_id: u64, shared: &SharedClipData, offset: u64) -> SoundClip {
    let channels = shared.resampler_input.len();
    let resampler = SincFixedIn::<f32>::new(
        1.0,
        2.0,
        SincInterpolationParameters { sinc_len: 32, f_cutoff: 0.95, interpolation: SincInterpolationType::Linear, oversampling_factor: 64, window: rubato::WindowFunction::BlackmanHarris2 },
        128,
        channels,
    ).unwrap();
    SoundClip { id, element_id, asset_id: format!("asset_{id}"), shared_data: std::sync::Arc::new(shared.clone()), element_offset_samples: offset, resampler, resampled_buffer: Vec::new(), input_frames_consumed: 0, output_frames_consumed: 0 }
}

// ---------- Session & Bank ----------

#[test]
fn session_bank_management() {
    let mut session = Session::new("TestSession".into());
    let bank = Bank::new(1, "MainBank".into(), LoadPriority::OnDemand);
    session.add_bank(bank);
    assert!(session.get_bank(1).is_some(), "Bank should be retrievable after add");
    assert!(!session.is_bank_loaded(1));
    session.load_bank(1).expect("load bank");
    assert!(session.is_bank_loaded(1));
    session.unload_bank(1).expect("unload bank");
    assert!(!session.is_bank_loaded(1));
}

// ---------- Bank & Cue ----------

#[test]
fn bank_cue_management() {
    let mut bank = Bank::new(7, "Effects".into(), LoadPriority::OnDemand);
    let cue = Cue::new(100, "Explosion".into(), 48_000);
    bank.add_cue(cue);
    assert!(bank.find_cue_by_name("Explosion").is_some());
    let removed = bank.remove_cue(100).expect("remove cue");
    assert_eq!(removed.name, "Explosion");
    assert!(bank.get_cue(100).is_none());
}

// ---------- Cue, Layer, Element duration propagation ----------

#[test]
fn cue_duration_propagates_from_layers() {
    let mut cue = Cue::new(200, "Music".into(), 48_000);
    // Layer 1 with one element ending at 1000
    let mut layer1 = Layer::new(0, "Layer1".into());
    let el1 = Element::new(0, layer1.id, ElementType::Sequential, "Intro".into(), 0, 1000);
    layer1.add_element(el1);
    cue.add_layer(layer1);
    // Layer 2 with element ending at 1500 (dominant duration)
    let mut layer2 = Layer::new(0, "Layer2".into());
    let el2 = Element::new(0, layer2.id, ElementType::Sequential, "Loop".into(), 200, 1300); // end = 1500
    layer2.add_element(el2);
    cue.add_layer(layer2);
    assert_eq!(cue.duration_samples(), 1500);
}

// ---------- Cue playback state transitions ----------

#[test]
fn cue_playback_state_cycle() {
    let mut cue = Cue::new(300, "SFX".into(), 48_000);
    assert_eq!(cue.playback_state, PlaybackState::Stopped);
    cue.play();
    assert_eq!(cue.playback_state, PlaybackState::Playing);
    cue.pause();
    assert_eq!(cue.playback_state, PlaybackState::Paused);
    cue.resume();
    assert_eq!(cue.playback_state, PlaybackState::Playing);
    cue.stop();
    assert_eq!(cue.playback_state, PlaybackState::Stopped);
    assert_eq!(cue.playhead, 0);
}

// ---------- Layer seek propagates to elements ----------

#[test]
fn layer_seek_updates_elements() {
    let mut layer = Layer::new(10, "Layer".into());
    let mut el = Element::new(55, layer.id, ElementType::Sequential, "El".into(), 0, 500);
    layer.add_element(el);
    layer.seek(250);
    let el_ref = layer.get_element(55).unwrap();
    assert_eq!(el_ref.last_playhead, 250);
}

// ---------- Element loop advancement (Sequential & RoundRobin) ----------

#[test]
fn element_loop_advancement_sequential_and_round_robin() {
    let shared = make_shared(100, 48_000, 1);
    // Sequential
    let mut el_seq = Element::new(1, 0, ElementType::Sequential, "Seq".into(), 0, 100); // duration 100
    for i in 0..3 { el_seq.add_clip(make_clip(i, el_seq.id, &shared, 0)); }
    // simulate loops directly (element only evaluates loops while active; helper provided)
    assert_eq!(el_seq.current_index, 0);
    el_seq.advance_loop_for_test(); // loop 1
    assert_eq!(el_seq.current_index, 1);
    el_seq.advance_loop_for_test(); // loop 2
    assert_eq!(el_seq.current_index, 2);
    el_seq.advance_loop_for_test(); // loop 3 (should hold)
    assert_eq!(el_seq.current_index, 2, "Sequential should hold last clip");

    // RoundRobin
    let mut el_rr = Element::new(2, 0, ElementType::RoundRobin, "RR".into(), 0, 100);
    for i in 0..3 { el_rr.add_clip(make_clip(i, el_rr.id, &shared, 0)); }
    assert_eq!(el_rr.current_index, 0);
    el_rr.advance_loop_for_test(); // loop 1 -> index 1
    assert_eq!(el_rr.current_index, 1);
    el_rr.advance_loop_for_test(); // loop 2 -> index 2
    assert_eq!(el_rr.current_index, 2);
    el_rr.advance_loop_for_test(); // loop 3 -> wrap -> index 0
    assert_eq!(el_rr.current_index, 0, "RoundRobin should wrap to first clip");
}

// ---------- Element conditional evaluation ----------

#[test]
fn element_conditional_first_match() {
    let shared = make_shared(100, 48_000, 1);
    let mut el = Element::new(90, 0, ElementType::Conditional, "Cond".into(), 0, 400);
    for i in 0..3 { el.add_clip(make_clip(i, el.id, &shared, 0)); }
    let params = json!({
        "strategy": "FirstMatch",
        "default_clip": 0,
        "rules": [
            {"target_clip": 2, "priority": 0, "predicate": {"kind":"PlayheadRange", "start":0, "end":200}},
            {"target_clip": 1, "priority": 1, "predicate": {"kind":"Always"}}
        ]
    });
    el.compile_conditional_from_params(&params);
    el.prepare_mix_set(150); // within first rule range
    assert_eq!(el.active_mix_len, 1);
    assert_eq!(el.active_mix[0].0 as usize, 2, "First match rule should select clip 2");
    el.prepare_mix_set(250); // outside first rule, should pick second rule (clip 1)
    assert_eq!(el.active_mix[0].0 as usize, 1);
}

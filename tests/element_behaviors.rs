use runtime::element::{Element, ElementType, SoundClip};
use runtime::asset_manager::SharedClipData;
use runtime::sound::{SoundSource, SoundFormat, TimeUnit};
use rubato::{SincFixedIn, SincInterpolationParameters, SincInterpolationType, Resampler};

fn dummy_shared(len: usize, sample_rate: u32, channels: usize) -> SharedClipData {
    use std::sync::Arc; // only for constructing SoundSource; Arc not stored here
    let format = SoundFormat { sample_rate, channels: channels as u16, bits_per_sample: 16 };
    // Create silent samples
    let total_samples = len * channels;
    let mut samples_i16 = vec![0i16; total_samples];
    // Build SoundSource (unloaded variant then force-load style)
    let mut source = SoundSource::new("dummy.wav".into(), format.clone(), true, "dummy.wav".into(), len as u64, vec![]);
    // Hack: store samples via private field access not allowed => construct via new and treat length only; we won't read samples.
    // Provide resampler_input directly as zeros deinterleaved
    let mut resampler_input = vec![Vec::with_capacity(len); channels];
    for c in 0..channels { resampler_input[c].resize(len, 0.0); }
    SharedClipData { source, resampler_input }
}

fn make_clip(id: u64, element_id: u64, shared: &SharedClipData, ratio: f64) -> SoundClip {
    let source_rate = shared.source.get_format().sample_rate;
    let target_rate = (source_rate as f64 * ratio) as u32; // simplistic
    let resampler = SincFixedIn::<f32>::new(
        target_rate as f64 / source_rate as f64,
        2.0,
        SincInterpolationParameters { sinc_len: 64, f_cutoff: 0.95, interpolation: SincInterpolationType::Linear, oversampling_factor: 64, window: rubato::WindowFunction::BlackmanHarris2 },
        128,
        shared.resampler_input.len(),
    ).unwrap();
    SoundClip { id, element_id, asset_id: format!("asset_{id}"), shared_data: std::sync::Arc::new(shared.clone()), element_offset_samples: 0, resampler, resampled_buffer: Vec::new(), input_frames_consumed: 0, output_frames_consumed: 0 }
}

#[test]
fn random_no_immediate_repeat() {
    let shared = dummy_shared(512, 48000, 1);
    let mut el = Element::new(1, 0, ElementType::Random, "Rand".into(), 0, 48000); // 1s duration
    for i in 0..3 { el.add_clip(make_clip(i as u64, el.id, &shared, 1.0)); }
    let mut last = None;
    let mut repeated = false;
    for loop_idx in 0..20 { // simulate loops
    el.loop_count = loop_idx; el.advance_loop_for_test();
        let idx = el.select_active_clip_index(0).unwrap();
        if Some(idx) == last { repeated = true; break; }
        last = Some(idx);
    }
    assert!(!repeated, "Random behavior repeated clip consecutively");
}

#[test]
fn sequential_holds_last() {
    let shared = dummy_shared(256, 48000, 1);
    let mut el = Element::new(2, 0, ElementType::Sequential, "Seq".into(), 0, 1000);
    for i in 0..4 { el.add_clip(make_clip(i as u64, el.id, &shared, 1.0)); }
    for _ in 0..10 { el.advance_loop_for_test(); }
    assert_eq!(el.current_index, 3, "Sequential should hold last index");
}

#[test]
fn round_robin_wraps() {
    let shared = dummy_shared(256, 48000, 1);
    let mut el = Element::new(3, 0, ElementType::RoundRobin, "RR".into(), 0, 1000);
    for i in 0..3 { el.add_clip(make_clip(i as u64, el.id, &shared, 1.0)); }
    for _ in 0..5 { el.advance_loop_for_test(); }
    // Start at 0, after 5 loops with 3 clips -> index = 5 % 3 = 2
    assert_eq!(el.current_index, 2);
    el.advance_loop_for_test();
    assert_eq!(el.current_index, 0, "Should wrap to 0 after completing cycle");
}

#[test]
fn crossfade_weights_sum_and_monotonic() {
    let shared = dummy_shared(256, 48000, 1);
    let mut el = Element::new(4, 0, ElementType::Crossfade, "X".into(), 0, 1000);
    for i in 0..2 { el.add_clip(make_clip(i as u64, el.id, &shared, 1.0)); }
    // sample positions within first segment only to avoid wrap-around (0..500)
    let positions = [0u64, 100, 250, 400, 499];
    let mut prev_w0 = 1.0;
    for p in positions { el.update_crossfade_weights(p); assert_eq!(el.clip_weights.len(), 2); let w0 = el.clip_weights[0]; let w1 = el.clip_weights[1]; let sum = (w0 + w1 - 1.0).abs(); assert!(sum < 1e-5, "Weights must sum to 1 (got {w0}+{w1})"); assert!(w0 <= prev_w0 + 1e-4, "w0 should non-increasing in first segment (prev {prev_w0} now {w0})"); prev_w0 = w0; }
}

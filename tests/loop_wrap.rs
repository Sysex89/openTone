use runtime::element::{Element, ElementType, SoundClip};
use runtime::asset_manager::SharedClipData;
use runtime::sound::{SoundSource, SoundFormat};
use rubato::{SincFixedIn, SincInterpolationParameters, SincInterpolationType};

fn make_shared(len: usize, sample_rate: u32, channels: usize) -> SharedClipData {
    let format = SoundFormat { sample_rate, channels: channels as u16, bits_per_sample: 16 };
    // Construct a SoundSource with declared length; samples not loaded (we only use resampler_input)
    let source = SoundSource::new("dummy.wav".into(), format.clone(), true, "dummy.wav".into(), len as u64, vec![]);
    let mut resampler_input = vec![Vec::with_capacity(len); channels];
    for c in 0..channels { resampler_input[c].resize(len, 0.0); }
    SharedClipData { source, resampler_input }
}

fn make_clip(id: u64, element_id: u64, shared: &SharedClipData) -> SoundClip {
    let sr = shared.source.get_format().sample_rate;
    let channels = shared.resampler_input.len();
    let resampler = SincFixedIn::<f32>::new(
        1.0,  // no rate change
        2.0,
        SincInterpolationParameters { sinc_len: 32, f_cutoff: 0.95, interpolation: SincInterpolationType::Linear, oversampling_factor: 64, window: rubato::WindowFunction::BlackmanHarris2 },
        128,
        channels,
    ).unwrap();
    SoundClip { id, element_id, asset_id: format!("asset_{id}"), shared_data: std::sync::Arc::new(shared.clone()), element_offset_samples: 0, resampler, resampled_buffer: Vec::new(), input_frames_consumed: 0, output_frames_consumed: 0 }
}

#[test]
fn clip_restarts_on_loop_wrap_to_start() {
    let sample_rate = 48_000;
    let shared = make_shared(4000, sample_rate, 1);
    let mut el = Element::new(10, 0, ElementType::Sequential, "LoopEl".into(), 0, 10_000);
    el.add_clip(make_clip(1, el.id, &shared));
    // Simulate playback progressed halfway through clip
    {
        let clip = &mut el.clips[0];
        clip.input_frames_consumed = 2000; // mid-way
    }
    // Cue wraps to loop_start = 0
    el.reset_to_position(0);
    el.retime_clips_for_playhead(0, sample_rate);
    let clip = &el.clips[0];
    assert_eq!(clip.input_frames_consumed, 0, "Clip should restart at loop start");
}

#[test]
fn clip_seeks_inside_on_loop_wrap_mid_clip() {
    let sample_rate = 48_000;
    let shared = make_shared(4000, sample_rate, 1);
    let mut el = Element::new(11, 0, ElementType::Sequential, "LoopEl2".into(), 0, 10_000);
    el.add_clip(make_clip(2, el.id, &shared));
    // Progress near end
    {
        let clip = &mut el.clips[0];
        clip.input_frames_consumed = 3500;
    }
    // Wrap to a playhead inside the clip (e.g., 500 samples)
    let wrap_position = 500u64;
    el.reset_to_position(wrap_position);
    el.retime_clips_for_playhead(wrap_position, sample_rate);
    let clip = &el.clips[0];
    assert_eq!(clip.input_frames_consumed as u64, wrap_position, "Clip should seek to position inside clip on loop wrap");
}
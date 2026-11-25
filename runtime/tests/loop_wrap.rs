use runtime::asset_manager::SharedClipData;
use runtime::element::{Element, ElementType, SoundClip};
use runtime::sound::{SoundFormat, SoundSource};

fn make_shared(len: usize, sample_rate: u32, channels: usize) -> SharedClipData {
    let format = SoundFormat {
        sample_rate,
        channels: channels as u16,
        bits_per_sample: 16,
    };
    // Construct a SoundSource with declared length; samples not loaded (we only use resampler_input)
    let source = SoundSource::new(
        "dummy.wav".into(),
        format.clone(),
        true,
        "dummy.wav".into(),
        len as u64,
        vec![],
    );
    let mut resampler_input = vec![Vec::with_capacity(len); channels];
    for c in 0..channels {
        resampler_input[c].resize(len, 0.0);
    }
    SharedClipData {
        source,
        resampler_input,
    }
}

fn make_clip(id: u64, element_id: u64, shared: &SharedClipData) -> SoundClip {
    let sr = shared.source.get_format().sample_rate;
    SoundClip::new(
        id,
        element_id,
        format!("asset_{id}"),
        std::sync::Arc::new(shared.clone()),
        0,
        sr,
    )
    .unwrap()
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
    assert_eq!(
        clip.input_frames_consumed, 0,
        "Clip should restart at loop start"
    );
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
    assert_eq!(
        clip.input_frames_consumed as u64, wrap_position,
        "Clip should seek to position inside clip on loop wrap"
    );
}

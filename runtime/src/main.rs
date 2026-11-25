use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::{Arc, Mutex};
mod sound;
use sound::SoundSource;

fn main() {
    let mut cello_sound = SoundSource::from_wav("resources/cello.wav").expect("Failed to create sound from wav");
    cello_sound.load().expect("Failed to load sound");

    let host = cpal::default_host();
    let device = host.default_output_device().expect("no output device available");
    let mut supported_configs_range = device.supported_output_configs().expect("error while querying configs");
    let supported_config = supported_configs_range.next().expect("no supported config?!").with_max_sample_rate();

    let samples = Arc::new(Mutex::new(cello_sound.get_samples().unwrap().to_vec()));
    let mut sample_index = 0;

    let config = supported_config.into();

    let err_fn = |err| eprintln!("an error occurred on stream: {}", err);

    let samples_clone = samples.clone();
    let stream = device.build_output_stream(&config,
        move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
            let locked_samples = samples_clone.lock().unwrap();
            for sample in data.iter_mut() {
                if sample_index < locked_samples.len() {
                    *sample = locked_samples[sample_index] as f32 / i16::MAX as f32;
                    sample_index += 1;
                } else {
                    *sample = 0.0;
                }
            }
        },
        err_fn,
        None
    ).unwrap();

    stream.play().unwrap();

    // Sleep until the sound is finished
    let duration_secs = samples.lock().unwrap().len() as f32 / cello_sound.get_format().sample_rate as f32;
    std::thread::sleep(std::time::Duration::from_secs_f32(duration_secs));
}

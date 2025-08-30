pub fn add(left: u64, right: u64) -> u64 {
    left + right
}

pub mod sound;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use rubato::{Resampler, SincFixedIn, SincInterpolationType, SincInterpolationParameters};
use sound::Sound;

pub fn play_sound(sound: &Sound) {
    // 1. Get the default audio host and output device.
    let host = cpal::default_host();
    let device = host.default_output_device().expect("no output device available");
    println!("Output device: {}", device.name().unwrap_or_else(|_| "N/A".to_string()));

    // 2. Get the device's default output configuration. This is our TARGET format.
    let supported_config = device.default_output_config().expect("error while querying configs");
    let target_sample_rate = supported_config.sample_rate().0;
    let target_channels = supported_config.channels();
    println!("Target format: {} Hz, {} channels, {:?}", target_sample_rate, target_channels, supported_config.sample_format());

    // 3. Get the sound's format and samples. This is our SOURCE format.
    let sound_format = sound.get_format();
    let source_samples = sound.get_samples().expect("Sound is not loaded");
    let source_sample_rate = sound_format.sample_rate;
    let source_channels = sound_format.channels;
    println!("Source format: {} Hz, {} channels", source_sample_rate, source_channels);

    // 4. Convert source samples to f32. This is a standard format for audio processing.
    let samples_f32: Vec<f32> = source_samples.iter().map(|&s| s as f32 / i16::MAX as f32).collect();

    // 5. Resample if necessary.
    // We create a resampler that will convert from the source sample rate to the target sample rate.
    let resampled_samples = if source_sample_rate != target_sample_rate {
        println!("Resampling from {} to {}", source_sample_rate, target_sample_rate);
        let params = SincInterpolationParameters {
            sinc_len: 256,
            f_cutoff: 0.95,
            interpolation: SincInterpolationType::Linear,
            oversampling_factor: 256,
            window: rubato::WindowFunction::BlackmanHarris2,
        };
        let mut resampler = SincFixedIn::<f32>::new(
            target_sample_rate as f64 / source_sample_rate as f64,
            2.0,
            params,
            samples_f32.len() / source_channels as usize,
            source_channels as usize,
        ).unwrap();

        // Rubato expects de-interleaved channels
        let mut waves_in: Vec<Vec<f32>> = Vec::with_capacity(source_channels as usize);
        for i in 0..source_channels as usize {
            waves_in.push(samples_f32.iter().skip(i).step_by(source_channels as usize).cloned().collect());
        }

        resampler.process(&waves_in, None).unwrap()
    } else {
        println!("No resampling needed.");
        // Still need to de-interleave for the next step
        let mut waves: Vec<Vec<f32>> = Vec::with_capacity(source_channels as usize);
        for i in 0..source_channels as usize {
            waves.push(samples_f32.iter().skip(i).step_by(source_channels as usize).cloned().collect());
        }
        waves
    };

    // 6. Handle channel mapping and interleave.
    let mut final_samples = Vec::new();
    let num_frames = resampled_samples.get(0).map_or(0, |v| v.len());

    match (source_channels, target_channels) {
        (1, 2) => { // Mono to Stereo
            println!("Mapping mono to stereo.");
            let mono_samples = &resampled_samples[0];
            for i in 0..num_frames {
                final_samples.push(mono_samples[i]);
                final_samples.push(mono_samples[i]);
            }
        },
        (2, 1) => { // Stereo to Mono
            println!("Mapping stereo to mono.");
            let left = &resampled_samples[0];
            let right = &resampled_samples[1];
            for i in 0..num_frames {
                final_samples.push((left[i] + right[i]) / 2.0);
            }
        },
        _ => { // Assume channels match, just interleave
            println!("Channels match, interleaving.");
             for i in 0..num_frames {
                for ch in 0..source_channels as usize {
                    final_samples.push(resampled_samples[ch][i]);
                }
            }
        }
    }


    // 7. Create the stream and play.
    let config: cpal::StreamConfig = supported_config.clone().into();
    let sample_format = supported_config.sample_format();

    let stream = match sample_format {
        cpal::SampleFormat::F32 => {
            let mut samples = final_samples.into_iter();
            device.build_output_stream(&config, move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
                for sample in data.iter_mut() { *sample = samples.next().unwrap_or(0.0); }
            }, |err| eprintln!("an error occurred on stream: {}", err), None)
        },
        cpal::SampleFormat::I16 => {
            let mut samples = final_samples.into_iter().map(|s| (s * i16::MAX as f32) as i16);
            device.build_output_stream(&config, move |data: &mut [i16], _: &cpal::OutputCallbackInfo| {
                for sample in data.iter_mut() { *sample = samples.next().unwrap_or(0); }
            }, |err| eprintln!("an error occurred on stream: {}", err), None)
        },
        cpal::SampleFormat::U16 => {
            let mut samples = final_samples.into_iter().map(|s| (s * i16::MAX as f32 + i16::MAX as f32) as u16);
            device.build_output_stream(&config, move |data: &mut [u16], _: &cpal::OutputCallbackInfo| {
                for sample in data.iter_mut() { *sample = samples.next().unwrap_or(u16::MAX / 2); }
            }, |err| eprintln!("an error occurred on stream: {}", err), None)
        },
        cpal::SampleFormat::U8 => {
            let mut samples = final_samples.into_iter().map(|s| ((s * 127.0) + 128.0) as u8);
            device.build_output_stream(&config, move |data: &mut [u8], _: &cpal::OutputCallbackInfo| {
                for sample in data.iter_mut() { *sample = samples.next().unwrap_or(128); }
            }, |err| eprintln!("an error occurred on stream: {}", err), None)
        },
        format => panic!("Unsupported sample format '{:?}'", format),
    }.unwrap();

    stream.play().unwrap();

    // 8. Sleep for the duration of the sound.
    let duration_ms = (num_frames as u64 * 1000) / (target_sample_rate as u64);
    println!("Playing for {} ms", duration_ms);
    std::thread::sleep(std::time::Duration::from_millis(duration_ms));
    println!("Playback finished.");
}

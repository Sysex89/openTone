use hound::WavReader;
use std::path::Path;

pub enum TimeUnit {
    Milliseconds,
    Seconds,
    Samples,
}

#[derive(Debug, Clone)]
pub struct SoundFormat {
    pub sample_rate: u32,
    pub channels: u16,
    pub bits_per_sample: u16,
}

/// A source of audio data, loaded from a file. This data is shared between clips.
#[derive(Debug, Clone)]
pub struct SoundSource {
    name: String,
    format: SoundFormat,
    path: String,
    samples: Option<Vec<i16>>,
    length_samples: u64,
    tags: Vec<(String, String)>,
}

impl SoundSource {
    pub fn new(
        name: String,
        format: SoundFormat,
        _loaded: bool,
        path: String,
        length_samples: u64,
        tags: Vec<(String, String)>,
    ) -> Self {
        Self {
            name,
            format,
            path,
            samples: None,
            length_samples,
            tags,
        }
    }

    pub fn from_wav<P: AsRef<Path>>(path: P) -> Result<Self, hound::Error> {
        let reader = WavReader::open(path.as_ref())?;
        let spec = reader.spec();
        let path_str = path.as_ref().to_str().unwrap_or_default().to_string();
        let name = path
            .as_ref()
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();

        Ok(Self {
            name,
            format: SoundFormat {
                channels: spec.channels,
                bits_per_sample: spec.bits_per_sample,
                sample_rate: spec.sample_rate,
            },
            path: path_str,
            samples: None, // Samples are loaded on demand
            length_samples: reader.duration() as u64,
            tags: Vec::new(),
        })
    }

    pub fn is_loaded(&self) -> bool {
        self.samples.is_some()
    }
    pub fn get_path(&self) -> &str {
        &self.path
    }
    pub fn load(&mut self) -> Result<(), String> {
        if self.is_loaded() {
            return Ok(());
        }

        let mut reader = hound::WavReader::open(&self.path).map_err(|e| e.to_string())?;
        let samples = reader
            .samples::<i16>()
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        self.samples = Some(samples);
        Ok(())
    }

    pub fn get_samples(&self) -> Option<&[i16]> {
        self.samples.as_deref()
    }

    pub fn get_name(&self) -> &str {
        &self.name
    }

    pub fn get_format(&self) -> &SoundFormat {
        &self.format
    }

    pub fn get_length(&self, unit: TimeUnit) -> u64 {
        match unit {
            TimeUnit::Milliseconds => (self.length_samples * 1000) / self.format.sample_rate as u64,
            TimeUnit::Seconds => self.length_samples / self.format.sample_rate as u64,
            TimeUnit::Samples => self.length_samples,
        }
    }

    pub fn get_num_tags(&self) -> usize {
        self.tags.len()
    }

    pub fn get_tag(&self, index: usize) -> Option<(&str, &str)> {
        self.tags.get(index).map(|(k, v)| (k.as_str(), v.as_str()))
    }
}

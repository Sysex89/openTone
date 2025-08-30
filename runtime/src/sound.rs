use hound;
use std::path::Path;

pub enum TimeUnit {
    Milliseconds,
    Seconds,
    Samples,
}

#[derive(Debug)]
pub struct SoundFormat {
    pub sample_rate: u32,
    pub channels: u16,
    pub bits_per_sample: u16,
}

#[derive(Debug)]
pub struct Sound {
    pub name: String,
    pub format: SoundFormat,
    pub path: String,
    samples: Option<Vec<i16>>,
    length_samples: u64,
    tags: Vec<(String, String)>,
}

impl Sound {
    pub fn new(name: String, format: SoundFormat, _loaded: bool, path: String, length_samples: u64, tags: Vec<(String, String)>) -> Self {
        Self {
            name,
            format,
            path,
            samples : None,
            length_samples,
            tags,
        }
    }

    pub fn from_wav(path_str: &str) -> Result<Self, String> {
        let path = Path::new(path_str);
        if !path.exists() {
            return Err(format!("File not found: {}", path_str));
        }

        let reader = hound::WavReader::open(path).map_err(|e| e.to_string())?;
        let spec = reader.spec();
        let format = SoundFormat {
            sample_rate: spec.sample_rate,
            channels: spec.channels,
            bits_per_sample: spec.bits_per_sample,
        };

        Ok(Self {
            name: path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            format,
            path: path_str.to_string(),
            samples: None,
            length_samples: reader.len() as u64,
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
        let samples = reader.samples::<i16>().collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?;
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

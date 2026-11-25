use serde::{Deserialize, Serialize};
use xxhash_rust::xxh3::xxh3_64;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub struct AssetKey(pub u64);
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub struct CueKey(pub u64);
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub struct ElementKey(pub u64);
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub struct ClipKey(pub u64);

pub fn hash_str(s: &str) -> u64 {
    xxh3_64(s.as_bytes())
}

impl AssetKey {
    pub fn from_path(path: &str) -> Self {
        Self(hash_str(path))
    }
}

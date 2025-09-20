use serde::{Serialize, Deserialize};
use crate::keys::AssetKey;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssetManifest {
    pub version: u16,
    pub assets: Vec<AssetEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssetEntry {
    pub key: AssetKey,
    pub hash: u64,
    pub length: u64,
    pub path_hint: Option<String>,
}

impl AssetManifest {
    pub fn new() -> Self { Self { version: 1, assets: Vec::new() } }
}

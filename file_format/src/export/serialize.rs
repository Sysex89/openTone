//! The `.otex` file: a 4-byte magic, the format version (two little-endian `u16`s) and the
//! session encoded with postcard.

use crate::export::model::RuntimeSession;
use crate::version::{CURRENT_EXPORT_VERSION, ExportFileVersion};
use anyhow::{Result, anyhow};

const MAGIC: &[u8; 4] = b"OTEX";
const HEADER_LEN: usize = 8;

/// Encode a session as the contents of an `.otex` file.
pub fn serialize_runtime(session: &RuntimeSession) -> Result<Vec<u8>> {
    let mut bytes = Vec::from(MAGIC);
    bytes.extend_from_slice(&session.version.major.to_le_bytes());
    bytes.extend_from_slice(&session.version.minor.to_le_bytes());
    Ok(postcard::to_extend(session, bytes)?)
}

/// Decode the contents of an `.otex` file. Fails with a readable message for files that are
/// not exports or come from an incompatible version of the format.
pub fn deserialize_runtime(bytes: &[u8]) -> Result<RuntimeSession> {
    if bytes.len() < HEADER_LEN || &bytes[..4] != MAGIC {
        return Err(anyhow!("not a runtime export (.otex) file"));
    }
    let version = ExportFileVersion {
        major: u16::from_le_bytes([bytes[4], bytes[5]]),
        minor: u16::from_le_bytes([bytes[6], bytes[7]]),
    };
    if !is_compatible(version, CURRENT_EXPORT_VERSION) {
        return Err(anyhow!(
            "export format {}.{} cannot be read (this build reads {}.0 to {}.{})",
            version.major,
            version.minor,
            CURRENT_EXPORT_VERSION.major,
            CURRENT_EXPORT_VERSION.major,
            CURRENT_EXPORT_VERSION.minor
        ));
    }
    postcard::from_bytes(&bytes[HEADER_LEN..]).map_err(|e| anyhow!("damaged export file: {e}"))
}

pub fn is_compatible(file_version: ExportFileVersion, current: ExportFileVersion) -> bool {
    file_version.major == current.major && file_version.minor <= current.minor
}

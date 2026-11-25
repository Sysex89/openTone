use crate::export::model::RuntimeSession;
use crate::version::ExportFileVersion;
use anyhow::Result;
use bincode;
use postcard;

pub enum RuntimeEncoding {
    Bincode,
    PostcardJsonFallback,
}

pub fn serialize_runtime(session: &RuntimeSession, encoding: RuntimeEncoding) -> Result<Vec<u8>> {
    match encoding {
        RuntimeEncoding::Bincode => Ok(bincode::serialize(session)?),
        RuntimeEncoding::PostcardJsonFallback => Ok(postcard::to_allocvec(session)?),
    }
}

pub fn deserialize_runtime(bytes: &[u8], encoding: RuntimeEncoding) -> Result<RuntimeSession> {
    Ok(match encoding {
        RuntimeEncoding::Bincode => bincode::deserialize(bytes)?,
        RuntimeEncoding::PostcardJsonFallback => postcard::from_bytes(bytes)?,
    })
}

pub fn is_compatible(file_version: ExportFileVersion, current: ExportFileVersion) -> bool {
    file_version.major == current.major && file_version.minor <= current.minor
}

use crate::project::model::Project;
use anyhow::Result;
use std::io::Write;

pub fn save_project_to_writer<W: Write>(mut w: W, project: &Project) -> Result<()> {
    let json = serde_json::to_string_pretty(project)?;
    w.write_all(json.as_bytes())?;
    Ok(())
}

use serde_json::Value;use anyhow::Result;use std::io::Read;use crate::project::model::Project;use crate::version::{ProjectFileVersion, CURRENT_PROJECT_VERSION};

pub fn load_project_from_reader<R: Read>(mut r: R) -> Result<Project> {
    let mut s = String::new();
    r.read_to_string(&mut s)?;
    let mut json: Value = serde_json::from_str(&s)?;
    // Basic version extraction (expects { "version": {"major":..,"minor":..}, ... })
    let version = json.get("version")
        .and_then(|v| serde_json::from_value::<ProjectFileVersion>(v.clone()).ok())
        .unwrap_or(CURRENT_PROJECT_VERSION);
    // TODO: run migrations if version < CURRENT_PROJECT_VERSION
    let project: Project = serde_json::from_value(json)?;
    Ok(project)
}

use crate::project::model::Project;
use crate::version::{CURRENT_PROJECT_VERSION, ProjectFileVersion};
use anyhow::{Result, anyhow};
use serde_json::Value;
use std::io::Read;

pub fn load_project_from_reader<R: Read>(mut r: R) -> Result<Project> {
    let mut s = String::new();
    r.read_to_string(&mut s)?;
    let mut json: Value = serde_json::from_str(&s)?;
    // Basic version extraction (expects { "version": {"major":..,"minor":..}, ... })
    let version = json
        .get("version")
        .and_then(|v| serde_json::from_value::<ProjectFileVersion>(v.clone()).ok())
        .unwrap_or(CURRENT_PROJECT_VERSION);
    // A newer major format may mean something else by the same fields.
    if version.major > CURRENT_PROJECT_VERSION.major {
        return Err(anyhow!(
            "The project was saved by a newer openTone (format {}.{}); this one reads \
             format {}.x and older",
            version.major,
            version.minor,
            CURRENT_PROJECT_VERSION.major
        ));
    }
    if version != CURRENT_PROJECT_VERSION {
        run_migrations(version, &mut json)?;
    }
    let mut project: Project = serde_json::from_value(json)?;
    // Upgraded as read: saved again, it is in this format.
    project.version = CURRENT_PROJECT_VERSION;
    for cue in project
        .session
        .banks
        .iter_mut()
        .flat_map(|b| b.cues.iter_mut())
    {
        cue.upgrade_exit_and_entry();
    }
    Ok(project)
}

// Perform in-place JSON migrations to upgrade older project versions.
// Keep this lightweight; avoid allocations where possible.
fn run_migrations(_from: ProjectFileVersion, json: &mut Value) -> Result<()> {
    // Example future migration scaffold:
    // if from.major == 0 && from.minor < 2 { upgrade_clip_gain_field(json)?; }
    // For now, we only normalize any unknown behavior strings into the serde catch-all.
    if let Some(session) = json.get_mut("session")
        && let Some(banks) = session.get_mut("banks").and_then(|b| b.as_array_mut())
    {
        for bank in banks {
            if let Some(cues) = bank.get_mut("cues").and_then(|c| c.as_array_mut()) {
                for cue in cues {
                    if let Some(layers) = cue.get_mut("layers").and_then(|l| l.as_array_mut()) {
                        for layer in layers {
                            if let Some(elements) =
                                layer.get_mut("elements").and_then(|e| e.as_array_mut())
                            {
                                for element in elements {
                                    if let Some(behavior_val) = element.get_mut("behavior") {
                                        // Older files stored parameterless behaviors as bare strings;
                                        // the model uses the tagged form {"type": ...}.
                                        if let Some(s) = behavior_val.as_str() {
                                            let kind = match s {
                                                "Sequential" | "RoundRobin" | "Random" => s,
                                                _ => "Unknown",
                                            };
                                            *behavior_val = serde_json::json!({ "type": kind });
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

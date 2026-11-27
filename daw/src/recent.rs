//! The projects opened or saved most recently, and whether to reopen the last one at
//! startup, kept in a small JSON file in the user's configuration folder.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Most projects the list holds.
pub const MAX_RECENT: usize = 10;

/// What the file holds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Stored {
    /// Newest first.
    projects: Vec<PathBuf>,
    reopen_last: bool,
}

impl Default for Stored {
    fn default() -> Self {
        Self {
            projects: Vec::new(),
            reopen_last: true,
        }
    }
}

/// The recent projects, written back to `file` whenever they change.
#[derive(Debug, Clone)]
pub struct RecentProjects {
    stored: Stored,
    file: PathBuf,
}

impl RecentProjects {
    /// Where the list is kept: `opentone/recent.json` in the user's configuration folder
    /// (`~/.config` on Linux, `%APPDATA%` on Windows, `~/Library/Application Support` on
    /// macOS), if there is one.
    pub fn default_file() -> Option<PathBuf> {
        Some(dirs::config_dir()?.join("opentone").join("recent.json"))
    }

    /// Read the list from `file`; a missing or unreadable file gives an empty list.
    pub fn load(file: PathBuf) -> Self {
        let stored = std::fs::read_to_string(&file)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        Self { stored, file }
    }

    /// The projects, newest first.
    pub fn projects(&self) -> &[PathBuf] {
        &self.stored.projects
    }

    /// Whether the editor opens the last project at startup.
    pub fn reopen_last(&self) -> bool {
        self.stored.reopen_last
    }

    /// The project to open at startup, if any: the newest, when reopening is on.
    pub fn startup_project(&self) -> Option<&Path> {
        self.stored
            .reopen_last
            .then(|| self.stored.projects.first())
            .flatten()
            .map(PathBuf::as_path)
    }

    /// Put `path` at the top of the list (once), keeping at most [`MAX_RECENT`].
    pub fn add(&mut self, path: &Path) -> std::io::Result<()> {
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        self.stored.projects.retain(|p| *p != path);
        self.stored.projects.insert(0, path);
        self.stored.projects.truncate(MAX_RECENT);
        self.write()
    }

    /// Take out the projects whose files are gone. Returns how many were.
    pub fn remove_missing(&mut self) -> std::io::Result<usize> {
        let before = self.stored.projects.len();
        self.stored.projects.retain(|p| p.is_file());
        let removed = before - self.stored.projects.len();
        if removed > 0 {
            self.write()?;
        }
        Ok(removed)
    }

    pub fn set_reopen_last(&mut self, reopen: bool) -> std::io::Result<()> {
        self.stored.reopen_last = reopen;
        self.write()
    }

    fn write(&self) -> std::io::Result<()> {
        // A bare file name has the current directory as its parent: "", nothing to create.
        if let Some(dir) = self.file.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir)?;
        }
        let text = serde_json::to_string_pretty(&self.stored).map_err(std::io::Error::other)?;
        std::fs::write(&self.file, text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("opentone_recent_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn newest_first_once_each_and_at_most_ten() {
        let dir = temp_dir("order");
        let file = dir.join("config/recent.json");
        let mut recent = RecentProjects::load(file.clone());
        assert!(recent.projects().is_empty() && recent.reopen_last());
        for i in 0..12 {
            recent.add(&dir.join(format!("p{i}.rgxproj"))).unwrap();
        }
        recent.add(&dir.join("p5.rgxproj")).unwrap();
        let names: Vec<String> = recent
            .projects()
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            names,
            ["p5", "p11", "p10", "p9", "p8", "p7", "p6", "p4", "p3", "p2"]
                .map(|n| format!("{n}.rgxproj"))
        );
        // Written as it changes, and read back the same.
        recent.set_reopen_last(false).unwrap();
        let reread = RecentProjects::load(file);
        assert_eq!(reread.projects(), recent.projects());
        assert!(!reread.reopen_last());
        assert_eq!(reread.startup_project(), None, "reopening is off");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_projects_can_be_cleared_and_a_damaged_file_reads_as_empty() {
        let dir = temp_dir("missing");
        let kept = dir.join("kept.rgxproj");
        std::fs::write(&kept, "{}").unwrap();
        let file = dir.join("recent.json");
        let mut recent = RecentProjects::load(file.clone());
        recent.add(&dir.join("gone.rgxproj")).unwrap();
        recent.add(&kept).unwrap();
        assert_eq!(recent.startup_project(), Some(kept.as_path()));
        assert_eq!(recent.remove_missing().unwrap(), 1);
        assert_eq!(recent.projects(), std::slice::from_ref(&kept));

        std::fs::write(&file, "not json").unwrap();
        let damaged = RecentProjects::load(file);
        assert!(damaged.projects().is_empty() && damaged.reopen_last());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

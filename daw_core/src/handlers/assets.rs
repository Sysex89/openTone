//! The asset list: importing files into it, which clips use each, and taking files out
//! of it (and back in when an undo brings back a clip that plays one).

use crate::dialogs::{FileDialogs, FileRequest};
use crate::state::DawState;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// What importing a batch of files did, for the status bar.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ImportReport {
    pub added: usize,
    pub already_listed: usize,
    /// Names of files that are not audio the engine can play.
    pub refused: Vec<String>,
    /// The audio files now in Assets (added or already there), in the order given.
    pub files: Vec<String>,
}

impl ImportReport {
    pub fn message(&self) -> String {
        let mut parts = Vec::new();
        if self.added > 0 || (self.already_listed == 0 && self.refused.is_empty()) {
            parts.push(match self.added {
                0 => "No audio files to import".to_string(),
                n => format!("Imported {n} file(s)"),
            });
        }
        if self.already_listed > 0 {
            parts.push(format!("{} already in Assets", self.already_listed));
        }
        if !self.refused.is_empty() {
            let mut names = self
                .refused
                .iter()
                .take(3)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ");
            if self.refused.len() > 3 {
                names.push_str(", …");
            }
            parts.push(format!(
                "{} not supported audio this can play: {names}",
                self.refused.len()
            ));
        }
        parts.join("; ")
    }

    /// One-line error text when one or more files could not be imported; `None` on success.
    pub fn error_message(&self) -> Option<String> {
        if self.refused.is_empty() {
            return None;
        }
        let mut names = self
            .refused
            .iter()
            .take(3)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        if self.refused.len() > 3 {
            names.push_str(", ...");
        }
        Some(format!("Unsupported audio: {names}"))
    }
}

/// Ask the host for WAV/OGG audio files and add them to the asset list.
pub fn pick_and_import(state: &mut DawState, dialogs: &dyn FileDialogs) {
    let request = FileRequest::new(
        "Audio files (WAV, Ogg)",
        opentone_runtime::assets::SUPPORTED_AUDIO_EXTENSIONS,
    );
    if let Some(paths) = dialogs.pick_files(&request) {
        let report = import_paths(state, paths);
        state.status_message = report.error_message();
    }
}

/// Add files to the asset list. A folder adds the `.wav` and `.ogg` files inside it, in
/// subfolders too, in name order; other files in it are passed over. A file named directly is
/// tried whatever its extension.
pub fn import_paths(
    state: &mut DawState,
    paths: impl IntoIterator<Item = PathBuf>,
) -> ImportReport {
    let mut report = ImportReport::default();
    for path in paths {
        let files = if path.is_dir() {
            audio_files_in(&path)
        } else {
            vec![path]
        };
        for file in files {
            if is_listed(state, &file) {
                report.already_listed += 1;
                report.files.push(file.display().to_string());
            } else if import(state, &file).is_ok() {
                report.added += 1;
                report.files.push(file.display().to_string());
            } else {
                let name = file.file_name().unwrap_or(file.as_os_str());
                report.refused.push(name.to_string_lossy().into_owned());
            }
        }
    }
    report
}

/// The `.wav` and `.ogg` files in a folder and its subfolders, sorted by path. A folder
/// reached again through a link (one linking back to a folder above it, say) is searched once.
fn audio_files_in(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut searched = std::collections::HashSet::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let Ok(real) = std::fs::canonicalize(&dir) else {
            continue;
        };
        if !searched.insert(real) {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
            } else if path
                .extension()
                .is_some_and(opentone_runtime::assets::is_supported_audio_extension)
            {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

/// How the session uses an audio file: the clips that play it and the cues they are in.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct AssetUsage {
    pub clips: usize,
    pub cues: usize,
}

/// How every bank and cue of `session` uses each audio file, by path. Files no clip uses
/// are left out.
pub fn asset_usage(session: &opentone_runtime::Session) -> HashMap<&str, AssetUsage> {
    let mut usage: HashMap<&str, AssetUsage> = HashMap::new();
    for bank in session.banks.values() {
        for cue in bank.cues.values() {
            let mut in_cue = HashSet::new();
            let clips = cue
                .layers
                .iter()
                .flat_map(|l| l.elements.iter())
                .flat_map(|e| e.clips.iter());
            for clip in clips {
                let entry = usage.entry(clip.asset_id.as_str()).or_default();
                entry.clips += 1;
                if in_cue.insert(clip.asset_id.as_str()) {
                    entry.cues += 1;
                }
            }
        }
    }
    usage
}

/// Take `paths` out of the asset list, and out of the selection and the audition.
pub fn remove_assets(
    state: &mut DawState,
    engine: &mut opentone_runtime::AudioEngineHandle,
    paths: &[String],
) {
    state.imported_assets.retain(|a| !paths.contains(a));
    for path in paths {
        if !state.removed_assets.contains(path) {
            state.removed_assets.push(path.clone());
        }
    }
    if state
        .selection
        .selected_asset_id
        .as_ref()
        .is_some_and(|a| paths.contains(a))
    {
        state.selection.selected_asset_id = None;
    }
    if engine
        .previewing()
        .is_some_and(|p| paths.iter().any(|a| a == p))
    {
        engine.stop_preview();
    }
    state.status_message = None;
}

/// After an undo or redo: list again the files removed from the asset list that a clip
/// plays once more (as after undoing the deletion of a file's last clip, then removing the
/// file), and put back in its place a relinked file the clips play again. Returns whether a
/// removed file was listed again.
pub fn relist_used_assets(state: &mut DawState, session: &opentone_runtime::Session) -> bool {
    let usage = asset_usage(session);
    // A relink undone (or redone): the file the clips play again takes back its place in
    // the list from the one they no longer play. Latest first, for relinks of relinks.
    for (old, new) in state.relinked_assets.iter().rev() {
        let (used, unused) = match (
            usage.contains_key(old.as_str()),
            usage.contains_key(new.as_str()),
        ) {
            (true, false) => (old, new),
            (false, true) => (new, old),
            _ => continue,
        };
        if !state.imported_assets.contains(used)
            && let Some(slot) = state.imported_assets.iter_mut().find(|a| *a == unused)
        {
            *slot = used.clone();
        }
    }
    let (back, still_removed): (Vec<String>, Vec<String>) =
        std::mem::take(&mut state.removed_assets)
            .into_iter()
            .partition(|path| usage.contains_key(path.as_str()));
    state.removed_assets = still_removed;
    let relisted = !back.is_empty();
    // One listed again (imported anew, say) stays listed once.
    for path in back {
        if !state.imported_assets.contains(&path) {
            state.imported_assets.push(path);
        }
    }
    relisted
}

/// The file name of a path, either separator.
pub fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// Asset browser panel for importing and selecting audio files
/// Add a file to the asset list if the engine can play it. Returns a user-facing error otherwise.
pub fn import(state: &mut DawState, path: &std::path::Path) -> Result<(), String> {
    opentone_runtime::assets::probe_audio(path).map_err(|e| format!("Cannot import: {e}"))?;
    let asset_id = path.display().to_string();
    if !state.imported_assets.contains(&asset_id) {
        state.imported_assets.push(asset_id);
    }
    Ok(())
}

/// Whether `path` is already in the asset list.
pub fn is_listed(state: &DawState, path: &Path) -> bool {
    state.imported_assets.contains(&path.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_folder_linking_back_to_itself_is_searched_once() {
        let dir = std::env::temp_dir().join(format!("opentone_wav_loop_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("sub").join("a.wav"), b"").unwrap();
        std::fs::write(dir.join("sub").join("b.ogg"), b"").unwrap();
        std::os::unix::fs::symlink(&dir, dir.join("sub").join("back")).unwrap();
        assert_eq!(
            audio_files_in(&dir),
            [dir.join("sub").join("a.wav"), dir.join("sub").join("b.ogg")]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_asset_relisted_while_listed_is_listed_once() {
        let mut state = DawState::new(48_000);
        let mut session = opentone_runtime::Session::new("s".into());
        let mut bank =
            opentone_runtime::Bank::new(0, "b".into(), opentone_runtime::LoadPriority::Essential);
        let mut cue = opentone_runtime::Cue::new(0, "c".into(), 48_000);
        let mut layer = opentone_runtime::Layer::new(0, "l".into());
        let mut element = opentone_runtime::Element::new(
            0,
            0,
            opentone_runtime::ElementType::Sequential,
            "e".into(),
            0,
            10,
        );
        element.add_clip(opentone_runtime::Clip::missing("/a.wav", "a.wav", 0, 10));
        layer.add_element(element);
        cue.add_layer(layer);
        bank.add_cue(cue);
        session.add_bank(bank);
        // Removed, imported again, then the removal undone: back in use, and listed.
        state.removed_assets = vec!["/a.wav".into()];
        state.imported_assets = vec!["/a.wav".into()];
        assert!(relist_used_assets(&mut state, &session));
        assert_eq!(state.imported_assets, ["/a.wav"]);
    }

    #[test]
    fn import_accepts_wav_rejects_others_and_skips_duplicates() {
        let dir = std::env::temp_dir().join(format!("regxis_import_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wav = dir.join("kick.wav");
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 44_100,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w = hound::WavWriter::create(&wav, spec).unwrap();
        w.write_sample(0i16).unwrap();
        w.finalize().unwrap();
        let mp3 = dir.join("song.mp3");
        std::fs::write(&mp3, b"ID3 not audio we can decode").unwrap();

        let mut state = DawState::new(48_000);
        import(&mut state, &wav).unwrap();
        import(&mut state, &wav).unwrap();
        assert_eq!(
            state.imported_assets.len(),
            1,
            "duplicates are not added twice"
        );

        let err = import(&mut state, &mp3).unwrap_err();
        assert!(err.starts_with("Cannot import"), "{err}");
        assert_eq!(state.imported_assets.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_import_report_names_a_few_refused_files() {
        let report = ImportReport {
            added: 0,
            already_listed: 0,
            refused: ["a.txt", "b.mp3", "c.aac", "d.flac"]
                .map(String::from)
                .to_vec(),
            files: Vec::new(),
        };
        assert_eq!(
            report.message(),
            "4 not supported audio this can play: a.txt, b.mp3, c.aac, …"
        );
        assert_eq!(
            ImportReport::default().message(),
            "No audio files to import"
        );
    }
}

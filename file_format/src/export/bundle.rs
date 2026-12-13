//! Making an export self-contained: its audio files are copied next to it.

use std::path::{Path, PathBuf};

use crate::diagnostics::ExportDiagnostic;
use crate::export::model::RuntimeSession;

/// Directory, next to an export file, that holds its audio: `music.otex` → `music_assets`.
pub fn assets_dir(export_path: &Path) -> PathBuf {
    let stem = export_path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "export".to_string());
    export_path.with_file_name(format!("{stem}_assets"))
}

/// Copy every audio file `session` refers to into [`assets_dir`] of `export_path` and point
/// the session at the copies with paths relative to the export file, so the export and that
/// directory can be moved or shipped together. Call before writing the session to
/// `export_path`.
///
/// Files that cannot be copied are reported and keep their original path.
pub fn bundle_assets(session: &mut RuntimeSession, export_path: &Path) -> Vec<ExportDiagnostic> {
    let mut diagnostics = Vec::new();
    if session.assets.is_empty() {
        return diagnostics;
    }
    let dir = assets_dir(export_path);
    let dir_name = dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if let Err(e) = std::fs::create_dir_all(&dir) {
        diagnostics.push(ExportDiagnostic::error(
            "ASSET_DIR",
            format!("Could not create {}: {e}", dir.display()),
        ));
        return diagnostics;
    }
    for asset in &mut session.assets {
        let source = Path::new(&asset.path);
        let extension = source
            .extension()
            .map(|e| e.to_string_lossy().into_owned())
            .unwrap_or_else(|| "wav".to_string());
        // Named by key: unique even when two source files share a file name.
        let file_name = format!("{:016x}.{extension}", asset.key.0);
        let target = dir.join(&file_name);
        // Already the bundled copy (exported again over itself): copying a file onto itself
        // empties it.
        let copied = if same_file(source, &target) {
            Ok(0)
        } else {
            std::fs::copy(source, &target)
        };
        match copied {
            Ok(_) => asset.path = format!("{dir_name}/{file_name}"),
            Err(e) => diagnostics.push(ExportDiagnostic::warning(
                "ASSET_NOT_COPIED",
                format!("Could not copy {}: {e}", source.display()),
            )),
        }
    }
    diagnostics
}

/// Whether `a` and `b` are the same file: the same path once links are followed, or (on
/// Unix) two names of it.
fn same_file(a: &Path, b: &Path) -> bool {
    let (Ok(ca), Ok(cb)) = (a.canonicalize(), b.canonicalize()) else {
        return false;
    };
    if ca == cb {
        return true;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let (Ok(ma), Ok(mb)) = (std::fs::metadata(&ca), std::fs::metadata(&cb)) {
            return ma.dev() == mb.dev() && ma.ino() == mb.ino();
        }
    }
    false
}

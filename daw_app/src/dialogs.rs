//! The system's file dialogs, answering `daw_core`'s [`FileDialogs`].

use opentone_core::dialogs::{FileDialogs, FileRequest};
use std::path::PathBuf;

/// The system's file dialogs (through rfd), as the desktop app asks for files.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemDialogs;

impl SystemDialogs {
    fn dialog(request: &FileRequest) -> rfd::FileDialog {
        let mut dialog = rfd::FileDialog::new().add_filter(request.filter_name, request.extensions);
        if let Some(title) = &request.title {
            dialog = dialog.set_title(title);
        }
        if let Some(directory) = &request.directory {
            dialog = dialog.set_directory(directory);
        }
        if let Some(name) = &request.file_name {
            dialog = dialog.set_file_name(name);
        }
        dialog
    }
}

impl FileDialogs for SystemDialogs {
    fn pick_file(&self, request: &FileRequest) -> Option<PathBuf> {
        Self::dialog(request).pick_file()
    }

    fn pick_files(&self, request: &FileRequest) -> Option<Vec<PathBuf>> {
        Self::dialog(request).pick_files()
    }

    fn save_file(&self, request: &FileRequest) -> Option<PathBuf> {
        Self::dialog(request).save_file()
    }
}

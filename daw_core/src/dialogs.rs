//! The file dialogs the editor's handlers need, asked of whatever hosts the editor: the
//! desktop app answers with the system's dialogs (`opentone_ui::dialogs::SystemDialogs`); a game's
//! own editor may answer with its own, and tests with fixed paths.

use std::path::PathBuf;

/// One question for a file: what it is for, the kind of file, and where to start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRequest {
    /// The dialog's title; `None` for the host's default.
    pub title: Option<String>,
    /// The kind of file, as shown in the dialog ("Regxis Project").
    pub filter_name: &'static str,
    /// The extensions of that kind, without the dot.
    pub extensions: &'static [&'static str],
    /// The directory to start in; `None` for the host's choice.
    pub directory: Option<PathBuf>,
    /// The file name to suggest.
    pub file_name: Option<String>,
}

impl FileRequest {
    /// A request for files of one kind, with no title, directory or name suggested.
    pub fn new(filter_name: &'static str, extensions: &'static [&'static str]) -> Self {
        FileRequest {
            title: None,
            filter_name,
            extensions,
            directory: None,
            file_name: None,
        }
    }

    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn directory(mut self, directory: impl Into<PathBuf>) -> Self {
        self.directory = Some(directory.into());
        self
    }

    pub fn file_name(mut self, name: impl Into<String>) -> Self {
        self.file_name = Some(name.into());
        self
    }
}

/// Where the editor's handlers ask for files. Each answer is `None` when the user cancels.
pub trait FileDialogs {
    /// An existing file to open.
    fn pick_file(&self, request: &FileRequest) -> Option<PathBuf>;
    /// One or more existing files to open.
    fn pick_files(&self, request: &FileRequest) -> Option<Vec<PathBuf>>;
    /// Where to write a file.
    fn save_file(&self, request: &FileRequest) -> Option<PathBuf>;
}

/// Dialogs that are always cancelled: for hosts with nowhere to ask, and tests that never
/// reach a dialog.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoDialogs;

impl FileDialogs for NoDialogs {
    fn pick_file(&self, _: &FileRequest) -> Option<PathBuf> {
        None
    }

    fn pick_files(&self, _: &FileRequest) -> Option<Vec<PathBuf>> {
        None
    }

    fn save_file(&self, _: &FileRequest) -> Option<PathBuf> {
        None
    }
}

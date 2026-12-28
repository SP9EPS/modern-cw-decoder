//! The "Browse…" buttons of the path fields (T39.6): each field that takes a file or a folder has one, and it opens
//! the system dialog of the `rfd` crate. The dialog runs on a thread of its own, like the WAV dialog
//! (`wavpicker.rs`, which holds the thread and the channel), so the window keeps drawing while it is open; the
//! chosen path comes back to the field that asked for it.

use crate::wavpicker::WavPicker;
use std::path::{Path, PathBuf};

/// The path fields that have a Browse button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathField {
    /// The language model file (`lm-v1.json`).
    Model,
    /// The own MASTER.SCP file.
    Scp,
    /// The countries and zones file (`cty.dat`).
    Cty,
    /// The file with the exchange list of a contest.
    ExchangeList,
    /// The folder of the models.
    ModelsDir,
    /// The folder of the session logs.
    SessionDir,
}

impl PathField {
    /// True for the fields that take a folder (the dialog chooses folders, not files).
    pub fn is_folder(self) -> bool {
        matches!(self, Self::ModelsDir | Self::SessionDir)
    }

    /// The file filters of the dialog: the name of each and its extensions. Empty means every file.
    pub fn filters(self) -> &'static [(&'static str, &'static [&'static str])] {
        match self {
            Self::Model => &[("JSON", &["json"])],
            Self::Scp => &[("MASTER.SCP", &["scp", "txt"])],
            Self::Cty => &[("cty.dat", &["dat"])],
            Self::ExchangeList | Self::ModelsDir | Self::SessionDir => &[],
        }
    }
}

/// The folder a dialog opens in: the field's own folder when it exists, otherwise the folder of its file.
pub fn start_dir(field: PathField, current: &Path) -> Option<PathBuf> {
    if field.is_folder() {
        current.is_dir().then(|| current.to_path_buf())
    } else {
        current
            .parent()
            .filter(|d| d.is_dir())
            .map(Path::to_path_buf)
    }
}

/// Opens the dialog of `field` on the picker `picker` (a second one next to the WAV picker, so the two never
/// share a dialog). `current` is the value of the field; `parent` is the dialog that has the window as its parent
/// (see `app.rs`); `wake` is called when the dialog closes, to draw the window again.
pub fn open(
    picker: &mut WavPicker,
    field: PathField,
    current: PathBuf,
    parent: Option<rfd::FileDialog>,
    wake: impl FnOnce() + Send + 'static,
) {
    let dir = start_dir(field, &current);
    picker.open_with(
        Box::new(move || {
            let mut dialog = parent.unwrap_or_default();
            for (name, exts) in field.filters() {
                dialog = dialog.add_filter(*name, exts);
            }
            if let Some(dir) = dir {
                dialog = dialog.set_directory(dir);
            }
            if field.is_folder() {
                dialog.pick_folder()
            } else {
                dialog.pick_file()
            }
        }),
        wake,
    );
}

/// The "Browse…" button next to a path field: true when it was clicked. Greyed while a dialog is open.
pub fn browse_button(ui: &mut egui::Ui, text: &str, enabled: bool) -> bool {
    ui.add_enabled(enabled, egui::Button::new(text)).clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_fields_open_in_their_own_folder() {
        let dir = cw_testkit::temp_dir();
        assert_eq!(start_dir(PathField::ModelsDir, &dir), Some(dir.clone()));
        assert_eq!(
            start_dir(PathField::SessionDir, Path::new("/no/such/folder/x")),
            None
        );
    }

    #[test]
    fn file_fields_open_in_the_folder_of_their_file() {
        let dir = cw_testkit::temp_dir();
        let file = dir.join("lm-v1.json");
        assert_eq!(start_dir(PathField::Model, &file), Some(dir.clone()));
        assert_eq!(
            start_dir(PathField::Cty, Path::new("/no/such/folder/cty.dat")),
            None
        );
    }

    #[test]
    fn only_the_model_directory_and_session_folder_are_folders() {
        let folders: Vec<PathField> = [
            PathField::Model,
            PathField::Scp,
            PathField::Cty,
            PathField::ExchangeList,
            PathField::ModelsDir,
            PathField::SessionDir,
        ]
        .into_iter()
        .filter(|f| f.is_folder())
        .collect();
        assert_eq!(folders, vec![PathField::ModelsDir, PathField::SessionDir]);
    }
}

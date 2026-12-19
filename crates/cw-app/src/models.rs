//! Which decoder runs and where its files are: the decoder and mode choices, the model and
//! data file lookup next to the executable or in the working directory.

use crate::strings::s as txt;
use std::path::{Path, PathBuf};

/// Decoder choice in the UI and in the settings file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecoderChoice {
    /// Threshold decoder (`"classic"`).
    Classic,
    /// `cw-v1-s-v7`.
    NeuralSmall,
    /// `cw-v1-l` (`"neural-l"`).
    NeuralLarge,
}

impl DecoderChoice {
    /// Value stored in the settings file.
    pub fn as_str(self) -> &'static str {
        match self {
            DecoderChoice::Classic => "classic",
            DecoderChoice::NeuralSmall => "neural-s",
            DecoderChoice::NeuralLarge => "neural-l",
        }
    }

    /// Parses a settings value; unknown text gives `None`.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "classic" => Some(DecoderChoice::Classic),
            "neural-s" => Some(DecoderChoice::NeuralSmall),
            "neural-l" => Some(DecoderChoice::NeuralLarge),
            _ => None,
        }
    }

    /// Name shown in the UI.
    pub fn label(self) -> &'static str {
        match self {
            DecoderChoice::Classic => txt().dec_classic,
            DecoderChoice::NeuralSmall => txt().dec_small,
            DecoderChoice::NeuralLarge => txt().dec_large,
        }
    }

    /// Model directory name below the models directory.
    pub fn model_name(self) -> Option<&'static str> {
        match self {
            DecoderChoice::Classic => None,
            DecoderChoice::NeuralSmall => Some("cw-v1-s-v7"),
            DecoderChoice::NeuralLarge => Some("cw-v1-l"),
        }
    }
}

/// Channel mode in the UI and in the settings file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModeChoice {
    /// One signal near a chosen frequency (`"single"`).
    Single,
    /// Every detected signal (`"multi"`).
    Multi,
}

impl ModeChoice {
    /// Value stored in the settings file.
    pub fn as_str(self) -> &'static str {
        match self {
            ModeChoice::Single => "single",
            ModeChoice::Multi => "multi",
        }
    }

    /// Parses a settings value; unknown text gives single-signal mode.
    pub fn parse(s: &str) -> Self {
        if s == "multi" {
            ModeChoice::Multi
        } else {
            ModeChoice::Single
        }
    }
}

/// The decoder used when the user has not chosen, the same for both modes: the small model
///.
pub fn default_decoder() -> DecoderChoice {
    DecoderChoice::NeuralSmall
}

/// Migrates a stored choice: `neural-l` with no `cw-v1-l` directory on disk becomes the small
/// model, everything else is kept.
pub fn migrate_decoder(choice: DecoderChoice, large_available: bool) -> DecoderChoice {
    if choice == DecoderChoice::NeuralLarge && !large_available {
        DecoderChoice::NeuralSmall
    } else {
        choice
    }
}

/// Finds `<models_dir>/<name>` (with `model.onnx` and `model.json`): an absolute
/// `models_dir` is used as is, a relative one is looked up next to the executable and then
/// in the working directory.
pub fn find_model(
    models_dir: &str,
    name: &str,
    exe_dir: Option<&Path>,
    cwd: &Path,
) -> Option<PathBuf> {
    let base = Path::new(models_dir);
    let candidates: Vec<PathBuf> = if base.is_absolute() {
        vec![base.join(name)]
    } else {
        exe_dir
            .into_iter()
            .chain(std::iter::once(cwd))
            .map(|d| d.join(base).join(name))
            .collect()
    };
    candidates
        .into_iter()
        .find(|p| p.join("model.onnx").is_file() && p.join("model.json").is_file())
}

/// A file given relative to the executable's directory or the working directory (an absolute
/// path is used as it is); `None` when it does not exist.
pub fn find_file(rel: &str, exe_dir: Option<&Path>, cwd: &Path) -> Option<PathBuf> {
    let p = Path::new(rel);
    if p.is_absolute() {
        return p.is_file().then(|| p.to_path_buf());
    }
    exe_dir
        .into_iter()
        .chain(std::iter::once(cwd))
        .map(|d| d.join(p))
        .find(|c| c.is_file())
}

/// The default callsign book path in the settings (the package layout, `data\MASTER.SCP`).
pub const DEFAULT_SCP_PATH: &str = "data/MASTER.SCP";

/// Where a developer's build puts the downloaded book (`tools/scp/update.py`).
pub const DEV_SCP_PATH: &str = "data/scp/MASTER.SCP";

/// Finds the callsign book for the configured path.
///
/// The configured path is looked up as `find_file` does. Only when it is the default
/// `data/MASTER.SCP` and that file is not there, `data/scp/MASTER.SCP` is tried with the same
/// rules (next to the executable, then in the working directory). A path chosen by the user
/// never falls back. This one helper is used by the book probe (status, self-check) and by the
/// context configuration, so they always agree on the file.
pub fn find_book(configured: &str, exe_dir: Option<&Path>, cwd: &Path) -> Option<PathBuf> {
    find_file(configured, exe_dir, cwd).or_else(|| {
        let is_default = configured.replace('\\', "/") == DEFAULT_SCP_PATH;
        if is_default {
            find_file(DEV_SCP_PATH, exe_dir, cwd)
        } else {
            None
        }
    })
}

/// Directory of the running executable, if known.
pub fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
}

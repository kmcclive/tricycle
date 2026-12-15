//! Persisted user preferences, templates and portable mode (upstream issue
//! #145).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::config::{AudioConfig, HardwareAcceleration, SubtitleConfig, VideoConfig};
use crate::i18n::Language;
use crate::presets::JobTemplate;

/// Marker file that switches Tricycle into portable mode.
pub const PORTABLE_MARKER: &str = "tricycle.portable";

/// File name used for the settings document.
pub const SETTINGS_FILE_NAME: &str = "settings.json";

/// The settings the user last applied, so the UI can restore them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedConfig {
    pub video: VideoConfig,
    pub audio: Vec<AudioConfig>,
    pub subtitles: SubtitleConfig,
    /// Name of the template this configuration came from, if any.
    pub template: Option<String>,
}

/// Everything persisted between sessions.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub language: Language,
    pub last_used: Option<SavedConfig>,
    pub templates: BTreeMap<String, JobTemplate>,
    pub output_directory: Option<PathBuf>,
    pub hardware: HardwareAcceleration,
}

/// Errors produced while loading or saving settings.
#[derive(Debug, Error)]
pub enum SettingsError {
    #[error("could not read settings from {path}: {source}")]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("could not write settings to {path}: {source}")]
    Write {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid settings JSON in {path}: {source}")]
    Invalid {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },
}

impl AppSettings {
    /// Loads settings from `path`, returning defaults when the file does not
    /// exist yet.
    pub fn load_from(path: &Path) -> Result<Self, SettingsError> {
        match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).map_err(|source| SettingsError::Invalid {
                path: path.to_path_buf(),
                source,
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(source) => Err(SettingsError::Read {
                path: path.to_path_buf(),
                source,
            }),
        }
    }

    /// Saves settings to `path`, creating parent directories as needed.
    pub fn save_to(&self, path: &Path) -> Result<(), SettingsError> {
        if let Some(parent) = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            std::fs::create_dir_all(parent).map_err(|source| SettingsError::Write {
                path: path.to_path_buf(),
                source,
            })?;
        }

        let json = serde_json::to_string_pretty(self).expect("settings are always serializable");

        std::fs::write(path, json).map_err(|source| SettingsError::Write {
            path: path.to_path_buf(),
            source,
        })
    }

    /// Where settings live: next to the executable in portable mode, in the
    /// per-user config directory otherwise.
    pub fn default_path() -> PathBuf {
        let executable_dir = std::env::current_exe()
            .ok()
            .and_then(|executable| executable.parent().map(Path::to_path_buf));

        settings_path(executable_dir.as_deref(), dirs::config_dir().as_deref())
    }

    /// Whether the portable marker sits next to the running executable.
    pub fn is_portable() -> bool {
        std::env::current_exe()
            .ok()
            .and_then(|executable| executable.parent().map(Path::to_path_buf))
            .is_some_and(|directory| is_portable_in(&directory))
    }

    /// Loads settings from [`Self::default_path`].
    pub fn load() -> Result<Self, SettingsError> {
        Self::load_from(&Self::default_path())
    }

    /// Saves settings to [`Self::default_path`].
    pub fn save(&self) -> Result<(), SettingsError> {
        self.save_to(&Self::default_path())
    }
}

/// Whether `directory` contains the portable marker file.
pub fn is_portable_in(directory: &Path) -> bool {
    directory.join(PORTABLE_MARKER).is_file()
}

/// Computes the settings path from an executable directory and a per-user
/// config root.
///
/// This is separate from [`AppSettings::default_path`] so portable mode can be
/// tested without moving the test executable.
pub fn settings_path(executable_dir: Option<&Path>, config_dir: Option<&Path>) -> PathBuf {
    if let Some(directory) = executable_dir
        && is_portable_in(directory)
    {
        return directory.join(SETTINGS_FILE_NAME);
    }

    config_dir
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("tricycle")
        .join(SETTINGS_FILE_NAME)
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;
    use crate::config::{AudioCodec, SubtitleMode, VideoCodec};
    use crate::presets::builtin_templates;

    fn populated() -> AppSettings {
        let mut templates = BTreeMap::new();
        for template in builtin_templates() {
            templates.insert(template.name.clone(), template);
        }

        AppSettings {
            language: Language::French,
            hardware: HardwareAcceleration::Nvenc,
            output_directory: Some(PathBuf::from("C:\\output")),
            last_used: Some(SavedConfig {
                video: VideoConfig {
                    codec: VideoCodec::Hevc,
                    ..VideoConfig::default()
                },
                audio: vec![AudioConfig::new(1, AudioCodec::Ac3)],
                subtitles: SubtitleConfig::new(SubtitleMode::All),
                template: Some("hdr-hevc".into()),
            }),
            templates,
        }
    }

    #[test]
    fn defaults() {
        let settings = AppSettings::default();
        assert_eq!(settings.language, Language::English);
        assert!(settings.last_used.is_none());
        assert!(settings.templates.is_empty());
        assert!(settings.output_directory.is_none());
        assert_eq!(settings.hardware, HardwareAcceleration::None);
    }

    #[test]
    fn roundtrips_through_a_file() {
        let root = TempDir::new().unwrap();
        let path = root.path().join("nested").join("settings.json");
        let settings = populated();

        settings.save_to(&path).unwrap();
        assert!(path.is_file());

        let loaded = AppSettings::load_from(&path).unwrap();
        assert_eq!(loaded, settings);
        assert_eq!(loaded.language, Language::French);
        assert!(loaded.templates.contains_key("hdr-hevc"));
    }

    #[test]
    fn missing_file_loads_defaults() {
        let root = TempDir::new().unwrap();
        let loaded = AppSettings::load_from(&root.path().join("nope.json")).unwrap();
        assert_eq!(loaded, AppSettings::default());
    }

    #[test]
    fn invalid_json_is_an_error() {
        let root = TempDir::new().unwrap();
        let path = root.path().join("settings.json");
        std::fs::write(&path, "{ not json").unwrap();

        let error = AppSettings::load_from(&path).unwrap_err();
        assert!(matches!(error, SettingsError::Invalid { .. }));
        assert!(error.to_string().contains("settings.json"));
    }

    #[test]
    fn partial_json_falls_back_to_defaults() {
        let root = TempDir::new().unwrap();
        let path = root.path().join("settings.json");
        std::fs::write(&path, r#"{"language":"french"}"#).unwrap();

        let loaded = AppSettings::load_from(&path).unwrap();
        assert_eq!(loaded.language, Language::French);
        assert_eq!(loaded.hardware, HardwareAcceleration::None);
        assert!(loaded.templates.is_empty());
    }

    #[test]
    fn portable_mode_changes_the_settings_path() {
        let root = TempDir::new().unwrap();
        let executable_dir = root.path().join("app");
        let config_dir = root.path().join("config");
        std::fs::create_dir_all(&executable_dir).unwrap();

        // Without the marker: per-user config directory.
        assert!(!is_portable_in(&executable_dir));
        assert_eq!(
            settings_path(Some(&executable_dir), Some(&config_dir)),
            config_dir.join("tricycle").join(SETTINGS_FILE_NAME)
        );

        // With the marker next to the executable: portable.
        std::fs::write(executable_dir.join(PORTABLE_MARKER), b"").unwrap();
        assert!(is_portable_in(&executable_dir));
        assert_eq!(
            settings_path(Some(&executable_dir), Some(&config_dir)),
            executable_dir.join(SETTINGS_FILE_NAME)
        );
    }

    #[test]
    fn settings_path_handles_missing_directories() {
        assert_eq!(
            settings_path(None, None),
            PathBuf::from(".").join("tricycle").join(SETTINGS_FILE_NAME)
        );
    }

    #[test]
    fn marker_must_be_a_file() {
        let root = TempDir::new().unwrap();
        std::fs::create_dir(root.path().join(PORTABLE_MARKER)).unwrap();
        assert!(!is_portable_in(root.path()));
    }
}

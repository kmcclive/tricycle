//! Locating the ffmpeg executable used to run transcode jobs.
//!
//! Resolution order:
//! 1. `TRICYCLE_FFMPEG` (an explicit path; if it is set but missing this is an
//!    error rather than a silent fallback),
//! 2. `ffmpeg` on `PATH`,
//! 3. the binary bundled with the legacy Windows UI
//!    (`Tricycle.UI.Windows/Assets/Tools/FFmpeg/ffmpeg.exe`) when running from
//!    a source checkout.

use std::{
    ffi::OsStr,
    fmt,
    path::{Path, PathBuf},
};

/// Environment variable that overrides the ffmpeg location.
pub const FFMPEG_ENV: &str = "TRICYCLE_FFMPEG";

/// Location of the ffmpeg binary bundled with the legacy Windows UI,
/// relative to the repository root.
pub const BUNDLED_FFMPEG: &str = "Tricycle.UI.Windows/Assets/Tools/FFmpeg/ffmpeg.exe";

/// The executable name searched for on `PATH`.
pub fn ffmpeg_exe_name() -> &'static str {
    if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" }
}

/// Error returned when no usable ffmpeg binary can be found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FfmpegNotFound {
    tried: Vec<String>,
}

impl FfmpegNotFound {
    /// Every location that was checked, for display in the UI.
    pub fn tried(&self) -> &[String] {
        &self.tried
    }
}

impl fmt::Display for FfmpegNotFound {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "ffmpeg not found (set {FFMPEG_ENV}, add it to PATH, or install the bundled binary). Tried: {}",
            self.tried().join(", ")
        )
    }
}

impl std::error::Error for FfmpegNotFound {}

/// Locates ffmpeg using the process environment.
pub fn find_ffmpeg() -> Result<PathBuf, FfmpegNotFound> {
    let override_path = std::env::var_os(FFMPEG_ENV).map(PathBuf::from);
    let search_path = std::env::var_os("PATH");
    let repo_root = find_repo_root();
    pick_ffmpeg(
        override_path.as_deref(),
        search_path.as_deref(),
        repo_root.as_deref(),
    )
}

/// Pure resolution logic, separated from the environment for testing.
///
/// `override_path` is the value of [`FFMPEG_ENV`], `search_path` the `PATH`
/// variable and `repo_root` the root of a source checkout.
pub fn pick_ffmpeg(
    override_path: Option<&Path>,
    search_path: Option<&OsStr>,
    repo_root: Option<&Path>,
) -> Result<PathBuf, FfmpegNotFound> {
    let mut tried = Vec::new();

    if let Some(path) = override_path {
        if path.is_file() {
            return Ok(path.to_path_buf());
        }
        tried.push(format!("{FFMPEG_ENV}={}", path.display()));
        return Err(FfmpegNotFound { tried });
    }

    if let Some(search_path) = search_path {
        for directory in std::env::split_paths(search_path) {
            let candidate = directory.join(ffmpeg_exe_name());
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
        tried.push(format!("PATH ({})", search_path.to_string_lossy()));
    }

    if let Some(root) = repo_root {
        let candidate = root.join(BUNDLED_FFMPEG);
        if candidate.is_file() {
            return Ok(candidate);
        }
        tried.push(candidate.display().to_string());
    }

    Err(FfmpegNotFound { tried })
}

/// Walks up from the working directory and the executable looking for the
/// legacy UI folder of a source checkout.
fn find_repo_root() -> Option<PathBuf> {
    let mut starts = Vec::new();
    if let Ok(directory) = std::env::current_dir() {
        starts.push(directory);
    }
    if let Ok(executable) = std::env::current_exe()
        && let Some(parent) = executable.parent()
    {
        starts.push(parent.to_path_buf());
    }
    for start in starts {
        for ancestor in start.ancestors().take(12) {
            if ancestor.join("Tricycle.UI.Windows").is_dir() {
                return Some(ancestor.to_path_buf());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Minimal temporary directory helper (the crate has no dev-dependencies).
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "tricycle-gpui-ffmpeg-{name}-{}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).expect("create temp dir");
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }

        fn touch(&self, relative: &str) -> PathBuf {
            let path = self.0.join(relative);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).expect("create parent dir");
            }
            std::fs::write(&path, b"").expect("write file");
            path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn override_wins_when_it_exists() {
        let directory = TempDir::new("override");
        let fake = directory.touch("custom-ffmpeg.exe");
        assert_eq!(pick_ffmpeg(Some(&fake), None, None).unwrap(), fake);
    }

    #[test]
    fn missing_override_is_an_error() {
        let directory = TempDir::new("bad-override");
        let missing = directory.path().join("nope.exe");
        let error = pick_ffmpeg(Some(&missing), None, None).unwrap_err();
        assert!(error.to_string().contains(FFMPEG_ENV));
        assert!(error.tried()[0].contains("nope.exe"));
    }

    #[test]
    fn path_is_searched() {
        let directory = TempDir::new("path");
        let fake = directory.touch(ffmpeg_exe_name());
        let search = std::env::join_paths([directory.path()]).unwrap();
        assert_eq!(pick_ffmpeg(None, Some(&search), None).unwrap(), fake);
    }

    #[test]
    fn bundled_binary_is_the_last_resort() {
        let directory = TempDir::new("bundled");
        let fake = directory.touch(BUNDLED_FFMPEG);
        assert_eq!(
            pick_ffmpeg(None, None, Some(directory.path())).unwrap(),
            fake
        );
    }

    #[test]
    fn reports_everything_it_tried() {
        let directory = TempDir::new("missing");
        let search = std::env::join_paths([directory.path()]).unwrap();
        let error = pick_ffmpeg(None, Some(&search), Some(directory.path())).unwrap_err();
        assert_eq!(error.tried().len(), 2);
        assert!(error.to_string().contains("Tried:"));
    }
}

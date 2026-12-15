//! Locating the ffmpeg/ffprobe executables used by the desktop app.
//!
//! Resolution order for each tool:
//! 1. its environment variable (`TRICYCLE_FFMPEG` / `TRICYCLE_FFPROBE`; an
//!    explicit path that is missing is an error rather than a silent fallback),
//! 2. the tool on `PATH`,
//! 3. the binary bundled with the legacy Windows UI
//!    (`Tricycle.UI.Windows/Assets/Tools/FFmpeg/`) when running from a source
//!    checkout.

use std::{
    ffi::OsStr,
    fmt,
    path::{Path, PathBuf},
};

/// Environment variable that overrides the ffmpeg location.
pub const FFMPEG_ENV: &str = "TRICYCLE_FFMPEG";

/// Environment variable that overrides the ffprobe location.
pub const FFPROBE_ENV: &str = "TRICYCLE_FFPROBE";

/// Location of the ffmpeg binary bundled with the legacy Windows UI,
/// relative to the repository root.
pub const BUNDLED_FFMPEG: &str = "Tricycle.UI.Windows/Assets/Tools/FFmpeg/ffmpeg.exe";

/// Location of the ffprobe binary bundled with the legacy Windows UI,
/// relative to the repository root.
pub const BUNDLED_FFPROBE: &str = "Tricycle.UI.Windows/Assets/Tools/FFmpeg/ffprobe.exe";

/// The ffmpeg executable name searched for on `PATH`.
pub fn ffmpeg_exe_name() -> &'static str {
    if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" }
}

/// The ffprobe executable name searched for on `PATH`.
pub fn ffprobe_exe_name() -> &'static str {
    if cfg!(windows) { "ffprobe.exe" } else { "ffprobe" }
}

/// Error returned when no usable tool binary can be found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolNotFound {
    tool: &'static str,
    env: &'static str,
    tried: Vec<String>,
}

/// Backwards-compatible name for the ffmpeg lookup error.
pub type FfmpegNotFound = ToolNotFound;

impl ToolNotFound {
    /// Every location that was checked, for display in the UI.
    pub fn tried(&self) -> &[String] {
        &self.tried
    }

    /// The tool that could not be located (`ffmpeg` or `ffprobe`).
    pub fn tool(&self) -> &'static str {
        self.tool
    }
}

impl fmt::Display for ToolNotFound {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} not found (set {}, add it to PATH, or install the bundled binary). Tried: {}",
            self.tool,
            self.env,
            self.tried().join(", ")
        )
    }
}

impl std::error::Error for ToolNotFound {}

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

/// Locates ffprobe using the process environment.
pub fn find_ffprobe() -> Result<PathBuf, ToolNotFound> {
    let override_path = std::env::var_os(FFPROBE_ENV).map(PathBuf::from);
    let search_path = std::env::var_os("PATH");
    let repo_root = find_repo_root();
    pick_ffprobe(
        override_path.as_deref(),
        search_path.as_deref(),
        repo_root.as_deref(),
    )
}

/// Pure ffmpeg resolution logic, separated from the environment for testing.
///
/// `override_path` is the value of [`FFMPEG_ENV`], `search_path` the `PATH`
/// variable and `repo_root` the root of a source checkout.
pub fn pick_ffmpeg(
    override_path: Option<&Path>,
    search_path: Option<&OsStr>,
    repo_root: Option<&Path>,
) -> Result<PathBuf, FfmpegNotFound> {
    pick_tool(
        "ffmpeg",
        ffmpeg_exe_name(),
        FFMPEG_ENV,
        BUNDLED_FFMPEG,
        override_path,
        search_path,
        repo_root,
    )
}

/// Pure ffprobe resolution logic, separated from the environment for testing.
pub fn pick_ffprobe(
    override_path: Option<&Path>,
    search_path: Option<&OsStr>,
    repo_root: Option<&Path>,
) -> Result<PathBuf, ToolNotFound> {
    pick_tool(
        "ffprobe",
        ffprobe_exe_name(),
        FFPROBE_ENV,
        BUNDLED_FFPROBE,
        override_path,
        search_path,
        repo_root,
    )
}

fn pick_tool(
    tool: &'static str,
    exe_name: &str,
    env: &'static str,
    bundled: &str,
    override_path: Option<&Path>,
    search_path: Option<&OsStr>,
    repo_root: Option<&Path>,
) -> Result<PathBuf, ToolNotFound> {
    let mut tried = Vec::new();

    if let Some(path) = override_path {
        if path.is_file() {
            return Ok(path.to_path_buf());
        }
        tried.push(format!("{env}={}", path.display()));
        return Err(ToolNotFound { tool, env, tried });
    }

    if let Some(search_path) = search_path {
        for directory in std::env::split_paths(search_path) {
            let candidate = directory.join(exe_name);
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
        tried.push(format!("PATH ({})", search_path.to_string_lossy()));
    }

    if let Some(root) = repo_root {
        let candidate = root.join(bundled);
        if candidate.is_file() {
            return Ok(candidate);
        }
        tried.push(candidate.display().to_string());
    }

    Err(ToolNotFound { tool, env, tried })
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
        assert_eq!(error.tool(), "ffmpeg");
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

    #[test]
    fn ffprobe_uses_its_own_override() {
        let directory = TempDir::new("ffprobe-override");
        let fake = directory.touch("custom-ffprobe.exe");
        assert_eq!(pick_ffprobe(Some(&fake), None, None).unwrap(), fake);
    }

    #[test]
    fn ffprobe_is_searched_on_path() {
        let directory = TempDir::new("ffprobe-path");
        let fake = directory.touch(ffprobe_exe_name());
        let search = std::env::join_paths([directory.path()]).unwrap();
        assert_eq!(pick_ffprobe(None, Some(&search), None).unwrap(), fake);
    }

    #[test]
    fn bundled_ffprobe_is_the_last_resort() {
        let directory = TempDir::new("ffprobe-bundled");
        let fake = directory.touch(BUNDLED_FFPROBE);
        assert_eq!(
            pick_ffprobe(None, None, Some(directory.path())).unwrap(),
            fake
        );
    }
}

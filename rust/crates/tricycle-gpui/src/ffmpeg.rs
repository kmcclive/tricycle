//! Locating the ffmpeg and ffprobe executables used by the desktop app.
//!
//! Resolution order for each tool:
//! 1. its environment variable (`TRICYCLE_FFMPEG` / `TRICYCLE_FFPROBE`; an
//!    explicit path that is missing is an error rather than a silent
//!    fallback),
//! 2. the executable on `PATH`,
//! 3. the binary bundled under `tools/FFmpeg/bin/` when running from a
//!    source checkout.

use std::{
    ffi::OsStr,
    fmt,
    path::{Path, PathBuf},
};

/// Environment variable that overrides the ffmpeg location.
pub const FFMPEG_ENV: &str = "TRICYCLE_FFMPEG";
/// Environment variable that overrides the ffprobe location.
pub const FFPROBE_ENV: &str = "TRICYCLE_FFPROBE";

/// Location of the ffmpeg binary bundled in the repository,
/// relative to the repository root.
pub const BUNDLED_FFMPEG: &str = "tools/FFmpeg/bin/ffmpeg.exe";
/// Location of the bundled ffprobe binary.
pub const BUNDLED_FFPROBE: &str = "tools/FFmpeg/bin/ffprobe.exe";

/// An external executable the app depends on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Ffmpeg,
    Ffprobe,
}

impl Tool {
    /// Base name without the platform extension.
    pub fn name(self) -> &'static str {
        match self {
            Tool::Ffmpeg => "ffmpeg",
            Tool::Ffprobe => "ffprobe",
        }
    }

    /// Executable name on this platform.
    pub fn exe_name(self) -> &'static str {
        if cfg!(windows) {
            match self {
                Tool::Ffmpeg => "ffmpeg.exe",
                Tool::Ffprobe => "ffprobe.exe",
            }
        } else {
            self.name()
        }
    }

    /// The override environment variable.
    pub fn env_var(self) -> &'static str {
        match self {
            Tool::Ffmpeg => FFMPEG_ENV,
            Tool::Ffprobe => FFPROBE_ENV,
        }
    }

    /// The bundled binary path relative to the repository root.
    pub fn bundled_relative(self) -> &'static str {
        match self {
            Tool::Ffmpeg => BUNDLED_FFMPEG,
            Tool::Ffprobe => BUNDLED_FFPROBE,
        }
    }
}

/// Error returned when no usable executable can be found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolNotFound {
    tool: Tool,
    tried: Vec<String>,
}

impl ToolNotFound {
    /// Every location that was checked, for display in the UI.
    pub fn tried(&self) -> &[String] {
        &self.tried
    }
}

impl fmt::Display for ToolNotFound {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} not found (set {}, add it to PATH, or install the bundled binary). Tried: {}",
            self.tool.name(),
            self.tool.env_var(),
            self.tried().join(", ")
        )
    }
}

impl std::error::Error for ToolNotFound {}

/// Locates ffmpeg using the process environment.
pub fn find_ffmpeg() -> Result<PathBuf, ToolNotFound> {
    find_tool(Tool::Ffmpeg)
}

/// Locates ffprobe using the process environment.
pub fn find_ffprobe() -> Result<PathBuf, ToolNotFound> {
    find_tool(Tool::Ffprobe)
}

/// Locates `tool` using the process environment.
pub fn find_tool(tool: Tool) -> Result<PathBuf, ToolNotFound> {
    let override_path = std::env::var_os(tool.env_var()).map(PathBuf::from);
    let search_path = std::env::var_os("PATH");
    let repo_root = find_repo_root();
    pick_tool(
        tool,
        override_path.as_deref(),
        search_path.as_deref(),
        repo_root.as_deref(),
    )
}

/// Pure resolution logic, separated from the environment for testing.
///
/// `override_path` is the value of the tool's environment variable,
/// `search_path` the `PATH` variable and `repo_root` the root of a source
/// checkout.
pub fn pick_tool(
    tool: Tool,
    override_path: Option<&Path>,
    search_path: Option<&OsStr>,
    repo_root: Option<&Path>,
) -> Result<PathBuf, ToolNotFound> {
    let mut tried = Vec::new();

    if let Some(path) = override_path {
        if path.is_file() {
            return Ok(path.to_path_buf());
        }
        tried.push(format!("{}={}", tool.env_var(), path.display()));
        return Err(ToolNotFound { tool, tried });
    }

    if let Some(search_path) = search_path {
        for directory in std::env::split_paths(search_path) {
            let candidate = directory.join(tool.exe_name());
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
        tried.push(format!("PATH ({})", search_path.to_string_lossy()));
    }

    if let Some(root) = repo_root {
        let candidate = root.join(tool.bundled_relative());
        if candidate.is_file() {
            return Ok(candidate);
        }
        tried.push(candidate.display().to_string());
    }

    Err(ToolNotFound { tool, tried })
}

/// Walks up from the working directory and the executable looking for the
/// Rust workspace of a source checkout.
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
            if ancestor.join("rust").join("Cargo.toml").is_file() {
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
        assert_eq!(
            pick_tool(Tool::Ffmpeg, Some(&fake), None, None).unwrap(),
            fake
        );
    }

    #[test]
    fn missing_override_is_an_error() {
        let directory = TempDir::new("bad-override");
        let missing = directory.path().join("nope.exe");
        let error = pick_tool(Tool::Ffmpeg, Some(&missing), None, None).unwrap_err();
        assert!(error.to_string().contains(FFMPEG_ENV));
        assert!(error.tried()[0].contains("nope.exe"));
    }

    #[test]
    fn path_is_searched() {
        let directory = TempDir::new("path");
        let fake = directory.touch(Tool::Ffmpeg.exe_name());
        let search = std::env::join_paths([directory.path()]).unwrap();
        assert_eq!(
            pick_tool(Tool::Ffmpeg, None, Some(&search), None).unwrap(),
            fake
        );
    }

    #[test]
    fn bundled_binary_is_the_last_resort() {
        let directory = TempDir::new("bundled");
        let fake = directory.touch(BUNDLED_FFMPEG);
        assert_eq!(
            pick_tool(Tool::Ffmpeg, None, None, Some(directory.path())).unwrap(),
            fake
        );
    }

    #[test]
    fn ffprobe_is_resolved_independently() {
        let directory = TempDir::new("ffprobe");
        let fake = directory.touch(BUNDLED_FFPROBE);
        assert_eq!(
            pick_tool(Tool::Ffprobe, None, None, Some(directory.path())).unwrap(),
            fake
        );

        let missing = pick_tool(Tool::Ffprobe, None, None, Some(directory.path().join("nope").as_path()))
            .unwrap_err();
        assert!(missing.to_string().contains(FFPROBE_ENV));
    }

    #[test]
    fn reports_everything_it_tried() {
        let directory = TempDir::new("missing");
        let search = std::env::join_paths([directory.path()]).unwrap();
        let error =
            pick_tool(Tool::Ffmpeg, None, Some(&search), Some(directory.path())).unwrap_err();
        assert_eq!(error.tried().len(), 2);
        assert!(error.to_string().contains("Tried:"));
    }

    #[test]
    fn finds_the_bundled_tools_from_the_source_checkout() {
        let root = find_repo_root().expect("tests run inside the source checkout");
        assert!(
            root.join(BUNDLED_FFMPEG).is_file(),
            "{}",
            root.join(BUNDLED_FFMPEG).display()
        );
        assert!(
            root.join(BUNDLED_FFPROBE).is_file(),
            "{}",
            root.join(BUNDLED_FFPROBE).display()
        );
    }
}

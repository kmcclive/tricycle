//! Classification and expansion of the typed source path.
//!
//! The UI accepts a single text field, so this module decides what it points
//! at (single file, folder, glob pattern or DVD/Blu-ray structure), expands it
//! with the matching `tricycle-core` API and plans the jobs a multi-file disc
//! title produces.

use std::{
    fmt,
    path::{Path, PathBuf},
    time::Duration,
};

use tricycle_core::{
    disc::DiscTitle,
    source::{DiscKind, MEDIA_EXTENSIONS, SourceError, SourceSpec},
};

// ---------------------------------------------------------------------------
// Classification
// ---------------------------------------------------------------------------

/// What the typed path points at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceInput {
    /// A single media file.
    File(PathBuf),
    /// A directory that is not a disc structure.
    Folder(PathBuf),
    /// A glob pattern, rooted at its longest literal prefix.
    Pattern { root: PathBuf, pattern: String },
    /// A DVD (`VIDEO_TS`) or Blu-ray (`BDMV`) structure.
    Disc { root: PathBuf, kind: DiscKind },
}

impl SourceInput {
    /// The core spec used to expand file/folder/pattern inputs.
    pub fn spec(&self) -> Option<SourceSpec> {
        match self {
            Self::File(path) => Some(SourceSpec::file(path)),
            Self::Folder(path) => Some(SourceSpec::folder(path)),
            Self::Pattern { root, pattern } => {
                Some(SourceSpec::pattern(root.clone(), pattern.clone()))
            }
            Self::Disc { .. } => None,
        }
    }
}

/// Why a typed path could not be classified.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceInputError {
    /// The field is blank.
    Empty,
    /// Nothing exists at the path and it has no glob wildcards.
    NotFound(PathBuf),
}

impl fmt::Display for SourceInputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("enter a source path"),
            Self::NotFound(path) => write!(f, "path does not exist: {}", path.display()),
        }
    }
}

impl std::error::Error for SourceInputError {}

/// Whether the path contains glob wildcards.
pub fn has_glob(path: &Path) -> bool {
    path.as_os_str()
        .to_string_lossy()
        .contains(['*', '?', '['])
}

/// Classifies a typed path.
///
/// Order matters: glob wildcards win (the path may not exist yet), then disc
/// structures, then ordinary folders, then files.
pub fn classify_source(path: &Path) -> Result<SourceInput, SourceInputError> {
    if path.as_os_str().is_empty() {
        return Err(SourceInputError::Empty);
    }

    if has_glob(path) {
        let (root, pattern) = split_pattern(path);
        return Ok(SourceInput::Pattern { root, pattern });
    }

    if path.is_dir() {
        return Ok(match DiscKind::detect(path) {
            Some(kind) => SourceInput::Disc {
                root: path.to_path_buf(),
                kind,
            },
            None => SourceInput::Folder(path.to_path_buf()),
        });
    }

    if path.is_file() {
        return Ok(SourceInput::File(path.to_path_buf()));
    }

    Err(SourceInputError::NotFound(path.to_path_buf()))
}

/// Splits a glob path into its longest literal prefix and the remaining
/// pattern (joined with `/`, as `globset` expects).
fn split_pattern(path: &Path) -> (PathBuf, String) {
    let mut root = PathBuf::new();
    let mut suffix: Vec<String> = Vec::new();
    let mut glob_started = false;

    for component in path.components() {
        let text = component.as_os_str().to_string_lossy().into_owned();
        if !glob_started && !text.contains(['*', '?', '[']) {
            root.push(component.as_os_str());
        } else {
            glob_started = true;
            suffix.push(text);
        }
    }

    if root.as_os_str().is_empty() {
        root = PathBuf::from(".");
    }
    (root, suffix.join("/"))
}

/// Expands a non-disc source into the media files it contains.
///
/// Disc inputs return an empty list; use [`tricycle_core::disc::enumerate_titles`]
/// for those.
pub fn expand_source(input: &SourceInput) -> Result<Vec<PathBuf>, SourceError> {
    match input.spec() {
        Some(spec) => spec.expand(MEDIA_EXTENSIONS),
        None => Ok(Vec::new()),
    }
}

// ---------------------------------------------------------------------------
// Selection state
// ---------------------------------------------------------------------------

/// The expanded list shown in the source panel.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum SourceSelection {
    /// Nothing has been expanded yet.
    #[default]
    None,
    /// Media files from a file/folder/pattern source.
    Files {
        files: Vec<PathBuf>,
        selected: Option<usize>,
    },
    /// Titles enumerated from a DVD/Blu-ray structure.
    Disc {
        root: PathBuf,
        kind: DiscKind,
        titles: Vec<DiscTitle>,
        selected: Option<usize>,
    },
}

impl SourceSelection {
    /// Number of entries in the current list.
    pub fn len(&self) -> usize {
        match self {
            Self::None => 0,
            Self::Files { files, .. } => files.len(),
            Self::Disc { titles, .. } => titles.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Selects a file and returns it. Out-of-range indexes are ignored.
    pub fn select_file(&mut self, index: usize) -> Option<PathBuf> {
        match self {
            Self::Files { files, selected } => {
                let path = files.get(index)?.clone();
                *selected = Some(index);
                Some(path)
            }
            _ => None,
        }
    }

    /// Selects a disc title and returns a copy of it. Out-of-range indexes
    /// are ignored.
    pub fn select_title(&mut self, index: usize) -> Option<DiscTitle> {
        match self {
            Self::Disc { titles, selected, .. } => {
                let title = titles.get(index)?.clone();
                *selected = Some(index);
                Some(title)
            }
            _ => None,
        }
    }

    /// The selected disc title, if any.
    pub fn selected_title(&self) -> Option<&DiscTitle> {
        match self {
            Self::Disc {
                titles,
                selected: Some(index),
                ..
            } => titles.get(*index),
            _ => None,
        }
    }

    /// The selected file, if any.
    pub fn selected_file(&self) -> Option<&PathBuf> {
        match self {
            Self::Files {
                files,
                selected: Some(index),
            } => files.get(*index),
            _ => None,
        }
    }

    /// Forgets the current expansion (used when the typed path changes).
    pub fn clear(&mut self) {
        *self = Self::None;
    }
}

// ---------------------------------------------------------------------------
// Job planning
// ---------------------------------------------------------------------------

/// One job to create, before its media is probed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlannedJob {
    /// The first input file (also the one that is probed).
    pub source: PathBuf,
    /// Every input file of the job in playback order. More than one means the
    /// title spans several disc files and ffmpeg receives them concatenated.
    pub files: Vec<PathBuf>,
    pub destination: PathBuf,
    /// Disc title id, when the job comes from a disc title.
    pub title_id: Option<String>,
    /// Total duration of the title, when known.
    pub duration: Option<Duration>,
}

/// Destination for a regular (non-disc) source file.
pub fn plan_file_job(source: &Path) -> PlannedJob {
    PlannedJob {
        source: source.to_path_buf(),
        files: vec![source.to_path_buf()],
        destination: output_path(source),
        title_id: None,
        duration: None,
    }
}

/// Plans one job for a disc title.
///
/// All files of the title are kept in playback order; `TranscodeJob` feeds
/// them to ffmpeg through the `concat:` protocol so the title is transcoded as
/// one output instead of separate parts.
pub fn plan_title_jobs(disc_root: &Path, title: &DiscTitle) -> Vec<PlannedJob> {
    let Some(first) = title.files.first() else {
        return Vec::new();
    };
    let (output_dir, base_name) = disc_output_location(disc_root);
    let destination = output_dir.join(format!("{base_name}-title{}.mkv", title.id));

    vec![PlannedJob {
        source: first.clone(),
        files: title.files.clone(),
        destination,
        title_id: Some(title.id.clone()),
        duration: title.duration,
    }]
}

/// Where disc title outputs go: next to the disc folder, named after it.
fn disc_output_location(disc_root: &Path) -> (PathBuf, String) {
    let disc_dir = if disc_root
        .file_name()
        .is_some_and(|name| name.to_string_lossy().eq_ignore_ascii_case("VIDEO_TS") || name.to_string_lossy().eq_ignore_ascii_case("BDMV"))
    {
        disc_root.parent().unwrap_or(disc_root)
    } else {
        disc_root
    };
    let output_dir = disc_dir
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(disc_dir)
        .to_path_buf();
    let base_name = disc_dir
        .file_name()
        .and_then(|name| name.to_str())
        .map(sanitize_file_component)
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "disc".to_string());
    (output_dir, base_name)
}

/// Replaces characters that are invalid in Windows/POSIX file names.
fn sanitize_file_component(name: &str) -> String {
    name.chars()
        .map(|character| match character {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            other => other,
        })
        .collect::<String>()
        .trim()
        .to_string()
}

/// Output next to the source, e.g. `clip.mkv` -> `clip.tricycle.mkv`.
pub fn output_path(source: &Path) -> PathBuf {
    let stem = source
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("output");
    source.with_file_name(format!("{stem}.tricycle.mkv"))
}

#[cfg(test)]
mod tests {
    use std::{fs, time::Duration};

    use super::*;

    /// Minimal temporary directory helper (no dev-dependencies in this crate).
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "tricycle-gpui-source-{name}-{}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }

        fn touch(&self, relative: &str) -> PathBuf {
            let path = self.0.join(relative);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(&path, b"x").unwrap();
            path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn names(paths: &[PathBuf]) -> Vec<String> {
        paths
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect()
    }

    fn title(id: &str, files: Vec<PathBuf>) -> DiscTitle {
        DiscTitle {
            id: id.into(),
            name: format!("Title {id}"),
            files,
            duration: Some(Duration::from_secs(60)),
            chapters: Vec::new(),
        }
    }

    // -- classification ---------------------------------------------------

    #[test]
    fn classifies_files() {
        let dir = TempDir::new("file");
        let file = dir.touch("movie.mp4");
        assert_eq!(
            classify_source(&file).unwrap(),
            SourceInput::File(file.clone())
        );
    }

    #[test]
    fn classifies_folders() {
        let dir = TempDir::new("folder");
        assert_eq!(
            classify_source(dir.path()).unwrap(),
            SourceInput::Folder(dir.path().to_path_buf())
        );
    }

    #[test]
    fn classifies_patterns_before_existence() {
        let input = classify_source(Path::new("media/*.mkv")).unwrap();
        assert_eq!(
            input,
            SourceInput::Pattern {
                root: PathBuf::from("media"),
                pattern: "*.mkv".into()
            }
        );
        // A wildcard inside a directory component keeps the literal prefix.
        let input = classify_source(Path::new("media/sub/**/*.mp4")).unwrap();
        assert_eq!(
            input,
            SourceInput::Pattern {
                root: PathBuf::from("media/sub"),
                pattern: "**/*.mp4".into()
            }
        );
    }

    #[test]
    fn classifies_discs() {
        let dvd = TempDir::new("dvd");
        fs::create_dir_all(dvd.path().join("VIDEO_TS")).unwrap();
        assert_eq!(
            classify_source(dvd.path()).unwrap(),
            SourceInput::Disc {
                root: dvd.path().to_path_buf(),
                kind: DiscKind::Dvd
            }
        );

        let bluray = TempDir::new("bluray");
        fs::create_dir_all(bluray.path().join("BDMV")).unwrap();
        assert_eq!(
            classify_source(bluray.path()).unwrap(),
            SourceInput::Disc {
                root: bluray.path().to_path_buf(),
                kind: DiscKind::BluRay
            }
        );
    }

    #[test]
    fn rejects_empty_and_missing_paths() {
        assert_eq!(classify_source(Path::new("")), Err(SourceInputError::Empty));
        let missing = Path::new("definitely-not-here-12345");
        assert_eq!(
            classify_source(missing),
            Err(SourceInputError::NotFound(missing.to_path_buf()))
        );
        assert!(classify_source(missing).unwrap_err().to_string().contains("does not exist"));
    }

    // -- expansion --------------------------------------------------------

    #[test]
    fn expands_folders_sorted_and_filtered() {
        let dir = TempDir::new("expand");
        dir.touch("b.mkv");
        dir.touch("a.mp4");
        dir.touch("notes.txt");
        dir.touch("sub/c.mov");

        let files = expand_source(&SourceInput::Folder(dir.path().to_path_buf())).unwrap();
        assert_eq!(names(&files), vec!["a.mp4", "b.mkv", "c.mov"]);
    }

    #[test]
    fn expands_patterns_and_keeps_order() {
        let dir = TempDir::new("pattern");
        dir.touch("ep1.mkv");
        dir.touch("ep2.mkv");
        dir.touch("ep2.mp4");

        let input = SourceInput::Pattern {
            root: dir.path().to_path_buf(),
            pattern: "*.mkv".into(),
        };
        let files = expand_source(&input).unwrap();
        assert_eq!(names(&files), vec!["ep1.mkv", "ep2.mkv"]);
    }

    #[test]
    fn unsupported_files_expand_to_nothing() {
        let dir = TempDir::new("unsupported");
        let file = dir.touch("notes.txt");
        let files = expand_source(&SourceInput::File(file)).unwrap();
        assert!(files.is_empty());
    }

    #[test]
    fn disc_inputs_are_not_expanded_as_files() {
        let input = SourceInput::Disc {
            root: PathBuf::from("disc"),
            kind: DiscKind::Dvd,
        };
        assert!(expand_source(&input).unwrap().is_empty());
    }

    // -- selection --------------------------------------------------------

    #[test]
    fn selection_tracks_and_resets() {
        let mut selection = SourceSelection::Files {
            files: vec![PathBuf::from("a.mkv"), PathBuf::from("b.mkv")],
            selected: None,
        };
        assert_eq!(selection.select_file(1), Some(PathBuf::from("b.mkv")));
        assert_eq!(selection.selected_file(), Some(&PathBuf::from("b.mkv")));
        assert_eq!(selection.select_file(9), None);
        assert_eq!(selection.selected_file(), Some(&PathBuf::from("b.mkv")));
        selection.clear();
        assert_eq!(selection, SourceSelection::None);
        assert_eq!(selection.selected_file(), None);
    }

    #[test]
    fn title_selection_tracks_and_resets() {
        let selected_title = title("01", vec![PathBuf::from("VTS_01_1.VOB")]);
        let mut selection = SourceSelection::Disc {
            root: PathBuf::from("disc"),
            kind: DiscKind::Dvd,
            titles: vec![selected_title.clone()],
            selected: None,
        };
        assert_eq!(selection.select_title(0), Some(selected_title.clone()));
        assert_eq!(selection.selected_title(), Some(&selected_title));
        assert_eq!(selection.select_title(1), None);
        selection.clear();
        assert_eq!(selection.selected_title(), None);
    }

    // -- job planning -----------------------------------------------------

    #[test]
    fn multi_file_title_is_one_concatenated_job() {
        let title = title(
            "01",
            vec![
                PathBuf::from("disc/VTS_01_1.VOB"),
                PathBuf::from("disc/VTS_01_2.VOB"),
                PathBuf::from("disc/VTS_01_3.VOB"),
            ],
        );
        let plan = plan_title_jobs(Path::new("movies/movie"), &title);

        assert_eq!(plan.len(), 1);
        assert_eq!(plan[0].source, PathBuf::from("disc/VTS_01_1.VOB"));
        assert_eq!(
            names(&plan[0].files),
            vec!["VTS_01_1.VOB", "VTS_01_2.VOB", "VTS_01_3.VOB"]
        );
        assert_eq!(
            names(&[plan[0].destination.clone()]),
            vec!["movie-title01.mkv"]
        );
        assert_eq!(plan[0].title_id.as_deref(), Some("01"));
    }

    #[test]
    fn title_duration_is_carried_into_the_job() {
        let mut title = title("02", vec![PathBuf::from("disc/VTS_02_1.VOB")]);
        title.duration = Some(Duration::from_secs(125));
        let plan = plan_title_jobs(Path::new("movies/movie"), &title);
        assert_eq!(plan[0].duration, Some(Duration::from_secs(125)));
    }

    #[test]
    fn single_file_title_is_one_job() {
        let title = title("07", vec![PathBuf::from("disc/VTS_07_1.VOB")]);
        let plan = plan_title_jobs(Path::new("movies/movie"), &title);
        assert_eq!(plan.len(), 1);
        assert_eq!(names(&[plan[0].destination.clone()]), vec!["movie-title07.mkv"]);
        assert_eq!(plan[0].files, vec![PathBuf::from("disc/VTS_07_1.VOB")]);
    }

    #[test]
    fn disc_output_goes_next_to_the_disc_folder() {
        let title = title("01", vec![PathBuf::from("x.m2ts")]);
        let from_structure = plan_title_jobs(Path::new("movies/movie/BDMV"), &title);
        let from_root = plan_title_jobs(Path::new("movies/movie"), &title);
        assert_eq!(from_structure[0].destination, from_root[0].destination);
        assert_eq!(from_root[0].destination, PathBuf::from("movies/movie-title01.mkv"));
    }

    #[test]
    fn disc_names_are_sanitized() {
        let title = title("01", vec![PathBuf::from("x.vob")]);
        let plan = plan_title_jobs(Path::new("movies/my:movie?"), &title);
        assert_eq!(
            plan[0].destination,
            PathBuf::from("movies/my_movie_-title01.mkv")
        );
    }

    #[test]
    fn file_jobs_keep_the_existing_output_name() {
        let job = plan_file_job(Path::new("clips/a.mp4"));
        assert_eq!(job.destination, PathBuf::from("clips/a.tricycle.mkv"));
        assert_eq!(job.title_id, None);
    }

    #[test]
    fn empty_title_plans_no_jobs() {
        let title = title("09", Vec::new());
        assert!(plan_title_jobs(Path::new("movies/movie"), &title).is_empty());
    }
}

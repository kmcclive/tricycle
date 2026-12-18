//! Expanding a file, folder or glob pattern into a deterministic list of
//! input files.

use std::fs;
use std::path::{Path, PathBuf};

use globset::GlobBuilder;
use thiserror::Error;

/// Common video file extensions, in the order the CLI prefers them.
pub const MEDIA_EXTENSIONS: &[&str] = &[
    "mkv", "mp4", "m4v", "mov", "avi", "webm", "ts", "m2ts", "vob", "wmv", "flv", "mpg", "mpeg",
];

/// A physical disc structure found inside a folder (upstream issues #102 and
/// #103).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DiscKind {
    /// A DVD with a `VIDEO_TS` directory.
    Dvd,
    /// A Blu-ray with a `BDMV` directory.
    BluRay,
}

impl DiscKind {
    /// The media extension this disc kind stores its titles in.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Dvd => "vob",
            Self::BluRay => "m2ts",
        }
    }

    /// A short human readable label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Dvd => "DVD",
            Self::BluRay => "Blu-ray",
        }
    }

    /// Detects a disc structure at `root`.
    ///
    /// `root` may be the disc root (containing `VIDEO_TS`/`BDMV`) or the
    /// `VIDEO_TS`/`BDMV` directory itself.
    pub fn detect(root: &Path) -> Option<Self> {
        let is_named = |name: &str| {
            root.file_name()
                .is_some_and(|file_name| file_name.to_string_lossy().eq_ignore_ascii_case(name))
        };

        if root.join("VIDEO_TS").is_dir() || is_named("VIDEO_TS") {
            Some(Self::Dvd)
        } else if root.join("BDMV").is_dir() || is_named("BDMV") {
            Some(Self::BluRay)
        } else {
            None
        }
    }
}

/// Errors produced while expanding a source.
#[derive(Debug, Error)]
pub enum SourceError {
    /// The file, folder or pattern root does not exist.
    #[error("source path does not exist: {0}")]
    NotFound(PathBuf),
    /// A folder source pointed at something that is not a directory.
    #[error("source path is not a directory: {0}")]
    NotADirectory(PathBuf),
    /// The glob pattern could not be compiled.
    #[error("invalid glob pattern `{pattern}`: {message}")]
    InvalidPattern { pattern: String, message: String },
    /// A folder that is neither a DVD nor a Blu-ray structure was used where
    /// a disc was expected.
    #[error("not a DVD or Blu-ray disc: {0}")]
    NotADisc(PathBuf),
    /// Unreadable disc metadata.
    #[error("could not parse disc metadata in {path}: {reason}")]
    Disc { path: PathBuf, reason: String },
    /// A filesystem operation failed.
    #[error("could not read {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

/// Where transcoding input comes from.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SourceSpec {
    /// A single file (or a directory, which is expanded recursively).
    File(PathBuf),
    /// Every media file under a directory, recursively.
    Folder(PathBuf),
    /// Files under `root` matching a glob (e.g. `**/*.mkv`).
    Pattern { root: PathBuf, pattern: String },
}

impl SourceSpec {
    pub fn file(path: impl Into<PathBuf>) -> Self {
        Self::File(path.into())
    }

    pub fn folder(path: impl Into<PathBuf>) -> Self {
        Self::Folder(path.into())
    }

    pub fn pattern(root: impl Into<PathBuf>, pattern: impl Into<String>) -> Self {
        Self::Pattern {
            root: root.into(),
            pattern: pattern.into(),
        }
    }

    /// Classifies a command-line path.
    ///
    /// Existing directories become [`SourceSpec::Folder`], paths containing
    /// glob metacharacters become [`SourceSpec::Pattern`] (rooted at the
    /// longest literal prefix), everything else is a file.
    pub fn from_path(path: &Path) -> Self {
        if path.is_dir() {
            return Self::Folder(path.to_path_buf());
        }

        let has_glob = has_glob_component(path);

        if has_glob {
            return Self::Pattern {
                root: literal_prefix(path),
                pattern: pattern_suffix(path),
            };
        }

        Self::File(path.to_path_buf())
    }

    /// Expands this source into files.
    ///
    /// Only files whose extension is listed in `extensions` are returned
    /// (case-insensitive, a leading dot is accepted). Pass an empty slice to
    /// accept every file. Results are sorted and deduplicated so callers get a
    /// stable order. Disc folders (`VIDEO_TS`/`BDMV`) contribute their title
    /// files; see [`Self::expand_disc`] for disc-native ordering.
    pub fn expand(&self, extensions: &[&str]) -> Result<Vec<PathBuf>, SourceError> {
        let filter = ExtensionFilter::new(extensions);

        let mut files = match self {
            Self::File(path) => {
                if path.is_dir() {
                    let mut files = Vec::new();
                    scan_directory(path, &mut files)?;
                    files
                } else if path.exists() {
                    vec![path.clone()]
                } else {
                    return Err(SourceError::NotFound(path.clone()));
                }
            }
            Self::Folder(root) => {
                if !root.exists() {
                    return Err(SourceError::NotFound(root.clone()));
                }
                if !root.is_dir() {
                    return Err(SourceError::NotADirectory(root.clone()));
                }
                let mut files = Vec::new();
                scan_directory(root, &mut files)?;
                files
            }
            Self::Pattern { root, pattern } => {
                if !root.exists() {
                    return Err(SourceError::NotFound(root.clone()));
                }
                if !root.is_dir() {
                    return Err(SourceError::NotADirectory(root.clone()));
                }

                let glob = GlobBuilder::new(pattern)
                    .literal_separator(true)
                    // Media files are commonly named .MKV/.Mp4; matching is
                    // case-insensitive on every platform for predictable
                    // results.
                    .case_insensitive(true)
                    .build()
                    .map_err(|error| SourceError::InvalidPattern {
                        pattern: pattern.clone(),
                        message: error.kind().to_string(),
                    })?;
                let matcher = glob.compile_matcher();

                let mut all = Vec::new();
                walk_files(root, &mut all)?;

                all.into_iter()
                    .filter(|path| {
                        let relative = path.strip_prefix(root).unwrap_or(path);
                        let normalized = relative.to_string_lossy().replace('\\', "/");
                        matcher.is_match(normalized)
                    })
                    .collect()
            }
        };

        files.retain(|path| filter.matches(path));
        files.sort();
        files.dedup();
        Ok(files)
    }

    /// Expands a disc folder (DVD `VIDEO_TS` or Blu-ray `BDMV`) into its
    /// title files (upstream issues #102 and #103).
    ///
    /// Returns `None` when this source is not a disc folder. DVD titles are in
    /// filename order; Blu-ray streams are ordered largest first (the main
    /// feature usually is the largest stream), with the path as a tie
    /// breaker.
    pub fn expand_disc(&self) -> Result<Option<(DiscKind, Vec<PathBuf>)>, SourceError> {
        let root = match self {
            Self::File(path) | Self::Folder(path) => path,
            Self::Pattern { .. } => return Ok(None),
        };

        if !root.is_dir() {
            return Ok(None);
        }

        match DiscKind::detect(root) {
            Some(kind) => Ok(Some((kind, disc_files(root, kind)?))),
            None => Ok(None),
        }
    }
}

struct ExtensionFilter {
    extensions: Vec<String>,
}

impl ExtensionFilter {
    fn new(extensions: &[&str]) -> Self {
        Self {
            extensions: extensions
                .iter()
                .map(|extension| {
                    extension
                        .trim()
                        .trim_start_matches('.')
                        .to_ascii_lowercase()
                })
                .filter(|extension| !extension.is_empty())
                .collect(),
        }
    }

    fn matches(&self, path: &Path) -> bool {
        if self.extensions.is_empty() {
            return true;
        }
        path.extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| {
                self.extensions
                    .iter()
                    .any(|allowed| allowed.eq_ignore_ascii_case(extension))
            })
    }
}

fn walk_files(directory: &Path, output: &mut Vec<PathBuf>) -> Result<(), SourceError> {
    let entries = fs::read_dir(directory).map_err(|source| SourceError::Io {
        path: directory.to_path_buf(),
        source,
    })?;

    for entry in entries {
        let entry = entry.map_err(|source| SourceError::Io {
            path: directory.to_path_buf(),
            source,
        })?;
        let path = entry.path();
        let file_type = entry.file_type().map_err(|source| SourceError::Io {
            path: path.clone(),
            source,
        })?;

        if file_type.is_dir() {
            walk_files(&path, output)?;
        } else if file_type.is_file() {
            output.push(path);
        }
        // Symlinks are skipped so a link cycle cannot hang the scan.
    }

    Ok(())
}

/// Scans a directory, using disc-aware ordering when it contains a
/// `VIDEO_TS` or `BDMV` structure.
fn scan_directory(root: &Path, output: &mut Vec<PathBuf>) -> Result<(), SourceError> {
    if let Some(kind) = DiscKind::detect(root) {
        output.extend(disc_files(root, kind)?);
        return Ok(());
    }

    walk_files(root, output)
}

/// Collects the title files of a DVD or Blu-ray folder.
fn disc_files(root: &Path, kind: DiscKind) -> Result<Vec<PathBuf>, SourceError> {
    let directory = match kind {
        DiscKind::Dvd => {
            if is_named(root, "VIDEO_TS") {
                root.to_path_buf()
            } else {
                root.join("VIDEO_TS")
            }
        }
        DiscKind::BluRay => {
            let bdmv = if is_named(root, "BDMV") {
                root.to_path_buf()
            } else {
                root.join("BDMV")
            };
            bdmv.join("STREAM")
        }
    };

    if !directory.is_dir() {
        return Ok(Vec::new());
    }

    let extension = kind.extension();
    let mut files: Vec<(u64, PathBuf)> = Vec::new();

    let entries = fs::read_dir(&directory).map_err(|source| SourceError::Io {
        path: directory.clone(),
        source,
    })?;

    for entry in entries {
        let entry = entry.map_err(|source| SourceError::Io {
            path: directory.clone(),
            source,
        })?;
        let path = entry.path();
        let file_type = entry.file_type().map_err(|source| SourceError::Io {
            path: path.clone(),
            source,
        })?;

        if !file_type.is_file() {
            continue;
        }

        let matches = path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|candidate| candidate.eq_ignore_ascii_case(extension));

        if !matches {
            continue;
        }

        let size = entry.metadata().map(|metadata| metadata.len()).unwrap_or(0);
        files.push((size, path));
    }

    match kind {
        // DVD titles play in filename order (VTS_01_1, VTS_01_2, ...).
        DiscKind::Dvd => files.sort_by(|a, b| a.1.cmp(&b.1)),
        // Blu-ray has no meaningful filename order; the largest stream is
        // usually the main feature.
        DiscKind::BluRay => files.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1))),
    }

    Ok(files.into_iter().map(|(_, path)| path).collect())
}

fn is_named(path: &Path, name: &str) -> bool {
    path.file_name()
        .is_some_and(|file_name| file_name.to_string_lossy().eq_ignore_ascii_case(name))
}

fn has_glob_component(path: &Path) -> bool {
    path.components().any(|component| {
        component
            .as_os_str()
            .to_string_lossy()
            .contains(['*', '?', '['])
    })
}

/// The longest literal directory prefix of a glob path.
fn literal_prefix(path: &Path) -> PathBuf {
    let mut root = PathBuf::new();

    for component in path.components() {
        if component
            .as_os_str()
            .to_string_lossy()
            .contains(['*', '?', '['])
        {
            break;
        }
        root.push(component.as_os_str());
    }

    if root.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        root
    }
}

/// Everything after the literal prefix, joined with `/` so it can be handed
/// to [`globset`].
fn pattern_suffix(path: &Path) -> String {
    let components: Vec<String> = path
        .components()
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .collect();

    let first_glob = components
        .iter()
        .position(|component| component.contains(['*', '?', '[']))
        .unwrap_or(0);

    components[first_glob..].join("/")
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use tempfile::TempDir;

    use super::*;

    fn fixture() -> TempDir {
        let root = TempDir::new().unwrap();
        let base = root.path();

        fs::write(base.join("alpha.mp4"), b"a").unwrap();
        fs::write(base.join("beta.MKV"), b"b").unwrap();
        fs::write(base.join("notes.txt"), b"c").unwrap();

        let nested = base.join("season1").join("episode");
        fs::create_dir_all(&nested).unwrap();
        fs::write(nested.join("gamma.mkv"), b"d").unwrap();
        fs::write(base.join("season1").join("delta.mov"), b"e").unwrap();

        root
    }

    fn sorted(mut paths: Vec<PathBuf>) -> Vec<PathBuf> {
        paths.sort();
        paths
    }

    #[test]
    fn expands_single_file() {
        let root = fixture();
        let file = root.path().join("alpha.mp4");

        let expanded = SourceSpec::file(&file).expand(&["mp4", "mkv"]).unwrap();
        assert_eq!(expanded, vec![file]);
    }

    #[test]
    fn filters_single_file_by_extension() {
        let root = fixture();
        let file = root.path().join("notes.txt");
        assert!(SourceSpec::file(&file).expand(&["mp4"]).unwrap().is_empty());
        assert_eq!(SourceSpec::file(&file).expand(&[]).unwrap(), vec![file]);
    }

    #[test]
    fn missing_file_is_an_error() {
        let root = fixture();
        let missing = root.path().join("nope.mkv");
        assert!(matches!(
            SourceSpec::file(&missing).expand(&["mkv"]),
            Err(SourceError::NotFound(_))
        ));
    }

    #[test]
    fn expands_folder_recursively_and_sorted() {
        let root = fixture();
        let expanded = SourceSpec::folder(root.path())
            .expand(&["mp4", "mkv", "mov"])
            .unwrap();

        let expected = sorted(vec![
            root.path().join("alpha.mp4"),
            root.path().join("beta.MKV"),
            root.path().join("season1").join("delta.mov"),
            root.path()
                .join("season1")
                .join("episode")
                .join("gamma.mkv"),
        ]);

        assert_eq!(expanded, expected);
        assert!(!expanded.iter().any(|path| path.ends_with("notes.txt")));
    }

    #[test]
    fn folder_with_empty_extension_list_returns_everything() {
        let root = fixture();
        let expanded = SourceSpec::folder(root.path()).expand(&[]).unwrap();
        assert_eq!(expanded.len(), 5);
    }

    #[test]
    fn folder_source_on_a_file_is_an_error() {
        let root = fixture();
        let file = root.path().join("alpha.mp4");
        assert!(matches!(
            SourceSpec::folder(&file).expand(&["mp4"]),
            Err(SourceError::NotADirectory(_))
        ));
    }

    #[test]
    fn file_source_on_a_directory_scans_it() {
        let root = fixture();
        let expanded = SourceSpec::file(root.path()).expand(&["mkv"]).unwrap();
        assert_eq!(
            expanded,
            sorted(vec![
                root.path().join("beta.MKV"),
                root.path()
                    .join("season1")
                    .join("episode")
                    .join("gamma.mkv"),
            ])
        );
    }

    #[test]
    fn expands_glob_pattern() {
        let root = fixture();
        let expanded = SourceSpec::pattern(root.path(), "**/*.mkv")
            .expand(&["mkv"])
            .unwrap();

        assert_eq!(
            expanded,
            sorted(vec![
                root.path().join("beta.MKV"),
                root.path()
                    .join("season1")
                    .join("episode")
                    .join("gamma.mkv"),
            ])
        );
    }

    #[test]
    fn glob_with_literal_separator_does_not_cross_directories() {
        let root = fixture();
        let expanded = SourceSpec::pattern(root.path(), "*.mkv")
            .expand(&["mkv"])
            .unwrap();
        assert_eq!(expanded, vec![root.path().join("beta.MKV")]);
    }

    #[test]
    fn glob_pattern_is_also_extension_filtered() {
        let root = fixture();
        let expanded = SourceSpec::pattern(root.path(), "**/*")
            .expand(&["mov"])
            .unwrap();
        assert_eq!(
            expanded,
            vec![root.path().join("season1").join("delta.mov")]
        );
    }

    #[test]
    fn invalid_glob_is_an_error() {
        let root = fixture();
        assert!(matches!(
            SourceSpec::pattern(root.path(), "[").expand(&[]),
            Err(SourceError::InvalidPattern { .. })
        ));
    }

    #[test]
    fn from_path_classifies_inputs() {
        let root = fixture();
        assert_eq!(
            SourceSpec::from_path(root.path()),
            SourceSpec::Folder(root.path().to_path_buf())
        );
        assert_eq!(
            SourceSpec::from_path(&root.path().join("alpha.mp4")),
            SourceSpec::File(root.path().join("alpha.mp4"))
        );

        let glob = root.path().join("**").join("*.mkv");
        match SourceSpec::from_path(&glob) {
            SourceSpec::Pattern {
                root: pattern_root,
                pattern,
            } => {
                assert_eq!(pattern_root, root.path());
                assert_eq!(pattern, "**/*.mkv");
            }
            other => panic!("expected a pattern, got {other:?}"),
        }
    }

    #[test]
    fn duplicate_matches_are_deduplicated() {
        let root = fixture();
        // Both the file source and a pattern produce the same path; a single
        // expansion must not return it twice.
        let expanded = SourceSpec::folder(root.path()).expand(&["mkv"]).unwrap();
        let unique: BTreeSet<_> = expanded.iter().collect();
        assert_eq!(unique.len(), expanded.len());
    }

    fn dvd_fixture() -> TempDir {
        let root = TempDir::new().unwrap();
        let video_ts = root.path().join("VIDEO_TS");
        fs::create_dir_all(&video_ts).unwrap();
        fs::write(video_ts.join("VIDEO_TS.VOB"), b"menu").unwrap();
        fs::write(video_ts.join("VTS_01_0.VOB"), b"menu").unwrap();
        fs::write(video_ts.join("VTS_01_1.VOB"), b"title part 1").unwrap();
        fs::write(video_ts.join("VTS_01_2.VOB"), b"title part 2").unwrap();
        fs::write(video_ts.join("notes.txt"), b"not a title").unwrap();
        root
    }

    fn file_names(paths: &[PathBuf]) -> Vec<String> {
        paths
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn detects_and_expands_dvd_sources() {
        let root = dvd_fixture();

        assert_eq!(DiscKind::detect(root.path()), Some(DiscKind::Dvd));
        assert_eq!(DiscKind::Dvd.label(), "DVD");
        assert_eq!(DiscKind::Dvd.extension(), "vob");

        let (kind, files) = SourceSpec::folder(root.path())
            .expand_disc()
            .unwrap()
            .unwrap();
        assert_eq!(kind, DiscKind::Dvd);
        assert_eq!(
            file_names(&files),
            vec![
                "VIDEO_TS.VOB",
                "VTS_01_0.VOB",
                "VTS_01_1.VOB",
                "VTS_01_2.VOB"
            ]
        );

        // expand() uses the same disc-aware scan, filtered by extension.
        let expanded = SourceSpec::folder(root.path()).expand(&["vob"]).unwrap();
        assert_eq!(expanded, sorted(files));
    }

    #[test]
    fn detects_disc_when_pointed_at_the_structure_directory() {
        let root = dvd_fixture();
        let video_ts = root.path().join("VIDEO_TS");

        assert_eq!(DiscKind::detect(&video_ts), Some(DiscKind::Dvd));

        let (kind, files) = SourceSpec::folder(&video_ts)
            .expand_disc()
            .unwrap()
            .unwrap();
        assert_eq!(kind, DiscKind::Dvd);
        assert_eq!(files.len(), 4);
    }

    #[test]
    fn orders_bluray_streams_largest_first() {
        let root = TempDir::new().unwrap();
        let stream = root.path().join("BDMV").join("STREAM");
        fs::create_dir_all(&stream).unwrap();
        fs::write(stream.join("00000.m2ts"), vec![0u8; 100]).unwrap();
        fs::write(stream.join("00001.m2ts"), vec![0u8; 10]).unwrap();
        fs::write(stream.join("00002.m2ts"), vec![0u8; 60]).unwrap();
        fs::write(stream.join("00003.clpi"), b"metadata").unwrap();

        assert_eq!(DiscKind::detect(root.path()), Some(DiscKind::BluRay));

        let (kind, files) = SourceSpec::folder(root.path())
            .expand_disc()
            .unwrap()
            .unwrap();
        assert_eq!(kind, DiscKind::BluRay);
        assert_eq!(
            file_names(&files),
            vec!["00000.m2ts", "00002.m2ts", "00001.m2ts"]
        );
    }

    #[test]
    fn non_disc_folders_have_no_disc_expansion() {
        let root = fixture();
        assert_eq!(DiscKind::detect(root.path()), None);
        assert!(
            SourceSpec::folder(root.path())
                .expand_disc()
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn patterns_are_not_disc_expanded() {
        let root = dvd_fixture();
        assert!(
            SourceSpec::pattern(root.path(), "**/*.vob")
                .expand_disc()
                .unwrap()
                .is_none()
        );
    }
}

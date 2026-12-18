//! `tricycle` command line interface.
//!
//! Thin shell around `tricycle-core`: probe media, print an ffmpeg plan,
//! execute it, or manage a persisted job queue.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use clap::{Args, Parser, Subcommand};

use tricycle_core::config::{
    AudioCodec, AudioConfig, AudioMixdown, AudioQuality, RateControl, SubtitleConfig, SubtitleMode,
    Trim, VideoCodec,
};
use tricycle_core::crop;
use tricycle_core::disc;
use tricycle_core::job::{Metadata, TranscodeJob, format_timestamp};
use tricycle_core::media::MediaInfo;
use tricycle_core::presets::{JobTemplate, builtin};
use tricycle_core::probe;
use tricycle_core::queue::JobQueue;
use tricycle_core::runner::{self, TranscodeProgress};
use tricycle_core::settings::AppSettings;
use tricycle_core::source::{self, SourceSpec};

#[derive(Debug, thiserror::Error)]
enum CliError {
    #[error(transparent)]
    Probe(#[from] probe::ProbeError),
    #[error(transparent)]
    Source(#[from] source::SourceError),
    #[error(transparent)]
    Settings(#[from] tricycle_core::settings::SettingsError),
    #[error(transparent)]
    Runner(#[from] runner::RunError),
    #[error(transparent)]
    Crop(#[from] crop::DetectError),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("no media files matched {0}")]
    NoSources(String),
    #[error("disc title not found: {0}")]
    TitleNotFound(String),
    #[error("template not found: {0}")]
    TemplateNotFound(String),
    #[error("invalid {what}: {value}")]
    InvalidValue { what: &'static str, value: String },
    #[error("could not access {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

impl From<std::io::Error> for CliError {
    fn from(source: std::io::Error) -> Self {
        Self::Io {
            path: PathBuf::new(),
            source,
        }
    }
}

#[derive(Parser, Debug)]
#[command(
    name = "tricycle",
    version,
    about = "Plan and run video transcodes with ffmpeg",
    long_about = None
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Inspect a media file with ffprobe.
    Probe {
        /// Media file to inspect.
        file: PathBuf,
        /// Print the full media information as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Print the ffmpeg arguments for a transcode without running anything.
    Plan(TranscodeArgs),
    /// Run ffmpeg for a transcode and propagate its exit status.
    Convert(ConvertArgs),
    /// Detect black bars with ffmpeg's cropdetect filter.
    Crop {
        /// Media file to analyse.
        input: PathBuf,
        /// ffmpeg executable.
        #[arg(long, default_value = "ffmpeg")]
        ffmpeg: PathBuf,
        /// Print the detected padding as JSON.
        #[arg(long)]
        json: bool,
    },
    /// List the titles and chapters of a DVD or Blu-ray folder.
    Titles {
        /// Disc root, or the VIDEO_TS/BDMV directory itself.
        disc_root: PathBuf,
        /// Print the titles as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Manage the persisted job queue.
    Queue(QueueArgs),
}

#[derive(Args, Debug, Clone)]
struct TranscodeArgs {
    /// Input file, folder or glob pattern.
    source: PathBuf,
    /// Disc title id to transcode as one concatenated input (see `titles`).
    #[arg(long)]
    title: Option<String>,
    /// Output file; the extension selects the container.
    #[arg(short, long)]
    output: PathBuf,
    /// Named template from settings or the built-in list.
    #[arg(long)]
    template: Option<String>,
    /// Video codec override.
    #[arg(long, value_parser = ["h264", "h265"])]
    codec: Option<String>,
    /// Constant quality (0-51, lower is better).
    #[arg(long)]
    quality: Option<u8>,
    /// Average bitrate limit in kbps.
    #[arg(long)]
    bitrate: Option<u32>,
    /// Start time (HH:MM:SS, MM:SS or seconds).
    #[arg(long)]
    start: Option<String>,
    /// End time (HH:MM:SS, MM:SS or seconds).
    #[arg(long)]
    end: Option<String>,
    /// Output metadata tag, repeatable.
    #[arg(long = "tag", value_name = "KEY=VALUE")]
    tags: Vec<String>,
    /// Copy the first audio track instead of re-encoding it.
    #[arg(long)]
    audio_copy: bool,
    /// Print the ffmpeg arguments as JSON.
    #[arg(long)]
    json: bool,
    /// Use a captured ffprobe JSON document instead of running ffprobe.
    #[arg(long, value_name = "FILE")]
    probe_json: Option<PathBuf>,
}

#[derive(Args, Debug)]
struct ConvertArgs {
    #[command(flatten)]
    transcode: TranscodeArgs,
    /// ffmpeg executable.
    #[arg(long, default_value = "ffmpeg")]
    ffmpeg: PathBuf,
    /// Print ffmpeg progress while converting.
    #[arg(long)]
    progress: bool,
}

#[derive(Args, Debug)]
struct QueueArgs {
    /// Queue file (JSON).
    #[arg(
        long,
        global = true,
        default_value = "tricycle-queue.json",
        value_name = "FILE"
    )]
    file: PathBuf,
    #[command(subcommand)]
    command: QueueCommand,
}

#[derive(Subcommand, Debug)]
enum QueueCommand {
    /// Add a job to the queue.
    Add(QueueAddArgs),
    /// Run every queued job.
    Run {
        /// ffmpeg executable.
        #[arg(long, default_value = "ffmpeg")]
        ffmpeg: PathBuf,
    },
    /// List queued jobs.
    List {
        /// Print the queue as JSON.
        #[arg(long)]
        json: bool,
    },
}

#[derive(Args, Debug)]
struct QueueAddArgs {
    /// Input file, folder or glob pattern.
    source: PathBuf,
    /// Output file.
    #[arg(short, long)]
    output: PathBuf,
    /// Video codec override.
    #[arg(long, value_parser = ["h264", "h265"])]
    codec: Option<String>,
    /// Constant quality (0-51, lower is better).
    #[arg(long)]
    quality: Option<u8>,
    /// Average bitrate limit in kbps.
    #[arg(long)]
    bitrate: Option<u32>,
    /// Use a captured ffprobe JSON document instead of running ffprobe.
    #[arg(long, value_name = "FILE")]
    probe_json: Option<PathBuf>,
}

fn main() -> ExitCode {
    let cli = Cli::parse();

    match run(cli) {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<u8, CliError> {
    match cli.command {
        Commands::Probe { file, json } => {
            probe_command(&file, json)?;
            Ok(0)
        }
        Commands::Plan(args) => plan_command(&args),
        Commands::Convert(args) => convert_command(&args),
        Commands::Crop {
            input,
            ffmpeg,
            json,
        } => crop_command(&input, &ffmpeg, json),
        Commands::Titles { disc_root, json } => titles_command(&disc_root, json),
        Commands::Queue(args) => queue_command(args),
    }
}

// ---------------------------------------------------------------------------
// probe
// ---------------------------------------------------------------------------

fn probe_command(file: &Path, json: bool) -> Result<(), CliError> {
    let media = probe::inspect(file)?;

    if json {
        println!("{}", serde_json::to_string_pretty(&media)?);
    } else {
        print_media(&media);
    }

    Ok(())
}

fn print_media(media: &MediaInfo) {
    println!("File: {}", media.path.display());
    println!("Format: {}", media.format_name);
    println!("Duration: {}", format_timestamp(media.duration));
    println!("Size: {} bytes", media.size_bytes);

    for video in &media.video {
        println!(
            "Video #{}: {} {} {:.3} fps {}-bit {}",
            video.index,
            video.codec,
            video.dimensions(),
            video.frame_rate,
            video.bit_depth,
            video.dynamic_range
        );
    }

    for audio in &media.audio {
        println!(
            "Audio #{}: {} {} ch {} Hz{}",
            audio.index,
            audio.codec,
            audio.channels,
            audio.sample_rate,
            audio
                .language
                .as_deref()
                .map(|language| format!(" [{language}]"))
                .unwrap_or_default()
        );
    }

    for subtitle in &media.subtitles {
        println!(
            "Subtitle #{}: {}{}{}",
            subtitle.index,
            subtitle.codec,
            subtitle
                .language
                .as_deref()
                .map(|language| format!(" [{language}]"))
                .unwrap_or_default(),
            if subtitle.forced { " (forced)" } else { "" }
        );
    }

    for warning in media.warnings() {
        eprintln!("warning: {warning}");
    }
}

// ---------------------------------------------------------------------------
// plan / convert
// ---------------------------------------------------------------------------

fn plan_command(args: &TranscodeArgs) -> Result<u8, CliError> {
    let job = build_job(args)?;
    let ffmpeg_args = job.args(Path::new("ffmpeg"));
    let warnings: Vec<String> = job
        .media
        .warnings()
        .iter()
        .map(ToString::to_string)
        .collect();

    if args.json {
        let output = serde_json::json!({
            "source": job.source,
            "destination": job.destination,
            "container": job.container().muxer_name(),
            "args": ffmpeg_args,
            "warnings": warnings,
        });
        println!("{}", serde_json::to_string_pretty(&output)?);
    } else {
        println!("ffmpeg {}", ffmpeg_args.join(" "));
        for warning in &warnings {
            eprintln!("warning: {warning}");
        }
    }

    Ok(0)
}

fn convert_command(args: &ConvertArgs) -> Result<u8, CliError> {
    let job = build_job(&args.transcode)?;
    let cancel = AtomicBool::new(false);
    let show_progress = args.progress;

    let outcome = runner::run_job(&job, &args.ffmpeg, &cancel, |progress| {
        if show_progress {
            print_progress(&progress);
        }
    })?;

    if !outcome.success && !outcome.stderr_tail.is_empty() {
        eprintln!("{}", outcome.stderr_tail);
    }

    Ok(match (outcome.success, outcome.exit_code) {
        (true, _) => 0,
        (false, Some(code)) if code != 0 => code.clamp(0, 255) as u8,
        (false, _) => 1,
    })
}

fn print_progress(progress: &TranscodeProgress) {
    eprintln!(
        "{:>6.2}%  time {}  fps {:.1}  speed {:.2}x  size {:.1} MiB  ETA {}",
        progress.percent * 100.0,
        format_timestamp(progress.time),
        progress.fps,
        progress.speed,
        progress.size_bytes as f64 / (1024.0 * 1024.0),
        progress
            .eta
            .map(format_timestamp)
            .unwrap_or_else(|| "--:--:--.---".into()),
    );
}

// ---------------------------------------------------------------------------
// crop
// ---------------------------------------------------------------------------

/// Detects black bars. Frame dimensions come from ffprobe when it is
/// available; without them the right/bottom padding cannot be derived and is
/// reported as zero.
fn crop_command(input: &Path, ffmpeg: &Path, json: bool) -> Result<u8, CliError> {
    let dimensions = probe::inspect(input)
        .ok()
        .and_then(|media| {
            media
                .primary_video()
                .map(|video| (video.storage_width, video.storage_height))
        })
        .unwrap_or((0, 0));

    match crop::detect_crop(input, dimensions, ffmpeg)? {
        Some(parameters) => {
            if json {
                println!("{}", serde_json::to_string_pretty(&parameters)?);
            } else {
                println!(
                    "Crop: top={} right={} bottom={} left={}",
                    parameters.top, parameters.right, parameters.bottom, parameters.left
                );
                if dimensions.0 > 0 && dimensions.1 > 0 {
                    println!(
                        "Filter: {}",
                        parameters.to_crop_filter(dimensions.0, dimensions.1)
                    );
                }
            }
        }
        None => {
            if json {
                println!("null");
            } else {
                println!("No crop detected");
            }
        }
    }

    Ok(0)
}

// ---------------------------------------------------------------------------
// titles
// ---------------------------------------------------------------------------

fn titles_command(disc_root: &Path, json: bool) -> Result<u8, CliError> {
    let titles = disc::enumerate_titles(disc_root)?;

    if json {
        println!("{}", serde_json::to_string_pretty(&titles)?);
    } else {
        print!("{}", render_titles(&titles));
    }

    Ok(0)
}

/// Formats titles for the terminal: id, name, duration, chapter count and
/// chapter start times.
fn render_titles(titles: &[disc::DiscTitle]) -> String {
    if titles.is_empty() {
        return "No titles found\n".to_string();
    }

    let mut output = String::new();

    for title in titles {
        let duration = title
            .duration
            .map(format_timestamp)
            .unwrap_or_else(|| "unknown".into());

        output.push_str(&format!(
            "{}: {} - {} - {} chapter(s)\n",
            title.id,
            title.name,
            duration,
            title.chapters.len()
        ));

        for (index, chapter) in title.chapters.iter().enumerate() {
            output.push_str(&format!(
                "  {}. {} {}\n",
                index + 1,
                format_timestamp(chapter.start),
                chapter.title
            ));
        }
    }

    output
}

fn build_job(args: &TranscodeArgs) -> Result<TranscodeJob, CliError> {
    let (source, source_files) = resolve_source_input(&args.source, args.title.as_deref())?;
    let media = load_media(&source, args.probe_json.as_deref())?;

    let settings = AppSettings::load().unwrap_or_default();
    let template = match &args.template {
        Some(name) => Some(
            find_template(&settings, name)
                .ok_or_else(|| CliError::TemplateNotFound(name.clone()))?,
        ),
        None => None,
    };

    let mut job = TranscodeJob::new(&source, &args.output, media).with_source_files(source_files);

    if let Some(template) = &template {
        job.video = template.video.clone();
        job.subtitles = template.subtitles;
        if !template.audio.is_empty() {
            job.audio = template.audio.clone();
        }
    }

    if let Some(codec) = &args.codec {
        job.video.codec = parse_codec(codec);
    }
    if let Some(bitrate) = args.bitrate {
        job.video.rate_control = RateControl::AverageBitrate(bitrate);
    } else if let Some(quality) = args.quality {
        job.video.rate_control = RateControl::Quality(quality);
    }

    if job.audio.is_empty() {
        job.audio = if args.audio_copy {
            job.media
                .primary_audio()
                .map(|stream| vec![AudioConfig::copy(stream.index)])
                .unwrap_or_default()
        } else {
            default_audio(&job.media)
        };
    } else if args.audio_copy
        && let Some(stream) = job.media.primary_audio()
    {
        job.audio = vec![AudioConfig::copy(stream.index)];
    }

    if job.subtitles.mode == SubtitleMode::None
        && job.subtitles.burn_in.is_none()
        && !job.media.subtitles.is_empty()
        && template.is_none()
    {
        job.subtitles = SubtitleConfig::new(SubtitleMode::All);
    }

    job.trim = Trim::new(
        args.start.as_deref().map(parse_timecode).transpose()?,
        args.end.as_deref().map(parse_timecode).transpose()?,
    );
    job.metadata = parse_metadata(&args.tags)?;

    Ok(job)
}

fn find_template(settings: &AppSettings, name: &str) -> Option<JobTemplate> {
    settings.templates.get(name).cloned().or_else(|| {
        builtin()
            .iter()
            .find(|template| template.name == name)
            .cloned()
    })
}

fn parse_codec(value: &str) -> VideoCodec {
    match value {
        "h265" => VideoCodec::Hevc,
        _ => VideoCodec::Avc,
    }
}

fn default_audio(media: &MediaInfo) -> Vec<AudioConfig> {
    media
        .primary_audio()
        .map(|stream| {
            vec![AudioConfig {
                track_index: stream.index,
                codec: AudioCodec::Aac,
                mixdown: AudioMixdown::Stereo,
                quality: AudioQuality::Medium,
            }]
        })
        .unwrap_or_default()
}

/// Expands a CLI source argument to its first matching input.
fn resolve_source(path: &Path) -> Result<PathBuf, CliError> {
    Ok(resolve_source_input(path, None)?.0)
}

/// Expands a CLI source argument to its first matching input, or selects a
/// disc title and returns all of its files in playback order.
fn resolve_source_input(
    path: &Path,
    title_id: Option<&str>,
) -> Result<(PathBuf, Vec<PathBuf>), CliError> {
    if let Some(title_id) = title_id {
        let titles = disc::enumerate_titles(path)?;
        let title = titles
            .iter()
            .find(|title| title.id == title_id)
            .ok_or_else(|| CliError::TitleNotFound(title_id.to_string()))?;
        let first = title
            .files
            .first()
            .cloned()
            .ok_or_else(|| CliError::NoSources(path.display().to_string()))?;

        return Ok((first, title.files.clone()));
    }

    let spec = SourceSpec::from_path(path);
    // An explicitly named file is accepted regardless of its extension; a
    // folder or pattern is filtered down to media files.
    let extensions: &[&str] = match &spec {
        SourceSpec::File(_) => &[],
        _ => source::MEDIA_EXTENSIONS,
    };

    let source = spec
        .expand(extensions)?
        .into_iter()
        .next()
        .ok_or_else(|| CliError::NoSources(path.display().to_string()))?;

    Ok((source.clone(), vec![source]))
}

fn load_media(source: &Path, probe_json: Option<&Path>) -> Result<MediaInfo, CliError> {
    match probe_json {
        Some(path) => {
            let text = std::fs::read_to_string(path).map_err(|source| CliError::Io {
                path: path.to_path_buf(),
                source,
            })?;
            let mut media = probe::parse_ffprobe_json(&text)?;
            media.path = source.to_path_buf();
            Ok(media)
        }
        None => probe::inspect(source).map_err(CliError::from),
    }
}

fn parse_metadata(tags: &[String]) -> Result<Metadata, CliError> {
    let mut metadata = Metadata::new();

    for tag in tags {
        let (key, value) = tag.split_once('=').ok_or_else(|| CliError::InvalidValue {
            what: "tag",
            value: tag.clone(),
        })?;

        if key.eq_ignore_ascii_case("title") {
            metadata.title = Some(value.to_string());
        } else {
            metadata.tags.insert(key.to_string(), value.to_string());
        }
    }

    Ok(metadata)
}

/// Parses `HH:MM:SS`, `MM:SS`, plain seconds or a fractional variant.
fn parse_timecode(value: &str) -> Result<Duration, CliError> {
    let invalid = || CliError::InvalidValue {
        what: "time",
        value: value.to_string(),
    };

    let parts: Vec<&str> = value.trim().split(':').collect();
    if parts.is_empty() || parts.len() > 3 {
        return Err(invalid());
    }

    let mut seconds = 0.0_f64;
    for (index, part) in parts.iter().enumerate() {
        let number: f64 = part.trim().parse().map_err(|_| invalid())?;
        if !number.is_finite() || number < 0.0 {
            return Err(invalid());
        }
        // Minutes and seconds must be below 60 when a larger unit precedes
        // them, so "1:75" is rejected instead of silently becoming 135s.
        if index > 0 && number >= 60.0 {
            return Err(invalid());
        }
        seconds = seconds * 60.0 + number;
    }

    Ok(Duration::from_secs_f64(seconds))
}

// ---------------------------------------------------------------------------
// queue
// ---------------------------------------------------------------------------

fn queue_command(args: QueueArgs) -> Result<u8, CliError> {
    match args.command {
        QueueCommand::Add(add) => {
            let job = build_queue_job(&add)?;
            let mut queue = load_queue(&args.file)?;
            let id = queue.push(job);
            save_queue(&args.file, &queue)?;
            println!("Added job {id}");
            Ok(0)
        }
        QueueCommand::List { json } => {
            let queue = load_queue(&args.file)?;

            if json {
                println!("{}", serde_json::to_string_pretty(&queue)?);
            } else {
                for entry in queue.jobs() {
                    println!(
                        "#{:<4} {:<24} {} -> {}",
                        entry.id().to_string(),
                        entry.status.to_string(),
                        entry.job.source.display(),
                        entry.job.destination.display()
                    );
                }
                println!("{} job(s)", queue.len());
            }

            Ok(0)
        }
        QueueCommand::Run { ffmpeg } => run_queue(&args.file, &ffmpeg),
    }
}

fn build_queue_job(args: &QueueAddArgs) -> Result<TranscodeJob, CliError> {
    let source = resolve_source(&args.source)?;
    let media = load_media(&source, args.probe_json.as_deref())?;

    let mut job = TranscodeJob::new(&source, &args.output, media);

    if let Some(codec) = &args.codec {
        job.video.codec = parse_codec(codec);
    }
    if let Some(bitrate) = args.bitrate {
        job.video.rate_control = RateControl::AverageBitrate(bitrate);
    } else if let Some(quality) = args.quality {
        job.video.rate_control = RateControl::Quality(quality);
    }

    job.audio = default_audio(&job.media);
    Ok(job)
}

fn load_queue(path: &Path) -> Result<JobQueue, CliError> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(serde_json::from_str(&text)?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(JobQueue::new()),
        Err(source) => Err(CliError::Io {
            path: path.to_path_buf(),
            source,
        }),
    }
}

fn save_queue(path: &Path, queue: &JobQueue) -> Result<(), CliError> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent).map_err(|source| CliError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
    }

    let json = serde_json::to_string_pretty(queue)?;
    std::fs::write(path, json).map_err(|source| CliError::Io {
        path: path.to_path_buf(),
        source,
    })
}

fn run_queue(path: &Path, ffmpeg: &Path) -> Result<u8, CliError> {
    let mut queue = load_queue(path)?;
    let mut failures = 0u8;

    while let Some(job) = queue.next() {
        println!(
            "Running job {}: {} -> {}",
            job.id,
            job.source.display(),
            job.destination.display()
        );

        match job.command(ffmpeg).status() {
            Ok(status) if status.success() => {
                queue.complete(job.id);
                println!("Job {} completed", job.id);
            }
            Ok(status) => {
                failures = failures.saturating_add(1);
                queue.fail(job.id, format!("ffmpeg exited with {status}"));
                eprintln!("Job {} failed: {status}", job.id);
            }
            Err(error) => {
                failures = failures.saturating_add(1);
                queue.fail(job.id, error.to_string());
                eprintln!("Job {} failed: {error}", job.id);
            }
        }

        save_queue(path, &queue)?;
    }

    Ok(if failures > 0 { 1 } else { 0 })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tricycle_core::disc::{Chapter, DiscTitle};

    use super::*;

    fn title(chapters: Vec<Chapter>, duration: Option<Duration>) -> DiscTitle {
        DiscTitle {
            id: "00001".into(),
            name: "Blu-ray title 1".into(),
            files: Vec::new(),
            duration,
            chapters,
        }
    }

    #[test]
    fn renders_titles_with_chapters() {
        let output = render_titles(&[title(
            vec![
                Chapter {
                    start: Duration::ZERO,
                    title: "Chapter 1".into(),
                },
                Chapter {
                    start: Duration::from_secs(30),
                    title: "Chapter 2".into(),
                },
            ],
            Some(Duration::from_secs(90)),
        )]);

        assert!(output.contains("00001: Blu-ray title 1 - 00:01:30.000 - 2 chapter(s)"));
        assert!(output.contains("  1. 00:00:00.000 Chapter 1"));
        assert!(output.contains("  2. 00:00:30.000 Chapter 2"));
    }

    #[test]
    fn renders_unknown_duration_and_empty_list() {
        let output = render_titles(&[title(Vec::new(), None)]);
        assert!(output.contains("unknown"));
        assert!(output.contains("0 chapter(s)"));

        assert_eq!(render_titles(&[]), "No titles found\n");
    }
}

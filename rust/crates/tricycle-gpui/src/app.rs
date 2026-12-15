//! Root GPUI view and application state for the Tricycle desktop shell.
//!
//! All domain types come from `tricycle-core`: the app keeps a
//! [`VideoConfig`]/[`AudioConfig`]/[`SubtitleConfig`] editing session, a
//! [`JobQueue`] and the persisted [`AppSettings`]. `Start` hands the next
//! queued job to [`tricycle_core::runner::run_job`] on a background executor
//! and folds the streamed [`TranscodeProgress`] back into the UI through an
//! `mpsc` channel polled by a foreground task. The [`JobQueue`] state machine
//! stays authoritative for every transition.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, TryRecvError},
    },
    time::Duration,
};

use gpui::{
    ClickEvent, Context, FocusHandle, IntoElement, KeyDownEvent, Render, SharedString, Window, div,
    prelude::*, px,
};
use tricycle_core::{
    AppSettings,
    config::{AudioConfig, CropConfig, SubtitleConfig, Trim, VideoConfig},
    crop,
    i18n::Language,
    job::{JobId, JobStatus, Metadata, TranscodeJob},
    media::MediaInfo,
    probe,
    queue::JobQueue,
    runner::{self, RunError, RunOutcome, TranscodeProgress},
    settings::SavedConfig,
};

use crate::{
    i18n::{Msg, t},
    theme, views,
};

/// Which editable text field currently receives typed characters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    SourcePath,
    TrimStart,
    TrimEnd,
    Tags,
}

/// State of the source inspection pipeline.
#[derive(Clone, Debug, PartialEq)]
pub enum ProbeState {
    /// No source selected.
    Idle,
    /// ffprobe is running in the background.
    Probing,
    /// Inspection failed with a message.
    Failed(String),
    /// Successfully inspected.
    Ready(MediaInfo),
}

impl ProbeState {
    pub fn media(&self) -> Option<&MediaInfo> {
        match self {
            ProbeState::Ready(media) => Some(media),
            _ => None,
        }
    }
}

/// Messages sent from the ffmpeg worker thread to the UI.
enum WorkerEvent {
    Progress(TranscodeProgress),
    Finished(Result<RunOutcome, RunError>),
}

pub struct TricycleApp {
    // Shell / chrome
    pub lang: Language,
    pub focus_handle: FocusHandle,
    pub focused_field: Option<Field>,

    // Source
    pub source_path: String,
    pub probe: ProbeState,
    /// Whether an auto-crop detection pass is running for the current source.
    pub crop_detecting: bool,

    // Encoding session
    pub video: VideoConfig,
    pub audio: AudioConfig,
    pub subtitles: SubtitleConfig,
    pub trim_start: String,
    pub trim_end: String,
    pub tags: String,

    // Queue
    pub queue: JobQueue,
    /// Per-job progress (0..100) fed by the runner.
    pub progress: HashMap<JobId, f32>,
    /// Job currently being transcoded.
    pub active: Option<JobId>,
    /// Latest progress snapshot of the active job.
    pub active_progress: Option<TranscodeProgress>,
    pub running: bool,
    /// Shared with the worker thread; set by Stop/Remove to kill ffmpeg.
    cancel_flag: Option<Arc<AtomicBool>>,
    /// Cached ffmpeg location, resolved on first use.
    ffmpeg_path: Option<PathBuf>,

    // Status bar
    pub status: SharedString,
    pub portable: bool,
    pub settings_path: SharedString,
    settings: AppSettings,
}

impl TricycleApp {
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        let settings = AppSettings::load().unwrap_or_default();
        let lang = settings.language;
        let (mut video, audio, subtitles) = match &settings.last_used {
            Some(saved) => (
                saved.video.clone(),
                saved.audio.first().copied().unwrap_or_default(),
                saved.subtitles,
            ),
            None => (
                VideoConfig::default(),
                AudioConfig::default(),
                SubtitleConfig::default(),
            ),
        };
        video.hardware = settings.hardware;
        let portable = AppSettings::is_portable();
        let settings_path = AppSettings::default_path();

        Self {
            lang,
            focus_handle: cx.focus_handle(),
            focused_field: None,
            source_path: String::new(),
            probe: ProbeState::Idle,
            crop_detecting: false,
            video,
            audio,
            subtitles,
            trim_start: String::new(),
            trim_end: String::new(),
            tags: String::new(),
            queue: JobQueue::new(),
            progress: HashMap::new(),
            active: None,
            active_progress: None,
            running: false,
            cancel_flag: None,
            ffmpeg_path: None,
            status: SharedString::from(t(lang, Msg::StatusReady)),
            portable,
            settings_path: SharedString::from(settings_path.display().to_string()),
            settings,
        }
    }

    pub fn t(&self, msg: Msg) -> &'static str {
        msg.tr(self.lang)
    }

    pub fn media(&self) -> Option<&MediaInfo> {
        self.probe.media()
    }

    // -----------------------------------------------------------------
    // Language
    // -----------------------------------------------------------------

    pub fn set_language(&mut self, lang: Language) {
        if self.lang == lang {
            return;
        }
        self.lang = lang;
        self.settings.language = lang;
        let _ = self.settings.save();
        self.status = SharedString::from(self.t(Msg::StatusReady));
    }

    pub(crate) fn on_language_chip(
        &mut self,
        lang: Language,
        _: &ClickEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_language(lang);
        cx.notify();
    }

    // -----------------------------------------------------------------
    // Source inspection
    // -----------------------------------------------------------------

    fn inspect_source(&mut self, cx: &mut Context<Self>) {
        let path = self.source_path.trim().to_string();
        if path.is_empty() {
            self.probe = ProbeState::Idle;
            return;
        }
        if !Path::new(&path).exists() {
            self.probe = ProbeState::Failed(self.t(Msg::FileNotFound).to_string());
            return;
        }

        self.probe = ProbeState::Probing;
        self.status = SharedString::from(self.t(Msg::Probing));

        let task = cx.background_spawn(async move {
            let path = PathBuf::from(path);
            probe::inspect(&path)
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |app, cx| {
                match result {
                    Ok(media) => {
                        app.probe = ProbeState::Ready(media);
                        app.maybe_detect_crop(cx);
                    }
                    Err(error) => {
                        app.status = SharedString::from(error.to_string());
                        app.probe = ProbeState::Failed(error.to_string());
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Runs the two-pass crop flow when the user asked for automatic crop and
    /// a source has just been probed. Keeps [`CropConfig::Auto`] when
    /// detection is unavailable.
    fn maybe_detect_crop(&mut self, cx: &mut Context<Self>) {
        if self.video.crop != CropConfig::Auto {
            return;
        }
        let Some(media) = self.media() else {
            return;
        };
        let Some(video) = media.primary_video() else {
            return;
        };
        let dimensions = (
            if video.storage_width > 0 {
                video.storage_width
            } else {
                video.width
            },
            if video.storage_height > 0 {
                video.storage_height
            } else {
                video.height
            },
        );
        if dimensions.0 == 0 || dimensions.1 == 0 {
            return;
        }
        // Without ffmpeg, Auto stays as-is (no crop filter is emitted for it).
        let Ok(ffmpeg) = self.ffmpeg_path() else {
            return;
        };
        let source = PathBuf::from(self.source_path.trim());

        self.crop_detecting = true;
        self.status = SharedString::from(self.t(Msg::CropDetecting));

        let task = cx.background_spawn(async move { crop::detect_crop(&source, dimensions, &ffmpeg) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |app, cx| {
                app.crop_detecting = false;
                match result {
                    Ok(Some(parameters)) => {
                        if app.video.crop == CropConfig::Auto {
                            app.video.crop = CropConfig::Detected(parameters);
                        }
                        let message = app.t(Msg::CropDetected);
                        app.status = SharedString::from(message);
                    }
                    Ok(None) => {
                        let message = app.t(Msg::CropDetectFailed);
                        app.status = SharedString::from(message);
                    }
                    Err(error) => {
                        app.status = SharedString::from(error.to_string());
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn on_open_source(
        &mut self,
        _: &ClickEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.inspect_source(cx);
        cx.notify();
    }

    /// The ffmpeg binary, resolved once and cached.
    fn ffmpeg_path(&mut self) -> Result<PathBuf, String> {
        if let Some(path) = &self.ffmpeg_path {
            return Ok(path.clone());
        }
        match crate::ffmpeg::find_ffmpeg() {
            Ok(path) => {
                self.ffmpeg_path = Some(path.clone());
                Ok(path)
            }
            Err(error) => Err(error.to_string()),
        }
    }

    // -----------------------------------------------------------------
    // Encoding session
    // -----------------------------------------------------------------

    /// Trim range parsed from the two text fields.
    pub fn trim(&self) -> Trim {
        parse_trim(&self.trim_start, &self.trim_end)
    }

    /// Output metadata parsed from `key=value, key=value`.
    pub fn metadata(&self) -> Metadata {
        parse_tags(&self.tags)
    }

    fn save_settings(&mut self) {
        self.settings.language = self.lang;
        self.settings.hardware = self.video.hardware;
        self.settings.last_used = Some(SavedConfig {
            video: self.video.clone(),
            audio: vec![self.audio],
            subtitles: self.subtitles,
            template: None,
        });
        let _ = self.settings.save();
    }

    // -----------------------------------------------------------------
    // Queue
    // -----------------------------------------------------------------

    pub fn overall_progress(&self) -> f32 {
        if self.queue.is_empty() {
            return 0.0;
        }
        let total: f32 = self
            .queue
            .jobs()
            .iter()
            .map(|entry| self.job_progress(entry.id(), &entry.status))
            .sum();
        total / self.queue.len() as f32 / 100.0
    }

    pub fn job_progress(&self, id: JobId, status: &JobStatus) -> f32 {
        if *status == JobStatus::Completed {
            return 100.0;
        }
        self.progress.get(&id).copied().unwrap_or(0.0)
    }

    fn add_to_queue(&mut self) {
        let Some(media) = self.media().cloned() else {
            self.status = SharedString::from(self.t(Msg::StatusNeedSource));
            return;
        };
        let source = PathBuf::from(self.source_path.trim());
        let destination = output_path(&source);
        let mut job = TranscodeJob::new(&source, &destination, media);
        job.video = self.video.clone();
        job.audio = vec![self.audio];
        job.subtitles = self.subtitles;
        job.trim = self.trim();
        job.metadata = self.metadata();

        let id = self.queue.push(job);
        self.progress.insert(id, 0.0);
        self.status = SharedString::from(self.t(Msg::StatusAddedToQueue));
        self.save_settings();
    }

    pub(crate) fn on_add_to_queue(
        &mut self,
        _: &ClickEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.add_to_queue();
        cx.notify();
    }

    pub(crate) fn on_start(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.running {
            return;
        }
        if self.queue.pending().next().is_none() {
            self.status = SharedString::from(self.t(Msg::StatusQueueEmpty));
        } else {
            self.running = true;
            self.status = SharedString::from(self.t(Msg::StatusStarted));
            self.launch_next(cx);
        }
        cx.notify();
    }

    pub(crate) fn on_stop(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.running = false;
        if let Some(cancel) = self.cancel_flag.take() {
            cancel.store(true, Ordering::SeqCst);
        }
        if let Some(id) = self.active.take() {
            self.queue.cancel(id);
        }
        self.active_progress = None;
        self.status = SharedString::from(self.t(Msg::StatusStopped));
        cx.notify();
    }

    /// Takes the next queued job and runs it with ffmpeg on the background
    /// executor, streaming progress back through an `mpsc` channel.
    fn launch_next(&mut self, cx: &mut Context<Self>) {
        if !self.running {
            return;
        }
        let Some(job) = self.queue.next() else {
            self.running = false;
            self.active = None;
            self.status = SharedString::from(self.t(Msg::StatusFinished));
            return;
        };
        let id = job.id;
        let name = file_name(&job.source);
        self.active = Some(id);
        self.active_progress = None;
        self.progress.insert(id, 0.0);

        let ffmpeg = match self.ffmpeg_path() {
            Ok(path) => path,
            Err(error) => {
                // Never leave the job stuck in Running when ffmpeg is missing.
                self.queue.fail(id, error.clone());
                self.active = None;
                self.running = false;
                self.status = SharedString::from(error);
                return;
            }
        };

        self.status = SharedString::from(format!("{} {name}", self.t(Msg::Running)));
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel_flag = Some(cancel.clone());

        let (sender, receiver) = mpsc::channel::<WorkerEvent>();
        let progress_sender = sender.clone();
        cx.background_spawn(async move {
            let result = runner::run_job(&job, &ffmpeg, &cancel, move |progress| {
                let _ = progress_sender.send(WorkerEvent::Progress(progress));
            });
            let _ = sender.send(WorkerEvent::Finished(result));
        })
        .detach();

        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(80))
                .await;

            let mut progress = Vec::new();
            let mut finished = None;
            let mut disconnected = false;
            loop {
                match receiver.try_recv() {
                    Ok(WorkerEvent::Progress(item)) => progress.push(item),
                    Ok(WorkerEvent::Finished(result)) => finished = Some(result),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }

            let done = finished.is_some();
            let updated = this.update(cx, |app, cx| {
                for item in progress {
                    app.apply_progress(item);
                }
                match finished {
                    Some(result) => app.finish_job(id, result, cx),
                    None if disconnected => app.fail_worker(id),
                    None => {}
                }
                cx.notify();
            });

            if updated.is_err() || done || disconnected {
                break;
            }
        })
        .detach();
    }

    /// Folds one progress snapshot into the queue row and the status bar.
    fn apply_progress(&mut self, progress: TranscodeProgress) {
        if let Some(id) = self.active {
            self.progress
                .insert(id, (progress.percent * 100.0) as f32);
            let name = self
                .queue
                .get(id)
                .map(|entry| file_name(&entry.job.source))
                .unwrap_or_default();
            self.status = SharedString::from(format!("{name} · {}", format_progress(&progress)));
        }
        self.active_progress = Some(progress);
    }

    /// Applies the worker's final outcome to the queue and starts the next
    /// job when the queue is still running.
    fn finish_job(
        &mut self,
        id: JobId,
        result: Result<RunOutcome, RunError>,
        cx: &mut Context<Self>,
    ) {
        if self.active != Some(id) {
            // The job was stopped or removed while it was running.
            return;
        }
        self.active = None;
        self.active_progress = None;
        self.cancel_flag = None;

        let mut stop_running = false;
        match result {
            Ok(outcome) if outcome.success => {
                self.progress.insert(id, 100.0);
                self.queue.complete(id);
                let message = self.t(Msg::StatusJobDone);
                self.status = SharedString::from(message);
            }
            Ok(outcome) => {
                let message = failure_message(&outcome);
                self.queue.fail(id, message.clone());
                self.status = SharedString::from(message);
            }
            Err(error) => {
                stop_running = matches!(error, RunError::Spawn { .. });
                self.queue.fail(id, error.to_string());
                self.status = SharedString::from(error.to_string());
            }
        }

        if stop_running {
            self.running = false;
        } else if self.running {
            self.launch_next(cx);
        }
    }

    /// The worker vanished without reporting a result (e.g. a panic).
    fn fail_worker(&mut self, id: JobId) {
        if self.active != Some(id) {
            return;
        }
        self.active = None;
        self.active_progress = None;
        self.cancel_flag = None;
        let message = "transcode worker terminated unexpectedly".to_string();
        self.queue.fail(id, message.clone());
        self.status = SharedString::from(message);
        self.running = false;
    }

    pub fn remove_job(&mut self, id: JobId) {
        if self.active == Some(id) {
            if let Some(cancel) = self.cancel_flag.take() {
                cancel.store(true, Ordering::SeqCst);
            }
            self.active = None;
            self.active_progress = None;
        }
        self.queue.remove(id);
        self.progress.remove(&id);
    }

    pub fn retry_job(&mut self, id: JobId) {
        if self.queue.retry(id) {
            self.progress.insert(id, 0.0);
        }
    }

    // -----------------------------------------------------------------
    // Text fields
    // -----------------------------------------------------------------

    pub fn focus_field(&mut self, field: Field) {
        self.focused_field = Some(field);
    }

    pub fn is_field_focused(&self, field: Field) -> bool {
        self.focused_field == Some(field)
    }

    fn field_text_mut(&mut self, field: Field) -> &mut String {
        match field {
            Field::SourcePath => &mut self.source_path,
            Field::TrimStart => &mut self.trim_start,
            Field::TrimEnd => &mut self.trim_end,
            Field::Tags => &mut self.tags,
        }
    }

    /// Root key handler: routes typed characters into the focused field.
    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(field) = self.focused_field else {
            return;
        };
        let keystroke = &event.keystroke;
        if keystroke.modifiers.control || keystroke.modifiers.platform || keystroke.modifiers.alt {
            return;
        }

        let mut changed = true;
        match keystroke.key.as_str() {
            "backspace" => {
                self.field_text_mut(field).pop();
            }
            "delete" | "left" | "right" | "home" | "end" | "tab" => changed = false,
            "escape" | "enter" => {
                self.focused_field = None;
                changed = false;
            }
            _ => match keystroke.key_char.as_ref() {
                Some(chars) => self.field_text_mut(field).push_str(chars),
                None => changed = false,
            },
        }

        if changed {
            if field == Field::SourcePath {
                self.probe = ProbeState::Idle;
                if matches!(self.video.crop, CropConfig::Detected(_)) {
                    // The detected crop belongs to the previous source.
                    self.video.crop = CropConfig::Auto;
                }
            }
            cx.notify();
        } else if self.focused_field.is_none() {
            cx.notify();
        }
    }
}

impl Render for TricycleApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("tricycle-root")
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::bg())
            .text_color(theme::text())
            .text_size(px(13.))
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .child(views::header(self, cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap(px(12.))
                    .p(px(12.))
                    .child(
                        div()
                            .id("left-scroll")
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(12.))
                            .overflow_y_scroll()
                            .child(views::source::render(self, cx))
                            .child(views::settings::render(self, cx)),
                    )
                    .child(views::queue::render(self, cx)),
            )
            .child(views::status_bar(self, cx))
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

pub fn file_name(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .map(str::to_owned)
        .unwrap_or_else(|| path.display().to_string())
}

/// Parses the trim text fields (seconds) into a core [`Trim`].
pub fn parse_trim(start: &str, end: &str) -> Trim {
    let parse = |text: &str| -> Option<Duration> {
        let secs = text.trim().parse::<f64>().ok()?;
        (secs.is_finite() && secs > 0.0).then(|| Duration::from_secs_f64(secs))
    };
    Trim::new(parse(start), parse(end))
}

/// Parses `key=value, key=value` into core [`Metadata`].
pub fn parse_tags(text: &str) -> Metadata {
    let mut metadata = Metadata::new();
    for part in text.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        match part.split_once('=') {
            Some((key, value)) if key.trim().eq_ignore_ascii_case("title") => {
                metadata = metadata.with_title(value.trim());
            }
            Some((key, value)) => {
                metadata = metadata.with_tag(key.trim(), value.trim());
            }
            None => {}
        }
    }
    metadata
}

/// Output next to the source, e.g. `clip.mkv` -> `clip.tricycle.mkv`.
fn output_path(source: &Path) -> PathBuf {
    let stem = source
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("output");
    source.with_file_name(format!("{stem}.tricycle.mkv"))
}

/// Human readable byte count.
pub fn format_size(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * KIB;
    const GIB: f64 = 1024.0 * MIB;
    let bytes = bytes as f64;
    if bytes >= GIB {
        format!("{:.2} GiB", bytes / GIB)
    } else if bytes >= MIB {
        format!("{:.1} MiB", bytes / MIB)
    } else if bytes >= KIB {
        format!("{:.0} KiB", bytes / KIB)
    } else {
        format!("{} B", bytes as u64)
    }
}

/// One-line progress summary: `42% · 1:23 · 3.40x · ETA 0:31`.
pub fn format_progress(progress: &TranscodeProgress) -> String {
    let mut text = format!(
        "{:.0}% · {}",
        progress.percent * 100.0,
        format_clock(progress.time)
    );
    if progress.speed > 0.0 {
        text.push_str(&format!(" · {:.2}x", progress.speed));
    }
    if let Some(eta) = progress.eta {
        text.push_str(&format!(" · ETA {}", format_clock(eta)));
    }
    text
}

/// Formats a duration as `H:MM:SS`, or `M:SS` below an hour.
pub fn format_clock(duration: Duration) -> String {
    let total = duration.as_secs();
    let (hours, minutes, seconds) = (total / 3600, (total % 3600) / 60, total % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// Last meaningful ffmpeg stderr line, used as the failure reason.
fn failure_message(outcome: &RunOutcome) -> String {
    if let Some(line) = outcome
        .stderr_tail
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())
    {
        return line.to_string();
    }
    match outcome.exit_code {
        Some(code) => format!("ffmpeg exited with status {code}"),
        None => "ffmpeg was terminated".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trim_parses_seconds_and_rejects_garbage() {
        let trim = parse_trim("1.5", "10");
        assert_eq!(trim.start, Some(Duration::from_millis(1500)));
        assert_eq!(trim.end, Some(Duration::from_secs(10)));
        assert!(parse_trim("", "").is_empty());
        assert!(parse_trim("-1", "abc").is_empty());
    }

    #[test]
    fn tags_parse_key_value_pairs() {
        let metadata = parse_tags("title=Hello, artist=World, broken");
        assert_eq!(metadata.title.as_deref(), Some("Hello"));
        assert_eq!(
            metadata.tags.get("artist").map(String::as_str),
            Some("World")
        );
    }

    #[test]
    fn output_path_uses_source_stem() {
        assert_eq!(
            output_path(Path::new("clip.mp4")),
            PathBuf::from("clip.tricycle.mkv")
        );
    }

    #[test]
    fn size_formatting_uses_binary_units() {
        assert_eq!(format_size(512), "512 B");
        assert_eq!(format_size(2 * 1024 * 1024), "2.0 MiB");
        assert_eq!(format_size(3 * 1024 * 1024 * 1024), "3.00 GiB");
    }

    #[test]
    fn clock_formatting_switches_at_one_hour() {
        assert_eq!(format_clock(Duration::from_secs(5)), "0:05");
        assert_eq!(format_clock(Duration::from_secs(83)), "1:23");
        assert_eq!(format_clock(Duration::from_secs(3723)), "1:02:03");
    }

    #[test]
    fn progress_formatting_includes_speed_and_eta() {
        let progress = TranscodeProgress {
            time: Duration::from_secs(83),
            percent: 0.25,
            fps: 48.0,
            speed: 3.4,
            size_bytes: 1024,
            estimated_total_size: 4096,
            eta: Some(Duration::from_secs(31)),
        };
        assert_eq!(format_progress(&progress), "25% · 1:23 · 3.40x · ETA 0:31");
    }

    #[test]
    fn progress_formatting_omits_unknown_values() {
        let progress = TranscodeProgress {
            time: Duration::from_secs(5),
            percent: 0.5,
            ..TranscodeProgress::default()
        };
        assert_eq!(format_progress(&progress), "50% · 0:05");
    }

    #[test]
    fn failure_message_prefers_the_last_stderr_line() {
        let outcome = RunOutcome {
            success: false,
            exit_code: Some(1),
            stderr_tail: "first line\n[mov @ 0x1] Error opening output file\n".into(),
        };
        assert_eq!(
            failure_message(&outcome),
            "[mov @ 0x1] Error opening output file"
        );

        let empty = RunOutcome {
            success: false,
            exit_code: Some(2),
            stderr_tail: String::new(),
        };
        assert_eq!(failure_message(&empty), "ffmpeg exited with status 2");
    }

    /// Real ffmpeg execution: generates a tiny clip, transcodes it with the
    /// core runner and checks the output. Requires ffmpeg on PATH or
    /// `TRICYCLE_FFMPEG`; run with `cargo test -p tricycle-gpui -- --ignored`.
    #[test]
    #[ignore = "requires ffmpeg"]
    fn real_transcode_writes_output_and_reports_progress() {
        let Ok(ffmpeg) = crate::ffmpeg::find_ffmpeg() else {
            eprintln!("ffmpeg not available, skipping");
            return;
        };
        let directory = std::env::temp_dir().join(format!(
            "tricycle-gpui-transcode-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        let source = directory.join("sample.mp4");
        let destination = directory.join("sample.tricycle.mkv");

        let generated = std::process::Command::new(&ffmpeg)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=2:size=320x240:rate=10",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&source)
            .status()
            .expect("run ffmpeg");
        assert!(generated.success(), "sample generation failed");

        let media = MediaInfo {
            path: source.clone(),
            duration: Duration::from_secs(2),
            format_name: "mov,mp4".into(),
            size_bytes: std::fs::metadata(&source).map(|m| m.len()).unwrap_or(0),
            video: vec![tricycle_core::media::VideoStreamInfo {
                index: 0,
                codec: "h264".into(),
                width: 320,
                height: 240,
                storage_width: 320,
                storage_height: 240,
                frame_rate: 10.0,
                bit_depth: 8,
                pixel_format: Some("yuv420p".into()),
                dynamic_range: tricycle_core::media::DynamicRange::Sdr,
                color: tricycle_core::media::ColorInfo::default(),
            }],
            audio: Vec::new(),
            subtitles: Vec::new(),
        };

        let mut job = TranscodeJob::new(&source, &destination, media);
        job.video.rate_control = tricycle_core::config::RateControl::Quality(30);
        job.video.preset = tricycle_core::config::EncoderPreset::Veryfast;
        job.audio.clear();

        let cancel = AtomicBool::new(false);
        let mut snapshots = 0usize;
        let outcome = runner::run_job(&job, &ffmpeg, &cancel, |_progress| {
            snapshots += 1;
        })
        .expect("runner should not error");

        assert!(outcome.success, "ffmpeg failed: {}", outcome.stderr_tail);
        assert!(destination.is_file(), "output file was not written");
        assert!(snapshots > 0, "no progress was reported");
        let _ = std::fs::remove_dir_all(&directory);
    }
}

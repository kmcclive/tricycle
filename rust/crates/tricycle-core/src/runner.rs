//! Running a transcode and reporting progress.
//!
//! ffmpeg writes progress to stderr as `key=value` pairs, e.g.
//!
//! ```text
//! frame= 1439 fps=3.3 q=-0.0 size=  119516kB time=01:02:47.61 bitrate=16315.1kbits/s speed=0.139x
//! ```
//!
//! [`parse_progress_line`] turns such a line into a [`TranscodeProgress`] and
//! [`run_job`] executes a [`TranscodeJob`] while forwarding progress and
//! honouring a cancellation flag.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use thiserror::Error;

use crate::job::TranscodeJob;

/// Number of stderr lines kept for error reporting.
pub const STDERR_TAIL_LINES: usize = 40;

/// How often the cancel flag is polled while ffmpeg is quiet.
const CANCEL_POLL_INTERVAL: Duration = Duration::from_millis(50);

/// Parsed ffmpeg progress information.
///
/// `percent` is a fraction in `0.0..=1.0` (multiply by 100 for display).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TranscodeProgress {
    /// How much of the output has been written.
    pub time: Duration,
    /// Fraction of the source duration completed (`0.0..=1.0`).
    pub percent: f64,
    /// Encoding speed in frames per second.
    pub fps: f64,
    /// Encoding speed relative to real time (`1.0` is real time).
    pub speed: f64,
    /// Bytes written so far.
    pub size_bytes: u64,
    /// Projected final size at the current rate.
    pub estimated_total_size: u64,
    /// Projected remaining time, when the speed is known.
    pub eta: Option<Duration>,
}

/// The result of one ffmpeg invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunOutcome {
    /// Whether ffmpeg finished successfully without being cancelled.
    pub success: bool,
    /// The process exit code (platform dependent, `None` if it was signalled).
    pub exit_code: Option<i32>,
    /// The last [`STDERR_TAIL_LINES`] lines ffmpeg wrote.
    pub stderr_tail: String,
}

/// Errors produced while starting or supervising ffmpeg.
#[derive(Debug, Error)]
pub enum RunError {
    /// The process could not be started.
    #[error("could not start {program}: {source}")]
    Spawn {
        program: String,
        #[source]
        source: std::io::Error,
    },
    /// The child process could not be supervised.
    #[error("I/O error while running ffmpeg: {0}")]
    Io(#[from] std::io::Error),
    /// The child had no stderr pipe even though one was requested.
    #[error("ffmpeg did not expose a stderr pipe")]
    MissingStderr,
}

/// Parses one line of ffmpeg stderr into progress information.
///
/// Returns `None` when the line carries no usable `time=` field (ffmpeg also
/// writes banners, warnings and `time=N/A` lines to stderr).
pub fn parse_progress_line(line: &str, source_duration: Duration) -> Option<TranscodeProgress> {
    let time = parse_ffmpeg_time(field(line, "time=")?)?;

    let fps = field(line, "fps=").and_then(parse_number).unwrap_or(0.0);
    let speed = field(line, "speed=")
        .map(|value| value.trim_end_matches('x'))
        .and_then(parse_number)
        .unwrap_or(0.0);
    let size_bytes = field(line, "size=").map(parse_size).unwrap_or(0);

    let percent = if source_duration > Duration::ZERO {
        (time.as_secs_f64() / source_duration.as_secs_f64()).clamp(0.0, 1.0)
    } else {
        0.0
    };

    let estimated_total_size = if percent > 0.0 && size_bytes > 0 {
        (size_bytes as f64 / percent).round() as u64
    } else {
        0
    };

    let eta = if speed > 0.0 && source_duration > time {
        let remaining = source_duration.saturating_sub(time).as_secs_f64();
        // ffmpeg reports centisecond times, so millisecond ETA precision is
        // already generous; rounding keeps the value stable.
        Some(Duration::from_millis(
            (remaining / speed * 1000.0).round() as u64
        ))
    } else {
        None
    };

    Some(TranscodeProgress {
        time,
        percent,
        fps,
        speed,
        size_bytes,
        estimated_total_size,
        eta,
    })
}

/// Runs `command` (usually ffmpeg) while forwarding parsed progress.
///
/// stderr is captured line by line; `on_progress` is called for every line
/// that contains progress data. When `cancel` becomes true the child is
/// killed and the returned outcome is not successful. The command's stdout
/// and stdin are not used.
pub fn run_with_progress(
    command: &mut Command,
    source_duration: Duration,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(TranscodeProgress),
) -> Result<RunOutcome, RunError> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());

    let program = command.get_program().to_string_lossy().into_owned();
    let mut child = command
        .spawn()
        .map_err(|source| RunError::Spawn { program, source })?;

    let stderr = child.stderr.take().ok_or(RunError::MissingStderr)?;

    // Reading stderr on a helper thread lets the main loop poll for
    // cancellation even while ffmpeg is silent.
    let (sender, receiver) = mpsc::channel::<String>();
    let reader = std::thread::spawn(move || {
        let mut reader = BufReader::new(stderr);
        let mut buffer = String::new();
        loop {
            buffer.clear();
            match reader.read_line(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    let line = buffer.trim_end_matches(['\r', '\n']).to_string();
                    if sender.send(line).is_err() {
                        break;
                    }
                }
            }
        }
    });

    let mut tail: VecDeque<String> = VecDeque::new();
    let mut cancelled = false;

    loop {
        match receiver.recv_timeout(CANCEL_POLL_INTERVAL) {
            Ok(line) => {
                record_line(&mut tail, &line);
                if let Some(progress) = parse_progress_line(&line, source_duration) {
                    on_progress(progress);
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                if cancel.load(Ordering::Relaxed) {
                    cancelled = true;
                    let _ = child.kill();
                    break;
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }

    let status = child.wait()?;

    // Drain lines that were queued before the stream ended.
    while let Ok(line) = receiver.try_recv() {
        record_line(&mut tail, &line);
        if let Some(progress) = parse_progress_line(&line, source_duration) {
            on_progress(progress);
        }
    }

    // On cancellation the reader may still be blocked on a grandchild that
    // inherited the pipe; leave it detached rather than waiting for it.
    if !cancelled {
        let _ = reader.join();
    }

    Ok(RunOutcome {
        success: status.success() && !cancelled,
        exit_code: status.code(),
        stderr_tail: tail.into_iter().collect::<Vec<_>>().join("\n"),
    })
}

/// Runs a [`TranscodeJob`] with ffmpeg, forwarding progress and honouring a
/// cancellation flag.
pub fn run_job(
    job: &TranscodeJob,
    ffmpeg: &Path,
    cancel: &AtomicBool,
    on_progress: impl FnMut(TranscodeProgress),
) -> Result<RunOutcome, RunError> {
    let mut command = job.command(ffmpeg);
    run_with_progress(&mut command, job.output_duration(), cancel, on_progress)
}

fn record_line(tail: &mut VecDeque<String>, line: &str) {
    if tail.len() == STDERR_TAIL_LINES {
        tail.pop_front();
    }
    tail.push_back(line.to_string());
}

/// Finds `key=` (the key must start a whitespace-delimited token) and returns
/// its whitespace-delimited value.
fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let mut search_from = 0;

    while let Some(offset) = line[search_from..].find(key) {
        let start = search_from + offset;
        let at_boundary = start == 0
            || line[..start]
                .chars()
                .last()
                .is_some_and(char::is_whitespace);

        if at_boundary {
            let rest = line[start + key.len()..].trim_start();
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            return Some(&rest[..end]);
        }

        search_from = start + key.len();
    }

    None
}

fn parse_number(value: &str) -> Option<f64> {
    let value = value.trim();
    if value.is_empty() || value.eq_ignore_ascii_case("N/A") {
        return None;
    }
    value
        .parse::<f64>()
        .ok()
        .filter(|number| number.is_finite())
}

/// Parses an ffmpeg timestamp (`HH:MM:SS.cc`, `MM:SS`, or plain seconds).
fn parse_ffmpeg_time(value: &str) -> Option<Duration> {
    let value = value.trim();
    if value.is_empty() || value.eq_ignore_ascii_case("N/A") {
        return None;
    }

    let (negative, value) = match value.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, value),
    };

    let parts: Vec<&str> = value.split(':').collect();
    if parts.len() > 3 {
        return None;
    }

    let mut seconds = 0.0_f64;
    for part in parts {
        let number: f64 = part.trim().parse().ok()?;
        if !number.is_finite() || number < 0.0 {
            return None;
        }
        seconds = seconds * 60.0 + number;
    }

    // ffmpeg prints negative timestamps before the first frame; clamp them.
    if negative {
        seconds = 0.0;
    }

    Some(Duration::from_secs_f64(seconds))
}

/// Parses ffmpeg's size field (`119516kB`, `12MiB`, ...) into bytes.
fn parse_size(value: &str) -> u64 {
    let value = value.trim();
    let split = value
        .find(|character: char| !(character.is_ascii_digit() || character == '.'))
        .unwrap_or(value.len());

    let number: f64 = value[..split].parse().unwrap_or(0.0);
    let unit = value[split..].trim().to_ascii_lowercase();

    // ffmpeg labels kibibytes as "kB".
    let multiplier = match unit.as_str() {
        "kb" | "kib" => 1024.0,
        "mb" | "mib" => 1024.0 * 1024.0,
        "gb" | "gib" => 1024.0 * 1024.0 * 1024.0,
        _ => 1.0,
    };

    (number * multiplier).round() as u64
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;

    use crate::media::MediaInfo;

    use super::*;

    const LINE: &str = "frame= 1439 fps=3.3 q=-0.0 size=  119516kB time=01:02:47.61 bitrate=16315.1kbits/s speed=0.139x";

    #[test]
    fn parses_a_normal_progress_line() {
        let progress = parse_progress_line(LINE, Duration::from_secs(7200)).unwrap();

        assert!((progress.time.as_secs_f64() - 3767.61).abs() < 1e-6);
        assert!((progress.fps - 3.3).abs() < 1e-9);
        assert!((progress.speed - 0.139).abs() < 1e-9);
        assert_eq!(progress.size_bytes, 119_516 * 1024);
        assert!((progress.percent - 3767.61 / 7200.0).abs() < 1e-9);
        assert!(progress.percent > 0.0 && progress.percent < 1.0);
        assert!(progress.estimated_total_size > progress.size_bytes);
        assert!(progress.eta.is_some());
    }

    #[test]
    fn parses_lines_with_extra_fields() {
        let with_extras = "frame= 1439 fps=3.3 q=-0.0 size=  119516kB time=01:02:47.61 bitrate=16315.1kbits/s dup=1 drop=0 speed=0.139x";
        let plain = parse_progress_line(LINE, Duration::from_secs(7200)).unwrap();
        let extra = parse_progress_line(with_extras, Duration::from_secs(7200)).unwrap();
        assert_eq!(plain, extra);
    }

    #[test]
    fn rejects_lines_without_time() {
        assert_eq!(
            parse_progress_line(
                "frame= 1 fps=25 size= 1kB speed=1x",
                Duration::from_secs(10)
            ),
            None
        );
        assert_eq!(parse_progress_line("", Duration::from_secs(10)), None);
        assert_eq!(
            parse_progress_line("Press [q] to stop, [?] for help", Duration::from_secs(10)),
            None
        );
    }

    #[test]
    fn rejects_unusable_time() {
        assert_eq!(
            parse_progress_line("time=N/A speed=1x", Duration::from_secs(10)),
            None
        );
        assert_eq!(
            parse_progress_line("time=not-a-time speed=1x", Duration::from_secs(10)),
            None
        );
        assert_eq!(
            parse_progress_line("time=00:00:xx.00 speed=1x", Duration::from_secs(10)),
            None
        );
    }

    #[test]
    fn speed_zero_disables_eta() {
        let progress =
            parse_progress_line("time=00:00:05.00 speed=0x", Duration::from_secs(10)).unwrap();
        assert_eq!(progress.eta, None);

        let progress =
            parse_progress_line("time=00:00:05.00 speed=N/A", Duration::from_secs(10)).unwrap();
        assert_eq!(progress.eta, None);

        let progress = parse_progress_line("time=00:00:05.00", Duration::from_secs(10)).unwrap();
        assert_eq!(progress.speed, 0.0);
    }

    #[test]
    fn eta_is_rounded_to_milliseconds() {
        // 50 s remaining at 3x = 16.6667 s -> 16667 ms.
        let progress =
            parse_progress_line("time=00:00:50.00 speed=3x", Duration::from_secs(100)).unwrap();
        assert_eq!(progress.eta, Some(Duration::from_millis(16_667)));
    }

    #[test]
    fn percent_is_clamped() {
        let progress =
            parse_progress_line("time=00:02:00.00 speed=1x", Duration::from_secs(60)).unwrap();
        assert_eq!(progress.percent, 1.0);
        assert_eq!(progress.estimated_total_size, progress.size_bytes);
    }

    #[test]
    fn zero_source_duration_yields_zero_percent() {
        let progress =
            parse_progress_line("size= 100kB time=00:00:10.00 speed=1x", Duration::ZERO).unwrap();
        assert_eq!(progress.percent, 0.0);
        assert_eq!(progress.estimated_total_size, 0);
        assert_eq!(progress.eta, None);
    }

    #[test]
    fn lsize_does_not_count_as_size() {
        let progress = parse_progress_line(
            "frame= 1 fps=1 Lsize=  100kB time=00:00:01.00 speed=1x",
            Duration::from_secs(10),
        )
        .unwrap();
        assert_eq!(progress.size_bytes, 0);
    }

    #[test]
    fn parses_size_units() {
        assert_eq!(parse_size("119516kB"), 119_516 * 1024);
        assert_eq!(parse_size("12KiB"), 12 * 1024);
        assert_eq!(parse_size("2MiB"), 2 * 1024 * 1024);
        assert_eq!(parse_size("1GB"), 1024 * 1024 * 1024);
        assert_eq!(parse_size("512"), 512);
        assert_eq!(parse_size("N/A"), 0);
    }

    #[test]
    fn parses_time_formats() {
        assert_eq!(
            parse_ffmpeg_time("00:00:05.00"),
            Some(Duration::from_secs(5))
        );
        assert_eq!(
            parse_ffmpeg_time("01:02:03.5"),
            Some(Duration::from_millis(3_723_500))
        );
        assert_eq!(parse_ffmpeg_time("90"), Some(Duration::from_secs(90)));
        assert_eq!(parse_ffmpeg_time("01:30"), Some(Duration::from_secs(90)));
        assert_eq!(parse_ffmpeg_time("-00:00:00.01"), Some(Duration::ZERO));
        assert_eq!(parse_ffmpeg_time("N/A"), None);
        assert_eq!(parse_ffmpeg_time("a:b:c:d"), None);
    }

    #[test]
    fn tail_keeps_only_the_last_lines() {
        let mut tail = VecDeque::new();
        for number in 1..=50 {
            record_line(&mut tail, &format!("line {number}"));
        }

        assert_eq!(tail.len(), STDERR_TAIL_LINES);
        assert_eq!(tail.front().unwrap(), "line 11");
        assert_eq!(tail.back().unwrap(), "line 50");
    }

    #[test]
    fn run_job_reports_spawn_errors() {
        let job = TranscodeJob::new("input.mkv", "output.mkv", MediaInfo::default());
        let cancel = AtomicBool::new(false);

        let error =
            run_job(&job, Path::new("tricycle-no-such-ffmpeg"), &cancel, |_| {}).unwrap_err();

        assert!(matches!(error, RunError::Spawn { .. }));
        assert!(error.to_string().contains("tricycle-no-such-ffmpeg"));
    }

    // ---- process-level tests with tiny platform helpers -------------------

    #[cfg(windows)]
    fn echo_command(text: &str) -> Command {
        use std::os::windows::process::CommandExt;
        let mut command = Command::new("cmd");
        command.arg("/c");
        command.raw_arg(format!("echo {text} 1>&2"));
        command
    }

    #[cfg(unix)]
    fn echo_command(text: &str) -> Command {
        let mut command = Command::new("sh");
        command
            .arg("-c")
            .arg(format!("printf '%s\\n' '{text}' >&2"));
        command
    }

    #[cfg(windows)]
    fn exit_command(code: i32) -> Command {
        use std::os::windows::process::CommandExt;
        let mut command = Command::new("cmd");
        command.arg("/c");
        command.raw_arg(format!("exit {code}"));
        command
    }

    #[cfg(unix)]
    fn exit_command(code: i32) -> Command {
        let mut command = Command::new("sh");
        command.arg("-c").arg(format!("exit {code}"));
        command
    }

    #[cfg(windows)]
    fn sleep_command() -> Command {
        let mut command = Command::new("ping");
        command.args(["-n", "6", "127.0.0.1"]);
        command
    }

    #[cfg(unix)]
    fn sleep_command() -> Command {
        let mut command = Command::new("sleep");
        command.arg("5");
        command
    }

    #[test]
    fn run_with_progress_reports_progress_and_success() {
        let mut command = echo_command("frame= 10 fps=2.0 size= 100kB time=00:00:05.00 speed=2x");
        let cancel = AtomicBool::new(false);
        let mut seen = Vec::new();

        let outcome =
            run_with_progress(&mut command, Duration::from_secs(10), &cancel, |progress| {
                seen.push(progress)
            })
            .unwrap();

        assert!(outcome.success);
        assert_eq!(outcome.exit_code, Some(0));
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].time, Duration::from_secs(5));
        assert!((seen[0].percent - 0.5).abs() < 1e-9);
        assert!(outcome.stderr_tail.contains("time=00:00:05.00"));
    }

    #[test]
    fn run_with_progress_reports_failure() {
        let mut command = exit_command(3);
        let cancel = AtomicBool::new(false);

        let outcome =
            run_with_progress(&mut command, Duration::from_secs(10), &cancel, |_| {}).unwrap();

        assert!(!outcome.success);
        assert_eq!(outcome.exit_code, Some(3));
    }

    #[test]
    fn run_with_progress_honours_cancellation() {
        let cancel = AtomicBool::new(true);
        let mut command = sleep_command();
        let started = std::time::Instant::now();

        let outcome =
            run_with_progress(&mut command, Duration::from_secs(10), &cancel, |_| {}).unwrap();

        assert!(!outcome.success);
        assert!(
            started.elapsed() < Duration::from_secs(4),
            "cancellation should kill the child promptly"
        );
    }

    #[test]
    fn run_with_progress_can_cancel_from_the_progress_callback() {
        let cancel = AtomicBool::new(false);
        let mut command = echo_command("time=00:00:01.00 speed=1x");
        let mut calls = 0;

        let outcome = run_with_progress(&mut command, Duration::from_secs(10), &cancel, |_| {
            calls += 1;
            cancel.store(true, Ordering::SeqCst);
        })
        .unwrap();

        assert_eq!(calls, 1);
        // The process had already finished when the flag was set, so the
        // outcome reflects ffmpeg's exit status.
        assert!(outcome.exit_code.is_some());
    }
}

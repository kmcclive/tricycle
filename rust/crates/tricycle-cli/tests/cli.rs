//! End-to-end tests for the `tricycle` binary.
//!
//! Media inspection is faked with a captured ffprobe JSON document so the
//! tests never depend on ffmpeg/ffprobe being installed.

use std::fs;

use assert_cmd::Command;
use predicates::prelude::*;
use tempfile::TempDir;

const PROBE_JSON: &str = r#"
{
    "streams": [
        {
            "index": 0,
            "codec_name": "hevc",
            "codec_type": "video",
            "width": 1920,
            "height": 1080,
            "pix_fmt": "yuv420p10le",
            "avg_frame_rate": "24000/1001",
            "color_range": "tv",
            "color_space": "bt709",
            "color_transfer": "bt709",
            "color_primaries": "bt709"
        },
        {
            "index": 1,
            "codec_name": "dts",
            "codec_type": "audio",
            "channels": 6,
            "channel_layout": "5.1(side)",
            "sample_rate": "48000",
            "tags": { "language": "eng" }
        },
        {
            "index": 2,
            "codec_name": "subrip",
            "codec_type": "subtitle",
            "tags": { "language": "eng" }
        }
    ],
    "format": {
        "filename": "input.mkv",
        "format_name": "matroska,webm",
        "duration": "90.500000",
        "size": "1000"
    }
}
"#;

struct Fixture {
    root: TempDir,
}

impl Fixture {
    fn new() -> Self {
        let root = TempDir::new().unwrap();
        fs::write(root.path().join("input.mkv"), b"not really a video").unwrap();
        fs::write(root.path().join("probe.json"), PROBE_JSON).unwrap();
        Self { root }
    }

    fn input(&self) -> std::path::PathBuf {
        self.root.path().join("input.mkv")
    }

    fn probe_json(&self) -> std::path::PathBuf {
        self.root.path().join("probe.json")
    }

    fn output(&self) -> std::path::PathBuf {
        self.root.path().join("output.mkv")
    }

    fn queue(&self) -> std::path::PathBuf {
        self.root.path().join("queue.json")
    }
}

fn tricycle() -> Command {
    Command::cargo_bin("tricycle").expect("the tricycle binary should build")
}

fn plan<'a>(fixture: &'a Fixture, extra: &[&'a str]) -> Command {
    let mut command = tricycle();
    command
        .arg("plan")
        .arg(fixture.input())
        .arg("--output")
        .arg(fixture.output())
        .arg("--probe-json")
        .arg(fixture.probe_json());
    command.args(extra);
    command
}

#[test]
fn help_lists_every_subcommand() {
    tricycle().arg("--help").assert().success().stdout(
        predicate::str::contains("probe")
            .and(predicate::str::contains("plan"))
            .and(predicate::str::contains("convert"))
            .and(predicate::str::contains("crop"))
            .and(predicate::str::contains("queue")),
    );
}

#[test]
fn subcommands_have_help() {
    for subcommand in ["probe", "plan", "convert", "crop", "titles", "queue"] {
        tricycle().args([subcommand, "--help"]).assert().success();
    }
}

#[test]
fn titles_lists_dvd_titles() {
    let root = TempDir::new().unwrap();
    let video_ts = root.path().join("VIDEO_TS");
    fs::create_dir_all(&video_ts).unwrap();
    fs::write(video_ts.join("VTS_01_1.VOB"), b"part 1").unwrap();
    fs::write(video_ts.join("VTS_01_2.VOB"), b"part 2").unwrap();

    tricycle()
        .arg("titles")
        .arg(root.path())
        .assert()
        .success()
        .stdout(
            predicate::str::contains("01: DVD title 1")
                .and(predicate::str::contains("unknown"))
                .and(predicate::str::contains("0 chapter(s)")),
        );
}

#[test]
fn titles_json_output() {
    let root = TempDir::new().unwrap();
    let video_ts = root.path().join("VIDEO_TS");
    fs::create_dir_all(&video_ts).unwrap();
    fs::write(video_ts.join("VTS_03_1.VOB"), b"only").unwrap();

    let assert = tricycle()
        .args(["titles", "--json"])
        .arg(root.path())
        .assert()
        .success();

    let value: serde_json::Value =
        serde_json::from_slice(&assert.get_output().stdout).expect("valid JSON");
    let titles = value.as_array().unwrap();
    assert_eq!(titles.len(), 1);
    assert_eq!(titles[0]["id"], "03");
    assert_eq!(titles[0]["name"], "DVD title 3");
    assert_eq!(titles[0]["files"].as_array().unwrap().len(), 1);
    assert!(titles[0]["duration"].is_null());
    assert!(titles[0]["chapters"].as_array().unwrap().is_empty());
}

#[test]
fn titles_rejects_a_non_disc_folder() {
    let root = TempDir::new().unwrap();

    tricycle()
        .arg("titles")
        .arg(root.path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("not a DVD or Blu-ray disc"));
}

#[test]
fn crop_help_documents_its_options() {
    tricycle()
        .args(["crop", "--help"])
        .assert()
        .success()
        .stdout(
            predicate::str::contains("--ffmpeg")
                .and(predicate::str::contains("--json"))
                .and(predicate::str::contains("cropdetect")),
        );
}

#[test]
fn crop_json_reports_a_missing_ffmpeg() {
    let fixture = Fixture::new();

    tricycle()
        .arg("crop")
        .arg(fixture.input())
        .arg("--ffmpeg")
        .arg("tricycle-no-such-ffmpeg")
        .arg("--json")
        .assert()
        .failure()
        .stderr(predicate::str::contains("could not run ffmpeg"));
}

#[test]
fn convert_help_documents_progress() {
    tricycle()
        .args(["convert", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("--progress"));
}

#[test]
fn plan_prints_ffmpeg_arguments() {
    plan(&Fixture::new(), &[]).assert().success().stdout(
        predicate::str::starts_with("ffmpeg -hide_banner -y")
            .and(predicate::str::contains("-i"))
            .and(predicate::str::contains("-c:v libx264"))
            .and(predicate::str::contains("-crf 23"))
            .and(predicate::str::contains("-c:a:0 aac"))
            .and(predicate::str::contains("-f matroska")),
    );
}

#[test]
fn plan_applies_overrides_and_tags() {
    let fixture = Fixture::new();
    let assert = plan(
        &fixture,
        &[
            "--codec",
            "h265",
            "--quality",
            "20",
            "--bitrate",
            "4000",
            "--start",
            "00:00:10",
            "--end",
            "00:00:25",
            "--tag",
            "title=My Movie",
            "--tag",
            "year=2024",
        ],
    )
    .assert()
    .success();

    let output = String::from_utf8_lossy(&assert.get_output().stdout).to_string();

    assert!(output.contains("-c:v libx265"), "{output}");
    // Bitrate wins over quality.
    assert!(output.contains("-b:v 4000k"), "{output}");
    assert!(output.contains("-maxrate 4000k"), "{output}");
    assert!(output.contains("-bufsize 8000k"), "{output}");
    assert!(!output.contains("-crf"), "{output}");

    // -ss before -i, -t after -i.
    let ss = output.find("-ss 00:00:10.000").expect("start time");
    let input = output.find("-i ").expect("input");
    let duration = output.find("-t 00:00:15.000").expect("duration");
    assert!(ss < input, "{output}");
    assert!(input < duration, "{output}");

    // Title first.
    let title = output.find("-metadata title=My Movie").expect("title");
    let year = output.find("-metadata year=2024").expect("year");
    assert!(title < year, "{output}");
}

#[test]
fn plan_end_only_uses_to() {
    let fixture = Fixture::new();
    let assert = plan(&fixture, &["--end", "01:00"]).assert().success();
    let output = String::from_utf8_lossy(&assert.get_output().stdout).to_string();

    let input = output.find("-i ").expect("input");
    let to = output.find("-to 00:01:00.000").expect("-to");
    assert!(input < to, "{output}");
    assert!(!output.contains("-ss "), "{output}");
    assert!(!output.contains("-t "), "{output}");
}

#[test]
fn plan_json_is_machine_readable() {
    let fixture = Fixture::new();
    let assert = plan(&fixture, &["--json"]).assert().success();
    let stdout = String::from_utf8(assert.get_output().stdout.clone()).unwrap();
    let value: serde_json::Value = serde_json::from_str(&stdout).unwrap();

    assert_eq!(value["container"], "matroska");
    assert!(
        value["args"]
            .as_array()
            .unwrap()
            .iter()
            .any(|arg| arg == "-hide_banner")
    );
    assert!(
        value["args"]
            .as_array()
            .unwrap()
            .iter()
            .any(|arg| arg == "-i")
    );
    assert!(value["warnings"].as_array().unwrap().is_empty());
}

#[test]
fn plan_uses_builtin_template() {
    let fixture = Fixture::new();
    plan(&fixture, &["--template", "hdr-hevc"])
        .assert()
        .success()
        .stdout(
            predicate::str::contains("-c:v libx265")
                .and(predicate::str::contains("-preset slow"))
                .and(predicate::str::contains("-crf 20")),
        );
}

#[test]
fn plan_rejects_unknown_template() {
    let fixture = Fixture::new();
    plan(&fixture, &["--template", "does-not-exist"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("template not found"));
}

#[test]
fn plan_rejects_malformed_tag() {
    let fixture = Fixture::new();
    plan(&fixture, &["--tag", "nope"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("invalid tag"));
}

#[test]
fn plan_rejects_malformed_time() {
    let fixture = Fixture::new();
    plan(&fixture, &["--start", "1:75"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("invalid time"));
}

#[test]
fn plan_rejects_missing_source() {
    let fixture = Fixture::new();
    tricycle()
        .arg("plan")
        .arg(fixture.root.path().join("missing.mkv"))
        .arg("--output")
        .arg(fixture.output())
        .assert()
        .failure()
        .stderr(predicate::str::contains("does not exist"));
}

#[test]
fn plan_rejects_invalid_probe_json() {
    let fixture = Fixture::new();
    fs::write(fixture.probe_json(), "not json").unwrap();
    plan(&fixture, &[])
        .assert()
        .failure()
        .stderr(predicate::str::contains("invalid ffprobe JSON"));
}

#[test]
fn plan_without_probe_json_requires_ffprobe() {
    // ffprobe is not guaranteed to exist in the test environment: either it
    // succeeds (and prints a plan) or it fails with a probe error. The one
    // thing it must never do is panic.
    let fixture = Fixture::new();
    let output = tricycle()
        .arg("plan")
        .arg(fixture.input())
        .arg("--output")
        .arg(fixture.output())
        .output()
        .unwrap();

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success() || stderr.contains("ffprobe") || stderr.contains("probe"),
        "unexpected stderr: {stderr}"
    );
}

#[test]
fn plan_with_a_disc_title_concatenates_its_files() {
    let root = TempDir::new().unwrap();
    let video_ts = root.path().join("VIDEO_TS");
    fs::create_dir_all(&video_ts).unwrap();
    fs::write(video_ts.join("VTS_01_1.VOB"), b"part 1").unwrap();
    fs::write(video_ts.join("VTS_01_2.VOB"), b"part 2").unwrap();

    let fixture = Fixture::new();
    let assert = tricycle()
        .arg("plan")
        .arg(root.path())
        .arg("--output")
        .arg(fixture.output())
        .arg("--title")
        .arg("01")
        .arg("--probe-json")
        .arg(fixture.probe_json())
        .assert()
        .success();

    let stdout = String::from_utf8_lossy(&assert.get_output().stdout);
    assert!(stdout.contains("concat:"), "{stdout}");
    assert!(stdout.contains("VTS_01_1.VOB|"), "{stdout}");
    assert!(stdout.contains("VTS_01_2.VOB"), "{stdout}");
}

#[test]
fn plan_with_an_unknown_disc_title_fails() {
    let root = TempDir::new().unwrap();
    let video_ts = root.path().join("VIDEO_TS");
    fs::create_dir_all(&video_ts).unwrap();
    fs::write(video_ts.join("VTS_01_1.VOB"), b"part 1").unwrap();

    let fixture = Fixture::new();
    tricycle()
        .arg("plan")
        .arg(root.path())
        .arg("--output")
        .arg(fixture.output())
        .arg("--title")
        .arg("99")
        .arg("--probe-json")
        .arg(fixture.probe_json())
        .assert()
        .failure()
        .stderr(predicate::str::contains("disc title not found: 99"));
}

#[test]
fn queue_add_then_list() {
    let fixture = Fixture::new();

    tricycle()
        .arg("queue")
        .arg("--file")
        .arg(fixture.queue())
        .arg("add")
        .arg(fixture.input())
        .arg("--output")
        .arg(fixture.output())
        .arg("--probe-json")
        .arg(fixture.probe_json())
        .arg("--quality")
        .arg("21")
        .assert()
        .success()
        .stdout(predicate::str::contains("Added job"));

    assert!(fixture.queue().is_file());

    tricycle()
        .arg("queue")
        .arg("--file")
        .arg(fixture.queue())
        .arg("list")
        .assert()
        .success()
        .stdout(
            predicate::str::contains("input.mkv")
                .and(predicate::str::contains("Queued"))
                .and(predicate::str::contains("1 job(s)")),
        );
}

#[test]
fn queue_add_across_processes_uses_unique_ids() {
    let fixture = Fixture::new();
    let second_output = fixture.root.path().join("second.mkv");

    for output in [fixture.output(), second_output] {
        tricycle()
            .arg("queue")
            .arg("--file")
            .arg(fixture.queue())
            .arg("add")
            .arg(fixture.input())
            .arg("--output")
            .arg(output)
            .arg("--probe-json")
            .arg(fixture.probe_json())
            .assert()
            .success()
            .stdout(predicate::str::contains("Added job"));
    }

    let assert = tricycle()
        .arg("queue")
        .arg("--file")
        .arg(fixture.queue())
        .arg("list")
        .arg("--json")
        .assert()
        .success();

    let value: serde_json::Value =
        serde_json::from_slice(&assert.get_output().stdout).expect("valid queue JSON");
    let entries = value["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 2);

    let ids: Vec<u64> = entries
        .iter()
        .map(|entry| entry["job"]["id"].as_u64().unwrap())
        .collect();
    assert_ne!(ids[0], ids[1], "queue ids must be unique: {ids:?}");
}

#[test]
fn queue_list_empty_when_file_missing() {
    let fixture = Fixture::new();
    tricycle()
        .arg("queue")
        .arg("--file")
        .arg(fixture.root.path().join("missing.json"))
        .arg("list")
        .assert()
        .success()
        .stdout(predicate::str::contains("0 job(s)"));
}

#[test]
fn queue_list_json() {
    let fixture = Fixture::new();

    tricycle()
        .arg("queue")
        .arg("--file")
        .arg(fixture.queue())
        .arg("add")
        .arg(fixture.input())
        .arg("--output")
        .arg(fixture.output())
        .arg("--probe-json")
        .arg(fixture.probe_json())
        .assert()
        .success();

    let assert = tricycle()
        .arg("queue")
        .arg("--file")
        .arg(fixture.queue())
        .arg("list")
        .arg("--json")
        .assert()
        .success();

    let value: serde_json::Value =
        serde_json::from_slice(&assert.get_output().stdout).expect("valid queue JSON");
    assert_eq!(value["entries"].as_array().unwrap().len(), 1);
    assert_eq!(value["entries"][0]["status"], "queued");
}

#[test]
fn queue_rejects_corrupt_file() {
    let fixture = Fixture::new();
    fs::write(fixture.queue(), "{ broken").unwrap();

    tricycle()
        .arg("queue")
        .arg("--file")
        .arg(fixture.queue())
        .arg("list")
        .assert()
        .failure();
}

#[test]
fn convert_help_documents_ffmpeg_option() {
    tricycle()
        .args(["convert", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("--ffmpeg"));
}

#[test]
fn plan_exposes_wide_gamut_warning() {
    let fixture = Fixture::new();
    // Wide gamut primaries without any HDR transfer function.
    let wide_gamut = PROBE_JSON
        .replace(r#""color_transfer": "bt709","#, "")
        .replace(
            r#""color_primaries": "bt709""#,
            r#""color_primaries": "bt2020""#,
        );
    fs::write(fixture.probe_json(), wide_gamut).unwrap();

    let assert = plan(&fixture, &["--json"]).assert().success();
    let value: serde_json::Value =
        serde_json::from_slice(&assert.get_output().stdout).expect("valid JSON");

    let warnings = value["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 1);
    assert!(
        warnings[0].as_str().unwrap().contains("wide colour gamut"),
        "{warnings:?}"
    );

    // The default tone map setting kicks in for wide gamut SDR content.
    let args: Vec<&str> = value["args"]
        .as_array()
        .unwrap()
        .iter()
        .map(|arg| arg.as_str().unwrap())
        .collect();
    let filter = args[args.iter().position(|arg| *arg == "-vf").unwrap() + 1];
    assert!(filter.contains("tonemap="), "{filter}");
}

#[test]
fn probe_without_ffprobe_fails_gracefully() {
    // If ffprobe exists this inspects a bogus file; either way the process
    // must exit with an error rather than panic.
    let fixture = Fixture::new();
    let output = tricycle()
        .arg("probe")
        .arg(fixture.input())
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!stderr.is_empty());
    assert!(!stderr.contains("panicked"));
}

//! Disc title and chapter enumeration for Blu-ray (upstream issue #102) and
//! DVD (upstream issue #103).
//!
//! # Parsed subsets
//!
//! **Blu-ray** ([`DiscKind::BluRay`]): every `BDMV/PLAYLIST/*.mpls` file is
//! parsed. From each playlist we read the playlist section (play item clip ids
//! and in/out times) and the playlist mark section (mark type 1 = chapter,
//! with its timestamp). Times are 45 kHz ticks. The playlist duration is the
//! sum of `out_time - in_time` over the play items; each play item's clip id
//! maps to `BDMV/STREAM/<clip>.m2ts`. Sub-paths, angles, multi-clip play items
//! and extension data are ignored, and malformed playlists are skipped.
//!
//! **DVD** ([`DiscKind::Dvd`]): `VTS_NN_*.VOB` files are grouped by title set
//! (the `_0.VOB` menu file is ignored). From `VTS_NN_0.IFO` we read exactly
//! these fields: the `VTS_PGCIT` sector (offset `0xCC` of the VTSI management
//! table), the `nr_of_pgci_srp` header field, the first search pointer's
//! `pgc_start_byte`, and inside the first PGC its `nr_of_programs`,
//! `nr_of_cells`, `playback_time`, `program_map_offset`,
//! `cell_playback_offset`, the program map (program -> 1-based cell) and each
//! cell's `playback_time` (plus the angle-block flags used to avoid counting
//! angle cells twice). A chapter is a program; its start is the accumulated
//! playback time of the preceding cells. When the IFO is missing or not
//! parseable the title is still listed with no duration and no chapters.
//!
//! Nothing is guessed silently: unsupported or malformed data is either
//! skipped (Blu-ray playlists) or produces an unknown duration with no
//! chapters (DVD titles).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::media::duration_serde;
use crate::source::{DiscKind, SourceError};

/// A chapter marker inside a disc title.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chapter {
    #[serde(with = "duration_serde")]
    pub start: Duration,
    /// Human readable chapter name (e.g. `Chapter 3`).
    pub title: String,
}

/// One playable title on a disc, with the stream files that make it up.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscTitle {
    /// Stable identifier: the Blu-ray playlist stem (e.g. `00001`) or the
    /// two-digit DVD title-set number (e.g. `01`).
    pub id: String,
    /// Display name (e.g. `Blu-ray title 1`).
    pub name: String,
    /// Title stream files in playback order.
    pub files: Vec<PathBuf>,
    /// Total duration, when the disc metadata provides one.
    #[serde(default, with = "duration_serde::option")]
    pub duration: Option<Duration>,
    /// Chapter markers in playback order.
    #[serde(default)]
    pub chapters: Vec<Chapter>,
}

/// Enumerates the titles of a DVD or Blu-ray folder.
///
/// `disc_root` may be the disc root (containing `VIDEO_TS`/`BDMV`) or the
/// `VIDEO_TS`/`BDMV` directory itself. A folder that is neither returns
/// [`SourceError::NotADisc`].
pub fn enumerate_titles(disc_root: &Path) -> Result<Vec<DiscTitle>, SourceError> {
    match DiscKind::detect(disc_root) {
        Some(DiscKind::BluRay) => enumerate_bluray(disc_root),
        Some(DiscKind::Dvd) => enumerate_dvd(disc_root),
        None => Err(SourceError::NotADisc(disc_root.to_path_buf())),
    }
}

// ---------------------------------------------------------------------------
// Blu-ray (MPLS)
// ---------------------------------------------------------------------------

/// Blu-ray timestamps (playlist and marks) use 45 kHz ticks.
pub const MPLS_TICKS_PER_SECOND: u64 = 45_000;

/// Defensive upper bound for a single playlist's item/mark count.
const MAX_MPLS_ENTRIES: usize = 4096;

#[derive(Debug, Default, PartialEq, Eq)]
struct MplsPlaylist {
    play_items: Vec<MplsPlayItem>,
    marks: Vec<MplsMark>,
}

#[derive(Debug, PartialEq, Eq)]
struct MplsPlayItem {
    clip_id: String,
    in_time: u32,
    out_time: u32,
}

#[derive(Debug, PartialEq, Eq)]
struct MplsMark {
    mark_type: u8,
    time: u32,
}

impl MplsPlaylist {
    /// Sum of the play item durations.
    fn duration(&self) -> Duration {
        let ticks: u64 = self
            .play_items
            .iter()
            .map(|item| u64::from(item.out_time.saturating_sub(item.in_time)))
            .sum();
        ticks_to_duration(ticks)
    }

    /// Chapter marks (mark type 1) in file order.
    fn chapters(&self) -> Vec<Chapter> {
        self.marks
            .iter()
            .filter(|mark| mark.mark_type == 1)
            .enumerate()
            .map(|(index, mark)| Chapter {
                start: ticks_to_duration(u64::from(mark.time)),
                title: format!("Chapter {}", index + 1),
            })
            .collect()
    }
}

fn ticks_to_duration(ticks: u64) -> Duration {
    Duration::from_secs_f64(ticks as f64 / MPLS_TICKS_PER_SECOND as f64)
}

fn enumerate_bluray(root: &Path) -> Result<Vec<DiscTitle>, SourceError> {
    let bdmv = if is_named(root, "BDMV") {
        root.to_path_buf()
    } else {
        root.join("BDMV")
    };
    let playlist_directory = bdmv.join("PLAYLIST");
    let stream_directory = bdmv.join("STREAM");

    if !playlist_directory.is_dir() {
        return Ok(Vec::new());
    }

    let mut playlists: Vec<PathBuf> = std::fs::read_dir(&playlist_directory)
        .map_err(|source| SourceError::Io {
            path: playlist_directory.clone(),
            source,
        })?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| extension.eq_ignore_ascii_case("mpls"))
        })
        .collect();
    playlists.sort();

    let mut titles = Vec::new();

    for playlist in playlists {
        // A broken playlist must never abort the whole disc scan.
        let Ok(data) = std::fs::read(&playlist) else {
            continue;
        };
        let Some(parsed) = parse_mpls_bytes(&data) else {
            continue;
        };
        if parsed.play_items.is_empty() {
            continue;
        }

        let id = playlist
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("playlist")
            .to_string();

        let mut files: Vec<PathBuf> = Vec::new();
        for item in &parsed.play_items {
            let file = stream_directory.join(format!("{}.m2ts", item.clip_id));
            if !files.contains(&file) {
                files.push(file);
            }
        }

        titles.push(DiscTitle {
            name: format!("Blu-ray title {}", display_number(&id)),
            id,
            files,
            duration: Some(parsed.duration()),
            chapters: parsed.chapters(),
        });
    }

    Ok(titles)
}

/// `00001` -> `1`, keeps non-numeric ids unchanged.
fn display_number(id: &str) -> &str {
    let trimmed = id.trim_start_matches('0');
    if trimmed.is_empty() { id } else { trimmed }
}

/// Parses the subset of an MPLS playlist documented in the module docs.
fn parse_mpls_bytes(data: &[u8]) -> Option<MplsPlaylist> {
    let mut reader = ByteReader::new(data);

    if reader.bytes(4)? != b"MPLS" {
        return None;
    }
    reader.skip(4)?; // version

    let playlist_position = reader.u32()? as usize;
    let mark_position = reader.u32()? as usize;
    reader.skip(4)?; // extension data position

    let play_items = parse_play_items(&mut reader, playlist_position)?;
    let marks = parse_marks(&mut reader, mark_position).unwrap_or_default();

    Some(MplsPlaylist { play_items, marks })
}

fn parse_play_items(
    reader: &mut ByteReader<'_>,
    playlist_position: usize,
) -> Option<Vec<MplsPlayItem>> {
    reader.seek(playlist_position)?;
    reader.u32()?; // section length
    reader.skip(2)?; // reserved
    let count = reader.u16()? as usize;
    reader.u16()?; // sub-path count

    if count > MAX_MPLS_ENTRIES {
        return None;
    }

    let mut items = Vec::with_capacity(count);

    for _ in 0..count {
        let length = reader.u16()? as usize;
        let start = reader.position();

        let clip_id = String::from_utf8_lossy(reader.bytes(5)?).trim().to_string();
        reader.bytes(4)?; // codec id ("M2TS")
        reader.skip(2)?; // 11 reserved bits, multi-angle flag, connection condition
        reader.skip(1)?; // STC id
        let in_time = reader.u32()?;
        let out_time = reader.u32()?;

        // Skip whatever else the play item carries (UO mask, STN table ...).
        reader.seek(start.checked_add(length)?)?;

        if clip_id.is_empty() {
            return None;
        }
        items.push(MplsPlayItem {
            clip_id,
            in_time,
            out_time,
        });
    }

    Some(items)
}

fn parse_marks(reader: &mut ByteReader<'_>, mark_position: usize) -> Option<Vec<MplsMark>> {
    if mark_position == 0 {
        return Some(Vec::new());
    }

    reader.seek(mark_position)?;
    reader.u32()?; // section length
    let count = reader.u16()? as usize;

    if count > MAX_MPLS_ENTRIES {
        return None;
    }

    let mut marks = Vec::with_capacity(count);

    for _ in 0..count {
        reader.u8()?; // reserved
        let mark_type = reader.u8()?;
        reader.u16()?; // play item reference
        let time = reader.u32()?;
        reader.u16()?; // elementary stream pid
        reader.u32()?; // duration
        marks.push(MplsMark { mark_type, time });
    }

    Some(marks)
}

// ---------------------------------------------------------------------------
// DVD (VTS IFO)
// ---------------------------------------------------------------------------

const IFO_SECTOR_SIZE: usize = 2048;
/// `vts_pgcit` sector pointer inside `vtsi_mat_t` (`0xCC`).
const VTS_PGCIT_SECTOR_OFFSET: usize = 0xCC;
/// Size of a `pgc_t` up to its trailing offset fields.
const PGC_SIZE: usize = 236;
/// Size of a `cell_playback_t`.
const CELL_PLAYBACK_SIZE: usize = 24;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct IfoTitleInfo {
    duration: Option<Duration>,
    chapters: Vec<Chapter>,
}

fn enumerate_dvd(root: &Path) -> Result<Vec<DiscTitle>, SourceError> {
    let video_ts = if is_named(root, "VIDEO_TS") {
        root.to_path_buf()
    } else {
        root.join("VIDEO_TS")
    };

    let entries = read_directory_lowercase(&video_ts)?;

    let mut groups: BTreeMap<u32, Vec<(u32, PathBuf)>> = BTreeMap::new();
    for (name, path) in &entries {
        if let Some((title_set, vob_index)) = parse_vob_name(name) {
            if vob_index == 0 {
                // VTS_NN_0.VOB is the menu, not a title.
                continue;
            }
            groups
                .entry(title_set)
                .or_default()
                .push((vob_index, path.clone()));
        }
    }

    let mut titles = Vec::new();

    for (title_set, mut vobs) in groups {
        vobs.sort_by_key(|(index, _)| *index);
        let files: Vec<PathBuf> = vobs.into_iter().map(|(_, path)| path).collect();

        let ifo_name = format!("vts_{title_set:02}_0.ifo");
        let info = entries
            .get(&ifo_name)
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|data| parse_vts_ifo(&data));

        titles.push(DiscTitle {
            id: format!("{title_set:02}"),
            name: format!("DVD title {title_set}"),
            files,
            duration: info.as_ref().and_then(|info| info.duration),
            chapters: info.map(|info| info.chapters).unwrap_or_default(),
        });
    }

    Ok(titles)
}

/// `VTS_01_2.VOB` (case-insensitive) -> `(1, 2)`.
fn parse_vob_name(name: &str) -> Option<(u32, u32)> {
    let name = name.to_ascii_lowercase();
    let rest = name.strip_prefix("vts_")?;
    let (title_set, rest) = rest.split_once('_')?;
    let (vob_index, extension) = rest.rsplit_once('.')?;

    if extension != "vob" {
        return None;
    }

    Some((title_set.parse().ok()?, vob_index.parse().ok()?))
}

fn read_directory_lowercase(directory: &Path) -> Result<BTreeMap<String, PathBuf>, SourceError> {
    let mut entries = BTreeMap::new();

    for entry in std::fs::read_dir(directory).map_err(|source| SourceError::Io {
        path: directory.to_path_buf(),
        source,
    })? {
        let entry = entry.map_err(|source| SourceError::Io {
            path: directory.to_path_buf(),
            source,
        })?;
        let file_type = entry.file_type().map_err(|source| SourceError::Io {
            path: entry.path(),
            source,
        })?;
        if file_type.is_file() {
            entries.insert(
                entry.file_name().to_string_lossy().to_ascii_lowercase(),
                entry.path(),
            );
        }
    }

    Ok(entries)
}

/// Parses the documented subset of `VTS_NN_0.IFO`.
fn parse_vts_ifo(data: &[u8]) -> Option<IfoTitleInfo> {
    if data.len() < IFO_SECTOR_SIZE || data.get(..12)? != b"DVDVIDEO-VTS" {
        return None;
    }

    let pgcit = (u32_at(data, VTS_PGCIT_SECTOR_OFFSET)? as usize).checked_mul(IFO_SECTOR_SIZE)?;

    let pgci_count = u16_at(data, pgcit)? as usize;
    if pgci_count == 0 || pgci_count > 99 {
        return None;
    }

    // First search pointer: pgc_start_byte is a byte offset from the PGCIT.
    let pgc_start_byte = u32_at(data, pgcit.checked_add(8)?.checked_add(4)?)? as usize;
    let pgc = pgcit.checked_add(pgc_start_byte)?;
    if data.len() < pgc.checked_add(PGC_SIZE)? {
        return None;
    }

    let programs = *data.get(pgc.checked_add(2)?)? as usize;
    let cells = *data.get(pgc.checked_add(3)?)? as usize;
    if programs == 0 || cells == 0 || programs > 99 || cells > 99 {
        return None;
    }

    let playback_time = dvd_time_to_duration(data.get(pgc + 4..pgc + 8)?);

    let program_map_offset = u16_at(data, pgc.checked_add(230)?)? as usize;
    let cell_playback_offset = u16_at(data, pgc.checked_add(232)?)? as usize;

    let program_map = data.get(
        pgc.checked_add(program_map_offset)?
            ..pgc.checked_add(program_map_offset)?.checked_add(programs)?,
    )?;
    let cell_playback = pgc.checked_add(cell_playback_offset)?;

    // Start time of every cell, plus the summed duration.
    let mut cell_starts = Vec::with_capacity(cells);
    let mut elapsed = Duration::ZERO;
    for index in 0..cells {
        cell_starts.push(elapsed);
        let cell = data.get(
            cell_playback.checked_add(index * CELL_PLAYBACK_SIZE)?
                ..cell_playback.checked_add((index + 1) * CELL_PLAYBACK_SIZE)?,
        )?;
        if cell_counts_towards_duration(cell) {
            elapsed = elapsed.saturating_add(dvd_time_to_duration(&cell[4..8]).unwrap_or_default());
        }
    }

    let duration = playback_time
        .filter(|duration| !duration.is_zero())
        .or((!elapsed.is_zero()).then_some(elapsed));

    let mut chapters = Vec::with_capacity(programs);
    for (program, cell_number) in program_map.iter().enumerate() {
        let cell_number = *cell_number as usize;
        if cell_number == 0 || cell_number > cells {
            return None;
        }
        chapters.push(Chapter {
            start: cell_starts[cell_number - 1],
            title: format!("Chapter {}", program + 1),
        });
    }

    Some(IfoTitleInfo { duration, chapters })
}

/// Angle-block cells share one stretch of time; only the first cell of a
/// block counts. Bit layout follows the on-disc (big-endian) definition:
/// `block_mode` is the top two bits of the first byte, `block_type` the next
/// two.
fn cell_counts_towards_duration(cell: &[u8]) -> bool {
    const BLOCK_TYPE_ANGLE: u8 = 1;
    const BLOCK_MODE_FIRST_CELL: u8 = 1;

    let block_mode = (cell[0] >> 6) & 0x3;
    let block_type = (cell[0] >> 4) & 0x3;

    block_type != BLOCK_TYPE_ANGLE || block_mode == BLOCK_MODE_FIRST_CELL
}

/// Decodes a `dvd_time_t` (`hour`, `minute`, `second`, `frame_u`, all BCD).
fn dvd_time_to_duration(time: &[u8]) -> Option<Duration> {
    if time.len() < 4 {
        return None;
    }

    let hour = bcd(time[0])?;
    let minute = bcd(time[1])?;
    let second = bcd(time[2])?;

    let frame_rate = match time[3] & 0xC0 {
        0x40 => 25.0,
        0xC0 => 30.0,
        _ => 0.0,
    };
    let frames = bcd(time[3] & 0x3F).unwrap_or(0);

    let mut seconds = f64::from(hour * 3600 + minute * 60 + second);
    if frame_rate > 0.0 {
        seconds += f64::from(frames) / frame_rate;
    }

    Some(Duration::from_secs_f64(seconds))
}

/// Binary-coded decimal byte (`0x42` -> 42).
fn bcd(value: u8) -> Option<u32> {
    let high = value >> 4;
    let low = value & 0x0F;
    if high > 9 || low > 9 {
        return None;
    }
    Some(u32::from(high) * 10 + u32::from(low))
}

fn u16_at(data: &[u8], offset: usize) -> Option<u16> {
    let bytes = data.get(offset..offset.checked_add(2)?)?;
    Some(u16::from_be_bytes([bytes[0], bytes[1]]))
}

fn u32_at(data: &[u8], offset: usize) -> Option<u32> {
    let bytes = data.get(offset..offset.checked_add(4)?)?;
    Some(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn is_named(path: &Path, name: &str) -> bool {
    path.file_name()
        .is_some_and(|file_name| file_name.to_string_lossy().eq_ignore_ascii_case(name))
}

// ---------------------------------------------------------------------------
// Byte reader
// ---------------------------------------------------------------------------

/// Bounds-checked big-endian reader; every method returns `None` at EOF
/// instead of panicking.
struct ByteReader<'a> {
    data: &'a [u8],
    position: usize,
}

impl<'a> ByteReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, position: 0 }
    }

    fn position(&self) -> usize {
        self.position
    }

    fn seek(&mut self, position: usize) -> Option<()> {
        if position > self.data.len() {
            return None;
        }
        self.position = position;
        Some(())
    }

    fn bytes(&mut self, count: usize) -> Option<&'a [u8]> {
        let end = self.position.checked_add(count)?;
        let slice = self.data.get(self.position..end)?;
        self.position = end;
        Some(slice)
    }

    fn skip(&mut self, count: usize) -> Option<()> {
        self.bytes(count).map(|_| ())
    }

    fn u8(&mut self) -> Option<u8> {
        Some(*self.bytes(1)?.first()?)
    }

    fn u16(&mut self) -> Option<u16> {
        let bytes = self.bytes(2)?;
        Some(u16::from_be_bytes([bytes[0], bytes[1]]))
    }

    fn u32(&mut self) -> Option<u32> {
        let bytes = self.bytes(4)?;
        Some(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::TempDir;

    use super::*;

    const CHAPTER_MARK: u8 = 1;

    // ---- Blu-ray fixtures -------------------------------------------------

    /// Builds a minimal MPLS playlist with the given play items
    /// `(clip id, in_time, out_time)` and marks `(type, time)`, all in 45 kHz
    /// ticks.
    fn build_mpls(play_items: &[(&str, u32, u32)], marks: &[(u8, u32)]) -> Vec<u8> {
        let mut playlist = Vec::new();
        playlist.extend_from_slice(&[0, 0]); // reserved
        playlist.extend_from_slice(&(play_items.len() as u16).to_be_bytes());
        playlist.extend_from_slice(&0u16.to_be_bytes()); // sub-path count

        for (clip, in_time, out_time) in play_items {
            let mut item = Vec::new();
            item.extend_from_slice(clip.as_bytes());
            item.extend_from_slice(b"M2TS");
            item.extend_from_slice(&0u16.to_be_bytes()); // 11 reserved bits + flags
            item.push(0); // STC id
            item.extend_from_slice(&in_time.to_be_bytes());
            item.extend_from_slice(&out_time.to_be_bytes());
            item.extend_from_slice(&[0u8; 8]); // UO mask
            item.push(0); // random access flag + reserved
            item.push(0); // still mode
            item.extend_from_slice(&0u16.to_be_bytes()); // still time

            playlist.extend_from_slice(&(item.len() as u16).to_be_bytes());
            playlist.extend_from_slice(&item);
        }

        let mut mark_section = Vec::new();
        mark_section.extend_from_slice(&(marks.len() as u16).to_be_bytes());
        for (mark_type, time) in marks {
            mark_section.push(0); // reserved
            mark_section.push(*mark_type);
            mark_section.extend_from_slice(&0u16.to_be_bytes()); // play item ref
            mark_section.extend_from_slice(&time.to_be_bytes());
            mark_section.extend_from_slice(&0u16.to_be_bytes()); // pid
            mark_section.extend_from_slice(&0u32.to_be_bytes()); // duration
        }

        let playlist_position = 40u32;
        let mark_position = playlist_position + 4 + playlist.len() as u32;

        let mut data = Vec::new();
        data.extend_from_slice(b"MPLS0200");
        data.extend_from_slice(&playlist_position.to_be_bytes());
        data.extend_from_slice(&mark_position.to_be_bytes());
        data.extend_from_slice(&0u32.to_be_bytes()); // extension data position
        data.extend_from_slice(&[0u8; 20]); // reserved
        assert_eq!(data.len(), 40);
        data.extend_from_slice(&(playlist.len() as u32).to_be_bytes());
        data.extend_from_slice(&playlist);
        data.extend_from_slice(&(mark_section.len() as u32).to_be_bytes());
        data.extend_from_slice(&mark_section);

        data
    }

    fn bluray_fixture() -> TempDir {
        let root = TempDir::new().unwrap();
        let playlist = root.path().join("BDMV").join("PLAYLIST");
        let stream = root.path().join("BDMV").join("STREAM");
        fs::create_dir_all(&playlist).unwrap();
        fs::create_dir_all(&stream).unwrap();

        fs::write(stream.join("00000.m2ts"), b"first").unwrap();
        fs::write(stream.join("00002.m2ts"), b"second").unwrap();

        fs::write(
            playlist.join("00001.mpls"),
            build_mpls(
                &[
                    ("00000", 0, 45_000 * 60),
                    ("00002", 45_000 * 60, 45_000 * 90),
                ],
                &[
                    (CHAPTER_MARK, 0),
                    (2, 45_000 * 5), // not a chapter
                    (CHAPTER_MARK, 45_000 * 30),
                ],
            ),
        )
        .unwrap();

        root
    }

    #[test]
    fn enumerates_bluray_titles_with_chapters() {
        let root = bluray_fixture();
        let titles = enumerate_titles(root.path()).unwrap();

        assert_eq!(titles.len(), 1);
        let title = &titles[0];
        assert_eq!(title.id, "00001");
        assert_eq!(title.name, "Blu-ray title 1");
        assert_eq!(title.duration, Some(Duration::from_secs(90)));
        assert_eq!(
            title.files,
            vec![
                root.path().join("BDMV").join("STREAM").join("00000.m2ts"),
                root.path().join("BDMV").join("STREAM").join("00002.m2ts"),
            ]
        );
        assert_eq!(
            title.chapters,
            vec![
                Chapter {
                    start: Duration::ZERO,
                    title: "Chapter 1".into()
                },
                Chapter {
                    start: Duration::from_secs(30),
                    title: "Chapter 2".into()
                },
            ]
        );
    }

    #[test]
    fn bluray_files_follow_play_order_and_are_deduplicated() {
        let root = TempDir::new().unwrap();
        let playlist = root.path().join("BDMV").join("PLAYLIST");
        fs::create_dir_all(&playlist).unwrap();
        fs::write(
            playlist.join("00005.mpls"),
            build_mpls(
                &[("00002", 0, 100), ("00000", 100, 200), ("00002", 200, 300)],
                &[],
            ),
        )
        .unwrap();

        let titles = enumerate_titles(root.path()).unwrap();
        let names: Vec<String> = titles[0]
            .files
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["00002.m2ts", "00000.m2ts"]);
        assert!(titles[0].chapters.is_empty());
        assert_eq!(titles[0].name, "Blu-ray title 5");
    }

    #[test]
    fn sorts_bluray_playlists_by_name() {
        let root = TempDir::new().unwrap();
        let playlist = root.path().join("BDMV").join("PLAYLIST");
        fs::create_dir_all(&playlist).unwrap();
        fs::write(
            playlist.join("00002.mpls"),
            build_mpls(&[("00000", 0, 1)], &[]),
        )
        .unwrap();
        fs::write(
            playlist.join("00001.mpls"),
            build_mpls(&[("00000", 0, 1)], &[]),
        )
        .unwrap();

        let titles = enumerate_titles(root.path()).unwrap();
        let ids: Vec<&str> = titles.iter().map(|title| title.id.as_str()).collect();
        assert_eq!(ids, vec!["00001", "00002"]);
    }

    #[test]
    fn skips_malformed_and_truncated_playlists() {
        let root = TempDir::new().unwrap();
        let playlist = root.path().join("BDMV").join("PLAYLIST");
        fs::create_dir_all(&playlist).unwrap();

        let valid = build_mpls(&[("00000", 0, 45_000)], &[(CHAPTER_MARK, 0)]);
        fs::write(playlist.join("00001.mpls"), &valid).unwrap();
        fs::write(playlist.join("00002.mpls"), b"garbage file").unwrap();
        fs::write(playlist.join("00003.mpls"), &valid[..10]).unwrap();
        fs::write(playlist.join("00004.mpls"), b"MPLS0200").unwrap();
        // Absurd counts must not allocate or loop forever.
        let mut huge = valid.clone();
        huge[46..48].copy_from_slice(&u16::MAX.to_be_bytes());
        fs::write(playlist.join("00005.mpls"), huge).unwrap();

        let titles = enumerate_titles(root.path()).unwrap();
        assert_eq!(titles.len(), 1);
        assert_eq!(titles[0].id, "00001");
    }

    #[test]
    fn bluray_without_playlist_directory_has_no_titles() {
        let root = TempDir::new().unwrap();
        fs::create_dir_all(root.path().join("BDMV").join("STREAM")).unwrap();
        assert!(enumerate_titles(root.path()).unwrap().is_empty());
    }

    #[test]
    fn accepts_bdmv_directory_directly() {
        let root = bluray_fixture();
        let titles = enumerate_titles(&root.path().join("BDMV")).unwrap();
        assert_eq!(titles.len(), 1);
    }

    // ---- DVD fixtures -----------------------------------------------------

    /// Binary-coded decimal encoding for fixture timestamps.
    fn to_bcd(value: u8) -> u8 {
        (value / 10) << 4 | (value % 10)
    }

    /// Builds a minimal `VTS_NN_0.IFO` fixture with one PGC.
    fn build_vts_ifo(
        program_map: &[u8],
        cell_times: &[(u8, u8, u8)],
        pgc_time: (u8, u8, u8),
        angle_block: bool,
    ) -> Vec<u8> {
        let mut data = vec![0u8; IFO_SECTOR_SIZE * 3];
        data[..12].copy_from_slice(b"DVDVIDEO-VTS");
        data[VTS_PGCIT_SECTOR_OFFSET..VTS_PGCIT_SECTOR_OFFSET + 4]
            .copy_from_slice(&1u32.to_be_bytes()); // VTS_PGCIT at sector 1

        let pgcit = IFO_SECTOR_SIZE;
        data[pgcit..pgcit + 2].copy_from_slice(&1u16.to_be_bytes()); // nr_of_pgci_srp
        let srp = pgcit + 8;
        data[srp + 4..srp + 8].copy_from_slice(&16u32.to_be_bytes()); // pgc_start_byte

        let pgc = pgcit + 16;
        data[pgc + 2] = program_map.len() as u8; // nr_of_programs
        data[pgc + 3] = cell_times.len() as u8; // nr_of_cells
        data[pgc + 4] = to_bcd(pgc_time.0); // hour
        data[pgc + 5] = to_bcd(pgc_time.1); // minute
        data[pgc + 6] = to_bcd(pgc_time.2); // second
        data[pgc + 7] = 0x40; // 25 fps, frame 0

        let program_map_offset = PGC_SIZE as u16;
        let cell_playback_offset = PGC_SIZE as u16 + program_map.len() as u16;
        data[pgc + 230..pgc + 232].copy_from_slice(&program_map_offset.to_be_bytes());
        data[pgc + 232..pgc + 234].copy_from_slice(&cell_playback_offset.to_be_bytes());
        data[pgc + PGC_SIZE..pgc + PGC_SIZE + program_map.len()].copy_from_slice(program_map);

        let cells = pgc + cell_playback_offset as usize;
        for (index, (hour, minute, second)) in cell_times.iter().enumerate() {
            let cell = cells + index * CELL_PLAYBACK_SIZE;
            if angle_block {
                // Angle block: first cell then an in-block cell.
                data[cell] = if index == 0 { 0x50 } else { 0x90 };
            }
            data[cell + 4] = to_bcd(*hour);
            data[cell + 5] = to_bcd(*minute);
            data[cell + 6] = to_bcd(*second);
            data[cell + 7] = 0x40;
        }

        data
    }

    fn dvd_fixture(ifo: Option<Vec<u8>>) -> TempDir {
        let root = TempDir::new().unwrap();
        let video_ts = root.path().join("VIDEO_TS");
        fs::create_dir_all(&video_ts).unwrap();

        fs::write(video_ts.join("VTS_01_0.VOB"), b"menu").unwrap();
        fs::write(video_ts.join("VTS_01_1.VOB"), b"title 1 part 1").unwrap();
        fs::write(video_ts.join("VTS_01_2.VOB"), b"title 1 part 2").unwrap();
        fs::write(video_ts.join("VTS_02_1.VOB"), b"title 2").unwrap();
        fs::write(video_ts.join("VTS_02_3.VOB"), b"title 2 part 3").unwrap();
        fs::write(video_ts.join("VIDEO_TS.VOB"), b"first play").unwrap();
        fs::write(video_ts.join("notes.txt"), b"junk").unwrap();

        if let Some(ifo) = ifo {
            fs::write(video_ts.join("VTS_01_0.IFO"), ifo).unwrap();
        }

        root
    }

    #[test]
    fn groups_dvd_vobs_by_title_set() {
        let root = dvd_fixture(None);
        let titles = enumerate_titles(root.path()).unwrap();

        assert_eq!(titles.len(), 2);
        assert_eq!(titles[0].id, "01");
        assert_eq!(titles[0].name, "DVD title 1");
        let first: Vec<String> = titles[0]
            .files
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(first, vec!["VTS_01_1.VOB", "VTS_01_2.VOB"]);

        assert_eq!(titles[1].id, "02");
        let second: Vec<String> = titles[1]
            .files
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(second, vec!["VTS_02_1.VOB", "VTS_02_3.VOB"]);

        assert!(titles[0].duration.is_none());
        assert!(titles[0].chapters.is_empty());
    }

    #[test]
    fn reads_dvd_ifo_duration_and_chapters() {
        // Three cells of 10, 20 and 30 seconds; two programs starting at
        // cells 1 and 2; PGC time 1:30.
        let ifo = build_vts_ifo(
            &[1, 2],
            &[(0, 0, 10), (0, 0, 20), (0, 0, 30)],
            (0, 1, 30),
            false,
        );
        let root = dvd_fixture(Some(ifo));
        let titles = enumerate_titles(root.path()).unwrap();

        let title = titles.iter().find(|title| title.id == "01").unwrap();
        assert_eq!(title.duration, Some(Duration::from_secs(90)));
        assert_eq!(
            title.chapters,
            vec![
                Chapter {
                    start: Duration::ZERO,
                    title: "Chapter 1".into()
                },
                Chapter {
                    start: Duration::from_secs(10),
                    title: "Chapter 2".into()
                },
            ]
        );

        // Title set 2 has no IFO.
        let second = titles.iter().find(|title| title.id == "02").unwrap();
        assert!(second.duration.is_none());
    }

    #[test]
    fn angle_block_cells_are_not_counted_twice() {
        let ifo = build_vts_ifo(
            &[1, 3],
            &[(0, 0, 10), (0, 0, 20), (0, 0, 30)],
            (0, 1, 0),
            true,
        );
        let root = dvd_fixture(Some(ifo));
        let titles = enumerate_titles(root.path()).unwrap();

        let title = &titles[0];
        // Cell 2 belongs to the same angle block as cell 1, so chapter 2
        // starts after 10 seconds, not 30.
        assert_eq!(title.chapters[1].start, Duration::from_secs(10));
    }

    #[test]
    fn truncated_or_invalid_ifo_is_ignored() {
        let root = dvd_fixture(Some(b"DVDVIDEO-VTS".to_vec()));
        let titles = enumerate_titles(root.path()).unwrap();
        let title = titles.iter().find(|title| title.id == "01").unwrap();

        assert!(!title.files.is_empty());
        assert!(title.duration.is_none());
        assert!(title.chapters.is_empty());
    }

    #[test]
    fn accepts_video_ts_directory_directly() {
        let root = dvd_fixture(None);
        let titles = enumerate_titles(&root.path().join("VIDEO_TS")).unwrap();
        assert_eq!(titles.len(), 2);
    }

    #[test]
    fn rejects_non_disc_folders() {
        let root = TempDir::new().unwrap();
        let error = enumerate_titles(root.path()).unwrap_err();
        assert!(matches!(error, SourceError::NotADisc(_)));
        assert!(error.to_string().contains("not a DVD or Blu-ray disc"));
    }

    #[test]
    fn disc_title_roundtrips_through_json() {
        let title = DiscTitle {
            id: "00001".into(),
            name: "Blu-ray title 1".into(),
            files: vec![PathBuf::from("BDMV/STREAM/00000.m2ts")],
            duration: Some(Duration::from_millis(90_500)),
            chapters: vec![Chapter {
                start: Duration::from_millis(1_500),
                title: "Chapter 1".into(),
            }],
        };

        let json = serde_json::to_string(&title).unwrap();
        let parsed: DiscTitle = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, title);
    }

    #[test]
    fn dvd_time_decoding() {
        assert_eq!(
            dvd_time_to_duration(&[0x00, 0x01, 0x30, 0x40]),
            Some(Duration::from_secs(90))
        );
        // 30 fps, 15 frames.
        assert_eq!(
            dvd_time_to_duration(&[0, 0, 1, 0xC0 | 0x15]),
            Some(Duration::from_millis(1_500))
        );
        // Invalid BCD.
        assert_eq!(dvd_time_to_duration(&[0xAA, 0, 0, 0]), None);
        assert_eq!(bcd(0x42), Some(42));
        assert_eq!(bcd(0x4A), None);
    }

    #[test]
    fn parses_vob_names() {
        assert_eq!(parse_vob_name("vts_01_2.vob"), Some((1, 2)));
        assert_eq!(parse_vob_name("VTS_10_12.VOB"), Some((10, 12)));
        assert_eq!(parse_vob_name("vts_01_0.vob"), Some((1, 0)));
        assert_eq!(parse_vob_name("video_ts.vob"), None);
        assert_eq!(parse_vob_name("vts_01_2.mkv"), None);
        assert_eq!(parse_vob_name("vts_x_2.vob"), None);
    }
}

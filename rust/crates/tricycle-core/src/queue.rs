//! Ordered job queue with explicit state transitions.

use serde::{Deserialize, Serialize};

use crate::job::{JobId, JobStatus, TranscodeJob};

/// A job plus its queue state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QueuedJob {
    pub job: TranscodeJob,
    #[serde(default)]
    pub status: JobStatus,
    /// How many times the job has been started.
    #[serde(default)]
    pub attempts: u32,
}

impl QueuedJob {
    pub fn new(job: TranscodeJob) -> Self {
        Self {
            job,
            status: JobStatus::Queued,
            attempts: 0,
        }
    }

    pub fn id(&self) -> JobId {
        self.job.id
    }

    /// Whether the job is waiting to be picked up.
    pub fn is_pending(&self) -> bool {
        self.status == JobStatus::Queued
    }
}

/// A first-in-first-out queue of transcode jobs.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct JobQueue {
    #[serde(default)]
    entries: Vec<QueuedJob>,
}

impl JobQueue {
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends a job and returns its id.
    ///
    /// If the job's id is already used in this queue (which happens when a
    /// queue persisted by another process is loaded), the job gets a fresh
    /// unique id instead.
    pub fn push(&mut self, mut job: TranscodeJob) -> JobId {
        if self.entries.iter().any(|entry| entry.id() == job.id) {
            if let Some(max) = self.entries.iter().map(|entry| entry.id().value()).max() {
                JobId::observe(max);
            }
            job.id = JobId::next();
        }

        let id = job.id;
        self.entries.push(QueuedJob::new(job));
        id
    }

    /// Number of jobs in the queue, in any state.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Takes the next queued job, marks it running and returns a copy.
    ///
    /// Finished jobs are skipped, so calling this repeatedly drains the queue.
    // The name is part of the public API contract and is not meant as an
    // `Iterator` implementation.
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> Option<TranscodeJob> {
        let entry = self
            .entries
            .iter_mut()
            .find(|entry| entry.status == JobStatus::Queued)?;

        entry.status = JobStatus::Running;
        entry.attempts += 1;
        Some(entry.job.clone())
    }

    /// Marks a job completed.
    pub fn complete(&mut self, id: JobId) -> bool {
        self.transition(id, |status| {
            (!status.is_terminal()).then_some(JobStatus::Completed)
        })
    }

    /// Marks a job failed with a message.
    pub fn fail(&mut self, id: JobId, message: impl Into<String>) -> bool {
        let message = message.into();
        self.transition(id, move |status| {
            (!status.is_terminal()).then(|| JobStatus::Failed {
                message: message.clone(),
            })
        })
    }

    /// Marks a running or queued job cancelled.
    pub fn cancel(&mut self, id: JobId) -> bool {
        self.transition(id, |status| {
            (!status.is_terminal()).then_some(JobStatus::Cancelled)
        })
    }

    /// Puts a failed or cancelled job back in the queue.
    pub fn retry(&mut self, id: JobId) -> bool {
        self.transition(id, |status| match status {
            JobStatus::Failed { .. } | JobStatus::Cancelled => Some(JobStatus::Queued),
            _ => None,
        })
    }

    /// The status of a job.
    pub fn status(&self, id: JobId) -> Option<&JobStatus> {
        self.get(id).map(|entry| &entry.status)
    }

    /// Every entry, in insertion order.
    pub fn jobs(&self) -> &[QueuedJob] {
        &self.entries
    }

    /// Looks an entry up by id.
    pub fn get(&self, id: JobId) -> Option<&QueuedJob> {
        self.entries.iter().find(|entry| entry.id() == id)
    }

    /// Entries that have not been started yet.
    pub fn pending(&self) -> impl Iterator<Item = &QueuedJob> {
        self.entries.iter().filter(|entry| entry.is_pending())
    }

    /// Removes an entry and returns it.
    pub fn remove(&mut self, id: JobId) -> Option<QueuedJob> {
        let index = self.entries.iter().position(|entry| entry.id() == id)?;
        Some(self.entries.remove(index))
    }

    /// Number of entries in each lifecycle state (queued, running, completed,
    /// failed, cancelled).
    pub fn counts(&self) -> (usize, usize, usize, usize, usize) {
        let mut counts = (0, 0, 0, 0, 0);
        for entry in &self.entries {
            match entry.status {
                JobStatus::Queued => counts.0 += 1,
                JobStatus::Running => counts.1 += 1,
                JobStatus::Completed => counts.2 += 1,
                JobStatus::Failed { .. } => counts.3 += 1,
                JobStatus::Cancelled => counts.4 += 1,
            }
        }
        counts
    }

    fn transition(&mut self, id: JobId, map: impl FnOnce(&JobStatus) -> Option<JobStatus>) -> bool {
        let Some(entry) = self.entries.iter_mut().find(|entry| entry.id() == id) else {
            return false;
        };
        match map(&entry.status) {
            Some(status) => {
                entry.status = status;
                true
            }
            None => false,
        }
    }
}

impl Extend<TranscodeJob> for JobQueue {
    fn extend<T: IntoIterator<Item = TranscodeJob>>(&mut self, iter: T) {
        for job in iter {
            self.push(job);
        }
    }
}

impl FromIterator<TranscodeJob> for JobQueue {
    fn from_iter<T: IntoIterator<Item = TranscodeJob>>(iter: T) -> Self {
        let mut queue = Self::new();
        queue.extend(iter);
        queue
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Duration;

    use crate::config::{AudioConfig, ContainerFormat};
    use crate::media::{ColorInfo, DynamicRange, MediaInfo, VideoStreamInfo};

    use super::*;

    fn job(id: u64) -> TranscodeJob {
        let media = MediaInfo {
            path: PathBuf::from("input.mkv"),
            duration: Duration::from_secs(60),
            format_name: "matroska,webm".into(),
            size_bytes: 10,
            video: vec![VideoStreamInfo {
                index: 0,
                codec: "hevc".into(),
                width: 1920,
                height: 1080,
                storage_width: 1920,
                storage_height: 1080,
                frame_rate: 24.0,
                bit_depth: 10,
                pixel_format: Some("yuv420p10le".into()),
                dynamic_range: DynamicRange::Sdr,
                color: ColorInfo::default(),
            }],
            audio: vec![],
            subtitles: vec![],
        };

        let mut job = TranscodeJob::new("input.mkv", "output.mkv", media);
        job.id = JobId::from_raw(id);
        job.audio = vec![AudioConfig::copy(1)];
        assert_eq!(job.container(), ContainerFormat::Mkv);
        job
    }

    #[test]
    fn new_queue_is_empty() {
        let queue = JobQueue::new();
        assert!(queue.is_empty());
        assert_eq!(queue.len(), 0);
        assert!(queue.jobs().is_empty());
        assert_eq!(queue.counts(), (0, 0, 0, 0, 0));
    }

    #[test]
    fn push_keeps_order_and_ids() {
        let mut queue = JobQueue::new();
        assert_eq!(queue.push(job(1)), JobId::from_raw(1));
        queue.push(job(2));
        queue.push(job(3));

        assert_eq!(queue.len(), 3);
        assert!(!queue.is_empty());
        let ids: Vec<_> = queue.jobs().iter().map(QueuedJob::id).collect();
        assert_eq!(
            ids,
            vec![JobId::from_raw(1), JobId::from_raw(2), JobId::from_raw(3)]
        );
        assert_eq!(queue.counts(), (3, 0, 0, 0, 0));
    }

    #[test]
    fn next_marks_running_and_returns_jobs_in_order() {
        let mut queue = JobQueue::new();
        queue.push(job(1));
        queue.push(job(2));

        let first = queue.next().unwrap();
        assert_eq!(first.id, JobId::from_raw(1));
        assert_eq!(queue.status(first.id), Some(&JobStatus::Running));
        assert_eq!(queue.get(first.id).unwrap().attempts, 1);

        let second = queue.next().unwrap();
        assert_eq!(second.id, JobId::from_raw(2));

        assert!(queue.next().is_none());
        assert_eq!(queue.counts(), (0, 2, 0, 0, 0));
    }

    #[test]
    fn next_skips_finished_jobs() {
        let mut queue = JobQueue::new();
        queue.push(job(1));
        queue.push(job(2));
        queue.complete(JobId::from_raw(1));

        let next = queue.next().unwrap();
        assert_eq!(next.id, JobId::from_raw(2));
    }

    #[test]
    fn completion_and_failure_transitions() {
        let mut queue = JobQueue::new();
        queue.push(job(1));
        queue.push(job(2));
        queue.next().unwrap(); // 1 running
        queue.next().unwrap(); // 2 running

        assert!(queue.complete(JobId::from_raw(1)));
        assert_eq!(
            queue.status(JobId::from_raw(1)),
            Some(&JobStatus::Completed)
        );
        // A completed job cannot be completed again...
        assert!(!queue.complete(JobId::from_raw(1)));
        // ...or failed afterwards.
        assert!(!queue.fail(JobId::from_raw(1), "late"));

        assert!(queue.fail(JobId::from_raw(2), "ffmpeg exploded"));
        assert_eq!(
            queue.status(JobId::from_raw(2)),
            Some(&JobStatus::Failed {
                message: "ffmpeg exploded".into()
            })
        );
        assert_eq!(queue.counts(), (0, 0, 1, 1, 0));
    }

    #[test]
    fn retry_requeues_failed_and_cancelled_jobs_only() {
        let mut queue = JobQueue::new();
        queue.push(job(1));
        queue.push(job(2));
        queue.push(job(3));

        queue.fail(JobId::from_raw(1), "boom");
        queue.cancel(JobId::from_raw(2));
        queue.complete(JobId::from_raw(3));

        assert!(queue.retry(JobId::from_raw(1)));
        assert!(queue.retry(JobId::from_raw(2)));
        assert!(!queue.retry(JobId::from_raw(3)));
        assert_eq!(queue.status(JobId::from_raw(1)), Some(&JobStatus::Queued));
        assert_eq!(queue.status(JobId::from_raw(2)), Some(&JobStatus::Queued));

        // Retried jobs are picked up again and attempts accumulate.
        let retried = queue.next().unwrap();
        assert_eq!(retried.id, JobId::from_raw(1));
        assert_eq!(queue.get(retried.id).unwrap().attempts, 1);
    }

    #[test]
    fn unknown_ids_are_ignored() {
        let mut queue = JobQueue::new();
        queue.push(job(1));
        let unknown = JobId::from_raw(99);

        assert!(queue.status(unknown).is_none());
        assert!(queue.get(unknown).is_none());
        assert!(!queue.complete(unknown));
        assert!(!queue.fail(unknown, "x"));
        assert!(!queue.retry(unknown));
        assert!(queue.remove(unknown).is_none());
    }

    #[test]
    fn remove_takes_entries_out() {
        let mut queue = JobQueue::new();
        queue.push(job(1));
        queue.push(job(2));

        let removed = queue.remove(JobId::from_raw(1)).unwrap();
        assert_eq!(removed.id(), JobId::from_raw(1));
        assert_eq!(queue.len(), 1);
        assert_eq!(queue.jobs()[0].id(), JobId::from_raw(2));
    }

    #[test]
    fn pending_only_returns_queued_entries() {
        let mut queue = JobQueue::new();
        queue.push(job(1));
        queue.push(job(2));
        queue.next();

        let pending: Vec<_> = queue.pending().map(QueuedJob::id).collect();
        assert_eq!(pending, vec![JobId::from_raw(2)]);
    }

    #[test]
    fn push_reassigns_an_id_that_already_exists() {
        let mut queue = JobQueue::new();
        let first = queue.push(job(7));

        // Simulates a job created by a new process whose id counter restarted.
        let second = queue.push(job(7));

        assert_ne!(first, second);
        assert!(second.value() > first.value());
        assert_eq!(queue.len(), 2);
        assert_eq!(queue.jobs()[1].id(), second);
        assert_eq!(queue.status(second), Some(&JobStatus::Queued));
    }

    #[test]
    fn queue_roundtrips_through_json() {
        let mut queue = JobQueue::new();
        queue.push(job(1));
        queue.push(job(2));
        queue.next();
        queue.fail(JobId::from_raw(1), "boom");

        let json = serde_json::to_string_pretty(&queue).unwrap();
        let parsed: JobQueue = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, queue);
        assert_eq!(
            parsed.status(JobId::from_raw(1)),
            Some(&JobStatus::Failed {
                message: "boom".into()
            })
        );
    }

    #[test]
    fn collects_from_iterator() {
        let queue: JobQueue = vec![job(1), job(2)].into_iter().collect();
        assert_eq!(queue.len(), 2);
    }
}

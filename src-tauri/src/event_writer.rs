//! What writes the journal: the thread every change of it goes through.
use super::{
    write_records_stream, Change, ClearMark, ClearSources, FileCursors, Journal, JournalSnapshot,
    Reason, Record, RAW_PRUNE_FAILED, RAW_SAVE_FAILED, WRITE_FAILED,
};
use crate::{
    errors::code,
    event_raw::StoreWriter,
    storage::{self, AppError, Result},
};
use parking_lot::Mutex;
use std::{
    collections::{HashSet, VecDeque},
    path::{Path, PathBuf},
    sync::{mpsc, Arc},
    time::Duration,
};
use tokio::sync::{broadcast, oneshot};

pub(super) enum Job {
    Append(Box<Record>),
    Clear(Box<ClearSources>, oneshot::Sender<Result<()>>),
    Prune,
    IdlePrune,
    #[cfg(any(feature = "desktop", test))]
    NotificationAccepted(String),
}
/// What a batch of jobs changed that is not in the file yet.
#[derive(Default)]
struct Batch {
    /// Each row added, merged into or acknowledged as it is now, and whether
    /// it is to raise a notification.
    changes: Vec<(Option<Record>, bool)>,
    /// How many of them replace a line already in the file.
    superseded: usize,
    /// The rows whose raw errors were handed to the store and not lost since.
    saved_raw: Vec<String>,
    /// A raw error could not be saved.
    raw_failed: bool,
}
impl Batch {
    fn changed(&mut self, row: Record, notify: bool) {
        self.changes.push((Some(row), notify));
    }
}
/// What the journal's one writing thread holds. It alone writes the file and
/// the raw errors beside it, one job after another, and tells of each change
/// once that is done.
pub(super) struct Writer {
    pub path: PathBuf,
    pub journal: Arc<Mutex<Journal>>,
    pub raw: StoreWriter,
    /// The store may hold raw errors of rows the journal no longer has.
    pub raw_dirty: bool,
    pub cursors: Arc<Mutex<FileCursors>>,
    pub events: broadcast::Sender<Change>,
}
impl Writer {
    /// Retention also runs after a restart, before any job is taken.
    pub fn start(&mut self) {
        let startup = {
            let mut journal = self.journal.lock();
            (journal.error.is_none() && self.path.exists()).then(|| {
                let snapshot = journal.prepare_rewrite(&self.path, false);
                (snapshot, journal.retained_raw_ids())
            })
        };
        let Some((snapshot, retained)) = startup else {
            return;
        };
        let written = match &snapshot {
            Some(snapshot) => write_records_stream(&self.path, snapshot),
            None => Ok(()),
        };
        let pruned = match &written {
            Ok(()) => self.retain_raw(&retained),
            Err(_) => Ok(()),
        };
        self.raw.close();
        self.journal.lock().finish_write(written, pruned);
    }
    pub fn run(&mut self, receiver: mpsc::Receiver<Job>) {
        let mut pending = None;
        loop {
            let job = match pending.take() {
                Some(job) => job,
                None => match receiver.recv_timeout(Duration::from_secs(3600)) {
                    Ok(job) => job,
                    Err(mpsc::RecvTimeoutError::Timeout) => Job::IdlePrune,
                    Err(_) => break,
                },
            };
            match job {
                Job::Append(record) => {
                    let mut records = vec![*record];
                    while records.len() < 64 {
                        match receiver.try_recv() {
                            Ok(Job::Append(record)) => records.push(*record),
                            Ok(barrier) => {
                                pending = Some(barrier);
                                break;
                            }
                            Err(_) => break,
                        }
                    }
                    self.append(records);
                }
                Job::Clear(sources, tx) => {
                    let _ = tx.send(self.clear(*sources));
                }
                Job::Prune => self.prune(false),
                Job::IdlePrune => self.prune(true),
                #[cfg(any(feature = "desktop", test))]
                Job::NotificationAccepted(id) => self.notification_accepted(&id),
            }
        }
    }
    fn append(&mut self, records: Vec<Record>) {
        let mut batch = Batch::default();
        for record in records {
            self.add(record, &mut batch);
        }
        if !batch.saved_raw.is_empty() && self.raw.commit().is_err() {
            batch.raw_failed = true;
            self.lose_raw(&mut batch);
        }
        self.write(batch, false);
    }
    /// Merges `r` into the row it repeats, else makes a row of it. Only a row
    /// of its own keeps its raw error.
    fn add(&mut self, mut r: Record, batch: &mut Batch) {
        let raw = r.details.raw.take();
        if let Some(raw) = &raw {
            r.details.raw_error = Some(raw.reference(&r.id));
            // Only the list preview is shortened. Matching and the drawer read the attachment.
            for value in [
                &mut r.details.message,
                &mut r.details.upstream_code,
                &mut r.details.upstream_reason,
                &mut r.details.upstream_type,
                &mut r.details.parameter,
            ]
            .into_iter()
            .flatten()
            {
                *value = value.chars().take(512).collect();
            }
        }
        let notify = r.reason.notifiable(r.action);
        let raw = {
            let mut journal = self.journal.lock();
            resolve_cause_id(
                &mut r,
                &journal.aliases,
                journal.records.iter().map(Arc::as_ref),
            );
            if let Some(row) = journal.merge(&r) {
                batch.superseded += 1;
                return batch.changed(row, notify);
            }
            let Some(raw) = raw else {
                batch.changed(r.clone(), notify);
                return journal.push_record(Arc::new(r));
            };
            raw
        };
        let lost = self.raw.save_in_batch(&raw, &r.id).is_err();
        if lost {
            batch.raw_failed = true;
            // The rows before it lost theirs where the store gave up the lot.
            if !self.raw.in_transaction() && !batch.saved_raw.is_empty() {
                self.lose_raw(batch);
            }
            mark_raw_incomplete(&mut r);
        } else {
            batch.saved_raw.push(r.id.clone());
        }
        batch.changed(r.clone(), notify);
        let mut journal = self.journal.lock();
        if lost {
            journal.error = Some(RAW_SAVE_FAILED.into());
        }
        journal.push_record(Arc::new(r));
    }
    /// Marks the rows of `batch` whose raw errors did not reach the store
    /// after all.
    fn lose_raw(&self, batch: &mut Batch) {
        let lost: HashSet<String> = batch.saved_raw.drain(..).collect();
        let mut journal = self.journal.lock();
        journal.error = Some(RAW_SAVE_FAILED.into());
        for row in &mut journal.records {
            if lost.contains(&row.id) {
                mark_raw_incomplete(Arc::make_mut(row));
            }
        }
        for row in batch.changes.iter_mut().filter_map(|(row, _)| row.as_mut()) {
            if lost.contains(&row.id) {
                mark_raw_incomplete(row);
            }
        }
    }
    #[cfg(any(feature = "desktop", test))]
    fn notification_accepted(&mut self, id: &str) {
        let row = {
            let mut journal = self.journal.lock();
            let row = journal.records.iter_mut().find(|r| r.id == id);
            row.map(|row| {
                let row = Arc::make_mut(row);
                row.notified_at = storage::now_secs();
                row.clone()
            })
        };
        let batch = Batch {
            superseded: usize::from(row.is_some()),
            changes: vec![(row, false)],
            ..Batch::default()
        };
        self.write(batch, false);
    }
    /// Removes the rows whose time is over and the raw errors of rows that
    /// are gone. An `idle` round, which nobody asked for, is told of only
    /// where it wrote the file or something is or was wrong.
    fn prune(&mut self, idle: bool) {
        let mut journal = self.journal.lock();
        if journal.needs_write(&self.path) {
            drop(journal);
            let batch = Batch {
                changes: vec![(None, false)],
                ..Batch::default()
            };
            return self.write(batch, true);
        }
        let had_error = journal.error.is_some();
        if self.raw_dirty || had_error {
            if self.raw.retain(&journal.retained_raw_ids()).is_err() {
                journal.error = Some(RAW_PRUNE_FAILED.into());
            } else {
                self.raw_dirty = false;
                // The file needs no write and the raw errors match it, so the
                // failure is over.
                journal.error = None;
            }
        }
        self.raw.close();
        if !idle || had_error || journal.error.is_some() {
            self.tell(None, journal.error.clone(), false);
        }
    }
    fn clear(&mut self, sources: ClearSources) -> Result<()> {
        // Scans keep this lock until their discovered rows are added.
        // Clear therefore cannot race with an in-flight import.
        let cursors = self.cursors.clone();
        let mut cursors = cursors.lock();
        let read = cursors.keys().cloned().collect();
        let snapshot = JournalSnapshot {
            cleared: Some(Arc::new(ClearMark::here(read, sources))),
            records: Vec::new(),
        };
        let written = write_records_stream(&self.path, &snapshot);
        let pruned = if written.is_ok() {
            self.raw_dirty = true;
            self.retain_raw(&HashSet::new())
        } else {
            Ok(())
        };
        self.raw.close();
        let error = {
            let mut journal = self.journal.lock();
            if written.is_ok() {
                cursors.clear();
                *journal = Journal {
                    cleared: snapshot.cleared,
                    error: pruned.err().map(|_| RAW_PRUNE_FAILED.into()),
                    ..Journal::default()
                };
            } else {
                journal.finish_write(written.clone(), pruned);
            }
            journal.error.clone()
        };
        self.tell(None, error, false);
        written
    }
    /// Writes what `batch` changed and tells of it: at the end of the file,
    /// or with the whole file where that has to be written again. A merged or
    /// acknowledged row is written again at the end; reading keeps the last
    /// line of each id. To `prune` is to write the whole file or nothing.
    fn write(&mut self, batch: Batch, prune: bool) {
        let (snapshot, evicted, retained) = {
            let mut journal = self.journal.lock();
            journal.superseded += batch.superseded;
            let rewrite = if prune || journal.needs_rewrite(&self.path) {
                journal.prepare_rewrite_evicted(&self.path, !prune)
            } else {
                None
            };
            let (snapshot, evicted) = rewrite.unzip();
            let retained = (!batch.raw_failed && self.raw_dirty && (snapshot.is_some() || prune))
                .then(|| journal.retained_raw_ids());
            (snapshot, evicted.unwrap_or_default(), retained)
        };
        let written = match &snapshot {
            Some(snapshot) => write_records_stream(&self.path, snapshot),
            None if prune => Ok(()),
            None => {
                let rows = batch.changes.iter().filter_map(|(row, _)| row.as_ref());
                append_lines(&self.path, rows)
            }
        };
        let pruned = if written.is_err() {
            self.raw_dirty |= !batch.saved_raw.is_empty() || !evicted.is_empty();
            Ok(())
        } else if let Some(retained) = &retained {
            self.retain_raw(retained)
        } else if !evicted.is_empty() {
            let deleted = self.raw.delete_ids(&evicted);
            self.raw_dirty |= deleted.is_err();
            deleted
        } else {
            Ok(())
        };
        self.raw.close();
        // The whole file written and the raw errors kept being those of
        // its rows leaves nothing an earlier failure described. A raw
        // error this batch could not save is news, not settled.
        let settled = snapshot.is_some()
            && written.is_ok()
            && pruned.is_ok()
            && !self.raw_dirty
            && !batch.raw_failed;
        let error = {
            let mut journal = self.journal.lock();
            journal.finish_write(written, pruned);
            if settled {
                journal.error = None;
            }
            journal.error.clone()
        };
        for (record, notify) in batch.changes {
            self.tell(record, error.clone(), notify);
        }
    }
    fn retain_raw(&mut self, ids: &HashSet<String>) -> Result<()> {
        self.raw.retain(ids)?;
        self.raw_dirty = false;
        Ok(())
    }
    fn tell(&self, record: Option<Record>, error: Option<String>, notify: bool) {
        let _ = self.events.send(Change {
            record,
            error,
            notify,
        });
    }
}
fn mark_raw_incomplete(row: &mut Record) {
    if let Some(reference) = &mut row.details.raw_error {
        reference.incomplete = Some("错误原文保存失败".into());
    }
}
fn append_lines<'a>(path: &Path, rows: impl Iterator<Item = &'a Record>) -> Result<()> {
    use std::io::Write;
    let mut buf = Vec::new();
    for record in rows {
        serde_json::to_writer(&mut buf, record)
            .map_err(|_| AppError::new(code::LOG_WRITE, WRITE_FAILED))?;
        buf.push(b'\n');
    }
    if buf.is_empty() {
        return Ok(());
    }
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(path)
        .map_err(storage::io_error)?;
    file.write_all(&buf).map_err(storage::io_error)?;
    Ok(())
}
fn resolve_cause_id<'a, I>(r: &mut Record, aliases: &VecDeque<(String, String)>, records: I)
where
    I: DoubleEndedIterator<Item = &'a Record> + Clone,
{
    if let Some((_, target)) = aliases
        .iter()
        .rev()
        .find(|(id, _)| r.details.cause_id.as_ref() == Some(id))
    {
        r.details.cause_id = Some(target.clone());
    }
    if matches!(r.reason, Reason::CircuitOpen | Reason::FailoverExhausted)
        && r.details
            .cause_id
            .as_ref()
            .is_none_or(|id| !records.clone().any(|old| &old.id == id))
    {
        // A repeated cause may already have been merged into an earlier row.
        r.details.cause_id = records
            .rev()
            .find(|old| {
                !matches!(old.reason, Reason::CircuitOpen | Reason::FailoverExhausted)
                    && (r.reason != Reason::CircuitOpen
                        || old.details.counted_failure == Some(true))
                    && old.client_id == r.client_id
                    && old.provider_id == r.provider_id
                    && old.model == r.model
                    && old.status == r.status
                    && old.details.upstream_code == r.details.upstream_code
                    && old.details.upstream_reason == r.details.upstream_reason
                    && old.details.error_basis == r.details.error_basis
                    && old.details.quota_check == r.details.quota_check
                    && old.details.rpm_wait_reason == r.details.rpm_wait_reason
                    && old.details.local_code == r.details.local_code
                    && old.details.message == r.details.message
                    && old.details.phase == r.details.phase
            })
            .map(|cause| cause.id.clone());
    }
}

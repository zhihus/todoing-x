use super::{Store, StoreError};
use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{TransactionBehavior, params};
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SchedulerWindow {
    pub window_start: DateTime<Utc>,
    pub window_end: DateTime<Utc>,
    pub first_run: bool,
}

impl Store {
    /// Initializes scheduler state once and returns the unprocessed half-open recovery window.
    pub fn prepare_scheduler_tick(
        &self,
        now: DateTime<Utc>,
    ) -> Result<SchedulerWindow, StoreError> {
        let now_text = now.to_rfc3339_opts(SecondsFormat::Micros, true);
        let mut connection = self.connection()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute(
            "INSERT INTO scheduler_state(singleton_id, initialized_at, last_successful_tick_at, updated_at)
             VALUES (1, ?1, NULL, ?1)
             ON CONFLICT(singleton_id) DO NOTHING",
            params![now_text],
        )?;
        let state: (String, Option<String>) = transaction.query_row(
            "SELECT initialized_at, last_successful_tick_at
             FROM scheduler_state WHERE singleton_id=1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let start = state.1.as_deref().unwrap_or(&state.0);
        let window_start = DateTime::parse_from_rfc3339(start)
            .map_err(|_| StoreError::InvalidMetadata("scheduler_state.window_start".into()))?
            .with_timezone(&Utc);
        transaction.commit()?;
        Ok(SchedulerWindow {
            window_start,
            window_end: now,
            first_run: state.1.is_none(),
        })
    }

    /// Advances the watermark using compare-and-swap; stale concurrent windows are rejected.
    pub fn commit_scheduler_tick(
        &self,
        expected_window_start: DateTime<Utc>,
        completed_at: DateTime<Utc>,
    ) -> Result<bool, StoreError> {
        let expected = expected_window_start.to_rfc3339_opts(SecondsFormat::Micros, true);
        let completed = completed_at.to_rfc3339_opts(SecondsFormat::Micros, true);
        if completed < expected {
            return Err(StoreError::InvalidConfig(
                "scheduler watermark cannot move backwards".into(),
            ));
        }
        let connection = self.connection()?;
        let changed = connection.execute(
            "UPDATE scheduler_state
             SET last_successful_tick_at=?1, updated_at=?1
             WHERE singleton_id=1
               AND COALESCE(last_successful_tick_at, initialized_at)=?2
               AND initialized_at<=?1",
            params![completed, expected],
        )?;
        Ok(changed == 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::ProjectId;
    use std::sync::{Arc, Barrier};
    use tempfile::tempdir;

    fn store() -> Store {
        let root = tempdir().unwrap();
        let path = root.keep();
        Store::initialize(&path, ProjectId::new("scheduler-test").unwrap()).unwrap()
    }

    fn instant(value: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(value)
            .unwrap()
            .with_timezone(&Utc)
    }

    #[test]
    fn first_tick_uses_initialization_time_as_empty_baseline() {
        let store = store();
        let first = store
            .prepare_scheduler_tick(instant("2026-01-01T10:00:00Z"))
            .unwrap();
        assert!(first.first_run);
        assert_eq!(first.window_start, first.window_end);
        assert!(
            store
                .commit_scheduler_tick(first.window_start, first.window_end)
                .unwrap()
        );

        let next = store
            .prepare_scheduler_tick(instant("2026-01-01T10:05:00Z"))
            .unwrap();
        assert!(!next.first_run);
        assert_eq!(next.window_start, instant("2026-01-01T10:00:00Z"));
        assert_eq!(next.window_end, instant("2026-01-01T10:05:00Z"));
    }

    #[test]
    fn watermark_is_monotonic_and_only_one_concurrent_window_can_commit() {
        let store = store();
        let initial = instant("2026-01-01T10:00:00Z");
        let window = store.prepare_scheduler_tick(initial).unwrap();
        assert!(
            store
                .commit_scheduler_tick(window.window_start, initial)
                .unwrap()
        );

        let first = store
            .prepare_scheduler_tick(instant("2026-01-01T10:05:00Z"))
            .unwrap();
        let concurrent = store
            .prepare_scheduler_tick(instant("2026-01-01T10:06:00Z"))
            .unwrap();
        assert_eq!(first.window_start, concurrent.window_start);
        let first_store = store.clone();
        let concurrent_store = store.clone();
        let barrier = Arc::new(Barrier::new(3));
        let first_barrier = Arc::clone(&barrier);
        let concurrent_barrier = Arc::clone(&barrier);
        let first_commit = std::thread::spawn(move || {
            first_barrier.wait();
            first_store
                .commit_scheduler_tick(first.window_start, first.window_end)
                .unwrap()
        });
        let concurrent_commit = std::thread::spawn(move || {
            concurrent_barrier.wait();
            concurrent_store
                .commit_scheduler_tick(concurrent.window_start, concurrent.window_end)
                .unwrap()
        });
        barrier.wait();
        let first_committed = first_commit.join().unwrap();
        let concurrent_committed = concurrent_commit.join().unwrap();
        assert_ne!(first_committed, concurrent_committed);
        assert_eq!(first_committed as u8 + concurrent_committed as u8, 1);
        assert!(
            !store
                .commit_scheduler_tick(first.window_start, instant("2026-01-01T10:04:00Z"))
                .unwrap()
        );
    }
}

mod error;
mod group_repository;
mod lock;
mod store;
mod task_repository;

#[cfg(test)]
mod dependency_tests;
#[cfg(test)]
mod group_tests;
#[cfg(test)]
mod lock_tests;
#[cfg(test)]
mod status_workflow_tests;
#[cfg(test)]
mod task_history_tests;
#[cfg(test)]
mod task_repository_tests;
#[cfg(test)]
mod tests;

pub use error::{HintSurface, StoreError, task_locked_refusal_hint};
pub use group_repository::{
    Group, GroupInput, GroupLink, GroupMember, GroupRepository, GroupState, GroupStateStatus,
    GroupUpdate,
};
pub use lock::{Clock, LockGrant, LockStatus, SystemClock, TaskLockService, owner_id_for_root};
pub use store::{
    IntegrityReport, RestoreReport, SnapshotReport, SnapshotVerificationReport, Store,
};
pub use task_repository::{
    HistoryEntry, HistoryOutcome, NewTask, Task, TaskBaseline, TaskFieldChange, TaskRepository,
    TaskVersion, TaskVersionDiff,
};

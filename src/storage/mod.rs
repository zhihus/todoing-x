mod delivery_claim;
mod delivery_planner;
mod error;
mod group_repository;
mod lock;
mod recovery;
mod scheduler_state;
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

pub use delivery_claim::{
    DeliveryClaim, DeliveryClaimResult, DeliveryFailureClassification, DeliveryFailureResult,
};
pub use delivery_planner::DeliveryPlanResult;
pub use error::{HintSurface, StoreError, task_locked_refusal_hint};
pub use group_repository::{
    Group, GroupInput, GroupLink, GroupMember, GroupRepository, GroupState, GroupStateStatus,
    GroupUpdate,
};
pub use lock::{Clock, LockGrant, LockStatus, SystemClock, TaskLockService, owner_id_for_root};
pub use recovery::{RecoveryBatch, RecoveryBatchClaim, RecoveryClaimResult, RecoveryCommitResult};
pub use scheduler_state::SchedulerWindow;
pub use store::{
    IntegrityReport, RestoreReport, SnapshotReport, SnapshotVerificationReport, Store,
};
pub use task_repository::{
    ApiIdempotencyContext, DependencyState, HistoryEntry, HistoryOutcome, NewTask, Task,
    TaskBaseline, TaskFieldChange, TaskRepository, TaskVersion, TaskVersionDiff,
};

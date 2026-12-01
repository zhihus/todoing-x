mod delivery_claim;
mod delivery_planner;
mod error;
mod lock;
mod recovery;
mod scheduler_state;
mod store;
mod task_repository;

#[cfg(test)]
mod dependency_tests;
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
pub use error::StoreError;
pub use lock::{Clock, LockGrant, SystemClock, TaskLockService};
pub use recovery::{RecoveryBatch, RecoveryBatchClaim, RecoveryClaimResult, RecoveryCommitResult};
pub use scheduler_state::SchedulerWindow;
pub use store::{
    IntegrityReport, RestoreReport, SnapshotReport, SnapshotVerificationReport, Store,
};
pub use task_repository::{
    ApiIdempotencyContext, HistoryEntry, HistoryOutcome, NewTask, Task, TaskBaseline, TaskFieldChange, TaskRepository,
    TaskVersion, TaskVersionDiff,
};

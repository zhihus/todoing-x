use super::{Clock, TaskLockService};
use crate::{
    config::ProjectConfig,
    domain::{ActorContext, ActorId, ProjectId, TaskId},
    storage::{Store, StoreError},
};
use std::sync::{
    Arc,
    atomic::{AtomicI64, Ordering},
};
use tempfile::tempdir;

#[derive(Clone)]
struct ManualClock(Arc<AtomicI64>);
impl ManualClock {
    fn new(now: i64) -> Self {
        Self(Arc::new(AtomicI64::new(now)))
    }
    fn advance(&self, millis: i64) {
        self.0.fetch_add(millis, Ordering::SeqCst);
    }
}
impl Clock for ManualClock {
    fn now_millis(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}
fn actor() -> ActorContext {
    ActorContext::new(ActorId::new("agent:lock-tests").unwrap())
}
fn setup() -> (
    tempfile::TempDir,
    Store,
    TaskLockService,
    ManualClock,
    TaskId,
) {
    let root = tempdir().unwrap();
    let store = Store::initialize(root.path(), ProjectId::new("lock-tests").unwrap()).unwrap();
    store
        .connection()
        .unwrap()
        .execute(
            "INSERT INTO tasks(title, status_id, created_at, updated_at)
         VALUES ('locked task', 'todo', '2026-11-21T00:00:00Z', '2026-11-21T00:00:00Z')",
            [],
        )
        .unwrap();
    let clock = ManualClock::new(1_000_000);
    let service = TaskLockService::with_clock(
        store.clone(),
        ProjectConfig::default(),
        Arc::new(clock.clone()),
    )
    .unwrap();
    (root, store, service, clock, TaskId::new(1).unwrap())
}

#[test]
fn acquire_returns_one_time_token_and_persists_only_its_hash() {
    let (_root, store, service, _clock, task_id) = setup();
    let grant = service.acquire(task_id, "session-a", &actor()).unwrap();
    assert_eq!(grant.task_id, task_id);
    assert_eq!(grant.owner_id, "session-a");
    assert_eq!(grant.token.len(), 64);
    assert_eq!(grant.fencing_generation, 1);
    let hash: Vec<u8> = store
        .connection()
        .unwrap()
        .query_row(
            "SELECT token_hash FROM task_locks WHERE task_id = 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(hash.len(), 32);
    assert_ne!(hex::encode(hash), grant.token);
}

#[test]
fn active_lock_cannot_be_acquired_by_another_owner() {
    let (_root, _store, service, _clock, task_id) = setup();
    service.acquire(task_id, "session-a", &actor()).unwrap();
    assert!(matches!(
        service.acquire(task_id, "session-b", &actor()),
        Err(StoreError::TaskLocked)
    ));
}

#[test]
fn acquire_reports_expired_lock_and_never_takes_it_over_implicitly() {
    let (_root, _store, service, clock, task_id) = setup();
    let first = service.acquire(task_id, "session-a", &actor()).unwrap();

    clock.advance(300_001);
    assert!(matches!(
        service.acquire(task_id, "session-b", &actor()),
        Err(StoreError::TaskLocked)
    ));

    clock.advance(60_000);
    assert!(matches!(
        service.acquire(task_id, "session-b", &actor()),
        Err(StoreError::TaskLocked)
    ));

    let recovered = service.recover(task_id, "session-b", &actor()).unwrap();
    assert_eq!(recovered.fencing_generation, first.fencing_generation + 1);
}

#[test]
fn heartbeat_renews_only_the_current_valid_owner() {
    let (_root, _store, service, clock, task_id) = setup();
    let grant = service.acquire(task_id, "session-a", &actor()).unwrap();
    let old_expiry = grant.expires_at;
    clock.advance(30_000);
    let renewed = service.heartbeat(&grant, &actor()).unwrap();
    assert_eq!(renewed.fencing_generation, grant.fencing_generation);
    assert!(renewed.expires_at > old_expiry);
    assert_eq!(renewed.heartbeat_at, clock.now_millis());
}

#[test]
fn release_retains_generation_and_next_acquisition_increments_it() {
    let (_root, _store, service, _clock, task_id) = setup();
    let first = service.acquire(task_id, "session-a", &actor()).unwrap();
    service.release(&first, &actor()).unwrap();
    let second = service.acquire(task_id, "session-b", &actor()).unwrap();
    assert_eq!(second.fencing_generation, first.fencing_generation + 1);
}

#[test]
fn recovery_requires_expiry_and_grace_and_fences_the_previous_owner() {
    let (_root, _store, service, clock, task_id) = setup();
    let first = service.acquire(task_id, "session-a", &actor()).unwrap();
    assert!(matches!(
        service.recover(task_id, "session-b", &actor()),
        Err(StoreError::TaskLocked)
    ));
    clock.advance(300_001);
    assert!(matches!(
        service.recover(task_id, "session-b", &actor()),
        Err(StoreError::LockExpired)
    ));
    clock.advance(60_000);
    let recovered = service.recover(task_id, "session-b", &actor()).unwrap();
    assert_eq!(recovered.fencing_generation, first.fencing_generation + 1);
    assert!(matches!(
        service.heartbeat(&first, &actor()),
        Err(StoreError::StaleLock)
    ));
    service.heartbeat(&recovered, &actor()).unwrap();
}

#[test]
fn expired_owner_cannot_renew_during_recovery_grace() {
    let (_root, _store, service, clock, task_id) = setup();
    let grant = service.acquire(task_id, "session-a", &actor()).unwrap();
    clock.advance(300_001);
    assert!(matches!(
        service.heartbeat(&grant, &actor()),
        Err(StoreError::LockExpired)
    ));
}

#[test]
fn lock_operations_are_recorded_with_fencing_generation() {
    let (_root, store, service, _clock, task_id) = setup();
    let grant = service.acquire(task_id, "session-a", &actor()).unwrap();
    service.heartbeat(&grant, &actor()).unwrap();
    service.release(&grant, &actor()).unwrap();
    let count: i64 = store.connection().unwrap().query_row(
        "SELECT COUNT(*) FROM operation_history
         WHERE task_id = 1 AND operation IN ('task.lock.acquire','task.lock.heartbeat','task.lock.release')
           AND fencing_generation = 1 AND outcome = 'succeeded'",
        [], |row| row.get(0)
    ).unwrap();
    assert_eq!(count, 3);
}

#[test]
fn lock_owner_id_must_be_nonempty_and_bounded() {
    let (_root, _store, service, _clock, task_id) = setup();
    assert!(service.acquire(task_id, " ", &actor()).is_err());
    assert!(
        service
            .acquire(task_id, &"x".repeat(129), &actor())
            .is_err()
    );
}

fn fixture_task(title: &str) -> crate::storage::NewTask {
    crate::storage::NewTask {
        title: title.into(),
        status_id: crate::domain::StatusId::new("todo").unwrap(),
        outcome: None,
        body: String::new(),
        labels: vec![],
        commit_refs: vec![],
        cancel_reason: None,
    }
}

#[test]
fn repository_serves_reads_and_blocks_writes_while_task_is_locked() {
    use crate::storage::{LockGrant, TaskRepository};

    let (_root, store, _service, _clock, _raw_task) = setup();
    let repository = TaskRepository::new(store, ProjectConfig::default()).unwrap();
    let actor = actor();
    let locked = repository
        .create(fixture_task("locked task"), &actor)
        .unwrap();
    let dependency = repository
        .create(fixture_task("dependency task"), &actor)
        .unwrap();
    repository
        .add_dependency(locked.id, dependency.id, &actor)
        .unwrap();
    let original = repository.get(locked.id).unwrap();

    let service = repository.lock_service().unwrap();
    let grant = service.acquire(locked.id, "session-owner", &actor).unwrap();
    let owner_repository = repository.with_lock_grant(&grant);

    // Owner-side fixture writes keep working under the lock credential.
    owner_repository
        .external_reference_add(locked.id, "issue", "locked-1", "tracks", "task", &actor)
        .unwrap();
    owner_repository
        .review_add(
            locked.id,
            "locked-review",
            1,
            "reviewer",
            "approved",
            &[],
            &actor,
        )
        .unwrap();
    owner_repository
        .approve_baseline(locked.id, 1, &actor)
        .unwrap();

    // A foreign repository (no credential) reads everything despite the lock,
    // matching the owner's view of the task.
    assert_eq!(
        repository.get(locked.id).unwrap(),
        owner_repository.get(locked.id).unwrap()
    );
    assert!(
        repository
            .list()
            .unwrap()
            .iter()
            .any(|task| task.id == locked.id)
    );
    // create, dependency add, external reference add, review add.
    assert_eq!(repository.list_versions(locked.id).unwrap().len(), 4);
    assert!(repository.get_version(locked.id, 1).is_ok());
    assert!(!repository.get_history(locked.id).unwrap().is_empty());
    assert!(repository.get_baseline(locked.id).unwrap().is_some());
    assert!(
        repository
            .get_store_history()
            .unwrap()
            .iter()
            .any(|entry| entry.task_id == Some(locked.id))
    );
    assert_eq!(
        repository
            .external_reference_list(locked.id, false)
            .unwrap()["references"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        repository.review_list(locked.id, None, None).unwrap()["reviews"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let states = repository.list_dependency_states(locked.id).unwrap();
    assert_eq!(states.len(), 1);
    assert_eq!(states[0].task_id, dependency.id);
    assert!(!states[0].locked);

    // A lock credential supplied to a read is ignored: a foreign or stale
    // credential must not turn reads into stale_lock/lock_expired errors.
    let stale_repository = repository.with_lock_grant(&LockGrant {
        task_id: locked.id,
        owner_id: "stale-owner".into(),
        token: "stale-token".into(),
        fencing_generation: 99,
        acquired_at: 0,
        heartbeat_at: 0,
        expires_at: 0,
    });
    assert!(stale_repository.get(locked.id).is_ok());
    assert!(stale_repository.list_dependency_states(locked.id).is_ok());
    assert!(stale_repository.review_list(locked.id, None, None).is_ok());

    // Writes without the owner credential stay locked.
    let mut changed = original.clone();
    changed.title = "changed by foreign client".into();
    assert!(matches!(
        repository.update(&changed, &actor),
        Err(StoreError::TaskLocked)
    ));
    assert!(matches!(
        repository.complete(locked.id, &actor),
        Err(StoreError::TaskLocked)
    ));
    assert!(matches!(
        repository.add_dependency(locked.id, TaskId::new(2).unwrap(), &actor),
        Err(StoreError::TaskLocked)
    ));
    assert!(matches!(
        repository.approve_baseline(locked.id, 1, &actor),
        Err(StoreError::TaskLocked)
    ));
    assert!(matches!(
        repository.review_add(
            locked.id,
            "foreign-review",
            1,
            "reviewer",
            "approved",
            &[],
            &actor
        ),
        Err(StoreError::TaskLocked)
    ));
    assert!(matches!(
        repository.external_reference_add(
            locked.id,
            "issue",
            "foreign-1",
            "tracks",
            "task",
            &actor
        ),
        Err(StoreError::TaskLocked)
    ));

    // The owner path still works.
    let mut changed = owner_repository.get(locked.id).unwrap();
    changed.title = "changed by owner".into();
    assert_eq!(
        owner_repository.update(&changed, &actor).unwrap().title,
        "changed by owner"
    );
}

#[test]
fn dependency_locked_flag_follows_active_lock_row_and_keeps_real_fields() {
    use crate::storage::TaskRepository;

    let (_root, store, service, clock, _raw_task) = setup();
    let repository = TaskRepository::new(store, ProjectConfig::default()).unwrap();
    let actor = actor();
    let dependent = repository
        .create(fixture_task("dependent"), &actor)
        .unwrap();
    let prerequisite = repository
        .create(fixture_task("prerequisite"), &actor)
        .unwrap();
    repository
        .add_dependency(dependent.id, prerequisite.id, &actor)
        .unwrap();

    let owner = ActorContext::new(ActorId::new("agent:lock-owner").unwrap());
    service
        .acquire(prerequisite.id, "dependency-owner", &owner)
        .unwrap();

    // An active foreign lock flags the dependency without hiding its fields.
    let states = repository.list_dependency_states(dependent.id).unwrap();
    let state = states
        .iter()
        .find(|state| state.task_id == prerequisite.id)
        .unwrap();
    assert!(state.locked);
    assert_eq!(state.status_id.as_ref().unwrap().as_str(), "todo");
    assert_eq!(state.outcome, None);
    assert_eq!(state.archived, Some(false));

    // The flag follows the lock row, not its expiry: an expired-but-active
    // lock still reports locked while every read keeps succeeding.
    clock.advance(300_001);
    let states = repository.list_dependency_states(dependent.id).unwrap();
    let state = states
        .iter()
        .find(|state| state.task_id == prerequisite.id)
        .unwrap();
    assert!(state.locked);
    assert_eq!(state.status_id.as_ref().unwrap().as_str(), "todo");
    assert!(repository.get(prerequisite.id).is_ok());
}

#[test]
fn check_lock_access_distinguishes_same_client_without_credential() {
    use super::lock::{LockCredential, check_lock_access};

    let (_root, store, service, _clock, task_id) = setup();
    let grant = service.acquire(task_id, "session-owner", &actor()).unwrap();
    let connection = store.connection().unwrap();
    let now = 1_000_000;

    // Same client without a credential: missing credential, not a foreign lock.
    assert!(matches!(
        check_lock_access(&connection, task_id, None, Some("session-owner"), now),
        Err(StoreError::LockCredentialRequired)
    ));
    // A different client (or no requester identity) stays a plain foreign lock.
    assert!(matches!(
        check_lock_access(&connection, task_id, None, Some("session-other"), now),
        Err(StoreError::TaskLocked)
    ));
    assert!(matches!(
        check_lock_access(&connection, task_id, None, None, now),
        Err(StoreError::TaskLocked)
    ));
    // The owner with its credential keeps succeeding.
    let credential = LockCredential::from(&grant);
    assert_eq!(
        check_lock_access(
            &connection,
            task_id,
            Some(&credential),
            Some("session-owner"),
            now
        )
        .unwrap(),
        Some(grant.fencing_generation)
    );
}

#[test]
fn repository_local_owner_id_reports_missing_credential_not_foreign_lock() {
    use crate::storage::TaskRepository;

    let (_root, store, service, _clock, _raw_task) = setup();
    let repository = TaskRepository::new(store, ProjectConfig::default()).unwrap();
    let actor = actor();
    let task = repository
        .create(fixture_task("locked task"), &actor)
        .unwrap();
    service.acquire(task.id, "session-owner", &actor).unwrap();

    // Same client identity without a credential: the write says the credential
    // is missing instead of blaming another client.
    let same_client = repository.clone().with_local_owner_id("session-owner");
    assert!(matches!(
        same_client.set_status(
            task.id,
            crate::domain::StatusId::new("in_progress").unwrap(),
            None,
            &actor
        ),
        Err(StoreError::LockCredentialRequired)
    ));
    // A different identity keeps the plain foreign-lock error.
    let foreign = repository.clone().with_local_owner_id("session-foreign");
    assert!(matches!(
        foreign.set_status(
            task.id,
            crate::domain::StatusId::new("in_progress").unwrap(),
            None,
            &actor
        ),
        Err(StoreError::TaskLocked)
    ));
}

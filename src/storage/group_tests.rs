use super::{
    GroupInput, GroupRepository, GroupStateStatus, GroupUpdate, Store, StoreError, TaskRepository,
};
use crate::{
    config::ProjectConfig,
    config::StatusDefinition,
    domain::{ActorContext, ActorId, ProjectId, StatusId, TaskOutcome},
};
use tempfile::tempdir;

fn actor() -> ActorContext {
    ActorContext::new(ActorId::new("agent:group-tests").unwrap())
}

fn fixture() -> (tempfile::TempDir, Store, TaskRepository, GroupRepository) {
    let root = tempdir().unwrap();
    let store = Store::initialize(root.path(), ProjectId::new("group-tests").unwrap()).unwrap();
    // A cancelled-outcome status is required for the cancel synonym to land
    // anywhere (D4); the default config has none.
    let mut config = ProjectConfig::default();
    config.statuses.push(StatusDefinition::with_outcome(
        "cancelled",
        "Cancelled",
        TaskOutcome::Cancelled,
    ));
    let tasks = TaskRepository::new(store.clone(), config.clone()).unwrap();
    let groups = GroupRepository::new(store.clone(), config).unwrap();
    (root, store, tasks, groups)
}

fn new_task(title: &str) -> crate::storage::NewTask {
    crate::storage::NewTask {
        title: title.into(),
        status_id: StatusId::new("todo").unwrap(),
        outcome: None,
        body: String::new(),
        labels: vec![],
        commit_refs: vec![],
        cancel_reason: None,
    }
}

fn input(id: &str) -> GroupInput {
    GroupInput {
        id: id.into(),
        title: format!("Group {id}"),
        goal: format!("Goal of {id}"),
        done_when: format!("Done means {id}"),
    }
}

fn history_rows(store: &Store) -> Vec<(String, String, Option<String>, Option<String>)> {
    let connection = store.connection().unwrap();
    let mut statement = connection
        .prepare(
            "SELECT operation, outcome, error_code, details_json FROM operation_history
             WHERE task_id IS NULL ORDER BY event_id",
        )
        .unwrap();
    statement
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap()
}

fn positions(group: &super::Group) -> Vec<(i64, i64)> {
    group
        .members
        .iter()
        .map(|member| (member.task_id, member.position))
        .collect()
}

// 2.1 create/read

#[test]
fn create_get_and_list_round_trip_a_group() {
    let (_root, _store, _tasks, groups) = fixture();
    let actor = actor();

    let created = groups.create(&input("g-1"), &actor).unwrap();
    assert_eq!(created.id, "g-1");
    assert_eq!(created.title, "Group g-1");
    assert_eq!(created.goal, "Goal of g-1");
    assert_eq!(created.done_when, "Done means g-1");
    assert!(created.members.is_empty());
    assert!(created.links.is_empty());

    let fetched = groups.get("g-1").unwrap();
    assert_eq!(fetched, created);

    let listed = groups.list().unwrap();
    assert_eq!(listed, vec![created]);
}

#[test]
fn group_without_members_is_empty_with_no_next_task() {
    let (_root, _store, _tasks, groups) = fixture();
    let group = groups.create(&input("g-1"), &actor()).unwrap();

    assert_eq!(group.state.status, GroupStateStatus::Empty);
    assert_eq!(group.state.total, 0);
    assert_eq!(group.state.next_task_id, None);
}

#[test]
fn unknown_group_is_rejected() {
    let (_root, _store, _tasks, groups) = fixture();
    assert!(matches!(
        groups.get("missing"),
        Err(StoreError::GroupNotFound(id)) if id == "missing"
    ));
}

// 2.2 ordering and positions

#[test]
fn add_at_head_middle_tail_keeps_positions_dense() {
    let (_root, _store, tasks, groups) = fixture();
    let actor = actor();
    let first = tasks.create(new_task("first"), &actor).unwrap();
    let second = tasks.create(new_task("second"), &actor).unwrap();
    let third = tasks.create(new_task("third"), &actor).unwrap();
    let fourth = tasks.create(new_task("fourth"), &actor).unwrap();
    groups.create(&input("g-1"), &actor).unwrap();

    groups
        .member_add("g-1", first.id.get(), 0, "head", &actor)
        .unwrap();
    groups
        .member_add("g-1", second.id.get(), 0, "new head", &actor)
        .unwrap();
    groups
        .member_add("g-1", third.id.get(), 2, "tail", &actor)
        .unwrap();
    let group = groups
        .member_add("g-1", fourth.id.get(), 1, "middle", &actor)
        .unwrap()
        .0;

    assert_eq!(
        positions(&group),
        vec![
            (second.id.get(), 0),
            (fourth.id.get(), 1),
            (first.id.get(), 2),
            (third.id.get(), 3),
        ]
    );
}

#[test]
fn move_rewrites_positions() {
    let (_root, _store, tasks, groups) = fixture();
    let actor = actor();
    let first = tasks.create(new_task("first"), &actor).unwrap();
    let second = tasks.create(new_task("second"), &actor).unwrap();
    let third = tasks.create(new_task("third"), &actor).unwrap();
    groups.create(&input("g-1"), &actor).unwrap();
    for (index, task) in [&first, &second, &third].into_iter().enumerate() {
        groups
            .member_add("g-1", task.id.get(), index as i64, "append", &actor)
            .unwrap();
    }

    let group = groups
        .member_move("g-1", third.id.get(), 0, "to head", &actor)
        .unwrap();
    assert_eq!(
        positions(&group),
        vec![
            (third.id.get(), 0),
            (first.id.get(), 1),
            (second.id.get(), 2),
        ]
    );
    // The membership reason says why the task is in the group; a move does
    // not overwrite it, the move reason lives in operation history.
    assert_eq!(group.members[0].reason, "append");

    let group = groups
        .member_move("g-1", first.id.get(), 2, "to tail", &actor)
        .unwrap();
    assert_eq!(
        positions(&group),
        vec![
            (third.id.get(), 0),
            (second.id.get(), 1),
            (first.id.get(), 2),
        ]
    );
}

#[test]
fn remove_closes_the_gap() {
    let (_root, _store, tasks, groups) = fixture();
    let actor = actor();
    let first = tasks.create(new_task("first"), &actor).unwrap();
    let second = tasks.create(new_task("second"), &actor).unwrap();
    let third = tasks.create(new_task("third"), &actor).unwrap();
    groups.create(&input("g-1"), &actor).unwrap();
    for (index, task) in [&first, &second, &third].into_iter().enumerate() {
        groups
            .member_add("g-1", task.id.get(), index as i64, "append", &actor)
            .unwrap();
    }

    let group = groups
        .member_remove("g-1", second.id.get(), "dropped", &actor)
        .unwrap();
    assert_eq!(
        positions(&group),
        vec![(first.id.get(), 0), (third.id.get(), 1)]
    );
}

#[test]
fn member_order_and_reasons_survive_reopen() {
    let (root, store, tasks, groups) = fixture();
    let actor = actor();
    let first = tasks.create(new_task("first"), &actor).unwrap();
    let second = tasks.create(new_task("second"), &actor).unwrap();
    groups.create(&input("g-1"), &actor).unwrap();
    groups
        .member_add("g-1", first.id.get(), 0, "first reason", &actor)
        .unwrap();
    groups
        .member_add("g-1", second.id.get(), 0, "second reason", &actor)
        .unwrap();
    drop(groups);
    drop(tasks);
    drop(store);

    let reopened = Store::open(root.path(), Some(&ProjectId::new("group-tests").unwrap())).unwrap();
    let groups = GroupRepository::new(reopened.clone(), ProjectConfig::default()).unwrap();
    let group = groups.get("g-1").unwrap();
    assert_eq!(
        positions(&group),
        vec![(second.id.get(), 0), (first.id.get(), 1)]
    );
    assert_eq!(group.members[0].reason, "second reason");
    assert_eq!(group.members[1].reason, "first reason");
}

// 2.3 invariants

#[test]
fn task_in_a_second_group_is_a_conflict() {
    let (_root, _store, tasks, groups) = fixture();
    let actor = actor();
    let task = tasks.create(new_task("task"), &actor).unwrap();
    groups.create(&input("g-1"), &actor).unwrap();
    groups.create(&input("g-2"), &actor).unwrap();
    groups
        .member_add("g-1", task.id.get(), 0, "join", &actor)
        .unwrap();

    match groups.member_add("g-2", task.id.get(), 0, "conflict", &actor) {
        Err(StoreError::GroupMemberConflict { task_id, group_id }) => {
            assert_eq!(task_id, task.id.get());
            assert_eq!(group_id, "g-1");
        }
        other => panic!("expected group_member_conflict, got {other:?}"),
    }
    assert_eq!(groups.get("g-2").unwrap().members.len(), 0);
}

#[test]
fn re_adding_the_same_member_is_a_no_op() {
    let (_root, store, tasks, groups) = fixture();
    let actor = actor();
    let task = tasks.create(new_task("task"), &actor).unwrap();
    groups.create(&input("g-1"), &actor).unwrap();
    let (group, no_op) = groups
        .member_add("g-1", task.id.get(), 0, "join", &actor)
        .unwrap();
    assert!(!no_op);
    let (group_again, no_op_again) = groups
        .member_add("g-1", task.id.get(), 5, "again", &actor)
        .unwrap();
    assert!(no_op_again);
    assert_eq!(group_again, group);
    assert_eq!(
        history_rows(&store)
            .iter()
            .filter(|row| row.0 == "group.member.add")
            .count(),
        1
    );
}

#[test]
fn archived_task_cannot_join() {
    let (_root, _store, tasks, groups) = fixture();
    let actor = actor();
    let task = tasks.create(new_task("task"), &actor).unwrap();
    groups.create(&input("g-1"), &actor).unwrap();
    tasks.archive(task.id, &actor).unwrap();

    assert!(matches!(
        groups.member_add("g-1", task.id.get(), 0, "join", &actor),
        Err(StoreError::TaskArchived)
    ));
    assert!(groups.get("g-1").unwrap().members.is_empty());
}

#[test]
fn terminal_task_joins_and_affects_state_immediately() {
    let (_root, _store, tasks, groups) = fixture();
    let actor = actor();
    let task = tasks.create(new_task("task"), &actor).unwrap();
    tasks.complete(task.id, &actor).unwrap();
    groups.create(&input("g-1"), &actor).unwrap();

    let group = groups
        .member_add("g-1", task.id.get(), 0, "record a finished step", &actor)
        .unwrap()
        .0;
    assert_eq!(group.state.status, GroupStateStatus::Done);
    assert_eq!(group.state.next_task_id, None);
    assert_eq!(
        group.members[0].outcome,
        Some(crate::domain::TaskOutcome::Completed)
    );
}

#[test]
fn third_required_link_is_rejected() {
    let (_root, _store, _tasks, groups) = fixture();
    let actor = actor();
    groups.create(&input("g-1"), &actor).unwrap();
    for index in 0..2 {
        groups
            .link_add(
                "g-1",
                None,
                "document",
                &format!("docs/{index}.md"),
                None,
                "answers",
                "open when",
                true,
                None,
                "needed",
                &actor,
            )
            .unwrap();
    }

    assert!(matches!(
        groups.link_add(
            "g-1",
            None,
            "url",
            "https://example.com",
            None,
            "answers",
            "open when",
            true,
            None,
            "needed",
            &actor,
        ),
        Err(StoreError::GroupRequiredLinkLimit)
    ));
    assert_eq!(groups.get("g-1").unwrap().links.len(), 2);
}

#[test]
fn promoting_beyond_the_required_limit_is_rejected() {
    let (_root, _store, _tasks, groups) = fixture();
    let actor = actor();
    groups.create(&input("g-1"), &actor).unwrap();
    for index in 0..2 {
        groups
            .link_add(
                "g-1",
                None,
                "document",
                &format!("docs/{index}.md"),
                None,
                "answers",
                "open when",
                true,
                None,
                "needed",
                &actor,
            )
            .unwrap();
    }
    let optional = groups
        .link_add(
            "g-1",
            Some("l-optional"),
            "document",
            "docs/optional.md",
            None,
            "answers",
            "open when",
            false,
            None,
            "nice to have",
            &actor,
        )
        .unwrap()
        .links
        .into_iter()
        .find(|link| link.id == "l-optional")
        .unwrap();
    assert!(!optional.required);

    assert!(matches!(
        groups.link_add(
            "g-1",
            Some("l-optional"),
            "document",
            "docs/optional.md",
            None,
            "answers",
            "open when",
            true,
            None,
            "promote",
            &actor,
        ),
        Err(StoreError::GroupRequiredLinkLimit)
    ));
    let stored = groups
        .get("g-1")
        .unwrap()
        .links
        .into_iter()
        .find(|link| link.id == "l-optional")
        .unwrap();
    assert!(!stored.required);
}

#[test]
fn updating_an_existing_link_reorders_in_place_and_keeps_positions_dense() {
    let (_root, store, _tasks, groups) = fixture();
    let actor = actor();
    groups.create(&input("g-1"), &actor).unwrap();
    for id in ["l-a", "l-b", "l-c"] {
        groups
            .link_add(
                "g-1",
                Some(id),
                "document",
                &format!("docs/{id}.md"),
                None,
                "answers",
                "open when",
                false,
                None,
                "added",
                &actor,
            )
            .unwrap();
    }

    let updated = groups
        .link_add(
            "g-1",
            Some("l-b"),
            "document",
            "docs/l-b.md",
            None,
            "answers",
            "open when",
            true,
            Some(0),
            "promote",
            &actor,
        )
        .unwrap();
    let ids: Vec<&str> = updated.links.iter().map(|link| link.id.as_str()).collect();
    assert_eq!(ids, ["l-b", "l-a", "l-c"]);
    assert!(updated.links[0].required);
    assert_eq!(updated.links.iter().filter(|link| link.required).count(), 1);

    let connection = store.connection().unwrap();
    let mut statement = connection
        .prepare(
            "SELECT link_id, position FROM task_group_links
             WHERE group_id = 'g-1' ORDER BY position, link_id",
        )
        .unwrap();
    let stored: Vec<(String, i64)> = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(
        stored,
        [
            ("l-b".to_owned(), 0),
            ("l-a".to_owned(), 1),
            ("l-c".to_owned(), 2),
        ],
        "updating a link must renumber every position without duplicates or gaps"
    );
}

#[test]
fn duplicate_group_id_is_rejected_with_a_hint() {
    let (_root, _store, _tasks, groups) = fixture();
    let actor = actor();
    groups.create(&input("g-1"), &actor).unwrap();

    match groups.create(&input("g-1"), &actor) {
        Err(StoreError::GroupAlreadyExists { group_id, hint }) => {
            assert_eq!(group_id, "g-1");
            assert!(
                hint.contains("group ls"),
                "hint must point at listing: {hint}"
            );
        }
        other => panic!("expected group_already_exists, got {other:?}"),
    }
    assert_eq!(groups.list().unwrap().len(), 1);
}

// 2.4 reasons

#[test]
fn blank_reason_is_rejected_for_member_mutations() {
    let (_root, store, tasks, groups) = fixture();
    let actor = actor();
    let task = tasks.create(new_task("task"), &actor).unwrap();
    groups.create(&input("g-1"), &actor).unwrap();
    groups
        .member_add("g-1", task.id.get(), 0, "join", &actor)
        .unwrap();
    let before = groups.get("g-1").unwrap();

    assert!(matches!(
        groups.member_add("g-1", task.id.get(), 1, "   ", &actor),
        Err(StoreError::GroupReasonRequired)
    ));
    assert!(matches!(
        groups.member_move("g-1", task.id.get(), 0, "", &actor),
        Err(StoreError::GroupReasonRequired)
    ));
    assert!(matches!(
        groups.member_remove("g-1", task.id.get(), " \t", &actor),
        Err(StoreError::GroupReasonRequired)
    ));
    assert_eq!(groups.get("g-1").unwrap(), before);
    let all = history_rows(&store);
    let rejections: Vec<_> = all.iter().filter(|row| row.1 == "rejected").collect();
    assert_eq!(rejections.len(), 3);
    for (operation, outcome, error_code, _) in rejections {
        assert_eq!(outcome, "rejected");
        assert_eq!(error_code.as_deref(), Some("group_reason_required"));
        assert!(operation.starts_with("group.member."));
    }
}

#[test]
fn blank_reason_is_rejected_for_link_mutations() {
    let (_root, store, _tasks, groups) = fixture();
    let actor = actor();
    groups.create(&input("g-1"), &actor).unwrap();
    groups
        .link_add(
            "g-1",
            Some("l-1"),
            "document",
            "docs/a.md",
            None,
            "answers",
            "open when",
            false,
            None,
            "needed",
            &actor,
        )
        .unwrap();
    let before = groups.get("g-1").unwrap();

    assert!(matches!(
        groups.link_add(
            "g-1",
            None,
            "url",
            "https://example.com",
            None,
            "answers",
            "open when",
            false,
            None,
            "  ",
            &actor,
        ),
        Err(StoreError::GroupReasonRequired)
    ));
    assert!(matches!(
        groups.link_remove("g-1", "l-1", "", &actor),
        Err(StoreError::GroupReasonRequired)
    ));
    assert_eq!(groups.get("g-1").unwrap(), before);
    let all = history_rows(&store);
    let rejections: Vec<_> = all.iter().filter(|row| row.1 == "rejected").collect();
    assert_eq!(rejections.len(), 2);
    for (_, outcome, error_code, _) in rejections {
        assert_eq!(outcome, "rejected");
        assert_eq!(error_code.as_deref(), Some("group_reason_required"));
    }
}

#[test]
fn blank_reason_is_rejected_for_update_but_create_needs_none() {
    let (_root, store, _tasks, groups) = fixture();
    let actor = actor();
    let created = groups.create(&input("g-1"), &actor).unwrap();
    assert_eq!(created.id, "g-1");

    assert!(matches!(
        groups.update(
            "g-1",
            &GroupUpdate {
                title: Some("New title".into()),
                goal: None,
                done_when: None,
                reason: "   ".into(),
            },
            &actor,
        ),
        Err(StoreError::GroupReasonRequired)
    ));
    let unchanged = groups.get("g-1").unwrap();
    assert_eq!(unchanged.title, "Group g-1");
    assert_eq!(unchanged.goal, "Goal of g-1");

    let updated = groups
        .update(
            "g-1",
            &GroupUpdate {
                title: Some("New title".into()),
                goal: Some("New goal".into()),
                done_when: None,
                reason: "goal changed".into(),
            },
            &actor,
        )
        .unwrap();
    assert_eq!(updated.title, "New title");
    assert_eq!(updated.goal, "New goal");
    assert_eq!(updated.done_when, "Done means g-1");

    let rows = history_rows(&store);
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].0, "group.create");
    assert_eq!(rows[0].1, "succeeded");
    assert!(rows[0].3.as_deref().unwrap().contains("Goal of g-1"));
    assert_eq!(rows[1].1, "rejected");
    assert_eq!(rows[2].0, "group.update");
    assert_eq!(rows[2].1, "succeeded");
}

// 2.5 locks and versions

#[test]
fn membership_changes_need_no_lock_and_create_no_version() {
    let (_root, _store, tasks, groups) = fixture();
    let actor = actor();
    let task = tasks.create(new_task("task"), &actor).unwrap();
    groups.create(&input("g-1"), &actor).unwrap();
    let service = tasks.lock_service().unwrap();
    let _grant = service.acquire(task.id, "session-a", &actor).unwrap();

    let group = groups
        .member_add("g-1", task.id.get(), 0, "join under lock", &actor)
        .unwrap()
        .0;
    assert_eq!(group.members.len(), 1);
    let group = groups
        .member_move("g-1", task.id.get(), 0, "move under lock", &actor)
        .unwrap();
    assert_eq!(group.members.len(), 1);

    assert_eq!(tasks.list_versions(task.id).unwrap().len(), 1);
    assert!(tasks.lock_status(task.id).unwrap().is_some());

    let group = groups
        .member_remove("g-1", task.id.get(), "leave under lock", &actor)
        .unwrap();
    assert!(group.members.is_empty());
    assert_eq!(tasks.list_versions(task.id).unwrap().len(), 1);
}

// 3.1 computed state

fn member_with(
    tasks: &TaskRepository,
    groups: &GroupRepository,
    actor: &ActorContext,
    title: &str,
) -> i64 {
    let task = tasks.create(new_task(title), actor).unwrap();
    let position = groups.get("g-1").unwrap().members.len() as i64;
    groups
        .member_add("g-1", task.id.get(), position, "append", actor)
        .unwrap();
    task.id.get()
}

#[test]
fn state_is_pending_then_in_progress() {
    let (_root, _store, tasks, groups) = fixture();
    let actor = actor();
    groups.create(&input("g-1"), &actor).unwrap();
    let first = member_with(&tasks, &groups, &actor, "first");
    let second = member_with(&tasks, &groups, &actor, "second");

    let group = groups.get("g-1").unwrap();
    assert_eq!(group.state.status, GroupStateStatus::Pending);
    assert_eq!(group.state.next_task_id, Some(first));

    tasks
        .set_status(
            crate::domain::TaskId::new(second).unwrap(),
            StatusId::new("in_progress").unwrap(),
            None,
            &actor,
        )
        .unwrap();
    let group = groups.get("g-1").unwrap();
    assert_eq!(group.state.status, GroupStateStatus::InProgress);
    assert_eq!(group.state.next_task_id, Some(second));
}

#[test]
fn done_requires_every_member_completed() {
    let (_root, _store, tasks, groups) = fixture();
    let actor = actor();
    groups.create(&input("g-1"), &actor).unwrap();
    let first = member_with(&tasks, &groups, &actor, "first");
    let second = member_with(&tasks, &groups, &actor, "second");
    tasks
        .complete(crate::domain::TaskId::new(first).unwrap(), &actor)
        .unwrap();
    tasks
        .complete(crate::domain::TaskId::new(second).unwrap(), &actor)
        .unwrap();

    let group = groups.get("g-1").unwrap();
    assert_eq!(group.state.status, GroupStateStatus::Done);
    assert_eq!(group.state.completed, 2);
    assert_eq!(group.state.open, 0);
    assert_eq!(group.state.next_task_id, None);
}

#[test]
fn partial_when_every_member_is_terminal_with_a_cancellation() {
    let (_root, _store, tasks, groups) = fixture();
    let actor = actor();
    groups.create(&input("g-1"), &actor).unwrap();
    let first = member_with(&tasks, &groups, &actor, "first");
    let second = member_with(&tasks, &groups, &actor, "second");
    tasks
        .complete(crate::domain::TaskId::new(first).unwrap(), &actor)
        .unwrap();
    tasks
        .cancel(
            crate::domain::TaskId::new(second).unwrap(),
            Some("no longer relevant"),
            &actor,
        )
        .unwrap();

    let group = groups.get("g-1").unwrap();
    assert_eq!(group.state.status, GroupStateStatus::Partial);
    assert_eq!(group.state.cancelled, 1);
    assert_eq!(group.state.next_task_id, None);
}

#[test]
fn archiving_the_last_open_member_yields_stalled_not_done() {
    let (_root, _store, tasks, groups) = fixture();
    let actor = actor();
    groups.create(&input("g-1"), &actor).unwrap();
    let first = member_with(&tasks, &groups, &actor, "first");
    tasks
        .archive(crate::domain::TaskId::new(first).unwrap(), &actor)
        .unwrap();

    let group = groups.get("g-1").unwrap();
    assert_eq!(group.state.status, GroupStateStatus::Stalled);
    assert_eq!(group.state.archived, 1);
    assert_eq!(group.state.open, 1);
    assert_eq!(group.state.next_task_id, None);

    tasks
        .restore(crate::domain::TaskId::new(first).unwrap(), &actor)
        .unwrap();
    let group = groups.get("g-1").unwrap();
    assert_eq!(group.state.status, GroupStateStatus::Pending);
    assert_eq!(group.state.next_task_id, Some(first));
}

#[test]
fn archived_completed_member_does_not_block_done() {
    let (_root, _store, tasks, groups) = fixture();
    let actor = actor();
    groups.create(&input("g-1"), &actor).unwrap();
    let first = member_with(&tasks, &groups, &actor, "first");
    let second = member_with(&tasks, &groups, &actor, "second");
    tasks
        .complete(crate::domain::TaskId::new(first).unwrap(), &actor)
        .unwrap();
    tasks
        .complete(crate::domain::TaskId::new(second).unwrap(), &actor)
        .unwrap();
    tasks
        .archive(crate::domain::TaskId::new(second).unwrap(), &actor)
        .unwrap();

    let group = groups.get("g-1").unwrap();
    assert_eq!(group.state.status, GroupStateStatus::Done);
    assert_eq!(group.state.archived, 1);
    assert_eq!(group.state.next_task_id, None);
}

#[test]
fn counts_describe_the_whole_group() {
    let (_root, _store, tasks, groups) = fixture();
    let actor = actor();
    groups.create(&input("g-1"), &actor).unwrap();
    let first = member_with(&tasks, &groups, &actor, "first");
    let second = member_with(&tasks, &groups, &actor, "second");
    let third = member_with(&tasks, &groups, &actor, "third");
    let fourth = member_with(&tasks, &groups, &actor, "fourth");
    tasks
        .complete(crate::domain::TaskId::new(first).unwrap(), &actor)
        .unwrap();
    tasks
        .cancel(
            crate::domain::TaskId::new(second).unwrap(),
            Some("dropped"),
            &actor,
        )
        .unwrap();
    tasks
        .archive(crate::domain::TaskId::new(fourth).unwrap(), &actor)
        .unwrap();

    let group = groups.get("g-1").unwrap();
    assert_eq!(group.state.total, 4);
    assert_eq!(group.state.completed, 1);
    assert_eq!(group.state.cancelled, 1);
    assert_eq!(group.state.archived, 1);
    assert_eq!(group.state.open, 2);
    assert_eq!(group.state.status, GroupStateStatus::Pending);
    assert_eq!(group.state.next_task_id, Some(third));
}

#[test]
fn next_task_id_skips_terminal_and_archived_members() {
    let (_root, _store, tasks, groups) = fixture();
    let actor = actor();
    groups.create(&input("g-1"), &actor).unwrap();
    let first = member_with(&tasks, &groups, &actor, "first");
    let second = member_with(&tasks, &groups, &actor, "second");
    let third = member_with(&tasks, &groups, &actor, "third");
    tasks
        .complete(crate::domain::TaskId::new(first).unwrap(), &actor)
        .unwrap();
    tasks
        .archive(crate::domain::TaskId::new(third).unwrap(), &actor)
        .unwrap();

    let group = groups.get("g-1").unwrap();
    assert_eq!(group.state.next_task_id, Some(second));
}

// 2.6 derived group_id on task reads

#[test]
fn task_reads_report_their_group() {
    let (_root, _store, tasks, groups) = fixture();
    let actor = actor();
    let task = tasks.create(new_task("task"), &actor).unwrap();
    assert_eq!(tasks.get(task.id).unwrap().group_id, None);
    groups.create(&input("g-1"), &actor).unwrap();
    groups
        .member_add("g-1", task.id.get(), 0, "join", &actor)
        .unwrap();
    assert_eq!(tasks.get(task.id).unwrap().group_id.as_deref(), Some("g-1"));
    assert_eq!(tasks.list().unwrap()[0].group_id.as_deref(), Some("g-1"));
    groups
        .member_remove("g-1", task.id.get(), "leave", &actor)
        .unwrap();
    assert_eq!(tasks.get(task.id).unwrap().group_id, None);
}

// 2.7 snapshots stay group-free

#[test]
fn membership_changes_do_not_touch_task_snapshots() {
    let (_root, _store, tasks, groups) = fixture();
    let actor = actor();
    let task = tasks.create(new_task("task"), &actor).unwrap();
    groups.create(&input("g-1"), &actor).unwrap();
    groups
        .member_add("g-1", task.id.get(), 0, "join", &actor)
        .unwrap();
    let versions = tasks.list_versions(task.id).unwrap();
    assert_eq!(versions.len(), 1);
    assert!(!versions[0].snapshot_json.contains("group_id"));
    let reloaded = tasks.get(task.id).unwrap();
    assert_eq!(reloaded.title, "task");
    assert_eq!(reloaded.group_id.as_deref(), Some("g-1"));
}

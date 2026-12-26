use super::task_repository::{HistoryOutcome, insert_history, now_string};
use super::{Store, StoreError};
use crate::{
    config::ProjectConfig,
    domain::{ActorContext, TaskOutcome},
};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::Serialize;
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupStateStatus {
    Empty,
    Pending,
    InProgress,
    Partial,
    Stalled,
    Done,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct GroupState {
    pub status: GroupStateStatus,
    pub total: usize,
    pub completed: usize,
    pub cancelled: usize,
    pub archived: usize,
    pub open: usize,
    pub next_task_id: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct GroupMember {
    pub task_id: i64,
    pub position: i64,
    pub reason: String,
    pub status_id: String,
    pub outcome: Option<TaskOutcome>,
    pub archived: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct GroupLink {
    pub id: String,
    pub kind: String,
    pub path: String,
    pub anchor: Option<String>,
    pub answers: String,
    pub open_when: String,
    pub required: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Group {
    pub id: String,
    pub title: String,
    pub goal: String,
    pub done_when: String,
    pub state: GroupState,
    pub members: Vec<GroupMember>,
    pub links: Vec<GroupLink>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Clone, Debug)]
pub struct GroupInput {
    pub id: String,
    pub title: String,
    pub goal: String,
    pub done_when: String,
}

#[derive(Clone, Debug, Default)]
pub struct GroupUpdate {
    pub title: Option<String>,
    pub goal: Option<String>,
    pub done_when: Option<String>,
    pub reason: String,
}

pub struct GroupRepository {
    store: Store,
    config: ProjectConfig,
}

fn bounded(value: &str, max: usize, field: &str) -> Result<String, StoreError> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.chars().count() > max {
        return Err(StoreError::GroupInvalid(format!(
            "{field} must contain between 1 and {max} characters"
        )));
    }
    Ok(trimmed.to_owned())
}

fn reason_text(value: &str) -> Result<String, StoreError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(StoreError::GroupReasonRequired);
    }
    if trimmed.chars().count() > 2048 {
        return Err(StoreError::GroupInvalid(
            "reason must contain at most 2048 characters".into(),
        ));
    }
    Ok(trimmed.to_owned())
}

fn parse_outcome(value: Option<&str>) -> Result<Option<TaskOutcome>, StoreError> {
    match value {
        None => Ok(None),
        Some("completed") => Ok(Some(TaskOutcome::Completed)),
        Some("cancelled") => Ok(Some(TaskOutcome::Cancelled)),
        Some(other) => Err(StoreError::GroupInvalid(format!(
            "unknown member outcome '{other}'"
        ))),
    }
}

pub(crate) fn group_error_code(error: &StoreError) -> &'static str {
    match error {
        StoreError::GroupNotFound(_) => "group_not_found",
        StoreError::GroupAlreadyExists { .. } => "group_already_exists",
        StoreError::GroupMemberNotFound { .. } => "group_member_not_found",
        StoreError::GroupLinkNotFound { .. } => "group_link_not_found",
        StoreError::GroupMemberConflict { .. } => "group_member_conflict",
        StoreError::GroupReasonRequired => "group_reason_required",
        StoreError::GroupRequiredLinkLimit => "group_required_link_limit",
        StoreError::TaskNotFound(_) => "task_not_found",
        StoreError::TaskArchived => "task_archived",
        _ => "invalid_request",
    }
}

impl GroupRepository {
    pub fn new(store: Store, config: ProjectConfig) -> Result<Self, StoreError> {
        config
            .validate()
            .map_err(|error| StoreError::InvalidConfig(error.to_string()))?;
        Ok(Self { store, config })
    }

    pub fn create(&self, input: &GroupInput, actor: &ActorContext) -> Result<Group, StoreError> {
        let id = bounded(&input.id, 128, "group_id")?;
        let title = bounded(&input.title, 256, "title")?;
        let goal = bounded(&input.goal, 4096, "goal")?;
        let done_when = bounded(&input.done_when, 4096, "done_when")?;
        let mut connection = self.store.connection()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let exists: bool = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM task_groups WHERE group_id = ?1)",
            params![id],
            |row| row.get::<_, bool>(0),
        )?;
        if exists {
            return Err(StoreError::GroupAlreadyExists {
                group_id: id,
                hint: "Run 'todoing group ls' or call group.list to see the existing groups."
                    .into(),
            });
        }
        let now = now_string();
        transaction.execute(
            "INSERT INTO task_groups(group_id, title, goal, done_when, created_at, updated_at, created_by)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![id, title, goal, done_when, now, now, actor.actor_id().as_str()],
        )?;
        insert_history(
            &transaction,
            None,
            actor.actor_id().as_str(),
            &now,
            "group.create",
            None,
            None,
            HistoryOutcome::Succeeded,
            None,
            Some(&json!({"group_id": id, "goal": goal}).to_string()),
            None,
        )?;
        transaction.commit()?;
        self.get(&id)
    }

    pub fn update(
        &self,
        group_id: &str,
        changes: &GroupUpdate,
        actor: &ActorContext,
    ) -> Result<Group, StoreError> {
        let group_id = bounded(group_id, 128, "group_id")?;
        if changes.title.is_none() && changes.goal.is_none() && changes.done_when.is_none() {
            return self.get(&group_id);
        }
        let requested = json!({
            "group_id": group_id,
            "title": changes.title,
            "goal": changes.goal,
            "done_when": changes.done_when,
        });
        match self.update_inner(&group_id, changes, actor) {
            Ok(group) => Ok(group),
            Err(error) => {
                self.record_group_rejection(actor, "group.update", &requested, &error)?;
                Err(error)
            }
        }
    }

    fn update_inner(
        &self,
        group_id: &str,
        changes: &GroupUpdate,
        actor: &ActorContext,
    ) -> Result<Group, StoreError> {
        let reason = reason_text(&changes.reason)?;
        let title = changes
            .title
            .as_deref()
            .map(|value| bounded(value, 256, "title"))
            .transpose()?;
        let goal = changes
            .goal
            .as_deref()
            .map(|value| bounded(value, 4096, "goal"))
            .transpose()?;
        let done_when = changes
            .done_when
            .as_deref()
            .map(|value| bounded(value, 4096, "done_when"))
            .transpose()?;
        let mut connection = self.store.connection()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let exists: bool = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM task_groups WHERE group_id = ?1)",
            params![group_id],
            |row| row.get::<_, bool>(0),
        )?;
        if !exists {
            return Err(StoreError::GroupNotFound(group_id.to_owned()));
        }
        let now = now_string();
        transaction.execute(
            "UPDATE task_groups
             SET title = COALESCE(?1, title),
                 goal = COALESCE(?2, goal),
                 done_when = COALESCE(?3, done_when),
                 updated_at = ?4
             WHERE group_id = ?5",
            params![title, goal, done_when, now, group_id],
        )?;
        let mut changed = vec![];
        if title.is_some() {
            changed.push("title");
        }
        if goal.is_some() {
            changed.push("goal");
        }
        if done_when.is_some() {
            changed.push("done_when");
        }
        insert_history(
            &transaction,
            None,
            actor.actor_id().as_str(),
            &now,
            "group.update",
            None,
            None,
            HistoryOutcome::Succeeded,
            None,
            Some(&json!({"group_id": group_id, "changed": changed, "reason": reason}).to_string()),
            None,
        )?;
        transaction.commit()?;
        self.get(group_id)
    }

    pub fn list(&self) -> Result<Vec<Group>, StoreError> {
        let mut connection = self.store.connection()?;
        let transaction = connection.transaction()?;
        let mut statement = transaction
            .prepare("SELECT group_id FROM task_groups ORDER BY created_at, group_id")?;
        let ids = statement
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        drop(statement);
        transaction.commit()?;
        let mut groups = vec![];
        for id in ids {
            groups.push(self.get(&id)?);
        }
        Ok(groups)
    }

    pub fn get(&self, group_id: &str) -> Result<Group, StoreError> {
        let mut connection = self.store.connection()?;
        let transaction = connection.transaction()?;
        let group = load_group(&transaction, group_id, &self.config)?
            .ok_or_else(|| StoreError::GroupNotFound(group_id.to_owned()))?;
        transaction.commit()?;
        Ok(group)
    }

    fn record_group_rejection(
        &self,
        actor: &ActorContext,
        operation: &str,
        requested: &Value,
        error: &StoreError,
    ) -> Result<(), StoreError> {
        let mut connection = self.store.connection()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        insert_history(
            &transaction,
            None,
            actor.actor_id().as_str(),
            &now_string(),
            operation,
            None,
            Some(&requested.to_string()),
            HistoryOutcome::Rejected,
            Some(group_error_code(error)),
            None,
            None,
        )?;
        transaction.commit()?;
        Ok(())
    }

    fn touch(&self, transaction: &Transaction<'_>, group_id: &str) -> Result<(), StoreError> {
        transaction.execute(
            "UPDATE task_groups SET updated_at = ?1 WHERE group_id = ?2",
            params![now_string(), group_id],
        )?;
        Ok(())
    }
}

fn load_group(
    connection: &Connection,
    group_id: &str,
    config: &ProjectConfig,
) -> Result<Option<Group>, StoreError> {
    let row = connection
        .query_row(
            "SELECT title, goal, done_when, created_at, updated_at
             FROM task_groups WHERE group_id = ?1",
            params![group_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                ))
            },
        )
        .optional()?;
    let Some((title, goal, done_when, created_at, updated_at)) = row else {
        return Ok(None);
    };
    let mut members = vec![];
    {
        let mut statement = connection.prepare(
            "SELECT m.task_id, m.position, m.reason, t.status_id, t.outcome,
                    t.archived_at IS NOT NULL
             FROM task_group_members m JOIN tasks t ON t.task_id = m.task_id
             WHERE m.group_id = ?1
             ORDER BY m.position, m.created_at, m.task_id",
        )?;
        let rows = statement.query_map(params![group_id], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, bool>(5)?,
            ))
        })?;
        for row in rows {
            let (task_id, position, reason, status_id, outcome, archived) = row?;
            members.push(GroupMember {
                task_id,
                position,
                reason,
                status_id,
                outcome: parse_outcome(outcome.as_deref())?,
                archived,
            });
        }
    }
    let mut links = vec![];
    {
        let mut statement = connection.prepare(
            "SELECT link_id, kind, path, anchor, answers, open_when, required
             FROM task_group_links WHERE group_id = ?1
             ORDER BY position, link_id",
        )?;
        let rows = statement.query_map(params![group_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, bool>(6)?,
            ))
        })?;
        for row in rows {
            let (id, kind, path, anchor, answers, open_when, required) = row?;
            links.push(GroupLink {
                id,
                kind,
                path,
                anchor,
                answers,
                open_when,
                required,
            });
        }
    }
    Ok(Some(Group {
        id: group_id.to_owned(),
        title,
        goal,
        done_when,
        state: compute_state(config, &members),
        members,
        links,
        created_at,
        updated_at,
    }))
}

fn compute_state(config: &ProjectConfig, members: &[GroupMember]) -> GroupState {
    let total = members.len();
    let completed = members
        .iter()
        .filter(|member| member.outcome == Some(TaskOutcome::Completed))
        .count();
    let cancelled = members
        .iter()
        .filter(|member| member.outcome == Some(TaskOutcome::Cancelled))
        .count();
    let archived = members.iter().filter(|member| member.archived).count();
    let open_members: Vec<&GroupMember> = members
        .iter()
        .filter(|member| member.outcome.is_none())
        .collect();
    let open = open_members.len();
    let next_task_id = open_members
        .iter()
        .find(|member| !member.archived && member.status_id.as_str() == "in_progress")
        .or_else(|| open_members.iter().find(|member| !member.archived))
        .map(|member| member.task_id);
    let first_status = config
        .first_enabled_status()
        .map(|status| status.id.as_str());
    let status = if total == 0 {
        GroupStateStatus::Empty
    } else if open == 0 && completed == total {
        GroupStateStatus::Done
    } else if open == 0 && cancelled > 0 {
        GroupStateStatus::Partial
    } else if open_members.iter().all(|member| member.archived) {
        GroupStateStatus::Stalled
    } else if open_members
        .iter()
        .any(|member| !member.archived && Some(member.status_id.as_str()) != first_status)
    {
        GroupStateStatus::InProgress
    } else {
        GroupStateStatus::Pending
    };
    GroupState {
        status,
        total,
        completed,
        cancelled,
        archived,
        open,
        next_task_id: if matches!(
            status,
            GroupStateStatus::Done
                | GroupStateStatus::Partial
                | GroupStateStatus::Empty
                | GroupStateStatus::Stalled
        ) {
            None
        } else {
            next_task_id
        },
    }
}

impl GroupRepository {
    pub fn member_add(
        &self,
        group_id: &str,
        task_id: i64,
        position: i64,
        reason: &str,
        actor: &ActorContext,
    ) -> Result<(Group, bool), StoreError> {
        let requested = json!({"group_id": group_id, "task_id": task_id, "position": position});
        match self.member_add_inner(group_id, task_id, position, reason, actor) {
            Ok(result) => Ok(result),
            Err(error) => {
                self.record_group_rejection(actor, "group.member.add", &requested, &error)?;
                Err(error)
            }
        }
    }

    fn member_add_inner(
        &self,
        group_id: &str,
        task_id: i64,
        position: i64,
        reason: &str,
        actor: &ActorContext,
    ) -> Result<(Group, bool), StoreError> {
        let reason = reason_text(reason)?;
        let group_id = bounded(group_id, 128, "group_id")?;
        if task_id < 1 {
            return Err(StoreError::GroupInvalid("task_id must be positive".into()));
        }
        let mut connection = self.store.connection()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_group(&transaction, &group_id)?;
        let archived: Option<Option<String>> = transaction
            .query_row(
                "SELECT archived_at FROM tasks WHERE task_id = ?1",
                params![task_id],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()?;
        let Some(archived) = archived else {
            return Err(StoreError::TaskNotFound(task_id));
        };
        if archived.is_some() {
            return Err(StoreError::TaskArchived);
        }
        let current_group: Option<String> = transaction
            .query_row(
                "SELECT group_id FROM task_group_members WHERE task_id = ?1",
                params![task_id],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        if let Some(current_group) = current_group {
            if current_group == group_id {
                transaction.commit()?;
                return Ok((self.get(&group_id)?, true));
            }
            return Err(StoreError::GroupMemberConflict {
                task_id,
                group_id: current_group,
            });
        }
        let count: i64 = transaction.query_row(
            "SELECT COUNT(*) FROM task_group_members WHERE group_id = ?1",
            params![group_id],
            |row| row.get::<_, i64>(0),
        )?;
        if position < 0 || position > count {
            return Err(StoreError::GroupInvalid(format!(
                "position must be between 0 and {count} for this group"
            )));
        }
        transaction.execute(
            "UPDATE task_group_members SET position = position + 1
             WHERE group_id = ?1 AND position >= ?2",
            params![group_id, position],
        )?;
        let now = now_string();
        transaction.execute(
            "INSERT INTO task_group_members(group_id, task_id, position, reason, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![group_id, task_id, position, reason, now, now],
        )?;
        self.touch(&transaction, &group_id)?;
        insert_history(
            &transaction,
            None,
            actor.actor_id().as_str(),
            &now,
            "group.member.add",
            None,
            None,
            HistoryOutcome::Succeeded,
            None,
            Some(
                &json!({"group_id": group_id, "task_id": task_id, "position": position,
                       "previous_position": Value::Null, "reason": reason})
                .to_string(),
            ),
            None,
        )?;
        transaction.commit()?;
        Ok((self.get(&group_id)?, false))
    }

    pub fn member_move(
        &self,
        group_id: &str,
        task_id: i64,
        position: i64,
        reason: &str,
        actor: &ActorContext,
    ) -> Result<Group, StoreError> {
        let requested = json!({"group_id": group_id, "task_id": task_id, "position": position});
        match self.member_move_inner(group_id, task_id, position, reason, actor) {
            Ok(group) => Ok(group),
            Err(error) => {
                self.record_group_rejection(actor, "group.member.move", &requested, &error)?;
                Err(error)
            }
        }
    }

    fn member_move_inner(
        &self,
        group_id: &str,
        task_id: i64,
        position: i64,
        reason: &str,
        actor: &ActorContext,
    ) -> Result<Group, StoreError> {
        let reason = reason_text(reason)?;
        let group_id = bounded(group_id, 128, "group_id")?;
        let mut connection = self.store.connection()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_group(&transaction, &group_id)?;
        let previous: Option<(i64,)> = transaction
            .query_row(
                "SELECT position FROM task_group_members WHERE group_id = ?1 AND task_id = ?2",
                params![group_id, task_id],
                |row| row.get(0).map(|value| (value,)),
            )
            .optional()?;
        let Some((previous_position,)) = previous else {
            return Err(StoreError::GroupMemberNotFound {
                group_id: group_id.clone(),
                task_id,
            });
        };
        let order = member_order(&transaction, &group_id)?;
        if position < 0 || position >= order.len() as i64 {
            return Err(StoreError::GroupInvalid(format!(
                "position must be between 0 and {}",
                order.len() - 1
            )));
        }
        let mut order: Vec<i64> = order.into_iter().filter(|id| *id != task_id).collect();
        order.insert(position as usize, task_id);
        renumber_members(&transaction, &group_id, &order)?;
        self.touch(&transaction, &group_id)?;
        insert_history(
            &transaction,
            None,
            actor.actor_id().as_str(),
            &now_string(),
            "group.member.move",
            None,
            None,
            HistoryOutcome::Succeeded,
            None,
            Some(
                &json!({"group_id": group_id, "task_id": task_id, "position": position,
                       "previous_position": previous_position, "reason": reason})
                .to_string(),
            ),
            None,
        )?;
        transaction.commit()?;
        self.get(&group_id)
    }

    /// Move a member task from `group_id` to `target_group_id` in one
    /// transaction (G, #44): the source membership row is deleted, the task
    /// is inserted into the target at `position` (default: the last
    /// position), both groups stay dense, task rows, versions, and locks are
    /// untouched, and one history row names both groups. Returns the target
    /// group and the source group.
    pub fn member_transfer(
        &self,
        group_id: &str,
        task_id: i64,
        position: Option<i64>,
        target_group_id: &str,
        reason: &str,
        actor: &ActorContext,
    ) -> Result<(Group, Group), StoreError> {
        let requested = json!({"group_id": group_id, "task_id": task_id, "position": position,
                               "target_group_id": target_group_id});
        match self.member_transfer_inner(
            group_id,
            task_id,
            position,
            target_group_id,
            reason,
            actor,
        ) {
            Ok(groups) => Ok(groups),
            Err(error) => {
                self.record_group_rejection(actor, "group.member.move", &requested, &error)?;
                Err(error)
            }
        }
    }

    fn member_transfer_inner(
        &self,
        group_id: &str,
        task_id: i64,
        position: Option<i64>,
        target_group_id: &str,
        reason: &str,
        actor: &ActorContext,
    ) -> Result<(Group, Group), StoreError> {
        let reason = reason_text(reason)?;
        let group_id = bounded(group_id, 128, "group_id")?;
        let target_group_id = bounded(target_group_id, 128, "target_group_id")?;
        let mut connection = self.store.connection()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_group(&transaction, &group_id)?;
        let previous: Option<(i64,)> = transaction
            .query_row(
                "SELECT position FROM task_group_members WHERE group_id = ?1 AND task_id = ?2",
                params![group_id, task_id],
                |row| row.get(0).map(|value| (value,)),
            )
            .optional()?;
        let Some((previous_position,)) = previous else {
            return Err(StoreError::GroupMemberNotFound {
                group_id: group_id.clone(),
                task_id,
            });
        };
        // The target follows the `member add` rules: it must exist and the
        // task must not be archived.
        require_group(&transaction, &target_group_id)?;
        let archived: Option<Option<String>> = transaction
            .query_row(
                "SELECT archived_at FROM tasks WHERE task_id = ?1",
                params![task_id],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()?;
        let Some(archived) = archived else {
            return Err(StoreError::TaskNotFound(task_id));
        };
        if archived.is_some() {
            return Err(StoreError::TaskArchived);
        }
        transaction.execute(
            "DELETE FROM task_group_members WHERE group_id = ?1 AND task_id = ?2",
            params![group_id, task_id],
        )?;
        let source_order = member_order(&transaction, &group_id)?;
        renumber_members(&transaction, &group_id, &source_order)?;
        self.touch(&transaction, &group_id)?;
        let count: i64 = transaction.query_row(
            "SELECT COUNT(*) FROM task_group_members WHERE group_id = ?1",
            params![target_group_id],
            |row| row.get::<_, i64>(0),
        )?;
        let position = position.unwrap_or(count);
        if position < 0 || position > count {
            return Err(StoreError::GroupInvalid(format!(
                "position must be between 0 and {count} for this group"
            )));
        }
        transaction.execute(
            "UPDATE task_group_members SET position = position + 1
             WHERE group_id = ?1 AND position >= ?2",
            params![target_group_id, position],
        )?;
        let now = now_string();
        transaction.execute(
            "INSERT INTO task_group_members(group_id, task_id, position, reason, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![target_group_id, task_id, position, reason, &now, &now],
        )?;
        self.touch(&transaction, &target_group_id)?;
        insert_history(
            &transaction,
            None,
            actor.actor_id().as_str(),
            &now,
            "group.member.move",
            None,
            None,
            HistoryOutcome::Succeeded,
            None,
            Some(
                &json!({"group_id": group_id, "target_group_id": target_group_id,
                       "task_id": task_id, "position": position,
                       "previous_position": previous_position, "reason": reason})
                .to_string(),
            ),
            None,
        )?;
        transaction.commit()?;
        Ok((self.get(&target_group_id)?, self.get(&group_id)?))
    }

    pub fn member_remove(
        &self,
        group_id: &str,
        task_id: i64,
        reason: &str,
        actor: &ActorContext,
    ) -> Result<Group, StoreError> {
        let requested = json!({"group_id": group_id, "task_id": task_id});
        match self.member_remove_inner(group_id, task_id, reason, actor) {
            Ok(group) => Ok(group),
            Err(error) => {
                self.record_group_rejection(actor, "group.member.remove", &requested, &error)?;
                Err(error)
            }
        }
    }

    fn member_remove_inner(
        &self,
        group_id: &str,
        task_id: i64,
        reason: &str,
        actor: &ActorContext,
    ) -> Result<Group, StoreError> {
        let reason = reason_text(reason)?;
        let group_id = bounded(group_id, 128, "group_id")?;
        let mut connection = self.store.connection()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_group(&transaction, &group_id)?;
        let previous: Option<i64> = transaction
            .query_row(
                "SELECT position FROM task_group_members WHERE group_id = ?1 AND task_id = ?2",
                params![group_id, task_id],
                |row| row.get::<_, i64>(0),
            )
            .optional()?;
        let Some(previous_position) = previous else {
            return Err(StoreError::GroupMemberNotFound {
                group_id: group_id.clone(),
                task_id,
            });
        };
        transaction.execute(
            "DELETE FROM task_group_members WHERE group_id = ?1 AND task_id = ?2",
            params![group_id, task_id],
        )?;
        let order = member_order(&transaction, &group_id)?;
        renumber_members(&transaction, &group_id, &order)?;
        self.touch(&transaction, &group_id)?;
        insert_history(
            &transaction,
            None,
            actor.actor_id().as_str(),
            &now_string(),
            "group.member.remove",
            None,
            None,
            HistoryOutcome::Succeeded,
            None,
            Some(
                &json!({"group_id": group_id, "task_id": task_id,
                       "previous_position": previous_position, "reason": reason})
                .to_string(),
            ),
            None,
        )?;
        transaction.commit()?;
        self.get(&group_id)
    }
}

impl GroupRepository {
    #[allow(clippy::too_many_arguments)]
    pub fn link_add(
        &self,
        group_id: &str,
        link_id: Option<&str>,
        kind: &str,
        path: &str,
        anchor: Option<&str>,
        answers: &str,
        open_when: &str,
        required: bool,
        position: Option<i64>,
        reason: &str,
        actor: &ActorContext,
    ) -> Result<Group, StoreError> {
        let requested = json!({"group_id": group_id, "link_id": link_id, "kind": kind,
                               "path": path, "required": required, "reason": reason});
        match self.link_add_inner(
            group_id, link_id, kind, path, anchor, answers, open_when, required, position, reason,
            actor,
        ) {
            Ok(group) => Ok(group),
            Err(error) => {
                self.record_group_rejection(actor, "group.link.add", &requested, &error)?;
                Err(error)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn link_add_inner(
        &self,
        group_id: &str,
        link_id: Option<&str>,
        kind: &str,
        path: &str,
        anchor: Option<&str>,
        answers: &str,
        open_when: &str,
        required: bool,
        position: Option<i64>,
        reason: &str,
        actor: &ActorContext,
    ) -> Result<Group, StoreError> {
        let reason = reason_text(reason)?;
        let group_id = bounded(group_id, 128, "group_id")?;
        if !matches!(kind, "document" | "specification" | "url") {
            return Err(StoreError::GroupInvalid(format!(
                "kind must be one of document, specification, url (got '{kind}')"
            )));
        }
        let path = bounded(path, 1024, "path")?;
        let anchor = match anchor {
            Some(value) => Some(bounded(value, 256, "anchor")?),
            None => None,
        };
        let answers = bounded(answers, 2048, "answers")?;
        let open_when = bounded(open_when, 2048, "open_when")?;
        let mut connection = self.store.connection()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_group(&transaction, &group_id)?;
        let link_id = match link_id {
            Some(value) => Some(bounded(value, 128, "link_id")?),
            None => None,
        };
        let existing: Option<GroupLink> = match &link_id {
            Some(id) => {
                let owner: Option<String> = transaction
                    .query_row(
                        "SELECT group_id FROM task_group_links WHERE link_id = ?1",
                        params![id],
                        |row| row.get::<_, String>(0),
                    )
                    .optional()?;
                match owner {
                    None => None,
                    Some(owner) if owner != group_id => {
                        return Err(StoreError::GroupLinkNotFound {
                            group_id: group_id.clone(),
                            link_id: id.clone(),
                        });
                    }
                    Some(_) => load_link(&transaction, &group_id, id)?,
                }
            }
            None => None,
        };
        if let Some(existing) = &existing {
            if required && !existing.required {
                let required_count: i64 = transaction.query_row(
                    "SELECT COUNT(*) FROM task_group_links
                     WHERE group_id = ?1 AND required = 1",
                    params![group_id],
                    |row| row.get::<_, i64>(0),
                )?;
                if required_count >= 2 {
                    return Err(StoreError::GroupRequiredLinkLimit);
                }
            }
        } else if required {
            let required_count: i64 = transaction.query_row(
                "SELECT COUNT(*) FROM task_group_links
                 WHERE group_id = ?1 AND required = 1",
                params![group_id],
                |row| row.get::<_, i64>(0),
            )?;
            if required_count >= 2 {
                return Err(StoreError::GroupRequiredLinkLimit);
            }
        }
        let link_id = link_id.unwrap_or_else(|| {
            let mut bytes = [0u8; 8];
            getrandom::fill(&mut bytes).expect("getrandom failed");
            format!("l-{}", hex::encode(bytes))
        });
        let mut order: Vec<String> = {
            let mut statement = transaction.prepare(
                "SELECT link_id FROM task_group_links WHERE group_id = ?1
                 ORDER BY position, link_id",
            )?;
            statement
                .query_map(params![group_id], |row| row.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?
        };
        let current_index = order.iter().position(|id| *id == link_id);
        order.retain(|id| *id != link_id);
        let limit = order.len() as i64;
        let position = position
            .or(current_index.map(|index| index as i64))
            .unwrap_or(limit);
        if position < 0 || position > limit {
            return Err(StoreError::GroupInvalid(format!(
                "position must be between 0 and {limit} for this group"
            )));
        }
        order.insert(position as usize, link_id.clone());
        let now = now_string();
        if existing.is_some() {
            transaction.execute(
                "UPDATE task_group_links
                 SET kind = ?3, path = ?4, anchor = ?5, answers = ?6, open_when = ?7,
                     required = ?8
                 WHERE group_id = ?1 AND link_id = ?2",
                params![
                    group_id,
                    link_id,
                    kind,
                    path,
                    anchor,
                    answers,
                    open_when,
                    required as i64
                ],
            )?;
        } else {
            transaction.execute(
                "INSERT INTO task_group_links
                 (group_id, link_id, kind, path, anchor, answers, open_when, required,
                  position, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    group_id,
                    link_id,
                    kind,
                    path,
                    anchor,
                    answers,
                    open_when,
                    required as i64,
                    position,
                    now
                ],
            )?;
        }
        for (index, id) in order.iter().enumerate() {
            transaction.execute(
                "UPDATE task_group_links SET position = ?2 WHERE group_id = ?1 AND link_id = ?3",
                params![group_id, index as i64, id],
            )?;
        }
        self.touch(&transaction, &group_id)?;
        insert_history(
            &transaction,
            None,
            actor.actor_id().as_str(),
            &now,
            "group.link.add",
            None,
            None,
            HistoryOutcome::Succeeded,
            None,
            Some(
                &json!({"group_id": group_id, "link_id": link_id, "kind": kind, "path": path,
                       "required": required, "reason": reason})
                .to_string(),
            ),
            None,
        )?;
        transaction.commit()?;
        self.get(&group_id)
    }
}

impl GroupRepository {
    pub fn link_remove(
        &self,
        group_id: &str,
        link_id: &str,
        reason: &str,
        actor: &ActorContext,
    ) -> Result<Group, StoreError> {
        let requested = json!({"group_id": group_id, "link_id": link_id});
        match self.link_remove_inner(group_id, link_id, reason, actor) {
            Ok(group) => Ok(group),
            Err(error) => {
                self.record_group_rejection(actor, "group.link.remove", &requested, &error)?;
                Err(error)
            }
        }
    }

    fn link_remove_inner(
        &self,
        group_id: &str,
        link_id: &str,
        reason: &str,
        actor: &ActorContext,
    ) -> Result<Group, StoreError> {
        let reason = reason_text(reason)?;
        let group_id = bounded(group_id, 128, "group_id")?;
        let link_id = bounded(link_id, 128, "link_id")?;
        let mut connection = self.store.connection()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_group(&transaction, &group_id)?;
        let owned: Option<String> = transaction
            .query_row(
                "SELECT link_id FROM task_group_links WHERE group_id = ?1 AND link_id = ?2",
                params![group_id, link_id],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        if owned.is_none() {
            return Err(StoreError::GroupLinkNotFound {
                group_id: group_id.clone(),
                link_id,
            });
        }
        transaction.execute(
            "DELETE FROM task_group_links WHERE group_id = ?1 AND link_id = ?2",
            params![group_id, link_id],
        )?;
        let order: Vec<(String,)> = {
            let mut statement = transaction.prepare(
                "SELECT link_id FROM task_group_links WHERE group_id = ?1
                 ORDER BY position, link_id",
            )?;
            let rows = statement
                .query_map(params![group_id], |row| row.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            rows.into_iter().map(|id| (id,)).collect()
        };
        for (index, (id,)) in order.iter().enumerate() {
            transaction.execute(
                "UPDATE task_group_links SET position = ?2 WHERE group_id = ?1 AND link_id = ?3",
                params![group_id, index as i64, id],
            )?;
        }
        self.touch(&transaction, &group_id)?;
        insert_history(
            &transaction,
            None,
            actor.actor_id().as_str(),
            &now_string(),
            "group.link.remove",
            None,
            None,
            HistoryOutcome::Succeeded,
            None,
            Some(&json!({"group_id": group_id, "link_id": link_id, "reason": reason}).to_string()),
            None,
        )?;
        transaction.commit()?;
        self.get(&group_id)
    }
}

fn require_group(transaction: &Transaction<'_>, group_id: &str) -> Result<(), StoreError> {
    let exists: Option<i64> = transaction
        .query_row(
            "SELECT 1 FROM task_groups WHERE group_id = ?1",
            params![group_id],
            |row| row.get::<_, i64>(0),
        )
        .optional()?;
    if exists.is_none() {
        return Err(StoreError::GroupNotFound(group_id.to_string()));
    }
    Ok(())
}

fn member_order(transaction: &Transaction<'_>, group_id: &str) -> Result<Vec<i64>, StoreError> {
    let mut statement = transaction.prepare(
        "SELECT task_id FROM task_group_members WHERE group_id = ?1
         ORDER BY position, created_at, task_id",
    )?;
    let rows = statement
        .query_map(params![group_id], |row| row.get::<_, i64>(0))?
        .collect::<Result<Vec<i64>, _>>()?;
    Ok(rows)
}

fn renumber_members(
    transaction: &Transaction<'_>,
    group_id: &str,
    order: &[i64],
) -> Result<(), StoreError> {
    for (index, task_id) in order.iter().enumerate() {
        transaction.execute(
            "UPDATE task_group_members SET position = ?2
             WHERE group_id = ?1 AND task_id = ?3",
            params![group_id, index as i64, task_id],
        )?;
    }
    Ok(())
}

fn load_link(
    transaction: &Transaction<'_>,
    group_id: &str,
    link_id: &str,
) -> Result<Option<GroupLink>, StoreError> {
    transaction
        .query_row(
            "SELECT link_id, kind, path, anchor, answers, open_when, required
             FROM task_group_links WHERE group_id = ?1 AND link_id = ?2",
            params![group_id, link_id],
            |row| {
                Ok(GroupLink {
                    id: row.get(0)?,
                    kind: row.get(1)?,
                    path: row.get(2)?,
                    anchor: row.get(3)?,
                    answers: row.get(4)?,
                    open_when: row.get(5)?,
                    required: row.get::<_, i64>(6)? != 0,
                })
            },
        )
        .optional()
        .map_err(StoreError::from)
}

use clap::{Args, CommandFactory, FromArgMatches, Parser, Subcommand, ValueEnum};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Write},
    path::PathBuf,
    process::{Command, Stdio},
};
use tempfile::NamedTempFile;
use todoing::{
    Store, Task as LegacyTask, TaskStatus, VERSION,
    config::ProjectConfig,
    domain::{ActorContext, ActorId, ProjectId, StatusId, TaskId, TaskOutcome},
    migration,
    storage::{
        DependencyState, Group, GroupInput, GroupRepository, GroupStateStatus, GroupUpdate,
        HintSurface, HistoryEntry, HistoryOutcome, LockGrant, NewTask, Store as SqliteStore,
        StoreError, Task as SqliteTask, TaskRepository, owner_id_for_root,
        task_locked_refusal_hint,
    },
};

mod scheduler;
mod sink;

#[cfg(not(windows))]
const GIT_HOOK_UNIX: &str = include_str!("../hooks/before-done-git");
#[cfg(not(windows))]
const OPENSPEC_HOOK_UNIX: &str = include_str!("../hooks/before-done-openspec");
#[cfg(windows)]
const GIT_HOOK_WINDOWS: &str = include_str!("../hooks/before-done-git.cmd");
#[cfg(windows)]
const OPENSPEC_HOOK_WINDOWS: &str = include_str!("../hooks/before-done-openspec.cmd");

#[derive(Parser)]
#[command(name="todoing", version=todoing::version_line(), about="Local, git-friendly task manager for AI agents and humans", disable_help_subcommand=true, arg_required_else_help=true)]
struct Cli {
    #[arg(long, global = true, help = "Emit machine-readable JSON")]
    json: bool,
    #[arg(
        long,
        global = true,
        help = "Actor identity recorded in task history (or TODOING_ACTOR_ID)"
    )]
    actor: Option<String>,
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    #[command(
        about = "Create a new task.",
        after_help = "Examples:\n  todoing add \"Ship the MVP\" -b \"short body\"\n  todoing add \"Ship the MVP\" --body-file notes.md\n  <producer> | todoing add \"Ship the MVP\" --body-file -\nA --body-file path (or stdin via \"-\") is read as UTF-8 and stored exactly as read, including any trailing newline."
    )]
    Add(AddArgs),
    #[command(name = "ls")]
    #[command(about = "List tasks, newest first.")]
    Ls(ListArgs),
    #[command(about = "Show a task as markdown with frontmatter.")]
    See(SeeArgs),
    #[command(about = "Open the task file in $EDITOR.")]
    Edit(EditArgs),
    #[command(
        about = "Replace the description body of a task.",
        after_help = "Examples:\n  todoing body 4 \"Replace description\"\n  todoing body 4 --body-file notes.md\n  <producer> | todoing body 4 --body-file -\nA --body-file path (or stdin via \"-\") is read as UTF-8 and stored exactly as read, including any trailing newline."
    )]
    Body(BodyArgs),
    #[command(
        about = "Append text to the description body of a task.",
        after_help = "Examples:\n  todoing append 4 \"Add details\"\n  todoing append 4 --body-file notes.md\n  <producer> | todoing append 4 --body-file -\nA --body-file path (or stdin via \"-\") is read as UTF-8 and appended exactly as read, including any trailing newline."
    )]
    Append(AppendArgs),
    #[command(
        about = "Change a task's status.",
        after_help = "Synonyms: `todoing complete` = first enabled status with outcome \"completed\"; `todoing cancel` = first enabled status with outcome \"cancelled\"; `todoing reopen` = first enabled status without an outcome. Movement between enabled statuses is free; [[transitions]] is deprecated and ignored. A reason is required for a backward move, for clearing a terminal outcome and for cancelling."
    )]
    Status(StatusArgs),
    #[command(about = "Modify task labels with add/remove operations.")]
    Label(LabelArgs),
    #[command(about = "Link a Git commit to a task.")]
    Commit(CommitArgs),
    #[command(about = "Delete a task.")]
    Delete(DeleteArgs),
    #[command(about = "Rebuild index.json from all task .md files.")]
    Reindex,
    #[command(about = "Show the installed todoing version or task versions.")]
    Version(VersionArgs),
    #[command(
        about = "Mark a task completed.",
        long_about = "Synonym of `todoing status <ID> <STATUS_ID> [--reason]`: moves the task to the first enabled status whose outcome is \"completed\" (see .todoing/config.toml)."
    )]
    Complete(TaskIdArgs),
    #[command(about = "Archive a task without changing its workflow status.")]
    Archive(TaskIdArgs),
    #[command(about = "Restore an archived task to the active task list.")]
    Restore(TaskIdArgs),
    #[command(
        about = "Cancel a task without deleting it.",
        long_about = "Synonym of `todoing status <ID> <STATUS_ID> [--reason]`: moves the task to the first enabled status whose outcome is \"cancelled\". --reason is required."
    )]
    Cancel(CancelArgs),
    #[command(
        about = "Reopen a completed or cancelled task.",
        long_about = "Synonym of `todoing status <ID> <STATUS_ID> [--reason]`: returns the task to a non-terminal status (the first enabled status without an outcome). --reason is required while the task is terminal."
    )]
    Reopen(ReopenArgs),
    #[command(about = "Manage task dependencies.")]
    Depends(DependsArgs),
    #[command(about = "Show task operation history.")]
    History(HistoryArgs),
    #[command(about = "Manage exclusive task locks.")]
    Lock(LockArgs),
    #[command(
        about = "Manage task groups.",
        after_help = "Changing the order or the membership of a group does not require a task lock. Membership and link changes are not gated by locks; they only need --reason."
    )]
    Group(GroupArgs),
    #[command(about = "Show project configuration.")]
    Config,
    #[command(about = "Initialize a new project-local SQLite task store.")]
    Init(InitArgs),
    #[command(about = "Set or inspect the project country and subdivision.")]
    Region(RegionArgs),
    #[command(about = "Refresh or inspect the local public-holiday dataset.")]
    Holidays(HolidaysArgs),
    #[command(about = "Migrate legacy Markdown tasks to SQLite.")]
    Migrate(MigrateArgs),
    #[command(about = "Verify the SQLite task store.")]
    Verify,
    #[command(about = "Create a verified SQLite snapshot.")]
    Snapshot(SnapshotArgs),
    #[command(about = "Verify a SQLite snapshot.")]
    SnapshotVerify(SnapshotVerifyArgs),
    #[command(about = "Restore the SQLite store from a verified snapshot.")]
    SnapshotRestore(SnapshotRestoreArgs),
    #[command(about = "Manage optional standard hooks.")]
    Hooks(HooksArgs),
    #[command(name = "__hook", hide = true)]
    InternalHook(InternalHookArgs),
    #[command(
        about = "Process one JSON API v1 request from stdin.",
        after_help = "Use --describe to print every operation with its required/optional args, error codes, and the response envelope; combine it with --json for machine-readable output. Operation contract: docs/api/v1/operations.md; schemas: docs/api/v1/request.schema.json and docs/api/v1/response.schema.json."
    )]
    Api(ApiArgs),
    #[command(about = "Plan and dispatch due alarm deliveries.")]
    Tick(TickArgs),
    #[command(about = "Start the embedded Kanban UI on a loopback port.")]
    Ui(UiArgs),
}

#[derive(Args)]
struct ApiArgs {
    #[arg(
        long,
        help = "Print the operation catalog and exit without reading a request"
    )]
    describe: bool,
}

#[derive(Args)]
struct UiArgs {
    #[arg(
        short = 'p',
        long = "port",
        default_value_t = 4174,
        help = "Loopback port to listen on"
    )]
    port: u16,
}

#[derive(Args)]
struct TickArgs {
    #[arg(
        long,
        default_value_t = 100,
        help = "Maximum deliveries claimed in one run"
    )]
    limit: usize,
    #[arg(
        long = "lease-seconds",
        default_value_t = 120,
        help = "Delivery claim lease duration"
    )]
    lease_seconds: u64,
    #[arg(
        long = "recovery-threshold-seconds",
        default_value_t = 600,
        help = "Treat a tick gap longer than this as downtime and summarize missed reminders"
    )]
    recovery_threshold_seconds: u64,
    #[arg(long, help = "Plan and persist deliveries without dispatching them")]
    plan_only: bool,
}

#[derive(Args)]
struct AddArgs {
    #[arg(help = "Task title")]
    title: String,
    #[arg(short = 'l', long = "label", help = "Attach a label (repeatable)")]
    labels: Vec<String>,
    #[arg(
        short = 's',
        long = "status",
        help = "Initial status (default: the first enabled configured status)"
    )]
    status: Option<String>,
    #[arg(
        short = 'b',
        long = "body",
        help = "Initial description body (exclusive with --body-file)"
    )]
    body: Option<String>,
    #[arg(
        long = "body-file",
        value_name = "PATH",
        help = "Read the initial body from PATH (\"-\" = stdin; exclusive with -b/--body)"
    )]
    body_file: Option<String>,
    #[arg(
        long,
        help = "Cancellation reason (required when --status cancels the task)"
    )]
    reason: Option<String>,
}
#[derive(Args)]
struct ListArgs {
    #[arg(
        short = 'n',
        long = "limit",
        default_value_t = 0,
        allow_negative_numbers = true,
        help = "Show only N newest tasks (0 = all)"
    )]
    limit: i64,
    #[arg(short = 's', long = "status", help = "Filter by status")]
    status: Option<String>,
    #[arg(
        short = 'l',
        long = "label",
        help = "Filter by label (repeatable, AND logic)"
    )]
    labels: Vec<String>,
    #[arg(
        short = 'q',
        long = "query",
        help = "Search query (case-insensitive, matches title/body/labels/status)"
    )]
    query: Option<String>,
    #[arg(
        short = 'r',
        long = "reverse",
        help = "Reverse sort order (oldest first)"
    )]
    reverse: bool,
    #[arg(long = "scan", help = "Bypass index, scan .md files directly")]
    scan: bool,
    #[arg(
        long = "archived",
        help = "List archived tasks instead of active tasks (SQLite mode)"
    )]
    archived: bool,
}
#[derive(Args)]
struct SeeArgs {
    #[arg(help = "Task ID, e.g. #1 or 1")]
    id: String,
}
#[derive(Args)]
struct EditArgs {
    #[arg(help = "Task ID to edit")]
    id: String,
}
#[derive(Args)]
struct BodyArgs {
    #[arg(help = "Task ID")]
    id: String,
    #[arg(help = "New description body text (or --body-file; exactly one is required)")]
    text: Option<String>,
    #[arg(
        long = "body-file",
        value_name = "PATH",
        help = "Read the new body from PATH (\"-\" = stdin; exclusive with the positional text)"
    )]
    body_file: Option<String>,
}
#[derive(Args)]
struct AppendArgs {
    #[arg(help = "Task ID")]
    id: String,
    #[arg(
        help = "Text to append to the description body (or --body-file; exactly one is required)"
    )]
    text: Option<String>,
    #[arg(
        long = "body-file",
        value_name = "PATH",
        help = "Read the appended text from PATH (\"-\" = stdin; exclusive with the positional text)"
    )]
    body_file: Option<String>,
}
#[derive(Args)]
struct StatusArgs {
    id: String,
    #[arg(help = "New status: todo, in_progress, done, cancelled")]
    new_status: String,
    #[arg(
        long,
        help = "Reason (required for a backward move, for clearing a terminal outcome and for cancelling)"
    )]
    reason: Option<String>,
}
#[derive(Args)]
struct LabelArgs {
    id: String,
    #[arg(required=true, num_args=1.., help="Label operations: +label to add, -label to remove")]
    ops: Vec<String>,
    #[arg(long="clear", action=clap::ArgAction::SetTrue, overrides_with="no_clear", help="Clear all labels before applying operations")]
    clear: bool,
    #[arg(long="no-clear", action=clap::ArgAction::SetTrue, overrides_with="clear")]
    no_clear: bool,
}
#[derive(Args)]
struct CommitArgs {
    id: String,
    sha: String,
}
#[derive(Args)]
struct DeleteArgs {
    id: String,
    #[arg(short = 'f', long = "force", help = "Skip confirmation")]
    force: bool,
}

#[derive(Args)]
struct TaskIdArgs {
    id: String,
}

#[derive(Args)]
struct VersionArgs {
    id: Option<String>,
    version_no: Option<i64>,
}

#[derive(Args)]
struct CancelArgs {
    id: String,
    #[arg(long)]
    reason: Option<String>,
}

#[derive(Args)]
struct ReopenArgs {
    id: String,
    #[arg(
        long,
        help = "Target status id (default: the first enabled status without an outcome)"
    )]
    status: Option<String>,
    // Pulled forward from tasks 5.2: D3 makes every reopen out of a terminal
    // status reason-mandatory, so the flag must exist for the CLI to be usable.
    #[arg(
        long,
        help = "Reason for reopening (required while the task is terminal)"
    )]
    reason: Option<String>,
}

#[derive(Args)]
struct DependsArgs {
    #[command(subcommand)]
    command: DependsCommands,
}

#[derive(Subcommand)]
enum DependsCommands {
    Add { id: String, depends_on: String },
    Remove { id: String, depends_on: String },
    List { id: String },
}

#[derive(Args)]
struct HistoryArgs {
    id: String,
    #[arg(long, default_value_t = 100)]
    limit: usize,
}

#[derive(Args)]
#[command(
    after_help = "A refused acquire means the lock is live: acquire never takes one over. \
                  After the lease plus the recovery grace elapses, run `lock recover <ID>` \
                  to take it over."
)]
struct LockArgs {
    #[command(subcommand)]
    command: LockCommands,
}

#[derive(Subcommand)]
enum LockCommands {
    #[command(about = "Acquire an exclusive lock; a live lock is never taken over.")]
    Acquire {
        #[arg(help = "Task ID, e.g. #1 or 1")]
        id: String,
    },
    #[command(about = "Take over a lock whose lease plus recovery grace has expired.")]
    Recover {
        #[arg(help = "Task ID, e.g. #1 or 1")]
        id: String,
    },
    #[command(about = "Renew the lease of a lock you hold.")]
    Heartbeat {
        #[arg(help = "Task ID, e.g. #1 or 1")]
        id: String,
        #[arg(help = "Owner ID returned by acquire")]
        owner_id: String,
        #[arg(help = "Fencing generation returned by acquire")]
        fencing_generation: i64,
    },
    #[command(
        about = "Release a lock you hold.",
        after_help = "Examples:\n  TODOING_LOCK_TOKEN=<token> todoing lock release <ID> <OWNER_ID> <FENCING_GENERATION>\nThe lock token is read from TODOING_LOCK_TOKEN and is never passed as an argument."
    )]
    Release {
        #[arg(help = "Task ID, e.g. #1 or 1")]
        id: String,
        #[arg(help = "Owner ID returned by acquire")]
        owner_id: String,
        #[arg(help = "Fencing generation returned by acquire")]
        fencing_generation: i64,
    },
}

#[derive(Args)]
struct GroupArgs {
    #[command(subcommand)]
    command: GroupCommands,
}

#[derive(Subcommand)]
enum GroupCommands {
    #[command(about = "Create a new group.")]
    Add {
        #[arg(long, help = "Client-chosen group ID")]
        id: String,
        #[arg(help = "Group title")]
        title: String,
        #[arg(long, help = "Group goal")]
        goal: String,
        #[arg(long, help = "Completion criterion for the group")]
        done_when: String,
    },
    #[command(about = "List groups with their state.")]
    Ls,
    #[command(about = "Show one group with members and links.")]
    Show {
        #[arg(help = "Group ID")]
        id: String,
    },
    #[command(
        about = "Update a group's title, goal, or done-when.",
        visible_alias = "update",
        after_help = "Examples:\n  todoing group set g-mvp --goal \"Core flow works end to end\" --reason \"Narrowed the scope\""
    )]
    Set {
        #[arg(help = "Group ID")]
        id: String,
        #[arg(long, help = "New group title")]
        title: Option<String>,
        #[arg(long, help = "New group goal")]
        goal: Option<String>,
        #[arg(long, help = "New completion criterion")]
        done_when: Option<String>,
        #[arg(
            long,
            help = "Reason recorded in group history (required for a change)"
        )]
        reason: Option<String>,
    },
    #[command(about = "Manage group membership.")]
    Member {
        #[command(subcommand)]
        command: GroupMemberCommands,
    },
    #[command(about = "Manage group link cards.")]
    Link {
        #[command(subcommand)]
        command: GroupLinkCommands,
    },
}

#[derive(Subcommand)]
enum GroupMemberCommands {
    #[command(
        about = "Add a task to a group.",
        after_help = "Examples:\n  todoing group member add g-mvp 3 --position 0 --reason \"Implements the core flow\""
    )]
    Add {
        #[arg(help = "Group ID")]
        group_id: String,
        #[arg(help = "Task ID, e.g. #1 or 1")]
        task_id: String,
        #[arg(long, help = "Insert position (0-based, shifts later members)")]
        position: i64,
        #[arg(long, help = "Reason recorded in group history (required)")]
        reason: Option<String>,
    },
    #[command(
        about = "Move a member to a new position or to another group.",
        visible_alias = "move",
        after_help = "Examples:\n  todoing group member mv g-mvp 3 --position 1 --reason \"Runs after task 2\"\n  todoing group member mv g-mvp 3 --to-group g-next --reason \"Next goal needs it\""
    )]
    Mv {
        #[arg(help = "Group ID")]
        group_id: String,
        #[arg(help = "Task ID, e.g. #1 or 1")]
        task_id: String,
        #[arg(
            long,
            help = "Target position (0-based; default: last with --to-group)",
            required_unless_present = "to_group"
        )]
        position: Option<i64>,
        #[arg(
            long,
            help = "Move the task to this group in one step instead of reordering in place"
        )]
        to_group: Option<String>,
        #[arg(long, help = "Reason recorded in group history (required)")]
        reason: Option<String>,
    },
    #[command(
        about = "Remove a member from a group.",
        after_help = "Examples:\n  todoing group member rm g-mvp 3 --reason \"Moved to its own group\""
    )]
    Rm {
        #[arg(help = "Group ID")]
        group_id: String,
        #[arg(help = "Task ID, e.g. #1 or 1")]
        task_id: String,
        #[arg(long, help = "Reason recorded in group history (required)")]
        reason: Option<String>,
    },
}

#[derive(Args)]
struct GroupLinkAddFlags {
    #[arg(
        long,
        help = "Existing link ID to replace in place (for example to promote it)"
    )]
    link_id: Option<String>,
    #[arg(long, help = "Link kind: document, specification, or url")]
    kind: String,
    #[arg(long, help = "Path or URL of the linked artifact")]
    path: String,
    #[arg(long, help = "Answers the link provides")]
    answers: String,
    #[arg(long, help = "Condition that keeps the link open")]
    open_when: String,
    #[arg(long, help = "Anchor inside the document")]
    anchor: Option<String>,
    #[arg(long, action = clap::ArgAction::SetTrue, help = "Count toward the required-link limit")]
    required: bool,
    #[arg(long, help = "Insert position (default: append)")]
    position: Option<i64>,
    #[arg(long, help = "Reason recorded in group history (required)")]
    reason: Option<String>,
}

#[derive(Subcommand)]
enum GroupLinkCommands {
    #[command(
        about = "Attach a link card to a group.",
        after_help = "Examples:\n  todoing group link add g-mvp --kind specification --path docs/core-flow.md --answers \"What counts as the core flow\" --open-when \"Design changes\" --reason \"Reference spec\""
    )]
    Add {
        #[arg(help = "Group ID")]
        group_id: String,
        #[command(flatten)]
        flags: GroupLinkAddFlags,
    },
    #[command(about = "List a group's link cards.")]
    Ls {
        #[arg(help = "Group ID")]
        group_id: String,
    },
    #[command(
        about = "Remove a link card from a group.",
        after_help = "Examples:\n  todoing group link rm g-mvp l-0a1b2c3d4e5f6071 --reason \"Superseded\""
    )]
    Rm {
        #[arg(help = "Group ID")]
        group_id: String,
        #[arg(help = "Link ID, e.g. l-1a2b3c4d")]
        link_id: String,
        #[arg(long, help = "Reason recorded in group history (required)")]
        reason: Option<String>,
    },
}

#[derive(Args)]
struct InitArgs {
    #[arg(long)]
    project_id: Option<String>,
    #[arg(
        long,
        value_name = "IANA_TZID",
        help = "Explicit project timezone (e.g. Europe/Berlin) when system detection is unavailable or a different project timezone is required"
    )]
    timezone_id: Option<String>,
    #[arg(
        long,
        value_name = "ISO_3166_1_ALPHA2",
        help = "Explicit project country code, e.g. ES"
    )]
    country_code: Option<String>,
    #[arg(
        long,
        value_name = "ISO_3166_2",
        requires = "country_code",
        help = "Explicit first-level subdivision, e.g. ES-MD"
    )]
    subdivision_code: Option<String>,
}

#[derive(Args)]
struct HolidaysArgs {
    #[command(subcommand)]
    command: HolidayCommands,
}

#[derive(Subcommand)]
enum HolidayCommands {
    #[command(about = "Explicitly download and install one year's public holidays.")]
    Refresh {
        #[arg(long)]
        year: i32,
    },
    #[command(about = "List installed local holiday datasets.")]
    Status,
}

#[derive(Args)]
struct RegionArgs {
    #[command(subcommand)]
    command: RegionCommands,
}

#[derive(Subcommand)]
enum RegionCommands {
    #[command(about = "Explicitly set the project country and optional first-level subdivision.")]
    Set {
        #[arg(long)]
        country_code: String,
        #[arg(long)]
        subdivision_code: Option<String>,
    },
    #[command(about = "Show the configured project region and current system-region status.")]
    Status,
}

#[derive(Args)]
struct MigrateArgs {
    #[arg(long)]
    project_id: String,
    #[arg(long)]
    dry_run: bool,
}

#[derive(Args)]
struct SnapshotArgs {
    path: PathBuf,
    #[arg(long)]
    overwrite: bool,
}

#[derive(Args)]
struct SnapshotVerifyArgs {
    path: PathBuf,
}

#[derive(Args)]
struct SnapshotRestoreArgs {
    path: PathBuf,
    #[arg(long)]
    sha256: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EditableFrontmatter {
    id: i64,
    added_at: String,
    status: String,
    title: String,
    #[serde(default)]
    labels: Vec<String>,
    #[serde(default)]
    commits: Vec<String>,
    // Accepted so `deny_unknown_fields` does not reject task frontmatter that carries
    // archived metadata. The edit intentionally preserves the original archived state
    // (the resulting SqliteTask is built from `original`, not `parsed`), so these
    // deserialized values are never read.
    #[serde(default)]
    #[allow(dead_code)]
    archived_at: Option<String>,
    #[serde(default)]
    #[allow(dead_code)]
    archived_by: Option<String>,
    // Same pattern as the archived metadata: `returns` is derived at read
    // time, accepted here so editing a task with a positive count does not
    // trip `deny_unknown_fields`. The value is never read back.
    #[serde(default)]
    #[allow(dead_code)]
    returns: u64,
    // Same pattern again: `group` and `depends` are derived at read time and
    // printed on the see card, so the edit frontmatter may carry them. The
    // edited task keeps the original values, which are never read back.
    #[serde(default)]
    #[allow(dead_code)]
    group: Option<String>,
    #[serde(default)]
    #[allow(dead_code)]
    depends: Vec<i64>,
}

#[derive(Args)]
struct HooksArgs {
    #[command(subcommand)]
    command: HooksCommands,
}

#[derive(Subcommand)]
enum HooksCommands {
    Status,
    Install {
        #[arg(value_enum)]
        hook: HookSelection,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum HookSelection {
    Git,
    Openspec,
    All,
}

#[derive(Args)]
struct InternalHookArgs {
    name: String,
}

fn fail(message: impl AsRef<str>) -> ! {
    eprintln!("Error: {}", message.as_ref());
    std::process::exit(1)
}
fn task_or_fail(store: &Store, raw: &str) -> (i64, LegacyTask) {
    let id = Store::resolve_id(raw).unwrap_or_else(|e| fail(e));
    let task = store
        .read_task(id)
        .unwrap_or_else(|e| fail(e))
        .unwrap_or_else(|| fail(format!("Task #{} not found.", id)));
    (id, task)
}
fn emit_json<T: Serialize>(value: &T) {
    println!(
        "{}",
        serde_json::to_string(value).unwrap_or_else(|e| fail(e.to_string()))
    );
}
fn emit_task(task: &LegacyTask, json: bool, human: String) {
    if json {
        emit_json(task);
    } else {
        println!("{}", human);
    }
}

/// Resolves the body source shared by `add`, `body`, and `append`: inline text
/// or `--body-file <PATH>` (`-` reads stdin). Content is used exactly as read.
/// Returns `None` when neither source was supplied; the caller decides whether
/// that is an error (`body`/`append`) or the empty default (`add`).
fn resolve_body_source(
    json_output: bool,
    text: Option<String>,
    body_file: Option<String>,
) -> Option<String> {
    match (text, body_file) {
        (Some(_), Some(_)) => cli_failure(
            json_output,
            "invalid_request",
            2,
            "Provide the body text or --body-file, not both.",
            false,
        ),
        (Some(text), None) => Some(text),
        (None, Some(source)) => Some(read_body_source(json_output, &source)),
        (None, None) => None,
    }
}

fn require_body_source(json_output: bool, resolved: Option<String>) -> String {
    resolved.unwrap_or_else(|| {
        cli_failure(
            json_output,
            "invalid_request",
            2,
            "A body is required: pass the text or --body-file <PATH> (\"-\" reads stdin).",
            false,
        )
    })
}

fn read_body_source(json_output: bool, source: &str) -> String {
    let read = if source == "-" {
        let mut buffer = String::new();
        std::io::stdin().read_to_string(&mut buffer).map(|_| buffer)
    } else {
        fs::read_to_string(source)
    };
    read.unwrap_or_else(|error| {
        let target = if source == "-" {
            "stdin".to_owned()
        } else {
            format!("'{source}'")
        };
        cli_failure(
            json_output,
            "io_error",
            5,
            format!("Cannot read body from {target}: {error}"),
            false,
        )
    })
}

fn run_hook(name: &str, task: &LegacyTask) -> Result<(), String> {
    let hooks = PathBuf::from(".todoing").join("hooks");
    #[cfg(windows)]
    let candidates = [
        hooks.join(format!("{}.cmd", name)),
        hooks.join(format!("{}.bat", name)),
    ];
    #[cfg(not(windows))]
    let candidates = [hooks.join(name)];
    let Some(path) = candidates.iter().find(|p| p.is_file()) else {
        return Ok(());
    };

    #[cfg(windows)]
    let mut command = Command::new("cmd");
    #[cfg(windows)]
    command.arg("/C").arg(path);
    #[cfg(not(windows))]
    let mut command = Command::new(path);

    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| format!("Cannot start {} hook: {}", name, e))?;
    let payload = serde_json::to_vec(task).map_err(|e| e.to_string())?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| "Hook stdin unavailable".to_string())?;
    let write_result = stdin.write_all(&payload);
    drop(stdin);
    if let Err(error) = write_result
        && error.kind() != std::io::ErrorKind::BrokenPipe
    {
        let _ = child.kill();
        let _ = child.wait();
        return Err(error.to_string());
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    if !status.success() {
        return Err(format!(
            "{} hook rejected the operation (exit code {}).",
            name,
            status.code().unwrap_or(1)
        ));
    }
    Ok(())
}

fn standard_hook_names(selection: HookSelection) -> Vec<&'static str> {
    match selection {
        HookSelection::Git => vec!["before-done-git"],
        HookSelection::Openspec => vec!["before-done-openspec"],
        HookSelection::All => vec!["before-done-git", "before-done-openspec"],
    }
}

#[cfg(windows)]
fn hook_candidates(name: &str) -> Vec<PathBuf> {
    let dir = PathBuf::from(".todoing").join("hooks");
    vec![
        dir.join(format!("{}.cmd", name)),
        dir.join(format!("{}.bat", name)),
    ]
}
#[cfg(not(windows))]
fn hook_candidates(name: &str) -> Vec<PathBuf> {
    vec![PathBuf::from(".todoing").join("hooks").join(name)]
}

fn hook_installed(name: &str) -> bool {
    hook_candidates(name).iter().any(|path| path.is_file())
}

fn bundled_hook(name: &str) -> Result<&'static str, String> {
    #[cfg(windows)]
    {
        match name {
            "before-done-git" => Ok(GIT_HOOK_WINDOWS),
            "before-done-openspec" => Ok(OPENSPEC_HOOK_WINDOWS),
            _ => Err(format!("Unknown standard hook '{}'.", name)),
        }
    }
    #[cfg(not(windows))]
    {
        match name {
            "before-done-git" => Ok(GIT_HOOK_UNIX),
            "before-done-openspec" => Ok(OPENSPEC_HOOK_UNIX),
            _ => Err(format!("Unknown standard hook '{}'.", name)),
        }
    }
}

fn install_hook(name: &str) -> Result<bool, String> {
    if hook_installed(name) {
        return Ok(false);
    }
    let dir = PathBuf::from(".todoing").join("hooks");
    fs::create_dir_all(&dir).map_err(|e| format!("Cannot create hooks directory: {}", e))?;
    let target = hook_candidates(name)
        .into_iter()
        .next()
        .ok_or_else(|| "No hook path available".to_string())?;
    let mut temp = NamedTempFile::new_in(&dir)
        .map_err(|e| format!("Cannot create temporary hook file: {}", e))?;
    temp.write_all(bundled_hook(name)?.as_bytes())
        .map_err(|e| format!("Cannot write hook: {}", e))?;
    temp.as_file()
        .sync_all()
        .map_err(|e| format!("Cannot sync hook: {}", e))?;
    temp.persist(&target)
        .map_err(|e| format!("Cannot install hook: {}", e.error))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = fs::metadata(&target)
            .map_err(|e| e.to_string())?
            .permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(&target, permissions)
            .map_err(|e| format!("Cannot make hook executable: {}", e))?;
    }
    Ok(true)
}

fn show_hook_status(json: bool) {
    let hooks = ["before-done-git", "before-done-openspec"];
    let missing = hooks.iter().any(|name| !hook_installed(name));
    if json {
        let rows: Vec<_> = hooks
            .iter()
            .map(|name| {
                serde_json::json!({
                    "name": name,
                    "installed": hook_installed(name)
                })
            })
            .collect();
        cli_success(
            true,
            serde_json::json!({
                "hooks": rows,
                "agent_action": if missing { "ask_user_before_install" } else { "none" }
            }),
            "",
        );
    } else {
        for name in hooks {
            println!(
                "{}: {}",
                name,
                if hook_installed(name) {
                    "installed"
                } else {
                    "not installed"
                }
            );
        }
        if missing {
            println!("Some standard hooks are missing. Ask the user before installing them.");
        }
    }
}

fn install_hooks(selection: HookSelection, json: bool) {
    let mut installed = Vec::new();
    let mut already_installed = Vec::new();
    for name in standard_hook_names(selection) {
        match install_hook(name) {
            Ok(true) => installed.push(name),
            Ok(false) => already_installed.push(name),
            Err(error) => fail(error),
        }
    }
    if json {
        cli_success(
            true,
            serde_json::json!({
                "installed": installed,
                "already_installed": already_installed
            }),
            "",
        );
    } else {
        for name in installed {
            println!("Installed {}.", name);
        }
        for name in already_installed {
            println!("{} is already present; left unchanged.", name);
        }
    }
}

fn run_internal_hook(name: &str) -> Result<(), String> {
    let mut payload = Vec::new();
    std::io::stdin()
        .read_to_end(&mut payload)
        .map_err(|e| format!("Cannot read task data: {}", e))?;
    let task: LegacyTask =
        serde_json::from_slice(&payload).map_err(|e| format!("Invalid task data: {}", e))?;
    match name {
        "before-done-git" => {
            if task.commits.is_empty() {
                return Err(format!("Task #{} has no linked Git commits.", task.id));
            }
            for sha in &task.commits {
                let spec = format!("{}^{{commit}}", sha);
                let output = Command::new("git")
                    .arg("cat-file")
                    .arg("-e")
                    .arg(&spec)
                    .output()
                    .map_err(|e| format!("Cannot run git: {}", e))?;
                if !output.status.success() {
                    return Err(format!(
                        "Linked Git commit {} for task #{} does not exist in this repository.",
                        sha, task.id
                    ));
                }
            }
            Ok(())
        }
        "before-done-openspec" => {
            let changes = PathBuf::from("openspec/changes");
            if !changes.is_dir() {
                return Ok(());
            }
            let entries = fs::read_dir(&changes)
                .map_err(|e| format!("Cannot read OpenSpec changes directory: {}", e))?;
            for entry in entries {
                let entry = entry.map_err(|e| e.to_string())?;
                let path = entry.path();
                if !path.is_dir() || entry.file_name().to_string_lossy() == "archive" {
                    continue;
                }
                let tasks_file = path.join("tasks.md");
                if !tasks_file.is_file() {
                    continue;
                }
                let content = fs::read_to_string(&tasks_file)
                    .map_err(|e| format!("Cannot read {}: {}", tasks_file.display(), e))?;
                for (index, line) in content.lines().enumerate() {
                    let item = line.trim_start();
                    if item.starts_with("- [ ]")
                        || item.starts_with("* [ ]")
                        || item.starts_with("+ [ ]")
                    {
                        return Err(format!(
                            "OpenSpec checklist is incomplete: {}:{}: {}",
                            tasks_file.display(),
                            index + 1,
                            item
                        ));
                    }
                }
            }
            Ok(())
        }
        _ => Err(format!("Unknown internal hook '{}'.", name)),
    }
}

/// The legacy Markdown store has no operation history, so cancellation is only
/// accepted with an explicit reason; the reason is persisted in the task's
/// frontmatter (`cancel_reason`) and shown by `todoing see`.
fn require_legacy_cancel_reason(json_output: bool, reason: Option<&str>) {
    if reason.map(str::trim).unwrap_or("").is_empty() {
        cli_failure(
            json_output,
            "cancel_reason_required",
            2,
            "Cancelling a task requires a reason. Pass --reason, or run 'todoing migrate' and use 'todoing cancel <id> --reason <text>' so the reason is recorded in the task history.",
            false,
        );
    }
}

fn run_legacy(cli: Cli) {
    let json = cli.json;
    let store = Store::current();
    match cli.command {
        Some(Commands::Add(a)) => {
            // The legacy backend has no status configuration; todo is the default.
            let status = match &a.status {
                Some(value) => TaskStatus::parse(value).unwrap_or_else(|e| fail(e)),
                None => TaskStatus::Todo,
            };
            if status == TaskStatus::Cancelled {
                require_legacy_cancel_reason(json, a.reason.as_deref());
            }
            let body = resolve_body_source(json, a.body, a.body_file).unwrap_or_default();
            let mut task = LegacyTask::new(store.next_id(), a.title, status, a.labels, body);
            if status == TaskStatus::Cancelled {
                task.cancel_reason = a.reason.map(|reason| reason.trim().to_owned());
            }
            task.validate_for_creation().unwrap_or_else(|e| fail(e));
            if task.status == TaskStatus::Done {
                run_hook("before-done-git", &task).unwrap_or_else(|e| fail(e));
                run_hook("before-done-openspec", &task).unwrap_or_else(|e| fail(e));
                run_hook("before-done", &task).unwrap_or_else(|e| fail(e));
            }
            run_hook("on-create", &task).unwrap_or_else(|e| fail(e));
            store.write_task(&task).unwrap_or_else(|e| fail(e));
            store.sync_mutation(&task).unwrap_or_else(|e| fail(e));
            emit_task(&task, json, format!("(#{}) {}", task.id, task.title));
        }
        Some(Commands::Ls(a)) => {
            if a.archived {
                cli_failure(
                    json,
                    "invalid_request",
                    2,
                    "--archived requires the SQLite store; run 'todoing migrate' first",
                    false,
                );
            }
            if a.scan {
                store.rebuild_index().unwrap_or_else(|e| fail(e));
            }
            let status = a
                .status
                .as_deref()
                .map(TaskStatus::parse)
                .transpose()
                .unwrap_or_else(|e| fail(e));
            let tasks = store
                .filter(status, &a.labels, a.limit, a.query.as_deref(), a.reverse)
                .unwrap_or_else(|e| fail(e));
            if json {
                emit_json(&tasks);
            } else if tasks.is_empty() {
                println!("No tasks.");
            } else {
                for t in tasks {
                    println!("{}", t.format_list());
                }
            }
        }
        Some(Commands::See(a)) => {
            let (_, task) = task_or_fail(&store, &a.id);
            if json {
                emit_json(&task);
            } else {
                print!("{}", task.format_see());
            }
        }
        Some(Commands::Edit(a)) => {
            let id = Store::resolve_id(&a.id).unwrap_or_else(|e| fail(e));
            let path = std::env::current_dir()
                .unwrap_or_default()
                .join(".todoing/tasks")
                .join(format!("{}.md", id));
            if !path.is_file() {
                fail(format!("Task #{} not found.", id));
            }
            let editor = std::env::var("EDITOR").unwrap_or_else(|_| "vim".into());
            let status = Command::new(editor)
                .arg(path)
                .status()
                .unwrap_or_else(|e| fail(e.to_string()));
            if !status.success() {
                fail(format!(
                    "Editor exited with code {}",
                    status.code().unwrap_or(1)
                ));
            }
            store.rebuild_index().unwrap_or_else(|e| fail(e));
            if json {
                let (_, task) = task_or_fail(&store, &id.to_string());
                emit_json(&task);
            }
        }
        Some(Commands::Body(a)) => {
            let text = require_body_source(json, resolve_body_source(json, a.text, a.body_file));
            let (_, mut task) = task_or_fail(&store, &a.id);
            task.body = text;
            store.write_task(&task).unwrap_or_else(|e| fail(e));
            store.sync_mutation(&task).unwrap_or_else(|e| fail(e));
            emit_task(&task, json, format!("(#{}) body updated.", task.id));
        }
        Some(Commands::Append(a)) => {
            let text = require_body_source(json, resolve_body_source(json, a.text, a.body_file));
            let (_, mut task) = task_or_fail(&store, &a.id);
            if task.body.is_empty() {
                task.body = text;
            } else {
                task.body = format!("{}\n\n{}", task.body, text);
            }
            store.write_task(&task).unwrap_or_else(|e| fail(e));
            store.sync_mutation(&task).unwrap_or_else(|e| fail(e));
            emit_task(&task, json, format!("(#{}) body appended.", task.id));
        }
        Some(Commands::Status(a)) => {
            let (_, mut task) = task_or_fail(&store, &a.id);
            let next = TaskStatus::parse(&a.new_status).unwrap_or_else(|e| fail(e));
            if next == TaskStatus::Cancelled {
                require_legacy_cancel_reason(json, a.reason.as_deref());
            }
            if next == TaskStatus::Done && task.status != TaskStatus::Done {
                run_hook("before-done-git", &task).unwrap_or_else(|e| fail(e));
                run_hook("before-done-openspec", &task).unwrap_or_else(|e| fail(e));
                run_hook("before-done", &task).unwrap_or_else(|e| fail(e));
            }
            task.status = next;
            if next == TaskStatus::Cancelled {
                task.cancel_reason = a.reason.map(|reason| reason.trim().to_owned());
            }
            store.write_task(&task).unwrap_or_else(|e| fail(e));
            store.sync_mutation(&task).unwrap_or_else(|e| fail(e));
            emit_task(
                &task,
                json,
                format!(
                    "(#{}) status -> {{{}}} {}",
                    task.id,
                    task.status.icon(),
                    task.status.as_str()
                ),
            );
        }
        Some(Commands::Label(a)) => {
            let (_, mut task) = task_or_fail(&store, &a.id);
            let mut current = if a.clear && !a.no_clear {
                Vec::new()
            } else {
                task.labels.clone()
            };
            let mut adds = Vec::new();
            let mut removes = std::collections::HashSet::new();
            for op in a.ops {
                if let Some(v) = op.strip_prefix('+') {
                    adds.push(v.to_string());
                } else if let Some(v) = op.strip_prefix('-') {
                    removes.insert(v.to_string());
                } else {
                    fail(format!(
                        "Invalid label operation '{}'. Use +label to add or -label to remove.",
                        op
                    ));
                }
            }
            for r in removes {
                if let Some(pos) = current.iter().position(|x| x == &r) {
                    current.remove(pos);
                }
            }
            current.extend(adds);
            let mut seen = std::collections::HashSet::new();
            task.labels = current
                .into_iter()
                .filter(|x| seen.insert(x.clone()))
                .collect();
            store.write_task(&task).unwrap_or_else(|e| fail(e));
            store.sync_mutation(&task).unwrap_or_else(|e| fail(e));
            emit_task(
                &task,
                json,
                format!("(#{}) labels -> [{}]", task.id, task.labels.join(", ")),
            );
        }
        Some(Commands::Commit(a)) => {
            let (_, mut task) = task_or_fail(&store, &a.id);
            let spec = format!("{}^{{commit}}", a.sha);
            let output = Command::new("git")
                .arg("rev-parse")
                .arg("--verify")
                .arg(&spec)
                .output()
                .unwrap_or_else(|e| fail(format!("Cannot run git: {}", e)));
            if !output.status.success() {
                fail(format!(
                    "'{}' is not a valid Git commit in this repository.",
                    a.sha
                ));
            }
            let sha = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !task.commits.contains(&sha) {
                task.commits.push(sha);
            }
            store.write_task(&task).unwrap_or_else(|e| fail(e));
            store.sync_mutation(&task).unwrap_or_else(|e| fail(e));
            emit_task(&task, json, format!("(#{}) commit linked.", task.id));
        }
        Some(Commands::Delete(_)) => {
            cli_failure(
                json,
                "invalid_request",
                2,
                "Physical deletion is disabled. Use 'todoing cancel <id>' to retain the task and record its cancellation.",
                false,
            );
        }
        Some(Commands::Reindex) => {
            let tasks = store.rebuild_index().unwrap_or_else(|e| fail(e));
            if json {
                emit_json(&tasks);
            } else {
                println!("Index rebuilt: {} tasks.", tasks.len());
            }
        }
        Some(Commands::Version(args)) if args.id.is_none() => {
            if json {
                emit_json(
                    &serde_json::json!({"version": VERSION, "commit": todoing::BUILD_COMMIT}),
                );
            } else {
                // Compatibility: plain stdout must stay the bare semver.
                println!("{}", VERSION);
            }
        }
        Some(Commands::Hooks(args)) => match args.command {
            HooksCommands::Status => show_hook_status(json),
            HooksCommands::Install { hook } => install_hooks(hook, json),
        },
        Some(Commands::InternalHook(args)) => {
            run_internal_hook(&args.name).unwrap_or_else(|e| fail(e))
        }
        Some(Commands::Api(args)) => {
            if args.describe {
                todoing::api::describe(json);
            } else {
                todoing::api::run();
            }
        }
        Some(Commands::Init(_)) => {
            fail("The init command requires the SQLite initialization path.")
        }
        Some(Commands::Holidays(_)) => {
            fail("Holiday datasets require the initialized SQLite project store.")
        }
        Some(Commands::Region(_)) => {
            fail("Project region settings require the initialized SQLite project store.")
        }
        Some(Commands::Archive(_)) | Some(Commands::Restore(_)) => {
            cli_failure(
                json,
                "invalid_request",
                2,
                "Archive and restore require the SQLite store. Run 'todoing migrate --project-id <id>' first.",
                false,
            );
        }
        Some(Commands::Version(_))
        | Some(Commands::Complete(_))
        | Some(Commands::Cancel(_))
        | Some(Commands::Reopen(_))
        | Some(Commands::Depends(_))
        | Some(Commands::History(_))
        | Some(Commands::Lock(_))
        | Some(Commands::Group(_))
        | Some(Commands::Config)
        | Some(Commands::Migrate(_))
        | Some(Commands::Verify)
        | Some(Commands::Snapshot(_))
        | Some(Commands::SnapshotVerify(_))
        | Some(Commands::SnapshotRestore(_))
        | Some(Commands::Ui(_))
        | Some(Commands::Tick(_)) => fail(
            "This command requires the SQLite store. Run 'todoing migrate --project-id <id>' first.",
        ),
        None => {}
    }
}

struct SqliteContext {
    store: SqliteStore,
    config: ProjectConfig,
    repository: TaskRepository,
    lock_service: todoing::storage::TaskLockService,
    actor: ActorContext,
}

fn cli_success(json_output: bool, data: serde_json::Value, human: impl AsRef<str>) {
    if json_output {
        println!(
            "{}",
            serde_json::json!({
                "api_version": 1,
                "ok": true,
                "data": data
            })
        );
    } else {
        println!("{}", human.as_ref());
    }
}

fn cli_success_with_groups(
    json_output: bool,
    data: serde_json::Value,
    groups: Option<serde_json::Value>,
    human: impl AsRef<str>,
) {
    if json_output {
        let mut envelope = serde_json::json!({
            "api_version": 1,
            "ok": true,
            "data": data
        });
        if let Some(groups) = groups {
            envelope["groups"] = groups;
        }
        println!("{}", envelope);
    } else {
        println!("{}", human.as_ref());
    }
}

fn cli_failure(
    json_output: bool,
    code: &str,
    exit_code: i32,
    message: impl AsRef<str>,
    retryable: bool,
) -> ! {
    cli_failure_with_hint(json_output, code, exit_code, message, retryable, None)
}

/// D6: refusal failures name the exact next command or field. `hint` appears
/// in the JSON envelope (additive) and as `Hint: <text>` on stderr after the
/// `Error: <text>` line. Non-status failures stay hint-free.
fn cli_failure_with_hint(
    json_output: bool,
    code: &str,
    exit_code: i32,
    message: impl AsRef<str>,
    retryable: bool,
    hint: Option<String>,
) -> ! {
    let message = message.as_ref();
    eprintln!("Error: {message}");
    if let Some(hint) = &hint {
        eprintln!("Hint: {hint}");
    }
    if json_output {
        let mut error = serde_json::json!({
            "code": code,
            "message": message,
            "retryable": retryable,
            "details": {}
        });
        if let Some(hint) = &hint {
            error["hint"] = serde_json::json!(hint);
        }
        println!(
            "{}",
            serde_json::json!({
                "api_version": 1,
                "ok": false,
                "error": error
            })
        );
    }
    std::process::exit(exit_code);
}

fn fail_store(json_output: bool, error: StoreError) -> ! {
    fail_store_with_task(json_output, error, None)
}

/// Status-pipeline refusals know the task id, so their hint can carry a
/// command that is pasted as-is (D6).
fn fail_store_for_task(json_output: bool, task_id: TaskId, error: StoreError) -> ! {
    fail_store_with_task(json_output, error, Some(task_id.get()))
}

fn fail_store_with_task(json_output: bool, error: StoreError, task_id: Option<i64>) -> ! {
    let (code, exit_code, retryable) = store_failure(&error);
    cli_failure_with_hint(
        json_output,
        code,
        exit_code,
        error.to_string(),
        retryable,
        error.refusal_hint(HintSurface::Cli, task_id),
    )
}

fn store_failure(error: &StoreError) -> (&'static str, i32, bool) {
    match error {
        StoreError::TaskNotFound(_) => ("task_not_found", 3, false),
        StoreError::VersionNotFound { .. } => ("version_not_found", 3, false),
        StoreError::DependencyNotFound(_) => ("dependency_not_found", 3, false),
        StoreError::TaskTerminal => ("task_terminal", 4, false),
        StoreError::TaskArchived => ("task_archived", 4, false),
        StoreError::TaskLocked | StoreError::LockCredentialRequired => ("task_locked", 4, true),
        StoreError::LockExpired => ("lock_expired", 4, false),
        StoreError::StaleLock => ("stale_lock", 4, false),
        StoreError::InvalidStatus(_) => ("invalid_status", 2, false),
        StoreError::InvalidStatusTransition(_) => ("invalid_status_transition", 4, false),
        StoreError::ReasonRequired { .. } => ("reason_required", 2, false),
        StoreError::TargetStatusUnavailable { .. } => ("target_status_unavailable", 2, false),
        StoreError::StateMismatch(_) => ("state_mismatch", 70, false),
        StoreError::DependencyCycle => ("dependency_cycle", 4, false),
        StoreError::GroupNotFound(_) => ("group_not_found", 3, false),
        StoreError::GroupMemberNotFound { .. } => ("group_member_not_found", 3, false),
        StoreError::GroupLinkNotFound { .. } => ("group_link_not_found", 3, false),
        StoreError::GroupMemberConflict { .. } => ("group_member_conflict", 2, false),
        StoreError::GroupRequiredLinkLimit => ("group_required_link_limit", 4, false),
        StoreError::GroupAlreadyExists { .. } => ("group_already_exists", 4, false),
        StoreError::GroupReasonRequired => ("group_reason_required", 2, false),
        StoreError::GroupInvalid(_) => ("invalid_request", 2, false),
        StoreError::InvalidConfig(_) => ("config_invalid", 2, false),
        StoreError::ProjectIdMismatch { .. } => ("project_id_mismatch", 2, false),
        StoreError::AlreadyExists(_) => ("invalid_request", 2, false),
        StoreError::NotInitialized => ("migration_conflict", 6, false),
        StoreError::InvalidTask(_) => ("invalid_request", 2, false),
        StoreError::HistoryRecordFailed(_) => ("history_record_failed", 5, false),
        StoreError::IntegrityCheckFailed(_)
        | StoreError::ForeignKeyViolations(_)
        | StoreError::MigrationChecksumMismatch { .. }
        | StoreError::UnsupportedSchemaVersion(_)
        | StoreError::MissingMetadata(_)
        | StoreError::InvalidMetadata(_) => ("store_corrupt", 5, false),
        StoreError::Sqlite(rusqlite::Error::SqliteFailure(code, _))
            if code.code == rusqlite::ErrorCode::DatabaseBusy
                || code.code == rusqlite::ErrorCode::DatabaseLocked =>
        {
            ("store_busy", 5, true)
        }
        StoreError::Sqlite(_) | StoreError::Io(_) => ("io_error", 5, false),
    }
}

/// Group refusals (D, #41) carry a hint built from the arguments of the
/// failed call; `hint` wins over the generic per-error hint.
fn fail_group(
    json_output: bool,
    error: StoreError,
    hint: impl FnOnce(&StoreError) -> Option<String>,
) -> ! {
    let (code, exit_code, retryable) = store_failure(&error);
    let hint = hint(&error).or_else(|| error.refusal_hint(HintSurface::Cli, None));
    cli_failure_with_hint(
        json_output,
        code,
        exit_code,
        error.to_string(),
        retryable,
        hint,
    )
}

/// A live-lock refusal of `lock acquire` follows D6: it names the only way
/// out (`lock recover`) and the wait window (lease + recovery grace). Code,
/// exit code, and retryable flag stay as `fail_store` maps them.
fn fail_lock_acquire(
    json_output: bool,
    error: StoreError,
    task_id: TaskId,
    config: &ProjectConfig,
) -> ! {
    if matches!(&error, StoreError::TaskLocked) {
        cli_failure_with_hint(
            json_output,
            "task_locked",
            4,
            error.to_string(),
            true,
            Some(task_locked_refusal_hint(
                HintSurface::Cli,
                Some(task_id.get()),
                config.locking.lease_seconds,
                config.locking.recovery_grace_seconds,
            )),
        )
    } else {
        fail_store(json_output, error)
    }
}

fn parse_cli_task_id(raw: &str, json_output: bool) -> TaskId {
    let parsed = raw
        .strip_prefix('#')
        .unwrap_or(raw)
        .parse::<i64>()
        .ok()
        .and_then(|value| TaskId::new(value).ok());
    parsed.unwrap_or_else(|| {
        cli_failure(
            json_output,
            "invalid_request",
            2,
            format!("Invalid task ID '{raw}'"),
            false,
        )
    })
}

fn open_sqlite_context(
    root: &std::path::Path,
    _actor_raw: &str,
    json_output: bool,
    required_operation: &str,
) -> SqliteContext {
    let store =
        SqliteStore::open(root, None).unwrap_or_else(|error| fail_store(json_output, error));
    if let Err(message) = todoing::security::authorize_operation(root, required_operation) {
        todoing::security::record_denial(root, "cli", required_operation, &message);
        let code = if message.starts_with("auth.permission_denied") {
            "auth.permission_denied"
        } else {
            "auth.store_acl_invalid"
        };
        cli_failure(json_output, code, 4, message, false);
    }
    let config_path = root.join(".todoing").join("config.toml");
    let config_text = fs::read_to_string(&config_path).unwrap_or_else(|error| {
        cli_failure(
            json_output,
            "config_invalid",
            2,
            format!("Cannot read {}: {error}", config_path.display()),
            false,
        )
    });
    let config = ProjectConfig::from_toml(&config_text).unwrap_or_else(|error| {
        cli_failure(json_output, "config_invalid", 2, error.to_string(), false)
    });
    let actor_id = ActorId::new(
        todoing::security::actor_key("cli").unwrap_or_else(|message| {
            cli_failure(json_output, "auth.store_acl_invalid", 2, message, false)
        }),
    )
    .unwrap_or_else(|error| {
        cli_failure(
            json_output,
            "auth.store_acl_invalid",
            2,
            error.to_string(),
            false,
        )
    });
    if let Ok(Some(status)) = todoing::timezone::project_timezone_status(root)
        && let Some(warning) = status.warning
    {
        eprintln!("warning: {warning}");
    }
    let repository = TaskRepository::new(store.clone(), config.clone())
        .unwrap_or_else(|error| fail_store(json_output, error))
        .with_local_owner_id(owner_id_for_root(root));
    let lock_service = repository
        .lock_service()
        .unwrap_or_else(|error| fail_store(json_output, error));
    SqliteContext {
        store,
        config,
        repository,
        lock_service,
        actor: ActorContext::new(actor_id),
    }
}

fn repository_for_task(
    context: &SqliteContext,
    task_id: TaskId,
    json_output: bool,
) -> TaskRepository {
    match std::env::var("TODOING_LOCK_TOKEN") {
        Ok(token) => {
            let grant = context
                .lock_service
                .grant_from_token(task_id, &token)
                .unwrap_or_else(|error| fail_store(json_output, error));
            context.repository.with_lock_grant(&grant)
        }
        Err(_) => context.repository.clone(),
    }
}

fn status_icon(task: &SqliteTask) -> &'static str {
    outcome_status_icon(task.outcome, task.status_id.as_str())
}

/// The same marks `ls` prints, derived from a dependency's outcome and
/// status so `depends list` does not need the full task loaded.
fn outcome_status_icon(outcome: Option<TaskOutcome>, status_id: &str) -> &'static str {
    match outcome {
        Some(TaskOutcome::Completed) => "✓",
        Some(TaskOutcome::Cancelled) => "×",
        None if status_id == "in_progress" => "▶",
        None if status_id == "todo" => "·",
        None => "•",
    }
}

fn format_dependency_line(state: &DependencyState) -> String {
    let status = state
        .status_id
        .as_ref()
        .map(StatusId::as_str)
        .unwrap_or("unknown");
    let outcome = state
        .outcome
        .map(|outcome| outcome.to_string())
        .unwrap_or_else(|| "none".to_owned());
    format!(
        "{} (#{}) status:{status} outcome:{outcome}",
        outcome_status_icon(state.outcome, status),
        state.task_id.get()
    )
}

/// One text line per history event: time, actor, operation, the same outcome
/// mark `ls` prints, and the recorded reason when the event carries one.
fn format_history_line(event: &HistoryEntry) -> String {
    let mark = match event.outcome {
        HistoryOutcome::Succeeded => "✓",
        HistoryOutcome::Rejected => "×",
    };
    let parsed_details = event
        .details_json
        .as_deref()
        .and_then(|details| serde_json::from_str::<serde_json::Value>(details).ok());
    let reason = parsed_details
        .as_ref()
        .and_then(|details| details.get("reason").and_then(serde_json::Value::as_str));
    match reason {
        Some(reason) => format!(
            "{} {} {} {} reason: {reason}",
            event.occurred_at, event.actor_id, event.operation, mark
        ),
        None => format!(
            "{} {} {} {}",
            event.occurred_at, event.actor_id, event.operation, mark
        ),
    }
}

fn format_sqlite_list(task: &SqliteTask) -> String {
    let archived = if task.archived_at.is_some() {
        "[archived] "
    } else {
        ""
    };
    let group = task
        .group_id
        .as_deref()
        .map(|group_id| format!(" [group:{group_id}]"))
        .unwrap_or_default();
    format!(
        "{}(#{}) [{}] {{{}}} {}{}",
        archived,
        task.id,
        task.labels.join(","),
        status_icon(task),
        task.title,
        group
    )
}

fn state_word(status: GroupStateStatus) -> &'static str {
    match status {
        GroupStateStatus::Empty => "empty",
        GroupStateStatus::Pending => "pending",
        GroupStateStatus::InProgress => "in_progress",
        GroupStateStatus::Partial => "partial",
        GroupStateStatus::Stalled => "stalled",
        GroupStateStatus::Done => "done",
    }
}

fn format_group_line(group: &Group) -> String {
    format!(
        "{}: {} [{}] {}/{} done, {} open",
        group.id,
        group.title,
        state_word(group.state.status),
        group.state.completed,
        group.state.total,
        group.state.open
    )
}

fn format_group_show(group: &Group) -> String {
    let members = if group.members.is_empty() {
        "none".to_owned()
    } else {
        group
            .members
            .iter()
            .map(|member| {
                format!(
                    "#{} at {} ({})",
                    member.task_id, member.position, member.reason
                )
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    let links = if group.links.is_empty() {
        "none".to_owned()
    } else {
        group
            .links
            .iter()
            .map(|link| {
                let required = if link.required { " required" } else { "" };
                format!("{} {} {}{required}", link.id, link.kind, link.path)
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    format!(
        "{}\ngoal: {}\ndone-when: {}\nstate: {} ({}/{} completed, {} open)\nmembers: {}\nlinks: {}",
        format_group_line(group),
        group.goal,
        group.done_when,
        state_word(group.state.status),
        group.state.completed,
        group.state.total,
        group.state.open,
        members,
        links
    )
}

fn format_sqlite_see(task: &SqliteTask, returns: u64) -> String {
    let mut frontmatter = serde_json::json!({
        "added_at": task.created_at,
        "archived_at": task.archived_at,
        "archived_by": task.archived_by.as_ref().map(ActorId::as_str),
        "commits": task.commit_refs,
        "id": task.id.get(),
        "labels": task.labels,
        "status": task.status_id.as_str(),
        "title": task.title
    });
    if returns > 0 {
        frontmatter
            .as_object_mut()
            .expect("frontmatter object")
            .insert("returns".to_owned(), serde_json::json!(returns));
    }
    // Group and dependencies are derived at read time; like `returns` they
    // print only when there is a value.
    if let Some(group_id) = task.group_id.as_deref() {
        frontmatter
            .as_object_mut()
            .expect("frontmatter object")
            .insert("group".to_owned(), serde_json::json!(group_id));
    }
    if !task.dependencies.is_empty() {
        frontmatter
            .as_object_mut()
            .expect("frontmatter object")
            .insert(
                "depends".to_owned(),
                serde_json::json!(
                    task.dependencies
                        .iter()
                        .map(|id| id.get())
                        .collect::<Vec<_>>()
                ),
            );
    }
    let yaml = serde_yaml::to_string(&frontmatter)
        .unwrap_or_else(|error| format!("title: {:?}\n", error.to_string()));
    if task.body.trim().is_empty() {
        format!("---\n{}---\n", yaml)
    } else {
        format!("---\n{}---\n\n{}\n", yaml, task.body.trim())
    }
}

/// Task value shared by `see` and the action commands (`complete`, `cancel`,
/// `reopen`, `status`): the serialized task with the derived `returns`
/// integer attached, so every `--json` task projection carries the same
/// field. Returns the count alongside for the human `see` line.
fn cli_task_value(
    repository: &TaskRepository,
    task: &SqliteTask,
    json_output: bool,
) -> (serde_json::Value, u64) {
    let returns = repository
        .returns_count(task.id)
        .unwrap_or_else(|error| fail_store(json_output, error));
    let mut data = serde_json::to_value(task).expect("task serializes as an object");
    data.as_object_mut()
        .expect("task serializes as an object")
        .insert("returns".to_owned(), serde_json::json!(returns));
    (data, returns)
}

fn parse_edited_task(source: &str, original: &SqliteTask, json_output: bool) -> SqliteTask {
    let rest = source.strip_prefix("---\n").unwrap_or_else(|| {
        cli_failure(
            json_output,
            "invalid_request",
            2,
            "Edited task must retain YAML frontmatter",
            false,
        )
    });
    let (frontmatter, body) = rest.split_once("\n---").unwrap_or_else(|| {
        cli_failure(
            json_output,
            "invalid_request",
            2,
            "Edited task has no closing frontmatter delimiter",
            false,
        )
    });
    let parsed: EditableFrontmatter = serde_yaml::from_str(frontmatter).unwrap_or_else(|error| {
        cli_failure(
            json_output,
            "invalid_request",
            2,
            format!("Invalid task frontmatter: {error}"),
            false,
        )
    });
    if parsed.id != original.id.get() || parsed.added_at != original.created_at {
        cli_failure(
            json_output,
            "invalid_request",
            2,
            "Task ID and creation timestamp are immutable",
            false,
        );
    }
    let status_id = StatusId::new(parsed.status).unwrap_or_else(|error| {
        cli_failure(json_output, "invalid_request", 2, error.to_string(), false)
    });
    let body = body.strip_prefix('\n').unwrap_or(body).trim().to_owned();
    SqliteTask {
        id: original.id,
        title: parsed.title,
        status_id,
        outcome: original.outcome,
        body,
        created_at: original.created_at.clone(),
        updated_at: original.updated_at.clone(),
        archived_at: original.archived_at.clone(),
        archived_by: original.archived_by.clone(),
        labels: parsed.labels,
        commit_refs: parsed.commits,
        dependencies: original.dependencies.clone(),
        group_id: original.group_id.clone(),
    }
}

fn new_lock_owner_id(root: &std::path::Path) -> String {
    owner_id_for_root(root)
}

fn lock_grant_data(grant: &LockGrant) -> serde_json::Value {
    serde_json::json!({
        "owner_id": grant.owner_id,
        "lock_token": grant.token,
        "fencing_generation": grant.fencing_generation,
        "acquired_at": grant.acquired_at,
        "heartbeat_at": grant.heartbeat_at,
        "expires_at": grant.expires_at
    })
}

fn resolve_git_commit(root: &std::path::Path, revision: &str, json_output: bool) -> String {
    let output = Command::new("git")
        .current_dir(root)
        .args(["rev-parse", "--verify", "--end-of-options"])
        .arg(format!("{revision}^{{commit}}"))
        .output()
        .unwrap_or_else(|error| {
            cli_failure(
                json_output,
                "io_error",
                5,
                format!("Cannot run git: {error}"),
                false,
            )
        });
    if !output.status.success() {
        cli_failure(
            json_output,
            "invalid_request",
            2,
            format!("'{revision}' is not a valid Git commit in this repository"),
            false,
        );
    }
    let sha = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if !((sha.len() == 40 || sha.len() == 64) && sha.bytes().all(|byte| byte.is_ascii_hexdigit())) {
        cli_failure(
            json_output,
            "invalid_request",
            2,
            "Git returned an invalid commit object ID",
            false,
        );
    }
    sha
}

fn run_sqlite(cli: Cli) {
    let json_output = cli.json;
    let root = std::env::current_dir()
        .unwrap_or_else(|error| cli_failure(json_output, "io_error", 5, error.to_string(), false));
    let actor_raw = cli
        .actor
        .or_else(|| std::env::var("TODOING_ACTOR_ID").ok())
        .unwrap_or_else(|| "cli-user".into());

    if let Some(Commands::Init(args)) = &cli.command {
        let project_id = args
            .project_id
            .clone()
            .map(ProjectId::new)
            .transpose()
            .unwrap_or_else(|error| {
                cli_failure(json_output, "invalid_request", 2, error.to_string(), false)
            });
        let report = todoing::initialization::initialize_with_region(
            &root,
            project_id,
            args.timezone_id.as_deref(),
            args.country_code.as_deref(),
            args.subdivision_code.as_deref(),
        )
        .unwrap_or_else(|error| {
            let (code, exit) = match &error {
                StoreError::AlreadyExists(_) => ("store_already_initialized", 6),
                StoreError::InvalidConfig(_) => ("config_invalid", 2),
                StoreError::InvalidTask(_) => ("migration_required", 2),
                StoreError::Io(_) => ("io_error", 5),
                _ => ("internal_error", 70),
            };
            cli_failure(json_output, code, exit, error.to_string(), false)
        });
        cli_success(
            json_output,
            serde_json::json!({
                "project_id": report.project_id.clone(),
                "schema_version": report.schema_version,
                "api_version": 1,
                "timezone_id": report.timezone_id.clone(),
                "region_detection": report.region_detection.clone(),
                "project_country_code": report.project_country_code,
                "project_subdivision_code": report.project_subdivision_code
            }),
            format!(
                "Initialized Todoing project {} (schema {}, timezone {}; region status: {:?})",
                report.project_id,
                report.schema_version,
                report.timezone_id,
                report.region_detection.status
            ),
        );
        return;
    }
    if !matches!(&cli.command, Some(Commands::Api(_)))
        && let Ok(Some(status)) = todoing::region::project_region_status(&root)
        && let Some(warning) = status.warning.as_deref()
    {
        eprintln!("warning: {warning}");
    }
    if let Some(Commands::Api(args)) = &cli.command {
        if args.describe {
            todoing::api::describe(json_output);
        } else {
            todoing::api::run();
        }
        return;
    }
    if let Some(Commands::Ui(args)) = &cli.command {
        match todoing::ui_server::run(args.port, &root) {
            Ok(()) => {}
            Err(message) => cli_failure(json_output, "io_error", 5, message, false),
        }
        return;
    }
    if let Some(Commands::Version(args)) = &cli.command
        && args.id.is_none()
    {
        cli_success(
            json_output,
            serde_json::json!({"version": VERSION, "commit": todoing::BUILD_COMMIT}),
            VERSION,
        );
        return;
    }
    if let Some(Commands::Migrate(args)) = &cli.command {
        let project_id = ProjectId::new(args.project_id.clone()).unwrap_or_else(|error| {
            cli_failure(json_output, "invalid_request", 2, error.to_string(), false)
        });
        let actor_id = ActorId::new(todoing::security::actor_key("cli").unwrap_or_else(
            |message| cli_failure(json_output, "auth.store_acl_invalid", 2, message, false),
        ))
        .unwrap_or_else(|error| {
            cli_failure(
                json_output,
                "auth.store_acl_invalid",
                2,
                error.to_string(),
                false,
            )
        });
        let report = migration::migrate(&root, &project_id, &actor_id, args.dry_run)
            .unwrap_or_else(|error| {
                let (code, exit) = match &error {
                    StoreError::AlreadyExists(_) | StoreError::InvalidTask(_) => {
                        ("migration_conflict", 6)
                    }
                    StoreError::InvalidConfig(_) => ("config_invalid", 2),
                    StoreError::Io(_) => ("io_error", 5),
                    _ => ("internal_error", 70),
                };
                cli_failure(json_output, code, exit, error.to_string(), false)
            });
        let data = serde_json::to_value(&report).unwrap_or_else(|error| {
            cli_failure(json_output, "internal_error", 70, error.to_string(), false)
        });
        cli_success(
            json_output,
            data,
            format!(
                "Migration validated: {} tasks; activated={}",
                report.task_count, report.activated
            ),
        );
        return;
    }

    let required_operation = match cli.command.as_ref() {
        Some(Commands::Ls(_))
        | Some(Commands::See(_))
        | Some(Commands::History(_))
        | Some(Commands::Version(_))
        | Some(Commands::Config)
        | Some(Commands::Verify) => "task.list",
        Some(Commands::Holidays(args))
            if matches!(&args.command, HolidayCommands::Refresh { .. }) =>
        {
            "holidays.refresh"
        }
        Some(Commands::Holidays(_)) => "holidays.status",
        Some(Commands::Region(args)) if matches!(&args.command, RegionCommands::Set { .. }) => {
            "region.set"
        }
        Some(Commands::Region(_)) => "region.status",
        Some(Commands::SnapshotRestore(_)) => "store.snapshot.restore",
        Some(Commands::Snapshot(_)) => "store.snapshot",
        Some(Commands::SnapshotVerify(_)) => "store.snapshot.verify",
        Some(Commands::Hooks(_)) => "security.role.set",
        _ => "task.create",
    };
    let context = open_sqlite_context(&root, &actor_raw, json_output, required_operation);
    match cli.command {
        Some(Commands::Add(args)) => {
            let status_input = match args.status {
                Some(status) => status,
                None => context
                    .config
                    .first_enabled_status()
                    .map(|status| status.id.clone())
                    .unwrap_or_else(|| {
                        cli_failure(
                            json_output,
                            "config_invalid",
                            2,
                            "No enabled statuses are configured",
                            false,
                        )
                    }),
            };
            let status_id = StatusId::new(status_input).unwrap_or_else(|error| {
                cli_failure(json_output, "invalid_request", 2, error.to_string(), false)
            });
            let body =
                resolve_body_source(json_output, args.body, args.body_file).unwrap_or_default();
            let task = context
                .repository
                .create(
                    NewTask {
                        title: args.title,
                        status_id,
                        outcome: None,
                        body,
                        labels: args.labels,
                        commit_refs: vec![],
                        cancel_reason: args.reason,
                    },
                    &context.actor,
                )
                .unwrap_or_else(|error| fail_store(json_output, error));
            let data = serde_json::to_value(&task).unwrap();
            cli_success(json_output, data, format!("(#{}) {}", task.id, task.title));
        }
        Some(Commands::Ls(args)) => {
            if args.scan {
                cli_failure(
                    json_output,
                    "invalid_request",
                    2,
                    "--scan is deprecated for SQLite; use 'todoing verify'",
                    false,
                );
            }
            let only_archived = args.archived;
            let filters_applied = args.status.is_some()
                || !args.labels.is_empty()
                || args.query.is_some()
                || only_archived;
            let mut tasks = if only_archived {
                context.repository.list_archived()
            } else {
                context.repository.list()
            }
            .unwrap_or_else(|error| fail_store(json_output, error));
            if let Some(status) = args.status {
                tasks.retain(|task| task.status_id.as_str().eq_ignore_ascii_case(&status));
            }
            for label in args.labels {
                tasks.retain(|task| {
                    task.labels
                        .iter()
                        .any(|value| value.eq_ignore_ascii_case(&label))
                });
            }
            if let Some(query) = args.query {
                let query = query.to_lowercase();
                tasks.retain(|task| {
                    task.title.to_lowercase().contains(&query)
                        || task.body.to_lowercase().contains(&query)
                        || task
                            .labels
                            .iter()
                            .any(|label| label.to_lowercase().contains(&query))
                        || task.status_id.as_str().to_lowercase().contains(&query)
                });
            }
            // Filters select groups (a group appears when at least one of its
            // members survives the filters); sort, reverse, and limit only
            // ever touch the task array. Without any filter every group is
            // reported, including a group that still has no members.
            let selected_ids: std::collections::HashSet<i64> = if json_output && filters_applied {
                tasks.iter().map(|task| task.id.get()).collect()
            } else {
                std::collections::HashSet::new()
            };
            tasks.sort_by_key(|task| task.id);
            if !args.reverse {
                tasks.reverse();
            }
            if args.limit > 0 {
                tasks.truncate(args.limit as usize);
            }
            let data = serde_json::to_value(&tasks).unwrap();
            let groups = if !json_output {
                None
            } else {
                let listed = GroupRepository::new(context.store.clone(), context.config.clone())
                    .unwrap_or_else(|error| fail_store(json_output, error))
                    .list()
                    .unwrap_or_else(|error| fail_store(json_output, error));
                let selected: Vec<Group> = if filters_applied {
                    listed
                        .into_iter()
                        .filter(|group| {
                            group
                                .members
                                .iter()
                                .any(|member| selected_ids.contains(&member.task_id))
                        })
                        .collect()
                } else {
                    listed
                };
                if selected.is_empty() {
                    None
                } else {
                    Some(serde_json::to_value(&selected).unwrap())
                }
            };
            let human = if tasks.is_empty() {
                "No tasks.".into()
            } else {
                tasks
                    .iter()
                    .map(format_sqlite_list)
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            cli_success_with_groups(json_output, data, groups, human);
        }
        Some(Commands::See(args)) => {
            let task_id = parse_cli_task_id(&args.id, json_output);
            let repository = repository_for_task(&context, task_id, json_output);
            let task = repository
                .get(task_id)
                .unwrap_or_else(|error| fail_store(json_output, error));
            let (data, returns) = cli_task_value(&repository, &task, json_output);
            cli_success(json_output, data, format_sqlite_see(&task, returns));
        }
        Some(Commands::Edit(args)) => {
            let task_id = parse_cli_task_id(&args.id, json_output);
            let repository = repository_for_task(&context, task_id, json_output);
            let original = repository
                .get(task_id)
                .unwrap_or_else(|error| fail_store(json_output, error));
            let returns = repository
                .returns_count(task_id)
                .unwrap_or_else(|error| fail_store(json_output, error));
            let mut temporary =
                NamedTempFile::new_in(root.join(".todoing")).unwrap_or_else(|error| {
                    cli_failure(json_output, "io_error", 5, error.to_string(), false)
                });
            temporary
                .write_all(format_sqlite_see(&original, returns).as_bytes())
                .unwrap_or_else(|error| {
                    cli_failure(json_output, "io_error", 5, error.to_string(), false)
                });
            let path = temporary.into_temp_path();
            let editor = std::env::var("EDITOR").unwrap_or_else(|_| {
                if cfg!(windows) {
                    "notepad".into()
                } else {
                    "vim".into()
                }
            });
            let status = Command::new(editor)
                .arg(&path)
                .status()
                .unwrap_or_else(|error| {
                    cli_failure(json_output, "io_error", 5, error.to_string(), false)
                });
            if !status.success() {
                cli_failure(
                    json_output,
                    "io_error",
                    5,
                    format!("Editor exited with code {}", status.code().unwrap_or(1)),
                    false,
                );
            }
            let edited = fs::read_to_string(&path).unwrap_or_else(|error| {
                cli_failure(json_output, "io_error", 5, error.to_string(), false)
            });
            let updated = parse_edited_task(&edited, &original, json_output);
            let task = repository
                .update(&updated, &context.actor)
                .unwrap_or_else(|error| fail_store(json_output, error));
            cli_success(
                json_output,
                serde_json::to_value(&task).unwrap(),
                format!("(#{}) updated.", task.id),
            );
        }
        Some(Commands::Body(args)) => {
            let task_id = parse_cli_task_id(&args.id, json_output);
            let body = require_body_source(
                json_output,
                resolve_body_source(json_output, args.text, args.body_file),
            );
            let repository = repository_for_task(&context, task_id, json_output);
            let mut task = repository
                .get(task_id)
                .unwrap_or_else(|error| fail_store(json_output, error));
            task.body = body;
            let updated = repository
                .update(&task, &context.actor)
                .unwrap_or_else(|error| fail_store(json_output, error));
            cli_success(
                json_output,
                serde_json::to_value(&updated).unwrap(),
                format!("(#{}) body updated.", updated.id),
            );
        }
        Some(Commands::Append(args)) => {
            let task_id = parse_cli_task_id(&args.id, json_output);
            let text = require_body_source(
                json_output,
                resolve_body_source(json_output, args.text, args.body_file),
            );
            let repository = repository_for_task(&context, task_id, json_output);
            let mut task = repository
                .get(task_id)
                .unwrap_or_else(|error| fail_store(json_output, error));
            task.body = if task.body.is_empty() {
                text
            } else {
                format!("{}\n\n{}", task.body, text)
            };
            let updated = repository
                .update(&task, &context.actor)
                .unwrap_or_else(|error| fail_store(json_output, error));
            cli_success(
                json_output,
                serde_json::to_value(&updated).unwrap(),
                format!("(#{}) body appended.", updated.id),
            );
        }
        Some(Commands::Status(args)) => {
            let task_id = parse_cli_task_id(&args.id, json_output);
            let repository = repository_for_task(&context, task_id, json_output);
            let status_id = StatusId::new(args.new_status).unwrap_or_else(|error| {
                cli_failure(json_output, "invalid_request", 2, error.to_string(), false)
            });
            let updated = repository
                .set_status(task_id, status_id, args.reason.as_deref(), &context.actor)
                .unwrap_or_else(|error| fail_store_for_task(json_output, task_id, error));
            cli_success(
                json_output,
                cli_task_value(&repository, &updated, json_output).0,
                format!("(#{}) status -> {}", updated.id, updated.status_id),
            );
        }
        Some(Commands::Label(args)) => {
            let task_id = parse_cli_task_id(&args.id, json_output);
            let repository = repository_for_task(&context, task_id, json_output);
            let mut task = repository
                .get(task_id)
                .unwrap_or_else(|error| fail_store(json_output, error));
            if args.clear && !args.no_clear {
                task.labels.clear();
            }
            for operation in args.ops {
                if let Some(label) = operation.strip_prefix('+') {
                    if !task
                        .labels
                        .iter()
                        .any(|existing| existing.eq_ignore_ascii_case(label))
                    {
                        task.labels.push(label.to_owned());
                    }
                } else if let Some(label) = operation.strip_prefix('-') {
                    task.labels
                        .retain(|existing| !existing.eq_ignore_ascii_case(label));
                } else {
                    cli_failure(
                        json_output,
                        "invalid_request",
                        2,
                        format!("Invalid label operation '{operation}'"),
                        false,
                    );
                }
            }
            let updated = repository
                .update(&task, &context.actor)
                .unwrap_or_else(|error| fail_store(json_output, error));
            cli_success(
                json_output,
                serde_json::to_value(&updated).unwrap(),
                format!(
                    "(#{}) labels -> [{}]",
                    updated.id,
                    updated.labels.join(", ")
                ),
            );
        }
        Some(Commands::Commit(args)) => {
            let task_id = parse_cli_task_id(&args.id, json_output);
            let repository = repository_for_task(&context, task_id, json_output);
            let sha = resolve_git_commit(&root, &args.sha, json_output);
            let mut task = repository
                .get(task_id)
                .unwrap_or_else(|error| fail_store(json_output, error));
            if !task.commit_refs.contains(&sha) {
                task.commit_refs.push(sha.clone());
            }
            let updated = repository
                .update(&task, &context.actor)
                .unwrap_or_else(|error| fail_store(json_output, error));
            cli_success(
                json_output,
                serde_json::to_value(&updated).unwrap(),
                format!("(#{}) commit {} linked.", updated.id, sha),
            );
        }
        Some(Commands::Delete(_)) => {
            cli_failure(
                json_output,
                "invalid_request",
                2,
                "Physical deletion is disabled. Use 'todoing cancel <id>' instead.",
                false,
            );
        }
        Some(Commands::Reindex) => {
            let report = context
                .store
                .verify()
                .unwrap_or_else(|error| fail_store(json_output, error));
            let data = serde_json::json!({"reindexed": false, "reason": "SQLite is authoritative", "integrity": report});
            cli_success(
                json_output,
                data,
                "SQLite store verified; there is no Markdown index to rebuild.",
            );
        }
        Some(Commands::Version(args)) => {
            let Some(raw_id) = args.id else {
                // Compatibility: the human output stays the bare semver;
                // the commit rides along in the JSON `data` only.
                cli_success(
                    json_output,
                    serde_json::json!({"version": VERSION, "commit": todoing::BUILD_COMMIT}),
                    VERSION,
                );
                return;
            };
            let task_id = parse_cli_task_id(&raw_id, json_output);
            let repository = repository_for_task(&context, task_id, json_output);
            if let Some(version_no) = args.version_no {
                let version = repository
                    .get_version(task_id, version_no)
                    .unwrap_or_else(|error| fail_store(json_output, error));
                cli_success(
                    json_output,
                    serde_json::to_value(&version).unwrap(),
                    format!("Task #{} version {}", task_id, version_no),
                );
            } else {
                let versions = repository
                    .list_versions(task_id)
                    .unwrap_or_else(|error| fail_store(json_output, error));
                cli_success(
                    json_output,
                    serde_json::to_value(&versions).unwrap(),
                    format!("Task #{}: {} versions", task_id, versions.len()),
                );
            }
        }
        Some(Commands::Archive(args)) => {
            let task_id = parse_cli_task_id(&args.id, json_output);
            let repository = repository_for_task(&context, task_id, json_output);
            let result = repository
                .archive(task_id, &context.actor)
                .unwrap_or_else(|error| fail_store(json_output, error));
            cli_success(
                json_output,
                serde_json::json!({"task": result.task, "no_op": result.no_op}),
                format!("Task #{} archived.", task_id),
            );
        }
        Some(Commands::Restore(args)) => {
            let task_id = parse_cli_task_id(&args.id, json_output);
            let repository = repository_for_task(&context, task_id, json_output);
            let result = repository
                .restore(task_id, &context.actor)
                .unwrap_or_else(|error| fail_store(json_output, error));
            cli_success(
                json_output,
                serde_json::json!({"task": result.task, "no_op": result.no_op}),
                format!("Task #{} restored.", task_id),
            );
        }
        Some(Commands::Complete(args)) => {
            let task_id = parse_cli_task_id(&args.id, json_output);
            let repository = repository_for_task(&context, task_id, json_output);
            let task = repository
                .complete(task_id, &context.actor)
                .unwrap_or_else(|error| fail_store_for_task(json_output, task_id, error));
            cli_success(
                json_output,
                cli_task_value(&repository, &task, json_output).0,
                format!("(#{}) completed.", task.id),
            );
        }
        Some(Commands::Cancel(args)) => {
            let task_id = parse_cli_task_id(&args.id, json_output);
            let repository = repository_for_task(&context, task_id, json_output);
            let reason = args.reason.filter(|value| !value.is_empty());
            let task = repository
                .cancel(task_id, reason.as_deref(), &context.actor)
                .unwrap_or_else(|error| fail_store_for_task(json_output, task_id, error));
            cli_success(
                json_output,
                cli_task_value(&repository, &task, json_output).0,
                format!("(#{}) cancelled; task retained.", task.id),
            );
        }
        Some(Commands::Reopen(args)) => {
            let task_id = parse_cli_task_id(&args.id, json_output);
            let repository = repository_for_task(&context, task_id, json_output);
            let status = args
                .status
                .map(StatusId::new)
                .transpose()
                .unwrap_or_else(|error| {
                    cli_failure(json_output, "invalid_request", 2, error.to_string(), false)
                });
            let task = repository
                .reopen(task_id, status, args.reason.as_deref(), &context.actor)
                .unwrap_or_else(|error| fail_store_for_task(json_output, task_id, error));
            cli_success(
                json_output,
                cli_task_value(&repository, &task, json_output).0,
                format!("(#{}) reopened.", task.id),
            );
        }
        Some(Commands::Depends(args)) => match args.command {
            DependsCommands::Add { id, depends_on } => {
                let task_id = parse_cli_task_id(&id, json_output);
                let dependency_id = parse_cli_task_id(&depends_on, json_output);
                let repository = repository_for_task(&context, task_id, json_output);
                repository
                    .add_dependency(task_id, dependency_id, &context.actor)
                    .unwrap_or_else(|error| fail_store(json_output, error));
                let task = repository
                    .get(task_id)
                    .unwrap_or_else(|error| fail_store(json_output, error));
                cli_success(
                    json_output,
                    serde_json::to_value(&task).unwrap(),
                    format!("Task #{} now depends on #{}.", task_id, dependency_id),
                );
            }
            DependsCommands::Remove { id, depends_on } => {
                let task_id = parse_cli_task_id(&id, json_output);
                let dependency_id = parse_cli_task_id(&depends_on, json_output);
                let repository = repository_for_task(&context, task_id, json_output);
                repository
                    .remove_dependency(task_id, dependency_id, &context.actor)
                    .unwrap_or_else(|error| fail_store(json_output, error));
                let task = repository
                    .get(task_id)
                    .unwrap_or_else(|error| fail_store(json_output, error));
                cli_success(
                    json_output,
                    serde_json::to_value(&task).unwrap(),
                    format!(
                        "Dependency #{} removed from task #{}.",
                        dependency_id, task_id
                    ),
                );
            }
            DependsCommands::List { id } => {
                let task_id = parse_cli_task_id(&id, json_output);
                let repository = repository_for_task(&context, task_id, json_output);
                let dependencies = repository
                    .list_dependencies(task_id)
                    .unwrap_or_else(|error| fail_store(json_output, error));
                // `data` keeps the bare dependency ids; `details` carries one
                // state object per dependency, in the order of `data`.
                let states = repository
                    .list_dependency_states(task_id)
                    .unwrap_or_else(|error| fail_store(json_output, error));
                let details: Vec<&DependencyState> = dependencies
                    .iter()
                    .filter_map(|dependency| {
                        states.iter().find(|state| state.task_id == *dependency)
                    })
                    .collect();
                if json_output {
                    println!(
                        "{}",
                        serde_json::json!({
                            "api_version": 1,
                            "ok": true,
                            "data": serde_json::to_value(&dependencies).unwrap(),
                            "details": serde_json::to_value(&details).unwrap()
                        })
                    );
                } else if details.is_empty() {
                    println!(
                        "Task #{} dependencies: {}",
                        task_id,
                        dependencies
                            .iter()
                            .map(ToString::to_string)
                            .collect::<Vec<_>>()
                            .join(", ")
                    );
                } else {
                    for detail in &details {
                        println!("{}", format_dependency_line(detail));
                    }
                }
            }
        },
        Some(Commands::History(args)) => {
            let task_id = parse_cli_task_id(&args.id, json_output);
            let repository = repository_for_task(&context, task_id, json_output);
            let mut events = repository
                .get_history(task_id)
                .unwrap_or_else(|error| fail_store(json_output, error));
            events.reverse();
            events.truncate(args.limit);
            if !json_output {
                for event in &events {
                    println!("{}", format_history_line(event));
                }
            }
            cli_success(
                json_output,
                serde_json::to_value(&events).unwrap(),
                format!("Task #{}: {} history events", task_id, events.len()),
            );
        }
        Some(Commands::Lock(args)) => match args.command {
            LockCommands::Acquire { id } => {
                let task_id = parse_cli_task_id(&id, json_output);
                let owner = new_lock_owner_id(&root);
                let grant = context
                    .lock_service
                    .acquire(task_id, &owner, &context.actor)
                    .unwrap_or_else(|error| {
                        fail_lock_acquire(json_output, error, task_id, &context.config)
                    });
                cli_success(
                    json_output,
                    lock_grant_data(&grant),
                    format!(
                        "Lock acquired for task #{}; save the returned lock_token.",
                        task_id
                    ),
                );
            }
            LockCommands::Recover { id } => {
                let task_id = parse_cli_task_id(&id, json_output);
                let owner = new_lock_owner_id(&root);
                let grant = context
                    .lock_service
                    .recover(task_id, &owner, &context.actor)
                    .unwrap_or_else(|error| fail_store(json_output, error));
                cli_success(
                    json_output,
                    lock_grant_data(&grant),
                    format!(
                        "Lock recovered for task #{}; save the returned lock_token.",
                        task_id
                    ),
                );
            }
            LockCommands::Heartbeat {
                id,
                owner_id,
                fencing_generation,
            } => {
                let task_id = parse_cli_task_id(&id, json_output);
                let token = std::env::var("TODOING_LOCK_TOKEN").unwrap_or_else(|_| {
                    cli_failure(
                        json_output,
                        "stale_lock",
                        4,
                        "TODOING_LOCK_TOKEN is required",
                        false,
                    )
                });
                let grant = context
                    .lock_service
                    .grant_from_token(task_id, &token)
                    .unwrap_or_else(|error| fail_store(json_output, error));
                if grant.owner_id != owner_id || grant.fencing_generation != fencing_generation {
                    cli_failure(
                        json_output,
                        "stale_lock",
                        4,
                        "Lock owner or fencing generation does not match",
                        false,
                    );
                }
                let renewed = context
                    .lock_service
                    .heartbeat(&grant, &context.actor)
                    .unwrap_or_else(|error| fail_store(json_output, error));
                cli_success(
                    json_output,
                    serde_json::json!({"heartbeat_at": renewed.heartbeat_at, "expires_at": renewed.expires_at}),
                    format!("Lock heartbeat renewed for task #{}.", task_id),
                );
            }
            LockCommands::Release {
                id,
                owner_id,
                fencing_generation,
            } => {
                let task_id = parse_cli_task_id(&id, json_output);
                let token = std::env::var("TODOING_LOCK_TOKEN").unwrap_or_else(|_| {
                    cli_failure(
                        json_output,
                        "stale_lock",
                        4,
                        "TODOING_LOCK_TOKEN is required",
                        false,
                    )
                });
                let grant = context
                    .lock_service
                    .grant_from_token(task_id, &token)
                    .unwrap_or_else(|error| fail_store(json_output, error));
                if grant.owner_id != owner_id || grant.fencing_generation != fencing_generation {
                    cli_failure(
                        json_output,
                        "stale_lock",
                        4,
                        "Lock owner or fencing generation does not match",
                        false,
                    );
                }
                context
                    .lock_service
                    .release(&grant, &context.actor)
                    .unwrap_or_else(|error| fail_store(json_output, error));
                cli_success(
                    json_output,
                    serde_json::json!({"released": true, "fencing_generation": grant.fencing_generation}),
                    format!("Lock released for task #{}.", task_id),
                );
            }
        },
        Some(Commands::Group(args)) => {
            let groups = GroupRepository::new(context.store.clone(), context.config.clone())
                .unwrap_or_else(|error| fail_store(json_output, error));
            match args.command {
                GroupCommands::Add {
                    id,
                    title,
                    goal,
                    done_when,
                } => {
                    let group = groups
                        .create(
                            &GroupInput {
                                id,
                                title,
                                goal,
                                done_when,
                            },
                            &context.actor,
                        )
                        .unwrap_or_else(|error| fail_store(json_output, error));
                    cli_success(
                        json_output,
                        serde_json::to_value(&group).unwrap(),
                        format!("Created group {}.", group.id),
                    );
                }
                GroupCommands::Ls => {
                    let listed = groups
                        .list()
                        .unwrap_or_else(|error| fail_store(json_output, error));
                    let human = if listed.is_empty() {
                        "No groups.".to_owned()
                    } else {
                        listed
                            .iter()
                            .map(format_group_line)
                            .collect::<Vec<_>>()
                            .join("\n")
                    };
                    cli_success(json_output, serde_json::to_value(&listed).unwrap(), human);
                }
                GroupCommands::Show { id } => {
                    let group = groups
                        .get(&id)
                        .unwrap_or_else(|error| fail_store(json_output, error));
                    cli_success(
                        json_output,
                        serde_json::to_value(&group).unwrap(),
                        format_group_show(&group),
                    );
                }
                GroupCommands::Set {
                    id,
                    title,
                    goal,
                    done_when,
                    reason,
                } => {
                    // The retry command repeats the flags the user passed (D, #41).
                    let mut retry = format!("todoing group set {id}");
                    if let Some(title) = &title {
                        retry.push_str(&format!(" --title \"{title}\""));
                    }
                    if let Some(goal) = &goal {
                        retry.push_str(&format!(" --goal \"{goal}\""));
                    }
                    if let Some(done_when) = &done_when {
                        retry.push_str(&format!(" --done-when \"{done_when}\""));
                    }
                    let group = groups
                        .update(
                            &id,
                            &GroupUpdate {
                                title,
                                goal,
                                done_when,
                                reason: reason.unwrap_or_default(),
                            },
                            &context.actor,
                        )
                        .unwrap_or_else(|error| {
                            fail_group(json_output, error, |error| match error {
                                StoreError::GroupReasonRequired => {
                                    Some(format!("Retry with: {retry} --reason \"<why>\""))
                                }
                                _ => None,
                            })
                        });
                    cli_success(
                        json_output,
                        serde_json::to_value(&group).unwrap(),
                        format!("Group {} updated.", group.id),
                    );
                }
                GroupCommands::Member { command } => match command {
                    GroupMemberCommands::Add {
                        group_id,
                        task_id,
                        position,
                        reason,
                    } => {
                        let task_id = parse_cli_task_id(&task_id, json_output).get();
                        let (group, no_op) = groups
                            .member_add(
                                &group_id,
                                task_id,
                                position,
                                &reason.unwrap_or_default(),
                                &context.actor,
                            )
                            .unwrap_or_else(|error| {
                                fail_group(json_output, error, |error| match error {
                                    StoreError::GroupReasonRequired => Some(format!(
                                        "Retry with: todoing group member add {group_id} {task_id} --position {position} --reason \"<why>\""
                                    )),
                                    StoreError::GroupMemberConflict {
                                        group_id: current, ..
                                    } => Some(format!(
                                        "Move it with: todoing group member mv {current} {task_id} --to-group {group_id} --reason \"<why>\", or remove it first with: todoing group member rm {current} {task_id} --reason \"<why>\"."
                                    )),
                                    _ => None,
                                })
                            });
                        let human = if no_op {
                            format!("Task #{task_id} is already in group {group_id}.")
                        } else {
                            format!("Task #{task_id} added to group {group_id}.")
                        };
                        cli_success(
                            json_output,
                            serde_json::json!({
                                "group": serde_json::to_value(&group).unwrap(),
                                "no_op": no_op
                            }),
                            human,
                        );
                    }
                    GroupMemberCommands::Mv {
                        group_id,
                        task_id,
                        position,
                        to_group,
                        reason,
                    } => {
                        let task_id = parse_cli_task_id(&task_id, json_output).get();
                        // A transfer to another group is one transaction (G, #44);
                        // naming the current group is an ordinary position move.
                        match to_group.as_deref() {
                            Some(target) if target != group_id => {
                                let (group, source) = groups
                                    .member_transfer(
                                        &group_id,
                                        task_id,
                                        position,
                                        target,
                                        &reason.unwrap_or_default(),
                                        &context.actor,
                                    )
                                    .unwrap_or_else(|error| {
                                        fail_group(json_output, error, |error| match error {
                                            StoreError::GroupReasonRequired => Some(format!(
                                                "Retry with: todoing group member mv {group_id} {task_id} --to-group {target} --reason \"<why>\""
                                            )),
                                            _ => None,
                                        })
                                    });
                                let mut data = serde_json::to_value(&group).unwrap();
                                data["source_group"] = serde_json::to_value(&source).unwrap();
                                cli_success(
                                    json_output,
                                    data,
                                    format!("Task #{task_id} moved from {group_id} to {target}."),
                                );
                            }
                            _ => {
                                let Some(position) = position else {
                                    fail_group(
                                        json_output,
                                        StoreError::GroupInvalid(
                                            "position is required when --to-group names the current group"
                                                .into(),
                                        ),
                                        |_| None,
                                    );
                                };
                                let group = groups
                                    .member_move(
                                        &group_id,
                                        task_id,
                                        position,
                                        &reason.unwrap_or_default(),
                                        &context.actor,
                                    )
                                    .unwrap_or_else(|error| {
                                        fail_group(json_output, error, |error| match error {
                                            StoreError::GroupReasonRequired => Some(format!(
                                                "Retry with: todoing group member mv {group_id} {task_id} --position {position} --reason \"<why>\""
                                            )),
                                            _ => None,
                                        })
                                    });
                                cli_success(
                                    json_output,
                                    serde_json::to_value(&group).unwrap(),
                                    format!(
                                        "Task #{task_id} moved to position {position} in {group_id}."
                                    ),
                                );
                            }
                        }
                    }
                    GroupMemberCommands::Rm {
                        group_id,
                        task_id,
                        reason,
                    } => {
                        let task_id = parse_cli_task_id(&task_id, json_output).get();
                        let group = groups
                            .member_remove(
                                &group_id,
                                task_id,
                                &reason.unwrap_or_default(),
                                &context.actor,
                            )
                            .unwrap_or_else(|error| {
                                fail_group(json_output, error, |error| match error {
                                    StoreError::GroupReasonRequired => Some(format!(
                                        "Retry with: todoing group member rm {group_id} {task_id} --reason \"<why>\""
                                    )),
                                    _ => None,
                                })
                            });
                        cli_success(
                            json_output,
                            serde_json::to_value(&group).unwrap(),
                            format!("Task #{task_id} removed from {group_id}."),
                        );
                    }
                },
                GroupCommands::Link { command } => match command {
                    GroupLinkCommands::Add { group_id, flags } => {
                        let GroupLinkAddFlags {
                            link_id,
                            kind,
                            path,
                            answers,
                            open_when,
                            anchor,
                            required,
                            position,
                            reason,
                        } = flags;
                        // The retry command repeats the flags the user passed (D, #41).
                        let mut retry = format!("todoing group link add {group_id}");
                        if let Some(ref link_id) = link_id {
                            retry.push_str(&format!(" --link-id \"{link_id}\""));
                        }
                        retry.push_str(&format!(
                            " --kind \"{kind}\" --path \"{path}\" --answers \"{answers}\" --open-when \"{open_when}\""
                        ));
                        if let Some(ref anchor) = anchor {
                            retry.push_str(&format!(" --anchor \"{anchor}\""));
                        }
                        if required {
                            retry.push_str(" --required");
                        }
                        if let Some(position) = position {
                            retry.push_str(&format!(" --position {position}"));
                        }
                        let group = groups
                            .link_add(
                                &group_id,
                                link_id.as_deref(),
                                &kind,
                                &path,
                                anchor.as_deref(),
                                &answers,
                                &open_when,
                                required,
                                position,
                                &reason.unwrap_or_default(),
                                &context.actor,
                            )
                            .unwrap_or_else(|error| {
                                fail_group(json_output, error, |error| match error {
                                    StoreError::GroupReasonRequired => Some(format!(
                                        "Retry with: {retry} --reason \"<why>\""
                                    )),
                                    StoreError::GroupRequiredLinkLimit => Some(format!(
                                        "A group carries at most two --required links. Run: todoing group link ls {group_id} to see its required links."
                                    )),
                                    _ => None,
                                })
                            });
                        cli_success(
                            json_output,
                            serde_json::to_value(&group).unwrap(),
                            format!("Link saved in group {group_id}."),
                        );
                    }
                    GroupLinkCommands::Ls { group_id } => {
                        let group = groups
                            .get(&group_id)
                            .unwrap_or_else(|error| fail_store(json_output, error));
                        let human = if group.links.is_empty() {
                            "No links.".to_owned()
                        } else {
                            group
                                .links
                                .iter()
                                .map(|link| {
                                    let required = if link.required { " (required)" } else { "" };
                                    format!("{} {} {}{required}", link.id, link.kind, link.path)
                                })
                                .collect::<Vec<_>>()
                                .join("\n")
                        };
                        cli_success(
                            json_output,
                            serde_json::to_value(&group.links).unwrap(),
                            human,
                        );
                    }
                    GroupLinkCommands::Rm {
                        group_id,
                        link_id,
                        reason,
                    } => {
                        let group = groups
                            .link_remove(
                                &group_id,
                                &link_id,
                                &reason.unwrap_or_default(),
                                &context.actor,
                            )
                            .unwrap_or_else(|error| {
                                fail_group(json_output, error, |error| match error {
                                    StoreError::GroupReasonRequired => Some(format!(
                                        "Retry with: todoing group link rm {group_id} {link_id} --reason \"<why>\""
                                    )),
                                    _ => None,
                                })
                            });
                        cli_success(
                            json_output,
                            serde_json::to_value(&group).unwrap(),
                            format!("Link {link_id} removed from {group_id}."),
                        );
                    }
                },
            }
        }
        Some(Commands::Config) => {
            let text = context.config.to_toml().unwrap_or_else(|error| {
                cli_failure(json_output, "config_invalid", 2, error.to_string(), false)
            });
            // Human output: the TOML, then a blank line and the D6 status hint.
            let mut human = text;
            if !human.ends_with('\n') {
                human.push('\n');
            }
            human.push('\n');
            for line in context.config.status_hint_lines() {
                human.push_str(&line);
                human.push('\n');
            }
            cli_success(json_output, context.config.to_json(), human.trim_end());
        }
        Some(Commands::Verify) => {
            let report = context
                .store
                .verify()
                .unwrap_or_else(|error| fail_store(json_output, error));
            cli_success(
                json_output,
                serde_json::to_value(&report).unwrap(),
                "SQLite integrity check passed.",
            );
        }
        Some(Commands::Tick(args)) => {
            let report = scheduler::run_tick(
                &context.store,
                &root,
                chrono::Utc::now(),
                args.limit,
                std::time::Duration::from_secs(args.lease_seconds),
                std::time::Duration::from_secs(args.recovery_threshold_seconds),
                args.plan_only,
            )
            .unwrap_or_else(|error| cli_failure(json_output, "tick_failed", 70, error, true));
            let data = serde_json::to_value(&report).unwrap_or_else(|error| {
                cli_failure(json_output, "internal_error", 70, error.to_string(), false)
            });
            cli_success(
                json_output,
                data,
                format!(
                    "Tick: planned {}, delivered {}, recovery summaries {}/{}, claimed {}, failed {} (stale claims {}).{}",
                    report.planned_created,
                    report.delivered,
                    report.recovery_delivered,
                    report.recovery_claimed,
                    report.claimed,
                    report.transient_failed + report.permanent_failed,
                    report.stale_claims,
                    if report.dispatch_deferred_no_sink_config {
                        " Dispatch deferred: no sink configuration."
                    } else {
                        ""
                    }
                ),
            );
        }
        Some(Commands::Snapshot(args)) => {
            let report = context
                .store
                .snapshot(args.path, args.overwrite)
                .unwrap_or_else(|error| fail_store(json_output, error));
            cli_success(
                json_output,
                serde_json::to_value(&report).unwrap(),
                format!(
                    "Snapshot written: {} ({} bytes)",
                    report.path.display(),
                    report.size_bytes
                ),
            );
        }
        Some(Commands::SnapshotVerify(args)) => {
            let report = context
                .store
                .verify_snapshot(args.path)
                .unwrap_or_else(|error| fail_store(json_output, error));
            cli_success(
                json_output,
                serde_json::to_value(&report).unwrap(),
                format!(
                    "Snapshot verified: {} ({})",
                    report.path.display(),
                    report.sha256
                ),
            );
        }
        Some(Commands::Region(args)) => match args.command {
            RegionCommands::Set {
                country_code,
                subdivision_code,
            } => {
                let config = todoing::region::set_project_region(
                    &root,
                    &country_code,
                    subdivision_code.as_deref(),
                )
                .unwrap_or_else(|error| {
                    cli_failure(json_output, "config_invalid", 2, error, false)
                });
                cli_success(
                    json_output,
                    serde_json::json!({
                        "project_country_code": config.project_country_code.clone(),
                        "project_subdivision_code": config.project_subdivision_code.clone()
                    }),
                    format!(
                        "Project region set to {}{}.",
                        config.project_country_code.as_deref().unwrap_or("unknown"),
                        config
                            .project_subdivision_code
                            .as_deref()
                            .map(|code| format!(" ({code})"))
                            .unwrap_or_default()
                    ),
                );
            }
            RegionCommands::Status => {
                let status = todoing::region::project_region_status(&root)
                    .unwrap_or_else(|error| {
                        cli_failure(json_output, "config_invalid", 2, error, false)
                    })
                    .unwrap_or_else(|| {
                        cli_failure(
                            json_output,
                            "holiday.region_required",
                            2,
                            "Project region is not configured.",
                            false,
                        )
                    });
                cli_success(
                    json_output,
                    serde_json::to_value(&status).unwrap(),
                    format!(
                        "Project region: {}{}; system region changed: {}.",
                        status.project_country_code.as_deref().unwrap_or("unknown"),
                        status
                            .project_subdivision_code
                            .as_deref()
                            .map(|code| format!(" ({code})"))
                            .unwrap_or_default(),
                        status.system_region_changed
                    ),
                );
            }
        },
        Some(Commands::Holidays(args)) => match args.command {
            HolidayCommands::Refresh { year } => {
                let report = todoing::holiday::refresh_project_calendar(&root, year)
                    .unwrap_or_else(|error| {
                        let exit = if matches!(
                            error.code(),
                            "io_error" | "holiday.source_unavailable" | "holiday.cache_corrupt"
                        ) {
                            5
                        } else {
                            2
                        };
                        let retryable = error.code() == "holiday.source_unavailable";
                        cli_failure(
                            json_output,
                            error.code(),
                            exit,
                            error.to_string(),
                            retryable,
                        )
                    });
                cli_success(
                    json_output,
                    serde_json::to_value(&report).unwrap(),
                    format!(
                        "Installed {} public holidays for {} in {} (dataset {}).",
                        report.holiday_count,
                        report.country_code,
                        report.year,
                        report.dataset_version
                    ),
                );
            }
            HolidayCommands::Status => {
                let report =
                    todoing::holiday::list_project_calendars(&root).unwrap_or_else(|error| {
                        let exit = if matches!(
                            error.code(),
                            "io_error" | "holiday.source_unavailable" | "holiday.cache_corrupt"
                        ) {
                            5
                        } else {
                            2
                        };
                        let retryable = error.code() == "holiday.source_unavailable";
                        cli_failure(
                            json_output,
                            error.code(),
                            exit,
                            error.to_string(),
                            retryable,
                        )
                    });
                let count = report.len();
                cli_success(
                    json_output,
                    serde_json::to_value(&report).unwrap(),
                    format!("{count} local holiday datasets installed."),
                );
            }
        },
        Some(Commands::SnapshotRestore(args)) => {
            let report = context
                .store
                .restore_snapshot(args.path, args.sha256.as_deref())
                .unwrap_or_else(|error| fail_store(json_output, error));
            cli_success(
                json_output,
                serde_json::to_value(&report).unwrap(),
                format!(
                    "Store restored; safety snapshot: {}",
                    report.safety_snapshot.path.display()
                ),
            );
        }
        Some(Commands::Hooks(args)) => match args.command {
            HooksCommands::Status => show_hook_status(json_output),
            HooksCommands::Install { hook } => install_hooks(hook, json_output),
        },
        Some(Commands::InternalHook(args)) => run_internal_hook(&args.name)
            .unwrap_or_else(|error| cli_failure(json_output, "invalid_request", 2, error, false)),
        Some(Commands::Api(_))
        | Some(Commands::Init(_))
        | Some(Commands::Migrate(_))
        | Some(Commands::Ui(_))
        | None => {
            unreachable!()
        }
    }
}

/// Builds the clap command, deriving the `status` NEW_STATUS help from the
/// project configuration when a store with a readable config exists. The
/// static help string stays the fallback; an unreadable or invalid config
/// never fails `--help`.
fn build_cli_command() -> clap::Command {
    let mut command = Cli::command();
    if !std::path::Path::new(".todoing/todoing.db").is_file() {
        return command;
    }
    let Ok(source) = fs::read_to_string(".todoing/config.toml") else {
        return command;
    };
    let Ok(config) = ProjectConfig::from_toml(&source) else {
        return command;
    };
    let help = format!("New status: {}", config.enabled_status_ids().join(", "));
    if let Some(status_command) = command
        .get_subcommands_mut()
        .find(|subcommand| subcommand.get_name() == "status")
    {
        *status_command = status_command
            .clone()
            .mut_arg("new_status", |arg| arg.help(help.clone()));
    }
    command
}

fn run() {
    let cli = Cli::from_arg_matches(&build_cli_command().get_matches())
        .expect("clap validates arguments before deserialization");
    let database_exists = std::path::Path::new(".todoing/todoing.db").is_file();
    if matches!(&cli.command, Some(Commands::Group(_))) && !database_exists {
        cli_failure(
            cli.json,
            "invalid_request",
            2,
            "Groups require the SQLite store. Run 'todoing migrate --project-id <id>' first.",
            false,
        );
    }
    let forced_sqlite = matches!(
        &cli.command,
        Some(Commands::Api(_))
            | Some(Commands::Init(_))
            | Some(Commands::Migrate(_))
            | Some(Commands::Complete(_))
            | Some(Commands::Cancel(_))
            | Some(Commands::Reopen(_))
            | Some(Commands::Depends(_))
            | Some(Commands::History(_))
            | Some(Commands::Lock(_))
            | Some(Commands::Config)
            | Some(Commands::Verify)
            | Some(Commands::Snapshot(_))
            | Some(Commands::SnapshotVerify(_))
            | Some(Commands::SnapshotRestore(_))
            | Some(Commands::Version(_))
            | Some(Commands::Ui(_))
            | Some(Commands::Holidays(_))
            | Some(Commands::Region(_))
            | Some(Commands::Tick(_))
    );
    let legacy_only = matches!(
        &cli.command,
        Some(Commands::Hooks(_)) | Some(Commands::InternalHook(_))
    );
    if database_exists && !legacy_only || forced_sqlite {
        run_sqlite(cli);
    } else {
        run_legacy(cli);
    }
}

fn main() {
    run();
}

#[cfg(test)]
mod sqlite_cli_tests {
    use super::*;

    fn sample_task() -> SqliteTask {
        SqliteTask {
            id: TaskId::new(17).unwrap(),
            title: "CLI task".into(),
            status_id: StatusId::new("todo").unwrap(),
            outcome: None,
            body: "original body".into(),
            created_at: "2026-11-21T10:00:00Z".into(),
            updated_at: "2026-11-21T10:00:00Z".into(),
            archived_at: None,
            archived_by: None,
            labels: vec!["alpha".into(), "beta".into()],
            commit_refs: vec!["0123456789abcdef0123456789abcdef01234567".into()],
            dependencies: vec![],
            group_id: None,
        }
    }

    #[test]
    fn tick_command_parses_plan_only_and_delivery_limits() {
        let cli = Cli::try_parse_from([
            "todoing",
            "tick",
            "--plan-only",
            "--limit",
            "25",
            "--lease-seconds",
            "90",
        ])
        .unwrap();
        assert!(matches!(
            cli.command,
            Some(Commands::Tick(TickArgs {
                limit: 25,
                lease_seconds: 90,
                recovery_threshold_seconds: 600,
                plan_only: true
            }))
        ));
    }

    #[test]
    fn sqlite_edit_markdown_round_trips_supported_fields() {
        let original = sample_task();
        let markdown = format_sqlite_see(&original, 0);
        let edited = parse_edited_task(&markdown, &original, false);
        assert_eq!(edited.id, original.id);
        assert_eq!(edited.title, original.title);
        assert_eq!(edited.status_id, original.status_id);
        assert_eq!(edited.body, original.body);
        assert_eq!(edited.labels, original.labels);
        assert_eq!(edited.commit_refs, original.commit_refs);
        assert_eq!(edited.created_at, original.created_at);
    }

    #[test]
    fn sqlite_markdown_edit_can_change_status_and_body_together() {
        let original = sample_task();
        let markdown = format_sqlite_see(&original, 0)
            .replace("status: todo", "status: in_progress")
            .replace("original body", "revised body");
        let edited = parse_edited_task(&markdown, &original, false);
        assert_eq!(edited.status_id.as_str(), "in_progress");
        assert_eq!(edited.body, "revised body");
        assert_eq!(edited.outcome, None);
    }

    #[test]
    fn region_cli_supports_explicit_country_and_subdivision_updates() {
        let parsed = Cli::try_parse_from([
            "todoing",
            "region",
            "set",
            "--country-code",
            "ES",
            "--subdivision-code",
            "ES-MD",
        ])
        .unwrap();
        match parsed.command {
            Some(Commands::Region(RegionArgs {
                command:
                    RegionCommands::Set {
                        country_code,
                        subdivision_code,
                    },
            })) => {
                assert_eq!(country_code, "ES");
                assert_eq!(subdivision_code.as_deref(), Some("ES-MD"));
            }
            _ => panic!("expected region set command"),
        }
        assert!(Cli::try_parse_from(["todoing", "region", "status"]).is_ok());
    }

    #[test]
    fn holiday_refresh_cli_requires_an_explicit_year() {
        let parsed =
            Cli::try_parse_from(["todoing", "holidays", "refresh", "--year", "2027"]).unwrap();
        match parsed.command {
            Some(Commands::Holidays(HolidaysArgs {
                command: HolidayCommands::Refresh { year },
            })) => assert_eq!(year, 2027),
            _ => panic!("expected holidays refresh command"),
        }
        assert!(Cli::try_parse_from(["todoing", "holidays", "refresh"]).is_err());
    }

    #[test]
    fn sqlite_list_format_includes_task_identity_and_status() {
        let task = sample_task();
        let line = format_sqlite_list(&task);
        assert!(line.contains("(#17)"));
        assert!(line.contains("alpha,beta"));
        assert!(line.contains("CLI task"));
    }
}

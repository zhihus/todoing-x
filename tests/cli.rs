use serde_json::Value;
use std::io::Write;
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

fn todoing_command(root: &Path, args: &[&str]) -> Command {
    let binary = Path::new(env!("CARGO_BIN_EXE_todoing"));
    let mut paths = vec![binary.parent().unwrap().to_path_buf()];
    paths.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    let path = std::env::join_paths(paths).unwrap();
    let mut command = Command::new(binary);
    command.current_dir(root).env("PATH", path).args(args);
    command
}

fn run(root: &Path, args: &[&str]) -> std::process::Output {
    todoing_command(root, args)
        .output()
        .expect("todoing binary should run")
}

fn run_without_lock_token(root: &Path, args: &[&str]) -> std::process::Output {
    todoing_command(root, args)
        .env_remove("TODOING_LOCK_TOKEN")
        .output()
        .expect("todoing binary should run")
}

fn git(root: &Path, args: &[&str]) {
    let output = Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .expect("git should be installed");
    assert!(
        output.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn json_interface_covers_task_reads_and_mutations() {
    let dir = tempdir().unwrap();

    let added = run(dir.path(), &["add", "json task", "--json"]);
    assert!(added.status.success());
    let task: Value = serde_json::from_slice(&added.stdout).unwrap();
    assert_eq!(task["id"], 1);
    assert_eq!(task["title"], "json task");

    let listed = run(dir.path(), &["ls", "--json"]);
    assert!(listed.status.success());
    let tasks: Value = serde_json::from_slice(&listed.stdout).unwrap();
    assert_eq!(tasks.as_array().unwrap().len(), 1);

    let changed = run(dir.path(), &["status", "1", "in_progress", "--json"]);
    assert!(changed.status.success());
    let task: Value = serde_json::from_slice(&changed.stdout).unwrap();
    assert_eq!(task["status"], "in_progress");

    let shown = run(dir.path(), &["see", "1", "--json"]);
    assert!(shown.status.success());
    let task: Value = serde_json::from_slice(&shown.stdout).unwrap();
    assert_eq!(task["title"], "json task");
}

#[test]
fn json_interface_covers_remaining_commands() {
    let dir = tempdir().unwrap();
    git(dir.path(), &["init", "-q"]);
    git(
        dir.path(),
        &["config", "user.email", "todoing-test@example.invalid"],
    );
    git(dir.path(), &["config", "user.name", "Todoing Test"]);
    fs::write(dir.path().join("tracked.txt"), "initial").unwrap();
    git(dir.path(), &["add", "tracked.txt"]);
    git(dir.path(), &["commit", "-m", "initial"]);

    let added = run(dir.path(), &["--json", "add", "json workflow"]);
    assert!(added.status.success());
    let _: Value = serde_json::from_slice(&added.stdout).unwrap();

    let body = run(dir.path(), &["body", "1", "first paragraph", "--json"]);
    assert!(body.status.success());
    let task: Value = serde_json::from_slice(&body.stdout).unwrap();
    assert_eq!(task["body"], "first paragraph");

    let appended = run(dir.path(), &["append", "1", "second paragraph", "--json"]);
    assert!(appended.status.success());
    let task: Value = serde_json::from_slice(&appended.stdout).unwrap();
    assert_eq!(task["body"], "first paragraph\n\nsecond paragraph");

    let labeled = run(dir.path(), &["label", "1", "+agent", "--json"]);
    assert!(labeled.status.success());
    let task: Value = serde_json::from_slice(&labeled.stdout).unwrap();
    assert_eq!(task["labels"][0], "agent");

    let linked = run(dir.path(), &["commit", "1", "HEAD", "--json"]);
    assert!(linked.status.success());
    let task: Value = serde_json::from_slice(&linked.stdout).unwrap();
    assert_eq!(task["commits"].as_array().unwrap().len(), 1);

    let rebuilt = run(dir.path(), &["reindex", "--json"]);
    assert!(rebuilt.status.success());
    let tasks: Value = serde_json::from_slice(&rebuilt.stdout).unwrap();
    assert_eq!(tasks.as_array().unwrap().len(), 1);

    let version = run(dir.path(), &["version", "--json"]);
    assert!(version.status.success());
    let version: Value = serde_json::from_slice(&version.stdout).unwrap();
    assert!(version["data"]["version"].is_string());
}

#[test]
fn list_scan_rebuilds_index_from_markdown_files() {
    let dir = tempdir().unwrap();
    let tasks = dir.path().join(".todoing/tasks");
    fs::create_dir_all(&tasks).unwrap();
    fs::write(
        tasks.join("7.md"),
        "---\nid: 7\ntitle: scanned task\nstatus: todo\nlabels: []\n---\n",
    )
    .unwrap();

    let listed = run(dir.path(), &["ls", "--scan", "--json"]);
    assert!(
        listed.status.success(),
        "{}",
        String::from_utf8_lossy(&listed.stderr)
    );
    let tasks: Value = serde_json::from_slice(&listed.stdout).unwrap();
    assert_eq!(tasks.as_array().unwrap().len(), 1);
    assert_eq!(tasks[0]["id"], 7);
    assert!(dir.path().join(".todoing/index.json").exists());
}

#[test]
fn status_arguments_are_case_insensitive_like_python() {
    let dir = tempdir().unwrap();
    let added = run(
        dir.path(),
        &["add", "case insensitive", "--status", "IN_PROGRESS"],
    );
    assert!(
        added.status.success(),
        "{}",
        String::from_utf8_lossy(&added.stderr)
    );

    let changed = run(
        dir.path(),
        &["status", "1", "CANCELLED", "--reason", "case test"],
    );
    assert!(
        changed.status.success(),
        "{}",
        String::from_utf8_lossy(&changed.stderr)
    );
    let filtered = run(dir.path(), &["ls", "--status", "CANCELLED", "--json"]);
    assert!(
        filtered.status.success(),
        "{}",
        String::from_utf8_lossy(&filtered.stderr)
    );
    let filtered_tasks: Value = serde_json::from_slice(&filtered.stdout).unwrap();
    assert_eq!(filtered_tasks.as_array().unwrap().len(), 1);
    let shown = run(dir.path(), &["see", "1", "--json"]);
    let task: Value = serde_json::from_slice(&shown.stdout).unwrap();
    assert_eq!(task["status"], "cancelled");
}

#[test]
fn commit_links_store_full_sha_and_deduplicate_resolved_refs() {
    let dir = tempdir().unwrap();
    git(dir.path(), &["init", "-q"]);
    git(
        dir.path(),
        &["config", "user.email", "todoing-test@example.invalid"],
    );
    git(dir.path(), &["config", "user.name", "Todoing Test"]);
    fs::write(dir.path().join("tracked.txt"), "initial").unwrap();
    git(dir.path(), &["add", "tracked.txt"]);
    git(dir.path(), &["commit", "-m", "initial"]);

    let added = run(dir.path(), &["add", "linked task"]);
    assert!(added.status.success());
    let head = Command::new("git")
        .current_dir(dir.path())
        .args(["rev-parse", "HEAD"])
        .output()
        .unwrap();
    assert!(head.status.success());
    let full_sha = String::from_utf8(head.stdout).unwrap().trim().to_string();

    for reference in ["HEAD", "HEAD"] {
        let linked = run(dir.path(), &["commit", "1", reference, "--json"]);
        assert!(
            linked.status.success(),
            "{}",
            String::from_utf8_lossy(&linked.stderr)
        );
        let task: Value = serde_json::from_slice(&linked.stdout).unwrap();
        assert_eq!(task["commits"].as_array().unwrap().len(), 1);
        assert_eq!(task["commits"][0], full_sha);
    }

    let rebuilt = run(dir.path(), &["reindex", "--json"]);
    assert!(rebuilt.status.success());
    let tasks: Value = serde_json::from_slice(&rebuilt.stdout).unwrap();
    assert_eq!(tasks[0]["commits"][0], full_sha);
}

#[test]
fn reindex_restores_commit_refs_after_python_style_index_rewrite() {
    let dir = tempdir().unwrap();
    git(dir.path(), &["init", "-q"]);
    git(
        dir.path(),
        &["config", "user.email", "todoing-test@example.invalid"],
    );
    git(dir.path(), &["config", "user.name", "Todoing Test"]);
    fs::write(dir.path().join("tracked.txt"), "initial").unwrap();
    git(dir.path(), &["add", "tracked.txt"]);
    git(dir.path(), &["commit", "-m", "initial"]);

    assert!(run(dir.path(), &["add", "linked task"]).status.success());
    assert!(run(dir.path(), &["commit", "1", "HEAD"]).status.success());
    let markdown = fs::read_to_string(dir.path().join(".todoing/tasks/1.md")).unwrap();
    assert!(markdown.contains("commits: ["));

    // Python's Pydantic model ignores the Rust-only field when it rewrites index.json.
    fs::write(
        dir.path().join(".todoing/index.json"),
        r#"[{"id":1,"title":"linked task","added_at":"2026-05-01T10:00:00","status":"todo","labels":[],"body":""}]"#,
    ).unwrap();

    let listed = run(dir.path(), &["ls", "--json"]);
    assert!(listed.status.success());
    let tasks: Value = serde_json::from_slice(&listed.stdout).unwrap();
    assert!(
        tasks[0]
            .get("commits")
            .and_then(Value::as_array)
            .is_none_or(Vec::is_empty)
    );

    let rebuilt = run(dir.path(), &["reindex", "--json"]);
    assert!(
        rebuilt.status.success(),
        "{}",
        String::from_utf8_lossy(&rebuilt.stderr)
    );
    let tasks: Value = serde_json::from_slice(&rebuilt.stdout).unwrap();
    assert_eq!(tasks[0]["commits"].as_array().unwrap().len(), 1);
}

#[cfg(unix)]
#[test]
fn edit_json_returns_updated_task_after_editor_and_reindex() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempdir().unwrap();
    assert!(run(dir.path(), &["add", "editable"]).status.success());
    let editor = dir.path().join("fake-editor.sh");
    fs::write(&editor, "#!/bin/sh\nexit 0\n").unwrap();
    let mut permissions = fs::metadata(&editor).unwrap().permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(&editor, permissions).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_todoing"))
        .current_dir(dir.path())
        .env("EDITOR", &editor)
        .args(["edit", "1", "--json"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let task: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(task["id"], 1);
    assert_eq!(task["title"], "editable");
}

#[test]
fn completion_requires_git_commit_and_all_active_openspec_tasks() {
    let dir = tempdir().unwrap();
    let installed = run(dir.path(), &["hooks", "install", "all"]);
    assert!(
        installed.status.success(),
        "{}",
        String::from_utf8_lossy(&installed.stderr)
    );
    git(dir.path(), &["init", "-q"]);
    git(
        dir.path(),
        &["config", "user.email", "todoing-test@example.invalid"],
    );
    git(dir.path(), &["config", "user.name", "Todoing Test"]);
    let direct_done = run(dir.path(), &["add", "direct done", "--status", "done"]);
    assert!(!direct_done.status.success());
    fs::write(dir.path().join("tracked.txt"), "initial").unwrap();
    git(dir.path(), &["add", "tracked.txt"]);
    git(dir.path(), &["commit", "-m", "initial"]);

    assert!(run(dir.path(), &["add", "finish feature"]).status.success());
    assert!(!run(dir.path(), &["status", "1", "done"]).status.success());

    assert!(run(dir.path(), &["commit", "1", "HEAD"]).status.success());
    let tasks_dir = dir.path().join("openspec/changes/example");
    fs::create_dir_all(&tasks_dir).unwrap();
    let tasks_file = tasks_dir.join("tasks.md");
    fs::write(&tasks_file, "- [ ] Finish implementation\n").unwrap();
    assert!(!run(dir.path(), &["status", "1", "done"]).status.success());

    fs::write(&tasks_file, "- [x] Finish implementation\n").unwrap();
    let archived = dir.path().join("openspec/changes/archive/old-change");
    fs::create_dir_all(&archived).unwrap();
    fs::write(archived.join("tasks.md"), "- [ ] archived task\n").unwrap();
    assert!(run(dir.path(), &["status", "1", "done"]).status.success());
}

#[test]
fn commit_rejects_tree_object_without_mutating_task() {
    let dir = tempdir().unwrap();
    git(dir.path(), &["init", "-q"]);
    git(
        dir.path(),
        &["config", "user.email", "todoing-test@example.invalid"],
    );
    git(dir.path(), &["config", "user.name", "Todoing Test"]);
    fs::write(dir.path().join("tracked.txt"), "initial").unwrap();
    git(dir.path(), &["add", "tracked.txt"]);
    git(dir.path(), &["commit", "-m", "initial"]);

    assert!(
        run(dir.path(), &["add", "commit validation"])
            .status
            .success()
    );
    let tree = Command::new("git")
        .current_dir(dir.path())
        .args(["rev-parse", "HEAD^{tree}"])
        .output()
        .unwrap();
    assert!(tree.status.success());
    let tree_sha = String::from_utf8(tree.stdout).unwrap().trim().to_string();

    let rejected = run(dir.path(), &["commit", "1", &tree_sha]);
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("not a valid Git commit"));

    let shown = run(dir.path(), &["see", "1", "--json"]);
    let task: Value = serde_json::from_slice(&shown.stdout).unwrap();
    assert!(task.get("commits").is_none() || task["commits"].as_array().unwrap().is_empty());
}

#[test]
fn missing_completion_hooks_allow_done_without_linked_commits() {
    let dir = tempdir().unwrap();
    git(dir.path(), &["init", "-q"]);
    assert!(
        run(dir.path(), &["add", "task without commit"])
            .status
            .success()
    );

    let completed = run(dir.path(), &["status", "1", "done"]);
    assert!(
        completed.status.success(),
        "{}",
        String::from_utf8_lossy(&completed.stderr)
    );

    let shown = run(dir.path(), &["see", "1", "--json"]);
    let task: Value = serde_json::from_slice(&shown.stdout).unwrap();
    assert_eq!(task["status"], "done");
}
#[test]
fn missing_openspec_hook_does_not_block_done() {
    let dir = tempdir().unwrap();
    assert!(
        run(dir.path(), &["add", "task with open checklist"])
            .status
            .success()
    );

    let changes = dir.path().join("openspec/changes");
    fs::create_dir_all(changes.join("active")).unwrap();
    fs::write(changes.join("active/tasks.md"), "- [ ] unfinished task\n").unwrap();

    let completed = run(dir.path(), &["status", "1", "done"]);
    assert!(
        completed.status.success(),
        "{}",
        String::from_utf8_lossy(&completed.stderr)
    );
}
#[test]
fn standard_hooks_can_be_installed_selectively_and_status_is_machine_readable() {
    let dir = tempdir().unwrap();

    let status = run(dir.path(), &["hooks", "status", "--json"]);
    assert!(status.status.success());
    let value: Value = serde_json::from_slice(&status.stdout).unwrap();
    assert_eq!(value["api_version"], 1);
    assert_eq!(value["data"]["hooks"][0]["name"], "before-done-git");
    assert_eq!(value["data"]["hooks"][0]["installed"], false);
    assert_eq!(value["data"]["hooks"][1]["installed"], false);
    assert_eq!(value["data"]["agent_action"], "ask_user_before_install");

    let installed = run(dir.path(), &["hooks", "install", "git", "--json"]);
    assert!(
        installed.status.success(),
        "{}",
        String::from_utf8_lossy(&installed.stderr)
    );
    let value: Value = serde_json::from_slice(&installed.stdout).unwrap();
    assert_eq!(value["data"]["installed"][0], "before-done-git");

    #[cfg(windows)]
    let git_hook = dir.path().join(".todoing/hooks/before-done-git.cmd");
    #[cfg(not(windows))]
    let git_hook = dir.path().join(".todoing/hooks/before-done-git");
    #[cfg(windows)]
    let openspec_hook = dir.path().join(".todoing/hooks/before-done-openspec.cmd");
    #[cfg(not(windows))]
    let openspec_hook = dir.path().join(".todoing/hooks/before-done-openspec");
    assert!(git_hook.is_file());
    assert!(!openspec_hook.exists());

    fs::write(&git_hook, "user-customized hook").unwrap();
    let all = run(dir.path(), &["hooks", "install", "all"]);
    assert!(
        all.status.success(),
        "{}",
        String::from_utf8_lossy(&all.stderr)
    );
    assert_eq!(
        fs::read_to_string(&git_hook).unwrap(),
        "user-customized hook"
    );
    assert!(openspec_hook.is_file());
    let status = run(dir.path(), &["hooks", "status", "--json"]);
    let value: Value = serde_json::from_slice(&status.stdout).unwrap();
    assert_eq!(value["data"]["hooks"][0]["installed"], true);
    assert_eq!(value["data"]["hooks"][1]["installed"], true);
    assert_eq!(value["data"]["agent_action"], "none");
}

#[cfg(unix)]
#[test]
fn before_done_git_hook_can_reject_completion() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempdir().unwrap();
    assert!(run(dir.path(), &["add", "git hook task"]).status.success());
    let hooks = dir.path().join(".todoing/hooks");
    fs::create_dir_all(&hooks).unwrap();
    let hook = hooks.join("before-done-git");
    fs::write(&hook, "#!/bin/sh\nexit 7\n").unwrap();
    let mut permissions = fs::metadata(&hook).unwrap().permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(&hook, permissions).unwrap();

    let rejected = run(dir.path(), &["status", "1", "done"]);
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("before-done-git hook rejected"));
}

#[cfg(unix)]
#[test]
fn before_done_openspec_hook_can_reject_completion() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempdir().unwrap();
    assert!(
        run(dir.path(), &["add", "openspec hook task"])
            .status
            .success()
    );
    let hooks = dir.path().join(".todoing/hooks");
    fs::create_dir_all(&hooks).unwrap();
    let hook = hooks.join("before-done-openspec");
    fs::write(&hook, "#!/bin/sh\nexit 7\n").unwrap();
    let mut permissions = fs::metadata(&hook).unwrap().permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(&hook, permissions).unwrap();

    let rejected = run(dir.path(), &["status", "1", "done"]);
    assert!(!rejected.status.success());
    assert!(
        String::from_utf8_lossy(&rejected.stderr).contains("before-done-openspec hook rejected")
    );
}

#[cfg(windows)]
#[test]
fn on_create_cmd_hook_can_reject_task_creation() {
    let dir = tempdir().unwrap();
    let hooks = dir.path().join(".todoing/hooks");
    fs::create_dir_all(&hooks).unwrap();
    fs::write(hooks.join("on-create.cmd"), "@echo off\r\nexit /b 9\r\n").unwrap();

    let rejected = run(dir.path(), &["add", "guarded task"]);
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("on-create hook rejected"));
    assert!(!dir.path().join(".todoing/tasks/1.md").exists());
}

#[cfg(windows)]
#[test]
fn before_done_cmd_hook_can_reject_transition_without_mutating_task() {
    let dir = tempdir().unwrap();
    git(dir.path(), &["init", "-q"]);
    git(
        dir.path(),
        &["config", "user.email", "todoing-test@example.invalid"],
    );
    git(dir.path(), &["config", "user.name", "Todoing Test"]);
    fs::write(dir.path().join("tracked.txt"), "initial").unwrap();
    git(dir.path(), &["add", "tracked.txt"]);
    git(dir.path(), &["commit", "-m", "initial"]);

    let added = run(dir.path(), &["add", "guarded task", "-s", "in_progress"]);
    assert!(added.status.success());
    let linked = run(dir.path(), &["commit", "1", "HEAD"]);
    assert!(
        linked.status.success(),
        "{}",
        String::from_utf8_lossy(&linked.stderr)
    );

    let hooks = dir.path().join(".todoing/hooks");
    fs::create_dir_all(&hooks).unwrap();
    fs::write(hooks.join("before-done.cmd"), "@echo off\r\nexit /b 9\r\n").unwrap();

    let rejected = run(dir.path(), &["status", "1", "done"]);
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("before-done hook rejected"));

    let shown = run(dir.path(), &["see", "1", "--json"]);
    let task: Value = serde_json::from_slice(&shown.stdout).unwrap();
    assert_eq!(task["status"], "in_progress");
}

#[cfg(unix)]
#[test]
fn before_done_hook_can_reject_transition_without_mutating_task() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempdir().unwrap();
    git(dir.path(), &["init", "-q"]);
    git(
        dir.path(),
        &["config", "user.email", "todoing-test@example.invalid"],
    );
    git(dir.path(), &["config", "user.name", "Todoing Test"]);
    fs::write(dir.path().join("tracked.txt"), "initial").unwrap();
    git(dir.path(), &["add", "tracked.txt"]);
    git(dir.path(), &["commit", "-m", "initial"]);

    assert!(
        run(dir.path(), &["add", "guarded task", "-s", "in_progress"])
            .status
            .success()
    );
    assert!(run(dir.path(), &["commit", "1", "HEAD"]).status.success());

    let hooks = dir.path().join(".todoing/hooks");
    fs::create_dir_all(&hooks).unwrap();
    let hook = hooks.join("before-done");
    fs::write(&hook, "#!/bin/sh\ncat >/dev/null\nexit 9\n").unwrap();
    let mut permissions = fs::metadata(&hook).unwrap().permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(&hook, permissions).unwrap();

    let rejected = run(dir.path(), &["status", "1", "done"]);
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("before-done hook rejected"));

    let shown = run(dir.path(), &["see", "1", "--json"]);
    let task: Value = serde_json::from_slice(&shown.stdout).unwrap();
    assert_eq!(task["status"], "in_progress");
}

#[cfg(unix)]
#[test]
fn on_create_hook_can_reject_task_creation() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempdir().unwrap();
    let hooks = dir.path().join(".todoing/hooks");
    fs::create_dir_all(&hooks).unwrap();
    let hook = hooks.join("on-create");
    fs::write(&hook, "#!/bin/sh\nexit 7\n").unwrap();
    let mut permissions = fs::metadata(&hook).unwrap().permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(&hook, permissions).unwrap();

    let rejected = run(dir.path(), &["add", "must be rejected"]);
    assert!(!rejected.status.success());
    assert!(!dir.path().join(".todoing/tasks/1.md").exists());
}

fn run_with_input(root: &Path, args: &[&str], input: &str) -> std::process::Output {
    use std::process::Stdio;
    let mut child = Command::new(env!("CARGO_BIN_EXE_todoing"))
        .current_dir(root)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("todoing binary should run");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

fn run_with_input_without_lock_token(
    root: &Path,
    args: &[&str],
    input: &str,
) -> std::process::Output {
    use std::process::Stdio;
    let mut child = todoing_command(root, args)
        .env_remove("TODOING_LOCK_TOKEN")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("todoing binary should run");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn init_creates_a_new_store_and_refuses_reinitialization() {
    let dir = tempdir().unwrap();
    let initialized = run(dir.path(), &["init", "--json"]);
    assert!(
        initialized.status.success(),
        "{}",
        String::from_utf8_lossy(&initialized.stderr)
    );
    let response: Value = serde_json::from_slice(&initialized.stdout).unwrap();
    assert_eq!(response["ok"], true);
    assert!(
        response["data"]["project_id"]
            .as_str()
            .unwrap()
            .starts_with("p-")
    );
    assert_eq!(response["data"]["schema_version"], 20);
    assert!(dir.path().join(".todoing/todoing.db").is_file());
    assert!(dir.path().join(".todoing/config.toml").is_file());

    let repeated = run(dir.path(), &["init", "--json"]);
    assert!(!repeated.status.success());
    let response: Value = serde_json::from_slice(&repeated.stdout).unwrap();
    assert_eq!(response["error"]["code"], "store_already_initialized");
}

#[test]
fn init_preserves_valid_config_and_rejects_invalid_config() {
    let dir = tempdir().unwrap();
    let config_dir = dir.path().join(".todoing");
    fs::create_dir_all(&config_dir).unwrap();
    let config_path = config_dir.join("config.toml");
    let source =
        "format_version = 1\n\n[[statuses]]\nid = \"todo\"\nlabel = \"To Do\"\nenabled = true\n";
    fs::write(&config_path, source).unwrap();
    let initialized = run(dir.path(), &["init", "--project-id", "custom-project"]);
    assert!(
        initialized.status.success(),
        "{}",
        String::from_utf8_lossy(&initialized.stderr)
    );
    assert_eq!(fs::read_to_string(config_path).unwrap(), source);

    let invalid = tempdir().unwrap();
    fs::create_dir_all(invalid.path().join(".todoing")).unwrap();
    fs::write(invalid.path().join(".todoing/config.toml"), "not = [valid").unwrap();
    let rejected = run(invalid.path(), &["init", "--json"]);
    assert!(!rejected.status.success());
    let response: Value = serde_json::from_slice(&rejected.stdout).unwrap();
    assert_eq!(response["error"]["code"], "config_invalid");
    assert!(!invalid.path().join(".todoing/todoing.db").exists());
}

#[test]
fn json_api_store_init_creates_a_project_store() {
    let dir = tempdir().unwrap();
    let request = serde_json::json!({
        "api_version": 1,
        "request_id": "bootstrap-1",
        "project_id": "api-project",
        "actor_id": "manifest",
        "operation": "store.init",
        "args": {}
    });
    let output = run_with_input(dir.path(), &["api"], &request.to_string());
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(response["request_id"], "bootstrap-1");
    assert_eq!(response["data"]["project_id"], "api-project");
    assert_eq!(response["data"]["schema_version"], 20);

    let info = serde_json::json!({
        "api_version": 1,
        "project_id": "api-project",
        "actor_id": "manifest",
        "operation": "store.info",
        "args": {}
    });
    let output = run_with_input(dir.path(), &["api"], &info.to_string());
    assert!(output.status.success());
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(response["data"]["project_id"], "api-project");

    let repeated = run_with_input(dir.path(), &["api"], &request.to_string());
    assert_eq!(repeated.status.code(), Some(6));
    let response: Value = serde_json::from_slice(&repeated.stdout).unwrap();
    assert_eq!(response["error"]["code"], "store_already_initialized");
}

#[test]
fn store_info_config_matches_cli_config_json() {
    let dir = tempdir().unwrap();
    let config_dir = dir.path().join(".todoing");
    fs::create_dir_all(&config_dir).unwrap();
    let source = r#"format_version = 1

[locking]
lease_seconds = 600
heartbeat_seconds = 90
recovery_grace_seconds = 30

[[statuses]]
id = "backlog"
label = "Backlog"
enabled = true

[[statuses]]
id = "in_progress"
label = "In Progress"
enabled = true

[[statuses]]
id = "completed"
label = "Completed"
enabled = true
outcome = "completed"

[[statuses]]
id = "cancelled"
label = "Cancelled"
enabled = true
outcome = "cancelled"

[[transitions]]
from = "backlog"
to = "in_progress"

[[transitions]]
from = "in_progress"
to = "completed"

[[transitions]]
from = "in_progress"
to = "cancelled"

[[transitions]]
from = "backlog"
to = "cancelled"

[policy]
require_cancel_reason = false
max_cancel_reason_len = 500
"#;
    fs::write(config_dir.join("config.toml"), source).unwrap();
    let initialized = run(
        dir.path(),
        &["init", "--project-id", "config-parity-project"],
    );
    assert!(
        initialized.status.success(),
        "{}",
        String::from_utf8_lossy(&initialized.stderr)
    );

    let info = serde_json::json!({
        "api_version": 1,
        "request_id": "parity-1",
        "project_id": "config-parity-project",
        "actor_id": "parity-agent",
        "operation": "store.info",
        "args": {}
    });
    let output = run_with_input(dir.path(), &["api"], &info.to_string());
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        response["data"]["todoing_version"],
        env!("CARGO_PKG_VERSION")
    );

    let cli = run(dir.path(), &["config", "--json"]);
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    let cli_response: Value = serde_json::from_slice(&cli.stdout).unwrap();
    assert_eq!(
        response["data"]["config"], cli_response["data"],
        "store.info config must not drift from todoing config --json"
    );

    // 1.4.6 Both payloads carry the identical status_hint object.
    let status_hint = &response["data"]["config"]["status_hint"];
    assert!(
        status_hint.is_object(),
        "config payloads expose status_hint: {response}"
    );
    assert_eq!(status_hint, &cli_response["data"]["status_hint"]);
    let ids: Vec<&str> = status_hint["statuses"]
        .as_array()
        .unwrap()
        .iter()
        .map(|status| status["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        vec!["backlog", "in_progress", "completed", "cancelled"]
    );
    assert_eq!(status_hint["synonyms"]["complete"], "completed");
    assert_eq!(status_hint["synonyms"]["cancel"], "cancelled");
    assert_eq!(status_hint["synonyms"]["reopen"], "backlog");
    assert!(status_hint["next"].as_str().is_some());
}

#[test]
fn init_refuses_legacy_task_data_without_creating_a_database() {
    let dir = tempdir().unwrap();
    let tasks = dir.path().join(".todoing/tasks");
    fs::create_dir_all(&tasks).unwrap();
    fs::write(tasks.join("1.md"), "legacy task").unwrap();

    let rejected = run(dir.path(), &["init", "--json"]);
    assert!(!rejected.status.success());
    let response: Value = serde_json::from_slice(&rejected.stdout).unwrap();
    assert_eq!(response["error"]["code"], "migration_required");
    assert!(!dir.path().join(".todoing/todoing.db").exists());
}

#[test]
fn init_rejects_invalid_supplied_project_id() {
    let dir = tempdir().unwrap();
    let rejected = run(dir.path(), &["init", "--project-id", "  ", "--json"]);
    assert!(!rejected.status.success());
    let response: Value = serde_json::from_slice(&rejected.stdout).unwrap();
    assert_eq!(response["error"]["code"], "invalid_request");
    assert!(!dir.path().join(".todoing/todoing.db").exists());
}

#[test]
fn help_preserves_original_command_surface_and_adds_only_commit_extension() {
    let dir = tempdir().unwrap();
    let output = run(dir.path(), &["--help"]);
    assert!(output.status.success());
    let help = String::from_utf8_lossy(&output.stdout);
    for command in [
        "add", "ls", "see", "edit", "body", "append", "status", "label", "delete", "reindex",
        "version", "commit", "group",
    ] {
        assert!(
            help.lines()
                .any(|line| line.trim_start().starts_with(command)),
            "missing {command} in help: {help}"
        );
    }
    assert!(
        !help
            .lines()
            .any(|line| line.trim_start().starts_with("search "))
    );
    assert!(help.contains("--json"));
}

#[test]
fn group_help_lists_every_group_subcommand() {
    let dir = tempdir().unwrap();
    let cases: [(&[&str], &[&str]); 3] = [
        (
            &["group", "--help"],
            &["add", "ls", "show", "set", "member", "link"],
        ),
        (&["group", "member", "--help"], &["add", "mv", "rm"]),
        (&["group", "link", "--help"], &["add", "ls", "rm"]),
    ];
    for (args, expected) in cases {
        let output = run(dir.path(), args);
        assert!(output.status.success(), "{args:?} failed");
        let help = String::from_utf8_lossy(&output.stdout);
        for command in expected {
            assert!(
                help.lines()
                    .any(|line| line.trim_start().starts_with(command)),
                "missing {command} in {args:?} help: {help}"
            );
        }
    }
}

#[test]
fn legacy_cli_keeps_original_output_order_and_filters() {
    let dir = tempdir().unwrap();
    git(dir.path(), &["init", "-q"]);
    git(
        dir.path(),
        &["config", "user.email", "todoing-test@example.invalid"],
    );
    git(dir.path(), &["config", "user.name", "Todoing Test"]);
    fs::write(dir.path().join("tracked.txt"), "initial").unwrap();
    git(dir.path(), &["add", "tracked.txt"]);
    git(dir.path(), &["commit", "-m", "initial"]);
    assert!(
        run(dir.path(), &["add", "first", "-l", "bug", "-l", "api"])
            .status
            .success()
    );
    assert!(
        run(dir.path(), &["add", "second", "-s", "in_progress"])
            .status
            .success()
    );
    assert!(
        run(dir.path(), &["add", "third", "-l", "bug"])
            .status
            .success()
    );
    assert!(run(dir.path(), &["commit", "3", "HEAD"]).status.success());
    assert!(run(dir.path(), &["status", "3", "done"]).status.success());

    let listed = run(dir.path(), &["ls"]);
    let output = String::from_utf8_lossy(&listed.stdout);
    let lines: Vec<_> = output.lines().collect();
    assert_eq!(lines.len(), 3);
    assert!(lines[0].contains("third"));
    assert!(lines[1].contains("second"));
    assert!(lines[2].contains("first"));

    let filtered = run(dir.path(), &["ls", "-s", "done", "-l", "BUG"]);
    assert_eq!(String::from_utf8_lossy(&filtered.stdout).lines().count(), 1);
    assert!(String::from_utf8_lossy(&filtered.stdout).contains("third"));

    let searched = run(dir.path(), &["ls", "-q", "API"]);
    assert!(String::from_utf8_lossy(&searched.stdout).contains("first"));

    let reversed = run(dir.path(), &["ls", "-r", "-n", "2"]);
    let reversed = String::from_utf8_lossy(&reversed.stdout);
    assert!(reversed.lines().next().unwrap().contains("first"));
}

#[cfg(unix)]
#[test]
fn edit_opens_existing_task_file_even_if_frontmatter_is_malformed() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempdir().unwrap();
    let tasks = dir.path().join(".todoing/tasks");
    fs::create_dir_all(&tasks).unwrap();
    fs::write(tasks.join("1.md"), "malformed existing task").unwrap();

    let editor = dir.path().join("editor.sh");
    fs::write(&editor, "#!/bin/sh\nexit 0\n").unwrap();
    let mut permissions = fs::metadata(&editor).unwrap().permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(&editor, permissions).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_todoing"))
        .current_dir(dir.path())
        .env("EDITOR", &editor)
        .args(["edit", "1"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn negative_list_limit_is_treated_as_unlimited() {
    let dir = tempdir().unwrap();
    for title in ["one", "two", "three"] {
        assert!(run(dir.path(), &["add", title]).status.success());
    }
    let listed = run(dir.path(), &["ls", "-n", "-1"]);
    assert!(listed.status.success());
    assert_eq!(String::from_utf8_lossy(&listed.stdout).lines().count(), 3);
}

#[test]
fn scan_rebuilds_index_from_task_markdown_files() {
    let dir = tempdir().unwrap();
    assert!(run(dir.path(), &["add", "indexed task"]).status.success());
    fs::write(
        dir.path().join(".todoing/tasks/2.md"),
        "---\nadded_at: '2026-05-01T10:00:00'\nid: 2\nlabels: []\nstatus: todo\ntitle: scanned task\n---\n",
    ).unwrap();

    let before = run(dir.path(), &["ls"]);
    assert!(!String::from_utf8_lossy(&before.stdout).contains("scanned task"));

    let scanned = run(dir.path(), &["ls", "--scan"]);
    assert!(scanned.status.success());
    let output = String::from_utf8_lossy(&scanned.stdout);
    assert!(output.contains("scanned task"));
    assert!(output.contains("indexed task"));
}

#[test]
fn query_searches_body_labels_and_status() {
    let dir = tempdir().unwrap();
    assert!(
        run(dir.path(), &["add", "alpha", "-b", "needle in body"])
            .status
            .success()
    );
    assert!(
        run(dir.path(), &["add", "beta", "-l", "special-label"])
            .status
            .success()
    );
    assert!(
        run(dir.path(), &["add", "gamma", "-s", "in_progress"])
            .status
            .success()
    );

    for query in ["needle", "special-label", "in_progress"] {
        let result = run(dir.path(), &["ls", "-q", query]);
        assert!(result.status.success());
        assert_eq!(
            String::from_utf8_lossy(&result.stdout).lines().count(),
            1,
            "query: {query}"
        );
    }
}

#[test]
fn combined_query_and_label_filters_use_and_semantics() {
    let dir = tempdir().unwrap();
    assert!(
        run(
            dir.path(),
            &["add", "auth bug", "-l", "bug", "-s", "in_progress"]
        )
        .status
        .success()
    );
    assert!(
        run(dir.path(), &["add", "ui bug", "-l", "bug"])
            .status
            .success()
    );
    let result = run(dir.path(), &["ls", "-q", "auth", "-l", "bug"]);
    let output = String::from_utf8_lossy(&result.stdout);
    assert!(result.status.success());
    assert!(output.contains("auth bug"));
    assert!(!output.contains("ui bug"));
}

#[test]
fn add_with_body_and_labels_is_readable() {
    let dir = tempdir().unwrap();
    let added = run(
        dir.path(),
        &[
            "add",
            "documented",
            "-l",
            "urgent",
            "-l",
            "p0",
            "-b",
            "details",
        ],
    );
    assert!(added.status.success());
    assert!(String::from_utf8_lossy(&added.stdout).contains("(#1) documented"));

    let shown = run(dir.path(), &["see", "1"]);
    let output = String::from_utf8_lossy(&shown.stdout);
    assert!(output.contains("details"));
    assert!(output.contains("labels: [urgent, p0]"));
}

#[test]
fn body_append_and_label_operations_persist() {
    let dir = tempdir().unwrap();
    assert!(
        run(
            dir.path(),
            &["add", "mutable", "-l", "old", "-b", "line one"]
        )
        .status
        .success()
    );
    assert!(
        run(dir.path(), &["body", "1", "replacement"])
            .status
            .success()
    );
    assert!(
        run(dir.path(), &["append", "1", "second paragraph"])
            .status
            .success()
    );
    assert!(
        run(dir.path(), &["label", "1", "+new", "--", "-old"])
            .status
            .success()
    );

    let shown = run(dir.path(), &["see", "1"]);
    let text = String::from_utf8_lossy(&shown.stdout);
    assert!(text.contains("replacement\n\nsecond paragraph"));
    assert!(text.contains("labels: [new]"));
    assert!(!text.contains("line one"));
}

fn long_quoted_body() -> String {
    let unit = "quote \" body\n";
    let mut body = unit.repeat(3714 / unit.len());
    body.push_str(&unit[..3714 % unit.len()]);
    assert_eq!(body.chars().count(), 3714);
    body
}

#[test]
fn add_body_file_stores_long_multiline_body_verbatim() {
    let dir = tempdir().unwrap();
    let body = long_quoted_body();
    let file = dir.path().join("body.txt");
    fs::write(&file, &body).unwrap();

    let added = run(
        dir.path(),
        &["add", "Long body", "--body-file", file.to_str().unwrap()],
    );
    assert!(
        added.status.success(),
        "{}",
        String::from_utf8_lossy(&added.stderr)
    );

    let shown = run(dir.path(), &["see", "1", "--json"]);
    let task: Value = serde_json::from_slice(&shown.stdout).unwrap();
    assert_eq!(task["body"], body);
}

#[test]
fn body_and_append_accept_body_file_with_multiline_quoted_text() {
    let dir = tempdir().unwrap();
    assert!(
        run(dir.path(), &["add", "mutable", "-b", "initial"])
            .status
            .success()
    );
    let first = dir.path().join("first.txt");
    fs::write(&first, "line \"one\"\nline 'two'").unwrap();
    let second = dir.path().join("second.txt");
    fs::write(&second, "appended \"block\"").unwrap();

    let replaced = run(
        dir.path(),
        &["body", "1", "--body-file", first.to_str().unwrap()],
    );
    assert!(
        replaced.status.success(),
        "{}",
        String::from_utf8_lossy(&replaced.stderr)
    );
    let appended = run(
        dir.path(),
        &["append", "1", "--body-file", second.to_str().unwrap()],
    );
    assert!(
        appended.status.success(),
        "{}",
        String::from_utf8_lossy(&appended.stderr)
    );

    let shown = run(dir.path(), &["see", "1", "--json"]);
    let task: Value = serde_json::from_slice(&shown.stdout).unwrap();
    assert_eq!(
        task["body"],
        "line \"one\"\nline 'two'\n\nappended \"block\""
    );
}

#[test]
fn body_file_dash_reads_stdin_for_add_body_and_append() {
    let dir = tempdir().unwrap();
    let added = run_with_input(
        dir.path(),
        &["add", "Stdin body", "--body-file", "-"],
        "stdin \"line\"\nsecond",
    );
    assert!(
        added.status.success(),
        "{}",
        String::from_utf8_lossy(&added.stderr)
    );
    let shown = run(dir.path(), &["see", "1", "--json"]);
    let task: Value = serde_json::from_slice(&shown.stdout).unwrap();
    assert_eq!(task["body"], "stdin \"line\"\nsecond");

    let replaced = run_with_input(
        dir.path(),
        &["body", "1", "--body-file", "-"],
        "replaced via stdin",
    );
    assert!(
        replaced.status.success(),
        "{}",
        String::from_utf8_lossy(&replaced.stderr)
    );
    let appended = run_with_input(
        dir.path(),
        &["append", "1", "--body-file", "-"],
        "appended via stdin",
    );
    assert!(
        appended.status.success(),
        "{}",
        String::from_utf8_lossy(&appended.stderr)
    );
    let shown = run(dir.path(), &["see", "1", "--json"]);
    let task: Value = serde_json::from_slice(&shown.stdout).unwrap();
    assert_eq!(task["body"], "replaced via stdin\n\nappended via stdin");
}

#[test]
fn positional_body_text_still_works_alongside_body_file_option() {
    let dir = tempdir().unwrap();
    assert!(
        run(dir.path(), &["add", "positional", "-b", "from flag"])
            .status
            .success()
    );
    assert!(
        run(dir.path(), &["body", "1", "plain text"])
            .status
            .success()
    );
    assert!(run(dir.path(), &["append", "1", "more"]).status.success());
    let shown = run(dir.path(), &["see", "1", "--json"]);
    let task: Value = serde_json::from_slice(&shown.stdout).unwrap();
    assert_eq!(task["body"], "plain text\n\nmore");
}

#[test]
fn body_source_conflicts_and_missing_input_are_rejected_without_changes() {
    let dir = tempdir().unwrap();
    assert!(
        run(dir.path(), &["add", "guard", "-b", "keep"])
            .status
            .success()
    );
    let file = dir.path().join("body.txt");
    fs::write(&file, "new body\n").unwrap();

    // Positional TEXT plus --body-file is rejected.
    let both = run(
        dir.path(),
        &["body", "1", "text", "--body-file", file.to_str().unwrap()],
    );
    assert_eq!(
        both.status.code(),
        Some(2),
        "{}",
        String::from_utf8_lossy(&both.stderr)
    );

    // -b plus --body-file is rejected.
    let add_both = run(
        dir.path(),
        &[
            "add",
            "other",
            "-b",
            "x",
            "--body-file",
            file.to_str().unwrap(),
        ],
    );
    assert_eq!(
        add_both.status.code(),
        Some(2),
        "{}",
        String::from_utf8_lossy(&add_both.stderr)
    );

    // body/append require exactly one source.
    let none = run(dir.path(), &["body", "1"]);
    assert_eq!(
        none.status.code(),
        Some(2),
        "{}",
        String::from_utf8_lossy(&none.stderr)
    );
    let none_append = run(dir.path(), &["append", "1"]);
    assert_eq!(
        none_append.status.code(),
        Some(2),
        "{}",
        String::from_utf8_lossy(&none_append.stderr)
    );

    // A missing file is rejected with an io error.
    let missing = run(
        dir.path(),
        &[
            "body",
            "1",
            "--body-file",
            dir.path().join("nope.txt").to_str().unwrap(),
        ],
    );
    assert_eq!(
        missing.status.code(),
        Some(5),
        "{}",
        String::from_utf8_lossy(&missing.stderr)
    );

    // Invalid UTF-8 is rejected with an io error.
    let invalid = dir.path().join("invalid.bin");
    fs::write(&invalid, [0xff_u8, 0xfe, 0x00, 0x80]).unwrap();
    let bad = run(
        dir.path(),
        &["body", "1", "--body-file", invalid.to_str().unwrap()],
    );
    assert_eq!(
        bad.status.code(),
        Some(5),
        "{}",
        String::from_utf8_lossy(&bad.stderr)
    );

    // add with a missing --body-file creates nothing.
    let add_missing = run(
        dir.path(),
        &[
            "add",
            "never",
            "--body-file",
            dir.path().join("nope.txt").to_str().unwrap(),
        ],
    );
    assert_eq!(
        add_missing.status.code(),
        Some(5),
        "{}",
        String::from_utf8_lossy(&add_missing.stderr)
    );

    let shown = run(dir.path(), &["see", "1", "--json"]);
    let task: Value = serde_json::from_slice(&shown.stdout).unwrap();
    assert_eq!(task["body"], "keep");
    let listed = run(dir.path(), &["ls", "--json"]);
    let tasks: Value = serde_json::from_slice(&listed.stdout).unwrap();
    assert_eq!(tasks.as_array().unwrap().len(), 1);
}

#[test]
fn sqlite_mode_body_file_options_store_verbatim_bodies() {
    let dir = tempdir().unwrap();
    let initialized = run(dir.path(), &["init", "--json"]);
    assert!(
        initialized.status.success(),
        "{}",
        String::from_utf8_lossy(&initialized.stderr)
    );
    let file = dir.path().join("body.txt");
    fs::write(&file, "sqlite \"body\"\nline two\n").unwrap();

    let added = run(
        dir.path(),
        &[
            "add",
            "Sqlite body",
            "--body-file",
            file.to_str().unwrap(),
            "--json",
        ],
    );
    assert!(
        added.status.success(),
        "{}",
        String::from_utf8_lossy(&added.stderr)
    );
    let added: Value = serde_json::from_slice(&added.stdout).unwrap();
    assert_eq!(added["data"]["body"], "sqlite \"body\"\nline two\n");

    let replaced = run_with_input(
        dir.path(),
        &["body", "1", "--body-file", "-", "--json"],
        "replaced \"via stdin\"\n",
    );
    assert!(
        replaced.status.success(),
        "{}",
        String::from_utf8_lossy(&replaced.stderr)
    );
    let replaced: Value = serde_json::from_slice(&replaced.stdout).unwrap();
    assert_eq!(replaced["data"]["body"], "replaced \"via stdin\"\n");

    let appended = run_with_input(
        dir.path(),
        &["append", "1", "--body-file", "-", "--json"],
        "appended \"via stdin\"\n",
    );
    assert!(
        appended.status.success(),
        "{}",
        String::from_utf8_lossy(&appended.stderr)
    );
    let appended: Value = serde_json::from_slice(&appended.stdout).unwrap();
    assert_eq!(
        appended["data"]["body"],
        "replaced \"via stdin\"\n\n\nappended \"via stdin\"\n"
    );
}

#[test]
fn delete_is_rejected_and_preserves_all_tasks_commit_metadata() {
    let dir = tempdir().unwrap();
    git(dir.path(), &["init", "-q"]);
    git(
        dir.path(),
        &["config", "user.email", "todoing-test@example.invalid"],
    );
    git(dir.path(), &["config", "user.name", "Todoing Test"]);
    fs::write(dir.path().join("tracked.txt"), "initial").unwrap();
    git(dir.path(), &["add", "tracked.txt"]);
    git(dir.path(), &["commit", "-m", "initial"]);

    assert!(run(dir.path(), &["add", "delete me"]).status.success());
    assert!(run(dir.path(), &["add", "keep me"]).status.success());
    assert!(run(dir.path(), &["commit", "1", "HEAD"]).status.success());
    assert!(run(dir.path(), &["commit", "2", "HEAD"]).status.success());
    let deleted = run(dir.path(), &["delete", "1", "--force"]);
    assert!(!deleted.status.success());
    assert!(String::from_utf8_lossy(&deleted.stderr).contains("Physical deletion is disabled"));

    let listed = run(dir.path(), &["ls", "--json"]);
    assert!(
        listed.status.success(),
        "{}",
        String::from_utf8_lossy(&listed.stderr)
    );
    let tasks: Value = serde_json::from_slice(&listed.stdout).unwrap();
    assert_eq!(tasks.as_array().unwrap().len(), 2);
    assert_eq!(tasks[0]["id"], 2);
    assert_eq!(tasks[0]["commits"].as_array().unwrap().len(), 1);
    assert_eq!(tasks[1]["id"], 1);
    assert_eq!(tasks[1]["commits"].as_array().unwrap().len(), 1);

    let markdown = fs::read_to_string(dir.path().join(".todoing/tasks/2.md")).unwrap();
    assert!(markdown.contains("commits: ["));
}

#[test]
fn commit_metadata_survives_body_label_and_status_mutations() {
    let dir = tempdir().unwrap();
    git(dir.path(), &["init", "-q"]);
    git(
        dir.path(),
        &["config", "user.email", "todoing-test@example.invalid"],
    );
    git(dir.path(), &["config", "user.name", "Todoing Test"]);
    fs::write(dir.path().join("tracked.txt"), "initial").unwrap();
    git(dir.path(), &["add", "tracked.txt"]);
    git(dir.path(), &["commit", "-m", "initial"]);

    assert!(
        run(
            dir.path(),
            &["add", "mutable linked task", "-b", "initial body"]
        )
        .status
        .success()
    );
    assert!(run(dir.path(), &["commit", "1", "HEAD"]).status.success());
    assert!(
        run(dir.path(), &["body", "1", "replacement body"])
            .status
            .success()
    );
    assert!(
        run(dir.path(), &["append", "1", "appended body"])
            .status
            .success()
    );
    assert!(
        run(dir.path(), &["label", "1", "+verified"])
            .status
            .success()
    );
    assert!(
        run(dir.path(), &["status", "1", "in_progress"])
            .status
            .success()
    );

    let shown = run(dir.path(), &["see", "1", "--json"]);
    assert!(
        shown.status.success(),
        "{}",
        String::from_utf8_lossy(&shown.stderr)
    );
    let task: Value = serde_json::from_slice(&shown.stdout).unwrap();
    assert_eq!(task["body"], "replacement body\n\nappended body");
    assert_eq!(task["labels"], serde_json::json!(["verified"]));
    assert_eq!(task["status"], "in_progress");
    assert_eq!(task["commits"].as_array().unwrap().len(), 1);

    let markdown = fs::read_to_string(dir.path().join(".todoing/tasks/1.md")).unwrap();
    assert!(markdown.contains("commits: ["));
}

#[test]
fn creating_done_task_runs_without_optional_completion_hooks() {
    let dir = tempdir().unwrap();
    let created = run(dir.path(), &["add", "directly done", "--status", "done"]);
    assert!(
        created.status.success(),
        "{}",
        String::from_utf8_lossy(&created.stderr)
    );
    assert!(dir.path().join(".todoing/tasks/1.md").exists());
}
#[test]
fn task_creation_rejects_blank_required_title_without_writing_files() {
    let dir = tempdir().unwrap();
    for title in ["", "   ", "\t\n"] {
        let rejected = run(dir.path(), &["add", title]);
        assert!(!rejected.status.success());
        assert!(String::from_utf8_lossy(&rejected.stderr).contains("Task title cannot be empty"));
    }
    let empty_label = run(dir.path(), &["add", "valid title", "-l", "   "]);
    assert!(!empty_label.status.success());
    assert!(String::from_utf8_lossy(&empty_label.stderr).contains("Task labels cannot be empty"));
    assert!(!dir.path().join(".todoing/tasks/1.md").exists());
}

#[test]
fn label_no_clear_option_preserves_existing_labels() {
    let dir = tempdir().unwrap();
    assert!(
        run(dir.path(), &["add", "labels", "-l", "existing"])
            .status
            .success()
    );
    let changed = run(dir.path(), &["label", "1", "+new", "--no-clear"]);
    assert!(changed.status.success());
    let shown = run(dir.path(), &["see", "1"]);
    let text = String::from_utf8_lossy(&shown.stdout);
    assert!(text.contains("labels: [existing, new]"));
}

#[test]
fn invalid_status_and_identifier_are_rejected() {
    let dir = tempdir().unwrap();
    let bad_status = run(dir.path(), &["add", "invalid", "-s", "blocked"]);
    assert!(!bad_status.status.success());
    assert!(String::from_utf8_lossy(&bad_status.stderr).contains("Invalid status"));

    let bad_id = run(dir.path(), &["see", "+1"]);
    assert!(!bad_id.status.success());
    assert!(String::from_utf8_lossy(&bad_id.stderr).contains("Invalid task ID"));
}

#[test]
fn delete_always_rejects_physical_deletion_without_reading_stdin() {
    let dir = tempdir().unwrap();
    assert!(run(dir.path(), &["add", "keep me"]).status.success());

    let output = run_with_input(dir.path(), &["delete", "1"], "");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("Physical deletion is disabled"));
    assert!(String::from_utf8_lossy(&run(dir.path(), &["ls"]).stdout).contains("keep me"));
}

#[test]
fn delete_rejects_physical_deletion_and_preserves_task() {
    let dir = tempdir().unwrap();
    assert!(run(dir.path(), &["add", "keep me"]).status.success());

    let refused = run(dir.path(), &["delete", "1"]);
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("Physical deletion is disabled"));
    assert!(String::from_utf8_lossy(&run(dir.path(), &["ls"]).stdout).contains("keep me"));
}

#[test]
fn delete_json_returns_versioned_error_and_preserves_task() {
    let dir = tempdir().unwrap();
    assert!(run(dir.path(), &["add", "json delete"]).status.success());

    let refused = run(dir.path(), &["delete", "1", "--json"]);
    assert!(!refused.status.success());
    let result: Value = serde_json::from_slice(&refused.stdout).unwrap();
    assert_eq!(result["api_version"], 1);
    assert_eq!(result["ok"], false);
    assert_eq!(result["error"]["code"], "invalid_request");
    assert!(String::from_utf8_lossy(&refused.stderr).contains("Physical deletion is disabled"));
    assert!(String::from_utf8_lossy(&run(dir.path(), &["ls"]).stdout).contains("json delete"));
}

#[test]
fn reindex_recovers_missing_index_from_markdown() {
    let dir = tempdir().unwrap();
    assert!(run(dir.path(), &["add", "recover me"]).status.success());
    fs::remove_file(dir.path().join(".todoing/index.json")).unwrap();

    let rebuilt = run(dir.path(), &["reindex"]);
    assert!(rebuilt.status.success());
    assert!(String::from_utf8_lossy(&rebuilt.stdout).contains("1 tasks"));
    assert!(String::from_utf8_lossy(&run(dir.path(), &["ls"]).stdout).contains("recover me"));
}

#[test]
fn special_title_and_multiline_body_round_trip() {
    let dir = tempdir().unwrap();
    assert!(
        run(dir.path(), &["add", "123", "-b", "line one\nline two"])
            .status
            .success()
    );
    let shown = run(dir.path(), &["see", "#1"]);
    let text = String::from_utf8_lossy(&shown.stdout);
    assert!(text.contains("title: '123'") || text.contains("title: \"123\""));
    assert!(text.contains("line one\nline two"));
}

#[test]
fn label_clear_flags_follow_last_option_like_click() {
    let dir = tempdir().unwrap();
    assert!(
        run(dir.path(), &["add", "labels", "-l", "existing"])
            .status
            .success()
    );

    let clear_last = run(dir.path(), &["label", "1", "+new", "--no-clear", "--clear"]);
    assert!(
        clear_last.status.success(),
        "{}",
        String::from_utf8_lossy(&clear_last.stderr)
    );
    let shown = run(dir.path(), &["see", "1"]);
    assert!(String::from_utf8_lossy(&shown.stdout).contains("labels: [new]"));

    let no_clear_last = run(
        dir.path(),
        &["label", "1", "+another", "--clear", "--no-clear"],
    );
    assert!(
        no_clear_last.status.success(),
        "{}",
        String::from_utf8_lossy(&no_clear_last.stderr)
    );
    let shown = run(dir.path(), &["see", "1"]);
    let output = String::from_utf8_lossy(&shown.stdout);
    assert!(output.contains("labels: [new, another]"));
}

#[test]
fn legacy_cli_preserves_missing_task_errors_and_version_output() {
    let dir = tempdir().unwrap();

    for args in [
        vec!["see", "99"],
        vec!["body", "99", "text"],
        vec!["append", "99", "text"],
        vec!["status", "99", "done"],
        vec!["label", "99", "+label"],
    ] {
        let result = run(dir.path(), &args);
        assert!(
            !result.status.success(),
            "command unexpectedly succeeded: {args:?}"
        );
        assert!(
            String::from_utf8_lossy(&result.stderr).contains("not found"),
            "unexpected error for {args:?}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
    let delete = run(dir.path(), &["delete", "99", "--force"]);
    assert!(!delete.status.success());
    assert!(String::from_utf8_lossy(&delete.stderr).contains("Physical deletion is disabled"));

    let version = run(dir.path(), &["version", "--json"]);
    assert!(version.status.success());
    let version: Value = serde_json::from_slice(&version.stdout).unwrap();
    assert_eq!(version["api_version"], 1);
    assert_eq!(version["data"]["version"], env!("CARGO_PKG_VERSION"));
}

#[test]
fn legacy_cli_accepts_every_original_status_value() {
    let dir = tempdir().unwrap();
    git(dir.path(), &["init", "-q"]);
    git(
        dir.path(),
        &["config", "user.email", "todoing-test@example.invalid"],
    );
    git(dir.path(), &["config", "user.name", "Todoing Test"]);
    fs::write(dir.path().join("tracked.txt"), "initial").unwrap();
    git(dir.path(), &["add", "tracked.txt"]);
    git(dir.path(), &["commit", "-m", "initial"]);

    let added = run(dir.path(), &["add", "status compatibility"]);
    assert!(added.status.success());

    for status in ["todo", "in_progress", "cancelled"] {
        let mut args = vec!["status", "1", status];
        if status == "cancelled" {
            args.extend(["--reason", "legacy compatibility"]);
        }
        let changed = run(dir.path(), &args);
        assert!(
            changed.status.success(),
            "status {status} rejected: {}",
            String::from_utf8_lossy(&changed.stderr)
        );
    }

    let linked = run(dir.path(), &["commit", "1", "HEAD"]);
    assert!(
        linked.status.success(),
        "{}",
        String::from_utf8_lossy(&linked.stderr)
    );
    let done = run(dir.path(), &["status", "1", "done"]);
    assert!(
        done.status.success(),
        "{}",
        String::from_utf8_lossy(&done.stderr)
    );

    let shown = run(dir.path(), &["see", "1", "--json"]);
    assert!(shown.status.success());
    let task: Value = serde_json::from_slice(&shown.stdout).unwrap();
    assert_eq!(task["status"], "done");
}
#[cfg(unix)]
#[test]
fn add_done_runs_on_create_after_optional_completion_hooks() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempdir().unwrap();
    let hooks = dir.path().join(".todoing/hooks");
    fs::create_dir_all(&hooks).unwrap();
    let marker = dir.path().join("hook-ran");
    let hook = hooks.join("on-create");
    fs::write(&hook, format!("#!/bin/sh\ntouch '{}'\n", marker.display())).unwrap();
    let mut permissions = fs::metadata(&hook).unwrap().permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(&hook, permissions).unwrap();

    let created = run(dir.path(), &["add", "directly done", "--status", "done"]);
    assert!(
        created.status.success(),
        "{}",
        String::from_utf8_lossy(&created.stderr)
    );
    assert!(marker.exists());
}
#[cfg(windows)]
#[test]
fn add_done_cmd_runs_on_create_after_optional_completion_hooks() {
    let dir = tempdir().unwrap();
    let hooks = dir.path().join(".todoing/hooks");
    fs::create_dir_all(&hooks).unwrap();
    let marker = dir.path().join("hook-ran");
    let hook = hooks.join("on-create.cmd");
    fs::write(
        &hook,
        format!("@echo off\necho ran > \"{}\"\r\n", marker.display()),
    )
    .unwrap();

    let created = run(dir.path(), &["add", "directly done", "--status", "done"]);
    assert!(
        created.status.success(),
        "{}",
        String::from_utf8_lossy(&created.stderr)
    );
    assert!(marker.exists());
}

#[test]
fn explicit_migration_switches_human_cli_to_sqlite_lifecycle() {
    let dir = tempdir().unwrap();
    assert!(run(dir.path(), &["add", "legacy task"]).status.success());

    let migrated = run(
        dir.path(),
        &["migrate", "--project-id", "cli-integration", "--json"],
    );
    assert!(
        migrated.status.success(),
        "{}",
        String::from_utf8_lossy(&migrated.stderr)
    );
    let report: Value = serde_json::from_slice(&migrated.stdout).unwrap();
    assert_eq!(report["api_version"], 1);
    assert_eq!(report["data"]["activated"], true);
    assert_eq!(report["data"]["task_count"], 1);
    assert!(dir.path().join(".todoing/todoing.db").is_file());

    let listed = run(dir.path(), &["ls", "--json"]);
    assert!(
        listed.status.success(),
        "{}",
        String::from_utf8_lossy(&listed.stderr)
    );
    let listed: Value = serde_json::from_slice(&listed.stdout).unwrap();
    assert_eq!(listed["api_version"], 1);
    assert_eq!(listed["data"][0]["id"], 1);
    assert_eq!(listed["data"][0]["title"], "legacy task");

    let added = run(dir.path(), &["add", "SQLite task", "--json"]);
    assert!(
        added.status.success(),
        "{}",
        String::from_utf8_lossy(&added.stderr)
    );
    let added: Value = serde_json::from_slice(&added.stdout).unwrap();
    assert_eq!(added["data"]["id"], 2);

    let body = run(dir.path(), &["body", "2", "updated body", "--json"]);
    assert!(
        body.status.success(),
        "{}",
        String::from_utf8_lossy(&body.stderr)
    );
    let body: Value = serde_json::from_slice(&body.stdout).unwrap();
    assert_eq!(body["data"]["body"], "updated body");

    let dependency = run(dir.path(), &["depends", "add", "2", "1", "--json"]);
    assert!(
        dependency.status.success(),
        "{}",
        String::from_utf8_lossy(&dependency.stderr)
    );

    let completed = run(dir.path(), &["complete", "1", "--json"]);
    assert!(
        completed.status.success(),
        "{}",
        String::from_utf8_lossy(&completed.stderr)
    );
    let completed: Value = serde_json::from_slice(&completed.stdout).unwrap();
    assert_eq!(completed["data"]["outcome"], "completed");
    // The migrated config keeps a done status with the completed outcome and
    // allows every transition, so completing also moves the task to done.
    assert_eq!(completed["data"]["status_id"], "done");

    let reopened = run(
        dir.path(),
        &[
            "reopen",
            "1",
            "--status",
            "in_progress",
            "--reason",
            "rework",
            "--json",
        ],
    );
    assert!(
        reopened.status.success(),
        "{}",
        String::from_utf8_lossy(&reopened.stderr)
    );
    let reopened: Value = serde_json::from_slice(&reopened.stdout).unwrap();
    assert_eq!(reopened["data"]["outcome"], Value::Null);
    assert_eq!(reopened["data"]["status_id"], "in_progress");

    let cancelled = run(
        dir.path(),
        &["cancel", "2", "--reason", "obsolete", "--json"],
    );
    assert!(
        cancelled.status.success(),
        "{}",
        String::from_utf8_lossy(&cancelled.stderr)
    );
    let cancelled: Value = serde_json::from_slice(&cancelled.stdout).unwrap();
    assert_eq!(cancelled["data"]["outcome"], "cancelled");

    let deleted = run(dir.path(), &["delete", "2", "--json"]);
    assert!(!deleted.status.success());
    let deleted: Value = serde_json::from_slice(&deleted.stdout).unwrap();
    assert_eq!(deleted["ok"], false);
    assert_eq!(deleted["error"]["code"], "invalid_request");

    let history = run(dir.path(), &["history", "1", "--json"]);
    assert!(
        history.status.success(),
        "{}",
        String::from_utf8_lossy(&history.stderr)
    );
    let history: Value = serde_json::from_slice(&history.stdout).unwrap();
    assert!(history["data"].as_array().unwrap().len() >= 3);

    let versions = run(dir.path(), &["version", "1", "--json"]);
    assert!(
        versions.status.success(),
        "{}",
        String::from_utf8_lossy(&versions.stderr)
    );
    let versions: Value = serde_json::from_slice(&versions.stdout).unwrap();
    assert!(versions["data"].as_array().unwrap().len() >= 2);

    let verified = run(dir.path(), &["verify", "--json"]);
    assert!(
        verified.status.success(),
        "{}",
        String::from_utf8_lossy(&verified.stderr)
    );
    let verified: Value = serde_json::from_slice(&verified.stdout).unwrap();
    assert_eq!(verified["data"]["integrity_check"], "ok");

    let snapshot = run(dir.path(), &["snapshot", "cli-backup.db", "--json"]);
    assert!(
        snapshot.status.success(),
        "{}",
        String::from_utf8_lossy(&snapshot.stderr)
    );
    let snapshot: Value = serde_json::from_slice(&snapshot.stdout).unwrap();
    assert!(snapshot["data"]["size_bytes"].as_u64().unwrap() > 0);
    assert!(dir.path().join("cli-backup.db").is_file());
}

#[test]
fn json_api_transport_covers_migration_snapshot_response_and_exit_contract() {
    let dir = tempdir().unwrap();
    assert!(
        run(dir.path(), &["add", "legacy API task"])
            .status
            .success()
    );

    let dry_run_request = serde_json::json!({
        "api_version": 1,
        "request_id": "migration-dry-run",
        "project_id": "api-transport-project",
        "actor_id": "integration-test",
        "operation": "store.migrate",
        "args": {"dry_run": true}
    });
    let dry_run = run_with_input(
        dir.path(),
        &["api"],
        &serde_json::to_string(&dry_run_request).unwrap(),
    );
    assert!(
        dry_run.status.success(),
        "{}",
        String::from_utf8_lossy(&dry_run.stderr)
    );
    let dry_run_output = String::from_utf8_lossy(&dry_run.stdout).into_owned();
    let dry_run_lines: Vec<_> = dry_run_output.lines().collect();
    assert_eq!(dry_run_lines.len(), 1);
    let dry_run_response: Value = serde_json::from_str(dry_run_lines[0]).unwrap();
    assert_eq!(dry_run_response["request_id"], "migration-dry-run");
    assert_eq!(dry_run_response["ok"], true);
    assert_eq!(dry_run_response["data"]["dry_run"], true);
    assert_eq!(dry_run_response["data"]["activated"], false);
    assert!(!dir.path().join(".todoing/todoing.db").exists());

    let migrate_request = serde_json::json!({
        "api_version": 1,
        "request_id": "migration-activate",
        "project_id": "api-transport-project",
        "actor_id": "integration-test",
        "operation": "store.migrate",
        "args": {}
    });
    let migrated = run_with_input(
        dir.path(),
        &["api"],
        &serde_json::to_string(&migrate_request).unwrap(),
    );
    assert!(
        migrated.status.success(),
        "{}",
        String::from_utf8_lossy(&migrated.stderr)
    );
    let migrated_response: Value = serde_json::from_slice(&migrated.stdout).unwrap();
    assert_eq!(migrated_response["data"]["activated"], true);
    assert_eq!(migrated_response["data"]["task_count"], 1);

    let snapshot_request = serde_json::json!({
        "api_version": 1,
        "request_id": "00000000-0000-4000-8000-000000000401",
        "project_id": "api-transport-project",
        "actor_id": "integration-test",
        "operation": "store.snapshot",
        "args": {"output_path": "api-backup.db"}
    });
    let snapshot = run_with_input(
        dir.path(),
        &["api"],
        &serde_json::to_string(&snapshot_request).unwrap(),
    );
    assert!(
        snapshot.status.success(),
        "{}",
        String::from_utf8_lossy(&snapshot.stderr)
    );
    let snapshot_response: Value = serde_json::from_slice(&snapshot.stdout).unwrap();
    assert_eq!(snapshot_response["ok"], true);
    assert_eq!(
        snapshot_response["data"]["sha256"].as_str().unwrap().len(),
        64
    );
    assert!(dir.path().join("api-backup.db").is_file());

    let info_request = serde_json::json!({
        "api_version": 1,
        "request_id": "info",
        "project_id": "api-transport-project",
        "actor_id": "integration-test",
        "operation": "store.info",
        "args": {}
    });
    let info = run_with_input(
        dir.path(),
        &["api"],
        &serde_json::to_string(&info_request).unwrap(),
    );
    assert!(info.status.success());
    let info_output = String::from_utf8_lossy(&info.stdout).into_owned();
    let info_lines: Vec<_> = info_output.lines().collect();
    assert_eq!(info_lines.len(), 1);
    let info_response: Value = serde_json::from_str(info_lines[0]).unwrap();
    assert_eq!(info_response["request_id"], "info");
    assert_eq!(info_response["data"]["task_count"], 1);
    assert!(info.stderr.is_empty());

    let unsupported = serde_json::json!({
        "api_version": 99,
        "request_id": "unsupported",
        "project_id": "api-transport-project",
        "actor_id": "integration-test",
        "operation": "store.info",
        "args": {}
    });
    let rejected = run_with_input(
        dir.path(),
        &["api"],
        &serde_json::to_string(&unsupported).unwrap(),
    );
    assert_eq!(rejected.status.code(), Some(2));
    let rejected_output = String::from_utf8_lossy(&rejected.stdout).into_owned();
    let rejected_lines: Vec<_> = rejected_output.lines().collect();
    assert_eq!(rejected_lines.len(), 1);
    let rejected_response: Value = serde_json::from_str(rejected_lines[0]).unwrap();
    assert_eq!(rejected_response["request_id"], "unsupported");
    assert_eq!(rejected_response["ok"], false);
    assert_eq!(
        rejected_response["error"]["code"],
        "unsupported_api_version"
    );
    assert!(!rejected.stderr.is_empty());
}

#[test]
fn sqlite_cli_archive_restore_is_explicit_non_destructive_and_versioned() {
    let dir = tempdir().unwrap();
    assert!(
        run(dir.path(), &["add", "archive prerequisite"])
            .status
            .success()
    );
    assert!(
        run(dir.path(), &["add", "active dependent"])
            .status
            .success()
    );
    let migrated = run(
        dir.path(),
        &["migrate", "--project-id", "archive-cli-project", "--json"],
    );
    assert!(
        migrated.status.success(),
        "{}",
        String::from_utf8_lossy(&migrated.stderr)
    );

    let dependency = run(dir.path(), &["depends", "add", "2", "1", "--json"]);
    assert!(
        dependency.status.success(),
        "{}",
        String::from_utf8_lossy(&dependency.stderr)
    );

    let archived = run(dir.path(), &["archive", "1", "--json"]);
    assert!(
        archived.status.success(),
        "{}",
        String::from_utf8_lossy(&archived.stderr)
    );
    let archived: Value = serde_json::from_slice(&archived.stdout).unwrap();
    assert_eq!(archived["data"]["no_op"], false);
    assert!(archived["data"]["task"]["archived_at"].is_string());
    assert_eq!(
        archived["data"]["task"]["archived_by"],
        todoing::identity::actor_key("cli").unwrap()
    );

    let active_list = run(dir.path(), &["ls", "--json"]);
    assert!(active_list.status.success());
    let active_list: Value = serde_json::from_slice(&active_list.stdout).unwrap();
    assert_eq!(active_list["data"].as_array().unwrap().len(), 1);
    assert_eq!(active_list["data"][0]["id"], 2);

    let archive_list = run(dir.path(), &["ls", "--archived", "--json"]);
    assert!(archive_list.status.success());
    let archive_list: Value = serde_json::from_slice(&archive_list.stdout).unwrap();
    assert_eq!(archive_list["data"].as_array().unwrap().len(), 1);
    assert_eq!(archive_list["data"][0]["id"], 1);

    let read = run(dir.path(), &["see", "1", "--json"]);
    assert!(read.status.success());
    let read: Value = serde_json::from_slice(&read.stdout).unwrap();
    assert!(read["data"]["archived_at"].is_string());

    let blocked = run(dir.path(), &["body", "1", "not allowed", "--json"]);
    assert!(!blocked.status.success());
    let blocked: Value = serde_json::from_slice(&blocked.stdout).unwrap();
    assert_eq!(blocked["error"]["code"], "task_archived");

    let lock_blocked = run(dir.path(), &["lock", "acquire", "1", "--json"]);
    assert!(!lock_blocked.status.success());
    let lock_blocked: Value = serde_json::from_slice(&lock_blocked.stdout).unwrap();
    assert_eq!(lock_blocked["error"]["code"], "task_archived");

    let history_before = run(dir.path(), &["history", "1", "--json"]);
    let history_before: Value = serde_json::from_slice(&history_before.stdout).unwrap();
    let version_before = run(dir.path(), &["version", "1", "--json"]);
    let version_before: Value = serde_json::from_slice(&version_before.stdout).unwrap();
    let version_count = version_before["data"].as_array().unwrap().len();

    let repeated = run(dir.path(), &["archive", "1", "--json"]);
    assert!(repeated.status.success());
    let repeated: Value = serde_json::from_slice(&repeated.stdout).unwrap();
    assert_eq!(repeated["data"]["no_op"], true);
    let version_after = run(dir.path(), &["version", "1", "--json"]);
    let version_after: Value = serde_json::from_slice(&version_after.stdout).unwrap();
    assert_eq!(
        version_after["data"].as_array().unwrap().len(),
        version_count
    );

    let restored = run(dir.path(), &["restore", "1", "--json"]);
    assert!(
        restored.status.success(),
        "{}",
        String::from_utf8_lossy(&restored.stderr)
    );
    let restored: Value = serde_json::from_slice(&restored.stdout).unwrap();
    assert_eq!(restored["data"]["no_op"], false);
    assert!(restored["data"]["task"]["archived_at"].is_null());

    let restored_list = run(dir.path(), &["ls", "--json"]);
    let restored_list: Value = serde_json::from_slice(&restored_list.stdout).unwrap();
    assert_eq!(restored_list["data"].as_array().unwrap().len(), 2);

    let history_after = run(dir.path(), &["history", "1", "--json"]);
    let history_after: Value = serde_json::from_slice(&history_after.stdout).unwrap();
    let events = history_after["data"].as_array().unwrap();
    assert!(events.len() > history_before["data"].as_array().unwrap().len());
    assert!(
        events
            .iter()
            .any(|event| event["operation"] == "task.archive")
    );
    assert!(
        events
            .iter()
            .any(|event| event["operation"] == "task.restore")
    );

    let dependencies = run(dir.path(), &["depends", "list", "2", "--json"]);
    assert!(dependencies.status.success());
    let dependencies: Value = serde_json::from_slice(&dependencies.stdout).unwrap();
    assert_eq!(dependencies["data"].as_array().unwrap().len(), 1);
}

#[test]
fn cancellation_reason_is_enforced_in_sqlite_mode() {
    let dir = tempdir().unwrap();
    let initialized = run(dir.path(), &["init", "--json"]);
    assert!(
        initialized.status.success(),
        "{}",
        String::from_utf8_lossy(&initialized.stderr)
    );
    // Legacy config without [policy]: defaults must apply (reason required).
    fs::write(
        dir.path().join(".todoing").join("config.toml"),
        r#"format_version = 1

[[statuses]]
id = "todo"
label = "To Do"

[[statuses]]
id = "cancelled"
label = "Cancelled"
outcome = "cancelled"

[[transitions]]
from = "todo"
to = "cancelled"
"#,
    )
    .unwrap();

    let added = run(dir.path(), &["add", "reason check", "--json"]);
    assert!(
        added.status.success(),
        "{}",
        String::from_utf8_lossy(&added.stderr)
    );

    let missing = run(dir.path(), &["cancel", "1", "--json"]);
    assert!(!missing.status.success());
    let missing: Value = serde_json::from_slice(&missing.stdout).unwrap();
    assert_eq!(missing["ok"], false);
    assert_eq!(missing["error"]["code"], "reason_required");
    assert!(
        missing["error"]["message"]
            .as_str()
            .unwrap()
            .contains("reason is required"),
        "error message must mention the required reason: {missing}"
    );

    let history = run(dir.path(), &["history", "1", "--json"]);
    assert!(
        history.status.success(),
        "{}",
        String::from_utf8_lossy(&history.stderr)
    );
    let history: Value = serde_json::from_slice(&history.stdout).unwrap();
    assert!(history["data"].as_array().unwrap().iter().any(|entry| {
        entry["operation"] == "task.status.set"
            && entry["outcome"] == "rejected"
            && entry["error_code"] == "reason_required"
    }));

    let cancelled = run(dir.path(), &["cancel", "1", "--reason", "smoke", "--json"]);
    assert!(
        cancelled.status.success(),
        "{}",
        String::from_utf8_lossy(&cancelled.stderr)
    );
    let cancelled: Value = serde_json::from_slice(&cancelled.stdout).unwrap();
    assert_eq!(cancelled["data"]["outcome"], "cancelled");

    let added = run(dir.path(), &["add", "status path", "--json"]);
    assert!(added.status.success());
    let no_reason = run(dir.path(), &["status", "2", "cancelled", "--json"]);
    assert!(!no_reason.status.success());
    let no_reason: Value = serde_json::from_slice(&no_reason.stdout).unwrap();
    assert_eq!(no_reason["error"]["code"], "reason_required");

    let with_reason = run(
        dir.path(),
        &[
            "status",
            "2",
            "cancelled",
            "--reason",
            "via status",
            "--json",
        ],
    );
    assert!(
        with_reason.status.success(),
        "{}",
        String::from_utf8_lossy(&with_reason.stderr)
    );
    let with_reason: Value = serde_json::from_slice(&with_reason.stdout).unwrap();
    assert_eq!(with_reason["data"]["status_id"], "cancelled");
    assert_eq!(with_reason["data"]["outcome"], "cancelled");
}

#[test]
fn add_default_status_and_cancelled_create_follow_project_config() {
    let dir = tempdir().unwrap();
    let initialized = run(dir.path(), &["init", "--json"]);
    assert!(
        initialized.status.success(),
        "{}",
        String::from_utf8_lossy(&initialized.stderr)
    );
    fs::write(
        dir.path().join(".todoing").join("config.toml"),
        r#"format_version = 1

[[statuses]]
id = "backlog"
label = "Backlog"

[[statuses]]
id = "in_progress"
label = "In Progress"

[[statuses]]
id = "completed"
label = "Completed"
outcome = "completed"

[[statuses]]
id = "cancelled"
label = "Cancelled"
outcome = "cancelled"

[[transitions]]
from = "backlog"
to = "in_progress"

[[transitions]]
from = "in_progress"
to = "completed"

[[transitions]]
from = "in_progress"
to = "cancelled"
"#,
    )
    .unwrap();

    // Without -s the task lands on the first enabled configured status.
    let added = run(dir.path(), &["add", "default status", "--json"]);
    assert!(
        added.status.success(),
        "{}",
        String::from_utf8_lossy(&added.stderr)
    );
    let added: Value = serde_json::from_slice(&added.stdout).unwrap();
    assert_eq!(added["data"]["status_id"], "backlog");

    let unknown = run(dir.path(), &["add", "unknown", "-s", "nope", "--json"]);
    assert!(!unknown.status.success());
    let unknown: Value = serde_json::from_slice(&unknown.stdout).unwrap();
    assert_eq!(unknown["error"]["code"], "invalid_status");

    let no_reason = run(
        dir.path(),
        &["add", "born cancelled", "-s", "cancelled", "--json"],
    );
    assert!(!no_reason.status.success());
    let no_reason: Value = serde_json::from_slice(&no_reason.stdout).unwrap();
    assert_eq!(no_reason["error"]["code"], "reason_required");

    let cancelled = run(
        dir.path(),
        &[
            "add",
            "born cancelled",
            "-s",
            "cancelled",
            "--reason",
            "obsolete",
            "--json",
        ],
    );
    assert!(
        cancelled.status.success(),
        "{}",
        String::from_utf8_lossy(&cancelled.stderr)
    );
    let cancelled: Value = serde_json::from_slice(&cancelled.stdout).unwrap();
    assert_eq!(cancelled["data"]["status_id"], "cancelled");
    assert_eq!(cancelled["data"]["outcome"], "cancelled");
    let task_id = cancelled["data"]["id"].as_i64().unwrap().to_string();

    let history = run(dir.path(), &["history", &task_id, "--json"]);
    assert!(
        history.status.success(),
        "{}",
        String::from_utf8_lossy(&history.stderr)
    );
    let history: Value = serde_json::from_slice(&history.stdout).unwrap();
    let entry = history["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["operation"] == "task.create")
        .expect("creation event");
    let details: Value = serde_json::from_str(entry["details_json"].as_str().unwrap()).unwrap();
    assert_eq!(details["reason"], "obsolete");

    // Failed attempts must not create tasks.
    let listed = run(dir.path(), &["ls", "--json"]);
    let listed: Value = serde_json::from_slice(&listed.stdout).unwrap();
    assert_eq!(listed["data"].as_array().unwrap().len(), 2);
}

#[test]
fn add_without_status_uses_todo_from_the_default_config() {
    let dir = tempdir().unwrap();
    let initialized = run(dir.path(), &["init", "--json"]);
    assert!(
        initialized.status.success(),
        "{}",
        String::from_utf8_lossy(&initialized.stderr)
    );

    let added = run(dir.path(), &["add", "default config", "--json"]);
    assert!(
        added.status.success(),
        "{}",
        String::from_utf8_lossy(&added.stderr)
    );
    let added: Value = serde_json::from_slice(&added.stdout).unwrap();
    assert_eq!(added["data"]["status_id"], "todo");
}

#[test]
fn status_help_and_status_errors_follow_custom_project_config() {
    let dir = tempdir().unwrap();
    let initialized = run(dir.path(), &["init", "--json"]);
    assert!(
        initialized.status.success(),
        "{}",
        String::from_utf8_lossy(&initialized.stderr)
    );
    fs::write(
        dir.path().join(".todoing").join("config.toml"),
        r#"format_version = 1

[[statuses]]
id = "backlog"
label = "Backlog"

[[statuses]]
id = "in_progress"
label = "In Progress"

[[statuses]]
id = "completed"
label = "Completed"
outcome = "completed"

[[statuses]]
id = "cancelled"
label = "Cancelled"
outcome = "cancelled"

[[transitions]]
from = "backlog"
to = "in_progress"

[[transitions]]
from = "in_progress"
to = "backlog"

[[transitions]]
from = "in_progress"
to = "completed"

[[transitions]]
from = "completed"
to = "in_progress"

[[transitions]]
from = "backlog"
to = "cancelled"

[[transitions]]
from = "in_progress"
to = "cancelled"

[[transitions]]
from = "completed"
to = "cancelled"
"#,
    )
    .unwrap();

    let configured_ids = ["backlog", "in_progress", "completed", "cancelled"];

    // The status help reflects the configured ids, not the built-in defaults.
    let help = run(dir.path(), &["status", "--help"]);
    assert!(
        help.status.success(),
        "{}",
        String::from_utf8_lossy(&help.stderr)
    );
    let help = String::from_utf8_lossy(&help.stdout);
    assert!(
        help.contains("New status: backlog, in_progress, completed, cancelled"),
        "status help must list the configured statuses: {help}"
    );
    assert!(
        !help.contains("todo, in_progress, done"),
        "status help must not mention the built-in defaults: {help}"
    );

    // Without -s the task lands on the first enabled configured status.
    let added = run(dir.path(), &["add", "custom default", "--json"]);
    assert!(
        added.status.success(),
        "{}",
        String::from_utf8_lossy(&added.stderr)
    );
    let added: Value = serde_json::from_slice(&added.stdout).unwrap();
    assert_eq!(added["data"]["status_id"], "backlog");

    let unknown = run(dir.path(), &["add", "unknown", "-s", "nope", "--json"]);
    assert_eq!(unknown.status.code(), Some(2));
    let unknown: Value = serde_json::from_slice(&unknown.stdout).unwrap();
    assert_eq!(unknown["ok"], false);
    assert_eq!(unknown["error"]["code"], "invalid_status");
    let message = unknown["error"]["message"].as_str().unwrap();
    for id in configured_ids {
        assert!(message.contains(id), "message must mention {id}: {message}");
    }

    let unknown_status = run(dir.path(), &["status", "1", "nope", "--json"]);
    assert_eq!(unknown_status.status.code(), Some(2));
    let unknown_status: Value = serde_json::from_slice(&unknown_status.stdout).unwrap();
    assert_eq!(unknown_status["ok"], false);
    assert_eq!(unknown_status["error"]["code"], "invalid_status");
    let message = unknown_status["error"]["message"].as_str().unwrap();
    for id in configured_ids {
        assert!(message.contains(id), "message must mention {id}: {message}");
    }
    // D2: transitions are deprecated; every enabled status is reachable in
    // either direction (backward moves only add the reason rule).
    let allowed = run(dir.path(), &["status", "1", "in_progress", "--json"]);
    assert!(
        allowed.status.success(),
        "{}",
        String::from_utf8_lossy(&allowed.stderr)
    );
    let allowed: Value = serde_json::from_slice(&allowed.stdout).unwrap();
    assert_eq!(allowed["data"]["status_id"], "in_progress");

    let forward = run(dir.path(), &["status", "1", "completed", "--json"]);
    assert!(
        forward.status.success(),
        "{}",
        String::from_utf8_lossy(&forward.stderr)
    );
    let forward: Value = serde_json::from_slice(&forward.stdout).unwrap();
    assert_eq!(forward["data"]["status_id"], "completed");
    assert_eq!(forward["data"]["outcome"], "completed");
}

#[test]
fn legacy_status_cancelled_requires_reason() {
    let dir = tempdir().unwrap();
    let added = run(dir.path(), &["add", "legacy cancel"]);
    assert!(
        added.status.success(),
        "{}",
        String::from_utf8_lossy(&added.stderr)
    );

    let missing = run(dir.path(), &["status", "1", "cancelled"]);
    assert!(!missing.status.success());
    assert!(
        String::from_utf8_lossy(&missing.stderr).contains("requires a reason"),
        "stderr must explain the missing reason"
    );

    let with_reason = run(
        dir.path(),
        &["status", "1", "cancelled", "--reason", "legacy note"],
    );
    assert!(
        with_reason.status.success(),
        "{}",
        String::from_utf8_lossy(&with_reason.stderr)
    );
}

#[test]
fn legacy_cancel_reason_is_persisted_in_frontmatter_and_shown_by_see() {
    let dir = tempdir().unwrap();
    let added = run(dir.path(), &["add", "legacy reason"]);
    assert!(
        added.status.success(),
        "{}",
        String::from_utf8_lossy(&added.stderr)
    );
    let task_path = dir.path().join(".todoing").join("tasks").join("1.md");
    let plain = fs::read_to_string(&task_path).unwrap();
    assert!(
        !plain.contains("cancel_reason"),
        "non-cancelled tasks must not carry the field: {plain}"
    );

    let cancelled = run(
        dir.path(),
        &["status", "1", "cancelled", "--reason", "  smoke reason  "],
    );
    assert!(
        cancelled.status.success(),
        "{}",
        String::from_utf8_lossy(&cancelled.stderr)
    );
    let stored = fs::read_to_string(&task_path).unwrap();
    assert!(
        stored.contains("cancel_reason: smoke reason"),
        "reason must be persisted in the frontmatter: {stored}"
    );

    // Every CLI invocation reopens the store; a fresh process must read it back.
    let see = run(dir.path(), &["see", "1"]);
    assert!(
        see.status.success(),
        "{}",
        String::from_utf8_lossy(&see.stderr)
    );
    let stdout = String::from_utf8_lossy(&see.stdout);
    assert!(
        stdout.contains("cancel_reason: smoke reason"),
        "see must print the stored reason: {stdout}"
    );
}

#[test]
fn cli_write_without_lock_token_on_self_held_lock_blames_the_credential() {
    let dir = tempdir().unwrap();
    let initialized = run(dir.path(), &["init", "--json"]);
    assert!(initialized.status.success());

    let added = run(dir.path(), &["add", "locked task", "--json"]);
    assert!(added.status.success());

    let acquired = run(dir.path(), &["lock", "acquire", "1", "--json"]);
    assert!(
        acquired.status.success(),
        "{}",
        String::from_utf8_lossy(&acquired.stderr)
    );
    let grant: Value = serde_json::from_slice(&acquired.stdout).unwrap();
    assert!(!grant["data"]["lock_token"].as_str().unwrap().is_empty());

    // Same client, lock held, but the acquisition token is not in the env:
    // the refusal must name TODOING_LOCK_TOKEN instead of another client.
    let refused = run_without_lock_token(dir.path(), &["status", "1", "in_progress", "--json"]);
    assert_eq!(refused.status.code(), Some(4));
    let response: Value = serde_json::from_slice(&refused.stdout).unwrap();
    assert_eq!(response["error"]["code"], "task_locked");
    let message = response["error"]["message"].as_str().unwrap();
    assert!(
        message.contains("TODOING_LOCK_TOKEN"),
        "message must name the env var: {message}"
    );
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(
        stderr.contains("TODOING_LOCK_TOKEN"),
        "stderr must name the env var: {stderr}"
    );
}

#[test]
fn api_write_without_lock_token_on_self_held_lock_blames_the_credential() {
    let dir = tempdir().unwrap();
    let initialized = run(dir.path(), &["init", "--json"]);
    assert!(initialized.status.success());
    let init: Value = serde_json::from_slice(&initialized.stdout).unwrap();
    let project_id = init["data"]["project_id"].clone();

    let added = run(dir.path(), &["add", "locked task", "--json"]);
    assert!(added.status.success());

    let acquired = run(dir.path(), &["lock", "acquire", "1", "--json"]);
    assert!(
        acquired.status.success(),
        "{}",
        String::from_utf8_lossy(&acquired.stderr)
    );
    let grant: Value = serde_json::from_slice(&acquired.stdout).unwrap();
    let token = grant["data"]["lock_token"].as_str().unwrap().to_owned();

    // The API derives its project root from the CLI's, so the same user in the
    // same directory shares the deterministic lock owner identity.
    let request = serde_json::json!({
        "api_version": 1,
        "project_id": project_id,
        "actor_id": "api-tester",
        "operation": "task.status.set",
        "args": {"task_id": 1, "status_id": "in_progress"},
        "request_id": "00000000-0000-4000-8000-0000000000a1",
        "lock_token": null
    });
    let refused =
        run_with_input_without_lock_token(dir.path(), &["--json", "api"], &request.to_string());
    assert_eq!(refused.status.code(), Some(4));
    let response: Value = serde_json::from_slice(&refused.stdout).unwrap();
    assert_eq!(response["error"]["code"], "task_locked");
    let message = response["error"]["message"].as_str().unwrap();
    assert!(
        message.contains("lock_token") && message.contains("TODOING_LOCK_TOKEN"),
        "message must name both token channels: {message}"
    );

    // The same write succeeds once the envelope carries the acquisition token.
    let request = serde_json::json!({
        "api_version": 1,
        "project_id": project_id,
        "actor_id": "api-tester",
        "operation": "task.status.set",
        "args": {"task_id": 1, "status_id": "in_progress"},
        "request_id": "00000000-0000-4000-8000-0000000000a2",
        "lock_token": token
    });
    let accepted = run_with_input(dir.path(), &["--json", "api"], &request.to_string());
    assert!(
        accepted.status.success(),
        "{}",
        String::from_utf8_lossy(&accepted.stderr)
    );
    let response: Value = serde_json::from_slice(&accepted.stdout).unwrap();
    assert_eq!(response["data"]["task"]["status_id"], "in_progress");
}
fn run_with_input_and_env(
    root: &Path,
    args: &[&str],
    input: &str,
    env: &[(&str, &str)],
) -> std::process::Output {
    use std::process::Stdio;
    let mut command = todoing_command(root, args);
    command.env_remove("TODOING_LOCK_TOKEN");
    for (key, value) in env {
        command.env(key, value);
    }
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("todoing binary should run");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

fn api_request(project_id: &str, operation: &str, args: Value) -> Value {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    // Mutating operations require a UUIDv4/v7 request_id (durable replay
    // protection); a per-call counter keeps every request distinct.
    let request_id = format!(
        "00000000-0000-4000-8000-{:012x}",
        COUNTER.fetch_add(1, Ordering::SeqCst) + 1
    );
    serde_json::json!({
        "api_version": 1,
        "project_id": project_id,
        "actor_id": "api-tester",
        "operation": operation,
        "args": args,
        "request_id": request_id
    })
}

const LOCK_CYCLE_CONFIG: &str = r#"format_version = 1

[[statuses]]
id = "backlog"
label = "Backlog"

[[statuses]]
id = "in_progress"
label = "In Progress"

[[statuses]]
id = "completed"
label = "Completed"
outcome = "completed"

[[statuses]]
id = "cancelled"
label = "Cancelled"
outcome = "cancelled"

[[transitions]]
from = "backlog"
to = "in_progress"

[[transitions]]
from = "in_progress"
to = "backlog"

[[transitions]]
from = "in_progress"
to = "completed"

[[transitions]]
from = "completed"
to = "in_progress"

[[transitions]]
from = "backlog"
to = "cancelled"

[[transitions]]
from = "in_progress"
to = "cancelled"

[[transitions]]
from = "completed"
to = "cancelled"
"#;

fn assert_api_ok(output: &std::process::Output, step: &str) -> Value {
    assert!(
        output.status.success(),
        "{step} failed with {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(response["ok"], true, "{step} returned: {response}");
    assert_ne!(
        response
            .get("error")
            .and_then(|error| error["code"].as_str()),
        Some("task_locked"),
        "{step} must not report task_locked: {response}"
    );
    response
}

#[test]
fn api_lock_cycle_accepts_env_lock_token_without_envelope_field() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    git(
        root,
        &["config", "user.email", "todoing-test@example.invalid"],
    );
    git(root, &["config", "user.name", "Todoing Test"]);
    fs::write(root.join("tracked.txt"), "initial").unwrap();
    git(root, &["add", "tracked.txt"]);
    git(root, &["commit", "-m", "initial"]);
    let head = Command::new("git")
        .current_dir(root)
        .args(["rev-parse", "HEAD"])
        .output()
        .unwrap();
    let revision = String::from_utf8(head.stdout).unwrap().trim().to_string();

    let initialized = run(root, &["init", "--json"]);
    assert!(initialized.status.success());
    let project_id = {
        let response: Value = serde_json::from_slice(&initialized.stdout).unwrap();
        response["data"]["project_id"].as_str().unwrap().to_string()
    };
    fs::write(root.join(".todoing").join("config.toml"), LOCK_CYCLE_CONFIG).unwrap();

    let added = run(root, &["add", "api lock cycle", "--json"]);
    assert!(added.status.success());

    // Acquisition happens without any credential channel.
    let acquired = run_with_input_and_env(
        root,
        &["--json", "api"],
        &api_request(
            &project_id,
            "task.lock.acquire",
            serde_json::json!({"task_id": 1}),
        )
        .to_string(),
        &[],
    );
    let grant = assert_api_ok(&acquired, "task.lock.acquire");
    let token = grant["data"]["lock_token"].as_str().unwrap().to_string();
    let owner_id = grant["data"]["owner_id"].as_str().unwrap().to_string();
    let fencing_generation = grant["data"]["fencing_generation"].as_i64().unwrap();

    // Every guarded write below carries the credential only via the
    // TODOING_LOCK_TOKEN environment variable of the child process.
    let env = [("TODOING_LOCK_TOKEN", token.as_str())];
    let steps: [(&str, &str, Value); 4] = [
        (
            "status backlog->in_progress",
            "task.status.set",
            serde_json::json!({"task_id": 1, "status_id": "in_progress"}),
        ),
        (
            "commit.add",
            "task.commit.add",
            serde_json::json!({"task_id": 1, "revision": revision}),
        ),
        (
            "status in_progress->completed",
            "task.status.set",
            serde_json::json!({"task_id": 1, "status_id": "completed"}),
        ),
        (
            "release",
            "task.lock.release",
            serde_json::json!({
                "task_id": 1,
                "owner_id": owner_id,
                "fencing_generation": fencing_generation
            }),
        ),
    ];
    for (step, operation, args) in steps {
        let output = run_with_input_and_env(
            root,
            &["--json", "api"],
            &api_request(&project_id, operation, args).to_string(),
            &env,
        );
        assert_api_ok(&output, step);
    }

    let final_task = run_with_input_and_env(
        root,
        &["--json", "api"],
        &api_request(&project_id, "task.get", serde_json::json!({"task_id": 1})).to_string(),
        &[],
    );
    let response = assert_api_ok(&final_task, "task.get");
    assert_eq!(response["data"]["task"]["status_id"], "completed");
}

#[test]
fn api_envelope_lock_token_wins_over_env_lock_token() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let initialized = run(root, &["init", "--json"]);
    assert!(initialized.status.success());
    let project_id = {
        let response: Value = serde_json::from_slice(&initialized.stdout).unwrap();
        response["data"]["project_id"].as_str().unwrap().to_string()
    };
    let added = run(root, &["add", "precedence task", "--json"]);
    assert!(added.status.success());

    let acquired = run_with_input_and_env(
        root,
        &["--json", "api"],
        &api_request(
            &project_id,
            "task.lock.acquire",
            serde_json::json!({"task_id": 1}),
        )
        .to_string(),
        &[],
    );
    let token = assert_api_ok(&acquired, "task.lock.acquire")["data"]["lock_token"]
        .as_str()
        .unwrap()
        .to_string();

    let mut request = api_request(
        &project_id,
        "task.status.set",
        serde_json::json!({"task_id": 1, "status_id": "in_progress"}),
    );
    request["lock_token"] = serde_json::Value::String(token);
    let output = run_with_input_and_env(
        root,
        &["--json", "api"],
        &request.to_string(),
        &[("TODOING_LOCK_TOKEN", "bogus")],
    );
    assert_api_ok(&output, "status.set with envelope token over bogus env");
}

#[test]
fn api_args_lock_token_gets_top_level_field_guidance() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let initialized = run(root, &["init", "--json"]);
    assert!(initialized.status.success());
    let project_id = {
        let response: Value = serde_json::from_slice(&initialized.stdout).unwrap();
        response["data"]["project_id"].as_str().unwrap().to_string()
    };

    let request = api_request(
        &project_id,
        "task.lock.heartbeat",
        serde_json::json!({
            "task_id": 1,
            "owner_id": "owner",
            "fencing_generation": 1,
            "lock_token": "secret"
        }),
    );
    let output = run_with_input_and_env(root, &["--json", "api"], &request.to_string(), &[]);
    assert_eq!(output.status.code(), Some(2));
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(response["ok"], false);
    assert_eq!(response["error"]["code"], "invalid_request");
    let message = response["error"]["message"].as_str().unwrap();
    assert!(
        message.contains("lock_token")
            && message.contains("top-level")
            && message.contains("TODOING_LOCK_TOKEN"),
        "message must guide the caller to the top-level field or env: {message}"
    );
}

// 2. The acquire refusal against a live lock names the way out and the wait window.
#[test]
fn lock_acquire_refusal_names_recover_and_wait_window() {
    let dir = tempdir().unwrap();
    init_wave2_project(dir.path());
    assert!(run(dir.path(), &["add", "locked task"]).status.success());
    let first = run(dir.path(), &["lock", "acquire", "1", "--json"]);
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );

    // The wave2 config carries no [locking] section: lease 300 s + grace 60 s.
    let refused = run(dir.path(), &["lock", "acquire", "1", "--json"]);
    assert_eq!(refused.status.code(), Some(4), "task_locked exits 4");
    let envelope: Value = serde_json::from_slice(&refused.stdout).unwrap();
    assert_eq!(envelope["ok"], false);
    assert_eq!(envelope["error"]["code"], "task_locked");
    assert_eq!(envelope["error"]["retryable"], true);
    let hint = envelope["error"]["hint"].as_str().expect("error.hint");
    assert!(
        hint.contains("todoing lock recover 1"),
        "hint names the exact recovery command: {hint}"
    );
    assert!(
        hint.contains("360"),
        "hint states the wait window in seconds: {hint}"
    );

    // The non-JSON path prints Hint: after Error: on stderr with the same content.
    let plain = run(dir.path(), &["lock", "acquire", "1"]);
    assert_eq!(plain.status.code(), Some(4));
    let stderr = String::from_utf8_lossy(&plain.stderr);
    let error_at = stderr.find("Error:").expect("Error line");
    let hint_at = stderr.find("Hint:").expect("Hint line");
    assert!(hint_at > error_at, "Hint follows Error: {stderr}");
    let hint = &stderr[hint_at..];
    assert!(
        hint.contains("todoing lock recover 1"),
        "stderr hint names the recovery command: {stderr}"
    );
    assert!(
        hint.contains("360"),
        "stderr hint states the wait window: {stderr}"
    );
}

// 2. The same refusal through the JSON API carries the API-phrased hint.
#[test]
fn api_lock_acquire_refusal_hint_names_recover_operation() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let initialized = run(root, &["init", "--json"]);
    assert!(initialized.status.success());
    let project_id = {
        let response: Value = serde_json::from_slice(&initialized.stdout).unwrap();
        response["data"]["project_id"].as_str().unwrap().to_string()
    };
    let added = run(root, &["add", "api locked task", "--json"]);
    assert!(added.status.success());

    let acquire = || {
        run_with_input_and_env(
            root,
            &["--json", "api"],
            &api_request(
                &project_id,
                "task.lock.acquire",
                serde_json::json!({"task_id": 1}),
            )
            .to_string(),
            &[],
        )
    };
    assert_api_ok(&acquire(), "task.lock.acquire");

    let refused = acquire();
    let response: Value = serde_json::from_slice(&refused.stdout).unwrap();
    assert_eq!(response["ok"], false);
    assert_eq!(response["error"]["code"], "task_locked");
    assert_eq!(response["error"]["retryable"], true);
    let hint = response["error"]["hint"].as_str().expect("error.hint");
    assert!(
        hint.contains("task.lock.recover"),
        "API hint names the recovery operation: {hint}"
    );
    assert!(
        hint.contains("360"),
        "API hint states the wait window in seconds: {hint}"
    );
}

// 2. The lock help documents the recovery path after lease plus grace.
#[test]
fn lock_help_documents_recovery_after_lease_and_grace() {
    let dir = tempdir().unwrap();
    init_wave2_project(dir.path());

    let help = run(dir.path(), &["lock", "--help"]);
    assert!(help.status.success());
    // Clap wraps help lines; normalize whitespace before phrase matching.
    let help = String::from_utf8_lossy(&help.stdout);
    let help = help
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    assert!(
        help.contains("lock recover"),
        "lock help names the recovery command: {help}"
    );
    assert!(
        help.contains("lease") && help.contains("grace"),
        "lock help states the lease-plus-grace rule: {help}"
    );
    assert!(
        help.contains("never"),
        "lock help states that acquire never takes over a live lock: {help}"
    );
}

/// The text following `name` on the first help line that starts with it.
fn help_text_after(help: &str, name: &str) -> String {
    help.lines()
        .map(str::trim_start)
        .find(|line| line.starts_with(name))
        .map(|line| line[name.len()..].trim().to_owned())
        .unwrap_or_else(|| panic!("no help line starts with {name:?}: {help}"))
}

// F. The lock command list describes heartbeat and release in one sentence each.
#[test]
fn lock_help_describes_heartbeat_and_release() {
    let dir = tempdir().unwrap();
    init_wave2_project(dir.path());

    let help = run(dir.path(), &["lock", "--help"]);
    assert!(help.status.success());
    let help = String::from_utf8_lossy(&help.stdout).into_owned();
    for name in ["heartbeat", "release"] {
        let description = help_text_after(&help, name);
        assert!(
            !description.is_empty(),
            "`lock --help` leaves {name} without a description: {help}"
        );
        assert!(
            description.ends_with('.'),
            "{name} gets a one-sentence description, like acquire and recover: {description}"
        );
    }
}

// F. `lock release --help` shows a token-env example, names the three arguments,
// and states that the token is never passed as an argument.
#[test]
fn lock_release_help_shows_token_env_example() {
    let dir = tempdir().unwrap();
    init_wave2_project(dir.path());

    let help = run(dir.path(), &["lock", "release", "--help"]);
    assert!(help.status.success());
    let help = String::from_utf8_lossy(&help.stdout).into_owned();
    let example = help
        .lines()
        .find(|line| line.contains("TODOING_LOCK_TOKEN="))
        .unwrap_or_else(|| panic!("release help lacks a TODOING_LOCK_TOKEN example: {help}"));
    assert!(
        example.contains("todoing lock release <ID> <OWNER_ID> <FENCING_GENERATION>"),
        "the example names the three positional arguments: {example}"
    );
    let normalized = help
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    assert!(
        normalized.contains("never") && normalized.contains("argument"),
        "release help says the token is read from the environment, never an argument: {help}"
    );
    for name in ["<ID>", "<OWNER_ID>", "<FENCING_GENERATION>"] {
        assert!(
            !help_text_after(&help, name).is_empty(),
            "release help leaves {name} without a description: {help}"
        );
    }
}

// F. `lock acquire --help` describes its <ID> argument.
#[test]
fn lock_acquire_help_describes_id_argument() {
    let dir = tempdir().unwrap();
    init_wave2_project(dir.path());

    let help = run(dir.path(), &["lock", "acquire", "--help"]);
    assert!(help.status.success());
    let help = String::from_utf8_lossy(&help.stdout).into_owned();
    assert!(
        help_text_after(&help, "<ID>").starts_with("Task ID"),
        "acquire help describes <ID> like the other task-id arguments: {help}"
    );
}

// F. `lock heartbeat --help` describes its positional arguments too.
#[test]
fn lock_heartbeat_help_describes_positional_arguments() {
    let dir = tempdir().unwrap();
    init_wave2_project(dir.path());

    let help = run(dir.path(), &["lock", "heartbeat", "--help"]);
    assert!(help.status.success());
    let help = String::from_utf8_lossy(&help.stdout).into_owned();
    for name in ["<ID>", "<OWNER_ID>", "<FENCING_GENERATION>"] {
        assert!(
            !help_text_after(&help, name).is_empty(),
            "heartbeat help leaves {name} without a description: {help}"
        );
    }
}

// ---- Explicit lock client identity (TODOING_SESSION_ID) ----

fn run_with_session(root: &Path, args: &[&str], session: Option<&str>) -> std::process::Output {
    let mut command = todoing_command(root, args);
    command
        .env_remove("TODOING_LOCK_TOKEN")
        .env_remove("TODOING_SESSION_ID");
    if let Some(value) = session {
        command.env("TODOING_SESSION_ID", value);
    }
    command.output().expect("todoing binary should run")
}

/// The legacy deterministic owner id: OS user + canonical project root,
/// domain-separated, as derived before `TODOING_SESSION_ID` existed.
fn legacy_owner_id(root: &Path) -> String {
    use sha2::{Digest, Sha256};
    let user = std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .unwrap_or_else(|_| "user".to_owned());
    let canonical_root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let digest = Sha256::digest(
        format!("todoing-lock-owner\0{user}\0{}", canonical_root.display()).as_bytes(),
    );
    format!("session-{}", hex::encode(&digest[..16]))
}

#[test]
fn session_id_unset_or_empty_keeps_legacy_owner_identity() {
    let dir = tempdir().unwrap();
    init_wave2_project(dir.path());
    let root = dir.path();
    assert!(run(root, &["add", "legacy task"]).status.success());
    assert!(run(root, &["add", "second task"]).status.success());
    assert!(run(root, &["add", "third task"]).status.success());

    let expected = legacy_owner_id(root);
    assert!(expected.starts_with("session-"));

    // Unset: the owner id is the legacy deterministic value.
    let unset = run_with_session(root, &["lock", "acquire", "1", "--json"], None);
    assert!(
        unset.status.success(),
        "{}",
        String::from_utf8_lossy(&unset.stderr)
    );
    let grant: Value = serde_json::from_slice(&unset.stdout).unwrap();
    assert_eq!(grant["data"]["owner_id"], expected);

    // Empty string: exactly like unset.
    let empty = run_with_session(root, &["lock", "acquire", "2", "--json"], Some(""));
    assert!(
        empty.status.success(),
        "{}",
        String::from_utf8_lossy(&empty.stderr)
    );
    let grant: Value = serde_json::from_slice(&empty.stdout).unwrap();
    assert_eq!(grant["data"]["owner_id"], expected);

    // Whitespace-only: exactly like unset.
    let blank = run_with_session(root, &["lock", "acquire", "3", "--json"], Some("   "));
    assert!(
        blank.status.success(),
        "{}",
        String::from_utf8_lossy(&blank.stderr)
    );
    let grant: Value = serde_json::from_slice(&blank.stdout).unwrap();
    assert_eq!(grant["data"]["owner_id"], expected);
}

#[test]
fn distinct_session_ids_yield_distinct_owners_and_block_cross_client_use() {
    let dir = tempdir().unwrap();
    init_wave2_project(dir.path());
    let root = dir.path();
    assert!(run(root, &["add", "alpha task"]).status.success());
    assert!(run(root, &["add", "beta task"]).status.success());

    let acquired = run_with_session(root, &["lock", "acquire", "1", "--json"], Some("alpha"));
    assert!(
        acquired.status.success(),
        "{}",
        String::from_utf8_lossy(&acquired.stderr)
    );
    let grant_a: Value = serde_json::from_slice(&acquired.stdout).unwrap();
    let owner_a = grant_a["data"]["owner_id"].as_str().unwrap().to_owned();
    let token_a = grant_a["data"]["lock_token"].as_str().unwrap().to_owned();

    // B never steals A's live lock.
    let steal = run_with_session(root, &["lock", "acquire", "1", "--json"], Some("beta"));
    assert_eq!(steal.status.code(), Some(4));
    let envelope: Value = serde_json::from_slice(&steal.stdout).unwrap();
    assert_eq!(envelope["error"]["code"], "task_locked");

    // A different session is a different client: distinct owner id.
    let b_grant = run_with_session(root, &["lock", "acquire", "2", "--json"], Some("beta"));
    assert!(
        b_grant.status.success(),
        "{}",
        String::from_utf8_lossy(&b_grant.stderr)
    );
    let grant_b: Value = serde_json::from_slice(&b_grant.stdout).unwrap();
    let owner_b = grant_b["data"]["owner_id"].as_str().unwrap();
    assert_ne!(
        owner_b, owner_a,
        "distinct session ids must yield distinct owner ids"
    );

    // B's credential-free write to A's lock is the foreign-client refusal,
    // not the self-held credential message.
    let refused = run_with_session(
        root,
        &["status", "1", "in_progress", "--json"],
        Some("beta"),
    );
    assert_eq!(refused.status.code(), Some(4));
    let response: Value = serde_json::from_slice(&refused.stdout).unwrap();
    assert_eq!(response["error"]["code"], "task_locked");
    let message = response["error"]["message"].as_str().unwrap();
    assert_eq!(
        message, "Task is locked by another client",
        "a different session must not be told the lock is self-held: {message}"
    );

    // is_me follows the selected identity, not the machine identity alone.
    let get_lock_is_me = |session: &str| {
        let out = run_with_input_and_env(
            root,
            &["--json", "api"],
            &api_request(
                "wave2-project",
                "task.get",
                serde_json::json!({"task_id": 1}),
            )
            .to_string(),
            &[("TODOING_SESSION_ID", session)],
        );
        let response = assert_api_ok(&out, &format!("task.get as {session}"));
        response["data"]["task"]["lock"]["is_me"]
            .as_bool()
            .expect("is_me")
    };
    assert!(
        !get_lock_is_me("beta"),
        "another session must not see the lock as self-held"
    );
    assert!(get_lock_is_me("alpha"));

    // A's own write with its token still succeeds.
    let write = run_with_input_and_env(
        root,
        &["status", "1", "in_progress", "--json"],
        "",
        &[
            ("TODOING_SESSION_ID", "alpha"),
            ("TODOING_LOCK_TOKEN", &token_a),
        ],
    );
    assert!(
        write.status.success(),
        "{}",
        String::from_utf8_lossy(&write.stderr)
    );
}

#[test]
fn lock_acquire_refusal_hint_names_session_id_env_var() {
    let dir = tempdir().unwrap();
    init_wave2_project(dir.path());
    let root = dir.path();
    assert!(run(root, &["add", "locked task"]).status.success());
    let first = run_with_session(root, &["lock", "acquire", "1", "--json"], Some("alpha"));
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );

    let refused = run_with_session(root, &["lock", "acquire", "1", "--json"], Some("beta"));
    assert_eq!(refused.status.code(), Some(4));
    let envelope: Value = serde_json::from_slice(&refused.stdout).unwrap();
    assert_eq!(envelope["error"]["code"], "task_locked");
    let hint = envelope["error"]["hint"].as_str().expect("error.hint");
    assert!(
        hint.contains("TODOING_SESSION_ID"),
        "hint names the client identity variable: {hint}"
    );
    assert!(
        hint.contains("todoing lock recover 1"),
        "hint keeps the recovery command: {hint}"
    );
    assert!(hint.contains("360"), "hint keeps the wait window: {hint}");

    let plain = run_with_session(root, &["lock", "acquire", "1"], Some("beta"));
    assert_eq!(plain.status.code(), Some(4));
    let stderr = String::from_utf8_lossy(&plain.stderr);
    let hint_at = stderr.find("Hint:").expect("Hint line");
    let hint = &stderr[hint_at..];
    assert!(
        hint.contains("TODOING_SESSION_ID"),
        "stderr hint names the client identity variable: {stderr}"
    );
}

#[test]
fn lock_recover_refuses_other_session_before_lease_and_grace() {
    let dir = tempdir().unwrap();
    init_wave2_project(dir.path());
    let root = dir.path();
    assert!(run(root, &["add", "locked task"]).status.success());
    let first = run_with_session(root, &["lock", "acquire", "1", "--json"], Some("alpha"));
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );

    // Recovery stays identity-independent: B's recover while A's lease is
    // live is refused with task_locked, exactly as for the owner itself.
    let refused = run_with_session(root, &["lock", "recover", "1", "--json"], Some("beta"));
    assert_eq!(refused.status.code(), Some(4));
    let envelope: Value = serde_json::from_slice(&refused.stdout).unwrap();
    assert_eq!(envelope["error"]["code"], "task_locked");

    let owner = run_with_session(root, &["lock", "recover", "1", "--json"], Some("alpha"));
    assert_eq!(owner.status.code(), Some(4));
    let envelope: Value = serde_json::from_slice(&owner.stdout).unwrap();
    assert_eq!(envelope["error"]["code"], "task_locked");
}

#[test]
fn api_acquire_and_init_ignore_env_lock_token() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let initialized = run(root, &["init", "--json"]);
    assert!(initialized.status.success());
    let project_id = {
        let response: Value = serde_json::from_slice(&initialized.stdout).unwrap();
        response["data"]["project_id"].as_str().unwrap().to_string()
    };
    let added = run(root, &["add", "first task", "--json"]);
    assert!(added.status.success());
    let added = run(root, &["add", "second task", "--json"]);
    assert!(added.status.success());

    let acquired = run_with_input_and_env(
        root,
        &["--json", "api"],
        &api_request(
            &project_id,
            "task.lock.acquire",
            serde_json::json!({"task_id": 1}),
        )
        .to_string(),
        &[],
    );
    let token = assert_api_ok(&acquired, "task.lock.acquire")["data"]["lock_token"]
        .as_str()
        .unwrap()
        .to_string();

    // A valid token in the environment must not block acquiring a second lock.
    let second = run_with_input_and_env(
        root,
        &["--json", "api"],
        &api_request(
            &project_id,
            "task.lock.acquire",
            serde_json::json!({"task_id": 2}),
        )
        .to_string(),
        &[("TODOING_LOCK_TOKEN", token.as_str())],
    );
    assert_api_ok(&second, "second task.lock.acquire with env token set");

    // store.init must also ignore the environment credential.
    let fresh = tempdir().unwrap();
    let init = run_with_input_and_env(
        fresh.path(),
        &["--json", "api"],
        &api_request("env-project", "store.init", serde_json::json!({})).to_string(),
        &[("TODOING_LOCK_TOKEN", token.as_str())],
    );
    assert_api_ok(&init, "store.init with env token set");
}

fn sqlite_project_dir() -> tempfile::TempDir {
    let dir = tempdir().unwrap();
    let initialized = run(dir.path(), &["init", "--json"]);
    assert!(
        initialized.status.success(),
        "{}",
        String::from_utf8_lossy(&initialized.stderr)
    );
    dir
}

fn run_json(root: &Path, args: &[&str]) -> (i32, Value, String) {
    let output = run(root, args);
    let json: Value = serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!(
            "expected JSON from todoing {:?}: {error}: {}",
            args,
            String::from_utf8_lossy(&output.stdout)
        )
    });
    (
        output.status.code().unwrap_or(-1),
        json,
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[test]
fn group_cli_create_list_show_and_set_round_trip() {
    let dir = sqlite_project_dir();
    let root = dir.path();

    let created = run_json(
        root,
        &[
            "group",
            "add",
            "--id",
            "g-1",
            "Migrations",
            "--goal",
            "Move schema to v4",
            "--done-when",
            "All migrations applied",
            "--json",
        ],
    );
    assert_eq!(created.0, 0, "{}", created.2);
    assert_eq!(created.1["ok"], true);
    assert_eq!(created.1["data"]["id"], "g-1");
    assert_eq!(created.1["data"]["title"], "Migrations");
    assert_eq!(created.1["data"]["state"]["status"], "empty");

    let duplicate = run_json(
        root,
        &[
            "group",
            "add",
            "--id",
            "g-1",
            "Again",
            "--goal",
            "g",
            "--done-when",
            "d",
            "--json",
        ],
    );
    assert_eq!(duplicate.0, 4);
    assert_eq!(duplicate.1["ok"], false);
    assert_eq!(duplicate.1["error"]["code"], "group_already_exists");
    assert!(
        duplicate.2.contains("group ls"),
        "duplicate hint missing: {}",
        duplicate.2
    );

    let listed = run_json(root, &["group", "ls", "--json"]);
    assert_eq!(listed.0, 0, "{}", listed.2);
    assert_eq!(listed.1["data"].as_array().unwrap().len(), 1);
    assert_eq!(listed.1["data"][0]["id"], "g-1");

    let human = run(root, &["group", "ls"]);
    assert!(human.status.success());
    assert!(String::from_utf8_lossy(&human.stdout).contains("g-1"));

    let shown = run_json(root, &["group", "show", "g-1", "--json"]);
    assert_eq!(shown.0, 0, "{}", shown.2);
    assert_eq!(shown.1["data"]["goal"], "Move schema to v4");

    let missing = run_json(root, &["group", "show", "g-none", "--json"]);
    assert_eq!(missing.0, 3);
    assert_eq!(missing.1["error"]["code"], "group_not_found");

    let updated = run_json(
        root,
        &[
            "group", "set", "g-1", "--title", "Renamed", "--reason", "rename", "--json",
        ],
    );
    assert_eq!(updated.0, 0, "{}", updated.2);
    assert_eq!(updated.1["data"]["title"], "Renamed");

    let blank_reason = run_json(
        root,
        &[
            "group", "set", "g-1", "--title", "X", "--reason", "", "--json",
        ],
    );
    assert_eq!(blank_reason.0, 2);
    assert_eq!(blank_reason.1["error"]["code"], "group_reason_required");

    let missing_set = run_json(root, &["group", "set", "g-none", "--reason", "r", "--json"]);
    assert_eq!(missing_set.0, 3);
    assert_eq!(missing_set.1["error"]["code"], "group_not_found");
}

fn add_member(root: &Path, group: &str, task: &str, position: &str) {
    assert!(
        run(
            root,
            &[
                "group",
                "member",
                "add",
                group,
                task,
                "--position",
                position,
                "--reason",
                "join",
                "--json"
            ]
        )
        .status
        .success()
    );
}

#[test]
fn group_show_next_task_id_prefers_in_progress_member() {
    let dir = sqlite_project_dir();
    let root = dir.path();
    assert!(run(root, &["add", "alpha", "--json"]).status.success());
    assert!(run(root, &["add", "beta", "--json"]).status.success());
    assert!(
        run(
            root,
            &[
                "group",
                "add",
                "--id",
                "g-1",
                "Crew",
                "--goal",
                "g",
                "--done-when",
                "d",
                "--json"
            ]
        )
        .status
        .success()
    );
    add_member(root, "g-1", "1", "0");
    add_member(root, "g-1", "2", "1");
    assert!(
        run(root, &["status", "2", "in_progress", "--json"])
            .status
            .success()
    );

    let shown = run_json(root, &["group", "show", "g-1", "--json"]);
    assert_eq!(shown.0, 0, "{}", shown.2);
    assert_eq!(shown.1["data"]["state"]["next_task_id"], 2);
}

#[test]
fn group_show_next_task_id_falls_back_to_first_open_member() {
    let dir = sqlite_project_dir();
    let root = dir.path();
    assert!(run(root, &["add", "alpha", "--json"]).status.success());
    assert!(run(root, &["add", "beta", "--json"]).status.success());
    assert!(
        run(
            root,
            &[
                "group",
                "add",
                "--id",
                "g-1",
                "Crew",
                "--goal",
                "g",
                "--done-when",
                "d",
                "--json"
            ]
        )
        .status
        .success()
    );
    add_member(root, "g-1", "1", "0");
    add_member(root, "g-1", "2", "1");

    let shown = run_json(root, &["group", "show", "g-1", "--json"]);
    assert_eq!(shown.0, 0, "{}", shown.2);
    assert_eq!(shown.1["data"]["state"]["next_task_id"], 1);
}

#[test]
fn group_show_next_task_id_picks_first_in_progress_by_position() {
    let dir = sqlite_project_dir();
    let root = dir.path();
    assert!(run(root, &["add", "alpha", "--json"]).status.success());
    assert!(run(root, &["add", "beta", "--json"]).status.success());
    assert!(run(root, &["add", "gamma", "--json"]).status.success());
    assert!(
        run(
            root,
            &[
                "group",
                "add",
                "--id",
                "g-1",
                "Crew",
                "--goal",
                "g",
                "--done-when",
                "d",
                "--json"
            ]
        )
        .status
        .success()
    );
    add_member(root, "g-1", "1", "0");
    add_member(root, "g-1", "2", "1");
    add_member(root, "g-1", "3", "2");
    assert!(
        run(root, &["status", "2", "in_progress", "--json"])
            .status
            .success()
    );
    assert!(
        run(root, &["status", "3", "in_progress", "--json"])
            .status
            .success()
    );

    let shown = run_json(root, &["group", "show", "g-1", "--json"]);
    assert_eq!(shown.0, 0, "{}", shown.2);
    assert_eq!(shown.1["data"]["state"]["next_task_id"], 2);
}

#[test]
fn group_member_cli_tracks_positions_and_error_codes() {
    let dir = sqlite_project_dir();
    let root = dir.path();
    assert!(run(root, &["add", "alpha", "--json"]).status.success());
    assert!(run(root, &["add", "beta", "--json"]).status.success());
    assert!(
        run(
            root,
            &[
                "group",
                "add",
                "--id",
                "g-1",
                "Crew",
                "--goal",
                "g",
                "--done-when",
                "d",
                "--json"
            ]
        )
        .status
        .success()
    );

    let no_reason = run_json(
        root,
        &[
            "group",
            "member",
            "add",
            "g-1",
            "1",
            "--position",
            "0",
            "--json",
        ],
    );
    assert_eq!(no_reason.0, 2);
    assert_eq!(no_reason.1["error"]["code"], "group_reason_required");
    let unchanged = run_json(root, &["group", "show", "g-1", "--json"]);
    assert_eq!(unchanged.1["data"]["state"]["total"], 0);

    let added = run_json(
        root,
        &[
            "group",
            "member",
            "add",
            "g-1",
            "1",
            "--position",
            "0",
            "--reason",
            "first",
            "--json",
        ],
    );
    assert_eq!(added.0, 0, "{}", added.2);
    assert_eq!(
        added.1["data"]["group"]["members"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(added.1["data"]["no_op"], false);

    let again = run_json(
        root,
        &[
            "group",
            "member",
            "add",
            "g-1",
            "1",
            "--position",
            "0",
            "--reason",
            "again",
            "--json",
        ],
    );
    assert_eq!(again.0, 0, "{}", again.2);
    assert_eq!(again.1["data"]["no_op"], true);

    let shifted = run_json(
        root,
        &[
            "group",
            "member",
            "add",
            "g-1",
            "2",
            "--position",
            "0",
            "--reason",
            "second",
            "--json",
        ],
    );
    assert_eq!(shifted.0, 0, "{}", shifted.2);
    let members = shifted.1["data"]["group"]["members"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(members[0]["task_id"], 2);
    assert_eq!(members[1]["task_id"], 1);

    let moved = run_json(
        root,
        &[
            "group",
            "member",
            "mv",
            "g-1",
            "1",
            "--position",
            "0",
            "--reason",
            "swap",
            "--json",
        ],
    );
    assert_eq!(moved.0, 0, "{}", moved.2);
    assert_eq!(moved.1["data"]["members"][0]["task_id"], 1);

    let unknown_task = run_json(
        root,
        &[
            "group",
            "member",
            "add",
            "g-1",
            "9",
            "--position",
            "0",
            "--reason",
            "r",
            "--json",
        ],
    );
    assert_eq!(unknown_task.0, 3);
    assert_eq!(unknown_task.1["error"]["code"], "task_not_found");

    assert!(
        run(
            root,
            &[
                "group",
                "add",
                "--id",
                "g-2",
                "Other",
                "--goal",
                "g",
                "--done-when",
                "d",
                "--json"
            ]
        )
        .status
        .success()
    );
    let conflict = run_json(
        root,
        &[
            "group",
            "member",
            "add",
            "g-2",
            "1",
            "--position",
            "0",
            "--reason",
            "steal",
            "--json",
        ],
    );
    assert_eq!(conflict.0, 2);
    assert_eq!(conflict.1["error"]["code"], "group_member_conflict");

    let missing_member = run_json(
        root,
        &[
            "group", "member", "rm", "g-1", "9", "--reason", "r", "--json",
        ],
    );
    assert_eq!(missing_member.0, 3);
    assert_eq!(missing_member.1["error"]["code"], "group_member_not_found");

    let removed = run_json(
        root,
        &[
            "group", "member", "rm", "g-1", "1", "--reason", "dropped", "--json",
        ],
    );
    assert_eq!(removed.0, 0, "{}", removed.2);
    assert_eq!(removed.1["data"]["members"].as_array().unwrap().len(), 1);

    assert!(run(root, &["archive", "2", "--json"]).status.success());
    let archived_member = run_json(
        root,
        &[
            "group",
            "member",
            "add",
            "g-2",
            "2",
            "--position",
            "0",
            "--reason",
            "r",
            "--json",
        ],
    );
    assert_eq!(archived_member.0, 4);
    assert_eq!(archived_member.1["error"]["code"], "task_archived");
}

#[test]
fn group_member_move_alias_moves_like_mv() {
    let dir = sqlite_project_dir();
    let root = dir.path();
    assert!(run(root, &["add", "alpha", "--json"]).status.success());
    assert!(run(root, &["add", "beta", "--json"]).status.success());
    assert!(run(root, &["add", "gamma", "--json"]).status.success());
    assert!(
        run(
            root,
            &[
                "group",
                "add",
                "--id",
                "g-1",
                "Crew",
                "--goal",
                "g",
                "--done-when",
                "d",
                "--json"
            ]
        )
        .status
        .success()
    );
    add_member(root, "g-1", "1", "0");
    add_member(root, "g-1", "2", "1");
    add_member(root, "g-1", "3", "2");

    let moved = run_json(
        root,
        &[
            "group",
            "member",
            "move",
            "g-1",
            "3",
            "--position",
            "0",
            "--reason",
            "to the front",
            "--json",
        ],
    );
    assert_eq!(moved.0, 0, "{}", moved.2);
    let ids: Vec<i64> = moved.1["data"]["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|member| member["task_id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids, vec![3, 1, 2]);

    // The short name keeps working and moves the same member back.
    let back = run_json(
        root,
        &[
            "group",
            "member",
            "mv",
            "g-1",
            "3",
            "--position",
            "2",
            "--reason",
            "to the end",
            "--json",
        ],
    );
    assert_eq!(back.0, 0, "{}", back.2);
    let ids: Vec<i64> = back.1["data"]["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|member| member["task_id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids, vec![1, 2, 3]);

    // The alias also works without --json.
    let plain = run(
        root,
        &[
            "group",
            "member",
            "move",
            "g-1",
            "1",
            "--position",
            "2",
            "--reason",
            "swap",
        ],
    );
    assert!(
        plain.status.success(),
        "plain move alias failed: {}",
        String::from_utf8_lossy(&plain.stderr)
    );
}

// Item G of agent-ergonomics: `group member mv --to-group` moves a task from
// one group to another in one transaction. Fixture: g-a holds tasks 1..3 at
// positions 0..2, g-b holds tasks 4 and 5 at positions 0..1.
fn transfer_fixture(root: &Path) {
    for title in ["alpha", "beta", "gamma", "delta", "epsilon"] {
        assert!(run(root, &["add", title, "--json"]).status.success());
    }
    for (id, title) in [("g-a", "Crew"), ("g-b", "Focus")] {
        assert!(
            run(
                root,
                &[
                    "group",
                    "add",
                    "--id",
                    id,
                    title,
                    "--goal",
                    "g",
                    "--done-when",
                    "d",
                    "--json"
                ]
            )
            .status
            .success()
        );
    }
    add_member(root, "g-a", "1", "0");
    add_member(root, "g-a", "2", "1");
    add_member(root, "g-a", "3", "2");
    add_member(root, "g-b", "4", "0");
    add_member(root, "g-b", "5", "1");
}

fn member_ids(group: &Value) -> Vec<i64> {
    group["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|member| member["task_id"].as_i64().unwrap())
        .collect()
}

fn assert_dense_positions(group: &Value) {
    for (index, member) in group["members"].as_array().unwrap().iter().enumerate() {
        assert_eq!(
            member["position"], index as i64,
            "positions must stay dense"
        );
    }
}

// Group operations are recorded in operation_history with task_id NULL; the
// same direct store read the group unit tests use.
fn group_history_rows(root: &Path) -> Vec<(String, String, Option<String>, Option<String>)> {
    let connection = rusqlite::Connection::open(root.join(".todoing").join("todoing.db")).unwrap();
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

#[test]
fn group_member_transfer_moves_task_between_groups() {
    let dir = sqlite_project_dir();
    let root = dir.path();
    transfer_fixture(root);
    let history_before = group_history_rows(root).len();

    let moved = run_json(
        root,
        &[
            "group",
            "member",
            "mv",
            "g-a",
            "2",
            "--to-group",
            "g-b",
            "--reason",
            "focus",
            "--json",
        ],
    );
    assert_eq!(moved.0, 0, "{}", moved.2);
    // data stays one group object — the target — plus the source_group sibling.
    assert_eq!(moved.1["data"]["id"], "g-b");
    assert_eq!(member_ids(&moved.1["data"]), vec![4, 5, 2]);
    assert_eq!(moved.1["data"]["source_group"]["id"], "g-a");
    assert_eq!(member_ids(&moved.1["data"]["source_group"]), vec![1, 3]);
    assert_dense_positions(&moved.1["data"]);
    assert_dense_positions(&moved.1["data"]["source_group"]);

    let shown_a = run_json(root, &["group", "show", "g-a", "--json"]);
    assert_eq!(shown_a.0, 0, "{}", shown_a.2);
    assert_eq!(member_ids(&shown_a.1["data"]), vec![1, 3]);
    assert_dense_positions(&shown_a.1["data"]);
    let shown_b = run_json(root, &["group", "show", "g-b", "--json"]);
    assert_eq!(member_ids(&shown_b.1["data"]), vec![4, 5, 2]);
    assert_dense_positions(&shown_b.1["data"]);

    // The task reads as a member of its new group only.
    let listed = run_json(root, &["ls", "--json"]);
    let task = listed.1["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|task| task["id"] == 2)
        .expect("task 2 in ls --json");
    assert_eq!(task["group_id"], "g-b");

    // Exactly one new history row naming both groups.
    let rows = group_history_rows(root);
    assert_eq!(rows.len(), history_before + 1);
    let (operation, outcome, error_code, details) = rows.last().unwrap();
    assert_eq!(operation, "group.member.move");
    assert_eq!(outcome, "succeeded");
    assert_eq!(*error_code, None);
    let details: Value = serde_json::from_str(details.as_deref().unwrap()).unwrap();
    assert_eq!(details["group_id"], "g-a");
    assert_eq!(details["target_group_id"], "g-b");
    assert_eq!(details["task_id"], 2);
    assert_eq!(details["previous_position"], 1);
    assert_eq!(details["position"], 2);
    assert_eq!(details["reason"], "focus");
}

#[test]
fn group_member_transfer_with_position_inserts_at_position() {
    let dir = sqlite_project_dir();
    let root = dir.path();
    transfer_fixture(root);

    let moved = run_json(
        root,
        &[
            "group",
            "member",
            "mv",
            "g-a",
            "2",
            "--to-group",
            "g-b",
            "--position",
            "0",
            "--reason",
            "first",
            "--json",
        ],
    );
    assert_eq!(moved.0, 0, "{}", moved.2);
    assert_eq!(member_ids(&moved.1["data"]), vec![2, 4, 5]);
    assert_dense_positions(&moved.1["data"]);
    let shown_a = run_json(root, &["group", "show", "g-a", "--json"]);
    assert_eq!(member_ids(&shown_a.1["data"]), vec![1, 3]);
    assert_dense_positions(&shown_a.1["data"]);
}

#[test]
fn group_member_transfer_to_current_group_is_a_plain_move() {
    let dir = sqlite_project_dir();
    let root = dir.path();
    transfer_fixture(root);

    let moved = run_json(
        root,
        &[
            "group",
            "member",
            "mv",
            "g-a",
            "1",
            "--to-group",
            "g-a",
            "--position",
            "2",
            "--reason",
            "to the end",
            "--json",
        ],
    );
    assert_eq!(moved.0, 0, "{}", moved.2);
    assert_eq!(moved.1["data"]["id"], "g-a");
    assert_eq!(member_ids(&moved.1["data"]), vec![2, 3, 1]);
    assert!(
        moved.1["data"].get("source_group").is_none(),
        "a plain move keeps the existing output shape: {}",
        moved.1
    );
    let shown_b = run_json(root, &["group", "show", "g-b", "--json"]);
    assert_eq!(member_ids(&shown_b.1["data"]), vec![4, 5]);
}

#[test]
fn group_member_transfer_rejections_leave_both_groups_unchanged() {
    let dir = sqlite_project_dir();
    let root = dir.path();
    transfer_fixture(root);

    let unknown = run_json(
        root,
        &[
            "group",
            "member",
            "mv",
            "g-a",
            "2",
            "--to-group",
            "g-z",
            "--reason",
            "r",
            "--json",
        ],
    );
    assert_eq!(unknown.0, 3);
    assert_eq!(unknown.1["error"]["code"], "group_not_found");
    let hint = unknown.1["error"]["hint"].as_str().expect("error.hint");
    assert!(hint.contains("todoing group ls"), "hint: {hint}");

    assert!(run(root, &["archive", "3", "--json"]).status.success());
    let archived = run_json(
        root,
        &[
            "group",
            "member",
            "mv",
            "g-a",
            "3",
            "--to-group",
            "g-b",
            "--reason",
            "r",
            "--json",
        ],
    );
    assert_eq!(archived.0, 4);
    assert_eq!(archived.1["error"]["code"], "task_archived");

    let no_reason = run_json(
        root,
        &[
            "group",
            "member",
            "mv",
            "g-a",
            "2",
            "--to-group",
            "g-b",
            "--json",
        ],
    );
    assert_eq!(no_reason.0, 2);
    assert_eq!(no_reason.1["error"]["code"], "group_reason_required");

    let stranger = run_json(
        root,
        &[
            "group",
            "member",
            "mv",
            "g-a",
            "4",
            "--to-group",
            "g-b",
            "--reason",
            "r",
            "--json",
        ],
    );
    assert_eq!(stranger.0, 3);
    assert_eq!(stranger.1["error"]["code"], "group_member_not_found");

    let far = run_json(
        root,
        &[
            "group",
            "member",
            "mv",
            "g-a",
            "2",
            "--to-group",
            "g-b",
            "--position",
            "9",
            "--reason",
            "r",
            "--json",
        ],
    );
    assert_eq!(far.0, 2);
    assert_eq!(far.1["error"]["code"], "invalid_request");

    // Every rejection above left both groups exactly as the fixture had them
    // (task 3 is archived but still a member of g-a).
    let shown_a = run_json(root, &["group", "show", "g-a", "--json"]);
    assert_eq!(member_ids(&shown_a.1["data"]), vec![1, 2, 3]);
    assert_dense_positions(&shown_a.1["data"]);
    let shown_b = run_json(root, &["group", "show", "g-b", "--json"]);
    assert_eq!(member_ids(&shown_b.1["data"]), vec![4, 5]);
    assert_dense_positions(&shown_b.1["data"]);
}

#[test]
fn group_member_transfer_moves_a_locked_task() {
    let dir = sqlite_project_dir();
    let root = dir.path();
    transfer_fixture(root);

    let acquired = run_json(root, &["lock", "acquire", "2", "--json"]);
    assert_eq!(acquired.0, 0, "{}", acquired.2);
    assert!(acquired.1["data"]["lock_token"].as_str().is_some());

    let moved = run_json(
        root,
        &[
            "group",
            "member",
            "mv",
            "g-a",
            "2",
            "--to-group",
            "g-b",
            "--reason",
            "focus",
            "--json",
        ],
    );
    assert_eq!(moved.0, 0, "{}", moved.2);
    assert_eq!(member_ids(&moved.1["data"]), vec![4, 5, 2]);

    // The lock is untouched: a second acquire without the owner credential
    // is still refused with task_locked.
    let again = run_without_lock_token(root, &["lock", "acquire", "2", "--json"]);
    let response: Value = serde_json::from_slice(&again.stdout).unwrap();
    assert_eq!(response["error"]["code"], "task_locked");
}

#[test]
fn group_member_mv_help_describes_to_group_transfer() {
    let dir = tempdir().unwrap();
    let output = run(dir.path(), &["group", "member", "mv", "--help"]);
    assert!(output.status.success());
    let help = String::from_utf8_lossy(&output.stdout);
    assert!(help.contains("--to-group"), "{help}");
    assert!(
        help.lines().any(|line| {
            line.trim_start().starts_with("todoing group") && line.contains("--to-group")
        }),
        "missing a transfer example in the help: {help}"
    );
}

#[test]
fn group_member_mv_still_requires_position_without_to_group() {
    let dir = sqlite_project_dir();
    transfer_fixture(dir.path());
    let output = run(
        dir.path(),
        &["group", "member", "mv", "g-a", "2", "--reason", "r"],
    );
    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("--position"), "{stderr}");
}

#[test]
fn group_api_member_move_target_group_id_transfers() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let initialized = run(root, &["init", "--json"]);
    assert!(initialized.status.success());
    let project_id = {
        let response: Value = serde_json::from_slice(&initialized.stdout).unwrap();
        response["data"]["project_id"].as_str().unwrap().to_string()
    };
    for title in ["alpha", "beta", "gamma"] {
        assert!(run(root, &["add", title, "--json"]).status.success());
    }
    let call = |operation: &str, args: Value| {
        run_with_input_and_env(
            root,
            &["--json", "api"],
            &api_request(&project_id, operation, args).to_string(),
            &[],
        )
    };
    for group in ["g-a", "g-b"] {
        assert!(
            call(
                "group.create",
                serde_json::json!({"group_id": group, "title": group, "goal": "g", "done_when": "d"})
            )
            .status
            .success()
        );
    }
    assert!(
        call(
            "group.member.add",
            serde_json::json!({"group_id": "g-a", "task_id": 1, "position": 0, "reason": "join"})
        )
        .status
        .success()
    );
    assert!(
        call(
            "group.member.add",
            serde_json::json!({"group_id": "g-a", "task_id": 2, "position": 1, "reason": "join"})
        )
        .status
        .success()
    );
    assert!(
        call(
            "group.member.add",
            serde_json::json!({"group_id": "g-b", "task_id": 3, "position": 0, "reason": "join"})
        )
        .status
        .success()
    );

    // A transfer without --position lands the task at the last position.
    let transferred = call(
        "group.member.move",
        serde_json::json!({"group_id": "g-a", "task_id": 2, "target_group_id": "g-b", "reason": "focus"}),
    );
    let response = assert_api_ok(&transferred, "group.member.move with target_group_id");
    assert_eq!(response["data"]["group"]["id"], "g-b");
    assert_eq!(member_ids(&response["data"]["group"]), vec![3, 2]);
    assert_dense_positions(&response["data"]["group"]);
    assert_eq!(response["data"]["source_group"]["id"], "g-a");
    assert_eq!(member_ids(&response["data"]["source_group"]), vec![1]);
    assert_dense_positions(&response["data"]["source_group"]);

    // Without target_group_id the operation is unchanged: plain position move.
    let plain = call(
        "group.member.move",
        serde_json::json!({"group_id": "g-b", "task_id": 2, "position": 0, "reason": "front"}),
    );
    let response = assert_api_ok(&plain, "group.member.move without target_group_id");
    assert_eq!(response["data"]["group"]["id"], "g-b");
    assert_eq!(member_ids(&response["data"]["group"]), vec![2, 3]);
    assert!(response["data"].get("source_group").is_none());

    // A target equal to the current group is a plain move as well.
    let same = call(
        "group.member.move",
        serde_json::json!({"group_id": "g-b", "task_id": 2, "position": 1, "target_group_id": "g-b", "reason": "back"}),
    );
    let response = assert_api_ok(&same, "group.member.move to the current group");
    assert_eq!(member_ids(&response["data"]["group"]), vec![3, 2]);
    assert!(response["data"].get("source_group").is_none());

    // Position stays required for a plain move.
    let missing = call(
        "group.member.move",
        serde_json::json!({"group_id": "g-b", "task_id": 2, "reason": "r"}),
    );
    let response: Value = serde_json::from_slice(&missing.stdout).unwrap();
    assert_eq!(response["ok"], false);
    assert_eq!(response["error"]["code"], "invalid_request");
}

#[test]
fn group_update_alias_updates_like_set() {
    let dir = sqlite_project_dir();
    let root = dir.path();
    assert!(
        run(
            root,
            &[
                "group",
                "add",
                "--id",
                "g-1",
                "Migrations",
                "--goal",
                "Move schema to v4",
                "--done-when",
                "All migrations applied",
                "--json"
            ]
        )
        .status
        .success()
    );

    let updated = run_json(
        root,
        &[
            "group",
            "update",
            "g-1",
            "--title",
            "Renamed",
            "--goal",
            "Move schema to v5",
            "--reason",
            "scope grew",
            "--json",
        ],
    );
    assert_eq!(updated.0, 0, "{}", updated.2);
    assert_eq!(updated.1["data"]["title"], "Renamed");
    assert_eq!(updated.1["data"]["goal"], "Move schema to v5");

    // The short name keeps working on the same group.
    let set = run_json(
        root,
        &[
            "group",
            "set",
            "g-1",
            "--goal",
            "Move schema to v6",
            "--reason",
            "scope grew again",
            "--json",
        ],
    );
    assert_eq!(set.0, 0, "{}", set.2);
    assert_eq!(set.1["data"]["goal"], "Move schema to v6");
    assert_eq!(set.1["data"]["title"], "Renamed");

    let plain = run(root, &["group", "update", "g-1", "--reason", "plain run"]);
    assert!(
        plain.status.success(),
        "plain update alias failed: {}",
        String::from_utf8_lossy(&plain.stderr)
    );
}

#[test]
fn group_help_lists_long_aliases_next_to_short_names() {
    let dir = tempdir().unwrap();
    let group_help =
        String::from_utf8_lossy(&run(dir.path(), &["group", "--help"]).stdout).into_owned();
    let set_line = group_help
        .lines()
        .find(|line| line.trim_start().starts_with("set "))
        .expect("set listed in group help");
    assert!(
        set_line.contains("update"),
        "missing update alias in: {set_line}"
    );

    let member_help =
        String::from_utf8_lossy(&run(dir.path(), &["group", "member", "--help"]).stdout)
            .into_owned();
    let mv_line = member_help
        .lines()
        .find(|line| line.trim_start().starts_with("mv "))
        .expect("mv listed in member help");
    assert!(mv_line.contains("move"), "missing move alias in: {mv_line}");
}

// H. `todoing group --help` states that changing order and membership needs no task lock.
#[test]
fn group_help_states_order_and_membership_changes_need_no_lock() {
    let dir = tempdir().unwrap();
    let output = run(dir.path(), &["group", "--help"]);
    assert!(output.status.success());
    let help = String::from_utf8_lossy(&output.stdout).into_owned();
    let normalized = help
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    assert!(
        normalized.contains("does not require a task lock"),
        "group help does not say order/membership changes need no lock: {help}"
    );
}

#[test]
fn group_link_cli_enforces_reason_and_required_limit() {
    let dir = sqlite_project_dir();
    let root = dir.path();
    assert!(
        run(
            root,
            &[
                "group",
                "add",
                "--id",
                "g-1",
                "Launch",
                "--goal",
                "g",
                "--done-when",
                "d",
                "--json"
            ]
        )
        .status
        .success()
    );

    let blank = run_json(
        root,
        &[
            "group",
            "link",
            "add",
            "g-1",
            "--kind",
            "document",
            "--path",
            "docs/a.md",
            "--answers",
            "approved",
            "--open-when",
            "schema frozen",
            "--reason",
            "",
            "--json",
        ],
    );
    assert_eq!(blank.0, 2);
    assert_eq!(blank.1["error"]["code"], "group_reason_required");

    let added = run_json(
        root,
        &[
            "group",
            "link",
            "add",
            "g-1",
            "--kind",
            "document",
            "--path",
            "docs/a.md",
            "--answers",
            "approved",
            "--open-when",
            "schema frozen",
            "--reason",
            "attach",
            "--json",
        ],
    );
    assert_eq!(added.0, 0, "{}", added.2);
    let links = added.1["data"]["links"].as_array().unwrap().clone();
    assert_eq!(links.len(), 1);
    assert_eq!(links[0]["kind"], "document");
    assert!(links[0]["id"].as_str().unwrap().starts_with("l-"));
    let link_id = links[0]["id"].as_str().unwrap().to_owned();

    let listed = run_json(root, &["group", "link", "ls", "g-1", "--json"]);
    assert_eq!(listed.0, 0, "{}", listed.2);
    assert_eq!(listed.1["data"].as_array().unwrap().len(), 1);
    let human = run(root, &["group", "link", "ls", "g-1"]);
    assert!(String::from_utf8_lossy(&human.stdout).contains("docs/a.md"));

    for index in 0..2 {
        let required = run_json(
            root,
            &[
                "group",
                "link",
                "add",
                "g-1",
                "--kind",
                "specification",
                "--path",
                &format!("docs/spec{index}.md"),
                "--answers",
                "open",
                "--open-when",
                "ready",
                "--required",
                "--reason",
                "required",
                "--json",
            ],
        );
        assert_eq!(required.0, 0, "{}", required.2);
    }
    let overflow = run_json(
        root,
        &[
            "group",
            "link",
            "add",
            "g-1",
            "--kind",
            "url",
            "--path",
            "https://example.invalid",
            "--answers",
            "open",
            "--open-when",
            "ready",
            "--required",
            "--reason",
            "required",
            "--json",
        ],
    );
    assert_eq!(overflow.0, 4);
    assert_eq!(overflow.1["error"]["code"], "group_required_link_limit");

    let removed = run_json(
        root,
        &[
            "group", "link", "rm", "g-1", &link_id, "--reason", "obsolete", "--json",
        ],
    );
    assert_eq!(removed.0, 0, "{}", removed.2);
    assert_eq!(removed.1["data"]["links"].as_array().unwrap().len(), 2);

    let missing = run_json(
        root,
        &[
            "group",
            "link",
            "rm",
            "g-1",
            "l-deadbeef",
            "--reason",
            "r",
            "--json",
        ],
    );
    assert_eq!(missing.0, 3);
    assert_eq!(missing.1["error"]["code"], "group_link_not_found");

    let missing_group = run_json(root, &["group", "link", "ls", "g-none", "--json"]);
    assert_eq!(missing_group.0, 3);
    assert_eq!(missing_group.1["error"]["code"], "group_not_found");
}

#[test]
fn group_link_cli_promotes_an_existing_link_by_id() {
    let dir = sqlite_project_dir();
    let root = dir.path();
    assert!(
        run(
            root,
            &[
                "group",
                "add",
                "--id",
                "g-1",
                "Launch",
                "--goal",
                "g",
                "--done-when",
                "d",
                "--json"
            ]
        )
        .status
        .success()
    );

    let created = run_json(
        root,
        &[
            "group",
            "link",
            "add",
            "g-1",
            "--link-id",
            "l-opt",
            "--kind",
            "document",
            "--path",
            "docs/a.md",
            "--answers",
            "approved",
            "--open-when",
            "ready",
            "--reason",
            "attach",
            "--json",
        ],
    );
    assert_eq!(created.0, 0, "{}", created.2);
    let links = created.1["data"]["links"].as_array().unwrap().clone();
    assert_eq!(links.len(), 1);
    assert_eq!(links[0]["id"], "l-opt");
    assert_eq!(links[0]["required"], false);

    let promoted = run_json(
        root,
        &[
            "group",
            "link",
            "add",
            "g-1",
            "--link-id",
            "l-opt",
            "--kind",
            "document",
            "--path",
            "docs/a.md",
            "--answers",
            "approved",
            "--open-when",
            "ready",
            "--required",
            "--position",
            "0",
            "--reason",
            "promote",
            "--json",
        ],
    );
    assert_eq!(promoted.0, 0, "{}", promoted.2);
    let links = promoted.1["data"]["links"].as_array().unwrap().clone();
    assert_eq!(
        links.len(),
        1,
        "promotion must update in place: {}",
        promoted.1
    );
    assert_eq!(links[0]["id"], "l-opt");
    assert_eq!(links[0]["required"], true);
}

// D (#41): every group error carries a usable hint; the reason-taking help
// marks --reason required and shows an example.

fn group_hint_project() -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = sqlite_project_dir();
    let root = dir.path().to_path_buf();
    assert!(run(&root, &["add", "alpha", "--json"]).status.success());
    assert!(
        run(
            &root,
            &[
                "group",
                "add",
                "--id",
                "g-1",
                "Launch",
                "--goal",
                "g",
                "--done-when",
                "d",
                "--json"
            ]
        )
        .status
        .success()
    );
    (dir, root)
}

fn assert_stderr_hint_after_error(output: &std::process::Output) {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let error_at = stderr.find("Error:").expect("Error line on stderr");
    let hint_at = stderr.find("Hint:").expect("Hint line on stderr");
    assert!(hint_at > error_at, "Hint follows Error: {stderr}");
}

#[test]
fn group_reason_required_hint_repeats_the_command_with_reason() {
    let (_dir, root) = group_hint_project();
    add_member(&root, "g-1", "1", "0");

    let no_reason = run_json(
        &root,
        &[
            "group",
            "member",
            "add",
            "g-1",
            "1",
            "--position",
            "0",
            "--json",
        ],
    );
    assert_eq!(no_reason.0, 2);
    assert_eq!(no_reason.1["error"]["code"], "group_reason_required");
    let hint = no_reason.1["error"]["hint"].as_str().expect("error.hint");
    assert_eq!(
        hint,
        "Retry with: todoing group member add g-1 1 --position 0 --reason \"<why>\""
    );

    let plain = run(
        &root,
        &["group", "member", "add", "g-1", "1", "--position", "0"],
    );
    assert_eq!(plain.status.code(), Some(2));
    assert_stderr_hint_after_error(&plain);

    let mv = run_json(
        &root,
        &[
            "group",
            "member",
            "mv",
            "g-1",
            "1",
            "--position",
            "0",
            "--json",
        ],
    );
    assert_eq!(mv.0, 2);
    let hint = mv.1["error"]["hint"].as_str().expect("error.hint");
    assert_eq!(
        hint,
        "Retry with: todoing group member mv g-1 1 --position 0 --reason \"<why>\""
    );

    let rm = run_json(&root, &["group", "member", "rm", "g-1", "1", "--json"]);
    assert_eq!(rm.0, 2);
    let hint = rm.1["error"]["hint"].as_str().expect("error.hint");
    assert_eq!(
        hint,
        "Retry with: todoing group member rm g-1 1 --reason \"<why>\""
    );

    let link = run_json(
        &root,
        &[
            "group",
            "link",
            "add",
            "g-1",
            "--kind",
            "document",
            "--path",
            "docs/a.md",
            "--answers",
            "approved",
            "--open-when",
            "ready",
            "--json",
        ],
    );
    assert_eq!(link.0, 2);
    let hint = link.1["error"]["hint"].as_str().expect("error.hint");
    assert_eq!(
        hint,
        "Retry with: todoing group link add g-1 --kind \"document\" --path \"docs/a.md\" \
         --answers \"approved\" --open-when \"ready\" --reason \"<why>\""
    );

    let added = run_json(
        &root,
        &[
            "group",
            "link",
            "add",
            "g-1",
            "--kind",
            "document",
            "--path",
            "docs/a.md",
            "--answers",
            "approved",
            "--open-when",
            "ready",
            "--reason",
            "attach",
            "--json",
        ],
    );
    assert_eq!(added.0, 0, "{}", added.2);
    let link_id = added.1["data"]["links"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();

    let link_rm = run_json(&root, &["group", "link", "rm", "g-1", &link_id, "--json"]);
    assert_eq!(link_rm.0, 2);
    let hint = link_rm.1["error"]["hint"].as_str().expect("error.hint");
    assert_eq!(
        hint,
        format!("Retry with: todoing group link rm g-1 {link_id} --reason \"<why>\"")
    );

    let set = run_json(
        &root,
        &["group", "set", "g-1", "--title", "Renamed", "--json"],
    );
    assert_eq!(set.0, 2);
    let hint = set.1["error"]["hint"].as_str().expect("error.hint");
    assert_eq!(
        hint,
        "Retry with: todoing group set g-1 --title \"Renamed\" --reason \"<why>\""
    );
}

#[test]
fn group_member_conflict_hint_names_move_and_remove() {
    let (_dir, root) = group_hint_project();
    add_member(&root, "g-1", "1", "0");
    assert!(
        run(
            &root,
            &[
                "group",
                "add",
                "--id",
                "g-2",
                "Other",
                "--goal",
                "g",
                "--done-when",
                "d",
                "--json"
            ]
        )
        .status
        .success()
    );

    let conflict = run_json(
        &root,
        &[
            "group",
            "member",
            "add",
            "g-2",
            "1",
            "--position",
            "0",
            "--reason",
            "steal",
            "--json",
        ],
    );
    assert_eq!(conflict.0, 2, "the exit code is the input-error code 2");
    assert_eq!(conflict.1["error"]["code"], "group_member_conflict");
    let hint = conflict.1["error"]["hint"].as_str().expect("error.hint");
    assert_eq!(
        hint,
        "Move it with: todoing group member mv g-1 1 --to-group g-2 --reason \"<why>\", \
         or remove it first with: todoing group member rm g-1 1 --reason \"<why>\"."
    );

    let plain = run(
        &root,
        &[
            "group",
            "member",
            "add",
            "g-2",
            "1",
            "--position",
            "0",
            "--reason",
            "steal",
        ],
    );
    assert_eq!(plain.status.code(), Some(2));
    assert_stderr_hint_after_error(&plain);
}

#[test]
fn group_member_conflict_exits_with_input_error_code() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let initialized = run(root, &["init", "--json"]);
    assert!(initialized.status.success());
    let project_id = {
        let response: Value = serde_json::from_slice(&initialized.stdout).unwrap();
        response["data"]["project_id"].as_str().unwrap().to_string()
    };
    assert!(run(root, &["add", "alpha", "--json"]).status.success());
    for group in ["g-1", "g-2"] {
        assert!(
            run(
                root,
                &[
                    "group",
                    "add",
                    "--id",
                    group,
                    "Group",
                    "--goal",
                    "g",
                    "--done-when",
                    "d",
                    "--json"
                ]
            )
            .status
            .success()
        );
    }
    assert!(
        run(
            root,
            &[
                "group",
                "member",
                "add",
                "g-1",
                "1",
                "--position",
                "0",
                "--reason",
                "join",
                "--json"
            ]
        )
        .status
        .success()
    );

    // CLI: a task that belongs to another group cannot join this one; this is
    // an input error and exits with code 2.
    let conflict = run_json(
        root,
        &[
            "group",
            "member",
            "add",
            "g-2",
            "1",
            "--position",
            "0",
            "--reason",
            "steal",
            "--json",
        ],
    );
    assert_eq!(conflict.0, 2);
    assert_eq!(conflict.1["error"]["code"], "group_member_conflict");

    // JSON API: the same failure through `todoing api` exits with code 2.
    let api = run_with_input_and_env(
        root,
        &["--json", "api"],
        &api_request(
            &project_id,
            "group.member.add",
            serde_json::json!({"group_id": "g-2", "task_id": 1, "position": 0, "reason": "steal"}),
        )
        .to_string(),
        &[],
    );
    assert_eq!(api.status.code(), Some(2));
    let response: Value = serde_json::from_slice(&api.stdout).unwrap();
    assert_eq!(response["error"]["code"], "group_member_conflict");
}

#[test]
fn group_not_found_hint_names_group_ls() {
    let (_dir, root) = group_hint_project();
    let missing = run_json(&root, &["group", "show", "g-none", "--json"]);
    assert_eq!(missing.0, 3);
    assert_eq!(missing.1["error"]["code"], "group_not_found");
    let hint = missing.1["error"]["hint"].as_str().expect("error.hint");
    assert_eq!(hint, "Run: todoing group ls to see the existing groups.");
    let plain = run(&root, &["group", "show", "g-none"]);
    assert_stderr_hint_after_error(&plain);
}

#[test]
fn group_member_not_found_hint_names_group_show() {
    let (_dir, root) = group_hint_project();
    let missing = run_json(
        &root,
        &[
            "group", "member", "rm", "g-1", "9", "--reason", "r", "--json",
        ],
    );
    assert_eq!(missing.0, 3);
    assert_eq!(missing.1["error"]["code"], "group_member_not_found");
    let hint = missing.1["error"]["hint"].as_str().expect("error.hint");
    assert_eq!(hint, "Run: todoing group show g-1 to see its members.");
    let plain = run(
        &root,
        &["group", "member", "rm", "g-1", "9", "--reason", "r"],
    );
    assert_stderr_hint_after_error(&plain);
}

#[test]
fn group_link_not_found_hint_names_link_ls() {
    let (_dir, root) = group_hint_project();
    let missing = run_json(
        &root,
        &[
            "group", "link", "rm", "g-1", "l-none", "--reason", "r", "--json",
        ],
    );
    assert_eq!(missing.0, 3);
    assert_eq!(missing.1["error"]["code"], "group_link_not_found");
    let hint = missing.1["error"]["hint"].as_str().expect("error.hint");
    assert_eq!(hint, "Run: todoing group link ls g-1 to see its links.");
    let plain = run(
        &root,
        &["group", "link", "rm", "g-1", "l-none", "--reason", "r"],
    );
    assert_stderr_hint_after_error(&plain);
}

#[test]
fn group_already_exists_hint_names_group_ls() {
    let (_dir, root) = group_hint_project();
    let duplicate = run_json(
        &root,
        &[
            "group",
            "add",
            "--id",
            "g-1",
            "Again",
            "--goal",
            "g",
            "--done-when",
            "d",
            "--json",
        ],
    );
    assert_eq!(duplicate.0, 4);
    assert_eq!(duplicate.1["error"]["code"], "group_already_exists");
    let hint = duplicate.1["error"]["hint"].as_str().expect("error.hint");
    assert_eq!(hint, "Run: todoing group ls to see the existing groups.");
    let plain = run(
        &root,
        &[
            "group",
            "add",
            "--id",
            "g-1",
            "Again",
            "--goal",
            "g",
            "--done-when",
            "d",
        ],
    );
    assert_stderr_hint_after_error(&plain);
}

#[test]
fn group_required_link_limit_hint_names_link_ls() {
    let (_dir, root) = group_hint_project();
    for index in 0..2 {
        let required = run_json(
            &root,
            &[
                "group",
                "link",
                "add",
                "g-1",
                "--kind",
                "specification",
                "--path",
                &format!("docs/spec{index}.md"),
                "--answers",
                "open",
                "--open-when",
                "ready",
                "--required",
                "--reason",
                "required",
                "--json",
            ],
        );
        assert_eq!(required.0, 0, "{}", required.2);
    }
    let overflow = run_json(
        &root,
        &[
            "group",
            "link",
            "add",
            "g-1",
            "--kind",
            "url",
            "--path",
            "https://example.invalid",
            "--answers",
            "open",
            "--open-when",
            "ready",
            "--required",
            "--reason",
            "required",
            "--json",
        ],
    );
    assert_eq!(overflow.0, 4);
    assert_eq!(overflow.1["error"]["code"], "group_required_link_limit");
    let hint = overflow.1["error"]["hint"].as_str().expect("error.hint");
    assert_eq!(
        hint,
        "A group carries at most two --required links. \
         Run: todoing group link ls g-1 to see its required links."
    );
    let plain = run(
        &root,
        &[
            "group",
            "link",
            "add",
            "g-1",
            "--kind",
            "url",
            "--path",
            "https://example.invalid",
            "--answers",
            "open",
            "--open-when",
            "ready",
            "--required",
            "--reason",
            "required",
        ],
    );
    assert_stderr_hint_after_error(&plain);
}

#[test]
fn group_api_errors_carry_hint() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let initialized = run(root, &["init", "--json"]);
    assert!(initialized.status.success());
    let project_id = {
        let response: Value = serde_json::from_slice(&initialized.stdout).unwrap();
        response["data"]["project_id"].as_str().unwrap().to_string()
    };
    assert!(run(root, &["add", "alpha", "--json"]).status.success());
    assert!(run(root, &["add", "beta", "--json"]).status.success());

    let call = |operation: &str, args: Value| {
        run_with_input_and_env(
            root,
            &["--json", "api"],
            &api_request(&project_id, operation, args).to_string(),
            &[],
        )
    };
    for group in ["g-1", "g-2"] {
        assert!(
            call(
                "group.create",
                serde_json::json!({"group_id": group, "title": group, "goal": "g", "done_when": "d"})
            )
            .status
            .success()
        );
    }

    let no_reason = call(
        "group.member.add",
        serde_json::json!({"group_id": "g-1", "task_id": 1, "position": 0}),
    );
    let response: Value = serde_json::from_slice(&no_reason.stdout).unwrap();
    assert_eq!(response["ok"], false);
    assert_eq!(response["error"]["code"], "group_reason_required");
    let hint = response["error"]["hint"].as_str().expect("error.hint");
    assert_eq!(
        hint,
        "Pass a non-empty \"reason\" field with the group.member.add request."
    );

    assert!(
        call(
            "group.member.add",
            serde_json::json!({"group_id": "g-1", "task_id": 1, "position": 0, "reason": "join"})
        )
        .status
        .success()
    );
    let conflict = call(
        "group.member.add",
        serde_json::json!({"group_id": "g-2", "task_id": 1, "position": 0, "reason": "steal"}),
    );
    let response: Value = serde_json::from_slice(&conflict.stdout).unwrap();
    assert_eq!(response["ok"], false);
    assert_eq!(response["error"]["code"], "group_member_conflict");
    let hint = response["error"]["hint"].as_str().expect("error.hint");
    assert_eq!(
        hint,
        "Call group.member.remove with group_id 'g-1' and task_id 1 to remove the task \
         from its current group, or move it to group 'g-2' with group.member.move."
    );
}

#[test]
fn group_reason_help_marks_required_and_shows_example() {
    let dir = tempdir().unwrap();
    let cases: [&[&str]; 6] = [
        &["group", "member", "add"],
        &["group", "member", "mv"],
        &["group", "member", "rm"],
        &["group", "link", "add"],
        &["group", "link", "rm"],
        &["group", "set"],
    ];
    for args in cases {
        let mut help_args = args.to_vec();
        help_args.push("--help");
        let output = run(dir.path(), &help_args);
        assert!(output.status.success(), "{args:?} --help failed");
        let help = String::from_utf8_lossy(&output.stdout);
        assert!(
            help.contains("(required"),
            "--reason must be marked required in {args:?} help: {help}"
        );
        assert!(
            help.contains("Examples:"),
            "missing Examples section in {args:?} help: {help}"
        );
        assert!(
            help.lines().any(|line| {
                line.trim_start().starts_with("todoing group") && line.contains("--reason")
            }),
            "missing example with --reason in {args:?} help: {help}"
        );
    }
}

#[test]
fn group_commands_refuse_legacy_backend_without_creating_files() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let tasks = root.join(".todoing").join("tasks");
    fs::create_dir_all(&tasks).unwrap();
    fs::write(tasks.join("1.md"), "legacy task").unwrap();

    for args in [
        vec!["group", "ls"],
        vec![
            "group",
            "add",
            "--id",
            "g-1",
            "T",
            "--goal",
            "g",
            "--done-when",
            "d",
        ],
    ] {
        let output = run(root, &args);
        assert!(!output.status.success(), "{args:?} must fail");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("SQLite"),
            "{args:?} must name the SQLite backend: {stderr}"
        );
        assert!(
            !root.join(".todoing").join("todoing.db").exists(),
            "{args:?} must not create a database"
        );
    }
    assert!(tasks.join("1.md").exists());
}

#[test]
fn ls_json_reports_groups_beside_data_and_filters_select_them() {
    let dir = sqlite_project_dir();
    let root = dir.path();
    assert!(run(root, &["add", "alpha", "--json"]).status.success());
    assert!(run(root, &["add", "beta", "--json"]).status.success());

    let plain = run_json(root, &["ls", "--json"]);
    assert_eq!(plain.0, 0, "{}", plain.2);
    assert_eq!(plain.1["api_version"], 1);
    assert_eq!(plain.1["ok"], true);
    assert!(
        plain.1.get("groups").is_none(),
        "no groups must mean no groups property: {}",
        plain.1
    );
    assert_eq!(plain.1["data"].as_array().unwrap().len(), 2);
    assert!(plain.1["data"][0].get("group_id").is_some());

    assert!(
        run(
            root,
            &[
                "group",
                "add",
                "--id",
                "g-1",
                "Crew",
                "--goal",
                "ship",
                "--done-when",
                "done",
                "--json"
            ]
        )
        .status
        .success()
    );
    // A goal is visible before its first member joins: the unfiltered
    // listing reports every group (Q5).
    let empty = run_json(root, &["ls", "--json"]);
    assert_eq!(empty.0, 0, "{}", empty.2);
    let empty_groups = empty.1["groups"].as_array().unwrap().clone();
    assert_eq!(empty_groups.len(), 1, "{}", empty.1);
    assert_eq!(empty_groups[0]["id"], "g-1");
    assert!(empty_groups[0]["members"].as_array().unwrap().is_empty());
    assert_eq!(empty_groups[0]["state"]["status"], "empty");

    for (task_id, reason) in [("1", "first"), ("2", "second")] {
        assert!(
            run(
                root,
                &[
                    "group",
                    "member",
                    "add",
                    "g-1",
                    task_id,
                    "--position",
                    "0",
                    "--reason",
                    reason,
                    "--json"
                ]
            )
            .status
            .success()
        );
    }
    assert!(
        run(
            root,
            &[
                "group",
                "link",
                "add",
                "g-1",
                "--kind",
                "document",
                "--path",
                "docs/a.md",
                "--answers",
                "approved",
                "--open-when",
                "ready",
                "--reason",
                "attach",
                "--json"
            ]
        )
        .status
        .success()
    );

    let with_groups = run_json(root, &["ls", "--json"]);
    assert_eq!(with_groups.0, 0, "{}", with_groups.2);
    assert_eq!(with_groups.1["data"].as_array().unwrap().len(), 2);
    let groups = with_groups.1["groups"].as_array().unwrap().clone();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0]["id"], "g-1");
    assert_eq!(groups[0]["goal"], "ship");
    assert_eq!(groups[0]["done_when"], "done");
    let members = groups[0]["members"].as_array().unwrap().clone();
    assert_eq!(members.len(), 2);
    assert!(members.iter().all(|member| member["reason"].is_string()));
    assert_eq!(groups[0]["links"][0]["path"], "docs/a.md");

    let filtered = run_json(root, &["ls", "-q", "beta", "--json"]);
    assert_eq!(filtered.0, 0, "{}", filtered.2);
    assert_eq!(filtered.1["data"].as_array().unwrap().len(), 1);
    let groups = filtered.1["groups"].as_array().unwrap().clone();
    assert_eq!(
        groups.len(),
        1,
        "a matching member selects the whole group: {}",
        filtered.1
    );
    assert_eq!(
        groups[0]["members"].as_array().unwrap().len(),
        2,
        "selection must never trim the member list"
    );

    let unmatched = run_json(root, &["ls", "-q", "gamma", "--json"]);
    assert_eq!(unmatched.0, 0, "{}", unmatched.2);
    assert_eq!(unmatched.1["data"].as_array().unwrap().len(), 0);
    assert!(unmatched.1.get("groups").is_none());

    let limited = run_json(root, &["ls", "--limit", "1", "--json"]);
    assert_eq!(limited.1["data"].as_array().unwrap().len(), 1);
    assert_eq!(limited.1["groups"].as_array().unwrap().len(), 1);

    let human = run(root, &["ls"]);
    assert!(human.status.success());
    let human_output = String::from_utf8_lossy(&human.stdout);
    let lines: Vec<_> = human_output.lines().collect();
    assert_eq!(lines.len(), 2, "human ls stays task-only: {}", lines.len());
}

// Item A of agent-ergonomics: the text see card shows group and dependencies,
// ls marks grouped tasks, and the --json keys stay as they are.
#[test]
fn see_and_ls_text_show_group_and_dependencies() {
    let dir = sqlite_project_dir();
    let root = dir.path();
    assert!(run(root, &["add", "alpha", "--json"]).status.success());
    assert!(run(root, &["add", "beta", "--json"]).status.success());
    assert!(
        run(root, &["depends", "add", "1", "2", "--json"])
            .status
            .success(),
        "depends add failed"
    );
    assert!(
        run(
            root,
            &[
                "group",
                "add",
                "--id",
                "g-1",
                "Crew",
                "--goal",
                "ship",
                "--done-when",
                "done",
                "--json"
            ]
        )
        .status
        .success()
    );
    assert!(
        run(
            root,
            &[
                "group",
                "member",
                "add",
                "g-1",
                "1",
                "--position",
                "0",
                "--reason",
                "first",
                "--json"
            ]
        )
        .status
        .success()
    );

    // Grouped task with a dependency: the card carries both lines.
    let shown = run(root, &["see", "1"]);
    assert!(shown.status.success());
    let card = String::from_utf8_lossy(&shown.stdout);
    assert!(card.contains("group: g-1"), "group line missing: {card}");
    assert!(
        card.contains("depends:\n- 2"),
        "depends line missing: {card}"
    );

    // Ungrouped task without dependencies: neither line is printed.
    let plain = run(root, &["see", "2"]);
    assert!(plain.status.success());
    let plain_card = String::from_utf8_lossy(&plain.stdout);
    assert!(
        !plain_card.contains("group:"),
        "unexpected group: {plain_card}"
    );
    assert!(
        !plain_card.contains("depends:"),
        "unexpected depends: {plain_card}"
    );

    // ls text: grouped task shows its group id, ungrouped task stays as before.
    let listed = run(root, &["ls"]);
    assert!(listed.status.success());
    let listing = String::from_utf8_lossy(&listed.stdout);
    let alpha = listing
        .lines()
        .find(|line| line.contains("(#1)"))
        .expect("alpha listed");
    let beta = listing
        .lines()
        .find(|line| line.contains("(#2)"))
        .expect("beta listed");
    assert!(alpha.contains("[group:g-1]"), "alpha line: {alpha}");
    assert!(!beta.contains("group"), "beta line: {beta}");
    assert!(!beta.contains("[group"), "beta line: {beta}");

    // --json keeps its keys: group_id on tasks, dependencies on see.
    let shown_json = run_json(root, &["see", "1", "--json"]);
    assert_eq!(shown_json.1["data"]["group_id"], "g-1");
    assert_eq!(
        shown_json.1["data"]["dependencies"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let listed_json = run_json(root, &["ls", "--json"]);
    let data = listed_json.1["data"].as_array().unwrap().clone();
    let alpha_json = data
        .iter()
        .find(|task| task["id"] == 1)
        .expect("alpha in ls --json");
    assert_eq!(alpha_json["group_id"], "g-1");
    assert_eq!(listed_json.1["groups"].as_array().unwrap().len(), 1);
}

// Item C of agent-ergonomics: `depends list` reports the state of every
// dependency. Fixture: #1 depends on #2 (completed), #3 (open), and #4
// (cancelled); the repository lists dependencies in ascending id order.
fn depends_state_fixture(root: &Path) {
    for title in [
        "dependent",
        "finished prerequisite",
        "open prerequisite",
        "dropped prerequisite",
    ] {
        assert!(
            run(root, &["add", title, "--json"]).status.success(),
            "add {title} failed"
        );
    }
    assert!(
        run(root, &["complete", "2", "--json"]).status.success(),
        "complete failed"
    );
    assert!(
        run(root, &["cancel", "4", "--reason", "dropped", "--json"])
            .status
            .success(),
        "cancel failed"
    );
    for dependency in ["2", "3", "4"] {
        assert!(
            run(root, &["depends", "add", "1", dependency, "--json"])
                .status
                .success(),
            "depends add 1 {dependency} failed"
        );
    }
}

#[test]
fn depends_list_json_keeps_data_and_adds_satisfied_details() {
    let dir = tempdir().unwrap();
    init_wave2_project(dir.path());
    let root = dir.path();
    depends_state_fixture(root);

    let (code, json, stderr) = run_json(root, &["depends", "list", "1", "--json"]);
    assert_eq!(code, 0, "{stderr}");
    // `data` keeps its historical shape: the bare dependency task ids.
    assert_eq!(json["data"], serde_json::json!([2, 3, 4]));
    let details = json["details"]
        .as_array()
        .unwrap_or_else(|| panic!("details key missing: {json}"));
    assert_eq!(details.len(), 3);
    // One object per dependency, in the order of `data`.
    assert_eq!(details[0]["task_id"], 2);
    assert_eq!(details[0]["status_id"], "done");
    assert_eq!(details[0]["outcome"], "completed");
    assert_eq!(details[0]["satisfied"], true);
    assert_eq!(details[1]["task_id"], 3);
    assert_eq!(details[1]["status_id"], "todo");
    assert_eq!(details[1]["outcome"], Value::Null);
    assert_eq!(details[1]["satisfied"], false);
    assert_eq!(details[2]["task_id"], 4);
    assert_eq!(details[2]["status_id"], "cancelled");
    assert_eq!(details[2]["outcome"], "cancelled");
    assert_eq!(details[2]["satisfied"], false);
    // Fields the repository already reports stay.
    assert_eq!(details[0]["archived"], false);
    assert_eq!(details[0]["locked"], false);
}

#[test]
fn depends_list_text_shows_status_outcome_and_done_mark() {
    let dir = tempdir().unwrap();
    init_wave2_project(dir.path());
    let root = dir.path();
    depends_state_fixture(root);

    let listed = run(root, &["depends", "list", "1"]);
    assert!(listed.status.success());
    let text = String::from_utf8_lossy(&listed.stdout);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 3, "one line per dependency: {text}");
    // The done mark (✓, the same one `ls` prints) rides only on the
    // satisfied dependency; the others keep their open/cancelled marks.
    assert_eq!(lines[0], "✓ (#2) status:done outcome:completed");
    assert_eq!(lines[1], "· (#3) status:todo outcome:none");
    assert_eq!(lines[2], "× (#4) status:cancelled outcome:cancelled");
    assert_eq!(text.matches('✓').count(), 1, "done mark count: {text}");
}

#[test]
fn depends_list_without_dependencies_keeps_current_output() {
    let dir = tempdir().unwrap();
    init_wave2_project(dir.path());
    let root = dir.path();
    assert!(run(root, &["add", "lonely", "--json"]).status.success());

    let listed = run(root, &["depends", "list", "1"]);
    assert!(listed.status.success());
    assert_eq!(
        String::from_utf8_lossy(&listed.stdout),
        "Task #1 dependencies: \n"
    );
    let (_, json, _) = run_json(root, &["depends", "list", "1", "--json"]);
    assert_eq!(json["data"], serde_json::json!([]));
    assert_eq!(json["details"], serde_json::json!([]));
}

#[test]
fn api_task_dependency_list_reports_satisfied_per_state() {
    let dir = tempdir().unwrap();
    init_wave2_project(dir.path());
    let root = dir.path();
    depends_state_fixture(root);

    let output = run_with_input_and_env(
        root,
        &["--json", "api"],
        &api_request(
            "wave2-project",
            "task.dependency.list",
            serde_json::json!({"task_id": 1}),
        )
        .to_string(),
        &[],
    );
    let response = assert_api_ok(&output, "task.dependency.list");
    assert_eq!(
        response["data"]["dependencies"],
        serde_json::json!([2, 3, 4])
    );
    let states = response["data"]["states"]
        .as_array()
        .unwrap_or_else(|| panic!("states missing: {response}"));
    assert_eq!(states.len(), 3);
    let satisfied: Vec<bool> = states
        .iter()
        .map(|state| state["satisfied"].as_bool().unwrap())
        .collect();
    assert_eq!(satisfied, vec![true, false, false]);
    // Existing keys stay.
    assert_eq!(states[0]["locked"], false);
    assert_eq!(states[0]["archived"], false);
}

const WAVE2_CONFIG: &str = r#"format_version = 1

[[statuses]]
id = "todo"
label = "To Do"

[[statuses]]
id = "in_progress"
label = "In Progress"

[[statuses]]
id = "done"
label = "Done"
outcome = "completed"

[[statuses]]
id = "cancelled"
label = "Cancelled"
outcome = "cancelled"
"#;

fn init_wave2_project(dir: &Path) {
    let config_dir = dir.join(".todoing");
    fs::create_dir_all(&config_dir).unwrap();
    fs::write(config_dir.join("config.toml"), WAVE2_CONFIG).unwrap();
    let initialized = run(dir, &["init", "--project-id", "wave2-project"]);
    assert!(
        initialized.status.success(),
        "{}",
        String::from_utf8_lossy(&initialized.stderr)
    );
}

// 1.4.1 Synonym help texts name the base operation and the resolution.
#[test]
fn status_synonym_help_texts_name_resolution() {
    let dir = tempdir().unwrap();
    init_wave2_project(dir.path());

    let status_help = run(dir.path(), &["status", "--help"]);
    assert!(status_help.status.success());
    let status_help = String::from_utf8_lossy(&status_help.stdout);
    assert!(
        status_help.contains("complete")
            && status_help.contains("cancel")
            && status_help.contains("reopen"),
        "status help names the synonyms: {status_help}"
    );
    assert!(
        status_help.contains("--reason"),
        "status help shows the reason flag"
    );
    let status_help_lower = status_help.to_lowercase();
    assert!(
        status_help_lower.contains("synonym"),
        "status help calls the other commands synonyms: {status_help}"
    );
    assert!(
        status_help_lower.contains("without an outcome"),
        "status help names the reopen resolution: {status_help}"
    );

    for (command, resolution) in [
        ("complete", "completed"),
        ("cancel", "cancelled"),
        ("reopen", "outcome"),
    ] {
        let help = run(dir.path(), &[command, "--help"]);
        assert!(help.status.success(), "{command} --help must work");
        let help = String::from_utf8_lossy(&help.stdout).to_lowercase();
        assert!(
            help.contains("synonym"),
            "{command} help calls itself a synonym: {help}"
        );
        assert!(
            help.contains("todoing status <id> <status_id>"),
            "{command} help names the base command: {help}"
        );
        assert!(
            help.contains(resolution),
            "{command} help names its resolution ({resolution}): {help}"
        );
    }

    let reopen_help = run(dir.path(), &["reopen", "--help"]);
    let reopen_help = String::from_utf8_lossy(&reopen_help.stdout);
    assert!(
        reopen_help.contains("--reason"),
        "reopen documents --reason"
    );
    assert!(
        reopen_help.contains("--status"),
        "reopen documents --status"
    );
}

// 1.4.2 config --json exposes the design.md D6 status_hint shape.
#[test]
fn config_json_exposes_status_hint() {
    let dir = tempdir().unwrap();
    init_wave2_project(dir.path());

    let output = run(dir.path(), &["config", "--json"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    let hint = &response["data"]["status_hint"];
    let statuses = hint["statuses"].as_array().expect("statuses array");
    assert_eq!(statuses.len(), 4);
    assert_eq!(statuses[0]["id"], "todo");
    assert!(statuses[0]["outcome"].is_null());
    assert_eq!(statuses[0]["enabled"], true);
    assert_eq!(statuses[1]["id"], "in_progress");
    assert_eq!(statuses[2]["id"], "done");
    assert_eq!(statuses[2]["outcome"], "completed");
    assert_eq!(statuses[3]["id"], "cancelled");
    assert_eq!(statuses[3]["outcome"], "cancelled");
    for status in statuses {
        assert!(
            status.get("label").is_some(),
            "each status carries its label"
        );
    }
    assert_eq!(hint["synonyms"]["complete"], "done");
    assert_eq!(hint["synonyms"]["cancel"], "cancelled");
    assert_eq!(hint["synonyms"]["reopen"], "todo");
    let next = hint["next"].as_str().expect("next line");
    assert!(
        next.contains("todoing complete"),
        "next names complete: {next}"
    );
    assert!(next.contains("todoing cancel"), "next names cancel: {next}");
    assert!(next.contains("todoing reopen"), "next names reopen: {next}");
}

// 1.4.3 Human config prints the TOML, then the status-hint lines.
#[test]
fn config_human_output_prints_status_hint_after_toml() {
    let dir = tempdir().unwrap();
    init_wave2_project(dir.path());

    let output = run(dir.path(), &["config"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("[[statuses]]"), "TOML comes first: {text}");
    let toml_end = text.rfind("outcome = \"cancelled\"").expect("TOML tail");
    let hint_block = &text[toml_end..];
    let board = hint_block.find("todo (").expect("board order line");
    let progress = hint_block.find("in_progress (").expect("board order line");
    let done = hint_block.find("done (").expect("board order line");
    let cancelled = hint_block.find("cancelled (").expect("board order line");
    assert!(
        board < progress && progress < done && done < cancelled,
        "board order follows declaration: {text}"
    );
    assert!(
        hint_block.contains("complete -> done"),
        "complete resolution printed: {text}"
    );
    assert!(
        hint_block.contains("cancel -> cancelled"),
        "cancel resolution printed: {text}"
    );
    assert!(
        hint_block.contains("reopen -> todo"),
        "reopen resolution printed: {text}"
    );
    let hint_start = text.find("complete ->").expect("hint block");
    assert!(toml_end < hint_start, "hint block follows the TOML: {text}");
}

// 1.4.4 A backward refusal carries error.hint and a Hint: line on stderr.
#[test]
fn status_backward_without_reason_fails_with_hint_on_stderr_and_envelope() {
    let dir = tempdir().unwrap();
    init_wave2_project(dir.path());
    assert!(run(dir.path(), &["add", "backward task"]).status.success());
    let forward = run(dir.path(), &["status", "1", "in_progress", "--json"]);
    assert!(
        forward.status.success(),
        "{}",
        String::from_utf8_lossy(&forward.stderr)
    );

    let backward = run(dir.path(), &["status", "1", "todo", "--json"]);
    assert_eq!(backward.status.code(), Some(2), "reason_required exits 2");
    let envelope: Value = serde_json::from_slice(&backward.stdout).unwrap();
    assert_eq!(envelope["ok"], false);
    assert_eq!(envelope["error"]["code"], "reason_required");
    let hint = envelope["error"]["hint"].as_str().expect("error.hint");
    assert!(hint.contains("--reason"), "hint names the flag: {hint}");
    assert!(
        hint.contains("todoing status 1 todo --reason"),
        "hint carries the exact retry command: {hint}"
    );
    let stderr = String::from_utf8_lossy(&backward.stderr);
    assert!(
        stderr.contains("Error:"),
        "stderr keeps the error line: {stderr}"
    );
    assert!(
        stderr.contains("Hint:"),
        "stderr carries the hint: {stderr}"
    );

    // The non-JSON path still prints Hint: after Error: and nothing else changes.
    let plain = run(dir.path(), &["status", "1", "todo"]);
    assert_eq!(plain.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&plain.stderr);
    let error_at = stderr.find("Error:").expect("Error line");
    let hint_at = stderr.find("Hint:").expect("Hint line");
    assert!(hint_at > error_at, "Hint follows Error: {stderr}");

    // A refusal on a terminal task names the exact reopen command with the id.
    let completed = run(dir.path(), &["status", "1", "done", "--json"]);
    assert!(completed.status.success());
    let repeat = run(dir.path(), &["complete", "1", "--json"]);
    assert_eq!(repeat.status.code(), Some(4), "task_terminal exits 4");
    let envelope: Value = serde_json::from_slice(&repeat.stdout).unwrap();
    assert_eq!(envelope["error"]["code"], "task_terminal");
    let hint = envelope["error"]["hint"].as_str().expect("error.hint");
    assert!(
        hint.contains("todoing reopen 1 --reason"),
        "terminal hint names the exact reopen command: {hint}"
    );
}

// 1.4.5 see --json always carries returns; the frontmatter line only when positive.
#[test]
fn see_json_carries_returns_and_frontmatter_line_only_when_positive() {
    let dir = tempdir().unwrap();
    init_wave2_project(dir.path());
    assert!(run(dir.path(), &["add", "returns task"]).status.success());

    let shown = run(dir.path(), &["see", "1", "--json"]);
    assert!(shown.status.success());
    let task: Value = serde_json::from_slice(&shown.stdout).unwrap();
    assert_eq!(
        task["data"]["returns"], 0,
        "returns is present as an integer, zero included"
    );

    let human = run(dir.path(), &["see", "1"]);
    assert!(human.status.success());
    let human = String::from_utf8_lossy(&human.stdout);
    assert!(
        !human.contains("returns:"),
        "no returns line while the count is zero: {human}"
    );

    assert!(
        run(dir.path(), &["status", "1", "in_progress", "--json"])
            .status
            .success()
    );
    let backward = run(dir.path(), &["status", "1", "todo", "--reason", "grooming"]);
    assert!(
        backward.status.success(),
        "{}",
        String::from_utf8_lossy(&backward.stderr)
    );

    let shown = run(dir.path(), &["see", "1", "--json"]);
    let task: Value = serde_json::from_slice(&shown.stdout).unwrap();
    assert_eq!(task["data"]["returns"], 1);
    let human = run(dir.path(), &["see", "1"]);
    let human = String::from_utf8_lossy(&human.stdout);
    assert!(
        human.contains("returns: 1"),
        "positive count prints the line: {human}"
    );
}

// 1.4.6 Action commands carry returns on the task in data, matching see --json.
#[test]
fn action_json_responses_carry_returns() {
    let dir = tempdir().unwrap();
    init_wave2_project(dir.path());
    assert!(run(dir.path(), &["add", "action task"]).status.success());

    let completed = run_json(dir.path(), &["complete", "1", "--json"]);
    assert_eq!(completed.0, 0, "{}", completed.2);
    assert_eq!(
        completed.1["data"]["returns"], 0,
        "complete carries returns as an integer"
    );

    // done -> todo is a backward move, so the reopen already counts 1.
    let reopened = run_json(
        dir.path(),
        &["reopen", "1", "--reason", "needed again", "--json"],
    );
    assert_eq!(reopened.0, 0, "{}", reopened.2);
    assert_eq!(reopened.1["data"]["returns"], 1);

    let forward = run_json(dir.path(), &["status", "1", "in_progress", "--json"]);
    assert_eq!(forward.0, 0, "{}", forward.2);
    assert_eq!(forward.1["data"]["returns"], 1);

    let backward = run_json(
        dir.path(),
        &["status", "1", "todo", "--reason", "grooming", "--json"],
    );
    assert_eq!(backward.0, 0, "{}", backward.2);
    assert_eq!(backward.1["data"]["returns"], 2);

    let cancelled = run_json(
        dir.path(),
        &["cancel", "1", "--reason", "dropped", "--json"],
    );
    assert_eq!(cancelled.0, 0, "{}", cancelled.2);
    assert_eq!(cancelled.1["data"]["returns"], 2);

    let shown = run_json(dir.path(), &["see", "1", "--json"]);
    assert_eq!(shown.0, 0, "{}", shown.2);
    assert_eq!(
        shown.1["data"]["returns"], 2,
        "see agrees with the action responses"
    );
}

fn build_commit() -> Option<String> {
    // The constant compiled into this test run and into the binary under
    // test come from the same build, so they always agree.
    todoing::BUILD_COMMIT.map(str::to_string)
}

#[test]
fn version_subcommand_prints_bare_semver_only() {
    let dir = tempdir().unwrap();
    let version = run(dir.path(), &["version"]);
    assert!(version.status.success());
    assert_eq!(
        String::from_utf8_lossy(&version.stdout),
        format!("{}\n", env!("CARGO_PKG_VERSION")),
        "plain `todoing version` must stay parseable as dotted-numeric semver"
    );
}

#[test]
fn version_flag_and_json_report_build_commit() {
    let dir = tempdir().unwrap();
    let expected = build_commit();

    let flag = run(dir.path(), &["--version"]);
    assert!(flag.status.success());
    let flag_out = String::from_utf8_lossy(&flag.stdout).trim_end().to_string();
    match &expected {
        Some(sha) => assert_eq!(
            flag_out,
            format!("todoing {} ({})", env!("CARGO_PKG_VERSION"), sha)
        ),
        None => assert_eq!(flag_out, format!("todoing {}", env!("CARGO_PKG_VERSION"))),
    }

    let json = run(dir.path(), &["version", "--json"]);
    assert!(json.status.success());
    let value: Value = serde_json::from_slice(&json.stdout).unwrap();
    match &expected {
        Some(sha) => assert_eq!(value["data"]["commit"], Value::String(sha.clone())),
        None => assert!(
            value["data"]["commit"].is_null(),
            "commit must be null when the build commit is unknown"
        ),
    }
}

fn schema_operation_names() -> Vec<String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/api/v1/request.schema.json");
    let schema: Value = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    schema["properties"]["operation"]["enum"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap().to_string())
        .collect()
}

fn api_describe_text() -> String {
    let dir = tempdir().unwrap();
    let output = run(dir.path(), &["api", "--describe"]);
    assert!(
        output.status.success(),
        "api --describe failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn api_describe_lists_every_schema_operation_with_args_and_errors() {
    let text = api_describe_text();
    for operation in schema_operation_names() {
        assert!(
            text.contains(&operation),
            "describe output is missing operation {operation}"
        );
    }
    // Drift guard in the other direction: no operation outside the schema enum.
    let described: Vec<&str> = text
        .lines()
        .filter(|line| !line.starts_with(' ') && line.contains('.') && !line.contains(' '))
        .collect();
    let names = schema_operation_names();
    for line in described {
        assert!(
            names.iter().any(|name| name == line),
            "describe output lists {line}, which is not in the schema enum"
        );
    }
}

#[test]
fn api_describe_covers_representative_operation_args() {
    let text = api_describe_text();
    assert!(text.contains("task.create\n  required: title\n"));
    assert!(text.contains("optional: status_id, body, labels, reason\n"));
    assert!(text.contains("task.get\n  required: task_id\n"));
    assert!(text.contains("task.status.set\n  required: task_id, status_id\n"));
    assert!(text.contains("optional: reason\n"));
    assert!(text.contains("reason_required"));
    assert!(text.contains("invalid_status"));
}

#[test]
fn api_describe_documents_response_envelope() {
    let text = api_describe_text();
    assert!(text.contains("request_id"));
    assert!(text.contains("api_version"));
    assert!(text.contains("ok"));
    assert!(text.contains("data"));
    assert!(text.contains("error"));
    assert!(text.contains("retryable"));
    assert!(text.contains("details"));
    assert!(text.contains("docs/api/v1/operations.md"));
}

#[test]
fn api_describe_json_reports_structured_catalog() {
    let dir = tempdir().unwrap();
    let output = run(dir.path(), &["api", "--describe", "--json"]);
    assert!(
        output.status.success(),
        "api --describe --json failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    let operations = value["operations"].as_array().unwrap();
    let names = schema_operation_names();
    assert_eq!(operations.len(), names.len());
    for operation in operations {
        let name = operation["operation"].as_str().unwrap();
        assert!(names.contains(&name.to_string()), "unknown {name}");
        assert!(operation["required"].is_array());
        assert!(operation["optional"].is_array());
        assert!(operation["errors"].is_array());
    }
    let envelope = &value["envelope"];
    assert_eq!(
        envelope["request_required"],
        serde_json::json!(["api_version", "project_id", "actor_id", "operation", "args"])
    );
    assert!(
        envelope["request_optional"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!("request_id"))
    );
    assert!(
        envelope["success_fields"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!("data"))
    );
    assert!(
        envelope["error_fields"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!("error"))
    );
}

#[test]
fn api_unknown_operation_error_lists_known_operations() {
    let dir = tempdir().unwrap();
    let request = serde_json::json!({
        "api_version": 1,
        "project_id": "discover-project",
        "actor_id": "agent",
        "operation": "task.bogus",
        "args": {}
    });
    let output = run_with_input(dir.path(), &["api"], &request.to_string());
    assert_eq!(output.status.code(), Some(2));
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(response["ok"], false);
    assert_eq!(response["error"]["code"], "invalid_request");
    let message = response["error"]["message"].as_str().unwrap();
    assert!(message.contains("task.bogus"));
    for operation in ["store.init", "task.create", "group.link.remove"] {
        assert!(
            message.contains(operation),
            "error message is missing known operation {operation}"
        );
    }
    let listed = response["error"]["details"]["operations"]
        .as_array()
        .unwrap();
    assert_eq!(listed.len(), schema_operation_names().len());
}

#[test]
fn api_method_field_is_rejected_with_an_operation_hint() {
    let dir = tempdir().unwrap();
    let request = serde_json::json!({
        "api_version": 1,
        "project_id": "method-project",
        "actor_id": "agent",
        "method": "group.member.move",
        "args": {}
    });
    let output = run_with_input(dir.path(), &["api"], &request.to_string());
    assert_eq!(output.status.code(), Some(2));
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(response["ok"], false);
    assert_eq!(response["error"]["code"], "invalid_request");
    let message = response["error"]["message"].as_str().unwrap();
    assert!(
        message.contains("unknown field `method`"),
        "serde text kept in message: {message}"
    );
    assert!(
        message.contains("operation"),
        "message names the right field: {message}"
    );
    assert_eq!(
        response["error"]["hint"].as_str(),
        Some("Use 'operation' instead of 'method'.")
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("Invalid JSON request"), "{stderr}");

    // Both fields together: still rejected as an unknown field, code unchanged.
    let mut both = request.clone();
    both["operation"] = serde_json::json!("group.member.move");
    let output = run_with_input(dir.path(), &["api"], &both.to_string());
    assert_eq!(output.status.code(), Some(2));
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(response["ok"], false);
    assert_eq!(response["error"]["code"], "invalid_request");
}

#[test]
fn api_help_mentions_describe_and_operation_contract() {
    let dir = tempdir().unwrap();
    let output = run(dir.path(), &["api", "--help"]);
    assert!(output.status.success());
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("--describe"));
    assert!(text.contains("docs/api/v1/operations.md"));
}

#[test]
fn concurrent_cli_ticks_plan_one_delivery_across_processes() {
    use chrono::{Duration as ChronoDuration, SecondsFormat, Utc};
    use std::process::Stdio;

    let dir = tempdir().unwrap();
    let project_id = "process-tick-test";

    let initialize = serde_json::json!({
        "api_version": 1,
        "request_id": "bootstrap-process-tick",
        "project_id": project_id,
        "actor_id": "integration-test",
        "operation": "store.init",
        "args": {}
    });
    let initialized = run_with_input(dir.path(), &["api"], &initialize.to_string());
    assert!(
        initialized.status.success(),
        "store.init failed: {}",
        String::from_utf8_lossy(&initialized.stderr)
    );

    // Establish a scheduler watermark before creating the due alarm.
    let baseline = run(dir.path(), &["tick", "--plan-only", "--json"]);
    assert!(
        baseline.status.success(),
        "baseline tick failed: {}",
        String::from_utf8_lossy(&baseline.stderr)
    );

    let now = Utc::now();
    let start_at = (now - ChronoDuration::minutes(30)).to_rfc3339_opts(SecondsFormat::Micros, true);
    let end_at = (now + ChronoDuration::minutes(30)).to_rfc3339_opts(SecondsFormat::Micros, true);
    let trigger_at =
        (now - ChronoDuration::seconds(60)).to_rfc3339_opts(SecondsFormat::Micros, true);

    let event = serde_json::json!({
        "api_version": 1,
        "request_id": "00000000-0000-4000-8000-000000000311",
        "project_id": project_id,
        "actor_id": "integration-test",
        "operation": "calendar.event.create",
        "args": {
            "event_id": "process-tick-event",
            "title": "Concurrent tick event",
            "timezone_id": "UTC",
            "start_at": start_at,
            "end_at": end_at,
            "participants": []
        }
    });
    let event_created = run_with_input(dir.path(), &["api"], &event.to_string());
    assert!(
        event_created.status.success(),
        "event creation failed: {}",
        String::from_utf8_lossy(&event_created.stderr)
    );

    let alarm = serde_json::json!({
        "api_version": 1,
        "request_id": "00000000-0000-4000-8000-000000000312",
        "project_id": project_id,
        "actor_id": "integration-test",
        "operation": "alarm.create",
        "args": {
            "alarm_id": "process-tick-alarm",
            "event_id": "process-tick-event",
            "trigger_type": "absolute",
            "trigger_at": trigger_at,
            "enabled": true,
            "busy_policy": "deliver_anyway",
            "recipients": [{
                "recipient_key": "process-tick-recipient",
                "recipient_snapshot": {"sink_id": "local"}
            }]
        }
    });
    let alarm_created = run_with_input(dir.path(), &["api"], &alarm.to_string());
    assert!(
        alarm_created.status.success(),
        "alarm creation failed: {}",
        String::from_utf8_lossy(&alarm_created.stderr)
    );

    // Spawn both CLI processes before waiting for either one.
    let binary = env!("CARGO_BIN_EXE_todoing");
    let mut children = Vec::new();
    for _ in 0..2 {
        children.push(
            Command::new(binary)
                .current_dir(dir.path())
                .args(["tick", "--plan-only", "--json"])
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap(),
        );
    }

    let mut planned_total = 0_u64;
    for child in children {
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "concurrent tick failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let response: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(response["ok"], true);
        planned_total += response["data"]["planned_created"].as_u64().unwrap();
    }

    assert_eq!(
        planned_total, 1,
        "concurrent tick processes must create one logical delivery"
    );

    let connection = rusqlite::Connection::open(dir.path().join(".todoing/todoing.db")).unwrap();
    let delivery_count: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM deliveries WHERE alarm_id=?1",
            ["process-tick-alarm"],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(delivery_count, 1);

    let delivery_status: String = connection
        .query_row(
            "SELECT status FROM deliveries WHERE alarm_id=?1",
            ["process-tick-alarm"],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(delivery_status, "pending");

    let attempt_count: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM delivery_attempts
             WHERE delivery_id=(SELECT delivery_id FROM deliveries WHERE alarm_id=?1)",
            ["process-tick-alarm"],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        attempt_count, 0,
        "plan-only ticks must not dispatch deliveries"
    );
}

#[test]
fn history_text_prints_one_line_per_event() {
    let dir = sqlite_project_dir();
    let root = dir.path();

    let added = run(root, &["add", "text history", "--json"]);
    assert!(
        added.status.success(),
        "{}",
        String::from_utf8_lossy(&added.stderr)
    );
    let done = run(root, &["status", "1", "done", "--json"]);
    assert!(
        done.status.success(),
        "{}",
        String::from_utf8_lossy(&done.stderr)
    );
    let labeled = run(root, &["label", "1", "+smoke", "--json"]);
    assert!(
        labeled.status.success(),
        "{}",
        String::from_utf8_lossy(&labeled.stderr)
    );
    let reopened = run(
        root,
        &["reopen", "1", "--reason", "rework needed", "--json"],
    );
    assert!(
        reopened.status.success(),
        "{}",
        String::from_utf8_lossy(&reopened.stderr)
    );

    let listed = run(root, &["history", "1", "--json"]);
    assert!(
        listed.status.success(),
        "{}",
        String::from_utf8_lossy(&listed.stderr)
    );
    let listed: Value = serde_json::from_slice(&listed.stdout).unwrap();
    let events = listed["data"].as_array().unwrap();
    assert!(events.len() >= 4);

    let text = run(root, &["history", "1"]);
    assert!(
        text.status.success(),
        "{}",
        String::from_utf8_lossy(&text.stderr)
    );
    let stdout = String::from_utf8_lossy(&text.stdout);
    let lines: Vec<&str> = stdout.lines().collect();
    // One line per JSON event, in the same order, plus the summary line.
    assert_eq!(lines.len(), events.len() + 1);
    assert_eq!(
        lines[lines.len() - 1],
        format!("Task #1: {} history events", events.len())
    );
    for (line, event) in lines.iter().zip(events.iter()) {
        assert!(
            line.contains(event["occurred_at"].as_str().unwrap()),
            "time missing: {line}"
        );
        assert!(
            line.contains(event["actor_id"].as_str().unwrap()),
            "actor missing: {line}"
        );
        assert!(
            line.contains(event["operation"].as_str().unwrap()),
            "operation missing: {line}"
        );
        let mark = if event["outcome"] == "succeeded" {
            "✓"
        } else {
            "×"
        };
        assert!(line.contains(mark), "outcome mark missing: {line}");
    }
    // The reopen event carries its reason; other events do not invent one.
    let reopen_lines: Vec<&&str> = lines
        .iter()
        .filter(|line| line.contains("rework needed"))
        .collect();
    assert_eq!(reopen_lines.len(), 1);
    assert!(reopen_lines[0].contains("task.status.set"));
    for line in lines.iter().take(events.len()) {
        if !line.contains("rework needed") {
            assert!(
                !line.contains("reason"),
                "unexpected reason on a line without one: {line}"
            );
        }
    }
}

/// Regression test for the cross-process ACL race: `todoing` runs as separate
/// processes (CLI, UI server, agents). When several processes open the same
/// store at once, their icacls passes interleave and the verification pass
/// reads a half-rewritten DACL, rejecting a perfectly fine store with
/// `auth.store_acl_invalid`; the in-process mutex cannot serialize across
/// process boundaries. The `.todoing/security.lock` file lock must serialize
/// the whole rewrite+verification section, so all twelve concurrent opens
/// succeed.
#[cfg(windows)]
#[test]
fn concurrent_processes_securing_one_store_never_report_a_half_rewritten_acl() {
    use std::process::Stdio;

    let dir = tempdir().unwrap();
    let project_id = "process-acl-test";
    let initialize = serde_json::json!({
        "api_version": 1,
        "request_id": "bootstrap-process-acl",
        "project_id": project_id,
        "actor_id": "integration-test",
        "operation": "store.init",
        "args": {}
    });
    let initialized = run_with_input(dir.path(), &["api"], &initialize.to_string());
    assert!(
        initialized.status.success(),
        "store.init failed: {}",
        String::from_utf8_lossy(&initialized.stderr)
    );

    // Spawn every process before waiting for any one of them. Each request
    // carries a unique id so no response is replayed; every API operation
    // secures the store before dispatch.
    let binary = env!("CARGO_BIN_EXE_todoing");
    let mut children = Vec::new();
    for index in 0..12u32 {
        let request = serde_json::json!({
            "api_version": 1,
            "request_id": format!("00000000-0000-4000-8000-{index:012}"),
            "project_id": project_id,
            "actor_id": "integration-test",
            "operation": "task.list",
            "args": {}
        });
        let mut child = Command::new(binary)
            .current_dir(dir.path())
            .args(["api"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(request.to_string().as_bytes())
            .unwrap();
        children.push(child);
    }
    for child in children {
        let output = child.wait_with_output().unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        assert!(
            output.status.success(),
            "concurrent API request failed: {stdout} {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let response: Value = serde_json::from_str(&stdout).unwrap();
        assert_eq!(
            response["ok"], true,
            "concurrent API request rejected: {stdout}"
        );
    }
}

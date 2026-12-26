use serde::Deserialize;
use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::{self, Write},
    path::Path,
};
#[cfg(windows)]
use std::{path::PathBuf, process::Command};

const PRIVATE_DIR: &str = ".todoing";
const ACCESS_FILE: &str = "security.toml";
const AUDIT_FILE: &str = "security-audit.jsonl";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LocalRole {
    Reader,
    Agent,
    Operator,
    Owner,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AccessConfig {
    #[serde(default)]
    principals: BTreeMap<String, String>,
}

impl LocalRole {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "reader" => Some(Self::Reader),
            "agent" => Some(Self::Agent),
            "operator" => Some(Self::Operator),
            "owner" => Some(Self::Owner),
            _ => None,
        }
    }
}

/// Stable OS principal. Request/CLI actor labels are never credentials.
pub fn current_os_principal() -> Result<String, String> {
    #[cfg(unix)]
    {
        unsafe extern "C" {
            fn geteuid() -> u32;
        }
        let uid = unsafe { geteuid() };
        Ok(format!("uid:{uid}"))
    }
    #[cfg(windows)]
    {
        current_windows_sid()
    }
    #[cfg(not(any(unix, windows)))]
    {
        Err("OS actor authentication is unsupported on this platform".into())
    }
}

pub fn actor_key(client_type: &str) -> Result<String, String> {
    if !matches!(client_type, "cli" | "api") {
        return Err("unsupported local client type".into());
    }
    Ok(format!("{client_type}:{}", current_os_principal()?))
}

/// Set a restrictive process umask, create the private directory, reject links,
/// and apply/verify the owner-only permission policy.
pub fn prepare_project_store(root: &Path) -> Result<(), String> {
    set_restrictive_umask()?;
    let directory = root.join(PRIVATE_DIR);
    reject_link_if_present(&directory)?;
    fs::create_dir_all(&directory)
        .map_err(|error| format!("cannot create private Todoing directory: {error}"))?;
    with_security_lock(&directory, || {
        secure_tree(&directory)?;
        ensure_access_file(&directory)?;
        secure_tree(&directory)?;
        Ok(())
    })
}

/// Verify and tighten permissions before opening SQLite. A missing directory is
/// left for Store::open to classify as NotInitialized.
pub fn secure_project_store(root: &Path) -> Result<(), String> {
    set_restrictive_umask()?;
    let directory = root.join(PRIVATE_DIR);
    match fs::symlink_metadata(&directory) {
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(format!("cannot inspect private Todoing directory: {error}")),
    }
    with_security_lock(&directory, || {
        secure_tree(&directory)?;
        ensure_access_file(&directory)?;
        secure_tree(&directory)?;
        Ok(())
    })
}

pub fn authorize_operation(root: &Path, operation: &str) -> Result<LocalRole, String> {
    let principal = current_os_principal()?;
    let access_path = root.join(PRIVATE_DIR).join(ACCESS_FILE);
    let source = fs::read_to_string(&access_path)
        .map_err(|error| format!("cannot read local security policy: {error}"))?;
    let config: AccessConfig = toml::from_str(&source)
        .map_err(|error| format!("local security policy is invalid: {error}"))?;
    let role_text = config
        .principals
        .get(&principal)
        .ok_or_else(|| format!("OS principal {principal} has no configured project role"))?;
    let role = LocalRole::parse(role_text)
        .ok_or_else(|| format!("OS principal {principal} has an unknown project role"))?;
    let required = required_role(operation).ok_or_else(|| {
        format!("auth.operation_not_authorized: operation {operation} is not registered")
    })?;
    if role < required {
        return Err(format!(
            "auth.permission_denied: role {role_text} cannot run {operation}"
        ));
    }
    Ok(role)
}

pub fn record_denial(root: &Path, client_type: &str, operation: &str, message: &str) {
    let Ok(actor) = actor_key(client_type) else {
        return;
    };
    let path = root.join(PRIVATE_DIR).join(AUDIT_FILE);
    let record = serde_json::json!({
        "actor": actor,
        "client_type": client_type,
        "operation": operation,
        "outcome": "denied",
        "occurred_at": chrono::Utc::now().to_rfc3339(),
        "reason": message
    });
    let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) else {
        return;
    };
    let _ = writeln!(file, "{}", record);
    let _ = file.sync_data();
}

fn required_role(operation: &str) -> Option<LocalRole> {
    if matches!(
        operation,
        "api.capabilities"
            | "store.info"
            | "store.verify"
            | "store.snapshot.verify"
            | "task.list"
            | "task.get"
            | "task.history.list"
            | "task.version.list"
            | "task.version.get"
            | "task.version.compare"
            | "task.dependency.list"
            | "task.external-ref.list"
            | "task.review.list"
            | "calendar.event.get"
            | "calendar.event.list"
            | "recurrence.series.get"
            | "recurrence.series.expand"
            | "recurrence.series.edit.preview"
            | "schedule.agenda"
            | "schedule.busy"
            | "schedule.overlaps"
            | "alarm.get"
            | "alarm.list"
            | "delivery.history.list"
            | "region.status"
            | "holidays.status"
    ) {
        return Some(LocalRole::Reader);
    }
    if matches!(operation, "holidays.refresh" | "region.set") {
        return Some(LocalRole::Operator);
    }
    if matches!(
        operation,
        "store.init"
            | "store.migrate"
            | "store.snapshot"
            | "store.snapshot.restore"
            | "security.role.set"
    ) {
        return Some(LocalRole::Owner);
    }
    if crate::api::is_registered_operation(operation) {
        return Some(LocalRole::Agent);
    }
    None
}

fn ensure_access_file(directory: &Path) -> Result<(), String> {
    let path = directory.join(ACCESS_FILE);
    match fs::symlink_metadata(&path) {
        Ok(metadata) => {
            if is_link_or_reparse(&metadata) {
                return Err("security policy must not be a symlink or reparse point".into());
            }
            Ok(())
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let principal = current_os_principal()?;
            let contents = format!("[principals]\n\"{principal}\" = \"owner\"\n");
            let mut file = match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(file) => file,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    let metadata = fs::symlink_metadata(&path).map_err(|inspect_error| {
                        format!(
                            "cannot inspect concurrently created security policy: {inspect_error}"
                        )
                    })?;
                    if is_link_or_reparse(&metadata) {
                        return Err("security policy must not be a symlink or reparse point".into());
                    }
                    return Ok(());
                }
                Err(error) => {
                    return Err(format!("cannot create local security policy: {error}"));
                }
            };
            file.write_all(contents.as_bytes())
                .map_err(|error| error.to_string())?;
            file.sync_all().map_err(|error| error.to_string())?;
            Ok(())
        }
        Err(error) => Err(format!("cannot inspect local security policy: {error}")),
    }
}

fn reject_link_if_present(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if is_link_or_reparse(&metadata) => Err(format!(
            "private store path must not be a symlink or reparse point: {}",
            path.display()
        )),
        Ok(_) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("cannot inspect private store path: {error}")),
    }
}

#[cfg(unix)]
fn set_restrictive_umask() -> Result<(), String> {
    unsafe extern "C" {
        fn umask(mask: u32) -> u32;
    }
    unsafe {
        umask(0o077);
    }
    Ok(())
}
#[cfg(windows)]
fn set_restrictive_umask() -> Result<(), String> {
    Ok(())
}
#[cfg(not(any(unix, windows)))]
fn set_restrictive_umask() -> Result<(), String> {
    Err("owner-only private storage is unsupported on this platform".into())
}

#[cfg(unix)]
fn is_link_or_reparse(metadata: &fs::Metadata) -> bool {
    metadata.file_type().is_symlink()
}
#[cfg(windows)]
fn is_link_or_reparse(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    metadata.file_type().is_symlink() || (metadata.file_attributes() & 0x400 != 0)
}

#[cfg(unix)]
fn secure_tree(directory: &Path) -> Result<(), String> {
    unsafe extern "C" {
        fn geteuid() -> u32;
    }
    let owner = unsafe { geteuid() };
    secure_unix_path(directory, owner)
}
#[cfg(unix)]
fn secure_unix_path(path: &Path, owner: u32) -> Result<(), String> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| format!("cannot inspect private path {}: {error}", path.display()))?;
    if is_link_or_reparse(&metadata) {
        return Err(format!(
            "private store must not contain symlinks: {}",
            path.display()
        ));
    }
    if metadata.uid() != owner {
        return Err(format!(
            "private path is not owned by current OS user: {}",
            path.display()
        ));
    }
    if metadata.is_dir() {
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))
            .map_err(|error| format!("cannot set owner-only directory permissions: {error}"))?;
        for entry in fs::read_dir(path).map_err(|error| error.to_string())? {
            secure_unix_path(&entry.map_err(|error| error.to_string())?.path(), owner)?;
        }
        Ok(())
    } else if metadata.is_file() {
        let is_hook = path
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|name| name == "hooks");
        let mode = if is_hook { 0o700 } else { 0o600 };
        fs::set_permissions(path, fs::Permissions::from_mode(mode))
            .map_err(|error| format!("cannot set owner-only file permissions: {error}"))?;
        Ok(())
    } else {
        Err(format!(
            "unsupported filesystem object in private store: {}",
            path.display()
        ))
    }
}

#[cfg(windows)]
fn current_windows_sid() -> Result<String, String> {
    let system_root =
        std::env::var_os("SystemRoot").ok_or_else(|| "SystemRoot is unavailable".to_string())?;
    let executable = PathBuf::from(system_root)
        .join("System32")
        .join("whoami.exe");
    if !executable.is_absolute() || !executable.is_file() {
        return Err("cannot locate the system whoami.exe executable".into());
    }
    let output = Command::new(executable)
        .args(["/user", "/fo", "csv", "/nh"])
        .output()
        .map_err(|error| format!("cannot query current Windows SID: {error}"))?;
    if !output.status.success() {
        return Err("Windows identity query failed".into());
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    stdout
        .split([',', '"', '\r', '\n'])
        .map(str::trim)
        .find(|value| value.starts_with("S-1-"))
        .map(str::to_owned)
        .ok_or_else(|| "Windows identity query did not return a SID".into())
}

/// Serializes the multi-step Windows ACL rewrite inside this process. Two
/// threads opening the store concurrently would otherwise interleave their
/// icacls passes, and the verification pass would read a half-rewritten DACL
/// and reject a perfectly fine store with `auth.store_acl_invalid`. The
/// in-process mutex is complemented by a cross-process file lock (see
/// `with_security_lock`): `todoing` runs as separate processes (CLI, UI
/// server, agents), and a mutex cannot serialize across process boundaries.
#[cfg(windows)]
static SECURE_TREE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Runs `f` while holding an exclusive cross-process lock over the private
/// store directory. The whole protect-then-verify sequence (including
/// `ensure_access_file`, which can create files inside the tree) must be one
/// atomic section: a file created between two locked icacls passes would be
/// seen by another process's verification pass with a half-rewritten DACL.
/// Same mechanism as `migration.lock` in the storage layer: the OS releases
/// the lock automatically if the process exits unexpectedly, so a crashed
/// holder can never wedge the store. No timeout: a waiting process simply
/// waits.
fn with_security_lock(
    directory: &Path,
    f: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    #[cfg(windows)]
    {
        let lock_file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(directory.join("security.lock"))
            .map_err(|error| format!("cannot open private-store security lock: {error}"))?;
        lock_file
            .lock()
            .map_err(|error| format!("cannot lock private-store security lock: {error}"))?;
        // The in-process mutex is kept as well: it serializes threads of one
        // process without touching the filesystem. Lock order is always
        // file lock -> mutex, so the two layers cannot deadlock.
        let result = f();
        drop(lock_file);
        result
    }
    #[cfg(not(windows))]
    {
        let _ = directory;
        f()
    }
}

#[cfg(windows)]
fn secure_tree(directory: &Path) -> Result<(), String> {
    let _guard = SECURE_TREE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    secure_tree_locked(directory)
}

#[cfg(windows)]
fn secure_tree_locked(directory: &Path) -> Result<(), String> {
    reject_reparse_tree(directory)?;
    let sid = current_windows_sid()?;
    let system_root =
        std::env::var_os("SystemRoot").ok_or_else(|| "SystemRoot is unavailable".to_string())?;
    let icacls = PathBuf::from(system_root)
        .join("System32")
        .join("icacls.exe");
    if !icacls.is_absolute() || !icacls.is_file() {
        return Err("cannot locate the system icacls.exe executable".into());
    }
    // Reset every existing explicit ACE first, then grant only the current OS
    // principal and SYSTEM, and only then strip inherited ACEs. The order
    // matters: removing inheritance before any explicit grant can leave the
    // directory without an ACE that lets the current principal traverse into
    // it, and every recursive icacls child operation then fails with "access
    // denied". The recursive pass uses plain "F" because icacls silently
    // ignores inheritance flags on files; the directory is re-granted with
    // (OI)(CI) afterwards so future children inherit the same protection.
    // This removes arbitrary historical grants rather than attempting to
    // enumerate a finite list of broad groups.
    let output = Command::new(&icacls)
        .arg(directory)
        .args(["/reset", "/T", "/C"])
        .output()
        .map_err(|error| format!("cannot reset private-store Windows ACL: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "cannot reset private-store Windows ACL: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let user_grant = format!("*{sid}:F");
    let system_grant = "*S-1-5-18:F";
    let output = Command::new(&icacls)
        .arg(directory)
        .args(["/grant:r", &user_grant, system_grant, "/T", "/C"])
        .output()
        .map_err(|error| format!("cannot apply owner-only Windows ACL: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "cannot apply owner-only Windows ACL to private store: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let output = Command::new(&icacls)
        .arg(directory)
        .args(["/inheritance:r", "/T", "/C"])
        .output()
        .map_err(|error| format!("cannot reset private-store Windows ACL: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "cannot reset private-store Windows ACL: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let user_grant = format!("*{sid}:(OI)(CI)F");
    let system_grant = "*S-1-5-18:(OI)(CI)F";
    let output = Command::new(&icacls)
        .arg(directory)
        .args(["/grant:r", &user_grant, system_grant])
        .output()
        .map_err(|error| format!("cannot apply owner-only Windows ACL: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "cannot apply owner-only Windows ACL to private store: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    verify_windows_acl(directory, &sid)?;
    Ok(())
}
#[cfg(windows)]
fn reject_reparse_tree(path: &Path) -> Result<(), String> {
    let metadata = fs::symlink_metadata(path).map_err(|error| error.to_string())?;
    if is_link_or_reparse(&metadata) {
        return Err(format!(
            "private store must not contain reparse points: {}",
            path.display()
        ));
    }
    if metadata.is_dir() {
        for entry in fs::read_dir(path).map_err(|error| error.to_string())? {
            reject_reparse_tree(&entry.map_err(|error| error.to_string())?.path())?;
        }
    } else if !metadata.is_file() {
        return Err(format!(
            "unsupported filesystem object in private store: {}",
            path.display()
        ));
    }
    Ok(())
}
#[cfg(windows)]
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct WindowsAclEntry {
    path: String,
    sddl: String,
}

#[cfg(windows)]
fn verify_windows_acl(directory: &Path, sid: &str) -> Result<(), String> {
    let system_root =
        std::env::var_os("SystemRoot").ok_or_else(|| "SystemRoot is unavailable".to_string())?;
    let powershell = PathBuf::from(system_root)
        .join("System32")
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe");
    if !powershell.is_absolute() || !powershell.is_file() {
        return Err("cannot locate Windows PowerShell for ACL verification".into());
    }
    // Pass the path via the environment, never interpolated into PowerShell source.
    let script = r#"
$ErrorActionPreference = 'Stop'
$root = $env:TODOING_PRIVATE_ROOT
$paths = @($root)
$paths += @(Get-ChildItem -LiteralPath $root -Force -Recurse -ErrorAction Stop | ForEach-Object { $_.FullName })
$rows = @(
    foreach ($itemPath in $paths) {
        $acl = Get-Acl -LiteralPath $itemPath -ErrorAction Stop
        [pscustomobject]@{ path = $itemPath; sddl = $acl.Sddl }
    }
)
ConvertTo-Json -InputObject $rows -Compress -Depth 3
"#;
    let output = Command::new(powershell)
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .env("TODOING_PRIVATE_ROOT", directory.as_os_str())
        .output()
        .map_err(|error| format!("cannot inspect Windows ACL: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "cannot inspect Windows ACL: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let value: serde_json::Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("Windows ACL inspection returned invalid JSON: {error}"))?;
    let rows = match value {
        serde_json::Value::Array(values) => values,
        serde_json::Value::Object(_) => vec![value],
        _ => return Err("Windows ACL inspection returned an invalid result".into()),
    };
    if rows.is_empty() {
        return Err("Windows ACL inspection returned no private paths".into());
    }
    let mut verified = 0usize;
    for row in rows {
        let entry: WindowsAclEntry = serde_json::from_value(row)
            .map_err(|error| format!("Windows ACL entry is invalid: {error}"))?;
        validate_private_windows_sddl(&entry.sddl, sid)
            .map_err(|message| format!("Windows ACL for {} is invalid: {message}", entry.path))?;
        verified += 1;
    }
    if verified == 0 {
        return Err("Windows ACL verification did not inspect any private paths".into());
    }
    Ok(())
}

#[cfg(any(windows, test))]
fn validate_private_windows_sddl(sddl: &str, user_sid: &str) -> Result<(), String> {
    let dacl_start = sddl
        .find("D:")
        .ok_or_else(|| "security descriptor has no DACL".to_string())?;
    let dacl_tail = &sddl[dacl_start + 2..];
    let dacl_end = dacl_tail.find("S:").unwrap_or(dacl_tail.len());
    let dacl = &dacl_tail[..dacl_end];
    let first_ace = dacl
        .find('(')
        .ok_or_else(|| "DACL contains no access-control entries".to_string())?;
    let flags = &dacl[..first_ace];
    if !flags.contains('P') {
        return Err("DACL inheritance is not protected".into());
    }
    let mut remaining = &dacl[first_ace..];
    let mut actual = std::collections::BTreeSet::new();
    let mut count = 0usize;
    while !remaining.is_empty() {
        remaining = remaining.trim_start();
        if remaining.is_empty() {
            break;
        }
        if !remaining.starts_with('(') {
            return Err("DACL contains data outside an ACE".into());
        }
        let end = remaining
            .find(')')
            .ok_or_else(|| "DACL contains an unterminated ACE".to_string())?;
        let fields = remaining[1..end].split(';').collect::<Vec<_>>();
        if fields.len() != 6 || fields[0] != "A" || fields[2] != "FA" {
            return Err("DACL contains an unexpected ACE type or permission".into());
        }
        if fields[1].contains("ID") {
            return Err("DACL contains an inherited ACE".into());
        }
        if !fields[3].is_empty() || !fields[4].is_empty() {
            return Err("DACL contains an object-specific ACE".into());
        }
        // Windows writes well-known SIDs in their SDDL abbreviation ("SY" for
        // SYSTEM); normalize so the comparison below sees canonical SIDs.
        let principal = if fields[5] == "SY" {
            "S-1-5-18"
        } else {
            fields[5]
        };
        if !actual.insert(principal.to_string()) {
            return Err("DACL contains a duplicate principal ACE".into());
        }
        count += 1;
        remaining = &remaining[end + 1..];
    }
    let mut expected =
        std::collections::BTreeSet::from([user_sid.to_string(), "S-1-5-18".to_string()]);
    if user_sid == "S-1-5-18" {
        expected = std::collections::BTreeSet::from(["S-1-5-18".to_string()]);
    }
    if count != expected.len() || actual != expected {
        return Err("DACL must grant Full Control only to the current OS user and SYSTEM".into());
    }
    Ok(())
}

#[cfg(not(any(unix, windows)))]
fn secure_tree(_directory: &Path) -> Result<(), String> {
    Err("owner-only private storage is unsupported on this platform".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn current_os_principal_is_derived_from_execution_context() {
        let principal = current_os_principal().unwrap();
        #[cfg(unix)]
        assert!(principal.starts_with("uid:"));
        #[cfg(windows)]
        assert!(principal.starts_with("S-1-"));
    }

    #[cfg(unix)]
    #[test]
    fn private_directory_and_files_are_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempdir().unwrap();
        prepare_project_store(root.path()).unwrap();
        let private = root.path().join(PRIVATE_DIR);
        assert_eq!(
            fs::metadata(&private).unwrap().permissions().mode() & 0o777,
            0o700
        );
        let file = private.join("private.txt");
        fs::write(&file, "secret").unwrap();
        secure_project_store(root.path()).unwrap();
        assert_eq!(
            fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    /// Regression test for the concurrent-open ACL race: before the ACL rewrite
    /// was serialized, two threads securing the same store interleaved their
    /// icacls passes and the verification pass rejected a half-rewritten DACL
    /// with `auth.store_acl_invalid` (observed in
    /// `concurrent_same_request_id_creates_one_task_and_replays_one_response`
    /// under load). Four concurrent secures must all succeed.
    #[cfg(windows)]
    #[test]
    fn concurrent_store_securing_never_reports_a_half_rewritten_acl() {
        let root = tempdir().unwrap();
        prepare_project_store(root.path()).unwrap();
        let root_path = root.path().to_path_buf();
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(5));
        let handles: Vec<_> = (0..4)
            .map(|_| {
                let root_path = root_path.clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    secure_project_store(&root_path)
                })
            })
            .collect();
        barrier.wait();
        for handle in handles {
            handle.join().unwrap().unwrap();
        }
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinks_inside_private_store() {
        use std::os::unix::fs::symlink;
        let root = tempdir().unwrap();
        prepare_project_store(root.path()).unwrap();
        let target = root.path().join("outside.txt");
        fs::write(&target, "outside").unwrap();
        symlink(&target, root.path().join(PRIVATE_DIR).join("link")).unwrap();
        assert!(
            secure_project_store(root.path())
                .unwrap_err()
                .contains("symlink")
        );
    }

    #[test]
    fn initializes_default_owner_role_for_current_os_principal() {
        let root = tempdir().unwrap();
        prepare_project_store(root.path()).unwrap();
        assert_eq!(
            authorize_operation(root.path(), "task.create").unwrap(),
            LocalRole::Owner
        );
    }

    #[test]
    fn denies_unconfigured_local_principal() {
        let root = tempdir().unwrap();
        prepare_project_store(root.path()).unwrap();
        let path = root.path().join(PRIVATE_DIR).join(ACCESS_FILE);
        fs::write(path, "[principals]\n\"uid:unknown\" = \"owner\"\n").unwrap();
        assert!(authorize_operation(root.path(), "task.create").is_err());
    }

    #[test]
    fn reader_role_cannot_mutate_and_unknown_operations_fail_closed() {
        let root = tempdir().unwrap();
        prepare_project_store(root.path()).unwrap();
        let principal = current_os_principal().unwrap();
        let policy = root.path().join(PRIVATE_DIR).join(ACCESS_FILE);
        fs::write(
            &policy,
            format!("[principals]\n\"{principal}\" = \"reader\"\n"),
        )
        .unwrap();
        secure_project_store(root.path()).unwrap();

        assert_eq!(
            authorize_operation(root.path(), "task.list").unwrap(),
            LocalRole::Reader
        );
        assert!(authorize_operation(root.path(), "task.create").is_err());
        assert!(authorize_operation(root.path(), "unknown.future.operation").is_err());

        record_denial(root.path(), "cli", "task.create", "auth.permission_denied");
        let audit = fs::read_to_string(root.path().join(PRIVATE_DIR).join(AUDIT_FILE)).unwrap();
        let record: serde_json::Value = serde_json::from_str(audit.trim()).unwrap();
        assert_eq!(record["client_type"], "cli");
        assert_eq!(record["actor"], format!("cli:{principal}"));
    }

    #[test]
    fn windows_sddl_accepts_only_protected_owner_and_system_full_control() {
        let valid = "O:SYG:SYD:PAI(A;OICI;FA;;;S-1-5-21-1)(A;OICI;FA;;;S-1-5-18)";
        assert!(validate_private_windows_sddl(valid, "S-1-5-21-1").is_ok());

        // Windows may write the SYSTEM SID in its SDDL abbreviation.
        let abbreviated = "O:SYG:SYD:PAI(A;OICI;FA;;;SY)(A;OICI;FA;;;S-1-5-21-1)";
        assert!(validate_private_windows_sddl(abbreviated, "S-1-5-21-1").is_ok());

        let broad =
            "O:SYG:SYD:PAI(A;OICI;FA;;;S-1-5-21-1)(A;OICI;FA;;;S-1-5-18)(A;OICI;FA;;;S-1-1-0)";
        assert!(validate_private_windows_sddl(broad, "S-1-5-21-1").is_err());

        let inherited = "O:SYG:SYD:AI(A;OICI;FA;;;S-1-5-21-1)(A;OICI;FA;;;S-1-5-18)";
        assert!(validate_private_windows_sddl(inherited, "S-1-5-21-1").is_err());

        let read_only = "O:SYG:SYD:PAI(A;OICI;FR;;;S-1-5-21-1)(A;OICI;FA;;;S-1-5-18)";
        assert!(validate_private_windows_sddl(read_only, "S-1-5-21-1").is_err());
    }
}

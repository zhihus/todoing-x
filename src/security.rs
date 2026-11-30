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
    secure_tree(&directory)?;
    ensure_access_file(&directory)?;
    secure_tree(&directory)?;
    Ok(())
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
    secure_tree(&directory)?;
    ensure_access_file(&directory)?;
    secure_tree(&directory)?;
    Ok(())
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
            let mut file = match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(file) => file,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    let metadata = fs::symlink_metadata(&path).map_err(|inspect_error| {
                        format!("cannot inspect concurrently created security policy: {inspect_error}")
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

#[cfg(windows)]
fn secure_tree(directory: &Path) -> Result<(), String> {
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
    for broad in ["*S-1-1-0", "*S-1-5-11", "*S-1-5-32-545", "*S-1-5-32-544"] {
        let output = Command::new(&icacls)
            .arg(directory)
            .args(["/inheritance:r", "/remove:g", broad, "/T", "/C"])
            .output()
            .map_err(|error| format!("cannot remove broad Windows ACL: {error}"))?;
        if !output.status.success() {
            return Err(format!("cannot remove broad Windows ACL ({broad})"));
        }
    }
    let user_grant = format!("*{sid}:(OI)(CI)F");
    let system_grant = "*S-1-5-18:(OI)(CI)F";
    let output = Command::new(&icacls)
        .arg(directory)
        .args([
            "/inheritance:r",
            "/grant:r",
            &user_grant,
            system_grant,
            "/T",
            "/C",
        ])
        .output()
        .map_err(|error| format!("cannot apply owner-only Windows ACL: {error}"))?;
    if !output.status.success() {
        return Err("cannot apply owner-only Windows ACL to private store".into());
    }
    verify_windows_acl(&icacls, directory, &sid)?;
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
fn verify_windows_acl(icacls: &Path, directory: &Path, sid: &str) -> Result<(), String> {
    let temp = tempfile::NamedTempFile::new().map_err(|error| error.to_string())?;
    let output = Command::new(icacls)
        .arg(directory)
        .arg("/save")
        .arg(temp.path())
        .args(["/T", "/C"])
        .output()
        .map_err(|error| format!("cannot verify Windows ACL: {error}"))?;
    if !output.status.success() {
        return Err("cannot read back Windows ACL".into());
    }
    let saved = fs::read_to_string(temp.path()).map_err(|error| error.to_string())?;
    if !saved.contains(sid)
        || !saved.contains("S-1-5-18")
        || ["S-1-1-0", "S-1-5-11", "S-1-5-32-545", "S-1-5-32-544"]
            .iter()
            .any(|broad| saved.contains(broad))
    {
        return Err("Windows private-store ACL does not match the owner/SYSTEM-only policy".into());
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
}

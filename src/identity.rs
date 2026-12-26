#[cfg(windows)]
use std::{path::PathBuf, process::Command};

/// Stable identity of the OS account running this local Todoing process.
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
        Err("OS actor identity is unsupported on this platform".into())
    }
}

/// Namespaces the OS identity by the local client type for audit and idempotency.
pub fn actor_key(client_type: &str) -> Result<String, String> {
    if !matches!(client_type, "cli" | "api") {
        return Err("unsupported local client type".into());
    }
    Ok(format!("{client_type}:{}", current_os_principal()?))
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

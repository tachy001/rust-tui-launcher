use std::{path::Path, process::Command};

#[cfg(target_os = "windows")]
fn windows_registry_hint(java_path: &Path) {
    use std::{
        collections::HashSet,
        path::PathBuf,
        process::Stdio,
        sync::{Mutex, OnceLock},
    };
    static HINTED: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    if cfg!(test) || !java_path.is_absolute() || !java_path.is_file() {
        return;
    }
    let store = HINTED.get_or_init(|| Mutex::new(HashSet::new()));
    let should_hint = store
        .lock()
        .map(|mut guard| guard.insert(java_path.to_path_buf()))
        .unwrap_or(false);
    if should_hint {
        let _ = Command::new("reg.exe")
            .args([
                "add",
                r"HKCU\Software\Microsoft\DirectX\UserGpuPreferences",
                "/v",
                &java_path.to_string_lossy(),
                "/t",
                "REG_SZ",
                "/d",
                "GpuPreference=2;",
                "/f",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

/// Apply discrete GPU offload environment variables without overriding
/// any explicit user environment variables.
pub(crate) fn apply_discrete_gpu_preference(
    command: &mut Command,
    java_path: &Path,
    enabled: bool,
) -> Option<String> {
    if !enabled {
        return None;
    }

    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    {
        let _ = java_path;
        for (key, value) in [
            ("DRI_PRIME", "1"),
            ("__NV_PRIME_RENDER_OFFLOAD", "1"),
            ("__GLX_VENDOR_LIBRARY_NAME", "nvidia"),
            ("__VK_LAYER_NV_optimus", "NVIDIA_only"),
        ] {
            if std::env::var_os(key).is_none() {
                command.env(key, value);
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        if std::env::var_os("SHIM_MCCOMPAT").is_none() {
            command.env("SHIM_MCCOMPAT", "0x800000001");
        }
        windows_registry_hint(java_path);
    }

    #[cfg(not(any(target_os = "linux", target_os = "freebsd", target_os = "windows")))]
    {
        let _ = (command, java_path);
    }

    Some("已启用独立显卡优先策略".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_discrete_gpu_leaves_command_untouched() {
        let mut cmd = Command::new("java");
        let notice = apply_discrete_gpu_preference(&mut cmd, Path::new("java"), false);
        assert!(notice.is_none());
        assert!(cmd.get_envs().next().is_none());
    }

    #[test]
    fn enabled_discrete_gpu_returns_notice() {
        let mut cmd = Command::new("java");
        let notice = apply_discrete_gpu_preference(&mut cmd, Path::new("java"), true);
        assert!(notice.is_some());
    }
}

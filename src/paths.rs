use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};

static PORTABLE_ROOT: OnceLock<RwLock<Option<PathBuf>>> = OnceLock::new();

fn portable_store() -> &'static RwLock<Option<PathBuf>> {
    PORTABLE_ROOT.get_or_init(|| RwLock::new(None))
}

/// Initialize portable mode if `--portable` is passed, `TUI_MC_PORTABLE` is set,
/// or a `tui-mc-portable` / `.tui-mc-portable` marker exists next to the executable.
pub fn init_portable_from_args(args: &[String]) {
    let explicit = args.iter().any(|a| a == "--portable")
        || std::env::var_os("TUI_MC_PORTABLE").is_some_and(|v| !v.is_empty());
    let root = if explicit {
        default_portable_root()
    } else if !cfg!(test) {
        marker_portable_root()
    } else {
        None
    };
    if let Some(dir) = root {
        if let Ok(mut guard) = portable_store().write() {
            *guard = Some(dir);
        }
    }
}

fn default_portable_root() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            return Some(parent.join("tui-mc-portable"));
        }
    }
    std::env::current_dir()
        .ok()
        .map(|d| d.join("tui-mc-portable"))
}

fn marker_portable_root() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let parent = exe.parent()?;
    let dir = parent.join("tui-mc-portable");
    let marker = parent.join(".tui-mc-portable");
    if dir.is_dir() || marker.is_file() {
        Some(dir)
    } else {
        None
    }
}

pub fn is_portable() -> bool {
    portable_root().is_some()
}

pub fn portable_root() -> Option<PathBuf> {
    portable_store().read().ok().and_then(|g| g.clone())
}

pub fn launcher_config_path() -> PathBuf {
    match portable_root() {
        Some(root) => root.join("launcher.json"),
        None => PathBuf::from("launcher.json"),
    }
}

pub fn default_game_dir() -> PathBuf {
    match portable_root() {
        Some(root) => root.join(".minecraft"),
        None => PathBuf::from(".minecraft"),
    }
}

pub(crate) fn data_dir() -> PathBuf {
    match portable_root() {
        Some(root) => root.join(".tui-mc"),
        None => PathBuf::from(".tui-mc"),
    }
}

pub(crate) fn metadata_cache_dir() -> PathBuf {
    data_dir().join("cache")
}

pub(crate) fn clear_metadata_cache() -> anyhow::Result<usize> {
    let dir = metadata_cache_dir().join("metadata");
    if !dir.exists() {
        return Ok(0);
    }
    let mut removed = 0usize;
    for entry in std::fs::read_dir(&dir)? {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            std::fs::remove_file(entry.path())?;
            removed += 1;
        }
    }
    Ok(removed)
}

/// Java 8/17/21 classpath parsing does not consistently accept Win32 verbatim paths.
pub fn for_java(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        use std::{
            ffi::OsString,
            os::windows::ffi::{OsStrExt, OsStringExt},
        };
        let wide = path.as_os_str().encode_wide().collect::<Vec<_>>();
        let unc = "\\\\?\\UNC\\".encode_utf16().collect::<Vec<_>>();
        let prefix = "\\\\?\\".encode_utf16().collect::<Vec<_>>();
        if wide.starts_with(&unc) {
            let mut normal = "\\\\".encode_utf16().collect::<Vec<_>>();
            normal.extend_from_slice(&wide[unc.len()..]);
            return PathBuf::from(OsString::from_wide(&normal));
        }
        if wide.starts_with(&prefix) {
            return PathBuf::from(OsString::from_wide(&wide[prefix.len()..]));
        }
    }
    path.to_path_buf()
}
#[cfg(all(test, windows))]
mod tests {
    use super::*;
    #[test]
    fn removes_verbatim_prefix_without_losing_unicode() {
        assert_eq!(
            for_java(Path::new(r"\\?\D:\游戏\instance")),
            PathBuf::from(r"D:\游戏\instance")
        );
        assert_eq!(
            for_java(Path::new(r"\\?\UNC\server\share\游戏")),
            PathBuf::from(r"\\server\share\游戏")
        );
    }

    #[test]
    fn portable_paths_default_to_relative_when_inactive() {
        assert!(!is_portable());
        assert_eq!(launcher_config_path(), PathBuf::from("launcher.json"));
        assert_eq!(default_game_dir(), PathBuf::from(".minecraft"));
        assert_eq!(data_dir(), PathBuf::from(".tui-mc"));
    }
}

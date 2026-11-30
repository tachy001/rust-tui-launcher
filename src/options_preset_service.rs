use crate::{config::Config, metadata::valid_id, storage::atomic_write};
use anyhow::{Context, Result};
use std::{collections::BTreeMap, fs};

const PORTABLE_PREFIXES: &[&str] = &[
    "fov:",
    "guiScale:",
    "maxFps:",
    "autoJump:",
    "gamma:",
    "mouseSensitivity:",
    "renderDistance:",
    "simulationDistance:",
    "soundCategory_",
    "key_",
];

pub fn sync_options(config: &Config, from_id: &str, to_id: &str) -> Result<usize> {
    valid_id(from_id)?;
    valid_id(to_id)?;
    let from_dir = config.effective(from_id)?.instance_dir(from_id)?;
    let to_dir = config.effective(to_id)?.instance_dir(to_id)?;
    let src_text =
        fs::read_to_string(from_dir.join("options.txt")).context("源实例缺少 options.txt")?;
    let mut portable = BTreeMap::new();
    for line in src_text.lines() {
        if PORTABLE_PREFIXES.iter().any(|p| line.starts_with(p)) {
            if let Some((k, v)) = line.split_once(':') {
                portable.insert(k.to_owned(), v.to_owned());
            }
        }
    }
    let dst_path = to_dir.join("options.txt");
    let mut merged: BTreeMap<String, String> = fs::read_to_string(&dst_path)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_once(':').map(|(k, v)| (k.to_owned(), v.to_owned())))
        .collect();
    let count = portable.len();
    for (k, v) in portable {
        merged.insert(k, v);
    }
    let out: String = merged
        .into_iter()
        .map(|(k, v)| format!("{k}:{v}\n"))
        .collect();
    atomic_write(&dst_path, out.as_bytes())?;
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::Workspace;

    #[test]
    fn syncs_only_portable_keys_without_clobbering_resource_packs() {
        let ws = Workspace::new();
        let a = ws.path.join("versions/a");
        let b = ws.path.join("versions/b");
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        fs::write(a.join("options.txt"), "fov:1.0\nresourcePacks:[\"a\"]\n").unwrap();
        fs::write(b.join("options.txt"), "fov:0.0\nresourcePacks:[\"b\"]\n").unwrap();
        let cfg = Config {
            game_dir: ws.path.clone(),
            ..Config::default()
        };
        let n = sync_options(&cfg, "a", "b").unwrap();
        assert_eq!(n, 1);
        let dst = fs::read_to_string(b.join("options.txt")).unwrap();
        assert!(dst.contains("fov:1.0"));
        assert!(dst.contains("resourcePacks:[\"b\"]"));
    }
}

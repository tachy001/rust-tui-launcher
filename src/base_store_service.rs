use crate::{
    backend::Backend,
    config::Config,
    download::valid_file_with_control,
    metadata::{safe_path, valid_id},
    storage::atomic_write,
    task::TaskControl,
};
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

pub fn base_dir(root: &Path, mc: &str) -> PathBuf {
    root.join("tui-mc-bases").join(mc)
}

pub fn base_json_path(root: &Path, mc: &str) -> PathBuf {
    base_dir(root, mc).join(format!("{mc}.json"))
}

pub fn base_jar_path(root: &Path, mc: &str) -> PathBuf {
    base_dir(root, mc).join(format!("{mc}.jar"))
}

pub fn loader_cache_path(root: &Path, key: &str) -> PathBuf {
    root.join("tui-mc-bases/loaders")
        .join(format!("{key}.json"))
}

fn is_symlink(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
}

fn is_pure_vanilla_meta(meta: &Value) -> bool {
    if !meta.is_object() {
        return false;
    }
    if meta.get("inheritsFrom").is_some_and(|v| !v.is_null())
        || meta.get("tuiMcBase").is_some_and(|v| !v.is_null())
    {
        return false;
    }
    !meta["libraries"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|lib| lib["name"].as_str())
        .any(|name| {
            name.starts_with("net.fabricmc:")
                || name.starts_with("org.quiltmc:")
                || name.starts_with("net.minecraftforge:")
                || name.starts_with("net.neoforged:")
                || name.starts_with("optifine:")
        })
}

pub fn has_valid_base(root: &Path, mc: &str, control: &TaskControl) -> Result<bool> {
    valid_id(mc)?;
    let json_path = base_json_path(root, mc);
    let jar_path = base_jar_path(root, mc);
    if !json_path.is_file()
        || !jar_path.is_file()
        || is_symlink(&json_path)
        || is_symlink(&jar_path)
    {
        return Ok(false);
    }
    let bytes = match fs::read(&json_path) {
        Ok(b) => b,
        Err(_) => return Ok(false),
    };
    let Ok(meta) = serde_json::from_slice::<Value>(&bytes) else {
        return Ok(false);
    };
    if !is_pure_vanilla_meta(&meta) {
        return Ok(false);
    }
    if let Some(sha1) = meta["downloads"]["client"]["sha1"].as_str() {
        valid_file_with_control(&jar_path, Some(sha1), None, control)
    } else {
        Ok(fs::metadata(&jar_path).is_ok_and(|m| m.len() > 0))
    }
}

pub fn adopt_existing_vanilla_if_present(
    root: &Path,
    mc: &str,
    control: &TaskControl,
) -> Result<bool> {
    valid_id(mc)?;
    if has_valid_base(root, mc, control)? {
        return Ok(true);
    }
    let ver_dir = root.join("versions").join(mc);
    let json_path = ver_dir.join(format!("{mc}.json"));
    let jar_path = ver_dir.join(format!("{mc}.jar"));
    if !json_path.is_file()
        || !jar_path.is_file()
        || is_symlink(&json_path)
        || is_symlink(&jar_path)
    {
        return Ok(false);
    }
    let bytes = fs::read(&json_path)?;
    let Ok(meta) = serde_json::from_slice::<Value>(&bytes) else {
        return Ok(false);
    };
    if !is_pure_vanilla_meta(&meta) {
        return Ok(false);
    }
    if let Some(sha1) = meta["downloads"]["client"]["sha1"].as_str() {
        if !valid_file_with_control(&jar_path, Some(sha1), None, control)? {
            return Ok(false);
        }
    }
    let target_dir = base_dir(root, mc);
    fs::create_dir_all(&target_dir)?;
    let target_jar = base_jar_path(root, mc);
    if !target_jar.exists() && fs::hard_link(&jar_path, &target_jar).is_err() {
        crate::storage::atomic_copy(&target_jar, &mut fs::File::open(&jar_path)?)?;
    }
    atomic_write(&base_json_path(root, mc), &bytes)?;
    Ok(true)
}

pub fn stats(root: &Path) -> (usize, u64) {
    let bases_root = root.join("tui-mc-bases");
    let Ok(rd) = fs::read_dir(&bases_root) else {
        return (0, 0);
    };
    let mut count = 0usize;
    let mut bytes = 0u64;
    for entry in rd.flatten() {
        let name = entry.file_name();
        if name == "loaders" {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            count += 1;
            bytes = bytes.saturating_add(dir_size(&path));
        }
    }
    (count, bytes)
}

fn dir_size(dir: &Path) -> u64 {
    let Ok(rd) = fs::read_dir(dir) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in rd.flatten() {
        let p = entry.path();
        if let Ok(meta) = entry.metadata() {
            if meta.is_file() {
                total = total.saturating_add(meta.len());
            } else if meta.is_dir() {
                total = total.saturating_add(dir_size(&p));
            }
        }
    }
    total
}

fn collect_refs_from_json(path: &Path, refs: &mut HashSet<String>) {
    let Ok(bytes) = fs::read(path) else {
        return;
    };
    let Ok(val) = serde_json::from_slice::<Value>(&bytes) else {
        return;
    };
    for key in ["id", "tuiMcBase", "inheritsFrom", "jar"] {
        if let Some(s) = val[key].as_str() {
            refs.insert(s.to_owned());
        }
    }
}

pub fn prune_unused_bases(config: &Config) -> Result<(usize, u64)> {
    let root = config.root()?;
    let mut refs = HashSet::new();
    if let Ok(rd) = fs::read_dir(root.join("versions")) {
        for entry in rd.flatten() {
            let id = entry.file_name().to_string_lossy().into_owned();
            let json_path = entry.path().join(format!("{id}.json"));
            if json_path.is_file() {
                collect_refs_from_json(&json_path, &mut refs);
            }
        }
    }
    if let Ok(rd) = fs::read_dir(root.join("tui-mc-trash")) {
        for entry in rd.flatten() {
            if let Ok(sub) = fs::read_dir(entry.path()) {
                for f in sub.flatten() {
                    let p = f.path();
                    if p.extension().and_then(|e| e.to_str()) == Some("json") {
                        collect_refs_from_json(&p, &mut refs);
                    }
                }
            }
        }
    }

    let bases_root = root.join("tui-mc-bases");
    let Ok(rd) = fs::read_dir(&bases_root) else {
        return Ok((0, 0));
    };
    let mut removed = 0usize;
    let mut freed = 0u64;
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == "loaders" || refs.contains(&name) {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            let sz = dir_size(&path);
            fs::remove_dir_all(&path)?;
            removed += 1;
            freed = freed.saturating_add(sz);
        }
    }
    Ok((removed, freed))
}

impl Backend {
    /// Ensure a clean, immutable vanilla base `<mc>.json` + `<mc>.jar` exists in `.minecraft/tui-mc-bases/<mc>/`,
    /// along with its vanilla libraries and assets, without polluting `.minecraft/versions/`.
    pub(crate) fn ensure_vanilla_base(&self, config: &Config, game: &str) -> Result<Value> {
        valid_id(game)?;
        let root = config.root()?;
        self.control.check()?;

        if !adopt_existing_vanilla_if_present(&root, game, &self.control)? {
            let jar_path = base_jar_path(&root, game);
            fs::create_dir_all(base_dir(&root, game))?;
            let _lease =
                crate::download_lock::DownloadLease::acquire(&jar_path, &self.control, || {
                    self.log(format!("等待其他任务完成原版底包 {game} 准备…"));
                })?;

            if !has_valid_base(&root, game, &self.control)? {
                let remote = self.remote_version(game)?;
                if remote.sha1.len() != 40 || !remote.sha1.bytes().all(|c| c.is_ascii_hexdigit()) {
                    bail!("版本元数据缺少有效 SHA-1");
                }
                let manifest_path = root
                    .join("tui-mc-install-manifests")
                    .join(format!("{}.json", remote.sha1.to_ascii_lowercase()));
                self.downloader().fetch(&crate::download::Download {
                    url: remote.url.clone(),
                    dest: manifest_path.clone(),
                    sha1: Some(remote.sha1.clone()),
                    size: None,
                    alternatives: vec![],
                })?;
                let bytes = fs::read(&manifest_path)?;
                let profile: Value =
                    serde_json::from_slice(&bytes).context("版本元数据格式错误")?;
                let client_entry = &profile["downloads"]["client"];
                let dl = crate::backend::download_entry_for(client_entry, &jar_path)?;
                self.downloader().fetch(&dl)?;
                atomic_write(&base_json_path(&root, game), &bytes)?;
            }
        }

        let profile: Value = serde_json::from_slice(&fs::read(base_json_path(&root, game))?)
            .context("原版底包元数据格式错误")?;

        if let Some(libs) = profile["libraries"].as_array() {
            let mut downloads = Vec::new();
            for lib in libs {
                if !crate::backend::allowed_lib(lib) {
                    continue;
                }
                for (entry, _) in crate::backend::lib_artifacts(lib)? {
                    let dest = safe_path(
                        &root.join("libraries"),
                        entry["path"].as_str().context("库路径缺失")?,
                    )?;
                    downloads.push(crate::backend::download_entry_for(&entry, &dest)?);
                }
            }
            if !downloads.is_empty() {
                self.downloader()
                    .many(downloads, config.download_threads, "原版依赖库")?;
            }
        }

        let repository = crate::asset_service::AssetRepository::new(&root);
        let downloader = self.downloader();
        let (_, assets) = repository.version_index(&profile, game, &downloader)?;
        repository.prepare(
            &assets,
            crate::asset_service::AssetCheck::Full,
            &downloader,
            config.download_threads,
        )?;
        if let Some(logging) =
            crate::logging_service::LoggingConfiguration::from_metadata(&root, &profile)?
        {
            logging.prepare(&self.downloader())?;
        }
        Ok(profile)
    }

    /// Ensure a playable pure-vanilla instance `versions/<game>/<game>.json` backed by `tui-mc-bases/<game>/`.
    pub(crate) fn ensure_vanilla_instance_from_base(
        &self,
        config: &Config,
        game: &str,
    ) -> Result<()> {
        valid_id(game)?;
        let root = config.root()?;
        self.ensure_vanilla_base(config, game)?;
        let target_json = root
            .join("versions")
            .join(game)
            .join(format!("{game}.json"));
        if !target_json.is_file() {
            let mut mutation = crate::instance_service::InstanceMutation::begin(&root, game)?;
            let profile = json!({
                "id": game,
                "tuiMcBase": game
            });
            self.install_profile_with_session(config, game, profile, &mut mutation)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::Workspace;

    #[test]
    fn adopts_vanilla_and_shares_across_multiple_instances_even_after_trashing_vanilla() {
        let ws = Workspace::new();
        let root = &ws.path;
        let vanilla_dir = root.join("versions/1.21.1");
        fs::create_dir_all(&vanilla_dir).unwrap();
        fs::write(vanilla_dir.join("1.21.1.jar"), b"vanilla-jar-bytes").unwrap();
        fs::write(
            vanilla_dir.join("1.21.1.json"),
            r#"{"id":"1.21.1","mainClass":"net.minecraft.client.main.Main","libraries":[]}"#,
        )
        .unwrap();

        let control = TaskControl::default();
        assert!(adopt_existing_vanilla_if_present(root, "1.21.1", &control).unwrap());
        assert!(has_valid_base(root, "1.21.1", &control).unwrap());

        // Create two Fabric instances and one Forge modpack sharing 1.21.1 base
        for (id, lib) in [
            ("fabric-a", "net.fabricmc:fabric-loader:0.16.0"),
            ("fabric-b", "net.fabricmc:fabric-loader:0.16.5"),
            ("pack-one", "net.minecraftforge:forge:1.21.1-52.0.0"),
        ] {
            let d = root.join("versions").join(id);
            fs::create_dir_all(&d).unwrap();
            fs::write(
                d.join(format!("{id}.json")),
                serde_json::to_vec(&json!({
                    "id": id,
                    "tuiMcBase": "1.21.1",
                    "libraries": [{"name": lib}]
                }))
                .unwrap(),
            )
            .unwrap();
        }

        let config = Config {
            game_dir: root.clone(),
            ..Config::default()
        };
        // Trashing the vanilla instance should succeed because tui-mc-bases/1.21.1 backs all children
        crate::instances::trash(&config, "1.21.1").unwrap();
        assert!(!root.join("versions/1.21.1").exists());

        for id in ["fabric-a", "fabric-b", "pack-one"] {
            let resolved = crate::version::resolve(root, id).unwrap();
            assert_eq!(crate::version::base_mc_version(&resolved), "1.21.1");
            assert_eq!(
                crate::version::client_jar_path(root, &resolved.jar_id),
                base_jar_path(root, "1.21.1")
            );
        }

        // Pruning while children exist must keep 1.21.1 base
        let (removed, _) = prune_unused_bases(&config).unwrap();
        assert_eq!(removed, 0);
        assert!(has_valid_base(root, "1.21.1", &control).unwrap());
    }
}

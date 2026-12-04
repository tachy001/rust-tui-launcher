use crate::{
    backend::Backend,
    config::Config,
    download::Download,
    loader::Loader,
    metadata::{safe_path, valid_id},
    storage::atomic_write,
};
use anyhow::{bail, Context, Result};
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Pack {
    pub(crate) format_version: u32,
    pub(crate) game: String,
    pub(crate) name: String,
    pub(crate) dependencies: BTreeMap<String, String>,
    pub(crate) files: Vec<PackFile>,
    #[serde(skip, default = "modrinth_format")]
    pub(crate) source_format: String,
    #[serde(skip, default = "overrides_default")]
    pub(crate) override_root: String,
    #[serde(skip)]
    pub(crate) curse_files: Vec<crate::curseforge::CurseFile>,
}
fn modrinth_format() -> String {
    "modrinth".into()
}
fn overrides_default() -> String {
    "overrides".into()
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PackFile {
    pub(crate) path: String,
    pub(crate) hashes: BTreeMap<String, String>,
    #[serde(default)]
    pub(crate) env: BTreeMap<String, String>,
    pub(crate) downloads: Vec<String>,
    pub(crate) file_size: u64,
    #[serde(skip)]
    pub(crate) local_source: Option<PathBuf>,
}
pub struct PackSummary {
    pub name: String,
    pub minecraft: String,
    pub files: usize,
    pub format: String,
}
fn read_index(archive: &mut zip::ZipArchive<fs::File>) -> Result<Pack> {
    if archive
        .file_names()
        .any(|name| name == "modrinth.index.json")
    {
        let entry = archive
            .by_name("modrinth.index.json")
            .context("当前支持 Modrinth .mrpack 整合包；缺少 modrinth.index.json")?;
        if entry.size() > 16 * 1024 * 1024 {
            bail!("整合包索引过大");
        }
        let pack: Pack = serde_json::from_reader(entry)?;
        if pack.format_version != 1 || pack.game != "minecraft" {
            bail!("不支持的整合包格式或游戏");
        }
        if !pack.dependencies.contains_key("minecraft") {
            bail!("整合包没有指定 Minecraft 版本");
        }
        return Ok(pack);
    }
    if archive.file_names().any(|name| name == "manifest.json") {
        let entry = archive.by_name("manifest.json")?;
        if entry.size() > 16 * 1024 * 1024 {
            bail!("整合包索引过大");
        }
        return crate::curseforge::normalize(serde_json::from_reader(entry)?);
    }
    let mmc_path = if archive.file_names().any(|name| name == "mmc-pack.json") {
        Some(String::new())
    } else {
        archive.file_names().find_map(|name| {
            if name.ends_with("/mmc-pack.json") && name.matches('/').count() == 1 {
                name.rfind('/').map(|pos| name[..=pos].to_owned())
            } else {
                None
            }
        })
    };
    if let Some(base_prefix) = mmc_path {
        let manifest_name = format!("{base_prefix}mmc-pack.json");
        let val: serde_json::Value = serde_json::from_reader(archive.by_name(&manifest_name)?)?;
        let mut deps = BTreeMap::new();
        for comp in val["components"].as_array().into_iter().flatten() {
            let uid = comp["uid"].as_str().unwrap_or_default();
            let ver = comp["version"]
                .as_str()
                .filter(|s| !s.is_empty())
                .or_else(|| comp["cachedVersion"].as_str().filter(|s| !s.is_empty()))
                .unwrap_or_default();
            if ver.is_empty() {
                continue;
            }
            match uid {
                "net.minecraft" => {
                    deps.insert("minecraft".into(), ver.into());
                }
                "net.fabricmc.fabric-loader" => {
                    deps.insert("fabric-loader".into(), ver.into());
                }
                "org.quiltmc.quilt-loader" => {
                    deps.insert("quilt-loader".into(), ver.into());
                }
                "net.minecraftforge" => {
                    deps.insert("forge".into(), ver.into());
                }
                "net.neoforged" => {
                    deps.insert("neoforge".into(), ver.into());
                }
                _ => {}
            }
        }
        if !deps.contains_key("minecraft") {
            bail!("MultiMC 整合包缺少 net.minecraft 组件");
        }
        let mut pack_name = base_prefix.trim_end_matches('/').to_owned();
        let cfg_name = format!("{base_prefix}instance.cfg");
        if let Ok(cfg_entry) = archive.by_name(&cfg_name) {
            use std::io::Read;
            let mut cfg_text = String::new();
            let _ = cfg_entry.take(256 * 1024).read_to_string(&mut cfg_text);
            for line in cfg_text.lines() {
                let trimmed = line.trim();
                if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('[') {
                    continue;
                }
                if let Some((k, v)) = trimmed.split_once('=') {
                    if k.trim() == "name" && !v.trim().is_empty() {
                        pack_name = v.trim().to_owned();
                        break;
                    }
                }
            }
        }
        if pack_name.is_empty() {
            pack_name = "MultiMC Pack".into();
        }
        let dot_mc = format!("{base_prefix}.minecraft/");
        let plain_mc = format!("{base_prefix}minecraft/");
        let override_root = if archive.file_names().any(|n| n.starts_with(&plain_mc))
            && !archive.file_names().any(|n| n.starts_with(&dot_mc))
        {
            plain_mc.trim_end_matches('/').to_owned()
        } else {
            dot_mc.trim_end_matches('/').to_owned()
        };
        return Ok(Pack {
            format_version: 1,
            game: "minecraft".into(),
            name: pack_name,
            dependencies: deps,
            files: vec![],
            source_format: "multimc".into(),
            override_root,
            curse_files: vec![],
        });
    }
    if archive.file_names().any(|name| name == "mcbbs.packmeta") {
        let entry = archive.by_name("mcbbs.packmeta")?;
        let val: serde_json::Value = serde_json::from_reader(entry)?;
        let mut deps = BTreeMap::new();
        for addon in val["addons"].as_array().into_iter().flatten() {
            let id = addon["id"].as_str().unwrap_or_default();
            let ver = addon["version"].as_str().unwrap_or_default();
            match id {
                "game" => {
                    deps.insert("minecraft".into(), ver.into());
                }
                "fabric" => {
                    deps.insert("fabric-loader".into(), ver.into());
                }
                "forge" => {
                    deps.insert("forge".into(), ver.into());
                }
                "neoforge" => {
                    deps.insert("neoforge".into(), ver.into());
                }
                _ => {}
            }
        }
        if !deps.contains_key("minecraft") {
            bail!("MCBBS 整合包缺少 game 版本");
        }
        return Ok(Pack {
            format_version: 1,
            game: "minecraft".into(),
            name: val["name"].as_str().unwrap_or("MCBBS Pack").into(),
            dependencies: deps,
            files: vec![],
            source_format: "mcbbs".into(),
            override_root: "overrides".into(),
            curse_files: vec![],
        });
    }
    bail!("整合包中没有 Modrinth、CurseForge、MultiMC 或 MCBBS 索引")
}
pub fn inspect(path: &Path) -> Result<PackSummary> {
    let mut archive = zip::ZipArchive::new(fs::File::open(path)?)?;
    let pack = read_index(&mut archive)?;
    let mut files = pack.files.len() + pack.curse_files.len();
    if files == 0 {
        let prefix = format!("{}/", pack.override_root.trim_end_matches('/'));
        files = archive
            .file_names()
            .filter(|name| !name.ends_with('/') && name.starts_with(&prefix))
            .count();
    }
    Ok(PackSummary {
        name: pack.name,
        minecraft: pack.dependencies["minecraft"].clone(),
        files,
        format: pack.source_format,
    })
}
fn generated_id(name: &str) -> String {
    let name = name
        .chars()
        .filter(|c| c.is_alphanumeric() || " -_+".contains(*c))
        .take(50)
        .collect::<String>();
    let name = name.trim_matches([' ', '.']);
    format!("pack-{}", if name.is_empty() { "minecraft" } else { name })
}
pub(crate) fn file_destination(root: &Path, path: &str, id: &str) -> Result<PathBuf> {
    let path = safe_path(root, path)?;
    // Game directories coexist with launch metadata: packs must not replace it.
    let relative = path.strip_prefix(root)?;
    if relative
        .components()
        .any(|component| component.as_os_str() == crate::download_lock::LOCK_DIR)
    {
        bail!("整合包文件与下载锁目录冲突");
    }
    let first = relative
        .components()
        .next()
        .context("空整合包路径")?
        .as_os_str()
        .to_string_lossy();
    if first.eq_ignore_ascii_case(&format!("{id}.json"))
        || first.eq_ignore_ascii_case(&format!("{id}.jar"))
        || first.to_lowercase().starts_with("tui-mc-")
    {
        bail!("整合包文件与启动器元数据冲突");
    }
    Ok(path)
}
#[derive(Clone, Debug)]
pub struct ExportOptions {
    pub pack_name: String,
    pub version_id: String,
    pub include_mods_and_config: bool,
    pub include_scripts_and_datapacks: bool,
    pub include_resource_and_shaders: bool,
    pub include_game_options: bool,
    pub include_disabled_mods: bool,
    pub include_minimaps_and_servers: bool,
}

impl ExportOptions {
    pub fn default_for(name: String) -> Self {
        Self {
            pack_name: name,
            version_id: "1.0.0".into(),
            include_mods_and_config: true,
            include_scripts_and_datapacks: true,
            include_resource_and_shaders: true,
            include_game_options: true,
            include_disabled_mods: false,
            include_minimaps_and_servers: false,
        }
    }

    pub(crate) fn allows_relative(&self, relative: &str) -> bool {
        let norm = relative.replace('\\', "/");
        if norm.starts_with("mods/")
            || norm.starts_with("config/")
            || norm.starts_with("defaultconfigs/")
        {
            if norm.ends_with(".disabled") || norm.ends_with(".old") {
                return self.include_disabled_mods && self.include_mods_and_config;
            }
            return self.include_mods_and_config;
        }
        if norm.starts_with("scripts/")
            || norm.starts_with("kubejs/")
            || norm.starts_with("patchouli_books/")
            || norm.starts_with("fancymenu/")
            || norm.starts_with("schematics/")
        {
            return self.include_scripts_and_datapacks;
        }
        if norm.starts_with("resourcepacks/") || norm.starts_with("shaderpacks/") {
            return self.include_resource_and_shaders;
        }
        if matches!(
            norm.as_str(),
            "options.txt" | "optionsof.txt" | "optionsshaders.txt" | "icon.png"
        ) {
            return self.include_game_options;
        }
        if norm.starts_with("journeymap/")
            || norm.starts_with("xaero/")
            || matches!(norm.as_str(), "servers.dat" | "servers.dat_old")
        {
            return self.include_minimaps_and_servers;
        }
        true
    }
}

impl Backend {
    pub fn export_pack(&self, config: &Config, id: &str, output: &Path) -> Result<()> {
        let name = crate::instances::names(config)
            .remove(id)
            .unwrap_or_else(|| id.into());
        self.export_pack_with_options(config, id, output, &ExportOptions::default_for(name))
    }

    pub fn export_pack_with_options(
        &self,
        config: &Config,
        id: &str,
        output: &Path,
        export_opts: &ExportOptions,
    ) -> Result<()> {
        valid_id(id)?;
        self.control.check()?;
        if output.exists() {
            bail!("导出目标已存在，不会覆盖");
        }
        let root = config.root()?;
        let resolved = crate::version::resolve(&root, id)?;
        let minecraft = crate::version::base_mc_version(&resolved);
        if minecraft.is_empty() {
            bail!("实例版本链为空");
        }
        let mut dependencies = serde_json::Map::new();
        dependencies.insert("minecraft".into(), json!(minecraft));
        let loaders =
            crate::instance_summary_service::detect_all_loaders(&resolved.meta, &minecraft);
        if loaders.len() > 1 {
            bail!("实例包含多个加载器，无法生成标准 Modrinth 整合包");
        }
        if let Some((kind, ver)) = loaders.into_iter().next() {
            let mrpack_key = match kind {
                "fabric" => "fabric-loader",
                "quilt" => "quilt-loader",
                "forge" => "forge",
                "neoforge" => "neoforge",
                _ => kind,
            };
            dependencies.insert(mrpack_key.into(), json!(ver.unwrap_or_default()));
        }
        let game_dir = config.effective(id)?.instance_dir(id)?;
        let files: Vec<_> = crate::instances::data_files(&game_dir, false, &self.control)?
            .into_iter()
            .filter(|(_, rel)| export_opts.allows_relative(rel))
            .collect();
        let mut total_size = 0u64;
        for (source, _) in &files {
            let size = fs::metadata(source)?.len();
            total_size = total_size.saturating_add(size);
            if size > 1024 * 1024 * 1024 || total_size > 4 * 1024 * 1024 * 1024 {
                bail!("导出内容超过整合包导入的大小上限");
            }
        }
        let name = if export_opts.pack_name.trim().is_empty() {
            crate::instances::names(config)
                .remove(id)
                .unwrap_or_else(|| id.into())
        } else {
            export_opts.pack_name.trim().to_owned()
        };
        let version_id = if export_opts.version_id.trim().is_empty() {
            "1.0.0".to_owned()
        } else {
            export_opts.version_id.trim().to_owned()
        };
        let index = json!({"formatVersion":1,"game":"minecraft","versionId":version_id,"name":name,"dependencies":dependencies,"files":[]});
        let parent = output
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        fs::create_dir_all(parent)?;
        let temporary = parent.join(format!(
            ".tui-mc-export-{}-{}.part",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        ));
        let result = (|| -> Result<()> {
            use std::io::Write;
            let file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temporary)?;
            let mut archive = zip::ZipWriter::new(file);
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated)
                .unix_permissions(0o644);
            archive.start_file("modrinth.index.json", options)?;
            archive.write_all(&serde_json::to_vec_pretty(&index)?)?;
            let total = files.len();
            for (i, (source, relative)) in files.into_iter().enumerate() {
                self.control.check()?;
                archive.start_file(format!("overrides/{relative}"), options)?;
                std::io::copy(&mut fs::File::open(source)?, &mut archive)?;
                let _ = self.tx.send(crate::backend::Message::Progress(
                    "整合包导出".into(),
                    i + 1,
                    total,
                ));
            }
            archive.finish()?.sync_all()?;
            self.control.check()?;
            if output.exists() {
                bail!("目标文件已经出现，取消覆盖");
            }
            fs::rename(&temporary, output)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result?;
        self.log(format!("整合包已导出：{}", output.display()));
        Ok(())
    }
    pub fn import_pack(
        &self,
        config: &Config,
        path: &Path,
        requested_id: Option<&str>,
    ) -> Result<String> {
        self.control.check()?;
        let mut archive = zip::ZipArchive::new(fs::File::open(path)?)?;
        let mut pack = read_index(&mut archive)?;
        if !pack.curse_files.is_empty() {
            pack.files = self.resolve_curseforge(config, &pack.curse_files)?;
        }
        let source_hash = crate::pack_state::sha1_file(path, &self.control)?;
        let id = requested_id
            .map(str::to_owned)
            .unwrap_or_else(|| generated_id(&pack.name));
        valid_id(&id)?;
        let root = config.root()?;
        let game_dir = root.join("versions").join(&id);
        if game_dir.exists() {
            let pending = game_dir.join("tui-mc-import-pending.json");
            let resume = fs::read(pending)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
                .is_some_and(|value| {
                    value["source_sha1"] == source_hash
                        || (value.get("source_sha1").is_none()
                            && value["source"] == path.display().to_string())
                });
            if !resume || game_dir.join(format!("{id}.json")).exists() {
                bail!("实例 {id} 已存在，请指定新名称以避免覆盖存档和配置");
            }
            self.log("继续上次未完成的整合包导入");
        }
        let minecraft = &pack.dependencies["minecraft"];
        let mut loaders = pack
            .dependencies
            .iter()
            .filter(|(key, _)| key.as_str() != "minecraft");
        let loader = loaders.next();
        if loaders.next().is_some() {
            bail!("整合包指定了多个加载器");
        }
        if loader.is_some_and(|(name, _)| {
            !matches!(
                name.as_str(),
                "fabric-loader" | "quilt-loader" | "forge" | "neoforge"
            )
        }) {
            bail!("不支持的整合包加载器：{}", loader.unwrap().0);
        }
        // Validate all paths and hashes before installing or extracting anything.
        let mut files = vec![];
        let mut tracked = BTreeMap::new();
        let mut local_files = vec![];
        let mut paths = HashSet::new();
        for file in &pack.files {
            if file.env.get("client").is_some_and(|value| {
                value == "unsupported" || (value == "optional" && !config.optional_pack_files)
            }) {
                continue;
            }
            let dest = file_destination(&game_dir, &file.path, &id)?;
            let key = dest.to_string_lossy().to_lowercase();
            if !paths.insert(key) {
                bail!("整合包存在重复文件路径");
            }
            let hash = file.hashes.get("sha1").context("整合包文件缺少 SHA-1")?;
            if hash.len() != 40 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                bail!("整合包 SHA-1 无效");
            }
            if let Some(source) = &file.local_source {
                tracked.insert(
                    file.path.to_lowercase(),
                    crate::pack_state::TrackedFile {
                        path: file.path.clone(),
                        sha1: hash.clone(),
                        size: file.file_size,
                        urls: vec![],
                        member: None,
                    },
                );
                local_files.push((source.clone(), dest, hash.clone(), file.file_size));
                continue;
            }
            let url = file
                .downloads
                .iter()
                .find(|url| reqwest::Url::parse(url).is_ok_and(|u| u.scheme() == "https"))
                .context("整合包文件没有可用的 HTTPS 下载地址")?;
            tracked.insert(
                file.path.to_lowercase(),
                crate::pack_state::TrackedFile {
                    path: file.path.clone(),
                    sha1: hash.clone(),
                    size: file.file_size,
                    urls: file
                        .downloads
                        .iter()
                        .filter(|url| reqwest::Url::parse(url).is_ok_and(|u| u.scheme() == "https"))
                        .cloned()
                        .collect(),
                    member: None,
                },
            );
            files.push(Download {
                url: url.clone(),
                dest,
                sha1: Some(hash.clone()),
                size: Some(file.file_size),
                alternatives: file
                    .downloads
                    .iter()
                    .filter(|url| url.starts_with("https://"))
                    .cloned()
                    .collect(),
            });
        }
        let mut overrides = vec![];
        let overrides_prefix = format!("{}/", pack.override_root.trim_end_matches('/'));
        let mut total = 0u64;
        for i in 0..archive.len() {
            let entry = archive.by_index(i)?;
            if entry.is_dir() {
                continue;
            }
            let name = entry.name();
            let priority = if name.starts_with("client-overrides/") {
                1
            } else {
                0
            };
            let relative = if let Some(path) = name.strip_prefix("client-overrides/") {
                path
            } else if let Some(path) = name.strip_prefix(&overrides_prefix) {
                path
            } else {
                continue;
            };
            let dest = file_destination(&game_dir, relative, &id)?;
            if entry
                .unix_mode()
                .is_some_and(|mode| mode & 0o170000 == 0o120000)
            {
                bail!("整合包覆盖文件不能是符号链接");
            }
            total = total.saturating_add(entry.size());
            if total > 4 * 1024 * 1024 * 1024 || entry.size() > 1024 * 1024 * 1024 {
                bail!("整合包覆盖文件超出导入大小限制");
            }
            overrides.push((priority, i, dest));
        }
        self.log(format!("导入整合包 {} · Minecraft {minecraft}", pack.name));
        self.ensure_vanilla_base(config, minecraft)?;
        let loader_overlay = if let Some((kind, version)) = loader {
            match kind.as_str() {
                "fabric-loader" => Some(
                    self.fetch_loader_overlay(&root, Loader::Fabric, minecraft, Some(version))?
                        .1,
                ),
                "quilt-loader" => Some(
                    self.fetch_loader_overlay(&root, Loader::Quilt, minecraft, Some(version))?
                        .1,
                ),
                "forge" | "neoforge" => {
                    let fk = if kind == "forge" {
                        crate::forge::ForgeKind::Forge
                    } else {
                        crate::forge::ForgeKind::NeoForge
                    };
                    let mut tmp_cfg = config.clone();
                    tmp_cfg.dual_instance_mode = false;
                    let tmp_id = format!("__tui_mc_pack_tmp_{}", std::process::id());
                    let _ = self.install_forge_into(
                        &tmp_cfg,
                        fk,
                        minecraft,
                        Some(version),
                        Some(&tmp_id),
                    )?;
                    let tmp_json = root
                        .join("versions")
                        .join(&tmp_id)
                        .join(format!("{tmp_id}.json"));
                    let val: serde_json::Value = serde_json::from_slice(&fs::read(&tmp_json)?)?;
                    let _ = fs::remove_dir_all(root.join("versions").join(&tmp_id));
                    Some(val)
                }
                _ => unreachable!(),
            }
        } else {
            None
        };
        let parent = minecraft.clone();
        fs::create_dir_all(&game_dir)?;
        // A manifest marks an incomplete import so failure never looks like a ready instance.
        let pending = game_dir.join("tui-mc-import-pending.json");
        atomic_write(
            &pending,
            &serde_json::to_vec_pretty(
                &json!({"name":pack.name,"parent":parent,"source":path.display().to_string(),"source_sha1":source_hash}),
            )?,
        )?;
        self.downloader()
            .many(files, config.download_threads, "整合包文件")?;
        crate::pack_state::cache_archive(config, path, &source_hash, &self.control)?;
        for (source, dest, hash, size) in local_files {
            self.control.check()?;
            if !crate::download::valid_file(&source, Some(&hash), Some(size))? {
                bail!("手动下载的文件校验失败：{}", source.display());
            }
            let cached = crate::pack_state::cache_local_file(config, &source, &hash)?;
            crate::storage::atomic_copy(&dest, &mut fs::File::open(cached)?)?;
        }
        overrides.sort_by_key(|(priority, _, _)| *priority);
        for (_, index, dest) in overrides {
            self.control.check()?;
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut entry = archive.by_index(index)?;
            crate::storage::atomic_copy(&dest, &mut entry)?;
            let relative = dest
                .strip_prefix(&game_dir)?
                .to_string_lossy()
                .replace('\\', "/");
            tracked.insert(
                relative.to_lowercase(),
                crate::pack_state::TrackedFile {
                    path: relative,
                    sha1: crate::pack_state::sha1_file(&dest, &self.control)?,
                    size: fs::metadata(&dest)?.len(),
                    urls: vec![],
                    member: Some(index),
                },
            );
        }
        crate::pack_state::save(
            config,
            &id,
            source_hash,
            pack.source_format.clone(),
            tracked.into_values().collect(),
        )?;
        let mut profile = if let Some(overlay) = loader_overlay {
            crate::loader_mutation_service::build_base_backed_profile(
                &root, &id, minecraft, overlay,
            )?
        } else {
            json!({"id": id, "tuiMcBase": parent})
        };
        profile["tuiMcIsolated"] = json!(true);
        profile["tuiMcPack"] = json!({"name": pack.name, "format": pack.source_format});
        atomic_write(
            &game_dir.join(format!("{id}.json")),
            &serde_json::to_vec_pretty(&profile)?,
        )?;
        fs::remove_file(pending)?;
        self.log(format!("整合包已就绪：{id}"));
        Ok(id)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn imports_local_pack_and_repairs_without_changing_disabled_mods_or_configuration() {
        use std::io::Write;
        let temp = crate::test_support::Workspace::new();
        let root = temp.path.join("game");
        let base = root.join("versions/base");
        fs::create_dir_all(&base).unwrap();
        fs::create_dir_all(root.join("assets/indexes")).unwrap();
        let control = crate::task::TaskControl::default();
        let mut client = zip::ZipWriter::new(fs::File::create(base.join("base.jar")).unwrap());
        client
            .start_file("META-INF/test", zip::write::SimpleFileOptions::default())
            .unwrap();
        client.write_all(b"fixture-client").unwrap();
        client.finish().unwrap();
        let client_size = fs::metadata(base.join("base.jar")).unwrap().len();
        let index_path = root.join("assets/indexes/base.json");
        fs::write(&index_path, b"{\"objects\":{}}").unwrap();
        let client_hash = crate::pack_state::sha1_file(&base.join("base.jar"), &control).unwrap();
        let index_hash = crate::pack_state::sha1_file(&index_path, &control).unwrap();
        fs::write(base.join("base.json"),json!({"id":"base","libraries":[],"downloads":{"client":{"url":"https://invalid.example/client.jar","sha1":client_hash,"size":client_size}},"assetIndex":{"id":"base","url":"https://invalid.example/index.json","sha1":index_hash,"size":14}}).to_string()).unwrap();
        let source = temp.path.join("example.mrpack");
        let mut archive = zip::ZipWriter::new(fs::File::create(&source).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        for(name,bytes)in[("modrinth.index.json",json!({"formatVersion":1,"game":"minecraft","name":"Example","dependencies":{"minecraft":"base"},"files":[]}).to_string().into_bytes()),("overrides/mods/a.jar",b"original-mod".to_vec()),("overrides/config/settings.json",b"original-config".to_vec())]{archive.start_file(name,options).unwrap();archive.write_all(&bytes).unwrap();}
        archive.finish().unwrap();
        let config = Config {
            game_dir: root.clone(),
            ..Config::default()
        };
        let (tx, _) = std::sync::mpsc::channel();
        let backend = Backend::new(tx).unwrap();
        let id = backend
            .import_pack(&config, &source, Some("test-pack"))
            .unwrap();
        let dir = root.join("versions").join(&id);
        fs::rename(dir.join("mods/a.jar"), dir.join("mods/a.jar.disabled")).unwrap();
        let mod_hash =
            crate::pack_state::sha1_file(&dir.join("mods/a.jar.disabled"), &control).unwrap();
        fs::write(
            dir.join(crate::modrinth::INVENTORY),
            json!({"entries":{"project":{
                "project":"project", "version":"version", "version_number":"1.0",
                "filename":"a.jar", "sha1":mod_hash, "size":b"original-mod".len()
            }}})
            .to_string(),
        )
        .unwrap();
        fs::write(dir.join("mods/a.jar.disabled"), b"bad").unwrap();
        fs::write(dir.join("config/settings.json"), b"user-config").unwrap();
        backend.repair(&config, &id).unwrap();
        assert_eq!(
            fs::read(dir.join("mods/a.jar.disabled")).unwrap(),
            b"original-mod"
        );
        assert!(!dir.join("mods/a.jar").exists());
        assert_eq!(
            fs::read(dir.join("config/settings.json")).unwrap(),
            b"user-config"
        );
        fs::remove_file(dir.join("config/settings.json")).unwrap();
        backend.repair_pack_files(&config, &id).unwrap();
        assert_eq!(
            fs::read(dir.join("config/settings.json")).unwrap(),
            b"original-config"
        );
    }
    #[test]
    fn export_contains_mods_but_excludes_personal_worlds() {
        let root = std::env::temp_dir().join(format!("tui-export-{}", std::process::id()));
        let instance = root.join("versions/base");
        fs::create_dir_all(instance.join("mods")).unwrap();
        fs::create_dir_all(instance.join("saves/world")).unwrap();
        fs::write(
            instance.join("base.json"),
            json!({"id":"base","libraries":[]}).to_string(),
        )
        .unwrap();
        fs::write(instance.join("mods/a.jar"), b"mod").unwrap();
        fs::write(instance.join("saves/world/level.dat"), b"world").unwrap();
        let config = Config {
            game_dir: root.clone(),
            ..Config::default()
        };
        let (tx, _) = std::sync::mpsc::channel();
        let backend = Backend::new(tx).unwrap();
        let output = root.join("pack.mrpack");
        backend.export_pack(&config, "base", &output).unwrap();
        {
            let mut archive = zip::ZipArchive::new(fs::File::open(&output).unwrap()).unwrap();
            assert!(archive.by_name("overrides/mods/a.jar").is_ok());
            assert!(archive.by_name("overrides/saves/world/level.dat").is_err());
            let index: serde_json::Value =
                serde_json::from_reader(archive.by_name("modrinth.index.json").unwrap()).unwrap();
            assert_eq!(index["dependencies"]["minecraft"], "base");
        }
        assert!(backend.export_pack(&config, "base", &output).is_err());
        fs::remove_file(output).unwrap();
        for relative in ["base.json", "mods/a.jar", "saves/world/level.dat"] {
            fs::remove_file(instance.join(relative)).unwrap();
        }
        for dir in ["mods", "saves/world", "saves"] {
            fs::remove_dir(instance.join(dir)).unwrap();
        }
        fs::remove_dir(instance).unwrap();
        fs::remove_dir(root.join("versions")).unwrap();
        fs::remove_dir(root).unwrap();
    }
    #[test]
    fn protects_launch_metadata_and_traversal() {
        let root = Path::new("instance");
        assert!(file_destination(root, "../evil", "test").is_err());
        assert!(file_destination(root, "test.json", "test").is_err());
        assert!(file_destination(root, "tui-mc-import-pending.json", "test").is_err());
        assert!(file_destination(root, "mods/example.jar", "test").is_ok());
    }
    #[test]
    fn pack_names_produce_valid_instance_ids() {
        for name in ["My Modpack!", "中文整合包", "../../oops", ""] {
            valid_id(&generated_id(name)).unwrap();
        }
    }

    #[test]
    fn inspects_nested_prism_multimc_pack_with_cached_version_and_instance_cfg() {
        use std::io::Write;
        let temp = crate::test_support::Workspace::new();
        let source = temp.path.join("prism-pack.zip");
        let mut archive = zip::ZipWriter::new(fs::File::create(&source).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        let mmc_pack = json!({
            "formatVersion": 1,
            "components": [
                { "uid": "net.minecraft", "cachedVersion": "1.21.1" },
                { "uid": "net.fabricmc.fabric-loader", "version": "0.16.9" }
            ]
        })
        .to_string();
        for (name, bytes) in [
            ("MyPrismPack/mmc-pack.json", mmc_pack.into_bytes()),
            (
                "MyPrismPack/instance.cfg",
                b"InstanceType=OneSix\nname=Prism Survival\n".to_vec(),
            ),
            ("MyPrismPack/minecraft/mods/sodium.jar", b"mod".to_vec()),
            ("MyPrismPack/minecraft/options.txt", b"fov:0.5\n".to_vec()),
        ] {
            archive.start_file(name, options).unwrap();
            archive.write_all(&bytes).unwrap();
        }
        archive.finish().unwrap();

        let summary = inspect(&source).unwrap();
        assert_eq!(summary.name, "Prism Survival");
        assert_eq!(summary.minecraft, "1.21.1");
        assert_eq!(summary.format, "multimc");
        assert_eq!(summary.files, 2);
    }
}

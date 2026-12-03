use crate::{config::Config, metadata::valid_id, storage::atomic_write};
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::{fs, path::Path};

pub fn resolve_install_target_id(
    root: &Path,
    dual_mode: bool,
    game: &str,
    default_loader_id: &str,
    explicit_target: Option<&str>,
) -> Result<String> {
    if let Some(target) = explicit_target {
        valid_id(target)?;
        return Ok(target.to_owned());
    }
    if dual_mode {
        valid_id(default_loader_id)?;
        return Ok(default_loader_id.to_owned());
    }
    let game_json = root
        .join("versions")
        .join(game)
        .join(format!("{game}.json"));
    if !game_json.exists() {
        valid_id(game)?;
        return Ok(game.to_owned());
    }
    if !root.join("versions").join(default_loader_id).exists() {
        valid_id(default_loader_id)?;
        return Ok(default_loader_id.to_owned());
    }
    for suffix in 2..=99 {
        let candidate = format!("{default_loader_id}-{suffix}");
        if !root.join("versions").join(&candidate).exists() {
            valid_id(&candidate)?;
            return Ok(candidate);
        }
    }
    bail!("无法为 {default_loader_id} 分配空闲实例 ID，请手动指定名称")
}

/// Build an instance profile backed by `tuiMcBase: game`, preserving existing isolation/modpack flags if mutating in-place.
pub fn build_base_backed_profile(
    root: &Path,
    target_id: &str,
    game: &str,
    mut overlay: Value,
) -> Result<Value> {
    valid_id(target_id)?;
    valid_id(game)?;
    if let Some(obj) = overlay.as_object_mut() {
        obj.remove("inheritsFrom");
        obj.insert("id".into(), json!(target_id));
        obj.insert("tuiMcBase".into(), json!(game));
    }
    let existing_path = root
        .join("versions")
        .join(target_id)
        .join(format!("{target_id}.json"));
    if let Ok(bytes) = fs::read(existing_path) {
        if let Ok(prev) = serde_json::from_slice::<Value>(&bytes) {
            if prev["tuiMcIsolated"] == true {
                overlay["tuiMcIsolated"] = json!(true);
            }
            if prev.get("tuiMcPack").is_some_and(|v| !v.is_null()) {
                overlay["tuiMcPack"] = prev["tuiMcPack"].clone();
            }
        }
    }
    Ok(overlay)
}

/// Strip OptiFine libraries/tweaker arguments or mods/OptiFine*.jar from an instance without removing its Mod Loader.
pub fn remove_optifine_in_place(config: &Config, id: &str) -> Result<String> {
    valid_id(id)?;
    let root = config.root()?;
    let _lease = crate::instance_service::InstanceMutation::begin(&root, id)?;
    let mut removed_any = false;

    if let Ok(inst_dir) = config.effective(id).and_then(|c| c.instance_dir(id)) {
        let mods_dir = inst_dir.join("mods");
        if let Ok(entries) = fs::read_dir(&mods_dir) {
            let to_remove: Vec<String> = entries
                .flatten()
                .filter_map(|e| {
                    let name = e.file_name().to_string_lossy().into_owned();
                    let lower = name.to_ascii_lowercase();
                    if lower.contains("optifine")
                        && (lower.ends_with(".jar") || lower.ends_with(".jar.disabled"))
                    {
                        Some(name)
                    } else {
                        None
                    }
                })
                .collect();
            for fname in to_remove {
                if crate::mods::remove(config, id, &fname).is_ok() {
                    removed_any = true;
                }
            }
        }
    }

    let json_path = root.join("versions").join(id).join(format!("{id}.json"));
    let bytes = fs::read(&json_path).context("读取实例配置文件失败")?;
    let mut profile: Value = serde_json::from_slice(&bytes).context("实例配置文件格式错误")?;
    let resolved = crate::version::resolve(&root, id)?;
    let mc_version = crate::version::base_mc_version(&resolved);
    let (loader, _, optifine_ver) =
        crate::instance_summary_service::detect_components(&resolved.meta, &mc_version);

    let has_profile_of = optifine_ver.is_some()
        || profile
            .get("tuiMcOptiFineVersion")
            .is_some_and(|v| !v.is_null())
        || profile["libraries"].as_array().is_some_and(|libs| {
            libs.iter().any(|l| {
                l["name"]
                    .as_str()
                    .unwrap_or_default()
                    .starts_with("optifine:")
            })
        });

    if has_profile_of {
        let backup = root
            .join("versions")
            .join(id)
            .join(format!("{id}.json.optifine-bak"));
        atomic_write(&backup, &bytes)?;

        if loader == crate::instance_summary_service::LoaderKind::Vanilla {
            if let Some(base_mc) = profile["tuiMcBase"].as_str().map(str::to_owned) {
                let mut clean = json!({
                    "id": id,
                    "tuiMcBase": base_mc,
                });
                if profile["tuiMcIsolated"] == true {
                    clean["tuiMcIsolated"] = json!(true);
                }
                if profile.get("tuiMcPack").is_some_and(|v| !v.is_null()) {
                    clean["tuiMcPack"] = profile["tuiMcPack"].clone();
                }
                atomic_write(&json_path, &serde_json::to_vec_pretty(&clean)?)?;
                return Ok("已卸载 OptiFine 并还原为纯净原版".into());
            }
            if let Some(inherits) = profile["inheritsFrom"].as_str().map(str::to_owned) {
                let parent_path =
                    if crate::base_store_service::base_json_path(&root, &inherits).is_file() {
                        crate::base_store_service::base_json_path(&root, &inherits)
                    } else {
                        root.join("versions")
                            .join(&inherits)
                            .join(format!("{inherits}.json"))
                    };
                if let Ok(parent_bytes) = fs::read(&parent_path) {
                    if let Ok(parent) = serde_json::from_slice::<Value>(&parent_bytes) {
                        profile["mainClass"] = parent["mainClass"].clone();
                    }
                }
            }
        }

        if let Some(libs) = profile["libraries"].as_array_mut() {
            libs.retain(|lib| {
                let name = lib["name"].as_str().unwrap_or_default();
                !name.starts_with("optifine:")
                    && !name.starts_with("net.optifine:")
                    && !name.starts_with("tui.mc:optifine-discovery:")
                    && !(loader == crate::instance_summary_service::LoaderKind::Vanilla
                        && name.starts_with("net.minecraft:launchwrapper:"))
            });
        }
        if let Some(game_args) = profile
            .pointer_mut("/arguments/game")
            .and_then(Value::as_array_mut)
        {
            let mut filtered = Vec::with_capacity(game_args.len());
            let mut skip_next = false;
            for arg in game_args.drain(..) {
                if skip_next {
                    skip_next = false;
                    continue;
                }
                if arg.as_str() == Some("--tweakClass") {
                    skip_next = true;
                    continue;
                }
                if arg.as_str().is_some_and(|s| s.starts_with("optifine.")) {
                    continue;
                }
                filtered.push(arg);
            }
            *game_args = filtered;
        }
        if let Some(jvm_args) = profile
            .pointer_mut("/arguments/jvm")
            .and_then(Value::as_array_mut)
        {
            jvm_args.retain(|arg| {
                !arg.as_str()
                    .unwrap_or_default()
                    .starts_with("-Dtui.optifine.jar=")
            });
        }
        if let Some(obj) = profile.as_object_mut() {
            obj.remove("tuiMcOptiFineVersion");
        }
        atomic_write(&json_path, &serde_json::to_vec_pretty(&profile)?)?;
        removed_any = true;
    }

    if !removed_any {
        bail!("当前实例未安装 OptiFine");
    }
    Ok("已从当前实例卸载 OptiFine".into())
}

/// Strip mod-loader libraries and mainClass override from an instance JSON, reverting to its base Minecraft profile.
pub fn remove_loader_in_place(config: &Config, id: &str) -> Result<String> {
    valid_id(id)?;
    let root = config.root()?;
    let resolved = crate::version::resolve(&root, id)?;
    let mc_version = crate::version::base_mc_version(&resolved);
    let (loader, _, optifine_ver) =
        crate::instance_summary_service::detect_components(&resolved.meta, &mc_version);
    if loader == crate::instance_summary_service::LoaderKind::Vanilla {
        if optifine_ver.is_some() {
            return remove_optifine_in_place(config, id);
        }
        bail!("当前实例没有附加模组加载器，无需卸载");
    }
    let _lease = crate::instance_service::InstanceMutation::begin(&root, id)?;
    let json_path = root.join("versions").join(id).join(format!("{id}.json"));
    let bytes = fs::read(&json_path).context("读取实例配置文件失败")?;
    let mut profile: Value = serde_json::from_slice(&bytes).context("实例配置文件格式错误")?;
    let backup = root
        .join("versions")
        .join(id)
        .join(format!("{id}.json.loader-bak"));
    atomic_write(&backup, &bytes)?;

    if let Some(base_mc) = profile["tuiMcBase"].as_str().map(str::to_owned) {
        let mut clean = json!({
            "id": id,
            "tuiMcBase": base_mc,
        });
        if profile["tuiMcIsolated"] == true {
            clean["tuiMcIsolated"] = json!(true);
        }
        if profile.get("tuiMcPack").is_some_and(|v| !v.is_null()) {
            clean["tuiMcPack"] = profile["tuiMcPack"].clone();
        }
        atomic_write(&json_path, &serde_json::to_vec_pretty(&clean)?)?;
        return Ok("已卸载加载器并无损还原为原版".into());
    }

    let Some(inherits) = profile["inheritsFrom"].as_str().map(str::to_owned) else {
        bail!("当前实例没有附加加载器，无需卸载");
    };
    let parent_path = if crate::base_store_service::base_json_path(&root, &inherits).is_file() {
        crate::base_store_service::base_json_path(&root, &inherits)
    } else {
        root.join("versions")
            .join(&inherits)
            .join(format!("{inherits}.json"))
    };
    if !parent_path.is_file() {
        bail!("缺少基础版本 {inherits}，无法安全回退为原版");
    }
    let parent: Value = serde_json::from_slice(&fs::read(&parent_path)?)?;
    profile["mainClass"] = parent["mainClass"].clone();
    if let Some(libs) = profile["libraries"].as_array_mut() {
        libs.retain(|lib| {
            let name = lib["name"].as_str().unwrap_or_default();
            !name.starts_with("net.fabricmc:")
                && !name.starts_with("org.quiltmc:")
                && !name.starts_with("net.minecraftforge:")
                && !name.starts_with("net.neoforged:")
                && !name.starts_with("optifine:")
        });
    }
    if let Some(obj) = profile.as_object_mut() {
        obj.remove("arguments");
    }
    atomic_write(&json_path, &serde_json::to_vec_pretty(&profile)?)?;
    Ok("已卸载加载器并无损还原为原版".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::Workspace;

    #[test]
    fn removes_loader_libraries_and_restores_vanilla_main_class() {
        let ws = Workspace::new();
        let vanilla = ws.path.join("versions/1.21.1");
        let modded = ws.path.join("versions/my-fabric");
        fs::create_dir_all(&vanilla).unwrap();
        fs::create_dir_all(&modded).unwrap();
        fs::write(
            vanilla.join("1.21.1.json"),
            r#"{"id":"1.21.1","mainClass":"net.minecraft.client.main.Main","libraries":[]}"#,
        )
        .unwrap();
        fs::write(
            modded.join("my-fabric.json"),
            r#"{"id":"my-fabric","inheritsFrom":"1.21.1","mainClass":"net.fabricmc.loader.impl.launch.knot.KnotClient","libraries":[{"name":"net.fabricmc:fabric-loader:0.16.0"}]}"#,
        )
        .unwrap();
        let config = Config {
            game_dir: ws.path.clone(),
            ..Config::default()
        };
        remove_loader_in_place(&config, "my-fabric").unwrap();
        let updated: Value =
            serde_json::from_slice(&fs::read(modded.join("my-fabric.json")).unwrap()).unwrap();
        assert_eq!(updated["mainClass"], "net.minecraft.client.main.Main");
        assert!(updated["libraries"].as_array().unwrap().is_empty());
    }

    #[test]
    fn removes_base_backed_loader_preserving_tui_mc_base() {
        let ws = Workspace::new();
        let base_dir = ws.path.join("tui-mc-bases/26.3");
        let inst_dir = ws.path.join("versions/26.3");
        fs::create_dir_all(&base_dir).unwrap();
        fs::create_dir_all(&inst_dir).unwrap();
        fs::write(
            base_dir.join("26.3.json"),
            r#"{"id":"26.3","mainClass":"net.minecraft.client.main.Main","libraries":[]}"#,
        )
        .unwrap();
        fs::write(base_dir.join("26.3.jar"), b"jar").unwrap();
        fs::write(
            inst_dir.join("26.3.json"),
            r#"{"id":"26.3","tuiMcBase":"26.3","tuiMcIsolated":true,"mainClass":"net.fabricmc.loader.impl.launch.knot.KnotClient","libraries":[{"name":"net.fabricmc:fabric-loader:0.20.1"}]}"#,
        )
        .unwrap();
        let config = Config {
            game_dir: ws.path.clone(),
            ..Config::default()
        };
        remove_loader_in_place(&config, "26.3").unwrap();
        let updated: Value =
            serde_json::from_slice(&fs::read(inst_dir.join("26.3.json")).unwrap()).unwrap();
        assert_eq!(updated["tuiMcBase"], "26.3");
        assert_eq!(updated["tuiMcIsolated"], true);
        assert!(updated.get("libraries").is_none());
    }
}

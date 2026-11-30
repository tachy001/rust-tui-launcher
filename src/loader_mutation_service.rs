#![allow(dead_code)]
use crate::{config::Config, metadata::valid_id, storage::atomic_write};
use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::fs;

/// Strip mod-loader libraries and mainClass override from an instance JSON, reverting to its base Minecraft profile.
pub fn remove_loader_in_place(config: &Config, id: &str) -> Result<()> {
    valid_id(id)?;
    let root = config.root()?;
    let _lease = crate::instance_service::InstanceMutation::begin(&root, id)?;
    let json_path = root.join("versions").join(id).join(format!("{id}.json"));
    let bytes = fs::read(&json_path).context("读取实例配置文件失败")?;
    let mut profile: Value = serde_json::from_slice(&bytes).context("实例配置文件格式错误")?;
    let backup = root
        .join("versions")
        .join(id)
        .join(format!("{id}.json.loader-bak"));
    atomic_write(&backup, &bytes)?;

    let Some(inherits) = profile["inheritsFrom"].as_str().map(str::to_owned) else {
        bail!("当前实例没有继承基础版本，无法卸载附加加载器");
    };
    let parent_path = root
        .join("versions")
        .join(&inherits)
        .join(format!("{inherits}.json"));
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
    Ok(())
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
}

use crate::{config::Config, version};
use serde_json::Value;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoaderKind {
    Vanilla,
    Fabric,
    Quilt,
    Forge,
    NeoForge,
    OptiFine,
    ForgeOptiFine,
}

#[derive(Clone, Debug)]
pub struct InstanceSummary {
    pub mc_version: String,
    pub loader: LoaderKind,
    pub loader_version: Option<String>,
    pub java_major: u64,
    pub pack_name: Option<String>,
    pub force_isolated: bool,
}

impl Default for InstanceSummary {
    fn default() -> Self {
        Self {
            mc_version: String::new(),
            loader: LoaderKind::Vanilla,
            loader_version: None,
            java_major: 8,
            pack_name: None,
            force_isolated: false,
        }
    }
}

pub fn summarize_all(config: &Config, ids: &[String]) -> HashMap<String, InstanceSummary> {
    let Ok(root) = config.root() else {
        return HashMap::new();
    };
    ids.iter()
        .filter_map(|id| summarize(&root, id).map(|s| (id.clone(), s)))
        .collect()
}

pub fn summarize(root: &std::path::Path, id: &str) -> Option<InstanceSummary> {
    let resolved = version::resolve(root, id).ok()?;
    let mc_version = resolved.chain.first().cloned().unwrap_or_default();
    let meta = &resolved.meta;
    let java_major = meta
        .pointer("/javaVersion/majorVersion")
        .and_then(Value::as_u64)
        .unwrap_or(8);
    let pack_name = meta
        .pointer("/tuiMcPack/name")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let force_isolated = meta["tuiMcIsolated"].as_bool().unwrap_or(false);

    let (loader, loader_version) = detect_loader(meta, &mc_version);

    Some(InstanceSummary {
        mc_version,
        loader,
        loader_version,
        java_major,
        pack_name,
        force_isolated,
    })
}

fn detect_loader(meta: &Value, mc_version: &str) -> (LoaderKind, Option<String>) {
    let mut has_forge = None;
    let mut has_neoforge = None;
    let mut has_fabric = None;
    let mut has_quilt = None;
    let mut has_optifine = None;

    for lib in meta["libraries"].as_array().into_iter().flatten() {
        let Some(name) = lib["name"].as_str() else {
            continue;
        };
        let parts: Vec<&str> = name.split(':').collect();
        if parts.len() < 3 {
            continue;
        }
        match (parts[0], parts[1]) {
            ("org.quiltmc", "quilt-loader") => has_quilt = Some(parts[2].to_owned()),
            ("net.fabricmc", "fabric-loader") => has_fabric = Some(parts[2].to_owned()),
            ("net.neoforged", "neoforge" | "forge") => has_neoforge = Some(parts[2].to_owned()),
            ("net.minecraftforge", "forge" | "minecraftforge") => {
                let ver = parts[2]
                    .strip_prefix(&format!("{mc_version}-"))
                    .unwrap_or(parts[2])
                    .to_owned();
                has_forge = Some(ver);
            }
            ("optifine", "OptiFine") => {
                let ver = parts[2]
                    .split("-tui.")
                    .next()
                    .unwrap_or(parts[2])
                    .strip_prefix(&format!("{mc_version}_"))
                    .unwrap_or(parts[2])
                    .to_owned();
                has_optifine = Some(ver);
            }
            _ => {}
        }
    }

    if let Some(ver) = has_quilt {
        return (LoaderKind::Quilt, Some(ver));
    }
    if let Some(ver) = has_fabric {
        return (LoaderKind::Fabric, Some(ver));
    }
    if let Some(ver) = has_neoforge {
        return (LoaderKind::NeoForge, Some(ver));
    }
    if let Some(forge_ver) = has_forge {
        if has_optifine.is_some() {
            return (LoaderKind::ForgeOptiFine, Some(forge_ver));
        }
        return (LoaderKind::Forge, Some(forge_ver));
    }
    if let Some(of_ver) = has_optifine {
        return (LoaderKind::OptiFine, Some(of_ver));
    }
    (LoaderKind::Vanilla, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn detects_loaders_from_metadata_independent_of_instance_id() {
        let temp = crate::test_support::Workspace::new();
        let root = &temp.path;
        let base = root.join("versions/1.21.1");
        let custom = root.join("versions/my-survival-pack");
        std::fs::create_dir_all(&base).unwrap();
        std::fs::create_dir_all(&custom).unwrap();
        std::fs::write(
            base.join("1.21.1.json"),
            json!({
                "id": "1.21.1",
                "mainClass": "net.minecraft.client.main.Main",
                "javaVersion": {"majorVersion": 21},
                "libraries": []
            })
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            custom.join("my-survival-pack.json"),
            json!({
                "id": "my-survival-pack",
                "inheritsFrom": "1.21.1",
                "tuiMcIsolated": true,
                "tuiMcPack": {"name": "Survival"},
                "libraries": [{"name": "net.fabricmc:fabric-loader:0.16.10"}]
            })
            .to_string(),
        )
        .unwrap();

        let summary = summarize(root, "my-survival-pack").unwrap();
        assert_eq!(summary.mc_version, "1.21.1");
        assert_eq!(summary.loader, LoaderKind::Fabric);
        assert_eq!(summary.loader_version.as_deref(), Some("0.16.10"));
        assert_eq!(summary.java_major, 21);
        assert_eq!(summary.pack_name.as_deref(), Some("Survival"));
        assert!(summary.force_isolated);
    }
}

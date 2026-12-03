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
}

#[derive(Clone, Debug)]
pub struct InstanceSummary {
    pub mc_version: String,
    pub loader: LoaderKind,
    pub loader_version: Option<String>,
    pub optifine_version: Option<String>,
    pub fabric_api_version: Option<String>,
    pub optifabric_version: Option<String>,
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
            optifine_version: None,
            fabric_api_version: None,
            optifabric_version: None,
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
        .filter_map(|id| {
            let mut summary = summarize(&root, id)?;
            if let Ok(inst_dir) = config.effective(id).and_then(|c| c.instance_path(id)) {
                let mods_dir = inst_dir.join("mods");
                if summary.optifine_version.is_none() {
                    summary.optifine_version = scan_mods_optifine(&mods_dir, &summary.mc_version);
                }
                if summary.fabric_api_version.is_none() || summary.optifabric_version.is_none() {
                    let (fapi, ofab) = scan_mods_addons(&mods_dir);
                    if summary.fabric_api_version.is_none() {
                        summary.fabric_api_version = fapi;
                    }
                    if summary.optifabric_version.is_none() {
                        summary.optifabric_version = ofab;
                    }
                }
            }
            Some((id.clone(), summary))
        })
        .collect()
}

pub fn summarize(root: &std::path::Path, id: &str) -> Option<InstanceSummary> {
    let resolved = version::resolve(root, id).ok()?;
    let mc_version = version::base_mc_version(&resolved);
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

    let (loader, loader_version, mut optifine_version) = detect_components(meta, &mc_version);
    let mods_dir = root.join("versions").join(id).join("mods");
    if optifine_version.is_none() {
        optifine_version = scan_mods_optifine(&mods_dir, &mc_version);
    }
    let (fabric_api_version, optifabric_version) = scan_mods_addons(&mods_dir);

    Some(InstanceSummary {
        mc_version,
        loader,
        loader_version,
        optifine_version,
        fabric_api_version,
        optifabric_version,
        java_major,
        pack_name,
        force_isolated,
    })
}

fn game_arg_after<'a>(meta: &'a Value, flag: &str) -> Option<&'a str> {
    if let Some(args) = meta.pointer("/arguments/game").and_then(Value::as_array) {
        let mut iter = args.iter().filter_map(Value::as_str);
        while let Some(arg) = iter.next() {
            if arg == flag {
                if let Some(next) = iter.next() {
                    if !next.starts_with('-') {
                        return Some(next);
                    }
                }
            } else if let Some(rest) = arg
                .strip_prefix(flag)
                .and_then(|s| s.strip_prefix('='))
                .filter(|s| !s.is_empty())
            {
                return Some(rest);
            }
        }
    }
    if let Some(legacy) = meta["minecraftArguments"].as_str() {
        let mut iter = legacy.split_whitespace();
        while let Some(arg) = iter.next() {
            if arg == flag {
                if let Some(next) = iter.next() {
                    if !next.starts_with('-') {
                        return Some(next);
                    }
                }
            } else if let Some(rest) = arg
                .strip_prefix(flag)
                .and_then(|s| s.strip_prefix('='))
                .filter(|s| !s.is_empty())
            {
                return Some(rest);
            }
        }
    }
    None
}

fn strip_mc_from_forge_ver(ver: &str, mc_version: &str) -> String {
    let trimmed = if !mc_version.is_empty() {
        ver.strip_prefix(&format!("{mc_version}-")).unwrap_or(ver)
    } else {
        ver
    };
    if !mc_version.is_empty() {
        trimmed
            .strip_suffix(&format!("-{mc_version}"))
            .unwrap_or(trimmed)
            .to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn scan_mods_optifine(mods_dir: &std::path::Path, mc_version: &str) -> Option<String> {
    let entries = std::fs::read_dir(mods_dir).ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let lower = name.to_ascii_lowercase();
        if !lower.ends_with(".jar") || !lower.contains("optifine") {
            continue;
        }
        if let Ok(info) = crate::optifine_archive::OptiFineArchive::inspect(
            &entry.path(),
            &crate::task::TaskControl::default(),
        ) {
            return Some(info.identity.version());
        }
        let stem = name.strip_suffix(".jar").unwrap_or(&name);
        let stripped = stem
            .strip_prefix("Preview_")
            .unwrap_or(stem)
            .strip_prefix("OptiFine_")
            .unwrap_or(stem);
        let ver = if !mc_version.is_empty() {
            stripped
                .strip_prefix(&format!("{mc_version}_"))
                .unwrap_or(stripped)
        } else {
            stripped
        };
        return Some(ver.to_owned());
    }
    None
}

pub(crate) fn scan_mods_addons(mods_dir: &std::path::Path) -> (Option<String>, Option<String>) {
    let mut fabric_api = None;
    let mut optifabric = None;
    let Ok(entries) = std::fs::read_dir(mods_dir) else {
        return (None, None);
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let lower = name.to_ascii_lowercase();
        if !lower.ends_with(".jar") {
            continue;
        }
        let is_fapi = lower.contains("fabric-api")
            || lower.contains("fabric_api")
            || lower.contains("quilted_fabric_api")
            || lower.contains("qfapi");
        let is_ofab = lower.contains("optifabric");
        if !is_fapi && !is_ofab {
            continue;
        }
        let ver = crate::mod_metadata_service::inspect(&entry.path())
            .map(|m| m.version)
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| {
                name.strip_suffix(".jar")
                    .unwrap_or(&name)
                    .split('-')
                    .skip(1)
                    .collect::<Vec<_>>()
                    .join("-")
            });
        let ver = if ver.is_empty() {
            "已安装".to_owned()
        } else {
            ver
        };
        if is_fapi && fabric_api.is_none() {
            fabric_api = Some(ver);
        } else if is_ofab && optifabric.is_none() {
            optifabric = Some(ver);
        }
    }
    (fabric_api, optifabric)
}

pub fn detect_all_loaders(meta: &Value, mc_version: &str) -> Vec<(&'static str, Option<String>)> {
    let mut quilt_ver = None;
    let mut fabric_ver = None;
    let mut has_neoforge_lib = false;
    let mut neoforge_lib_ver = None;
    let mut neoforge_fml_ver = None;
    let mut has_forge_lib = false;
    let mut forge_lib_ver = None;

    for lib in meta["libraries"].as_array().into_iter().flatten() {
        if !crate::metadata::allowed(lib) {
            continue;
        }
        let Some(name) = lib["name"].as_str() else {
            continue;
        };
        let parts: Vec<&str> = name.split(':').collect();
        if parts.len() < 3 {
            continue;
        }
        let (group, artifact, ver) = (parts[0], parts[1], parts[2]);
        if group == "org.quiltmc" && artifact == "quilt-loader" {
            quilt_ver = Some(ver.to_owned());
        } else if group == "net.fabricmc" && artifact == "fabric-loader" {
            fabric_ver = Some(ver.to_owned());
        } else if group == "net.neoforged" || group.starts_with("net.neoforged.") {
            has_neoforge_lib = true;
            if group == "net.neoforged" && matches!(artifact, "neoforge" | "forge") {
                neoforge_lib_ver = Some(strip_mc_from_forge_ver(ver, mc_version));
            } else {
                neoforge_fml_ver.get_or_insert_with(|| ver.to_owned());
            }
        } else if group == "net.minecraftforge"
            && matches!(
                artifact,
                "forge"
                    | "minecraftforge"
                    | "fmlloader"
                    | "fmlcore"
                    | "bootstrap"
                    | "javafmllanguage"
            )
        {
            has_forge_lib = true;
            let cleaned = strip_mc_from_forge_ver(ver, mc_version);
            if matches!(artifact, "forge" | "minecraftforge" | "fmlloader") {
                forge_lib_ver = Some(cleaned);
            } else {
                forge_lib_ver.get_or_insert(cleaned);
            }
        }
    }

    let main_class = meta["mainClass"].as_str().unwrap_or_default();
    let fml_neo_arg = game_arg_after(meta, "--fml.neoForgeVersion");
    let fml_forge_arg = game_arg_after(meta, "--fml.forgeVersion");

    let is_neoforge = has_neoforge_lib
        || main_class == "net.neoforged.fml.startup.Client"
        || fml_neo_arg.is_some();
    let is_forge = !is_neoforge
        && (has_forge_lib
            || main_class == "net.minecraftforge.bootstrap.ForgeBootstrap"
            || fml_forge_arg.is_some());

    let mut out = Vec::new();
    if let Some(ver) = quilt_ver {
        out.push(("quilt", Some(ver)));
    }
    if let Some(ver) = fabric_ver {
        out.push(("fabric", Some(ver)));
    }
    if is_neoforge {
        let ver = fml_neo_arg
            .map(str::to_owned)
            .or(neoforge_lib_ver)
            .or_else(|| fml_forge_arg.map(str::to_owned))
            .or(neoforge_fml_ver);
        out.push(("neoforge", ver));
    }
    if is_forge {
        let ver = fml_forge_arg.map(str::to_owned).or(forge_lib_ver);
        out.push(("forge", ver));
    }
    out
}

pub fn detect_components(
    meta: &Value,
    mc_version: &str,
) -> (LoaderKind, Option<String>, Option<String>) {
    let mut optifine_ver = None;
    for lib in meta["libraries"].as_array().into_iter().flatten() {
        if !crate::metadata::allowed(lib) {
            continue;
        }
        let Some(name) = lib["name"].as_str() else {
            continue;
        };
        let parts: Vec<&str> = name.split(':').collect();
        if parts.len() < 3 {
            continue;
        }
        if matches!(parts[0], "optifine" | "net.optifine") && parts[1] != "launchwrapper" {
            let base = parts[2].split("-tui.").next().unwrap_or(parts[2]);
            let ver = if !mc_version.is_empty() {
                base.strip_prefix(&format!("{mc_version}_")).unwrap_or(base)
            } else {
                base
            };
            optifine_ver = Some(ver.to_owned());
        }
    }
    if optifine_ver.is_none() {
        if let Some(raw) = meta["tuiMcOptiFineVersion"].as_str() {
            let ver = if !mc_version.is_empty() {
                raw.strip_prefix(&format!("{mc_version}_")).unwrap_or(raw)
            } else {
                raw
            };
            optifine_ver = Some(ver.to_owned());
        }
    }

    let loaders = detect_all_loaders(meta, mc_version);
    if let Some((kind, ver)) = loaders.into_iter().next() {
        let loader = match kind {
            "quilt" => LoaderKind::Quilt,
            "fabric" => LoaderKind::Fabric,
            "neoforge" => LoaderKind::NeoForge,
            "forge" => LoaderKind::Forge,
            _ => LoaderKind::Vanilla,
        };
        return (loader, ver, optifine_ver);
    }
    (LoaderKind::Vanilla, None, optifine_ver)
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

    #[test]
    fn detects_modern_neoforge_forge_and_orthogonal_optifine() {
        let neo_meta = json!({
            "mainClass": "cpw.mods.bootstraplauncher.BootstrapLauncher",
            "libraries": [{"name": "net.neoforged.fancymodloader:loader:4.0.6"}],
            "arguments": {"game": ["--fml.neoForgeVersion", "21.1.72"]}
        });
        assert_eq!(
            detect_components(&neo_meta, "1.21.1"),
            (LoaderKind::NeoForge, Some("21.1.72".into()), None)
        );

        let forge_meta = json!({
            "mainClass": "net.minecraftforge.bootstrap.ForgeBootstrap",
            "libraries": [{"name": "net.minecraftforge:fmlloader:1.20.4-49.0.30"}],
            "arguments": {"game": ["--fml.forgeVersion", "49.0.30"]}
        });
        assert_eq!(
            detect_components(&forge_meta, "1.20.4"),
            (LoaderKind::Forge, Some("49.0.30".into()), None)
        );

        let fabric_of_meta = json!({
            "mainClass": "net.fabricmc.loader.impl.launch.knot.KnotClient",
            "libraries": [
                {"name": "net.fabricmc:fabric-loader:0.16.10"},
                {"name": "optifine:OptiFine:1.20.1_HD_U_I6-tui.abc.def"}
            ]
        });
        assert_eq!(
            detect_components(&fabric_of_meta, "1.20.1"),
            (
                LoaderKind::Fabric,
                Some("0.16.10".into()),
                Some("HD_U_I6".into())
            )
        );
    }
}

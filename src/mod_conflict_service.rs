use crate::{
    config::Config,
    instance_summary_service::{self, LoaderKind},
    mods, version,
};
use anyhow::{bail, Result};
use std::collections::HashMap;

pub fn audit_instance(config: &Config, id: &str) -> Result<String> {
    let summary = instance_summary_service::summarize(&config.root()?, id).unwrap_or_default();
    let all_mods = mods::list(config, id)?;
    let enabled: Vec<_> = all_mods.into_iter().filter(|m| m.enabled).collect();
    let mut issues = Vec::new();

    // 1. Duplicate Mod ID detection
    let mut by_id: HashMap<String, Vec<String>> = HashMap::new();
    for entry in &enabled {
        if let Some(meta) = &entry.metadata {
            if !meta.id.is_empty() {
                let ver = if meta.version.is_empty() {
                    "?".to_owned()
                } else {
                    meta.version.clone()
                };
                by_id
                    .entry(meta.id.to_ascii_lowercase())
                    .or_default()
                    .push(format!("{} ({})", entry.filename, ver));
            }
        }
    }
    let mut dupes: Vec<_> = by_id.into_iter().filter(|(_, v)| v.len() > 1).collect();
    dupes.sort_by(|a, b| a.0.cmp(&b.0));
    for (mod_id, files) in dupes {
        issues.push(format!("重复 Mod ID「{mod_id}」：{}", files.join(" / ")));
    }

    // 2. Cross-loader mismatch detection (respecting multi-loader JARs & HMCL compatibility rules)
    let has_connector = enabled.iter().any(|e| {
        e.filename.to_ascii_lowercase().contains("connector")
            || e.metadata
                .as_ref()
                .is_some_and(|m| m.id.to_ascii_lowercase().contains("connector"))
    });
    let has_kilt = enabled.iter().any(|e| {
        e.metadata
            .as_ref()
            .is_some_and(|m| m.id.eq_ignore_ascii_case("kilt"))
    });
    let supports = |meta: &crate::mod_metadata_service::ModMetadata, expected: &[&str]| -> bool {
        expected.contains(&meta.loader.as_str())
            || meta
                .supported_loaders
                .iter()
                .any(|l| expected.contains(&l.as_str()))
    };
    match summary.loader {
        LoaderKind::Fabric | LoaderKind::Quilt if !has_kilt => {
            for entry in &enabled {
                if let Some(meta) = &entry.metadata {
                    if !supports(meta, &["Fabric", "Quilt"])
                        && matches!(meta.loader.as_str(), "Forge" | "NeoForge")
                    {
                        issues.push(format!(
                            "加载器不匹配：{} 为 {} Mod，当前实例为 {:?}",
                            entry.filename, meta.loader, summary.loader
                        ));
                    }
                }
            }
        }
        LoaderKind::Forge if !has_connector => {
            for entry in &enabled {
                if let Some(meta) = &entry.metadata {
                    if !supports(meta, &["Forge"])
                        && matches!(meta.loader.as_str(), "Fabric" | "Quilt")
                    {
                        issues.push(format!(
                            "加载器不匹配：{} 为 {} Mod，当前实例为 {:?}",
                            entry.filename, meta.loader, summary.loader
                        ));
                    }
                }
            }
        }
        LoaderKind::NeoForge if !has_connector => {
            let allow_forge = summary.mc_version == "1.20.1";
            for entry in &enabled {
                if let Some(meta) = &entry.metadata {
                    let ok = if allow_forge {
                        supports(meta, &["NeoForge", "Forge"])
                    } else {
                        supports(meta, &["NeoForge"])
                    };
                    if !ok && matches!(meta.loader.as_str(), "Fabric" | "Quilt") {
                        issues.push(format!(
                            "加载器不匹配：{} 为 {} Mod，当前实例为 {:?}",
                            entry.filename, meta.loader, summary.loader
                        ));
                    }
                }
            }
        }
        LoaderKind::Vanilla | LoaderKind::OptiFine if !enabled.is_empty() => {
            issues.push(format!(
                "当前实例为原版/OptiFine，但 mods/ 中有 {} 个启用 Mod（不会加载）",
                enabled.len()
            ));
        }
        _ => {}
    }

    // 2.5 ModAdviser known conflict hints
    let has_id = |target: &str| {
        enabled.iter().any(|e| {
            e.metadata
                .as_ref()
                .is_some_and(|m| m.id.eq_ignore_ascii_case(target))
                || e.filename.to_ascii_lowercase().contains(target)
        })
    };
    if has_id("sodium") && has_id("optifine") {
        issues.push("已知冲突：Sodium 与 OptiFine 不兼容，请移除其中一个".into());
    }
    if has_id("embeddium") && has_id("rubidium") {
        issues.push("已知冲突：Embeddium 与 Rubidium 功能重复且互斥，请仅保留一个".into());
    }

    // 3. Fabric semver dependency check when fabric-loader is present
    if let Ok(resolved) = version::resolve(&config.root()?, id) {
        let builtins = crate::fabric_check::builtins(&resolved.meta, &summary.mc_version, None);
        if builtins.contains_key("fabricloader") {
            if let Ok(paths) = crate::fabric_check::active_paths(config, id) {
                if let Err(err) = crate::fabric_check::audit(&paths, &builtins) {
                    issues.push(format!("{err:#}"));
                }
            }
        }
    }

    if !issues.is_empty() {
        bail!("{}", issues.join("\n"));
    }
    Ok(tformat!(
        "Mod 冲突与依赖检查通过（共检查 {} 个启用 Mod）",
        enabled.len()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Write};

    fn write_mod_jar(path: &std::path::Path, entry: &str, content: &[u8]) {
        let file = fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        zip.start_file(entry, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(content).unwrap();
        zip.finish().unwrap();
    }

    #[test]
    fn detects_duplicate_mod_ids_and_loader_mismatch() {
        let ws = crate::test_support::Workspace::new();
        let ver_dir = ws.path.join("versions/neoforge-1.21.1");
        let mods_dir = ver_dir.join("mods");
        fs::create_dir_all(&mods_dir).unwrap();
        fs::write(
            ver_dir.join("neoforge-1.21.1.json"),
            r#"{"id":"neoforge-1.21.1","mainClass":"cpw.mods.bootstraplauncher.BootstrapLauncher","libraries":[{"name":"net.neoforged:neoforge:21.1.1"}]}"#,
        )
        .unwrap();

        write_mod_jar(
            &mods_dir.join("jei-1.jar"),
            "META-INF/neoforge.mods.toml",
            b"[[mods]]\nmodId=\"jei\"\nversion=\"1.0\"\ndisplayName=\"JEI\"\n",
        );
        write_mod_jar(
            &mods_dir.join("jei-2.jar"),
            "META-INF/neoforge.mods.toml",
            b"[[mods]]\nmodId=\"jei\"\nversion=\"2.0\"\ndisplayName=\"JEI\"\n",
        );
        write_mod_jar(
            &mods_dir.join("sodium.jar"),
            "fabric.mod.json",
            br#"{"id":"sodium","name":"Sodium","version":"0.5.8"}"#,
        );

        let config = Config {
            game_dir: ws.path.clone(),
            isolated: true,
            ..Config::default()
        };
        let err = audit_instance(&config, "neoforge-1.21.1").unwrap_err();
        let msg = format!("{err:#}");
        assert!(msg.contains("重复 Mod ID「jei」"));
        assert!(msg.contains("加载器不匹配：sodium.jar"));
    }
}

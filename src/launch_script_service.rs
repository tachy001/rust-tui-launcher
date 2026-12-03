use crate::{config::Config, metadata::valid_id, storage::atomic_write};
use anyhow::{bail, Context, Result};
use std::path::Path;

pub fn export_launch_script(config: &Config, id: &str, output: &Path) -> Result<()> {
    valid_id(id)?;
    let eff = config.effective(id)?;
    let game_dir = eff.instance_dir(id)?;
    let ext = output
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !matches!(ext.as_str(), "bat" | "cmd" | "ps1" | "sh") {
        bail!("脚本扩展名应为 .bat、.ps1 或 .sh");
    }
    if output.exists() {
        bail!("导出目标已存在，不会覆盖：{}", output.display());
    }

    let content = if let Ok(root) = eff.root() {
        if let Ok(resolved) = crate::version::resolve(&root, id) {
            let jar = crate::version::client_jar_path(&root, &resolved.jar_id);
            let sep = if ext == "sh" { ":" } else { ";" };
            let mut cp_entries: Vec<String> = resolved.meta["libraries"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|lib| crate::metadata::allowed(lib))
                .filter_map(|lib| lib["name"].as_str())
                .filter_map(|name| crate::version::maven_path(name).ok())
                .map(|rel| root.join("libraries").join(rel).display().to_string())
                .collect();
            cp_entries.push(jar.display().to_string());
            let classpath = cp_entries.join(sep);
            let main_class = resolved.meta["mainClass"]
                .as_str()
                .unwrap_or("net.minecraft.client.main.Main");
            let assets_dir = root.join("assets").display().to_string();
            let asset_index = resolved.meta["assetIndex"]["id"]
                .as_str()
                .or_else(|| resolved.meta["assets"].as_str())
                .unwrap_or("legacy");
            let java_bin = if eff.java == "auto" {
                "java".to_owned()
            } else {
                eff.java.clone()
            };
            let mem = eff.memory_mb;
            let user = &eff.username;
            match ext.as_str() {
                "bat" | "cmd" => format!(
                    "@echo off\r\nset INST_ID={id}\r\nset INST_DIR={}\r\ncd /d \"{}\"\r\n\"{java_bin}\" -Xmx{mem}M -cp \"{classpath}\" {main_class} --username \"{user}\" --version \"{id}\" --gameDir \"{}\" --assetsDir \"{assets_dir}\" --assetIndex \"{asset_index}\" --accessToken 0 --userType legacy\r\n",
                    game_dir.display(),
                    game_dir.display(),
                    game_dir.display()
                ),
                "ps1" => format!(
                    "$env:INST_ID = '{id}'\n$env:INST_DIR = '{}'\nSet-Location '{}'\n& '{java_bin}' '-Xmx{mem}M' '-cp' '{classpath}' '{main_class}' '--username' '{user}' '--version' '{id}' '--gameDir' '{}' '--assetsDir' '{assets_dir}' '--assetIndex' '{asset_index}' '--accessToken' '0' '--userType' 'legacy'\n",
                    game_dir.display(),
                    game_dir.display(),
                    game_dir.display()
                ),
                "sh" => format!(
                    "#!/usr/bin/env sh\nexport INST_ID=\"{id}\"\nexport INST_DIR=\"{}\"\ncd \"{}\" || exit 1\nexec \"{java_bin}\" -Xmx{mem}M -cp \"{classpath}\" {main_class} --username \"{user}\" --version \"{id}\" --gameDir \"{}\" --assetsDir \"{assets_dir}\" --assetIndex \"{asset_index}\" --accessToken 0 --userType legacy\n",
                    game_dir.display(),
                    game_dir.display(),
                    game_dir.display()
                ),
                _ => unreachable!(),
            }
        } else {
            fallback_wrapper_script(&eff, id, &game_dir, &ext)
        }
    } else {
        fallback_wrapper_script(&eff, id, &game_dir, &ext)
    };
    atomic_write(output, content.as_bytes()).context("写入启动脚本失败")
}

fn fallback_wrapper_script(eff: &Config, id: &str, game_dir: &Path, ext: &str) -> String {
    let exe = std::env::current_exe()
        .unwrap_or_else(|_| "tui-launcher".into())
        .display()
        .to_string();
    match ext {
        "bat" | "cmd" => format!(
            "@echo off\r\nset INST_ID={id}\r\nset INST_DIR={}\r\necho Launching {id}...\r\n\"{exe}\" launch {id} --game-dir \"{}\"\r\n",
            game_dir.display(),
            eff.game_dir.display()
        ),
        "ps1" => format!(
            "$env:INST_ID = '{}'\n$env:INST_DIR = '{}'\n& '{exe}' launch '{}' --game-dir '{}'\n",
            id,
            game_dir.display(),
            id,
            eff.game_dir.display()
        ),
        _ => format!(
            "#!/usr/bin/env sh\nexport INST_ID=\"{id}\"\nexport INST_DIR=\"{}\"\nexec \"{exe}\" launch \"{id}\" --game-dir \"{}\"\n",
            game_dir.display(),
            eff.game_dir.display()
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::Workspace;

    #[test]
    fn exports_sh_and_bat_launch_scripts() {
        let ws = Workspace::new();
        let cfg = Config {
            game_dir: ws.path.clone(),
            ..Config::default()
        };
        let sh = ws.path.join("launch.sh");
        export_launch_script(&cfg, "1.21.1", &sh).unwrap();
        let text = std::fs::read_to_string(&sh).unwrap();
        assert!(text.contains("export INST_ID=\"1.21.1\""));
    }

    #[test]
    fn exports_standalone_java_script_when_instance_is_installed() {
        let ws = Workspace::new();
        let ver = ws.path.join("versions/1.21.1");
        std::fs::create_dir_all(&ver).unwrap();
        std::fs::write(
            ver.join("1.21.1.json"),
            r#"{"id":"1.21.1","mainClass":"net.minecraft.client.main.Main","assetIndex":{"id":"1.21"},"libraries":[{"name":"com.mojang:brigadier:1.0.18"}]}"#,
        )
        .unwrap();
        std::fs::write(ver.join("1.21.1.jar"), b"jar").unwrap();
        let cfg = Config {
            game_dir: ws.path.clone(),
            ..Config::default()
        };
        let bat = ws.path.join("launch.bat");
        export_launch_script(&cfg, "1.21.1", &bat).unwrap();
        let text = std::fs::read_to_string(&bat).unwrap();
        assert!(text.contains("net.minecraft.client.main.Main"));
        assert!(text.contains("-Xmx2048M"));
        assert!(text.contains("1.21.1.jar"));
    }
}

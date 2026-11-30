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
    let content = match ext.as_str() {
        "bat" | "cmd" => format!(
            "@echo off\r\nset INST_ID={id}\r\nset INST_DIR={}\r\necho Launching {id}...\r\n\"{}\" launch {id} --game-dir \"{}\"\r\n",
            game_dir.display(),
            std::env::current_exe()
                .unwrap_or_else(|_| "tui-launcher".into())
                .display(),
            eff.game_dir.display()
        ),
        "ps1" => format!(
            "$env:INST_ID = '{}'\n$env:INST_DIR = '{}'\n& '{}' launch '{}' --game-dir '{}'\n",
            id,
            game_dir.display(),
            std::env::current_exe()
                .unwrap_or_else(|_| "tui-launcher".into())
                .display(),
            id,
            eff.game_dir.display()
        ),
        "sh" => format!(
            "#!/usr/bin/env sh\nexport INST_ID=\"{id}\"\nexport INST_DIR=\"{}\"\nexec \"{}\" launch \"{id}\" --game-dir \"{}\"\n",
            game_dir.display(),
            std::env::current_exe()
                .unwrap_or_else(|_| "tui-launcher".into())
                .display(),
            eff.game_dir.display()
        ),
        _ => bail!("脚本扩展名应为 .bat、.ps1 或 .sh"),
    };
    if output.exists() {
        bail!("导出目标已存在，不会覆盖：{}", output.display());
    }
    atomic_write(output, content.as_bytes()).context("写入启动脚本失败")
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
}

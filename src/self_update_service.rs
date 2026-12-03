use crate::task::TaskControl;
use anyhow::{bail, Context, Result};
use reqwest::blocking::Client;
use serde_json::Value;
use std::{fs, io::Read};

pub fn cleanup_old_executable() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = fs::remove_file(exe.with_extension("old"));
        let _ = fs::remove_file(format!("{}.old", exe.display()));
    }
}

fn current_asset_suffix() -> Result<&'static str> {
    if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        Ok("-windows-x64.exe")
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Ok("-linux-x64.tar.gz")
    } else if cfg!(target_os = "macos") {
        Ok("-macos-universal.tar.gz")
    } else {
        bail!("当前平台暂不支持自动原地更新，请前往 GitHub Releases 手动下载")
    }
}

/// Extract `tui-launcher` binary from a POSIX ustar `.tar.gz` release archive.
pub(crate) fn extract_binary_from_tar_gz(gz_bytes: &[u8]) -> Result<Vec<u8>> {
    let tar = crate::deflate_codec::gunzip_bounded(gz_bytes, 128 * 1024 * 1024)?;
    let mut pos = 0usize;
    while pos + 512 <= tar.len() {
        let header = &tar[pos..pos + 512];
        pos += 512;
        if header.iter().all(|&b| b == 0) {
            break;
        }
        let name_end = header[..100].iter().position(|&b| b == 0).unwrap_or(100);
        let name = std::str::from_utf8(&header[..name_end]).unwrap_or("");
        let size_str = std::str::from_utf8(&header[124..136])
            .unwrap_or("")
            .trim_matches(['\0', ' ']);
        let size = usize::from_str_radix(size_str, 8).unwrap_or(0);
        let padded = (size + 511) & !511;
        if pos + size > tar.len() {
            bail!("压缩包内容截断");
        }
        let typeflag = header[156];
        if (typeflag == b'0' || typeflag == 0)
            && (name == "tui-launcher" || name.ends_with("/tui-launcher"))
        {
            return Ok(tar[pos..pos + size].to_vec());
        }
        pos = pos.saturating_add(padded);
    }
    bail!("压缩包内未找到 tui-launcher 可执行文件")
}

pub fn check_latest_release(client: &Client) -> Result<String> {
    let url = "https://api.github.com/repos/tachy001/rust-tui-launcher/releases/latest";
    let resp: Value = client
        .get(url)
        .header("User-Agent", "tui-launcher")
        .send()
        .context("检查更新网络请求失败")?
        .error_for_status()
        .context("GitHub Releases API 返回错误状态")?
        .json()?;
    let tag = resp["tag_name"].as_str().unwrap_or("unknown");
    let html_url = resp["html_url"].as_str().unwrap_or("");
    let current = concat!("v", env!("CARGO_PKG_VERSION"));
    if tag == current {
        Ok(format!("当前已是最新版本：{current}"))
    } else {
        Ok(format!(
            "发现新版本：{tag}（当前 {current}）\n下载地址：{html_url}"
        ))
    }
}

pub fn perform_self_update(client: &Client, control: &TaskControl) -> Result<String> {
    control.check()?;
    let url = "https://api.github.com/repos/tachy001/rust-tui-launcher/releases/latest";
    let resp: Value = client
        .get(url)
        .header("User-Agent", "tui-launcher")
        .send()
        .context("检查更新网络请求失败")?
        .error_for_status()
        .context("GitHub Releases API 返回错误状态")?
        .json()?;
    let tag = resp["tag_name"].as_str().unwrap_or("unknown");
    let current = concat!("v", env!("CARGO_PKG_VERSION"));
    if tag == current {
        return Ok(format!("当前已是最新版本：{current}"));
    }
    let suffix = current_asset_suffix()?;
    let asset = resp["assets"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|a| a["name"].as_str().is_some_and(|n| n.ends_with(suffix)))
        .context("最新发布中未找到匹配当前系统的二进制包")?;
    let dl_url = asset["browser_download_url"]
        .as_str()
        .filter(|u| u.starts_with("https://"))
        .context("更新包缺少有效的 HTTPS 下载地址")?;

    control.check()?;
    let mut download_resp = client
        .get(dl_url)
        .header("User-Agent", "tui-launcher")
        .send()
        .context("下载更新包失败")?
        .error_for_status()
        .context("下载更新包返回错误状态")?;
    let mut raw = Vec::new();
    download_resp
        .by_ref()
        .take(128 * 1024 * 1024 + 1)
        .read_to_end(&mut raw)?;
    control.check()?;

    let binary = if suffix.ends_with(".tar.gz") {
        extract_binary_from_tar_gz(&raw)?
    } else {
        raw
    };

    let exe = std::env::current_exe().context("无法定位当前可执行文件路径")?;
    let new_path = exe.with_extension("new");
    let old_path = format!("{}.old", exe.display());
    crate::storage::atomic_write(&new_path, &binary)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&new_path, fs::Permissions::from_mode(0o755));
    }
    let _ = fs::remove_file(&old_path);
    fs::rename(&exe, &old_path).context("无法备份当前运行中的可执行文件")?;
    if let Err(err) = fs::rename(&new_path, &exe) {
        let _ = fs::rename(&old_path, &exe);
        return Err(err).context("替换可执行文件失败，已自动回滚");
    }
    Ok(format!("已自动更新至 {tag}！请重启启动器生效"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_binary_from_ustar_tar_gz() {
        let payload = b"hello-tui-launcher";
        let mut tar = vec![0u8; 512 + 512 + 1024];
        let name = b"tui-launcher";
        tar[..name.len()].copy_from_slice(name);
        let size_oct = format!("{:011o}\0", payload.len());
        tar[124..136].copy_from_slice(size_oct.as_bytes());
        tar[156] = b'0';
        let sum: u32 = tar[..512]
            .iter()
            .enumerate()
            .map(|(i, &b)| {
                if (148..156).contains(&i) {
                    32
                } else {
                    u32::from(b)
                }
            })
            .sum();
        let chk = format!("{sum:06o}\0 ");
        tar[148..156].copy_from_slice(chk.as_bytes());
        tar[512..512 + payload.len()].copy_from_slice(payload);

        let gz = crate::deflate_codec::gzip_compress(&tar).unwrap();
        let out = extract_binary_from_tar_gz(&gz).unwrap();
        assert_eq!(out, payload);
    }
}

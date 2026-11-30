use anyhow::{Context, Result};
use reqwest::blocking::Client;
use serde_json::Value;

pub fn check_latest_release(client: &Client) -> Result<String> {
    let url = "https://api.github.com/repos/tachy001/rust-tui-launcher/releases/latest";
    let resp: Value = client
        .get(url)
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

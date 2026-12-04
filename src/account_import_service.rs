use crate::accounts::Accounts;
use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Default)]
pub struct ImportedAccountSummary {
    pub imported: usize,
    pub skipped: usize,
    pub names: Vec<String>,
    pub notes: Vec<String>,
}

impl ImportedAccountSummary {
    pub fn format_report(&self) -> String {
        let mut lines = vec![format!(
            "账户导入完成：成功 {} 个，跳过 {} 个",
            self.imported, self.skipped
        )];
        if !self.names.is_empty() {
            lines.push(format!("已导入角色：{}", self.names.join("、")));
        }
        for note in &self.notes {
            lines.push(format!("提示：{note}"));
        }
        lines.join("\n")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ParsedAccount {
    Offline {
        name: String,
        uuid: Option<String>,
    },
    Yggdrasil {
        server: String,
        name: String,
        uuid: String,
        access_token: String,
        client_token: String,
    },
    MicrosoftNeedsRelogin {
        name: String,
    },
}

fn parse_external_accounts(bytes: &[u8]) -> Result<Vec<ParsedAccount>> {
    let root: Value = serde_json::from_slice(bytes).context("账户 JSON 格式无效")?;
    let mut parsed = Vec::new();

    if let Some(entries) = root.get("accounts").and_then(Value::as_array) {
        let is_multimc = root.get("formatVersion").is_some();
        for item in entries {
            if is_multimc {
                let kind = item.get("type").and_then(Value::as_str).unwrap_or("");
                let name = item["profile"]["name"]
                    .as_str()
                    .unwrap_or("")
                    .trim()
                    .to_owned();
                let uuid = item["profile"]["id"]
                    .as_str()
                    .unwrap_or("")
                    .trim()
                    .to_owned();
                match kind {
                    "Offline" if !name.is_empty() => {
                        parsed.push(ParsedAccount::Offline {
                            name,
                            uuid: (!uuid.is_empty()).then_some(uuid),
                        });
                    }
                    "MSA" if !name.is_empty() => {
                        parsed.push(ParsedAccount::MicrosoftNeedsRelogin { name });
                    }
                    _ => {}
                }
                continue;
            }

            // HMCL accounts.json schema
            let kind = item.get("type").and_then(Value::as_str).unwrap_or("");
            match kind {
                "offline" => {
                    let name = item["profileName"]
                        .as_str()
                        .or_else(|| item["username"].as_str())
                        .unwrap_or("")
                        .trim()
                        .to_owned();
                    let uuid = item["profileID"]
                        .as_str()
                        .or_else(|| item["uuid"].as_str())
                        .map(|s| s.trim().to_owned())
                        .filter(|s| !s.is_empty());
                    if !name.is_empty() {
                        parsed.push(ParsedAccount::Offline { name, uuid });
                    }
                }
                "authlibInjector" => {
                    let server = item["serverBaseURL"]
                        .as_str()
                        .unwrap_or("")
                        .trim()
                        .to_owned();
                    let name = item["profileName"]
                        .as_str()
                        .or_else(|| item["loginName"].as_str())
                        .unwrap_or("")
                        .trim()
                        .to_owned();
                    let uuid = item["profileID"].as_str().unwrap_or("").trim().to_owned();
                    let access_token = item["accessToken"].as_str().unwrap_or("").trim().to_owned();
                    let client_token = item["clientToken"].as_str().unwrap_or("").trim().to_owned();
                    if !server.is_empty() && !name.is_empty() && !uuid.is_empty() {
                        parsed.push(ParsedAccount::Yggdrasil {
                            server,
                            name,
                            uuid,
                            access_token,
                            client_token,
                        });
                    }
                }
                "microsoft" => {
                    let name = item["profileName"].as_str().unwrap_or("").trim().to_owned();
                    if !name.is_empty() {
                        parsed.push(ParsedAccount::MicrosoftNeedsRelogin { name });
                    }
                }
                _ => {}
            }
        }
        return Ok(parsed);
    }

    // tui-mc own accounts.json backup
    if let Some(entries) = root.get("entries").and_then(Value::as_array) {
        for item in entries {
            let kind = item.get("kind").and_then(Value::as_str).unwrap_or("");
            let name = item["name"].as_str().unwrap_or("").trim().to_owned();
            if name.is_empty() {
                continue;
            }
            if kind == "offline" {
                let uuid = item["id"]
                    .as_str()
                    .and_then(|id| id.strip_prefix("offline:"))
                    .map(str::to_owned);
                parsed.push(ParsedAccount::Offline { name, uuid });
            } else if kind == "microsoft" {
                parsed.push(ParsedAccount::MicrosoftNeedsRelogin { name });
            }
        }
        return Ok(parsed);
    }

    bail!("未能识别的账户文件格式（支持 HMCL / MultiMC / PrismLauncher / tui-mc accounts.json）")
}

pub fn import_accounts_from_file(path: &Path) -> Result<ImportedAccountSummary> {
    let bytes = fs::read(path).with_context(|| format!("读取账户文件失败：{}", path.display()))?;
    let parsed = parse_external_accounts(&bytes)?;
    let mut accounts = Accounts::load()?;
    let mut summary = ImportedAccountSummary::default();

    for entry in parsed {
        match entry {
            ParsedAccount::Offline { name, uuid } => {
                let res = if let Some(u) = uuid {
                    accounts.add_offline_profile(&name, &u)
                } else {
                    accounts.add_offline(&name)
                };
                match res {
                    Ok(()) => {
                        summary.imported += 1;
                        summary.names.push(name);
                    }
                    Err(err) => {
                        summary.skipped += 1;
                        summary
                            .notes
                            .push(format!("离线角色 {name} 导入失败：{err}"));
                    }
                }
            }
            ParsedAccount::Yggdrasil {
                server,
                name,
                uuid,
                access_token,
                client_token,
            } => {
                if access_token.is_empty() {
                    summary.skipped += 1;
                    summary.notes.push(format!(
                        "外置角色 {name} ({server}) 缺少明文令牌，请在账户页按 Y 重新登录"
                    ));
                    continue;
                }
                match crate::yggdrasil_service::normalize_server_url(&server) {
                    Ok(api_root) => {
                        let account =
                            crate::yggdrasil_service::build_account(&api_root, &uuid, &name);
                        match crate::yggdrasil_service::commit_yggdrasil_account(
                            account,
                            &access_token,
                            &client_token,
                        ) {
                            Ok(_) => {
                                summary.imported += 1;
                                summary.names.push(name);
                            }
                            Err(err) => {
                                summary.skipped += 1;
                                summary
                                    .notes
                                    .push(format!("外置角色 {name} 导入失败：{err}"));
                            }
                        }
                    }
                    Err(err) => {
                        summary.skipped += 1;
                        summary
                            .notes
                            .push(format!("外置角色 {name} 服务器无效：{err}"));
                    }
                }
            }
            ParsedAccount::MicrosoftNeedsRelogin { name } => {
                summary.skipped += 1;
                summary.notes.push(format!(
                    "微软正版角色 {name} 受 OAuth 应用绑定限制，请在账户页按 A 或 M 重新授权"
                ));
            }
        }
    }

    Ok(summary)
}

pub fn discover_external_account_files() -> Vec<(String, PathBuf)> {
    let mut found = Vec::new();
    let mut candidates = Vec::new();
    if let Some(appdata) = std::env::var_os("APPDATA") {
        let base = PathBuf::from(appdata);
        candidates.push(("PrismLauncher", base.join("PrismLauncher/accounts.json")));
        candidates.push(("MultiMC", base.join("MultiMC/accounts.json")));
        candidates.push(("HMCL", base.join(".hmcl/accounts.json")));
    }
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        let h = PathBuf::from(home);
        candidates.push(("HMCL", h.join(".hmcl/accounts.json")));
        candidates.push((
            "PrismLauncher",
            h.join(".local/share/PrismLauncher/accounts.json"),
        ));
    }
    for (label, path) in candidates {
        if path.is_file() {
            if let Some(parent) = path.parent() {
                found.push((label.to_owned(), parent.to_path_buf()));
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hmcl_and_prism_accounts_preserving_offline_uuids() {
        let hmcl = br#"{
            "accounts": [
                {
                    "type": "offline",
                    "profileName": "Alex",
                    "profileID": "0123456789abcdef0123456789abcdef"
                },
                {
                    "type": "microsoft",
                    "profileName": "Steve"
                }
            ]
        }"#;
        let parsed = parse_external_accounts(hmcl).unwrap();
        assert_eq!(
            parsed,
            vec![
                ParsedAccount::Offline {
                    name: "Alex".into(),
                    uuid: Some("0123456789abcdef0123456789abcdef".into()),
                },
                ParsedAccount::MicrosoftNeedsRelogin {
                    name: "Steve".into(),
                },
            ]
        );

        let prism = br#"{
            "formatVersion": 3,
            "accounts": [
                {
                    "type": "Offline",
                    "profile": {
                        "id": "fedcba9876543210fedcba9876543210",
                        "name": "Builder"
                    }
                }
            ]
        }"#;
        let parsed_prism = parse_external_accounts(prism).unwrap();
        assert_eq!(
            parsed_prism,
            vec![ParsedAccount::Offline {
                name: "Builder".into(),
                uuid: Some("fedcba9876543210fedcba9876543210".into()),
            }]
        );
    }
}

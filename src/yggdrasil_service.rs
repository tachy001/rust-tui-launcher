use crate::{
    account_service::{CredentialStore, FileAccountIndex, SystemCredentials},
    accounts::{Account, AccountKind, Accounts},
    backend::Backend,
};
use anyhow::{bail, Context, Result};
use base64::Engine;
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct YggdrasilProfile {
    pub id: String,
    pub name: String,
}

pub enum YggdrasilAuthOutcome {
    Authenticated {
        account: Account,
        access_token: Zeroizing<String>,
        client_token: Zeroizing<String>,
    },
    SelectProfile {
        profiles: Vec<YggdrasilProfile>,
        access_token: Zeroizing<String>,
        client_token: Zeroizing<String>,
    },
}

pub struct PresetAuthServer {
    pub name: &'static str,
    pub url: &'static str,
    pub description: &'static str,
}

pub const PRESET_AUTH_SERVERS: &[PresetAuthServer] = &[
    PresetAuthServer {
        name: "LittleSkin",
        url: "https://littleskin.cn/api/yggdrasil",
        description: "国内主流第三方皮肤站，支持角色管理与披风",
    },
    PresetAuthServer {
        name: "MUA 高校联盟皮肤站",
        url: "https://skin.mualliance.ltd/api/yggdrasil",
        description: "Minecraft 高校联盟联合外置认证服务端",
    },
    PresetAuthServer {
        name: "SJMC 皮肤站",
        url: "https://skin.mc.sjtu.cn/api/yggdrasil",
        description: "上海交通大学 Minecraft 社皮肤站端点",
    },
    PresetAuthServer {
        name: "Ely.by",
        url: "https://authserver.ely.by/api/authlib-injector",
        description: "国际常用公开 Yggdrasil 皮肤与认证服务",
    },
];

pub fn normalize_server_url(raw: &str) -> Result<String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        bail!("外置登录服务器地址不能为空");
    }
    let trimmed = match trimmed.to_ascii_lowercase().as_str() {
        "littleskin" => "https://littleskin.cn/api/yggdrasil",
        "mua" => "https://skin.mualliance.ltd/api/yggdrasil",
        "sjmc" => "https://skin.mc.sjtu.cn/api/yggdrasil",
        "ely" => "https://authserver.ely.by/api/authlib-injector",
        _ => trimmed,
    };
    let with_scheme = if trimmed.contains("://") {
        trimmed.to_owned()
    } else {
        format!("https://{trimmed}")
    };
    let parsed = reqwest::Url::parse(&with_scheme).context("外置登录服务器地址格式无效")?;
    let host = parsed.host_str().context("外置登录服务器缺少主机名")?;
    let is_local = host == "localhost" || host == "127.0.0.1";
    if parsed.scheme() != "https" && !(parsed.scheme() == "http" && is_local) {
        bail!("外置登录服务器必须使用 HTTPS（仅本地回环测试允许 HTTP）");
    }
    Ok(parsed.as_str().trim_end_matches('/').to_owned())
}

pub fn discover_api_root(client: &Client, raw_url: &str) -> Result<(String, String)> {
    let base = normalize_server_url(raw_url)?;
    let resp = client
        .get(&base)
        .send()
        .with_context(|| format!("连接外置登录服务器失败：{base}"))?;
    let location = resp
        .headers()
        .get("X-Authlib-Injector-Api-Location")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let api_root = if let Some(loc) = location {
        if loc.starts_with("http://") || loc.starts_with("https://") {
            normalize_server_url(&loc)?
        } else {
            let joined = reqwest::Url::parse(&format!("{base}/"))?.join(&loc)?;
            normalize_server_url(joined.as_str())?
        }
    } else {
        base
    };
    let meta_text = client
        .get(&api_root)
        .send()
        .with_context(|| format!("获取外置登录元数据失败：{api_root}"))?
        .error_for_status()
        .context("外置登录服务器返回错误状态")?
        .text()?;
    let _: Value = serde_json::from_str(&meta_text).context("外置登录元数据不是有效 JSON")?;
    Ok((api_root, meta_text))
}

pub fn authenticate(
    client: &Client,
    api_root: &str,
    username: &str,
    password: &str,
    preferred_profile: Option<&str>,
) -> Result<YggdrasilAuthOutcome> {
    let url = format!("{}/authserver/authenticate", api_root.trim_end_matches('/'));
    let payload = json!({
        "agent": { "name": "Minecraft", "version": 1 },
        "username": username,
        "password": password,
        "requestUser": false
    });
    let resp: Value = client
        .post(&url)
        .json(&payload)
        .send()
        .context("外置登录认证请求失败")?
        .error_for_status()
        .context("外置登录账号或密码错误")?
        .json()
        .context("外置登录认证响应格式错误")?;
    let access_token = Zeroizing::new(
        resp["accessToken"]
            .as_str()
            .filter(|s| !s.is_empty())
            .context("认证响应缺少 accessToken")?
            .to_owned(),
    );
    let client_token = Zeroizing::new(
        resp["clientToken"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or_default()
            .to_owned(),
    );
    let profiles: Vec<YggdrasilProfile> = resp["availableProfiles"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| {
            Some(YggdrasilProfile {
                id: p["id"].as_str()?.to_owned(),
                name: p["name"].as_str()?.to_owned(),
            })
        })
        .collect();
    if let Some(selected) = resp.get("selectedProfile").filter(|v| v.is_object()) {
        let uuid = selected["id"].as_str().context("角色缺少 id")?.to_owned();
        let name = selected["name"]
            .as_str()
            .context("角色缺少 name")?
            .to_owned();
        return Ok(YggdrasilAuthOutcome::Authenticated {
            account: build_account(api_root, &uuid, &name),
            access_token,
            client_token,
        });
    }
    if let Some(target_name) = preferred_profile {
        if let Some(found) = profiles
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(target_name))
        {
            let refreshed =
                refresh_with_profile(client, api_root, &access_token, &client_token, Some(found))?;
            return Ok(YggdrasilAuthOutcome::Authenticated {
                account: build_account(api_root, &found.id, &found.name),
                access_token: refreshed.0,
                client_token: refreshed.1,
            });
        }
        bail!("外置账号下未找到角色：{target_name}");
    }
    if profiles.len() == 1 {
        let p = &profiles[0];
        let refreshed =
            refresh_with_profile(client, api_root, &access_token, &client_token, Some(p))?;
        return Ok(YggdrasilAuthOutcome::Authenticated {
            account: build_account(api_root, &p.id, &p.name),
            access_token: refreshed.0,
            client_token: refreshed.1,
        });
    }
    if profiles.is_empty() {
        bail!("该外置账号下没有可用的游戏角色");
    }
    Ok(YggdrasilAuthOutcome::SelectProfile {
        profiles,
        access_token,
        client_token,
    })
}

pub fn refresh_with_profile(
    client: &Client,
    api_root: &str,
    access_token: &str,
    client_token: &str,
    profile: Option<&YggdrasilProfile>,
) -> Result<(
    Zeroizing<String>,
    Zeroizing<String>,
    Option<YggdrasilProfile>,
)> {
    let url = format!("{}/authserver/refresh", api_root.trim_end_matches('/'));
    let mut payload = json!({
        "accessToken": access_token,
        "clientToken": client_token,
    });
    if let Some(p) = profile {
        payload["selectedProfile"] = json!({ "id": p.id, "name": p.name });
    }
    let resp: Value = client
        .post(&url)
        .json(&payload)
        .send()
        .context("外置登录刷新请求失败")?
        .error_for_status()
        .context("外置登录令牌已失效，请重新登录")?
        .json()?;
    let new_access = Zeroizing::new(
        resp["accessToken"]
            .as_str()
            .filter(|s| !s.is_empty())
            .context("刷新响应缺少 accessToken")?
            .to_owned(),
    );
    let new_client = Zeroizing::new(
        resp["clientToken"]
            .as_str()
            .unwrap_or(client_token)
            .to_owned(),
    );
    let selected = resp.get("selectedProfile").and_then(|v| {
        Some(YggdrasilProfile {
            id: v["id"].as_str()?.to_owned(),
            name: v["name"].as_str()?.to_owned(),
        })
    });
    Ok((new_access, new_client, selected))
}

pub fn validate_token(
    client: &Client,
    api_root: &str,
    access_token: &str,
    client_token: &str,
) -> bool {
    let url = format!("{}/authserver/validate", api_root.trim_end_matches('/'));
    client
        .post(&url)
        .json(&json!({ "accessToken": access_token, "clientToken": client_token }))
        .send()
        .is_ok_and(|r| r.status().is_success())
}

pub fn build_account(api_root: &str, uuid: &str, name: &str) -> Account {
    Account {
        id: format!("yggdrasil:{}:{}", api_root.trim_end_matches('/'), uuid),
        name: name.to_owned(),
        kind: AccountKind::AuthlibInjector,
        client_id: String::new(),
        expires_at: 0,
        xuid: String::new(),
        generation: 0,
        auth_server: api_root.trim_end_matches('/').to_owned(),
        profile_uuid: uuid.to_owned(),
    }
}

pub fn commit_yggdrasil_account(
    account: Account,
    access_token: &str,
    client_token: &str,
) -> Result<Accounts> {
    use crate::account_service::AccountIndexStore;
    let _lease = FileAccountIndex.lock()?;
    SystemCredentials.write(&account, "ygg_access", access_token)?;
    SystemCredentials.write(&account, "ygg_client", client_token)?;
    let mut accounts = Accounts::load()?;
    accounts.upsert(account);
    accounts.save()?;
    Ok(accounts)
}

pub fn ensure_authlib_injector_jar(client: &Client, source: &str) -> Result<PathBuf> {
    let dir = crate::paths::data_dir().join("cache/authlib-injector");
    fs::create_dir_all(&dir)?;
    let jar_path = dir.join("authlib-injector.jar");
    let meta_urls = crate::sources::urls(
        "https://authlib-injector.yushi.moe/artifact/latest.json",
        source,
    );
    let mut artifact_meta: Option<Value> = None;
    for url in meta_urls {
        if let Ok(resp) = client.get(&url).send() {
            if resp.status().is_success() {
                if let Ok(val) = resp.json::<Value>() {
                    artifact_meta = Some(val);
                    break;
                }
            }
        }
    }
    let Some(meta) = artifact_meta else {
        if jar_path.is_file() {
            return Ok(jar_path);
        }
        bail!("无法获取 authlib-injector 最新版本信息");
    };
    let expected_sha256 = meta["checksums"]["sha256"].as_str().unwrap_or_default();
    if jar_path.is_file() && !expected_sha256.is_empty() {
        if let Ok(bytes) = fs::read(&jar_path) {
            let actual = format!("{:x}", Sha256::digest(&bytes));
            if actual.eq_ignore_ascii_case(expected_sha256) {
                return Ok(jar_path);
            }
        }
    }
    let download_url = meta["download_url"]
        .as_str()
        .context("authlib-injector 元数据缺少 download_url")?;
    for url in crate::sources::urls(download_url, source) {
        if let Ok(resp) = client.get(&url).send() {
            if resp.status().is_success() {
                if let Ok(bytes) = resp.bytes() {
                    if !expected_sha256.is_empty() {
                        let actual = format!("{:x}", Sha256::digest(&bytes));
                        if !actual.eq_ignore_ascii_case(expected_sha256) {
                            continue;
                        }
                    }
                    crate::storage::atomic_write(&jar_path, &bytes)?;
                    return Ok(jar_path);
                }
            }
        }
    }
    if jar_path.is_file() {
        return Ok(jar_path);
    }
    bail!("下载 authlib-injector.jar 失败")
}

pub fn jvm_arguments(jar_path: &Path, api_root: &str, prefetched_meta_json: &str) -> Vec<String> {
    let encoded = base64::engine::general_purpose::STANDARD.encode(prefetched_meta_json.as_bytes());
    vec![
        format!("-javaagent:{}={}", jar_path.display(), api_root),
        "-Dauthlibinjector.side=client".into(),
        format!("-Dauthlibinjector.yggdrasil.prefetched={encoded}"),
    ]
}

impl Backend {
    pub fn login_yggdrasil(
        &self,
        server: &str,
        username: &str,
        password: &str,
        preferred_profile: Option<&str>,
    ) -> Result<YggdrasilAuthOutcome> {
        self.control.check()?;
        let (api_root, _) = discover_api_root(&self.client, server)?;
        authenticate(
            &self.client,
            &api_root,
            username,
            password,
            preferred_profile,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    fn discovers_api_location_and_builds_jvm_args() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = [0u8; 2048];
                let n = stream.read(&mut buf).unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                if req.starts_with("GET / ") {
                    let body = "{}";
                    write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nX-Authlib-Injector-Api-Location: /api/yggdrasil\r\nContent-Length: {}\r\n\r\n{}",
                        body.len(),
                        body
                    )
                    .unwrap();
                } else {
                    let body = r#"{"meta":{"serverName":"Test"}}"#;
                    write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{}",
                        body.len(),
                        body
                    )
                    .unwrap();
                }
            }
        });
        let client = Client::builder().no_proxy().build().unwrap();
        let (api_root, meta) = discover_api_root(&client, &format!("http://{addr}")).unwrap();
        server.join().unwrap();
        assert_eq!(api_root, format!("http://{addr}/api/yggdrasil"));
        let args = jvm_arguments(Path::new("/tmp/ai.jar"), &api_root, &meta);
        assert_eq!(args[0], format!("-javaagent:/tmp/ai.jar={api_root}"));
        assert_eq!(args[1], "-Dauthlibinjector.side=client");
        assert!(args[2].starts_with("-Dauthlibinjector.yggdrasil.prefetched="));
    }
}

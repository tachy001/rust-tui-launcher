use crate::task::TaskControl;
use anyhow::Result;
use reqwest::blocking::Client;
use serde::Serialize;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Serialize)]
pub struct MirrorPingResult {
    pub id: &'static str,
    pub name: &'static str,
    pub url: &'static str,
    pub source_value: Option<&'static str>,
    pub latency_ms: Option<u64>,
    pub status: Option<u16>,
    pub error: Option<String>,
}

struct MirrorTarget {
    id: &'static str,
    name: &'static str,
    url: &'static str,
    source_value: Option<&'static str>,
}

const TARGETS: &[MirrorTarget] = &[
    MirrorTarget {
        id: "bmclapi",
        name: "BMCLAPI 国内镜像",
        url: "https://bmclapi2.bangbang93.com/mc/game/version_manifest_v2.json",
        source_value: Some("bmclapi"),
    },
    MirrorTarget {
        id: "official",
        name: "Mojang 官方源",
        url: "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json",
        source_value: Some("official"),
    },
    MirrorTarget {
        id: "mcim",
        name: "MCIM 模组国内镜像",
        url: "https://mod.mcimirror.top/modrinth/v2/tag/category",
        source_value: Some("auto"),
    },
    MirrorTarget {
        id: "modrinth",
        name: "Modrinth 官方源",
        url: "https://api.modrinth.com/v2/tag/category",
        source_value: None,
    },
    MirrorTarget {
        id: "fabric",
        name: "Fabric Meta 官方源",
        url: "https://meta.fabricmc.net/v2/versions/loader",
        source_value: None,
    },
    MirrorTarget {
        id: "authlib",
        name: "Authlib-Injector 镜像",
        url: "https://bmclapi2.bangbang93.com/mirrors/authlib-injector/artifact/latest.json",
        source_value: None,
    },
];

fn ping_target(target: &MirrorTarget) -> MirrorPingResult {
    let builder = Client::builder()
        .connect_timeout(Duration::from_secs(4))
        .timeout(Duration::from_secs(6))
        .user_agent(concat!(
            env!("CARGO_PKG_NAME"),
            "/",
            env!("CARGO_PKG_VERSION")
        ));
    let client = match crate::download::apply_proxy(builder, None).and_then(|b| Ok(b.build()?)) {
        Ok(c) => c,
        Err(err) => {
            return MirrorPingResult {
                id: target.id,
                name: target.name,
                url: target.url,
                source_value: target.source_value,
                latency_ms: None,
                status: None,
                error: Some(format!("{err:#}")),
            };
        }
    };

    let started = Instant::now();
    let head = client.head(target.url).send();
    let resp = match head {
        Ok(r) if r.status().as_u16() == 405 => {
            client.get(target.url).header("Range", "bytes=0-0").send()
        }
        other => other,
    };

    match resp {
        Ok(r) => {
            let code = r.status().as_u16();
            let ms = started.elapsed().as_millis() as u64;
            if r.status().is_success() || code == 206 {
                MirrorPingResult {
                    id: target.id,
                    name: target.name,
                    url: target.url,
                    source_value: target.source_value,
                    latency_ms: Some(ms),
                    status: Some(code),
                    error: None,
                }
            } else {
                MirrorPingResult {
                    id: target.id,
                    name: target.name,
                    url: target.url,
                    source_value: target.source_value,
                    latency_ms: None,
                    status: Some(code),
                    error: Some(format!("HTTP {code}")),
                }
            }
        }
        Err(err) => MirrorPingResult {
            id: target.id,
            name: target.name,
            url: target.url,
            source_value: target.source_value,
            latency_ms: None,
            status: None,
            error: Some(err.to_string()),
        },
    }
}

pub fn ping_all(control: &TaskControl) -> Result<Vec<MirrorPingResult>> {
    control.check()?;
    let results: Vec<MirrorPingResult> = std::thread::scope(|scope| {
        let handles: Vec<_> = TARGETS
            .iter()
            .map(|target| scope.spawn(move || ping_target(target)))
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().expect("mirror ping thread panicked"))
            .collect()
    });
    control.check()?;
    Ok(results)
}

pub fn recommended_source(results: &[MirrorPingResult]) -> &'static str {
    let bmcl = results
        .iter()
        .find(|r| r.id == "bmclapi")
        .and_then(|r| r.latency_ms);
    let official = results
        .iter()
        .find(|r| r.id == "official")
        .and_then(|r| r.latency_ms);
    match (bmcl, official) {
        (Some(b), Some(o)) if o < b => "official",
        (None, Some(_)) => "official",
        (Some(_), _) => "auto",
        (None, None) => "auto",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    fn pings_local_http_endpoint_and_computes_recommendation() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buf = [0u8; 512];
                let _ = stream.read(&mut buf);
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
            }
        });
        let url: &'static str = Box::leak(format!("http://{addr}/test").into_boxed_str());
        let res = ping_target(&MirrorTarget {
            id: "local",
            name: "Local",
            url,
            source_value: Some("official"),
        });
        let _ = handle.join();
        assert_eq!(res.status, Some(200));
        assert!(res.latency_ms.is_some());
        assert!(res.error.is_none());

        let rec = recommended_source(&[
            MirrorPingResult {
                id: "bmclapi",
                name: "BMCLAPI",
                url: "",
                source_value: Some("bmclapi"),
                latency_ms: Some(120),
                status: Some(200),
                error: None,
            },
            MirrorPingResult {
                id: "official",
                name: "Official",
                url: "",
                source_value: Some("official"),
                latency_ms: Some(45),
                status: Some(200),
                error: None,
            },
        ]);
        assert_eq!(rec, "official");
    }
}

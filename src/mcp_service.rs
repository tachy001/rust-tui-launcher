use crate::{
    accounts::Accounts,
    backend::{self, Backend},
    config::Config,
    task::TaskControl,
};
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::{
    io::{self, BufRead, BufReader, Write},
    sync::mpsc,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Framing {
    Newline,
    ContentLength,
}

fn read_rpc_message(reader: &mut impl BufRead) -> Result<Option<(Value, Framing)>> {
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line)?;
        if n == 0 {
            return Ok(None);
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(len_str) = trimmed
            .strip_prefix("Content-Length:")
            .or_else(|| trimmed.strip_prefix("content-length:"))
        {
            let content_len: usize = len_str.trim().parse().context("MCP Content-Length 无效")?;
            loop {
                line.clear();
                let hn = reader.read_line(&mut line)?;
                if hn == 0 || line.trim().is_empty() {
                    break;
                }
            }
            let mut buf = vec![0u8; content_len];
            reader.read_exact(&mut buf)?;
            let val: Value = serde_json::from_slice(&buf).context("MCP JSON-RPC 解析失败")?;
            return Ok(Some((val, Framing::ContentLength)));
        }
        let val: Value = serde_json::from_str(trimmed).context("MCP JSON-RPC 解析失败")?;
        return Ok(Some((val, Framing::Newline)));
    }
}

fn write_rpc_message(writer: &mut impl Write, msg: &Value, framing: Framing) -> Result<()> {
    let body = serde_json::to_string(msg)?;
    match framing {
        Framing::Newline => {
            writeln!(writer, "{body}")?;
        }
        Framing::ContentLength => {
            write!(writer, "Content-Length: {}\r\n\r\n{body}", body.len())?;
        }
    }
    writer.flush()?;
    Ok(())
}

pub fn serve_stdio(config: &Config) -> Result<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = BufReader::new(stdin.lock());
    let mut writer = stdout.lock();

    while let Some((req, framing)) = read_rpc_message(&mut reader)? {
        if let Some(resp) = handle_request(config, &req) {
            write_rpc_message(&mut writer, &resp, framing)?;
        }
    }
    Ok(())
}

pub fn handle_request(config: &Config, req: &Value) -> Option<Value> {
    let id = req.get("id").cloned()?;
    let method = req.get("method").and_then(Value::as_str).unwrap_or("");
    let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

    match method {
        "initialize" => {
            let requested_ver = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or("2024-11-05");
            let version = match requested_ver {
                "2025-03-26" | "2024-11-05" => requested_ver,
                _ => "2024-11-05",
            };
            Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": version,
                    "capabilities": {
                        "tools": { "listChanged": false }
                    },
                    "serverInfo": {
                        "name": "tui-launcher-mcp",
                        "version": env!("CARGO_PKG_VERSION")
                    },
                    "instructions": "Use list_instances first to discover installed Minecraft instance IDs, then inspect_instance, list_mods, check_mods, search_mods, install_mod, diagnose_instance, list_worlds, or ping_mirrors."
                }
            }))
        }
        "ping" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {}
        })),
        "tools/list" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "tools": tool_definitions()
            }
        })),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let result = match call_tool(config, name, &args) {
                Ok(val) => json!({
                    "content": [{
                        "type": "text",
                        "text": serde_json::to_string_pretty(&val).unwrap_or_else(|_| "{}".into())
                    }],
                    "isError": false
                }),
                Err(err) => json!({
                    "content": [{
                        "type": "text",
                        "text": format!("{err:#}")
                    }],
                    "isError": true
                }),
            };
            Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": result
            }))
        }
        _ => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {
                "code": -32601,
                "message": format!("Method not found: {method}")
            }
        })),
    }
}

fn tool_definitions() -> Value {
    json!([
        {
            "name": "get_launcher_status",
            "description": "Get launcher version, game_dir, portable mode, download source, proxy, active account summary, and host memory stats.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "list_instances",
            "description": "List all installed Minecraft instances with loader, version, OptiFine, and play stats.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "inspect_instance",
            "description": "Inspect effective settings, loader summary, mod count, world count, and server count for one instance.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "instance_id": { "type": "string", "description": "Installed instance ID" }
                },
                "required": ["instance_id"]
            }
        },
        {
            "name": "list_mods",
            "description": "List local mods installed in an instance.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "instance_id": { "type": "string", "description": "Installed instance ID" }
                },
                "required": ["instance_id"]
            }
        },
        {
            "name": "check_mods",
            "description": "Audit mod conflicts, loader compatibility, and Fabric dependencies for an instance.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "instance_id": { "type": "string", "description": "Installed instance ID" }
                },
                "required": ["instance_id"]
            }
        },
        {
            "name": "search_mods",
            "description": "Search compatible online mods on Modrinth for an instance.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "instance_id": { "type": "string" },
                    "query": { "type": "string" }
                },
                "required": ["instance_id", "query"]
            }
        },
        {
            "name": "install_mod",
            "description": "Install a Modrinth mod project (and required dependencies) into an instance.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "instance_id": { "type": "string" },
                    "project": { "type": "string", "description": "Modrinth project ID or slug" },
                    "version_id": { "type": "string", "description": "Optional specific version ID" }
                },
                "required": ["instance_id", "project"]
            }
        },
        {
            "name": "diagnose_instance",
            "description": "Analyze recent game logs and crash reports for an instance.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "instance_id": { "type": "string" }
                },
                "required": ["instance_id"]
            }
        },
        {
            "name": "list_worlds",
            "description": "List saves and level.dat metadata (seed, spawn, difficulty, game mode) for an instance.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "instance_id": { "type": "string" }
                },
                "required": ["instance_id"]
            }
        },
        {
            "name": "ping_mirrors",
            "description": "Benchmark Mojang, BMCLAPI, MCIM, Modrinth, and Fabric download mirrors.",
            "inputSchema": { "type": "object", "properties": {} }
        }
    ])
}

fn req_str<'a>(args: &'a Value, key: &str) -> Result<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .with_context(|| format!("缺少必需参数：{key}"))
}

fn call_tool(config: &Config, name: &str, args: &Value) -> Result<Value> {
    match name {
        "get_launcher_status" => {
            let accounts = Accounts::load().unwrap_or_default();
            let (acc_name, acc_kind, is_ms) = match accounts.active() {
                Some(acc) => (
                    acc.name.clone(),
                    match acc.kind {
                        crate::accounts::AccountKind::Microsoft => "微软正版",
                        crate::accounts::AccountKind::AuthlibInjector => "外置登录",
                        crate::accounts::AccountKind::Offline => "离线账户",
                    },
                    acc.kind == crate::accounts::AccountKind::Microsoft,
                ),
                None => (config.username.clone(), "默认离线", false),
            };
            let mem = crate::memory_allocation_service::system_memory_summary_mb()
                .map(|(total, avail)| json!({ "total_mb": total, "available_mb": avail }));
            Ok(json!({
                "name": env!("CARGO_PKG_NAME"),
                "version": env!("CARGO_PKG_VERSION"),
                "portable": crate::paths::is_portable(),
                "game_dir": config.game_dir.display().to_string(),
                "download_source": config.download_source,
                "proxy_url": config.proxy_url,
                "prefer_discrete_gpu": config.prefer_discrete_gpu,
                "active_account": {
                    "name": acc_name,
                    "kind": acc_kind,
                    "microsoft": is_ms,
                },
                "memory": mem,
            }))
        }
        "list_instances" => {
            let installed = backend::installed(config);
            let summaries = crate::instance_summary_service::summarize_all(config, &installed);
            let metas = crate::instances::metadata_map(config);
            let items: Vec<Value> = installed
                .into_iter()
                .map(|id| {
                    let sum = summaries.get(&id);
                    let meta = metas.get(&id);
                    json!({
                        "id": id,
                        "display_name": meta.map(|m| m.display_name.as_str()).unwrap_or(""),
                        "description": meta.map(|m| m.description.as_str()).unwrap_or(""),
                        "mc_version": sum.map(|s| s.mc_version.as_str()).unwrap_or(""),
                        "loader": sum.map(|s| format!("{:?}", s.loader)).unwrap_or_else(|| "Vanilla".into()),
                        "loader_version": sum.and_then(|s| s.loader_version.as_deref()),
                        "optifine_version": sum.and_then(|s| s.optifine_version.as_deref()),
                        "pinned": meta.is_some_and(|m| m.pinned),
                        "hidden": meta.is_some_and(|m| m.hidden),
                        "play_count": meta.map(|m| m.play_count).unwrap_or(0),
                    })
                })
                .collect();
            Ok(json!({ "instances": items }))
        }
        "inspect_instance" => {
            let id = req_str(args, "instance_id")?;
            let eff = config.effective(id)?;
            let dir = eff.instance_path(id)?;
            let summaries =
                crate::instance_summary_service::summarize_all(config, &[id.to_owned()]);
            let mods_count = crate::mods::list(config, id).map(|v| v.len()).unwrap_or(0);
            let worlds_count = crate::worlds::list(config, id)
                .map(|v| v.len())
                .unwrap_or(0);
            let servers_count = crate::server_list_service::list(config, id)
                .map(|v| v.len())
                .unwrap_or(0);
            let sum = summaries.get(id);
            Ok(json!({
                "id": id,
                "instance_dir": dir.display().to_string(),
                "isolated": eff.isolated,
                "memory_mb": eff.memory_mb,
                "auto_memory": eff.auto_memory,
                "prefer_discrete_gpu": eff.prefer_discrete_gpu,
                "mc_version": sum.map(|s| s.mc_version.as_str()).unwrap_or(""),
                "loader": sum.map(|s| format!("{:?}", s.loader)).unwrap_or_else(|| "Vanilla".into()),
                "loader_version": sum.and_then(|s| s.loader_version.as_deref()),
                "optifine_version": sum.and_then(|s| s.optifine_version.as_deref()),
                "mods_count": mods_count,
                "worlds_count": worlds_count,
                "servers_count": servers_count,
            }))
        }
        "list_mods" => {
            let id = req_str(args, "instance_id")?;
            let entries: Vec<Value> = crate::mods::list(config, id)?
                .into_iter()
                .map(|m| {
                    json!({
                        "filename": m.filename,
                        "enabled": m.enabled,
                        "size": m.size,
                        "id": m.metadata.as_ref().map(|x| x.id.as_str()),
                        "name": m.metadata.as_ref().map(|x| x.name.as_str()),
                        "version": m.metadata.as_ref().map(|x| x.version.as_str()),
                        "loader": m.metadata.as_ref().map(|x| x.loader.as_str()),
                    })
                })
                .collect();
            Ok(json!({ "mods": entries }))
        }
        "check_mods" => {
            let id = req_str(args, "instance_id")?;
            match crate::mod_conflict_service::audit_instance(config, id) {
                Ok(msg) => Ok(json!({ "ok": true, "summary": msg })),
                Err(err) => Ok(json!({ "ok": false, "summary": format!("{err:#}") })),
            }
        }
        "search_mods" => {
            let id = req_str(args, "instance_id")?;
            let query = req_str(args, "query")?;
            let (tx, _rx) = mpsc::channel();
            let mut backend = Backend::new(tx)?;
            backend.source = config.download_source.clone();
            let res = backend.search_mods(config, id, query, 0)?;
            Ok(json!({
                "total_hits": res.total_hits,
                "hits": res.hits.into_iter().map(|h| json!({
                    "project_id": h.project_id,
                    "slug": h.slug,
                    "title": h.title,
                    "description": h.description,
                    "downloads": h.downloads,
                })).collect::<Vec<_>>()
            }))
        }
        "install_mod" => {
            let id = req_str(args, "instance_id")?;
            let project = req_str(args, "project")?;
            let version_id = args.get("version_id").and_then(Value::as_str);
            let (tx, _rx) = mpsc::channel();
            let mut backend = Backend::new(tx)?;
            backend.source = config.download_source.clone();
            let msg = backend.install_mod(config, id, project, version_id)?;
            Ok(json!({ "message": msg }))
        }
        "diagnose_instance" => {
            let id = req_str(args, "instance_id")?;
            let diag = crate::diagnostics::analyze(config, id, None)?;
            Ok(json!({ "summary": diag.summary() }))
        }
        "list_worlds" => {
            let id = req_str(args, "instance_id")?;
            let dir = config.effective(id)?.instance_path(id)?;
            let worlds: Vec<Value> = crate::worlds::list(config, id)?
                .into_iter()
                .map(|name| {
                    let level = dir.join("saves").join(&name).join("level.dat");
                    let nbt = crate::world_nbt_service::read_level_dat(&level).ok();
                    json!({
                        "name": name,
                        "level_name": nbt.as_ref().map(|n| n.level_name.as_str()),
                        "mc_version": nbt.as_ref().map(|n| n.mc_version.as_str()),
                        "seed": nbt.as_ref().and_then(|n| n.seed),
                        "spawn": nbt.as_ref().and_then(|n| n.spawn),
                        "game_mode": nbt.as_ref().map(|n| n.game_mode_label()),
                        "difficulty": nbt.as_ref().map(|n| n.difficulty_label()),
                    })
                })
                .collect();
            Ok(json!({ "worlds": worlds }))
        }
        "ping_mirrors" => {
            let control = TaskControl::default();
            let results = crate::mirror_ping_service::ping_all(&control)?;
            let recommended = crate::mirror_ping_service::recommended_source(&results);
            Ok(json!({
                "recommended": recommended,
                "results": results,
            }))
        }
        _ => bail!("未知 MCP 工具：{name}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_mcp_initialize_ping_tools_list_and_status_call() {
        let cfg = Config::default();

        let init = handle_request(
            &cfg,
            &json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": { "protocolVersion": "2024-11-05" }
            }),
        )
        .unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], "tui-launcher-mcp");

        assert!(handle_request(
            &cfg,
            &json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })
        )
        .is_none());

        let list = handle_request(
            &cfg,
            &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
        )
        .unwrap();
        let tools = list["result"]["tools"].as_array().unwrap();
        assert!(tools.iter().any(|t| t["name"] == "get_launcher_status"));
        assert!(tools.iter().any(|t| t["name"] == "list_instances"));

        let call = handle_request(
            &cfg,
            &json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": { "name": "get_launcher_status", "arguments": {} }
            }),
        )
        .unwrap();
        assert_eq!(call["result"]["isError"], false);
        let text = call["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("tui-launcher"));
    }
}

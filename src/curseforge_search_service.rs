use crate::{
    backend::Backend,
    config::Config,
    download::{valid_file_with_control, Download},
    metadata::valid_id,
    modrinth::{Dependency, ModFile, ModHit, ModVersion, SearchResult, Target},
    storage::atomic_write,
};
use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    fs,
};

const CF_API: &str = "https://api.curseforge.com";
const MCIM_CF: &str = "https://mod.mcimirror.top/curseforge";

fn encode_query_component(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for byte in raw.as_bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(byte) {
            out.push(*byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn cf_loader_type(loader: &str) -> Option<u8> {
    match loader {
        "forge" => Some(1),
        "fabric" => Some(4),
        "quilt" => Some(5),
        "neoforge" => Some(6),
        _ => None,
    }
}

pub(crate) fn cf_get_json(backend: &Backend, source: &str, path_and_query: &str) -> Result<Value> {
    let mcim_url = format!("{MCIM_CF}{path_and_query}");
    let key = crate::curseforge::optional_key();
    if let Some(key) = key.filter(|_| source != "bmclapi") {
        let official_url = format!("{CF_API}{path_and_query}");
        if let Ok(resp) = backend
            .client
            .get(&official_url)
            .header("x-api-key", key.as_str())
            .header("Accept", "application/json")
            .send()
        {
            if resp.status().is_success() {
                if let Ok(val) = resp.json::<Value>() {
                    return Ok(val);
                }
            }
        }
    }
    backend.get_json(&mcim_url)
}

pub fn search_projects(
    backend: &Backend,
    source: &str,
    class_id: u32,
    query: &str,
    mc_version: Option<&str>,
    loader: Option<&str>,
    offset: u64,
) -> Result<SearchResult> {
    let rewritten = crate::mod_translations::rewrite_search_query(query);
    let mut path = format!(
        "/v1/mods/search?gameId=432&classId={class_id}&sortField=2&sortOrder=desc&pageSize=20&index={offset}"
    );
    if !rewritten.trim().is_empty() {
        path.push_str("&searchFilter=");
        path.push_str(&encode_query_component(rewritten.trim()));
    }
    if let Some(mc) = mc_version.filter(|s| !s.is_empty()) {
        path.push_str("&gameVersion=");
        path.push_str(&encode_query_component(mc));
    }
    if let Some(lt) = loader.and_then(cf_loader_type) {
        path.push_str(&format!("&modLoaderType={lt}"));
    }
    let val = cf_get_json(backend, source, &path)?;
    parse_search_response(&val, offset)
}

pub(crate) fn parse_search_response(val: &Value, offset: u64) -> Result<SearchResult> {
    let mut hits = Vec::new();
    for item in val["data"].as_array().into_iter().flatten() {
        let Some(id) = item["id"].as_u64() else {
            continue;
        };
        let title = item["name"].as_str().unwrap_or("Unknown").to_owned();
        let slug = item["slug"].as_str().unwrap_or_default().to_owned();
        let description = item["summary"].as_str().unwrap_or_default().to_owned();
        let downloads = item["downloadCount"].as_u64().unwrap_or(0);
        hits.push(ModHit {
            project_id: format!("cf:{id}"),
            title,
            description,
            slug,
            downloads,
        });
    }
    let total_hits = val["pagination"]["totalCount"]
        .as_u64()
        .unwrap_or(hits.len() as u64);
    Ok(SearchResult {
        hits,
        total_hits,
        offset,
    })
}

pub fn list_mod_versions(
    backend: &Backend,
    source: &str,
    cf_mod_id: u64,
    target: &Target,
) -> Result<Vec<ModVersion>> {
    let mut path = format!(
        "/v1/mods/{cf_mod_id}/files?pageSize=30&gameVersion={}",
        encode_query_component(&target.minecraft)
    );
    if let Some(lt) = cf_loader_type(&target.loader) {
        path.push_str(&format!("&modLoaderType={lt}"));
    }
    let val = cf_get_json(backend, source, &path)?;
    let mut out = Vec::new();
    for item in val["data"].as_array().into_iter().flatten() {
        if let Some(v) = parse_file_as_version(cf_mod_id, item, target) {
            out.push(v);
        }
    }
    if out.is_empty() {
        bail!(
            "CurseForge 上没有适用于 {} {} 的文件",
            target.minecraft,
            target.loader
        );
    }
    Ok(out)
}

pub(crate) fn parse_file_as_version(
    cf_mod_id: u64,
    item: &Value,
    target: &Target,
) -> Option<ModVersion> {
    let file_id = item["id"].as_u64()?;
    let filename = item["fileName"].as_str()?.to_owned();
    let display_name = item["displayName"].as_str().unwrap_or(&filename).to_owned();
    let sha1 = item["hashes"]
        .as_array()
        .and_then(|arr| arr.iter().find(|h| h["algo"] == 1))
        .and_then(|h| h["value"].as_str())
        .unwrap_or_default()
        .to_owned();
    let size = item["fileLength"].as_u64().unwrap_or(0);
    let url = item["downloadUrl"].as_str().unwrap_or_default().to_owned();
    let mut hashes = HashMap::new();
    if !sha1.is_empty() {
        hashes.insert("sha1".into(), sha1);
    }
    let release_type = match item["releaseType"].as_u64().unwrap_or(1) {
        1 => "release",
        2 => "beta",
        _ => "alpha",
    }
    .to_owned();
    let deps = item["dependencies"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|d| d["relationType"].as_u64() == Some(3))
        .filter_map(|d| d["modId"].as_u64())
        .map(|dep_id| Dependency {
            version_id: None,
            project_id: Some(format!("cf:{dep_id}")),
            dependency_type: "required".into(),
        })
        .collect();
    Some(ModVersion {
        id: format!("cf-file:{file_id}"),
        project_id: format!("cf:{cf_mod_id}"),
        version_number: display_name.clone(),
        name: display_name,
        version_type: release_type,
        game_versions: vec![target.minecraft.clone()],
        loaders: vec![target.loader.clone()],
        files: vec![ModFile {
            url,
            filename,
            hashes,
            primary: true,
            size,
        }],
        dependencies: deps,
        date_published: item["fileDate"].as_str().unwrap_or_default().to_owned(),
    })
}

fn resolve_download_url(backend: &Backend, file: &ModFile) -> Result<String> {
    if file.url.starts_with("https://") {
        return Ok(file.url.clone());
    }
    if let Some(sha1) = file.hashes.get("sha1").filter(|s| !s.is_empty()) {
        let mr_url = format!("https://api.modrinth.com/v2/version_file/{sha1}?algorithm=sha1");
        if let Ok(ver) = backend.get_json(&mr_url) {
            if let Some(dl) = ver["files"]
                .as_array()
                .and_then(|arr| {
                    arr.iter().find(|f| {
                        f["hashes"]["sha1"]
                            .as_str()
                            .is_some_and(|h| h.eq_ignore_ascii_case(sha1))
                    })
                })
                .and_then(|f| f["url"].as_str())
                .filter(|u| u.starts_with("https://"))
            {
                return Ok(dl.to_owned());
            }
        }
    }
    bail!(
        "该 CurseForge 文件未开放第三方直链下载，请手动下载后导入：{}",
        file.filename
    )
}

pub fn install_cf_archive_to_dir(
    backend: &Backend,
    source: &str,
    project_id: &str,
    mc_version: &str,
    target_dir: &std::path::Path,
) -> Result<String> {
    let cf_id: u64 = project_id
        .strip_prefix("cf:")
        .unwrap_or(project_id)
        .parse()
        .with_context(|| format!("无效的 CurseForge 项目 ID：{project_id}"))?;
    let mut path = format!(
        "/v1/mods/{cf_id}/files?pageSize=20&gameVersion={}",
        encode_query_component(mc_version)
    );
    let mut val = cf_get_json(backend, source, &path)?;
    if val["data"].as_array().is_none_or(|a| a.is_empty()) {
        path = format!("/v1/mods/{cf_id}/files?pageSize=20");
        val = cf_get_json(backend, source, &path)?;
    }
    let dummy_target = Target {
        minecraft: mc_version.to_owned(),
        loader: String::new(),
    };
    let chosen = val["data"]
        .as_array()
        .into_iter()
        .flatten()
        .find_map(|item| parse_file_as_version(cf_id, item, &dummy_target))
        .context("CurseForge 上没有可用的文件")?;
    let file = chosen.files.first().context("CurseForge 版本缺少文件")?;
    valid_id(&file.filename)?;
    fs::create_dir_all(target_dir)?;
    let dest = target_dir.join(&file.filename);
    let url = resolve_download_url(backend, file)?;
    backend.downloader().fetch(&Download {
        url,
        dest,
        sha1: file.hashes.get("sha1").cloned(),
        size: (file.size > 0).then_some(file.size),
        alternatives: vec![],
    })?;
    Ok(file.filename.clone())
}

pub fn install_cf_mod(
    backend: &Backend,
    config: &Config,
    instance_id: &str,
    project_id: &str,
    version_id: Option<&str>,
) -> Result<Vec<String>> {
    let target = crate::modrinth::target(config, instance_id)?;
    let mods_dir = config
        .effective(instance_id)?
        .instance_dir(instance_id)?
        .join("mods");
    fs::create_dir_all(&mods_dir)?;

    let mut queue = vec![(project_id.to_owned(), version_id.map(str::to_owned))];
    let mut seen = HashSet::new();
    let mut installed = Vec::new();

    while let Some((pid, vid)) = queue.pop() {
        let cf_id: u64 = pid
            .strip_prefix("cf:")
            .unwrap_or(&pid)
            .parse()
            .with_context(|| format!("无效的 CurseForge 项目 ID：{pid}"))?;
        if !seen.insert(cf_id) {
            continue;
        }
        let versions = list_mod_versions(backend, &config.download_source, cf_id, &target)?;
        let chosen = if let Some(v) = vid {
            versions
                .into_iter()
                .find(|entry| entry.id == v)
                .context("指定的 CurseForge 文件版本不存在")?
        } else {
            versions.into_iter().next().context("没有兼容的文件版本")?
        };
        let file = chosen.files.first().context("CurseForge 版本缺少文件")?;
        let target_filename = crate::mod_translations::prefixed_mod_filename(
            config.should_prefix_mod_zh(),
            &pid,
            &chosen.name,
            &file.filename,
        );
        valid_id(&target_filename)?;
        let dest = mods_dir.join(&target_filename);
        let sha1 = file.hashes.get("sha1").cloned();
        if !(dest.is_file()
            && sha1.as_deref().is_some_and(|h| {
                valid_file_with_control(&dest, Some(h), None, &backend.control).unwrap_or(false)
            }))
        {
            let url = resolve_download_url(backend, file)?;
            let alts = crate::sources::mod_api_candidates(&url, &config.download_source);
            backend.downloader().fetch(&Download {
                url,
                dest: dest.clone(),
                sha1,
                size: (file.size > 0).then_some(file.size),
                alternatives: alts,
            })?;
        }
        installed.push(file.filename.clone());
        for dep in chosen.dependencies {
            if dep.dependency_type == "required" {
                if let Some(dep_pid) = dep.project_id {
                    queue.push((dep_pid, None));
                }
            }
        }
    }
    Ok(installed)
}

pub fn install_cf_modpack(
    backend: &Backend,
    config: &Config,
    project_id: &str,
    mc_version: Option<&str>,
    requested_id: Option<&str>,
) -> Result<String> {
    let cf_id: u64 = project_id
        .strip_prefix("cf:")
        .unwrap_or(project_id)
        .parse()
        .with_context(|| format!("无效的 CurseForge 整合包 ID：{project_id}"))?;
    let mut path = format!("/v1/mods/{cf_id}/files?pageSize=20");
    if let Some(mc) = mc_version.filter(|s| !s.is_empty()) {
        path.push_str("&gameVersion=");
        path.push_str(&encode_query_component(mc));
    }
    let val = cf_get_json(backend, &config.download_source, &path)?;
    let file = val["data"]
        .as_array()
        .and_then(|arr| arr.first())
        .context("该 CurseForge 整合包没有可用文件")?;
    let filename = file["fileName"].as_str().context("整合包缺少文件名")?;
    valid_id(filename)?;
    let url = file["downloadUrl"]
        .as_str()
        .filter(|u| u.starts_with("https://"))
        .context("该 CurseForge 整合包未开放第三方直链下载，请手动下载后本地导入")?
        .to_owned();
    let temp_dir = config.root()?.join("tui-mc-cache/cf-packs");
    fs::create_dir_all(&temp_dir)?;
    let temp_zip = temp_dir.join(filename);
    let sha1 = file["hashes"]
        .as_array()
        .and_then(|arr| arr.iter().find(|h| h["algo"] == 1))
        .and_then(|h| h["value"].as_str())
        .map(str::to_owned);
    let alts = crate::sources::mod_api_candidates(&url, &config.download_source);
    backend.downloader().fetch(&Download {
        url,
        dest: temp_zip.clone(),
        sha1,
        size: file["fileLength"].as_u64(),
        alternatives: alts,
    })?;
    let res = backend.import_pack(config, &temp_zip, requested_id);
    let _ = fs::remove_file(&temp_zip);
    let _ = atomic_write(&temp_dir.join(".last"), b"");
    res
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_curseforge_search_and_file_metadata() {
        let payload = json!({
            "data": [{
                "id": 238222,
                "name": "Just Enough Items (JEI)",
                "slug": "jei",
                "summary": "View Items and Recipes",
                "downloadCount": 150000000
            }],
            "pagination": { "totalCount": 1 }
        });
        let res = parse_search_response(&payload, 0).unwrap();
        assert_eq!(res.total_hits, 1);
        assert_eq!(res.hits[0].project_id, "cf:238222");

        let target = Target {
            minecraft: "1.21.1".into(),
            loader: "neoforge".into(),
        };
        let file = json!({
            "id": 555,
            "fileName": "jei-1.21.1.jar",
            "displayName": "JEI 19.0",
            "releaseType": 1,
            "fileLength": 1024,
            "downloadUrl": "https://edge.forgecdn.net/files/555/jei.jar",
            "hashes": [{"algo": 1, "value": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}],
            "dependencies": [{"modId": 999, "relationType": 3}]
        });
        let ver = parse_file_as_version(238222, &file, &target).unwrap();
        assert_eq!(ver.id, "cf-file:555");
        assert_eq!(ver.dependencies[0].project_id.as_deref(), Some("cf:999"));
    }
}

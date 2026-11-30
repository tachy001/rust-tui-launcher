use serde_json::Value;
use std::{
    collections::HashMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::SystemTime,
};

const MAX_METADATA_BYTES: u64 = 2 * 1024 * 1024;
const MAX_CACHE_ENTRIES: usize = 4096;

type CacheKey = (u64, Option<SystemTime>, Option<ModMetadata>);
static CACHE: OnceLock<Mutex<HashMap<PathBuf, CacheKey>>> = OnceLock::new();

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModMetadata {
    pub id: String,
    pub name: String,
    pub version: String,
    pub loader: String,
    pub supported_loaders: Vec<String>,
    pub authors: Vec<String>,
    pub description: String,
}

pub fn inspect(path: &Path) -> Option<ModMetadata> {
    inspect_for_loader(path, None)
}

pub fn inspect_for_loader(path: &Path, preferred_loader: Option<&str>) -> Option<ModMetadata> {
    let mut meta = inspect_cached_base(path)?;
    if let Some(pref) = preferred_loader {
        if meta.loader != pref && meta.supported_loaders.iter().any(|l| l == pref) {
            meta.loader = pref.to_owned();
        }
    }
    Some(meta)
}

fn inspect_cached_base(path: &Path) -> Option<ModMetadata> {
    let meta = fs::metadata(path).ok()?;
    let key = (meta.len(), meta.modified().ok());
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock() {
        if let Some((len, mtime, cached)) = guard.get(path) {
            if *len == key.0 && *mtime == key.1 {
                return cached.clone();
            }
        }
    }
    let parsed = inspect_uncached(path);
    if let Ok(mut guard) = cache.lock() {
        if guard.len() >= MAX_CACHE_ENTRIES {
            guard.clear();
        }
        guard.insert(path.to_path_buf(), (key.0, key.1, parsed.clone()));
    }
    parsed
}

fn inspect_uncached(path: &Path) -> Option<ModMetadata> {
    let file = fs::File::open(path).ok()?;
    let mut archive = zip::ZipArchive::new(file).ok()?;
    let mut candidates: Vec<ModMetadata> = Vec::new();

    if let Some(bytes) = read_entry_bounded(&mut archive, "quilt.mod.json", MAX_METADATA_BYTES) {
        if let Some(meta) = parse_quilt(&bytes) {
            candidates.push(meta);
        }
    }
    if let Some(bytes) = read_entry_bounded(&mut archive, "fabric.mod.json", MAX_METADATA_BYTES) {
        if let Some(meta) = parse_fabric(&bytes) {
            candidates.push(meta);
        }
    }
    if let Some(bytes) = read_entry_bounded(
        &mut archive,
        "META-INF/neoforge.mods.toml",
        MAX_METADATA_BYTES,
    ) {
        let manifest_ver = read_entry_bounded(&mut archive, "META-INF/MANIFEST.MF", 256 * 1024)
            .and_then(|b| parse_manifest_impl_version(&b));
        if let Some(meta) = parse_mods_toml(&bytes, "NeoForge", manifest_ver.as_deref()) {
            candidates.push(meta);
        }
    }
    if let Some(bytes) = read_entry_bounded(&mut archive, "META-INF/mods.toml", MAX_METADATA_BYTES)
    {
        let manifest_ver = read_entry_bounded(&mut archive, "META-INF/MANIFEST.MF", 256 * 1024)
            .and_then(|b| parse_manifest_impl_version(&b));
        if let Some(meta) = parse_mods_toml(&bytes, "Forge", manifest_ver.as_deref()) {
            candidates.push(meta);
        }
    }
    if let Some(bytes) = read_entry_bounded(&mut archive, "mcmod.info", MAX_METADATA_BYTES) {
        if let Some(meta) = parse_mcmod_info(&bytes) {
            candidates.push(meta);
        }
    }
    let mut primary = candidates.first().cloned()?;
    primary.supported_loaders = candidates.into_iter().map(|c| c.loader).collect();
    Some(primary)
}

fn read_entry_bounded(
    archive: &mut zip::ZipArchive<fs::File>,
    name: &str,
    limit: u64,
) -> Option<Vec<u8>> {
    let entry = archive.by_name(name).ok()?;
    if entry.size() > limit {
        return None;
    }
    let mut buf = Vec::with_capacity(entry.size().min(limit) as usize);
    entry.take(limit + 1).read_to_end(&mut buf).ok()?;
    if buf.len() as u64 > limit {
        return None;
    }
    Some(buf)
}

fn clean_single_line(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .to_owned()
}

fn clean_description(s: &str) -> String {
    s.replace("\r\n", "\n")
        .replace('\r', "\n")
        .chars()
        .filter(|c| *c == '\n' || !c.is_control())
        .collect::<String>()
        .trim()
        .to_owned()
}

fn parse_quilt(bytes: &[u8]) -> Option<ModMetadata> {
    let val: Value = serde_json::from_slice(bytes).ok()?;
    let ql = val.get("quilt_loader")?;
    let id = clean_single_line(ql.get("id")?.as_str()?);
    let version = ql
        .get("version")
        .and_then(Value::as_str)
        .map(clean_single_line)
        .unwrap_or_default();
    let meta = ql.get("metadata");
    let name = meta
        .and_then(|m| m.get("name"))
        .and_then(Value::as_str)
        .map(clean_single_line)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| id.clone());
    let description = meta
        .and_then(|m| m.get("description"))
        .and_then(Value::as_str)
        .map(clean_description)
        .unwrap_or_default();
    let authors = meta
        .and_then(|m| m.get("contributors"))
        .and_then(Value::as_object)
        .map(|obj| {
            obj.keys()
                .map(|k| clean_single_line(k))
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    Some(ModMetadata {
        id,
        name,
        version,
        loader: "Quilt".into(),
        supported_loaders: vec!["Quilt".into()],
        authors,
        description,
    })
}

fn parse_fabric(bytes: &[u8]) -> Option<ModMetadata> {
    let val: Value = serde_json::from_slice(bytes).ok()?;
    let id = clean_single_line(val.get("id")?.as_str()?);
    let name = val
        .get("name")
        .and_then(Value::as_str)
        .map(clean_single_line)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| id.clone());
    let version = val
        .get("version")
        .and_then(Value::as_str)
        .map(clean_single_line)
        .unwrap_or_default();
    let description = val
        .get("description")
        .and_then(Value::as_str)
        .map(clean_description)
        .unwrap_or_default();
    let authors = val
        .get("authors")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    item.as_str()
                        .or_else(|| item.get("name").and_then(Value::as_str))
                })
                .map(clean_single_line)
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    Some(ModMetadata {
        id,
        name,
        version,
        loader: "Fabric".into(),
        supported_loaders: vec!["Fabric".into()],
        authors,
        description,
    })
}

fn parse_mcmod_info(bytes: &[u8]) -> Option<ModMetadata> {
    let val: Value = serde_json::from_slice(bytes).ok()?;
    let first = if let Some(arr) = val.as_array() {
        arr.first()?
    } else {
        val.get("modList")?.as_array()?.first()?
    };
    let id = clean_single_line(first.get("modid")?.as_str()?);
    let name = first
        .get("name")
        .and_then(Value::as_str)
        .map(clean_single_line)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| id.clone());
    let version = first
        .get("version")
        .and_then(Value::as_str)
        .map(clean_single_line)
        .unwrap_or_default();
    let description = first
        .get("description")
        .and_then(Value::as_str)
        .map(clean_description)
        .unwrap_or_default();
    let authors = first
        .get("authorList")
        .or_else(|| first.get("authors"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(clean_single_line)
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    Some(ModMetadata {
        id,
        name,
        version,
        loader: "Forge".into(),
        supported_loaders: vec!["Forge".into()],
        authors,
        description,
    })
}

fn parse_manifest_impl_version(bytes: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(bytes);
    let mut unfolded = Vec::<String>::new();
    for raw in text.lines() {
        let line = raw.trim_end_matches('\r');
        if let Some(cont) = line.strip_prefix(' ') {
            if let Some(last) = unfolded.last_mut() {
                last.push_str(cont);
            }
        } else {
            unfolded.push(line.to_owned());
        }
    }
    for line in unfolded {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("Implementation-Version") {
                let val = clean_single_line(v);
                if !val.is_empty() {
                    return Some(val);
                }
            }
        }
    }
    None
}

fn strip_toml_comment(line: &str) -> &str {
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_double => escaped = true,
            '"' if !in_single => in_double = !in_double,
            '\'' if !in_double => in_single = !in_single,
            '#' if !in_single && !in_double => return &line[..idx],
            _ => {}
        }
    }
    line
}

fn parse_mods_toml(bytes: &[u8], loader: &str, manifest_ver: Option<&str>) -> Option<ModMetadata> {
    let text = String::from_utf8_lossy(bytes);
    let mut in_mods = false;
    let mut id = String::new();
    let mut name = String::new();
    let mut version = String::new();
    let mut authors = Vec::new();
    let mut description = String::new();

    let mut multiline_key: Option<String> = None;
    let mut multiline_delim: &str = "";
    let mut multiline_buf = String::new();

    for raw_line in text.lines() {
        let line = raw_line.trim_end_matches('\r');
        if let Some(key) = multiline_key.as_ref() {
            if let Some(end_pos) = line.find(multiline_delim) {
                multiline_buf.push_str(&line[..end_pos]);
                let val = std::mem::take(&mut multiline_buf);
                let k = key.clone();
                multiline_key = None;
                assign_toml_field(
                    &k,
                    &val,
                    &mut id,
                    &mut name,
                    &mut version,
                    &mut authors,
                    &mut description,
                );
            } else {
                multiline_buf.push_str(line);
                multiline_buf.push('\n');
            }
            continue;
        }

        let trimmed = strip_toml_comment(line).trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with('[') {
            if trimmed.starts_with("[[mods]]") {
                if in_mods {
                    break;
                }
                in_mods = true;
            } else if in_mods {
                break;
            }
            continue;
        }
        if !in_mods {
            continue;
        }
        let Some((k, v)) = trimmed.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        for delim in ["\"\"\"", "'''"] {
            if let Some(after_start) = val.strip_prefix(delim) {
                if let Some(end_pos) = after_start.find(delim) {
                    assign_toml_field(
                        key,
                        &after_start[..end_pos],
                        &mut id,
                        &mut name,
                        &mut version,
                        &mut authors,
                        &mut description,
                    );
                } else {
                    multiline_key = Some(key.to_owned());
                    multiline_delim = delim;
                    multiline_buf.clear();
                    if !after_start.is_empty() {
                        multiline_buf.push_str(after_start);
                        multiline_buf.push('\n');
                    }
                }
                break;
            }
        }
        if multiline_key.is_some() || val.starts_with("\"\"\"") || val.starts_with("'''") {
            continue;
        }
        let unquoted = if (val.starts_with('"') && val.ends_with('"') && val.len() >= 2)
            || (val.starts_with('\'') && val.ends_with('\'') && val.len() >= 2)
        {
            &val[1..val.len() - 1]
        } else {
            val
        };
        assign_toml_field(
            key,
            unquoted,
            &mut id,
            &mut name,
            &mut version,
            &mut authors,
            &mut description,
        );
    }

    if id.is_empty() {
        return None;
    }
    if version.contains("${file.jarVersion}") {
        if let Some(mv) = manifest_ver {
            version = version.replace("${file.jarVersion}", mv);
        }
    }
    if name.is_empty() {
        name = id.clone();
    }
    Some(ModMetadata {
        id,
        name,
        version,
        loader: loader.into(),
        supported_loaders: vec![loader.into()],
        authors,
        description,
    })
}

fn assign_toml_field(
    key: &str,
    val: &str,
    id: &mut String,
    name: &mut String,
    version: &mut String,
    authors: &mut Vec<String>,
    description: &mut String,
) {
    match key {
        "modId" => *id = clean_single_line(val),
        "displayName" => *name = clean_single_line(val),
        "version" => *version = clean_single_line(val),
        "authors" => {
            *authors = val
                .split(',')
                .map(clean_single_line)
                .filter(|s| !s.is_empty())
                .collect();
        }
        "description" => *description = clean_description(val),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn write_zip(
        entries: &[(&str, &[u8])],
    ) -> (crate::test_support::Workspace, std::path::PathBuf) {
        let ws = crate::test_support::Workspace::new();
        let path = ws.path.join("test-mod.jar");
        let file = fs::File::create(&path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let opts = zip::write::SimpleFileOptions::default();
        for (name, content) in entries {
            zip.start_file(name, opts).unwrap();
            zip.write_all(content).unwrap();
        }
        zip.finish().unwrap();
        (ws, path)
    }

    #[test]
    fn inspects_fabric_and_quilt_jars() {
        let (_ws, fabric_jar) = write_zip(&[(
            "fabric.mod.json",
            br#"{"id":"sodium","name":"Sodium","version":"0.5.8","authors":["jellysquid3",{"name":"IMS212"}],"description":"Fast renderer"}"#,
        )]);
        let meta = inspect(&fabric_jar).unwrap();
        assert_eq!(meta.id, "sodium");
        assert_eq!(meta.name, "Sodium");
        assert_eq!(meta.version, "0.5.8");
        assert_eq!(meta.loader, "Fabric");
        assert_eq!(meta.authors, vec!["jellysquid3", "IMS212"]);
        assert_eq!(meta.description, "Fast renderer");

        let (_ws2, quilt_jar) = write_zip(&[(
            "quilt.mod.json",
            br#"{"quilt_loader":{"id":"qsl","version":"6.1.0","metadata":{"name":"Quilt Standard Libraries","description":"Core API","contributors":{"QuiltMC":"Owner"}}}}"#,
        )]);
        let qmeta = inspect(&quilt_jar).unwrap();
        assert_eq!(qmeta.loader, "Quilt");
        assert_eq!(qmeta.id, "qsl");
        assert_eq!(qmeta.authors, vec!["QuiltMC"]);
    }

    #[test]
    fn inspects_neoforge_toml_with_multiline_and_manifest_version() {
        let toml = br#"
modLoader="javafml"
[[mods]]
modId="jei" # comment
version="${file.jarVersion}"
displayName="Just Enough Items"
authors="mezz"
description='''
Line one
Line two
'''
"#;
        let manifest = b"Manifest-Version: 1.0\r\nImplementation-Version: 19.21.0\r\n .247\r\n";
        let (_ws, jar) = write_zip(&[
            ("META-INF/neoforge.mods.toml", toml),
            ("META-INF/MANIFEST.MF", manifest),
        ]);
        let meta = inspect(&jar).unwrap();
        assert_eq!(meta.loader, "NeoForge");
        assert_eq!(meta.id, "jei");
        assert_eq!(meta.name, "Just Enough Items");
        assert_eq!(meta.version, "19.21.0.247");
        assert_eq!(meta.authors, vec!["mezz"]);
        assert_eq!(meta.description, "Line one\nLine two");
    }

    #[test]
    fn inspects_legacy_mcmod_info_and_ignores_non_mods() {
        let (_ws, legacy_jar) = write_zip(&[(
            "mcmod.info",
            br#"[{"modid":"optifine","name":"OptiFine","version":"HD_U_E3","authorList":["sp614x"],"description":"Shaders"}]"#,
        )]);
        let meta = inspect(&legacy_jar).unwrap();
        assert_eq!(meta.loader, "Forge");
        assert_eq!(meta.id, "optifine");

        let (_ws2, plain_zip) = write_zip(&[("readme.txt", b"hello")]);
        assert!(inspect(&plain_zip).is_none());
    }

    #[test]
    fn cache_invalidates_when_jar_changes() {
        let (_ws, jar) = write_zip(&[(
            "fabric.mod.json",
            br#"{"id":"alpha","name":"Alpha","version":"1.0.0"}"#,
        )]);
        assert_eq!(inspect(&jar).unwrap().version, "1.0.0");

        let file = fs::File::create(&jar).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        zip.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(br#"{"id":"alpha","name":"Alpha","version":"2.0.0-beta.1"}"#)
            .unwrap();
        zip.finish().unwrap();

        assert_eq!(inspect(&jar).unwrap().version, "2.0.0-beta.1");
    }
}

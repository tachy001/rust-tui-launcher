use crate::{
    backend::Backend,
    config::Config,
    download::Download,
    metadata::{safe_path, valid_id},
    modrinth::{version_rank, ModFile, ModVersion, SearchResult},
    task::TaskControl,
    version,
};
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::SystemTime,
};

const MAX_PACK_MCMETA_BYTES: u64 = 512 * 1024;
const MAX_MCMETA_CACHE: usize = 4096;
type McmetaCacheEntry = (u64, Option<SystemTime>, (Option<u64>, String));
static MCMETA_CACHE: OnceLock<Mutex<HashMap<PathBuf, McmetaCacheEntry>>> = OnceLock::new();
const API: &str = "https://api.modrinth.com/v2";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackKind {
    ResourcePack,
    ShaderPack,
    Schematic,
}

impl PackKind {
    pub fn subdir(self) -> &'static str {
        match self {
            Self::ResourcePack => "resourcepacks",
            Self::ShaderPack => "shaderpacks",
            Self::Schematic => "schematics",
        }
    }

    pub fn modrinth_type(self) -> &'static str {
        match self {
            Self::ResourcePack => "resourcepack",
            Self::ShaderPack => "shader",
            Self::Schematic => "mod",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::ResourcePack => "资源包",
            Self::ShaderPack => "光影包",
            Self::Schematic => "原理图",
        }
    }

    pub fn backup_subdir(self) -> &'static str {
        match self {
            Self::ResourcePack => "tui-mc-removed-resourcepacks",
            Self::ShaderPack => "tui-mc-removed-shaderpacks",
            Self::Schematic => "tui-mc-removed-schematics",
        }
    }
}

fn is_schematic_filename(lower: &str) -> (bool, bool) {
    for ext in [".litematic", ".schem", ".schematic", ".nbt"] {
        if lower.ends_with(ext) {
            return (true, true);
        }
        if lower.ends_with(&format!("{ext}.disabled")) {
            return (true, false);
        }
    }
    (false, false)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContentPackEntry {
    pub filename: String,
    pub display_name: String,
    pub enabled: bool,
    pub is_directory: bool,
    pub size: u64,
    pub pack_format: Option<u64>,
    pub description: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemovedContentPack {
    pub token: String,
    pub filename: String,
}

fn reject_link(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            let linked = meta.file_type().is_symlink();
            #[cfg(windows)]
            let linked = {
                use std::os::windows::fs::MetadataExt;
                linked || meta.file_attributes() & 0x400 != 0
            };
            if linked {
                bail!("拒绝跟随符号链接：{}", path.display());
            }
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

fn strip_mc_formatting(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        if ch == '§' {
            let _ = chars.next();
            continue;
        }
        if !ch.is_control() || ch == '\n' {
            out.push(ch);
        }
    }
    out.trim().to_owned()
}

fn extract_text_component(val: &Value) -> String {
    match val {
        Value::String(s) => s.clone(),
        Value::Array(arr) => arr
            .iter()
            .map(extract_text_component)
            .collect::<Vec<_>>()
            .join(""),
        Value::Object(map) => {
            let mut out = map
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            if let Some(extra) = map.get("extra").and_then(Value::as_array) {
                for item in extra {
                    out.push_str(&extract_text_component(item));
                }
            }
            out
        }
        _ => String::new(),
    }
}

fn parse_pack_mcmeta(bytes: &[u8]) -> (Option<u64>, String) {
    let Ok(val) = serde_json::from_slice::<Value>(bytes) else {
        return (None, String::new());
    };
    let Some(pack) = val.get("pack") else {
        return (None, String::new());
    };
    let format = pack.get("pack_format").and_then(Value::as_u64);
    let desc = pack
        .get("description")
        .map(extract_text_component)
        .map(|s| strip_mc_formatting(&s))
        .unwrap_or_default();
    (format, desc)
}

fn read_zip_mcmeta(path: &Path) -> (Option<u64>, String) {
    let Ok(meta) = fs::metadata(path) else {
        return (None, String::new());
    };
    let key = (meta.len(), meta.modified().ok());
    let cache = MCMETA_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock() {
        if let Some((len, mtime, cached)) = guard.get(path) {
            if *len == key.0 && *mtime == key.1 {
                return cached.clone();
            }
        }
    }
    let parsed = read_zip_mcmeta_uncached(path);
    if let Ok(mut guard) = cache.lock() {
        if guard.len() >= MAX_MCMETA_CACHE {
            guard.clear();
        }
        guard.insert(path.to_path_buf(), (key.0, key.1, parsed.clone()));
    }
    parsed
}

fn read_zip_mcmeta_uncached(path: &Path) -> (Option<u64>, String) {
    let Ok(file) = fs::File::open(path) else {
        return (None, String::new());
    };
    let Ok(mut archive) = zip::ZipArchive::new(file) else {
        return (None, String::new());
    };
    let Ok(entry) = archive.by_name("pack.mcmeta") else {
        return (None, String::new());
    };
    if entry.size() > MAX_PACK_MCMETA_BYTES {
        return (None, String::new());
    }
    let mut buf = Vec::with_capacity(entry.size() as usize);
    if entry
        .take(MAX_PACK_MCMETA_BYTES + 1)
        .read_to_end(&mut buf)
        .is_err()
        || buf.len() as u64 > MAX_PACK_MCMETA_BYTES
    {
        return (None, String::new());
    }
    parse_pack_mcmeta(&buf)
}

fn clean_display_name(filename: &str) -> String {
    let lower = filename.to_ascii_lowercase();
    if lower.ends_with(".zip.disabled") {
        filename[..filename.len() - ".zip.disabled".len()].to_owned()
    } else if lower.ends_with(".zip") {
        filename[..filename.len() - ".zip".len()].to_owned()
    } else {
        filename.to_owned()
    }
}

fn counterpart_name(filename: &str) -> String {
    if filename.to_ascii_lowercase().ends_with(".disabled") {
        filename[..filename.len() - ".disabled".len()].to_owned()
    } else {
        format!("{filename}.disabled")
    }
}

fn has_case_insensitive_collision(
    dir: &Path,
    candidate: &str,
    exclude: Option<&str>,
) -> Result<bool> {
    if !dir.exists() {
        return Ok(false);
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_string();
        if exclude.is_some_and(|ex| ex == name) {
            continue;
        }
        if name.eq_ignore_ascii_case(candidate) {
            return Ok(true);
        }
    }
    Ok(false)
}

pub fn directory(config: &Config, id: &str, kind: PackKind) -> Result<PathBuf> {
    let dir = config.effective(id)?.instance_dir(id)?.join(kind.subdir());
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

pub fn list(config: &Config, id: &str, kind: PackKind) -> Result<Vec<ContentPackEntry>> {
    let mut entries = Vec::new();
    let dir = config.effective(id)?.instance_path(id)?.join(kind.subdir());
    let files = match fs::read_dir(&dir) {
        Ok(files) => files,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(entries),
        Err(e) => {
            return Err(e)
                .with_context(|| format!("无法读取{}目录：{}", kind.label(), dir.display()))
        }
    };
    for entry in files {
        let entry = entry?;
        let path = entry.path();
        if reject_link(&path).is_err() {
            continue;
        }
        let ft = entry.file_type()?;
        let filename = entry.file_name().to_string_lossy().to_string();
        let lower = filename.to_ascii_lowercase();
        if ft.is_file() && kind == PackKind::Schematic {
            let (matched, enabled) = is_schematic_filename(&lower);
            if matched {
                entries.push(ContentPackEntry {
                    display_name: filename
                        .strip_suffix(".disabled")
                        .unwrap_or(&filename)
                        .to_owned(),
                    enabled,
                    is_directory: false,
                    size: entry.metadata()?.len(),
                    pack_format: None,
                    description: "建筑蓝图 / Schematic".into(),
                    filename,
                });
            }
        } else if ft.is_file() && (lower.ends_with(".zip") || lower.ends_with(".zip.disabled")) {
            let (pack_format, description) = read_zip_mcmeta(&path);
            entries.push(ContentPackEntry {
                display_name: clean_display_name(&filename),
                enabled: lower.ends_with(".zip"),
                is_directory: false,
                size: entry.metadata()?.len(),
                pack_format,
                description,
                filename,
            });
        } else if ft.is_dir() && kind == PackKind::ResourcePack {
            let mcmeta = path.join("pack.mcmeta");
            if mcmeta.is_file() && reject_link(&mcmeta).is_ok() {
                let (pack_format, description) = fs::read(&mcmeta)
                    .ok()
                    .filter(|b| b.len() as u64 <= MAX_PACK_MCMETA_BYTES)
                    .map(|b| parse_pack_mcmeta(&b))
                    .unwrap_or((None, String::new()));
                entries.push(ContentPackEntry {
                    display_name: filename.clone(),
                    enabled: true,
                    is_directory: true,
                    size: 0,
                    pack_format,
                    description,
                    filename,
                });
            }
        }
    }
    entries.sort_by_key(|e| e.filename.to_ascii_lowercase());
    Ok(entries)
}

fn verify_zip_archive(path: &Path, control: &TaskControl) -> Result<()> {
    control.check()?;
    let file =
        fs::File::open(path).with_context(|| format!("无法打开压缩包：{}", path.display()))?;
    let mut archive = zip::ZipArchive::new(file).context("无效的 ZIP 压缩包")?;
    let mut buf = [0u8; 8192];
    for i in 0..archive.len() {
        control.check()?;
        let mut entry = archive.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        loop {
            control.check()?;
            let n = entry.read(&mut buf)?;
            if n == 0 {
                break;
            }
        }
    }
    Ok(())
}

pub fn import(
    config: &Config,
    id: &str,
    kind: PackKind,
    source: &Path,
    control: &TaskControl,
) -> Result<String> {
    let _mutation = crate::instance_service::InstanceMutation::begin(&config.root()?, id)?;
    reject_link(source)?;
    if !source.is_file() {
        bail!("请选择有效的 .zip 文件");
    }
    let filename = source
        .file_name()
        .context("文件缺少名称")?
        .to_string_lossy()
        .to_string();
    let lower = filename.to_ascii_lowercase();
    if kind == PackKind::Schematic {
        let (matched, _) = is_schematic_filename(&lower);
        if !matched {
            bail!("原理图仅支持 .litematic / .schem / .schematic / .nbt 文件");
        }
    } else if !lower.ends_with(".zip") && !lower.ends_with(".zip.disabled") {
        bail!("{}仅支持 .zip 或 .zip.disabled 文件", kind.label());
    }
    valid_id(&filename)?;
    if kind != PackKind::Schematic {
        verify_zip_archive(source, control)?;
    }
    let dir = directory(config, id, kind)?;
    let counterpart = counterpart_name(&filename);
    if has_case_insensitive_collision(&dir, &filename, None)?
        || has_case_insensitive_collision(&dir, &counterpart, None)?
    {
        bail!("{}中已存在同名文件：{filename}", kind.label());
    }
    let dest = safe_path(&dir, &filename)?;
    let bytes = fs::read(source)?;
    crate::storage::atomic_write(&dest, &bytes)?;
    Ok(filename)
}

pub fn toggle(config: &Config, id: &str, kind: PackKind, filename: &str) -> Result<()> {
    let _mutation = crate::instance_service::InstanceMutation::begin(&config.root()?, id)?;
    let dir = directory(config, id, kind)?;
    let source = safe_path(&dir, filename)?;
    reject_link(&source)?;
    if source.is_dir() {
        bail!("目录形式的资源包不支持直接禁用，请移出目录或压缩为 ZIP");
    }
    if !source.is_file() {
        bail!("找不到文件：{filename}");
    }
    let target_name = counterpart_name(filename);
    if has_case_insensitive_collision(&dir, &target_name, Some(filename))? {
        bail!("存在同名冲突文件，无法切换状态：{target_name}");
    }
    let dest = safe_path(&dir, &target_name)?;
    fs::rename(&source, &dest)?;
    Ok(())
}

pub fn remove(config: &Config, id: &str, kind: PackKind, filename: &str) -> Result<PathBuf> {
    let _mutation = crate::instance_service::InstanceMutation::begin(&config.root()?, id)?;
    let dir = directory(config, id, kind)?;
    let source = safe_path(&dir, filename)?;
    reject_link(&source)?;
    if !source.is_file() {
        bail!("请选择现有{} .zip 文件", kind.label());
    }
    let instance_dir = dir.parent().context("目录缺少父目录")?;
    let token = format!(
        "{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    );
    let backup = instance_dir.join(kind.backup_subdir()).join(token);
    fs::create_dir_all(&backup)?;
    fs::rename(&source, backup.join(filename))?;
    Ok(backup)
}

pub fn removed(config: &Config, id: &str, kind: PackKind) -> Result<Vec<RemovedContentPack>> {
    let instance_dir = config.effective(id)?.instance_path(id)?;
    let root = instance_dir.join(kind.backup_subdir());
    let entries = match fs::read_dir(&root) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let mut out = Vec::new();
    for entry in entries {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let token = entry.file_name().to_string_lossy().to_string();
        for file in fs::read_dir(entry.path())? {
            let file = file?;
            if !file.file_type()?.is_file() {
                continue;
            }
            let filename = file.file_name().to_string_lossy().to_string();
            let lower = filename.to_ascii_lowercase();
            if lower.ends_with(".zip") || lower.ends_with(".zip.disabled") {
                out.push(RemovedContentPack {
                    token: token.clone(),
                    filename,
                });
            }
        }
    }
    out.sort_by(|a, b| b.token.cmp(&a.token));
    Ok(out)
}

pub fn restore(config: &Config, id: &str, kind: PackKind, token: &str) -> Result<String> {
    let _mutation = crate::instance_service::InstanceMutation::begin(&config.root()?, id)?;
    valid_id(token)?;
    let dir = directory(config, id, kind)?;
    let instance_dir = dir.parent().context("目录缺少父目录")?;
    let backup = safe_path(&instance_dir.join(kind.backup_subdir()), token)?;
    if !backup.is_dir() {
        bail!("找不到备份：{token}");
    }
    let mut found = None;
    for entry in fs::read_dir(&backup)? {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            let name = entry.file_name().to_string_lossy().to_string();
            let lower = name.to_ascii_lowercase();
            if lower.ends_with(".zip") || lower.ends_with(".zip.disabled") {
                found = Some(name);
                break;
            }
        }
    }
    let filename = found.context("备份目录中没有可恢复的 .zip 文件")?;
    let counterpart = counterpart_name(&filename);
    if has_case_insensitive_collision(&dir, &filename, None)?
        || has_case_insensitive_collision(&dir, &counterpart, None)?
    {
        bail!("{}中已存在同名文件，无法恢复：{filename}", kind.label());
    }
    let dest = safe_path(&dir, &filename)?;
    fs::rename(backup.join(&filename), &dest)?;
    let _ = fs::remove_dir(&backup);
    Ok(filename)
}

fn select_pack_file(version: &ModVersion) -> Result<&ModFile> {
    let candidates: Vec<_> = version
        .files
        .iter()
        .filter(|f| f.filename.to_ascii_lowercase().ends_with(".zip"))
        .collect();
    let file = candidates
        .iter()
        .find(|f| f.primary)
        .or_else(|| candidates.first())
        .copied()
        .context("该版本没有 .zip 文件")?;
    valid_id(&file.filename)?;
    let url = reqwest::Url::parse(&file.url)?;
    if url.scheme() != "https" {
        bail!("文件下载地址必须使用 HTTPS");
    }
    let hash = file.hashes.get("sha1").context("文件缺少 SHA-1 校验")?;
    if hash.len() != 40 || !hash.bytes().all(|c| c.is_ascii_hexdigit()) {
        bail!("文件 SHA-1 无效");
    }
    Ok(file)
}

impl Backend {
    pub fn search_content_packs(
        &self,
        config: &Config,
        id: &str,
        kind: PackKind,
        query: &str,
        offset: u64,
    ) -> Result<SearchResult> {
        let resolved = version::resolve(&config.root()?, id)?;
        let mc = resolved.chain.first().context("实例版本链为空")?.clone();
        let facets = json!([
            [format!("project_type:{}", kind.modrinth_type())],
            [format!("versions:{mc}")]
        ]);
        let mut url = reqwest::Url::parse(&format!("{API}/search"))?;
        url.query_pairs_mut()
            .append_pair("query", query)
            .append_pair("facets", &facets.to_string())
            .append_pair("limit", "20")
            .append_pair("offset", &offset.to_string());
        serde_json::from_value(self.get_json(url.as_str())?).context("Modrinth 搜索响应格式错误")
    }

    pub fn search_datapacks(
        &self,
        config: &Config,
        instance_id: &str,
        query: &str,
        offset: u64,
    ) -> Result<SearchResult> {
        let root = config.root()?;
        let resolved = version::resolve(&root, instance_id)?;
        let mc = version::base_mc_version(&resolved);
        let rewritten = crate::mod_translations::rewrite_search_query(query);
        let facets = json!([["project_type:datapack"], [format!("versions:{mc}")]]);
        let mut url = reqwest::Url::parse(&format!("{API}/search"))?;
        url.query_pairs_mut()
            .append_pair("query", &rewritten)
            .append_pair("facets", &facets.to_string())
            .append_pair("limit", "20")
            .append_pair("offset", &offset.to_string());
        serde_json::from_value(self.get_json(url.as_str())?)
            .context("Modrinth 数据包搜索响应格式错误")
    }

    pub fn install_online_datapack(
        &self,
        config: &Config,
        instance_id: &str,
        world_name: &str,
        project: &str,
    ) -> Result<String> {
        valid_id(world_name)?;
        let root = config.root()?;
        let resolved = version::resolve(&root, instance_id)?;
        let mc = version::base_mc_version(&resolved);
        let dp_dir = config
            .effective(instance_id)?
            .instance_dir(instance_id)?
            .join("saves")
            .join(world_name)
            .join("datapacks");
        if project.starts_with("cf:") {
            return crate::curseforge_search_service::install_cf_archive_to_dir(
                self,
                &config.download_source,
                project,
                &mc,
                &dp_dir,
            );
        }
        crate::modrinth::identifier(project)?;
        let mut url = reqwest::Url::parse(&format!("{API}/project/{project}/version"))?;
        url.query_pairs_mut()
            .append_pair("game_versions", &json!([mc]).to_string())
            .append_pair("include_changelog", "false");
        let mut versions: Vec<ModVersion> = serde_json::from_value(self.get_json(url.as_str())?)?;
        versions.retain(|v| v.game_versions.contains(&mc));
        versions.sort_by(|a, b| {
            version_rank(&a.version_type)
                .cmp(&version_rank(&b.version_type))
                .then_with(|| b.date_published.cmp(&a.date_published))
        });
        let chosen = versions
            .into_iter()
            .next()
            .context("该项目没有适用于当前 Minecraft 版本的数据包")?;
        let file = chosen
            .files
            .iter()
            .find(|f| f.primary)
            .or_else(|| chosen.files.first())
            .context("数据包版本缺少可下载文件")?;
        let dest = safe_path(&dp_dir, &file.filename)?;
        fs::create_dir_all(&dp_dir)?;
        let sha1 = file.hashes.get("sha1").cloned();
        self.downloader().fetch(&Download {
            url: file.url.clone(),
            dest,
            sha1,
            size: Some(file.size),
            alternatives: vec![],
        })?;
        self.log(format!("已安装数据包：{}", file.filename));
        Ok(file.filename.clone())
    }

    pub fn install_content_pack(
        &self,
        config: &Config,
        id: &str,
        kind: PackKind,
        project: &str,
        requested_version: Option<&str>,
    ) -> Result<String> {
        crate::modrinth::identifier(project)?;
        let resolved = version::resolve(&config.root()?, id)?;
        let mc = resolved.chain.first().context("实例版本链为空")?.clone();
        let version: ModVersion = if let Some(ver_id) = requested_version {
            crate::modrinth::identifier(ver_id)?;
            serde_json::from_value(self.get_json(&format!("{API}/version/{ver_id}"))?)?
        } else {
            let mut url = reqwest::Url::parse(&format!("{API}/project/{project}/version"))?;
            url.query_pairs_mut()
                .append_pair("game_versions", &json!([mc]).to_string())
                .append_pair("include_changelog", "false");
            let mut versions: Vec<ModVersion> =
                serde_json::from_value(self.get_json(url.as_str())?)?;
            versions.retain(|v| select_pack_file(v).is_ok());
            versions.sort_by(|a, b| {
                version_rank(&a.version_type)
                    .cmp(&version_rank(&b.version_type))
                    .then_with(|| b.date_published.cmp(&a.date_published))
            });
            versions
                .into_iter()
                .next()
                .context("该项目没有适用于当前 Minecraft 版本的 .zip 文件")?
        };
        let file = select_pack_file(&version)?;
        let sha1 = file.hashes.get("sha1").cloned().unwrap_or_default();
        let dir = directory(config, id, kind)?;
        let counterpart = counterpart_name(&file.filename);
        if has_case_insensitive_collision(&dir, &file.filename, None)?
            || has_case_insensitive_collision(&dir, &counterpart, None)?
        {
            bail!("{}中已存在同名文件：{}", kind.label(), file.filename);
        }
        let staging_dir = crate::paths::data_dir().join("pack-downloads");
        fs::create_dir_all(&staging_dir)?;
        let staged = staging_dir.join(format!("{sha1}-{}", file.filename));
        self.downloader().fetch(&Download {
            url: file.url.clone(),
            dest: staged.clone(),
            sha1: Some(sha1),
            size: Some(file.size),
            alternatives: vec![],
        })?;
        let dest = safe_path(&dir, &file.filename)?;
        let bytes = fs::read(&staged)?;
        crate::storage::atomic_write(&dest, &bytes)?;
        Ok(file.filename.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn setup_instance() -> (crate::test_support::Workspace, Config) {
        let ws = crate::test_support::Workspace::new();
        let ver_dir = ws.path.join("versions/1.21.1");
        fs::create_dir_all(&ver_dir).unwrap();
        fs::write(
            ver_dir.join("1.21.1.json"),
            r#"{"id":"1.21.1","mainClass":"net.minecraft.client.main.Main"}"#,
        )
        .unwrap();
        let config = Config {
            game_dir: ws.path.clone(),
            isolated: true,
            ..Config::default()
        };
        (ws, config)
    }

    #[test]
    fn parses_mcmeta_and_strips_formatting_codes() {
        let (fmt, desc) = parse_pack_mcmeta(
            r#"{"pack":{"pack_format":34,"description":{"text":"§aFaithful ","extra":[{"text":"§732x"}]}}}"#.as_bytes(),
        );
        assert_eq!(fmt, Some(34));
        assert_eq!(desc, "Faithful 32x");
    }

    #[test]
    fn import_toggle_remove_and_restore_resource_packs() {
        let (ws, config) = setup_instance();
        let src = ws.path.join("MyPack.zip");
        {
            let file = fs::File::create(&src).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            zip.start_file("pack.mcmeta", zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(r#"{"pack":{"pack_format":34,"description":"§bTest Pack"}}"#.as_bytes())
                .unwrap();
            zip.finish().unwrap();
        }

        let imported = import(
            &config,
            "1.21.1",
            PackKind::ResourcePack,
            &src,
            &TaskControl::default(),
        )
        .unwrap();
        assert_eq!(imported, "MyPack.zip");

        let items = list(&config, "1.21.1", PackKind::ResourcePack).unwrap();
        assert_eq!(items.len(), 1);
        assert!(items[0].enabled);
        assert_eq!(items[0].pack_format, Some(34));
        assert_eq!(items[0].description, "Test Pack");

        toggle(&config, "1.21.1", PackKind::ResourcePack, "MyPack.zip").unwrap();
        let items = list(&config, "1.21.1", PackKind::ResourcePack).unwrap();
        assert!(!items[0].enabled);
        assert_eq!(items[0].filename, "MyPack.zip.disabled");

        remove(
            &config,
            "1.21.1",
            PackKind::ResourcePack,
            "MyPack.zip.disabled",
        )
        .unwrap();
        assert!(list(&config, "1.21.1", PackKind::ResourcePack)
            .unwrap()
            .is_empty());

        let backups = removed(&config, "1.21.1", PackKind::ResourcePack).unwrap();
        assert_eq!(backups.len(), 1);
        let restored =
            restore(&config, "1.21.1", PackKind::ResourcePack, &backups[0].token).unwrap();
        assert_eq!(restored, "MyPack.zip.disabled");
        assert_eq!(
            list(&config, "1.21.1", PackKind::ResourcePack)
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn detects_directory_resource_pack() {
        let (ws, config) = setup_instance();
        let dir_pack = ws.path.join("versions/1.21.1/resourcepacks/CustomDir");
        fs::create_dir_all(&dir_pack).unwrap();
        fs::write(
            dir_pack.join("pack.mcmeta"),
            br#"{"pack":{"pack_format":15,"description":"Folder Pack"}}"#,
        )
        .unwrap();
        let items = list(&config, "1.21.1", PackKind::ResourcePack).unwrap();
        assert_eq!(items.len(), 1);
        assert!(items[0].is_directory);
        assert_eq!(items[0].description, "Folder Pack");
        assert!(toggle(&config, "1.21.1", PackKind::ResourcePack, "CustomDir").is_err());
    }
}

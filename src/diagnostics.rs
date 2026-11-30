use crate::config::Config;
use anyhow::Result;
use std::{
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::SystemTime,
};

pub struct Diagnosis {
    pub sources: Vec<PathBuf>,
    pub findings: Vec<(&'static str, &'static str)>,
    pub warnings: Vec<String>,
    pub exceptions: Vec<String>,
}
impl Diagnosis {
    pub fn summary(&self) -> String {
        let mut lines = vec!["启动诊断（根据日志特征提供排查建议）".to_owned()];
        if self.sources.is_empty() {
            lines.push("没有找到可分析的游戏日志或崩溃报告。".into());
        } else if self.findings.is_empty() {
            lines.push("未识别到明确的常见错误，请结合完整日志和崩溃报告排查。".into());
        }
        for (title, advice) in &self.findings {
            lines.push(format!("{title}：{advice}"));
        }
        for exc in &self.exceptions {
            lines.push(format!("异常摘要：{exc}"));
        }
        lines.extend(
            self.warnings
                .iter()
                .map(|warning| format!("诊断提示：{warning}")),
        );
        for path in &self.sources {
            lines.push(format!("日志：{}", path.display()));
        }
        lines.join("\n")
    }
}

fn classify(text: &str) -> Vec<(&'static str, &'static str)> {
    let text = text.to_lowercase();
    let rules = [
        (&["maybe try a lowerresolution texturepack?", "maybe try a lower resolution texturepack?", "maybe try a lowerresolution resourcepack?", "maybe try a lower resolution resourcepack?"][..], "资源包纹理超出图集容量", "切换到默认资源包后重试；若能启动，逐个启用资源包或选用较低分辨率的版本。"),
        (&["java.lang.securityexception: sha1 digest error for", "signer information does not match signer information of other classes in the same package"][..], "JAR 签名校验失败", "检查日志指出的文件或包名；修复游戏及依赖库，若来自 Mod，请从原发布渠道重新获取对应版本。"),
        (&["unsupportedclassversionerror", "unsupported class file major version", "unsupported major.minor version", "level is not supported by the active jre or asm version"][..], "Java 版本不兼容", "将实例 Java 设为自动，或选择游戏与加载器要求的 Java；若错误来自 Mod，也检查它支持的游戏和 Java 版本。"),
        (&["could not reserve enough space", "invalid maximum heap size", "native memory allocation (malloc) failed", "there is insufficient memory for the java runtime environment"][..], "Java 无法分配内存", "降低实例内存，关闭其他占用内存的程序；检查 Java 位数和自定义 -Xmx / -Xms 参数。"),
        (&["outofmemoryerror: java heap space", "outofmemoryerror: gc overhead limit exceeded"][..], "Java 堆内存不足", "在机器可用内存允许的范围内提高实例内存；大型整合包也应检查异常占用内存的 Mod。"),
        (&["outofmemoryerror: unable to create native thread"][..], "系统无法创建更多线程", "检查系统可用内存与线程限制，减少后台程序和创建大量线程的 Mod。"),
        (&["incompatible mods found", "modresolutionexception", "missing mandatory dependencies", "missing or unsupported mandatory dependencies:", "modloadingexception", "loadingfailedexception"][..], "加载器报告 Mod 或依赖问题", "打开日志中的依赖说明，检查游戏版本、加载器、前置 Mod 和冲突版本；可逐批禁用最近添加的 Mod。"),
        (&["duplicate mods", "duplicate mod id", "found duplicate mods", "duplicatemodsfoundexception", "found a duplicate mod", "modresolutionexception: duplicate"][..], "重复 Mod", "检查 mods 目录是否同时放入了同一 Mod 的多个版本，保留需要的版本，其余禁用或移出。"),
        (&["could not find or load main class", "classnotfoundexception", "noclassdeffounderror"][..], "缺少类或启动依赖", "先使用实例修复；若错误类属于 Mod，检查前置依赖与版本兼容性。也检查自定义 classpath 参数。"),
        (&["glfw error 65542", "glfw error 65543", "pixel format not accelerated", "couldn't set pixel format", "glx: failed to create context: glxbadfbconfig", "failed to create window", "opengl is not supported"][..], "图形环境初始化失败", "检查显卡驱动、硬件对该游戏版本的支持，以及远程桌面或虚拟机的图形环境。"),
        (&["cannot find launch target fmlclient, unable to launch"][..], "Forge 客户端安装不完整", "重新安装当前实例对应的 Forge，保留存档与配置；检查安装任务是否成功完成及所需加载器文件是否齐全。"),
        (&["zipexception", "invalid or corrupt jarfile", "zip end header not found"][..], "JAR / ZIP 文件读取失败", "根据日志中的文件位置修复或重新下载对应库 / Mod；移除最近添加的损坏文件后再试。"),
        (&["unrecognized vm option", "improperly specified vm option", "unrecognized option:"][..], "Java 启动参数不兼容", "检查并暂时清空实例自定义 JVM 参数，确认它们适用于当前 Java 版本。"),
        (&["exception_access_violation", "sigsegv", "a fatal error has been detected by the java runtime environment"][..], "Java 或原生组件崩溃", "查看 hs_err_pid 报告中的 Problematic frame；检查 Java、显卡驱动和原生 Mod。仅凭退出码无法确定原因。"),
        (&["invalid module name: '' is not a java identifier"][..], "Mod 文件名缺少英文字符（Forge JPMS 崩溃）", "Forge 会将 Mod 文件名转为 Java 模块名；请将 mods/ 中纯中文或纯符号的 .jar 文件重命名为包含英文字母的名称。"),
        (&["eclipse openj9", "openj9"][..], "不兼容的 OpenJ9 Java 运行时", "Minecraft 与多数 Mod 不支持 Eclipse OpenJ9 JVM，请切换为 HotSpot（Mojang 官方 Java / Temurin / Zulu）。"),
        (&["rtsshooks", "rtsshooks64.dll"][..], "RivaTuner (RTSS) 帧率叠加注入崩溃", "请在 RivaTuner Statistics Server 中将 javaw.exe 加入排除列表或临时关闭游戏内叠加层。"),
        (&["com.electronwill.nightconfig.core.io.parsingexception", "not enough data available"][..], "Mod 配置文件 (.toml) 损坏", "删除或重置日志中指出的损坏 config/*.toml 文件后重启游戏（旧文件建议先备份）。"),
        (&["optifine.optifinetransformationservice", "duplicate optifine"][..], "OptiFine 重复安装或版本冲突", "检查是否同时在版本核心与 mods/ 目录中安装了 OptiFine，保留一处即可。"),
    ];
    rules
        .into_iter()
        .filter(|(patterns, _, _)| patterns.iter().any(|pattern| text.contains(pattern)))
        .map(|(_, title, advice)| (title, advice))
        .collect()
}

// Read both ends: JVM headers are near the start, nested causes often near the end.
fn sample(path: &Path) -> Result<String> {
    if path.extension().and_then(|e| e.to_str()) == Some("gz") {
        let compressed = fs::read(path)?;
        let raw = crate::deflate_codec::gunzip_bounded(&compressed, 8 * 1024 * 1024)?;
        return Ok(String::from_utf8_lossy(&raw).into_owned());
    }
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    let mut head = vec![];
    (&mut file).take(128 * 1024).read_to_end(&mut head)?;
    if len > 128 * 1024 {
        file.seek(SeekFrom::Start(
            len.saturating_sub(128 * 1024).max(128 * 1024),
        ))?;
        head.push(b'\n');
        file.take(128 * 1024).read_to_end(&mut head)?;
    }
    Ok(String::from_utf8_lossy(&head).into_owned())
}

fn eligible(path: &Path, since: Option<SystemTime>) -> bool {
    fs::symlink_metadata(path).ok().is_some_and(|metadata| {
        metadata.file_type().is_file()
            && !linked(&metadata)
            && since.is_none_or(|start| metadata.modified().is_ok_and(|modified| modified >= start))
    })
}

fn linked(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    metadata.file_type().is_symlink()
}
fn directory_available(dir: &Path) -> Result<bool> {
    let metadata = match fs::symlink_metadata(dir) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error.into()),
    };
    if linked(&metadata) || !metadata.is_dir() {
        anyhow::bail!("诊断目录不是普通目录");
    }
    Ok(true)
}
fn newest(
    dir: &Path,
    prefix: &str,
    suffix: &str,
    since: Option<SystemTime>,
) -> Result<Option<PathBuf>> {
    if !directory_available(dir)? {
        return Ok(None);
    }
    Ok(fs::read_dir(dir)?
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let path = entry.path();
            if !name.starts_with(prefix) || !name.ends_with(suffix) || !eligible(&path, since) {
                return None;
            }
            Some((entry.metadata().ok()?.modified().ok()?, path))
        })
        .max_by_key(|(modified, _)| *modified)
        .map(|(_, path)| path))
}

pub fn analyze(config: &Config, id: &str, since: Option<SystemTime>) -> Result<Diagnosis> {
    analyze_dir(&config.effective(id)?.instance_dir(id)?, since)
}

pub fn analyze_dir(dir: &Path, since: Option<SystemTime>) -> Result<Diagnosis> {
    DiagnosticAnalyzer {
        reader: &FileDiagnosticReader,
    }
    .analyze_dir(dir, since)
}
trait DiagnosticReader {
    fn sample(&self, path: &Path) -> Result<String>;
}
struct FileDiagnosticReader;
impl DiagnosticReader for FileDiagnosticReader {
    fn sample(&self, path: &Path) -> Result<String> {
        sample(path)
    }
}
struct DiagnosticAnalyzer<'a> {
    reader: &'a dyn DiagnosticReader,
}
impl DiagnosticAnalyzer<'_> {
    fn analyze_dir(&self, dir: &Path, since: Option<SystemTime>) -> Result<Diagnosis> {
        let mut result = Diagnosis {
            sources: vec![],
            findings: vec![],
            warnings: vec![],
            exceptions: vec![],
        };
        let mut candidates = vec![dir.join("tui-mc-game.log")];
        let logs = dir.join("logs");
        match directory_available(&logs) {
            Ok(true) => candidates.extend([logs.join("latest.log"), logs.join("debug.log")]),
            Ok(false) => {}
            Err(_) => result.warnings.push(format!(
                "跳过无法访问或包含链接的日志目录：{}",
                logs.display()
            )),
        }
        for (directory, prefix, suffix) in [
            (dir.join("crash-reports"), "crash-", ".txt"),
            (dir.to_path_buf(), "hs_err_pid", ".log"),
        ] {
            match newest(&directory, prefix, suffix, since) {
                Ok(Some(path)) => candidates.push(path),
                Ok(None) => {}
                Err(_) => result.warnings.push(format!(
                    "无法收集诊断目录：{}；继续分析其他日志",
                    directory.display()
                )),
            }
        }
        for path in candidates {
            if !eligible(&path, since) {
                continue;
            }
            let text = match self.reader.sample(&path) {
                Ok(text) => text,
                Err(error) => {
                    let kind = error
                        .downcast_ref::<std::io::Error>()
                        .map(|error| format!("{:?}", error.kind()))
                        .unwrap_or_else(|| "读取失败".into());
                    result.warnings.push(format!(
                        "无法读取日志 {}（{}）；继续分析其他日志",
                        path.display(),
                        kind
                    ));
                    continue;
                }
            };
            for finding in classify(&text) {
                if !result.findings.iter().any(|(title, _)| *title == finding.0) {
                    result.findings.push(finding);
                }
            }
            for exc in extract_exceptions(&text) {
                if result.exceptions.len() < 5 && !result.exceptions.contains(&exc) {
                    result.exceptions.push(exc);
                }
            }
            for hint in extract_hmcl_hints(&text, dir) {
                if !result.warnings.contains(&hint) {
                    result.warnings.push(hint);
                }
            }
            result.sources.push(path);
        }
        if result.sources.is_empty() {
            if let Ok(Some(gz)) = newest(&dir.join("logs"), "", ".log.gz", since) {
                if eligible(&gz, since) {
                    if let Ok(text) = self.reader.sample(&gz) {
                        for finding in classify(&text) {
                            if !result.findings.iter().any(|(t, _)| *t == finding.0) {
                                result.findings.push(finding);
                            }
                        }
                        for hint in extract_hmcl_hints(&text, dir) {
                            if !result.warnings.contains(&hint) {
                                result.warnings.push(hint);
                            }
                        }
                        result.sources.push(gz);
                    }
                }
            }
        }
        Ok(result)
    }
}

fn extract_hmcl_hints(text: &str, game_dir: &Path) -> Vec<String> {
    let mut hints = Vec::new();
    let lower = text.to_lowercase();
    if lower.contains("invalid module name: '' is not a java identifier") {
        if let Ok(entries) = fs::read_dir(game_dir.join("mods")) {
            let bad: Vec<String> = entries
                .flatten()
                .filter_map(|e| {
                    let name = e.file_name().to_string_lossy().to_string();
                    let stem = name.strip_suffix(".jar")?;
                    if !stem.chars().any(|c| c.is_ascii_alphanumeric()) {
                        Some(name)
                    } else {
                        None
                    }
                })
                .collect();
            if !bad.is_empty() {
                hints.push(format!(
                    "检测到纯非英文命名的 Mod 文件（请重命名）：{}",
                    bad.join(", ")
                ));
            }
        }
    }
    if let Ok(re_mod) =
        regex::Regex::new(r"(?i)(?:provided by '|Mod |MixinApplyError.*for mod )([a-z0-9_-]{2,48})")
    {
        let mut mods_found = Vec::new();
        for cap in re_mod.captures_iter(text).take(5) {
            let id = cap[1].to_string();
            if !matches!(id.as_str(), "minecraft" | "java" | "forge" | "fabricloader")
                && !mods_found.contains(&id)
            {
                mods_found.push(id);
            }
        }
        if !mods_found.is_empty() {
            hints.push(format!("疑似关联 Mod ID：{}", mods_found.join(", ")));
        }
    }
    if let Ok(re_toml) = regex::Regex::new(r"([A-Za-z0-9_./\\-]+\.toml)") {
        if lower.contains("parsingexception") {
            if let Some(cap) = re_toml.captures(text) {
                hints.push(format!("疑似损坏配置文件：{}", &cap[1]));
            }
        }
    }
    hints
}

fn extract_exceptions(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.len() > 240 || trimmed.is_empty() {
            continue;
        }
        let is_exc = (trimmed.contains("Exception:") || trimmed.contains("Error:"))
            && (trimmed.contains("java.lang.")
                || trimmed.contains("org.spongepowered.")
                || trimmed.contains("net.fabricmc.")
                || trimmed.contains("cpw.mods.")
                || trimmed.contains("net.neoforged."));
        if is_exc && !out.iter().any(|s| s == trimmed) {
            out.push(trimmed.to_owned());
            if out.len() >= 5 {
                break;
            }
        }
    }
    out
}

fn redact_sensitive(text: &str) -> String {
    let mut out = text.to_owned();
    if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
        let home_str = home.to_string_lossy();
        if !home_str.is_empty() {
            out = out.replace(home_str.as_ref(), "~");
        }
    }
    let mut redacted = String::with_capacity(out.len());
    let mut rest = out.as_str();
    while let Some(pos) = rest.find("--accessToken ") {
        redacted.push_str(&rest[..pos + "--accessToken ".len()]);
        redacted.push_str("[REDACTED]");
        let after = &rest[pos + "--accessToken ".len()..];
        let end = after
            .find(|c: char| c.is_whitespace())
            .unwrap_or(after.len());
        rest = &after[end..];
    }
    redacted.push_str(rest);
    redacted
}

pub fn export_bundle(config: &Config, id: &str, output: &Path) -> Result<PathBuf> {
    use std::io::Write;
    let effective = config.effective(id)?;
    let dir = effective.instance_dir(id)?;
    let diagnosis = analyze_dir(&dir, None)?;
    if let Some(parent) = output.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(output)?;
    let mut zip = zip::ZipWriter::new(file);
    let opts = zip::write::SimpleFileOptions::default();

    zip.start_file("diagnosis.txt", opts)?;
    zip.write_all(redact_sensitive(&diagnosis.summary()).as_bytes())?;

    let mod_list: Vec<_> = crate::mods::list(config, id)
        .unwrap_or_default()
        .into_iter()
        .map(|m| {
            serde_json::json!({
                "filename": m.filename,
                "enabled": m.enabled,
                "size": m.size,
                "id": m.metadata.as_ref().map(|x| x.id.as_str()),
                "version": m.metadata.as_ref().map(|x| x.version.as_str()),
                "loader": m.metadata.as_ref().map(|x| x.loader.as_str()),
            })
        })
        .collect();
    let info = serde_json::json!({
        "instance": id,
        "java": effective.java,
        "memory_mb": effective.memory_mb,
        "auto_memory": effective.auto_memory,
        "isolated": effective.isolated,
        "mods": mod_list,
    });
    zip.start_file("instance-info.json", opts)?;
    zip.write_all(serde_json::to_string_pretty(&info)?.as_bytes())?;

    for (name, path) in [
        ("tui-mc-game.log", dir.join("tui-mc-game.log")),
        ("latest.log", dir.join("logs/latest.log")),
    ] {
        if eligible(&path, None) {
            if let Ok(text) = sample(&path) {
                zip.start_file(name, opts)?;
                zip.write_all(redact_sensitive(&text).as_bytes())?;
            }
        }
    }
    if let Ok(Some(crash)) = newest(&dir.join("crash-reports"), "crash-", ".txt", None) {
        if let Ok(text) = sample(&crash) {
            zip.start_file("crash-report.txt", opts)?;
            zip.write_all(redact_sensitive(&text).as_bytes())?;
        }
    }
    zip.finish()?;
    Ok(output.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;
    struct FailedConsoleReader;
    impl DiagnosticReader for FailedConsoleReader {
        fn sample(&self, path: &Path) -> Result<String> {
            if path
                .file_name()
                .is_some_and(|name| name == "tui-mc-game.log")
            {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "secret-reader-detail",
                )
                .into());
            }
            sample(path)
        }
    }
    #[test]
    fn unreadable_log_does_not_hide_debug_log_or_crash_report() {
        let temp = crate::test_support::Workspace::new();
        fs::write(temp.path.join("tui-mc-game.log"), "ignored fixture").unwrap();
        fs::create_dir(temp.path.join("logs")).unwrap();
        fs::write(
            temp.path.join("logs/debug.log"),
            "Incompatible mods found!\nsecret-in-log",
        )
        .unwrap();
        fs::create_dir(temp.path.join("crash-reports")).unwrap();
        fs::write(
            temp.path.join("crash-reports/crash-current.txt"),
            "OutOfMemoryError: Java heap space\nIncompatible mods found!",
        )
        .unwrap();
        let result = DiagnosticAnalyzer {
            reader: &FailedConsoleReader,
        }
        .analyze_dir(&temp.path, None)
        .unwrap();
        assert_eq!(result.sources.len(), 2);
        assert_eq!(result.findings.len(), 2);
        assert_eq!(result.warnings.len(), 1);
        assert!(result.warnings[0].contains("PermissionDenied"));
        assert!(!result.summary().contains("secret"));
        fs::remove_file(temp.path.join("logs/debug.log")).unwrap();
        fs::remove_file(temp.path.join("crash-reports/crash-current.txt")).unwrap();
        let result = DiagnosticAnalyzer {
            reader: &FailedConsoleReader,
        }
        .analyze_dir(&temp.path, None)
        .unwrap();
        assert!(result.sources.is_empty());
        assert_eq!(result.warnings.len(), 1);
    }
    #[test]
    fn failed_collection_directories_do_not_abort_other_sources() {
        let temp = crate::test_support::Workspace::new();
        fs::write(temp.path.join("logs"), b"not a directory").unwrap();
        fs::write(temp.path.join("crash-reports"), b"not a directory").unwrap();
        fs::write(
            temp.path.join("tui-mc-game.log"),
            "UnsupportedClassVersionError",
        )
        .unwrap();
        let result = analyze_dir(&temp.path, None).unwrap();
        assert_eq!(result.sources.len(), 1);
        assert_eq!(result.findings[0].0, "Java 版本不兼容");
        assert_eq!(result.warnings.len(), 2);
    }
    #[test]
    fn stale_debug_log_is_not_attributed_to_current_launch() {
        let temp = crate::test_support::Workspace::new();
        fs::create_dir(temp.path.join("logs")).unwrap();
        let debug = temp.path.join("logs/debug.log");
        fs::write(&debug, "UnsupportedClassVersionError").unwrap();
        File::options()
            .write(true)
            .open(&debug)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(SystemTime::UNIX_EPOCH))
            .unwrap();
        fs::write(temp.path.join("logs/latest.log"), "GLFW error 65542").unwrap();
        let result = analyze_dir(
            &temp.path,
            Some(SystemTime::now() - std::time::Duration::from_secs(60)),
        )
        .unwrap();
        assert_eq!(result.sources.len(), 1);
        assert_eq!(result.findings.len(), 1);
        assert_eq!(result.findings[0].0, "图形环境初始化失败");
        assert!(result.warnings.is_empty());
    }
    #[test]
    fn classifies_specific_errors_without_echoing_secrets_or_guessing_from_exit_codes() {
        let found = classify(
            "java.lang.UnsupportedClassVersionError: mod\nsecret-token\nIncompatible mods found!",
        );
        assert_eq!(found.len(), 2);
        assert!(!format!("{found:?}").contains("secret-token"));
        assert!(classify(
            "Process exited with code -1\nAllocated 4096 MB heap\nOpenGL initialized"
        )
        .is_empty());
        assert_eq!(
            classify("java.lang.OutOfMemoryError: Java heap space")[0].0,
            "Java 堆内存不足"
        );
    }
    #[test]
    fn recognizes_graphics_context_failures() {
        assert_eq!(classify("bkr: Unable to fit: waterlily - size: 128x128 - Maybe try a lowerresolution texturepack?")[0].0, "资源包纹理超出图集容量");
        assert_eq!(classify("java.lang.SecurityException: SHA1 digest error for assets/minecraft/texts/splashes.txt")[0].0, "JAR 签名校验失败");
        for message in [
            "Couldn't set pixel format",
            "GLX: Failed to create context: GLXBadFBConfig",
        ] {
            assert_eq!(classify(message)[0].0, "图形环境初始化失败");
        }
        assert!(classify("GLX context created").is_empty());
    }

    #[test]
    fn recognizes_legacy_java_and_loader_failures_from_pcl_signatures() {
        for (log, expected) in [
            ("java.lang.UnsupportedClassVersionError: example/Mod : Unsupported major.minor version 52.0", "Java 版本不兼容"),
            ("The requested compatibility level JAVA_11 could not be set. Level is not supported by the active JRE or ASM version", "Java 版本不兼容"),
            ("net.minecraftforge.fml.common.DuplicateModsFoundException", "重复 Mod"),
            ("Found a duplicate mod example at mods/example.jar", "重复 Mod"),
            ("ModResolutionException: Duplicate versions for mod ID example", "重复 Mod"),
            ("Missing or unsupported mandatory dependencies:\nMod ID: example", "加载器报告 Mod 或依赖问题"),
            ("Cannot find launch target fmlclient, unable to launch", "Forge 客户端安装不完整"),
        ] {
            let findings = classify(log);
            assert_eq!(findings.iter().filter(|(title, _)| *title == expected).count(), 1, "{log}: {findings:?}");
        }
        assert!(classify("Launch target fmlclient selected; Mod dependencies resolved").is_empty());
    }

    #[test]
    fn reads_head_tail_and_ignores_stale_crashes() {
        let temp = crate::test_support::Workspace::new();
        let mut data = b"UnsupportedClassVersionError\n".to_vec();
        data.resize(400 * 1024, b' ');
        data.extend_from_slice(b"\nIncompatible mods found!");
        fs::write(temp.path.join("tui-mc-game.log"), data).unwrap();
        fs::create_dir(temp.path.join("crash-reports")).unwrap();
        fs::write(
            temp.path.join("crash-reports/crash-fixture.txt"),
            "java.util.zip.ZipException: zip END header not found",
        )
        .unwrap();
        let result = analyze_dir(&temp.path, None).unwrap();
        assert_eq!(result.findings.len(), 3);
        assert_eq!(result.sources.len(), 2);
        let future = SystemTime::now() + std::time::Duration::from_secs(5);
        assert!(analyze_dir(&temp.path, Some(future))
            .unwrap()
            .sources
            .is_empty());
    }
}

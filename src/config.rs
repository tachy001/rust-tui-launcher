use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, fs, path::PathBuf};

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct InstanceSettings {
    pub min_memory_mb: Option<u32>,
    pub auto_memory: Option<bool>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub java: Option<String>,
    pub memory_mb: Option<u32>,
    pub isolated: Option<bool>,
    pub jvm_args: Option<String>,
    pub game_args: Option<String>,
    pub fullscreen: Option<bool>,
    pub server: Option<String>,
    pub quick_play_world: Option<String>,
    pub game_language: Option<String>,
    pub patch_natives: Option<bool>,
    pub pre_launch_command: Option<String>,
    pub wrapper_command: Option<String>,
    pub post_exit_command: Option<String>,
    pub prefer_discrete_gpu: Option<bool>,
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn browsing_instance_content_does_not_create_shared_or_isolated_directories() {
        let temp = crate::test_support::Workspace::new();
        for isolated in [false, true] {
            let root = temp.path.join(if isolated { "isolated" } else { "shared" });
            let config = Config {
                game_dir: root.clone(),
                isolated,
                ..Config::default()
            };
            assert_eq!(
                config.instance_path("test").unwrap(),
                if isolated {
                    root.join("versions/test")
                } else {
                    root.clone()
                }
            );
            assert!(crate::mods::list(&config, "test").unwrap().is_empty());
            assert!(crate::mods::removed(&config, "test").unwrap().is_empty());
            assert!(crate::worlds::list(&config, "test").unwrap().is_empty());
            assert!(!root.exists());
            assert!(config.instance_path("../escape").is_err());
        }
    }
    #[test]
    fn rejects_nul_in_both_custom_argument_fields() {
        let mut config = Config {
            jvm_args: "-Dvalue=\0".into(),
            ..Config::default()
        };
        assert!(format!("{:#}", config.validate().unwrap_err()).contains("JVM 参数"));
        config.jvm_args.clear();
        config.game_args = "--value \0".into();
        assert!(format!("{:#}", config.validate().unwrap_err()).contains("游戏参数"));
    }
    #[test]
    fn legacy_config_gets_new_defaults() {
        let config: Config = serde_json::from_str(
            r#"{"game_dir":".minecraft","java":"java","username":"Player","memory_mb":2048}"#,
        )
        .unwrap();
        assert_eq!(config.download_threads, 6);
        assert!(config.isolated);
        assert!(config.microsoft_client_id.is_empty());
        assert!(!config.fullscreen);
        assert!(config.server.is_empty());
        assert_eq!(config.language, "auto");
        assert_eq!(config.game_language, "launcher");
        assert!(config.patch_natives);
        assert!(!config.dual_instance_mode);
    }
    #[test]
    fn instance_window_dimensions_inherit_independently_and_validate() {
        let mut config = Config::default();
        let mut settings: InstanceSettings = serde_json::from_str("{}").unwrap();
        assert!(settings.width.is_none() && settings.height.is_none());
        settings.width = Some(1280);
        let restored: InstanceSettings =
            serde_json::from_slice(&serde_json::to_vec(&settings).unwrap()).unwrap();
        let mut effective = config.clone();
        restored.apply_to(&mut effective);
        assert_eq!((effective.width, effective.height), (1280, config.height));
        config.instances.insert("test".into(), restored);
        config.validate().unwrap();
        config.instances.get_mut("test").unwrap().height = Some(0);
        assert!(config.validate().is_err());
        assert_eq!((config.width, config.height), (960, 540));
    }
    #[test]
    fn instance_overrides_do_not_modify_global_settings() {
        let mut config = Config::default();
        config.instances.insert(
            "test-instance".into(),
            InstanceSettings {
                memory_mb: Some(4096),
                isolated: Some(false),
                jvm_args: Some("-Dtest=true".into()),
                ..InstanceSettings::default()
            },
        );
        let instance = config.effective("test-instance").unwrap();
        assert_eq!(instance.memory_mb, 4096);
        assert!(!instance.isolated);
        assert_eq!(instance.jvm_args, "-Dtest=true");
        assert_eq!(config.memory_mb, 2048);
        assert!(config.isolated);
    }
    #[test]
    fn launch_options_can_disable_global_defaults_for_one_instance() {
        let mut config = Config {
            fullscreen: true,
            server: "example.org".into(),
            ..Config::default()
        };
        config.instances.insert(
            "test".into(),
            InstanceSettings {
                fullscreen: Some(false),
                server: Some(String::new()),
                ..InstanceSettings::default()
            },
        );
        let instance = config.effective("test").unwrap();
        assert!(!instance.fullscreen);
        assert!(instance.server.is_empty());
        assert!(config.fullscreen);
        assert_eq!(config.server, "example.org");
    }
    #[test]
    fn validates_instance_overrides_before_they_can_be_saved() {
        for settings in [
            InstanceSettings {
                memory_mb: Some(0),
                ..Default::default()
            },
            InstanceSettings {
                java: Some(String::new()),
                ..Default::default()
            },
            InstanceSettings {
                jvm_args: Some("\"unfinished".into()),
                ..Default::default()
            },
            InstanceSettings {
                game_args: Some("--value \0".into()),
                ..Default::default()
            },
            InstanceSettings {
                server: Some("host:0".into()),
                ..Default::default()
            },
        ] {
            let mut config = Config::default();
            config.instances.insert("broken".into(), settings);
            assert!(config
                .validate()
                .unwrap_err()
                .to_string()
                .contains("实例 broken"));
        }
        let mut config = Config::default();
        config
            .instances
            .insert("../outside".into(), InstanceSettings::default());
        assert!(config.validate().is_err());
    }

    #[test]
    fn quick_play_conflicts_are_rejected_before_saving_global_or_instance_settings() {
        let mut config = Config {
            server: "example.org".into(),
            quick_play_world: "World".into(),
            ..Default::default()
        };
        assert!(config.validate().is_err());
        config.quick_play_world.clear();
        config.validate().unwrap();
        config.instances.insert(
            "test".into(),
            InstanceSettings {
                quick_play_world: Some("World".into()),
                ..Default::default()
            },
        );
        assert!(config
            .validate()
            .unwrap_err()
            .to_string()
            .contains("实例 test"));
        config.instances.get_mut("test").unwrap().server = Some(String::new());
        config.validate().unwrap();
        assert_eq!(config.server, "example.org");
    }
    #[test]
    fn language_settings_inherit_and_validate_without_changing_global() {
        let mut config = Config::default();
        config.instances.insert(
            "test".into(),
            InstanceSettings {
                game_language: Some("keep".into()),
                ..Default::default()
            },
        );
        assert_eq!(config.effective("test").unwrap().game_language, "keep");
        assert_eq!(config.game_language, "launcher");
        config.validate().unwrap();
        config.instances.get_mut("test").unwrap().game_language =
            Some("zh_cn\nfullscreen:true".into());
        assert!(config.validate().is_err());
        config.instances.clear();
        config.language = "unknown".into();
        assert!(config.validate().is_err());
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct GameDirBookmark {
    pub label: String,
    pub path: PathBuf,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub min_memory_mb: u32,
    pub auto_memory: bool,
    pub game_dir: PathBuf,
    pub game_dirs: Vec<GameDirBookmark>,
    pub java: String,
    pub username: String,
    pub memory_mb: u32,
    pub download_threads: usize,
    pub download_speed_limit_kbps: u64,
    pub isolated: bool,
    pub isolation_mode: String,
    pub jvm_args: String,
    pub game_args: String,
    pub width: u32,
    pub height: u32,
    pub last_version: Option<String>,
    pub instances: HashMap<String, InstanceSettings>,
    pub microsoft_client_id: String,
    pub download_source: String,
    pub optional_pack_files: bool,
    pub mod_zh_prefix: String,
    pub fullscreen: bool,
    pub server: String,
    pub quick_play_world: String,
    pub game_language: String,
    pub patch_natives: bool,
    pub language: String,
    pub dual_instance_mode: bool,
    pub pre_launch_command: String,
    pub wrapper_command: String,
    pub post_exit_command: String,
    pub proxy_url: String,
    pub prefer_discrete_gpu: bool,
    #[serde(skip)]
    pub(crate) active_profile: Option<(String, serde_json::Value)>,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            min_memory_mb: 0,
            auto_memory: false,
            game_dir: crate::paths::default_game_dir(),
            game_dirs: Vec::new(),
            java: "auto".into(),
            username: "Player".into(),
            memory_mb: 2048,
            download_threads: 6,
            download_speed_limit_kbps: 0,
            isolated: true,
            isolation_mode: "follow".into(),
            jvm_args: String::new(),
            game_args: String::new(),
            width: 960,
            height: 540,
            last_version: None,
            instances: HashMap::new(),
            microsoft_client_id: String::new(),
            download_source: "official".into(),
            optional_pack_files: true,
            mod_zh_prefix: "auto".into(),
            fullscreen: false,
            server: String::new(),
            quick_play_world: String::new(),
            game_language: "launcher".into(),
            patch_natives: true,
            language: "auto".into(),
            dual_instance_mode: false,
            pre_launch_command: String::new(),
            wrapper_command: String::new(),
            post_exit_command: String::new(),
            proxy_url: String::new(),
            prefer_discrete_gpu: true,
            active_profile: None,
        }
    }
}
impl Config {
    pub fn load() -> Result<Self> {
        let path = crate::paths::launcher_config_path();
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default())
            }
            Err(error) => return Err(error).context("读取 launcher.json 失败"),
        };
        serde_json::from_slice(&bytes).context("launcher.json 格式错误")
    }
    pub fn should_prefix_mod_zh(&self) -> bool {
        match self.mod_zh_prefix.as_str() {
            "true" => true,
            "false" => false,
            _ => matches!(
                crate::localization::UiLanguage::parse(&self.language),
                Ok(crate::localization::UiLanguage::Chinese
                    | crate::localization::UiLanguage::TraditionalChinese
                    | crate::localization::UiLanguage::ClassicalChinese)
            ),
        }
    }
    pub fn effective_game_dirs(&self) -> Vec<GameDirBookmark> {
        let mut out = self.game_dirs.clone();
        if !out.iter().any(|b| b.path == self.game_dir) {
            out.insert(
                0,
                GameDirBookmark {
                    label: "默认游戏目录".into(),
                    path: self.game_dir.clone(),
                },
            );
        }
        out
    }
    pub fn export_to_file(&self, path: &std::path::Path) -> Result<()> {
        self.validate()?;
        crate::storage::atomic_write(path, &serde_json::to_vec_pretty(self)?)?;
        Ok(())
    }
    pub fn import_from_file(path: &std::path::Path) -> Result<Self> {
        let bytes = fs::read(path).context("读取配置文件失败")?;
        let cfg: Self = serde_json::from_slice(&bytes).context("配置文件格式错误")?;
        cfg.validate()?;
        Ok(cfg)
    }
    pub fn save(&self) -> Result<()> {
        self.validate()?;
        let path = crate::paths::launcher_config_path();
        crate::storage::atomic_write(&path, &serde_json::to_vec_pretty(self)?)?;
        Ok(())
    }
    pub fn validate(&self) -> Result<()> {
        self.validate_values()?;
        let mut base = self.clone();
        base.instances.clear();
        for (id, settings) in &self.instances {
            crate::metadata::valid_id(id).with_context(|| format!("实例设置 ID 无效：{id}"))?;
            let mut effective = base.clone();
            settings.apply_to(&mut effective);
            effective
                .validate_values()
                .with_context(|| format!("实例 {id} 的设置无效"))?;
        }
        Ok(())
    }
    fn validate_values(&self) -> Result<()> {
        crate::localization::UiLanguage::parse(&self.language)?;
        crate::language_service::GameLanguage::parse(&self.game_language)?;
        crate::launch_options::QuickPlayTarget::from_config(self)?;
        crate::sources::validate(&self.download_source)?;
        let proxy = self.proxy_url.trim();
        if !proxy.is_empty() {
            let parsed = reqwest::Url::parse(proxy)
                .context("代理地址格式无效，应为 http://host:port 或 https://host:port")?;
            if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
                bail!("代理地址应为有效的 http:// 或 https:// 地址，留空表示不使用代理");
            }
            reqwest::Proxy::all(proxy).context("无效的 HTTP/HTTPS 代理配置")?;
        }
        if self.username.is_empty()
            || self.username.len() > 16
            || !self
                .username
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'_')
        {
            bail!("用户名应为 1–16 位英文字母、数字或下划线");
        }
        if !(512..=65536).contains(&self.memory_mb) {
            bail!("内存应为 512–65536 MB");
        }
        if self.min_memory_mb > 65536 {
            bail!("最小内存应为 0–65536 MB，0 表示由 Java 决定");
        }
        if self.java.trim().is_empty() || self.game_dir.as_os_str().is_empty() {
            bail!("Java 和游戏目录不能为空");
        }
        if !(1..=16).contains(&self.download_threads) {
            bail!("并发下载线程应为 1–16");
        }
        if self.download_speed_limit_kbps > 10_000_000 {
            bail!("下载限速不能超过 10000000 KB/s");
        }
        if !matches!(
            self.isolation_mode.as_str(),
            "follow" | "smart" | "all" | "off"
        ) {
            bail!("隔离策略应为 follow、smart、all 或 off");
        }
        if !matches!(self.mod_zh_prefix.as_str(), "auto" | "true" | "false") {
            bail!("Mod 译名前缀设置应为 auto、true 或 false");
        }
        if !(320..=16384).contains(&self.width) || !(240..=16384).contains(&self.height) {
            bail!("窗口宽高超出允许范围");
        }
        let parser = crate::argument_service::ArgumentParser::current();
        for (name, value) in [
            ("JVM 参数", &self.jvm_args),
            ("游戏参数", &self.game_args),
            ("启动前命令", &self.pre_launch_command),
            ("包装启动命令", &self.wrapper_command),
            ("退出后命令", &self.post_exit_command),
        ] {
            parser
                .parse(value)
                .with_context(|| format!("{name}格式错误"))?;
        }
        Ok(())
    }
    pub fn effective(&self, id: &str) -> Result<Self> {
        let source = crate::instance_config_service::FileInstanceConfigSource {
            game_dir: &self.game_dir,
            profile: self
                .active_profile
                .as_ref()
                .filter(|(target, _)| target == id)
                .map(|(_, profile)| profile),
        };
        crate::instance_config_service::InstanceConfigResolver::new(self, &source).resolve(id)
    }
    pub(crate) fn with_profile(&self, id: &str, profile: &serde_json::Value) -> Self {
        let mut config = self.clone();
        config.active_profile = Some((id.into(), profile.clone()));
        config
    }
    /// Computes the effective instance path without creating or canonicalizing it.
    pub(crate) fn instance_path(&self, id: &str) -> Result<PathBuf> {
        crate::metadata::valid_id(id)?;
        Ok(if self.isolated {
            self.game_dir.join("versions").join(id)
        } else {
            self.game_dir.clone()
        })
    }
    pub fn instance_dir(&self, id: &str) -> Result<PathBuf> {
        crate::metadata::valid_id(id)?;
        let root = self.root()?;
        let dir = if self.isolated {
            root.join("versions").join(id)
        } else {
            root
        };
        fs::create_dir_all(&dir)?;
        Ok(dir)
    }
    pub fn root(&self) -> Result<PathBuf> {
        fs::create_dir_all(&self.game_dir)?;
        Ok(crate::paths::for_java(&fs::canonicalize(&self.game_dir)?))
    }
}

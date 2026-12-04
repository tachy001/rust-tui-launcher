use super::{
    editor::{EditKind, Editor},
    state::{parse_bool, ConfirmModal, PaneFocus, PrimaryPage, WorkKind},
    view::AccountExt,
    App,
};
use crate::{
    backend::{self, Backend, Message},
    loader::Loader,
    localization::tr,
    mods,
    task::TaskControl,
    version,
};
use anyhow::{bail, Context, Result};
use std::{
    path::{Path, PathBuf},
    thread,
};

impl App {
    pub(super) fn work(
        &mut self,
        kind: WorkKind,
        task: impl FnOnce(Backend) -> Result<String> + Send + 'static,
    ) {
        if self.task.is_some() {
            self.log(tr("已有任务正在运行"));
            return;
        }
        self.task = Some(kind);
        self.task_handoff = false;
        self.task_result = None;
        self.task_popup = kind != WorkKind::Game;
        self.pause_allowed = kind == WorkKind::Download;
        self.control = TaskControl::default();
        self.paused = false;
        self.progress = (tr("准备中").into(), 0, 0);
        self.transfer = None;
        self.device_code = None;
        let tx = self.tx.clone();
        let control = self.control.clone();
        let source = self.config.download_source.clone();
        let language = self.config.language.clone();
        crate::download::set_global_proxy(&self.config.proxy_url);
        crate::download::GLOBAL_SPEED_LIMIT_BPS.store(
            self.config.download_speed_limit_kbps.saturating_mul(1024),
            std::sync::atomic::Ordering::Relaxed,
        );
        thread::spawn(move || {
            crate::localization::set(&language);
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                Backend::new(tx.clone()).and_then(|mut b| {
                    b.control = control;
                    b.source = source;
                    task(b)
                })
            }))
            .unwrap_or_else(|_| Err(anyhow::anyhow!("后台任务异常终止")))
            .map_err(|e| format!("{e:#}"));
            let _ = tx.send(Message::Done(result));
        });
    }

    pub(super) fn refresh(&mut self) {
        self.refresh_local_instances();
        match self.page {
            PrimaryPage::Downloads => {
                self.fetch_catalog();
            }
            PrimaryPage::Settings if self.settings_cat == 5 => {
                self.refresh_trash();
                self.log(tr("回收站列表已刷新"));
            }
            _ => {
                self.log(tr("本地版本已刷新"));
            }
        }
    }

    pub(super) fn refresh_local_instances(&mut self) {
        self.local = backend::installed(&self.config);
        self.names = crate::instances::names(&self.config);
        self.instance_metas = crate::instances::metadata_map(&self.config);
        self.summaries = crate::instance_summary_service::summarize_all(&self.config, &self.local);
        self.restore_instance_selection();
        self.sync_managed_data();
    }

    pub(super) fn fetch_catalog(&mut self) {
        self.work(WorkKind::Download, |b| {
            b.catalog()?;
            Ok("版本目录已更新".into())
        });
    }

    pub(super) fn refresh_trash(&mut self) {
        match crate::instances::trash_list(&self.config) {
            Ok(entries) => {
                self.trash = entries;
                self.trash_sel = self.trash_sel.min(self.trash.len().saturating_sub(1));
            }
            Err(e) => self.log(e.to_string()),
        }
    }

    pub(super) fn launch_instance(&mut self, id: String) {
        if self.running_games.iter().any(|g| g.id == id) {
            self.log(tformat!("实例 {id} 正在运行中", id = id));
            return;
        }
        self.config.last_version = Some(id.clone());
        if let Err(e) = self.config.save() {
            self.log(e.to_string());
            return;
        }
        self.spawn_game_session(id, self.config.clone());
    }

    fn spawn_game_session(&mut self, id: String, config: crate::config::Config) {
        let control = TaskControl::default();
        self.running_games
            .push(super::state::RunningGame { id: id.clone() });
        let tx = self.tx.clone();
        let source = config.download_source.clone();
        let language = config.language.clone();
        self.log(tformat!("正在后台启动实例 {id}…", id = id));
        thread::spawn(move || {
            crate::localization::set(&language);
            let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                Backend::new(tx.clone()).and_then(|mut b| {
                    b.control = control;
                    b.source = source;
                    b.launch(&config, &id)
                })
            }))
            .unwrap_or_else(|_| Err(anyhow::anyhow!("游戏启动线程异常终止")));
            let crash_summary = if let Err(err) = res {
                let msg = format!("{err:#}");
                let _ = tx.send(Message::Log(format!("[{id}] {msg}")));
                let diag = crate::diagnostics::analyze(&config, &id, None)
                    .map(|d| d.summary())
                    .unwrap_or(msg);
                Some(diag)
            } else {
                let _ = tx.send(Message::Log(format!("[{id}] 游戏已正常退出")));
                None
            };
            let _ = tx.send(Message::GameFinished { id, crash_summary });
        });
    }

    pub(super) fn launch_world_quickplay(&mut self, id: String, world: String) {
        if self.task.is_some() {
            self.log(tr("请等待当前任务完成"));
            return;
        }
        let mut config = self.config.clone();
        let entry = config.instances.entry(id.clone()).or_default();
        entry.quick_play_world = Some(world);
        entry.server = Some(String::new());
        if let Err(e) = config.validate() {
            self.log(format!("{e:#}"));
            return;
        }
        self.work(WorkKind::Game, move |b| {
            b.launch(&config, &id)?;
            Ok("游戏已退出".into())
        });
    }

    pub(super) fn launch_server_quickplay(&mut self, id: String, ip: String) {
        if self.task.is_some() {
            self.log(tr("请等待当前任务完成"));
            return;
        }
        let mut config = self.config.clone();
        let entry = config.instances.entry(id.clone()).or_default();
        entry.server = Some(ip);
        entry.quick_play_world = Some(String::new());
        if let Err(e) = config.validate() {
            self.log(format!("{e:#}"));
            return;
        }
        self.work(WorkKind::Game, move |b| {
            b.launch(&config, &id)?;
            Ok("游戏已退出".into())
        });
    }

    pub(super) fn ping_selected_server(&mut self) {
        let Some(entry) = self.server_list.get(self.server_sel).cloned() else {
            return;
        };
        self.work(WorkKind::Other, move |_| {
            let status = crate::server_list_service::ping_server(&entry.ip)?;
            Ok(format!(
                "{} ({})\n延迟：{} ms\n版本：{}\n在线：{}/{}\nMOTD：{}",
                entry.name,
                status.address,
                status.latency_ms,
                status.version_name,
                status.online_players,
                status.max_players,
                status.motd
            ))
        });
    }

    pub(super) fn trigger_overview_action(&mut self, index: usize) {
        let Some(id) = self.active_instance() else {
            self.log(tr("请先在实例列表选择一个已安装实例"));
            self.focus = PaneFocus::Left;
            return;
        };
        if self.task.is_some() && !matches!(index, 4) {
            self.task_popup = true;
            return;
        }
        match index {
            0 => self.launch_instance(id),
            1 => {
                let config = self.config.clone();
                self.work(WorkKind::Download, move |b| {
                    b.repair(&config, &id)?;
                    Ok(tformat!("{id} 已校验修复", id = id))
                });
            }
            2 => {
                let config = self.config.clone();
                self.work(WorkKind::Download, move |b| {
                    let runtime = b.install_java_for_version(&config, &id)?;
                    Ok(tformat!(
                        "Java {} 已就绪：{}",
                        runtime.major(),
                        runtime.path.display()
                    ))
                });
            }
            3 => match crate::diagnostics::analyze(&self.config, &id, None) {
                Ok(diagnosis) => {
                    let summary = diagnosis.summary();
                    for line in summary.lines() {
                        self.log(line);
                    }
                    self.task_result = Some((tr("启动诊断").into(), summary));
                    self.result_scroll = 0;
                }
                Err(error) => self.log(tformat!("诊断失败：{error}", error = error)),
            },
            4 => {
                let result = self
                    .config
                    .effective(&id)
                    .and_then(|config| config.instance_dir(&id))
                    .and_then(|dir| crate::logs::recent(&dir.join("tui-mc-game.log")));
                match result {
                    Ok(lines) => {
                        for line in lines {
                            self.log(tformat!("游戏 · {line}", line = line));
                        }
                        self.show_logs();
                    }
                    Err(e) => self.log(tformat!("读取日志失败：{e}", e = e)),
                }
            }
            5 => {
                self.editor_instance = Some(id.clone());
                self.editor = Some(Editor::new(
                    EditKind::NameInstance,
                    self.names.get(&id).cloned().unwrap_or(id),
                ));
            }
            6 => {
                self.editor_instance = Some(id.clone());
                let desc = self
                    .instance_metas
                    .get(&id)
                    .map(|m| m.description.clone())
                    .unwrap_or_default();
                self.editor = Some(Editor::new(EditKind::InstanceDescription, desc));
            }
            7 => {
                self.editor_instance = Some(id.clone());
                self.editor = Some(Editor::new(EditKind::CloneInstance, format!("{id}-copy")));
            }
            8 => {
                let display = self.names.get(&id).cloned().unwrap_or_else(|| id.clone());
                self.export_wizard = Some(super::state::ExportWizardState {
                    instance_id: id.clone(),
                    output_path: format!("{id}.mrpack"),
                    options: crate::pack::ExportOptions::default_for(display),
                    selected: 0,
                });
            }
            9 => {
                self.editor_instance = Some(id.clone());
                let ext = if cfg!(windows) { "bat" } else { "sh" };
                self.editor = Some(Editor::new(
                    EditKind::ExportLaunchScript,
                    format!("{id}-launch.{ext}"),
                ));
            }
            10 => match crate::instances::open_instance_dir(&self.config, &id) {
                Ok(dir) => self.log(tformat!("已打开实例目录：{}", dir.display())),
                Err(e) => self.log(format!("{e:#}")),
            },
            11 => {
                self.open_screenshot_gallery(&id);
            }
            12 => {
                self.editor_instance = Some(id.clone());
                self.editor = Some(Editor::new(
                    EditKind::ExportDiagnosis,
                    format!("{id}-diagnosis.zip"),
                ));
            }
            13 => {
                let res = crate::instances::toggle_hidden(&self.config, &id).map(|hidden| {
                    if hidden {
                        "实例已隐藏（在实例列表按 Shift+H 可随时查看）".into()
                    } else {
                        "实例已恢复在列表中显示".into()
                    }
                });
                self.report(res);
                self.refresh_local_instances();
            }
            14 => {
                self.confirm = Some(ConfirmModal::RemoveInstance(id));
            }
            _ => {}
        }
    }

    pub(super) fn save_setting(
        &mut self,
        scope: Option<&str>,
        index: usize,
        value: &str,
    ) -> Result<()> {
        let mut candidate = self.config.clone();
        if let Some(id) = scope {
            let instance = candidate.instances.entry(id.to_owned()).or_default();
            match index {
                1 => instance.java = Some(value.into()),
                2 => instance.memory_mb = Some(value.parse().context("内存必须为整数 MB")?),
                4 => instance.isolated = Some(parse_bool(value)?),
                5 => instance.jvm_args = Some(value.into()),
                6 => instance.game_args = Some(value.into()),
                8 => instance.width = Some(value.parse().context("宽度必须为整数")?),
                9 => instance.height = Some(value.parse().context("高度必须为整数")?),
                13 => instance.fullscreen = Some(parse_bool(value)?),
                14 => {
                    let trimmed = value.trim().to_owned();
                    if !trimmed.is_empty() {
                        instance.quick_play_world = Some(String::new());
                    }
                    instance.server = Some(trimmed);
                }
                15 => instance.game_language = Some(value.trim().into()),
                17 => {
                    let trimmed = value.trim().to_owned();
                    if !trimmed.is_empty() {
                        instance.server = Some(String::new());
                    }
                    instance.quick_play_world = Some(trimmed);
                }
                18 => instance.patch_natives = Some(parse_bool(value)?),
                19 => instance.auto_memory = Some(parse_bool(value)?),
                20 => instance.min_memory_mb = Some(value.parse().context("内存必须为整数 MB")?),
                22 => instance.pre_launch_command = Some(value.into()),
                23 => instance.wrapper_command = Some(value.into()),
                24 => instance.post_exit_command = Some(value.into()),
                29 => instance.prefer_discrete_gpu = Some(parse_bool(value)?),
                _ => bail!("此项为全局设置，请在全局设置页修改"),
            }
            crate::instances::save_settings(&candidate, id)?;
        } else {
            match index {
                0 => candidate.username = value.into(),
                1 => candidate.java = value.into(),
                2 => candidate.memory_mb = value.parse().context("内存必须为整数 MB")?,
                3 => candidate.game_dir = value.into(),
                4 => candidate.isolated = parse_bool(value)?,
                5 => candidate.jvm_args = value.into(),
                6 => candidate.game_args = value.into(),
                7 => candidate.download_threads = value.parse().context("线程数必须为整数")?,
                8 => candidate.width = value.parse().context("宽度必须为整数")?,
                9 => candidate.height = value.parse().context("高度必须为整数")?,
                10 => candidate.microsoft_client_id = value.trim().into(),
                11 => candidate.download_source = value.trim().into(),
                12 => candidate.optional_pack_files = parse_bool(value)?,
                13 => candidate.fullscreen = parse_bool(value)?,
                14 => {
                    candidate.server = value.trim().into();
                    if !candidate.server.is_empty() {
                        candidate.quick_play_world.clear();
                    }
                }
                15 => candidate.game_language = value.trim().into(),
                16 => candidate.language = value.trim().into(),
                17 => {
                    candidate.quick_play_world = value.trim().into();
                    if !candidate.quick_play_world.is_empty() {
                        candidate.server.clear();
                    }
                }
                18 => candidate.patch_natives = parse_bool(value)?,
                19 => candidate.auto_memory = parse_bool(value)?,
                20 => candidate.min_memory_mb = value.parse().context("内存必须为整数 MB")?,
                21 => candidate.dual_instance_mode = parse_bool(value)?,
                22 => candidate.pre_launch_command = value.into(),
                23 => candidate.wrapper_command = value.into(),
                24 => candidate.post_exit_command = value.into(),
                25 => candidate.isolation_mode = value.trim().into(),
                26 => {
                    candidate.download_speed_limit_kbps =
                        value.trim().parse().context("限速必须为整数 KB/s")?;
                }
                27 => candidate.mod_zh_prefix = value.trim().into(),
                28 => candidate.proxy_url = value.trim().into(),
                29 => candidate.prefer_discrete_gpu = parse_bool(value)?,
                _ => bail!("无效设置项"),
            }
            candidate.save()?;
        }
        self.config = candidate;
        crate::download::set_global_proxy(&self.config.proxy_url);
        crate::localization::set(&self.config.language);
        self.refresh_local_instances();
        self.log(tr("设置已保存"));
        Ok(())
    }

    pub(super) fn edit_or_toggle_setting(
        &mut self,
        scope: Option<String>,
        index: usize,
        quick_cycle: bool,
    ) {
        if self.task.is_some() {
            self.log(tr("请等待任务完成再修改设置"));
            return;
        }
        let current = self.setting_value(scope.as_deref(), index);
        if matches!(index, 4 | 12 | 13 | 18 | 19 | 21 | 29) {
            let result = parse_bool(&current).and_then(|val| {
                self.save_setting(scope.as_deref(), index, if val { "false" } else { "true" })
            });
            if let Err(err) = result {
                self.log(format!("{err:#}"));
            }
            return;
        }
        if index == 16 && scope.is_none() {
            let language = crate::localization::UiLanguage::parse(&self.config.language).ok();
            let pos = if crate::localization::UiLanguage::is_system(&self.config.language) {
                0
            } else {
                crate::localization::UiLanguage::ALL
                    .iter()
                    .position(|v| Some(*v) == language)
                    .map(|i| i + 1)
                    .unwrap_or(0)
            };
            self.language_picker = Some(pos);
            return;
        }
        if index == 3 && scope.is_none() {
            let dirs = self.config.effective_game_dirs();
            let pos = dirs
                .iter()
                .position(|d| d.path == self.config.game_dir)
                .unwrap_or(0);
            self.game_dir_picker = Some(pos);
            return;
        }
        if index == 11 && scope.is_none() {
            let pos = match self.config.download_source.as_str() {
                "auto" => 0,
                "bmclapi" => 1,
                "official" => 2,
                _ => 3,
            };
            self.download_source_picker = Some(pos);
            return;
        }
        if index == 25 && scope.is_none() {
            let next = match current.as_str() {
                "follow" => "smart",
                "smart" => "all",
                "all" => "off",
                _ => "follow",
            };
            if let Err(err) = self.save_setting(None, 25, next) {
                self.log(format!("{err:#}"));
            }
            return;
        }
        if index == 27 && scope.is_none() {
            let next = match current.as_str() {
                "auto" => "true",
                "true" => "false",
                _ => "auto",
            };
            if let Err(err) = self.save_setting(None, 27, next) {
                self.log(format!("{err:#}"));
            }
            return;
        }
        if quick_cycle {
            if index == 5 {
                self.jvm_preset_picker = Some((0, scope));
                return;
            }
            if index == 15 {
                let next = match current.as_str() {
                    "launcher" => "zh_cn",
                    "zh_cn" => "en_us",
                    "en_us" => "keep",
                    _ => "launcher",
                };
                if let Err(err) = self.save_setting(scope.as_deref(), 15, next) {
                    self.log(format!("{err:#}"));
                }
                return;
            }
        }
        let kind = if scope.is_some() {
            EditKind::InstanceSetting(index)
        } else {
            EditKind::GlobalSetting(index)
        };
        self.editor_instance = scope;
        self.editor = Some(Editor::new(kind, current));
    }

    pub(super) fn reset_single_setting(&mut self, id: &str, index: usize) {
        if self.task.is_some() {
            self.log(tr("请等待任务完成再修改设置"));
            return;
        }
        let res = crate::instances::clear_setting_field(&mut self.config, id, index);
        self.report(res.map(|_| tr("已恢复该项为继承全局设置").into()));
        self.sync_managed_data();
    }

    pub(super) fn choose_loader(
        &mut self,
        kind: crate::loader_catalog::InstallerKind,
        from_remote: bool,
    ) {
        let game = if from_remote {
            let Some(remote) = self.selected_remote() else {
                if self.remote.is_empty() {
                    self.fetch_catalog();
                }
                return;
            };
            self.pending_loader_target = Some((None, false));
            remote.id
        } else {
            let Some(id) = self.active_instance() else {
                self.log(tr("请先在实例列表选择一个已安装实例"));
                return;
            };
            let mc = match self
                .config
                .root()
                .and_then(|root| version::resolve(&root, &id))
            {
                Ok(resolved) => version::base_mc_version(&resolved),
                Err(e) => {
                    self.log(e.to_string());
                    return;
                }
            };
            let in_place = !self.config.dual_instance_mode
                || self.is_instance_modded(&id)
                || (kind == crate::loader_catalog::InstallerKind::OptiFine
                    && self
                        .summaries
                        .get(&id)
                        .is_some_and(|s| s.optifine_version.is_some()));
            self.pending_loader_target = Some((in_place.then_some(id), in_place));
            mc
        };
        self.work(WorkKind::Other, move |b| {
            let versions = b.loader_versions(kind, &game)?;
            let _ = b.tx.send(Message::LoaderVersions {
                kind,
                game,
                versions,
            });
            Ok("选择加载器版本后按 Enter 安装，Esc 取消".into())
        });
    }

    pub(super) fn install_loader_shortcut(&mut self, loader: Loader, from_remote: bool) {
        self.choose_loader(
            match loader {
                Loader::Fabric => crate::loader_catalog::InstallerKind::Fabric,
                Loader::Quilt => crate::loader_catalog::InstallerKind::Quilt,
            },
            from_remote,
        );
    }

    pub(super) fn install_forge_shortcut(
        &mut self,
        kind: crate::forge::ForgeKind,
        from_remote: bool,
    ) {
        self.choose_loader(
            match kind {
                crate::forge::ForgeKind::Forge => crate::loader_catalog::InstallerKind::Forge,
                crate::forge::ForgeKind::NeoForge => crate::loader_catalog::InstallerKind::NeoForge,
            },
            from_remote,
        );
    }

    pub(super) fn trigger_download_action(&mut self, action: usize) {
        if action == 6 {
            if self.task.is_none() {
                self.file_picker = Some(super::file_picker::FilePickerModal::open(
                    super::file_picker::FilePickPurpose::ImportModpack,
                    &self.config.game_dir,
                ));
            }
            return;
        }
        if action == 7 {
            if self.task.is_none() {
                self.editor = Some(Editor::new(EditKind::ModpackQuery, String::new()));
            }
            return;
        }
        if action == 8 {
            if self.task.is_none() {
                if let Some(remote) = self.selected_remote() {
                    let ver = remote.id;
                    self.work(WorkKind::Other, move |b| {
                        crate::mc_news_service::fetch_patch_note_text(&b.client, &ver)
                    });
                } else {
                    self.log(tr("请先获取并选择一个 Minecraft 版本"));
                }
            }
            return;
        }
        if self.remote.is_empty() {
            self.fetch_catalog();
            return;
        }
        match action {
            0 => {
                if let Some(remote) = self.selected_remote() {
                    let config = self.config.clone();
                    self.work(WorkKind::Download, move |b| {
                        b.install(&config, &remote)?;
                        Ok(tformat!("{} 安装完成", remote.id))
                    });
                }
            }
            1 => self.install_loader_shortcut(Loader::Fabric, true),
            2 => self.install_forge_shortcut(crate::forge::ForgeKind::NeoForge, true),
            3 => self.install_forge_shortcut(crate::forge::ForgeKind::Forge, true),
            4 => self.install_loader_shortcut(Loader::Quilt, true),
            5 => self.choose_loader(crate::loader_catalog::InstallerKind::OptiFine, true),
            _ => {}
        }
    }

    pub(super) fn trigger_account_action(&mut self, action: usize) {
        if self.task.is_some() {
            self.task_popup = true;
            return;
        }
        match action {
            0 => {
                if let Some(account) = self.accounts.entries.get(self.account_sel) {
                    let id = account.id.clone();
                    let result = self.accounts.select(&id);
                    self.report(result.map(|_| tr("账户已切换").into()));
                } else {
                    self.editor = Some(Editor::new(
                        EditKind::OfflineAccount,
                        self.config.username.clone(),
                    ));
                }
            }
            1 => {
                let config = self.config.clone();
                self.work(WorkKind::Other, move |b| b.login_microsoft(&config));
                self.show_logs();
            }
            2 => {
                let config = self.config.clone();
                self.work(WorkKind::Other, move |b| b.login_microsoft_device(&config));
            }
            3 => {
                if let Some(account) = self.accounts.entries.get(self.account_sel) {
                    let id = account.id.clone();
                    self.work(WorkKind::Other, move |b| b.refresh_account_by_id(&id));
                } else {
                    self.log(tr("请先在账户列表选择一个微软正版账户"));
                }
            }
            4 => {
                self.editor = Some(Editor::new(
                    EditKind::OfflineAccount,
                    self.config.username.clone(),
                ));
            }
            5 => {
                self.pending_ygg = None;
                self.ygg_server_picker = Some(0);
            }
            6 => {
                let target_acc = self
                    .accounts
                    .entries
                    .get(self.account_sel)
                    .filter(|a| a.kind == crate::accounts::AccountKind::Offline)
                    .or_else(|| {
                        self.accounts
                            .active()
                            .filter(|a| a.kind == crate::accounts::AccountKind::Offline)
                    });
                if let Some(acc) = target_acc {
                    let uuid = acc
                        .id
                        .strip_prefix("offline:")
                        .unwrap_or(&acc.profile_uuid)
                        .to_owned();
                    self.pending_skin_uuid = Some(uuid);
                    self.file_picker = Some(super::file_picker::FilePickerModal::open(
                        super::file_picker::FilePickPurpose::BindAccountSkin,
                        &self.config.game_dir,
                    ));
                } else {
                    self.log(tr("请先选择或添加一个离线账户"));
                }
            }
            7 => {
                self.editor = Some(Editor::new(EditKind::CurseKey, String::new()));
            }
            8 => {
                let mut picker = super::file_picker::FilePickerModal::open(
                    super::file_picker::FilePickPurpose::ImportAccounts,
                    &self.config.game_dir,
                );
                for (label, dir) in crate::account_import_service::discover_external_account_files()
                {
                    let leaked: &'static str = match label.as_str() {
                        "PrismLauncher" => "PrismLauncher",
                        "MultiMC" => "MultiMC",
                        "HMCL" => "HMCL",
                        _ => "外部启动器",
                    };
                    picker.bookmarks.push((leaked, dir));
                }
                self.file_picker = Some(picker);
            }
            9 => {
                if let Some(account) = self.accounts.entries.get(self.account_sel) {
                    self.confirm = Some(ConfirmModal::RemoveAccount {
                        id: account.id.clone(),
                        name: account.name.clone(),
                    });
                }
            }
            _ => {}
        }
    }

    pub(super) fn search_online_mods(&mut self, query: String, offset: u64) {
        let Some(id) = self.active_instance() else {
            self.log(tr("请先在实例列表选择一个已安装实例"));
            return;
        };
        let config = self.config.clone();
        let source = self.online_source;
        self.work(WorkKind::Other, move |b| {
            let result = match source {
                super::state::OnlineSource::Modrinth => {
                    b.search_mods(&config, &id, &query, offset)?
                }
                super::state::OnlineSource::CurseForge => {
                    let target = crate::modrinth::target(&config, &id)?;
                    crate::curseforge_search_service::search_projects(
                        &b,
                        &config.download_source,
                        6,
                        &query,
                        Some(&target.minecraft),
                        Some(&target.loader),
                        offset,
                    )?
                }
            };
            let total = result.total_hits;
            let _ = b.tx.send(Message::ModSearch {
                instance: id,
                query,
                result,
                updates: false,
            });
            Ok(tformat!("找到 {total} 个兼容项目", total = total))
        });
    }

    pub(super) fn install_online_mod(&mut self, project: String, version: Option<String>) {
        if let Some(id) = self.active_instance() {
            let config = self.config.clone();
            self.work(WorkKind::Download, move |b| {
                if project.starts_with("cf:") {
                    let files = crate::curseforge_search_service::install_cf_mod(
                        &b,
                        &config,
                        &id,
                        &project,
                        version.as_deref(),
                    )?;
                    Ok(tformat!("已安装 {}", files.join(", ")))
                } else {
                    b.install_mod(&config, &id, &project, version.as_deref())
                }
            });
        }
    }

    pub(super) fn load_mod_versions(&mut self) {
        if let (Some(id), Some(result)) = (self.active_instance(), &self.mod_search) {
            if let Some(hit) = result.hits.get(self.mod_sel) {
                let project = hit.project_id.clone();
                let config = self.config.clone();
                self.work(WorkKind::Other, move |b| {
                    let versions = if let Some(cf_str) = project.strip_prefix("cf:") {
                        let cf_id: u64 = cf_str.parse().context("无效的 CurseForge 项目 ID")?;
                        let target = crate::modrinth::target(&config, &id)?;
                        crate::curseforge_search_service::list_mod_versions(
                            &b,
                            &config.download_source,
                            cf_id,
                            &target,
                        )?
                    } else {
                        b.mod_versions(&config, &id, &project)?
                    };
                    let count = versions.len();
                    let _ = b.tx.send(Message::ModVersions {
                        instance: id,
                        project,
                        versions,
                    });
                    Ok(tformat!(
                        "{count} 个兼容版本，Enter 安装所选版本",
                        count = count
                    ))
                });
            }
        }
    }

    pub(super) fn check_mod_updates(&mut self) {
        if let Some(id) = self.active_instance() {
            let config = self.config.clone();
            self.work(WorkKind::Other, move |b| {
                let hits = b.mod_updates(&config, &id)?;
                let total = hits.len() as u64;
                let _ = b.tx.send(Message::ModSearch {
                    instance: id,
                    query: "可用更新".into(),
                    result: crate::modrinth::SearchResult {
                        hits,
                        total_hits: total,
                        offset: 0,
                    },
                    updates: true,
                });
                Ok(tformat!(
                    "发现 {total} 个在线管理项目可更新，Enter 安装",
                    total = total
                ))
            });
        }
    }

    pub(super) fn open_removed_mods(&mut self) {
        let Some(id) = self.active_instance() else {
            return;
        };
        match mods::removed(&self.config, &id) {
            Ok(list) => {
                self.mod_removed = Some(list);
                self.mod_sel = 0;
            }
            Err(e) => self.log(format!("{e:#}")),
        }
    }

    pub(super) fn audit_mods(&mut self) {
        let Some(id) = self.active_instance() else {
            return;
        };
        match crate::mod_conflict_service::audit_instance(&self.config, &id) {
            Ok(msg) => {
                self.log(&msg);
                self.task_result = Some((tr("依赖检查通过").into(), msg));
                self.result_scroll = 0;
            }
            Err(err) => {
                let msg = format!("{err:#}");
                self.log(&msg);
                self.task_result = Some((tr("依赖检查未通过").into(), msg));
                self.result_scroll = 0;
            }
        }
    }

    pub(super) fn toggle_pin_selected(&mut self) {
        let Some(id) = self.selected_instance() else {
            return;
        };
        match crate::instances::toggle_pin(&self.config, &id) {
            Ok(pinned) => {
                self.refresh_local_instances();
                self.log(if pinned {
                    tformat!("已置顶实例：{id}", id = id)
                } else {
                    tformat!("已取消置顶：{id}", id = id)
                });
            }
            Err(e) => self.log(format!("{e:#}")),
        }
    }

    pub(super) fn show_selected_mod_info(&mut self) {
        let Some(entry) = self
            .visible_local_mods()
            .get(self.mod_sel)
            .cloned()
            .cloned()
        else {
            return;
        };
        let mut lines = vec![
            tformat!("文件：{}", entry.filename),
            tformat!(
                "状态：{}",
                if entry.enabled {
                    tr("已启用")
                } else {
                    tr("已禁用")
                }
            ),
            tformat!("大小：{}", crate::worlds::format_bytes(entry.size)),
        ];
        if let Some(meta) = entry.metadata {
            lines.push(tformat!("名称：{}", meta.name));
            lines.push(tformat!("ID：{}", meta.id));
            if !meta.version.is_empty() {
                lines.push(tformat!("版本：{}", meta.version));
            }
            lines.push(tformat!("加载器：{}", meta.loader));
            if !meta.authors.is_empty() {
                lines.push(tformat!("作者：{}", meta.authors.join(", ")));
            }
            if !meta.description.is_empty() {
                lines.push(String::new());
                lines.push(meta.description);
            }
        }
        self.task_result = Some((tr("Mod 详细信息").into(), lines.join("\n")));
        self.result_scroll = 0;
    }

    pub(super) fn open_removed_packs(&mut self) {
        let Some(id) = self.active_instance() else {
            return;
        };
        match crate::content_pack_service::removed(&self.config, &id, self.pack_kind) {
            Ok(list) => {
                self.pack_removed = Some(list);
                self.pack_sel = 0;
            }
            Err(e) => self.log(format!("{e:#}")),
        }
    }

    pub(super) fn search_online_packs(&mut self, query: String, offset: u64) {
        let Some(id) = self.active_instance() else {
            self.log(tr("请先在实例列表选择一个已安装实例"));
            return;
        };
        let config = self.config.clone();
        let kind = self.pack_kind;
        let source = self.online_source;
        self.work(WorkKind::Other, move |b| {
            let result = match source {
                super::state::OnlineSource::Modrinth => {
                    b.search_content_packs(&config, &id, kind, &query, offset)?
                }
                super::state::OnlineSource::CurseForge => {
                    let mc = config
                        .root()
                        .ok()
                        .and_then(|r| crate::version::resolve(&r, &id).ok())
                        .map(|rv| crate::version::base_mc_version(&rv));
                    let class_id = match kind {
                        crate::content_pack_service::PackKind::ResourcePack => 12,
                        crate::content_pack_service::PackKind::ShaderPack => 6552,
                        crate::content_pack_service::PackKind::Schematic => 12,
                    };
                    crate::curseforge_search_service::search_projects(
                        &b,
                        &config.download_source,
                        class_id,
                        &query,
                        mc.as_deref(),
                        None,
                        offset,
                    )?
                }
            };
            let total = result.total_hits;
            let _ = b.tx.send(Message::ContentPackSearch {
                instance: id,
                kind,
                query,
                result,
            });
            Ok(tformat!("找到 {total} 个兼容项目", total = total))
        });
    }

    pub(super) fn install_online_pack(&mut self, project: String) {
        let Some(id) = self.active_instance() else {
            return;
        };
        let config = self.config.clone();
        let kind = self.pack_kind;
        self.work(WorkKind::Download, move |b| {
            let file = if project.starts_with("cf:") {
                let root = config.root()?;
                let resolved = crate::version::resolve(&root, &id)?;
                let mc = crate::version::base_mc_version(&resolved);
                let dir = config
                    .effective(&id)?
                    .instance_dir(&id)?
                    .join(kind.subdir());
                crate::curseforge_search_service::install_cf_archive_to_dir(
                    &b,
                    &config.download_source,
                    &project,
                    &mc,
                    &dir,
                )?
            } else {
                b.install_content_pack(&config, &id, kind, &project, None)?
            };
            Ok(tformat!("已安装 {file}", file = file))
        });
    }

    pub(super) fn search_online_datapacks(&mut self, world: String, query: String, offset: u64) {
        let Some(id) = self.active_instance() else {
            return;
        };
        let config = self.config.clone();
        let source = self.online_source;
        self.work(WorkKind::Other, move |b| {
            let result = match source {
                super::state::OnlineSource::Modrinth => {
                    b.search_datapacks(&config, &id, &query, offset)?
                }
                super::state::OnlineSource::CurseForge => {
                    let mc = config
                        .root()
                        .ok()
                        .and_then(|r| crate::version::resolve(&r, &id).ok())
                        .map(|rv| crate::version::base_mc_version(&rv));
                    crate::curseforge_search_service::search_projects(
                        &b,
                        &config.download_source,
                        6945,
                        &query,
                        mc.as_deref(),
                        None,
                        offset,
                    )?
                }
            };
            let total = result.total_hits;
            let _ = b.tx.send(Message::DatapackSearch {
                instance: id,
                world,
                query,
                result,
            });
            Ok(tformat!("找到 {total} 个数据包项目", total = total))
        });
    }

    pub(super) fn install_online_datapack(&mut self, world: String, project: String) {
        let Some(id) = self.active_instance() else {
            return;
        };
        let config = self.config.clone();
        self.work(WorkKind::Download, move |b| {
            let file = b.install_online_datapack(&config, &id, &world, &project)?;
            Ok(tformat!("已安装数据包 {file}", file = file))
        });
    }

    pub(super) fn search_modpacks(
        &mut self,
        query: String,
        mc_version: Option<String>,
        offset: u64,
    ) {
        let source = self.online_source;
        let dl_source = self.config.download_source.clone();
        self.work(WorkKind::Other, move |b| {
            let result = match source {
                super::state::OnlineSource::Modrinth => {
                    b.search_modpacks(&query, mc_version.as_deref(), offset)?
                }
                super::state::OnlineSource::CurseForge => {
                    crate::curseforge_search_service::search_projects(
                        &b,
                        &dl_source,
                        4471,
                        &query,
                        mc_version.as_deref(),
                        None,
                        offset,
                    )?
                }
            };
            let total = result.total_hits;
            let _ = b.tx.send(Message::ModpackSearch {
                query,
                mc_version,
                result,
            });
            Ok(tformat!("找到 {total} 个整合包项目", total = total))
        });
    }

    pub(super) fn open_screenshot_gallery(&mut self, id: &str) {
        match crate::screenshot_service::list_screenshots(&self.config, id) {
            Ok(entries) => {
                let preview_lines = entries
                    .first()
                    .and_then(|e| {
                        crate::screenshot_service::render_screenshot_preview(&e.path, 46, 18).ok()
                    })
                    .unwrap_or_default();
                self.screenshot_gallery = Some(super::state::ScreenshotGalleryModal {
                    instance: id.to_owned(),
                    entries,
                    selected: 0,
                    preview_lines,
                });
            }
            Err(e) => self.log(format!("{e:#}")),
        }
    }

    pub(super) fn refresh_screenshot_preview(gallery: &mut super::state::ScreenshotGalleryModal) {
        gallery.preview_lines = gallery
            .entries
            .get(gallery.selected)
            .and_then(|e| {
                crate::screenshot_service::render_screenshot_preview(&e.path, 46, 18).ok()
            })
            .unwrap_or_default();
    }

    pub(super) fn run_mirror_ping(&mut self) {
        self.work(WorkKind::Other, |b| {
            let results = crate::mirror_ping_service::ping_all(&b.control)?;
            let rec = crate::mirror_ping_service::recommended_source(&results);
            let _ = b.tx.send(Message::MirrorPingResults(results));
            Ok(tformat!("下载源测速完成，推荐：{rec}", rec = rec))
        });
    }

    pub(super) fn trigger_maintenance_action(&mut self, idx: usize) {
        match idx {
            0 => match crate::paths::clear_metadata_cache() {
                Ok(count) => self.log(tformat!("已清理 {count} 个元数据缓存文件", count = count)),
                Err(e) => self.log(format!("{e:#}")),
            },
            1 => {
                let mut lines = vec![
                    format!("{} {}", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION")),
                    tformat!("游戏目录：{}", self.config.game_dir.display()),
                    tformat!("Java 设置：{}", self.config.java),
                    tformat!("本地实例数：{}", self.local.len()),
                    tformat!("下载源：{}", self.config.download_source),
                ];
                let (acc_name, acc_kind, _) = self.accounts.active_summary(&self.config.username);
                lines.push(tformat!(
                    "当前账户：{acc_name} ({acc_kind})",
                    acc_name = acc_name,
                    acc_kind = acc_kind
                ));
                let cache_dir = crate::paths::metadata_cache_dir();
                let (files, bytes) = cache_stats(&cache_dir);
                lines.push(tformat!(
                    "元数据缓存：{files} 个文件 ({size})",
                    files = files,
                    size = crate::worlds::format_bytes(bytes)
                ));
                self.task_result = Some((tr("环境体检报告").into(), lines.join("\n")));
                self.result_scroll = 0;
            }
            2 => match crate::instances::open_directory_in_os(&self.config.game_dir) {
                Ok(()) => self.log(tformat!(
                    "已打开游戏根目录：{}",
                    self.config.game_dir.display()
                )),
                Err(e) => self.log(format!("{e:#}")),
            },
            3 => {
                self.work(WorkKind::Other, |b| {
                    crate::self_update_service::perform_self_update(&b.client, &b.control)
                });
            }
            4 => {
                let res = crate::base_store_service::prune_unused_bases(&self.config);
                self.report(res.map(|(removed, freed)| {
                    if removed == 0 {
                        "所有共享原版底包均在被引用，无需清理".into()
                    } else {
                        tformat!(
                            "已清理 {removed} 个闲置共享原版底包，释放 {}",
                            crate::worlds::format_bytes(freed),
                            removed = removed
                        )
                    }
                }));
            }
            5 => {
                self.editor = Some(Editor::new(
                    EditKind::ExportLauncherConfig,
                    "launcher-backup.json",
                ));
            }
            6 => {
                self.editor = Some(Editor::new(
                    EditKind::ImportLauncherConfig,
                    "launcher-backup.json",
                ));
            }
            _ => {}
        }
    }

    pub(super) fn detect_java(&mut self, scope: Option<String>) {
        let config = self.config.clone();
        self.pending_java_scope = scope;
        self.work(WorkKind::Other, move |b| {
            let found = crate::java::discover(&config, &b.control)?;
            for runtime in &found {
                b.log(format!(
                    "Java {} · {}",
                    runtime.major(),
                    runtime.path.display()
                ));
            }
            if found.is_empty() {
                bail!("没有发现可用 Java");
            }
            let count = found.len();
            let _ = b.tx.send(Message::JavaRuntimes(found));
            Ok(tformat!(
                "发现 {count} 个 Java；选择后按 Enter 应用到设置",
                count = count
            ))
        });
    }

    pub(super) fn save_editor(&mut self) {
        let Some(editor) = self.editor.take() else {
            return;
        };
        let result = match editor.kind {
            EditKind::InstanceSearch => {
                self.instance_query = editor.text.clone();
                self.instance_sel = 0;
                self.restore_instance_selection();
                self.sync_selection_to_managed();
                Ok(())
            }
            EditKind::RemoteSearch => {
                self.remote_query = editor.text.clone();
                self.remote_sel = 0;
                Ok(())
            }
            EditKind::ModLocalFilter => {
                self.mod_local_query = editor.text.clone();
                self.mod_sel = 0;
                Ok(())
            }
            EditKind::GlobalSetting(idx) => self.save_setting(None, idx, &editor.text),
            EditKind::InstanceSetting(idx) => {
                let scope = self.editor_instance.clone();
                self.save_setting(scope.as_deref(), idx, &editor.text)
            }
            EditKind::BackupWorld => {
                if let (Some(id), Some(world)) = (
                    self.active_instance(),
                    self.world_list.get(self.world_sel).map(|w| w.name.clone()),
                ) {
                    let config = self.config.clone();
                    let output = PathBuf::from(editor.text.trim().trim_matches('"'));
                    self.work(WorkKind::Other, move |b| {
                        b.backup_world(&config, &id, &world, &output)?;
                        Ok(tformat!("存档已备份：{}", output.display()))
                    });
                }
                Ok(())
            }
            EditKind::ImportWorldZip => {
                self.pending_world_zip = Some(PathBuf::from(editor.text.trim().trim_matches('"')));
                self.editor = Some(Editor::new(EditKind::ImportWorldName, "导入的世界"));
                Ok(())
            }
            EditKind::ImportWorldName => {
                if let (Some(id), Some(input)) =
                    (self.active_instance(), self.pending_world_zip.take())
                {
                    let config = self.config.clone();
                    let name = editor.text.trim().to_owned();
                    self.work(WorkKind::Other, move |b| {
                        b.import_world(&config, &id, &input, &name)?;
                        Ok(tformat!("存档已导入：{name}", name = name))
                    });
                }
                Ok(())
            }
            EditKind::ModQuery => {
                self.search_online_mods(editor.text.clone(), 0);
                Ok(())
            }
            EditKind::CurseKey => crate::curseforge::save_key(&editor.text),
            EditKind::NameInstance => self
                .editor_instance
                .as_ref()
                .context("未选择实例")
                .and_then(|id| crate::instances::set_name(&self.config, id, &editor.text)),
            EditKind::CloneInstance => {
                if let Some(id) = self.editor_instance.clone() {
                    let config = self.config.clone();
                    let target = editor.text.clone();
                    self.work(WorkKind::Other, move |b| {
                        crate::instances::clone_instance(&config, &id, &target, &b.control)?;
                        Ok(tformat!("实例已复制：{target}", target = target))
                    });
                    Ok(())
                } else {
                    Err(anyhow::anyhow!("未选择实例"))
                }
            }
            EditKind::OfflineAccount => {
                let raw = editor.text.trim();
                if let Some((name, uuid)) = raw.split_once(':') {
                    self.accounts.add_offline_profile(name.trim(), uuid.trim())
                } else {
                    self.accounts.add_offline(raw)
                }
            }
            EditKind::ImportPackPath => {
                let path = PathBuf::from(editor.text.trim().trim_matches('"'));
                match crate::pack::inspect(&path) {
                    Ok(summary) => {
                        let suggested = format!(
                            "pack-{}",
                            summary
                                .name
                                .chars()
                                .filter(|c| c.is_alphanumeric() || " -_+".contains(*c))
                                .take(40)
                                .collect::<String>()
                                .trim_matches([' ', '.'])
                        );
                        self.pending_pack_path = Some((path, summary));
                        self.editor = Some(Editor::new(EditKind::ImportPackId, suggested));
                        Ok(())
                    }
                    Err(e) => Err(e),
                }
            }
            EditKind::ImportPackId => {
                if let Some((path, _)) = self.pending_pack_path.take() {
                    let config = self.config.clone();
                    let requested = editor.text.trim().to_owned();
                    let req_opt = (!requested.is_empty()).then_some(requested);
                    self.work(WorkKind::Download, move |b| {
                        let id = b.import_pack(&config, &path, req_opt.as_deref())?;
                        Ok(tformat!("整合包已导入：{id}", id = id))
                    });
                }
                Ok(())
            }
            EditKind::ImportMod => self
                .active_instance()
                .context("请先在实例列表选择一个已安装实例")
                .and_then(|id| {
                    mods::import(&self.config, &id, Path::new(editor.text.trim_matches('"')))
                }),
            EditKind::LocalOptiFineJar => {
                if let Some(id) = self.active_instance() {
                    let config = self.config.clone();
                    let path = PathBuf::from(editor.text.trim().trim_matches('"'));
                    self.work(WorkKind::Download, move |b| {
                        let created = b.install_optifine_local(&config, &id, &path, None)?;
                        Ok(tformat!("OptiFine 已安装：{created}", created = created))
                    });
                    Ok(())
                } else {
                    Err(anyhow::anyhow!("请先在实例列表选择一个已安装实例"))
                }
            }
            EditKind::ImportContentPack => {
                if let Some(id) = self.active_instance() {
                    let config = self.config.clone();
                    let kind = self.pack_kind;
                    let path = PathBuf::from(editor.text.trim().trim_matches('"'));
                    self.work(WorkKind::Other, move |b| {
                        let file = crate::content_pack_service::import(
                            &config, &id, kind, &path, &b.control,
                        )?;
                        Ok(tformat!("已导入 {file}", file = file))
                    });
                    Ok(())
                } else {
                    Err(anyhow::anyhow!("请先在实例列表选择一个已安装实例"))
                }
            }
            EditKind::ContentPackQuery => {
                self.search_online_packs(editor.text.clone(), 0);
                Ok(())
            }
            EditKind::ModpackQuery => {
                let mc = self
                    .modpack_browser
                    .as_ref()
                    .and_then(|b| b.mc_version.clone());
                self.search_modpacks(editor.text.clone(), mc, 0);
                Ok(())
            }
            EditKind::InstallOnlinePackId => {
                if let Some(project) = self.pending_online_pack.take() {
                    let config = self.config.clone();
                    let requested = editor.text.trim().to_owned();
                    let req_opt = (!requested.is_empty()).then_some(requested);
                    let mc_ver = self
                        .modpack_browser
                        .as_ref()
                        .and_then(|b| b.mc_version.clone());
                    self.modpack_browser = None;
                    self.work(WorkKind::Download, move |b| {
                        let id = if project.starts_with("cf:") {
                            crate::curseforge_search_service::install_cf_modpack(
                                &b,
                                &config,
                                &project,
                                mc_ver.as_deref(),
                                req_opt.as_deref(),
                            )?
                        } else {
                            b.install_online_modpack(&config, &project, req_opt.as_deref(), None)?
                        };
                        Ok(tformat!("整合包已导入：{id}", id = id))
                    });
                }
                Ok(())
            }
            EditKind::LogFilter => {
                self.log_query = editor.text.clone();
                self.log_scroll = 0;
                Ok(())
            }
            EditKind::ExportLogs => {
                let path = PathBuf::from(editor.text.trim().trim_matches('"'));
                let content: String = self
                    .filtered_logs()
                    .into_iter()
                    .map(|(_, line)| line)
                    .collect::<Vec<_>>()
                    .join("\n");
                crate::storage::atomic_write(&path, content.as_bytes()).map(|()| {
                    self.log(tformat!("日志已导出：{}", path.display()));
                })
            }
            EditKind::ServerName => {
                let name = editor.text.trim().to_owned();
                if name.is_empty() {
                    Err(anyhow::anyhow!("服务器名称不能为空"))
                } else {
                    let initial_ip = self
                        .editing_server_idx
                        .and_then(|idx| self.server_list.get(idx))
                        .map(|s| s.ip.clone())
                        .unwrap_or_default();
                    self.pending_server_name = Some(name);
                    self.editor = Some(Editor::new(EditKind::ServerAddress, initial_ip));
                    Ok(())
                }
            }
            EditKind::ServerAddress => {
                if let (Some(id), Some(name)) =
                    (self.active_instance(), self.pending_server_name.take())
                {
                    let ip = editor.text.trim().to_owned();
                    let res = if let Some(idx) = self.editing_server_idx.take() {
                        crate::server_list_service::update(&self.config, &id, idx, &name, &ip)
                    } else {
                        crate::server_list_service::add(&self.config, &id, &name, &ip)
                    };
                    if res.is_ok() {
                        self.sync_managed_data();
                        self.log(tformat!("已保存服务器：{name}", name = name));
                    }
                    res
                } else {
                    Ok(())
                }
            }
            EditKind::ExportDiagnosis => {
                if let Some(id) = self.editor_instance.clone() {
                    let path = PathBuf::from(editor.text.trim().trim_matches('"'));
                    crate::diagnostics::export_bundle(&self.config, &id, &path).map(|out| {
                        self.log(tformat!("诊断包已导出：{}", out.display()));
                    })
                } else {
                    Err(anyhow::anyhow!("未选择实例"))
                }
            }
            EditKind::CommandPalette => Ok(()),
            EditKind::LoaderTargetId => {
                let target = editor.text.trim();
                if target.is_empty() {
                    if let Some(picker) = &mut self.loader_picker {
                        picker.target_id = None;
                    }
                    Ok(())
                } else if let Err(e) = crate::metadata::valid_id(target) {
                    Err(e)
                } else {
                    if let Some(picker) = &mut self.loader_picker {
                        picker.target_id = Some(target.to_owned());
                    }
                    Ok(())
                }
            }
            EditKind::ExportLaunchScript => {
                if let Some(id) = self.editor_instance.clone() {
                    let path = PathBuf::from(editor.text.trim().trim_matches('"'));
                    crate::launch_script_service::export_launch_script(&self.config, &id, &path)
                        .map(|()| {
                            self.log(tformat!("启动脚本已导出：{}", path.display()));
                        })
                } else {
                    Err(anyhow::anyhow!("未选择实例"))
                }
            }
            EditKind::YggServer => {
                match crate::yggdrasil_service::normalize_server_url(&editor.text) {
                    Ok(server) => {
                        self.pending_ygg = Some((server, String::new()));
                        self.editor = Some(Editor::new(EditKind::YggUsername, String::new()));
                        Ok(())
                    }
                    Err(e) => Err(e),
                }
            }
            EditKind::YggUsername => {
                let user = editor.text.trim().to_owned();
                if user.is_empty() {
                    Err(anyhow::anyhow!("外置登录账号不能为空"))
                } else if let Some((server, _)) = self.pending_ygg.take() {
                    self.pending_ygg = Some((server, user));
                    self.editor = Some(Editor::new(EditKind::YggPassword, String::new()));
                    Ok(())
                } else {
                    Ok(())
                }
            }
            EditKind::YggPassword => {
                let pass = editor.text.clone();
                if pass.is_empty() {
                    Err(anyhow::anyhow!("密码不能为空"))
                } else if let Some((server, user)) = self.pending_ygg.take() {
                    self.work(WorkKind::Other, move |b| {
                        let (api_root, _) =
                            crate::yggdrasil_service::discover_api_root(&b.client, &server)?;
                        match crate::yggdrasil_service::authenticate(
                            &b.client, &api_root, &user, &pass, None,
                        )? {
                            crate::yggdrasil_service::YggdrasilAuthOutcome::Authenticated {
                                account,
                                access_token,
                                client_token,
                            } => {
                                let name = account.name.clone();
                                crate::yggdrasil_service::commit_yggdrasil_account(
                                    account,
                                    &access_token,
                                    &client_token,
                                )?;
                                Ok(tformat!("外置登录成功：{name}", name = name))
                            }
                            crate::yggdrasil_service::YggdrasilAuthOutcome::SelectProfile {
                                profiles,
                                access_token,
                                client_token,
                            } => {
                                let _ = b.tx.send(Message::YggProfiles {
                                    api_root,
                                    access_token: access_token.to_string(),
                                    client_token: client_token.to_string(),
                                    profiles,
                                });
                                Ok("请选择外置账号下的游戏角色".into())
                            }
                        }
                    });
                    Ok(())
                } else {
                    Ok(())
                }
            }
            EditKind::RenameWorld => {
                if let (Some(id), Some(world)) = (
                    self.active_instance(),
                    self.world_list.get(self.world_sel).map(|w| w.name.clone()),
                ) {
                    let res = crate::worlds::rename_world(&self.config, &id, &world, &editor.text);
                    if res.is_ok() {
                        self.sync_managed_data();
                        self.log(tformat!("存档已重命名为：{}", editor.text.trim()));
                    }
                    res
                } else {
                    Ok(())
                }
            }
            EditKind::CloneWorld => {
                if let (Some(id), Some(world)) = (
                    self.active_instance(),
                    self.world_list.get(self.world_sel).map(|w| w.name.clone()),
                ) {
                    let config = self.config.clone();
                    let dst = editor.text.trim().to_owned();
                    self.work(WorkKind::Other, move |b| {
                        crate::worlds::clone_world(&config, &id, &world, &dst, &b.control)?;
                        Ok(tformat!("存档已复制为：{dst}", dst = dst))
                    });
                }
                Ok(())
            }
            EditKind::InstanceDescription => {
                if let Some(id) = self.editor_instance.take() {
                    crate::instances::set_description(&self.config, &id, &editor.text).map(|()| {
                        self.instance_metas = crate::instances::metadata_map(&self.config);
                    })
                } else {
                    Ok(())
                }
            }
            EditKind::GameDirAlias(idx) => {
                let alias = editor.text.trim().to_owned();
                if !alias.is_empty() {
                    let mut dirs = self.config.effective_game_dirs();
                    if let Some(entry) = dirs.get_mut(idx) {
                        entry.label = alias;
                        let mut candidate = self.config.clone();
                        candidate.game_dirs = dirs;
                        return match candidate.save() {
                            Ok(()) => {
                                self.config = candidate;
                                self.log(tr("目录别名已更新"));
                            }
                            Err(e) => {
                                self.log(format!("{e:#}"));
                                self.editor = Some(editor);
                            }
                        };
                    }
                }
                Ok(())
            }
            EditKind::DatapackQuery => {
                if let Some((world, _, _)) = &self.world_datapacks {
                    let world = world.clone();
                    self.search_online_datapacks(world, editor.text.trim().to_owned(), 0);
                }
                Ok(())
            }
            EditKind::ExportWizardField(field_idx) => {
                if let Some(wizard) = &mut self.export_wizard {
                    let val = editor.text.trim().to_owned();
                    match field_idx {
                        0 => wizard.options.pack_name = val,
                        1 => wizard.options.version_id = val,
                        2 => wizard.output_path = val,
                        _ => {}
                    }
                }
                Ok(())
            }
            EditKind::ExportLauncherConfig => {
                let path = PathBuf::from(editor.text.trim());
                self.config
                    .export_to_file(&path)
                    .map(|()| self.log(tformat!("全局设置已导出至：{}", path.display())))
            }
            EditKind::ImportLauncherConfig => {
                let path = PathBuf::from(editor.text.trim());
                crate::config::Config::import_from_file(&path).and_then(|imported| {
                    imported.save()?;
                    self.config = imported;
                    crate::localization::set(&self.config.language);
                    self.refresh_local_instances();
                    self.log(tr("全局设置已导入并生效"));
                    Ok(())
                })
            }
        };

        if let Err(e) = result {
            self.log(format!("{e:#}"));
            self.editor = Some(editor);
        } else {
            match editor.kind {
                EditKind::CurseKey => self.log(tr("CurseForge API 密钥已保存在系统安全存储")),
                EditKind::NameInstance => {
                    self.names = crate::instances::names(&self.config);
                    self.log(tr("显示名称已更新，实例 ID 与依赖关系保持稳定"));
                }
                EditKind::ImportMod => {
                    self.log(tr("Mod 已导入"));
                    self.sync_managed_data();
                }
                EditKind::OfflineAccount => {
                    self.account_sel = self
                        .accounts
                        .active
                        .as_ref()
                        .and_then(|id| self.accounts.entries.iter().position(|a| &a.id == id))
                        .unwrap_or(0);
                    self.log(tr("账户已切换"));
                }
                _ => {}
            }
        }
    }
}

#[derive(Clone, Debug)]
pub(super) enum PaletteAction {
    SwitchPage(PrimaryPage),
    SwitchTab(super::state::WorkbenchTab),
    FetchCatalog,
    SearchModpacks,
    DetectJava,
    ClearCache,
    RunDiagnostics,
    DeviceLogin,
    OpenLanguagePicker,
    OpenDownloadSourcePicker,
    PingMirrors,
    OpenGameDirPicker,
    ToggleHiddenInstances,
    LaunchInstance(String),
    ManageInstance(String),
}

impl App {
    pub(super) fn palette_items(&self, query: &str) -> Vec<(String, PaletteAction)> {
        let q = query.trim().to_lowercase();
        let mut items = Vec::new();
        for page in PrimaryPage::ALL {
            items.push((
                format!("{}: {}", tr("切换页面"), tr(page.label())),
                PaletteAction::SwitchPage(page),
            ));
        }
        if self.active_instance().is_some() {
            for tab in super::state::WorkbenchTab::ALL {
                items.push((
                    format!("{}: {}", tr("实例工作台"), tr(tab.label())),
                    PaletteAction::SwitchTab(tab),
                ));
            }
        }
        items.push((tr("获取官方版本目录").into(), PaletteAction::FetchCatalog));
        items.push((
            tr("在线搜索 Modrinth 整合包").into(),
            PaletteAction::SearchModpacks,
        ));
        items.push((tr("扫描并选择本机 Java").into(), PaletteAction::DetectJava));
        items.push((tr("清理公开元数据缓存").into(), PaletteAction::ClearCache));
        items.push((
            tr("运行启动器与环境体检").into(),
            PaletteAction::RunDiagnostics,
        ));
        items.push((tr("微软设备码登录").into(), PaletteAction::DeviceLogin));
        items.push((tr("切换界面语言").into(), PaletteAction::OpenLanguagePicker));
        items.push((
            tr("切换下载源 (Auto / BMCLAPI / 官方源)").into(),
            PaletteAction::OpenDownloadSourcePicker,
        ));
        items.push((tr("下载源延迟测速对比").into(), PaletteAction::PingMirrors));
        items.push((
            tr("切换或添加 .minecraft 游戏目录").into(),
            PaletteAction::OpenGameDirPicker,
        ));
        items.push((
            tr("显示 / 隐藏归档实例").into(),
            PaletteAction::ToggleHiddenInstances,
        ));
        for id in &self.local {
            let name = self.names.get(id).cloned().unwrap_or_else(|| id.clone());
            items.push((
                format!("{}: {name}", tr("启动实例")),
                PaletteAction::LaunchInstance(id.clone()),
            ));
            items.push((
                format!("{}: {name}", tr("管理实例")),
                PaletteAction::ManageInstance(id.clone()),
            ));
        }
        if !q.is_empty() {
            items.retain(|(label, _)| label.to_lowercase().contains(&q));
        }
        items
    }

    pub(super) fn execute_palette_item(&mut self, action: PaletteAction) {
        match action {
            PaletteAction::SwitchPage(page) => self.switch_page(page),
            PaletteAction::SwitchTab(tab) => {
                self.switch_page(PrimaryPage::Play);
                self.wb_tab = tab;
                self.focus = PaneFocus::Right;
            }
            PaletteAction::FetchCatalog => self.fetch_catalog(),
            PaletteAction::SearchModpacks => self.trigger_download_action(7),
            PaletteAction::DetectJava => self.detect_java(None),
            PaletteAction::ClearCache => self.trigger_maintenance_action(0),
            PaletteAction::RunDiagnostics => self.trigger_maintenance_action(1),
            PaletteAction::DeviceLogin => self.trigger_account_action(2),
            PaletteAction::OpenLanguagePicker => {
                self.switch_page(PrimaryPage::Settings);
                self.settings_cat = 3;
                self.focus = PaneFocus::Right;
                self.edit_or_toggle_setting(None, 16, false);
            }
            PaletteAction::OpenDownloadSourcePicker => {
                self.switch_page(PrimaryPage::Settings);
                self.settings_cat = 2;
                self.focus = PaneFocus::Right;
                self.edit_or_toggle_setting(None, 11, false);
            }
            PaletteAction::PingMirrors => self.run_mirror_ping(),
            PaletteAction::OpenGameDirPicker => {
                self.switch_page(PrimaryPage::Settings);
                self.settings_cat = 3;
                self.focus = PaneFocus::Right;
                self.edit_or_toggle_setting(None, 3, false);
            }
            PaletteAction::ToggleHiddenInstances => {
                self.show_hidden_instances = !self.show_hidden_instances;
                self.restore_instance_selection();
                self.sync_selection_to_managed();
            }
            PaletteAction::LaunchInstance(id) => self.launch_instance(id),
            PaletteAction::ManageInstance(id) => {
                self.switch_page(PrimaryPage::Play);
                self.managed_instance = Some(id);
                self.restore_instance_selection();
                self.sync_managed_data();
                self.focus = PaneFocus::Right;
            }
        }
    }
}

fn cache_stats(dir: &Path) -> (usize, u64) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return (0, 0);
    };
    let mut files = 0usize;
    let mut bytes = 0u64;
    for entry in rd.flatten() {
        if let Ok(meta) = entry.metadata() {
            if meta.is_file() {
                files += 1;
                bytes = bytes.saturating_add(meta.len());
            }
        }
    }
    (files, bytes)
}

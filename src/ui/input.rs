use super::{
    editor::{EditKind, Editor},
    state::{
        contains, move_cursor, replace_eq, ConfirmModal, HitTarget, ModalAction, PaneFocus,
        PrimaryPage, WorkbenchTab, ACCOUNT_ACTIONS, DOWNLOAD_ACTIONS, INSTANCE_SETTING_INDICES,
        OVERVIEW_ACTIONS, SETTINGS_CATEGORIES,
    },
    App,
};
use crate::{backend::Message, content_pack_service, loader::Loader, localization::tr, mods};
use crossterm::event::{
    self, KeyCode, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};

impl App {
    pub(super) fn key(&mut self, key: event::KeyEvent) -> bool {
        let repeatable = matches!(
            key.code,
            KeyCode::Up
                | KeyCode::Down
                | KeyCode::Left
                | KeyCode::Right
                | KeyCode::PageUp
                | KeyCode::PageDown
                | KeyCode::Home
                | KeyCode::End
                | KeyCode::Backspace
                | KeyCode::Delete
        );
        if key.kind == KeyEventKind::Release || (key.kind == KeyEventKind::Repeat && !repeatable) {
            return false;
        }

        // 1. Modal priority stack
        if let Some(mut crash) = self.crash_modal.take() {
            match key.code {
                KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q') => return false,
                KeyCode::Up | KeyCode::Char('k') => {
                    crash.scroll = crash.scroll.saturating_sub(1);
                    self.crash_modal = Some(crash);
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    crash.scroll = crash.scroll.saturating_add(1);
                    self.crash_modal = Some(crash);
                }
                KeyCode::Char('y') => {
                    let _ = crate::clipboard_service::copy_text(&crash.summary);
                    self.log(tr("已复制崩溃诊断报告到剪贴板"));
                    self.crash_modal = Some(crash);
                }
                KeyCode::Char('l') => {
                    self.show_logs();
                }
                _ => self.crash_modal = Some(crash),
            }
            return false;
        }

        if let Some(mut gallery) = self.screenshot_gallery.take() {
            let count = gallery.entries.len();
            match key.code {
                KeyCode::Esc | KeyCode::Char('q') => {}
                KeyCode::Up | KeyCode::Char('k') if count > 0 => {
                    gallery.selected = (gallery.selected + count - 1) % count;
                    Self::refresh_screenshot_preview(&mut gallery);
                    self.screenshot_gallery = Some(gallery);
                }
                KeyCode::Down | KeyCode::Char('j') if count > 0 => {
                    gallery.selected = (gallery.selected + 1) % count;
                    Self::refresh_screenshot_preview(&mut gallery);
                    self.screenshot_gallery = Some(gallery);
                }
                KeyCode::Enter | KeyCode::Char('o') if count > 0 => {
                    if let Some(entry) = gallery.entries.get(gallery.selected) {
                        if let Err(e) = crate::screenshot_service::open_file_in_os(&entry.path) {
                            self.log(format!("{e:#}"));
                        }
                    }
                    self.screenshot_gallery = Some(gallery);
                }
                KeyCode::Char('g') => {
                    if let Err(e) = crate::instances::open_instance_subdir(
                        &self.config,
                        &gallery.instance,
                        "screenshots",
                    ) {
                        self.log(format!("{e:#}"));
                    }
                    self.screenshot_gallery = Some(gallery);
                }
                KeyCode::Delete | KeyCode::Char('x') if count > 0 => {
                    let filename = gallery.entries[gallery.selected].filename.clone();
                    let inst = gallery.instance.clone();
                    match crate::screenshot_service::remove_screenshot(
                        &self.config,
                        &inst,
                        &filename,
                    ) {
                        Ok(backup) => {
                            self.log(tformat!("已移出截图，备份：{}", backup.display()));
                            self.open_screenshot_gallery(&inst);
                        }
                        Err(e) => {
                            self.log(format!("{e:#}"));
                            self.screenshot_gallery = Some(gallery);
                        }
                    }
                }
                _ => self.screenshot_gallery = Some(gallery),
            }
            return false;
        }

        if let Some((world_name, nbt)) = self.world_info_modal.take() {
            match key.code {
                KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q') => {}
                KeyCode::Char('y') => {
                    let text = nbt
                        .seed
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| nbt.format_details(&world_name));
                    let _ = crate::clipboard_service::copy_text(&text);
                    self.log(tformat!("已复制世界种子到剪贴板：{text}", text = text));
                    self.world_info_modal = Some((world_name, nbt));
                }
                KeyCode::Char('d') => {
                    if let Some(id) = self.active_instance() {
                        if let Ok(dps) =
                            crate::worlds::list_datapacks(&self.config, &id, &world_name)
                        {
                            self.world_datapacks = Some((world_name, dps, 0));
                        }
                    }
                }
                _ => self.world_info_modal = Some((world_name, nbt)),
            }
            return false;
        }

        if let Some(mut picker) = self.file_picker.take() {
            let visible_len = picker.visible_entries().len();
            match key.code {
                KeyCode::Esc => return false,
                KeyCode::Up if visible_len > 0 => {
                    picker.selected = (picker.selected + visible_len - 1) % visible_len;
                    self.file_picker = Some(picker);
                }
                KeyCode::Down if visible_len > 0 => {
                    picker.selected = (picker.selected + 1) % visible_len;
                    self.file_picker = Some(picker);
                }
                KeyCode::Tab => {
                    picker.next_bookmark();
                    self.file_picker = Some(picker);
                }
                KeyCode::Char(' ')
                    if picker.purpose == super::file_picker::FilePickPurpose::SelectGameDir =>
                {
                    let chosen = picker.current_dir.clone();
                    let label = chosen
                        .file_name()
                        .and_then(|n| n.to_str())
                        .filter(|s| !s.is_empty())
                        .unwrap_or("游戏目录")
                        .to_owned();
                    let mut candidate = self.config.clone();
                    let mut dirs = candidate.effective_game_dirs();
                    if !dirs.iter().any(|d| d.path == chosen) {
                        dirs.push(crate::config::GameDirBookmark {
                            label,
                            path: chosen.clone(),
                        });
                    }
                    candidate.game_dirs = dirs;
                    candidate.game_dir = chosen;
                    if let Err(err) = candidate.save() {
                        self.log(format!("{err:#}"));
                    } else {
                        self.config = candidate;
                        self.refresh_local_instances();
                        self.log(tr("已切换并保存游戏目录"));
                    }
                }
                KeyCode::Backspace | KeyCode::Left => {
                    if !picker.filter.is_empty() {
                        picker.filter.pop();
                        picker.selected = 0;
                    } else {
                        picker.go_parent();
                    }
                    self.file_picker = Some(picker);
                }
                KeyCode::Char('e') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    let kind = match picker.purpose {
                        super::file_picker::FilePickPurpose::ImportModpack => {
                            EditKind::ImportPackPath
                        }
                        super::file_picker::FilePickPurpose::ImportMod => EditKind::ImportMod,
                        super::file_picker::FilePickPurpose::ImportContentPack => {
                            EditKind::ImportContentPack
                        }
                        super::file_picker::FilePickPurpose::ImportWorldZip => {
                            EditKind::ImportWorldZip
                        }
                        super::file_picker::FilePickPurpose::LocalOptiFineJar => {
                            EditKind::LocalOptiFineJar
                        }
                        _ => EditKind::ImportMod,
                    };
                    self.editor = Some(Editor::new(kind, String::new()));
                }
                KeyCode::Enter => {
                    if let Some(entry) = picker
                        .visible_entries()
                        .get(picker.selected.min(visible_len.saturating_sub(1)))
                        .cloned()
                    {
                        if entry.is_dir {
                            picker.current_dir = entry.path.clone();
                            picker.filter.clear();
                            picker.reload();
                            self.file_picker = Some(picker);
                        } else {
                            let path = entry.path.clone();
                            match picker.purpose {
                                super::file_picker::FilePickPurpose::ImportModpack => {
                                    self.editor = Some(Editor::new(
                                        EditKind::ImportPackPath,
                                        path.display().to_string(),
                                    ));
                                    self.save_editor();
                                }
                                super::file_picker::FilePickPurpose::ImportMod => {
                                    if let Some(id) = self.active_instance() {
                                        let res = mods::import(&self.config, &id, &path);
                                        self.report(res.map(|()| "已导入 Mod".into()));
                                        self.sync_managed_data();
                                    }
                                }
                                super::file_picker::FilePickPurpose::ImportContentPack
                                | super::file_picker::FilePickPurpose::ImportSchematic => {
                                    if let Some(id) = self.active_instance() {
                                        let res = content_pack_service::import(
                                            &self.config,
                                            &id,
                                            self.pack_kind,
                                            &path,
                                            &self.control,
                                        );
                                        self.report(res.map(|f| tformat!("已导入：{f}", f = f)));
                                        self.sync_managed_data();
                                    }
                                }
                                super::file_picker::FilePickPurpose::ImportWorldZip => {
                                    self.pending_world_zip = Some(path);
                                    self.editor =
                                        Some(Editor::new(EditKind::ImportWorldName, "导入的世界"));
                                }
                                super::file_picker::FilePickPurpose::LocalOptiFineJar => {
                                    if let Some(id) = self.active_instance() {
                                        let config = self.config.clone();
                                        self.work(super::state::WorkKind::Other, move |b| {
                                            let created = b.install_optifine_local(
                                                &config, &id, &path, None,
                                            )?;
                                            Ok(tformat!(
                                                "已安装本地 OptiFine：{created}",
                                                created = created
                                            ))
                                        });
                                    }
                                }
                                super::file_picker::FilePickPurpose::BindAccountSkin => {
                                    let uuid = self.pending_skin_uuid.take().or_else(|| {
                                        self.accounts.active().map(|acc| {
                                            acc.id
                                                .strip_prefix("offline:")
                                                .unwrap_or(&acc.profile_uuid)
                                                .to_owned()
                                        })
                                    });
                                    if let Some(uuid) = uuid.filter(|u| !u.is_empty()) {
                                        let res =
                                            crate::skin_service::save_offline_skin(&uuid, &path);
                                        self.report(res.map(|()| "皮肤已绑定并刷新头像".into()));
                                    }
                                }
                                super::file_picker::FilePickPurpose::ImportDatapack(world) => {
                                    if let Some(id) = self.active_instance() {
                                        let res = crate::worlds::import_datapack(
                                            &self.config,
                                            &id,
                                            &world,
                                            &path,
                                        );
                                        self.report(
                                            res.map(|f| tformat!("已导入数据包：{f}", f = f)),
                                        );
                                        if let Ok(dps) =
                                            crate::worlds::list_datapacks(&self.config, &id, &world)
                                        {
                                            self.world_datapacks = Some((world, dps, 0));
                                        }
                                        self.sync_managed_data();
                                    }
                                }
                                super::file_picker::FilePickPurpose::ImportAccounts => {
                                    let res =
                                        crate::account_import_service::import_accounts_from_file(
                                            &path,
                                        );
                                    match res {
                                        Ok(summary) => {
                                            if let Ok(accs) = crate::accounts::Accounts::load() {
                                                self.accounts = accs;
                                            }
                                            self.task_result = Some((
                                                tr("账户导入结果").into(),
                                                summary.format_report(),
                                            ));
                                            self.result_scroll = 0;
                                        }
                                        Err(err) => self.log(format!("{err:#}")),
                                    }
                                }
                                super::file_picker::FilePickPurpose::SelectGameDir => {}
                            }
                        }
                    } else {
                        self.file_picker = Some(picker);
                    }
                }
                KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                    picker.filter.push(c);
                    picker.selected = 0;
                    self.file_picker = Some(picker);
                }
                _ => self.file_picker = Some(picker),
            }
            return false;
        }

        if let Some((candidates, mut sel)) = self.options_sync_picker.take() {
            let count = candidates.len();
            match key.code {
                KeyCode::Esc | KeyCode::Char('q') => {}
                KeyCode::Up | KeyCode::Char('k') if count > 0 => {
                    sel = (sel + count - 1) % count;
                    self.options_sync_picker = Some((candidates, sel));
                }
                KeyCode::Down | KeyCode::Char('j') if count > 0 => {
                    sel = (sel + 1) % count;
                    self.options_sync_picker = Some((candidates, sel));
                }
                KeyCode::Enter if count > 0 => {
                    if let Some(to_id) = self.active_instance() {
                        let from_id = &candidates[sel.min(count - 1)];
                        let res = crate::options_preset_service::sync_options(
                            &self.config,
                            from_id,
                            &to_id,
                        );
                        self.report(res.map(|n| {
                            tformat!(
                                "已从 {from_id} 同步 {n} 项键位与画质设置",
                                from_id = from_id,
                                n = n
                            )
                        }));
                    }
                }
                _ => self.options_sync_picker = Some((candidates, sel)),
            }
            return false;
        }

        if let Some((worlds, mut sel)) = self.lan_worlds_modal.take() {
            let count = worlds.len();
            match key.code {
                KeyCode::Esc | KeyCode::Char('q') => {}
                KeyCode::Up | KeyCode::Char('k') if count > 0 => {
                    sel = (sel + count - 1) % count;
                    self.lan_worlds_modal = Some((worlds, sel));
                }
                KeyCode::Down | KeyCode::Char('j') if count > 0 => {
                    sel = (sel + 1) % count;
                    self.lan_worlds_modal = Some((worlds, sel));
                }
                KeyCode::Enter | KeyCode::Char(' ') if count > 0 => {
                    let w = &worlds[sel.min(count - 1)];
                    if let Some(id) = self.active_instance() {
                        self.launch_server_quickplay(id, format!("{}:{}", w.host, w.port));
                    }
                }
                KeyCode::Char('a') if count > 0 => {
                    let w = &worlds[sel.min(count - 1)];
                    if let Some(id) = self.active_instance() {
                        let res = crate::server_list_service::add(
                            &self.config,
                            &id,
                            &w.motd,
                            &format!("{}:{}", w.host, w.port),
                        );
                        self.report(res.map(|()| "已添加到服务器列表".into()));
                        self.sync_managed_data();
                    }
                }
                _ => self.lan_worlds_modal = Some((worlds, sel)),
            }
            return false;
        }

        if let Some(selected) = self.ygg_server_picker {
            let presets = crate::yggdrasil_service::PRESET_AUTH_SERVERS;
            let count = presets.len() + 1;
            match key.code {
                KeyCode::Esc | KeyCode::Char('q') => self.ygg_server_picker = None,
                KeyCode::Up | KeyCode::Char('k') => {
                    self.ygg_server_picker = Some((selected + count - 1) % count);
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    self.ygg_server_picker = Some((selected + 1) % count);
                }
                KeyCode::Enter | KeyCode::Char(' ') => {
                    self.ygg_server_picker = None;
                    if let Some(preset) = presets.get(selected) {
                        self.pending_ygg = Some((preset.url.to_owned(), String::new()));
                        self.editor = Some(Editor::new(EditKind::YggUsername, String::new()));
                    } else {
                        self.editor = Some(Editor::new(EditKind::YggServer, "https://"));
                    }
                }
                _ => {}
            }
            return false;
        }

        if let Some((api_root, access_token, client_token, profiles, mut sel)) =
            self.ygg_profiles_modal.take()
        {
            let count = profiles.len();
            match key.code {
                KeyCode::Esc | KeyCode::Char('q') => {}
                KeyCode::Up | KeyCode::Char('k') if count > 0 => {
                    sel = (sel + count - 1) % count;
                    self.ygg_profiles_modal =
                        Some((api_root, access_token, client_token, profiles, sel));
                }
                KeyCode::Down | KeyCode::Char('j') if count > 0 => {
                    sel = (sel + 1) % count;
                    self.ygg_profiles_modal =
                        Some((api_root, access_token, client_token, profiles, sel));
                }
                KeyCode::Enter if count > 0 && self.task.is_none() => {
                    let chosen = profiles[sel.min(count - 1)].clone();
                    self.work(super::state::WorkKind::Other, move |b| {
                        let (na, nc, _) = crate::yggdrasil_service::refresh_with_profile(
                            &b.client,
                            &api_root,
                            &access_token,
                            &client_token,
                            Some(&chosen),
                        )?;
                        let acc = crate::yggdrasil_service::build_account(
                            &api_root,
                            &chosen.id,
                            &chosen.name,
                        );
                        let name = acc.name.clone();
                        crate::yggdrasil_service::commit_yggdrasil_account(acc, &na, &nc)?;
                        Ok(tformat!("外置登录成功：{name}", name = name))
                    });
                }
                _ => {
                    self.ygg_profiles_modal =
                        Some((api_root, access_token, client_token, profiles, sel))
                }
            }
            return false;
        }

        if let Some((mut editor, mut sel)) = self.command_palette.take() {
            let items = self.palette_items(&editor.text);
            let count = items.len();
            match key.code {
                KeyCode::Esc => return false,
                KeyCode::Up if count > 0 => {
                    sel = (sel + count - 1) % count;
                    self.command_palette = Some((editor, sel));
                }
                KeyCode::Down if count > 0 => {
                    sel = (sel + 1) % count;
                    self.command_palette = Some((editor, sel));
                }
                KeyCode::Enter => {
                    if let Some((_, action)) = items.get(sel.min(count.saturating_sub(1))).cloned()
                    {
                        self.execute_palette_item(action);
                    }
                }
                _ => {
                    if editor.handle_key(key.code, key.modifiers) {
                        sel = 0;
                    }
                    self.command_palette = Some((editor, sel));
                }
            }
            return false;
        }

        if let Some((sel, scope)) = self.jvm_preset_picker.take() {
            let count = crate::jvm_preset_service::PRESETS.len();
            match key.code {
                KeyCode::Esc | KeyCode::Char('q') => return false,
                KeyCode::Up | KeyCode::Char('k') => {
                    self.jvm_preset_picker = Some(((sel + count - 1) % count, scope));
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    self.jvm_preset_picker = Some(((sel + 1) % count, scope));
                }
                KeyCode::Enter => {
                    let args = crate::jvm_preset_service::PRESETS[sel].args;
                    if let Err(err) = self.save_setting(scope.as_deref(), 5, args) {
                        self.log(format!("{err:#}"));
                    }
                }
                _ => self.jvm_preset_picker = Some((sel, scope)),
            }
            return false;
        }

        if let Some((results, mut sel)) = self.mirror_ping_modal.take() {
            let count = results.len();
            match key.code {
                KeyCode::Esc | KeyCode::Char('q') => {}
                KeyCode::Up | KeyCode::Char('k') if count > 0 => {
                    sel = (sel + count - 1) % count;
                    self.mirror_ping_modal = Some((results, sel));
                }
                KeyCode::Down | KeyCode::Char('j') if count > 0 => {
                    sel = (sel + 1) % count;
                    self.mirror_ping_modal = Some((results, sel));
                }
                KeyCode::Char('r') if self.task.is_none() => {
                    self.run_mirror_ping();
                }
                KeyCode::Enter if count > 0 => {
                    let chosen = results[sel.min(count - 1)].source_value.unwrap_or_else(|| {
                        crate::mirror_ping_service::recommended_source(&results)
                    });
                    if let Err(err) = self.save_setting(None, 11, chosen) {
                        self.log(format!("{err:#}"));
                    }
                }
                _ => self.mirror_ping_modal = Some((results, sel)),
            }
            return false;
        }

        if let Some(selected) = self.download_source_picker {
            let count = 4;
            match key.code {
                KeyCode::Up | KeyCode::Char('k') => {
                    self.download_source_picker = Some((selected + count - 1) % count);
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    self.download_source_picker = Some((selected + 1) % count);
                }
                KeyCode::Home => self.download_source_picker = Some(0),
                KeyCode::End => self.download_source_picker = Some(count - 1),
                KeyCode::Esc | KeyCode::Char('q') => self.download_source_picker = None,
                KeyCode::Char('t') if self.task.is_none() => {
                    self.download_source_picker = None;
                    self.run_mirror_ping();
                }
                KeyCode::Enter | KeyCode::Char(' ') => {
                    self.download_source_picker = None;
                    match selected {
                        0 => {
                            if let Err(err) = self.save_setting(None, 11, "auto") {
                                self.log(format!("{err:#}"));
                            }
                        }
                        1 => {
                            if let Err(err) = self.save_setting(None, 11, "bmclapi") {
                                self.log(format!("{err:#}"));
                            }
                        }
                        2 => {
                            if let Err(err) = self.save_setting(None, 11, "official") {
                                self.log(format!("{err:#}"));
                            }
                        }
                        _ => {
                            let initial = if matches!(
                                self.config.download_source.as_str(),
                                "auto" | "bmclapi" | "official"
                            ) {
                                "https://".to_owned()
                            } else {
                                self.config.download_source.clone()
                            };
                            self.editor_instance = None;
                            self.editor = Some(Editor::new(EditKind::GlobalSetting(11), initial));
                        }
                    }
                }
                _ => {}
            }
            return false;
        }

        if let Some(selected) = self.game_dir_picker {
            let dirs = self.config.effective_game_dirs();
            let count = dirs.len();
            match key.code {
                KeyCode::Esc | KeyCode::Char('q') => self.game_dir_picker = None,
                KeyCode::Up | KeyCode::Char('k') if count > 0 => {
                    self.game_dir_picker = Some((selected + count - 1) % count);
                }
                KeyCode::Down | KeyCode::Char('j') if count > 0 => {
                    self.game_dir_picker = Some((selected + 1) % count);
                }
                KeyCode::Enter | KeyCode::Char(' ') if count > 0 => {
                    if let Some(bm) = dirs.get(selected.min(count - 1)) {
                        let chosen_path = bm.path.clone();
                        self.game_dir_picker = None;
                        let mut candidate = self.config.clone();
                        candidate.game_dirs = dirs;
                        candidate.game_dir = chosen_path;
                        if let Err(err) = candidate.save() {
                            self.log(format!("{err:#}"));
                        } else {
                            self.config = candidate;
                            self.refresh_local_instances();
                            self.log(tformat!(
                                "已切换游戏目录：{}",
                                self.config.game_dir.display()
                            ));
                        }
                    }
                }
                KeyCode::Char('a') => {
                    self.game_dir_picker = None;
                    self.file_picker = Some(super::file_picker::FilePickerModal::open(
                        super::file_picker::FilePickPurpose::SelectGameDir,
                        &self.config.game_dir,
                    ));
                }
                KeyCode::Char('c') => {
                    self.game_dir_picker = None;
                    self.editor_instance = None;
                    self.editor = Some(Editor::new(
                        EditKind::GlobalSetting(3),
                        self.config.game_dir.display().to_string(),
                    ));
                }
                KeyCode::F(2) if count > 0 => {
                    let idx = selected.min(count - 1);
                    let cur = dirs[idx].label.clone();
                    self.editor = Some(Editor::new(EditKind::GameDirAlias(idx), cur));
                }
                KeyCode::Delete if count > 1 => {
                    let idx = selected.min(count - 1);
                    let mut updated = dirs;
                    let removed = updated.remove(idx);
                    let mut candidate = self.config.clone();
                    candidate.game_dirs = updated;
                    if candidate.game_dir == removed.path {
                        candidate.game_dir = candidate.game_dirs[0].path.clone();
                    }
                    if let Err(err) = candidate.save() {
                        self.log(format!("{err:#}"));
                    } else {
                        self.config = candidate;
                        self.refresh_local_instances();
                        self.game_dir_picker = Some(
                            idx.min(self.config.effective_game_dirs().len().saturating_sub(1)),
                        );
                    }
                }
                _ => {}
            }
            return false;
        }

        if let Some(mut wizard) = self.export_wizard.take() {
            let count = 10usize;
            match key.code {
                KeyCode::Esc | KeyCode::Char('q') => return false,
                KeyCode::Up | KeyCode::Char('k') => {
                    wizard.selected = (wizard.selected + count - 1) % count;
                    self.export_wizard = Some(wizard);
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    wizard.selected = (wizard.selected + 1) % count;
                    self.export_wizard = Some(wizard);
                }
                KeyCode::Enter | KeyCode::Char(' ') => match wizard.selected {
                    0 => {
                        let cur = wizard.options.pack_name.clone();
                        self.export_wizard = Some(wizard);
                        self.editor = Some(Editor::new(EditKind::ExportWizardField(0), cur));
                    }
                    1 => {
                        let cur = wizard.options.version_id.clone();
                        self.export_wizard = Some(wizard);
                        self.editor = Some(Editor::new(EditKind::ExportWizardField(1), cur));
                    }
                    2 => {
                        let cur = wizard.output_path.clone();
                        self.export_wizard = Some(wizard);
                        self.editor = Some(Editor::new(EditKind::ExportWizardField(2), cur));
                    }
                    3 => {
                        wizard.options.include_mods_and_config =
                            !wizard.options.include_mods_and_config;
                        self.export_wizard = Some(wizard);
                    }
                    4 => {
                        wizard.options.include_scripts_and_datapacks =
                            !wizard.options.include_scripts_and_datapacks;
                        self.export_wizard = Some(wizard);
                    }
                    5 => {
                        wizard.options.include_resource_and_shaders =
                            !wizard.options.include_resource_and_shaders;
                        self.export_wizard = Some(wizard);
                    }
                    6 => {
                        wizard.options.include_game_options = !wizard.options.include_game_options;
                        self.export_wizard = Some(wizard);
                    }
                    7 => {
                        wizard.options.include_disabled_mods =
                            !wizard.options.include_disabled_mods;
                        self.export_wizard = Some(wizard);
                    }
                    8 => {
                        wizard.options.include_minimaps_and_servers =
                            !wizard.options.include_minimaps_and_servers;
                        self.export_wizard = Some(wizard);
                    }
                    _ => {
                        let config = self.config.clone();
                        let id = wizard.instance_id;
                        let out = std::path::PathBuf::from(wizard.output_path);
                        let opts = wizard.options;
                        self.work(super::state::WorkKind::Other, move |b| {
                            b.export_pack_with_options(&config, &id, &out, &opts)?;
                            Ok(tformat!("整合包已导出：{}", out.display()))
                        });
                    }
                },
                _ => self.export_wizard = Some(wizard),
            }
            return false;
        }

        if let Some(selected) = self.language_picker {
            let count = crate::localization::UiLanguage::ALL.len() + 1;
            match key.code {
                KeyCode::Up | KeyCode::Char('k') => {
                    self.language_picker = Some((selected + count - 1) % count)
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    self.language_picker = Some((selected + 1) % count)
                }
                KeyCode::Home => self.language_picker = Some(0),
                KeyCode::End => self.language_picker = Some(count - 1),
                KeyCode::Esc => self.language_picker = None,
                KeyCode::Enter => {
                    let code = if selected == 0 {
                        "auto"
                    } else {
                        crate::localization::UiLanguage::ALL[selected - 1].game_code()
                    };
                    match self.save_setting(None, 16, code) {
                        Ok(()) => self.language_picker = None,
                        Err(error) => self.log(format!("{error:#}")),
                    }
                }
                _ => {}
            }
            return false;
        }

        if let Some(picker) = &mut self.java_picker {
            let count = picker.runtimes.len() + 1;
            match key.code {
                KeyCode::Esc | KeyCode::Char('q') => self.java_picker = None,
                KeyCode::Up | KeyCode::Char('k') => {
                    picker.selected = (picker.selected + count - 1) % count;
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    picker.selected = (picker.selected + 1) % count;
                }
                KeyCode::Home => picker.selected = 0,
                KeyCode::End => picker.selected = count - 1,
                KeyCode::Enter => {
                    let picker = self.java_picker.take().unwrap();
                    let value = if picker.selected == 0 {
                        "auto".to_owned()
                    } else {
                        picker.runtimes[picker.selected - 1]
                            .path
                            .display()
                            .to_string()
                    };
                    if let Err(err) = self.save_setting(picker.scope.as_deref(), 1, &value) {
                        self.log(format!("{err:#}"));
                    }
                }
                _ => {}
            }
            return false;
        }

        if let Some(confirm) = self.confirm.clone() {
            match key.code {
                KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => {
                    self.execute_confirm(confirm);
                }
                KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('N') => {
                    self.confirm = None;
                }
                _ => {}
            }
            return false;
        }

        if self.help {
            match key.code {
                KeyCode::Esc | KeyCode::F(1) | KeyCode::Char('q') | KeyCode::Char('?') => {
                    self.help = false;
                    self.help_scroll = 0;
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    self.help_scroll = (self.help_scroll + 1).min(24)
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    self.help_scroll = self.help_scroll.saturating_sub(1)
                }
                KeyCode::Home => self.help_scroll = 0,
                _ => {}
            }
            return false;
        }

        if let Some(editor) = &mut self.editor {
            match key.code {
                KeyCode::Esc => {
                    self.editor = None;
                    self.pending_world_zip = None;
                    self.pending_pack_path = None;
                }
                KeyCode::Enter => self.save_editor(),
                _ => {
                    editor.handle_key(key.code, key.modifiers);
                }
            }
            return false;
        }

        if self.task_result.is_some() {
            match key.code {
                KeyCode::Up | KeyCode::Char('k') => {
                    self.result_scroll = self.result_scroll.saturating_sub(1)
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    self.result_scroll = self
                        .result_scroll
                        .saturating_add(1)
                        .min(self.result_max_scroll.get())
                }
                KeyCode::PageUp => self.result_scroll = self.result_scroll.saturating_sub(8),
                KeyCode::PageDown => {
                    self.result_scroll = self
                        .result_scroll
                        .saturating_add(8)
                        .min(self.result_max_scroll.get())
                }
                KeyCode::Home => self.result_scroll = 0,
                KeyCode::End => self.result_scroll = self.result_max_scroll.get(),
                KeyCode::Enter | KeyCode::Esc => self.task_result = None,
                KeyCode::Char('l') => {
                    self.task_result = None;
                    self.loader_picker = None;
                    self.show_logs();
                }
                _ => {}
            }
            return false;
        }

        if self.device_code.is_some() && self.task.is_some() {
            match key.code {
                KeyCode::Esc => {
                    self.device_code = None;
                    self.task_popup = false;
                }
                KeyCode::Char('c') => {
                    self.control.cancel();
                    self.device_code = None;
                }
                KeyCode::Char('l') => {
                    self.device_code = None;
                    self.task_popup = false;
                    self.show_logs();
                }
                _ => {}
            }
            return false;
        }

        if self.task_popup && self.task.is_some() {
            match key.code {
                KeyCode::Esc | KeyCode::F(6) => self.task_popup = false,
                KeyCode::Char('l') => {
                    self.task_popup = false;
                    self.loader_picker = None;
                    self.show_logs();
                }
                KeyCode::Char('p') if self.pause_allowed && !self.control.cancelled() => {
                    self.paused = self.control.toggle_pause();
                }
                KeyCode::Char('c') if self.task == Some(super::state::WorkKind::Game) => {
                    self.confirm = Some(ConfirmModal::StopGame);
                }
                KeyCode::Char('c') => {
                    self.control.cancel();
                    self.paused = false;
                }
                KeyCode::F(1) | KeyCode::Char('?') => self.help = true,
                _ => {}
            }
            return false;
        }

        let remote_mc = self.selected_remote().map(|v| v.id);
        if let Some(browser) = &mut self.modpack_browser {
            let count = browser.result.hits.len();
            match key.code {
                KeyCode::Esc | KeyCode::Char('q') => self.modpack_browser = None,
                KeyCode::Up | KeyCode::Char('k') if count > 0 => {
                    browser.selected = (browser.selected + count - 1) % count;
                }
                KeyCode::Down | KeyCode::Char('j') if count > 0 => {
                    browser.selected = (browser.selected + 1) % count;
                }
                KeyCode::Home => browser.selected = 0,
                KeyCode::End if count > 0 => browser.selected = count - 1,
                KeyCode::PageUp => browser.selected = browser.selected.saturating_sub(10),
                KeyCode::PageDown if count > 0 => {
                    browser.selected = (browser.selected + 10).min(count - 1);
                }
                KeyCode::Char('b') | KeyCode::Char('/') => {
                    let q = browser.query.clone();
                    self.editor = Some(Editor::new(EditKind::ModpackQuery, q));
                }
                KeyCode::Char('s') if self.task.is_none() => {
                    self.online_source = self.online_source.toggle();
                    let q = browser.query.clone();
                    let mc = browser.mc_version.clone();
                    self.search_modpacks(q, mc, 0);
                }
                KeyCode::Char('m') if self.task.is_none() => {
                    let next_mc = if browser.mc_version.is_some() {
                        None
                    } else {
                        remote_mc
                    };
                    let q = browser.query.clone();
                    self.search_modpacks(q, next_mc, 0);
                }
                KeyCode::Char('n') if self.task.is_none() => {
                    let offset = browser.result.offset.saturating_add(20);
                    if offset < browser.result.total_hits {
                        let q = browser.query.clone();
                        let mc = browser.mc_version.clone();
                        self.search_modpacks(q, mc, offset);
                    }
                }
                KeyCode::Char('p') if self.task.is_none() => {
                    let offset = browser.result.offset.saturating_sub(20);
                    let q = browser.query.clone();
                    let mc = browser.mc_version.clone();
                    self.search_modpacks(q, mc, offset);
                }
                KeyCode::Enter if self.task.is_none() => {
                    if let Some(hit) = browser.result.hits.get(browser.selected).cloned() {
                        self.pending_online_pack = Some(hit.project_id);
                        let suggested = format!("pack-{}", hit.slug);
                        self.editor = Some(Editor::new(EditKind::InstallOnlinePackId, suggested));
                    }
                }
                _ => {}
            }
            return false;
        }

        if let Some(picker) = &mut self.loader_picker {
            match key.code {
                KeyCode::Esc | KeyCode::Char('q') => self.loader_picker = None,
                KeyCode::Up | KeyCode::Char('k') => {
                    picker.selected = picker.selected.saturating_sub(1)
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    picker.selected = (picker.selected + 1).min(picker.versions.len())
                }
                KeyCode::Home => picker.selected = 0,
                KeyCode::End => picker.selected = picker.versions.len(),
                KeyCode::PageUp => picker.selected = picker.selected.saturating_sub(10),
                KeyCode::PageDown => {
                    picker.selected = (picker.selected + 10).min(picker.versions.len())
                }
                KeyCode::Char('n') if !picker.is_in_place => {
                    let current = picker.target_id.clone().unwrap_or_default();
                    self.editor = Some(Editor::new(EditKind::LoaderTargetId, current));
                }
                KeyCode::Enter if self.task.is_none() => {
                    let picker = self.loader_picker.take().unwrap();
                    let requested = picker
                        .selected
                        .checked_sub(1)
                        .map(|i| picker.versions[i].version.clone());
                    let config = self.config.clone();
                    let target = picker.target_id.clone();
                    self.work(super::state::WorkKind::Download, move |b| {
                        use crate::loader_catalog::InstallerKind;
                        let instance = match picker.kind {
                            InstallerKind::Fabric => b.install_loader_into(
                                &config,
                                Loader::Fabric,
                                &picker.game,
                                requested.as_deref(),
                                target.as_deref(),
                            )?,
                            InstallerKind::Quilt => b.install_loader_into(
                                &config,
                                Loader::Quilt,
                                &picker.game,
                                requested.as_deref(),
                                target.as_deref(),
                            )?,
                            InstallerKind::Forge => b.install_forge_into(
                                &config,
                                crate::forge::ForgeKind::Forge,
                                &picker.game,
                                requested.as_deref(),
                                target.as_deref(),
                            )?,
                            InstallerKind::NeoForge => b.install_forge_into(
                                &config,
                                crate::forge::ForgeKind::NeoForge,
                                &picker.game,
                                requested.as_deref(),
                                target.as_deref(),
                            )?,
                            InstallerKind::OptiFine => b.install_optifine_into(
                                &config,
                                &picker.game,
                                requested.as_deref(),
                                target.as_deref(),
                            )?,
                        };
                        Ok(tformat!(
                            "安装完成：{instance}，请前往本地版本启动",
                            instance = instance
                        ))
                    });
                }
                _ => {}
            }
            return false;
        }

        // 2. Global keys (work anywhere outside modals)
        match key.code {
            KeyCode::F(1) | KeyCode::Char('?') => {
                self.help = true;
                return false;
            }
            KeyCode::F(6) if self.task.is_some() => {
                self.task_popup = true;
                return false;
            }
            KeyCode::Char('p') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.command_palette =
                    Some((Editor::new(EditKind::CommandPalette, String::new()), 0));
                return false;
            }
            KeyCode::Char(':') => {
                self.command_palette =
                    Some((Editor::new(EditKind::CommandPalette, String::new()), 0));
                return false;
            }
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                if self.task.is_none() {
                    return true;
                }
                self.log(tr("请按 C 取消任务后退出"));
                return false;
            }
            KeyCode::Char('q')
                if !(self.page == PrimaryPage::Play
                    && self.focus == PaneFocus::Right
                    && self.wb_tab == WorkbenchTab::Worlds) =>
            {
                if self.task.is_none() {
                    return true;
                }
                self.log(tr("任务正在运行；C 取消任务，游戏终止需再按 Y 确认"));
                return false;
            }
            KeyCode::Char('c')
                if self.task.is_some()
                    && !(self.page == PrimaryPage::Play
                        && self.focus == PaneFocus::Right
                        && self.wb_tab == WorkbenchTab::Mods) =>
            {
                if self.task == Some(super::state::WorkKind::Game) {
                    self.confirm = Some(ConfirmModal::StopGame);
                } else {
                    self.control.cancel();
                    self.paused = false;
                    self.log(tr("正在取消，等待当前操作结束…"));
                }
                return false;
            }
            KeyCode::Char('p') if self.task.is_some() && self.pause_allowed => {
                if !self.control.cancelled() {
                    self.paused = self.control.toggle_pause();
                }
                return false;
            }
            KeyCode::Char(c @ '1'..='5') => {
                let idx = (c as usize) - ('1' as usize);
                self.switch_page(PrimaryPage::ALL[idx]);
                return false;
            }
            KeyCode::Tab | KeyCode::Char(']') => {
                let next = (self.page.index() + 1) % PrimaryPage::ALL.len();
                self.switch_page(PrimaryPage::ALL[next]);
                return false;
            }
            KeyCode::BackTab | KeyCode::Char('[') => {
                let prev =
                    (self.page.index() + PrimaryPage::ALL.len() - 1) % PrimaryPage::ALL.len();
                self.switch_page(PrimaryPage::ALL[prev]);
                return false;
            }
            KeyCode::Char('r') => {
                self.refresh();
                return false;
            }
            KeyCode::Char('v')
                if !(self.page == PrimaryPage::Play
                    && self.focus == PaneFocus::Right
                    && self.wb_tab == WorkbenchTab::Mods
                    && self.mod_search.is_some()) =>
            {
                let scope = if self.page == PrimaryPage::Play
                    && self.focus == PaneFocus::Right
                    && self.wb_tab == WorkbenchTab::Settings
                {
                    self.active_instance()
                } else {
                    None
                };
                self.detect_java(scope);
                return false;
            }
            _ => {}
        }

        // 3. Page-specific input routing
        match self.page {
            PrimaryPage::Play => self.key_play(key),
            PrimaryPage::Downloads => self.key_downloads(key),
            PrimaryPage::Accounts => self.key_accounts(key),
            PrimaryPage::Settings => self.key_settings(key),
            PrimaryPage::Logs => self.key_logs(key),
        }
        false
    }

    fn execute_confirm(&mut self, confirm: ConfirmModal) {
        self.confirm = None;
        match confirm {
            ConfirmModal::StopGame => {
                self.control.cancel();
                self.log(tr("正在终止游戏…"));
            }
            ConfirmModal::RemoveInstance(id) => {
                let result = crate::instances::trash(&self.config, &id);
                self.report(result.map(|entry| {
                    tformat!("实例已移至回收站，可在设置 › 回收站恢复：{}", entry.label)
                }));
                self.refresh_local_instances();
                self.focus = PaneFocus::Left;
            }
            ConfirmModal::RemoveWorld { instance, world } => {
                let result = crate::worlds::trash_world(&self.config, &instance, &world);
                self.report(result.map(|dst| tformat!("存档已移至回收站：{}", dst.display())));
                self.sync_managed_data();
            }
            ConfirmModal::RemoveAccount { id, .. } => {
                let result = self.accounts.remove(&id);
                self.report(result.map(|_| "账户与本机凭证已移除".into()));
                self.account_sel = self
                    .account_sel
                    .min(self.accounts.entries.len().saturating_sub(1));
            }
            ConfirmModal::PurgeTrash { token, .. } => {
                let result = crate::instances::purge_trash(&self.config, &token);
                self.report(result.map(|id| tformat!("已彻底删除回收站实例：{id}", id = id)));
                self.refresh_trash();
            }
        }
    }

    fn key_play(&mut self, key: event::KeyEvent) {
        if self.focus == PaneFocus::Left {
            let rows = self.visible_instance_rows();
            let count = rows.len();
            if move_cursor(&mut self.instance_sel, count, key.code) {
                self.sync_selection_to_managed();
                return;
            }
            if let Some(super::state::InstanceListRow::GroupHeader { modded, .. }) =
                rows.get(self.instance_sel).cloned()
            {
                if matches!(
                    key.code,
                    KeyCode::Enter | KeyCode::Char(' ') | KeyCode::Left | KeyCode::Right
                ) {
                    let idx = if modded { 0 } else { 1 };
                    self.instance_group_collapsed[idx] = !self.instance_group_collapsed[idx];
                    return;
                }
            }
            match key.code {
                KeyCode::Char('c') if self.task.is_none() => {
                    self.instance_cat_view = self.instance_cat_view.next();
                    self.restore_instance_selection();
                    self.sync_selection_to_managed();
                }
                KeyCode::Char(' ') => {
                    if let Some(id) = self.selected_instance() {
                        self.launch_instance(id);
                    }
                }
                KeyCode::Enter | KeyCode::Right => {
                    if self.selected_instance().is_some() {
                        self.sync_selection_to_managed();
                        self.focus = PaneFocus::Right;
                    }
                }
                KeyCode::Char('/') => {
                    self.editor = Some(Editor::new(
                        EditKind::InstanceSearch,
                        self.instance_query.clone(),
                    ));
                }
                KeyCode::Char('o') => {
                    if self.selected_instance().is_some() {
                        self.sync_selection_to_managed();
                        self.wb_tab = WorkbenchTab::Settings;
                        self.focus = PaneFocus::Right;
                    }
                }
                KeyCode::Char('m') => {
                    if self.selected_instance().is_some() {
                        self.sync_selection_to_managed();
                        self.wb_tab = WorkbenchTab::Mods;
                        self.focus = PaneFocus::Right;
                    }
                }
                KeyCode::Char('w') => {
                    if self.selected_instance().is_some() {
                        self.sync_selection_to_managed();
                        self.wb_tab = WorkbenchTab::Worlds;
                        self.focus = PaneFocus::Right;
                    }
                }
                KeyCode::Char('i') if self.task.is_none() => {
                    self.file_picker = Some(super::file_picker::FilePickerModal::open(
                        super::file_picker::FilePickPurpose::ImportModpack,
                        &self.config.game_dir,
                    ));
                }
                KeyCode::Char('p') if self.task.is_none() => self.toggle_pin_selected(),
                KeyCode::Char('s') => {
                    self.instance_sort = self.instance_sort.next();
                    self.restore_instance_selection();
                    self.sync_selection_to_managed();
                }
                KeyCode::Char('d') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    self.edit_or_toggle_setting(None, 3, false);
                }
                KeyCode::Char('H') => {
                    self.show_hidden_instances = !self.show_hidden_instances;
                    self.restore_instance_selection();
                    self.sync_selection_to_managed();
                }
                KeyCode::Char('g') => self.trigger_overview_action(10),
                KeyCode::Char('x') => self.trigger_overview_action(1),
                KeyCode::Char('b') => self.trigger_overview_action(2),
                KeyCode::Char('d') => self.trigger_overview_action(3),
                KeyCode::Char('l') => self.trigger_overview_action(4),
                KeyCode::F(2) => self.trigger_overview_action(5),
                KeyCode::Char('t') => self.trigger_overview_action(7),
                KeyCode::Char('e') => self.trigger_overview_action(8),
                KeyCode::Delete => self.trigger_overview_action(OVERVIEW_ACTIONS.len() - 1),
                KeyCode::Char('f') => self.install_loader_shortcut(Loader::Fabric, false),
                KeyCode::Char('u') => self.install_loader_shortcut(Loader::Quilt, false),
                KeyCode::Char('h') => {
                    self.install_forge_shortcut(crate::forge::ForgeKind::Forge, false)
                }
                KeyCode::Char('n') => {
                    self.install_forge_shortcut(crate::forge::ForgeKind::NeoForge, false)
                }
                KeyCode::F(7) => {
                    self.choose_loader(crate::loader_catalog::InstallerKind::OptiFine, false)
                }
                _ => {}
            }
            return;
        }

        // Right Pane: Instance Workbench
        match key.code {
            KeyCode::Right => {
                self.wb_tab = self.wb_tab.next();
                return;
            }
            KeyCode::Left => {
                if self.wb_tab == WorkbenchTab::Overview {
                    self.focus = PaneFocus::Left;
                } else {
                    self.wb_tab = self.wb_tab.prev();
                }
                return;
            }
            KeyCode::Esc => {
                if self.wb_tab == WorkbenchTab::Mods && self.mod_versions.is_some() {
                    self.mod_versions = None;
                    self.mod_sel = 0;
                } else if self.wb_tab == WorkbenchTab::Mods && self.mod_search.is_some() {
                    self.mod_search = None;
                    self.mod_sel = 0;
                } else if self.wb_tab == WorkbenchTab::Mods && self.mod_removed.is_some() {
                    self.mod_removed = None;
                    self.mod_sel = 0;
                } else if self.wb_tab == WorkbenchTab::Mods && !self.mod_selected_files.is_empty() {
                    self.mod_selected_files.clear();
                } else if self.wb_tab == WorkbenchTab::Worlds && self.datapack_search.is_some() {
                    self.datapack_search = None;
                } else if self.wb_tab == WorkbenchTab::Worlds && self.world_datapacks.is_some() {
                    self.world_datapacks = None;
                } else {
                    self.focus = PaneFocus::Left;
                }
                return;
            }
            KeyCode::Backspace
                if !matches!(self.wb_tab, WorkbenchTab::Mods | WorkbenchTab::Settings) =>
            {
                self.focus = PaneFocus::Left;
                return;
            }
            _ => {}
        }

        match self.wb_tab {
            WorkbenchTab::Overview => {
                if move_cursor(&mut self.wb_overview_sel, OVERVIEW_ACTIONS.len(), key.code) {
                    return;
                }
                match key.code {
                    KeyCode::Enter => self.trigger_overview_action(self.wb_overview_sel),
                    KeyCode::Char(' ') => self.trigger_overview_action(0),
                    KeyCode::Char('s') if self.task.is_none() => {
                        self.work(super::state::WorkKind::Other, |b| {
                            let found = crate::lan_share_service::scan_lan_worlds(1200)?;
                            let count = found.len();
                            let _ = b.tx.send(Message::LanWorlds(found));
                            Ok(tformat!(
                                "局域网扫描完成，发现 {count} 个房间",
                                count = count
                            ))
                        });
                    }
                    _ => {}
                }
            }
            WorkbenchTab::Settings => {
                if move_cursor(
                    &mut self.wb_setting_sel,
                    INSTANCE_SETTING_INDICES.len(),
                    key.code,
                ) {
                    return;
                }
                let idx = self.active_instance_setting_index();
                match key.code {
                    KeyCode::Enter => {
                        if let Some(id) = self.active_instance() {
                            self.edit_or_toggle_setting(Some(id), idx, false);
                        }
                    }
                    KeyCode::Char(' ') => {
                        if let Some(id) = self.active_instance() {
                            self.edit_or_toggle_setting(Some(id), idx, true);
                        }
                    }
                    KeyCode::Backspace | KeyCode::Delete if self.task.is_none() => {
                        if let Some(id) = self.active_instance() {
                            self.reset_single_setting(&id, idx);
                        }
                    }
                    KeyCode::Char('d') if self.task.is_none() => {
                        if let Some(id) = self.active_instance() {
                            let res = crate::instances::reset_settings(&mut self.config, &id);
                            self.report(res.map(|_| "实例已恢复继承全局设置".into()));
                            self.sync_managed_data();
                        }
                    }
                    KeyCode::Char('g') => self.switch_page(PrimaryPage::Settings),
                    KeyCode::Char('s') if self.task.is_none() => {
                        if let Some(id) = self.active_instance() {
                            let candidates: Vec<String> = self
                                .local
                                .iter()
                                .filter(|other| *other != &id)
                                .filter(|other| {
                                    self.config
                                        .effective(other)
                                        .and_then(|c| c.instance_path(other))
                                        .is_ok_and(|p| p.join("options.txt").is_file())
                                })
                                .cloned()
                                .collect();
                            if candidates.is_empty() {
                                self.log(tr("未找到包含 options.txt 的其他实例"));
                            } else {
                                self.options_sync_picker = Some((candidates, 0));
                            }
                        }
                    }
                    _ => {}
                }
            }
            WorkbenchTab::Mods => {
                let count = self.mod_item_count();
                if move_cursor(&mut self.mod_sel, count, key.code) {
                    return;
                }
                match key.code {
                    KeyCode::Enter | KeyCode::Char(' ') if self.task.is_none() => {
                        if let Some(removed) = &self.mod_removed {
                            if let (Some(id), Some(entry)) =
                                (self.active_instance(), removed.get(self.mod_sel))
                            {
                                let token = entry.token.clone();
                                let res = mods::restore(&self.config, &id, &token);
                                self.report(res.map(|filename| {
                                    tformat!("已恢复 {filename}", filename = filename)
                                }));
                                self.open_removed_mods();
                                self.sync_managed_data();
                            }
                        } else if let Some((project, versions)) = &self.mod_versions {
                            if let Some(ver) = versions.get(self.mod_sel) {
                                self.install_online_mod(project.clone(), Some(ver.id.clone()));
                            }
                        } else if let Some(search) = &self.mod_search {
                            if let Some(hit) = search.hits.get(self.mod_sel) {
                                self.install_online_mod(hit.project_id.clone(), None);
                            }
                        } else if let Some(id) = self.active_instance() {
                            if !self.mod_selected_files.is_empty() {
                                let files: Vec<String> =
                                    self.mod_selected_files.iter().cloned().collect();
                                let any_disabled = files
                                    .iter()
                                    .any(|f| f.to_ascii_lowercase().ends_with(".disabled"));
                                let res = mods::set_enabled_batch(
                                    &self.config,
                                    &id,
                                    &files,
                                    any_disabled,
                                );
                                self.report(
                                    res.map(|n| tformat!("已批量更新 {n} 个 Mod 状态", n = n)),
                                );
                                self.mod_selected_files.clear();
                                self.sync_managed_data();
                            } else if let Some(entry) = self.visible_local_mods().get(self.mod_sel)
                            {
                                let filename = entry.filename.clone();
                                let res = mods::toggle(&self.config, &id, &filename);
                                self.report(res.map(|_| "Mod 状态已更新，下次启动生效".into()));
                                self.sync_managed_data();
                            }
                        }
                    }
                    KeyCode::Char('/')
                        if self.mod_search.is_none()
                            && self.mod_versions.is_none()
                            && self.mod_removed.is_none() =>
                    {
                        self.editor = Some(Editor::new(
                            EditKind::ModLocalFilter,
                            self.mod_local_query.clone(),
                        ));
                    }
                    KeyCode::Char('a')
                        if key.modifiers.contains(KeyModifiers::CONTROL)
                            && self.mod_search.is_none()
                            && self.mod_versions.is_none()
                            && self.mod_removed.is_none() =>
                    {
                        let visible_names: Vec<String> = self
                            .visible_local_mods()
                            .into_iter()
                            .map(|m| m.filename.clone())
                            .collect();
                        if !visible_names.is_empty()
                            && visible_names
                                .iter()
                                .all(|n| self.mod_selected_files.contains(n))
                        {
                            self.mod_selected_files.clear();
                        } else {
                            self.mod_selected_files.extend(visible_names);
                        }
                    }
                    KeyCode::Char('e')
                        if self.mod_search.is_none()
                            && self.mod_versions.is_none()
                            && self.mod_removed.is_none() =>
                    {
                        self.mod_status_filter = self.mod_status_filter.next();
                        self.mod_sel = 0;
                    }
                    KeyCode::Char('m') | KeyCode::Insert
                        if self.mod_search.is_none()
                            && self.mod_versions.is_none()
                            && self.mod_removed.is_none() =>
                    {
                        if let Some(entry) = self.visible_local_mods().get(self.mod_sel) {
                            let name = entry.filename.clone();
                            if !self.mod_selected_files.remove(&name) {
                                self.mod_selected_files.insert(name);
                            }
                        }
                    }
                    KeyCode::Char('g')
                        if self.mod_search.is_none()
                            && self.mod_versions.is_none()
                            && self.mod_removed.is_none() =>
                    {
                        if let Some(id) = self.active_instance() {
                            let res =
                                crate::instances::open_instance_subdir(&self.config, &id, "mods");
                            self.report(res.map(|p| tformat!("已打开 Mod 目录：{}", p.display())));
                        }
                    }
                    KeyCode::Char('a') if self.task.is_none() => {
                        self.file_picker = Some(super::file_picker::FilePickerModal::open(
                            super::file_picker::FilePickPurpose::ImportMod,
                            &self.config.game_dir,
                        ));
                    }
                    KeyCode::Char('b') | KeyCode::Char('f') if self.task.is_none() => {
                        self.editor = Some(Editor::new(EditKind::ModQuery, self.mod_query.clone()));
                    }
                    KeyCode::Char('s') if self.mod_search.is_some() && self.task.is_none() => {
                        self.online_source = self.online_source.toggle();
                        let q = self.mod_query.clone();
                        self.search_online_mods(q, 0);
                    }
                    KeyCode::Char('c')
                        if self.task.is_none()
                            && self.mod_search.is_none()
                            && self.mod_versions.is_none()
                            && self.mod_removed.is_none() =>
                    {
                        self.audit_mods();
                    }
                    KeyCode::Char('v') if self.mod_search.is_some() && self.task.is_none() => {
                        self.load_mod_versions();
                    }
                    KeyCode::Char('u') if self.task.is_none() => {
                        if self.mod_updates_only && self.mod_search.is_some() {
                            if let Some(id) = self.active_instance() {
                                let config = self.config.clone();
                                self.work(super::state::WorkKind::Download, move |b| {
                                    b.update_all_mods(&config, &id)
                                });
                            }
                        } else {
                            self.check_mod_updates();
                        }
                    }
                    KeyCode::Char('l') => {
                        self.mod_search = None;
                        self.mod_versions = None;
                        self.mod_removed = None;
                        self.mod_sel = 0;
                        self.sync_managed_data();
                    }
                    KeyCode::Backspace => {
                        if self.mod_versions.is_some() {
                            self.mod_versions = None;
                            self.mod_sel = 0;
                        } else if self.mod_search.is_some() {
                            self.mod_search = None;
                            self.mod_sel = 0;
                        } else if self.mod_removed.is_some() {
                            self.mod_removed = None;
                            self.mod_sel = 0;
                        } else {
                            self.focus = PaneFocus::Left;
                        }
                    }
                    KeyCode::Char('n') if self.task.is_none() && !self.mod_updates_only => {
                        if let Some(res) = &self.mod_search {
                            let offset = res.offset.saturating_add(20);
                            if offset < res.total_hits {
                                self.search_online_mods(self.mod_query.clone(), offset);
                            }
                        }
                    }
                    KeyCode::Char('p') if self.task.is_none() && !self.mod_updates_only => {
                        if let Some(res) = &self.mod_search {
                            self.search_online_mods(
                                self.mod_query.clone(),
                                res.offset.saturating_sub(20),
                            );
                        }
                    }
                    KeyCode::Delete | KeyCode::Char('x')
                        if self.task.is_none()
                            && self.mod_search.is_none()
                            && self.mod_versions.is_none()
                            && self.mod_removed.is_none() =>
                    {
                        if let Some(id) = self.active_instance() {
                            if !self.mod_selected_files.is_empty() {
                                let files: Vec<String> =
                                    self.mod_selected_files.iter().cloned().collect();
                                let res = mods::remove_batch(&self.config, &id, &files);
                                self.report(
                                    res.map(|n| tformat!("已批量移出 {n} 个 Mod 到备份", n = n)),
                                );
                                self.mod_selected_files.clear();
                                self.sync_managed_data();
                            } else if let Some(entry) = self.visible_local_mods().get(self.mod_sel)
                            {
                                let filename = entry.filename.clone();
                                let res =
                                    mods::remove(&self.config, &id, &filename).map(|backup| {
                                        tformat!("Mod 已移出，备份：{}", backup.display())
                                    });
                                self.report(res);
                                self.sync_managed_data();
                            }
                        }
                    }
                    KeyCode::Char('z')
                        if self.task.is_none()
                            && self.mod_search.is_none()
                            && self.mod_versions.is_none() =>
                    {
                        self.open_removed_mods();
                    }
                    KeyCode::Char('i')
                        if self.mod_search.is_none()
                            && self.mod_versions.is_none()
                            && self.mod_removed.is_none() =>
                    {
                        self.show_selected_mod_info();
                    }
                    _ => {}
                }
            }
            WorkbenchTab::Packs => {
                let count = self.pack_item_count();
                if move_cursor(&mut self.pack_sel, count, key.code) {
                    return;
                }
                match key.code {
                    KeyCode::Char('s') if self.pack_search.is_some() && self.task.is_none() => {
                        self.online_source = self.online_source.toggle();
                        let q = self.pack_query.clone();
                        self.search_online_packs(q, 0);
                    }
                    KeyCode::Char('g')
                        if self.pack_search.is_none() && self.pack_removed.is_none() =>
                    {
                        if let Some(id) = self.active_instance() {
                            let sub = self.pack_kind.subdir();
                            let res =
                                crate::instances::open_instance_subdir(&self.config, &id, sub);
                            self.report(res.map(|p| tformat!("已打开目录：{}", p.display())));
                        }
                    }
                    KeyCode::Char('s')
                        if self.pack_search.is_none() && self.pack_removed.is_none() =>
                    {
                        self.pack_kind = match self.pack_kind {
                            content_pack_service::PackKind::ResourcePack => {
                                content_pack_service::PackKind::ShaderPack
                            }
                            content_pack_service::PackKind::ShaderPack => {
                                content_pack_service::PackKind::Schematic
                            }
                            content_pack_service::PackKind::Schematic => {
                                content_pack_service::PackKind::ResourcePack
                            }
                        };
                        self.pack_sel = 0;
                        self.sync_managed_data();
                    }
                    KeyCode::Enter | KeyCode::Char(' ') if self.task.is_none() => {
                        if let Some(removed) = &self.pack_removed {
                            if let (Some(id), Some(entry)) =
                                (self.active_instance(), removed.get(self.pack_sel))
                            {
                                let token = entry.token.clone();
                                let res = content_pack_service::restore(
                                    &self.config,
                                    &id,
                                    self.pack_kind,
                                    &token,
                                );
                                self.report(
                                    res.map(|f| tformat!("已恢复 {filename}", filename = f)),
                                );
                                self.open_removed_packs();
                                self.sync_managed_data();
                            }
                        } else if let Some(search) = &self.pack_search {
                            if let Some(hit) = search.hits.get(self.pack_sel) {
                                self.install_online_pack(hit.project_id.clone());
                            }
                        } else if let (Some(id), Some(entry)) =
                            (self.active_instance(), self.pack_list.get(self.pack_sel))
                        {
                            let filename = entry.filename.clone();
                            let res = content_pack_service::toggle(
                                &self.config,
                                &id,
                                self.pack_kind,
                                &filename,
                            );
                            self.report(res.map(|_| tr("状态已更新").into()));
                            self.sync_managed_data();
                        }
                    }
                    KeyCode::Char('a')
                        if key.modifiers.contains(KeyModifiers::CONTROL)
                            && self.mod_search.is_none()
                            && self.mod_versions.is_none()
                            && self.mod_removed.is_none() =>
                    {
                        let visible_names: Vec<String> = self
                            .visible_local_mods()
                            .into_iter()
                            .map(|m| m.filename.clone())
                            .collect();
                        if !visible_names.is_empty()
                            && visible_names
                                .iter()
                                .all(|n| self.mod_selected_files.contains(n))
                        {
                            self.mod_selected_files.clear();
                        } else {
                            self.mod_selected_files.extend(visible_names);
                        }
                    }
                    KeyCode::Char('e')
                        if self.mod_search.is_none()
                            && self.mod_versions.is_none()
                            && self.mod_removed.is_none() =>
                    {
                        self.mod_status_filter = self.mod_status_filter.next();
                        self.mod_sel = 0;
                    }
                    KeyCode::Char('m') | KeyCode::Insert
                        if self.mod_search.is_none()
                            && self.mod_versions.is_none()
                            && self.mod_removed.is_none() =>
                    {
                        if let Some(entry) = self.visible_local_mods().get(self.mod_sel) {
                            let name = entry.filename.clone();
                            if !self.mod_selected_files.remove(&name) {
                                self.mod_selected_files.insert(name);
                            }
                        }
                    }
                    KeyCode::Char('g')
                        if self.mod_search.is_none()
                            && self.mod_versions.is_none()
                            && self.mod_removed.is_none() =>
                    {
                        if let Some(id) = self.active_instance() {
                            let res =
                                crate::instances::open_instance_subdir(&self.config, &id, "mods");
                            self.report(res.map(|p| tformat!("已打开 Mod 目录：{}", p.display())));
                        }
                    }
                    KeyCode::Char('a') if self.task.is_none() => {
                        let purpose = if self.pack_kind == content_pack_service::PackKind::Schematic
                        {
                            super::file_picker::FilePickPurpose::ImportSchematic
                        } else {
                            super::file_picker::FilePickPurpose::ImportContentPack
                        };
                        self.file_picker = Some(super::file_picker::FilePickerModal::open(
                            purpose,
                            &self.config.game_dir,
                        ));
                    }
                    KeyCode::Char('b') | KeyCode::Char('f') if self.task.is_none() => {
                        if self.pack_kind == content_pack_service::PackKind::Schematic {
                            self.log(tr(
                                "原理图请按 A 从本地导入 (.litematic / .schem / .schematic / .nbt)",
                            ));
                        } else {
                            self.editor = Some(Editor::new(
                                EditKind::ContentPackQuery,
                                self.pack_query.clone(),
                            ));
                        }
                    }
                    KeyCode::Char('n') if self.task.is_none() => {
                        if let Some(res) = &self.pack_search {
                            let offset = res.offset.saturating_add(20);
                            if offset < res.total_hits {
                                self.search_online_packs(self.pack_query.clone(), offset);
                            }
                        }
                    }
                    KeyCode::Char('p') if self.task.is_none() => {
                        if let Some(res) = &self.pack_search {
                            self.search_online_packs(
                                self.pack_query.clone(),
                                res.offset.saturating_sub(20),
                            );
                        }
                    }
                    KeyCode::Delete
                        if self.task.is_none()
                            && self.pack_search.is_none()
                            && self.pack_removed.is_none() =>
                    {
                        if let (Some(id), Some(entry)) =
                            (self.active_instance(), self.pack_list.get(self.pack_sel))
                        {
                            let filename = entry.filename.clone();
                            let res = content_pack_service::remove(
                                &self.config,
                                &id,
                                self.pack_kind,
                                &filename,
                            )
                            .map(|b| tformat!("已移出，备份：{}", b.display()));
                            self.report(res);
                            self.sync_managed_data();
                        }
                    }
                    KeyCode::Char('z') if self.task.is_none() && self.pack_search.is_none() => {
                        self.open_removed_packs();
                    }
                    KeyCode::Char('l') | KeyCode::Backspace => {
                        if self.pack_search.is_some() || self.pack_removed.is_some() {
                            self.pack_search = None;
                            self.pack_removed = None;
                            self.pack_sel = 0;
                        } else {
                            self.focus = PaneFocus::Left;
                        }
                    }
                    _ => {}
                }
            }
            WorkbenchTab::Worlds => {
                if let Some((world_name, query, search, mut sel)) = self.datapack_search.take() {
                    let count = search.hits.len();
                    if move_cursor(&mut sel, count, key.code) {
                        self.datapack_search = Some((world_name, query, search, sel));
                        return;
                    }
                    match key.code {
                        KeyCode::Esc | KeyCode::Backspace => {
                            if let Some(id) = self.active_instance() {
                                if let Ok(dps) =
                                    crate::worlds::list_datapacks(&self.config, &id, &world_name)
                                {
                                    self.world_datapacks = Some((world_name, dps, 0));
                                }
                            }
                        }
                        KeyCode::Char('s') if self.task.is_none() => {
                            self.online_source = self.online_source.toggle();
                            self.search_online_datapacks(world_name, query, 0);
                        }
                        KeyCode::Enter | KeyCode::Char(' ') if self.task.is_none() => {
                            if let Some(hit) = search.hits.get(sel) {
                                self.install_online_datapack(
                                    world_name.clone(),
                                    hit.project_id.clone(),
                                );
                            }
                            self.datapack_search = Some((world_name, query, search, sel));
                        }
                        _ => self.datapack_search = Some((world_name, query, search, sel)),
                    }
                    return;
                }
                if let Some((world_name, dps, mut sel)) = self.world_datapacks.take() {
                    let count = dps.len();
                    if move_cursor(&mut sel, count, key.code) {
                        self.world_datapacks = Some((world_name, dps, sel));
                        return;
                    }
                    match key.code {
                        KeyCode::Esc | KeyCode::Backspace => {}
                        KeyCode::Char(' ') | KeyCode::Enter if count > 0 && self.task.is_none() => {
                            if let Some(id) = self.active_instance() {
                                let file = dps[sel.min(count - 1)].filename.clone();
                                let res = crate::worlds::toggle_datapack(
                                    &self.config,
                                    &id,
                                    &world_name,
                                    &file,
                                );
                                self.report(res.map(|en| {
                                    if en {
                                        "数据包已启用".into()
                                    } else {
                                        "数据包已禁用".into()
                                    }
                                }));
                                if let Ok(updated) =
                                    crate::worlds::list_datapacks(&self.config, &id, &world_name)
                                {
                                    self.world_datapacks = Some((
                                        world_name,
                                        updated,
                                        sel.min(count.saturating_sub(1)),
                                    ));
                                }
                                self.sync_managed_data();
                            }
                        }
                        KeyCode::Char('a') | KeyCode::Char('i') if self.task.is_none() => {
                            self.world_datapacks = Some((world_name.clone(), dps, sel));
                            self.file_picker = Some(super::file_picker::FilePickerModal::open(
                                super::file_picker::FilePickPurpose::ImportDatapack(world_name),
                                &self.config.game_dir,
                            ));
                        }
                        KeyCode::Char('f') | KeyCode::Char('b') if self.task.is_none() => {
                            self.world_datapacks = Some((world_name, dps, sel));
                            self.editor = Some(Editor::new(EditKind::DatapackQuery, String::new()));
                        }
                        KeyCode::Delete if count > 0 && self.task.is_none() => {
                            if let Some(id) = self.active_instance() {
                                let file = dps[sel.min(count - 1)].filename.clone();
                                let res = crate::worlds::remove_datapack(
                                    &self.config,
                                    &id,
                                    &world_name,
                                    &file,
                                );
                                self.report(res.map(|()| "数据包已移除".into()));
                                if let Ok(updated) =
                                    crate::worlds::list_datapacks(&self.config, &id, &world_name)
                                {
                                    self.world_datapacks = Some((
                                        world_name,
                                        updated,
                                        sel.min(count.saturating_sub(1)),
                                    ));
                                }
                                self.sync_managed_data();
                            }
                        }
                        _ => self.world_datapacks = Some((world_name, dps, sel)),
                    }
                    return;
                }
                if move_cursor(&mut self.world_sel, self.world_list.len(), key.code) {
                    return;
                }
                match key.code {
                    KeyCode::Char(' ') | KeyCode::Char('p') if self.task.is_none() => {
                        if let (Some(id), Some(world)) = (
                            self.active_instance(),
                            self.world_list.get(self.world_sel).map(|w| w.name.clone()),
                        ) {
                            self.launch_world_quickplay(id, world);
                        }
                    }
                    KeyCode::Char('q') if self.task.is_none() => {
                        if let (Some(id), Some(world)) = (
                            self.active_instance(),
                            self.world_list.get(self.world_sel).map(|w| w.name.clone()),
                        ) {
                            if let Err(e) = self.save_setting(Some(&id), 17, &world) {
                                self.log(format!("{e:#}"));
                            }
                        }
                    }
                    KeyCode::Enter | KeyCode::Char('b') if self.task.is_none() => {
                        if let Some(world) = self.world_list.get(self.world_sel) {
                            let stamp = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .unwrap_or_default()
                                .as_secs();
                            self.editor = Some(Editor::new(
                                EditKind::BackupWorld,
                                format!("{}-{stamp}.zip", world.name),
                            ));
                        }
                    }
                    KeyCode::Char('a') if self.task.is_none() => {
                        self.file_picker = Some(super::file_picker::FilePickerModal::open(
                            super::file_picker::FilePickPurpose::ImportWorldZip,
                            &self.config.game_dir,
                        ));
                    }
                    KeyCode::Char('i') if self.task.is_none() => {
                        if let Some(world) = self.world_list.get(self.world_sel) {
                            if let Some(nbt) = world.nbt.clone() {
                                self.world_info_modal = Some((world.name.clone(), nbt));
                            } else {
                                self.log(tr("该存档缺少或无法解析 level.dat"));
                            }
                        }
                    }
                    KeyCode::Char('d') if self.task.is_none() => {
                        if let (Some(id), Some(world)) = (
                            self.active_instance(),
                            self.world_list.get(self.world_sel).map(|w| w.name.clone()),
                        ) {
                            match crate::worlds::list_datapacks(&self.config, &id, &world) {
                                Ok(dps) => self.world_datapacks = Some((world, dps, 0)),
                                Err(e) => self.log(format!("{e:#}")),
                            }
                        }
                    }
                    KeyCode::Char('g') => {
                        if let (Some(id), Some(world)) = (
                            self.active_instance(),
                            self.world_list.get(self.world_sel).map(|w| w.name.clone()),
                        ) {
                            let res = crate::worlds::open_dir(&self.config, &id, &world);
                            self.report(res.map(|p| tformat!("已打开存档目录：{}", p.display())));
                        }
                    }
                    KeyCode::F(2) if self.task.is_none() => {
                        if let Some(world) = self.world_list.get(self.world_sel) {
                            self.editor =
                                Some(Editor::new(EditKind::RenameWorld, world.name.clone()));
                        }
                    }
                    KeyCode::Char('t') if self.task.is_none() => {
                        if let Some(world) = self.world_list.get(self.world_sel) {
                            self.editor = Some(Editor::new(
                                EditKind::CloneWorld,
                                format!("{}-copy", world.name),
                            ));
                        }
                    }
                    KeyCode::Delete if self.task.is_none() => {
                        if let (Some(id), Some(world)) = (
                            self.active_instance(),
                            self.world_list.get(self.world_sel).map(|w| w.name.clone()),
                        ) {
                            self.confirm = Some(ConfirmModal::RemoveWorld {
                                instance: id,
                                world,
                            });
                        }
                    }
                    KeyCode::Char('s') if self.task.is_none() => {
                        self.work(super::state::WorkKind::Other, |b| {
                            let found = crate::lan_share_service::scan_lan_worlds(1200)?;
                            let count = found.len();
                            let _ = b.tx.send(Message::LanWorlds(found));
                            Ok(tformat!(
                                "局域网扫描完成，发现 {count} 个房间",
                                count = count
                            ))
                        });
                    }
                    _ => {}
                }
            }
            WorkbenchTab::Servers => {
                if move_cursor(&mut self.server_sel, self.server_list.len(), key.code) {
                    return;
                }
                match key.code {
                    KeyCode::Char(' ') | KeyCode::Char('p') if self.task.is_none() => {
                        if let (Some(id), Some(entry)) = (
                            self.active_instance(),
                            self.server_list.get(self.server_sel).cloned(),
                        ) {
                            self.launch_server_quickplay(id, entry.ip);
                        }
                    }
                    KeyCode::Enter | KeyCode::Char('t') if self.task.is_none() => {
                        self.ping_selected_server();
                    }
                    KeyCode::Char('a')
                        if key.modifiers.contains(KeyModifiers::CONTROL)
                            && self.mod_search.is_none()
                            && self.mod_versions.is_none()
                            && self.mod_removed.is_none() =>
                    {
                        let visible_names: Vec<String> = self
                            .visible_local_mods()
                            .into_iter()
                            .map(|m| m.filename.clone())
                            .collect();
                        if !visible_names.is_empty()
                            && visible_names
                                .iter()
                                .all(|n| self.mod_selected_files.contains(n))
                        {
                            self.mod_selected_files.clear();
                        } else {
                            self.mod_selected_files.extend(visible_names);
                        }
                    }
                    KeyCode::Char('e')
                        if self.mod_search.is_none()
                            && self.mod_versions.is_none()
                            && self.mod_removed.is_none() =>
                    {
                        self.mod_status_filter = self.mod_status_filter.next();
                        self.mod_sel = 0;
                    }
                    KeyCode::Char('m') | KeyCode::Insert
                        if self.mod_search.is_none()
                            && self.mod_versions.is_none()
                            && self.mod_removed.is_none() =>
                    {
                        if let Some(entry) = self.visible_local_mods().get(self.mod_sel) {
                            let name = entry.filename.clone();
                            if !self.mod_selected_files.remove(&name) {
                                self.mod_selected_files.insert(name);
                            }
                        }
                    }
                    KeyCode::Char('g')
                        if self.mod_search.is_none()
                            && self.mod_versions.is_none()
                            && self.mod_removed.is_none() =>
                    {
                        if let Some(id) = self.active_instance() {
                            let res =
                                crate::instances::open_instance_subdir(&self.config, &id, "mods");
                            self.report(res.map(|p| tformat!("已打开 Mod 目录：{}", p.display())));
                        }
                    }
                    KeyCode::Char('a') if self.task.is_none() => {
                        self.editing_server_idx = None;
                        self.editor = Some(Editor::new(EditKind::ServerName, String::new()));
                    }
                    KeyCode::Char('e') | KeyCode::F(2) if self.task.is_none() => {
                        if let Some(entry) = self.server_list.get(self.server_sel) {
                            self.editing_server_idx = Some(self.server_sel);
                            self.editor =
                                Some(Editor::new(EditKind::ServerName, entry.name.clone()));
                        }
                    }
                    KeyCode::Delete if self.task.is_none() => {
                        if let Some(id) = self.active_instance() {
                            let res = crate::server_list_service::remove(
                                &self.config,
                                &id,
                                self.server_sel,
                            )
                            .map(|e| tformat!("已移除服务器：{}", e.name));
                            self.report(res);
                            self.sync_managed_data();
                        }
                    }
                    KeyCode::Char('q') if self.task.is_none() => {
                        if let (Some(id), Some(entry)) = (
                            self.active_instance(),
                            self.server_list.get(self.server_sel).cloned(),
                        ) {
                            if let Err(e) = self.save_setting(Some(&id), 14, &entry.ip) {
                                self.log(format!("{e:#}"));
                            }
                        }
                    }
                    KeyCode::Char('J') if self.task.is_none() => {
                        if let Some(id) = self.active_instance() {
                            if let Ok(next) = crate::server_list_service::move_entry(
                                &self.config,
                                &id,
                                self.server_sel,
                                1,
                            ) {
                                self.server_sel = next;
                                self.sync_managed_data();
                            }
                        }
                    }
                    KeyCode::Char('K') if self.task.is_none() => {
                        if let Some(id) = self.active_instance() {
                            if let Ok(next) = crate::server_list_service::move_entry(
                                &self.config,
                                &id,
                                self.server_sel,
                                -1,
                            ) {
                                self.server_sel = next;
                                self.sync_managed_data();
                            }
                        }
                    }
                    KeyCode::Char('s') if self.task.is_none() => {
                        self.work(super::state::WorkKind::Other, |b| {
                            let found = crate::lan_share_service::scan_lan_worlds(1200)?;
                            let count = found.len();
                            let _ = b.tx.send(Message::LanWorlds(found));
                            Ok(tformat!(
                                "局域网扫描完成，发现 {count} 个房间",
                                count = count
                            ))
                        });
                    }
                    _ => {}
                }
            }
            WorkbenchTab::Loaders => {
                let rows = super::view::wb_loader_rows(
                    self.active_instance()
                        .and_then(|id| self.summaries.get(&id)),
                );
                if move_cursor(&mut self.wb_loader_sel, rows.len(), key.code) {
                    return;
                }
                let selected_row = rows.get(self.wb_loader_sel).copied();
                match key.code {
                    KeyCode::Enter => match selected_row {
                        Some(super::state::WbLoaderRow::LocalOptiFine) if self.task.is_none() => {
                            self.file_picker = Some(super::file_picker::FilePickerModal::open(
                                super::file_picker::FilePickPurpose::LocalOptiFineJar,
                                &self.config.game_dir,
                            ));
                        }
                        Some(super::state::WbLoaderRow::MinecraftCore) => {
                            self.trigger_overview_action(1);
                        }
                        Some(super::state::WbLoaderRow::Installer(kind)) => {
                            if let Some(id) = self.active_instance() {
                                let (_, incompatible) = super::view::loader_row_state(
                                    self.summaries.get(&id),
                                    self.config.dual_instance_mode,
                                    kind,
                                );
                                if let Some(conflict) = incompatible {
                                    self.log(tformat!(
                                        "与已安装的 {conflict} 不兼容；请先按 X 卸载 {conflict}，或在全局设置开启双实例分离模式",
                                        conflict = conflict
                                    ));
                                    return;
                                }
                            }
                            self.choose_loader(kind, false);
                        }
                        Some(super::state::WbLoaderRow::FabricApi) if self.task.is_none() => {
                            let is_quilt = self
                                .active_instance()
                                .and_then(|id| self.summaries.get(&id))
                                .is_some_and(|s| {
                                    s.loader == crate::instance_summary_service::LoaderKind::Quilt
                                });
                            let project = if is_quilt { "qvIfYCYJ" } else { "P7dR8mSH" };
                            self.install_online_mod(project.into(), None);
                        }
                        Some(super::state::WbLoaderRow::OptiFabric) if self.task.is_none() => {
                            self.install_online_mod("cf:322385".into(), None);
                        }
                        _ => {}
                    },
                    KeyCode::Char('x') | KeyCode::Delete if self.task.is_none() => {
                        if let Some(id) = self.active_instance() {
                            let res = match selected_row {
                                Some(super::state::WbLoaderRow::Installer(
                                    crate::loader_catalog::InstallerKind::OptiFine,
                                )) => crate::loader_mutation_service::remove_optifine_in_place(
                                    &self.config,
                                    &id,
                                ),
                                Some(super::state::WbLoaderRow::FabricApi) => {
                                    mods::remove_matching_addon(&self.config, &id, "fabric-api")
                                }
                                Some(super::state::WbLoaderRow::OptiFabric) => {
                                    mods::remove_matching_addon(&self.config, &id, "optifabric")
                                }
                                _ => crate::loader_mutation_service::remove_loader_in_place(
                                    &self.config,
                                    &id,
                                ),
                            };
                            self.report(res);
                            self.refresh_local_instances();
                            self.sync_managed_data();
                        }
                    }
                    KeyCode::Char('s') if self.task.is_none() => {
                        self.work(super::state::WorkKind::Other, |b| {
                            let found = crate::lan_share_service::scan_lan_worlds(1200)?;
                            let count = found.len();
                            let _ = b.tx.send(Message::LanWorlds(found));
                            Ok(tformat!(
                                "局域网扫描完成，发现 {count} 个房间",
                                count = count
                            ))
                        });
                    }
                    _ => {}
                }
            }
        }
    }

    fn key_downloads(&mut self, key: event::KeyEvent) {
        if self.focus == PaneFocus::Left {
            let count = self.remote_visible().len();
            if move_cursor(&mut self.remote_sel, count, key.code) {
                return;
            }
            match key.code {
                KeyCode::Enter => self.trigger_download_action(0),
                KeyCode::Right => self.focus = PaneFocus::Right,
                KeyCode::Char('s') => {
                    self.snapshots = !self.snapshots;
                    self.remote_sel = 0;
                }
                KeyCode::Char('/') => {
                    self.editor = Some(Editor::new(
                        EditKind::RemoteSearch,
                        self.remote_query.clone(),
                    ));
                }
                KeyCode::Char('f') => self.trigger_download_action(1),
                KeyCode::Char('n') => self.trigger_download_action(2),
                KeyCode::Char('h') => self.trigger_download_action(3),
                KeyCode::Char('u') => self.trigger_download_action(4),
                KeyCode::Char('o') | KeyCode::F(7) => self.trigger_download_action(5),
                KeyCode::Char('i') => self.trigger_download_action(6),
                KeyCode::Char('b') => self.trigger_download_action(7),
                KeyCode::Char('p') => self.trigger_download_action(8),
                _ => {}
            }
        } else {
            if move_cursor(
                &mut self.download_action_sel,
                DOWNLOAD_ACTIONS.len(),
                key.code,
            ) {
                return;
            }
            match key.code {
                KeyCode::Enter => self.trigger_download_action(self.download_action_sel),
                KeyCode::Left | KeyCode::Esc | KeyCode::Backspace => self.focus = PaneFocus::Left,
                KeyCode::Char('s') => {
                    self.snapshots = !self.snapshots;
                    self.remote_sel = 0;
                }
                _ => {}
            }
        }
    }

    fn key_accounts(&mut self, key: event::KeyEvent) {
        if self.focus == PaneFocus::Left {
            let count = self.accounts.entries.len();
            if move_cursor(&mut self.account_sel, count, key.code) {
                return;
            }
            match key.code {
                KeyCode::Enter => self.trigger_account_action(0),
                KeyCode::Right => self.focus = PaneFocus::Right,
                KeyCode::Char('a') => self.trigger_account_action(1),
                KeyCode::Char('m') => self.trigger_account_action(2),
                KeyCode::F(5) => self.trigger_account_action(3),
                KeyCode::Char('n') => self.trigger_account_action(4),
                KeyCode::Char('y') => self.trigger_account_action(5),
                KeyCode::Char('s') => self.trigger_account_action(6),
                KeyCode::Char('K') => self.trigger_account_action(7),
                KeyCode::Char('i') => self.trigger_account_action(8),
                KeyCode::Char('d') | KeyCode::Delete => self.trigger_account_action(9),
                _ => {}
            }
        } else {
            if move_cursor(
                &mut self.account_action_sel,
                ACCOUNT_ACTIONS.len(),
                key.code,
            ) {
                return;
            }
            match key.code {
                KeyCode::Enter => self.trigger_account_action(self.account_action_sel),
                KeyCode::Left | KeyCode::Esc | KeyCode::Backspace => self.focus = PaneFocus::Left,
                KeyCode::Char('a') => self.trigger_account_action(1),
                KeyCode::Char('m') => self.trigger_account_action(2),
                KeyCode::F(5) => self.trigger_account_action(3),
                KeyCode::Char('n') => self.trigger_account_action(4),
                KeyCode::Char('y') => self.trigger_account_action(5),
                KeyCode::Char('s') => self.trigger_account_action(6),
                KeyCode::Char('K') => self.trigger_account_action(7),
                KeyCode::Char('i') => self.trigger_account_action(8),
                KeyCode::Char('d') | KeyCode::Delete => self.trigger_account_action(9),
                _ => {}
            }
        }
    }

    fn key_settings(&mut self, key: event::KeyEvent) {
        if self.focus == PaneFocus::Left {
            if move_cursor(&mut self.settings_cat, SETTINGS_CATEGORIES.len(), key.code) {
                self.settings_field_sel = 0;
                if self.settings_cat == 5 {
                    self.refresh_trash();
                }
                return;
            }
            if matches!(key.code, KeyCode::Enter | KeyCode::Right) {
                if self.settings_cat == 5 {
                    self.refresh_trash();
                }
                self.focus = PaneFocus::Right;
            }
        } else {
            if matches!(key.code, KeyCode::Left | KeyCode::Esc | KeyCode::Backspace) {
                self.focus = PaneFocus::Left;
                return;
            }
            if self.settings_cat == 5 {
                if move_cursor(&mut self.trash_sel, self.trash.len(), key.code) {
                    return;
                }
                match key.code {
                    KeyCode::Enter if self.task.is_none() => {
                        if let Some(entry) = self.trash.get(self.trash_sel) {
                            let token = entry.token.clone();
                            let res = crate::instances::restore(&self.config, &token);
                            self.report(res.map(|restored| {
                                let mut message = tformat!("已恢复实例：{id}", id = restored.id);
                                if let Some(warning) = restored.cleanup_warning {
                                    message.push('\n');
                                    message.push_str(&warning);
                                }
                                message
                            }));
                            self.refresh_local_instances();
                            self.refresh_trash();
                        }
                    }
                    KeyCode::Delete if self.task.is_none() => {
                        if let Some(entry) = self.trash.get(self.trash_sel) {
                            self.confirm = Some(ConfirmModal::PurgeTrash {
                                token: entry.token.clone(),
                                label: entry.label.clone(),
                            });
                        }
                    }
                    KeyCode::Char('s') if self.task.is_none() => {
                        self.work(super::state::WorkKind::Other, |b| {
                            let found = crate::lan_share_service::scan_lan_worlds(1200)?;
                            let count = found.len();
                            let _ = b.tx.send(Message::LanWorlds(found));
                            Ok(tformat!(
                                "局域网扫描完成，发现 {count} 个房间",
                                count = count
                            ))
                        });
                    }
                    _ => {}
                }
            } else if self.settings_cat == 6 {
                if move_cursor(&mut self.maintenance_sel, 7, key.code) {
                    return;
                }
                if key.code == KeyCode::Enter {
                    self.trigger_maintenance_action(self.maintenance_sel);
                }
            } else {
                let count = self.global_setting_indices().len();
                if move_cursor(&mut self.settings_field_sel, count, key.code) {
                    return;
                }
                if let Some(idx) = self.active_global_setting_index() {
                    match key.code {
                        KeyCode::Enter => self.edit_or_toggle_setting(None, idx, false),
                        KeyCode::Char(' ') => self.edit_or_toggle_setting(None, idx, true),
                        KeyCode::Char('s') if self.task.is_none() => {
                            self.work(super::state::WorkKind::Other, |b| {
                                let found = crate::lan_share_service::scan_lan_worlds(1200)?;
                                let count = found.len();
                                let _ = b.tx.send(Message::LanWorlds(found));
                                Ok(tformat!(
                                    "局域网扫描完成，发现 {count} 个房间",
                                    count = count
                                ))
                            });
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    fn key_logs(&mut self, key: event::KeyEvent) {
        let view_h = self.log_view_height.get().max(1);
        let max_scroll = self.logs.len().saturating_sub(view_h);
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => {
                self.log_scroll = self.log_scroll.saturating_add(1).min(max_scroll);
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.log_scroll = self.log_scroll.saturating_sub(1);
            }
            KeyCode::PageUp => {
                self.log_scroll = self.log_scroll.saturating_add(view_h).min(max_scroll);
            }
            KeyCode::PageDown => {
                self.log_scroll = self.log_scroll.saturating_sub(view_h);
            }
            KeyCode::Home => self.log_scroll = max_scroll,
            KeyCode::End => self.log_scroll = 0,
            KeyCode::Right => self.log_horizontal = self.log_horizontal.saturating_add(8),
            KeyCode::Left => self.log_horizontal = self.log_horizontal.saturating_sub(8),
            KeyCode::Char('/') => {
                self.editor = Some(Editor::new(EditKind::LogFilter, self.log_query.clone()));
            }
            KeyCode::Char('s') => {
                self.editor = Some(Editor::new(EditKind::ExportLogs, "tui-mc-logs.txt"));
            }
            KeyCode::Char('x') => {
                self.logs.clear();
                self.log_scroll = 0;
            }
            KeyCode::Esc | KeyCode::Backspace => {
                if let Some((prev_page, prev_focus)) = self.return_page.take() {
                    self.page = prev_page;
                    self.focus = prev_focus;
                }
            }
            _ => {}
        }
    }

    pub(super) fn has_active_modal(&self) -> bool {
        self.language_picker.is_some()
            || self.download_source_picker.is_some()
            || self.mirror_ping_modal.is_some()
            || self.game_dir_picker.is_some()
            || self.export_wizard.is_some()
            || self.command_palette.is_some()
            || self.jvm_preset_picker.is_some()
            || self.java_picker.is_some()
            || self.confirm.is_some()
            || self.help
            || self.editor.is_some()
            || self.task_result.is_some()
            || (self.device_code.is_some() && self.task.is_some())
            || (self.task_popup && self.task.is_some())
            || self.modpack_browser.is_some()
            || self.loader_picker.is_some()
            || self.file_picker.is_some()
            || self.crash_modal.is_some()
            || self.screenshot_gallery.is_some()
            || self.world_info_modal.is_some()
            || self.options_sync_picker.is_some()
            || self.lan_worlds_modal.is_some()
            || self.ygg_server_picker.is_some()
            || self.ygg_profiles_modal.is_some()
    }

    pub(super) fn mouse(&mut self, event: MouseEvent) {
        let col = event.column;
        let row = event.row;
        let hits = self.hits.borrow().clone();

        if self.has_active_modal() {
            match event.kind {
                MouseEventKind::ScrollUp => {
                    let _ = self.key(event::KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
                }
                MouseEventKind::ScrollDown => {
                    let _ = self.key(event::KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
                }
                MouseEventKind::Down(MouseButton::Left) => {
                    for (rect, target) in hits.iter().rev() {
                        if !contains(*rect, col, row) {
                            continue;
                        }
                        match *target {
                            HitTarget::ModalBtn(action) => {
                                self.handle_modal_button(action);
                                return;
                            }
                            HitTarget::ModalItem { offset, count } => {
                                let clicked = offset + (row - rect.y) as usize;
                                if clicked < count {
                                    self.select_modal_item(clicked);
                                }
                                return;
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
            return;
        }

        match event.kind {
            MouseEventKind::ScrollUp => {
                for (rect, target) in hits.iter().rev() {
                    if contains(*rect, col, row) {
                        if let HitTarget::FocusPane(pane) | HitTarget::ListArea { pane, .. } =
                            target
                        {
                            self.focus = *pane;
                            break;
                        }
                    }
                }
                let _ = self.key(event::KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
            }
            MouseEventKind::ScrollDown => {
                for (rect, target) in hits.iter().rev() {
                    if contains(*rect, col, row) {
                        if let HitTarget::FocusPane(pane) | HitTarget::ListArea { pane, .. } =
                            target
                        {
                            self.focus = *pane;
                            break;
                        }
                    }
                }
                let _ = self.key(event::KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
            }
            MouseEventKind::Down(MouseButton::Left) => {
                for (rect, target) in hits.iter().rev() {
                    if !contains(*rect, col, row) {
                        continue;
                    }
                    match *target {
                        HitTarget::Page(page) => {
                            self.switch_page(page);
                            return;
                        }
                        HitTarget::WorkbenchTab(tab) => {
                            self.wb_tab = tab;
                            self.focus = PaneFocus::Right;
                            return;
                        }
                        HitTarget::InstanceCategory(cat) => {
                            self.instance_cat_view = cat;
                            self.focus = PaneFocus::Left;
                            self.restore_instance_selection();
                            self.sync_selection_to_managed();
                            return;
                        }
                        HitTarget::LaunchNow => {
                            if let Some(id) = self.active_instance() {
                                self.launch_instance(id);
                            }
                            return;
                        }
                        HitTarget::TaskTogglePopup => {
                            if self.task.is_some() {
                                self.task_popup = !self.task_popup;
                            }
                            return;
                        }
                        HitTarget::ListArea {
                            pane,
                            offset,
                            row_height,
                            count,
                        } => {
                            if count == 0 || row_height == 0 {
                                self.focus = pane;
                                return;
                            }
                            let clicked_idx = offset + ((row - rect.y) / row_height) as usize;
                            if clicked_idx < count {
                                if self.page == PrimaryPage::Play && pane == PaneFocus::Left {
                                    if let Some(super::state::InstanceListRow::GroupHeader {
                                        modded,
                                        ..
                                    }) = self.visible_instance_rows().get(clicked_idx).cloned()
                                    {
                                        self.focus = pane;
                                        self.instance_sel = clicked_idx;
                                        let g = if modded { 0 } else { 1 };
                                        self.instance_group_collapsed[g] =
                                            !self.instance_group_collapsed[g];
                                        return;
                                    }
                                }
                                let already_focused = self.focus == pane;
                                self.focus = pane;
                                let already_selected = self.select_in_pane(pane, clicked_idx);
                                if already_focused && already_selected {
                                    let _ = self.key(event::KeyEvent::new(
                                        KeyCode::Enter,
                                        KeyModifiers::NONE,
                                    ));
                                }
                            } else {
                                self.focus = pane;
                            }
                            return;
                        }
                        HitTarget::FocusPane(pane) => {
                            self.focus = pane;
                            return;
                        }
                        HitTarget::ModalItem { .. } | HitTarget::ModalBtn(_) => {}
                    }
                }
            }
            _ => {}
        }
    }

    fn handle_modal_button(&mut self, action: ModalAction) {
        match action {
            ModalAction::ConfirmYes => {
                let _ = self.key(event::KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE));
            }
            ModalAction::ConfirmNo | ModalAction::CloseModal => {
                let _ = self.key(event::KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
            }
            ModalAction::TaskPause => {
                let _ = self.key(event::KeyEvent::new(KeyCode::Char('p'), KeyModifiers::NONE));
            }
            ModalAction::TaskCancel => {
                let _ = self.key(event::KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE));
            }
            ModalAction::TaskBackground => {
                self.task_popup = false;
                self.device_code = None;
            }
            ModalAction::TaskLogs | ModalAction::ResultLogs => {
                let _ = self.key(event::KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE));
            }
            ModalAction::ResultClose => {
                self.task_result = None;
            }
        }
    }

    fn select_modal_item(&mut self, idx: usize) {
        if let Some(sel) = self.language_picker {
            if sel == idx {
                let _ = self.key(event::KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
            } else {
                self.language_picker = Some(idx);
            }
        } else if let Some(sel) = self.download_source_picker {
            if sel == idx {
                let _ = self.key(event::KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
            } else {
                self.download_source_picker = Some(idx);
            }
        } else if let Some((_, sel)) = &mut self.mirror_ping_modal {
            if *sel == idx {
                let _ = self.key(event::KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
            } else {
                *sel = idx;
            }
        } else if let Some(sel) = self.game_dir_picker {
            if sel == idx {
                let _ = self.key(event::KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
            } else {
                self.game_dir_picker = Some(idx);
            }
        } else if let Some(wizard) = &mut self.export_wizard {
            if wizard.selected == idx {
                let _ = self.key(event::KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
            } else {
                wizard.selected = idx;
            }
        } else if let Some((sel, _)) = &mut self.jvm_preset_picker {
            if *sel == idx {
                let _ = self.key(event::KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
            } else {
                *sel = idx;
            }
        } else if let Some(picker) = &mut self.java_picker {
            if picker.selected == idx {
                let _ = self.key(event::KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
            } else {
                picker.selected = idx;
            }
        } else if let Some(browser) = &mut self.modpack_browser {
            if browser.selected == idx {
                let _ = self.key(event::KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
            } else {
                browser.selected = idx;
            }
        } else if let Some(picker) = &mut self.loader_picker {
            if picker.selected == idx {
                let _ = self.key(event::KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
            } else {
                picker.selected = idx;
            }
        } else if let Some((_, sel)) = &mut self.options_sync_picker {
            if *sel == idx {
                let _ = self.key(event::KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
            } else {
                *sel = idx;
            }
        } else if let Some((_, sel)) = &mut self.lan_worlds_modal {
            if *sel == idx {
                let _ = self.key(event::KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
            } else {
                *sel = idx;
            }
        } else if let Some(sel) = self.ygg_server_picker {
            if sel == idx {
                let _ = self.key(event::KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
            } else {
                self.ygg_server_picker = Some(idx);
            }
        } else if let Some((_, _, _, _, sel)) = &mut self.ygg_profiles_modal {
            if *sel == idx {
                let _ = self.key(event::KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
            } else {
                *sel = idx;
            }
        }
    }

    fn select_in_pane(&mut self, pane: PaneFocus, idx: usize) -> bool {
        match (self.page, pane) {
            (PrimaryPage::Play, PaneFocus::Left) => {
                let same = self.instance_sel == idx;
                self.instance_sel = idx;
                self.sync_selection_to_managed();
                same
            }
            (PrimaryPage::Play, PaneFocus::Right) => match self.wb_tab {
                WorkbenchTab::Overview => replace_eq(&mut self.wb_overview_sel, idx),
                WorkbenchTab::Settings => replace_eq(&mut self.wb_setting_sel, idx),
                WorkbenchTab::Mods => replace_eq(&mut self.mod_sel, idx),
                WorkbenchTab::Packs => replace_eq(&mut self.pack_sel, idx),
                WorkbenchTab::Worlds => replace_eq(&mut self.world_sel, idx),
                WorkbenchTab::Servers => replace_eq(&mut self.server_sel, idx),
                WorkbenchTab::Loaders => replace_eq(&mut self.wb_loader_sel, idx),
            },
            (PrimaryPage::Downloads, PaneFocus::Left) => replace_eq(&mut self.remote_sel, idx),
            (PrimaryPage::Downloads, PaneFocus::Right) => {
                replace_eq(&mut self.download_action_sel, idx)
            }
            (PrimaryPage::Accounts, PaneFocus::Left) => replace_eq(&mut self.account_sel, idx),
            (PrimaryPage::Accounts, PaneFocus::Right) => {
                replace_eq(&mut self.account_action_sel, idx)
            }
            (PrimaryPage::Settings, PaneFocus::Left) => {
                let same = self.settings_cat == idx;
                if !same {
                    self.settings_cat = idx;
                    self.settings_field_sel = 0;
                    if idx == 5 {
                        self.refresh_trash();
                    }
                }
                same
            }
            (PrimaryPage::Settings, PaneFocus::Right) => {
                if self.settings_cat == 5 {
                    replace_eq(&mut self.trash_sel, idx)
                } else if self.settings_cat == 6 {
                    replace_eq(&mut self.maintenance_sel, idx)
                } else {
                    replace_eq(&mut self.settings_field_sel, idx)
                }
            }
            (PrimaryPage::Logs, _) => false,
        }
    }
}

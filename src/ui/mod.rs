mod actions;
mod editor;
mod file_picker;
mod input;
mod state;
mod theme;
mod view;

use crate::localization::tr;
use crate::{
    accounts::Accounts,
    backend::{self, Message},
    config::Config,
    content_pack_service::{self, ContentPackEntry, PackKind, RemovedContentPack},
    instance_summary_service::InstanceSummary,
    instances::InstanceMeta,
    metadata::RemoteVersion,
    mods::{self, ModEntry, RemovedMod},
    task::TaskControl,
    worlds::WorldSummary,
};
use anyhow::Result;
use crossterm::{
    event::{self, DisableMouseCapture, EnableMouseCapture, Event},
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use editor::Editor;
use ratatui::{backend::CrosstermBackend, layout::Rect, Terminal};
use state::{
    ConfirmModal, DeviceCodeModal, HitTarget, InstanceCategoryView, InstanceListRow, InstanceSort,
    JavaPicker, LoaderPicker, ModpackBrowser, OnlineSource, PaneFocus, PrimaryPage, WorkKind,
    WorkbenchTab, SETTINGS, SETTING_GROUPS,
};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet, VecDeque},
    io,
    path::PathBuf,
    sync::mpsc::{self, Receiver, Sender},
    time::Duration,
};
use view::draw;

pub(in crate::ui) struct App {
    pub config: Config,
    pub page: PrimaryPage,
    pub focus: PaneFocus,
    pub return_page: Option<(PrimaryPage, PaneFocus)>,

    // Play page (Left: instances, Right: Workbench)
    pub local: Vec<String>,
    pub names: HashMap<String, String>,
    pub instance_metas: HashMap<String, InstanceMeta>,
    pub summaries: HashMap<String, InstanceSummary>,
    pub instance_sel: usize,
    pub instance_query: String,
    pub instance_sort: InstanceSort,
    pub instance_cat_view: InstanceCategoryView,
    pub instance_group_collapsed: [bool; 2],
    pub show_hidden_instances: bool,
    pub managed_instance: Option<String>,
    pub wb_tab: WorkbenchTab,
    pub wb_overview_sel: usize,
    pub wb_setting_sel: usize,
    pub wb_loader_sel: usize,

    // Instance Mods, Content Packs & Worlds (live synced for `managed_instance`)
    pub mod_list: Vec<ModEntry>,
    pub mod_sel: usize,
    pub mod_local_query: String,
    pub mod_status_filter: state::ModStatusFilter,
    pub mod_selected_files: HashSet<String>,
    pub mod_removed: Option<Vec<RemovedMod>>,
    pub mod_search: Option<crate::modrinth::SearchResult>,
    pub mod_versions: Option<(String, Vec<crate::modrinth::ModVersion>)>,
    pub mod_query: String,
    pub mod_updates_only: bool,
    pub online_source: OnlineSource,
    pub pack_kind: PackKind,
    pub pack_list: Vec<ContentPackEntry>,
    pub pack_sel: usize,
    pub pack_removed: Option<Vec<RemovedContentPack>>,
    pub pack_search: Option<crate::modrinth::SearchResult>,
    pub pack_query: String,
    pub world_list: Vec<WorldSummary>,
    pub world_sel: usize,
    pub world_datapacks: Option<(String, Vec<crate::worlds::DatapackEntry>, usize)>,
    pub datapack_search: Option<(String, String, crate::modrinth::SearchResult, usize)>,
    pub server_list: Vec<crate::server_list_service::ServerEntry>,
    pub server_sel: usize,
    pub pending_server_name: Option<String>,
    pub editing_server_idx: Option<usize>,
    pub pending_world_zip: Option<PathBuf>,
    pub pending_pack_path: Option<(PathBuf, crate::pack::PackSummary)>,
    pub pending_online_pack: Option<String>,

    // Downloads page (Left: remote catalog, Right: installer studio)
    pub remote: Vec<RemoteVersion>,
    pub remote_sel: usize,
    pub remote_query: String,
    pub snapshots: bool,
    pub download_action_sel: usize,

    // Accounts page (Left: accounts, Right: account actions)
    pub accounts: Accounts,
    pub account_sel: usize,
    pub account_action_sel: usize,

    // Settings page (Left: categories, Right: fields or trash)
    pub settings_cat: usize,
    pub settings_field_sel: usize,
    pub maintenance_sel: usize,
    pub trash: Vec<crate::instances::TrashEntry>,
    pub trash_sel: usize,

    // Logs & Background Tasks
    pub logs: VecDeque<String>,
    pub log_query: String,
    pub log_scroll: usize,
    pub log_view_height: Cell<usize>,
    pub log_horizontal: u16,
    pub task: Option<WorkKind>,
    pub control: TaskControl,
    pub progress: (String, usize, usize),
    pub transfer: Option<(crate::download_progress::Snapshot, std::time::Instant)>,
    pub paused: bool,
    pub pause_allowed: bool,
    pub task_popup: bool,
    pub task_handoff: bool,
    pub task_result: Option<(String, String)>,
    pub result_scroll: u16,
    pub result_max_scroll: Cell<u16>,

    // Modals & Pickers
    pub editor: Option<Editor>,
    pub editor_instance: Option<String>,
    pub loader_picker: Option<LoaderPicker>,
    pub pending_loader_target: Option<(Option<String>, bool)>,
    pub pending_skin_uuid: Option<String>,
    pub pending_ygg: Option<(String, String)>,
    pub ygg_server_picker: Option<usize>,
    pub ygg_profiles_modal: Option<(
        String,
        String,
        String,
        Vec<crate::yggdrasil_service::YggdrasilProfile>,
        usize,
    )>,
    pub options_sync_picker: Option<(Vec<String>, usize)>,
    pub lan_worlds_modal: Option<(Vec<crate::lan_share_service::LanWorld>, usize)>,
    pub java_picker: Option<JavaPicker>,
    pub pending_java_scope: Option<String>,
    pub device_code: Option<DeviceCodeModal>,
    pub modpack_browser: Option<ModpackBrowser>,
    pub file_picker: Option<file_picker::FilePickerModal>,
    pub running_games: Vec<state::RunningGame>,
    pub crash_modal: Option<state::CrashReportModal>,
    pub screenshot_gallery: Option<state::ScreenshotGalleryModal>,
    pub world_info_modal: Option<(String, crate::world_nbt_service::LevelDatSummary)>,
    pub jvm_preset_picker: Option<(usize, Option<String>)>,
    pub command_palette: Option<(Editor, usize)>,
    pub language_picker: Option<usize>,
    pub download_source_picker: Option<usize>,
    pub mirror_ping_modal: Option<(Vec<crate::mirror_ping_service::MirrorPingResult>, usize)>,
    pub game_dir_picker: Option<usize>,
    pub export_wizard: Option<state::ExportWizardState>,
    pub confirm: Option<ConfirmModal>,
    pub help: bool,
    pub help_scroll: u16,

    // Channels & Mouse Hit Map
    pub tx: Sender<Message>,
    pub rx: Receiver<Message>,
    pub hits: RefCell<Vec<(Rect, HitTarget)>>,
}

impl App {
    fn new(config: Config, tx: Sender<Message>, rx: Receiver<Message>) -> Self {
        crate::localization::set(&config.language);
        let local = backend::installed(&config);
        let instance_sel = config
            .last_version
            .as_ref()
            .and_then(|id| local.iter().position(|v| v == id))
            .unwrap_or(0);
        let names = crate::instances::names(&config);
        let instance_metas = crate::instances::metadata_map(&config);
        let summaries = crate::instance_summary_service::summarize_all(&config, &local);
        let managed_instance = local.get(instance_sel).cloned();
        let accounts = Accounts::load().unwrap_or_default();
        let account_sel = accounts
            .active
            .as_ref()
            .and_then(|active| accounts.entries.iter().position(|a| &a.id == active))
            .unwrap_or(0);

        let mut app = Self {
            config,
            page: PrimaryPage::Play,
            focus: PaneFocus::Left,
            return_page: None,
            local,
            names,
            instance_metas,
            summaries,
            instance_sel,
            instance_query: String::new(),
            instance_sort: InstanceSort::Recent,
            instance_cat_view: InstanceCategoryView::Grouped,
            instance_group_collapsed: [false, false],
            show_hidden_instances: false,
            managed_instance,
            wb_tab: WorkbenchTab::Overview,
            wb_overview_sel: 0,
            wb_setting_sel: 0,
            wb_loader_sel: 0,
            mod_list: Vec::new(),
            mod_sel: 0,
            mod_local_query: String::new(),
            mod_status_filter: state::ModStatusFilter::All,
            mod_selected_files: HashSet::new(),
            mod_removed: None,
            mod_search: None,
            mod_versions: None,
            mod_query: String::new(),
            mod_updates_only: false,
            online_source: OnlineSource::Modrinth,
            pack_kind: PackKind::ResourcePack,
            pack_list: Vec::new(),
            pack_sel: 0,
            pack_removed: None,
            pack_search: None,
            pack_query: String::new(),
            world_list: Vec::new(),
            world_sel: 0,
            world_datapacks: None,
            datapack_search: None,
            server_list: Vec::new(),
            server_sel: 0,
            pending_server_name: None,
            editing_server_idx: None,
            pending_world_zip: None,
            pending_pack_path: None,
            pending_online_pack: None,
            remote: Vec::new(),
            remote_sel: 0,
            remote_query: String::new(),
            snapshots: false,
            download_action_sel: 0,
            accounts,
            account_sel,
            account_action_sel: 0,
            settings_cat: 0,
            settings_field_sel: 0,
            maintenance_sel: 0,
            trash: Vec::new(),
            trash_sel: 0,
            logs: VecDeque::new(),
            log_query: String::new(),
            log_scroll: 0,
            log_view_height: Cell::new(1),
            log_horizontal: 0,
            task: None,
            control: TaskControl::default(),
            progress: (tr("空闲").into(), 0, 0),
            transfer: None,
            paused: false,
            pause_allowed: true,
            task_popup: false,
            task_handoff: false,
            task_result: None,
            result_scroll: 0,
            result_max_scroll: Cell::new(0),
            editor: None,
            editor_instance: None,
            loader_picker: None,
            pending_loader_target: None,
            pending_skin_uuid: None,
            pending_ygg: None,
            ygg_server_picker: None,
            ygg_profiles_modal: None,
            options_sync_picker: None,
            lan_worlds_modal: None,
            java_picker: None,
            pending_java_scope: None,
            device_code: None,
            modpack_browser: None,
            file_picker: None,
            running_games: Vec::new(),
            crash_modal: None,
            screenshot_gallery: None,
            world_info_modal: None,
            jvm_preset_picker: None,
            command_palette: None,
            language_picker: None,
            download_source_picker: None,
            mirror_ping_modal: None,
            game_dir_picker: None,
            export_wizard: None,
            confirm: None,
            help: false,
            help_scroll: 0,
            tx,
            rx,
            hits: RefCell::new(Vec::new()),
        };
        app.restore_instance_selection();
        app.sync_managed_data();
        app
    }

    fn load_cached_catalog(&mut self) {
        use crate::metadata_cache::{FileMetadataStore, MetadataStore};
        let store_dir = crate::paths::metadata_cache_dir();
        if !store_dir.exists() && !crate::paths::data_dir().exists() {
            return;
        }
        if let Ok(Some(bytes)) = FileMetadataStore::new(&store_dir).read(crate::metadata::MANIFEST)
        {
            if let Ok(manifest) = crate::loader::parse_manifest(&bytes) {
                self.remote = manifest.versions;
            }
        }
    }

    pub(super) fn log(&mut self, text: impl Into<String>) {
        for line in text.into().lines() {
            self.logs.push_back(line.to_owned());
            if self.logs.len() > 500 {
                self.logs.pop_front();
            }
            if self.log_scroll > 0 {
                self.log_scroll = self
                    .log_scroll
                    .saturating_add(1)
                    .min(self.logs.len().saturating_sub(self.log_view_height.get()));
            }
        }
    }

    pub(super) fn report(&mut self, result: Result<String>) {
        match result {
            Ok(s) => self.log(s),
            Err(e) => self.log(tformat!("错误 · {e:#}", e = e)),
        }
    }

    pub(super) fn show_logs(&mut self) {
        if self.page != PrimaryPage::Logs {
            self.return_page = Some((self.page, self.focus));
            self.page = PrimaryPage::Logs;
            self.focus = PaneFocus::Left;
        }
        self.log_scroll = 0;
    }

    pub(super) fn switch_page(&mut self, next: PrimaryPage) {
        if self.page == PrimaryPage::Play {
            if let Some(id) = self.selected_instance() {
                self.managed_instance = Some(id);
            }
        }
        self.return_page = None;
        self.page = next;
        self.focus = PaneFocus::Left;
        if next == PrimaryPage::Play {
            self.restore_instance_selection();
            self.sync_managed_data();
        } else if next == PrimaryPage::Settings && self.settings_cat == 5 {
            self.refresh_trash();
        }
    }

    pub(super) fn restore_instance_selection(&mut self) {
        let rows = self.visible_instance_rows();
        if let Some(pos) = rows.iter().position(|row| {
            matches!(row, InstanceListRow::Instance(id) if Some(id.as_str()) == self.managed_instance.as_deref())
        }) {
            self.instance_sel = pos;
        } else if let Some(pos) = rows
            .iter()
            .position(|row| matches!(row, InstanceListRow::Instance(_)))
        {
            self.instance_sel = pos;
            if let InstanceListRow::Instance(id) = &rows[pos] {
                self.managed_instance = Some(id.clone());
            }
        } else {
            self.instance_sel = self.instance_sel.min(rows.len().saturating_sub(1));
        }
    }

    pub(super) fn is_instance_modded(&self, id: &str) -> bool {
        self.summaries.get(id).is_some_and(|s| {
            s.loader != crate::instance_summary_service::LoaderKind::Vanilla
                || s.pack_name.is_some()
        })
    }

    pub(super) fn visible_instance_rows(&self) -> Vec<InstanceListRow> {
        let visible = self.local_visible();
        match self.instance_cat_view {
            InstanceCategoryView::All => visible
                .into_iter()
                .map(|id| InstanceListRow::Instance(id.clone()))
                .collect(),
            InstanceCategoryView::Modded => visible
                .into_iter()
                .filter(|id| self.is_instance_modded(id))
                .map(|id| InstanceListRow::Instance(id.clone()))
                .collect(),
            InstanceCategoryView::Vanilla => visible
                .into_iter()
                .filter(|id| !self.is_instance_modded(id))
                .map(|id| InstanceListRow::Instance(id.clone()))
                .collect(),
            InstanceCategoryView::Grouped => {
                let mut modded = Vec::new();
                let mut vanilla = Vec::new();
                for id in visible {
                    if self.is_instance_modded(id) {
                        modded.push(id.clone());
                    } else {
                        vanilla.push(id.clone());
                    }
                }
                let mut rows = Vec::new();
                if !modded.is_empty() {
                    let collapsed = self.instance_group_collapsed[0];
                    rows.push(InstanceListRow::GroupHeader {
                        modded: true,
                        count: modded.len(),
                        collapsed,
                    });
                    if !collapsed {
                        rows.extend(modded.into_iter().map(InstanceListRow::Instance));
                    }
                }
                if !vanilla.is_empty() {
                    let collapsed = self.instance_group_collapsed[1];
                    rows.push(InstanceListRow::GroupHeader {
                        modded: false,
                        count: vanilla.len(),
                        collapsed,
                    });
                    if !collapsed {
                        rows.extend(vanilla.into_iter().map(InstanceListRow::Instance));
                    }
                }
                rows
            }
        }
    }

    pub(super) fn sync_selection_to_managed(&mut self) {
        let next = self.selected_instance().or_else(|| {
            self.visible_instance_rows()
                .into_iter()
                .find_map(|row| match row {
                    InstanceListRow::Instance(id) => Some(id),
                    InstanceListRow::GroupHeader { .. } => None,
                })
        });
        if self.selected_instance().is_none() && next.is_some() {
            if let Some(pos) = self.visible_instance_rows().iter().position(
                |row| matches!(row, InstanceListRow::Instance(id) if Some(id) == next.as_ref()),
            ) {
                self.instance_sel = pos;
            }
        }
        if next != self.managed_instance {
            self.managed_instance = next;
            self.mod_search = None;
            self.mod_versions = None;
            self.mod_removed = None;
            self.mod_local_query.clear();
            self.mod_selected_files.clear();
            self.mod_updates_only = false;
            self.mod_sel = 0;
            self.pack_search = None;
            self.pack_removed = None;
            self.pack_sel = 0;
            self.world_datapacks = None;
            self.datapack_search = None;
            self.world_sel = 0;
            self.sync_managed_data();
        }
    }

    pub(super) fn sync_managed_data(&mut self) {
        self.mod_list.clear();
        self.pack_list.clear();
        self.world_list.clear();
        self.server_list.clear();
        let Some(id) = self.managed_instance.clone() else {
            return;
        };
        if !self.local.contains(&id) {
            return;
        }
        if let Ok(mods) = mods::list(&self.config, &id) {
            self.mod_list = mods;
        }
        if let Ok(packs) = content_pack_service::list(&self.config, &id, self.pack_kind) {
            self.pack_list = packs;
        }
        if let Ok(worlds) = crate::worlds::list_summaries(&self.config, &id) {
            self.world_list = worlds;
        }
        if let Ok(servers) = crate::server_list_service::list(&self.config, &id) {
            self.server_list = servers;
        }
        self.mod_sel = self.mod_sel.min(self.mod_item_count().saturating_sub(1));
        self.pack_sel = self.pack_sel.min(self.pack_item_count().saturating_sub(1));
        self.world_sel = self.world_sel.min(self.world_list.len().saturating_sub(1));
        self.server_sel = self
            .server_sel
            .min(self.server_list.len().saturating_sub(1));
    }

    pub(super) fn local_visible(&self) -> Vec<&String> {
        let q = self.instance_query.to_lowercase();
        let mut items: Vec<&String> = self
            .local
            .iter()
            .filter(|id| {
                (self.show_hidden_instances
                    || !self.instance_metas.get(*id).is_some_and(|m| m.hidden))
                    && (q.is_empty()
                        || id.to_lowercase().contains(&q)
                        || self
                            .names
                            .get(*id)
                            .is_some_and(|name| name.to_lowercase().contains(&q)))
            })
            .collect();
        items.sort_by(|a, b| {
            let ma = self.instance_metas.get(*a);
            let mb = self.instance_metas.get(*b);
            let pa = ma.is_some_and(|m| m.pinned);
            let pb = mb.is_some_and(|m| m.pinned);
            pb.cmp(&pa).then_with(|| match self.instance_sort {
                InstanceSort::Recent => {
                    let la = ma.map(|m| m.last_played).unwrap_or(0);
                    let lb = mb.map(|m| m.last_played).unwrap_or(0);
                    let is_last_a = self.config.last_version.as_deref() == Some(a.as_str());
                    let is_last_b = self.config.last_version.as_deref() == Some(b.as_str());
                    lb.cmp(&la)
                        .then_with(|| is_last_b.cmp(&is_last_a))
                        .then_with(|| a.to_lowercase().cmp(&b.to_lowercase()))
                }
                InstanceSort::Name => {
                    let na = self.names.get(*a).unwrap_or(*a).to_lowercase();
                    let nb = self.names.get(*b).unwrap_or(*b).to_lowercase();
                    na.cmp(&nb).then_with(|| a.cmp(b))
                }
                InstanceSort::GameVersion => {
                    let va = self
                        .summaries
                        .get(*a)
                        .map(|s| s.mc_version.as_str())
                        .unwrap_or("");
                    let vb = self
                        .summaries
                        .get(*b)
                        .map(|s| s.mc_version.as_str())
                        .unwrap_or("");
                    vb.cmp(va)
                        .then_with(|| a.to_lowercase().cmp(&b.to_lowercase()))
                }
            })
        });
        items
    }

    pub(super) fn visible_local_mods(&self) -> Vec<&ModEntry> {
        let q = self.mod_local_query.to_lowercase();
        self.mod_list
            .iter()
            .filter(|m| match self.mod_status_filter {
                state::ModStatusFilter::All => true,
                state::ModStatusFilter::Enabled => m.enabled,
                state::ModStatusFilter::Disabled => !m.enabled,
            })
            .filter(|m| {
                q.is_empty()
                    || m.filename.to_lowercase().contains(&q)
                    || m.metadata.as_ref().is_some_and(|meta| {
                        meta.name.to_lowercase().contains(&q)
                            || meta.id.to_lowercase().contains(&q)
                            || meta.authors.iter().any(|a| a.to_lowercase().contains(&q))
                            || crate::mod_translations::zh_label_for_mod(&meta.id, &meta.name)
                                .is_some_and(|zh| zh.to_lowercase().contains(&q))
                    })
            })
            .collect()
    }

    pub(super) fn pack_item_count(&self) -> usize {
        if let Some(removed) = &self.pack_removed {
            removed.len()
        } else if let Some(search) = &self.pack_search {
            search.hits.len()
        } else {
            self.pack_list.len()
        }
    }

    pub(super) fn filtered_logs(&self) -> Vec<(usize, &str)> {
        let q = self.log_query.to_lowercase();
        self.logs
            .iter()
            .enumerate()
            .filter(|(_, line)| q.is_empty() || line.to_lowercase().contains(&q))
            .map(|(i, line)| (i + 1, line.as_str()))
            .collect()
    }

    pub(super) fn remote_visible(&self) -> Vec<&RemoteVersion> {
        let q = self.remote_query.to_lowercase();
        self.remote
            .iter()
            .filter(|v| {
                (self.snapshots || v.kind == "release")
                    && (q.is_empty() || v.id.to_lowercase().contains(&q))
            })
            .collect()
    }

    pub(super) fn selected_instance(&self) -> Option<String> {
        match self.visible_instance_rows().get(self.instance_sel) {
            Some(InstanceListRow::Instance(id)) => Some(id.clone()),
            _ => None,
        }
    }

    pub(super) fn active_instance(&self) -> Option<String> {
        self.managed_instance
            .clone()
            .filter(|id| self.local.contains(id))
            .or_else(|| self.selected_instance())
    }

    pub(super) fn selected_remote(&self) -> Option<RemoteVersion> {
        self.remote_visible()
            .get(self.remote_sel)
            .map(|v| (*v).clone())
    }

    pub(super) fn mod_item_count(&self) -> usize {
        if let Some(removed) = &self.mod_removed {
            removed.len()
        } else if let Some((_, versions)) = &self.mod_versions {
            versions.len()
        } else if let Some(search) = &self.mod_search {
            search.hits.len()
        } else {
            self.visible_local_mods().len()
        }
    }

    pub(super) fn global_setting_indices(&self) -> Vec<usize> {
        match self.settings_cat {
            0..=3 => SETTING_GROUPS[self.settings_cat].to_vec(),
            4 => (0..SETTINGS.len()).collect(),
            _ => Vec::new(),
        }
    }

    pub(super) fn active_global_setting_index(&self) -> Option<usize> {
        let indices = self.global_setting_indices();
        indices.get(self.settings_field_sel).copied()
    }

    pub(super) fn active_instance_setting_index(&self) -> usize {
        state::INSTANCE_SETTING_INDICES[self
            .wb_setting_sel
            .min(state::INSTANCE_SETTING_INDICES.len() - 1)]
    }

    pub(super) fn is_instance_overridden(&self, id: &str, index: usize) -> bool {
        let Ok((s, force_isolated)) = crate::instances::override_state(&self.config, id) else {
            return false;
        };
        match index {
            1 => s.java.is_some(),
            2 => s.memory_mb.is_some(),
            4 => s.isolated.is_some() || force_isolated,
            5 => s.jvm_args.is_some(),
            6 => s.game_args.is_some(),
            8 => s.width.is_some(),
            9 => s.height.is_some(),
            13 => s.fullscreen.is_some(),
            14 => s.server.is_some(),
            15 => s.game_language.is_some(),
            17 => s.quick_play_world.is_some(),
            18 => s.patch_natives.is_some(),
            19 => s.auto_memory.is_some(),
            20 => s.min_memory_mb.is_some(),
            22 => s.pre_launch_command.is_some(),
            23 => s.wrapper_command.is_some(),
            24 => s.post_exit_command.is_some(),
            29 => s.prefer_discrete_gpu.is_some(),
            _ => false,
        }
    }

    pub(super) fn setting_value(&self, scope: Option<&str>, index: usize) -> String {
        let c = match scope
            .map(|id| self.config.effective(id))
            .unwrap_or_else(|| Ok(self.config.clone()))
        {
            Ok(config) => config,
            Err(error) => return tformat!("配置读取失败：{error:#}", error = error),
        };
        match index {
            0 => c.username,
            1 => c.java,
            2 => c.memory_mb.to_string(),
            3 => c.game_dir.display().to_string(),
            4 => c.isolated.to_string(),
            5 => c.jvm_args,
            6 => c.game_args,
            7 => c.download_threads.to_string(),
            8 => c.width.to_string(),
            9 => c.height.to_string(),
            10 => c.microsoft_client_id,
            11 => c.download_source,
            12 => c.optional_pack_files.to_string(),
            13 => c.fullscreen.to_string(),
            14 => c.server,
            15 => c.game_language,
            16 => c.language,
            17 => c.quick_play_world,
            18 => c.patch_natives.to_string(),
            19 => c.auto_memory.to_string(),
            20 => c.min_memory_mb.to_string(),
            21 => c.dual_instance_mode.to_string(),
            22 => c.pre_launch_command,
            23 => c.wrapper_command,
            24 => c.post_exit_command,
            25 => c.isolation_mode,
            26 => c.download_speed_limit_kbps.to_string(),
            27 => c.mod_zh_prefix,
            28 => c.proxy_url,
            29 => c.prefer_discrete_gpu.to_string(),
            _ => String::new(),
        }
    }

    pub(super) fn messages(&mut self) {
        while let Ok(message) = self.rx.try_recv() {
            match message {
                Message::LoaderVersions {
                    kind,
                    game,
                    versions,
                } => {
                    let (target_id, is_in_place) =
                        self.pending_loader_target.take().unwrap_or((None, false));
                    self.task_handoff = true;
                    self.loader_picker = Some(LoaderPicker {
                        kind,
                        game,
                        versions,
                        selected: 0,
                        target_id,
                        is_in_place,
                    });
                }
                Message::JavaRuntimes(runtimes) => {
                    self.task_handoff = true;
                    self.java_picker = Some(JavaPicker {
                        runtimes,
                        selected: 0,
                        scope: self.pending_java_scope.take(),
                    });
                }
                Message::GameFinished { id, crash_summary } => {
                    self.running_games.retain(|g| g.id != id);
                    if let Some(summary) = crash_summary {
                        self.crash_modal = Some(state::CrashReportModal {
                            instance: id,
                            summary,
                            scroll: 0,
                        });
                    }
                }
                Message::LanWorlds(worlds) => {
                    self.task_handoff = true;
                    if worlds.is_empty() {
                        self.log(tr("未扫描到局域网联机房间"));
                    } else {
                        self.lan_worlds_modal = Some((worlds, 0));
                    }
                }
                Message::MirrorPingResults(results) => {
                    self.task_handoff = true;
                    self.mirror_ping_modal = Some((results, 0));
                }
                Message::YggProfiles {
                    api_root,
                    access_token,
                    client_token,
                    profiles,
                } => {
                    self.task_handoff = true;
                    self.ygg_profiles_modal =
                        Some((api_root, access_token, client_token, profiles, 0));
                }
                Message::DeviceCode {
                    verification_uri,
                    user_code,
                    expires_in,
                } => {
                    self.task_handoff = true;
                    self.device_code = Some(DeviceCodeModal {
                        verification_uri,
                        user_code,
                        expires_in,
                    });
                }
                Message::ModSearch {
                    instance,
                    query,
                    result,
                    updates,
                } => {
                    if self.active_instance().as_ref() == Some(&instance) {
                        self.task_handoff = true;
                        self.mod_updates_only = updates;
                        self.mod_query = query;
                        self.mod_search = Some(result);
                        self.mod_versions = None;
                        self.mod_removed = None;
                        self.mod_sel = 0;
                    }
                }
                Message::ModVersions {
                    instance,
                    project,
                    versions,
                } => {
                    if self.active_instance().as_ref() == Some(&instance) {
                        self.task_handoff = true;
                        self.mod_versions = Some((project, versions));
                        self.mod_sel = 0;
                    }
                }
                Message::ContentPackSearch {
                    instance,
                    kind,
                    query,
                    result,
                } => {
                    if self.active_instance().as_ref() == Some(&instance) {
                        self.task_handoff = true;
                        self.pack_kind = kind;
                        self.pack_query = query;
                        self.pack_search = Some(result);
                        self.pack_removed = None;
                        self.pack_sel = 0;
                    }
                }
                Message::DatapackSearch {
                    instance,
                    world,
                    query,
                    result,
                } => {
                    if self.active_instance().as_ref() == Some(&instance) {
                        self.task_handoff = true;
                        self.datapack_search = Some((world, query, result, 0));
                    }
                }
                Message::ModpackSearch {
                    query,
                    mc_version,
                    result,
                } => {
                    self.task_handoff = true;
                    self.modpack_browser = Some(ModpackBrowser {
                        query,
                        mc_version,
                        result,
                        selected: 0,
                    });
                }
                Message::Pauseable(available) => {
                    self.pause_allowed = available;
                    if !available && self.paused {
                        self.control.toggle_pause();
                        self.paused = false;
                    }
                }
                Message::Log(s) => self.log(s),
                Message::Progress(s, n, total) => {
                    if self
                        .transfer
                        .as_ref()
                        .is_some_and(|(transfer, _)| transfer.label != s)
                    {
                        self.transfer = None;
                    }
                    self.progress = (s, n, total);
                }
                Message::Transfer(transfer) => {
                    if self.task.is_some() {
                        self.transfer = Some((transfer, std::time::Instant::now()));
                    }
                }
                Message::Versions(versions) => {
                    self.task_handoff = true;
                    self.remote = versions;
                    self.remote_sel = 0;
                }
                Message::Done(result) => {
                    let show_result = (self.task_popup && !self.task_handoff) || result.is_err();
                    if show_result {
                        let title = if self.control.cancelled() && result.is_err() {
                            tr("任务已取消")
                        } else if result.is_ok() {
                            tr("任务已完成")
                        } else {
                            tr("任务失败")
                        };
                        let message = match &result {
                            Ok(msg) | Err(msg) => msg.clone(),
                        };
                        self.task_result = Some((title.into(), message));
                        self.result_scroll = 0;
                    }
                    self.task = None;
                    self.task_popup = false;
                    self.device_code = None;
                    self.transfer = None;
                    self.paused = false;
                    self.confirm = None;
                    self.progress = (tr("空闲").into(), 0, 0);
                    self.refresh_local_instances();
                    match Accounts::load() {
                        Ok(accounts) => {
                            self.accounts = accounts;
                            self.account_sel = self
                                .account_sel
                                .min(self.accounts.entries.len().saturating_sub(1));
                        }
                        Err(e) => self.log(e.to_string()),
                    }
                    match result {
                        Ok(s) => self.log(s),
                        Err(e) => self.log(tformat!("错误 · {e}", e = e)),
                    }
                }
            }
        }
    }
}

struct TerminalGuard;
impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), DisableMouseCapture, LeaveAlternateScreen);
    }
}

pub fn run(config: Config) -> Result<()> {
    crate::download::set_global_proxy(&config.proxy_url);
    crate::localization::set(&config.language);
    enable_raw_mode()?;
    let _guard = TerminalGuard;
    execute!(io::stdout(), EnterAlternateScreen, EnableMouseCapture)?;
    let mut terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
    let (tx, rx) = mpsc::channel();
    let mut app = App::new(config, tx, rx);
    app.load_cached_catalog();
    app.log(tr(
        "欢迎使用 Tui-Launcher。Space 立即启动 · Enter 进入实例工作台 · 1–5 切换页面 · 支持鼠标点击与滚轮",
    ));
    loop {
        app.messages();
        terminal.draw(|f| draw(f, &app))?;
        if event::poll(Duration::from_millis(60))? {
            match event::read()? {
                Event::Key(key) => {
                    if app.key(key) {
                        break;
                    }
                }
                Event::Mouse(mouse) => app.mouse(mouse),
                _ => {}
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{
        KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    };
    use editor::EditKind;
    use theme::input_tail;

    fn test_app() -> App {
        let (tx, rx) = mpsc::channel();
        let mut app = App::new(
            Config {
                language: "zh_cn".into(),
                ..Config::default()
            },
            tx,
            rx,
        );
        app.local = vec!["1.21.1".into(), "fabric-loader-1.20.1".into()];
        app.managed_instance = Some("1.21.1".into());
        app
    }

    #[test]
    fn all_workspaces_and_workbench_tabs_render_cleanly() {
        let mut app = test_app();
        app.names
            .insert("fabric-loader-1.20.1".into(), "生存整合".into());
        app.switch_page(PrimaryPage::Play);
        let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(140, 34)).unwrap();
        for page in PrimaryPage::ALL {
            app.switch_page(page);
            let frame = terminal.draw(|f| draw(f, &app)).unwrap();
            let text: String = frame.buffer.content.iter().map(|c| c.symbol()).collect();
            assert!(text.replace(' ', "").contains(page.label()));
        }

        app.switch_page(PrimaryPage::Play);
        app.focus = PaneFocus::Right;
        for tab in WorkbenchTab::ALL {
            app.wb_tab = tab;
            let frame = terminal.draw(|f| draw(f, &app)).unwrap();
            let text: String = frame.buffer.content.iter().map(|c| c.symbol()).collect();
            assert!(text.replace(' ', "").contains(tab.label()));
        }
    }

    #[test]
    fn dual_pane_navigation_and_filtered_instance_identity() {
        let mut app = test_app();
        assert_eq!(app.page, PrimaryPage::Play);
        assert_eq!(app.focus, PaneFocus::Left);

        app.instance_query = "fabric".into();
        app.sync_selection_to_managed();
        assert_eq!(
            app.active_instance().as_deref(),
            Some("fabric-loader-1.20.1")
        );

        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(app.focus, PaneFocus::Right);
        assert_eq!(app.wb_tab, WorkbenchTab::Overview);

        app.key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
        assert_eq!(app.wb_tab, WorkbenchTab::Settings);
        app.key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
        assert_eq!(app.wb_tab, WorkbenchTab::Mods);
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert_eq!(app.focus, PaneFocus::Left);
        assert_eq!(app.instance_query, "fabric");
        assert_eq!(
            app.selected_instance().as_deref(),
            Some("fabric-loader-1.20.1")
        );
    }

    #[test]
    fn settings_categories_cover_every_global_setting_once() {
        let mut covered = Vec::new();
        for group in SETTING_GROUPS {
            covered.extend_from_slice(group);
        }
        covered.sort_unstable();
        assert_eq!(covered, (0..SETTINGS.len()).collect::<Vec<_>>());

        let mut app = test_app();
        app.switch_page(PrimaryPage::Settings);
        assert_eq!(app.focus, PaneFocus::Left);
        app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        assert_eq!(app.settings_cat, 1);
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(app.focus, PaneFocus::Right);
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert_eq!(app.focus, PaneFocus::Left);
    }

    #[test]
    fn multilingual_picker_and_english_rendering() {
        let mut app = test_app();
        app.config.language = "auto".into();
        app.switch_page(PrimaryPage::Settings);
        app.settings_cat = 3;
        app.focus = PaneFocus::Right;
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(app.language_picker, Some(0));
        app.key(KeyEvent::new(KeyCode::End, KeyModifiers::NONE));
        assert_eq!(app.language_picker, Some(10));

        let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(128, 36)).unwrap();
        for language in crate::localization::UiLanguage::ALL {
            app.config.language = language.game_code().into();
            terminal.draw(|f| draw(f, &app)).unwrap();
        }
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(app.language_picker.is_none());

        app.config.language = "en_us".into();
        app.names.insert("1.21.1".into(), "我的存档服".into());
        app.switch_page(PrimaryPage::Play);
        let rendered = terminal.draw(|f| draw(f, &app)).unwrap();
        let text: String = rendered.buffer.content.iter().map(|c| c.symbol()).collect();
        assert!(text.replace(' ', "").contains("我的存档服"));
        assert!(!text.contains("选择实例按 Space 立即启动"));
    }

    #[test]
    fn responsive_sizes_modals_and_unicode_input_tail() {
        assert_eq!(input_tail("abc中文xyz", 7), "中文xyz");
        assert_eq!(input_tail("中文", 1), "");

        let mut app = test_app();
        for (w, h) in [(20, 8), (48, 16), (72, 20), (100, 28), (150, 42)] {
            let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(w, h)).unwrap();
            for page in PrimaryPage::ALL {
                app.switch_page(page);
                terminal.draw(|f| draw(f, &app)).unwrap();
                app.focus = PaneFocus::Right;
                terminal.draw(|f| draw(f, &app)).unwrap();
            }
            app.editor = Some(Editor::new(
                EditKind::ImportPackPath,
                "长路径/".repeat(40) + "终点.mrpack",
            ));
            let frame = terminal.draw(|f| draw(f, &app)).unwrap();
            if w >= 48 && h >= 16 {
                let text: String = frame.buffer.content.iter().map(|c| c.symbol()).collect();
                assert!(text.replace(' ', "").contains("终点.mrpack"));
            }
            app.editor = None;
            app.help = true;
            terminal.draw(|f| draw(f, &app)).unwrap();
            app.help = false;
        }
    }

    #[test]
    fn task_lifecycle_logs_return_and_game_stop_confirmation() {
        let mut app = test_app();
        app.switch_page(PrimaryPage::Downloads);
        app.task = Some(WorkKind::Download);
        app.pause_allowed = true;
        app.task_popup = true;
        app.progress = ("下载资源".into(), 4, 10);

        app.key(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::NONE));
        assert!(app.paused);
        app.key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE));
        assert_eq!(app.page, PrimaryPage::Logs);
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert_eq!(app.page, PrimaryPage::Downloads);

        app.tx
            .send(Message::Done(Err("校验失败\nEND-MARKER".into())))
            .unwrap();
        app.messages();
        assert!(app.task.is_none());
        assert!(app.task_result.is_some());

        let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
        terminal.draw(|f| draw(f, &app)).unwrap();
        app.key(KeyEvent::new(KeyCode::End, KeyModifiers::NONE));
        terminal.draw(|f| draw(f, &app)).unwrap();
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(app.task_result.is_none());

        app.task = Some(WorkKind::Game);
        app.key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE));
        assert_eq!(app.confirm, Some(ConfirmModal::StopGame));
        app.key(KeyEvent::new_with_kind(
            KeyCode::Char('y'),
            KeyModifiers::NONE,
            KeyEventKind::Repeat,
        ));
        assert!(!app.control.cancelled());
        app.key(KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE));
        assert!(app.control.cancelled());
    }

    #[test]
    fn log_scroll_anchoring_and_mouse_click_routing() {
        let mut app = test_app();
        app.switch_page(PrimaryPage::Logs);
        for i in 0..30 {
            app.log(format!("line {i}"));
        }
        app.log_view_height.set(8);
        app.key(KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE));
        assert_eq!(app.log_scroll, 8);
        let anchor = app.logs[app.logs.len() - app.log_scroll - 1].clone();
        app.log("incoming");
        assert_eq!(app.logs[app.logs.len() - app.log_scroll - 1], anchor);

        app.switch_page(PrimaryPage::Play);
        let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(120, 32)).unwrap();
        terminal.draw(|f| draw(f, &app)).unwrap();
        let dl_rect = app
            .hits
            .borrow()
            .iter()
            .find_map(|(r, t)| (*t == HitTarget::Page(PrimaryPage::Downloads)).then_some(*r))
            .expect("Downloads tab hit region");
        app.mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: dl_rect.x + 1,
            row: dl_rect.y,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(app.page, PrimaryPage::Downloads);
    }

    #[test]
    fn device_code_and_java_picker_modals_render_and_respond() {
        let mut app = test_app();
        app.task = Some(WorkKind::Other);
        app.tx
            .send(Message::DeviceCode {
                verification_uri: "https://microsoft.com/link".into(),
                user_code: "ABCD-1234".into(),
                expires_in: 900,
            })
            .unwrap();
        app.messages();
        assert!(app.device_code.is_some());

        let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
        let frame = terminal.draw(|f| draw(f, &app)).unwrap();
        let text: String = frame.buffer.content.iter().map(|c| c.symbol()).collect();
        assert!(text.contains("ABCD-1234"));
    }

    #[test]
    fn packs_tab_mod_info_modpack_browser_logs_filter_and_modal_buttons() {
        let mut app = test_app();
        // 1. Packs tab & ResourcePack/ShaderPack toggle
        app.switch_page(PrimaryPage::Play);
        app.focus = PaneFocus::Right;
        app.wb_tab = WorkbenchTab::Packs;
        assert_eq!(app.pack_kind, PackKind::ResourcePack);
        app.key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE));
        assert_eq!(app.pack_kind, PackKind::ShaderPack);

        // 2. Mod metadata info popup
        app.wb_tab = WorkbenchTab::Mods;
        app.mod_list.push(ModEntry {
            filename: "sodium.jar".into(),
            enabled: true,
            size: 4096,
            metadata: Some(crate::mod_metadata_service::ModMetadata {
                id: "sodium".into(),
                name: "Sodium".into(),
                version: "0.5.8".into(),
                loader: "Fabric".into(),
                authors: vec!["jellysquid3".into()],
                description: "Fast renderer".into(),
                ..Default::default()
            }),
        });
        app.key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE));
        assert!(app.task_result.is_some());
        let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
        terminal.draw(|f| draw(f, &app)).unwrap();
        let close_rect = app
            .hits
            .borrow()
            .iter()
            .find_map(|(r, t)| {
                (*t == HitTarget::ModalBtn(state::ModalAction::ResultClose)).then_some(*r)
            })
            .expect("ResultClose modal button");
        app.mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: close_rect.x,
            row: close_rect.y,
            modifiers: KeyModifiers::NONE,
        });
        assert!(app.task_result.is_none());

        // 3. ModpackBrowser modal
        app.tx
            .send(Message::ModpackSearch {
                query: "fabulously".into(),
                mc_version: Some("1.21.1".into()),
                result: crate::modrinth::SearchResult {
                    hits: vec![crate::modrinth::ModHit {
                        project_id: "1KVo5zza".into(),
                        title: "Fabulously Optimized".into(),
                        description: "Performance modpack".into(),
                        slug: "fabulously-optimized".into(),
                        downloads: 1000,
                    }],
                    total_hits: 1,
                    offset: 0,
                },
            })
            .unwrap();
        app.messages();
        assert!(app.modpack_browser.is_some());
        let frame = terminal.draw(|f| draw(f, &app)).unwrap();
        let text: String = frame.buffer.content.iter().map(|c| c.symbol()).collect();
        assert!(text.contains("Fabulously Optimized"));
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(app.modpack_browser.is_none());

        // 4. Logs filter
        app.switch_page(PrimaryPage::Logs);
        app.log("alpha line");
        app.log("beta error");
        app.log_query = "beta".into();
        assert_eq!(app.filtered_logs().len(), 1);

        // 5. Command Palette & JVM Preset Picker
        app.key(KeyEvent::new(KeyCode::Char(':'), KeyModifiers::NONE));
        assert!(app.command_palette.is_some());
        let frame = terminal.draw(|f| draw(f, &app)).unwrap();
        let text: String = frame.buffer.content.iter().map(|c| c.symbol()).collect();
        assert!(text.contains("Ctrl+P"));
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(app.command_palette.is_none());

        app.switch_page(PrimaryPage::Play);
        app.focus = PaneFocus::Right;
        app.wb_tab = WorkbenchTab::Servers;
        terminal.draw(|f| draw(f, &app)).unwrap();

        app.jvm_preset_picker = Some((1, None));
        let frame = terminal.draw(|f| draw(f, &app)).unwrap();
        let text: String = frame.buffer.content.iter().map(|c| c.symbol()).collect();
        assert!(text.contains("Aikar"));
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(app.jvm_preset_picker.is_none());

        // 6. Transparent background invariant (Color::Reset on canvas/panels)
        let frame = terminal.draw(|f| draw(f, &app)).unwrap();
        assert_eq!(
            frame.buffer.cell((0, 0)).unwrap().bg,
            ratatui::style::Color::Reset
        );

        // 7. Download Source Picker modal
        app.switch_page(PrimaryPage::Settings);
        app.settings_cat = 2;
        app.focus = PaneFocus::Right;
        app.settings_field_sel = 0; // index 11: 下载源
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(app.download_source_picker.is_some());
        let frame = terminal.draw(|f| draw(f, &app)).unwrap();
        let text: String = frame.buffer.content.iter().map(|c| c.symbol()).collect();
        assert!(text.contains("BMCLAPI"));
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(app.download_source_picker.is_none());

        // 8. GameDirPicker & ExportWizard modals
        app.switch_page(PrimaryPage::Settings);
        app.settings_cat = 3;
        app.focus = PaneFocus::Right;
        app.settings_field_sel = 2; // index 3: 游戏目录
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(app.game_dir_picker.is_some());
        let frame = terminal.draw(|f| draw(f, &app)).unwrap();
        let text: String = frame.buffer.content.iter().map(|c| c.symbol()).collect();
        assert!(text.contains(".minecraft"));
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(app.game_dir_picker.is_none());

        app.switch_page(PrimaryPage::Play);
        app.focus = PaneFocus::Right;
        app.wb_tab = WorkbenchTab::Overview;
        app.trigger_overview_action(8); // Export wizard
        assert!(app.export_wizard.is_some());
        let frame = terminal.draw(|f| draw(f, &app)).unwrap();
        let text: String = frame.buffer.content.iter().map(|c| c.symbol()).collect();
        assert!(text.contains("mrpack"));
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(app.export_wizard.is_none());
    }
}

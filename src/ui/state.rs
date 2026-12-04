use crossterm::event::KeyCode;
use ratatui::layout::Rect;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PrimaryPage {
    Play,
    Downloads,
    Accounts,
    Settings,
    Logs,
}

impl PrimaryPage {
    pub const ALL: [Self; 5] = [
        Self::Play,
        Self::Downloads,
        Self::Accounts,
        Self::Settings,
        Self::Logs,
    ];

    pub fn index(self) -> usize {
        match self {
            Self::Play => 0,
            Self::Downloads => 1,
            Self::Accounts => 2,
            Self::Settings => 3,
            Self::Logs => 4,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Play => "启动与实例",
            Self::Downloads => "下载中心",
            Self::Accounts => "账户管理",
            Self::Settings => "全局设置",
            Self::Logs => "任务日志",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Play => "实例",
            Self::Downloads => "下载",
            Self::Accounts => "账户",
            Self::Settings => "设置",
            Self::Logs => "日志",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PaneFocus {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WorkbenchTab {
    Overview,
    Settings,
    Mods,
    Packs,
    Worlds,
    Servers,
    Loaders,
}

impl WorkbenchTab {
    pub const ALL: [Self; 7] = [
        Self::Overview,
        Self::Settings,
        Self::Mods,
        Self::Packs,
        Self::Worlds,
        Self::Servers,
        Self::Loaders,
    ];

    pub fn index(self) -> usize {
        match self {
            Self::Overview => 0,
            Self::Settings => 1,
            Self::Mods => 2,
            Self::Packs => 3,
            Self::Worlds => 4,
            Self::Servers => 5,
            Self::Loaders => 6,
        }
    }

    pub fn next(self) -> Self {
        Self::ALL[(self.index() + 1) % Self::ALL.len()]
    }

    pub fn prev(self) -> Self {
        Self::ALL[(self.index() + Self::ALL.len() - 1) % Self::ALL.len()]
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Overview => "概览",
            Self::Settings => "独立设置",
            Self::Mods => "Mod",
            Self::Packs => "资源光影",
            Self::Worlds => "存档",
            Self::Servers => "服务器",
            Self::Loaders => "组件",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum InstanceSort {
    Recent,
    Name,
    GameVersion,
}

impl InstanceSort {
    pub fn next(self) -> Self {
        match self {
            Self::Recent => Self::Name,
            Self::Name => Self::GameVersion,
            Self::GameVersion => Self::Recent,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Recent => "最近游玩",
            Self::Name => "名称排序",
            Self::GameVersion => "游戏版本",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum OnlineSource {
    Modrinth,
    CurseForge,
}

impl OnlineSource {
    pub fn toggle(self) -> Self {
        match self {
            Self::Modrinth => Self::CurseForge,
            Self::CurseForge => Self::Modrinth,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Modrinth => "Modrinth",
            Self::CurseForge => "CurseForge",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ConfirmModal {
    StopGame,
    RemoveInstance(String),
    RemoveWorld { instance: String, world: String },
    RemoveAccount { id: String, name: String },
    PurgeTrash { token: String, label: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ModalAction {
    ConfirmYes,
    ConfirmNo,
    TaskPause,
    TaskCancel,
    TaskBackground,
    TaskLogs,
    ResultClose,
    ResultLogs,
    CloseModal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum InstanceCategoryView {
    Grouped,
    Modded,
    Vanilla,
    All,
}

impl InstanceCategoryView {
    pub const ALL: [Self; 4] = [Self::Grouped, Self::Modded, Self::Vanilla, Self::All];

    pub fn next(self) -> Self {
        match self {
            Self::Grouped => Self::Modded,
            Self::Modded => Self::Vanilla,
            Self::Vanilla => Self::All,
            Self::All => Self::Grouped,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum InstanceListRow {
    GroupHeader {
        modded: bool,
        count: usize,
        collapsed: bool,
    },
    Instance(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HitTarget {
    Page(PrimaryPage),
    WorkbenchTab(WorkbenchTab),
    InstanceCategory(InstanceCategoryView),
    FocusPane(PaneFocus),
    LaunchNow,
    ListArea {
        pane: PaneFocus,
        offset: usize,
        row_height: u16,
        count: usize,
    },
    TaskTogglePopup,
    ModalItem {
        offset: usize,
        count: usize,
    },
    ModalBtn(ModalAction),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum WorkKind {
    Download,
    Game,
    Other,
}

pub(super) struct LoaderPicker {
    pub kind: crate::loader_catalog::InstallerKind,
    pub game: String,
    pub versions: Vec<crate::loader_catalog::LoaderVersion>,
    pub selected: usize,
    pub target_id: Option<String>,
    pub is_in_place: bool,
}

pub(super) struct JavaPicker {
    pub runtimes: Vec<crate::java::JavaRuntime>,
    pub selected: usize,
    pub scope: Option<String>,
}

pub(super) struct DeviceCodeModal {
    pub verification_uri: String,
    pub user_code: String,
    pub expires_in: u64,
}

pub(super) struct ModpackBrowser {
    pub query: String,
    pub mc_version: Option<String>,
    pub result: crate::modrinth::SearchResult,
    pub selected: usize,
}

pub(super) struct RunningGame {
    pub id: String,
}

pub(super) struct CrashReportModal {
    pub instance: String,
    pub summary: String,
    pub scroll: u16,
}

pub(super) struct ScreenshotGalleryModal {
    pub instance: String,
    pub entries: Vec<crate::screenshot_service::ScreenshotEntry>,
    pub selected: usize,
    pub preview_lines: Vec<ratatui::text::Line<'static>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ModStatusFilter {
    All,
    Enabled,
    Disabled,
}

impl ModStatusFilter {
    pub fn next(self) -> Self {
        match self {
            Self::All => Self::Enabled,
            Self::Enabled => Self::Disabled,
            Self::Disabled => Self::All,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "全部",
            Self::Enabled => "已启用",
            Self::Disabled => "已禁用",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WbLoaderRow {
    LocalOptiFine,
    MinecraftCore,
    Installer(crate::loader_catalog::InstallerKind),
    FabricApi,
    OptiFabric,
}

pub(super) struct ExportWizardState {
    pub instance_id: String,
    pub output_path: String,
    pub options: crate::pack::ExportOptions,
    pub selected: usize,
}

// ── Static Definitions ─────────────────────────────────────────────────────

pub(super) const OVERVIEW_ACTIONS: [(&str, &str, &str); 15] = [
    (
        "▸",
        "启动游戏",
        "使用当前选中账户立即启动此实例（快捷键 Space）",
    ),
    (
        "✓",
        "检查并修复",
        "校验游戏核心、依赖库与资源完整性并补全缺失文件",
    ),
    (
        "◆",
        "安装建议 Java",
        "自动匹配并下载 Mojang 官方 Java 运行时",
    ),
    (
        "⊕",
        "启动诊断",
        "分析最近一次运行与崩溃输出，定位常见故障原因",
    ),
    ("≡", "游戏日志", "在日志视图中读取该实例最近一次运行输出"),
    (
        "◇",
        "修改名称",
        "设置自定义显示名称，底层版本 ID 与继承保持稳定",
    ),
    (
        "✎",
        "编辑备注",
        "为当前实例添加自定义备注说明（显示在概览卡片）",
    ),
    ("+", "复制实例", "将实例配置、Mod 与存档完整克隆为新实例"),
    (
        "→",
        "导出整合包",
        "打开导出向导，自定义名称版本与打包内容生成 .mrpack",
    ),
    (
        "▸",
        "导出启动脚本",
        "生成可独立运行的 .bat / .ps1 / .sh 启动脚本",
    ),
    (
        "□",
        "打开实例目录",
        "在系统文件管理器中打开当前实例的运行目录（快捷键 G）",
    ),
    (
        "▣",
        "截图画廊与预览",
        "在终端真彩色预览实例截图，支持打开或安全移出",
    ),
    (
        "↓",
        "导出诊断包",
        "打包脱敏后的诊断摘要、实例配置与最近日志为 .zip",
    ),
    (
        "◌",
        "隐藏 / 恢复显示",
        "在实例列表中隐藏冷门实例（列表按 Shift+H 可随时查看）",
    ),
    (
        "×",
        "移入回收站",
        "安全移入启动器回收站，随时可在全局设置中恢复",
    ),
];

pub(super) const DOWNLOAD_ACTIONS: [(&str, &str, &str); 9] = [
    (
        "↓",
        "安装纯净原版",
        "Enter · 下载并校验官方原版核心与资源文件",
    ),
    (
        "◈",
        "安装 Fabric",
        "F · 轻量迅速的现代加载器，先选版本再安装",
    ),
    (
        "◈",
        "安装 NeoForge",
        "N · 新版本主流社区加载器，自动处理安装器流程",
    ),
    (
        "◈",
        "安装 Forge",
        "H · 经典大型模组生态加载器，支持新旧版本",
    ),
    ("◈", "安装 Quilt", "U · 兼容 Fabric 生态的社区分支加载器"),
    ("◈", "安装 OptiFine", "O · 高清修复与光影支持组件"),
    (
        "+",
        "导入整合包",
        "I · 从本地导入 .mrpack、CurseForge 或 MultiMC/Prism .zip",
    ),
    (
        "⊕",
        "在线搜索整合包",
        "B · 搜索 Modrinth 热门整合包并一键创建新实例",
    ),
    (
        "≡",
        "查看版本更新日志",
        "P · 阅读所选 Minecraft 版本的官方更新内容 (Patch Notes)",
    ),
];

pub(super) const ACCOUNT_ACTIONS: [(&str, &str, &str); 10] = [
    (
        "●",
        "切换为当前账户",
        "Enter · 将左侧所选账户设为默认启动身份",
    ),
    (
        "◆",
        "微软正版登录",
        "A · 打开系统浏览器完成正版授权，凭证安全存储",
    ),
    (
        "◈",
        "微软设备码登录",
        "M · 生成一次性设备码，适合无浏览器/远程终端环境",
    ),
    ("↻", "刷新正版令牌", "F5 · 立即刷新所选微软账户的访问令牌"),
    (
        "+",
        "添加离线账户",
        "N · 创建离线角色，支持「用户名:UUID」迁移存档身份",
    ),
    (
        "◈",
        "外置登录 (Yggdrasil)",
        "Y · 连接 LittleSkin 等皮肤站完成外置认证",
    ),
    (
        "◈",
        "绑定离线角色皮肤",
        "S · 选择本地 .png 皮肤并实时生成像素头像",
    ),
    (
        "◈",
        "CurseForge 密钥",
        "Shift+K · 将个人 API 密钥存入系统安全凭据库",
    ),
    (
        "↓",
        "导入外部启动器账户",
        "I · 从 HMCL / Prism / MultiMC 的 accounts.json 迁移角色",
    ),
    ("×", "移除所选账户", "D · 删除账户记录并清除本机关联令牌"),
];

pub(super) const SETTINGS_CATEGORIES: [(&str, &str); 7] = [
    (
        "游戏与启动",
        "内存配额、版本隔离、窗口分辨率、快速进入与游戏语言",
    ),
    (
        "Java 与兼容",
        "Java 运行时路径、本机环境探测、附加参数与原生库修补",
    ),
    (
        "下载与整合包",
        "镜像下载源切换、并发线程数与整合包可选文件策略",
    ),
    (
        "通用与语言",
        "界面多语言切换、默认离线名称、游戏根目录与应用 ID",
    ),
    ("全部设置", "在同一列表中浏览与修改所有 28 项启动器全局参数"),
    ("实例回收站", "查看已移除的游戏实例并原位恢复或彻底删除"),
    (
        "缓存与诊断",
        "清理公开元数据缓存、运行环境体检与打开游戏根目录",
    ),
];

pub(super) const SETTING_GROUPS: [&[usize]; 4] = [
    &[19, 2, 20, 4, 25, 21, 8, 9, 13, 14, 17, 15],
    &[1, 18, 29, 5, 6, 22, 23, 24],
    &[11, 28, 7, 26, 12, 27],
    &[16, 0, 3, 10],
];

pub(super) const INSTANCE_SETTING_INDICES: [usize; 18] = [
    1, 19, 2, 20, 4, 8, 9, 13, 14, 17, 15, 5, 6, 18, 29, 22, 23, 24,
];

pub(super) const SETTINGS: [&str; 30] = [
    "离线用户名",
    "Java 路径（auto 自动匹配）",
    "最大内存 / MB",
    "游戏目录",
    "版本隔离（true / false）",
    "JVM 附加参数",
    "游戏附加参数",
    "并发下载数",
    "窗口宽度",
    "窗口高度",
    "微软应用 ID（高级覆盖）",
    "下载源（official / bmclapi / HTTPS）",
    "整合包可选文件（true / false）",
    "全屏启动（true / false）",
    "直连服务器（留空进入菜单）",
    "游戏语言（launcher 跟随 / zh_cn / en_us / keep 保持）",
    "界面语言 / UI language（zh_cn / en_us）",
    "快速进入存档（目录名，留空关闭）",
    "本地库兼容修补（true / false）",
    "自动分配内存（false 使用最大内存设置）",
    "最小内存 / MB（0 由 Java 决定）",
    "双实例分离模式（false 默认单实例 / true 原版与 Mod 分离）",
    "启动前执行命令（如前置脚本，留空禁用）",
    "包装启动命令（如 gamemoderun / mangohud，留空禁用）",
    "退出后执行命令（如后置备份脚本，留空禁用）",
    "隔离策略（follow 跟随开关 / smart 仅Mod与快照 / all 全部 / off 关闭）",
    "下载限速 / KB/s（0 不限速）",
    "下载 Mod 译名前缀（auto 中文界面开启 / true / false）",
    "HTTP/HTTPS 代理（如 http://127.0.0.1:7890，留空直连）",
    "优先使用独立显卡（true / false）",
];

pub(super) fn move_cursor(cursor: &mut usize, count: usize, code: KeyCode) -> bool {
    if count == 0 {
        *cursor = 0;
        return matches!(
            code,
            KeyCode::Up
                | KeyCode::Down
                | KeyCode::Char('j')
                | KeyCode::Char('k')
                | KeyCode::Home
                | KeyCode::End
                | KeyCode::PageUp
                | KeyCode::PageDown
        );
    }
    let last = count - 1;
    match code {
        KeyCode::Down | KeyCode::Char('j') => *cursor = (*cursor + 1) % count,
        KeyCode::Up | KeyCode::Char('k') => *cursor = (*cursor + count - 1) % count,
        KeyCode::Home => *cursor = 0,
        KeyCode::End => *cursor = last,
        KeyCode::PageUp => *cursor = cursor.saturating_sub(10),
        KeyCode::PageDown => *cursor = (*cursor + 10).min(last),
        _ => return false,
    }
    true
}

pub(super) fn parse_bool(value: &str) -> anyhow::Result<bool> {
    match value.trim() {
        "true" | "是" | "1" => Ok(true),
        "false" | "否" | "0" => Ok(false),
        _ => anyhow::bail!("请输入 true 或 false"),
    }
}

pub(super) fn replace_eq(slot: &mut usize, next: usize) -> bool {
    let same = *slot == next;
    *slot = next;
    same
}

pub(super) fn contains(rect: Rect, col: u16, row: u16) -> bool {
    col >= rect.x
        && col < rect.x.saturating_add(rect.width)
        && row >= rect.y
        && row < rect.y.saturating_add(rect.height)
}

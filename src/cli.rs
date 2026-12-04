use crate::{
    accounts::{AccountKind, Accounts},
    backend::{self, Backend, Message},
    config::Config,
    java,
    loader::Loader,
    mods,
    task::TaskControl,
    ui, version,
};
use anyhow::{bail, Context, Result};
use std::{path::Path, sync::mpsc, thread};

const HELP: &str = "Rust TUI Launcher — Minecraft Java 终端启动器

不带命令进入交互界面。
  list [--json]                列出本地版本
  remote [搜索词]              官方版本目录（--snapshots 包含快照）
  install <版本>               安装原版
  repair <实例>                校验修复原版或继承实例
  fabric <版本> [加载器版本]   安装 Fabric（默认稳定版）
  quilt <版本> [加载器版本]    安装 Quilt
  forge <版本> [加载器版本]    使用官方安装器安装 Forge
  neoforge <版本> [加载器版本] 使用官方安装器安装 NeoForge
  optifine <版本> [HD_U_发布号] 安装在线 OptiFine
  optifine-local <父实例> <安装包JAR> [新实例ID]  从本地安装包安装或混装 OptiFine
  loader-versions <类型> <游戏版本>  列出 Fabric / Quilt / Forge / NeoForge 版本
  launch <实例>                启动，Ctrl+C 终止游戏
  show <实例>                  查看解析后的版本信息
  diagnose <实例> [--export <ZIP路径>]  分析最近日志与崩溃报告，可导出脱敏诊断包
  world <实例> list            列出实例存档
  world <实例> backup <目录名> <ZIP路径>  备份世界，不覆盖已有 ZIP
  world <实例> import <ZIP路径> <新目录名>  导入世界，不覆盖现有世界
  servers <实例> list|add|remove|ping  管理实例 servers.dat 并支持在线 SLP 测速
  java                         查找本机 Java
  java-install <主版本或实例>  安装 Mojang Java（如 8、17、21、25）
  import <mrpack或ZIP> [实例ID] 导入 Modrinth / CurseForge 整合包
  pack-info <mrpack或ZIP>       查看整合包格式与版本
  pack-search <关键词> [--mc <版本>]  在线搜索 Modrinth 整合包
  pack-install <项目> [新实例ID] [--version <版本ID>]  一键下载并导入 Modrinth 整合包
  export <实例> <mrpack路径>   导出 Mod / 配置，不包含存档与账户
  instance name <ID> <名称>   设置实例显示名称
  instance pin <ID>           置顶 / 取消置顶实例
  instance dir <ID> [--open]  查看或打开实例目录
  instance clone <ID> <新ID>  复制实例数据（含存档）
  instance remove <ID>         移至回收站，保留全部实例数据
  instance trash               列出回收站
  instance restore <回收站ID>  恢复实例
  instance purge <回收站ID>    彻底删除回收站中的实例
  instance recover-loader <ID> --installer-stopped  确认安装器已停止后恢复中断的实例配置
  cache clear                  清理元数据缓存
  doctor / --doctor [--json]   诊断配置、Java 和本地版本
  mods <实例> list             列出 Mod
  mods <实例> info <文件名>    查看 Mod 内部元数据详情
  mods <实例> add <JAR路径>    导入 Mod（不覆盖）
  mods <实例> toggle <文件名>  启用 / 禁用 Mod
  mods <实例> remove <文件名>  移出 Mod 并保留备份，修复不再恢复该文件
  mods <实例> removed          列出可恢复的 Mod 备份
  mods <实例> restore <编号>   恢复 Mod 与对应管理记录，不覆盖新文件
  mods <实例> search <关键词>  在线搜索兼容 Mod
  mods <实例> versions <项目>  列出兼容版本 ID
  mods <实例> download <项目> [版本ID]  安装项目与必需依赖
  mods <实例> updates          检查在线管理项目的更新
  mods <实例> update-all       批量更新全部可更新的在线管理 Mod
  mods <实例> check            检查 Mod 冲突、加载器匹配与 Fabric 依赖
  resourcepacks <实例> list|add|toggle|remove|removed|restore|search|download  管理资源包
  shaderpacks <实例> list|add|toggle|remove|removed|restore|search|download    管理光影包
  account list                 列出账户
  account offline <用户名> [UUID]  添加离线账户，可沿用原存档身份
  account select <账户ID>      切换账户
  account remove <账户ID>      移除账户及安全凭证
  account login                打开浏览器登录微软账户
  account login-device         备用微软设备码登录
  account yggdrasil <服务器> <账号> [--profile <角色>]  添加外置登录（Authlib-Injector）
  account skin <PNG路径>       为当前离线账户绑定本地皮肤 PNG
  account client-id <GUID>      配置自己的 OAuth 应用 ID
  curseforge key --stdin        从标准输入保存自己的 API 密钥
  curseforge clear-key          移除已保存 API 密钥

全局选项（本次有效，不覆盖配置）：
  --game-dir <路径>  --java <auto或路径>  --username <用户名>
  --memory <MB>  --threads <1-16>  --shared  --isolated
  --auto-memory  自动分配内存；--memory 切回手动模式，按最后指定者生效
  --min-memory <MB>  初始堆内存，0 清除指定值；不改变自动最大内存模式
  --source <official|bmclapi|HTTPS根地址>  --no-optional
  --fullscreen / --windowed  --server <主机[:端口]>  --no-server
  --width <像素>  --height <像素>  本次启动窗口尺寸
  --jvm-args <参数文本>  --game-args <参数文本>（替换本次附加参数，空字符串清空）
  --world <存档目录名> / --no-world  快速进入已有本地存档（游戏需支持 Quick Play）
  --native-patches / --no-native-patches（启动时 ARM 原生库兼容替换）
  --language <launcher / zh_cn / zh_tw / en_us / keep>  启动前同步游戏语言
  --ui-language <代码>  auto（跟随系统）/ zh_cn / en_us / zh_tw / ja_jp / de_de / es_es / ru_ru / uk_ua / ar_sa / lzh
";
struct Options {
    config: Config,
    args: Vec<String>,
    snapshots: bool,
}
fn parse(mut config: Config, raw: Vec<String>) -> Result<Options> {
    let mut args = vec![];
    let mut snapshots = false;
    let mut fullscreen_override = None;
    let mut width_override = None;
    let mut height_override = None;
    let mut server_override = None;
    let mut world_override = None;
    let mut native_patches_override = None;
    let mut language_override = None;
    let mut java_override = None;
    let mut memory_override = None;
    let mut minimum_override = None;
    let mut auto_memory_override = None;
    let mut isolated_override = None;
    let mut jvm_override = None;
    let mut game_override = None;
    let mut iter = raw.into_iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--game-dir" => config.game_dir = iter.next().context("--game-dir 缺少路径")?.into(),
            "--java" => {
                config.java = iter.next().context("--java 缺少值")?;
                java_override = Some(config.java.clone());
            }
            "--username" => config.username = iter.next().context("--username 缺少用户名")?,
            "--jvm-args" => {
                config.jvm_args = iter.next().context("--jvm-args 缺少参数文本")?;
                jvm_override = Some(config.jvm_args.clone());
            }
            "--game-args" => {
                config.game_args = iter.next().context("--game-args 缺少参数文本")?;
                game_override = Some(config.game_args.clone());
            }
            "--memory" => {
                config.auto_memory = false;
                auto_memory_override = Some(false);
                config.memory_mb = iter
                    .next()
                    .context("--memory 缺少值")?
                    .parse()
                    .context("内存应为整数")?;
                memory_override = Some(config.memory_mb);
            }
            "--threads" => {
                config.download_threads = iter
                    .next()
                    .context("--threads 缺少值")?
                    .parse()
                    .context("线程数应为整数")?
            }
            "--auto-memory" => {
                config.auto_memory = true;
                auto_memory_override = Some(true);
            }
            "--min-memory" => {
                config.min_memory_mb = iter
                    .next()
                    .context("--min-memory 缺少值")?
                    .parse()
                    .context("最小内存必须为整数 MB")?;
                minimum_override = Some(config.min_memory_mb);
            }
            "--source" => config.download_source = iter.next().context("--source 缺少值")?,
            "--proxy" => config.proxy_url = iter.next().context("--proxy 缺少代理地址")?,
            "--no-proxy" => config.proxy_url.clear(),
            "--portable" => {}
            "--dgpu" => config.prefer_discrete_gpu = true,
            "--no-dgpu" => config.prefer_discrete_gpu = false,
            "--ui-language" => {
                config.language = iter.next().context("--ui-language 缺少语言代码")?
            }
            "--no-optional" => config.optional_pack_files = false,
            "--shared" | "--isolated" => {
                config.isolated = arg == "--isolated";
                isolated_override = Some(config.isolated);
            }
            "--dual-instances" | "--single-instance" => {
                config.dual_instance_mode = arg == "--dual-instances";
            }
            "--snapshots" => snapshots = true,
            "--fullscreen" => {
                config.fullscreen = true;
                fullscreen_override = Some(true);
            }
            "--width" => {
                config.width = iter
                    .next()
                    .context("--width 缺少值")?
                    .parse()
                    .context("宽度必须为整数")?;
                width_override = Some(config.width);
            }
            "--height" => {
                config.height = iter
                    .next()
                    .context("--height 缺少值")?
                    .parse()
                    .context("高度必须为整数")?;
                height_override = Some(config.height);
            }
            "--windowed" => {
                config.fullscreen = false;
                fullscreen_override = Some(false);
            }
            "--server" => {
                config.server = iter.next().context("--server 缺少地址")?;
                server_override = Some(config.server.clone());
                config.quick_play_world.clear();
                world_override = Some(String::new());
            }
            "--world" => {
                config.quick_play_world = iter.next().context("--world 缺少存档目录名")?;
                if config.quick_play_world.is_empty() {
                    bail!("--world 存档目录名不能为空");
                }
                world_override = Some(config.quick_play_world.clone());
                config.server.clear();
                server_override = Some(String::new());
            }
            "--no-world" => {
                config.quick_play_world.clear();
                world_override = Some(String::new());
            }
            "--no-server" => {
                config.server.clear();
                server_override = Some(String::new());
            }
            "--native-patches" | "--no-native-patches" => {
                config.patch_natives = arg == "--native-patches";
                native_patches_override = Some(config.patch_natives);
            }
            "--language" => {
                config.game_language = iter.next().context("--language 缺少语言代码")?;
                language_override = Some(config.game_language.clone());
            }
            _ => args.push(arg),
        }
    }
    if args.first().is_some_and(|command| command == "launch") {
        if let Some(id) = args.get(1) {
            let instance = config.instances.entry(id.clone()).or_default();
            if let Some(minimum) = minimum_override {
                instance.min_memory_mb = Some(minimum);
            }
            if let Some(auto) = auto_memory_override {
                instance.auto_memory = Some(auto);
            }
            if let Some(args) = jvm_override {
                instance.jvm_args = Some(args);
            }
            if let Some(args) = game_override {
                instance.game_args = Some(args);
            }
            if let Some(java) = java_override {
                instance.java = Some(java);
            }
            if let Some(memory) = memory_override {
                instance.memory_mb = Some(memory);
            }
            if let Some(isolated) = isolated_override {
                instance.isolated = Some(isolated);
            }
            if let Some(width) = width_override {
                instance.width = Some(width);
            }
            if let Some(height) = height_override {
                instance.height = Some(height);
            }
            if let Some(fullscreen) = fullscreen_override {
                instance.fullscreen = Some(fullscreen);
            }
            if let Some(server) = server_override {
                instance.server = Some(server);
            }
            if let Some(world) = world_override {
                instance.quick_play_world = Some(world);
            }
            if let Some(enabled) = native_patches_override {
                instance.patch_natives = Some(enabled);
            }
            if let Some(language) = language_override {
                instance.game_language = Some(language);
            }
        }
    }
    config.validate()?;
    Ok(Options {
        config,
        args,
        snapshots,
    })
}
pub fn run(config: Config, raw: Vec<String>) -> Result<()> {
    let Options {
        config,
        args,
        snapshots,
    } = parse(config, raw)?;
    crate::download::set_global_proxy(&config.proxy_url);
    if args.is_empty() {
        return ui::run(config);
    }
    if matches!(args[0].as_str(), "help" | "--help" | "-h") {
        println!("{HELP}");
        return Ok(());
    }
    if args[0] == "mcp" {
        exact(&args, 1)?;
        return crate::mcp_service::serve_stdio(&config);
    }
    match args[0].as_str() {
        "world" if args.get(2).is_some_and(|action| action == "list") => {
            exact(&args, 3)?;
            for name in crate::worlds::list(&config, &args[1])? {
                println!("{name}");
            }
            return Ok(());
        }
        "curseforge" => {
            match args.get(1).map(String::as_str) {
                Some("key") if args.get(2).is_some_and(|flag| flag == "--stdin") => {
                    exact(&args, 3)?;
                    use std::io::Read;
                    let mut key = zeroize::Zeroizing::new(String::new());
                    std::io::stdin().take(8192).read_to_string(&mut key)?;
                    crate::curseforge::save_key(&key)?;
                    println!("CurseForge 密钥已保存到系统安全存储");
                }
                Some("clear-key") => {
                    exact(&args, 2)?;
                    crate::curseforge::clear_key()?;
                }
                _ => bail!("用法：curseforge key --stdin | curseforge clear-key"),
            };
            return Ok(());
        }
        "pack-info" => {
            exact(&args, 2)?;
            let pack = crate::pack::inspect(Path::new(&args[1]))?;
            println!(
                "{} · {} · Minecraft {} · {} 个文件",
                pack.name, pack.format, pack.minecraft, pack.files
            );
            return Ok(());
        }
        "list" => {
            if args.len() == 2 && args[1] == "--json" {
                let installed = backend::installed(&config);
                let summaries = crate::instance_summary_service::summarize_all(&config, &installed);
                let metas = crate::instances::metadata_map(&config);
                let payload: Vec<_> = installed
                    .into_iter()
                    .map(|id| {
                        let sum = summaries.get(&id);
                        let meta = metas.get(&id);
                        serde_json::json!({
                            "id": id,
                            "display_name": meta.map(|m| m.display_name.as_str()).unwrap_or(""),
                            "mc_version": sum.map(|s| s.mc_version.as_str()).unwrap_or(""),
                            "loader": sum.map(|s| format!("{:?}", s.loader)).unwrap_or_else(|| "Vanilla".into()),
                            "loader_version": sum.and_then(|s| s.loader_version.as_deref()),
                            "pinned": meta.is_some_and(|m| m.pinned),
                            "last_played": meta.map(|m| m.last_played).unwrap_or(0),
                            "play_count": meta.map(|m| m.play_count).unwrap_or(0),
                            "total_play_secs": meta.map(|m| m.total_play_secs).unwrap_or(0),
                        })
                    })
                    .collect();
                println!("{}", serde_json::to_string_pretty(&payload)?);
                return Ok(());
            }
            exact(&args, 1)?;
            for id in backend::installed(&config) {
                println!("{id}");
            }
            return Ok(());
        }
        "diagnose" => {
            if args.len() == 4 && args[2] == "--export" {
                let out =
                    crate::diagnostics::export_bundle(&config, &args[1], Path::new(&args[3]))?;
                println!("诊断包已导出：{}", out.display());
                return Ok(());
            }
            exact(&args, 2)?;
            println!(
                "{}",
                crate::diagnostics::analyze(&config, &args[1], None)?.summary()
            );
            return Ok(());
        }
        "servers" => {
            let id = args.get(1).context("未指定实例")?;
            let action = args.get(2).map(String::as_str).unwrap_or("list");
            match action {
                "list" => {
                    exact(&args, 3)?;
                    for (i, s) in crate::server_list_service::list(&config, id)?
                        .into_iter()
                        .enumerate()
                    {
                        println!("[{i}] {} · {}", s.name, s.ip);
                    }
                }
                "add" => {
                    exact(&args, 5)?;
                    crate::server_list_service::add(&config, id, &args[3], &args[4])?;
                    println!("已添加服务器：{} ({})", args[3], args[4]);
                }
                "remove" => {
                    exact(&args, 4)?;
                    let idx: usize = args[3].parse().context("服务器编号必须为非负整数")?;
                    let removed = crate::server_list_service::remove(&config, id, idx)?;
                    println!("已移除服务器：{} ({})", removed.name, removed.ip);
                }
                "ping" => {
                    let target = if args.len() == 4 {
                        if let Ok(idx) = args[3].parse::<usize>() {
                            crate::server_list_service::list(&config, id)?
                                .get(idx)
                                .map(|s| s.ip.clone())
                                .context("服务器编号超出范围")?
                        } else {
                            args[3].clone()
                        }
                    } else {
                        exact(&args, 3)?;
                        crate::server_list_service::list(&config, id)?
                            .first()
                            .map(|s| s.ip.clone())
                            .context("servers.dat 为空")?
                    };
                    let status = crate::server_list_service::ping_server(&target)?;
                    println!(
                        "{} · {} ms · {}/{} · {} · {}",
                        status.address,
                        status.latency_ms,
                        status.online_players,
                        status.max_players,
                        status.version_name,
                        status.motd
                    );
                }
                _ => bail!("用法：servers <实例> list | add <名称> <地址> | remove <编号> | ping [地址或编号]"),
            }
            return Ok(());
        }
        "loader-versions" => {
            exact(&args, 3)?;
            let (tx, _rx) = mpsc::channel();
            let backend = Backend::new(tx)?;
            let kind = crate::loader_catalog::InstallerKind::parse(&args[1])?;
            for entry in backend.loader_versions(kind, &args[2])? {
                println!(
                    "{}{}",
                    entry.version,
                    if entry.stable { "" } else { " [预览]" }
                );
            }
            return Ok(());
        }
        "instance" => {
            let action = args
                .get(1)
                .context("用法：instance name / clone / remove / trash / restore")?;
            match action.as_str() {
                "name" => {
                    exact(&args, 4)?;
                    crate::instances::set_name(&config, &args[2], &args[3])?;
                }
                "pin" => {
                    exact(&args, 3)?;
                    let pinned = crate::instances::toggle_pin(&config, &args[2])?;
                    println!(
                        "{} {}",
                        args[2],
                        if pinned {
                            "已置顶"
                        } else {
                            "已取消置顶"
                        }
                    );
                }
                "dir" => {
                    if args.len() == 4 && args[3] == "--open" {
                        let dir = crate::instances::open_instance_dir(&config, &args[2])?;
                        println!("{}", dir.display());
                    } else {
                        exact(&args, 3)?;
                        let dir = config.effective(&args[2])?.instance_dir(&args[2])?;
                        println!("{}", dir.display());
                    }
                }
                "remove" => {
                    exact(&args, 3)?;
                    let entry = crate::instances::trash(&config, &args[2])?;
                    println!("实例已保留在回收站，恢复 ID：{}", entry.token);
                }
                "restore" => {
                    exact(&args, 3)?;
                    let restored = crate::instances::restore(&config, &args[2])?;
                    println!("已恢复：{}", restored.id);
                    if let Some(warning) = restored.cleanup_warning {
                        eprintln!("{warning}");
                    }
                }
                "trash" => {
                    exact(&args, 2)?;
                    for entry in crate::instances::trash_list(&config)? {
                        println!("{} · {} · {}", entry.token, entry.id, entry.label);
                    }
                }
                "purge" => {
                    exact(&args, 3)?;
                    let id = crate::instances::purge_trash(&config, &args[2])?;
                    println!("已彻底删除回收站实例：{id}");
                }
                "recover-loader" => {
                    exact(&args, 4)?;
                    if args[3] != "--installer-stopped" {
                        bail!("必须确认安装器已停止，再使用 instance recover-loader <ID> --installer-stopped");
                    }
                    println!(
                        "{}",
                        crate::loader_profile_service::LoaderProfileTransaction::recover_stopped(
                            &config.root()?,
                            &args[2]
                        )?
                        .unwrap_or_else(|| "没有待恢复的加载器配置".into())
                    );
                }
                "options-sync" => {
                    exact(&args, 4)?;
                    let count =
                        crate::options_preset_service::sync_options(&config, &args[2], &args[3])?;
                    println!(
                        "已从 {} 同步 {count} 项按键与画质设置到 {}",
                        args[2], args[3]
                    );
                }
                "clone" => {}
                "loader" => {
                    if args.get(2).map(String::as_str) == Some("remove") {
                        exact(&args, 4)?;
                        crate::loader_mutation_service::remove_loader_in_place(&config, &args[3])?;
                        println!("已卸载实例 {} 的附加加载器，恢复为基础版本", args[3]);
                    } else {
                        bail!("用法：instance loader remove <实例ID>");
                    }
                }
                _ => bail!("未知实例管理命令"),
            }
            if action != "clone" {
                return Ok(());
            }
        }
        "cache" => {
            exact(&args, 2)?;
            match args[1].as_str() {
                "clear" => {
                    let count = crate::paths::clear_metadata_cache()?;
                    println!("已清理 {count} 个元数据缓存文件");
                }
                "stats" => {
                    let dir = crate::paths::metadata_cache_dir().join("metadata");
                    let mut count = 0usize;
                    let mut bytes = 0u64;
                    if let Ok(rd) = std::fs::read_dir(dir) {
                        for entry in rd.flatten() {
                            if let Ok(meta) = entry.metadata() {
                                if meta.is_file() {
                                    count += 1;
                                    bytes += meta.len();
                                }
                            }
                        }
                    }
                    println!("元数据缓存：{count} 个文件，共 {bytes} 字节");
                }
                _ => bail!("用法：cache clear | stats"),
            }
            return Ok(());
        }
        "ping-sources" => {
            let as_json = args.len() == 2 && args[1] == "--json";
            if !as_json {
                exact(&args, 1)?;
            }
            let control = TaskControl::default();
            let results = crate::mirror_ping_service::ping_all(&control)?;
            let recommended = crate::mirror_ping_service::recommended_source(&results);
            if as_json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "recommended": recommended,
                        "results": results,
                    }))?
                );
            } else {
                for r in &results {
                    match (r.latency_ms, &r.error) {
                        (Some(ms), _) => println!("✓ {:<20} {:>4} ms  ({})", r.name, ms, r.url),
                        (None, Some(err)) => {
                            println!("× {:<20} 失败: {}  ({})", r.name, err, r.url)
                        }
                        (None, None) => println!("× {:<20} 不可用", r.name),
                    }
                }
                println!("推荐下载源：{recommended}");
            }
            return Ok(());
        }
        "java" | "doctor" | "--doctor" => {
            let as_json = args[0] != "java" && args.len() == 2 && args[1] == "--json";
            if !as_json {
                exact(&args, 1)?;
            }
            if !as_json {
                println!("{} {}", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"));
                println!("游戏目录: {}", config.game_dir.display());
                println!("Java 设置: {}", config.java);
                if args[0] != "java" {
                    println!("本地版本: {}", backend::installed(&config).join(", "));
                }
            }
            let control = TaskControl::default();
            let signal = control.clone();
            ctrlc::set_handler(move || signal.cancel()).context("无法安装 Ctrl+C 处理器")?;
            let found = java::discover(&config, &control)?;
            if as_json {
                let runtimes: Vec<_> = found
                    .iter()
                    .map(|rt| {
                        serde_json::json!({
                            "major": rt.major(),
                            "arch": rt.architecture.rule_name(),
                            "path": rt.path.display().to_string(),
                            "description": rt.description,
                        })
                    })
                    .collect();
                let report = serde_json::json!({
                    "name": env!("CARGO_PKG_NAME"),
                    "version": env!("CARGO_PKG_VERSION"),
                    "game_dir": config.game_dir.display().to_string(),
                    "java_setting": config.java,
                    "installed": backend::installed(&config),
                    "java_runtimes": runtimes,
                });
                println!("{}", serde_json::to_string_pretty(&report)?);
                return Ok(());
            }
            for runtime in &found {
                println!(
                    "Java {} · {} · {}",
                    runtime.major(),
                    runtime.path.display(),
                    runtime.description
                );
            }
            if found.is_empty() {
                bail!("未发现 Java");
            }
            return Ok(());
        }
        "completions" => {
            exact(&args, 2)?;
            println!("{}", crate::completions::generate(&args[1])?);
            return Ok(());
        }
        "update-check" => {
            exact(&args, 1)?;
            let (tx, _rx) = mpsc::channel();
            let backend = Backend::new(tx)?;
            println!(
                "{}",
                crate::self_update_service::check_latest_release(&backend.client)?
            );
            return Ok(());
        }
        "lan-scan" => {
            exact(&args, 1)?;
            let found = crate::lan_share_service::scan_lan_worlds(1500)?;
            if found.is_empty() {
                println!("未发现局域网开放世界");
            } else {
                for w in found {
                    println!("{}:{} · {}", w.host, w.port, w.motd);
                }
            }
            return Ok(());
        }
        "export-script" => {
            exact(&args, 3)?;
            crate::launch_script_service::export_launch_script(
                &config,
                &args[1],
                Path::new(&args[2]),
            )?;
            println!("已导出独立启动脚本：{}", args[2]);
            return Ok(());
        }
        "show" => {
            exact(&args, 2)?;
            let resolved = version::resolve(&config.root()?, &args[1])?;
            println!(
                "版本链：{}\n客户端 JAR：{}",
                resolved.chain.join(" → "),
                resolved.jar_id
            );
            println!("{}", serde_json::to_string_pretty(&resolved.meta)?);
            return Ok(());
        }
        "mods"
            if !args.get(2).is_some_and(|action| {
                matches!(
                    action.as_str(),
                    "search" | "versions" | "download" | "updates" | "update-all"
                )
            }) =>
        {
            if args.len() < 3 {
                bail!("用法：mods <实例> list | add <路径> | toggle <文件名>");
            }
            match args[2].as_str() {
                "list" => {
                    exact(&args, 3)?;
                    for entry in mods::list(&config, &args[1])? {
                        println!(
                            "{} {:>8} {}",
                            if entry.enabled { "启用" } else { "禁用" },
                            entry.size,
                            entry.filename
                        );
                    }
                }
                "info" => {
                    exact(&args, 4)?;
                    let entry = mods::list(&config, &args[1])?
                        .into_iter()
                        .find(|e| e.filename == args[3])
                        .with_context(|| format!("找不到 Mod：{}", args[3]))?;
                    println!("文件: {}", entry.filename);
                    println!("状态: {}", if entry.enabled { "启用" } else { "禁用" });
                    println!("大小: {} 字节", entry.size);
                    if let Some(meta) = entry.metadata {
                        println!("名称: {}", meta.name);
                        println!("ID: {}", meta.id);
                        println!("版本: {}", meta.version);
                        println!("加载器: {}", meta.loader);
                        if !meta.authors.is_empty() {
                            println!("作者: {}", meta.authors.join(", "));
                        }
                        if !meta.description.is_empty() {
                            println!("简介: {}", meta.description);
                        }
                    }
                }
                "add" => {
                    exact(&args, 4)?;
                    mods::import(&config, &args[1], Path::new(&args[3]))?;
                }
                "toggle" => {
                    exact(&args, 4)?;
                    mods::toggle(&config, &args[1], &args[3])?;
                }
                "check" => {
                    exact(&args, 3)?;
                    println!(
                        "{}",
                        crate::mod_conflict_service::audit_instance(&config, &args[1])?
                    );
                }
                "remove" => {
                    exact(&args, 4)?;
                    println!(
                        "Mod 已移出，备份：{}",
                        mods::remove(&config, &args[1], &args[3])?.display()
                    );
                }
                "removed" => {
                    exact(&args, 3)?;
                    for entry in mods::removed(&config, &args[1])? {
                        println!("{} {}", entry.token, entry.filename);
                    }
                }
                "restore" => {
                    exact(&args, 4)?;
                    println!("已恢复 {}", mods::restore(&config, &args[1], &args[3])?);
                }
                _ => bail!("未知 Mod 命令"),
            };
            return Ok(());
        }
        "screenshots" => {
            let id = args
                .get(1)
                .context("用法：screenshots <实例> list | remove <文件名>")?;
            match args.get(2).map(String::as_str) {
                Some("list") => {
                    exact(&args, 3)?;
                    for shot in crate::screenshot_service::list_screenshots(&config, id)? {
                        let dim = shot
                            .dimensions
                            .map(|(w, h)| format!("{w}x{h}"))
                            .unwrap_or_else(|| "-".into());
                        println!(
                            "{} · {} · {}",
                            shot.filename,
                            dim,
                            crate::worlds::format_bytes(shot.size)
                        );
                    }
                }
                Some("remove") => {
                    exact(&args, 4)?;
                    let backup =
                        crate::screenshot_service::remove_screenshot(&config, id, &args[3])?;
                    println!("已移出截图，备份：{}", backup.display());
                }
                _ => bail!("用法：screenshots <实例> list | remove <文件名>"),
            }
            return Ok(());
        }
        "resourcepacks" | "shaderpacks" | "schematics"
            if !args
                .get(2)
                .is_some_and(|a| matches!(a.as_str(), "search" | "download")) =>
        {
            use crate::content_pack_service::{self, PackKind};
            let kind = match args[0].as_str() {
                "resourcepacks" => PackKind::ResourcePack,
                "shaderpacks" => PackKind::ShaderPack,
                _ => PackKind::Schematic,
            };
            let id = args.get(1).context("未指定实例")?;
            let action = args.get(2).map(String::as_str).unwrap_or("list");
            match action {
                "list" => {
                    exact(&args, 3)?;
                    for entry in content_pack_service::list(&config, id, kind)? {
                        println!(
                            "{} {:>8} {}",
                            if entry.enabled { "启用" } else { "禁用" },
                            entry.size,
                            entry.filename
                        );
                    }
                }
                "add" => {
                    exact(&args, 4)?;
                    let added = content_pack_service::import(
                        &config,
                        id,
                        kind,
                        Path::new(&args[3]),
                        &TaskControl::default(),
                    )?;
                    println!("已导入 {added}");
                }
                "toggle" => {
                    exact(&args, 4)?;
                    content_pack_service::toggle(&config, id, kind, &args[3])?;
                }
                "remove" => {
                    exact(&args, 4)?;
                    let backup = content_pack_service::remove(&config, id, kind, &args[3])?;
                    println!("已移出，备份：{}", backup.display());
                }
                "removed" => {
                    exact(&args, 3)?;
                    for entry in content_pack_service::removed(&config, id, kind)? {
                        println!("{} {}", entry.token, entry.filename);
                    }
                }
                "restore" => {
                    exact(&args, 4)?;
                    let restored = content_pack_service::restore(&config, id, kind, &args[3])?;
                    println!("已恢复 {restored}");
                }
                _ => bail!("未知{}命令", kind.label()),
            }
            return Ok(());
        }
        "account" if args.get(1).is_some_and(|action| action != "login") => {
            let mut accounts = Accounts::load()?;
            match args[1].as_str() {
                "list" => {
                    exact(&args, 2)?;
                    for entry in &accounts.entries {
                        println!(
                            "{} {} · {} · {}",
                            if accounts.active.as_ref() == Some(&entry.id) {
                                "*"
                            } else {
                                " "
                            },
                            entry.id,
                            entry.name,
                            match entry.kind {
                                AccountKind::Microsoft => "微软",
                                AccountKind::AuthlibInjector => "外置",
                                AccountKind::Offline => "离线",
                            }
                        );
                    }
                }
                "offline" => {
                    if args.len() == 4 {
                        accounts.add_offline_profile(&args[2], &args[3])?;
                    } else {
                        exact(&args, 3)?;
                        accounts.add_offline(&args[2])?;
                    }
                }
                "select" => {
                    exact(&args, 3)?;
                    accounts.select(&args[2])?;
                }
                "remove" => {
                    exact(&args, 3)?;
                    accounts.remove(&args[2])?;
                }
                "client-id" => {
                    exact(&args, 3)?;
                    let mut saved = Config::load()?;
                    saved.microsoft_client_id = args[2].clone();
                    saved.save()?;
                    println!("OAuth 客户端 ID 已保存");
                }
                "skin" => {
                    exact(&args, 3)?;
                    let active = accounts.active().context("当前没有选中任何账户")?;
                    let uuid = active
                        .id
                        .strip_prefix("offline:")
                        .unwrap_or(&active.profile_uuid);
                    if uuid.is_empty() {
                        bail!("当前账户不支持本地皮肤绑定");
                    }
                    crate::skin_service::save_offline_skin(uuid, Path::new(&args[2]))?;
                    println!("已为账户 {} 绑定皮肤：{}", active.name, args[2]);
                }
                "import" => {
                    exact(&args, 3)?;
                    let summary = crate::account_import_service::import_accounts_from_file(
                        Path::new(&args[2]),
                    )?;
                    println!("{}", summary.format_report());
                }
                "yggdrasil" => {
                    if args.len() < 4 {
                        bail!("用法：account yggdrasil <服务器地址> <账号> [--profile <角色名>]");
                    }
                    let server = &args[2];
                    let username = &args[3];
                    let profile = args
                        .windows(2)
                        .find(|w| w[0] == "--profile")
                        .map(|w| w[1].as_str());
                    let mut password = String::new();
                    eprint!("请输入外置登录密码: ");
                    std::io::stdin().read_line(&mut password)?;
                    let password = password.trim_end_matches(&['\r', '\n'][..]);
                    let (tx, _rx) = mpsc::channel();
                    let backend = Backend::new(tx)?;
                    match backend.login_yggdrasil(server, username, password, profile)? {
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
                            println!("外置登录成功，已切换至角色：{name}");
                        }
                        crate::yggdrasil_service::YggdrasilAuthOutcome::SelectProfile {
                            profiles,
                            ..
                        } => {
                            let names: Vec<_> = profiles.iter().map(|p| p.name.as_str()).collect();
                            bail!(
                                "该账号包含多个角色，请使用 --profile 指定：{}",
                                names.join(", ")
                            );
                        }
                    }
                }
                _ => bail!("未知账户命令，请使用 --help"),
            }
            return Ok(());
        }
        _ => {}
    }
    let control = TaskControl::default();
    let signal = control.clone();
    ctrlc::set_handler(move || signal.cancel()).context("无法安装 Ctrl+C 处理器")?;
    let (tx, rx) = mpsc::channel();
    let logger = thread::spawn(move || {
        let mut previous = String::new();
        let mut last_transfer = std::time::Instant::now() - std::time::Duration::from_secs(2);
        for message in rx {
            match message {
                Message::Transfer(transfer) => {
                    if transfer.speed > 0.0
                        && (last_transfer.elapsed() >= std::time::Duration::from_secs(2)
                            || transfer.total == Some(transfer.done))
                    {
                        eprintln!("{}", transfer.display(false));
                        last_transfer = std::time::Instant::now();
                    }
                }
                Message::Log(s) => eprintln!("{s}"),
                Message::Progress(label, n, total) => {
                    let bucket = n.saturating_mul(10).checked_div(total).unwrap_or(0);
                    let key = format!("{label}:{bucket}");
                    if key != previous {
                        eprintln!("{label}: {n}/{total}");
                        previous = key;
                    }
                }
                _ => {}
            }
        }
    });
    let result = (|| -> Result<()> {
        let mut backend = Backend::new(tx.clone())?;
        backend.control = control;
        backend.source = config.download_source.clone();
        match args[0].as_str() {
            "world" => {
                if args.get(2).map(String::as_str) == Some("info") {
                    exact(&args, 4)?;
                    let dir = config.effective(&args[1])?.instance_dir(&args[1])?;
                    let level = dir.join("saves").join(&args[3]).join("level.dat");
                    let info = crate::world_nbt_service::read_level_dat(&level)?;
                    println!("{}", info.format_details(&args[3]));
                } else {
                    exact(&args, 5)?;
                    match args[2].as_str() {
                        "backup" => {
                            backend.backup_world(
                                &config,
                                &args[1],
                                &args[3],
                                Path::new(&args[4]),
                            )?;
                            println!("存档已备份：{}", args[4]);
                        }
                        "import" => {
                            backend.import_world(
                                &config,
                                &args[1],
                                Path::new(&args[3]),
                                &args[4],
                            )?;
                            println!("存档已导入：{}", args[4]);
                        }
                        _ => bail!("用法：world <实例> list | info <目录名> | backup <目录名> <ZIP路径> | import <ZIP路径> <新目录名>"),
                    }
                }
            }
            "mods" => {
                let id = args.get(1).context("未指定实例")?;
                match args.get(2).map(String::as_str) {
                    Some("search") => {
                        exact(&args, 4)?;
                        let result = backend.search_mods(&config, id, &args[3], 0)?;
                        for hit in result.hits {
                            println!("{} · {} · {}", hit.project_id, hit.title, hit.description);
                        }
                    }
                    Some("versions") => {
                        exact(&args, 4)?;
                        for version in backend.mod_versions(&config, id, &args[3])? {
                            println!(
                                "{} · {} · {} · {}",
                                version.id,
                                version.version_number,
                                version.version_type,
                                version.date_published
                            );
                        }
                    }
                    Some("download") => {
                        if !(4..=5).contains(&args.len()) {
                            bail!("用法：mods <实例> download <项目> [版本ID]");
                        }
                        println!(
                            "{}",
                            backend.install_mod(
                                &config,
                                id,
                                &args[3],
                                args.get(4).map(String::as_str)
                            )?
                        );
                    }
                    Some("updates") => {
                        exact(&args, 3)?;
                        for hit in backend.mod_updates(&config, id)? {
                            println!("{} · {} · {}", hit.project_id, hit.title, hit.description);
                        }
                    }
                    Some("update-all") => {
                        exact(&args, 3)?;
                        println!("{}", backend.update_all_mods(&config, id)?);
                    }
                    _ => bail!("未知在线 Mod 命令"),
                };
            }
            "resourcepacks" | "shaderpacks" => {
                use crate::content_pack_service::PackKind;
                let kind = if args[0] == "resourcepacks" {
                    PackKind::ResourcePack
                } else {
                    PackKind::ShaderPack
                };
                let id = args.get(1).context("未指定实例")?;
                match args.get(2).map(String::as_str) {
                    Some("search") => {
                        exact(&args, 4)?;
                        let result =
                            backend.search_content_packs(&config, id, kind, &args[3], 0)?;
                        for hit in result.hits {
                            println!("{} · {} · {}", hit.project_id, hit.title, hit.description);
                        }
                    }
                    Some("download") => {
                        if !(4..=5).contains(&args.len()) {
                            bail!("用法：{} <实例> download <项目> [版本ID]", args[0]);
                        }
                        let file = backend.install_content_pack(
                            &config,
                            id,
                            kind,
                            &args[3],
                            args.get(4).map(String::as_str),
                        )?;
                        println!("已安装 {file}");
                    }
                    _ => bail!("未知{}在线命令", kind.label()),
                }
            }
            "pack-search" => {
                let query = args
                    .get(1)
                    .context("用法：pack-search <关键词> [--mc <版本>]")?;
                let mc = if args.len() == 4 && args[2] == "--mc" {
                    Some(args[3].as_str())
                } else {
                    exact(&args, 2)?;
                    None
                };
                let res = backend.search_modpacks(query, mc, 0)?;
                for hit in res.hits {
                    println!("{} · {} · {}", hit.project_id, hit.title, hit.description);
                }
            }
            "pack-install" => {
                let project = args
                    .get(1)
                    .context("用法：pack-install <项目> [新实例ID] [--version <版本ID>]")?;
                let mut instance_id: Option<&str> = None;
                let mut version_id: Option<&str> = None;
                let mut idx = 2;
                while idx < args.len() {
                    if args[idx] == "--version" {
                        version_id =
                            Some(args.get(idx + 1).context("--version 缺少版本 ID")?.as_str());
                        idx += 2;
                    } else if instance_id.is_none() {
                        instance_id = Some(args[idx].as_str());
                        idx += 1;
                    } else {
                        bail!("参数过多：{}", args[idx]);
                    }
                }
                let created =
                    backend.install_online_modpack(&config, project, version_id, instance_id)?;
                println!("整合包已导入：{created}");
            }
            "export" => {
                exact(&args, 3)?;
                backend.export_pack(&config, &args[1], Path::new(&args[2]))?;
            }
            "instance" => {
                exact(&args, 4)?;
                crate::instances::clone_instance(&config, &args[2], &args[3], &backend.control)?;
                println!("新实例：{}", args[3]);
            }
            "import" => {
                if !(2..=3).contains(&args.len()) {
                    bail!("用法：import <mrpack路径> [实例ID]");
                }
                println!(
                    "整合包实例：{}",
                    backend.import_pack(
                        &config,
                        Path::new(&args[1]),
                        args.get(2).map(String::as_str)
                    )?
                );
            }
            "account" => {
                exact(&args, 2)?;
                let result = match args[1].as_str() {
                    "login" => backend.login_microsoft(&config)?,
                    "login-device" => backend.login_microsoft_device(&config)?,
                    _ => bail!("使用 account login 或 account login-device 登录"),
                };
                println!("{result}");
            }
            "remote" => {
                if args.len() > 2 {
                    bail!("用法：remote [搜索词]");
                }
                let query = args.get(1).map(|s| s.to_lowercase()).unwrap_or_default();
                for version in backend.manifest()?.versions {
                    if (snapshots || version.kind == "release")
                        && version.id.to_lowercase().contains(&query)
                    {
                        println!("{:<26} {}", version.id, version.kind);
                    }
                }
            }
            "install" => {
                exact(&args, 2)?;
                let remote = backend.remote_version(&args[1])?;
                backend.install(&config, &remote)?;
            }
            "repair" => {
                exact(&args, 2)?;
                backend.repair(&config, &args[1])?;
            }
            "launch" => {
                exact(&args, 2)?;
                backend.launch(&config, &args[1])?;
            }
            "java-install" => {
                exact(&args, 2)?;
                let runtime = if let Ok(major) = args[1].parse::<u64>() {
                    backend.install_java(&config, java::component_for(major)?, major)?
                } else {
                    backend.install_java_for_version(&config, &args[1])?
                };
                println!(
                    "Java {} 已安装：{}",
                    runtime.major(),
                    runtime.path.display()
                );
            }
            "self-update" => {
                let msg = crate::self_update_service::perform_self_update(
                    &backend.client,
                    &backend.control,
                )?;
                println!("{msg}");
            }
            "news" => {
                if args.len() == 2 {
                    println!(
                        "{}",
                        crate::mc_news_service::fetch_patch_note_text(&backend.client, &args[1])?
                    );
                } else {
                    exact(&args, 1)?;
                    for entry in crate::mc_news_service::list_recent_notes(&backend.client, 10)? {
                        println!("[{}] {} · {}", entry.kind, entry.version, entry.title);
                    }
                }
            }
            "fabric" | "quilt" => {
                let (pos, target) = extract_target(&args[1..])?;
                if !(1..=2).contains(&pos.len()) {
                    bail!(
                        "用法：{} <游戏版本> [加载器版本] [--target <实例ID>]",
                        args[0]
                    );
                }
                let loader = if args[0] == "fabric" {
                    Loader::Fabric
                } else {
                    Loader::Quilt
                };
                let id = backend.install_loader_into(
                    &config,
                    loader,
                    pos[0],
                    pos.get(1).copied(),
                    target,
                )?;
                println!("实例已安装：{id}");
            }
            "optifine" => {
                let (pos, target) = extract_target(&args[1..])?;
                if !(1..=2).contains(&pos.len()) {
                    bail!("用法：optifine <游戏版本> [HD_U_发布号] [--target <实例ID>]");
                }
                let id =
                    backend.install_optifine_into(&config, pos[0], pos.get(1).copied(), target)?;
                println!("实例已安装：{id}");
            }
            "optifine-local" => {
                if !(3..=4).contains(&args.len()) {
                    bail!("用法：optifine-local <父实例> <安装包JAR> [新实例ID]");
                }
                let id = backend.install_optifine_local(
                    &config,
                    &args[1],
                    Path::new(&args[2]),
                    args.get(3).map(String::as_str),
                )?;
                println!("实例已安装：{id}");
            }
            "forge" | "neoforge" => {
                let (pos, target) = extract_target(&args[1..])?;
                if !(1..=2).contains(&pos.len()) {
                    bail!(
                        "用法：{} <游戏版本> [加载器版本] [--target <实例ID>]",
                        args[0]
                    );
                }
                let kind = if args[0] == "forge" {
                    crate::forge::ForgeKind::Forge
                } else {
                    crate::forge::ForgeKind::NeoForge
                };
                let id = backend.install_forge_into(
                    &config,
                    kind,
                    pos[0],
                    pos.get(1).copied(),
                    target,
                )?;
                println!("实例已安装：{id}");
            }
            other => bail!("未知命令：{other}，使用 --help 查看帮助"),
        }
        Ok(())
    })();
    drop(tx);
    let _ = logger.join();
    result
}
fn exact(args: &[String], expected: usize) -> Result<()> {
    if args.len() != expected {
        bail!("参数数量不正确，使用 --help 查看帮助");
    }
    Ok(())
}

fn extract_target(raw: &[String]) -> Result<(Vec<&str>, Option<&str>)> {
    let mut positional = Vec::new();
    let mut target = None;
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == "--target" {
            i += 1;
            target = Some(raw.get(i).context("--target 缺少实例 ID")?.as_str());
        } else {
            positional.push(raw[i].as_str());
        }
        i += 1;
    }
    Ok((positional, target))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn minimum_memory_can_clear_saved_value_without_disabling_automatic_maximum() {
        let mut config = Config {
            auto_memory: true,
            ..Default::default()
        };
        config.instances.insert(
            "test".into(),
            crate::config::InstanceSettings {
                min_memory_mb: Some(1024),
                ..Default::default()
            },
        );
        for minimum in ["0", "512"] {
            let options = parse(
                config.clone(),
                ["launch", "test", "--min-memory", minimum]
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
            )
            .unwrap();
            assert!(options.config.auto_memory);
            assert_eq!(
                options.config.instances["test"].min_memory_mb,
                Some(minimum.parse().unwrap())
            );
        }
        assert_eq!(config.instances["test"].min_memory_mb, Some(1024));
        for values in [
            vec!["--min-memory"],
            vec!["--min-memory", "-1"],
            vec!["--min-memory", "65537"],
        ] {
            assert!(parse(
                Config::default(),
                values.into_iter().map(str::to_owned).collect()
            )
            .is_err());
        }
    }
    #[test]
    fn automatic_memory_flags_follow_last_option_and_override_instance() {
        for (flags, expected) in [
            (vec!["--memory", "2048", "--auto-memory"], true),
            (vec!["--auto-memory", "--memory", "4096"], false),
        ] {
            let mut raw = vec!["launch".to_owned(), "test".to_owned()];
            raw.extend(flags.into_iter().map(str::to_owned));
            let options = parse(Config::default(), raw).unwrap();
            assert_eq!(options.config.auto_memory, expected);
            assert_eq!(options.config.instances["test"].auto_memory, Some(expected));
        }
        assert!(!Config::default().auto_memory);
    }
    #[test]
    fn custom_argument_flags_replace_or_clear_instance_arguments() {
        let mut config = Config::default();
        config.instances.insert(
            "test".into(),
            crate::config::InstanceSettings {
                jvm_args: Some("-Dold=true".into()),
                game_args: Some("--demo".into()),
                ..Default::default()
            },
        );
        let options = parse(
            config.clone(),
            [
                "launch",
                "test",
                "--jvm-args",
                "-Dlabel=\"hello world\"",
                "--game-args",
                "",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
        )
        .unwrap();
        assert_eq!(
            options.config.instances["test"].jvm_args.as_deref(),
            Some("-Dlabel=\"hello world\"")
        );
        assert_eq!(
            options.config.instances["test"].game_args.as_deref(),
            Some("")
        );
        assert_eq!(
            config.instances["test"].game_args.as_deref(),
            Some("--demo")
        );
        for flag in ["--jvm-args", "--game-args"] {
            assert!(parse(Config::default(), vec![flag.into()]).is_err());
            for invalid in ["\"unterminated", "bad\0value"] {
                assert!(parse(Config::default(), vec![flag.into(), invalid.into()]).is_err());
            }
        }
    }
    #[test]
    fn runtime_flags_override_instance_settings_without_mutating_saved_config() {
        let mut config = Config::default();
        config.instances.insert(
            "test".into(),
            crate::config::InstanceSettings {
                java: Some("old-java".into()),
                memory_mb: Some(1024),
                isolated: Some(true),
                ..Default::default()
            },
        );
        let options = parse(
            config.clone(),
            [
                "launch", "test", "--java", "new-java", "--memory", "4096", "--shared",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
        )
        .unwrap();
        let mut effective = config.clone();
        options.config.instances["test"].apply_to(&mut effective);
        assert_eq!(effective.java, "new-java");
        assert_eq!(effective.memory_mb, 4096);
        assert!(!effective.isolated);
        assert_eq!(config.instances["test"].memory_mb, Some(1024));
        let unchanged = parse(config, vec!["launch".into(), "test".into()]).unwrap();
        assert_eq!(
            unchanged.config.instances["test"].java.as_deref(),
            Some("old-java")
        );
    }
    #[test]
    fn window_flags_override_saved_dimensions_and_validate_after_overrides() {
        let mut config = Config::default();
        config.instances.insert(
            "test".into(),
            crate::config::InstanceSettings {
                width: Some(800),
                height: Some(600),
                quick_play_world: Some("World".into()),
                ..Default::default()
            },
        );
        let options = parse(
            config.clone(),
            [
                "launch",
                "test",
                "--width",
                "1280",
                "--height",
                "720",
                "--server",
                "example.org",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
        )
        .unwrap();
        let settings = &options.config.instances["test"];
        assert_eq!((settings.width, settings.height), (Some(1280), Some(720)));
        assert_eq!(settings.quick_play_world.as_deref(), Some(""));
        assert_eq!(config.instances["test"].width, Some(800));
        for args in [
            vec!["--width"],
            vec!["--height", "abc"],
            vec!["--width", "0"],
            vec!["--height", "20000"],
        ] {
            assert!(parse(
                Config::default(),
                args.into_iter().map(str::to_owned).collect()
            )
            .is_err());
        }
    }
    #[test]
    fn launch_flags_override_saved_instance_options_without_saving() {
        let mut config = Config::default();
        config.instances.insert(
            "test".into(),
            crate::config::InstanceSettings {
                fullscreen: Some(true),
                server: Some("old.example.org".into()),
                ..Default::default()
            },
        );
        let options = parse(
            config,
            [
                "launch",
                "test",
                "--windowed",
                "--no-server",
                "--no-native-patches",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
        )
        .unwrap();
        let effective = options.config.effective("test").unwrap();
        assert!(!effective.fullscreen);
        assert!(!effective.patch_natives);
        assert!(effective.server.is_empty());
        let options = parse(
            Config::default(),
            ["launch", "test", "--fullscreen", "--server", "[::1]:25566"]
                .into_iter()
                .map(str::to_owned)
                .collect(),
        )
        .unwrap();
        assert!(options.config.effective("test").unwrap().fullscreen);
        assert_eq!(
            options.config.effective("test").unwrap().server,
            "[::1]:25566"
        );
        let mut saved = Config::default();
        saved
            .instances
            .entry("test".into())
            .or_default()
            .patch_natives = Some(false);
        let options = parse(
            saved,
            vec!["launch".into(), "test".into(), "--native-patches".into()],
        )
        .unwrap();
        assert!(options.config.effective("test").unwrap().patch_natives);
    }
    #[test]
    fn language_flags_override_instance_and_reject_invalid_values() {
        let mut config = Config::default();
        config.instances.insert(
            "test".into(),
            crate::config::InstanceSettings {
                game_language: Some("zh_tw".into()),
                ..Default::default()
            },
        );
        let options = parse(
            config,
            [
                "launch",
                "test",
                "--language",
                "launcher",
                "--ui-language",
                "en_us",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
        )
        .unwrap();
        let effective = options.config.effective("test").unwrap();
        assert_eq!(effective.language, "en_us");
        assert_eq!(effective.game_language, "launcher");
        for args in [
            vec!["--language"],
            vec!["--language", "zh_cn\nfullscreen:true"],
            vec!["--ui-language", "unknown"],
        ] {
            assert!(parse(
                Config::default(),
                args.into_iter().map(str::to_owned).collect()
            )
            .is_err());
        }
    }
    #[test]
    fn options_do_not_consume_command_arguments() {
        let options = parse(
            Config::default(),
            ["--game-dir", "a b", "fabric", "1.21.1", "--threads", "4"]
                .into_iter()
                .map(str::to_owned)
                .collect(),
        )
        .unwrap();
        assert_eq!(options.args, ["fabric", "1.21.1"]);
        assert_eq!(options.config.download_threads, 4);
        assert_eq!(options.config.game_dir, Path::new("a b"));
    }
    #[test]
    fn invalid_options_fail() {
        assert!(parse(Config::default(), vec!["--memory".into()]).is_err());
        assert!(parse(Config::default(), vec!["--threads".into(), "0".into()]).is_err());
    }

    #[test]
    fn world_and_server_cli_targets_override_saved_options_without_persisting() {
        let mut saved = Config::default();
        saved.instances.entry("test".into()).or_default().server = Some("old.example.org".into());
        let options = parse(
            saved.clone(),
            ["launch", "test", "--world", "中文 World"]
                .into_iter()
                .map(str::to_owned)
                .collect(),
        )
        .unwrap();
        let effective = options.config.effective("test").unwrap();
        assert_eq!(effective.quick_play_world, "中文 World");
        assert!(effective.server.is_empty());
        let options = parse(
            saved,
            [
                "launch",
                "test",
                "--world",
                "world",
                "--server",
                "new.example.org",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
        )
        .unwrap();
        let effective = options.config.effective("test").unwrap();
        assert!(effective.quick_play_world.is_empty());
        assert_eq!(effective.server, "new.example.org");
        for args in [
            vec!["--world"],
            vec!["--world", "../escape"],
            vec!["--world", ""],
        ] {
            assert!(parse(
                Config::default(),
                args.into_iter().map(str::to_owned).collect()
            )
            .is_err());
        }
    }
}

use super::{
    log_line_color,
    play::{format_setting_row, setting_hint},
    progress_detail, progress_ratio, render_selectable_list, AccountExt, SelectList,
};
use crate::{
    accounts::AccountKind,
    localization::tr,
    ui::{
        state::{
            PaneFocus, ACCOUNT_ACTIONS, DOWNLOAD_ACTIONS, SETTINGS, SETTINGS_CATEGORIES,
            SETTING_GROUPS,
        },
        theme::{
            bold, card_block, clip_str, display_width, fg, pad_right, panel_block, progress_bar,
            render_panel_toolbar, split_columns, ACCENT, DANGER, DIM, INFO, MUTED, SUBTEXT, TEXT,
            WARN,
        },
        App,
    },
};
use ratatui::{
    layout::{Constraint, Layout, Rect},
    text::{Line, Span},
    widgets::{ListItem, Padding, Paragraph},
    Frame,
};

pub(super) fn draw_downloads(f: &mut Frame, app: &App, area: Rect) {
    let (left_col, right_col) = split_columns(area, 54, 88);
    let visible = app.remote_visible();
    let count = visible.len();
    let pos_tag = if count > 0 {
        format!(" {}/{} ", app.remote_sel.min(count - 1) + 1, count)
    } else {
        " 0/0 ".into()
    };

    let left_focused = app.focus == PaneFocus::Left;
    let left_block = panel_block(format!("{} ({count})", tr("官方版本目录")), left_focused)
        .title_bottom(Line::styled(pos_tag, fg(MUTED)).right_aligned())
        .padding(Padding::horizontal(1));
    let left_inner = left_block.inner(left_col);
    f.render_widget(left_block, left_col);

    let snap_label = if app.snapshots {
        tr("含快照 [S]")
    } else {
        tr("仅正式版 [S]")
    };
    let toolbar_left = Line::from(vec![
        Span::styled(
            format!("[{snap_label}]"),
            bold(if app.snapshots { WARN } else { ACCENT }),
        ),
        Span::raw("  "),
        if app.remote_query.is_empty() {
            Span::styled(format!("/ {}", tr("搜索版本")), fg(MUTED))
        } else {
            Span::styled(format!("/ {}", app.remote_query), bold(WARN))
        },
    ]);
    let list_area = render_panel_toolbar(
        f,
        left_inner,
        toolbar_left,
        Some(Line::styled(tr("R 同步官方列表"), fg(INFO))),
    );

    let w = list_area.width.saturating_sub(3) as usize;
    let items: Vec<ListItem> = visible
        .iter()
        .map(|ver| {
            let (kind_text, kind_color) = match ver.kind.as_str() {
                "release" => (tr("正式版"), ACCENT),
                "snapshot" => (tr("快照版"), WARN),
                _ => (tr("远古版"), MUTED),
            };
            let is_installed = app.local.iter().any(|x| x == &ver.id);
            let inst_badge = if is_installed {
                format!("  ✓ {}", tr("已安装"))
            } else {
                String::new()
            };
            ListItem::new(Line::from(vec![
                Span::styled(pad_right(&ver.id, 20.min(w / 2)), bold(TEXT)),
                Span::styled(format!("[{kind_text}]"), fg(kind_color)),
                Span::styled(inst_badge, fg(ACCENT)),
            ]))
        })
        .collect();

    let empty = vec![
        Line::styled(
            format!(" {}", tr("尚未加载官方 Minecraft 版本列表。")),
            bold(TEXT),
        ),
        Line::raw(""),
        Line::styled(
            format!(" • {}", tr("按 Enter 或 R 立即从官方/镜像源获取版本目录")),
            fg(ACCENT),
        ),
        Line::styled(
            format!(
                " • {}",
                tr("按 I 可直接从本地导入 .mrpack / CurseForge 整合包")
            ),
            fg(SUBTEXT),
        ),
    ];

    render_selectable_list(
        f,
        app,
        SelectList {
            area: list_area,
            pane: PaneFocus::Left,
            selected: app.remote_sel,
            row_height: 1,
            focused: left_focused,
            empty: &empty,
        },
        items,
    );

    if let Some(right_area) = right_col {
        let right_focused = app.focus == PaneFocus::Right;
        let right_block = panel_block(tr("安装工作台"), right_focused)
            .title_bottom(
                Line::styled(
                    if right_focused {
                        tr(" Enter 执行 · ← 返回版本列表 ")
                    } else {
                        tr(" → 选择加载器安装方式 ")
                    },
                    fg(MUTED),
                )
                .right_aligned(),
            )
            .padding(Padding::horizontal(1));
        let right_inner = right_block.inner(right_area);
        f.render_widget(right_block, right_area);

        let [card_area, actions_area] =
            Layout::vertical([Constraint::Length(4), Constraint::Min(4)]).areas(right_inner);

        let card = card_block(tr("目标版本信息"), INFO);
        let card_in = card.inner(card_area);
        f.render_widget(card, card_area);
        if let Some(ver) = app.selected_remote() {
            let installed = app.local.iter().any(|x| x == &ver.id);
            f.render_widget(
                Paragraph::new(vec![
                    Line::from(vec![
                        Span::styled(format!("Minecraft {}", ver.id), bold(TEXT)),
                        Span::raw("   "),
                        Span::styled(
                            if installed {
                                tr("✓ 本地已安装")
                            } else {
                                tr("○ 尚未安装")
                            },
                            fg(if installed { ACCENT } else { MUTED }),
                        ),
                    ]),
                    Line::styled(
                        format!(
                            "{}: {}   ·   {}: {} 线程",
                            tr("下载源"),
                            app.config.download_source,
                            tr("并发"),
                            app.config.download_threads
                        ),
                        fg(SUBTEXT),
                    ),
                ]),
                card_in,
            );
        } else {
            f.render_widget(
                Paragraph::new(vec![
                    Line::styled(tr("等待选择 Minecraft 版本"), fg(MUTED)),
                    Line::styled(
                        format!("{}: {}", tr("当前下载源"), app.config.download_source),
                        fg(DIM),
                    ),
                ]),
                card_in,
            );
        }

        let rw = actions_area.width.saturating_sub(3) as usize;
        let action_items: Vec<ListItem> = DOWNLOAD_ACTIONS
            .iter()
            .enumerate()
            .map(|(i, (icon, title, desc))| {
                let c = if i == 0 { ACCENT } else { TEXT };
                ListItem::new(vec![
                    Line::styled(format!("{icon} {}", tr(title)), bold(c)),
                    Line::styled(
                        format!("  {}", clip_str(tr(desc), rw.saturating_sub(2))),
                        fg(MUTED),
                    ),
                ])
            })
            .collect();

        render_selectable_list(
            f,
            app,
            SelectList {
                area: actions_area,
                pane: PaneFocus::Right,
                selected: app.download_action_sel,
                row_height: 2,
                focused: right_focused,
                empty: &[],
            },
            action_items,
        );
    }
}

pub(super) fn draw_accounts(f: &mut Frame, app: &App, area: Rect) {
    let (left_col, right_col) = split_columns(area, 48, 86);
    let left_focused = app.focus == PaneFocus::Left;
    let count = app.accounts.entries.len();
    let left_block = panel_block(format!("{} ({count})", tr("账户列表")), left_focused)
        .padding(Padding::horizontal(1));
    let left_inner = left_block.inner(left_col);
    f.render_widget(left_block, left_col);

    let list_area = render_panel_toolbar(
        f,
        left_inner,
        Line::styled(tr("支持正版微软授权与多离线角色切换"), fg(SUBTEXT)),
        Some(Line::styled(tr("Enter 切换"), fg(ACCENT))),
    );

    let lw = list_area.width.saturating_sub(3) as usize;
    let items: Vec<ListItem> = app
        .accounts
        .entries
        .iter()
        .map(|acc| {
            let active = app.accounts.active.as_ref() == Some(&acc.id);
            let is_ms = acc.kind == AccountKind::Microsoft;
            let badge = match acc.kind {
                AccountKind::Microsoft => format!("[{}]", tr("微软正版")),
                AccountKind::AuthlibInjector => format!("[{}]", tr("外置登录")),
                AccountKind::Offline => format!("[{}]", tr("离线账户")),
            };
            let status = if active {
                format!("● {} ", tr("当前使用"))
            } else {
                "○ ".into()
            };
            let title_budget =
                lw.saturating_sub(display_width(&status) + display_width(&badge) + 2);
            let clipped = clip_str(&acc.name, title_budget);
            let gap = lw.saturating_sub(
                display_width(&status) + display_width(&clipped) + display_width(&badge),
            );
            ListItem::new(vec![
                Line::from(vec![
                    Span::styled(status, bold(if active { ACCENT } else { DIM })),
                    Span::styled(clipped, bold(TEXT)),
                    Span::raw(" ".repeat(gap)),
                    Span::styled(badge, fg(if is_ms { INFO } else { MUTED })),
                ]),
                Line::styled(
                    format!("  UUID: {}", clip_str(&acc.id, lw.saturating_sub(8))),
                    fg(DIM),
                ),
            ])
        })
        .collect();

    let empty = [
        Line::styled(format!(" {}", tr("尚未添加独立账户记录。")), bold(TEXT)),
        Line::styled(
            format!(" • {}", tr("按 A 使用浏览器登录正版微软 Minecraft 账户")),
            fg(INFO),
        ),
        Line::styled(
            format!(" • {}", tr("按 M 使用设备码登录 / N 新建本地离线角色")),
            fg(SUBTEXT),
        ),
    ];
    render_selectable_list(
        f,
        app,
        SelectList {
            area: list_area,
            pane: PaneFocus::Left,
            selected: app.account_sel,
            row_height: 2,
            focused: left_focused,
            empty: &empty,
        },
        items,
    );

    if let Some(right_area) = right_col {
        let right_focused = app.focus == PaneFocus::Right;
        let right_block =
            panel_block(tr("身份与凭证操作"), right_focused).padding(Padding::horizontal(1));
        let right_inner = right_block.inner(right_area);
        f.render_widget(right_block, right_area);

        let [card_area, actions_area] =
            Layout::vertical([Constraint::Length(6), Constraint::Min(4)]).areas(right_inner);

        let (active_name, active_kind, is_ms) = app.accounts.active_summary(&app.config.username);
        let card = card_block(tr("当前生效会话"), if is_ms { INFO } else { ACCENT });
        let card_in = card.inner(card_area);
        f.render_widget(card, card_area);
        let [avatar_area, info_area] =
            Layout::horizontal([Constraint::Length(10), Constraint::Min(16)]).areas(card_in);
        let avatar =
            crate::skin_service::account_avatar_or_default(app.accounts.active(), &active_name);
        f.render_widget(
            Paragraph::new(crate::skin_service::render_avatar_lines(&avatar)),
            avatar_area,
        );
        f.render_widget(
            Paragraph::new(vec![
                Line::from(vec![
                    Span::styled(format!("● {active_name}"), bold(TEXT)),
                    Span::styled(
                        format!("  [{active_kind}]"),
                        fg(if is_ms { INFO } else { WARN }),
                    ),
                ]),
                Line::styled(
                    tr("微软正版刷新令牌与访问凭证均加密存储于操作系统凭据库。"),
                    fg(MUTED),
                ),
            ]),
            info_area,
        );

        let rw = actions_area.width.saturating_sub(3) as usize;
        let action_items: Vec<ListItem> = ACCOUNT_ACTIONS
            .iter()
            .enumerate()
            .map(|(idx, (icon, title, desc))| {
                let c = match idx {
                    1 | 2 | 5 => INFO,
                    9 => DANGER,
                    _ => TEXT,
                };
                ListItem::new(vec![
                    Line::styled(format!("{icon} {}", tr(title)), bold(c)),
                    Line::styled(
                        format!("  {}", clip_str(tr(desc), rw.saturating_sub(2))),
                        fg(MUTED),
                    ),
                ])
            })
            .collect();

        render_selectable_list(
            f,
            app,
            SelectList {
                area: actions_area,
                pane: PaneFocus::Right,
                selected: app.account_action_sel,
                row_height: 2,
                focused: right_focused,
                empty: &[],
            },
            action_items,
        );
    }
}

pub(super) fn draw_settings(f: &mut Frame, app: &App, area: Rect) {
    let (left_col, right_col) = split_columns(area, 30, 82);
    if let Some(right_area) = right_col {
        draw_settings_categories(f, app, left_col, app.focus == PaneFocus::Left);
        draw_settings_detail(f, app, right_area, app.focus == PaneFocus::Right);
    } else if app.focus == PaneFocus::Left {
        draw_settings_categories(f, app, left_col, true);
    } else {
        draw_settings_detail(f, app, left_col, true);
    }
}

fn draw_settings_categories(f: &mut Frame, app: &App, area: Rect, focused: bool) {
    let block = panel_block(tr("设置分组"), focused).padding(Padding::horizontal(1));
    let inner = block.inner(area);
    f.render_widget(block, area);

    let w = inner.width.saturating_sub(3) as usize;
    let icons = ["▸", "◆", "↓", "◈", "≡", "×", "⊕"];
    let counts = [
        SETTING_GROUPS[0].len(),
        SETTING_GROUPS[1].len(),
        SETTING_GROUPS[2].len(),
        SETTING_GROUPS[3].len(),
        SETTINGS.len(),
        app.trash.len(),
        7,
    ];

    let items: Vec<ListItem> = SETTINGS_CATEGORIES
        .iter()
        .enumerate()
        .map(|(i, (name, desc))| {
            let count_str = format!("({})", counts[i]);
            let left = format!("{} {}", icons[i], tr(name));
            let gap = w.saturating_sub(display_width(&left) + display_width(&count_str));
            ListItem::new(vec![
                Line::from(vec![
                    Span::styled(left, bold(if i == 5 { WARN } else { TEXT })),
                    Span::raw(" ".repeat(gap)),
                    Span::styled(count_str, fg(DIM)),
                ]),
                Line::styled(
                    format!("  {}", clip_str(tr(desc), w.saturating_sub(2))),
                    fg(MUTED),
                ),
            ])
        })
        .collect();

    render_selectable_list(
        f,
        app,
        SelectList {
            area: inner,
            pane: PaneFocus::Left,
            selected: app.settings_cat,
            row_height: 2,
            focused,
            empty: &[],
        },
        items,
    );
}

fn draw_settings_detail(f: &mut Frame, app: &App, area: Rect, focused: bool) {
    let (cat_title, cat_desc) = SETTINGS_CATEGORIES[app.settings_cat.min(6)];
    let bottom = if focused {
        tr(" Enter 编辑 · Space 快捷切换 · ←/Esc 返回分组 ")
    } else {
        tr(" Enter / → 进入右侧修改 ")
    };
    let block = panel_block(format!("{} · {}", tr("全局设置"), tr(cat_title)), focused)
        .title_bottom(Line::styled(bottom, fg(MUTED)).right_aligned())
        .padding(Padding::horizontal(1));
    let inner = block.inner(area);
    f.render_widget(block, area);

    if app.settings_cat == 5 {
        let body = render_panel_toolbar(
            f,
            inner,
            Line::styled(tr(cat_desc), fg(SUBTEXT)),
            Some(Line::styled(
                tr("Enter 恢复 · Del 彻底删除 · R 刷新"),
                fg(ACCENT),
            )),
        );
        let items: Vec<ListItem> = app
            .trash
            .iter()
            .map(|entry| {
                ListItem::new(vec![
                    Line::styled(format!("↺ {}", entry.label), bold(TEXT)),
                    Line::styled(format!("  ID: {}", entry.id), fg(MUTED)),
                ])
            })
            .collect();
        let empty = [Line::styled(format!(" {}", tr("回收站为空。")), fg(MUTED))];
        render_selectable_list(
            f,
            app,
            SelectList {
                area: body,
                pane: PaneFocus::Right,
                selected: app.trash_sel,
                row_height: 2,
                focused,
                empty: &empty,
            },
            items,
        );
        return;
    }

    if app.settings_cat == 6 {
        let body = render_panel_toolbar(
            f,
            inner,
            Line::styled(tr(cat_desc), fg(SUBTEXT)),
            Some(Line::styled(tr("Enter 执行"), fg(ACCENT))),
        );
        let (base_count, base_bytes) = crate::base_store_service::stats(&app.config.game_dir);
        let items = vec![
            ListItem::new(vec![
                Line::styled(format!("× {}", tr("清理公开元数据缓存")), bold(WARN)),
                Line::styled(
                    format!("  {}", tr("清除 .tui-mc/cache 下已缓存的版本与加载器目录")),
                    fg(MUTED),
                ),
            ]),
            ListItem::new(vec![
                Line::styled(format!("⊕ {}", tr("运行启动器与环境体检")), bold(INFO)),
                Line::styled(
                    format!("  {}", tr("汇总游戏目录、Java 设置、实例数量与缓存占用")),
                    fg(MUTED),
                ),
            ]),
            ListItem::new(vec![
                Line::styled(format!("□ {}", tr("打开游戏根目录")), bold(ACCENT)),
                Line::styled(format!("  {}", app.config.game_dir.display()), fg(MUTED)),
            ]),
            ListItem::new(vec![
                Line::styled(format!("↻ {}", tr("检查并自动更新启动器")), bold(INFO)),
                Line::styled(
                    format!("  {}", tr("查询 GitHub Releases 最新版本并原地下载替换可执行文件")),
                    fg(MUTED),
                ),
            ]),
            ListItem::new(vec![
                Line::styled(format!("◆ {}", tr("清理闲置共享原版底包")), bold(WARN)),
                Line::styled(
                    format!(
                        "  {}",
                        tformat!(
                            "当前共 {base_count} 个共享原版底包（{}），安全移除未被任何实例引用的底包",
                            crate::worlds::format_bytes(base_bytes),
                            base_count = base_count
                        )
                    ),
                    fg(MUTED),
                ),
            ]),
            ListItem::new(vec![
                Line::styled(format!("↓ {}", tr("导出启动器全局设置")), bold(ACCENT)),
                Line::styled(
                    format!("  {}", tr("将当前 launcher.json 配置导出为独立备份文件")),
                    fg(MUTED),
                ),
            ]),
            ListItem::new(vec![
                Line::styled(format!("↑ {}", tr("导入启动器全局设置")), bold(INFO)),
                Line::styled(
                    format!("  {}", tr("从备份 JSON 恢复全局设置并立即校验生效")),
                    fg(MUTED),
                ),
            ]),
        ];
        render_selectable_list(
            f,
            app,
            SelectList {
                area: body,
                pane: PaneFocus::Right,
                selected: app.maintenance_sel,
                row_height: 2,
                focused,
                empty: &[],
            },
            items,
        );
        return;
    }

    let indices = app.global_setting_indices();
    let hint_text = app
        .active_global_setting_index()
        .and_then(|idx| setting_hint(SETTINGS[idx]))
        .unwrap_or_else(|| tr(cat_desc).to_owned());

    let body = render_panel_toolbar(
        f,
        inner,
        Line::styled(hint_text, fg(SUBTEXT)),
        Some(Line::styled(tr("V 检测 Java"), fg(INFO))),
    );

    let list_body = if app.settings_cat == 0 && body.height >= 12 {
        let [list_r, mem_r] =
            Layout::vertical([Constraint::Min(6), Constraint::Length(3)]).areas(body);
        draw_physical_memory_bar(f, mem_r, u64::from(app.config.memory_mb));
        list_r
    } else {
        body
    };

    let w = list_body.width.saturating_sub(3) as usize;
    let items: Vec<ListItem> = indices
        .iter()
        .map(|&idx| {
            let val = app.setting_value(None, idx);
            format_setting_row(idx, &val, None, w)
        })
        .collect();

    render_selectable_list(
        f,
        app,
        SelectList {
            area: list_body,
            pane: PaneFocus::Right,
            selected: app.settings_field_sel,
            row_height: 1,
            focused,
            empty: &[],
        },
        items,
    );
}

fn draw_physical_memory_bar(f: &mut Frame, area: Rect, game_mb: u64) {
    let Some((total_mb, avail_mb)) = crate::memory_allocation_service::system_memory_summary_mb()
    else {
        return;
    };
    if total_mb == 0 || area.width < 20 {
        return;
    }
    let used_mb = total_mb.saturating_sub(avail_mb);
    let game_shown = game_mb.min(avail_mb);
    let free_mb = avail_mb.saturating_sub(game_shown);
    let bar_w = (area.width.saturating_sub(4) as usize).max(10);
    let used_w = ((used_mb * bar_w as u64) / total_mb) as usize;
    let game_w = ((game_shown * bar_w as u64) / total_mb).max(u64::from(game_shown > 0)) as usize;
    let used_w = used_w.min(bar_w);
    let game_w = game_w.min(bar_w.saturating_sub(used_w));
    let free_w = bar_w.saturating_sub(used_w + game_w);

    let bar_line = Line::from(vec![
        Span::raw("  "),
        Span::styled("█".repeat(used_w), fg(INFO)),
        Span::styled("█".repeat(game_w), fg(ACCENT)),
        Span::styled("─".repeat(free_w), fg(DIM)),
    ]);
    let label_line = Line::from(vec![
        Span::raw("  "),
        Span::styled(
            format!("● 系统已用 {:.1}G  ", used_mb as f64 / 1024.0),
            fg(INFO),
        ),
        Span::styled(
            format!("● 游戏分配 {:.1}G  ", game_shown as f64 / 1024.0),
            fg(ACCENT),
        ),
        Span::styled(
            format!(
                "○ 剩余 {:.1}G / {:.1}G",
                free_mb as f64 / 1024.0,
                total_mb as f64 / 1024.0
            ),
            fg(MUTED),
        ),
    ]);
    f.render_widget(
        Paragraph::new(vec![
            crate::ui::theme::divider(area.width),
            bar_line,
            label_line,
        ]),
        area,
    );
}

pub(super) fn draw_logs(f: &mut Frame, app: &App, area: Rect) {
    let [task_area, log_area] =
        Layout::vertical([Constraint::Length(4), Constraint::Min(4)]).areas(area);

    let task_card = card_block(
        tr("后台任务监控"),
        if app.task.is_some() { INFO } else { ACCENT },
    );
    let task_inner = task_card.inner(task_area);
    f.render_widget(task_card, task_area);
    if app.task.is_some() {
        let (ratio, known) = progress_ratio(app);
        let detail = progress_detail(app);
        let bar_w = (task_inner.width as usize / 3).clamp(12, 36);
        let mut line1 = vec![Span::styled(
            if app.paused {
                format!("◌ {}  ", tr("已暂停"))
            } else {
                format!("◐ {}  ", tr("运行中"))
            },
            bold(if app.paused { WARN } else { INFO }),
        )];
        line1.extend(progress_bar(ratio, bar_w, ACCENT));
        if known {
            line1.push(Span::styled(
                format!(" {:>3.0}%  ", ratio * 100.0),
                bold(TEXT),
            ));
        } else {
            line1.push(Span::raw("  "));
        }
        line1.push(Span::styled(detail, fg(SUBTEXT)));
        f.render_widget(
            Paragraph::new(vec![
                Line::from(line1),
                Line::styled(
                    tr("P 暂停/继续下载 · C 取消当前任务 · F6 打开独立进度浮窗"),
                    fg(MUTED),
                ),
            ]),
            task_inner,
        );
    } else {
        let filtered = app.filtered_logs();
        let count_text = if app.log_query.is_empty() {
            tformat!("共记录 {} 行事件与输出", app.logs.len())
        } else {
            tformat!(
                "筛选「{}」· 匹配 {}/{} 行",
                app.log_query,
                filtered.len(),
                app.logs.len()
            )
        };
        f.render_widget(
            Paragraph::new(vec![
                Line::from(vec![
                    Span::styled(format!("● {}  ", tr("当前无运行中后台任务")), bold(ACCENT)),
                    Span::styled(count_text, fg(MUTED)),
                ]),
                Line::styled(
                    tr("↑↓ 滚动 · / 筛选 · S 导出 · X 清空 · ←→ 横向平移"),
                    fg(DIM),
                ),
            ]),
            task_inner,
        );
    }

    let height = log_area.height.saturating_sub(2) as usize;
    app.log_view_height.set(height.max(1));
    let filtered = app.filtered_logs();
    let scroll = app
        .log_scroll
        .min(filtered.len().saturating_sub(height.max(1)));
    let end = filtered.len().saturating_sub(scroll);
    let start = end.saturating_sub(height);

    let lines: Vec<Line> = filtered
        .into_iter()
        .skip(start)
        .take(end - start)
        .map(|(idx, line)| {
            Line::from(vec![
                Span::styled(format!("{idx:>4} │ "), fg(DIM)),
                Span::styled(line, fg(log_line_color(line))),
            ])
        })
        .collect();

    let follow = if app.log_scroll == 0 {
        Span::styled(format!(" ● {} ", tr("跟随最新")), bold(ACCENT))
    } else {
        Span::styled(format!(" ◌ {} ", tr("历史回看")), bold(WARN))
    };
    let pos = Line::from(vec![
        Span::styled(
            format!(
                " {}–{} / {} ",
                if end == 0 { 0 } else { start + 1 },
                end,
                app.logs.len()
            ),
            fg(MUTED),
        ),
        follow,
    ])
    .right_aligned();

    f.render_widget(
        Paragraph::new(lines).scroll((0, app.log_horizontal)).block(
            panel_block(tr("任务日志"), true)
                .title_bottom(pos)
                .padding(Padding::horizontal(1)),
        ),
        log_area,
    );
}

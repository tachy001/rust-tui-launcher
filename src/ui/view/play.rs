use super::{instance_display, render_selectable_list, AccountExt, SelectList};
use crate::localization::tr;
use crate::ui::{
    state::{
        HitTarget, InstanceCategoryView, InstanceListRow, PaneFocus, WorkbenchTab,
        INSTANCE_SETTING_INDICES, OVERVIEW_ACTIONS, SETTINGS,
    },
    theme::{
        bold, card_block, clip_str, display_width, divider, fg, instance_badge_for, loader_badge,
        pad_right, panel_block, pill, render_panel_toolbar, split_columns, ACCENT, BADGE_FG,
        DANGER, DIM, INFO, MUTED, ORANGE, SUBTEXT, TEXT, WARN,
    },
    App,
};
use ratatui::{
    layout::{Constraint, Layout, Rect},
    text::{Line, Span},
    widgets::{ListItem, Padding, Paragraph},
    Frame,
};

pub(super) fn short_setting_label(raw: &str) -> String {
    let translated = tr(raw);
    translated
        .split(['（', '('])
        .next()
        .unwrap_or(translated)
        .trim()
        .to_owned()
}

pub(super) fn setting_hint(raw: &str) -> Option<String> {
    let translated = tr(raw);
    let (_, rest) = translated.split_once(['（', '('])?;
    Some(rest.trim_end_matches(['）', ')']).trim().to_owned())
}

pub(super) fn is_bool_setting(index: usize) -> bool {
    matches!(index, 4 | 12 | 13 | 18 | 19 | 21 | 29)
}

pub(super) fn format_setting_row(
    idx: usize,
    value: &str,
    overridden: Option<bool>,
    row_width: usize,
) -> ListItem<'static> {
    let label = short_setting_label(SETTINGS[idx]);
    let (val_str, val_color) = if is_bool_setting(idx) {
        if value == "true" {
            (format!("◉ {}", tr("已开启")), ACCENT)
        } else {
            (format!("○ {}", tr("已关闭")), MUTED)
        }
    } else if idx == 11 {
        match value {
            "auto" => (format!("🌟 {}", tr("Auto 智能自动回退")), ACCENT),
            "bmclapi" => (format!("⚡ {}", tr("BMCLAPI 高速镜像")), INFO),
            "official" => (format!("🌐 {}", tr("Official 官方源")), SUBTEXT),
            other => (other.to_owned(), WARN),
        }
    } else if idx == 25 {
        match value {
            "smart" => (tr("仅隔离 Mod / 整合包 / 快照").into(), ACCENT),
            "all" => (tr("隔离全部实例").into(), INFO),
            "off" => (tr("关闭全局隔离").into(), WARN),
            _ => (tr("跟随「版本隔离」开关").into(), SUBTEXT),
        }
    } else if idx == 26 {
        if value == "0" || value.is_empty() {
            (tr("不限速").into(), SUBTEXT)
        } else {
            (format!("{value} KB/s"), WARN)
        }
    } else if idx == 27 {
        match value {
            "true" => (tr("总是添加 [中文译名] 前缀").into(), ACCENT),
            "false" => (tr("保持原始文件名").into(), MUTED),
            _ => (tr("中文界面下自动添加").into(), INFO),
        }
    } else if value.is_empty() {
        (tr("（未设置）").to_owned(), DIM)
    } else {
        (value.to_owned(), TEXT)
    };

    let scope_tag = match overridden {
        Some(true) => Some((format!("[{}] ", tr("已覆盖")), WARN)),
        Some(false) => Some((format!("[{}] ", tr("继承")), DIM)),
        None => None,
    };
    let tag_w = scope_tag
        .as_ref()
        .map(|(t, _)| display_width(t))
        .unwrap_or(0);
    let right_max = (row_width / 2).max(14);
    let clipped_val = clip_str(&val_str, right_max.saturating_sub(tag_w));
    let label_budget = row_width
        .saturating_sub(tag_w + display_width(&clipped_val) + 2)
        .max(10);
    let clipped_label = clip_str(&label, label_budget);
    let gap = row_width
        .saturating_sub(display_width(&clipped_label) + tag_w + display_width(&clipped_val));

    let mut spans = vec![
        Span::styled(clipped_label, fg(TEXT)),
        Span::raw(" ".repeat(gap)),
    ];
    if let Some((tag, color)) = scope_tag {
        spans.push(Span::styled(tag, fg(color)));
    }
    spans.push(Span::styled(clipped_val, bold(val_color)));
    ListItem::new(Line::from(spans))
}

pub(super) fn draw_play(f: &mut Frame, app: &App, area: Rect) {
    let (left_col, right_col) = split_columns(area, 42, 90);
    if let Some(right_area) = right_col {
        draw_instance_list_pane(f, app, left_col, app.focus == PaneFocus::Left);
        draw_workbench_pane(f, app, right_area, app.focus == PaneFocus::Right);
    } else if app.focus == PaneFocus::Left {
        draw_instance_list_pane(f, app, left_col, true);
    } else {
        draw_workbench_pane(f, app, left_col, true);
    }
}

fn draw_instance_list_pane(f: &mut Frame, app: &App, area: Rect, focused: bool) {
    let visible = app.local_visible();
    let rows = app.visible_instance_rows();
    let total_count = visible.len();
    let row_count = rows.len();
    let modded_count = visible
        .iter()
        .filter(|id| app.is_instance_modded(id))
        .count();
    let vanilla_count = total_count.saturating_sub(modded_count);
    let pos_tag = if row_count > 0 {
        format!(
            " {}/{} ",
            app.instance_sel.min(row_count - 1) + 1,
            row_count
        )
    } else {
        " 0/0 ".into()
    };
    let block = panel_block(format!("{} ({total_count})", tr("实例列表")), focused)
        .title_bottom(Line::styled(pos_tag, fg(MUTED)).right_aligned())
        .padding(Padding::horizontal(1));
    let inner = block.inner(area);
    f.render_widget(block, area);

    let [cat_area, rest_area] =
        Layout::vertical([Constraint::Length(1), Constraint::Min(3)]).areas(inner);
    let mut cat_spans = Vec::new();
    let mut x = cat_area.x;
    for (idx, cat) in InstanceCategoryView::ALL.iter().enumerate() {
        let active = app.instance_cat_view == *cat;
        let label = match cat {
            InstanceCategoryView::Grouped => format!(" {} ", tr("分组")),
            InstanceCategoryView::Modded => format!(" {} {modded_count} ", tr("Mod 版")),
            InstanceCategoryView::Vanilla => format!(" {} {vanilla_count} ", tr("原版")),
            InstanceCategoryView::All => format!(" {} ", tr("全部")),
        };
        let w = display_width(&label) as u16;
        if x.saturating_add(w) <= cat_area.x.saturating_add(cat_area.width) {
            app.hits.borrow_mut().push((
                Rect::new(x, cat_area.y, w, 1),
                HitTarget::InstanceCategory(*cat),
            ));
        }
        x = x.saturating_add(w).saturating_add(1);
        cat_spans.push(Span::styled(
            label,
            if active {
                bold(BADGE_FG).bg(ACCENT)
            } else {
                fg(SUBTEXT)
            },
        ));
        if idx + 1 < InstanceCategoryView::ALL.len() {
            cat_spans.push(Span::raw(" "));
        }
    }
    cat_spans.push(Span::styled(format!("  C {}", tr("切视图")), fg(DIM)));
    f.render_widget(Paragraph::new(Line::from(cat_spans)), cat_area);

    let filter_left = if app.instance_query.is_empty() {
        Line::from(vec![
            Span::styled("[/]", bold(ACCENT)),
            Span::styled(format!(" {}  ", tr("搜索")), fg(MUTED)),
            Span::styled("[P]", bold(ACCENT)),
            Span::styled(format!(" {}  ", tr("置顶")), fg(MUTED)),
            Span::styled("[S]", bold(ACCENT)),
            Span::styled(format!(" {}", tr(app.instance_sort.label())), fg(INFO)),
        ])
    } else {
        Line::from(vec![
            Span::styled(" 筛选: ", fg(WARN)),
            Span::styled(app.instance_query.clone(), bold(WARN)),
            Span::styled(format!("  (/ {})", tr("修改")), fg(MUTED)),
        ])
    };
    let list_area = render_panel_toolbar(
        f,
        rest_area,
        filter_left,
        Some(Line::styled(tr("Space 启动"), fg(ACCENT))),
    );

    let grouped = app.instance_cat_view == InstanceCategoryView::Grouped;
    let row_w = list_area.width.saturating_sub(3) as usize;
    let items: Vec<ListItem> = rows
        .iter()
        .map(|row| match row {
            InstanceListRow::GroupHeader {
                modded,
                count,
                collapsed,
            } => {
                let arrow = if *collapsed { "▶" } else { "▼" };
                let (icon, title, color, sub) = if *modded {
                    (
                        "◈",
                        format!("{} ({count})", tr("Mod 版与整合包")),
                        INFO,
                        tr("  Fabric / Quilt / Forge / NeoForge / 整合包实例"),
                    )
                } else {
                    (
                        "■",
                        format!("{} ({count})", tr("纯净原版")),
                        ACCENT,
                        tr("  官方原版核心实例"),
                    )
                };
                let hint = if *collapsed {
                    format!("[{}]", tr("Enter 展开"))
                } else {
                    format!("[{}]", tr("Enter 折叠"))
                };
                let head_left = format!("{arrow} {icon} {title}");
                let gap = row_w.saturating_sub(display_width(&head_left) + display_width(&hint));
                ListItem::new(vec![
                    Line::from(vec![
                        Span::styled(head_left, bold(color)),
                        Span::raw(" ".repeat(gap)),
                        Span::styled(hint, fg(DIM)),
                    ]),
                    Line::styled(clip_str(sub, row_w), fg(DIM)),
                ])
            }
            InstanceListRow::Instance(id) => {
                let indent = if grouped { "  " } else { "" };
                let title = instance_display(app, id);
                let (loader, l_color) = app
                    .summaries
                    .get(id)
                    .map(instance_badge_for)
                    .unwrap_or_else(|| loader_badge(id));
                let badge = format!("[{loader}]");
                let is_pinned = app.instance_metas.get(id).is_some_and(|m| m.pinned);
                let is_last = app.config.last_version.as_deref() == Some(id.as_str());
                let star = if is_pinned {
                    "◆ "
                } else if is_last {
                    "★ "
                } else {
                    ""
                };
                let star_color = if is_pinned { INFO } else { WARN };
                let title_budget = row_w.saturating_sub(
                    display_width(indent) + display_width(&badge) + display_width(star) + 2,
                );
                let clipped_title = clip_str(&title, title_budget);
                let gap = row_w.saturating_sub(
                    display_width(indent)
                        + display_width(star)
                        + display_width(&clipped_title)
                        + display_width(&badge),
                );

                let line1 = Line::from(vec![
                    Span::raw(indent),
                    Span::styled(star, bold(star_color)),
                    Span::styled(clipped_title, bold(TEXT)),
                    Span::raw(" ".repeat(gap)),
                    Span::styled(badge, bold(l_color)),
                ]);

                let mc_ver = app
                    .summaries
                    .get(id)
                    .map(|s| s.mc_version.as_str())
                    .filter(|v| !v.is_empty());
                let meta = match app.config.effective(id) {
                    Ok(cfg) => {
                        let mem = if cfg.auto_memory {
                            format!("Auto≤{}M", cfg.memory_mb)
                        } else {
                            format!("{} MB", cfg.memory_mb)
                        };
                        let iso = if cfg.isolated {
                            tr("独立目录")
                        } else {
                            tr("共享目录")
                        };
                        if let Some(mc) = mc_ver.filter(|mc| *mc != id.as_str()) {
                            format!("{indent}  {mc} · {mem} · {iso}")
                        } else {
                            format!("{indent}  {mem} · {iso}")
                        }
                    }
                    Err(_) => format!("{indent}  {id}"),
                };
                let line2 = Line::styled(clip_str(&meta, row_w), fg(MUTED));
                ListItem::new(vec![line1, line2])
            }
        })
        .collect();

    let empty = if !app.instance_query.is_empty() {
        vec![
            Line::styled(format!(" {}", tr("没有匹配的本地实例。")), bold(WARN)),
            Line::styled(
                format!(" {}", tr("按 / 打开搜索框，Ctrl+U 清空过滤条件。")),
                fg(MUTED),
            ),
        ]
    } else {
        vec![
            Line::styled(format!(" {}", tr("还没有安装任何游戏实例。")), bold(TEXT)),
            Line::raw(""),
            Line::styled(
                format!(" • {}", tr("按 2 前往「下载中心」获取并安装官方版本")),
                fg(SUBTEXT),
            ),
            Line::styled(
                format!(" • {}", tr("按 I 直接导入 .mrpack 或 CurseForge 整合包")),
                fg(SUBTEXT),
            ),
            Line::styled(
                format!(
                    " • {}",
                    tr("按 4 在「全局设置」中修改已有的 .minecraft 目录")
                ),
                fg(SUBTEXT),
            ),
        ]
    };

    render_selectable_list(
        f,
        app,
        SelectList {
            area: list_area,
            pane: PaneFocus::Left,
            selected: app.instance_sel,
            row_height: 2,
            focused,
            empty: &empty,
        },
        items,
    );
}

fn draw_workbench_pane(f: &mut Frame, app: &App, area: Rect, focused: bool) {
    let active_id = app.active_instance();
    let header_title = match &active_id {
        Some(id) => tformat!("实例工作台 · {}", instance_display(app, id)),
        None => tr("实例工作台").into(),
    };
    let bottom_hint = if focused {
        tr(" ←→ 切换子标签 · Esc 返回实例列表 ")
    } else {
        tr(" Enter / → 进入工作台 ")
    };
    let block = panel_block(header_title, focused)
        .title_bottom(Line::styled(bottom_hint, fg(MUTED)).right_aligned())
        .padding(Padding::horizontal(1));
    let inner = block.inner(area);
    f.render_widget(block, area);
    app.hits
        .borrow_mut()
        .push((inner, HitTarget::FocusPane(PaneFocus::Right)));

    let Some(id) = active_id else {
        f.render_widget(
            Paragraph::new(vec![
                Line::raw(""),
                Line::styled(
                    format!(" {}", tr("请先在左侧实例列表选择或安装一个实例。")),
                    fg(MUTED),
                ),
            ]),
            inner,
        );
        return;
    };

    let show_hero = inner.height >= 16;
    let content_area = if show_hero {
        let [hero_area, tabs_area, body] = Layout::vertical([
            Constraint::Length(5),
            Constraint::Length(2),
            Constraint::Min(4),
        ])
        .areas(inner);
        draw_instance_hero_card(f, app, &id, hero_area);
        draw_workbench_subtabs(f, app, tabs_area);
        body
    } else {
        let [tabs_area, body] =
            Layout::vertical([Constraint::Length(2), Constraint::Min(3)]).areas(inner);
        draw_workbench_subtabs(f, app, tabs_area);
        body
    };

    match app.wb_tab {
        WorkbenchTab::Overview => draw_wb_overview(f, app, content_area, focused),
        WorkbenchTab::Settings => draw_wb_settings(f, app, &id, content_area, focused),
        WorkbenchTab::Mods => draw_wb_mods(f, app, &id, content_area, focused),
        WorkbenchTab::Packs => draw_wb_packs(f, app, content_area, focused),
        WorkbenchTab::Worlds => draw_wb_worlds(f, app, content_area, focused),
        WorkbenchTab::Servers => draw_wb_servers(f, app, content_area, focused),
        WorkbenchTab::Loaders => draw_wb_loaders(f, app, &id, content_area, focused),
    }
}

fn draw_instance_hero_card(f: &mut Frame, app: &App, id: &str, area: Rect) {
    let card = card_block(tr("当前实例概览"), INFO);
    let inner = card.inner(area);
    f.render_widget(card, area);
    if inner.height == 0 {
        return;
    }

    let name = instance_display(app, id);
    let summary = app.summaries.get(id);
    let (loader, l_color) = summary
        .map(instance_badge_for)
        .unwrap_or_else(|| loader_badge(id));
    let of_suffix = summary
        .and_then(|s| s.optifine_version.as_deref())
        .map(|v| format!(" + OF {v}"))
        .unwrap_or_default();
    let desc_suffix = app
        .instance_metas
        .get(id)
        .map(|m| m.description.as_str())
        .filter(|d| !d.is_empty())
        .map(|d| format!(" · {d}"))
        .unwrap_or_default();
    let loader_detail = match summary.and_then(|s| s.loader_version.as_deref()) {
        Some(ver) => format!(
            "{loader} {ver}{of_suffix} (MC {})",
            summary.map_or("", |s| &s.mc_version)
        ),
        None => match summary
            .map(|s| s.mc_version.as_str())
            .filter(|v| !v.is_empty())
        {
            Some(mc) => format!("{loader}{of_suffix} · {mc}"),
            None => format!("{loader}{of_suffix}"),
        },
    };
    let (acc_name, acc_kind, _) = app.accounts.active_summary(&app.config.username);
    let enabled_mods = app.mod_list.iter().filter(|m| m.enabled).count();
    let world_count = app.world_list.len();

    let (mem_str, iso_str) = match app.config.effective(id) {
        Ok(cfg) => (
            if cfg.auto_memory {
                tformat!("自动 (≤{} MB)", cfg.memory_mb)
            } else {
                format!("{} MB", cfg.memory_mb)
            },
            if cfg.isolated {
                tr("独立实例目录")
            } else {
                tr("共享游戏目录")
            },
        ),
        Err(_) => ("--".into(), tr("配置异常")),
    };

    let btn_label = format!(" ▶ Space {} ", tr("启动游戏"));
    let btn_w = display_width(&btn_label) as u16;
    let row0 = Rect::new(inner.x, inner.y, inner.width, 1);
    if inner.width > btn_w + 10 {
        let btn_rect = Rect::new(inner.x + inner.width - btn_w, inner.y, btn_w, 1);
        app.hits.borrow_mut().push((btn_rect, HitTarget::LaunchNow));
        f.render_widget(
            Paragraph::new(Line::styled(btn_label, pill(BADGE_FG, ACCENT)).right_aligned()),
            row0,
        );
    }
    let mut title_spans = vec![Span::styled(
        clip_str(&name, inner.width.saturating_sub(btn_w + 4) as usize),
        bold(TEXT),
    )];
    if name != id {
        title_spans.push(Span::styled(format!("  ({id})"), fg(MUTED)));
    }
    if !desc_suffix.is_empty() {
        title_spans.push(Span::styled(clip_str(&desc_suffix, 28), fg(SUBTEXT)));
    }
    f.render_widget(Paragraph::new(Line::from(title_spans)), row0);

    if inner.height >= 3 {
        let col_w = (inner.width as usize / 2).saturating_sub(2);
        let java_tag = summary
            .filter(|s| s.java_major > 0)
            .map(|s| format!(" · J{}", s.java_major))
            .unwrap_or_default();
        let pack_tag = summary
            .and_then(|s| s.pack_name.as_deref())
            .map(|p| format!(" · {p}"))
            .unwrap_or_default();
        let left1 = format!("{}: {loader_detail}{java_tag}{pack_tag}", tr("加载器"));
        let right1 = format!("{}: {acc_name} · {acc_kind}", tr("账户"));
        let play_tag = app
            .instance_metas
            .get(id)
            .filter(|m| m.play_count > 0)
            .map(|m| {
                format!(
                    " · {} ({})",
                    tformat!("{}次", m.play_count),
                    crate::worlds::format_duration_hm(m.total_play_secs)
                )
            })
            .unwrap_or_default();
        let forced_tag = if summary.is_some_and(|s| s.force_isolated) {
            "*"
        } else {
            ""
        };
        let left2 = format!("{}: {mem_str}{play_tag}", tr("内存"));
        let right2 = format!(
            "{iso_str}{forced_tag} · {enabled_mods} Mod · {world_count} {}",
            tr("存档")
        );

        let r1 = Line::from(vec![
            Span::styled(pad_right(&left1, col_w), fg(l_color)),
            Span::raw("  "),
            Span::styled(clip_str(&right1, col_w), fg(SUBTEXT)),
        ]);
        let r2 = Line::from(vec![
            Span::styled(pad_right(&left2, col_w), fg(SUBTEXT)),
            Span::raw("  "),
            Span::styled(clip_str(&right2, col_w), fg(MUTED)),
        ]);
        f.render_widget(
            Paragraph::new(vec![r1, r2]),
            Rect::new(inner.x, inner.y + 1, inner.width, 2),
        );
    }
}

fn draw_workbench_subtabs(f: &mut Frame, app: &App, area: Rect) {
    let [tab_row, rule_row] =
        Layout::vertical([Constraint::Length(1), Constraint::Length(1)]).areas(area);
    let mut spans = Vec::new();
    let mut x = tab_row.x;

    for tab in WorkbenchTab::ALL {
        let label = match tab {
            WorkbenchTab::Mods if !app.mod_list.is_empty() => {
                format!(" {} ({}) ", tr(tab.label()), app.mod_list.len())
            }
            WorkbenchTab::Worlds if !app.world_list.is_empty() => {
                format!(" {} ({}) ", tr(tab.label()), app.world_list.len())
            }
            WorkbenchTab::Servers if !app.server_list.is_empty() => {
                format!(" {} ({}) ", tr(tab.label()), app.server_list.len())
            }
            _ => format!(" {} ", tr(tab.label())),
        };
        let w = display_width(&label) as u16;
        if x + w <= tab_row.x + tab_row.width {
            app.hits
                .borrow_mut()
                .push((Rect::new(x, tab_row.y, w, 1), HitTarget::WorkbenchTab(tab)));
        }
        let active = app.wb_tab == tab;
        let style = if active && app.focus == PaneFocus::Right {
            pill(BADGE_FG, ACCENT)
        } else if active {
            bold(ACCENT)
        } else {
            fg(MUTED)
        };
        spans.push(Span::styled(label, style));
        spans.push(Span::raw(" "));
        x = x.saturating_add(w + 1);
    }

    f.render_widget(Paragraph::new(Line::from(spans)), tab_row);
    f.render_widget(Paragraph::new(divider(rule_row.width)), rule_row);
}

fn draw_wb_overview(f: &mut Frame, app: &App, area: Rect, focused: bool) {
    let w = area.width.saturating_sub(3) as usize;
    let items: Vec<ListItem> = OVERVIEW_ACTIONS
        .iter()
        .enumerate()
        .map(|(idx, (icon, title, desc))| {
            let title_color = if idx == 0 {
                ACCENT
            } else if idx + 1 == OVERVIEW_ACTIONS.len() {
                DANGER
            } else {
                TEXT
            };
            let left = format!("{icon} {}", tr(title));
            let left_col = 20.min(w / 2);
            let desc_budget = w.saturating_sub(left_col + 2);
            Line::from(vec![
                Span::styled(pad_right(&left, left_col), bold(title_color)),
                Span::raw("  "),
                Span::styled(clip_str(tr(desc), desc_budget), fg(MUTED)),
            ])
            .into()
        })
        .collect();

    render_selectable_list(
        f,
        app,
        SelectList {
            area,
            pane: PaneFocus::Right,
            selected: app.wb_overview_sel,
            row_height: 1,
            focused,
            empty: &[],
        },
        items,
    );
}

fn draw_wb_settings(f: &mut Frame, app: &App, id: &str, area: Rect, focused: bool) {
    let toolbar_area = render_panel_toolbar(
        f,
        area,
        Line::styled(
            tr("实例独立覆盖参数 · 未修改项自动继承全局设置"),
            fg(SUBTEXT),
        ),
        Some(Line::styled(
            tr("S 同步其他实例键位 · Del 重置单项 · D 重置全部"),
            fg(WARN),
        )),
    );
    let w = toolbar_area.width.saturating_sub(3) as usize;
    let items: Vec<ListItem> = INSTANCE_SETTING_INDICES
        .iter()
        .map(|&idx| {
            let overridden = app.is_instance_overridden(id, idx);
            let value = app.setting_value(Some(id), idx);
            format_setting_row(idx, &value, Some(overridden), w)
        })
        .collect();

    render_selectable_list(
        f,
        app,
        SelectList {
            area: toolbar_area,
            pane: PaneFocus::Right,
            selected: app.wb_setting_sel,
            row_height: 1,
            focused,
            empty: &[],
        },
        items,
    );
}

fn draw_wb_mods(f: &mut Frame, app: &App, _id: &str, area: Rect, focused: bool) {
    let w = area.width.saturating_sub(3) as usize;
    if let Some(removed) = &app.mod_removed {
        let body = render_panel_toolbar(
            f,
            area,
            Line::styled(
                tformat!("已移出的 Mod 备份 ({})", removed.len()),
                bold(WARN),
            ),
            Some(Line::styled(tr("Enter 恢复 · Esc/L 返回列表"), fg(MUTED))),
        );
        let items = removed
            .iter()
            .map(|entry| {
                ListItem::new(Line::from(vec![
                    Span::styled("↺ ", bold(ACCENT)),
                    Span::styled(clip_str(&entry.filename, w.saturating_sub(4)), fg(TEXT)),
                ]))
            })
            .collect();
        let empty = [Line::styled(
            format!(" {}", tr("没有可恢复的 Mod 备份")),
            fg(MUTED),
        )];
        render_selectable_list(
            f,
            app,
            SelectList {
                area: body,
                pane: PaneFocus::Right,
                selected: app.mod_sel,
                row_height: 1,
                focused,
                empty: &empty,
            },
            items,
        );
    } else if let Some((project, versions)) = &app.mod_versions {
        let body = render_panel_toolbar(
            f,
            area,
            Line::from(vec![
                Span::styled(format!("{} · ", tr("选择兼容版本")), bold(INFO)),
                Span::styled(project.clone(), fg(SUBTEXT)),
            ]),
            Some(Line::styled(tr("Backspace 返回 · L 本地列表"), fg(MUTED))),
        );
        let items = versions
            .iter()
            .map(|ver| {
                let c = match ver.version_type.as_str() {
                    "release" => ACCENT,
                    "beta" => WARN,
                    _ => ORANGE,
                };
                ListItem::new(Line::from(vec![
                    Span::styled(pad_right(&ver.version_number, 18), bold(TEXT)),
                    Span::styled(pad_right(&ver.version_type, 10), fg(c)),
                    Span::styled(
                        ver.date_published.get(..10).unwrap_or("").to_owned(),
                        fg(MUTED),
                    ),
                ]))
            })
            .collect();
        let empty = [Line::styled(format!(" {}", tr("没有兼容版本")), fg(MUTED))];
        render_selectable_list(
            f,
            app,
            SelectList {
                area: body,
                pane: PaneFocus::Right,
                selected: app.mod_sel,
                row_height: 1,
                focused,
                empty: &empty,
            },
            items,
        );
    } else if let Some(search) = &app.mod_search {
        let body = render_panel_toolbar(
            f,
            area,
            Line::from(vec![
                Span::styled(format!("{} · ", app.online_source.label()), bold(ACCENT)),
                Span::styled(
                    format!(
                        "{} ({}/{})",
                        app.mod_query,
                        search.offset.saturating_add(1),
                        search.total_hits
                    ),
                    fg(TEXT),
                ),
            ]),
            Some(Line::styled(
                tr("S 切换源 · Enter 安装 · V 选版本 · N/P 翻页 · L 本地"),
                fg(MUTED),
            )),
        );
        let items = search
            .hits
            .iter()
            .map(|hit| {
                let zh_prefix = crate::mod_translations::zh_label_for_mod(&hit.slug, &hit.title)
                    .map(|z| format!("[{z}] "))
                    .unwrap_or_default();
                ListItem::new(vec![
                    Line::from(vec![
                        Span::styled(
                            clip_str(&format!("{zh_prefix}{}", hit.title), w.saturating_sub(18)),
                            bold(TEXT),
                        ),
                        Span::styled(format!("  ({})", clip_str(&hit.slug, 14)), fg(DIM)),
                    ]),
                    Line::styled(
                        format!("  {}", clip_str(&hit.description, w.saturating_sub(2))),
                        fg(MUTED),
                    ),
                ])
            })
            .collect();
        let empty = [Line::styled(
            format!(" {}", tr("没有匹配项目，按 B 修改关键词")),
            fg(MUTED),
        )];
        render_selectable_list(
            f,
            app,
            SelectList {
                area: body,
                pane: PaneFocus::Right,
                selected: app.mod_sel,
                row_height: 2,
                focused,
                empty: &empty,
            },
            items,
        );
    } else {
        let visible = app.visible_local_mods();
        let enabled = app.mod_list.iter().filter(|m| m.enabled).count();
        let left_label = if app.mod_local_query.is_empty() {
            Line::styled(
                tformat!(
                    "{enabled} 个启用 · 共 {total} 个",
                    enabled = enabled,
                    total = app.mod_list.len()
                ),
                fg(SUBTEXT),
            )
        } else {
            Line::from(vec![
                Span::styled(format!("筛选: {} ", app.mod_local_query), bold(WARN)),
                Span::styled(
                    format!("({}/{})", visible.len(), app.mod_list.len()),
                    fg(MUTED),
                ),
            ])
        };
        let body = render_panel_toolbar(
            f,
            area,
            left_label,
            Some(Line::styled(
                if app.mod_selected_files.is_empty() {
                    tformat!(
                        "[{}] E 过滤 · / 筛选 · M 多选 · F 搜索 · G 目录",
                        tr(app.mod_status_filter.label())
                    )
                } else {
                    tformat!(
                        "已选 {} 项 · Space 批量启停 · Del 移出 · Esc 取消",
                        app.mod_selected_files.len()
                    )
                },
                fg(if app.mod_selected_files.is_empty() {
                    ACCENT
                } else {
                    WARN
                }),
            )),
        );
        let items = visible
            .iter()
            .map(|entry| {
                let marked = app.mod_selected_files.contains(&entry.filename);
                let (dot, status_text, color) = if marked {
                    ("✓ ", tr("已选中"), INFO)
                } else if entry.enabled {
                    ("● ", tr("已启用"), ACCENT)
                } else {
                    ("○ ", tr("已禁用"), WARN)
                };
                let right = format!("{:>5} KB  [{status_text}]", entry.size / 1024);
                let title = match &entry.metadata {
                    Some(meta) => {
                        let zh = crate::mod_translations::zh_label_for_mod(&meta.id, &meta.name)
                            .map(|z| format!("[{z}] "))
                            .unwrap_or_default();
                        if !meta.version.is_empty() {
                            format!("{zh}{} v{} [{}]", meta.name, meta.version, meta.loader)
                        } else {
                            format!("{zh}{} [{}]", meta.name, meta.loader)
                        }
                    }
                    None => entry.filename.clone(),
                };
                let name_budget = w.saturating_sub(display_width(&right) + 4);
                let clipped = clip_str(&title, name_budget);
                let gap = w.saturating_sub(2 + display_width(&clipped) + display_width(&right));
                let sub = match &entry.metadata {
                    Some(meta) if !meta.authors.is_empty() => {
                        format!("  {} · {}", entry.filename, meta.authors.join(", "))
                    }
                    Some(meta) if !meta.description.is_empty() => {
                        format!(
                            "  {} · {}",
                            entry.filename,
                            meta.description.lines().next().unwrap_or("")
                        )
                    }
                    _ => format!("  {}", entry.filename),
                };
                ListItem::new(vec![
                    Line::from(vec![
                        Span::styled(dot, bold(color)),
                        Span::styled(clipped, fg(if entry.enabled { TEXT } else { MUTED })),
                        Span::raw(" ".repeat(gap)),
                        Span::styled(right, fg(color)),
                    ]),
                    Line::styled(clip_str(&sub, w), fg(DIM)),
                ])
            })
            .collect();
        let empty = [
            Line::styled(format!(" {}", tr("当前实例还没有安装 Mod。")), bold(TEXT)),
            Line::styled(
                format!(" • {}", tr("按 B 搜索并自动下载兼容的 Modrinth 模组")),
                fg(SUBTEXT),
            ),
            Line::styled(
                format!(" • {}", tr("按 A 从本机导入 .jar 模组文件")),
                fg(SUBTEXT),
            ),
        ];
        render_selectable_list(
            f,
            app,
            SelectList {
                area: body,
                pane: PaneFocus::Right,
                selected: app.mod_sel,
                row_height: 2,
                focused,
                empty: &empty,
            },
            items,
        );
    }
}

fn draw_wb_packs(f: &mut Frame, app: &App, area: Rect, focused: bool) {
    let w = area.width.saturating_sub(3) as usize;
    let kind_label = tr(app.pack_kind.label());
    if let Some(removed) = &app.pack_removed {
        let body = render_panel_toolbar(
            f,
            area,
            Line::styled(
                tformat!("已移出的{}备份 ({})", kind_label, removed.len()),
                bold(WARN),
            ),
            Some(Line::styled(tr("Enter 恢复 · Esc/L 返回列表"), fg(MUTED))),
        );
        let items = removed
            .iter()
            .map(|entry| {
                ListItem::new(Line::from(vec![
                    Span::styled("↺ ", bold(ACCENT)),
                    Span::styled(clip_str(&entry.filename, w.saturating_sub(4)), fg(TEXT)),
                ]))
            })
            .collect();
        let empty = [Line::styled(
            format!(" {}", tr("没有可恢复的备份")),
            fg(MUTED),
        )];
        render_selectable_list(
            f,
            app,
            SelectList {
                area: body,
                pane: PaneFocus::Right,
                selected: app.pack_sel,
                row_height: 1,
                focused,
                empty: &empty,
            },
            items,
        );
    } else if let Some(search) = &app.pack_search {
        let body = render_panel_toolbar(
            f,
            area,
            Line::from(vec![
                Span::styled(format!("Modrinth ({kind_label}) · "), bold(ACCENT)),
                Span::styled(
                    format!(
                        "{} ({}/{})",
                        app.pack_query,
                        search.offset.saturating_add(1),
                        search.total_hits
                    ),
                    fg(TEXT),
                ),
            ]),
            Some(Line::styled(
                tr("Enter 安装 · N/P 翻页 · L 返回列表"),
                fg(MUTED),
            )),
        );
        let items = search
            .hits
            .iter()
            .map(|hit| {
                let zh_prefix = crate::mod_translations::zh_label_for_mod(&hit.slug, &hit.title)
                    .map(|z| format!("[{z}] "))
                    .unwrap_or_default();
                ListItem::new(vec![
                    Line::from(vec![
                        Span::styled(
                            clip_str(&format!("{zh_prefix}{}", hit.title), w.saturating_sub(18)),
                            bold(TEXT),
                        ),
                        Span::styled(format!("  ({})", clip_str(&hit.slug, 14)), fg(DIM)),
                    ]),
                    Line::styled(
                        format!("  {}", clip_str(&hit.description, w.saturating_sub(2))),
                        fg(MUTED),
                    ),
                ])
            })
            .collect();
        let empty = [Line::styled(
            format!(" {}", tr("没有匹配项目，按 B 修改关键词")),
            fg(MUTED),
        )];
        render_selectable_list(
            f,
            app,
            SelectList {
                area: body,
                pane: PaneFocus::Right,
                selected: app.pack_sel,
                row_height: 2,
                focused,
                empty: &empty,
            },
            items,
        );
    } else {
        let body = render_panel_toolbar(
            f,
            area,
            Line::styled(
                tformat!("{} ({})", kind_label, app.pack_list.len()),
                bold(INFO),
            ),
            Some(Line::styled(
                tr("S 切换资源/光影/原理图 · A 导入 · B 搜索 · Z 备份"),
                fg(ACCENT),
            )),
        );
        let items = app
            .pack_list
            .iter()
            .map(|entry| {
                let (dot, status_text, color) = if entry.is_directory {
                    ("▪ ", tr("目录"), INFO)
                } else if entry.enabled {
                    ("● ", tr("已启用"), ACCENT)
                } else {
                    ("○ ", tr("已禁用"), WARN)
                };
                let right = if entry.is_directory {
                    format!("[{status_text}]")
                } else {
                    format!(
                        "{}  [{status_text}]",
                        crate::worlds::format_bytes(entry.size)
                    )
                };
                let name_budget = w.saturating_sub(display_width(&right) + 4);
                let clipped = clip_str(&entry.display_name, name_budget);
                let gap = w.saturating_sub(2 + display_width(&clipped) + display_width(&right));
                let desc = if !entry.description.is_empty() {
                    format!("  {}", entry.description)
                } else {
                    format!("  {}", entry.filename)
                };
                ListItem::new(vec![
                    Line::from(vec![
                        Span::styled(dot, bold(color)),
                        Span::styled(clipped, fg(if entry.enabled { TEXT } else { MUTED })),
                        Span::raw(" ".repeat(gap)),
                        Span::styled(right, fg(color)),
                    ]),
                    Line::styled(clip_str(&desc, w), fg(DIM)),
                ])
            })
            .collect();
        let empty = [
            Line::styled(
                format!(" {}", tformat!("当前实例还没有安装{}。", kind_label)),
                bold(TEXT),
            ),
            Line::styled(
                format!(" • {}", tr("按 B 搜索并下载 Modrinth 资源/光影")),
                fg(SUBTEXT),
            ),
            Line::styled(
                format!(" • {}", tr("按 A 从本机导入 .zip 压缩包")),
                fg(SUBTEXT),
            ),
        ];
        render_selectable_list(
            f,
            app,
            SelectList {
                area: body,
                pane: PaneFocus::Right,
                selected: app.pack_sel,
                row_height: 2,
                focused,
                empty: &empty,
            },
            items,
        );
    }
}

fn draw_wb_worlds(f: &mut Frame, app: &App, area: Rect, focused: bool) {
    if let Some((world_name, query, search, sel)) = &app.datapack_search {
        let body = render_panel_toolbar(
            f,
            area,
            Line::from(vec![
                Span::styled(
                    format!("{} 数据包 · ", app.online_source.label()),
                    bold(ACCENT),
                ),
                Span::styled(
                    format!(
                        "{world_name} · {query} ({}/{})",
                        search.offset.saturating_add(1),
                        search.total_hits
                    ),
                    fg(TEXT),
                ),
            ]),
            Some(Line::styled(
                tr("S 切换源 · Enter 安装 · Esc 返回"),
                fg(MUTED),
            )),
        );
        let w = body.width.saturating_sub(3) as usize;
        let items: Vec<ListItem> = search
            .hits
            .iter()
            .map(|hit| {
                ListItem::new(vec![
                    Line::styled(clip_str(&hit.title, w), bold(TEXT)),
                    Line::styled(
                        format!("  {}", clip_str(&hit.description, w.saturating_sub(2))),
                        fg(MUTED),
                    ),
                ])
            })
            .collect();
        let empty = [Line::styled(
            format!(" {}", tr("没有匹配的数据包")),
            fg(MUTED),
        )];
        render_selectable_list(
            f,
            app,
            SelectList {
                area: body,
                pane: PaneFocus::Right,
                selected: *sel,
                row_height: 2,
                focused,
                empty: &empty,
            },
            items,
        );
        return;
    }

    if let Some((world_name, dps, sel)) = &app.world_datapacks {
        let body = render_panel_toolbar(
            f,
            area,
            Line::styled(
                tformat!(
                    "数据包 · {world_name} ({})",
                    dps.len(),
                    world_name = world_name
                ),
                bold(INFO),
            ),
            Some(Line::styled(
                tr("Space 启停 · F 在线搜 · A 导入 · Del 移除 · Esc 返回"),
                fg(ACCENT),
            )),
        );
        let w = body.width.saturating_sub(3) as usize;
        let items: Vec<ListItem> = dps
            .iter()
            .map(|dp| {
                let (dot, status, color) = if dp.enabled {
                    ("● ", tr("已启用"), ACCENT)
                } else {
                    ("○ ", tr("已禁用"), WARN)
                };
                let right = format!("{}  [{status}]", crate::worlds::format_bytes(dp.size));
                let name_budget = w.saturating_sub(display_width(&right) + 4);
                let clipped = clip_str(&dp.display_name, name_budget);
                let gap = w.saturating_sub(2 + display_width(&clipped) + display_width(&right));
                ListItem::new(vec![
                    Line::from(vec![
                        Span::styled(dot, bold(color)),
                        Span::styled(clipped, fg(if dp.enabled { TEXT } else { MUTED })),
                        Span::raw(" ".repeat(gap)),
                        Span::styled(right, fg(color)),
                    ]),
                    Line::styled(clip_str(&format!("  {}", dp.filename), w), fg(DIM)),
                ])
            })
            .collect();
        let empty = [
            Line::styled(format!(" {}", tr("该存档暂无数据包。")), bold(TEXT)),
            Line::styled(
                format!(" {}", tr("按 A 或 I 导入本地数据包 .zip 文件。")),
                fg(MUTED),
            ),
        ];
        render_selectable_list(
            f,
            app,
            SelectList {
                area: body,
                pane: PaneFocus::Right,
                selected: *sel,
                row_height: 2,
                focused,
                empty: &empty,
            },
            items,
        );
        return;
    }

    let body = render_panel_toolbar(
        f,
        area,
        Line::styled(
            tformat!("共 {} 个本地存档世界", app.world_list.len()),
            fg(SUBTEXT),
        ),
        Some(Line::styled(
            tr("Space 直连 · I 详情/种子 · D 数据包 · Enter 备份 · A 导入"),
            fg(ACCENT),
        )),
    );
    let w = body.width.saturating_sub(3) as usize;
    let default_world = app
        .active_instance()
        .and_then(|id| app.config.effective(&id).ok())
        .map(|cfg| cfg.quick_play_world)
        .unwrap_or_default();
    let items = app
        .world_list
        .iter()
        .map(|world| {
            let is_default = !default_world.is_empty() && default_world == world.name;
            let action = if is_default {
                format!("★ [{}]", tr("默认进入"))
            } else {
                format!("[{}]", tr("Enter 备份"))
            };
            let name_budget = w.saturating_sub(display_width(&action) + 5);
            let clipped = clip_str(&world.name, name_budget);
            let gap = w.saturating_sub(2 + display_width(&clipped) + display_width(&action));
            let mtime = world
                .last_modified
                .map(crate::worlds::format_epoch_short)
                .unwrap_or_else(|| "-".into());
            let size = crate::worlds::format_bytes(world.size_bytes);
            let mode_str = world
                .nbt
                .as_ref()
                .map(|n| {
                    let gm = if n.hardcore {
                        "极限"
                    } else {
                        match n.game_type {
                            Some(0) => "生存",
                            Some(1) => "创造",
                            Some(2) => "冒险",
                            Some(3) => "旁观",
                            _ => "未知",
                        }
                    };
                    if n.mc_version.is_empty() {
                        format!(" · {gm}")
                    } else {
                        format!(" · {gm} · {}", n.mc_version)
                    }
                })
                .unwrap_or_default();
            let sub = format!(
                "  {mtime} · {size}{mode_str} · {} datapacks",
                world.datapacks
            );
            ListItem::new(vec![
                Line::from(vec![
                    Span::styled("▪ ", fg(INFO)),
                    Span::styled(clipped, bold(TEXT)),
                    Span::raw(" ".repeat(gap)),
                    Span::styled(action, fg(if is_default { ACCENT } else { MUTED })),
                ]),
                Line::styled(clip_str(&sub, w), fg(DIM)),
            ])
        })
        .collect();

    let empty = [
        Line::styled(format!(" {}", tr("暂无本地存档世界。")), bold(TEXT)),
        Line::styled(
            format!(
                " {}",
                tr("按 I 可从 ZIP 压缩包导入存档（不会覆盖已有世界）。")
            ),
            fg(MUTED),
        ),
    ];
    render_selectable_list(
        f,
        app,
        SelectList {
            area: body,
            pane: PaneFocus::Right,
            selected: app.world_sel,
            row_height: 2,
            focused,
            empty: &empty,
        },
        items,
    );
}

fn draw_wb_servers(f: &mut Frame, app: &App, area: Rect, focused: bool) {
    let body = render_panel_toolbar(
        f,
        area,
        Line::styled(
            tformat!("共 {} 个服务器记录", app.server_list.len()),
            fg(SUBTEXT),
        ),
        Some(Line::styled(
            tr("Space 直连 · S 局域网 · Enter 测速 · A 添加 · E 编辑 · Q 默认"),
            fg(ACCENT),
        )),
    );
    let w = body.width.saturating_sub(3) as usize;
    let default_server = app
        .active_instance()
        .and_then(|id| app.config.effective(&id).ok())
        .map(|cfg| cfg.server)
        .unwrap_or_default();
    let items = app
        .server_list
        .iter()
        .map(|entry| {
            let is_default = !default_server.is_empty() && default_server == entry.ip;
            let action = if is_default {
                format!("★ [{}]", tr("默认直连"))
            } else {
                format!("[{}]", tr("Enter 测速"))
            };
            let name_budget = w.saturating_sub(display_width(&action) + 5);
            let clipped = clip_str(&entry.name, name_budget);
            let gap = w.saturating_sub(2 + display_width(&clipped) + display_width(&action));
            let addr_display = if entry.hide_address {
                "***".to_owned()
            } else {
                entry.ip.clone()
            };
            ListItem::new(vec![
                Line::from(vec![
                    Span::styled("◈ ", fg(INFO)),
                    Span::styled(clipped, bold(TEXT)),
                    Span::raw(" ".repeat(gap)),
                    Span::styled(action, fg(if is_default { ACCENT } else { MUTED })),
                ]),
                Line::styled(clip_str(&format!("  {addr_display}"), w), fg(DIM)),
            ])
        })
        .collect();

    let empty = [
        Line::styled(format!(" {}", tr("暂无服务器记录。")), bold(TEXT)),
        Line::styled(
            format!(" {}", tr("按 A 添加服务器到当前实例的 servers.dat。")),
            fg(MUTED),
        ),
    ];
    render_selectable_list(
        f,
        app,
        SelectList {
            area: body,
            pane: PaneFocus::Right,
            selected: app.server_sel,
            row_height: 2,
            focused,
            empty: &empty,
        },
        items,
    );
}

pub(in crate::ui) fn wb_loader_rows(
    summary: Option<&crate::instance_summary_service::InstanceSummary>,
) -> Vec<crate::ui::state::WbLoaderRow> {
    use crate::instance_summary_service::LoaderKind;
    use crate::loader_catalog::InstallerKind;
    use crate::ui::state::WbLoaderRow;
    let mut rows = vec![
        WbLoaderRow::LocalOptiFine,
        WbLoaderRow::MinecraftCore,
        WbLoaderRow::Installer(InstallerKind::Forge),
        WbLoaderRow::Installer(InstallerKind::NeoForge),
        WbLoaderRow::Installer(InstallerKind::OptiFine),
        WbLoaderRow::Installer(InstallerKind::Fabric),
        WbLoaderRow::Installer(InstallerKind::Quilt),
    ];
    if let Some(s) = summary {
        if matches!(s.loader, LoaderKind::Fabric | LoaderKind::Quilt) {
            rows.push(WbLoaderRow::FabricApi);
            if s.optifine_version.is_some() {
                rows.push(WbLoaderRow::OptiFabric);
            }
        }
    }
    rows
}

pub(in crate::ui) fn loader_row_state(
    summary: Option<&crate::instance_summary_service::InstanceSummary>,
    dual_mode: bool,
    kind: crate::loader_catalog::InstallerKind,
) -> (Option<String>, Option<&'static str>) {
    use crate::instance_summary_service::LoaderKind;
    use crate::loader_catalog::InstallerKind;
    let Some(s) = summary else {
        return (None, None);
    };
    if kind == InstallerKind::OptiFine {
        if dual_mode && s.loader == LoaderKind::Vanilla && s.optifine_version.is_none() {
            return (None, None);
        }
        return (s.optifine_version.clone(), None);
    }
    if dual_mode && s.loader == LoaderKind::Vanilla {
        return (None, None);
    }
    let ver = s.loader_version.clone();
    match (s.loader, kind) {
        (LoaderKind::Vanilla, _) => (None, None),
        (LoaderKind::Fabric, InstallerKind::Fabric) => (ver, None),
        (LoaderKind::Fabric, _) => (None, Some("Fabric")),
        (LoaderKind::Quilt, InstallerKind::Quilt) => (ver, None),
        (LoaderKind::Quilt, _) => (None, Some("Quilt")),
        (LoaderKind::NeoForge, InstallerKind::NeoForge) => (ver, None),
        (LoaderKind::NeoForge, _) => (None, Some("NeoForge")),
        (LoaderKind::Forge, InstallerKind::Forge) => (ver, None),
        (LoaderKind::Forge, _) => (None, Some("Forge")),
    }
}

fn draw_wb_loaders(f: &mut Frame, app: &App, id: &str, area: Rect, focused: bool) {
    let summary = app.summaries.get(id);
    let dual_mode = app.config.dual_instance_mode;
    let is_vanilla = summary.is_none_or(|s| {
        s.loader == crate::instance_summary_service::LoaderKind::Vanilla && s.pack_name.is_none()
    });
    let mode_hint = if dual_mode && is_vanilla {
        tr("双实例分离：将保留原版并新建 Mod 实例")
    } else {
        tr("单实例共享基座：直接在此实例安装 / 更换 / 卸载（X 卸载）")
    };
    let body = render_panel_toolbar(
        f,
        area,
        Line::styled(mode_hint, fg(SUBTEXT)),
        Some(Line::styled(tr("Enter 安装/换版 · X 卸载"), fg(ACCENT))),
    );
    let w = body.width.saturating_sub(3) as usize;
    let mc_ver = summary
        .map(|s| s.mc_version.as_str())
        .filter(|v| !v.is_empty())
        .unwrap_or(id);
    let base_ready = app
        .config
        .root()
        .ok()
        .is_some_and(|r| crate::base_store_service::base_jar_path(&r, mc_ver).is_file());

    let mut items = vec![
        ListItem::new(vec![
            Line::styled(
                format!("+ {}", tr("从本地文件安装 / 升级 (OptiFine .jar)")),
                bold(ACCENT),
            ),
            Line::styled(
                format!(
                    "  {}",
                    tr("选择本机已下载的 OptiFine 安装包进行独立安装或 Forge 混装")
                ),
                fg(MUTED),
            ),
        ]),
        ListItem::new(vec![
            Line::from(vec![
                Span::styled("■ Minecraft  ", bold(TEXT)),
                Span::styled(mc_ver.to_owned(), bold(INFO)),
            ]),
            Line::styled(
                format!(
                    "  {}",
                    if base_ready {
                        tr("共享原版父基座已就绪 · Enter 检查并修复核心文件")
                    } else {
                        tr("Enter 校验并补全原版核心文件")
                    }
                ),
                fg(MUTED),
            ),
        ]),
    ];

    for kind in [
        crate::loader_catalog::InstallerKind::Forge,
        crate::loader_catalog::InstallerKind::NeoForge,
        crate::loader_catalog::InstallerKind::OptiFine,
        crate::loader_catalog::InstallerKind::Fabric,
        crate::loader_catalog::InstallerKind::Quilt,
    ] {
        let name = kind.name();
        let (_, color) = loader_badge(name);
        let (installed, incompatible) = loader_row_state(summary, dual_mode, kind);
        let (line1, line2) = if let Some(ver) = installed {
            let right = format!("[{}]", tr("Enter 更换 · X 卸载"));
            let left = format!("◆ {name}  {ver}");
            let gap = w.saturating_sub(display_width(&left) + display_width(&right));
            (
                Line::from(vec![
                    Span::styled(left, bold(color)),
                    Span::raw(" ".repeat(gap)),
                    Span::styled(right, fg(ACCENT)),
                ]),
                Line::styled(format!("  {}", tr("当前实例已安装此组件")), fg(SUBTEXT)),
            )
        } else if let Some(conflict) = incompatible {
            (
                Line::from(vec![
                    Span::styled(format!("▪ {name}  "), fg(DIM)),
                    Span::styled(
                        tformat!("与 {conflict} 不兼容", conflict = conflict),
                        fg(DIM),
                    ),
                ]),
                Line::styled(
                    format!(
                        "  {}",
                        tr("请先按 X 卸载当前加载器，或在全局设置开启双实例分离模式")
                    ),
                    fg(DIM),
                ),
            )
        } else {
            (
                Line::styled(format!("◈ {name}"), bold(color)),
                Line::styled(format!("  {}", tr("Enter 选择版本并安装")), fg(MUTED)),
            )
        };
        items.push(ListItem::new(vec![line1, line2]));
    }

    if let Some(s) = summary {
        if matches!(
            s.loader,
            crate::instance_summary_service::LoaderKind::Fabric
                | crate::instance_summary_service::LoaderKind::Quilt
        ) {
            let api_name = if s.loader == crate::instance_summary_service::LoaderKind::Quilt {
                "QSL / QFAPI"
            } else {
                "Fabric API"
            };
            let (l1, l2) = if let Some(ver) = &s.fabric_api_version {
                (
                    Line::from(vec![Span::styled(
                        format!("◆ {api_name}  {ver}"),
                        bold(ACCENT),
                    )]),
                    Line::styled(
                        format!("  {}", tr("核心前置已就绪 · Enter 更新 · X 卸载")),
                        fg(SUBTEXT),
                    ),
                )
            } else {
                (
                    Line::styled(format!("◈ {api_name}  [未安装]"), bold(WARN)),
                    Line::styled(
                        format!(
                            "  {}",
                            tr("⚠ 强烈建议安装：绝大多数模组运行必需前置 (Enter 一键安装)")
                        ),
                        fg(WARN),
                    ),
                )
            };
            items.push(ListItem::new(vec![l1, l2]));

            if s.optifine_version.is_some() {
                let (o1, o2) = if let Some(ver) = &s.optifabric_version {
                    (
                        Line::styled(format!("◆ OptiFabric  {ver}"), bold(INFO)),
                        Line::styled(
                            format!("  {}", tr("OptiFine 桥接模组已就绪 · Enter 更新 · X 卸载")),
                            fg(SUBTEXT),
                        ),
                    )
                } else {
                    (
                        Line::styled("◈ OptiFabric  [未安装]", bold(WARN)),
                        Line::styled(
                            format!(
                                "  {}",
                                tr("⚠ 必须安装：否则 OptiFine 在 Fabric 下不会生效 (Enter 一键安装)")
                            ),
                            fg(WARN),
                        ),
                    )
                };
                items.push(ListItem::new(vec![o1, o2]));
            }
        }
    }

    render_selectable_list(
        f,
        app,
        SelectList {
            area: body,
            pane: PaneFocus::Right,
            selected: app.wb_loader_sel,
            row_height: 2,
            focused,
            empty: &[],
        },
        items,
    );
}

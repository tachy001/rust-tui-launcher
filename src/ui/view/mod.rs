//! Pure view layer for the TUI Launcher.
mod modals;
mod pages;
mod play;
pub(in crate::ui) use play::loader_row_state;

use super::{
    state::{HitTarget, PaneFocus, PrimaryPage, WorkbenchTab},
    theme::{
        bold, clip_str, display_width, fg, key_chips, pill, progress_bar, row_highlight, ACCENT,
        BAR_BG, BORDER, BORDER_SUBTLE, CANVAS_BG, CARD_BG, DANGER, DIM, INFO, MUTED, SUBTEXT, TEXT,
        WARN,
    },
    App,
};
use crate::{accounts::AccountKind, localization::tr};
use ratatui::{
    layout::{Constraint, Layout, Rect},
    style::{Color, Style},
    text::{Line, Span, Text},
    widgets::{Block, BorderType, Borders, List, ListItem, ListState, Padding, Paragraph, Wrap},
    Frame,
};
use std::time::Duration;

pub(super) trait AccountExt {
    fn active_summary(&self, fallback_user: &str) -> (String, &'static str, bool);
}

impl AccountExt for crate::accounts::Accounts {
    fn active_summary(&self, fallback_user: &str) -> (String, &'static str, bool) {
        if let Some(acc) = self.active() {
            match acc.kind {
                AccountKind::Microsoft => (acc.name.clone(), tr("正版"), true),
                AccountKind::AuthlibInjector => (acc.name.clone(), tr("外置"), false),
                AccountKind::Offline => (acc.name.clone(), tr("离线"), false),
            }
        } else {
            (fallback_user.to_owned(), tr("离线"), false)
        }
    }
}

pub(super) fn instance_display(app: &App, id: &str) -> String {
    app.names.get(id).cloned().unwrap_or_else(|| id.to_owned())
}

pub(super) fn log_line_color(line: &str) -> Color {
    let lower = line.to_ascii_lowercase();
    if line.contains("失败")
        || line.contains("错误")
        || lower.contains("error")
        || lower.contains("fail")
    {
        DANGER
    } else if line.contains("警告") || lower.contains("warn") {
        WARN
    } else if line.contains("完成") || line.contains("已就绪") || line.contains("已保存") {
        ACCENT
    } else {
        TEXT
    }
}

pub(super) fn progress_ratio(app: &App) -> (f64, bool) {
    let (_, done, total) = &app.progress;
    if let Some((transfer, _)) = &app.transfer {
        match transfer.total.filter(|t| *t > 0) {
            Some(t) => ((transfer.done as f64 / t as f64).clamp(0.0, 1.0), true),
            None => (0.0, false),
        }
    } else if *total == 0 {
        (0.0, false)
    } else {
        ((*done as f64 / *total as f64).clamp(0.0, 1.0), true)
    }
}

pub(super) fn progress_detail(app: &App) -> String {
    let (label, done, total) = &app.progress;
    if let Some((transfer, updated)) = &app.transfer {
        if !app.paused && updated.elapsed() > Duration::from_secs(3) {
            tformat!("{} · 等待数据或校验中", transfer.label)
        } else {
            transfer.display(app.paused)
        }
    } else if *total > 0 {
        format!("{label} ({done}/{total})")
    } else {
        label.clone()
    }
}

pub(super) fn draw(f: &mut Frame, app: &App) {
    crate::localization::set(&app.config.language);
    app.hits.borrow_mut().clear();

    let area = f.area();
    f.render_widget(
        Block::default().style(Style::default().bg(CANVAS_BG).fg(TEXT)),
        area,
    );

    if area.width < 48 || area.height < 16 {
        f.render_widget(
            Paragraph::new(tr("请将终端调整至至少 48 × 16\nQ 空闲时退出"))
                .style(fg(ACCENT))
                .wrap(Wrap { trim: false }),
            area,
        );
        return;
    }

    let outer = Rect {
        x: area.x + 1,
        y: area.y,
        width: area.width.saturating_sub(2),
        height: area.height,
    };

    let top_h = if outer.height >= 22 { 3 } else { 1 };
    let dock_h = if outer.height >= 22 { 4 } else { 2 };
    let [top_area, body_area, dock_area] = Layout::vertical([
        Constraint::Length(top_h),
        Constraint::Min(8),
        Constraint::Length(dock_h),
    ])
    .areas(outer);

    draw_top_bar(f, app, top_area);
    match app.page {
        PrimaryPage::Play => play::draw_play(f, app, body_area),
        PrimaryPage::Downloads => pages::draw_downloads(f, app, body_area),
        PrimaryPage::Accounts => pages::draw_accounts(f, app, body_area),
        PrimaryPage::Settings => pages::draw_settings(f, app, body_area),
        PrimaryPage::Logs => pages::draw_logs(f, app, body_area),
    }
    draw_bottom_dock(f, app, dock_area);
    modals::draw_modals(f, app, area);
}

fn draw_top_bar(f: &mut Frame, app: &App, area: Rect) {
    let inner = if area.height >= 3 {
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(fg(BORDER))
            .style(Style::default().bg(BAR_BG).fg(TEXT));
        let inner = block.inner(area);
        f.render_widget(block, area);
        inner
    } else {
        f.render_widget(Block::default().style(Style::default().bg(BAR_BG)), area);
        area
    };

    let compact = inner.width < 104;
    let brand = if compact {
        " ◆ TUI-MC ".to_owned()
    } else {
        format!(" ◆ TUI-MC v{}  ", env!("CARGO_PKG_VERSION"))
    };
    let mut x_cursor = inner.x + display_width(&brand) as u16;
    let mut left_spans = vec![Span::styled(" ◆ TUI-MC ", bold(ACCENT))];
    if !compact {
        left_spans.push(Span::styled(
            format!("v{}  ", env!("CARGO_PKG_VERSION")),
            fg(DIM),
        ));
    }

    for page in PrimaryPage::ALL {
        let num = page.index() + 1;
        let name = tr(if compact {
            page.short_label()
        } else {
            page.label()
        });
        let tab_text = format!(" {num} {name} ");
        let w = display_width(&tab_text) as u16;
        if x_cursor + w <= inner.x + inner.width {
            app.hits
                .borrow_mut()
                .push((Rect::new(x_cursor, inner.y, w, 1), HitTarget::Page(page)));
        }
        if app.page == page {
            left_spans.push(Span::styled(tab_text, pill(CANVAS_BG, ACCENT)));
        } else {
            left_spans.push(Span::styled(format!(" {num} "), bold(ACCENT).bg(CARD_BG)));
            left_spans.push(Span::styled(format!("{name} "), fg(SUBTEXT).bg(CARD_BG)));
        }
        left_spans.push(Span::raw(" "));
        x_cursor = x_cursor.saturating_add(w + 1);
    }

    let left_line = Line::from(left_spans);
    let avail_right = inner.width.saturating_sub(left_line.width() as u16 + 1) as usize;

    let (acc_name, acc_kind, is_ms) = app.accounts.active_summary(&app.config.username);
    let mut acc_spans = vec![
        Span::styled(" ● ", bold(if is_ms { INFO } else { ACCENT })),
        Span::styled(clip_str(&acc_name, 14), bold(TEXT)),
        Span::styled(format!(" ({acc_kind}) "), fg(MUTED)),
    ];
    if !app.running_games.is_empty() {
        acc_spans.push(Span::styled(
            format!("[▸ 运行中:{}] ", app.running_games.len()),
            bold(ACCENT),
        ));
    }
    if let Some(id) = app.active_instance() {
        let inst_name = clip_str(&instance_display(app, &id), 16);
        let mut full_spans = acc_spans.clone();
        full_spans.pop();
        full_spans.push(Span::styled(format!(" ({acc_kind})"), fg(MUTED)));
        full_spans.push(Span::styled("  ▪ ", fg(INFO)));
        full_spans.push(Span::styled(format!("{inst_name} "), fg(SUBTEXT)));
        let full_line = Line::from(full_spans);
        if full_line.width() <= avail_right {
            f.render_widget(Paragraph::new(full_line.right_aligned()), inner);
            f.render_widget(Paragraph::new(left_line), inner);
            return;
        }
    }
    let acc_line = Line::from(std::mem::take(&mut acc_spans));
    if acc_line.width() <= avail_right {
        f.render_widget(Paragraph::new(acc_line.right_aligned()), inner);
    }
    f.render_widget(Paragraph::new(left_line), inner);
}

pub(super) struct SelectList<'a> {
    pub area: Rect,
    pub pane: PaneFocus,
    pub selected: usize,
    pub row_height: u16,
    pub focused: bool,
    pub empty: &'a [Line<'static>],
}

pub(super) fn render_selectable_list(
    f: &mut Frame,
    app: &App,
    spec: SelectList<'_>,
    items: Vec<ListItem<'static>>,
) {
    if items.is_empty() {
        app.hits
            .borrow_mut()
            .push((spec.area, HitTarget::FocusPane(spec.pane)));
        let mut padded = vec![Line::raw("")];
        padded.extend_from_slice(spec.empty);
        f.render_widget(
            Paragraph::new(Text::from(padded)).wrap(Wrap { trim: false }),
            spec.area,
        );
        return;
    }
    let count = items.len();
    let sel = spec.selected.min(count - 1);
    let mut state = ListState::default().with_selected(Some(sel));
    f.render_stateful_widget(
        List::new(items)
            .highlight_style(row_highlight(spec.focused))
            .highlight_symbol(if spec.focused { "▸ " } else { "  " }),
        spec.area,
        &mut state,
    );
    app.hits.borrow_mut().push((
        spec.area,
        HitTarget::ListArea {
            pane: spec.pane,
            offset: state.offset(),
            row_height: spec.row_height,
            count,
        },
    ));
}

fn draw_bottom_dock(f: &mut Frame, app: &App, area: Rect) {
    let inner = if area.height >= 4 {
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(fg(BORDER_SUBTLE))
            .style(Style::default().bg(BAR_BG).fg(TEXT))
            .padding(Padding::horizontal(1));
        let inner = block.inner(area);
        f.render_widget(block, area);
        inner
    } else {
        f.render_widget(Block::default().style(Style::default().bg(BAR_BG)), area);
        area
    };

    let [status_row, keys_row] =
        Layout::vertical([Constraint::Length(1), Constraint::Length(1)]).areas(inner);

    if app.task.is_some() {
        app.hits
            .borrow_mut()
            .push((status_row, HitTarget::TaskTogglePopup));
        let (ratio, known) = progress_ratio(app);
        let (state_txt, state_col) = if app.control.cancelled() {
            (tr("正在取消"), WARN)
        } else if app.paused {
            (tr("已暂停"), WARN)
        } else {
            (tr("进行中"), INFO)
        };
        let bar_w = (status_row.width as usize / 5).clamp(10, 26);
        let mut spans = vec![
            Span::styled("◐ ", bold(state_col)),
            Span::styled(state_txt, bold(state_col)),
            Span::raw("  "),
        ];
        spans.extend(progress_bar(ratio, bar_w, ACCENT));
        if known {
            spans.push(Span::styled(
                format!(" {:>3.0}% ", ratio * 100.0),
                bold(TEXT),
            ));
        } else {
            spans.push(Span::raw(" "));
        }
        spans.push(Span::styled(
            clip_str(&progress_detail(app), status_row.width as usize / 2),
            fg(SUBTEXT),
        ));
        f.render_widget(Paragraph::new(Line::from(spans)), status_row);
    } else {
        let latest = app
            .logs
            .back()
            .map(String::as_str)
            .unwrap_or(tr("选择实例按 Space 立即启动，Enter 打开右侧工作台"));
        let dir_hint = Line::styled(
            format!(
                "{} ",
                clip_str(&app.config.game_dir.display().to_string(), 28)
            ),
            fg(DIM),
        );
        let left = Line::from(vec![
            Span::styled("● ", bold(ACCENT)),
            Span::styled(tr("就绪"), bold(ACCENT)),
            Span::styled("  │  ", fg(DIM)),
            Span::styled(
                clip_str(latest, status_row.width.saturating_sub(36) as usize),
                fg(log_line_color(latest)),
            ),
        ]);
        if left.width() + dir_hint.width() + 2 <= status_row.width as usize {
            f.render_widget(Paragraph::new(dir_hint.right_aligned()), status_row);
        }
        f.render_widget(Paragraph::new(left), status_row);
    }

    let context = context_hints(app);
    let left_keys = Line::from(key_chips(&context));

    let mut global = Vec::new();
    if app.task.is_some() {
        global.push(("F6", tr("任务")));
        global.push(("C", tr("取消")));
    }
    global.push(("Tab", tr("切页")));
    global.push(("F1", tr("帮助")));
    global.push(("Q", tr("退出")));
    let right_keys = Line::from(key_chips(&global));

    if left_keys.width() + right_keys.width() + 3 <= keys_row.width as usize {
        f.render_widget(Paragraph::new(right_keys.right_aligned()), keys_row);
    }
    f.render_widget(Paragraph::new(left_keys), keys_row);
}

fn context_hints(app: &App) -> Vec<(&'static str, &'static str)> {
    match (app.page, app.focus) {
        (PrimaryPage::Play, PaneFocus::Left) => vec![
            ("Space", tr("启动")),
            ("Enter/→", tr("工作台")),
            ("/", tr("搜索")),
            ("O", tr("设置")),
            ("M", tr("Mod")),
            ("R", tr("刷新")),
        ],
        (PrimaryPage::Play, PaneFocus::Right) => match app.wb_tab {
            WorkbenchTab::Overview => vec![
                ("Enter", tr("执行")),
                ("Space", tr("启动")),
                ("←→", tr("子页")),
                ("Esc", tr("返回列表")),
            ],
            WorkbenchTab::Settings => vec![
                ("Enter", tr("编辑")),
                ("Del", tr("重置单项")),
                ("D", tr("重置全部")),
                ("V", tr("选Java")),
                ("Esc", tr("返回")),
            ],
            WorkbenchTab::Mods => vec![
                ("Enter", tr("启停/安装")),
                ("/", tr("筛选")),
                ("I", tr("详情")),
                ("A", tr("导入")),
                ("B", tr("在线搜索")),
                ("Z", tr("备份")),
                ("C", tr("检查")),
            ],
            WorkbenchTab::Packs => vec![
                ("S", tr("切换资源/光影")),
                ("Enter", tr("启停/安装")),
                ("A", tr("导入")),
                ("B", tr("搜索")),
                ("Z", tr("备份")),
            ],
            WorkbenchTab::Worlds => vec![
                ("Space", tr("直连游玩")),
                ("Enter", tr("备份")),
                ("I", tr("导入世界")),
                ("Q", tr("设为默认")),
            ],
            WorkbenchTab::Servers => vec![
                ("Space", tr("直连")),
                ("Enter", tr("测速")),
                ("A", tr("添加")),
                ("E", tr("编辑")),
                ("Q", tr("默认")),
            ],
            WorkbenchTab::Loaders => vec![
                ("Enter", tr("选择版本")),
                ("←→", tr("子页")),
                ("Esc", tr("返回")),
            ],
        },
        (PrimaryPage::Downloads, PaneFocus::Left) => vec![
            ("Enter", tr("安装原版")),
            ("→", tr("加载器安装")),
            ("R", tr("获取列表")),
            ("S", tr("快照")),
            ("/", tr("搜索")),
            ("I", tr("导入整合包")),
        ],
        (PrimaryPage::Downloads, PaneFocus::Right) => vec![
            ("Enter", tr("执行安装")),
            ("←/Esc", tr("返回版本列表")),
            ("R", tr("刷新目录")),
        ],
        (PrimaryPage::Accounts, _) => vec![
            ("Enter", tr("切换")),
            ("A", tr("微软登录")),
            ("M", tr("设备码")),
            ("N", tr("添加离线")),
            ("D", tr("移除")),
        ],
        (PrimaryPage::Settings, PaneFocus::Left) => vec![
            ("↑↓", tr("选择分类")),
            ("Enter/→", tr("编辑右侧")),
            ("V", tr("检测 Java")),
        ],
        (PrimaryPage::Settings, PaneFocus::Right) => vec![
            ("Enter", tr("编辑/恢复")),
            ("Space", tr("快捷切换")),
            ("Del", tr("彻底删除")),
            ("←/Esc", tr("返回分类")),
        ],
        (PrimaryPage::Logs, _) => vec![
            ("↑↓", tr("滚动")),
            ("PgUp/PgDn", tr("翻页")),
            ("←→", tr("横向平移")),
            ("End", tr("最新")),
        ],
    }
}

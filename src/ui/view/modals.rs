use super::{instance_display, progress_detail, progress_ratio};
use crate::{
    localization::tr,
    ui::{
        editor::{EditKind, Editor},
        state::{ConfirmModal, HitTarget, ModalAction, SETTINGS},
        theme::{
            bold, centered_rect, clip_str, display_width, fg, key_chips, pad_right, render_modal,
            row_highlight, ACCENT, DANGER, DIM, INFO, MUTED, SUBTEXT, TEXT, WARN,
        },
        App,
    },
};
use ratatui::{
    layout::{Constraint, Layout, Rect},
    style::Style,
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Gauge, List, ListItem, ListState, Paragraph, Wrap},
    Frame,
};

fn modal_footer(items: &[(&str, &str)]) -> Line<'static> {
    let mut spans = key_chips(items);
    spans.push(Span::raw(" "));
    Line::from(spans)
}

fn register_modal_footer_hits(
    app: &App,
    area: Rect,
    size: (u16, u16),
    buttons: &[(&str, &str, ModalAction)],
) {
    let modal = centered_rect(area, size.0, size.1);
    if modal.height < 2 || modal.width < 4 {
        return;
    }
    let y = modal.y + modal.height - 1;
    let mut total_w = 1usize;
    for (i, (k, l, _)) in buttons.iter().enumerate() {
        if i > 0 {
            total_w += 2;
        }
        total_w += display_width(k) + 3 + display_width(l);
    }
    let mut x = modal.x + modal.width.saturating_sub(total_w as u16 + 1);
    for (i, (k, l, action)) in buttons.iter().enumerate() {
        if i > 0 {
            x = x.saturating_add(2);
        }
        let w = (display_width(k) + 3 + display_width(l)) as u16;
        app.hits
            .borrow_mut()
            .push((Rect::new(x, y, w, 1), HitTarget::ModalBtn(*action)));
        x = x.saturating_add(w);
    }
}

pub(super) fn draw_modals(f: &mut Frame, app: &App, area: Rect) {
    if let Some(crash) = &app.crash_modal {
        let inner = render_modal(
            f,
            area,
            (88, 22),
            format!("{} · {}", tr("游戏异常退出诊断"), crash.instance),
            DANGER,
            Some(modal_footer(&[
                ("Y", tr("复制诊断报告")),
                ("L", tr("查看日志")),
                ("Esc", tr("关闭")),
            ])),
        );
        let lines: Vec<Line<'static>> = crash
            .summary
            .lines()
            .skip(crash.scroll as usize)
            .map(|l| Line::styled(l.to_owned(), fg(TEXT)))
            .collect();
        f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
        return;
    }

    if let Some(gallery) = &app.screenshot_gallery {
        let inner = render_modal(
            f,
            area,
            (94, 24),
            tformat!(
                "截图画廊与真彩色预览 · {} ({})",
                gallery.instance,
                gallery.entries.len()
            ),
            INFO,
            Some(modal_footer(&[
                ("↑↓", tr("切换")),
                ("Enter/O", tr("系统打开")),
                ("G", tr("打开目录")),
                ("Del", tr("移出")),
                ("Esc", tr("关闭")),
            ])),
        );
        if gallery.entries.is_empty() {
            f.render_widget(
                Paragraph::new(vec![
                    Line::raw(""),
                    Line::styled(
                        format!(" {}", tr("当前实例还没有任何截图 (.png)。")),
                        fg(MUTED),
                    ),
                ]),
                inner,
            );
            return;
        }
        let [left_r, right_r] =
            Layout::horizontal([Constraint::Length(38), Constraint::Min(20)]).areas(inner);
        let lw = left_r.width.saturating_sub(3) as usize;
        let items: Vec<ListItem> = gallery
            .entries
            .iter()
            .map(|e| {
                let dim = e
                    .dimensions
                    .map(|(w, h)| format!("{w}x{h}"))
                    .unwrap_or_else(|| "-".into());
                ListItem::new(vec![
                    Line::styled(clip_str(&e.filename, lw), bold(TEXT)),
                    Line::styled(
                        format!("  {dim} · {}", crate::worlds::format_bytes(e.size)),
                        fg(MUTED),
                    ),
                ])
            })
            .collect();
        let count = items.len();
        let mut state = ListState::default().with_selected(Some(gallery.selected.min(count - 1)));
        f.render_stateful_widget(
            List::new(items)
                .highlight_style(row_highlight(true))
                .highlight_symbol("▍ "),
            left_r,
            &mut state,
        );
        app.hits.borrow_mut().push((
            left_r,
            HitTarget::ModalItem {
                offset: state.offset(),
                count,
            },
        ));
        let preview_block = Block::default()
            .borders(Borders::LEFT)
            .border_style(fg(DIM));
        let preview_in = preview_block.inner(right_r);
        f.render_widget(preview_block, right_r);
        if !gallery.preview_lines.is_empty() {
            f.render_widget(Paragraph::new(gallery.preview_lines.clone()), preview_in);
        } else {
            f.render_widget(
                Paragraph::new(Line::styled(tr("无法解码此 PNG 截图"), fg(WARN))),
                preview_in,
            );
        }
        return;
    }

    if let Some((world_name, nbt)) = &app.world_info_modal {
        let inner = render_modal(
            f,
            area,
            (72, 18),
            tformat!(
                "存档 level.dat 详情 · {world_name}",
                world_name = world_name
            ),
            INFO,
            Some(modal_footer(&[
                ("Y", tr("复制种子")),
                ("D", tr("数据包")),
                ("Esc", tr("关闭")),
            ])),
        );
        let lines: Vec<Line<'static>> = nbt
            .format_details(world_name)
            .lines()
            .map(|l| Line::styled(l.to_owned(), fg(TEXT)))
            .collect();
        f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
        return;
    }

    if let Some((candidates, sel)) = &app.options_sync_picker {
        let inner = render_modal(
            f,
            area,
            (66, 16),
            tr("从其他实例同步键位与画质 (options.txt)"),
            INFO,
            Some(modal_footer(&[
                ("↑↓", tr("选择")),
                ("Enter", tr("同步")),
                ("Esc", tr("取消")),
            ])),
        );
        let items: Vec<ListItem> = candidates
            .iter()
            .map(|id| ListItem::new(Line::styled(id.clone(), fg(TEXT))))
            .collect();
        let count = items.len();
        let mut state = ListState::default().with_selected((count > 0).then_some(*sel));
        f.render_stateful_widget(
            List::new(items)
                .highlight_style(row_highlight(true))
                .highlight_symbol("▸ "),
            inner,
            &mut state,
        );
        app.hits.borrow_mut().push((
            inner,
            HitTarget::ModalItem {
                offset: state.offset(),
                count,
            },
        ));
        register_modal_footer_hits(
            app,
            area,
            (66, 16),
            &[("Esc", tr("取消"), ModalAction::CloseModal)],
        );
    }

    if let Some((worlds, sel)) = &app.lan_worlds_modal {
        let inner = render_modal(
            f,
            area,
            (74, 16),
            tr("发现的局域网联机房间"),
            ACCENT,
            Some(modal_footer(&[
                ("Enter", tr("直连游玩")),
                ("A", tr("加入服务器列表")),
                ("Esc", tr("关闭")),
            ])),
        );
        let items: Vec<ListItem> = worlds
            .iter()
            .map(|w| {
                ListItem::new(Line::from(vec![
                    Span::styled(format!("{}:{}  ", w.host, w.port), bold(INFO)),
                    Span::styled(w.motd.clone(), fg(TEXT)),
                ]))
            })
            .collect();
        let count = items.len();
        let mut state = ListState::default().with_selected((count > 0).then_some(*sel));
        f.render_stateful_widget(
            List::new(items)
                .highlight_style(row_highlight(true))
                .highlight_symbol("▸ "),
            inner,
            &mut state,
        );
        app.hits.borrow_mut().push((
            inner,
            HitTarget::ModalItem {
                offset: state.offset(),
                count,
            },
        ));
        register_modal_footer_hits(
            app,
            area,
            (74, 16),
            &[("Esc", tr("关闭"), ModalAction::CloseModal)],
        );
    }

    if let Some(selected) = app.ygg_server_picker {
        let presets = crate::yggdrasil_service::PRESET_AUTH_SERVERS;
        let inner = render_modal(
            f,
            area,
            (78, 16),
            tr("选择外置登录服务器 (Authlib-Injector)"),
            INFO,
            Some(modal_footer(&[
                ("↑↓", tr("选择")),
                ("Enter", tr("连接")),
                ("Esc", tr("取消")),
            ])),
        );
        let w = inner.width.saturating_sub(3) as usize;
        let mut items: Vec<ListItem> = presets
            .iter()
            .map(|p| {
                ListItem::new(vec![
                    Line::from(vec![
                        Span::styled(format!("◈ {}  ", p.name), bold(ACCENT)),
                        Span::styled(clip_str(p.url, w.saturating_sub(18)), fg(SUBTEXT)),
                    ]),
                    Line::styled(
                        format!("  {}", clip_str(p.description, w.saturating_sub(2))),
                        fg(MUTED),
                    ),
                ])
            })
            .collect();
        items.push(ListItem::new(vec![
            Line::styled(
                format!("✎ {}", tr("自定义 Yggdrasil 服务器地址…")),
                bold(WARN),
            ),
            Line::styled(
                format!("  {}", tr("手动输入皮肤站根地址或 API 地址")),
                fg(MUTED),
            ),
        ]));
        let count = items.len();
        let mut state = ListState::default().with_selected(Some(selected.min(count - 1)));
        f.render_stateful_widget(
            List::new(items)
                .highlight_style(row_highlight(true))
                .highlight_symbol("▍ "),
            inner,
            &mut state,
        );
        app.hits.borrow_mut().push((
            inner,
            HitTarget::ModalItem {
                offset: state.offset(),
                count,
            },
        ));
        register_modal_footer_hits(
            app,
            area,
            (78, 16),
            &[("Esc", tr("取消"), ModalAction::CloseModal)],
        );
    }

    if let Some((_, _, _, profiles, sel)) = &app.ygg_profiles_modal {
        let inner = render_modal(
            f,
            area,
            (60, 14),
            tr("选择外置登录角色"),
            INFO,
            Some(modal_footer(&[
                ("↑↓", tr("选择")),
                ("Enter", tr("确认")),
                ("Esc", tr("取消")),
            ])),
        );
        let items: Vec<ListItem> = profiles
            .iter()
            .map(|p| ListItem::new(Line::styled(p.name.clone(), bold(TEXT))))
            .collect();
        let count = items.len();
        let mut state = ListState::default().with_selected((count > 0).then_some(*sel));
        f.render_stateful_widget(
            List::new(items)
                .highlight_style(row_highlight(true))
                .highlight_symbol("▸ "),
            inner,
            &mut state,
        );
        app.hits.borrow_mut().push((
            inner,
            HitTarget::ModalItem {
                offset: state.offset(),
                count,
            },
        ));
        register_modal_footer_hits(
            app,
            area,
            (60, 14),
            &[("Esc", tr("取消"), ModalAction::CloseModal)],
        );
    }

    if let Some(picker) = &app.file_picker {
        let inner = render_modal(
            f,
            area,
            (86, 22),
            tr(picker.purpose.title()),
            INFO,
            Some(modal_footer(&[
                ("Enter", tr("选择/进入")),
                ("Backspace", tr("上级")),
                ("Tab", tr("切换目录")),
                ("Ctrl+E", tr("手输路径")),
                ("Esc", tr("取消")),
            ])),
        );
        let [head_r, list_r] =
            Layout::vertical([Constraint::Length(2), Constraint::Min(3)]).areas(inner);
        let bm_spans: Vec<Span<'static>> = picker
            .bookmarks
            .iter()
            .flat_map(|(name, p)| {
                let active = p == &picker.current_dir;
                vec![
                    Span::styled(
                        format!("[{}]", tr(name)),
                        if active { bold(ACCENT) } else { fg(MUTED) },
                    ),
                    Span::raw(" "),
                ]
            })
            .collect();
        f.render_widget(
            Paragraph::new(vec![
                Line::from(bm_spans),
                Line::styled(
                    format!(
                        "{}{}",
                        clip_str(&picker.current_dir.display().to_string(), 64),
                        if picker.filter.is_empty() {
                            String::new()
                        } else {
                            format!("  [筛选: {}]", picker.filter)
                        }
                    ),
                    fg(SUBTEXT),
                ),
            ]),
            head_r,
        );
        let items: Vec<ListItem> = picker
            .visible_entries()
            .into_iter()
            .map(|e| {
                if e.is_dir {
                    ListItem::new(Line::styled(format!("📁 {}/", e.name), bold(INFO)))
                } else {
                    ListItem::new(Line::styled(
                        format!("📄 {}  ({})", e.name, crate::worlds::format_bytes(e.size)),
                        fg(TEXT),
                    ))
                }
            })
            .collect();
        let count = items.len();
        let mut state = ListState::default()
            .with_selected((count > 0).then_some(picker.selected.min(count - 1)));
        f.render_stateful_widget(
            List::new(items)
                .highlight_style(row_highlight(true))
                .highlight_symbol("▸ "),
            list_r,
            &mut state,
        );
        return;
    }

    if let Some((sel, _)) = &app.jvm_preset_picker {
        let inner = render_modal(
            f,
            area,
            (82, 16),
            tr("选择 JVM 优化预设"),
            INFO,
            Some(modal_footer(&[
                ("↑↓", tr("选择")),
                ("Enter", tr("应用")),
                ("T", tr("测速对比")),
                ("Esc", tr("取消")),
            ])),
        );
        let w = inner.width.saturating_sub(3) as usize;
        let items: Vec<ListItem> = crate::jvm_preset_service::PRESETS
            .iter()
            .map(|p| {
                ListItem::new(vec![
                    Line::styled(format!("{} (Java {}+)", tr(p.name), p.min_java), bold(TEXT)),
                    Line::styled(
                        format!("  {}", clip_str(tr(p.summary), w.saturating_sub(2))),
                        fg(MUTED),
                    ),
                ])
            })
            .collect();
        let count = items.len();
        let mut state = ListState::default().with_selected(Some(*sel));
        f.render_stateful_widget(
            List::new(items)
                .highlight_style(row_highlight(true))
                .highlight_symbol("▸ "),
            inner,
            &mut state,
        );
        app.hits.borrow_mut().push((
            inner,
            HitTarget::ModalItem {
                offset: state.offset(),
                count,
            },
        ));
        register_modal_footer_hits(
            app,
            area,
            (82, 16),
            &[("Esc", tr("取消"), ModalAction::CloseModal)],
        );
    }

    if let Some((editor, sel)) = &app.command_palette {
        let inner = render_modal(
            f,
            area,
            (78, 20),
            tr("命令面板 (Ctrl+P)"),
            ACCENT,
            Some(modal_footer(&[
                ("↑↓", tr("选择")),
                ("Enter", tr("执行")),
                ("Esc", tr("关闭")),
            ])),
        );
        let [box_r, list_r] =
            Layout::vertical([Constraint::Length(3), Constraint::Min(3)]).areas(inner);
        let field_block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(fg(ACCENT));
        let field_in = field_block.inner(box_r);
        let (visible, cursor_col) = editor.visible_window(field_in.width.saturating_sub(3), false);
        f.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(" ▸ ", bold(ACCENT)),
                Span::styled(visible, fg(TEXT)),
            ]))
            .block(field_block),
            box_r,
        );
        if field_in.height > 0 {
            f.set_cursor_position((field_in.x + 3 + cursor_col, field_in.y));
        }

        let items: Vec<ListItem> = app
            .palette_items(&editor.text)
            .into_iter()
            .map(|(label, _)| ListItem::new(Line::styled(label, fg(TEXT))))
            .collect();
        let count = items.len();
        let mut state =
            ListState::default().with_selected((count > 0).then_some((*sel).min(count - 1)));
        f.render_stateful_widget(
            List::new(items)
                .highlight_style(row_highlight(true))
                .highlight_symbol("▸ "),
            list_r,
            &mut state,
        );
        register_modal_footer_hits(
            app,
            area,
            (78, 20),
            &[("Esc", tr("关闭"), ModalAction::CloseModal)],
        );
    }

    if let Some(browser) = &app.modpack_browser {
        let mc_tag = browser
            .mc_version
            .as_deref()
            .map(|v| format!(" · MC {v}"))
            .unwrap_or_default();
        let inner = render_modal(
            f,
            area,
            (86, 22),
            format!(
                "{} {}{} ({}/{})",
                app.online_source.label(),
                tr("整合包"),
                mc_tag,
                browser.result.offset.saturating_add(1),
                browser.result.total_hits
            ),
            INFO,
            Some(modal_footer(&[
                ("Enter", tr("安装")),
                ("S", tr("切换源")),
                ("M", tr("切换版本")),
                ("B", tr("搜索")),
                ("Esc", tr("关闭")),
            ])),
        );
        let w = inner.width.saturating_sub(3) as usize;
        let items: Vec<ListItem> = browser
            .result
            .hits
            .iter()
            .map(|hit| {
                ListItem::new(vec![
                    Line::from(vec![
                        Span::styled(clip_str(&hit.title, w.saturating_sub(20)), bold(TEXT)),
                        Span::styled(format!("  ({}) · ↓{}", hit.slug, hit.downloads), fg(DIM)),
                    ]),
                    Line::styled(
                        format!("  {}", clip_str(&hit.description, w.saturating_sub(2))),
                        fg(MUTED),
                    ),
                ])
            })
            .collect();
        let count = items.len();
        let mut state = ListState::default().with_selected(Some(browser.selected));
        f.render_stateful_widget(
            List::new(items)
                .highlight_style(row_highlight(true))
                .highlight_symbol("▸ "),
            inner,
            &mut state,
        );
        app.hits.borrow_mut().push((
            inner,
            HitTarget::ModalItem {
                offset: state.offset(),
                count,
            },
        ));
        register_modal_footer_hits(
            app,
            area,
            (86, 22),
            &[("Esc", tr("关闭"), ModalAction::CloseModal)],
        );
    }

    if let Some(picker) = &app.loader_picker {
        let target_label = if picker.is_in_place {
            format!(
                " · {}: {}",
                tr("原位应用至"),
                picker.target_id.as_deref().unwrap_or(&picker.game)
            )
        } else if let Some(custom) = &picker.target_id {
            format!(" · {}: {custom}", tr("目标实例"))
        } else {
            String::new()
        };
        let footer = if picker.is_in_place {
            modal_footer(&[
                ("↑↓", tr("选择")),
                ("Enter", tr("安装")),
                ("Esc", tr("取消")),
            ])
        } else {
            modal_footer(&[
                ("↑↓", tr("选择")),
                ("Enter", tr("安装")),
                ("N", tr("自定义实例名")),
                ("Esc", tr("取消")),
            ])
        };
        let inner = render_modal(
            f,
            area,
            (76, 22),
            format!(
                "{} · Minecraft {}{target_label}",
                picker.kind.name(),
                picker.game
            ),
            INFO,
            Some(footer),
        );
        let mut items = vec![ListItem::new(Line::styled(
            format!("★ {}", tr("自动选择推荐 / 稳定版本")),
            bold(ACCENT),
        ))];
        items.extend(picker.versions.iter().map(|entry| {
            let mut spans = vec![Span::styled(entry.version.clone(), fg(TEXT))];
            if !entry.stable {
                spans.push(Span::styled(tr("  [预览]"), fg(WARN)));
            }
            ListItem::new(Line::from(spans))
        }));
        let count = items.len();
        let mut state = ListState::default().with_selected(Some(picker.selected));
        f.render_stateful_widget(
            List::new(items)
                .highlight_style(row_highlight(true))
                .highlight_symbol("▸ "),
            inner,
            &mut state,
        );
        app.hits.borrow_mut().push((
            inner,
            HitTarget::ModalItem {
                offset: state.offset(),
                count,
            },
        ));
        register_modal_footer_hits(
            app,
            area,
            (76, 22),
            &[("Esc", tr("取消"), ModalAction::CloseModal)],
        );
    }

    if let Some(picker) = &app.java_picker {
        let inner = render_modal(
            f,
            area,
            (78, 18),
            tr("选择 Java 运行时"),
            INFO,
            Some(modal_footer(&[
                ("↑↓", tr("选择")),
                ("Enter", tr("应用")),
                ("T", tr("测速对比")),
                ("Esc", tr("取消")),
            ])),
        );
        let mut items = vec![ListItem::new(Line::styled(
            format!("★ auto ({})", tr("自动匹配建议版本")),
            bold(ACCENT),
        ))];
        items.extend(picker.runtimes.iter().map(|rt| {
            ListItem::new(Line::from(vec![
                Span::styled(format!("Java {:<3} ", rt.major()), bold(INFO)),
                Span::styled(
                    format!("{} · {}", rt.architecture.rule_name(), rt.path.display()),
                    fg(TEXT),
                ),
            ]))
        }));
        let count = items.len();
        let mut state = ListState::default().with_selected(Some(picker.selected));
        f.render_stateful_widget(
            List::new(items)
                .highlight_style(row_highlight(true))
                .highlight_symbol("▸ "),
            inner,
            &mut state,
        );
        app.hits.borrow_mut().push((
            inner,
            HitTarget::ModalItem {
                offset: state.offset(),
                count,
            },
        ));
        register_modal_footer_hits(
            app,
            area,
            (76, 22),
            &[("Esc", tr("取消"), ModalAction::CloseModal)],
        );
    }

    if let Some(dc) = &app.device_code {
        if app.task.is_some() {
            let inner = render_modal(
                f,
                area,
                (72, 11),
                tr("微软设备码登录"),
                INFO,
                Some(modal_footer(&[
                    ("Esc", tr("后台运行")),
                    ("L", tr("打开日志")),
                    ("C", tr("取消")),
                ])),
            );
            f.render_widget(
                Paragraph::new(vec![
                    Line::styled(
                        tr("请在任意设备浏览器中打开以下地址并输入一次性代码："),
                        fg(SUBTEXT),
                    ),
                    Line::raw(""),
                    Line::from(vec![
                        Span::styled(format!("  {}  ", tr("地址")), fg(MUTED)),
                        Span::styled(dc.verification_uri.clone(), bold(INFO)),
                    ]),
                    Line::from(vec![
                        Span::styled(format!("  {}  ", tr("代码")), fg(MUTED)),
                        Span::styled(format!("[{}]", dc.user_code), bold(ACCENT)),
                        Span::styled(format!("  ({} min)", dc.expires_in / 60), fg(MUTED)),
                    ]),
                    Line::raw(""),
                    Line::styled(tr("正在等待微软授权确认…"), fg(WARN)),
                ])
                .wrap(Wrap { trim: false }),
                inner,
            );
        }
    }

    if app.task_popup && app.task.is_some() && app.device_code.is_none() {
        let (state_title, accent) = if app.control.cancelled() {
            (tr("正在取消 · 等待当前操作结束"), WARN)
        } else if app.paused {
            (tr("任务已暂停"), WARN)
        } else {
            (tr("后台任务进行中"), INFO)
        };
        let controls: Vec<(&str, &str)> = if app.control.cancelled() {
            vec![("Esc", tr("后台")), ("L", tr("日志"))]
        } else if app.pause_allowed {
            vec![
                ("P", tr("暂停/继续")),
                ("C", tr("取消")),
                ("Esc", tr("后台运行")),
                ("L", tr("日志")),
            ]
        } else {
            vec![
                ("C", tr("取消")),
                ("Esc", tr("后台运行")),
                ("L", tr("日志")),
            ]
        };
        let inner = render_modal(
            f,
            area,
            (74, 13),
            state_title,
            accent,
            Some(modal_footer(&controls)),
        );
        let btn_actions: Vec<(&str, &str, ModalAction)> = if app.control.cancelled() {
            vec![
                ("Esc", tr("后台"), ModalAction::TaskBackground),
                ("L", tr("日志"), ModalAction::TaskLogs),
            ]
        } else if app.pause_allowed {
            vec![
                ("P", tr("暂停/继续"), ModalAction::TaskPause),
                ("C", tr("取消"), ModalAction::TaskCancel),
                ("Esc", tr("后台运行"), ModalAction::TaskBackground),
                ("L", tr("日志"), ModalAction::TaskLogs),
            ]
        } else {
            vec![
                ("C", tr("取消"), ModalAction::TaskCancel),
                ("Esc", tr("后台运行"), ModalAction::TaskBackground),
                ("L", tr("日志"), ModalAction::TaskLogs),
            ]
        };
        register_modal_footer_hits(app, area, (74, 13), &btn_actions);
        let [stage_r, gauge_r, detail_r, log_r] = Layout::vertical([
            Constraint::Length(2),
            Constraint::Length(1),
            Constraint::Length(2),
            Constraint::Min(1),
        ])
        .areas(inner);

        f.render_widget(
            Paragraph::new(Line::styled(app.progress.0.clone(), bold(TEXT))),
            stage_r,
        );
        let (ratio, known) = progress_ratio(app);
        f.render_widget(
            Gauge::default()
                .ratio(ratio)
                .gauge_style(Style::default().fg(ACCENT))
                .label(Span::styled(
                    if known {
                        format!("{:.0}%", ratio * 100.0)
                    } else {
                        tr("处理中 · 等待进度").into()
                    },
                    bold(TEXT),
                )),
            gauge_r,
        );
        f.render_widget(
            Paragraph::new(Line::styled(
                format!("\n{}", progress_detail(app)),
                fg(SUBTEXT),
            )),
            detail_r,
        );
        let latest = app.logs.back().map(String::as_str).unwrap_or("");
        f.render_widget(
            Paragraph::new(Line::styled(latest.to_owned(), fg(MUTED))).wrap(Wrap { trim: false }),
            log_r,
        );
    }

    if let Some((title, message)) = &app.task_result {
        let color = if title == tr("任务失败") {
            DANGER
        } else if title == tr("任务已取消") {
            WARN
        } else {
            ACCENT
        };
        let inner = render_modal(
            f,
            area,
            (78, 16),
            title.as_str(),
            color,
            Some(modal_footer(&[
                ("↑↓", tr("滚动")),
                ("Enter/Esc", tr("关闭")),
                ("L", tr("打开日志")),
            ])),
        );
        let paragraph = Paragraph::new(message.as_str())
            .style(fg(TEXT))
            .wrap(Wrap { trim: false });
        let max_scroll = paragraph
            .line_count(inner.width)
            .saturating_sub(inner.height as usize)
            .min(u16::MAX as usize) as u16;
        app.result_max_scroll.set(max_scroll);
        f.render_widget(
            paragraph.scroll((app.result_scroll.min(max_scroll), 0)),
            inner,
        );
        app.hits
            .borrow_mut()
            .push((inner, HitTarget::ModalBtn(ModalAction::ResultClose)));
        register_modal_footer_hits(
            app,
            area,
            (78, 16),
            &[
                ("Enter/Esc", tr("关闭"), ModalAction::ResultClose),
                ("L", tr("打开日志"), ModalAction::ResultLogs),
            ],
        );
    }

    if let Some(editor) = &app.editor {
        draw_editor_modal(f, app, area, editor);
    }

    if let Some(confirm) = &app.confirm {
        let (title, body, accent) = match confirm {
            ConfirmModal::StopGame => (
                tr("终止游戏确认").to_owned(),
                tr("强制结束运行中的游戏进程可能导致未保存的世界进度丢失。\n按 Y 确认立即终止，按 N 或 Esc 返回。").to_owned(),
                WARN,
            ),
            ConfirmModal::RemoveInstance(id) => (
                tr("移入实例回收站").to_owned(),
                tformat!(
                    "将实例「{id}」移入回收站？实例配置、Mod 与存档均会保留，可在「全局设置 › 实例回收站」随时恢复。",
                    id = instance_display(app, id)
                ),
                DANGER,
            ),
            ConfirmModal::RemoveWorld { world, .. } => (
                tr("移出存档确认").to_owned(),
                tformat!(
                    "将存档「{world}」移入实例存档回收站？",
                    world = world
                ),
                DANGER,
            ),
            ConfirmModal::RemoveAccount { name, .. } => (
                tr("移除账户确认").to_owned(),
                tformat!(
                    "移除账户「{name}」并清除本机关联令牌？微软正版账户下次使用需重新授权登录。",
                    name = name
                ),
                DANGER,
            ),
            ConfirmModal::PurgeTrash { label, .. } => (
                tr("彻底删除回收站实例").to_owned(),
                tformat!(
                    "永久删除回收站中的实例「{label}」？此操作不可撤销，所有存档与配置将被删除。",
                    label = label
                ),
                DANGER,
            ),
        };
        let inner = render_modal(
            f,
            area,
            (66, 8),
            title,
            accent,
            Some(modal_footer(&[("Y", tr("确认")), ("N/Esc", tr("取消"))])),
        );
        f.render_widget(Paragraph::new(body).wrap(Wrap { trim: false }), inner);
        register_modal_footer_hits(
            app,
            area,
            (66, 8),
            &[
                ("Y", tr("确认"), ModalAction::ConfirmYes),
                ("N/Esc", tr("取消"), ModalAction::ConfirmNo),
            ],
        );
    }

    if let Some((results, sel)) = &app.mirror_ping_modal {
        let rec = crate::mirror_ping_service::recommended_source(results);
        let inner = render_modal(
            f,
            area,
            (84, 16),
            tformat!("下载源延迟测速（推荐：{rec}）", rec = rec),
            INFO,
            Some(modal_footer(&[
                ("↑↓", tr("选择")),
                ("Enter", tr("应用推荐/所选源")),
                ("R", tr("重测")),
                ("Esc", tr("关闭")),
            ])),
        );
        let w = inner.width.saturating_sub(3) as usize;
        let items: Vec<ListItem> = results
            .iter()
            .map(|r| {
                let (badge, color) = match (r.latency_ms, &r.error) {
                    (Some(ms), _) if ms < 200 => (format!("✓ {:>4} ms", ms), ACCENT),
                    (Some(ms), _) if ms < 600 => (format!("● {:>4} ms", ms), WARN),
                    (Some(ms), _) => (format!("● {:>4} ms", ms), DANGER),
                    (None, Some(err)) => (format!("× {}", clip_str(err, 22)), DANGER),
                    (None, None) => ("× 不可用".into(), DANGER),
                };
                let left = pad_right(r.name, 22);
                let gap = w.saturating_sub(display_width(&left) + display_width(&badge));
                ListItem::new(vec![
                    Line::from(vec![
                        Span::styled(left, bold(TEXT)),
                        Span::raw(" ".repeat(gap)),
                        Span::styled(badge, bold(color)),
                    ]),
                    Line::styled(
                        format!("  {}", clip_str(r.url, w.saturating_sub(2))),
                        fg(MUTED),
                    ),
                ])
            })
            .collect();
        let count = items.len();
        let mut state = ListState::default().with_selected((count > 0).then_some(*sel));
        f.render_stateful_widget(
            List::new(items)
                .highlight_style(row_highlight(true))
                .highlight_symbol("▍ "),
            inner,
            &mut state,
        );
        app.hits.borrow_mut().push((
            inner,
            HitTarget::ModalItem {
                offset: state.offset(),
                count,
            },
        ));
        register_modal_footer_hits(
            app,
            area,
            (84, 16),
            &[("Esc", tr("关闭"), ModalAction::CloseModal)],
        );
    }

    if let Some(selected) = app.download_source_picker {
        let inner = render_modal(
            f,
            area,
            (78, 15),
            tr("选择下载源与镜像加速"),
            INFO,
            Some(modal_footer(&[
                ("↑↓", tr("选择")),
                ("Enter", tr("应用")),
                ("T", tr("测速对比")),
                ("Esc", tr("取消")),
            ])),
        );
        let w = inner.width.saturating_sub(3) as usize;
        let options = [
            (
                "🌟 Auto 智能自动回退 [推荐]",
                "优先走国内镜像加速，新快照/缺失文件自动回退官方源",
                ACCENT,
            ),
            (
                "⚡ BMCLAPI 国内高速镜像",
                "覆盖游戏核心、加载器与 Modrinth/CurseForge (MCIM) 镜像",
                INFO,
            ),
            (
                "🌐 Official 官方源",
                "直连 Mojang、Maven 与模组平台官方服务器",
                SUBTEXT,
            ),
            (
                "✎ 自定义 HTTPS 镜像源…",
                "手动输入私有或第三方兼容镜像根地址",
                WARN,
            ),
        ];
        let items: Vec<ListItem> = options
            .iter()
            .map(|(title, desc, color)| {
                ListItem::new(vec![
                    Line::styled(tr(title), bold(*color)),
                    Line::styled(
                        format!("  {}", clip_str(tr(desc), w.saturating_sub(2))),
                        fg(MUTED),
                    ),
                ])
            })
            .collect();
        let count = items.len();
        let mut state = ListState::default().with_selected(Some(selected.min(count - 1)));
        f.render_stateful_widget(
            List::new(items)
                .highlight_style(row_highlight(true))
                .highlight_symbol("▍ "),
            inner,
            &mut state,
        );
        app.hits.borrow_mut().push((
            inner,
            HitTarget::ModalItem {
                offset: state.offset(),
                count,
            },
        ));
        register_modal_footer_hits(
            app,
            area,
            (78, 15),
            &[("Esc", tr("取消"), ModalAction::CloseModal)],
        );
    }

    if let Some(selected) = app.game_dir_picker {
        let dirs = app.config.effective_game_dirs();
        let inner = render_modal(
            f,
            area,
            (82, 18),
            tr("多游戏目录书签 (.minecraft)"),
            INFO,
            Some(modal_footer(&[
                ("Enter", tr("切换")),
                ("A", tr("浏览添加")),
                ("C", tr("手输路径")),
                ("F2", tr("改名")),
                ("Del", tr("移除")),
                ("Esc", tr("关闭")),
            ])),
        );
        let w = inner.width.saturating_sub(3) as usize;
        let items: Vec<ListItem> = dirs
            .iter()
            .map(|bm| {
                let active = bm.path == app.config.game_dir;
                let badge = if active { "● [当前] " } else { "○ " };
                ListItem::new(vec![
                    Line::from(vec![
                        Span::styled(badge, bold(if active { ACCENT } else { DIM })),
                        Span::styled(bm.label.clone(), bold(TEXT)),
                    ]),
                    Line::styled(
                        format!(
                            "  {}",
                            clip_str(&bm.path.display().to_string(), w.saturating_sub(2))
                        ),
                        fg(MUTED),
                    ),
                ])
            })
            .collect();
        let count = items.len();
        let mut state =
            ListState::default().with_selected((count > 0).then_some(selected.min(count - 1)));
        f.render_stateful_widget(
            List::new(items)
                .highlight_style(row_highlight(true))
                .highlight_symbol("▍ "),
            inner,
            &mut state,
        );
        app.hits.borrow_mut().push((
            inner,
            HitTarget::ModalItem {
                offset: state.offset(),
                count,
            },
        ));
        register_modal_footer_hits(
            app,
            area,
            (82, 18),
            &[("Esc", tr("关闭"), ModalAction::CloseModal)],
        );
    }

    if let Some(wizard) = &app.export_wizard {
        let inner = render_modal(
            f,
            area,
            (80, 17),
            tformat!("导出整合包向导 · {}", wizard.instance_id),
            ACCENT,
            Some(modal_footer(&[
                ("↑↓", tr("选择")),
                ("Space/Enter", tr("编辑或切换")),
                ("Esc", tr("取消")),
            ])),
        );
        let opts = &wizard.options;
        let check = |v: bool| if v { "[✓]" } else { "[ ]" };
        let rows = [
            format!("整合包名称：{}", opts.pack_name),
            format!("整合包版本：{}", opts.version_id),
            format!("输出路径：  {}", wizard.output_path),
            format!(
                "{} 模组与核心配置 (mods/ · config/ · defaultconfigs/)",
                check(opts.include_mods_and_config)
            ),
            format!(
                "{} 魔改脚本与数据包 (kubejs/ · scripts/ · patchouli_books/)",
                check(opts.include_scripts_and_datapacks)
            ),
            format!(
                "{} 资源包与光影包 (resourcepacks/ · shaderpacks/)",
                check(opts.include_resource_and_shaders)
            ),
            format!(
                "{} 游戏与画质键位设置 (options.txt · optionsof.txt)",
                check(opts.include_game_options)
            ),
            format!(
                "{} 已禁用的模组 (*.jar.disabled)",
                check(opts.include_disabled_mods)
            ),
            format!(
                "{} 小地图数据与服务器列表 (xaero/ · journeymap/ · servers.dat)",
                check(opts.include_minimaps_and_servers)
            ),
            "▸ 立即开始导出 (.mrpack)".to_owned(),
        ];
        let w = inner.width.saturating_sub(3) as usize;
        let items: Vec<ListItem> = rows
            .iter()
            .enumerate()
            .map(|(i, text)| {
                let style = if i == 9 {
                    bold(ACCENT)
                } else if i <= 2 {
                    bold(INFO)
                } else {
                    fg(TEXT)
                };
                ListItem::new(Line::styled(clip_str(text, w), style))
            })
            .collect();
        let count = items.len();
        let mut state = ListState::default().with_selected(Some(wizard.selected.min(count - 1)));
        f.render_stateful_widget(
            List::new(items)
                .highlight_style(row_highlight(true))
                .highlight_symbol("▍ "),
            inner,
            &mut state,
        );
        app.hits.borrow_mut().push((
            inner,
            HitTarget::ModalItem {
                offset: state.offset(),
                count,
            },
        ));
        register_modal_footer_hits(
            app,
            area,
            (80, 17),
            &[("Esc", tr("取消"), ModalAction::CloseModal)],
        );
    }

    if let Some(selected) = app.language_picker {
        let inner = render_modal(
            f,
            area,
            (68, 17),
            "Language / 界面语言",
            INFO,
            Some(Line::styled(" ↑↓ · Enter Select · Esc Back ", fg(MUTED))),
        );
        let items: Vec<ListItem> = std::iter::once(ListItem::new(Line::styled(
            "System / 跟随系统  [auto]",
            bold(ACCENT),
        )))
        .chain(crate::localization::UiLanguage::ALL.iter().map(|lang| {
            let (done, total) = lang.coverage();
            ListItem::new(Line::from(vec![
                Span::styled(pad_right(lang.name(), 28), fg(TEXT)),
                Span::styled(format!("[{}]  ", lang.game_code()), fg(INFO)),
                Span::styled(format!("{done}/{total}"), fg(MUTED)),
            ]))
        }))
        .collect();
        let count = items.len();
        let mut state = ListState::default().with_selected(Some(selected));
        f.render_stateful_widget(
            List::new(items)
                .highlight_style(row_highlight(true))
                .highlight_symbol("▸ "),
            inner,
            &mut state,
        );
        app.hits.borrow_mut().push((
            inner,
            HitTarget::ModalItem {
                offset: state.offset(),
                count,
            },
        ));
        register_modal_footer_hits(
            app,
            area,
            (76, 22),
            &[("Esc", tr("取消"), ModalAction::CloseModal)],
        );
    }

    if app.help {
        let inner = render_modal(
            f,
            area,
            (82, 22),
            tr("键盘与鼠标操作指南"),
            INFO,
            Some(modal_footer(&[("↑↓", tr("滚动")), ("F1/Esc", tr("关闭"))])),
        );
        let help_lines = vec![
            Line::styled(tr("── 全局导航与鼠标支持 ──"), bold(ACCENT)),
            Line::styled(
                tr("  1 – 5 / Tab / [ ]   直接切换五个顶部主工作区 · Ctrl+P / : 打开命令面板"),
                fg(TEXT),
            ),
            Line::styled(
                tr("  鼠标左键 / 滚轮     点击顶部标签、子标签、列表项与启动按钮，滚轮上下翻动"),
                fg(TEXT),
            ),
            Line::styled(
                tr("  R / V               刷新当前页面数据 / 自动扫描检测并选择 Java"),
                fg(TEXT),
            ),
            Line::styled(
                tr("  F6 / P / C          打开任务进度浮窗 / 暂停或继续下载 / 取消任务"),
                fg(TEXT),
            ),
            Line::raw(""),
            Line::styled(tr("── [1] 启动与实例工作台 ──"), bold(ACCENT)),
            Line::styled(tr("  Space               使用当前账户立即启动所选游戏实例"), fg(TEXT)),
            Line::styled(
                tr("  Enter / →           进入右侧实例工作台（概览 / 独立设置 / Mod / 存档 / 组件）"),
                fg(TEXT),
            ),
            Line::styled(
                tr("  ← →（工作台内）     在七个实例工作台子页面之间切换，Esc 返回实例列表"),
                fg(TEXT),
            ),
            Line::styled(
                tr("  组件页快捷键        Enter 安装/换版 · X 卸载当前加载器或 OptiFine（可与加载器混装）"),
                fg(TEXT),
            ),
            Line::styled(
                tr("  Del / D（独立设置） 重置单项覆盖 / 重置全部实例覆盖为全局默认 · S 同步键位"),
                fg(TEXT),
            ),
            Line::styled(
                tr("  Mod 页快捷键        / 筛选 · A 导入 · F/B 搜索（S 切 Modrinth/CurseForge）· Z 备份 · C 检查"),
                fg(TEXT),
            ),
            Line::styled(
                tr("  存档页快捷键        Space/P 直连 · D 数据包 · Enter 备份 · A/I 导入 · Q 设为默认"),
                fg(TEXT),
            ),
            Line::raw(""),
            Line::styled(tr("── [2] 下载中心 · [3] 账户 · [4] 全局设置 ──"), bold(ACCENT)),
            Line::styled(
                tr("  下载中心            R 获取版本目录 · S 切换快照 · → 选择原版/Fabric/Forge/NeoForge"),
                fg(TEXT),
            ),
            Line::styled(
                tr("  账户管理            Enter 切换 · A 浏览器登录 · M 设备码登录 · F5 刷新 · N 离线"),
                fg(TEXT),
            ),
            Line::styled(
                tr("  输入框快捷键        ←→ 移动光标 · Home/End · Ctrl+W 删词 · Ctrl+U 清空"),
                fg(TEXT),
            ),
        ];
        f.render_widget(
            Paragraph::new(help_lines)
                .scroll((app.help_scroll, 0))
                .wrap(Wrap { trim: false }),
            inner,
        );
        register_modal_footer_hits(
            app,
            area,
            (82, 22),
            &[("F1/Esc", tr("关闭"), ModalAction::CloseModal)],
        );
    }
}

fn draw_editor_modal(f: &mut Frame, app: &App, area: Rect, editor: &Editor) {
    let (heading, subtitle): (String, String) = match editor.kind {
        EditKind::InstanceSearch => (
            tr("搜索本地实例").into(),
            tr("按名称或版本 ID 实时过滤 · Ctrl+U 清空").into(),
        ),
        EditKind::RemoteSearch => (
            tr("搜索官方版本").into(),
            tr("输入版本号（如 1.21 或 1.20.1）· Ctrl+U 清空").into(),
        ),
        EditKind::ModLocalFilter => (
            tr("筛选本地 Mod").into(),
            tr("按文件名实时过滤当前实例 Mod · Ctrl+U 清空").into(),
        ),
        EditKind::GlobalSetting(idx) => (tr("编辑全局设置").into(), tr(SETTINGS[idx]).into()),
        EditKind::InstanceSetting(idx) => (tr("编辑实例独立设置").into(), tr(SETTINGS[idx]).into()),
        EditKind::ImportMod => (
            tr("导入本地 Mod").into(),
            tr("输入本地 .jar 文件完整路径").into(),
        ),
        EditKind::OfflineAccount => (
            tr("新建离线账户").into(),
            tr("输入角色名，或「角色名:UUID」沿用旧存档身份").into(),
        ),
        EditKind::ImportPackPath => (
            tr("导入整合包 (1/2)").into(),
            tr("输入 Modrinth .mrpack 或 CurseForge .zip 路径").into(),
        ),
        EditKind::ImportPackId => {
            let sub = if let Some((_, s)) = &app.pending_pack_path {
                tformat!(
                    "{} ({} · MC {} · {} 个文件) · 输入新实例 ID",
                    s.name,
                    s.format,
                    s.minecraft,
                    s.files
                )
            } else {
                tr("输入新实例 ID").into()
            };
            (tr("导入整合包 (2/2)").into(), sub)
        }
        EditKind::NameInstance => (
            tr("修改实例显示名称").into(),
            tr("仅改变界面显示名，底层版本 ID 保持不变").into(),
        ),
        EditKind::CloneInstance => (
            tr("复制为新实例").into(),
            tr("输入新实例目录 ID（完整复制配置、Mod 与存档）").into(),
        ),
        EditKind::CurseKey => (
            tr("配置 CurseForge API 密钥").into(),
            tr("密钥将加密存入系统安全凭据存储").into(),
        ),
        EditKind::ModQuery => (
            tr("搜索 Modrinth 在线模组").into(),
            tr("自动按当前实例游戏版本与加载器过滤兼容模组").into(),
        ),
        EditKind::BackupWorld => (
            tr("备份存档世界").into(),
            tr("输入输出 .zip 备份文件路径（不覆盖已有文件）").into(),
        ),
        EditKind::ImportWorldZip => (
            tr("导入存档世界 (1/2)").into(),
            tr("输入世界备份 .zip 路径，下一步命名新目录").into(),
        ),
        EditKind::ImportWorldName => (
            tr("导入存档世界 (2/2)").into(),
            tr("输入新存档目录名称（不会覆盖已有世界）").into(),
        ),
        EditKind::LocalOptiFineJar => (
            tr("从本地 JAR 安装 OptiFine").into(),
            tr("输入本地 OptiFine 安装包 .jar 路径").into(),
        ),
        EditKind::ImportContentPack => (
            tformat!("导入{}", tr(app.pack_kind.label())),
            tr("输入本地 .zip 压缩包完整路径").into(),
        ),
        EditKind::ContentPackQuery => (
            tformat!("搜索 Modrinth {}", tr(app.pack_kind.label())),
            tr("自动按当前实例 Minecraft 版本过滤兼容项目").into(),
        ),
        EditKind::ModpackQuery => (
            tr("搜索 Modrinth 在线整合包").into(),
            tr("输入关键词搜索热门整合包（留空浏览热门）").into(),
        ),
        EditKind::InstallOnlinePackId => (
            tr("一键安装在线整合包").into(),
            tr("输入新实例 ID（留空使用默认名称）").into(),
        ),
        EditKind::LogFilter => (
            tr("筛选任务日志").into(),
            tr("输入关键词实时过滤日志行 · Ctrl+U 清空").into(),
        ),
        EditKind::ExportLogs => (tr("导出任务日志").into(), tr("输入输出文本文件路径").into()),
        EditKind::ServerName => (
            tr("服务器名称 (1/2)").into(),
            tr("输入服务器在列表中的显示名称").into(),
        ),
        EditKind::ServerAddress => (
            tr("服务器地址 (2/2)").into(),
            tr("输入主机名或 IP[:端口]，如 mc.hypixel.net").into(),
        ),
        EditKind::ExportDiagnosis => (
            tr("导出诊断包").into(),
            tr("输入输出 .zip 路径（自动脱敏敏感路径与令牌）").into(),
        ),
        EditKind::CommandPalette => (tr("命令面板").into(), String::new()),
        EditKind::LoaderTargetId => (
            tr("自定义目标实例 ID").into(),
            tr("留空使用默认名称；多个同版本实例将自动共享原版父基座").into(),
        ),
        EditKind::ExportLaunchScript => (
            tr("导出独立启动脚本").into(),
            tr("输入输出路径（支持 .bat / .ps1 / .sh）").into(),
        ),
        EditKind::YggServer => (
            tr("外置登录服务器 (Authlib-Injector)").into(),
            tr("输入皮肤站 Yggdrasil API 根地址（如 https://littleskin.cn/api/yggdrasil）").into(),
        ),
        EditKind::YggUsername => (
            tr("外置登录账号").into(),
            tr("输入皮肤站注册邮箱或用户名").into(),
        ),
        EditKind::YggPassword => (
            tr("外置登录密码").into(),
            tr("输入密码（仅用于向皮肤站请求令牌，不会明文保存）").into(),
        ),
        EditKind::RenameWorld => (tr("重命名存档").into(), tr("输入新的存档目录名称").into()),
        EditKind::CloneWorld => (
            tr("复制存档").into(),
            tr("输入复制后的新存档目录名称").into(),
        ),
        EditKind::InstanceDescription => (
            tr("编辑实例备注").into(),
            tr("输入自定义备注说明（最多 160 字，留空清除）").into(),
        ),
        EditKind::GameDirAlias(_) => (
            tr("修改目录别名").into(),
            tr("为当前 .minecraft 游戏目录书签设置易记名称").into(),
        ),
        EditKind::DatapackQuery => (
            tr("在线搜索数据包").into(),
            tr("输入关键词搜索兼容当前版本的数据包（支持中文）").into(),
        ),
        EditKind::ExportWizardField(0) => (
            tr("编辑整合包名称").into(),
            tr("输入显示在整合包中的名称").into(),
        ),
        EditKind::ExportWizardField(1) => (
            tr("编辑整合包版本").into(),
            tr("输入版本号，如 1.0.0").into(),
        ),
        EditKind::ExportWizardField(_) => (
            tr("编辑导出路径").into(),
            tr("输入输出 .mrpack 文件路径").into(),
        ),
        EditKind::ExportLauncherConfig => (
            tr("导出启动器全局设置").into(),
            tr("输入备份 JSON 输出路径").into(),
        ),
        EditKind::ImportLauncherConfig => (
            tr("导入启动器全局设置").into(),
            tr("输入要恢复的 launcher.json 备份路径").into(),
        ),
    };

    let inner = render_modal(
        f,
        area,
        (82, 9),
        heading,
        ACCENT,
        Some(modal_footer(&[
            ("Enter", tr("确认")),
            ("Esc", tr("取消")),
            ("Ctrl+W", tr("删词")),
            ("Ctrl+U", tr("清空")),
        ])),
    );
    let [desc_r, box_r] =
        Layout::vertical([Constraint::Length(1), Constraint::Length(3)]).areas(inner);
    f.render_widget(Paragraph::new(Line::styled(subtitle, fg(SUBTEXT))), desc_r);

    let mask = matches!(editor.kind, EditKind::CurseKey | EditKind::YggPassword);
    let field_block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(fg(ACCENT));
    let field_in = field_block.inner(box_r);
    let (visible, cursor_col) = editor.visible_window(field_in.width.saturating_sub(3), mask);

    f.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(" ▸ ", bold(ACCENT)),
            Span::styled(visible, fg(TEXT)),
        ]))
        .block(field_block),
        box_r,
    );
    if field_in.height > 0 {
        f.set_cursor_position((field_in.x + 3 + cursor_col, field_in.y));
    }
}

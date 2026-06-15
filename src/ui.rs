//! 渲染层。所有界面绘制集中在此。

use crate::app::{App, CardPhase, Screen, MENU_ITEMS, SETTINGS_FIELDS};
use crate::session::Outcome;
use ratatui::{
    layout::{Alignment, Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Cell, Clear, List, ListItem, Paragraph, Row, Sparkline, Table, Wrap},
    Frame,
};

const ACCENT: Color = Color::Cyan;
const DIM: Color = Color::DarkGray;

pub fn render(f: &mut Frame, app: &App) {
    match app.screen {
        Screen::Menu => menu(f, app),
        Screen::BookPicker => book_picker(f, app),
        Screen::Study => study(f, app),
        Screen::Stats => stats(f, app),
        Screen::Settings => settings(f, app),
        Screen::Help => help(f),
    }
    if let Some(text) = &app.explanation {
        popup(f, "词根与词源讲解  (Esc 关闭)", text);
    }
}

fn menu(f: &mut Frame, app: &App) {
    let area = f.area();
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(6), Constraint::Min(7), Constraint::Length(2)])
        .split(area);

    // 顶部信息
    let book = app.active_book_name().unwrap_or_else(|| "（未选择，请先选词书）".into());
    let (nd, rd, weak, known, streak) = if let Some(b) = app.active_book_name() {
        (
            app.new_done,
            app.rev_done,
            app.db.weak_count(&b),
            app.db.known_count(&b),
            app.db.streak(),
        )
    } else {
        (0, 0, 0, 0, app.db.streak())
    };
    let info = vec![
        Line::from(vec![
            Span::styled("英语词汇学习系统", Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)),
            Span::raw("    当前词书: "),
            Span::styled(book, Style::default().fg(Color::Yellow)),
        ]),
        Line::from(format!(
            "今日进度    新学 {}/{}    复习 {}/{}",
            nd, app.cfg.new_per_day, rd, app.cfg.review_per_day
        )),
        Line::from(format!("待巩固 {weak}    已掌握 {known}    连续学习 {streak} 天")),
        Line::from(Span::styled(
            if app.audio_ok { "发音功能正常(mpv)" } else { "未检测到 mpv,发音功能不可用" },
            Style::default().fg(if app.audio_ok { Color::Green } else { Color::Red }),
        )),
    ];
    f.render_widget(
        Paragraph::new(info).block(Block::default().borders(Borders::ALL).title(" 学习概览 ")),
        chunks[0],
    );

    // 菜单
    let items: Vec<ListItem> = MENU_ITEMS
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let sel = i == app.menu_idx;
            let marker = if sel { "▶ " } else { "  " };
            let style = if sel {
                Style::default().fg(Color::Black).bg(ACCENT).add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };
            ListItem::new(format!("{marker}{}. {m}", i + 1)).style(style)
        })
        .collect();
    f.render_widget(
        List::new(items).block(Block::default().borders(Borders::ALL).title(" 菜单 ")),
        chunks[1],
    );

    let hint = if app.status_msg.is_empty() {
        "↑/↓ 或 k/j 选择 · Enter 进入 · 1-6 直达 · q 退出".to_string()
    } else {
        app.status_msg.clone()
    };
    f.render_widget(Paragraph::new(hint).style(Style::default().fg(DIM)), chunks[2]);
}

fn book_picker(f: &mut Frame, app: &App) {
    let area = f.area();
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(5), Constraint::Length(2)])
        .split(area);

    let items: Vec<ListItem> = if app.books.is_empty() {
        vec![ListItem::new("(当前目录未找到词书文件 .json)")]
    } else {
        app.books
            .iter()
            .enumerate()
            .map(|(i, b)| {
                let sel = i == app.picker_idx;
                let active = app.cfg.active_book == b.path.to_string_lossy();
                let mark = if active { "(当前)" } else { "" };
                let style = if sel {
                    Style::default().fg(Color::Black).bg(ACCENT)
                } else {
                    Style::default()
                };
                ListItem::new(format!("{} {}  ({} 词){}", if sel { "▶" } else { " " }, b.name, b.word_count, mark)).style(style)
            })
            .collect()
    };
    f.render_widget(
        List::new(items).block(Block::default().borders(Borders::ALL).title(format!(" 选择词书  [{}] ", app.book_dir.display()))),
        chunks[0],
    );
    f.render_widget(
        Paragraph::new("↑/↓ 选择 · Enter 开启计划 · Esc 返回").style(Style::default().fg(DIM)),
        chunks[1],
    );
}

fn study(f: &mut Frame, app: &App) {
    let area = f.area();
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(8), Constraint::Length(4)])
        .split(area);

    let s = match &app.session {
        Some(s) => s,
        None => return,
    };

    // 状态栏
    let (grad, planned) = app.session_progress();
    let learning = s.queue.len() + s.current.map_or(0, |_| 1);
    let mode = if s.full_spell { "全拼写" } else { "学习" };
    let bar = format!(
        " {} · {} | 今日完成 {}/{}  新学 {}/{}  复习 {}/{}  在学 {} ",
        s.book_name, mode, grad, planned, app.new_done, app.cfg.new_per_day, app.rev_done, app.cfg.review_per_day, learning
    );
    f.render_widget(
        Paragraph::new(bar)
            .block(Block::default().borders(Borders::ALL))
            .style(Style::default().fg(ACCENT)),
        chunks[0],
    );

    if s.finished {
        let done = Paragraph::new(vec![
            Line::from(""),
            Line::from(Span::styled("本轮学习已完成", Style::default().fg(Color::Green).add_modifier(Modifier::BOLD))),
            Line::from(""),
            Line::from("按 Esc / Enter 返回主菜单"),
        ])
        .alignment(Alignment::Center)
        .block(Block::default().borders(Borders::ALL));
        f.render_widget(done, chunks[1]);
        return;
    }

    let word = app.current_word();
    let mut body: Vec<Line> = Vec::new();
    let head = word.map(|w| w.head.clone()).unwrap_or_default();

    match s.phase {
        CardPhase::Front => {
            body.push(Line::from(""));
            body.push(Line::from(Span::styled(
                head,
                Style::default().fg(Color::White).add_modifier(Modifier::BOLD),
            )));
            body.push(Line::from(""));
            body.push(Line::from(Span::styled("(按 r 重播发音)", Style::default().fg(DIM))));
        }
        CardPhase::Revealed => {
            body.push(Line::from(Span::styled(head, Style::default().fg(Color::White).add_modifier(Modifier::BOLD))));
            body.push(Line::from(""));
            if let Some(w) = word {
                body.push(Line::from(Span::styled("例句:", Style::default().fg(ACCENT))));
                for (i, sent) in w.sentences.iter().take(3).enumerate() {
                    body.push(Line::from(format!("{}. {}", i + 1, sent.en)));
                }
                if w.sentences.is_empty() {
                    body.push(Line::from(Span::styled("(本词暂无例句)", Style::default().fg(DIM))));
                }
                if !w.phrases.is_empty() {
                    body.push(Line::from(""));
                    body.push(Line::from(Span::styled("词组:", Style::default().fg(ACCENT))));
                    for p in w.phrases.iter().take(3) {
                        body.push(Line::from(format!("· {}", p.en)));
                    }
                }
            }
        }
        CardPhase::Spelling => {
            match &s.cloze {
                Some(blanked) => {
                    body.push(Line::from(Span::styled("例句填空", Style::default().fg(Color::Magenta).add_modifier(Modifier::BOLD))));
                    body.push(Line::from(""));
                    body.push(Line::from(blanked.clone()));
                    body.push(Line::from("(听发音,填出空缺的单词:)"));
                }
                None => {
                    body.push(Line::from(Span::styled("拼写测试", Style::default().fg(Color::Magenta).add_modifier(Modifier::BOLD))));
                    body.push(Line::from(""));
                    if let Some(w) = word {
                        if let Some(t) = w.trans.first() {
                            body.push(Line::from(format!("释义: [{}] {}", t.pos, t.cn)));
                        }
                    }
                    body.push(Line::from("(听发音,根据释义拼出该单词:)"));
                }
            }
            body.push(Line::from(""));
            let shown: String = s.spelling_input.clone();
            body.push(Line::from(Span::styled(
                format!("> {}_", shown),
                Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD),
            )));
        }
        CardPhase::Answered => {
            let (grade_txt, grade_col): (&str, Color) = match s.last_outcome {
                Some(Outcome::Miss) => ("不认识 · 稍后再次出现", Color::Red),
                Some(Outcome::Peek) => ("看过释义 · 视为未掌握,稍后再次出现", Color::Yellow),
                Some(Outcome::Advance) => ("回忆成功 · 稍后再巩固一次", Color::Green),
                Some(Outcome::Graduated) => ("已学会 ✓", Color::Green),
                Some(Outcome::SpellOk) => ("拼写正确 · 已学会 ✓", Color::Green),
                Some(Outcome::SpellFail) => ("拼写有误 · 需重新巩固", Color::Red),
                None => ("", Color::White),
            };
            body.push(Line::from(Span::styled(grade_txt.to_string(), Style::default().fg(grade_col))));
            body.push(Line::from(""));
            if let Some(w) = word {
                body.push(Line::from(vec![
                    Span::styled(&w.head, Style::default().fg(Color::White).add_modifier(Modifier::BOLD)),
                    Span::styled(format!("   /{}/ (US)  /{}/ (UK)", w.us_phone, w.uk_phone), Style::default().fg(DIM)),
                ]));
                for t in &w.trans {
                    body.push(Line::from(format!("[{}] {}", t.pos, t.cn)));
                }
                if let Some(sent) = w.sentences.first() {
                    body.push(Line::from(""));
                    body.push(Line::from(Span::styled(format!("例: {}", sent.en), Style::default().fg(Color::Gray))));
                    body.push(Line::from(Span::styled(format!("    {}", sent.cn), Style::default().fg(DIM))));
                }
            }
        }
    }

    f.render_widget(
        Paragraph::new(body)
            .alignment(if s.phase == CardPhase::Front { Alignment::Center } else { Alignment::Left })
            .wrap(Wrap { trim: true })
            .block(Block::default().borders(Borders::ALL).title(" 学习 ")),
        chunks[1],
    );

    // 按钮/快捷键栏
    let buttons = match s.phase {
        CardPhase::Front | CardPhase::Revealed => Line::from(vec![
            Span::styled(" A 不认识 ", Style::default().fg(Color::Black).bg(Color::Red)),
            Span::raw("  "),
            Span::styled(" S 释义 ", Style::default().fg(Color::Black).bg(Color::Yellow)),
            Span::raw("  "),
            Span::styled(" D/→/Space 认识 ", Style::default().fg(Color::Black).bg(Color::Green)),
        ]),
        CardPhase::Spelling => Line::from("输入字母拼写 · Backspace 删除 · Enter 提交 · Esc 结束本轮"),
        CardPhase::Answered => Line::from(vec![
            Span::styled(" A 更正为不认识 ", Style::default().fg(Color::Black).bg(Color::Red)),
            Span::raw("  "),
            Span::styled(" D/→/Space 下一词 ", Style::default().fg(Color::Black).bg(Color::Green)),
        ]),
    };
    let hints = Line::from(Span::styled(
        "r 重播发音   e 词根讲解   Tab 切换拼写   Esc 结束本轮",
        Style::default().fg(DIM),
    ));
    f.render_widget(
        Paragraph::new(vec![buttons, Line::from(""), hints])
            .alignment(Alignment::Center)
            .block(Block::default().borders(Borders::ALL)),
        chunks[2],
    );
}

fn join_words(words: &[String], max: usize) -> String {
    if words.is_empty() {
        return "—".into();
    }
    let shown: Vec<&str> = words.iter().take(max).map(|s| s.as_str()).collect();
    let mut out = shown.join("、");
    if words.len() > max {
        out.push_str(&format!(" …(共{})", words.len()));
    }
    out
}

fn stats(f: &mut Frame, app: &App) {
    let area = f.area();
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(4), // 概要
            Constraint::Length(7), // 词汇量曲线
            Constraint::Min(6),    // 每日明细表
            Constraint::Length(1), // 底栏
        ])
        .split(area);

    let book_name = app.active_book_name();
    let book = book_name.clone().unwrap_or_else(|| "（未选词书）".into());
    let (seen, weak, known, streak) = if let Some(b) = &book_name {
        (app.db.seen_count(b), app.db.weak_count(b), app.db.known_count(b), app.db.streak())
    } else {
        (0, 0, 0, app.db.streak())
    };
    let summary = vec![
        Line::from(vec![
            Span::raw("词书 "),
            Span::styled(book, Style::default().fg(Color::Yellow)),
            Span::raw(format!("    连续学习 {streak} 天")),
        ]),
        Line::from(format!("已学习 {seen}    已掌握 {known}    待巩固 {weak}")),
    ];
    f.render_widget(
        Paragraph::new(summary).block(Block::default().borders(Borders::ALL).title(" 学习概要 ")),
        chunks[0],
    );

    // 词汇量曲线(累计已学新词)
    let curve = book_name.as_ref().map(|b| app.db.vocab_curve(b)).unwrap_or_default();
    let series: Vec<u64> = curve.iter().map(|(_, n)| *n).collect();
    let total = series.last().copied().unwrap_or(0);
    let title = format!(" 词汇量曲线(累计已学 {total} 词,近 {} 天) ", series.len());
    if series.is_empty() {
        f.render_widget(
            Paragraph::new("（暂无数据,学几天就有曲线了)")
                .style(Style::default().fg(DIM))
                .block(Block::default().borders(Borders::ALL).title(title)),
            chunks[1],
        );
    } else {
        f.render_widget(
            Sparkline::default()
                .block(Block::default().borders(Borders::ALL).title(title))
                .data(&series)
                .style(Style::default().fg(Color::Green)),
            chunks[1],
        );
    }

    // 每日明细表
    let days = book_name.as_ref().map(|b| app.db.daily_stats(b, 14)).unwrap_or_default();
    let header = Row::new(vec!["日期", "新学", "复习", "不记得·新", "不记得·旧"])
        .style(Style::default().fg(ACCENT).add_modifier(Modifier::BOLD));
    let rows: Vec<Row> = days
        .iter()
        .map(|d| {
            Row::new(vec![
                Cell::from(d.day.clone()),
                Cell::from(d.new_learned.to_string()),
                Cell::from(d.reviewed.to_string()),
                Cell::from(join_words(&d.hard_new, 6)).style(Style::default().fg(Color::Red)),
                Cell::from(join_words(&d.hard_old, 6)).style(Style::default().fg(Color::Magenta)),
            ])
        })
        .collect();
    let widths = [
        Constraint::Length(11),
        Constraint::Length(5),
        Constraint::Length(5),
        Constraint::Percentage(40),
        Constraint::Percentage(40),
    ];
    let table = Table::new(rows, widths)
        .header(header)
        .block(Block::default().borders(Borders::ALL).title(" 每日明细(不记得=当天看释义或答错过的词) "));
    f.render_widget(table, chunks[2]);

    f.render_widget(Paragraph::new("Esc 返回").style(Style::default().fg(DIM)), chunks[3]);
}

fn settings(f: &mut Frame, app: &App) {
    let area = f.area();
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(5), Constraint::Length(3)])
        .split(area);

    let values = settings_values(app);
    let items: Vec<ListItem> = SETTINGS_FIELDS
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let sel = i == app.settings_idx;
            let editing = sel && app.settings_buf.is_some();
            let val = if editing {
                format!("{}_", app.settings_buf.as_ref().unwrap())
            } else {
                values[i].clone()
            };
            let style = if sel {
                Style::default().fg(Color::Black).bg(ACCENT)
            } else {
                Style::default()
            };
            ListItem::new(format!("{} {:<22} : {}", if sel { "▶" } else { " " }, name, val)).style(style)
        })
        .collect();
    f.render_widget(
        List::new(items).block(Block::default().borders(Borders::ALL).title(" 偏好设置(自动保存) ")),
        chunks[0],
    );
    let hint = if app.settings_buf.is_some() {
        "输入新值 · Enter 保存 · Esc 取消"
    } else {
        "↑/↓ 选择 · Enter 编辑/切换 · Esc 返回"
    };
    f.render_widget(
        Paragraph::new(hint).style(Style::default().fg(DIM)).block(Block::default().borders(Borders::ALL)),
        chunks[1],
    );
}

pub fn settings_values(app: &App) -> Vec<String> {
    let key_disp = if app.cfg.llm.api_key.is_empty() {
        "（空）".to_string()
    } else {
        "•".repeat(8)
    };
    let book = app.active_book_name().unwrap_or_else(|| "（未选）".into());
    vec![
        app.cfg.new_per_day.to_string(),
        app.cfg.review_per_day.to_string(),
        app.cfg.accent.clone(),
        if app.cfg.spelling_mode { "开".into() } else { "关".into() },
        app.cfg.spelling_scope.clone(),
        if app.cfg.llm.base_url.is_empty() { "（空）".into() } else { app.cfg.llm.base_url.clone() },
        key_disp,
        if app.cfg.llm.model.is_empty() { "（空）".into() } else { app.cfg.llm.model.clone() },
        book,
    ]
}

fn help(f: &mut Frame) {
    let area = f.area();
    let lines = vec![
        Line::from(Span::styled("操作说明与快捷键", Style::default().fg(ACCENT).add_modifier(Modifier::BOLD))),
        Line::from(""),
        Line::from("【菜单】 ↑/↓ 或 k/j 移动 · Enter 进入 · 1-6 直达 · q 退出"),
        Line::from("  开始学习 = 普通模式;全拼写学习 = 每词加拼写卡(单独入口)"),
        Line::from(""),
        Line::from(Span::styled("【学习卡片】(左手 A / S / D + 拇指空格)", Style::default().add_modifier(Modifier::BOLD))),
        Line::from("  A / ←            不认识(熟悉度清零,稍后再次出现)"),
        Line::from("  S / ↓            释义(查看例句;查看后熟悉度下降,等同未掌握)"),
        Line::from("  D / → / Space    认识(连续认识满 3 次方可过关)"),
        Line::from(""),
        Line::from(Span::styled("【答案页】", Style::default().add_modifier(Modifier::BOLD))),
        Line::from("  D / → / Space    下一词"),
        Line::from("  A / ←            更正为不认识(修正刚才误选的「认识」)"),
        Line::from(""),
        Line::from("  r / p   重播发音      e  词根与词源讲解(语言模型)"),
        Line::from("  Tab     开关拼写模式  Esc 结束本轮"),
        Line::from(""),
        Line::from("【拼写卡】输入字母 · Backspace 删除 · Enter 提交;只有拼对才算认识"),
        Line::from("  全拼写学习(菜单入口):每词 = 认识卡 + 拼写卡(中文填词 / 例句挖空,随机)"),
        Line::from(""),
        Line::from("【设置】 ↑/↓ 选 · Enter 编辑或切换 · Esc 返回 · 即时保存"),
        Line::from(""),
        Line::from(Span::styled("Esc 返回菜单", Style::default().fg(DIM))),
    ];
    f.render_widget(
        Paragraph::new(lines).block(Block::default().borders(Borders::ALL).title(" 帮助与快捷键 ")).wrap(Wrap { trim: true }),
        area,
    );
}

fn popup(f: &mut Frame, title: &str, text: &str) {
    let area = centered_rect(70, 60, f.area());
    f.render_widget(Clear, area);
    f.render_widget(
        Paragraph::new(text)
            .wrap(Wrap { trim: true })
            .block(Block::default().borders(Borders::ALL).title(format!(" {title} ")).style(Style::default().fg(ACCENT))),
        area,
    );
}

fn centered_rect(pct_x: u16, pct_y: u16, r: Rect) -> Rect {
    let v = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - pct_y) / 2),
            Constraint::Percentage(pct_y),
            Constraint::Percentage((100 - pct_y) / 2),
        ])
        .split(r);
    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - pct_x) / 2),
            Constraint::Percentage(pct_x),
            Constraint::Percentage((100 - pct_x) / 2),
        ])
        .split(v[1])[1]
}

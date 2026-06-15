//! 背单词 TUI —— 入口、终端初始化与事件循环。
//! 模块: book(词书) config(配置) db(进度) srs(遗忘曲线) audio(发音) llm(词根) app(逻辑) ui(渲染)

mod app;
mod audio;
mod book;
mod config;
mod db;
mod llm;
mod session;
mod srs;
mod ui;

use anyhow::Result;
use app::{App, CardPhase, Screen, MENU_ITEMS, SETTINGS_FIELDS};
use crossterm::{
    event::{self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEventKind},
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{backend::CrosstermBackend, Terminal};
use std::io::{self, Stdout};
use std::time::Duration;

fn main() -> Result<()> {
    let mut app = App::new()?;
    let mut terminal = setup_terminal()?;
    let res = run(&mut terminal, &mut app);
    restore_terminal(&mut terminal)?;
    res
}

fn setup_terminal() -> Result<Terminal<CrosstermBackend<Stdout>>> {
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
    Ok(Terminal::new(CrosstermBackend::new(stdout))?)
}

fn restore_terminal(terminal: &mut Terminal<CrosstermBackend<Stdout>>) -> Result<()> {
    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen, DisableMouseCapture)?;
    terminal.show_cursor()?;
    Ok(())
}

fn run(terminal: &mut Terminal<CrosstermBackend<Stdout>>, app: &mut App) -> Result<()> {
    loop {
        app.poll_async();
        terminal.draw(|f| ui::render(f, app))?;

        if event::poll(Duration::from_millis(150))? {
            if let Event::Key(key) = event::read()? {
                if key.kind != KeyEventKind::Press {
                    continue;
                }
                handle_key(app, key.code);
            }
        }
        if app.should_quit {
            app.player.stop();
            return Ok(());
        }
    }
}

fn handle_key(app: &mut App, code: KeyCode) {
    // 词根讲解弹窗优先:Esc / Enter / e 关闭
    if app.explanation.is_some() {
        if matches!(code, KeyCode::Esc | KeyCode::Enter | KeyCode::Char('e')) {
            app.explanation = None;
        }
        return;
    }
    match app.screen {
        Screen::Menu => menu_key(app, code),
        Screen::BookPicker => picker_key(app, code),
        Screen::Study => study_key(app, code),
        Screen::Stats => {
            if matches!(code, KeyCode::Esc | KeyCode::Char('q')) {
                app.screen = Screen::Menu;
            }
        }
        Screen::Settings => settings_key(app, code),
        Screen::Help => {
            if matches!(code, KeyCode::Esc | KeyCode::Char('q')) {
                app.screen = Screen::Menu;
            }
        }
    }
}

fn menu_key(app: &mut App, code: KeyCode) {
    match code {
        KeyCode::Char('q') => app.should_quit = true,
        KeyCode::Up | KeyCode::Char('k') => {
            if app.menu_idx > 0 {
                app.menu_idx -= 1;
            }
        }
        KeyCode::Down | KeyCode::Char('j') => {
            if app.menu_idx + 1 < MENU_ITEMS.len() {
                app.menu_idx += 1;
            }
        }
        KeyCode::Char(c @ '1'..='6') => {
            app.menu_idx = (c as usize) - ('1' as usize);
            activate_menu(app);
        }
        KeyCode::Enter => activate_menu(app),
        _ => {}
    }
}

fn activate_menu(app: &mut App) {
    app.status_msg.clear();
    match app.menu_idx {
        0 => app.start_session(false),
        1 => app.start_session(true),
        2 => app.screen = Screen::BookPicker,
        3 => app.screen = Screen::Stats,
        4 => app.screen = Screen::Settings,
        5 => app.screen = Screen::Help,
        _ => {}
    }
}

fn picker_key(app: &mut App, code: KeyCode) {
    match code {
        KeyCode::Esc | KeyCode::Char('q') => app.screen = Screen::Menu,
        KeyCode::Up | KeyCode::Char('k') => {
            if app.picker_idx > 0 {
                app.picker_idx -= 1;
            }
        }
        KeyCode::Down | KeyCode::Char('j') => {
            if app.picker_idx + 1 < app.books.len() {
                app.picker_idx += 1;
            }
        }
        KeyCode::Enter => app.pick_book(),
        _ => {}
    }
}

fn study_key(app: &mut App, code: KeyCode) {
    let phase = match &app.session {
        Some(s) if !s.finished => s.phase,
        _ => {
            if matches!(code, KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q')) {
                app.end_session();
            }
            return;
        }
    };
    match phase {
        CardPhase::Front | CardPhase::Revealed => match code {
            KeyCode::Char('a') | KeyCode::Left => app.mark_unknown(),
            KeyCode::Char('s') | KeyCode::Down => app.reveal(),
            KeyCode::Char('d') | KeyCode::Right | KeyCode::Char(' ') => app.mark_known(),
            KeyCode::Char('r') | KeyCode::Char('p') => app.replay_audio(),
            KeyCode::Char('e') => app.request_explanation(),
            KeyCode::Tab => toggle_spelling(app),
            KeyCode::Esc | KeyCode::Char('q') => app.end_session(),
            _ => {}
        },
        CardPhase::Spelling => match code {
            KeyCode::Enter => app.spelling_submit(),
            KeyCode::Backspace => app.spelling_backspace(),
            KeyCode::Esc => app.end_session(),
            KeyCode::Char(c) if c.is_ascii_alphabetic() || c == '-' || c == '\'' => app.spelling_input(c),
            _ => {}
        },
        CardPhase::Answered => match code {
            KeyCode::Char(' ') | KeyCode::Enter | KeyCode::Right | KeyCode::Char('d') => app.proceed(),
            KeyCode::Char('a') | KeyCode::Left => app.regrade_wrong(),
            KeyCode::Char('r') | KeyCode::Char('p') => app.replay_audio(),
            KeyCode::Char('e') => app.request_explanation(),
            KeyCode::Esc | KeyCode::Char('q') => app.end_session(),
            _ => {}
        },
    }
}

fn toggle_spelling(app: &mut App) {
    app.cfg.spelling_mode = !app.cfg.spelling_mode;
    app.save_config();
    app.status_msg = format!("拼写模式: {}", if app.cfg.spelling_mode { "开" } else { "关" });
}

fn settings_key(app: &mut App, code: KeyCode) {
    if app.settings_buf.is_some() {
        match code {
            KeyCode::Esc => app.settings_buf = None,
            KeyCode::Enter => commit_setting(app),
            KeyCode::Backspace => {
                if let Some(b) = app.settings_buf.as_mut() {
                    b.pop();
                }
            }
            KeyCode::Char(c) => {
                if let Some(b) = app.settings_buf.as_mut() {
                    b.push(c);
                }
            }
            _ => {}
        }
        return;
    }
    match code {
        KeyCode::Esc | KeyCode::Char('q') => app.screen = Screen::Menu,
        KeyCode::Up | KeyCode::Char('k') => {
            if app.settings_idx > 0 {
                app.settings_idx -= 1;
            }
        }
        KeyCode::Down | KeyCode::Char('j') => {
            if app.settings_idx + 1 < SETTINGS_FIELDS.len() {
                app.settings_idx += 1;
            }
        }
        KeyCode::Enter => activate_setting(app),
        _ => {}
    }
}

fn activate_setting(app: &mut App) {
    match app.settings_idx {
        0 => app.settings_buf = Some(app.cfg.new_per_day.to_string()),
        1 => app.settings_buf = Some(app.cfg.review_per_day.to_string()),
        2 => {
            app.cfg.accent = if app.cfg.accent == "us" { "uk".into() } else { "us".into() };
            app.save_config();
        }
        3 => {
            app.cfg.spelling_mode = !app.cfg.spelling_mode;
            app.save_config();
        }
        4 => {
            app.cfg.spelling_scope = match app.cfg.spelling_scope.as_str() {
                "weak" => "all".into(),
                "all" => "new_weak".into(),
                _ => "weak".into(),
            };
            app.save_config();
        }
        5 => app.settings_buf = Some(app.cfg.llm.base_url.clone()),
        6 => app.settings_buf = Some(app.cfg.llm.api_key.clone()),
        7 => app.settings_buf = Some(app.cfg.llm.model.clone()),
        8 => app.screen = Screen::BookPicker,
        _ => {}
    }
}

fn commit_setting(app: &mut App) {
    let buf = app.settings_buf.take().unwrap_or_default();
    match app.settings_idx {
        0 => {
            if let Ok(n) = buf.trim().parse::<u32>() {
                app.cfg.new_per_day = n;
            }
        }
        1 => {
            if let Ok(n) = buf.trim().parse::<u32>() {
                app.cfg.review_per_day = n;
            }
        }
        5 => app.cfg.llm.base_url = buf.trim().to_string(),
        6 => app.cfg.llm.api_key = buf.trim().to_string(),
        7 => app.cfg.llm.model = buf.trim().to_string(),
        _ => {}
    }
    app.save_config();
}

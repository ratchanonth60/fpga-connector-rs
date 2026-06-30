mod app;
mod packet;
mod serial;
mod ui;

use std::io;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use crossterm::{
    event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use ratatui::Terminal;

use app::App;
use serial::{FromWorker, ToWorker, serial_worker};
use ui::ui;

fn main() -> io::Result<()> {
    let (to_worker, worker_rx) = mpsc::channel::<ToWorker>();
    let (worker_tx, from_worker) = mpsc::channel::<FromWorker>();
    let handle = thread::spawn(move || serial_worker(worker_rx, worker_tx));

    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let backend = ratatui::backend::CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let mut app = App::new(to_worker, from_worker);
    let res = run(&mut terminal, &mut app);

    // Restore terminal even on error.
    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    terminal.show_cursor()?;

    // Dropping app drops `tx` → worker's recv returns Disconnected → thread exits.
    drop(app);
    let _ = handle.join();

    res
}

fn run<B: ratatui::backend::Backend>(terminal: &mut Terminal<B>, app: &mut App) -> io::Result<()> {
    loop {
        app.pump();
        terminal.draw(|f| ui(f, app))?;

        // Short poll keeps the UI repainting for worker events (tx counter, logs)
        // without blocking — async feel.
        if !event::poll(Duration::from_millis(50))? {
            continue;
        }
        let Event::Key(key) = event::read()? else {
            continue;
        };
        if key.kind != KeyEventKind::Press {
            continue;
        }

        let big = key.modifiers.contains(KeyModifiers::SHIFT);
        let step = if big { 100 } else { 10 };

        match key.code {
            // Direct numeric entry on the focused thruster.
            KeyCode::Char(c) if c.is_ascii_digit() => app.input_digit(c),
            KeyCode::Enter => app.commit_input(),
            KeyCode::Backspace => app.input_backspace(),
            // Esc cancels typing if editing, otherwise quits.
            KeyCode::Esc => {
                if !app.cancel_input() {
                    return Ok(());
                }
            }
            KeyCode::Char('q') => return Ok(()),
            KeyCode::Up | KeyCode::BackTab => app.focus_prev(),
            KeyCode::Down | KeyCode::Tab => app.focus_next(),
            KeyCode::Left | KeyCode::Char('-') => app.adjust(-step),
            KeyCode::Right | KeyCode::Char('+') | KeyCode::Char('=') => app.adjust(step),
            KeyCode::Char(' ') => app.toggle_damper(),
            KeyCode::Char('s') => app.send_once(),
            KeyCode::Char('l') => app.toggle_auto_send(),
            KeyCode::Char('m') => app.toggle_stream(),
            KeyCode::Char('D') => app.toggle_debug(),
            KeyCode::Char('v') => app.verify(),
            KeyCode::Char('c') => app.reconnect(),
            KeyCode::Char('d') => app.disconnect(),
            KeyCode::Char('r') => app.refresh_ports(),
            _ => {}
        }
    }
}

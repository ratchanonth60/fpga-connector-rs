//! ratatui rendering. Pure functions of `&App` → frame.

use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Gauge, Paragraph},
};

use crate::app::{App, Field};
use crate::packet::MAX_DURATION;

pub fn ui(f: &mut Frame, app: &App) {
    // Top status bar, central two-column body, bottom help line.
    let outer = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(5), // connection / status
            Constraint::Min(0),    // body
            Constraint::Length(1), // help
        ])
        .split(f.area());

    render_conn(f, outer[0], app);

    // Body: left = controls, right = monitor.
    let body = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Length(40), Constraint::Min(20)])
        .split(outer[1]);

    // Left column: 4 thruster gauges + damper.
    let left = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3), // T0
            Constraint::Length(3), // T1
            Constraint::Length(3), // T2
            Constraint::Length(3), // T3
            Constraint::Length(3), // damper
            Constraint::Min(0),    // spacer
        ])
        .split(body[0]);
    for i in 0..4 {
        render_thruster(f, left[i], app, i);
    }
    render_damper(f, left[4], app);

    // Right column: packet preview on top, console fills the rest.
    let right = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(4)])
        .split(body[1]);
    render_preview(f, right[0], app);
    render_log(f, right[1], app);

    render_help(f, outer[2]);
}

fn focus_style(active: bool) -> Style {
    if active {
        Style::default()
            .fg(Color::Yellow)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default()
    }
}

fn render_conn(f: &mut Frame, area: Rect, app: &App) {
    let (port_name, port_desc, usb) = match app.current_port() {
        Some(p) => (p.name.as_str(), p.desc.as_str(), p.is_usb),
        None => ("<none>", "no serial ports — plug USB-UART, press r", false),
    };
    let (conn_txt, conn_color) = if app.connected {
        ("CONNECTED", Color::Green)
    } else {
        ("disconnected", Color::Red)
    };
    let (auto_txt, auto_color) = if app.auto_send {
        ("AUTO", Color::Green)
    } else {
        ("auto", Color::DarkGray)
    };
    let (stream_txt, stream_color) = if app.stream {
        ("STREAM", Color::Yellow)
    } else {
        ("stream", Color::DarkGray)
    };
    let lines = vec![
        Line::from(vec![
            Span::styled("Port: ", focus_style(app.focus == Field::Port)),
            Span::styled(port_name, focus_style(app.focus == Field::Port)),
            Span::raw("  "),
            Span::styled(
                port_desc,
                Style::default().fg(if usb { Color::Cyan } else { Color::DarkGray }),
            ),
        ]),
        Line::from(vec![
            Span::styled("Baud: ", focus_style(app.focus == Field::Baud)),
            Span::styled(
                app.baud().to_string(),
                focus_style(app.focus == Field::Baud),
            ),
            Span::raw(format!("   ({} ports)", app.ports.len())),
        ]),
        Line::from(vec![
            Span::styled(conn_txt, Style::default().fg(conn_color)),
            Span::raw("  "),
            Span::styled(auto_txt, Style::default().fg(auto_color)),
            Span::raw(" "),
            Span::styled(stream_txt, Style::default().fg(stream_color)),
            Span::raw(format!("  tx: {}  rx: {}  ", app.tx_count, app.rx_count)),
            Span::styled(
                if app.debug { "DEBUG" } else { "" },
                Style::default()
                    .fg(Color::Magenta)
                    .add_modifier(Modifier::BOLD),
            ),
        ]),
    ];
    let p =
        Paragraph::new(lines).block(Block::default().borders(Borders::ALL).title(" Connection "));
    f.render_widget(p, area);
}

fn render_thruster(f: &mut Frame, area: Rect, app: &App, i: usize) {
    let field = [Field::T0, Field::T1, Field::T2, Field::T3][i];
    let val = app.thrusters[i];
    let ratio = val as f64 / MAX_DURATION as f64;
    let active = app.focus == field;
    // While typing on this channel, show the live digit buffer + cursor.
    let editing = active && app.input.is_some();
    let label = match &app.input {
        Some(buf) if active => format!("▶{buf}_ ms"),
        _ => format!("{val} ms"),
    };
    let bar_color = if editing {
        Color::Magenta
    } else if active {
        Color::Yellow
    } else {
        Color::Cyan
    };
    let g = Gauge::default()
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(Span::styled(format!(" Thruster {i} "), focus_style(active)))
                .border_style(focus_style(active)),
        )
        .gauge_style(Style::default().fg(bar_color))
        .ratio(ratio)
        .label(label);
    f.render_widget(g, area);
}

fn render_damper(f: &mut Frame, area: Rect, app: &App) {
    let active = app.focus == Field::Damper;
    let (txt, color) = if app.damper {
        ("OPEN", Color::Green)
    } else {
        ("CLOSED", Color::Red)
    };
    let p = Paragraph::new(Line::from(vec![
        Span::raw("Damper: "),
        Span::styled(txt, Style::default().fg(color).add_modifier(Modifier::BOLD)),
    ]))
    .block(
        Block::default()
            .borders(Borders::ALL)
            .title(Span::styled(" Damper ", focus_style(active)))
            .border_style(focus_style(active)),
    );
    f.render_widget(p, area);
}

fn render_preview(f: &mut Frame, area: Rect, app: &App) {
    let bytes = app.build_packet().encode();
    let colors = [
        (0..1, Color::Magenta),  // header
        (1..2, Color::Green),    // flags
        (2..4, Color::Cyan),     // T0
        (4..6, Color::Blue),     // T1
        (6..8, Color::Cyan),     // T2
        (8..10, Color::Blue),    // T3
        (10..11, Color::Yellow), // checksum
    ];
    let mut spans = Vec::new();
    for (range, color) in colors {
        for idx in range {
            spans.push(Span::styled(
                format!("{:02X} ", bytes[idx]),
                Style::default().fg(color),
            ));
        }
    }
    let p = Paragraph::new(Line::from(spans)).block(
        Block::default()
            .borders(Borders::ALL)
            .title(" Packet Preview (HDR FLG T0 T1 T2 T3 XOR) "),
    );
    f.render_widget(p, area);
}

fn render_log(f: &mut Frame, area: Rect, app: &App) {
    let inner_h = area.height.saturating_sub(2) as usize;
    let start = app.log.len().saturating_sub(inner_h);
    let lines: Vec<Line> = app.log[start..]
        .iter()
        .map(|l| Line::styled(l.as_str(), Style::default().fg(log_color(l))))
        .collect();
    let p = Paragraph::new(lines).block(
        Block::default()
            .borders(Borders::ALL)
            .title(" Console (debug) "),
    );
    f.render_widget(p, area);
}

/// Console line color by prefix.
fn log_color(line: &str) -> Color {
    if line.starts_with("RX") {
        Color::Green
    } else if line.starts_with("[err]") || line.starts_with("[fail]") {
        Color::Red
    } else if line.starts_with("[ok]") || line.starts_with("[conn]") {
        Color::Cyan
    } else if line.starts_with("TX") || line.starts_with("tx") {
        Color::Blue
    } else if line.starts_with("[debug]")
        || line.starts_with("[auto]")
        || line.starts_with("[stream]")
    {
        Color::Magenta
    } else {
        Color::Gray
    }
}

fn render_help(f: &mut Frame, area: Rect) {
    let p = Paragraph::new(
        "↑↓/Tab focus  ←→ -/+ adjust(Shift±100)  0-9 type Enter set  Space damper  s send  l AUTO  m STREAM  D debug  v verify  c connect  d disconnect  q quit",
    )
    .style(Style::default().fg(Color::DarkGray));
    f.render_widget(p, area);
}

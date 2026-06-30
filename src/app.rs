//! UI-side application state and the field-focus model.

use std::sync::mpsc::{Receiver, Sender};

use crate::packet::{MAX_DURATION, Packet};
use crate::serial::{FromWorker, PortEntry, ToWorker, hex, list_ports};

pub const BAUD_RATES: [u32; 4] = [9600, 115200, 921600, 1_000_000];
const LOG_MAX: usize = 100;

#[derive(Clone, Copy, PartialEq)]
pub enum Field {
    Port,
    Baud,
    T0,
    T1,
    T2,
    T3,
    Damper,
}

impl Field {
    const ALL: [Field; 7] = [
        Field::Port,
        Field::Baud,
        Field::T0,
        Field::T1,
        Field::T2,
        Field::T3,
        Field::Damper,
    ];

    pub fn next(self) -> Field {
        let i = Self::ALL.iter().position(|&f| f == self).unwrap();
        Self::ALL[(i + 1) % Self::ALL.len()]
    }

    pub fn prev(self) -> Field {
        let i = Self::ALL.iter().position(|&f| f == self).unwrap();
        Self::ALL[(i + Self::ALL.len() - 1) % Self::ALL.len()]
    }

    fn thruster_idx(self) -> Option<usize> {
        match self {
            Field::T0 => Some(0),
            Field::T1 => Some(1),
            Field::T2 => Some(2),
            Field::T3 => Some(3),
            _ => None,
        }
    }
}

pub struct App {
    pub ports: Vec<PortEntry>,
    pub selected_port: usize,
    pub baud_idx: usize,
    pub thrusters: [u16; 4],
    pub damper: bool,
    pub focus: Field,
    pub log: Vec<String>,
    pub auto_send: bool,
    pub stream: bool,
    pub debug: bool,
    /// Digit buffer for the focused thruster while typing a value directly.
    pub input: Option<String>,
    pub connected: bool,
    pub tx_count: u64,
    pub rx_count: u64,
    tx: Sender<ToWorker>,
    rx: Receiver<FromWorker>,
}

impl App {
    pub fn new(tx: Sender<ToWorker>, rx: Receiver<FromWorker>) -> Self {
        let ports = list_ports();
        // FT2232 boards (Basys 3 / Digilent) expose two ttyUSB: interface 00 is
        // JTAG, interface 01 is the UART — and the UART always enumerates last.
        // ponytail: default to the last port; user can still cycle with ←/→.
        let selected_port = ports.len().saturating_sub(1);
        let mut app = App {
            ports,
            selected_port,
            baud_idx: 1, // 115200
            thrusters: [0; 4],
            damper: false,
            focus: Field::T0,
            log: Vec::new(),
            auto_send: false,
            stream: false,
            debug: false,
            input: None,
            connected: false,
            tx_count: 0,
            rx_count: 0,
            tx,
            rx,
        };
        app.reconnect(); // auto-open the UART port at startup
        app
    }

    pub fn baud(&self) -> u32 {
        BAUD_RATES[self.baud_idx]
    }

    pub fn current_port(&self) -> Option<&PortEntry> {
        self.ports.get(self.selected_port)
    }

    pub fn build_packet(&self) -> Packet {
        Packet {
            damper: self.damper,
            thrusters: self.thrusters,
        }
    }

    fn log_line(&mut self, s: String) {
        self.log.push(s);
        if self.log.len() > LOG_MAX {
            let drop = self.log.len() - LOG_MAX;
            self.log.drain(0..drop);
        }
    }

    /// Push the current packet to the worker so LIVE streaming uses fresh data.
    pub fn sync_packet(&self) {
        let _ = self.tx.send(ToWorker::Packet(self.build_packet().encode()));
    }

    pub fn reconnect(&mut self) {
        match self.current_port() {
            Some(p) => {
                let _ = self.tx.send(ToWorker::Connect {
                    port: p.name.clone(),
                    baud: self.baud(),
                });
            }
            None => self.log_line("[err] no port selected".into()),
        }
    }

    pub fn disconnect(&self) {
        let _ = self.tx.send(ToWorker::Disconnect);
    }

    pub fn verify(&mut self) {
        match self.current_port() {
            Some(p) => {
                let _ = self.tx.send(ToWorker::Verify {
                    port: p.name.clone(),
                    baud: self.baud(),
                });
            }
            None => self.log_line("[err] no port selected".into()),
        }
    }

    /// Send-on-change: write one packet whenever a value changes (one-shot).
    pub fn toggle_auto_send(&mut self) {
        self.auto_send = !self.auto_send;
        if self.auto_send && !self.connected {
            self.reconnect();
        }
        let _ = self.tx.send(ToWorker::AutoSend(self.auto_send));
        if self.auto_send {
            self.sync_packet(); // push current state once on enable
        }
    }

    /// Fixed-rate streaming: re-fire latest packet at STREAM_INTERVAL.
    pub fn toggle_stream(&mut self) {
        self.stream = !self.stream;
        if self.stream && !self.connected {
            self.reconnect();
        }
        let _ = self.tx.send(ToWorker::Stream(self.stream));
    }

    pub fn toggle_debug(&mut self) {
        self.debug = !self.debug;
        let _ = self.tx.send(ToWorker::Verbose(self.debug));
    }

    pub fn send_once(&mut self) {
        self.commit_input(); // flush any typed digits into the packet first
        // Auto-connect if needed; channel is FIFO so Connect runs before SendOnce.
        if !self.connected {
            self.reconnect();
        }
        let _ = self
            .tx
            .send(ToWorker::SendOnce(self.build_packet().encode()));
    }

    pub fn toggle_damper(&mut self) {
        self.damper = !self.damper;
        self.sync_packet();
    }

    pub fn refresh_ports(&mut self) {
        self.ports = list_ports();
        if self.selected_port >= self.ports.len() {
            self.selected_port = 0;
        }
        self.log_line(format!("[ports] refreshed: {} found", self.ports.len()));
    }

    /// Drain worker events into UI state. Call once per frame.
    pub fn pump(&mut self) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                FromWorker::Log(s) => self.log_line(s),
                FromWorker::Connected(c) => self.connected = c,
                FromWorker::Tx => self.tx_count += 1,
                FromWorker::Rx(bytes) => {
                    self.rx_count += bytes.len() as u64;
                    // FPGA (CMD_TOP) replies 0x06=ACK (valid), 0x15=NACK (bad checksum).
                    let tag = match bytes.first() {
                        Some(0x06) => "ACK ✓ ",
                        Some(0x15) => "NACK ✗ (checksum) ",
                        _ => "",
                    };
                    self.log_line(format!("RX {tag}{}  |{}", hex(&bytes), ascii(&bytes)));
                }
            }
        }
    }

    // ── Direct numeric entry for the focused thruster ──────────────────────

    /// Append a typed digit (max 4 → up to 9999, clamped on commit).
    pub fn input_digit(&mut self, c: char) {
        if self.focus.thruster_idx().is_none() {
            return;
        }
        let buf = self.input.get_or_insert_with(String::new);
        if buf.len() < 4 {
            buf.push(c);
        }
    }

    pub fn input_backspace(&mut self) {
        if let Some(buf) = self.input.as_mut() {
            buf.pop();
        }
    }

    /// Commit the typed value to the focused thruster (clamped). No-op if not
    /// editing. Called before any focus change / send so nothing is lost.
    pub fn commit_input(&mut self) {
        let Some(buf) = self.input.take() else { return };
        let Some(i) = self.focus.thruster_idx() else { return };
        if let Ok(v) = buf.parse::<u32>() {
            self.thrusters[i] = v.min(MAX_DURATION as u32) as u16;
            self.sync_packet();
        }
    }

    /// Cancel typing. Returns true if it consumed an active edit (so Esc only
    /// quits when not editing).
    pub fn cancel_input(&mut self) -> bool {
        self.input.take().is_some()
    }

    pub fn focus_next(&mut self) {
        self.commit_input();
        self.focus = self.focus.next();
    }

    pub fn focus_prev(&mut self) {
        self.commit_input();
        self.focus = self.focus.prev();
    }

    /// Adjust the focused field. Reconnects on port/baud change.
    pub fn adjust(&mut self, delta: i32) {
        self.commit_input(); // typed digits win before +/- nudges
        match self.focus {
            Field::Port => {
                if !self.ports.is_empty() {
                    let n = self.ports.len() as i32;
                    self.selected_port =
                        (((self.selected_port as i32 + delta) % n + n) % n) as usize;
                    self.reconnect();
                }
            }
            Field::Baud => {
                let n = BAUD_RATES.len() as i32;
                self.baud_idx = (((self.baud_idx as i32 + delta) % n + n) % n) as usize;
                self.reconnect();
            }
            Field::Damper => self.damper = !self.damper,
            f => {
                if let Some(i) = f.thruster_idx() {
                    let v = self.thrusters[i] as i32 + delta;
                    self.thrusters[i] = v.clamp(0, MAX_DURATION as i32) as u16;
                }
            }
        }
        self.sync_packet();
    }
}

/// Printable-ASCII view of bytes for the debug console; non-printable → '.'.
fn ascii(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|&b| {
            if (0x20..0x7f).contains(&b) {
                b as char
            } else {
                '.'
            }
        })
        .collect()
}

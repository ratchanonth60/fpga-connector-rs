//! Async serial worker + port discovery.
//!
//! The worker owns the blocking serial handle on its own thread so the UI
//! thread never blocks on I/O. While LIVE is on it streams the latest packet
//! at [`STREAM_INTERVAL`], which doubles as a watchdog tick for the FPGA.

use std::io::Read;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use serialport::{SerialPort, SerialPortType};

use crate::packet::Packet;

/// LIVE streaming rate. 20 Hz keeps the FPGA fed and acts as a watchdog tick.
pub const STREAM_INTERVAL: Duration = Duration::from_millis(50);

/// Commands sent from the UI thread to the serial worker.
pub enum ToWorker {
    Connect { port: String, baud: u32 },
    Disconnect,
    Verify { port: String, baud: u32 },
    Packet([u8; 11]), // latest desired packet; written now if auto-send is on
    AutoSend(bool),   // write once on every Packet change (one-shot semantics)
    Stream(bool),     // write latest at STREAM_INTERVAL (fixed-rate re-fire)
    SendOnce([u8; 11]),
    Verbose(bool), // log every streamed TX
}

/// Events sent from the worker back to the UI thread.
pub enum FromWorker {
    Log(String),
    Connected(bool),
    Tx,           // one packet written
    Rx(Vec<u8>),  // bytes received from FPGA
}

pub fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn open(port: &str, baud: u32) -> serialport::Result<Box<dyn SerialPort>> {
    serialport::new(port, baud)
        .timeout(Duration::from_millis(200))
        .open()
}

/// Write `bytes`; on error drop the handle and report disconnect. Returns true
/// on success.
fn write(conn: &mut Option<Box<dyn SerialPort>>, bytes: &[u8], tx: &Sender<FromWorker>) -> bool {
    match conn.as_mut() {
        Some(c) => match c.write_all(bytes) {
            Ok(()) => {
                let _ = c.flush(); // best-effort drain; ignore driver errors
                let _ = tx.send(FromWorker::Tx);
                true
            }
            Err(e) => {
                let _ = tx.send(FromWorker::Log(format!("[err] write: {e}")));
                *conn = None;
                let _ = tx.send(FromWorker::Connected(false));
                false
            }
        },
        None => {
            let _ = tx.send(FromWorker::Log("[err] not connected".into()));
            false
        }
    }
}

/// Non-blocking read of any pending RX bytes. Forwards them to the UI as
/// `FromWorker::Rx`. Read errors drop the handle (treated as disconnect).
fn poll_rx(conn: &mut Option<Box<dyn SerialPort>>, tx: &Sender<FromWorker>) {
    let Some(c) = conn.as_mut() else { return };
    let n = match c.bytes_to_read() {
        Ok(n) if n > 0 => n as usize,
        Ok(_) => return,
        Err(e) => {
            let _ = tx.send(FromWorker::Log(format!("[err] rx avail: {e}")));
            *conn = None;
            let _ = tx.send(FromWorker::Connected(false));
            return;
        }
    };
    let mut buf = vec![0u8; n];
    match c.read(&mut buf) {
        Ok(k) if k > 0 => {
            buf.truncate(k);
            let _ = tx.send(FromWorker::Rx(buf));
        }
        Ok(_) => {}
        Err(ref e) if e.kind() == std::io::ErrorKind::TimedOut => {}
        Err(e) => {
            let _ = tx.send(FromWorker::Log(format!("[err] rx read: {e}")));
            *conn = None;
            let _ = tx.send(FromWorker::Connected(false));
        }
    }
}

pub fn serial_worker(rx: Receiver<ToWorker>, tx: Sender<FromWorker>) {
    let mut conn: Option<Box<dyn SerialPort>> = None;
    let mut latest: [u8; 11] = Packet {
        damper: false,
        thrusters: [0; 4],
    }
    .encode();
    let mut auto_send = false;
    let mut stream = false;
    let mut verbose = false;

    loop {
        // Drain anything the FPGA sent back (non-blocking), forward to UI.
        poll_rx(&mut conn, &tx);

        // recv_timeout doubles as the LIVE stream tick.
        match rx.recv_timeout(STREAM_INTERVAL) {
            Ok(cmd) => match cmd {
                ToWorker::Connect { port, baud } => match open(&port, baud) {
                    Ok(h) => {
                        conn = Some(h);
                        let _ = tx.send(FromWorker::Connected(true));
                        let _ = tx.send(FromWorker::Log(format!("[conn] open {port} @ {baud}")));
                    }
                    Err(e) => {
                        conn = None;
                        let _ = tx.send(FromWorker::Connected(false));
                        let _ = tx.send(FromWorker::Log(format!("[err] open {port}: {e}")));
                    }
                },
                ToWorker::Disconnect => {
                    conn = None;
                    let _ = tx.send(FromWorker::Connected(false));
                    let _ = tx.send(FromWorker::Log("[conn] disconnected".into()));
                }
                ToWorker::Verify { port, baud } => match open(&port, baud) {
                    Ok(_) => {
                        let _ = tx.send(FromWorker::Log(format!("[ok] {port} opens @ {baud}")));
                    }
                    Err(e) => {
                        let _ = tx.send(FromWorker::Log(format!("[fail] {port}: {e}")));
                    }
                },
                ToWorker::Packet(p) => {
                    latest = p;
                    // Send-on-change: write one packet per change (one-shot pulse).
                    if auto_send && conn.is_some() && write(&mut conn, &p, &tx) && verbose {
                        let _ = tx.send(FromWorker::Log(format!("tx {}", hex(&p))));
                    }
                }
                ToWorker::AutoSend(on) => {
                    auto_send = on;
                    let _ = tx.send(FromWorker::Log(format!(
                        "[auto] send-on-change {}",
                        if on { "ON" } else { "OFF" }
                    )));
                }
                ToWorker::Stream(on) => {
                    stream = on;
                    let _ = tx.send(FromWorker::Log(format!(
                        "[stream] fixed-rate {}",
                        if on { "ON" } else { "OFF" }
                    )));
                }
                ToWorker::Verbose(on) => {
                    verbose = on;
                    let _ = tx.send(FromWorker::Log(format!(
                        "[debug] verbose {}",
                        if on { "ON" } else { "OFF" }
                    )));
                }
                ToWorker::SendOnce(p) => {
                    latest = p;
                    if write(&mut conn, &p, &tx) {
                        let _ = tx.send(FromWorker::Log(format!("TX {}", hex(&p))));
                    }
                }
            },
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if stream && conn.is_some() && write(&mut conn, &latest, &tx) && verbose {
                    let _ = tx.send(FromWorker::Log(format!("tx {}", hex(&latest))));
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => return, // UI gone, exit
        }
    }
}

// ── Port discovery ─────────────────────────────────────────────────────────

pub struct PortEntry {
    pub name: String,
    pub desc: String,
    pub is_usb: bool,
}

pub fn list_ports() -> Vec<PortEntry> {
    let ports = match serialport::available_ports() {
        Ok(p) => p,
        Err(_) => return Vec::new(),
    };
    ports
        .into_iter()
        .map(|p| {
            let (desc, is_usb) = match p.port_type {
                SerialPortType::UsbPort(info) => {
                    let prod = info.product.unwrap_or_else(|| "?".into());
                    let manu = info.manufacturer.unwrap_or_else(|| "?".into());
                    let serial = info.serial_number.unwrap_or_else(|| "?".into());
                    (
                        format!(
                            "USB {:04x}:{:04x} {prod} [{manu}] sn:{serial}",
                            info.vid, info.pid
                        ),
                        true,
                    )
                }
                SerialPortType::PciPort => ("PCI".into(), false),
                SerialPortType::BluetoothPort => ("Bluetooth".into(), false),
                SerialPortType::Unknown => ("non-USB".into(), false),
            };
            PortEntry {
                name: p.port_name,
                desc,
                is_usb,
            }
        })
        .collect()
}

//! Optional Discord Rich Presence via the local Discord IPC socket.
//!
//! Speaks Discord's binary-framed JSON IPC protocol directly over the local
//! Unix socket (Linux) or named pipe (Windows) with no extra dependencies.
//! Every call is best-effort and never blocks the UI thread when run via
//! [`RichPresence`].

use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::json;

const OP_HANDSHAKE: u32 = 0;
const OP_FRAME: u32 = 1;
const MAX_IPC_SLOTS: u8 = 10;

/// Status shown on Discord while cm-rs or Assetto Corsa is running.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Presence {
    pub details: String,
    pub state: Option<String>,
    /// Unix epoch seconds when the activity started.
    pub start_timestamp: Option<u64>,
}

impl Presence {
    pub fn idle() -> Self {
        Self {
            details: "In Content Manager".into(),
            state: Some("Browsing".into()),
            start_timestamp: None,
        }
    }

    pub fn playing(details: impl Into<String>, state: impl Into<String>) -> Self {
        let start_timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .map(|d| d.as_secs());
        Self {
            details: details.into(),
            state: Some(state.into()),
            start_timestamp,
        }
    }
}

enum Command {
    Configure { enabled: bool, app_id: String },
    Set(Option<Presence>),
    Shutdown,
}

/// Background worker that owns the Discord IPC connection and applies updates.
pub struct RichPresence {
    tx: Sender<Command>,
}

impl RichPresence {
    pub fn new(enabled: bool, app_id: String) -> Self {
        let (tx, rx) = mpsc::channel();
        let _ = thread::Builder::new()
            .name("cm-discord-rpc".into())
            .spawn(move || worker_loop(rx, enabled, app_id));
        Self { tx }
    }

    pub fn configure(&self, enabled: bool, app_id: String) {
        let _ = self.tx.send(Command::Configure { enabled, app_id });
    }

    pub fn set(&self, presence: Option<Presence>) {
        let _ = self.tx.send(Command::Set(presence));
    }
}

impl Drop for RichPresence {
    fn drop(&mut self) {
        let _ = self.tx.send(Command::Shutdown);
    }
}

fn worker_loop(rx: mpsc::Receiver<Command>, mut enabled: bool, mut app_id: String) {
    let mut conn: Option<IpcConn> = None;
    let mut current: Option<Presence> = None;
    let mut nonce: u64 = 0;

    let apply = |conn: &mut Option<IpcConn>,
                 enabled: bool,
                 app_id: &str,
                 current: &Option<Presence>,
                 nonce: &mut u64| {
        if !enabled || app_id.trim().is_empty() {
            if let Some(mut c) = conn.take() {
                *nonce = nonce.wrapping_add(1);
                let _ = send_activity(&mut c, None, *nonce);
            }
            return;
        }
        if conn.is_none() {
            *conn = connect(app_id.trim());
        }
        let Some(c) = conn.as_mut() else {
            return;
        };
        *nonce = nonce.wrapping_add(1);
        if send_activity(c, current.as_ref(), *nonce).is_err() {
            *conn = None;
        }
    };

    while let Ok(cmd) = rx.recv() {
        match cmd {
            Command::Configure {
                enabled: new_enabled,
                app_id: new_app_id,
            } => {
                let id_changed = new_app_id.trim() != app_id.trim();
                enabled = new_enabled;
                app_id = new_app_id;
                if (id_changed || !enabled)
                    && let Some(mut c) = conn.take()
                {
                    nonce = nonce.wrapping_add(1);
                    let _ = send_activity(&mut c, None, nonce);
                }
                apply(&mut conn, enabled, &app_id, &current, &mut nonce);
            }
            Command::Set(presence) => {
                if presence != current {
                    current = presence;
                    apply(&mut conn, enabled, &app_id, &current, &mut nonce);
                }
            }
            Command::Shutdown => {
                if let Some(mut c) = conn.take() {
                    nonce = nonce.wrapping_add(1);
                    let _ = send_activity(&mut c, None, nonce);
                }
                break;
            }
        }
    }
}

fn send_activity(conn: &mut IpcConn, presence: Option<&Presence>, nonce: u64) -> std::io::Result<()> {
    let activity = presence.map(|p| {
        let mut obj = serde_json::Map::new();
        obj.insert("details".into(), json!(p.details));
        if let Some(state) = &p.state {
            obj.insert("state".into(), json!(state));
        }
        if let Some(start) = p.start_timestamp {
            obj.insert("timestamps".into(), json!({ "start": start }));
        }
        serde_json::Value::Object(obj)
    });
    let payload = json!({
        "cmd": "SET_ACTIVITY",
        "args": {
            "pid": std::process::id(),
            "activity": activity,
        },
        "nonce": nonce.to_string(),
    });
    write_frame(conn, OP_FRAME, &payload)?;
    let _ = read_frame(conn);
    Ok(())
}

fn write_frame(conn: &mut IpcConn, opcode: u32, payload: &serde_json::Value) -> std::io::Result<()> {
    let bytes = serde_json::to_vec(payload)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let mut header = [0u8; 8];
    header[0..4].copy_from_slice(&opcode.to_le_bytes());
    header[4..8].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
    conn.write_all(&header)?;
    conn.write_all(&bytes)?;
    conn.flush()
}

fn read_frame(conn: &mut IpcConn) -> std::io::Result<Vec<u8>> {
    let mut header = [0u8; 8];
    conn.read_exact(&mut header)?;
    let len = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
    if len > 1 << 20 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "discord ipc frame too large",
        ));
    }
    let mut buf = vec![0u8; len];
    conn.read_exact(&mut buf)?;
    Ok(buf)
}

#[cfg(unix)]
type IpcConn = std::os::unix::net::UnixStream;

#[cfg(windows)]
type IpcConn = std::fs::File;

#[cfg(unix)]
fn connect(app_id: &str) -> Option<IpcConn> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    for var in ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"] {
        if let Some(val) = std::env::var_os(var) {
            let p = PathBuf::from(val);
            if !dirs.contains(&p) {
                dirs.push(p);
            }
        }
    }
    let tmp = PathBuf::from("/tmp");
    if !dirs.contains(&tmp) {
        dirs.push(tmp);
    }
    let handshake = json!({
        "v": 1,
        "client_id": app_id,
    });
    for dir in dirs {
        for slot in 0..MAX_IPC_SLOTS {
            let candidates = [
                dir.join(format!("discord-ipc-{slot}")),
                dir.join(format!("app/com.discordapp.Discord/discord-ipc-{slot}")),
                dir.join(format!("snap.discord/discord-ipc-{slot}")),
            ];
            for path in candidates {
                if let Ok(mut stream) = std::os::unix::net::UnixStream::connect(&path) {
                    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
                    let _ = stream.set_write_timeout(Some(std::time::Duration::from_secs(2)));
                    if write_frame(&mut stream, OP_HANDSHAKE, &handshake).is_ok()
                        && read_frame(&mut stream).is_ok()
                    {
                        return Some(stream);
                    }
                }
            }
        }
    }
    None
}

#[cfg(windows)]
fn connect(app_id: &str) -> Option<IpcConn> {
    let handshake = json!({
        "v": 1,
        "client_id": app_id,
    });
    for slot in 0..MAX_IPC_SLOTS {
        let path = format!(r"\\.\pipe\discord-ipc-{slot}");
        if let Ok(mut pipe) = std::fs::OpenOptions::new().read(true).write(true).open(&path) {
            if write_frame(&mut pipe, OP_HANDSHAKE, &handshake).is_ok()
                && read_frame(&mut pipe).is_ok()
            {
                return Some(pipe);
            }
        }
    }
    None
}

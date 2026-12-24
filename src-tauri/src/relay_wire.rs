//! The relay's WebSocket frames as both ends read them: the relay server (relay_server.rs) and every client of it, the
//! masters and handlers in this app and the phone's core (mobile/rust compiles this file as it is). Only std and
//! tungstenite here, so the phone build needs nothing of the server.

use std::time::Duration;
use tungstenite::{Message, WebSocket};

/// rl1: every connection is pinged this often, both ways, so a link that died quietly (wifi, sleep, a router that
/// forgot it) is found.
pub const PING_EVERY: Duration = Duration::from_secs(30);
/// rl1: a connection nothing came from for this long is gone; its sessions end on the other side too.
pub const SILENT: Duration = Duration::from_secs(90);

/// The connection ended, and why (rl3: the relay logs it).
#[derive(Debug)]
pub struct Gone(pub String);

/// What one read brought.
pub enum Frame {
    Text(String),
    /// PLAN-MULTI-RELAY 4: a pong, with what its ping carried (a client times its own pings by it).
    Pong(Vec<u8>),
    /// A ping or another frame: the other side is there.
    Other,
    /// Nothing within the short wait.
    Nothing,
}

/// Why the other side closed (rl3 words, the same for the relay and its clients).
pub fn closed_why(frame: Option<tungstenite::protocol::CloseFrame>) -> String {
    match frame {
        Some(f) if f.reason.is_empty() => {
            format!("closed by the other side ({})", u16::from(f.code))
        }
        Some(f) => format!(
            "closed by the other side ({}: {})",
            u16::from(f.code),
            f.reason
        ),
        None => "closed by the other side".into(),
    }
}

/// The next text message, None after a short wait, Err when the connection is gone.
pub fn read<S: std::io::Read + std::io::Write>(
    ws: &mut WebSocket<S>,
) -> Result<Option<String>, Gone> {
    Ok(match read_frame(ws)? {
        Frame::Text(t) => Some(t),
        _ => None,
    })
}

/// The next frame of any kind (a ping read here is answered by the WebSocket itself).
pub fn read_frame<S: std::io::Read + std::io::Write>(ws: &mut WebSocket<S>) -> Result<Frame, Gone> {
    match ws.read() {
        Ok(Message::Text(t)) => Ok(Frame::Text(t.as_str().to_string())),
        Ok(Message::Close(frame)) => Err(Gone(closed_why(frame))),
        Ok(Message::Pong(p)) => Ok(Frame::Pong(p.to_vec())),
        Ok(_) => Ok(Frame::Other),
        Err(tungstenite::Error::Io(e))
            if matches!(
                e.kind(),
                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
            ) =>
        {
            Ok(Frame::Nothing)
        }
        Err(e) => Err(Gone(format!("read failed: {e}"))),
    }
}

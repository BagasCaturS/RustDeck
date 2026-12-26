use std::io::{Read, Write};

use serde_json::{Value, json};

pub const OP_HANDSHAKE: u32 = 0;
pub const OP_FRAME: u32 = 1;
pub const OP_CLOSE: u32 = 2;
pub const OP_PING: u32 = 3;
pub const OP_PONG: u32 = 4;

const MAX_FRAME_LEN: usize = 16 * 1024 * 1024;

pub fn encode_frame(opcode: u32, payload: &Value) -> Result<Vec<u8>, String> {
    let body = serde_json::to_vec(payload).map_err(|e| format!("encode json failed: {e}"))?;
    if body.len() > MAX_FRAME_LEN {
        return Err("ipc payload too large".into());
    }
    let mut buf = Vec::with_capacity(8 + body.len());
    buf.extend_from_slice(&opcode.to_le_bytes());
    buf.extend_from_slice(&(body.len() as u32).to_le_bytes());
    buf.extend_from_slice(&body);
    Ok(buf)
}

pub fn write_frame<W: Write>(writer: &mut W, opcode: u32, payload: &Value) -> Result<(), String> {
    let frame = encode_frame(opcode, payload)?;
    writer
        .write_all(&frame)
        .map_err(|e| format!("ipc write failed: {e}"))?;
    writer.flush().map_err(|e| format!("ipc flush failed: {e}"))
}

pub fn read_frame<R: Read>(reader: &mut R) -> Result<(u32, Value), String> {
    let mut header = [0u8; 8];
    reader
        .read_exact(&mut header)
        .map_err(|e| format!("ipc header read failed: {e}"))?;

    let opcode = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
    let len = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
    if len > MAX_FRAME_LEN {
        return Err(format!("ipc frame length {len} exceeds limit"));
    }

    let mut body = vec![0u8; len];
    reader
        .read_exact(&mut body)
        .map_err(|e| format!("ipc body read failed: {e}"))?;
    let payload: Value =
        serde_json::from_slice(&body).map_err(|e| format!("ipc json parse failed: {e}"))?;
    Ok((opcode, payload))
}

pub fn handshake<RW: Read + Write>(pipe: &mut RW, client_id: &str) -> Result<Value, String> {
    let msg = json!({
        "v": 1,
        "client_id": client_id,
    });
    write_frame(pipe, OP_HANDSHAKE, &msg)?;
    let (op, resp) = read_frame(pipe)?;
    if op == OP_CLOSE {
        return Err(format!("discord closed pipe during handshake: {resp}"));
    }
    Ok(resp)
}

fn pipe_connect_error(access_denied: bool) -> String {
    if access_denied {
        "Discord Desktop RPC pipe exists but access is denied. Run RemoteDeck and Discord with the same privilege level (both normal or both administrator).".into()
    } else {
        "Discord Desktop RPC pipe not found (tried discord-ipc-0..9). Make sure Discord Desktop is running and its RPC module loaded; restart or reinstall Discord if the problem persists.".into()
    }
}

#[cfg(windows)]
pub fn connect_pipe() -> Result<std::fs::File, String> {
    let mut access_denied = false;
    for idx in 0..=9 {
        let path = format!(r"\\.\pipe\discord-ipc-{idx}");
        match std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
        {
            Ok(file) => return Ok(file),
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                access_denied = true;
            }
            Err(_) => {}
        }
    }
    Err(pipe_connect_error(access_denied))
}

#[cfg(windows)]
pub fn pipe_has_data(pipe: &std::fs::File) -> Result<bool, String> {
    use std::os::windows::io::AsRawHandle;

    use windows::Win32::{Foundation::HANDLE, System::Pipes::PeekNamedPipe};

    let mut available = 0u32;
    unsafe {
        PeekNamedPipe(
            HANDLE(pipe.as_raw_handle()),
            None,
            0,
            None,
            Some(&mut available),
            None,
        )
    }
    .map_err(|e| format!("ipc peek failed: {e}"))?;
    Ok(available > 0)
}

#[cfg(not(windows))]
pub fn pipe_has_data(_pipe: &std::fs::File) -> Result<bool, String> {
    Ok(true)
}

#[cfg(not(windows))]
pub fn connect_pipe() -> Result<std::fs::File, String> {
    Err("discord named pipe helper currently targets Windows".into())
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;
    use serde_json::Value;

    fn decode_from_bytes(bytes: &[u8]) -> Result<(u32, Value), String> {
        let mut cur = Cursor::new(bytes);
        read_frame(&mut cur)
    }

    #[test]
    fn round_trips_handshake_and_frame() {
        let payload = json!({ "v": 1, "client_id": "1234" });
        let bytes = encode_frame(OP_HANDSHAKE, &payload).unwrap();
        let (op, decoded) = decode_from_bytes(&bytes).unwrap();
        assert_eq!(op, OP_HANDSHAKE);
        assert_eq!(decoded, payload);

        let ping = json!({ "nonce": "abc" });
        let bytes = encode_frame(OP_PING, &ping).unwrap();
        let (op, decoded) = decode_from_bytes(&bytes).unwrap();
        assert_eq!(op, OP_PING);
        assert_eq!(decoded, ping);
    }

    #[test]
    fn rejects_truncated_and_oversized_frames() {
        assert!(decode_from_bytes(&[0, 0, 0]).is_err());

        let mut bad = Vec::new();
        bad.extend_from_slice(&OP_FRAME.to_le_bytes());
        bad.extend_from_slice(&((MAX_FRAME_LEN as u32) + 1).to_le_bytes());
        assert!(decode_from_bytes(&bad).is_err());
    }

    #[test]
    fn pipe_errors_are_actionable() {
        let missing = pipe_connect_error(false);
        assert!(missing.contains("RPC pipe not found"));
        assert!(missing.contains("reinstall Discord"));
        let denied = pipe_connect_error(true);
        assert!(denied.contains("access is denied"));
        assert!(denied.contains("same privilege level"));
    }
}

use std::io::{Cursor, Read, Write};

use serde_json::{Value, json};

#[allow(dead_code)]
pub const OP_HANDSHAKE: u32 = 0;
#[allow(dead_code)]
pub const OP_FRAME: u32 = 1;
#[allow(dead_code)]
pub const OP_CLOSE: u32 = 2;
#[allow(dead_code)]
pub const OP_PING: u32 = 3;
#[allow(dead_code)]
pub const OP_PONG: u32 = 4;

const MAX_FRAME_LEN: usize = 16 * 1024 * 1024;

#[allow(dead_code)]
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

#[allow(dead_code)]
pub fn write_frame<W: Write>(writer: &mut W, opcode: u32, payload: &Value) -> Result<(), String> {
    let frame = encode_frame(opcode, payload)?;
    writer
        .write_all(&frame)
        .map_err(|e| format!("ipc write failed: {e}"))?;
    writer.flush().map_err(|e| format!("ipc flush failed: {e}"))
}

#[allow(dead_code)]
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

#[allow(dead_code)]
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

#[cfg(windows)]
#[allow(dead_code)]
pub fn connect_pipe() -> Result<std::fs::File, String> {
    let mut last_err = String::new();
    for idx in 0..=9 {
        let path = format!(r"\\.\pipe\discord-ipc-{idx}");
        match std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
        {
            Ok(file) => return Ok(file),
            Err(e) => last_err = format!("{path}: {e}"),
        }
    }
    Err(format!("discord desktop ipc pipe not found ({last_err})"))
}

#[cfg(not(windows))]
#[allow(dead_code)]
pub fn connect_pipe() -> Result<std::fs::File, String> {
    Err("discord named pipe helper currently targets Windows".into())
}

#[allow(dead_code)]
pub fn decode_from_bytes(bytes: &[u8]) -> Result<(u32, Value), String> {
    let mut cur = Cursor::new(bytes);
    read_frame(&mut cur)
}

#[cfg(test)]
mod tests {
    use super::*;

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
}

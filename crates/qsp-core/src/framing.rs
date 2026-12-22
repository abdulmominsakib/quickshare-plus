use std::collections::HashMap;
use bytes::{BufMut, BytesMut};
use socket2::{SockRef, TcpKeepalive};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::error::{QspError, Result};

pub const SANE_FRAME_LENGTH: usize = 5 * 1024 * 1024;

/// Unfinished byte payloads one connection may keep in memory, by count and total size.
const MAX_OPEN_BYTE_PAYLOADS: usize = 64;
const MAX_BUFFERED_BYTES: usize = 2 * SANE_FRAME_LENGTH;

/// Payload id -> (declared total size, bytes received so far).
pub type PayloadBuffers = HashMap<i64, (i64, Vec<u8>)>;

/// Append a chunk to payload `id`. A peer can reach this before the user has accepted anything,
/// so memory is bounded across all payloads and never reserved from the declared size.
pub fn buffer_byte_chunk(
    bufs: &mut PayloadBuffers,
    id: i64,
    declared_total: i64,
    body: &[u8],
) -> Result<()> {
    let buffered: usize = bufs.values().map(|(_, b)| b.len()).sum();
    if buffered + body.len() > MAX_BUFFERED_BYTES
        || (!bufs.contains_key(&id) && bufs.len() >= MAX_OPEN_BYTE_PAYLOADS)
    {
        return Err(QspError::Protocol("Too much unfinished payload data".into()));
    }
    let entry = bufs.entry(id).or_insert_with(|| (declared_total, Vec::new()));
    if entry.1.len() + body.len() > SANE_FRAME_LENGTH {
        return Err(QspError::Protocol("Byte payload exceeds limit".into()));
    }
    entry.1.extend_from_slice(body);
    Ok(())
}
pub const SOCKET_BUFFER_BYTES: usize = 2 * 1024 * 1024;
pub const FILE_CHUNK_SIZE: usize = 512 * 1024;

/// Apply low-latency, high-throughput TCP socket tuning.
pub fn configure_turbo_socket(stream: &TcpStream) {
    let _ = stream.set_nodelay(true);
    let sock = SockRef::from(stream);
    let _ = sock.set_send_buffer_size(SOCKET_BUFFER_BYTES);
    let _ = sock.set_recv_buffer_size(SOCKET_BUFFER_BYTES);
    let keepalive = TcpKeepalive::new()
        .with_time(Duration::from_secs(5))
        .with_interval(Duration::from_secs(2));
    let _ = sock.set_tcp_keepalive(&keepalive);
}

pub async fn read_frame<R: AsyncReadExt + Unpin>(reader: &mut R) -> Result<Vec<u8>> {
    let mut len_buf = [0u8; 4];
    reader.read_exact(&mut len_buf).await?;
    let len = u32::from_be_bytes(len_buf) as usize;
    if len == 0 || len > SANE_FRAME_LENGTH {
        return Err(QspError::Protocol(format!("Unexpected frame length: {len}")));
    }
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf).await?;
    Ok(buf)
}

pub async fn write_frame<W: AsyncWriteExt + Unpin>(writer: &mut W, payload: &[u8]) -> Result<()> {
    if payload.is_empty() || payload.len() > SANE_FRAME_LENGTH {
        return Err(QspError::Protocol(format!(
            "Invalid outgoing frame length: {}",
            payload.len()
        )));
    }
    let mut out = BytesMut::with_capacity(4 + payload.len());
    out.put_u32(payload.len() as u32);
    out.put_slice(payload);
    writer.write_all(&out).await?;
    Ok(())
}

/// Encrypt and write one frame atomically with respect to ordering.
///
/// Lock order is always `writer` first, then `tx_channel`, and both are held
/// until the frame is fully written. This guarantees sequence numbers hit the
/// wire in the order they were assigned, regardless of which task sends.
pub async fn send_secure<W: AsyncWriteExt + Unpin>(
    writer: &tokio::sync::Mutex<W>,
    tx_channel: &tokio::sync::Mutex<crate::crypto::SecureChannel>,
    frame_bytes: Vec<u8>,
) -> Result<()> {
    let mut w = writer.lock().await;
    let encrypted = {
        let mut ch = tx_channel.lock().await;
        ch.encrypt_frame(frame_bytes)?
    };
    write_frame(&mut *w, &encrypted).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unfinished_payloads_are_bounded_in_count_and_size() {
        let mut many = PayloadBuffers::new();
        let opened = (0..1000)
            .take_while(|id| buffer_byte_chunk(&mut many, *id, 5_000_000, b"x").is_ok())
            .count();
        assert_eq!(opened, MAX_OPEN_BYTE_PAYLOADS);
        // Payloads already open can still continue.
        assert!(buffer_byte_chunk(&mut many, 0, 2, b"y").is_ok());

        let mut big = PayloadBuffers::new();
        let chunk = vec![0u8; SANE_FRAME_LENGTH];
        assert!(buffer_byte_chunk(&mut big, 1, 0, &chunk).is_ok());
        assert!(buffer_byte_chunk(&mut big, 1, 0, b"x").is_err());
        assert!(buffer_byte_chunk(&mut big, 2, 0, &chunk).is_ok());
        assert!(buffer_byte_chunk(&mut big, 3, 0, b"x").is_err());
    }
}

use bytes::{BufMut, BytesMut};
use socket2::{SockRef, TcpKeepalive};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::error::{QspError, Result};

pub const SANE_FRAME_LENGTH: usize = 5 * 1024 * 1024;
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

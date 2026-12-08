//! Tokio TCP transport with one ordered reader and a bounded writer queue.
//!
//! The reader is deliberately pull-driven: the protocol layer receives one
//! frame, handles it, applies any protocol-state transition, and only then
//! asks for the next frame. This preserves the Set Compression ordering when
//! multiple packets share one TCP read.

use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use bytes::Bytes;
use thiserror::Error;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    net::tcp::{OwnedReadHalf, OwnedWriteHalf},
    sync::mpsc,
};

use crate::protocol::{FrameDecoder, ProtocolError, encode_frame};

const READ_BUFFER_SIZE: usize = 64 * 1024;
const DEFAULT_OUTBOUND_CAPACITY: usize = 64;
const MAX_OUTBOUND_PACKET_LEN: usize = 1024 * 1024;
const NO_COMPRESSION: usize = usize::MAX;

/// Transport-level failure.
#[derive(Debug, Error)]
pub enum TransportError {
    #[error(transparent)]
    Protocol(#[from] ProtocolError),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("outbound writer has stopped")]
    OutboundClosed,
    #[error("outbound queue capacity must be greater than zero")]
    InvalidQueueCapacity,
}

/// Cloneable packet sender. A bounded channel provides backpressure for
/// multiple agent/action tasks without a mutex on the write path.
#[derive(Clone, Debug)]
pub struct PacketSender {
    outbound: mpsc::Sender<Bytes>,
    compression_threshold: Arc<AtomicUsize>,
}

impl PacketSender {
    /// Copy and queue packet-id-plus-body. The bound limits worst-case
    /// queue memory to roughly `capacity * 1 MiB`.
    pub async fn send(&self, payload: &[u8]) -> Result<(), TransportError> {
        self.send_bytes(Bytes::copy_from_slice(payload)).await
    }

    /// Queue an owned packet body without copying it. Compression and framing
    /// happen in the single writer task immediately before the socket write,
    /// so queued packets always use the current protocol compression state.
    pub async fn send_bytes(&self, payload: Bytes) -> Result<(), TransportError> {
        if payload.len() > MAX_OUTBOUND_PACKET_LEN {
            return Err(ProtocolError::FrameTooLarge {
                actual: payload.len(),
                limit: MAX_OUTBOUND_PACKET_LEN,
            }
            .into());
        }
        self.outbound
            .send(payload)
            .await
            .map_err(|_| TransportError::OutboundClosed)
    }
}

/// One Minecraft TCP connection.
///
/// There is exactly one receive consumer. Multiple tasks may clone
/// `PacketSender`; the bounded writer task serializes their frames.
pub struct TcpTransport {
    reader: OwnedReadHalf,
    decoder: FrameDecoder,
    read_buffer: Box<[u8; READ_BUFFER_SIZE]>,
    sender: PacketSender,
}

impl TcpTransport {
    pub async fn connect(host: &str, port: u16) -> Result<Self, TransportError> {
        Self::connect_with_capacity(host, port, DEFAULT_OUTBOUND_CAPACITY).await
    }

    pub async fn connect_with_capacity(
        host: &str,
        port: u16,
        outbound_capacity: usize,
    ) -> Result<Self, TransportError> {
        if outbound_capacity == 0 {
            return Err(TransportError::InvalidQueueCapacity);
        }

        let stream = TcpStream::connect((host, port)).await?;
        stream.set_nodelay(true)?;
        let (reader, writer) = stream.into_split();
        let (outbound, receiver) = mpsc::channel(outbound_capacity);
        let compression_threshold = Arc::new(AtomicUsize::new(NO_COMPRESSION));
        let writer_compression = Arc::clone(&compression_threshold);

        tokio::spawn(writer_loop(writer, receiver, writer_compression));

        Ok(Self {
            reader,
            decoder: FrameDecoder::default(),
            read_buffer: Box::new([0; READ_BUFFER_SIZE]),
            sender: PacketSender {
                outbound,
                compression_threshold,
            },
        })
    }

    /// Clone a sender for controller tasks. The queue remains bounded.
    #[inline]
    pub fn sender(&self) -> PacketSender {
        self.sender.clone()
    }

    /// Change framing immediately. Call this while handling the Set
    /// Compression packet, before calling `recv_packet` again.
    pub fn set_compression(&mut self, threshold: Option<usize>) {
        self.decoder.set_compression(threshold);
        let raw = threshold.unwrap_or(NO_COMPRESSION);
        self.sender
            .compression_threshold
            .store(raw, Ordering::Release);
    }

    /// Receive exactly one packet payload (packet id VarInt included).
    ///
    /// If the TCP stream closes cleanly, returns `Ok(None)`. If it closes with
    /// a partial frame buffered, returns a protocol error instead of silently
    /// discarding the truncated packet.
    pub async fn recv_packet(&mut self) -> Result<Option<Bytes>, TransportError> {
        loop {
            if let Some(packet) = self.decoder.next_packet()? {
                return Ok(Some(packet));
            }

            let read = self.reader.read(&mut self.read_buffer[..]).await?;
            if read == 0 {
                if self.decoder.buffered_len() != 0 {
                    return Err(ProtocolError::TruncatedFrame.into());
                }
                return Ok(None);
            }
            self.decoder.push(&self.read_buffer[..read])?;
        }
    }
}

async fn writer_loop(
    mut writer: OwnedWriteHalf,
    mut receiver: mpsc::Receiver<Bytes>,
    compression_threshold: Arc<AtomicUsize>,
) {
    while let Some(payload) = receiver.recv().await {
        let raw = compression_threshold.load(Ordering::Acquire);
        let threshold = (raw != NO_COMPRESSION).then_some(raw);
        let frame = match encode_frame(&payload, threshold) {
            Ok(frame) => frame,
            Err(_) => return,
        };
        if writer.write_all(&frame).await.is_err() {
            return;
        }
    }
    let _ = writer.shutdown().await;
}

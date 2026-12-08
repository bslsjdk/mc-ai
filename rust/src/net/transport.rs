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
    net::tcp::{OwnedReadHalf, OwnedWriteHalf},
    net::TcpStream,
    sync::mpsc,
};

use crate::protocol::{encode_frame, FrameDecoder, ProtocolError};

const READ_BUFFER_SIZE: usize = 64 * 1024;
const DEFAULT_OUTBOUND_CAPACITY: usize = 256;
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
    /// Send packet-id-plus-body. The frame is encoded using the latest
    /// compression threshold, then queued in FIFO order.
    pub async fn send(&self, payload: &[u8]) -> Result<(), TransportError> {
        let raw = self.compression_threshold.load(Ordering::Acquire);
        let threshold = (raw != NO_COMPRESSION).then_some(raw);
        let frame = encode_frame(payload, threshold)?;
        self.outbound
            .send(frame)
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

        tokio::spawn(writer_loop(writer, receiver));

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
) {
    while let Some(frame) = receiver.recv().await {
        if writer.write_all(&frame).await.is_err() {
            return;
        }
    }
    let _ = writer.shutdown().await;
}

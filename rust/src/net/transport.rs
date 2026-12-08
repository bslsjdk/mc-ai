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
    #[error("outbound writer failed: {0}")]
    OutboundWriteFailed(String),
    #[error("outbound queue capacity must be greater than zero")]
    InvalidQueueCapacity,
}

/// Cloneable packet sender. A bounded channel provides backpressure for
/// multiple agent/action tasks without a mutex on the write path.
#[derive(Debug)]
struct OutboundPacket {
    payload: Bytes,
    completion: tokio::sync::oneshot::Sender<Result<(), TransportError>>,
}

/// Cloneable packet sender. A bounded channel provides backpressure for
/// multiple agent/action tasks without a mutex on the write path.
#[derive(Clone, Debug)]
pub struct PacketSender {
    outbound: mpsc::Sender<OutboundPacket>,
    compression_threshold: Arc<AtomicUsize>,
}

impl PacketSender {
    /// Copy and queue packet-id-plus-body. The bound limits worst-case
    /// queue memory to roughly `capacity * 1 MiB`.
    pub async fn send(&self, payload: &[u8]) -> Result<(), TransportError> {
        if payload.len() > MAX_OUTBOUND_PACKET_LEN {
            return Err(ProtocolError::FrameTooLarge {
                actual: payload.len(),
                limit: MAX_OUTBOUND_PACKET_LEN,
            }
            .into());
        }
        self.send_bytes(Bytes::copy_from_slice(payload)).await
    }

    /// Queue an owned packet body without copying it. Compression and framing
    /// happen in the single writer task immediately before the socket write,
    /// so every packet uses the latest negotiated compression state.
    ///
    /// This method resolves only after the writer's `write_all` succeeds.
    /// That is stronger than queue acceptance, but it is not a server-side
    /// acknowledgement; authoritative game-state confirmation still arrives
    /// through clientbound packets.
    pub async fn send_bytes(&self, payload: Bytes) -> Result<(), TransportError> {
        if payload.len() > MAX_OUTBOUND_PACKET_LEN {
            return Err(ProtocolError::FrameTooLarge {
                actual: payload.len(),
                limit: MAX_OUTBOUND_PACKET_LEN,
            }
            .into());
        }

        let (completion, result) = tokio::sync::oneshot::channel();
        self.outbound
            .send(OutboundPacket {
                payload,
                completion,
            })
            .await
            .map_err(|_| TransportError::OutboundClosed)?;
        result.await.map_err(|_| TransportError::OutboundClosed)?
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
    mut receiver: mpsc::Receiver<OutboundPacket>,
    compression_threshold: Arc<AtomicUsize>,
) {
    while let Some(packet) = receiver.recv().await {
        let raw = compression_threshold.load(Ordering::Acquire);
        let threshold = (raw != NO_COMPRESSION).then_some(raw);
        let frame = match encode_frame(&packet.payload, threshold) {
            Ok(frame) => frame,
            Err(error) => {
                let _ = packet.completion.send(Err(error.into()));
                return;
            }
        };
        if let Err(error) = writer.write_all(&frame).await {
            let _ = packet.completion.send(Err(TransportError::Io(error)));
            return;
        }
        let _ = packet.completion.send(Ok(()));
    }
    let _ = writer.shutdown().await;
}

#[cfg(test)]
mod tests {
    use bytes::Bytes;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    use crate::protocol::{FrameDecoder, encode_frame};

    use super::TcpTransport;

    #[tokio::test]
    async fn loopback_preserves_compression_transition_order() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let address = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();

            // Simulate Set Compression followed by Login Success in the same
            // TCP write. The second frame already uses the new compression.
            let control = encode_frame(&[0x03, 0x21], None).unwrap();
            let success = encode_frame(&[0x02, 0x22, 0x23], Some(1)).unwrap();
            let mut batch = Vec::with_capacity(control.len() + success.len());
            batch.extend_from_slice(&control);
            batch.extend_from_slice(&success);
            stream.write_all(&batch).await.unwrap();

            // The client's first outbound packet must use the negotiated
            // compression threshold.
            let mut decoder = FrameDecoder::default();
            decoder.set_compression(Some(1));
            let mut read_buffer = [0_u8; 1024];
            let packet = loop {
                if let Some(packet) = decoder.next_packet().unwrap() {
                    break packet;
                }
                let read = stream.read(&mut read_buffer).await.unwrap();
                assert!(read > 0, "client closed before sending its packet");
                decoder.push(&read_buffer[..read]).unwrap();
            };
            assert_eq!(packet, Bytes::from_static(&[0x01, 0x77]));
        });

        let mut client = TcpTransport::connect("127.0.0.1", address.port())
            .await
            .unwrap();

        assert_eq!(
            client.recv_packet().await.unwrap().unwrap(),
            Bytes::from_static(&[0x03, 0x21])
        );

        // Apply the transition before receiving/decoding the next frame.
        client.set_compression(Some(1));
        assert_eq!(
            client.recv_packet().await.unwrap().unwrap(),
            Bytes::from_static(&[0x02, 0x22, 0x23])
        );

        client
            .sender()
            .send_bytes(Bytes::from_static(&[0x01, 0x77]))
            .await
            .unwrap();

        server.await.unwrap();
    }
}

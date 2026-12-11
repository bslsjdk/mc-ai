//! State-aware Minecraft protocol connection.
//!
//! This layer joins the TCP frame transport, compiled packet schema and
//! directional protocol state machine. Packet bodies remain Bytes slices;
//! only known packets are decoded into JSON values.

use bytes::Bytes;
use serde_json::{Value, json};
use thiserror::Error;

use crate::{
    protocol::{
        ProtocolError, Reader, Writer,
        codec::{CodecError, decode_packet, encode_packet},
        schema::{Direction, ProtocolSchema, ProtocolState, SchemaError},
    },
    session::{HandshakeIntent, ProtocolSession, SessionAction, SessionError},
};

use super::{TcpTransport, TransportError};

/// Errors produced by the state-aware protocol connection.
#[derive(Debug, Error)]
pub enum ConnectionError {
    #[error(transparent)]
    Transport(#[from] TransportError),
    #[error(transparent)]
    Protocol(#[from] ProtocolError),
    #[error(transparent)]
    Schema(#[from] SchemaError),
    #[error(transparent)]
    Codec(#[from] CodecError),
    #[error(transparent)]
    Session(#[from] SessionError),
    #[error("outbound packet {name} is not defined in {state:?}")]
    UnknownOutboundPacket { state: ProtocolState, name: String },
    #[error("outbound state mismatch: requested {requested:?}, current is {current:?}")]
    StateMismatch {
        requested: ProtocolState,
        current: ProtocolState,
    },
    #[error("inbound packet ID {0} is negative")]
    InvalidPacketId(i32),
    #[error("failed to decode inbound {state:?} packet {packet_name} (ID {packet_id}): {source}")]
    DecodeInboundPacket {
        state: ProtocolState,
        packet_id: i32,
        packet_name: String,
        source: CodecError,
    },
    #[error("login compression packet has an invalid threshold")]
    InvalidCompressionThreshold,
    #[error("a protocol transition acknowledgement is pending")]
    PendingTransition,
    #[error("there is no protocol transition to acknowledge")]
    NoPendingTransition,
}

/// One decoded or unknown serverbound packet.
///
/// Unknown packet IDs are preserved as raw bodies so callers can inspect or
/// forward extension packets without the core pretending to understand them.
#[derive(Debug, Clone)]
pub struct InboundPacket {
    pub state: ProtocolState,
    pub id: i32,
    pub name: Option<String>,
    pub data: Option<Value>,
    /// Packet body after the packet ID VarInt, sharing the receive allocation.
    pub body: Bytes,
}

/// One Minecraft Java connection for the checked-in 1.21.1 protocol schema.
pub struct MinecraftConnection {
    transport: TcpTransport,
    schema: ProtocolSchema,
    session: ProtocolSession,
    pending_transition: Option<SessionAction>,
}

impl MinecraftConnection {
    /// Connect TCP and compile the built-in vanilla 1.21.1 packet schema.
    pub async fn connect(host: &str, port: u16) -> Result<Self, ConnectionError> {
        let schema = ProtocolSchema::builtin_1_21_1()?;
        let transport = TcpTransport::connect(host, port).await?;
        Ok(Self {
            transport,
            schema,
            session: ProtocolSession::new(),
            pending_transition: None,
        })
    }

    #[inline]
    pub fn protocol_version(&self) -> i32 {
        self.schema.protocol_version
    }

    #[inline]
    pub fn inbound_state(&self) -> ProtocolState {
        self.session.inbound_state()
    }

    #[inline]
    pub fn outbound_state(&self) -> ProtocolState {
        self.session.outbound_state()
    }

    #[inline]
    pub fn pending_transition(&self) -> Option<SessionAction> {
        self.pending_transition
    }

    /// Send the 1.21.1 handshake and Login Start packets.
    ///
    /// player_uuid is supplied by the caller so the transport layer does not
    /// invent an identity. Online-mode encryption/authentication is a separate
    /// step; an encryption_begin packet is returned to the caller normally.
    pub async fn begin_login(
        &mut self,
        server_host: &str,
        server_port: u16,
        username: &str,
        player_uuid: &str,
    ) -> Result<(), ConnectionError> {
        if self.session.inbound_state() != ProtocolState::Handshaking
            || self.session.outbound_state() != ProtocolState::Handshaking
        {
            return Err(ConnectionError::StateMismatch {
                requested: ProtocolState::Handshaking,
                current: self.session.outbound_state(),
            });
        }

        self.send_packet_in_state(
            ProtocolState::Handshaking,
            "set_protocol",
            &json!({
                "protocolVersion": self.schema.protocol_version,
                "serverHost": server_host,
                "serverPort": server_port,
                "nextState": 2
            }),
        )
        .await?;

        self.session.begin_handshake(HandshakeIntent::Login)?;

        self.send_packet(
            "login_start",
            &json!({
                "username": username,
                "playerUUID": player_uuid
            }),
        )
        .await
    }

    /// Encode and send a named packet using the current outbound protocol phase.
    pub async fn send_packet(&self, name: &str, data: &Value) -> Result<(), ConnectionError> {
        if self.pending_transition.is_some() {
            return Err(ConnectionError::PendingTransition);
        }
        self.send_packet_in_state(self.session.outbound_state(), name, data)
            .await
    }

    /// Send a raw packet for a modded/unknown extension in the current phase.
    pub async fn send_raw_packet(
        &self,
        packet_id: i32,
        body: &[u8],
    ) -> Result<(), ConnectionError> {
        if self.pending_transition.is_some() {
            return Err(ConnectionError::PendingTransition);
        }
        if packet_id < 0 {
            return Err(ConnectionError::InvalidPacketId(packet_id));
        }
        self.send_raw_packet_in_state(self.session.outbound_state(), packet_id, body)
            .await
    }

    /// Receive one packet using the current inbound protocol phase.
    ///
    /// Compression is updated before returning a Login Compression packet, so
    /// a following compressed frame already buffered from the same TCP read is
    /// decoded with the new threshold.
    pub async fn recv_packet(&mut self) -> Result<Option<InboundPacket>, ConnectionError> {
        if self.pending_transition.is_some() {
            return Err(ConnectionError::PendingTransition);
        }

        let Some(payload) = self.transport.recv_packet().await? else {
            return Ok(None);
        };

        let mut reader = Reader::new(&payload);
        let packet_id = reader.varint()?;
        if packet_id < 0 {
            return Err(ConnectionError::InvalidPacketId(packet_id));
        }

        let state = self.session.inbound_state();
        let body = payload.slice(reader.position()..);
        let state_schema = self.schema.state(state, Direction::Clientbound)?;

        let Some(packet) = state_schema.packet_by_id(packet_id) else {
            return Ok(Some(InboundPacket {
                state,
                id: packet_id,
                name: None,
                data: None,
                body,
            }));
        };

        let name = packet.name.clone();
        let data = decode_packet(state_schema, packet, &body).map_err(|source| {
            ConnectionError::DecodeInboundPacket {
                state,
                packet_id,
                packet_name: name.clone(),
                source,
            }
        })?;

        if state == ProtocolState::Login && name == "compress" {
            let threshold = data
                .get("threshold")
                .and_then(Value::as_u64)
                .and_then(|value| usize::try_from(value).ok())
                .ok_or(ConnectionError::InvalidCompressionThreshold)?;
            self.transport.set_compression(Some(threshold));
        }

        let transition = match (state, name.as_str()) {
            (ProtocolState::Login, "success") => Some(self.session.on_login_success()?),
            (ProtocolState::Configuration, "finish_configuration") => {
                Some(self.session.on_configuration_ready()?)
            }
            (ProtocolState::Play, "start_configuration") => {
                Some(self.session.on_enter_reconfiguration()?)
            }
            _ => None,
        };
        self.pending_transition = transition;

        Ok(Some(InboundPacket {
            state,
            id: packet_id,
            name: Some(name),
            data: Some(data),
            body,
        }))
    }

    /// Send the acknowledgement required by the most recently received phase
    /// transition, then switch the outbound codec to the new state.
    ///
    /// The pending action is retained if the network write fails, allowing the
    /// caller to observe the error instead of silently advancing protocol state.
    pub async fn acknowledge_transition(&mut self) -> Result<SessionAction, ConnectionError> {
        let action = self
            .pending_transition
            .ok_or(ConnectionError::NoPendingTransition)?;

        match action {
            SessionAction::EnterConfiguration => {
                self.send_packet_in_state(
                    ProtocolState::Login,
                    "login_acknowledged",
                    &Value::Object(Default::default()),
                )
                .await?;
                self.session.configuration_outbound_ready()?;
            }
            SessionAction::AcknowledgeConfigurationReady => {
                self.send_packet_in_state(
                    ProtocolState::Configuration,
                    "finish_configuration",
                    &Value::Object(Default::default()),
                )
                .await?;
                self.session.play_outbound_ready()?;
            }
            SessionAction::AcknowledgeReconfiguration => {
                self.send_packet_in_state(
                    ProtocolState::Play,
                    "configuration_acknowledged",
                    &Value::Object(Default::default()),
                )
                .await?;
                self.session.reconfiguration_outbound_ready()?;
            }
        }

        self.pending_transition = None;
        Ok(action)
    }

    async fn send_packet_in_state(
        &self,
        state: ProtocolState,
        name: &str,
        data: &Value,
    ) -> Result<(), ConnectionError> {
        self.ensure_outbound_state(state)?;
        let state_schema = self.schema.state(state, Direction::Serverbound)?;
        let packet = state_schema.packet_by_name(name).ok_or_else(|| {
            ConnectionError::UnknownOutboundPacket {
                state,
                name: name.to_owned(),
            }
        })?;
        let body = encode_packet(state_schema, packet, data)?;
        self.send_payload(packet.id, &body).await
    }

    async fn send_raw_packet_in_state(
        &self,
        state: ProtocolState,
        packet_id: i32,
        body: &[u8],
    ) -> Result<(), ConnectionError> {
        self.ensure_outbound_state(state)?;
        self.send_payload(packet_id, body).await
    }

    fn ensure_outbound_state(&self, requested: ProtocolState) -> Result<(), ConnectionError> {
        let current = self.session.outbound_state();
        if requested == current {
            Ok(())
        } else {
            Err(ConnectionError::StateMismatch { requested, current })
        }
    }

    async fn send_payload(&self, packet_id: i32, body: &[u8]) -> Result<(), ConnectionError> {
        let mut writer = Writer::with_capacity(body.len() + 5);
        writer.varint(packet_id);
        writer.write(body);
        self.transport
            .sender()
            .send_bytes(Bytes::from(writer.into_inner()))
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use bytes::Bytes;
    use serde_json::json;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::{TcpListener, TcpStream},
    };

    use super::MinecraftConnection;
    use crate::protocol::{
        FrameDecoder, Reader, Writer,
        codec::encode_packet,
        encode_frame,
        schema::{Direction, ProtocolSchema, ProtocolState},
    };

    fn server_frame(
        schema: &ProtocolSchema,
        state: ProtocolState,
        name: &str,
        data: &serde_json::Value,
        compression: Option<usize>,
    ) -> Vec<u8> {
        let state_schema = schema.state(state, Direction::Clientbound).unwrap();
        let packet = state_schema.packet_by_name(name).unwrap();
        let body = encode_packet(state_schema, packet, data).unwrap();
        let mut writer = Writer::with_capacity(body.len() + 5);
        writer.varint(packet.id);
        writer.write(&body);
        encode_frame(&writer.into_inner(), compression)
            .unwrap()
            .to_vec()
    }

    async fn read_serverbound(stream: &mut TcpStream, decoder: &mut FrameDecoder) -> Bytes {
        let mut buffer = [0_u8; 4096];
        loop {
            if let Some(packet) = decoder.next_packet().unwrap() {
                return packet;
            }
            let read = stream.read(&mut buffer).await.unwrap();
            assert_ne!(read, 0, "client closed before sending expected packet");
            decoder.push(&buffer[..read]).unwrap();
        }
    }

    #[tokio::test]
    async fn login_compression_and_directional_transitions_are_ordered() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let address = listener.local_addr().unwrap();
        let server_schema = ProtocolSchema::builtin_1_21_1().unwrap();

        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut decoder = FrameDecoder::default();

            let handshake = read_serverbound(&mut stream, &mut decoder).await;
            let mut reader = Reader::new(&handshake);
            assert_eq!(reader.varint().unwrap(), 0, "Handshake packet ID");

            let login_start = read_serverbound(&mut stream, &mut decoder).await;
            let mut reader = Reader::new(&login_start);
            assert_eq!(reader.varint().unwrap(), 0, "Login Start packet ID");

            // Both frames share one TCP write. The second frame is already
            // compressed, so the connection must apply the first packet's
            // threshold before asking the frame decoder for another packet.
            let mut burst = server_frame(
                &server_schema,
                ProtocolState::Login,
                "compress",
                &json!({ "threshold": 0 }),
                None,
            );
            burst.extend(server_frame(
                &server_schema,
                ProtocolState::Login,
                "success",
                &json!({
                    "uuid": "00000000-0000-0000-0000-000000000001",
                    "username": "tester",
                    "properties": [],
                    "strictErrorHandling": false
                }),
                Some(0),
            ));
            stream.write_all(&burst).await.unwrap();

            decoder.set_compression(Some(0));
            let login_ack = read_serverbound(&mut stream, &mut decoder).await;
            let mut reader = Reader::new(&login_ack);
            assert_eq!(reader.varint().unwrap(), 3, "Login Acknowledged packet ID");

            let finish = server_frame(
                &server_schema,
                ProtocolState::Configuration,
                "finish_configuration",
                &json!({}),
                Some(0),
            );
            stream.write_all(&finish).await.unwrap();
            let config_ack = read_serverbound(&mut stream, &mut decoder).await;
            let mut reader = Reader::new(&config_ack);
            assert_eq!(
                reader.varint().unwrap(),
                3,
                "Finish Configuration packet ID"
            );

            let reconfigure = server_frame(
                &server_schema,
                ProtocolState::Play,
                "start_configuration",
                &json!({}),
                Some(0),
            );
            stream.write_all(&reconfigure).await.unwrap();
            let reconfigure_ack = read_serverbound(&mut stream, &mut decoder).await;
            let mut reader = Reader::new(&reconfigure_ack);
            assert_eq!(
                reader.varint().unwrap(),
                12,
                "Configuration Acknowledged packet ID"
            );
        });

        let mut connection = MinecraftConnection::connect("127.0.0.1", address.port())
            .await
            .unwrap();
        assert_eq!(connection.protocol_version(), 767);
        connection
            .begin_login(
                "127.0.0.1",
                address.port(),
                "tester",
                "00000000-0000-0000-0000-000000000001",
            )
            .await
            .unwrap();

        let compression = connection.recv_packet().await.unwrap().unwrap();
        assert_eq!(compression.name.as_deref(), Some("compress"));
        assert_eq!(connection.inbound_state(), ProtocolState::Login);

        let success = connection.recv_packet().await.unwrap().unwrap();
        assert_eq!(success.name.as_deref(), Some("success"));
        assert_eq!(connection.inbound_state(), ProtocolState::Configuration);
        assert_eq!(connection.outbound_state(), ProtocolState::Login);
        connection.acknowledge_transition().await.unwrap();
        assert_eq!(connection.outbound_state(), ProtocolState::Configuration);

        let finish = connection.recv_packet().await.unwrap().unwrap();
        assert_eq!(finish.name.as_deref(), Some("finish_configuration"));
        assert_eq!(connection.inbound_state(), ProtocolState::Play);
        assert_eq!(connection.outbound_state(), ProtocolState::Configuration);
        connection.acknowledge_transition().await.unwrap();
        assert_eq!(connection.outbound_state(), ProtocolState::Play);

        let reconfigure = connection.recv_packet().await.unwrap().unwrap();
        assert_eq!(reconfigure.name.as_deref(), Some("start_configuration"));
        assert_eq!(connection.inbound_state(), ProtocolState::Configuration);
        assert_eq!(connection.outbound_state(), ProtocolState::Play);
        connection.acknowledge_transition().await.unwrap();
        assert_eq!(connection.outbound_state(), ProtocolState::Configuration);

        server.await.unwrap();
    }
}

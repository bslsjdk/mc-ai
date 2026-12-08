use std::{env, time::Duration};

use bytes::Bytes;
use mcagent_core::{
    net::TcpTransport,
    protocol::{
        Reader, Writer,
        codec::{decode_packet, encode_packet},
        schema::{Direction, ProtocolSchema, ProtocolState},
    },
};

fn build_packet(state: &mcagent_core::protocol::schema::StateSchema, name: &str, value: serde_json::Value) -> Bytes {
    let packet = state.packet_by_name(name).expect("packet exists in compiled schema");
    let body = encode_packet(state, packet, &value).expect("packet body encodes");
    let mut writer = Writer::with_capacity(body.len() + 5);
    writer.varint(packet.id);
    writer.write(&body);
    Bytes::from(writer.into_inner())
}

#[tokio::test]
async fn connects_to_live_1_21_1_server_and_round_trips_status() {
    let Ok(host) = env::var("MCAI_LIVE_SERVER_HOST") else {
        eprintln!("skipping live server test: MCAI_LIVE_SERVER_HOST is not set");
        return;
    };
    let port = env::var("MCAI_LIVE_SERVER_PORT")
        .unwrap_or_else(|_| "25570".to_owned())
        .parse::<u16>()
        .expect("MCAI_LIVE_SERVER_PORT must be a u16");

    let schema = ProtocolSchema::builtin_1_21_1().expect("compile built-in protocol schema");
    assert_eq!(schema.version, "1.21.1");
    assert_eq!(schema.protocol_version, 767);

    let mut transport = TcpTransport::connect(&host, port)
        .await
        .expect("connect TCP transport to live Minecraft server");

    let handshake = schema
        .state(ProtocolState::Handshaking, Direction::Serverbound)
        .expect("handshake serverbound schema");
    let handshake_packet = build_packet(
        handshake,
        "set_protocol",
        serde_json::json!({
            "protocolVersion": schema.protocol_version,
            "serverHost": host,
            "serverPort": port,
            "nextState": 1
        }),
    );
    transport.sender().send_bytes(handshake_packet).await.unwrap();

    // Status Request is packet ID 0 with an empty body in protocol 767.
    transport
        .sender()
        .send_bytes(Bytes::from_static(&[0x00]))
        .await
        .unwrap();

    let status_response = transport
        .recv_packet()
        .await
        .expect("read status response")
        .expect("server keeps the status connection open");
    let status_clientbound = schema
        .state(ProtocolState::Status, Direction::Clientbound)
        .expect("status clientbound schema");
    let mut reader = Reader::new(&status_response);
    let response_id = reader.varint().expect("status response packet id");
    assert_eq!(response_id, 0, "first status response must be packet ID 0");
    let response_packet = status_clientbound
        .packet_by_id(response_id)
        .expect("known status response packet");
    let decoded = decode_packet(&status_clientbound, response_packet, reader.rest())
        .expect("decode status response using compiled schema");
    let response_text = decoded
        .as_object()
        .and_then(|object| object.values().find_map(serde_json::Value::as_str))
        .expect("status response contains JSON text");
    let status_json: serde_json::Value =
        serde_json::from_str(response_text).expect("status response contains valid JSON");
    assert_eq!(status_json["version"]["protocol"].as_i64(), Some(767));

    // Exercise the complete request/response round trip, not just connect+read.
    let nonce = 0x4d43_4149_0000_0021_i64;
    let mut ping = Writer::with_capacity(9);
    ping.varint(1);
    ping.i64(nonce);
    transport
        .sender()
        .send_bytes(Bytes::from(ping.into_inner()))
        .await
        .unwrap();

    let pong = transport
        .recv_packet()
        .await
        .expect("read status pong")
        .expect("server keeps connection open for ping");
    let mut reader = Reader::new(&pong);
    let pong_id = reader.varint().expect("pong packet id");
    assert_eq!(pong_id, 1);
    let pong_packet = status_clientbound
        .packet_by_id(pong_id)
        .expect("known status pong packet");
    let pong_value = decode_packet(&status_clientbound, pong_packet, reader.rest())
        .expect("decode status pong");
    assert!(
        pong_value
            .as_object()
            .is_some_and(|object| object.values().any(|value| value.as_i64() == Some(nonce))),
        "server must echo the ping nonce"
    );

    // Give the writer task a moment to observe shutdown before the transport is dropped.
    tokio::time::sleep(Duration::from_millis(1)).await;
}

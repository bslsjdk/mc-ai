use std::{env, time::Duration};

use bytes::Bytes;
use mcagent_core::{
    net::{MinecraftConnection, TcpTransport},
    protocol::{
        Reader, Writer,
        codec::{decode_packet, encode_packet},
        schema::{Direction, ProtocolSchema, ProtocolState},
    },
    world::runtime::ClientWorld,
};

fn build_packet(
    state: &mcagent_core::protocol::schema::StateSchema,
    name: &str,
    value: serde_json::Value,
) -> Bytes {
    let packet = state
        .packet_by_name(name)
        .expect("packet exists in compiled schema");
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
    transport
        .sender()
        .send_bytes(handshake_packet)
        .await
        .unwrap();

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
    let decoded = decode_packet(status_clientbound, response_packet, reader.rest())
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
    let pong_value =
        decode_packet(status_clientbound, pong_packet, reader.rest()).expect("decode status pong");
    assert!(
        pong_value
            .as_object()
            .is_some_and(|object| object.values().any(|value| value.as_i64() == Some(nonce))),
        "server must echo the ping nonce"
    );
}

#[tokio::test]
async fn joins_live_1_21_1_world_and_receives_chunk_data() {
    let Ok(host) = env::var("MCAI_LIVE_SERVER_HOST") else {
        eprintln!("skipping live login test: MCAI_LIVE_SERVER_HOST is not set");
        return;
    };
    let port = env::var("MCAI_LIVE_SERVER_PORT")
        .unwrap_or_else(|_| "25570".to_owned())
        .parse::<u16>()
        .expect("MCAI_LIVE_SERVER_PORT must be a u16");

    tokio::time::timeout(Duration::from_secs(90), async {
        let mut connection = MinecraftConnection::connect(&host, port)
            .await
            .expect("connect Rust protocol session");
        connection
            .begin_login(
                &host,
                port,
                "mcai_ci",
                "00000000-0000-0000-0000-000000000001",
            )
            .await
            .expect("send handshake and Login Start");

        let mut world = ClientWorld::new();
        let mut config_packets = 0_usize;
        let mut saw_join = false;
        let mut saw_chunk = false;

        loop {
            let packet = connection
                .recv_packet()
                .await
                .expect("decode server packet")
                .expect("server keeps player connection open");
            let name = packet.name.as_deref().unwrap_or("<unknown>");
            let data = packet.data.as_ref().cloned().unwrap_or_default();

            match packet.state {
                ProtocolState::Login => match name {
                    "compress" => {}
                    "success" => {
                        connection
                            .acknowledge_transition()
                            .await
                            .expect("acknowledge Login Success");
                        connection
                            .send_packet(
                                "settings",
                                &serde_json::json!({
                                    "locale": "en_us",
                                    "viewDistance": 12,
                                    "chatFlags": 0,
                                    "chatColors": true,
                                    "skinParts": 127,
                                    "mainHand": 1,
                                    "enableTextFiltering": false,
                                    "enableServerListing": true
                                }),
                            )
                            .await
                            .expect("send client settings in Configuration");
                    }
                    "cookie_request" => {
                        let key = data["cookie"].as_str().expect("cookie key");
                        connection
                            .send_packet(
                                "cookie_response",
                                &serde_json::json!({"key": key, "value": null}),
                            )
                            .await
                            .expect("reply to login cookie request");
                    }
                    "login_plugin_request" => {
                        let message_id = data["messageId"].as_i64().expect("plugin message id");
                        connection
                            .send_packet(
                                "login_plugin_response",
                                &serde_json::json!({"messageId": message_id, "data": null}),
                            )
                            .await
                            .expect("decline unsupported login plugin query");
                    }
                    "disconnect" => panic!("server rejected Login: {data}"),
                    other => panic!("unexpected Login packet: {other} {data}"),
                },
                ProtocolState::Configuration => {
                    config_packets += 1;
                    match name {
                        "select_known_packs" => {
                            // No client-side registry cache is claimed yet;
                            // return an empty known-pack intersection so the
                            // server sends the complete registry data.
                            connection
                                .send_packet(
                                    "select_known_packs",
                                    &serde_json::json!({"packs": []}),
                                )
                                .await
                                .expect("reply with empty known-pack set");
                        }
                        "keep_alive" => {
                            connection
                                .send_packet(
                                    "keep_alive",
                                    &serde_json::json!({
                                        "keepAliveId": data["keepAliveId"]
                                    }),
                                )
                                .await
                                .expect("reply to Configuration keep-alive");
                        }
                        "ping" => {
                            connection
                                .send_packet("pong", &serde_json::json!({"id": data["id"]}))
                                .await
                                .expect("reply to Configuration ping");
                        }
                        "cookie_request" => {
                            let key = data["cookie"].as_str().expect("cookie key");
                            connection
                                .send_packet(
                                    "cookie_response",
                                    &serde_json::json!({"key": key, "value": null}),
                                )
                                .await
                                .expect("reply to Configuration cookie request");
                        }
                        "add_resource_pack" => {
                            connection
                                .send_packet(
                                    "resource_pack_receive",
                                    &serde_json::json!({
                                        "uuid": data["uuid"],
                                        "result": 1
                                    }),
                                )
                                .await
                                .expect("decline server resource pack");
                        }
                        "disconnect" => panic!("server rejected Configuration: {data}"),
                        "finish_configuration" => {
                            connection
                                .acknowledge_transition()
                                .await
                                .expect("acknowledge Configuration Ready");
                            assert_eq!(connection.outbound_state(), ProtocolState::Play);
                        }
                        "registry_data" => {
                            world
                                .apply_registry_packet(&data)
                                .expect("apply synchronized registry data");
                        }
                        "tags" => {
                            world.apply_tags(&data).expect("apply synchronized tags");
                        }
                        "feature_flags" => {
                            world
                                .apply_feature_flags(&data)
                                .expect("apply synchronized feature flags");
                        }
                        // Other configuration extension payloads do not alter
                        // the world geometry or registry lookup tables.
                        "store_cookie"
                        | "custom_payload"
                        | "reset_chat"
                        | "server_links"
                        | "custom_report_details"
                        | "remove_resource_pack"
                        | "transfer" => {}
                        other => panic!("unexpected Configuration packet: {other} {data}"),
                    }
                }
                ProtocolState::Play => {
                    match name {
                        "login" => {
                            world
                                .apply_play_packet(name, &data)
                                .expect("apply Join Game and resolve dimension geometry");
                            assert!(data["entityId"].is_i64(), "Join Game has entityId: {data}");
                            assert!(
                                data["worldNames"].as_array().is_some(),
                                "Join Game has world list: {data}"
                            );
                            saw_join = true;
                        }
                        "map_chunk" => {
                            world
                                .apply_play_packet(name, &data)
                                .expect("decode and store authoritative chunk sections");
                            assert!(
                                world
                                    .world()
                                    .is_some_and(|state| state.loaded_chunk_count() > 0),
                                "received chunk must be present in the local world model"
                            );
                            saw_chunk = true;
                        }
                        "respawn" | "unload_chunk" | "block_change" | "multi_block_change" => {
                            world
                                .apply_play_packet(name, &data)
                                .expect("apply authoritative world update");
                        }
                        "keep_alive" => {
                            connection
                                .send_packet(
                                    "keep_alive",
                                    &serde_json::json!({
                                        "keepAliveId": data["keepAliveId"]
                                    }),
                                )
                                .await
                                .expect("reply to Play keep-alive");
                        }
                        "ping" => {
                            connection
                                .send_packet("pong", &serde_json::json!({"id": data["id"]}))
                                .await
                                .expect("reply to Play ping");
                        }
                        "start_configuration" => {
                            connection
                                .acknowledge_transition()
                                .await
                                .expect("acknowledge server reconfiguration");
                        }
                        "kick_disconnect" => panic!("server disconnected player: {data}"),
                        // All other packet types are still fully schema-decoded
                        // by MinecraftConnection before this dispatch.
                        _ => {}
                    }
                    if saw_join && saw_chunk {
                        break;
                    }
                }
                state => panic!("unexpected packet in {state:?}: {name} {data}"),
            }
        }

        assert!(saw_join, "server must send Join Game");
        assert!(
            saw_chunk,
            "server must send at least one real Chunk Data packet"
        );
        assert!(
            config_packets > 0,
            "Configuration phase must process packets"
        );
        assert!(
            world.dimension().is_some(),
            "Join Game must resolve a dimension"
        );
        assert!(
            world
                .world()
                .is_some_and(|state| state.loaded_chunk_count() > 0),
            "at least one received chunk must be queryable locally"
        );
    })
    .await
    .expect("live Minecraft login and chunk test timed out");
}

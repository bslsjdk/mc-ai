use std::{env, time::Duration};

use bytes::Bytes;
use mcagent_core::{
    net::{MinecraftConnection, TcpTransport},
    player::{inventory::SlotClickAction, inventory_runtime::InventoryUpdate},
    protocol::{
        Reader, Writer,
        codec::{decode_packet, encode_packet},
        schema::{Direction, ProtocolSchema, ProtocolState},
    },
    runtime::ClientRuntime,
    world::runtime::ClientWorld,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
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

async fn rcon_send(stream: &mut TcpStream, request_id: i32, packet_type: i32, payload: &str) {
    let mut packet = Vec::with_capacity(payload.len() + 14);
    packet.extend_from_slice(&((8 + payload.len() + 2) as i32).to_le_bytes());
    packet.extend_from_slice(&request_id.to_le_bytes());
    packet.extend_from_slice(&packet_type.to_le_bytes());
    packet.extend_from_slice(payload.as_bytes());
    packet.extend_from_slice(&[0, 0]);
    stream.write_all(&packet).await.expect("write RCON packet");
}

async fn rcon_read(stream: &mut TcpStream) -> (i32, i32, String) {
    let mut length = [0_u8; 4];
    stream
        .read_exact(&mut length)
        .await
        .expect("read RCON length");
    let length = i32::from_le_bytes(length);
    assert!(
        (10..=65_536).contains(&length),
        "invalid RCON packet length {length}"
    );

    let mut packet = vec![0_u8; length as usize];
    stream
        .read_exact(&mut packet)
        .await
        .expect("read RCON payload");
    let request_id = i32::from_le_bytes(packet[0..4].try_into().unwrap());
    let packet_type = i32::from_le_bytes(packet[4..8].try_into().unwrap());
    let payload = String::from_utf8_lossy(&packet[8..packet.len() - 2]).into_owned();
    (request_id, packet_type, payload)
}

async fn rcon_command(host: &str, port: u16, password: &str, command: &str) -> String {
    let mut stream = tokio::time::timeout(Duration::from_secs(5), TcpStream::connect((host, port)))
        .await
        .expect("RCON connect timed out")
        .expect("connect RCON");

    rcon_send(&mut stream, 1, 3, password).await;
    let auth = tokio::time::timeout(Duration::from_secs(5), rcon_read(&mut stream))
        .await
        .expect("RCON authentication timed out");
    assert_eq!(auth.0, 1, "RCON authentication response ID");
    assert_eq!(auth.1, 2, "RCON authentication response type");
    assert_ne!(auth.0, -1, "RCON authentication succeeded");

    rcon_send(&mut stream, 2, 2, command).await;
    let response = tokio::time::timeout(Duration::from_secs(5), rcon_read(&mut stream))
        .await
        .expect("RCON command timed out");
    assert_eq!(response.0, 2, "RCON command response ID");
    assert_eq!(response.1, 0, "RCON command response type");
    response.2
}

fn packet_field_i64(packet: &mcagent_core::net::InboundPacket, field: &str) -> Option<i64> {
    packet.data.as_ref()?.get(field)?.as_i64()
}

fn packet_item_count(packet: &mcagent_core::net::InboundPacket) -> Option<i64> {
    packet
        .data
        .as_ref()?
        .get("item")?
        .get("itemCount")?
        .as_i64()
}

async fn answer_play_control(runtime: &ClientRuntime, name: &str, data: &serde_json::Value) {
    match name {
        "keep_alive" => {
            runtime
                .send_packet(
                    "keep_alive",
                    &serde_json::json!({ "keepAliveId": data["keepAliveId"] }),
                )
                .await
                .expect("reply to Play keep-alive");
        }
        "ping" => {
            runtime
                .send_packet("pong", &serde_json::json!({ "id": data["id"] }))
                .await
                .expect("reply to Play ping");
        }
        "cookie_request" => {
            let key = data["cookie"].as_str().expect("cookie key");
            runtime
                .send_packet(
                    "cookie_response",
                    &serde_json::json!({ "key": key, "value": null }),
                )
                .await
                .expect("reply to Play cookie request");
        }
        _ => {}
    }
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
async fn runtime_click_is_confirmed_by_live_server_slot_and_cursor_updates() {
    let Ok(host) = env::var("MCAI_LIVE_SERVER_HOST") else {
        eprintln!("skipping live inventory click test: MCAI_LIVE_SERVER_HOST is not set");
        return;
    };
    let port = env::var("MCAI_LIVE_SERVER_PORT")
        .unwrap_or_else(|_| "25570".to_owned())
        .parse::<u16>()
        .expect("MCAI_LIVE_SERVER_PORT must be a u16");
    let rcon_host = env::var("MCAI_RCON_HOST").unwrap_or_else(|_| host.clone());
    let rcon_port = env::var("MCAI_RCON_PORT")
        .unwrap_or_else(|_| "25580".to_owned())
        .parse::<u16>()
        .expect("MCAI_RCON_PORT must be a u16");
    let rcon_password = env::var("MCAI_RCON_PASSWORD")
        .expect("MCAI_RCON_PASSWORD is required for live inventory click test");

    tokio::time::timeout(Duration::from_secs(120), async {
        let username = "mcai_click";
        let player_uuid = "00000000-0000-0000-0000-000000000002";
        let mut client = ClientRuntime::connect(&host, port)
            .await
            .expect("connect ClientRuntime");
        client
            .begin_login(&host, port, username, player_uuid)
            .await
            .expect("send handshake and Login Start");

        let mut joined = false;
        let mut inventory_synced = false;
        let login_deadline = tokio::time::Instant::now() + Duration::from_secs(90);
        while !(joined && inventory_synced) {
            assert!(
                tokio::time::Instant::now() < login_deadline,
                "timed out waiting for Join Game and player inventory sync"
            );
            let update = client
                .next_update()
                .await
                .expect("decode and apply server packet")
                .expect("server keeps the player connection open");
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();

            match update.packet.state {
                ProtocolState::Login => match name {
                    "compress" => {}
                    "success" => {
                        client
                            .send_packet(
                                "settings",
                                &serde_json::json!({
                                    "locale": "en_us",
                                    "viewDistance": 8,
                                    "chatFlags": 0,
                                    "chatColors": true,
                                    "skinParts": 127,
                                    "mainHand": 1,
                                    "enableTextFiltering": false,
                                    "enableServerListing": true
                                }),
                            )
                            .await
                            .expect("send client settings");
                    }
                    "cookie_request" => {
                        let key = data["cookie"].as_str().expect("cookie key");
                        client
                            .send_packet(
                                "cookie_response",
                                &serde_json::json!({ "key": key, "value": null }),
                            )
                            .await
                            .expect("reply to login cookie request");
                    }
                    "login_plugin_request" => {
                        let message_id = data["messageId"].as_i64().expect("plugin message ID");
                        client
                            .send_packet(
                                "login_plugin_response",
                                &serde_json::json!({ "messageId": message_id, "data": null }),
                            )
                            .await
                            .expect("decline unsupported login plugin request");
                    }
                    "disconnect" => panic!("server rejected login: {data}"),
                    other => panic!("unexpected Login packet: {other} {data}"),
                },
                ProtocolState::Configuration => match name {
                    "select_known_packs" => {
                        client
                            .send_packet("select_known_packs", &serde_json::json!({ "packs": [] }))
                            .await
                            .expect("reply with empty known-pack intersection");
                    }
                    "keep_alive" => {
                        client
                            .send_packet(
                                "keep_alive",
                                &serde_json::json!({ "keepAliveId": data["keepAliveId"] }),
                            )
                            .await
                            .expect("reply to Configuration keep-alive");
                    }
                    "ping" => {
                        client
                            .send_packet("pong", &serde_json::json!({ "id": data["id"] }))
                            .await
                            .expect("reply to Configuration ping");
                    }
                    "cookie_request" => {
                        let key = data["cookie"].as_str().expect("cookie key");
                        client
                            .send_packet(
                                "cookie_response",
                                &serde_json::json!({ "key": key, "value": null }),
                            )
                            .await
                            .expect("reply to Configuration cookie request");
                    }
                    "add_resource_pack" => {
                        client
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
                    "disconnect" => panic!("server rejected configuration: {data}"),
                    // ClientRuntime has already applied registry, tag and
                    // feature-flag packets to its authoritative ClientState.
                    "registry_data" | "tags" | "feature_flags" => {}
                    "store_cookie"
                    | "custom_payload"
                    | "reset_chat"
                    | "server_links"
                    | "custom_report_details"
                    | "remove_resource_pack"
                    | "transfer" => {}
                    "finish_configuration" => {
                        // ClientRuntime automatically acknowledges this transition.
                    }
                    other => panic!("unexpected Configuration packet: {other} {data}"),
                },
                ProtocolState::Play => {
                    if name == "login" {
                        joined = true;
                    }
                    if matches!(
                        update.update,
                        mcagent_core::client::ClientUpdate::Inventory(
                            InventoryUpdate::PlayerInventorySynced { .. }
                        )
                    ) {
                        inventory_synced = true;
                    }
                    answer_play_control(&client, name, &data).await;
                    if name == "kick_disconnect" {
                        panic!("server disconnected inventory click client: {data}");
                    }
                }
                state => panic!("unexpected packet state {state:?}: {name} {data}"),
            }
        }

        // Exercise ordinary survival inventory semantics rather than the
        // creative-mode inventory screen's specialized click behavior.
        let mode_response = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "gamemode survival mcai_click",
        )
        .await;
        assert!(
            !mode_response.to_ascii_lowercase().contains("error"),
            "RCON failed to switch test player to survival: {mode_response}"
        );

        // Seed a deterministic hotbar stack through the test server's isolated
        // RCON channel, then wait for the authoritative Set Slot update.
        let response = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "item replace entity mcai_click hotbar.0 with minecraft:stone 1",
        )
        .await;
        assert!(
            !response.to_ascii_lowercase().contains("error"),
            "RCON failed to seed test item: {response}"
        );

        let mut seed_packets = Vec::new();
        let seed_deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        while client
            .state()
            .inventory()
            .hotbar_slot(0)
            .is_none_or(|stack| stack.count != 1)
        {
            assert!(
                tokio::time::Instant::now() < seed_deadline,
                "timed out waiting for RCON-seeded hotbar item"
            );
            let update = client
                .next_update()
                .await
                .expect("decode inventory update")
                .expect("server connection remains open");
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            if update.packet.state == ProtocolState::Play {
                if matches!(name, "set_slot" | "window_items") {
                    seed_packets.push(format!("{name}: {data}"));
                }
                answer_play_control(&client, name, &data).await;
                assert_ne!(name, "kick_disconnect", "server disconnected: {data}");
            }
        }

        assert_eq!(
            client.state().player().game_mode(),
            Some(mcagent_core::player::state::GameMode::Survival),
            "RCON game-mode update must be reflected in authoritative PlayerState"
        );
        eprintln!("MCAI inventory seed updates: {seed_packets:?}");

        let click = client
            .click_inventory(36, 0, SlotClickAction::Pickup, false, &[])
            .await
            .expect("send inventory click through ClientRuntime");
        assert_eq!(click.sync_id, 0);
        let schema = ProtocolSchema::builtin_1_21_1().expect("load protocol 767 schema");
        let state_schema = schema
            .state(ProtocolState::Play, Direction::Serverbound)
            .expect("serverbound Play schema");
        let click_definition = state_schema
            .packet_by_name("window_click")
            .expect("Click Container packet definition");
        let click_body = encode_packet(state_schema, click_definition, &click.payload())
            .expect("encode actual Click Container request");
        let mut encoded_click = Writer::new();
        encoded_click.varint(click_definition.id);
        encoded_click.write(&click_body);
        let encoded_click = encoded_click.into_inner();
        eprintln!(
            "MCAI Click Container wire: packet_id=0x{:02x}, bytes={:02x?}",
            click_definition.id,
            encoded_click
        );
        assert_eq!(click_definition.id, 0x0e);
        assert_eq!(
            decode_packet(state_schema, click_definition, &click_body).unwrap(),
            click.payload()
        );
        assert!(
            click
                .changed_slots
                .iter()
                .any(|entry| entry.slot == 36 && entry.stack.is_empty())
        );
        eprintln!(
            "MCAI click request: revision={} payload={}",
            click.revision,
            click.payload()
        );

        // Local state is speculative. Require both authoritative server
        // updates before declaring the click accepted.
        let mut server_cleared_hotbar = false;
        let mut server_filled_cursor = false;
        let mut observed_packets = Vec::new();
        let confirmation_deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        while !(server_cleared_hotbar && server_filled_cursor) {
            let update = match tokio::time::timeout_at(
                confirmation_deadline,
                client.next_update(),
            )
            .await
            {
                Ok(Ok(Some(update))) => update,
                Ok(Ok(None)) => panic!("server closed the connection after inventory click"),
                Ok(Err(error)) => panic!("failed to decode post-click packet: {error:?}"),
                Err(_) => break,
            };
            let packet = &update.packet;
            let name = packet.name.as_deref().unwrap_or("<unknown>");
            let data = packet.data.as_ref().cloned().unwrap_or_default();
            if matches!(
                name,
                "set_slot" | "window_items" | "open_window" | "close_window" | "kick_disconnect"
            ) {
                observed_packets.push(format!("{name}: {data}"));
                if observed_packets.len() > 32 {
                    observed_packets.remove(0);
                }
            }

            if packet.state == ProtocolState::Play {
                if name == "set_slot" {
                    let window_id = packet_field_i64(packet, "windowId");
                    let slot = packet_field_i64(packet, "slot");
                    if window_id == Some(0) && slot == Some(36) && packet_item_count(packet) == Some(0) {
                        server_cleared_hotbar = true;
                    }
                    if window_id == Some(-1) && slot == Some(-1) && packet_item_count(packet) == Some(1) {
                        server_filled_cursor = true;
                    }
                } else if name == "window_items"
                    && packet_field_i64(packet, "windowId") == Some(0)
                {
                    if let Some(values) = data["items"].as_array()
                        && values.get(36).and_then(|value| value["itemCount"].as_i64()) == Some(0)
                    {
                        server_cleared_hotbar = true;
                    }
                    if data["carriedItem"]["itemCount"].as_i64() == Some(1) {
                        server_filled_cursor = true;
                    }
                }
                answer_play_control(&client, name, &data).await;
                assert_ne!(name, "kick_disconnect", "server disconnected after click: {data}");
            }
        }

        if !(server_cleared_hotbar && server_filled_cursor) {
            // A zero maximum makes /clear a read-only count query: it
            // tells us whether the server still has the seeded stone stack.
            let server_item_count = rcon_command(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "clear mcai_click minecraft:stone 0",
            )
            .await;
            panic!(
                "server did not confirm inventory click: hotbar={server_cleared_hotbar}, cursor={server_filled_cursor}; request={}; observed_inventory_packets={observed_packets:?}; server_stone_count={server_item_count}",
                click.payload()
            );
        }

        assert!(client.state().inventory().hotbar_slot(0).unwrap().is_empty());
        assert_eq!(client.state().inventory().cursor().count, 1);
    })
    .await
    .expect("live inventory click test timed out");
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

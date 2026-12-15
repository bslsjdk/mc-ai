use std::{env, time::Duration};

use bytes::Bytes;
use mcagent_core::{
    client::ClientUpdate,
    entity_runtime::EntityUpdate,
    net::{MinecraftConnection, TcpTransport},
    player::{
        interaction::{BlockPos, Face, MiningMode},
        inventory::{SlotClickAction, vanilla_item_id},
        inventory_runtime::{
            InventoryActionEvent, InventoryActionInvalidation, InventoryActionResolution,
            InventoryUpdate, PredictedDropResolution,
        },
        mining::{vanilla_block_hardness, vanilla_block_is_air},
    },
    protocol::{
        Reader, Writer,
        codec::{decode_packet, encode_packet},
        schema::{Direction, ProtocolSchema, ProtocolState},
    },
    recipe_runtime::CookingKind,
    runtime::{BeaconEffect, ClientRuntime, LecternButton},
    world::{runtime::ClientWorld, state::BlockPosition},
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

async fn rcon_item_slot_matches(
    host: &str,
    port: u16,
    password: &str,
    holder: &str,
    slot: &str,
    item_predicate: &str,
) -> bool {
    let store = format!(
        "execute store success score {holder} mcai_probe if items entity mcai_click {slot} {item_predicate}"
    );
    rcon_command(host, port, password, &store).await;

    let output = rcon_command(
        host,
        port,
        password,
        &format!("scoreboard players get {holder} mcai_probe"),
    )
    .await;
    assert!(
        output.contains(" has 0 ") || output.contains(" has 1 "),
        "RCON scoreboard probe returned an unexpected value for {slot} {item_predicate}: {output:?}"
    );
    output.contains(" has 1 ")
}

fn parse_rcon_vec3(output: &str) -> [f64; 3] {
    let start = output
        .find('[')
        .expect("RCON position contains an opening bracket");
    let end = output[start..]
        .find(']')
        .map(|offset| start + offset)
        .expect("RCON position contains a closing bracket");
    let values = output[start + 1..end]
        .split(',')
        .map(|component| {
            component
                .trim()
                .trim_end_matches('d')
                .parse::<f64>()
                .expect("RCON position component is a number")
        })
        .collect::<Vec<_>>();
    assert_eq!(
        values.len(),
        3,
        "RCON position contains three coordinates: {output}"
    );
    [values[0], values[1], values[2]]
}

async fn rcon_block_item_slot_matches(
    host: &str,
    port: u16,
    password: &str,
    holder: &str,
    position: [i32; 3],
    slot: &str,
    item_predicate: &str,
) -> bool {
    let store = format!(
        "execute store success score {holder} mcai_probe if items block {} {} {} {slot} {item_predicate}",
        position[0], position[1], position[2]
    );
    rcon_command(host, port, password, &store).await;

    let output = rcon_command(
        host,
        port,
        password,
        &format!("scoreboard players get {holder} mcai_probe"),
    )
    .await;
    assert!(
        output.contains(" has 0 ") || output.contains(" has 1 "),
        "RCON block-slot probe returned an unexpected value at {:?} {slot} {item_predicate}: {output:?}",
        position
    );
    output.contains(" has 1 ")
}

async fn rcon_item_slot_contains(
    host: &str,
    port: u16,
    password: &str,
    holder: &str,
    slot: &str,
) -> bool {
    rcon_item_slot_matches(host, port, password, holder, slot, "minecraft:stone").await
}

async fn rcon_item_entity_stack_count(
    host: &str,
    port: u16,
    password: &str,
    item_id: &str,
) -> Option<i32> {
    let output = rcon_command(
        host,
        port,
        password,
        &format!(
            "data get entity @e[type=minecraft:item,limit=1,nbt={{Item:{{id:\"{item_id}\"}}}}] Item.count"
        ),
    )
    .await;
    output
        .split_whitespace()
        .last()
        .and_then(|value| value.trim_end_matches('.').parse::<i32>().ok())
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

async fn wait_for_observed_drop(
    client: &mut ClientRuntime,
    item_id: i32,
    count: i32,
) -> mcagent_core::player::inventory_runtime::PredictedDropEvent {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        for event in client.take_inventory_drop_events() {
            if event.resolution == PredictedDropResolution::Observed
                && event.stack.item_id == item_id
                && event.stack.count == count
                && event.entity_id.is_some()
            {
                return event;
            }
        }

        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for authoritative ItemEntity stack {item_id}x{count}"
        );
        let update = client
            .next_update()
            .await
            .expect("decode ItemEntity metadata update")
            .expect("server connection remains open while waiting for dropped item entity");
        let name = update.packet.name.as_deref().unwrap_or("<unknown>");
        let data = update.packet.data.as_ref().cloned().unwrap_or_default();
        if update.packet.state == ProtocolState::Play {
            answer_play_control(client, name, &data).await;
            assert_ne!(
                name, "kick_disconnect",
                "server disconnected while waiting for dropped item entity: {data}"
            );
        }
    }
}

async fn wait_for_crafting_window_slots(
    client: &mut ClientRuntime,
    window_id: u8,
    revision_change_from: Option<i32>,
    expected_slots: &[(usize, i32, i32)],
    empty_slots: &[usize],
    description: &str,
) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let ready = client
            .state()
            .inventory()
            .window(window_id)
            .is_some_and(|window| {
                revision_change_from.is_none_or(|revision| window.container.revision != revision)
                    && expected_slots.iter().all(|(slot, item_id, count)| {
                        window
                            .container
                            .slots
                            .get(*slot)
                            .is_some_and(|stack| stack.item_id == *item_id && stack.count == *count)
                    })
                    && empty_slots.iter().all(|slot| {
                        window
                            .container
                            .slots
                            .get(*slot)
                            .is_some_and(|stack| stack.is_empty())
                    })
            });
        if ready {
            return;
        }

        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {description}"
        );
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let update = tokio::time::timeout(remaining, client.next_update())
            .await
            .unwrap_or_else(|_| {
                panic!("timed out waiting for crafting window synchronization: {description}")
            })
            .expect("decode crafting window synchronization")
            .expect("server connection remains open during crafting probe");
        let name = update.packet.name.as_deref().unwrap_or("<unknown>");
        let data = update.packet.data.as_ref().cloned().unwrap_or_default();
        if update.packet.state == ProtocolState::Play {
            answer_play_control(client, name, &data).await;
            assert_ne!(
                name, "kick_disconnect",
                "server disconnected during {description}: {data}"
            );
        }
    }
}

async fn wait_for_lectern_page(client: &mut ClientRuntime, expected_page: i16, description: &str) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let actual = client
            .state()
            .lectern_page()
            .expect("the active screen remains a Lectern");
        if actual == Some(expected_page) {
            return;
        }

        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {description}: expected page {expected_page}, actual={actual:?}"
        );
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let update = tokio::time::timeout(remaining, client.next_update())
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for {description}"))
            .expect("decode Lectern page update")
            .expect("server connection remains open during Lectern page update");
        let name = update.packet.name.as_deref().unwrap_or("<unknown>");
        let data = update.packet.data.as_ref().cloned().unwrap_or_default();
        if update.packet.state == ProtocolState::Play {
            answer_play_control(client, name, &data).await;
            assert_ne!(
                name, "kick_disconnect",
                "server disconnected during {description}: {data}"
            );
        }
    }
}

async fn wait_for_crafter_properties(client: &mut ClientRuntime, description: &str) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        if client
            .state()
            .crafter_properties()
            .expect("the active screen remains a Crafter")
            .is_some()
        {
            return;
        }

        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {description}"
        );
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let update = tokio::time::timeout(remaining, client.next_update())
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for {description}"))
            .expect("decode Crafter property update")
            .expect("server connection remains open during Crafter property update");
        let name = update.packet.name.as_deref().unwrap_or("<unknown>");
        let data = update.packet.data.as_ref().cloned().unwrap_or_default();
        if update.packet.state == ProtocolState::Play {
            answer_play_control(client, name, &data).await;
            assert_ne!(
                name, "kick_disconnect",
                "server disconnected during {description}: {data}"
            );
        }
    }
}

async fn wait_for_crafter_slot_disabled(
    client: &mut ClientRuntime,
    slot: u8,
    expected_disabled: bool,
    description: &str,
) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let enabled = client
            .state()
            .crafter_properties()
            .expect("the active screen remains a Crafter")
            .and_then(|properties| properties.enabled_slots.get(usize::from(slot)).copied());
        if enabled == Some(!expected_disabled) {
            return;
        }

        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {description}: slot={slot}, expected_disabled={expected_disabled}"
        );
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let update = tokio::time::timeout(remaining, client.next_update())
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for {description}"))
            .expect("decode Crafter slot-state update")
            .expect("server connection remains open during Crafter slot-state update");
        let name = update.packet.name.as_deref().unwrap_or("<unknown>");
        let data = update.packet.data.as_ref().cloned().unwrap_or_default();
        if update.packet.state == ProtocolState::Play {
            answer_play_control(client, name, &data).await;
            assert_ne!(
                name, "kick_disconnect",
                "server disconnected during {description}: {data}"
            );
        }
    }
}

async fn wait_for_beacon_properties(
    client: &mut ClientRuntime,
    expected_level: i16,
    expected_primary: Option<i32>,
    expected_secondary: Option<i32>,
    description: &str,
) -> mcagent_core::client::BeaconProperties {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(actual) = client
            .state()
            .beacon_properties()
            .expect("the active screen remains a Beacon")
            && actual.level == expected_level
            && actual.primary_effect_id == expected_primary
            && actual.secondary_effect_id == expected_secondary
        {
            return actual;
        }

        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {description}: expected level={expected_level}, primary={expected_primary:?}, secondary={expected_secondary:?}"
        );
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let update = tokio::time::timeout(remaining, client.next_update())
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for {description}"))
            .expect("decode Beacon property update")
            .expect("server connection remains open during Beacon property update");
        let name = update.packet.name.as_deref().unwrap_or("<unknown>");
        let data = update.packet.data.as_ref().cloned().unwrap_or_default();
        if update.packet.state == ProtocolState::Play {
            answer_play_control(client, name, &data).await;
            assert_ne!(
                name, "kick_disconnect",
                "server disconnected during {description}: {data}"
            );
        }
    }
}

async fn wait_for_beacon_level(
    host: &str,
    port: u16,
    password: &str,
    position: [i32; 3],
    expected_level: i32,
    description: &str,
) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    loop {
        let store = rcon_command(
            host,
            port,
            password,
            &format!(
                "execute store result score mcai_beacon mcai_probe run data get block {} {} {} Levels",
                position[0], position[1], position[2]
            ),
        )
        .await;
        assert!(
            !store.to_ascii_lowercase().contains("error"),
            "RCON failed to read Beacon level during {description}: {store}"
        );
        let actual = rcon_command(
            host,
            port,
            password,
            "scoreboard players get mcai_beacon mcai_probe",
        )
        .await;
        if actual.contains(&format!(" has {expected_level} ")) {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {description}: expected level {expected_level}, actual={actual}"
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

async fn settle_live_screen_updates(
    client: &mut ClientRuntime,
    context: &str,
) -> Vec<(String, serde_json::Value)> {
    const QUIET_GAP: Duration = Duration::from_millis(150);
    const MAX_SETTLE_TIME: Duration = Duration::from_secs(3);
    const MAX_DRAINED_PACKETS: usize = 4096;

    fn is_screen_update(name: &str) -> bool {
        // World/entity traffic can continue indefinitely in a live server
        // (for example, nearby mobs send metadata and movement updates).
        // Only reset the quiet window for packets that can alter the active
        // screen, its slots, cursor, properties, or recipe result.
        name.contains("window")
            || name.contains("slot")
            || name.contains("container")
            || name.contains("inventory")
            || name.contains("cursor")
            || name.contains("lectern")
            || name.contains("recipe")
    }

    let hard_deadline = tokio::time::Instant::now() + MAX_SETTLE_TIME;
    let mut quiet_deadline = tokio::time::Instant::now() + QUIET_GAP;
    let mut observed: Vec<(String, serde_json::Value)> = Vec::new();
    loop {
        let now = tokio::time::Instant::now();
        if now >= quiet_deadline {
            break;
        }
        if now >= hard_deadline {
            panic!(
                "screen updates did not quiesce within {:?} while settling {context}: drained={} last_packet={:?}",
                MAX_SETTLE_TIME,
                observed.len(),
                observed.last().map(|(name, _)| name.as_str())
            );
        }

        let remaining_quiet = quiet_deadline.saturating_duration_since(now);
        let remaining_hard = hard_deadline.saturating_duration_since(now);
        let wait = remaining_quiet.min(remaining_hard);
        match tokio::time::timeout(wait, client.next_update()).await {
            Err(_) => {
                if tokio::time::Instant::now() >= quiet_deadline {
                    break;
                }
                continue;
            }
            Ok(Ok(Some(update))) => {
                let name = update.packet.name.as_deref().unwrap_or("<unknown>");
                let data = update.packet.data.as_ref().cloned().unwrap_or_default();
                observed.push((name.to_owned(), data.clone()));
                if observed.len() > MAX_DRAINED_PACKETS {
                    panic!(
                        "screen update drain exceeded {MAX_DRAINED_PACKETS} packets while settling {context}; last_packet={name}"
                    );
                }
                if is_screen_update(name) {
                    quiet_deadline = tokio::time::Instant::now() + QUIET_GAP;
                }
                if update.packet.state == ProtocolState::Play {
                    answer_play_control(client, name, &data).await;
                    assert_ne!(
                        name, "kick_disconnect",
                        "server disconnected while settling {context}: {data}"
                    );
                }
            }
            Ok(Ok(None)) => break,
            Ok(Err(error)) => panic!("failed to drain {context} updates: {error}"),
        }
    }
    observed
}

async fn wait_for_inventory_action_event(
    client: &mut ClientRuntime,
    action_id: u64,
    context: &str,
) -> InventoryActionEvent {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(12);
    loop {
        if let Some(event) = client
            .take_inventory_action_events()
            .into_iter()
            .find(|event| event.action_id == action_id)
        {
            return event;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for inventory action event {action_id} ({context}); pending={:?}",
            client.pending_inventory_action_ids()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn wait_for_observed_drop_total(
    client: &mut ClientRuntime,
    item_id: i32,
    expected_count: i32,
) -> i32 {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let mut observed_count = 0;
    loop {
        for event in client.take_inventory_drop_events() {
            if event.resolution == PredictedDropResolution::Observed
                && event.stack.item_id == item_id
            {
                observed_count += event.stack.count;
            }
        }

        if observed_count == expected_count
            && client.state().inventory().pending_drop_prediction_count() == 0
        {
            return observed_count;
        }

        assert!(
            observed_count <= expected_count,
            "observed more dropped items than predicted: item={item_id}, expected={expected_count}, observed={observed_count}"
        );
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for observed ItemEntity total {item_id}x{expected_count}; observed={observed_count}, pending={}",
            client.state().inventory().pending_drop_prediction_count()
        );
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let update = tokio::time::timeout(remaining, client.next_update())
            .await
            .expect("timed out waiting for dropped ItemEntity updates")
            .expect("decode dropped ItemEntity update")
            .expect("server connection remains open while waiting for dropped items");
        let name = update.packet.name.as_deref().unwrap_or("<unknown>");
        let data = update.packet.data.as_ref().cloned().unwrap_or_default();
        if update.packet.state == ProtocolState::Play {
            answer_play_control(client, name, &data).await;
            assert_ne!(
                name, "kick_disconnect",
                "server disconnected while waiting for dropped ItemEntities: {data}"
            );
        }
    }
}

async fn rcon_item_entity_total_count(
    host: &str,
    port: u16,
    password: &str,
    item_id: &str,
) -> Option<i32> {
    let selector = format!("@e[type=minecraft:item,nbt={{Item:{{id:\"{item_id}\"}}}}]");
    rcon_command(
        host,
        port,
        password,
        "scoreboard players set #mcai_item_total mcai_probe 0",
    )
    .await;
    rcon_command(
        host,
        port,
        password,
        &format!(
            "execute as {selector} store result score @s mcai_probe run data get entity @s Item.count"
        ),
    )
    .await;
    rcon_command(
        host,
        port,
        password,
        &format!(
            "execute as {selector} run scoreboard players operation #mcai_item_total mcai_probe += @s mcai_probe"
        ),
    )
    .await;
    let output = rcon_command(
        host,
        port,
        password,
        "scoreboard players get #mcai_item_total mcai_probe",
    )
    .await;
    output
        .split_whitespace()
        .find_map(|value| value.parse::<i32>().ok())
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
async fn runtime_inventory_clicks_match_live_server_slot_and_cursor_state() {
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

        // The disposable live server runs at normal difficulty. Natural hostile
        // mobs can spawn in its flat world and kill the inventory probe halfway
        // through a long ScreenHandler sequence, resetting the very inventory
        // state under test. Resistance V makes this protocol-only player immune
        // to ordinary damage without changing its survival inventory semantics.
        let protection_response = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "effect give mcai_click minecraft:resistance 1000000 4 true",
        )
        .await;
        assert!(
            !protection_response.to_ascii_lowercase().contains("error"),
            "RCON failed to protect the live inventory probe from environmental damage: {protection_response}"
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

        // A matching prediction is deliberately silent on the wire: the
        // server only sends slot corrections when its result differs. Verify
        // the click with a second dependent action and exact server-side slots.
        let objective = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "scoreboard objectives add mcai_probe dummy",
        )
        .await;
        assert!(
            objective.contains("Created new objective"),
            "could not create inventory probe objective: {objective:?}"
        );

        let mut observed_packets = Vec::new();
        let first_click_deadline = tokio::time::Instant::now() + Duration::from_millis(500);
        loop {
            let update = match tokio::time::timeout_at(
                first_click_deadline,
                client.next_update(),
            )
            .await
            {
                Ok(Ok(Some(update))) => update,
                Ok(Ok(None)) => panic!("server closed the connection after first inventory click"),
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
                answer_play_control(&client, name, &data).await;
                assert_ne!(name, "kick_disconnect", "server disconnected after first click: {data}");
            }
        }

        // Read the actual server-side cursor and source slot before issuing
        // the dependent action. Click Container has no mandatory success ACK.
        let first_source_slot = rcon_item_slot_contains(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "mcai_source",
            "hotbar.0",
        )
        .await;
        let first_cursor_slot = rcon_item_slot_contains(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "mcai_cursor",
            "player.cursor",
        )
        .await;
        eprintln!(
            "MCAI first-click server state: source_has_stone={first_source_slot}, cursor_has_stone={first_cursor_slot}"
        );
        assert!(
            first_cursor_slot && !first_source_slot,
            "first click did not move Stone from hotbar to cursor; source={first_source_slot}, cursor={first_cursor_slot}, packets={observed_packets:?}"
        );

        // If click #1 succeeded, the cursor now holds the Stone and this
        // second click deposits it into player-inventory slot 35 (inventory.26
        // in server commands). If click #1 was ignored, the server sees an
        // empty cursor and must reject/correct this claimed slot change.
        let transfer = client
            .click_inventory(35, 0, SlotClickAction::Pickup, false, &[])
            .await
            .expect("send dependent cursor-to-slot click");
        assert_eq!(transfer.sync_id, 0);
        assert!(
            transfer
                .changed_slots
                .iter()
                .any(|entry| entry.slot == 35 && entry.stack.item_id == 1 && entry.stack.count == 1),
            "second prediction must place Stone in player slot 35: {}",
            transfer.payload()
        );
        assert!(
            transfer.cursor.is_empty(),
            "second prediction must leave the cursor empty"
        );
        eprintln!(
            "MCAI dependent Click Container request: revision={} payload={}",
            transfer.revision,
            transfer.payload()
        );

        let transfer_deadline = tokio::time::Instant::now() + Duration::from_millis(750);
        loop {
            let update = match tokio::time::timeout_at(
                transfer_deadline,
                client.next_update(),
            )
            .await
            {
                Ok(Ok(Some(update))) => update,
                Ok(Ok(None)) => panic!("server closed the connection after dependent click"),
                Ok(Err(error)) => panic!("failed to decode dependent-click packet: {error:?}"),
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
                answer_play_control(&client, name, &data).await;
                assert_ne!(name, "kick_disconnect", "server disconnected after dependent click: {data}");
            }
        }

        // RCON checks the exact source and destination slots. This avoids
        // treating a silent, matching server prediction as a failed click.
        let source_slot = rcon_item_slot_contains(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "mcai_source_after",
            "hotbar.0",
        )
        .await;
        let destination_slot = rcon_item_slot_contains(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "mcai_target_after",
            "inventory.26",
        )
        .await;
        let final_cursor_slot = rcon_item_slot_contains(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "mcai_cursor_after",
            "player.cursor",
        )
        .await;
        eprintln!(
            "MCAI authoritative slot probes: source_has_stone={source_slot}, destination_has_stone={destination_slot}, cursor_has_stone={final_cursor_slot}, packets={observed_packets:?}"
        );
        assert!(
            destination_slot,
            "server did not place Stone in target inventory slot 26; source={source_slot}, destination={destination_slot}, cursor={final_cursor_slot}, packets={observed_packets:?}"
        );
        assert!(
            !source_slot,
            "server still has Stone in hotbar slot 0 after the dependent transfer; source={source_slot}, destination={destination_slot}, cursor={final_cursor_slot}, packets={observed_packets:?}"
        );
        assert!(
            !final_cursor_slot,
            "server still has Stone on the cursor after the dependent transfer; source={source_slot}, destination={destination_slot}, cursor={final_cursor_slot}, packets={observed_packets:?}"
        );
        assert!(client.state().inventory().hotbar_slot(0).unwrap().is_empty());
        assert_eq!(
            client
                .state()
                .inventory()
                .player()
                .slots
                .get(35)
                .unwrap()
                .count,
            1
        );
        assert!(client.state().inventory().cursor().is_empty());

        // Exercise two ordinary left-clicks without consuming any inbound
        // packets between them. The second action swaps the cursor's Stone
        // with the Dirt already in hotbar slot 1. Depending on Vanilla's
        // revision validation, the second click may be accepted or corrected;
        // either way, the client must converge to the authoritative result.
        for (command, label) in [
            (
                "item replace entity mcai_click hotbar.0 with minecraft:stone 5",
                "seed rapid-click Stone",
            ),
            (
                "item replace entity mcai_click hotbar.1 with minecraft:dirt 3",
                "seed rapid-click Dirt",
            ),
            (
                "item replace entity mcai_click hotbar.2 with minecraft:air",
                "clear rapid-click destination",
            ),
        ] {
            let response =
                rcon_command(&rcon_host, rcon_port, &rcon_password, command).await;
            assert!(
                !response.to_ascii_lowercase().contains("error"),
                "RCON failed to {label}: {response}"
            );
        }
        settle_live_screen_updates(&mut client, "rapid-click inventory seed").await;
        assert_eq!(
            client.state().inventory().hotbar_slot(0).unwrap().count,
            5,
            "server-seeded Stone must be synchronized before rapid clicks"
        );
        assert_eq!(
            client.state().inventory().hotbar_slot(1).unwrap().count,
            3,
            "server-seeded Dirt must be synchronized before rapid clicks"
        );
        assert!(client.state().inventory().cursor().is_empty());
        assert!(
            client.state().inventory().hotbar_slot(2).unwrap().is_empty(),
            "reserved rapid-click destination must be empty"
        );

        let rapid_first = client
            .click_inventory(36, 0, SlotClickAction::Pickup, false, &[])
            .await
            .expect("send first click in rapid inventory sequence");
        let rapid_second = client
            .click_inventory(37, 0, SlotClickAction::Pickup, false, &[])
            .await
            .expect("send second click without reading an intervening server update");
        assert_eq!(
            rapid_first.revision, rapid_second.revision,
            "back-to-back click calls without inbound reads should use the same last-known server revision"
        );
        eprintln!(
            "MCAI rapid Click Container requests: first_revision={} second_revision={} first={} second={}",
            rapid_first.revision,
            rapid_second.revision,
            rapid_first.payload(),
            rapid_second.payload()
        );

        settle_live_screen_updates(&mut client, "rapid inventory clicks").await;

        let rapid_source_stone = rcon_item_slot_matches(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "mcai_rapid_source",
            "hotbar.0",
            "minecraft:stone",
        )
        .await;
        let rapid_target_stone = rcon_item_slot_matches(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "mcai_rapid_target_stone",
            "hotbar.1",
            "minecraft:stone",
        )
        .await;
        let rapid_target_dirt = rcon_item_slot_matches(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "mcai_rapid_target_dirt",
            "hotbar.1",
            "minecraft:dirt",
        )
        .await;
        let rapid_cursor_stone = rcon_item_slot_matches(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "mcai_rapid_cursor_stone",
            "player.cursor",
            "minecraft:stone",
        )
        .await;
        let rapid_cursor_dirt = rcon_item_slot_matches(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "mcai_rapid_cursor_dirt",
            "player.cursor",
            "minecraft:dirt",
        )
        .await;
        let second_click_accepted = rapid_target_stone && rapid_cursor_dirt;
        let second_click_corrected = rapid_target_dirt && rapid_cursor_stone;
        eprintln!(
            "MCAI rapid-click authoritative state: source_stone={rapid_source_stone} target_stone={rapid_target_stone} target_dirt={rapid_target_dirt} cursor_stone={rapid_cursor_stone} cursor_dirt={rapid_cursor_dirt} accepted={second_click_accepted} corrected={second_click_corrected}"
        );
        assert!(
            !rapid_source_stone
                && (second_click_accepted ^ second_click_corrected),
            "Vanilla ended in an unexpected state after back-to-back clicks"
        );

        let expected_target_count = if second_click_accepted { 5 } else { 3 };
        let expected_cursor_count = if second_click_accepted { 3 } else { 5 };
        assert!(
            client.state().inventory().hotbar_slot(0).unwrap().is_empty(),
            "local hotbar slot 0 must match the server after rapid-click reconciliation"
        );
        assert_eq!(
            client.state().inventory().hotbar_slot(1).unwrap().count,
            expected_target_count,
            "local hotbar slot 1 must converge to the server-authoritative result"
        );
        assert_eq!(
            client.state().inventory().cursor().count,
            expected_cursor_count,
            "local cursor must converge to the server-authoritative result"
        );

        // Return the authoritative cursor stack to the known-empty third
        // hotbar slot, then restore the exact inventory baseline required by
        // the right-click tests that follow this scenario.
        client
            .click_inventory(38, 0, SlotClickAction::Pickup, false, &[])
            .await
            .expect("place the rapid-click cursor stack into the reserved empty slot");
        settle_live_screen_updates(&mut client, "deposit rapid-click cursor").await;
        assert!(client.state().inventory().cursor().is_empty());
        for (command, label) in [
            (
                "item replace entity mcai_click hotbar.0 with minecraft:stone 5",
                "restore right-click Stone source",
            ),
            (
                "item replace entity mcai_click hotbar.1 with minecraft:air",
                "clear rapid-click Dirt destination",
            ),
            (
                "item replace entity mcai_click hotbar.2 with minecraft:air",
                "clear rapid-click cursor destination",
            ),
        ] {
            let response =
                rcon_command(&rcon_host, rcon_port, &rcon_password, command).await;
            assert!(
                !response.to_ascii_lowercase().contains("error"),
                "RCON failed to {label}: {response}"
            );
        }
        settle_live_screen_updates(&mut client, "restore right-click inventory baseline").await;
        assert_eq!(
            client.state().inventory().hotbar_slot(0).unwrap().count,
            5
        );
        assert!(client.state().inventory().hotbar_slot(1).unwrap().is_empty());
        assert!(client.state().inventory().hotbar_slot(2).unwrap().is_empty());
        assert!(client.state().inventory().cursor().is_empty());

        // Exercise real right-click semantics with an odd-sized stack:
        // picking up 5 must leave 2 in the slot and put 3 on the cursor.
        let response = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "item replace entity mcai_click hotbar.0 with minecraft:stone 5",
        )
        .await;
        assert!(
            !response.to_ascii_lowercase().contains("error"),
            "RCON failed to seed right-click test stack: {response}"
        );

        let seed_deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        while client
            .state()
            .inventory()
            .hotbar_slot(0)
            .is_none_or(|stack| stack.count != 5)
        {
            assert!(
                tokio::time::Instant::now() < seed_deadline,
                "timed out waiting for five-item right-click test stack"
            );
            let update = client
                .next_update()
                .await
                .expect("decode right-click seed update")
                .expect("server connection remains open");
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            if update.packet.state == ProtocolState::Play {
                answer_play_control(&client, name, &data).await;
                assert_ne!(name, "kick_disconnect", "server disconnected: {data}");
            }
        }

        let right_pickup = client
            .click_inventory(36, 1, SlotClickAction::Pickup, false, &[])
            .await
            .expect("send right-click pickup");
        assert_eq!(right_pickup.sync_id, 0);
        assert_eq!(client.state().inventory().hotbar_slot(0).unwrap().count, 2);
        assert_eq!(client.state().inventory().cursor().count, 3);

        let right_pickup_deadline =
            tokio::time::Instant::now() + Duration::from_millis(500);
        loop {
            let update = match tokio::time::timeout_at(
                right_pickup_deadline,
                client.next_update(),
            )
            .await
            {
                Ok(Ok(Some(update))) => update,
                Ok(Ok(None)) => panic!("server closed connection after right-click pickup"),
                Ok(Err(error)) => panic!("failed to decode right-click pickup update: {error:?}"),
                Err(_) => break,
            };
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            if update.packet.state == ProtocolState::Play {
                answer_play_control(&client, name, &data).await;
                assert_ne!(name, "kick_disconnect", "server disconnected after right-click: {data}");
            }
        }

        let right_source_two = rcon_item_slot_matches(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "mcai_right_source_two",
            "hotbar.0",
            "minecraft:stone[count=2]",
        )
        .await;
        let right_cursor_three = rcon_item_slot_matches(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "mcai_right_cursor_three",
            "player.cursor",
            "minecraft:stone[count=3]",
        )
        .await;
        assert!(
            right_source_two && right_cursor_three,
            "server rejected right-click half pickup: source_count_2={right_source_two}, cursor_count_3={right_cursor_three}"
        );

        // Slot 35 already contains the Stone from the left-click scenario.
        // Use slot 34 (player inventory.25), which is still empty, to verify
        // that right click places exactly one item and leaves two on the cursor.
        let right_place = client
            .click_inventory(34, 1, SlotClickAction::Pickup, false, &[])
            .await
            .expect("send right-click place-one");
        assert_eq!(right_place.sync_id, 0);
        assert_eq!(client.state().inventory().player().slots[34].count, 1);
        assert_eq!(client.state().inventory().cursor().count, 2);

        let right_place_deadline =
            tokio::time::Instant::now() + Duration::from_millis(500);
        loop {
            let update = match tokio::time::timeout_at(
                right_place_deadline,
                client.next_update(),
            )
            .await
            {
                Ok(Ok(Some(update))) => update,
                Ok(Ok(None)) => panic!("server closed connection after right-click place-one"),
                Ok(Err(error)) => panic!("failed to decode right-click place update: {error:?}"),
                Err(_) => break,
            };
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            if update.packet.state == ProtocolState::Play {
                answer_play_control(&client, name, &data).await;
                assert_ne!(name, "kick_disconnect", "server disconnected after right-click place: {data}");
            }
        }

        let right_source_two_after = rcon_item_slot_matches(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "mcai_right_source_two_after",
            "hotbar.0",
            "minecraft:stone[count=2]",
        )
        .await;
        let right_target_one = rcon_item_slot_matches(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "mcai_right_target_one",
            "inventory.25",
            "minecraft:stone[count=1]",
        )
        .await;
        let right_cursor_two = rcon_item_slot_matches(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "mcai_right_cursor_two",
            "player.cursor",
            "minecraft:stone[count=2]",
        )
        .await;
        assert!(
            right_source_two_after && right_target_one && right_cursor_two,
            "server right-click place-one mismatch: source_count_2={right_source_two_after}, target_count_1={right_target_one}, cursor_count_2={right_cursor_two}"
        );

        // Put the remaining cursor stack into an empty player slot, then
        // exercise vanilla's three-phase equal-distribution drag protocol.
        let deposit = client
            .click_inventory(33, 0, SlotClickAction::Pickup, false, &[])
            .await
            .expect("deposit remaining cursor stack");
        assert!(deposit.cursor.is_empty());
        assert_eq!(client.state().inventory().player().slots[33].count, 2);

        let deposit_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let deposited = rcon_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_drag_deposited",
                "inventory.24",
                "minecraft:stone[count=2]",
            )
            .await;
            let cursor_has_item = rcon_item_slot_contains(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_drag_cursor_empty",
                "player.cursor",
            )
            .await;
            if deposited && !cursor_has_item {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deposit_deadline,
                "server did not confirm cursor deposit before quick-craft test"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        let drag_pickup = client
            .click_inventory(36, 0, SlotClickAction::Pickup, false, &[])
            .await
            .expect("pick up remaining hotbar stack for quick craft");
        assert_eq!(drag_pickup.cursor.count, 2);
        assert!(client.state().inventory().hotbar_slot(0).unwrap().is_empty());

        // Protocol 767 packs stage in the low two bits and drag mode in
        // the high two bits. Left drag is start=0, add-slot=1, finish=2.
        client
            .click_inventory(-999, 0, SlotClickAction::QuickCraft, false, &[])
            .await
            .expect("start quick-craft drag");
        client
            .click_inventory(32, 1, SlotClickAction::QuickCraft, false, &[])
            .await
            .expect("add first quick-craft slot");
        client
            .click_inventory(31, 1, SlotClickAction::QuickCraft, false, &[])
            .await
            .expect("add second quick-craft slot");
        let drag_finish = client
            .click_inventory(-999, 2, SlotClickAction::QuickCraft, false, &[])
            .await
            .expect("finish quick-craft drag");

        assert!(drag_finish.cursor.is_empty());
        assert!(
            drag_finish
                .changed_slots
                .iter()
                .any(|entry| entry.slot == 31 && entry.stack.count == 1)
        );
        assert!(
            drag_finish
                .changed_slots
                .iter()
                .any(|entry| entry.slot == 32 && entry.stack.count == 1)
        );
        assert_eq!(client.state().inventory().player().slots[31].count, 1);
        assert_eq!(client.state().inventory().player().slots[32].count, 1);

        // The server may remain silent when prediction matches, so poll the
        // authoritative inventory rather than requiring a Set Slot echo.
        let drag_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let first = rcon_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_drag_first",
                "inventory.22",
                "minecraft:stone[count=1]",
            )
            .await;
            let second = rcon_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_drag_second",
                "inventory.23",
                "minecraft:stone[count=1]",
            )
            .await;
            let hotbar_has_item = rcon_item_slot_contains(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_drag_hotbar",
                "hotbar.0",
            )
            .await;
            let cursor_has_item = rcon_item_slot_contains(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_drag_cursor",
                "player.cursor",
            )
            .await;
            if first && second && !hotbar_has_item && !cursor_has_item {
                break;
            }
            assert!(
                tokio::time::Instant::now() < drag_deadline,
                "server rejected quick-craft distribution: first={first}, second={second}, hotbar={hotbar_has_item}, cursor={cursor_has_item}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        // Verify number-key swap (button 1) against the authoritative server:
        // player inventory.24 (window slot 33) swaps with hotbar.1 (slot 37).
        let seed_main = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "item replace entity mcai_click inventory.24 with minecraft:stone 3",
        )
        .await;
        assert!(
            !seed_main.to_ascii_lowercase().contains("error"),
            "RCON failed to seed main-inventory swap stack: {seed_main}"
        );
        let seed_hotbar = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "item replace entity mcai_click hotbar.1 with minecraft:dirt 4",
        )
        .await;
        assert!(
            !seed_hotbar.to_ascii_lowercase().contains("error"),
            "RCON failed to seed hotbar swap stack: {seed_hotbar}"
        );

        let swap_seed_deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        while client
            .state()
            .inventory()
            .player()
            .slots
            .get(33)
            .is_none_or(|stack| stack.item_id != 1 || stack.count != 3)
            || client
                .state()
                .inventory()
                .hotbar_slot(1)
                .is_none_or(|stack| stack.item_id != 28 || stack.count != 4)
        {
            assert!(
                tokio::time::Instant::now() < swap_seed_deadline,
                "timed out waiting for server-seeded swap inventory state"
            );
            let update = client
                .next_update()
                .await
                .expect("decode swap seed update")
                .expect("server connection remains open");
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            if update.packet.state == ProtocolState::Play {
                answer_play_control(&client, name, &data).await;
                assert_ne!(name, "kick_disconnect", "server disconnected during swap seed: {data}");
            }
        }

        let swap = client
            .swap_inventory_with_hotbar(33, 1)
            .await
            .expect("send hotbar number-key swap");
        assert_eq!(swap.sync_id, 0);
        assert!(
            swap.changed_slots
                .iter()
                .any(|entry| entry.slot == 33 && entry.stack.item_id == 28 && entry.stack.count == 4),
            "swap prediction must place Dirt×4 into player slot 33: {}",
            swap.payload()
        );
        assert!(
            swap.changed_slots
                .iter()
                .any(|entry| entry.slot == 37 && entry.stack.item_id == 1 && entry.stack.count == 3),
            "swap prediction must place Stone×3 into hotbar slot 37: {}",
            swap.payload()
        );
        assert_eq!(client.state().inventory().player().slots[33].item_id, 28);
        assert_eq!(client.state().inventory().player().slots[33].count, 4);
        assert_eq!(client.state().inventory().hotbar_slot(1).unwrap().item_id, 1);
        assert_eq!(client.state().inventory().hotbar_slot(1).unwrap().count, 3);

        let swap_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let main_has_dirt = rcon_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_swap_main",
                "inventory.24",
                "minecraft:dirt[count=4]",
            )
            .await;
            let hotbar_has_stone = rcon_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_swap_hotbar",
                "hotbar.1",
                "minecraft:stone[count=3]",
            )
            .await;
            if main_has_dirt && hotbar_has_stone {
                break;
            }
            assert!(
                tokio::time::Instant::now() < swap_deadline,
                "server rejected number-key swap: main_has_dirt={main_has_dirt}, hotbar_has_stone={hotbar_has_stone}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        // Move into an empty hotbar slot is intentionally distinct from
        // swap: the semantic API must leave occupied destinations untouched.
        for command in [
            "item replace entity mcai_click inventory.23 with minecraft:stone 2",
            "item replace entity mcai_click hotbar.2 with air",
        ] {
            let output = rcon_command(&rcon_host, rcon_port, &rcon_password, command).await;
            assert!(
                !output.to_ascii_lowercase().contains("error"),
                "RCON failed to seed move-to-hotbar test ({command}): {output}"
            );
        }

        let move_seed_deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        while client
            .state()
            .inventory()
            .player()
            .slots
            .get(32)
            .is_none_or(|stack| stack.item_id != 1 || stack.count != 2)
            || client
                .state()
                .inventory()
                .hotbar_slot(2)
                .is_none_or(|stack| !stack.is_empty())
        {
            assert!(
                tokio::time::Instant::now() < move_seed_deadline,
                "timed out waiting for move-to-hotbar seed"
            );
            let update = client
                .next_update()
                .await
                .expect("decode move-to-hotbar seed update")
                .expect("server connection remains open");
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            if update.packet.state == ProtocolState::Play {
                answer_play_control(&client, name, &data).await;
                assert_ne!(name, "kick_disconnect", "server disconnected during move seed: {data}");
            }
        }

        let move_to_hotbar = client
            .move_inventory_to_hotbar(32, 2)
            .await
            .expect("move stack into empty hotbar slot");
        assert!(
            move_to_hotbar
                .changed_slots
                .iter()
                .any(|entry| entry.slot == 32 && entry.stack.is_empty()),
            "move-to-hotbar must empty source slot 32: {}",
            move_to_hotbar.payload()
        );
        assert!(
            move_to_hotbar.changed_slots.iter().any(|entry| {
                entry.slot == 38 && entry.stack.item_id == 1 && entry.stack.count == 2
            }),
            "move-to-hotbar must fill hotbar slot 2: {}",
            move_to_hotbar.payload()
        );

        let move_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let source_cleared = !rcon_item_slot_contains(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_move_source",
                "inventory.23",
            )
            .await;
            let hotbar_filled = rcon_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_move_hotbar",
                "hotbar.2",
                "minecraft:stone[count=2]",
            )
            .await;
            if source_cleared && hotbar_filled {
                break;
            }
            assert!(
                tokio::time::Instant::now() < move_deadline,
                "server rejected move-to-hotbar: source_cleared={source_cleared}, hotbar_filled={hotbar_filled}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        // Throw one item, then the entire remaining stack. Verify both the
        // source inventory slot and the spawned item-entity stack count.
        let clear_drops = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "kill @e[type=minecraft:item]",
        )
        .await;
        assert!(
            !clear_drops.to_ascii_lowercase().contains("error"),
            "RCON failed to clear item entities before throw test: {clear_drops}"
        );
        let seed_throw_one = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "item replace entity mcai_click inventory.24 with minecraft:stone 3",
        )
        .await;
        assert!(
            !seed_throw_one.to_ascii_lowercase().contains("error"),
            "RCON failed to seed single-item throw test: {seed_throw_one}"
        );

        let throw_seed_deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        while client
            .state()
            .inventory()
            .player()
            .slots
            .get(33)
            .is_none_or(|stack| stack.item_id != 1 || stack.count != 3)
        {
            assert!(
                tokio::time::Instant::now() < throw_seed_deadline,
                "timed out waiting for single-item throw seed"
            );
            let update = client
                .next_update()
                .await
                .expect("decode single-item throw seed update")
                .expect("server connection remains open");
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            if update.packet.state == ProtocolState::Play {
                answer_play_control(&client, name, &data).await;
                assert_ne!(name, "kick_disconnect", "server disconnected during throw seed: {data}");
            }
        }

        let (throw_one, throw_one_action_id) = client
            .click_inventory_tracked(33, 0, SlotClickAction::Throw, false, &[])
            .await
            .expect("send single-item throw with reconciliation tracking");
        let throw_one_action_id =
            throw_one_action_id.expect("single-item throw has a predicted state transition");
        assert!(
            client
                .pending_inventory_action_ids()
                .contains(&throw_one_action_id),
            "tracked throw action ID must remain pending until authoritative slot state arrives"
        );
        assert_eq!(client.state().inventory().pending_drop_prediction_count(), 1);
        let observed_one = wait_for_observed_drop(&mut client, 1, 1).await;
        assert_eq!(observed_one.stack.count, 1);
        assert_eq!(
            observed_one.resolution,
            PredictedDropResolution::Observed
        );
        assert!(
            throw_one
                .changed_slots
                .iter()
                .any(|entry| entry.slot == 33 && entry.stack.item_id == 1 && entry.stack.count == 2),
            "single-item throw prediction must leave Stone×2 in slot 33: {}",
            throw_one.payload()
        );

        let throw_one_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let source_has_two = rcon_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_throw_one_source",
                "inventory.24",
                "minecraft:stone[count=2]",
            )
            .await;
            let dropped_count = rcon_item_entity_stack_count(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "minecraft:stone",
            )
            .await;
            if source_has_two && dropped_count == Some(1) {
                break;
            }
            assert!(
                tokio::time::Instant::now() < throw_one_deadline,
                "server rejected single-item throw: source_has_two={source_has_two}, dropped_count={dropped_count:?}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        let single_throw_packets =
            settle_live_screen_updates(&mut client, "single throw authoritative slot update").await;
        let single_throw_inventory_echoes: Vec<_> = single_throw_packets
            .iter()
            .filter(|(name, _)| matches!(name.as_str(), "set_slot" | "window_items"))
            .collect();
        assert!(
            single_throw_inventory_echoes.is_empty(),
            "this server run unexpectedly echoed inventory state for a predicted throw: {single_throw_inventory_echoes:?}"
        );
        let throw_one_action = wait_for_inventory_action_event(
            &mut client,
            throw_one_action_id,
            "single-item throw without a slot echo",
        )
        .await;
        assert_eq!(
            throw_one_action.resolution,
            InventoryActionResolution::Unconfirmed,
            "without an inventory echo, silence must not be presented as confirmation or rejection: {throw_one_action:?}"
        );
        assert_eq!(
            throw_one_action.reason,
            Some(InventoryActionInvalidation::Timeout)
        );
        assert_eq!(throw_one_action.changed_slots, vec![33]);
        assert!(throw_one_action.mismatched_slots.is_empty());

        let clear_single_drop = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "kill @e[type=minecraft:item]",
        )
        .await;
        assert!(
            !clear_single_drop.to_ascii_lowercase().contains("error"),
            "RCON failed to clear single dropped item before full-stack throw: {clear_single_drop}"
        );
        let seed_throw_all = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "item replace entity mcai_click inventory.24 with minecraft:dirt 3",
        )
        .await;
        assert!(
            !seed_throw_all.to_ascii_lowercase().contains("error"),
            "RCON failed to seed full-stack throw test: {seed_throw_all}"
        );

        let throw_all_seed_deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        while client
            .state()
            .inventory()
            .player()
            .slots
            .get(33)
            .is_none_or(|stack| stack.item_id != 28 || stack.count != 3)
        {
            assert!(
                tokio::time::Instant::now() < throw_all_seed_deadline,
                "timed out waiting for full-stack throw seed"
            );
            let update = client
                .next_update()
                .await
                .expect("decode full-stack throw seed update")
                .expect("server connection remains open");
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            if update.packet.state == ProtocolState::Play {
                answer_play_control(&client, name, &data).await;
                assert_ne!(name, "kick_disconnect", "server disconnected during full-stack throw seed: {data}");
            }
        }

        let (throw_all, throw_all_action_id) = client
            .click_inventory_tracked(33, 1, SlotClickAction::Throw, false, &[])
            .await
            .expect("send full-stack throw with reconciliation tracking");
        let throw_all_action_id =
            throw_all_action_id.expect("full-stack throw has a predicted state transition");
        assert!(
            client
                .pending_inventory_action_ids()
                .contains(&throw_all_action_id),
            "tracked full-stack throw action ID must remain pending until server slot state arrives"
        );
        assert_eq!(client.state().inventory().pending_drop_prediction_count(), 1);
        let observed_all = wait_for_observed_drop(&mut client, 28, 3).await;
        assert_eq!(observed_all.stack.count, 3);
        assert_eq!(
            observed_all.resolution,
            PredictedDropResolution::Observed
        );
        assert!(
            throw_all
                .changed_slots
                .iter()
                .any(|entry| entry.slot == 33 && entry.stack.is_empty()),
            "full-stack throw prediction must empty slot 33: {}",
            throw_all.payload()
        );

        let throw_all_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let source_still_has_dirt = rcon_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_throw_all_source",
                "inventory.24",
                "minecraft:dirt",
            )
            .await;
            let dropped_count = rcon_item_entity_stack_count(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "minecraft:dirt",
            )
            .await;
            if !source_still_has_dirt && dropped_count == Some(3) {
                break;
            }
            assert!(
                tokio::time::Instant::now() < throw_all_deadline,
                "server rejected full-stack throw: source_still_has_dirt={source_still_has_dirt}, dropped_count={dropped_count:?}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        let full_throw_packets =
            settle_live_screen_updates(&mut client, "full-stack throw authoritative slot update").await;
        let full_throw_inventory_echoes: Vec<_> = full_throw_packets
            .iter()
            .filter(|(name, _)| matches!(name.as_str(), "set_slot" | "window_items"))
            .collect();
        assert!(
            full_throw_inventory_echoes.is_empty(),
            "this server run unexpectedly echoed inventory state for a predicted full-stack throw: {full_throw_inventory_echoes:?}"
        );
        let throw_all_action = wait_for_inventory_action_event(
            &mut client,
            throw_all_action_id,
            "full-stack throw without a slot echo",
        )
        .await;
        assert_eq!(
            throw_all_action.resolution,
            InventoryActionResolution::Unconfirmed,
            "without an inventory echo, silence must not be presented as confirmation or rejection: {throw_all_action:?}"
        );
        assert_eq!(
            throw_all_action.reason,
            Some(InventoryActionInvalidation::Timeout)
        );
        assert_eq!(throw_all_action.changed_slots, vec![33]);
        assert!(throw_all_action.mismatched_slots.is_empty());

        // Pickup All: take a small seed stack, collect partial stacks first,
        // then top up from a full stack, and finally deposit the cursor so the
        // server-authoritative total can be inspected through RCON.
        for command in [
            "clear mcai_click minecraft:stone",
            "item replace entity mcai_click inventory.23 with minecraft:stone 64",
            "item replace entity mcai_click inventory.24 with minecraft:stone 20",
            "item replace entity mcai_click inventory.25 with minecraft:stone 30",
            "item replace entity mcai_click inventory.26 with minecraft:stone 5",
            "item replace entity mcai_click hotbar.0 with air",
        ] {
            let output = rcon_command(&rcon_host, rcon_port, &rcon_password, command).await;
            assert!(
                !output.to_ascii_lowercase().contains("error"),
                "RCON setup command failed ({command}): {output}"
            );
        }

        let pickup_all_seed_deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        loop {
            let slots = &client.state().inventory().player().slots;
            let seeded = slots.get(32).is_some_and(|stack| stack.item_id == 1 && stack.count == 64)
                && slots.get(33).is_some_and(|stack| stack.item_id == 1 && stack.count == 20)
                && slots.get(34).is_some_and(|stack| stack.item_id == 1 && stack.count == 30)
                && slots.get(35).is_some_and(|stack| stack.item_id == 1 && stack.count == 5)
                && client.state().inventory().hotbar_slot(0).is_some_and(|stack| stack.is_empty());
            if seeded {
                break;
            }
            assert!(
                tokio::time::Instant::now() < pickup_all_seed_deadline,
                "timed out waiting for server-seeded Pickup All stacks"
            );
            let update = client
                .next_update()
                .await
                .expect("decode Pickup All seed update")
                .expect("server connection remains open");
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            if update.packet.state == ProtocolState::Play {
                answer_play_control(&client, name, &data).await;
                assert_ne!(name, "kick_disconnect", "server disconnected during Pickup All seed: {data}");
            }
        }

        let seed_pickup = client
            .click_inventory(35, 0, SlotClickAction::Pickup, false, &[])
            .await
            .expect("pick up seed stack for Pickup All");
        assert_eq!(seed_pickup.cursor.count, 5);
        assert!(client.state().inventory().player().slots[35].is_empty());

        let pickup_all = client
            .collect_matching_items(35)
            .await
            .expect("collect matching stacks into cursor");
        assert_eq!(pickup_all.cursor.count, 64);
        assert!(
            pickup_all
                .changed_slots
                .iter()
                .any(|entry| entry.slot == 32 && entry.stack.item_id == 1 && entry.stack.count == 55),
            "Pickup All should take nine items from the full stack after partial stacks: {}",
            pickup_all.payload()
        );
        assert!(
            pickup_all.changed_slots.iter().any(|entry| entry.slot == 33 && entry.stack.is_empty()),
            "Pickup All should empty the first partial stack: {}",
            pickup_all.payload()
        );
        assert!(
            pickup_all.changed_slots.iter().any(|entry| entry.slot == 34 && entry.stack.is_empty()),
            "Pickup All should empty the second partial stack: {}",
            pickup_all.payload()
        );

        let deposit_cursor = client
            .click_inventory(36, 0, SlotClickAction::Pickup, false, &[])
            .await
            .expect("deposit collected stack into empty hotbar slot");
        assert!(deposit_cursor.cursor.is_empty());
        assert_eq!(client.state().inventory().hotbar_slot(0).unwrap().count, 64);

        let pickup_all_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let full_stack_remainder = rcon_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_pickup_all_full",
                "inventory.23",
                "minecraft:stone[count=55]",
            )
            .await;
            let first_partial_cleared = !rcon_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_pickup_all_first_partial",
                "inventory.24",
                "minecraft:stone",
            )
            .await;
            let second_partial_cleared = !rcon_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_pickup_all_second_partial",
                "inventory.25",
                "minecraft:stone",
            )
            .await;
            let seed_stack_cleared = !rcon_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_pickup_all_seed",
                "inventory.26",
                "minecraft:stone",
            )
            .await;
            let cursor_deposited = rcon_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_pickup_all_deposit",
                "hotbar.0",
                "minecraft:stone[count=64]",
            )
            .await;
            if full_stack_remainder
                && first_partial_cleared
                && second_partial_cleared
                && seed_stack_cleared
                && cursor_deposited
            {
                break;
            }
            assert!(
                tokio::time::Instant::now() < pickup_all_deadline,
                "server Pickup All mismatch: full_remainder={full_stack_remainder}, partials=({first_partial_cleared},{second_partial_cleared}), seed_cleared={seed_stack_cleared}, cursor_deposited={cursor_deposited}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }


        // Exercise the type-aware generic-container adapter against an
        // actual vanilla chest. The server decides the layout; open_window
        // must report generic_9x3 (registry ID 2) and window_items must contain
        // 27 chest slots followed by the 36 player slots.
        let clear_inventory = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "clear mcai_click",
        )
        .await;
        assert!(
            !clear_inventory.to_ascii_lowercase().contains("error"),
            "RCON failed to clear the player inventory before chest quick-move: {clear_inventory}"
        );

        let empty_inventory_deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while !client
            .state()
            .inventory()
            .hotbar_slot(0)
            .is_some_and(|stack| stack.is_empty())
            || !client
                .state()
                .inventory()
                .hotbar_slot(8)
                .is_some_and(|stack| stack.is_empty())
        {
            assert!(
                tokio::time::Instant::now() < empty_inventory_deadline,
                "timed out waiting for cleared hotbar slots"
            );
            let update = client
                .next_update()
                .await
                .expect("decode cleared-inventory update")
                .expect("server connection remains open");
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            if update.packet.state == ProtocolState::Play {
                answer_play_control(&client, name, &data).await;
                assert_ne!(name, "kick_disconnect", "server disconnected while clearing inventory: {data}");
            }
        }

        let position_output = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "data get entity mcai_click Pos",
        )
        .await;
        let player_position = parse_rcon_vec3(&position_output);
        let chest_position = [
            player_position[0].floor() as i32 + 1,
            player_position[1].floor() as i32,
            player_position[2].floor() as i32,
        ];
        let set_chest = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            &format!(
                "setblock {} {} {} minecraft:chest[facing=north]",
                chest_position[0], chest_position[1], chest_position[2]
            ),
        )
        .await;
        assert!(
            !set_chest.to_ascii_lowercase().contains("error"),
            "RCON failed to place quick-move chest: {set_chest}"
        );
        let seed_chest = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            &format!(
                "item replace block {} {} {} container.0 with minecraft:stone 5",
                chest_position[0], chest_position[1], chest_position[2]
            ),
        )
        .await;
        assert!(
            !seed_chest.to_ascii_lowercase().contains("error"),
            "RCON failed to seed chest quick-move slot: {seed_chest}"
        );

        // The player stands west of the chest. Face ID 4 is West, with the
        // hit point placed on the center of that face.
        client
            .send_packet(
                "block_place",
                &serde_json::json!({
                    "hand": 0,
                    "location": {
                        "x": chest_position[0],
                        "z": chest_position[2],
                        "y": chest_position[1]
                    },
                    "direction": 4,
                    "cursorX": 0.0,
                    "cursorY": 0.5,
                    "cursorZ": 0.5,
                    "insideBlock": false,
                    "sequence": 1
                }),
            )
            .await
            .expect("interact with the live chest block");

        let mut chest_window_id = None;
        let mut chest_content_synced = false;
        let chest_open_deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        while chest_window_id.is_none() || !chest_content_synced {
            assert!(
                tokio::time::Instant::now() < chest_open_deadline,
                "timed out waiting for server-opened chest: window={chest_window_id:?}, synced={chest_content_synced}"
            );
            let update = client
                .next_update()
                .await
                .expect("decode chest-open update")
                .expect("server connection remains open");
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            if update.packet.state == ProtocolState::Play {
                answer_play_control(&client, name, &data).await;
                assert_ne!(name, "kick_disconnect", "server disconnected while opening chest: {data}");
                if name == "open_window" {
                    assert_eq!(
                        data["inventoryType"].as_i64(),
                        Some(2),
                        "vanilla chest must use generic_9x3 registry type ID 2"
                    );
                    chest_window_id = data["windowId"].as_i64().map(|id| id as u8);
                } else if name == "window_items"
                    && chest_window_id
                        == data["windowId"].as_i64().map(|id| id as u8)
                {
                    chest_content_synced = true;
                }
            }
        }

        let chest_window_id = chest_window_id.expect("open_window supplied a sync ID");
        let chest_window = client
            .state()
            .inventory()
            .window(chest_window_id)
            .expect("opened chest is present in InventoryRuntime");
        assert_eq!(chest_window.inventory_type, Some(2));
        assert_eq!(chest_window.container.slots.len(), 63);
        assert_eq!(chest_window.container.slots[0].item_id, 1);
        assert_eq!(chest_window.container.slots[0].count, 5);

        let chest_to_player = client
            .quick_move_inventory_slot(0)
            .await
            .expect("quick-move Stone from chest to player inventory");
        assert_eq!(chest_to_player.sync_id, chest_window_id);
        assert!(chest_to_player
            .changed_slots
            .iter()
            .any(|entry| entry.slot == 0 && entry.stack.is_empty()));
        assert!(chest_to_player
            .changed_slots
            .iter()
            .any(|entry| entry.slot == 62 && entry.stack.item_id == 1 && entry.stack.count == 5));

        let chest_to_player_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let chest_source_empty = !rcon_block_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_chest_stone_source",
                chest_position,
                "container.0",
                "minecraft:stone",
            )
            .await;
            let hotbar_eight_has_stone = rcon_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_chest_stone_destination",
                "hotbar.8",
                "minecraft:stone[count=5]",
            )
            .await;
            if chest_source_empty && hotbar_eight_has_stone {
                break;
            }
            assert!(
                tokio::time::Instant::now() < chest_to_player_deadline,
                "server chest-to-player quick-move mismatch: source_empty={chest_source_empty}, hotbar8_has_stone={hotbar_eight_has_stone}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        let seed_player_hotbar = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "item replace entity mcai_click hotbar.0 with minecraft:dirt 3",
        )
        .await;
        assert!(
            !seed_player_hotbar.to_ascii_lowercase().contains("error"),
            "RCON failed to seed player-to-chest quick-move: {seed_player_hotbar}"
        );
        let hotbar_seed_deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while !client
            .state()
            .inventory()
            .hotbar_slot(0)
            .is_some_and(|stack| stack.item_id == 28 && stack.count == 3)
        {
            assert!(
                tokio::time::Instant::now() < hotbar_seed_deadline,
                "timed out waiting for server-seeded Dirt in hotbar slot 0"
            );
            let update = client
                .next_update()
                .await
                .expect("decode player-to-chest seed update")
                .expect("server connection remains open");
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            if update.packet.state == ProtocolState::Play {
                answer_play_control(&client, name, &data).await;
                assert_ne!(name, "kick_disconnect", "server disconnected during hotbar seed: {data}");
            }
        }
        assert_eq!(
            client
                .state()
                .inventory()
                .window(chest_window_id)
                .unwrap()
                .container
                .slots[54]
                .item_id,
            28,
            "window tail must mirror the authoritative hotbar.0 update"
        );

        let player_to_chest = client
            .quick_move_inventory_slot(54)
            .await
            .expect("quick-move Dirt from player hotbar into chest");
        assert_eq!(player_to_chest.sync_id, chest_window_id);
        assert!(player_to_chest
            .changed_slots
            .iter()
            .any(|entry| entry.slot == 54 && entry.stack.is_empty()));
        assert!(player_to_chest
            .changed_slots
            .iter()
            .any(|entry| entry.slot == 0 && entry.stack.item_id == 28 && entry.stack.count == 3));

        let player_to_chest_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let chest_has_dirt = rcon_block_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_chest_dirt_destination",
                chest_position,
                "container.0",
                "minecraft:dirt[count=3]",
            )
            .await;
            let player_hotbar_empty = !rcon_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_chest_dirt_source",
                "hotbar.0",
                "minecraft:dirt",
            )
            .await;
            if chest_has_dirt && player_hotbar_empty {
                break;
            }
            assert!(
                tokio::time::Instant::now() < player_to_chest_deadline,
                "server player-to-chest quick-move mismatch: chest_has_dirt={chest_has_dirt}, hotbar0_empty={player_hotbar_empty}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        // Validate item-specific stack limits against the authoritative vanilla
        // 1.21.1 server, not only against the local prediction model.
        let seed_bucket_15 = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            &format!(
                "item replace block {} {} {} container.0 with minecraft:bucket 15",
                chest_position[0], chest_position[1], chest_position[2]
            ),
        )
        .await;
        let seed_bucket_4 = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            &format!(
                "item replace block {} {} {} container.1 with minecraft:bucket 4",
                chest_position[0], chest_position[1], chest_position[2]
            ),
        )
        .await;
        let seed_water_a = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            &format!(
                "item replace block {} {} {} container.2 with minecraft:water_bucket 1",
                chest_position[0], chest_position[1], chest_position[2]
            ),
        )
        .await;
        let seed_water_b = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            &format!(
                "item replace block {} {} {} container.3 with minecraft:water_bucket 1",
                chest_position[0], chest_position[1], chest_position[2]
            ),
        )
        .await;
        for response in [&seed_bucket_15, &seed_bucket_4, &seed_water_a, &seed_water_b] {
            assert!(
                !response.to_ascii_lowercase().contains("error"),
                "RCON failed to seed stack-limit fixtures: {response}"
            );
        }

        let stack_seed_deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        while !client
            .state()
            .inventory()
            .window(chest_window_id)
            .is_some_and(|window| {
                window.container.slots.first().is_some_and(|stack| {
                    stack.item_id == 908 && stack.count == 15 && stack.max_count == 16
                }) && window.container.slots.get(1).is_some_and(|stack| {
                    stack.item_id == 908 && stack.count == 4 && stack.max_count == 16
                }) && window.container.slots.get(2).is_some_and(|stack| {
                    stack.item_id == 909 && stack.count == 1 && stack.max_count == 1
                }) && window.container.slots.get(3).is_some_and(|stack| {
                    stack.item_id == 909 && stack.count == 1 && stack.max_count == 1
                })
            })
        {
            assert!(
                tokio::time::Instant::now() < stack_seed_deadline,
                "timed out waiting for server-seeded bucket and water-bucket stacks"
            );
            let update = client
                .next_update()
                .await
                .expect("decode item stack-limit seed update")
                .expect("server connection remains open");
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            if update.packet.state == ProtocolState::Play {
                answer_play_control(&client, name, &data).await;
                assert_ne!(name, "kick_disconnect", "server disconnected during stack-limit seed: {data}");
            }
        }

        // A bucket has a vanilla maximum of 16. Merging 4 into 15 must stop
        // at 16 and leave 3 on the cursor.
        let bucket_pickup = client
            .click_inventory(1, 0, SlotClickAction::Pickup, false, &[])
            .await
            .expect("pick up four buckets from chest slot 1");
        assert_eq!(bucket_pickup.cursor.count, 4);
        let bucket_merge = client
            .click_inventory(0, 0, SlotClickAction::Pickup, false, &[])
            .await
            .expect("merge buckets into the partially filled stack");
        assert_eq!(bucket_merge.changed_slots.iter().find(|entry| entry.slot == 0).unwrap().stack.count, 16);
        assert_eq!(bucket_merge.cursor.count, 3);
        assert_eq!(
            client
                .state()
                .inventory()
                .window(chest_window_id)
                .unwrap()
                .container
                .slots[0]
                .max_count,
            16
        );

        let bucket_merge_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let target_full = rcon_block_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_bucket_limit_target",
                chest_position,
                "container.0",
                "minecraft:bucket[count=16]",
            )
            .await;
            let source_empty = !rcon_block_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_bucket_limit_source",
                chest_position,
                "container.1",
                "minecraft:bucket",
            )
            .await;
            let cursor_has_three = rcon_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_bucket_limit_cursor",
                "player.cursor",
                "minecraft:bucket[count=3]",
            )
            .await;
            if target_full && source_empty && cursor_has_three {
                break;
            }
            assert!(
                tokio::time::Instant::now() < bucket_merge_deadline,
                "server bucket stack-limit mismatch: target_full={target_full}, source_empty={source_empty}, cursor_has_three={cursor_has_three}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        // Deposit the remainder before checking a max-count-one item.
        let bucket_deposit = client
            .click_inventory(4, 0, SlotClickAction::Pickup, false, &[])
            .await
            .expect("deposit remaining three buckets into an empty chest slot");
        assert!(bucket_deposit.cursor.is_empty());
        assert_eq!(bucket_deposit.changed_slots.iter().find(|entry| entry.slot == 4).unwrap().stack.count, 3);

        let bucket_deposit_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let deposited = rcon_block_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_bucket_limit_deposit",
                chest_position,
                "container.4",
                "minecraft:bucket[count=3]",
            )
            .await;
            let cursor_empty = !rcon_item_slot_contains(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_bucket_limit_cursor_empty",
                "player.cursor",
            )
            .await;
            if deposited && cursor_empty {
                break;
            }
            assert!(
                tokio::time::Instant::now() < bucket_deposit_deadline,
                "server did not confirm bucket remainder deposit"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        // A water bucket has a maximum of one. Clicking another water bucket
        // while carrying one must not merge or replace either stack.
        let water_pickup = client
            .click_inventory(2, 0, SlotClickAction::Pickup, false, &[])
            .await
            .expect("pick up water bucket from chest slot 2");
        assert_eq!(water_pickup.cursor.count, 1);
        let water_merge = client
            .click_inventory(3, 0, SlotClickAction::Pickup, false, &[])
            .await
            .expect("attempt to merge into another water bucket");
        assert_eq!(water_merge.cursor.count, 1);
        assert!(
            water_merge.changed_slots.iter().all(|entry| entry.slot != 3),
            "max-count-one water bucket must not merge into a full stack"
        );
        let water_window = client
            .state()
            .inventory()
            .window(chest_window_id)
            .expect("chest remains open");
        assert!(water_window.container.slots[2].is_empty());
        assert_eq!(water_window.container.slots[3].count, 1);
        assert_eq!(water_window.container.slots[3].max_count, 1);

        let water_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let source_empty = !rcon_block_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_water_bucket_source",
                chest_position,
                "container.2",
                "minecraft:water_bucket",
            )
            .await;
            let target_unchanged = rcon_block_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_water_bucket_target",
                chest_position,
                "container.3",
                "minecraft:water_bucket[count=1]",
            )
            .await;
            let cursor_has_one = rcon_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_water_bucket_cursor",
                "player.cursor",
                "minecraft:water_bucket[count=1]",
            )
            .await;
            if source_empty && target_unchanged && cursor_has_one {
                break;
            }
            assert!(
                tokio::time::Instant::now() < water_deadline,
                "server water-bucket stack-limit mismatch: source_empty={source_empty}, target_unchanged={target_unchanged}, cursor_has_one={cursor_has_one}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }


        // Deposit the carried water bucket before replacing the chest with a
        // hopper. This keeps cursor ownership deterministic across the window
        // replacement.
        let water_bucket_deposit = client
            .click_inventory(5, 0, SlotClickAction::Pickup, false, &[])
            .await
            .expect("deposit carried water bucket into the chest");
        assert!(water_bucket_deposit.cursor.is_empty());
        assert!(water_bucket_deposit.changed_slots.iter().any(|entry| {
            entry.slot == 5 && entry.stack.item_id == 909 && entry.stack.count == 1
        }));
        let water_bucket_deposit_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let deposited = rcon_block_item_slot_matches(
                &rcon_host, rcon_port, &rcon_password,
                "mcai_hopper_prepare_water_bucket", chest_position,
                "container.5", "minecraft:water_bucket[count=1]",
            ).await;
            let cursor_empty = !rcon_item_slot_contains(
                &rcon_host, rcon_port, &rcon_password,
                "mcai_hopper_prepare_cursor", "player.cursor",
            ).await;
            if deposited && cursor_empty { break; }
            assert!(
                tokio::time::Instant::now() < water_bucket_deposit_deadline,
                "server did not confirm water-bucket cursor deposit"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        // Replacing the chest invalidates its backing inventory. Opening the
        // hopper below makes vanilla close the previous ScreenHandler itself;
        // the server emits Close Screen before Open Screen. A client-originated
        // Close Screen packet has no serverbound ACK in 1.21.1.
        let set_hopper = rcon_command(
            &rcon_host, rcon_port, &rcon_password,
            &format!(
                "setblock {} {} {} minecraft:hopper[facing=north]",
                chest_position[0], chest_position[1], chest_position[2]
            ),
        ).await;
        assert!(
            !set_hopper.to_ascii_lowercase().contains("error"),
            "RCON failed to replace chest with hopper: {set_hopper}"
        );
        let seed_hopper = rcon_command(
            &rcon_host, rcon_port, &rcon_password,
            &format!(
                "item replace block {} {} {} container.0 with minecraft:stone 59",
                chest_position[0], chest_position[1], chest_position[2]
            ),
        ).await;
        assert!(
            !seed_hopper.to_ascii_lowercase().contains("error"),
            "RCON failed to seed hopper source: {seed_hopper}"
        );

        // Re-open the replaced block. The registry ID is read back through
        // minecraft:menu instead of assuming a fixed numeric menu ID.
        client
            .send_packet(
                "block_place",
                &serde_json::json!({
                    "hand": 0,
                    "location": {
                        "x": chest_position[0],
                        "z": chest_position[2],
                        "y": chest_position[1]
                    },
                    "direction": 4,
                    "cursorX": 0.0,
                    "cursorY": 0.5,
                    "cursorZ": 0.5,
                    "insideBlock": false,
                    "sequence": 2
                }),
            )
            .await
            .expect("interact with the live hopper block");

        // ScreenHandlerType registration order in vanilla 1.21.1 assigns
        // the hopper menu type raw ID 16. The menu registry is not synced by
        // Registry Data packets, so do not look it up in ClientWorld registries.
        let expected_hopper_type = 16_i64;
        let mut hopper_window_id = None;
        let mut hopper_content_synced = false;
        let hopper_open_deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        while hopper_window_id.is_none() || !hopper_content_synced {
            assert!(
                tokio::time::Instant::now() < hopper_open_deadline,
                "timed out waiting for server-opened hopper: window={hopper_window_id:?}, synced={hopper_content_synced}"
            );
            let update = client
                .next_update()
                .await
                .expect("decode hopper-open update")
                .expect("server connection remains open");
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            if update.packet.state == ProtocolState::Play {
                answer_play_control(&client, name, &data).await;
                assert_ne!(name, "kick_disconnect", "server disconnected while opening hopper: {data}");
                if name == "open_window" {
                    assert_eq!(
                        data["inventoryType"].as_i64(),
                        Some(expected_hopper_type),
                        "open_window must reference minecraft:hopper in the synced menu registry"
                    );
                    hopper_window_id = data["windowId"].as_i64().map(|id| id as u8);
                } else if name == "window_items"
                    && hopper_window_id == data["windowId"].as_i64().map(|id| id as u8)
                {
                    hopper_content_synced = true;
                }
            }
        }

        let hopper_window_id = hopper_window_id.expect("open_window supplied a hopper sync ID");
        let hopper_window = client
            .state()
            .inventory()
            .window(hopper_window_id)
            .expect("opened hopper is present in InventoryRuntime");
        assert_eq!(hopper_window.inventory_type_key.as_deref(), Some("minecraft:hopper"));
        assert_eq!(hopper_window.container.slots.len(), 41);
        assert_eq!(hopper_window.container.slots[0].item_id, 1);
        assert_eq!(hopper_window.container.slots[0].count, 59);
        assert_eq!(hopper_window.container.slots[40].item_id, 1);
        assert_eq!(hopper_window.container.slots[40].count, 5);

        // Hopper slot -> player inventory: 59 Stone merges into hotbar.8's
        // existing 5, following vanilla's reverse player-slot traversal.
        let hopper_to_player = client
            .quick_move_inventory_slot(0)
            .await
            .expect("quick-move Stone from hopper to player inventory");
        assert_eq!(hopper_to_player.sync_id, hopper_window_id);
        assert!(hopper_to_player.changed_slots.iter().any(|entry| {
            entry.slot == 0 && entry.stack.is_empty()
        }));
        assert!(hopper_to_player.changed_slots.iter().any(|entry| {
            entry.slot == 40 && entry.stack.item_id == 1 && entry.stack.count == 64
        }));
        let hopper_to_player_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let hopper_source_empty = !rcon_block_item_slot_matches(
                &rcon_host, rcon_port, &rcon_password,
                "mcai_hopper_to_player_source", chest_position,
                "container.0", "minecraft:stone",
            ).await;
            let hotbar_eight_full = rcon_item_slot_matches(
                &rcon_host, rcon_port, &rcon_password,
                "mcai_hopper_to_player_target", "hotbar.8",
                "minecraft:stone[count=64]",
            ).await;
            if hopper_source_empty && hotbar_eight_full { break; }
            assert!(
                tokio::time::Instant::now() < hopper_to_player_deadline,
                "server hopper-to-player mismatch: source_empty={hopper_source_empty}, hotbar8_full={hotbar_eight_full}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        // Player hotbar -> hopper: the player tail starts at screen slot 5,
        // so hotbar.0 is screen slot 32 and must route forward into hopper 0..5.
        let seed_player_hopper = rcon_command(
            &rcon_host, rcon_port, &rcon_password,
            "item replace entity mcai_click hotbar.0 with minecraft:dirt 3",
        ).await;
        assert!(
            !seed_player_hopper.to_ascii_lowercase().contains("error"),
            "RCON failed to seed player-to-hopper source: {seed_player_hopper}"
        );
        let hopper_seed_deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while !client.state().inventory().window(hopper_window_id).is_some_and(|window| {
            window.container.slots.get(32).is_some_and(|stack| {
                stack.item_id == 28 && stack.count == 3
            })
        }) {
            assert!(
                tokio::time::Instant::now() < hopper_seed_deadline,
                "timed out waiting for Dirt in hopper window's hotbar.0 mirror"
            );
            let update = client
                .next_update()
                .await
                .expect("decode player-to-hopper seed update")
                .expect("server connection remains open");
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            if update.packet.state == ProtocolState::Play {
                answer_play_control(&client, name, &data).await;
                assert_ne!(name, "kick_disconnect", "server disconnected during player-to-hopper seed: {data}");
            }
        }

        let player_to_hopper = client
            .quick_move_inventory_slot(32)
            .await
            .expect("quick-move Dirt from player hotbar into hopper");
        assert_eq!(player_to_hopper.sync_id, hopper_window_id);
        assert!(player_to_hopper.changed_slots.iter().any(|entry| {
            entry.slot == 32 && entry.stack.is_empty()
        }));
        assert!(player_to_hopper.changed_slots.iter().any(|entry| {
            entry.slot == 0 && entry.stack.item_id == 28 && entry.stack.count == 3
        }));
        let player_to_hopper_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let hopper_has_dirt = rcon_block_item_slot_matches(
                &rcon_host, rcon_port, &rcon_password,
                "mcai_player_to_hopper_target", chest_position,
                "container.0", "minecraft:dirt[count=3]",
            ).await;
            let player_hotbar_empty = !rcon_item_slot_matches(
                &rcon_host, rcon_port, &rcon_password,
                "mcai_player_to_hopper_source", "hotbar.0",
                "minecraft:dirt",
            ).await;
            if hopper_has_dirt && player_hotbar_empty { break; }
            assert!(
                tokio::time::Instant::now() < player_to_hopper_deadline,
                "server player-to-hopper mismatch: hopper_has_dirt={hopper_has_dirt}, hotbar0_empty={player_hotbar_empty}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        // Replace the Hopper with a Furnace and validate recipe/fuel-driven
        // quick-move classification against the authoritative 1.21.1 server.
        let set_furnace = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            &format!(
                "setblock {} {} {} minecraft:furnace[facing=north]",
                chest_position[0], chest_position[1], chest_position[2]
            ),
        )
        .await;
        assert!(
            !set_furnace.to_ascii_lowercase().contains("error"),
            "RCON failed to replace Hopper with Furnace: {set_furnace}"
        );

        client
            .send_packet(
                "block_place",
                &serde_json::json!({
                    "hand": 0,
                    "location": {
                        "x": chest_position[0],
                        "z": chest_position[2],
                        "y": chest_position[1]
                    },
                    "direction": 4,
                    "cursorX": 0.0,
                    "cursorY": 0.5,
                    "cursorZ": 0.5,
                    "insideBlock": false,
                    "sequence": 3
                }),
            )
            .await
            .expect("interact with the live Furnace block");

        let mut furnace_window_id = None;
        let mut furnace_content_synced = false;
        let furnace_open_deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        while furnace_window_id.is_none() || !furnace_content_synced {
            assert!(
                tokio::time::Instant::now() < furnace_open_deadline,
                "timed out waiting for server-opened Furnace: window={furnace_window_id:?}, synced={furnace_content_synced}"
            );
            let update = client
                .next_update()
                .await
                .expect("decode Furnace-open update")
                .expect("server connection remains open");
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            if update.packet.state == ProtocolState::Play {
                answer_play_control(&client, name, &data).await;
                assert_ne!(name, "kick_disconnect", "server disconnected while opening Furnace: {data}");
                if name == "open_window" {
                    assert_eq!(
                        data["inventoryType"].as_i64(),
                        Some(14),
                        "vanilla Furnace uses ScreenHandlerType raw ID 14"
                    );
                    furnace_window_id = data["windowId"].as_i64().map(|id| id as u8);
                } else if name == "window_items"
                    && furnace_window_id == data["windowId"].as_i64().map(|id| id as u8)
                {
                    furnace_content_synced = true;
                }
            }
        }

        let furnace_window_id = furnace_window_id.expect("open_window supplied a Furnace sync ID");
        let furnace_window = client
            .state()
            .inventory()
            .window(furnace_window_id)
            .expect("opened Furnace is present in InventoryRuntime");
        assert_eq!(
            furnace_window.inventory_type_key.as_deref(),
            Some("minecraft:furnace")
        );
        assert_eq!(furnace_window.container.slots.len(), 39);
        assert!(
            client.state().recipes().recipes_received(),
            "server must synchronize cooking recipes before Furnace automation"
        );
        assert!(
            client.state().recipes().fuel_tags_ready(),
            "server must synchronize all Vanilla item fuel tags before Furnace automation"
        );
        let iron_ore_id = vanilla_item_id("iron_ore")
            .expect("pinned item catalog contains iron_ore");
        let coal_id = vanilla_item_id("coal")
            .expect("pinned item catalog contains coal");
        assert!(
            client
                .state()
                .recipes()
                .is_smeltable(CookingKind::Smelting, iron_ore_id),
            "server recipe snapshot must classify iron_ore as a smelting input"
        );
        assert_eq!(
            client.state().recipes().is_fuel(coal_id),
            Some(true),
            "server item tags/fuel map must classify coal as fuel"
        );

        let seed_furnace_iron = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "item replace entity mcai_click hotbar.0 with minecraft:iron_ore 3",
        )
        .await;
        let seed_furnace_coal = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "item replace entity mcai_click hotbar.1 with minecraft:coal 3",
        )
        .await;
        for response in [&seed_furnace_iron, &seed_furnace_coal] {
            assert!(
                !response.to_ascii_lowercase().contains("error"),
                "RCON failed to seed Furnace quick-move sources: {response}"
            );
        }

        let furnace_seed_deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while !client
            .state()
            .inventory()
            .window(furnace_window_id)
            .is_some_and(|window| {
                window.container.slots.get(30).is_some_and(|stack| {
                    stack.item_id == iron_ore_id && stack.count == 3
                }) && window.container.slots.get(31).is_some_and(|stack| {
                    stack.item_id == coal_id && stack.count == 3
                })
            })
        {
            assert!(
                tokio::time::Instant::now() < furnace_seed_deadline,
                "timed out waiting for server-seeded iron ore and coal in Furnace player tail"
            );
            let update = client
                .next_update()
                .await
                .expect("decode Furnace inventory seed update")
                .expect("server connection remains open");
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            if update.packet.state == ProtocolState::Play {
                answer_play_control(&client, name, &data).await;
                assert_ne!(name, "kick_disconnect", "server disconnected during Furnace seed: {data}");
            }
        }

        let iron_to_furnace = client
            .quick_move_inventory_slot(30)
            .await
            .expect("quick-move smeltable iron ore into Furnace input");
        assert_eq!(iron_to_furnace.sync_id, furnace_window_id);
        assert!(iron_to_furnace.changed_slots.iter().any(|entry| {
            entry.slot == 30 && entry.stack.is_empty()
        }));
        assert!(iron_to_furnace.changed_slots.iter().any(|entry| {
            entry.slot == 0 && entry.stack.item_id == iron_ore_id && entry.stack.count == 3
        }));

        let iron_to_furnace_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let furnace_has_iron = rcon_block_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_furnace_iron_target",
                chest_position,
                "container.0",
                "minecraft:iron_ore[count=3]",
            )
            .await;
            let player_iron_empty = !rcon_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_furnace_iron_source",
                "hotbar.0",
                "minecraft:iron_ore",
            )
            .await;
            if furnace_has_iron && player_iron_empty {
                break;
            }
            assert!(
                tokio::time::Instant::now() < iron_to_furnace_deadline,
                "server Furnace input quick-move mismatch: furnace_has_iron={furnace_has_iron}, player_iron_empty={player_iron_empty}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        let coal_to_furnace = client
            .quick_move_inventory_slot(31)
            .await
            .expect("quick-move fuel coal into Furnace fuel slot");
        assert_eq!(coal_to_furnace.sync_id, furnace_window_id);
        assert!(coal_to_furnace.changed_slots.iter().any(|entry| {
            entry.slot == 31 && entry.stack.is_empty()
        }));
        assert!(coal_to_furnace.changed_slots.iter().any(|entry| {
            entry.slot == 1 && entry.stack.item_id == coal_id && entry.stack.count == 3
        }));

        let coal_to_furnace_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let furnace_has_coal = rcon_block_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_furnace_coal_target",
                chest_position,
                "container.1",
                "minecraft:coal",
            )
            .await;
            let player_coal_empty = !rcon_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_furnace_coal_source",
                "hotbar.1",
                "minecraft:coal",
            )
            .await;
            if furnace_has_coal && player_coal_empty {
                break;
            }
            assert!(
                tokio::time::Instant::now() < coal_to_furnace_deadline,
                "server Furnace fuel quick-move mismatch: furnace_has_coal={furnace_has_coal}, player_coal_empty={player_coal_empty}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        // Direct pickup must obey the synchronized Furnace fuel predicate,
        // not merely the generic slot's empty/stack-compatible rules.
        let cobblestone_id = vanilla_item_id("cobblestone")
            .expect("pinned item catalog contains cobblestone");
        let seed_invalid_fuel = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "item replace entity mcai_click hotbar.2 with minecraft:cobblestone 1",
        )
        .await;
        assert!(
            !seed_invalid_fuel.to_ascii_lowercase().contains("error"),
            "RCON failed to seed invalid Furnace fuel item: {seed_invalid_fuel}"
        );

        let invalid_fuel_seed_deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while !client
            .state()
            .inventory()
            .window(furnace_window_id)
            .is_some_and(|window| {
                window.container.slots.get(32).is_some_and(|stack| {
                    stack.item_id == cobblestone_id && stack.count == 1
                })
            })
        {
            assert!(
                tokio::time::Instant::now() < invalid_fuel_seed_deadline,
                "timed out waiting for invalid fuel test item in hotbar.2"
            );
            let update = client
                .next_update()
                .await
                .expect("decode invalid Furnace fuel seed update")
                .expect("server connection remains open");
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            if update.packet.state == ProtocolState::Play {
                answer_play_control(&client, name, &data).await;
                assert_ne!(
                    name,
                    "kick_disconnect",
                    "server disconnected during invalid fuel seed: {data}"
                );
            }
        }

        let take_invalid_fuel = client
            .click_inventory(32, 0, SlotClickAction::Pickup, false, &[])
            .await
            .expect("pick up the invalid fuel test item");
        assert!(take_invalid_fuel.changed_slots.iter().any(|entry| {
            entry.slot == 32 && entry.stack.is_empty()
        }));
        assert_eq!(take_invalid_fuel.cursor.item_id, cobblestone_id);
        assert_eq!(take_invalid_fuel.cursor.count, 1);

        let reject_invalid_fuel = client
            .click_inventory(1, 0, SlotClickAction::Pickup, false, &[])
            .await
            .expect("send the vanilla no-op click for an invalid Furnace fuel item");
        assert!(
            reject_invalid_fuel.changed_slots.is_empty(),
            "Furnace fuel slot prediction must reject cobblestone"
        );
        assert_eq!(reject_invalid_fuel.cursor.item_id, cobblestone_id);
        assert_eq!(reject_invalid_fuel.cursor.count, 1);
        assert_eq!(
            client
                .state()
                .inventory()
                .window(furnace_window_id)
                .unwrap()
                .container
                .slots[1]
                .item_id,
            coal_id,
            "invalid direct pickup must not replace synchronized coal fuel"
        );

        let return_invalid_fuel = client
            .click_inventory(32, 0, SlotClickAction::Pickup, false, &[])
            .await
            .expect("return the rejected item to its original hotbar slot");
        assert!(return_invalid_fuel.cursor.is_empty());
        assert_eq!(
            return_invalid_fuel
                .changed_slots
                .iter()
                .find(|entry| entry.slot == 32)
                .unwrap()
                .stack
                .item_id,
            cobblestone_id
        );

        let invalid_fuel_server_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let furnace_has_cobblestone = rcon_block_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_invalid_fuel_furnace",
                chest_position,
                "container.1",
                "minecraft:cobblestone",
            )
            .await;
            let player_kept_cobblestone = rcon_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_invalid_fuel_player",
                "hotbar.2",
                "minecraft:cobblestone[count=1]",
            )
            .await;
            if !furnace_has_cobblestone && player_kept_cobblestone {
                break;
            }
            assert!(
                tokio::time::Instant::now() < invalid_fuel_server_deadline,
                "server accepted invalid Furnace fuel: furnace_has_cobblestone={furnace_has_cobblestone}, player_kept_cobblestone={player_kept_cobblestone}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        // Shulker boxes use a dedicated 27 + 36 screen handler. Their storage
        // slots reject all ShulkerBoxBlock items; this is checked both in the
        // client prediction and against the authoritative live server.
        let set_shulker = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            &format!(
                "setblock {} {} {} minecraft:shulker_box[facing=north]",
                chest_position[0], chest_position[1], chest_position[2]
            ),
        )
        .await;
        assert!(
            !set_shulker.to_ascii_lowercase().contains("error"),
            "RCON failed to replace Furnace with Shulker Box: {set_shulker}"
        );

        client
            .send_packet(
                "block_place",
                &serde_json::json!({
                    "hand": 0,
                    "location": {
                        "x": chest_position[0],
                        "z": chest_position[2],
                        "y": chest_position[1]
                    },
                    "direction": 4,
                    "cursorX": 0.0,
                    "cursorY": 0.5,
                    "cursorZ": 0.5,
                    "insideBlock": false,
                    "sequence": 4
                }),
            )
            .await
            .expect("interact with the live Shulker Box block");

        let expected_shulker_type = 20_i64;
        let mut shulker_window_id = None;
        let mut shulker_content_synced = false;
        let shulker_open_deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        while shulker_window_id.is_none() || !shulker_content_synced {
            assert!(
                tokio::time::Instant::now() < shulker_open_deadline,
                "timed out waiting for server-opened Shulker Box: window={shulker_window_id:?}, synced={shulker_content_synced}"
            );
            let update = client
                .next_update()
                .await
                .expect("decode Shulker Box-open update")
                .expect("server connection remains open");
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            if update.packet.state == ProtocolState::Play {
                answer_play_control(&client, name, &data).await;
                assert_ne!(name, "kick_disconnect", "server disconnected while opening Shulker Box: {data}");
                if name == "open_window" {
                    assert_eq!(
                        data["inventoryType"].as_i64(),
                        Some(expected_shulker_type),
                        "open_window must reference minecraft:shulker_box"
                    );
                    shulker_window_id = data["windowId"].as_i64().map(|id| id as u8);
                } else if name == "window_items"
                    && shulker_window_id == data["windowId"].as_i64().map(|id| id as u8)
                {
                    shulker_content_synced = true;
                }
            }
        }
        let shulker_window_id =
            shulker_window_id.expect("open_window supplied a Shulker Box sync ID");
        assert_eq!(
            client
                .state()
                .inventory()
                .window(shulker_window_id)
                .expect("Shulker Box window is registered")
                .container
                .slots
                .len(),
            63
        );

        let nested_box_id = vanilla_item_id("red_shulker_box").unwrap();
        let seed_nested_box = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "item replace entity mcai_click hotbar.0 with minecraft:red_shulker_box 1",
        )
        .await;
        assert!(
            !seed_nested_box.to_ascii_lowercase().contains("error"),
            "RCON failed to seed nested Shulker Box source: {seed_nested_box}"
        );

        let nested_seed_deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while !client
            .state()
            .inventory()
            .window(shulker_window_id)
            .is_some_and(|window| {
                window.container.slots.get(54).is_some_and(|stack| {
                    stack.item_id == nested_box_id && stack.count == 1
                })
            })
        {
            assert!(
                tokio::time::Instant::now() < nested_seed_deadline,
                "timed out waiting for nested Shulker Box in the player's hotbar tail"
            );
            let update = client
                .next_update()
                .await
                .expect("decode nested Shulker Box seed update")
                .expect("server connection remains open");
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            if update.packet.state == ProtocolState::Play {
                answer_play_control(&client, name, &data).await;
                assert_ne!(name, "kick_disconnect", "server disconnected during Shulker Box seed: {data}");
            }
        }

        let nested_move = client
            .quick_move_inventory_slot(54)
            .await
            .expect("attempt to shift-click a Shulker Box into Shulker Box storage");
        assert_eq!(nested_move.sync_id, shulker_window_id);
        assert!(
            nested_move.changed_slots.is_empty(),
            "client prediction must refuse a nested Shulker Box before reporting slot changes"
        );
        let nested_move_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let source_retained = rcon_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_nested_shulker_source",
                "hotbar.0",
                "minecraft:red_shulker_box[count=1]",
            )
            .await;
            let target_empty = !rcon_block_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_nested_shulker_target",
                chest_position,
                "container.0",
                "minecraft:red_shulker_box",
            )
            .await;
            if source_retained && target_empty {
                break;
            }
            assert!(
                tokio::time::Instant::now() < nested_move_deadline,
                "Vanilla Shulker Box accepted a nested box: source_retained={source_retained}, target_empty={target_empty}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        // Open a real crafting table and verify its 46-slot layout, player-to-grid
        // quick-move, and one normal result pickup against server-authoritative updates.
        // Replace the Shulker Box with an Enchanting Table and verify
        // EnchantmentScreenHandler's two input routes against the live server.
        let set_enchanting_table = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            &format!(
                "setblock {} {} {} minecraft:enchanting_table",
                chest_position[0], chest_position[1], chest_position[2]
            ),
        )
        .await;
        assert!(
            !set_enchanting_table.to_ascii_lowercase().contains("error"),
            "RCON failed to place Enchanting Table: {set_enchanting_table}"
        );

        // Seed before opening so the initial authoritative window_items
        // snapshot contains both player-tail stacks; RCON mutations while a
        // non-player ScreenHandler is active are not assumed to emit updates.
        let seed_enchantment_inputs = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "item replace entity mcai_click hotbar.0 with minecraft:lapis_lazuli 5",
        )
        .await;
        let seed_enchantment_item = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "item replace entity mcai_click hotbar.1 with minecraft:stone 3",
        )
        .await;
        for response in [&seed_enchantment_inputs, &seed_enchantment_item] {
            assert!(
                !response.to_ascii_lowercase().contains("error"),
                "RCON failed to seed Enchanting Table quick-move inputs: {response}"
            );
        }


        client
            .send_packet(
                "block_place",
                &serde_json::json!({
                    "hand": 0,
                    "location": {
                        "x": chest_position[0],
                        "z": chest_position[2],
                        "y": chest_position[1]
                    },
                    "direction": 4,
                    "cursorX": 0.0,
                    "cursorY": 0.5,
                    "cursorZ": 0.5,
                    "insideBlock": false,
                    "sequence": 5
                }),
            )
            .await
            .expect("interact with the live Enchanting Table block");

        let mut enchantment_window_id = None;
        let mut enchantment_content_synced = false;
        let enchantment_open_deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        while enchantment_window_id.is_none() || !enchantment_content_synced {
            assert!(
                tokio::time::Instant::now() < enchantment_open_deadline,
                "timed out waiting for server-opened Enchanting Table: window={enchantment_window_id:?}, synced={enchantment_content_synced}"
            );
            let update = client
                .next_update()
                .await
                .expect("decode Enchanting Table-open update")
                .expect("server connection remains open");
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            if update.packet.state == ProtocolState::Play {
                answer_play_control(&client, name, &data).await;
                assert_ne!(
                    name, "kick_disconnect",
                    "server disconnected while opening Enchanting Table: {data}"
                );
                if name == "open_window" {
                    assert_eq!(
                        data["inventoryType"].as_i64(),
                        Some(13),
                        "Vanilla 1.21.1 EnchantmentScreenHandler uses raw menu ID 13"
                    );
                    enchantment_window_id = data["windowId"].as_i64().map(|id| id as u8);
                } else if name == "window_items"
                    && enchantment_window_id == data["windowId"].as_i64().map(|id| id as u8)
                {
                    enchantment_content_synced = true;
                }
            }
        }

        let enchantment_stone_id = vanilla_item_id("stone").unwrap();
        let enchantment_window_id =
            enchantment_window_id.expect("open_window supplied an Enchanting Table sync ID");
        let enchantment_window = client
            .state()
            .inventory()
            .window(enchantment_window_id)
            .expect("opened Enchanting Table is present in InventoryRuntime");
        assert_eq!(
            enchantment_window.inventory_type_key.as_deref(),
            Some("minecraft:enchantment")
        );
        assert_eq!(enchantment_window.container.slots.len(), 38);
        assert_eq!(enchantment_window.container.rules[0].max_count, 1);

        wait_for_crafting_window_slots(
            &mut client,
            enchantment_window_id,
            None,
            &[
                (29, vanilla_item_id("lapis_lazuli").unwrap(), 5),
                (30, enchantment_stone_id, 3),
            ],
            &[],
            "authoritative Enchanting Table player-tail inputs",
        )
        .await;

        // Lapis goes to the restricted second slot; ordinary items contribute
        // exactly one item to the empty first slot.
        // Drain late player-tail synchronization packets after the initial
        // window_items snapshot. A late set_slot may advance the ScreenHandler
        // revision; clicking against the earlier revision is correctly ignored
        // by vanilla even when the visible slot contents already look current.
        loop {
            match tokio::time::timeout(Duration::from_millis(150), client.next_update()).await {
                Err(_) => break,
                Ok(Ok(Some(update))) => {
                    let name = update.packet.name.as_deref().unwrap_or("<unknown>");
                    let data = update.packet.data.as_ref().cloned().unwrap_or_default();
                    if update.packet.state == ProtocolState::Play {
                        answer_play_control(&client, name, &data).await;
                        assert_ne!(
                            name, "kick_disconnect",
                            "server disconnected while settling Enchanting Table inventory: {data}"
                        );
                    }
                }
                Ok(Ok(None)) => break,
                Ok(Err(error)) => panic!("failed to drain Enchanting Table synchronization: {error}"),
            }
        }

        let lapis_to_enchantment = client
            .quick_move_inventory_slot(29)
            .await
            .expect("quick-move Lapis into Enchanting Table slot 1");
        assert_eq!(lapis_to_enchantment.sync_id, enchantment_window_id);
        assert!(lapis_to_enchantment.changed_slots.iter().any(|entry| {
            entry.slot == 1
                && entry.stack.item_id == vanilla_item_id("lapis_lazuli").unwrap()
                && entry.stack.count == 5
        }));
        assert!(lapis_to_enchantment.changed_slots.iter().any(|entry| {
            entry.slot == 29 && entry.stack.is_empty()
        }));
        let lapis_source_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let server_lapis_source_empty = !rcon_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_enchantment_lapis_source",
                "hotbar.0",
                "minecraft:lapis_lazuli",
            )
            .await;
            if server_lapis_source_empty {
                break;
            }
            assert!(
                tokio::time::Instant::now() < lapis_source_deadline,
                "Vanilla server did not consume Lapis from hotbar.0 after EnchantmentScreenHandler QUICK_MOVE"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        // Reconcile any authoritative slot/revision updates before the next
        // click. Some handlers emit a slot update after a successful QUICK_MOVE
        // even when the predicted item contents already match.
        loop {
            match tokio::time::timeout(Duration::from_millis(150), client.next_update()).await {
                Err(_) => break,
                Ok(Ok(Some(update))) => {
                    let name = update.packet.name.as_deref().unwrap_or("<unknown>");
                    let data = update.packet.data.as_ref().cloned().unwrap_or_default();
                    if update.packet.state == ProtocolState::Play {
                        answer_play_control(&client, name, &data).await;
                        assert_ne!(
                            name, "kick_disconnect",
                            "server disconnected while reconciling Enchanting Table after Lapis QUICK_MOVE: {data}"
                        );
                    }
                }
                Ok(Ok(None)) => break,
                Ok(Err(error)) => panic!("failed to drain Enchanting Table Lapis updates: {error}"),
            }
        }

        // Vanilla may accept an exactly predicted click without sending a
        // redundant slot packet. Verify the server-side source slot with RCON
        // and retain the already-predicted destination in the local snapshot.
        let lapis_window = client
            .state()
            .inventory()
            .window(enchantment_window_id)
            .expect("Enchanting Table remains open after Lapis QUICK_MOVE");
        assert_eq!(lapis_window.container.slots[1].item_id, vanilla_item_id("lapis_lazuli").unwrap());
        assert_eq!(lapis_window.container.slots[1].count, 5);
        assert!(lapis_window.container.slots[29].is_empty());

        let item_to_enchantment = client
            .quick_move_inventory_slot(30)
            .await
            .expect("quick-move one Stone into Enchanting Table slot 0");
        assert_eq!(item_to_enchantment.sync_id, enchantment_window_id);
        assert!(item_to_enchantment.changed_slots.iter().any(|entry| {
            entry.slot == 0 && entry.stack.item_id == enchantment_stone_id && entry.stack.count == 1
        }));
        assert!(item_to_enchantment.changed_slots.iter().any(|entry| {
            entry.slot == 30 && entry.stack.item_id == enchantment_stone_id && entry.stack.count == 2
        }));
        let stone_remainder_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let server_stone_remainder = rcon_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_enchantment_stone_remainder",
                "hotbar.1",
                "minecraft:stone[count=2]",
            )
            .await;
            if server_stone_remainder {
                break;
            }
            assert!(
                tokio::time::Instant::now() < stone_remainder_deadline,
                "Vanilla did not leave exactly two Stone in hotbar.1 after moving one into the Enchanting Table item slot"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let item_window = client
            .state()
            .inventory()
            .window(enchantment_window_id)
            .expect("Enchanting Table remains open after Stone QUICK_MOVE");
        assert_eq!(item_window.container.slots[0].item_id, enchantment_stone_id);
        assert_eq!(item_window.container.slots[0].count, 1);
        assert_eq!(item_window.container.slots[1].item_id, vanilla_item_id("lapis_lazuli").unwrap());
        assert_eq!(item_window.container.slots[30].count, 2);

        let blocked_item_to_enchantment = client
            .quick_move_inventory_slot(30)
            .await
            .expect("attempt to quick-move another item while Enchanting Table slot 0 is occupied");
        assert!(
            blocked_item_to_enchantment.changed_slots.is_empty(),
            "Vanilla must not overwrite an occupied Enchanting Table item slot"
        );
        assert!(
            rcon_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_enchantment_blocked_source",
                "hotbar.1",
                "minecraft:stone[count=2]",
            )
            .await,
            "server must retain the two Stone items after the occupied enchantment input rejects QUICK_MOVE"
        );

        // Replace the Enchanting Table with a real Anvil and verify the
        // ForgingScreenHandler player-to-input QUICK_MOVE order on Vanilla.
        let set_anvil = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            &format!(
                "setblock {} {} {} minecraft:anvil",
                chest_position[0], chest_position[1], chest_position[2]
            ),
        )
        .await;
        assert!(
            !set_anvil.to_ascii_lowercase().contains("error"),
            "RCON failed to place Anvil: {set_anvil}"
        );

        let seed_anvil_stone = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "item replace entity mcai_click hotbar.0 with minecraft:emerald 5",
        )
        .await;
        let seed_anvil_dirt = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "item replace entity mcai_click hotbar.1 with minecraft:dirt 7",
        )
        .await;
        let seed_anvil_cobblestone = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "item replace entity mcai_click hotbar.2 with minecraft:cobblestone 11",
        )
        .await;
        for response in [&seed_anvil_stone, &seed_anvil_dirt, &seed_anvil_cobblestone] {
            assert!(
                !response.to_ascii_lowercase().contains("error"),
                "RCON failed to seed Anvil quick-move inputs: {response}"
            );
        }

        client
            .send_packet(
                "block_place",
                &serde_json::json!({
                    "hand": 0,
                    "location": {
                        "x": chest_position[0],
                        "z": chest_position[2],
                        "y": chest_position[1]
                    },
                    "direction": 4,
                    "cursorX": 0.0,
                    "cursorY": 0.5,
                    "cursorZ": 0.5,
                    "insideBlock": false,
                    "sequence": 6
                }),
            )
            .await
            .expect("interact with the live Anvil block");

        let mut anvil_window_id = None;
        let mut anvil_content_synced = false;
        let anvil_open_deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        while anvil_window_id.is_none() || !anvil_content_synced {
            assert!(
                tokio::time::Instant::now() < anvil_open_deadline,
                "timed out waiting for server-opened Anvil: window={anvil_window_id:?}, synced={anvil_content_synced}"
            );
            let update = client
                .next_update()
                .await
                .expect("decode Anvil-open update")
                .expect("server connection remains open");
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            if update.packet.state == ProtocolState::Play {
                answer_play_control(&client, name, &data).await;
                assert_ne!(name, "kick_disconnect", "server disconnected while opening Anvil: {data}");
                if name == "open_window" {
                    assert_eq!(
                        data["inventoryType"].as_i64(),
                        Some(8),
                        "Vanilla 1.21.1 AnvilScreenHandler uses raw menu ID 8"
                    );
                    anvil_window_id = data["windowId"].as_i64().map(|id| id as u8);
                } else if name == "window_items"
                    && anvil_window_id == data["windowId"].as_i64().map(|id| id as u8)
                {
                    anvil_content_synced = true;
                }
            }
        }

        let anvil_window_id = anvil_window_id.expect("open_window supplied an Anvil sync ID");
        let anvil_window = client
            .state()
            .inventory()
            .window(anvil_window_id)
            .expect("opened Anvil is present in InventoryRuntime");
        assert_eq!(anvil_window.inventory_type_key.as_deref(), Some("minecraft:anvil"));
        assert_eq!(anvil_window.container.slots.len(), 39);
        assert!(!anvil_window.container.rules[2].can_take);
        assert!(!anvil_window.container.rules[2].can_insert);

        let anvil_hotbar_snapshot = {
            let window = client
                .state()
                .inventory()
                .window(anvil_window_id)
                .expect("Anvil window remains available before slot verification");
            [30_usize, 31, 32].map(|slot| {
                let stack = &window.container.slots[slot];
                (slot, stack.item_id, stack.count)
            })
        };
        let anvil_rcon_hotbar = [
            rcon_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_anvil_seed_stone",
                "hotbar.0",
                "minecraft:emerald[count=5]",
            )
            .await,
            rcon_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_anvil_seed_dirt",
                "hotbar.1",
                "minecraft:dirt[count=7]",
            )
            .await,
            rcon_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_anvil_seed_cobblestone",
                "hotbar.2",
                "minecraft:cobblestone[count=11]",
            )
            .await,
        ];
        println!(
            "Anvil seed verification: RCON={anvil_rcon_hotbar:?}, client_slots={anvil_hotbar_snapshot:?}"
        );
        assert_eq!(
            anvil_rcon_hotbar,
            [true, true, true],
            "Anvil test seed did not reach all three server hotbar slots"
        );

        wait_for_crafting_window_slots(
            &mut client,
            anvil_window_id,
            None,
            &[
                (30, vanilla_item_id("emerald").unwrap(), 5),
                (31, vanilla_item_id("dirt").unwrap(), 7),
                (32, vanilla_item_id("cobblestone").unwrap(), 11),
            ],
            &[],
            "authoritative Anvil player-tail inputs",
        )
        .await;

        // Settle trailing player-tail updates before using the active revision.
        loop {
            match tokio::time::timeout(Duration::from_millis(150), client.next_update()).await {
                Err(_) => break,
                Ok(Ok(Some(update))) => {
                    let name = update.packet.name.as_deref().unwrap_or("<unknown>");
                    let data = update.packet.data.as_ref().cloned().unwrap_or_default();
                    if update.packet.state == ProtocolState::Play {
                        answer_play_control(&client, name, &data).await;
                        assert_ne!(name, "kick_disconnect", "server disconnected while settling Anvil inventory: {data}");
                    }
                }
                Ok(Ok(None)) => break,
                Ok(Err(error)) => panic!("failed to drain Anvil synchronization: {error}"),
            }
        }

        let stone_to_anvil = client
            .quick_move_inventory_slot(30)
            .await
            .expect("quick-move Stone into the first Anvil input slot");
        assert_eq!(stone_to_anvil.sync_id, anvil_window_id);
        assert!(stone_to_anvil.changed_slots.iter().any(|entry| {
            entry.slot == 0
                && entry.stack.item_id == vanilla_item_id("emerald").unwrap()
                && entry.stack.count == 5
        }));
        assert!(stone_to_anvil
            .changed_slots
            .iter()
            .any(|entry| entry.slot == 30 && entry.stack.is_empty()));
        let emerald_source_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let source_empty = !rcon_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_anvil_stone_source",
                "hotbar.0",
                "minecraft:emerald",
            )
            .await;
            if source_empty {
                break;
            }
            assert!(
                tokio::time::Instant::now() < emerald_source_deadline,
                "Vanilla must consume the Emerald source after Anvil input QUICK_MOVE"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        settle_live_screen_updates(&mut client, "Anvil after Emerald QUICK_MOVE").await;
        wait_for_crafting_window_slots(
            &mut client,
            anvil_window_id,
            None,
            &[(0, vanilla_item_id("emerald").unwrap(), 5)],
            &[30],
            "authoritative Anvil first input",
        )
        .await;

        let dirt_to_anvil = client
            .quick_move_inventory_slot(31)
            .await
            .expect("quick-move Dirt into the second Anvil input slot");
        assert_eq!(dirt_to_anvil.sync_id, anvil_window_id);
        assert!(dirt_to_anvil.changed_slots.iter().any(|entry| {
            entry.slot == 1
                && entry.stack.item_id == vanilla_item_id("dirt").unwrap()
                && entry.stack.count == 7
        }));
        assert!(dirt_to_anvil
            .changed_slots
            .iter()
            .any(|entry| entry.slot == 31 && entry.stack.is_empty()));
        let dirt_source_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let source_empty = !rcon_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_anvil_dirt_source",
                "hotbar.1",
                "minecraft:dirt",
            )
            .await;
            if source_empty {
                break;
            }
            if tokio::time::Instant::now() >= dirt_source_deadline {
                let source_detail = rcon_command(
                    &rcon_host,
                    rcon_port,
                    &rcon_password,
                    "data get entity mcai_click Inventory[{Slot:1b}]",
                )
                .await;
                let anvil_items_detail = rcon_command(
                    &rcon_host,
                    rcon_port,
                    &rcon_password,
                    &format!(
                        "data get block {} {} {} Items",
                        chest_position[0], chest_position[1], chest_position[2]
                    ),
                )
                .await;
                panic!(
                    "Vanilla did not consume the second player source into Anvil input 1; source={source_detail}, anvil_items={anvil_items_detail}"
                );
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        settle_live_screen_updates(&mut client, "Anvil after Dirt QUICK_MOVE").await;
        wait_for_crafting_window_slots(
            &mut client,
            anvil_window_id,
            None,
            &[(1, vanilla_item_id("dirt").unwrap(), 7)],
            &[31],
            "authoritative Anvil second input",
        )
        .await;

        let blocked_anvil_move = client
            .quick_move_inventory_slot(32)
            .await
            .expect("attempt to quick-move a third stack into a full Anvil input pair");
        assert!(
            blocked_anvil_move.changed_slots.is_empty(),
            "Anvil QUICK_MOVE must not overwrite either occupied input slot"
        );
        let blocked_source_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let source_retained = rcon_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_anvil_blocked_source",
                "hotbar.2",
                "minecraft:cobblestone[count=11]",
            )
            .await;
            if source_retained {
                break;
            }
            assert!(
                tokio::time::Instant::now() < blocked_source_deadline,
                "server must retain the third stack when both Anvil input slots are occupied"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        // Replace the Anvil with a Brewing Stand and exercise its five
        // specialized slots against the real Vanilla 1.21.1 server.
        let set_brewing_stand = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            &format!(
                "setblock {} {} {} minecraft:brewing_stand",
                chest_position[0], chest_position[1], chest_position[2]
            ),
        )
        .await;
        assert!(
            !set_brewing_stand.to_ascii_lowercase().contains("error"),
            "RCON failed to place Brewing Stand: {set_brewing_stand}"
        );

        let seed_brewing_fuel = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "item replace entity mcai_click hotbar.0 with minecraft:blaze_powder 60",
        )
        .await;
        let seed_brewing_fuel_fallback = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "item replace entity mcai_click hotbar.1 with minecraft:blaze_powder 10",
        )
        .await;
        let seed_brewing_bottles = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "item replace entity mcai_click hotbar.2 with minecraft:glass_bottle 3",
        )
        .await;
        // The return-route probe intentionally checks the first reverse-order
        // destination. Clear it explicitly so earlier test stages or a server
        // spawn inventory cannot make the expected destination nondeterministic.
        let clear_brewing_return_target = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "item replace entity mcai_click hotbar.8 with minecraft:air",
        )
        .await;
        for response in [
            &seed_brewing_fuel,
            &seed_brewing_fuel_fallback,
            &seed_brewing_bottles,
            &clear_brewing_return_target,
        ] {
            assert!(
                !response.to_ascii_lowercase().contains("error"),
                "RCON failed to seed Brewing Stand inputs: {response}"
            );
        }

        client
            .send_packet(
                "block_place",
                &serde_json::json!({
                    "hand": 0,
                    "location": {
                        "x": chest_position[0],
                        "z": chest_position[2],
                        "y": chest_position[1]
                    },
                    "direction": 4,
                    "cursorX": 0.0,
                    "cursorY": 0.5,
                    "cursorZ": 0.5,
                    "insideBlock": false,
                    "sequence": 7
                }),
            )
            .await
            .expect("interact with the live Brewing Stand");

        let mut brewing_window_id = None;
        let mut brewing_content_synced = false;
        let brewing_open_deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        while brewing_window_id.is_none() || !brewing_content_synced {
            assert!(
                tokio::time::Instant::now() < brewing_open_deadline,
                "timed out waiting for server-opened Brewing Stand: window={brewing_window_id:?}, synced={brewing_content_synced}"
            );
            let update = client
                .next_update()
                .await
                .expect("decode Brewing Stand-open update")
                .expect("server connection remains open");
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            if update.packet.state == ProtocolState::Play {
                answer_play_control(&client, name, &data).await;
                assert_ne!(name, "kick_disconnect", "server disconnected while opening Brewing Stand: {data}");
                if name == "open_window" {
                    assert_eq!(
                        data["inventoryType"].as_i64(),
                        Some(11),
                        "Vanilla 1.21.1 BrewingStandScreenHandler uses raw menu ID 11"
                    );
                    brewing_window_id = data["windowId"].as_i64().map(|id| id as u8);
                } else if name == "window_items"
                    && brewing_window_id == data["windowId"].as_i64().map(|id| id as u8)
                {
                    brewing_content_synced = true;
                }
            }
        }

        let brewing_window_id =
            brewing_window_id.expect("open_window supplied a Brewing Stand sync ID");
        let brewing_window = client
            .state()
            .inventory()
            .window(brewing_window_id)
            .expect("opened Brewing Stand is present in InventoryRuntime");
        assert_eq!(
            brewing_window.inventory_type_key.as_deref(),
            Some("minecraft:brewing_stand")
        );
        assert_eq!(brewing_window.container.slots.len(), 41);
        assert_eq!(
            brewing_window.container.rules[0].max_count, 1,
            "each potion/bottle slot holds one item"
        );
        assert!(brewing_window.container.rules[3].can_insert_stack(
            &mcagent_core::player::inventory::ItemStack::new(
                vanilla_item_id("blaze_powder").unwrap(),
                1,
                64
            )
        ));
        assert!(brewing_window.container.rules[4].can_insert_stack(
            &mcagent_core::player::inventory::ItemStack::new(
                vanilla_item_id("blaze_powder").unwrap(),
                1,
                64
            )
        ));

        wait_for_crafting_window_slots(
            &mut client,
            brewing_window_id,
            None,
            &[
                (32, vanilla_item_id("blaze_powder").unwrap(), 60),
                (33, vanilla_item_id("blaze_powder").unwrap(), 10),
                (34, vanilla_item_id("glass_bottle").unwrap(), 3),
            ],
            &[40],
            "authoritative Brewing Stand player-tail inputs and empty hotbar.8 return target",
        )
        .await;

        let first_blaze_to_fuel = client
            .quick_move_inventory_slot(32)
            .await
            .expect("quick-move first Blaze Powder stack into Brewing Stand fuel");
        assert_eq!(first_blaze_to_fuel.sync_id, brewing_window_id);
        // Local prediction models the menu transfer only. The block entity
        // consumes one Blaze Powder on its next tick to initialize 20 fuel.
        assert!(first_blaze_to_fuel.changed_slots.iter().any(|entry| {
            entry.slot == 4
                && entry.stack.item_id == vanilla_item_id("blaze_powder").unwrap()
                && entry.stack.count == 60
        }));
        assert!(first_blaze_to_fuel
            .changed_slots
            .iter()
            .any(|entry| entry.slot == 32 && entry.stack.is_empty()));
        settle_live_screen_updates(&mut client, "Brewing Stand after initial fuel move").await;
        let first_fuel_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let fuel_confirmed = rcon_block_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_brewing_first_fuel",
                chest_position,
                "container.4",
                "minecraft:blaze_powder[count=59]",
            )
            .await;
            let fuel_value = rcon_command(
                &rcon_host,
                rcon_port,
                &rcon_password,
                &format!(
                    "data get block {} {} {} Fuel",
                    chest_position[0], chest_position[1], chest_position[2]
                ),
            )
            .await;
            let fuel_charged = fuel_value
                .split_whitespace()
                .last()
                .is_some_and(|value| value == "20b" || value == "20");
            let player_source_empty = !rcon_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_brewing_first_fuel_source",
                "hotbar.0",
                "minecraft:blaze_powder",
            )
            .await;
            if fuel_confirmed && fuel_charged && player_source_empty {
                break;
            }
            if tokio::time::Instant::now() >= first_fuel_deadline {
                let block_state = rcon_command(
                    &rcon_host,
                    rcon_port,
                    &rcon_password,
                    &format!(
                        "data get block {} {} {} Items",
                        chest_position[0], chest_position[1], chest_position[2]
                    ),
                )
                .await;
                let player_state = rcon_command(
                    &rcon_host,
                    rcon_port,
                    &rcon_password,
                    "data get entity mcai_click Inventory[{Slot:0b}]",
                )
                .await;
                panic!(
                    "Vanilla did not confirm initial fuel QUICK_MOVE and block-entity fuel activation; fuel_ok={fuel_confirmed}, fuel_charged={fuel_charged}, fuel_value={fuel_value}, source_empty={player_source_empty}, block_items={block_state}, player_hotbar0={player_state}"
                );
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        wait_for_crafting_window_slots(
            &mut client,
            brewing_window_id,
            None,
            &[(4, vanilla_item_id("blaze_powder").unwrap(), 59)],
            &[32],
            "Brewing Stand fuel charge consumption",
        )
        .await;

        // The block entity consumed one of the original 60 Blaze Powder,
        // leaving 59. The next stack can therefore merge five items to fill
        // the fuel slot; its remaining five must not fall through into slot 3.
        let partial_fuel_move = client
            .quick_move_inventory_slot(33)
            .await
            .expect("quick-move Blaze Powder into remaining fuel capacity");
        assert_eq!(partial_fuel_move.sync_id, brewing_window_id);
        assert!(partial_fuel_move.changed_slots.iter().any(|entry| {
            entry.slot == 4
                && entry.stack.item_id == vanilla_item_id("blaze_powder").unwrap()
                && entry.stack.count == 64
        }));
        assert!(partial_fuel_move.changed_slots.iter().any(|entry| {
            entry.slot == 33
                && entry.stack.item_id == vanilla_item_id("blaze_powder").unwrap()
                && entry.stack.count == 5
        }));
        settle_live_screen_updates(&mut client, "Brewing Stand after partial fuel move").await;
        let partial_fuel_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let fuel_full = rcon_block_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_brewing_partial_fuel",
                chest_position,
                "container.4",
                "minecraft:blaze_powder[count=64]",
            )
            .await;
            let source_has_five = rcon_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_brewing_partial_source",
                "hotbar.1",
                "minecraft:blaze_powder[count=5]",
            )
            .await;
            let ingredient_still_empty = !rcon_block_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_brewing_partial_ingredient",
                chest_position,
                "container.3",
                "minecraft:blaze_powder",
            )
            .await;
            if fuel_full && source_has_five && ingredient_still_empty {
                break;
            }
            assert!(
                tokio::time::Instant::now() < partial_fuel_deadline,
                "Vanilla must fill the remaining five fuel units and retain five source items"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        // Once FuelSlot is completely full, the next QUICK_MOVE may fall back
        // to IngredientSlot and consume the remaining five Blaze Powder.
        let fallback_to_ingredient = client
            .quick_move_inventory_slot(33)
            .await
            .expect("quick-move remaining Blaze Powder into ingredient after fuel is full");
        assert_eq!(fallback_to_ingredient.sync_id, brewing_window_id);
        assert!(fallback_to_ingredient.changed_slots.iter().any(|entry| {
            entry.slot == 3
                && entry.stack.item_id == vanilla_item_id("blaze_powder").unwrap()
                && entry.stack.count == 5
        }));
        assert!(fallback_to_ingredient
            .changed_slots
            .iter()
            .any(|entry| entry.slot == 33 && entry.stack.is_empty()));
        settle_live_screen_updates(&mut client, "Brewing Stand after ingredient fallback").await;
        let ingredient_fallback_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let ingredient_confirmed = rcon_block_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_brewing_blaze_fallback",
                chest_position,
                "container.3",
                "minecraft:blaze_powder[count=5]",
            )
            .await;
            let player_source_empty = !rcon_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_brewing_blaze_fallback_source",
                "hotbar.1",
                "minecraft:blaze_powder",
            )
            .await;
            if ingredient_confirmed && player_source_empty {
                break;
            }
            assert!(
                tokio::time::Instant::now() < ingredient_fallback_deadline,
                "Vanilla did not route the remaining five Blaze Powder to ingredient slot 3 after fuel slot filled"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        // Drain any final authoritative slot/revision updates from the three
        // Blaze Powder operations before issuing the first bottle click.
        settle_live_screen_updates(&mut client, "Brewing Stand after Blaze Powder moves").await;

        // ScreenHandler.insertItem walks every eligible empty slot. Because
        // each PotionSlot has a maximum of one, one QUICK_MOVE of three
        // Glass Bottles fills all three slots and empties the source stack.
        let bottle_move = client
            .quick_move_inventory_slot(34)
            .await
            .expect("quick-move Glass Bottles into Brewing Stand PotionSlots");
        assert_eq!(bottle_move.sync_id, brewing_window_id);
        for target_slot in 0_i16..3 {
            assert!(bottle_move.changed_slots.iter().any(|entry| {
                entry.slot == target_slot
                    && entry.stack.item_id == vanilla_item_id("glass_bottle").unwrap()
                    && entry.stack.count == 1
            }), "one QUICK_MOVE must fill PotionSlot {target_slot}");
        }
        assert!(bottle_move.changed_slots.iter().any(|entry| {
            entry.slot == 34 && entry.stack.is_empty()
        }));
        settle_live_screen_updates(&mut client, "Brewing Stand after bottle QUICK_MOVE").await;
        let bottle_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let mut all_bottles_confirmed = true;
            for target_slot in 0_i16..3 {
                all_bottles_confirmed &= rcon_block_item_slot_matches(
                    &rcon_host,
                    rcon_port,
                    &rcon_password,
                    &format!("mcai_brewing_bottle_slot_{target_slot}"),
                    chest_position,
                    &format!("container.{target_slot}"),
                    "minecraft:glass_bottle[count=1]",
                ).await;
            }
            let source_empty = !rcon_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_brewing_bottle_source_empty",
                "hotbar.2",
                "minecraft:glass_bottle",
            ).await;
            if all_bottles_confirmed && source_empty {
                break;
            }
            if tokio::time::Instant::now() >= bottle_deadline {
                let player_slot_detail = rcon_command(
                    &rcon_host,
                    rcon_port,
                    &rcon_password,
                    "data get entity mcai_click Inventory[{Slot:2b}]",
                ).await;
                let block_items_detail = rcon_command(
                    &rcon_host,
                    rcon_port,
                    &rcon_password,
                    &format!(
                        "data get block {} {} {} Items",
                        chest_position[0], chest_position[1], chest_position[2]
                    ),
                ).await;
                panic!(
                    "Vanilla did not confirm three-slot Bottle QUICK_MOVE; all_bottles={all_bottles_confirmed}, source_empty={source_empty}, player_slot={player_slot_detail}, block_items={block_items_detail}"
                );
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        settle_live_screen_updates(&mut client, "Brewing Stand after authoritative bottle move").await;

        let bottle_back_to_player = client
            .quick_move_inventory_slot(0)
            .await
            .expect("quick-move Brewing Stand bottle input back to player inventory");
        assert_eq!(bottle_back_to_player.sync_id, brewing_window_id);
        assert!(bottle_back_to_player
            .changed_slots
            .iter()
            .any(|entry| entry.slot == 0 && entry.stack.is_empty()));
        assert!(
            bottle_back_to_player.changed_slots.iter().any(|entry| {
                entry.slot == 40
                    && entry.stack.item_id == vanilla_item_id("glass_bottle").unwrap()
                    && entry.stack.count == 1
            }),
            "reverse-order QUICK_MOVE should use the empty hotbar.8 slot first; changed_slots={:?}, player_tail={:?}",
            bottle_back_to_player.changed_slots,
            &client.state().inventory().window(brewing_window_id).unwrap().container.slots[32..41]
        );
        assert!(
            !rcon_block_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_brewing_bottle_return_source",
                chest_position,
                "container.0",
                "minecraft:glass_bottle",
            )
            .await,
            "Vanilla must clear PotionSlot 0 after QUICK_MOVE to player inventory"
        );
        assert!(
            rcon_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_brewing_bottle_return_target",
                "hotbar.8",
                "minecraft:glass_bottle[count=1]",
            )
            .await,
            "Vanilla must prefer the last hotbar slot for menu-to-player QUICK_MOVE"
        );

        // Close the previous handler explicitly before replacing its block.
        client
            .send_packet(
                "close_window",
                &serde_json::json!({ "windowId": brewing_window_id }),
            )
            .await
            .expect("close the Brewing Stand before opening Stonecutter");
        settle_live_screen_updates(&mut client, "Brewing Stand closed before Stonecutter").await;

        // Exercise Stonecutter recipe-aware QUICK_MOVE against Vanilla 1.21.1.
        let set_stonecutter = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            &format!(
                "setblock {} {} {} minecraft:stonecutter[facing=north]",
                chest_position[0], chest_position[1], chest_position[2]
            ),
        )
        .await;
        assert!(
            !set_stonecutter.to_ascii_lowercase().contains("error"),
            "RCON failed to place Stonecutter: {set_stonecutter}"
        );
        let stonecutter_block_check = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            &format!(
                "execute if block {} {} {} minecraft:stonecutter run data get entity mcai_click Pos",
                chest_position[0], chest_position[1], chest_position[2]
            ),
        )
        .await;
        assert!(
            !stonecutter_block_check.is_empty()
                && !stonecutter_block_check.to_ascii_lowercase().contains("test failed"),
            "Stonecutter block was not present at the interaction target: {stonecutter_block_check}"
        );

        let clear_stonecutter_inventory = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "clear mcai_click",
        )
        .await;
        assert!(
            !clear_stonecutter_inventory.to_ascii_lowercase().contains("error"),
            "RCON failed to clear player inventory before Stonecutter probe: {clear_stonecutter_inventory}"
        );
        let seed_stonecutter_input = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "item replace entity mcai_click hotbar.0 with minecraft:stone 1",
        )
        .await;
        let seed_stonecutter_fallback = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "item replace entity mcai_click hotbar.1 with minecraft:dirt 1",
        )
        .await;
        for response in [&seed_stonecutter_input, &seed_stonecutter_fallback] {
            assert!(
                !response.to_ascii_lowercase().contains("error"),
                "RCON failed to seed Stonecutter probe items: {response}"
            );
        }

        client
            .send_packet(
                "block_place",
                &serde_json::json!({
                    "hand": 0,
                    "location": {
                        "x": chest_position[0],
                        "z": chest_position[2],
                        "y": chest_position[1]
                    },
                    "direction": 4,
                    "cursorX": 0.0,
                    "cursorY": 0.5,
                    "cursorZ": 0.5,
                    "insideBlock": false,
                    "sequence": 8
                }),
            )
            .await
            .expect("interact with the live Stonecutter block");

        let mut stonecutter_window_id = None;
        let mut stonecutter_content_synced = false;
        let stonecutter_open_deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        while stonecutter_window_id.is_none() || !stonecutter_content_synced {
            assert!(
                tokio::time::Instant::now() < stonecutter_open_deadline,
                "timed out waiting for server-opened Stonecutter: window={stonecutter_window_id:?}, synced={stonecutter_content_synced}"
            );
            let update = client
                .next_update()
                .await
                .expect("decode Stonecutter-open update")
                .expect("server connection remains open");
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            if update.packet.state == ProtocolState::Play {
                answer_play_control(&client, name, &data).await;
                assert_ne!(name, "kick_disconnect", "server disconnected while opening Stonecutter: {data}");
                if name == "open_window" {
                    assert_eq!(
                        data["inventoryType"].as_i64(),
                        Some(24),
                        "Vanilla 1.21.1 StonecutterScreenHandler uses raw menu ID 24"
                    );
                    stonecutter_window_id = data["windowId"].as_i64().map(|id| id as u8);
                } else if name == "window_items"
                    && stonecutter_window_id == data["windowId"].as_i64().map(|id| id as u8)
                {
                    stonecutter_content_synced = true;
                }
            }
        }

        let stonecutter_window_id =
            stonecutter_window_id.expect("open_window supplied a Stonecutter sync ID");
        let stonecutter_window = client
            .state()
            .inventory()
            .window(stonecutter_window_id)
            .expect("opened Stonecutter is present in InventoryRuntime");
        assert_eq!(
            stonecutter_window.inventory_type_key.as_deref(),
            Some("minecraft:stonecutter")
        );
        assert_eq!(stonecutter_window.container.slots.len(), 38);
        assert!(stonecutter_window.container.rules[0].can_insert);
        assert!(!stonecutter_window.container.rules[1].can_take);
        assert!(!stonecutter_window.container.rules[1].can_insert);

        wait_for_crafting_window_slots(
            &mut client,
            stonecutter_window_id,
            None,
            &[
                (29, vanilla_item_id("stone").unwrap(), 1),
                (30, vanilla_item_id("dirt").unwrap(), 1),
            ],
            &[],
            "authoritative Stonecutter hotbar seed items",
        )
        .await;

        let stone_to_stonecutter = client
            .quick_move_inventory_slot(29)
            .await
            .expect("quick-move recipe input into Stonecutter");
        assert_eq!(stone_to_stonecutter.sync_id, stonecutter_window_id);
        assert!(stone_to_stonecutter.changed_slots.iter().any(|entry| {
            entry.slot == 0
                && entry.stack.item_id == vanilla_item_id("stone").unwrap()
                && entry.stack.count == 1
        }));
        assert!(stone_to_stonecutter
            .changed_slots
            .iter()
            .any(|entry| entry.slot == 29 && entry.stack.is_empty()));
        wait_for_crafting_window_slots(
            &mut client,
            stonecutter_window_id,
            None,
            &[(0, vanilla_item_id("stone").unwrap(), 1)],
            &[29],
            "authoritative Stonecutter recipe input",
        )
        .await;

        let (recipe_result_id, recipe_result_count) = {
            let recipe = client
                .state()
                .stonecutter_recipe_candidates()
                .expect("Stonecutter recipe snapshot and input are available")
                .into_iter()
                .next()
                .expect("Stone has at least one Stonecutter recipe");
            (recipe.result.item_id, recipe.result.count)
        };
        client
            .select_stonecutter_recipe(0)
            .await
            .expect("send the first Stonecutter recipe button click");
        wait_for_crafting_window_slots(
            &mut client,
            stonecutter_window_id,
            None,
            &[
                (0, vanilla_item_id("stone").unwrap(), 1),
                (1, recipe_result_id, recipe_result_count),
            ],
            &[29],
            "authoritative Stonecutter selected recipe result",
        )
        .await;

        // Output take has server-side recipe unlock, input consumption, and
        // result refresh callbacks; the local adapter intentionally does not
        // predict these effects.
        let take_stonecutter_result = client
            .quick_move_inventory_slot(1)
            .await
            .expect("quick-move the selected Stonecutter result");
        assert_eq!(take_stonecutter_result.sync_id, stonecutter_window_id);
        wait_for_crafting_window_slots(
            &mut client,
            stonecutter_window_id,
            None,
            &[(37, recipe_result_id, recipe_result_count)],
            &[0, 1],
            "authoritative Stonecutter output take and input consumption",
        )
        .await;

        let dirt_to_main_inventory = client
            .quick_move_inventory_slot(30)
            .await
            .expect("quick-move non-recipe item to main inventory");
        assert_eq!(dirt_to_main_inventory.sync_id, stonecutter_window_id);
        assert!(dirt_to_main_inventory.changed_slots.iter().any(|entry| {
            entry.slot == 2
                && entry.stack.item_id == vanilla_item_id("dirt").unwrap()
                && entry.stack.count == 1
        }));
        assert!(dirt_to_main_inventory
            .changed_slots
            .iter()
            .any(|entry| entry.slot == 30 && entry.stack.is_empty()));
        wait_for_crafting_window_slots(
            &mut client,
            stonecutter_window_id,
            None,
            &[
                (2, vanilla_item_id("dirt").unwrap(), 1),
                (37, recipe_result_id, 1),
            ],
            &[0, 1, 30],
            "authoritative Stonecutter non-recipe inventory fallback",
        )
        .await;

        let clear_after_stonecutter = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "clear mcai_click",
        )
        .await;
        assert!(
            !clear_after_stonecutter.to_ascii_lowercase().contains("error"),
            "RCON failed to clear player inventory after Stonecutter probe: {clear_after_stonecutter}"
        );
        settle_live_screen_updates(&mut client, "Stonecutter after cleanup").await;

        let set_crafting_table = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            &format!(
                "setblock {} {} {} minecraft:crafting_table",
                chest_position[0], chest_position[1], chest_position[2]
            ),
        )
        .await;
        assert!(
            !set_crafting_table.to_ascii_lowercase().contains("error"),
            "RCON failed to place crafting table: {set_crafting_table}"
        );

        client
            .send_packet(
                "block_place",
                &serde_json::json!({
                    "hand": 0,
                    "location": {
                        "x": chest_position[0],
                        "z": chest_position[2],
                        "y": chest_position[1]
                    },
                    "direction": 4,
                    "cursorX": 0.0,
                    "cursorY": 0.5,
                    "cursorZ": 0.5,
                    "insideBlock": false,
                    "sequence": 9
                }),
            )
            .await
            .expect("interact with the live crafting table");

        let mut crafting_window_id = None;
        let mut crafting_content_synced = false;
        let crafting_open_deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        while crafting_window_id.is_none() || !crafting_content_synced {
            assert!(
                tokio::time::Instant::now() < crafting_open_deadline,
                "timed out waiting for server-opened crafting table: window={crafting_window_id:?}, synced={crafting_content_synced}"
            );
            let update = client
                .next_update()
                .await
                .expect("decode crafting-table-open update")
                .expect("server connection remains open");
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            if update.packet.state == ProtocolState::Play {
                answer_play_control(&client, name, &data).await;
                assert_ne!(name, "kick_disconnect", "server disconnected while opening crafting table: {data}");
                if name == "open_window" {
                    assert_eq!(
                        data["inventoryType"].as_i64(),
                        Some(12),
                        "Vanilla 1.21.1 CraftingScreenHandler must use raw menu ID 12"
                    );
                    crafting_window_id = data["windowId"].as_i64().map(|id| id as u8);
                } else if name == "window_items"
                    && crafting_window_id == data["windowId"].as_i64().map(|id| id as u8)
                {
                    crafting_content_synced = true;
                }
            }
        }
        let crafting_window_id =
            crafting_window_id.expect("open_window supplied a crafting sync ID");
        let crafting_window = client
            .state()
            .inventory()
            .window(crafting_window_id)
            .expect("opened crafting table is present in InventoryRuntime");
        assert_eq!(
            crafting_window.inventory_type_key.as_deref(),
            Some("minecraft:crafting")
        );
        assert_eq!(crafting_window.container.slots.len(), 46);

        let seed_oak_log = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "item replace entity mcai_click hotbar.0 with minecraft:oak_log 3",
        )
        .await;
        assert!(
            !seed_oak_log.to_ascii_lowercase().contains("error"),
            "RCON failed to seed crafting input source: {seed_oak_log}"
        );

        let oak_log_id = vanilla_item_id("oak_log").unwrap();
        let oak_planks_id = vanilla_item_id("oak_planks").unwrap();
        let oak_log_sync_deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while !client
            .state()
            .inventory()
            .window(crafting_window_id)
            .is_some_and(|window| {
                window.container.slots[37].item_id == oak_log_id
                    && window.container.slots[37].count == 3
            })
        {
            assert!(
                tokio::time::Instant::now() < oak_log_sync_deadline,
                "timed out waiting for oak logs in crafting window hotbar slot 37"
            );
            let update = client
                .next_update()
                .await
                .expect("decode crafting source-slot update")
                .expect("server connection remains open");
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            if update.packet.state == ProtocolState::Play {
                answer_play_control(&client, name, &data).await;
                assert_ne!(name, "kick_disconnect", "server disconnected while syncing crafting source: {data}");
            }
        }

        let crafting_move = client
            .quick_move_inventory_slot(37)
            .await
            .expect("quick-move oak logs into the crafting grid");
        assert_eq!(crafting_move.sync_id, crafting_window_id);
        assert!(crafting_move.changed_slots.iter().any(|entry| {
            entry.slot == 1 && entry.stack.item_id == oak_log_id && entry.stack.count == 3
        }));
        assert!(crafting_move.changed_slots.iter().any(|entry| {
            entry.slot == 37 && entry.stack.is_empty()
        }));

        let crafting_result_deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while !client
            .state()
            .inventory()
            .window(crafting_window_id)
            .is_some_and(|window| {
                window.container.slots[0].item_id == oak_planks_id
                    && window.container.slots[0].count == 4
                    && window.container.slots[1].item_id == oak_log_id
                    && window.container.slots[1].count == 3
                    && window.container.slots[37].is_empty()
            })
        {
            assert!(
                tokio::time::Instant::now() < crafting_result_deadline,
                "timed out waiting for server-recomputed oak-plank crafting result"
            );
            let update = client
                .next_update()
                .await
                .expect("decode crafting result update")
                .expect("server connection remains open");
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            if update.packet.state == ProtocolState::Play {
                answer_play_control(&client, name, &data).await;
                assert_ne!(name, "kick_disconnect", "server disconnected after crafting-grid quick-move: {data}");
            }
        }

        let synchronized_crafting_grid = client
            .state()
            .inventory()
            .window(crafting_window_id)
            .expect("crafting window remains open")
            .container
            .slots[1..10]
            .to_vec();
        let recipe_state = client.state().recipes();
        eprintln!(
            "MCAI crafting recipe diagnostics: received={}, parsed={}, special={:?}, unsupported={:?}, safe={}, matches={:?}",
            recipe_state.recipes_received(),
            recipe_state.crafting_recipe_count(),
            recipe_state.special_crafting_recipe_types(),
            recipe_state.unsupported_crafting_recipe_types(),
            recipe_state.crafting_grid_prediction_safe(&synchronized_crafting_grid),
            recipe_state
                .matching_crafting_recipes(&synchronized_crafting_grid)
                .iter()
                .map(|recipe| recipe.id())
                .collect::<Vec<_>>()
        );

        client
            .select_hotbar_slot(0)
            .await
            .expect("select hotbar slot 0 using the vanilla held-item packet");
        assert_eq!(client.state().player().selected_hotbar_slot(), Some(0));

        let crafting_pickup = client
            .click_inventory(0, 0, SlotClickAction::Pickup, false, &[])
            .await
            .expect("predict and send one normal crafting-result pickup");
        assert_eq!(crafting_pickup.sync_id, crafting_window_id);
        assert!(crafting_pickup.changed_slots.iter().any(|entry| {
            entry.slot == 1 && entry.stack.item_id == oak_log_id && entry.stack.count == 2
        }));
        assert_eq!(crafting_pickup.cursor.item_id, oak_planks_id);
        assert_eq!(crafting_pickup.cursor.count, 4);

        let crafting_pickup_deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while !client
            .state()
            .inventory()
            .window(crafting_window_id)
            .is_some_and(|window| {
                window.container.slots[0].item_id == oak_planks_id
                    && window.container.slots[0].count == 4
                    && window.container.slots[1].item_id == oak_log_id
                    && window.container.slots[1].count == 2
                    && client.state().inventory().cursor().item_id == oak_planks_id
                    && client.state().inventory().cursor().count == 4
            })
        {
            assert!(
                tokio::time::Instant::now() < crafting_pickup_deadline,
                "timed out waiting for authoritative crafting input and cursor updates"
            );
            let remaining = crafting_pickup_deadline
                .saturating_duration_since(tokio::time::Instant::now());
            let update = tokio::time::timeout(remaining, client.next_update())
                .await
                .expect("timed out waiting for authoritative crafting result pickup updates")
                .expect("decode crafting result pickup update")
                .expect("server connection remains open");
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            if update.packet.state == ProtocolState::Play {
                answer_play_control(&client, name, &data).await;
                assert_ne!(name, "kick_disconnect", "server disconnected after crafting-result pickup: {data}");
            }
        }

        // Empty the cursor into the now-empty player hotbar slot 0. This
        // preserves normal vanilla cursor semantics before the QUICK_MOVE probe.
        let stash_cursor = client
            .click_inventory(37, 0, SlotClickAction::Pickup, false, &[])
            .await
            .expect("place the previously picked-up planks into empty hotbar slot 0");
        assert!(stash_cursor.cursor.is_empty());
        assert!(stash_cursor.changed_slots.iter().any(|entry| {
            entry.slot == 37 && entry.stack.item_id == oak_planks_id && entry.stack.count == 4
        }));

        // The click result above is speculative. Wait for the server's actual
        // Set Slot / Window Items acknowledgement before issuing RCON clear;
        // otherwise the independent RCON and client sockets can race, letting
        // the click arrive after clear and repopulate the hotbar.
        let stash_ack_deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        let mut stash_slot_confirmed = false;
        let mut stash_cursor_confirmed = false;
        while !(stash_slot_confirmed && stash_cursor_confirmed) {
            assert!(
                tokio::time::Instant::now() < stash_ack_deadline,
                "timed out waiting for authoritative stash-cursor acknowledgement: slot={stash_slot_confirmed}, cursor={stash_cursor_confirmed}"
            );
            let remaining = stash_ack_deadline
                .saturating_duration_since(tokio::time::Instant::now());
            let update = tokio::time::timeout(remaining, client.next_update())
                .await
                .expect("timed out waiting for stash-cursor acknowledgement packet")
                .expect("decode stash-cursor acknowledgement packet")
                .expect("server connection remains open");
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            if update.packet.state == ProtocolState::Play {
                answer_play_control(&client, name, &data).await;
                assert_ne!(name, "kick_disconnect", "server disconnected after stash-cursor click: {data}");
                match name {
                    "set_slot" => {
                        let window_id = data.get("windowId").and_then(serde_json::Value::as_i64);
                        let slot = data.get("slot").and_then(serde_json::Value::as_i64);
                        let item = data.get("item");
                        if (window_id == Some(-2) && slot == Some(0))
                            || (window_id == Some(0) && slot == Some(36))
                            || (window_id == Some(i64::from(crafting_window_id)) && slot == Some(37))
                        {
                            stash_slot_confirmed = item
                                .and_then(|value| value.get("itemId"))
                                .and_then(serde_json::Value::as_i64)
                                == Some(i64::from(oak_planks_id))
                                && item
                                    .and_then(|value| value.get("itemCount"))
                                    .and_then(serde_json::Value::as_i64)
                                    == Some(4);
                        }
                        if window_id == Some(-1) {
                            stash_cursor_confirmed = item
                                .and_then(|value| value.get("itemCount"))
                                .and_then(serde_json::Value::as_i64)
                                .unwrap_or(0)
                                == 0;
                        }
                    }
                    "window_items" => {
                        let window_id = data.get("windowId").and_then(serde_json::Value::as_i64);
                        let items = data.get("items").and_then(serde_json::Value::as_array);
                        let slot_index = if window_id == Some(0) {
                            Some(36usize)
                        } else if window_id == Some(i64::from(crafting_window_id)) {
                            Some(37usize)
                        } else {
                            None
                        };
                        if let (Some(items), Some(slot_index)) = (items, slot_index) {
                            let item = items.get(slot_index);
                            stash_slot_confirmed = item
                                .and_then(|value| value.get("itemId"))
                                .and_then(serde_json::Value::as_i64)
                                == Some(i64::from(oak_planks_id))
                                && item
                                    .and_then(|value| value.get("itemCount"))
                                    .and_then(serde_json::Value::as_i64)
                                    == Some(4);
                            stash_cursor_confirmed = data
                                .get("carriedItem")
                                .and_then(|value| value.get("itemCount"))
                                .and_then(serde_json::Value::as_i64)
                                .unwrap_or(0)
                                == 0;
                        }
                    }
                    _ => {}
                }
            }
        }

        let clear_player = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "clear mcai_click",
        )
        .await;
        eprintln!("MCAI inventory clear response: {clear_player}");
        assert!(
            !clear_player.to_ascii_lowercase().contains("error"),
            "RCON failed to clear player inventory before crafting Shift-Click: {clear_player}"
        );

        // Wait for the server's Set Slot / Window Items updates rather than
        // trusting the local click prediction or the RCON command response.
        let cleared_inventory_deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while !client
            .state()
            .inventory()
            .window(crafting_window_id)
            .is_some_and(|window| {
                window.container.slots[10..46]
                    .iter()
                    .all(|stack| stack.is_empty())
                    && client.state().inventory().cursor().is_empty()
            })
        {
            assert!(
                tokio::time::Instant::now() < cleared_inventory_deadline,
                "timed out waiting for authoritative player-inventory clear"
            );
            let remaining = cleared_inventory_deadline
                .saturating_duration_since(tokio::time::Instant::now());
            let update = tokio::time::timeout(remaining, client.next_update())
                .await
                .expect("timed out waiting for player-inventory clear updates")
                .expect("decode player-inventory clear update")
                .expect("server connection remains open");
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            if update.packet.state == ProtocolState::Play {
                answer_play_control(&client, name, &data).await;
                assert_ne!(name, "kick_disconnect", "server disconnected during inventory clear: {data}");
            }
        }

        let crafting_revision_before_shift = client
            .state()
            .inventory()
            .window(crafting_window_id)
            .expect("crafting window remains open")
            .container
            .revision;
        let crafting_shift = client
            .quick_move_inventory_slot(0)
            .await
            .expect("shift-click the crafting result through the repeated vanilla loop");
        assert_eq!(crafting_shift.sync_id, crafting_window_id);
        assert_eq!(crafting_shift.action, SlotClickAction::QuickMove);
        assert!(crafting_shift.cursor.is_empty());
        assert!(crafting_shift.changed_slots.iter().any(|entry| {
            entry.slot == 1 && entry.stack.is_empty()
        }));
        assert!(crafting_shift.changed_slots.iter().any(|entry| {
            entry.slot == 45 && entry.stack.item_id == oak_planks_id && entry.stack.count == 8
        }));

        let crafting_shift_deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            let server_has_eight_planks = rcon_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_shift_crafting_output",
                "hotbar.8",
                "minecraft:oak_planks[count=8]",
            )
            .await;
            let server_hotbar_zero_has_no_logs = !rcon_item_slot_matches(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "mcai_shift_crafting_inputs",
                "hotbar.0",
                "minecraft:oak_log",
            )
            .await;
            let authoritative_client_state = client
                .state()
                .inventory()
                .window(crafting_window_id)
                .is_some_and(|window| {
                    window.container.revision > crafting_revision_before_shift
                        && window.container.slots[0].is_empty()
                        && window.container.slots[1].is_empty()
                        && window.container.slots[45].item_id == oak_planks_id
                        && window.container.slots[45].count == 8
                        && client.state().inventory().cursor().is_empty()
                });
            if server_has_eight_planks
                && server_hotbar_zero_has_no_logs
                && authoritative_client_state
            {
                break;
            }
            assert!(
                tokio::time::Instant::now() < crafting_shift_deadline,
                "live crafting Shift-Click mismatch: server_has_eight_planks={server_has_eight_planks}, server_hotbar_zero_has_no_logs={server_hotbar_zero_has_no_logs}, authoritative_client_state={authoritative_client_state}"
            );
            let remaining = crafting_shift_deadline
                .saturating_duration_since(tokio::time::Instant::now());
            let update = tokio::time::timeout(remaining, client.next_update())
                .await
                .expect("timed out waiting for authoritative crafting Shift-Click updates")
                .expect("decode crafting Shift-Click update")
                .expect("server connection remains open");
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            if update.packet.state == ProtocolState::Play {
                answer_play_control(&client, name, &data).await;
                assert_ne!(name, "kick_disconnect", "server disconnected after crafting Shift-Click: {data}");
            }
        }

        assert!(
            client
                .state()
                .inventory()
                .window(crafting_window_id)
                .unwrap()
                .container
                .pending_drops
                .is_empty()
        );

        // Exercise the partial-insertion branch against the real Vanilla
        // ScreenHandler: two logs produce eight planks, but only two fit in
        // the sole compatible stack (62/64); the remaining six must drop.
        let clear_before_partial = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "clear mcai_click",
        )
        .await;
        assert!(
            !clear_before_partial.to_ascii_lowercase().contains("error"),
            "RCON failed to clear inventory before partial-output probe: {clear_before_partial}"
        );

        let seed_partial_logs = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "item replace entity mcai_click hotbar.0 with minecraft:oak_log 2",
        )
        .await;
        assert!(
            !seed_partial_logs.to_ascii_lowercase().contains("error"),
            "RCON failed to seed partial-output crafting logs: {seed_partial_logs}"
        );

        let partial_seed_deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while !client
            .state()
            .inventory()
            .window(crafting_window_id)
            .is_some_and(|window| {
                window.container.slots[37].item_id == oak_log_id
                    && window.container.slots[37].count == 2
            })
        {
            assert!(
                tokio::time::Instant::now() < partial_seed_deadline,
                "timed out waiting for two logs before partial-output probe"
            );
            let update = client
                .next_update()
                .await
                .expect("decode partial-output log seed")
                .expect("server connection remains open");
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            if update.packet.state == ProtocolState::Play {
                answer_play_control(&client, name, &data).await;
                assert_ne!(name, "kick_disconnect", "server disconnected while seeding partial-output logs: {data}");
            }
        }

        let move_partial_logs = client
            .quick_move_inventory_slot(37)
            .await
            .expect("move two logs into the crafting grid for partial-output probe");
        assert!(move_partial_logs.changed_slots.iter().any(|entry| {
            entry.slot == 1 && entry.stack.item_id == oak_log_id && entry.stack.count == 2
        }));

        let partial_recipe_deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while !client
            .state()
            .inventory()
            .window(crafting_window_id)
            .is_some_and(|window| {
                window.container.slots[0].item_id == oak_planks_id
                    && window.container.slots[0].count == 4
                    && window.container.slots[1].item_id == oak_log_id
                    && window.container.slots[1].count == 2
                    && window.container.slots[37].is_empty()
            })
        {
            assert!(
                tokio::time::Instant::now() < partial_recipe_deadline,
                "timed out waiting for two-log partial-output recipe"
            );
            let update = client
                .next_update()
                .await
                .expect("decode partial-output recipe update")
                .expect("server connection remains open");
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            if update.packet.state == ProtocolState::Play {
                answer_play_control(&client, name, &data).await;
                assert_ne!(name, "kick_disconnect", "server disconnected while updating partial-output recipe: {data}");
            }
        }

        for slot in 0..27 {
            let command = format!(
                "item replace entity mcai_click inventory.{slot} with minecraft:stone 64"
            );
            let response = rcon_command(&rcon_host, rcon_port, &rcon_password, &command).await;
            assert!(
                !response.to_ascii_lowercase().contains("error"),
                "RCON failed to fill inventory.{slot}: {response}"
            );
        }
        for slot in 0..9 {
            let command = format!(
                "item replace entity mcai_click hotbar.{slot} with minecraft:stone 64"
            );
            let response = rcon_command(&rcon_host, rcon_port, &rcon_password, &command).await;
            assert!(
                !response.to_ascii_lowercase().contains("error"),
                "RCON failed to fill hotbar.{slot}: {response}"
            );
        }
        let seed_plank_capacity = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "item replace entity mcai_click hotbar.8 with minecraft:oak_planks 62",
        )
        .await;
        assert!(
            !seed_plank_capacity.to_ascii_lowercase().contains("error"),
            "RCON failed to seed the hotbar 62/64 plank stack: {seed_plank_capacity}"
        );
        let seed_second_plank_capacity = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "item replace entity mcai_click inventory.26 with minecraft:oak_planks 60",
        )
        .await;
        assert!(
            !seed_second_plank_capacity.to_ascii_lowercase().contains("error"),
            "RCON failed to seed the main-inventory 60/64 plank stack: {seed_second_plank_capacity}"
        );

        let full_inventory_deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        loop {
            let inventory_ready = client
                .state()
                .inventory()
                .window(crafting_window_id)
                .is_some_and(|window| {
                    window.container.slots[10..45]
                        .iter()
                        .enumerate()
                        .all(|(offset, stack)| {
                            if offset + 10 == 36 {
                                stack.item_id == oak_planks_id && stack.count == 60
                            } else {
                                stack.item_id == vanilla_item_id("stone").unwrap()
                                    && stack.count == 64
                            }
                        })
                        && window.container.slots[45].item_id == oak_planks_id
                        && window.container.slots[45].count == 62
                });
            if inventory_ready {
                break;
            }
            assert!(
                tokio::time::Instant::now() < full_inventory_deadline,
                "timed out waiting for authoritative full inventory with 62/64 planks"
            );
            let update = client
                .next_update()
                .await
                .expect("decode full-inventory seed update")
                .expect("server connection remains open");
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            if update.packet.state == ProtocolState::Play {
                answer_play_control(&client, name, &data).await;
                assert_ne!(name, "kick_disconnect", "server disconnected while filling inventory: {data}");
            }
        }

        let partial_revision_before = client
            .state()
            .inventory()
            .window(crafting_window_id)
            .unwrap()
            .container
            .revision;
        let partial_shift = client
            .quick_move_inventory_slot(0)
            .await
            .expect("shift-click partial-output crafting result");
        assert_eq!(partial_shift.action, SlotClickAction::QuickMove);
        assert!(partial_shift.changed_slots.iter().any(|entry| {
            entry.slot == 45 && entry.stack.item_id == oak_planks_id && entry.stack.count == 64
        }));
        assert!(partial_shift.changed_slots.iter().any(|entry| {
            entry.slot == 1 && entry.stack.is_empty()
        }));
        assert!(partial_shift.changed_slots.iter().any(|entry| {
            entry.slot == 0 && entry.stack.is_empty()
        }));
        assert!(partial_shift.changed_slots.iter().any(|entry| {
            entry.slot == 36 && entry.stack.item_id == oak_planks_id && entry.stack.count == 64
        }));
        assert_eq!(client.state().inventory().pending_drop_prediction_count(), 1);

        let observed_overflow = wait_for_observed_drop(&mut client, oak_planks_id, 2).await;
        assert_eq!(observed_overflow.stack.count, 2);
        assert_eq!(observed_overflow.resolution, PredictedDropResolution::Observed);

        let server_has_full_hotbar_plank_stack = rcon_item_slot_matches(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "mcai_partial_output_hotbar",
            "hotbar.8",
            "minecraft:oak_planks[count=64]",
        )
        .await;
        let server_has_full_inventory_plank_stack = rcon_item_slot_matches(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "mcai_partial_output_inventory",
            "inventory.26",
            "minecraft:oak_planks[count=64]",
        )
        .await;
        let server_has_two_dropped_planks =
            rcon_item_entity_stack_count(&rcon_host, rcon_port, &rcon_password, "minecraft:oak_planks")
                .await
                == Some(2);
        let authoritative_partial_state = client
            .state()
            .inventory()
            .window(crafting_window_id)
            .is_some_and(|window| {
                window.container.revision > partial_revision_before
                    && window.container.slots[0].is_empty()
                    && window.container.slots[1].is_empty()
                    && window.container.slots[36].item_id == oak_planks_id
                    && window.container.slots[36].count == 64
                    && window.container.slots[45].item_id == oak_planks_id
                    && window.container.slots[45].count == 64
                    && client.state().inventory().cursor().is_empty()
            });
        assert!(
            server_has_full_hotbar_plank_stack
                && server_has_full_inventory_plank_stack
                && server_has_two_dropped_planks
                && authoritative_partial_state
                && client.state().inventory().pending_drop_prediction_count() == 0,
            "partial-output live mismatch: hotbar_stack={server_has_full_hotbar_plank_stack}, inventory_stack={server_has_full_inventory_plank_stack}, server_drop2={server_has_two_dropped_planks}, authoritative_state={authoritative_partial_state}, pending_drops={}",
            client.state().inventory().pending_drop_prediction_count()
        );

        // Verify the vanilla honey-block recipe's item-level remainder path.
        // One honey bottle in each 2x2 input cell is consumed; its glass-bottle
        // remainder must return to that same now-empty crafting input slot.
        let honey_bottle_id = vanilla_item_id("honey_bottle").unwrap();
        let glass_bottle_id = vanilla_item_id("glass_bottle").unwrap();
        let honey_block_id = vanilla_item_id("honey_block").unwrap();
        let clear_before_remainder = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "clear mcai_click",
        )
        .await;
        assert!(
            !clear_before_remainder.to_ascii_lowercase().contains("error"),
            "RCON failed to clear inventory before recipe-remainder probe: {clear_before_remainder}"
        );

        let cleared_revision = client
            .state()
            .inventory()
            .window(crafting_window_id)
            .unwrap()
            .container
            .revision;
        let clear_deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            let cleared = client
                .state()
                .inventory()
                .window(crafting_window_id)
                .is_some_and(|window| {
                    window.container.revision != cleared_revision
                        && window.container.slots[10..46]
                            .iter()
                            .all(|stack| stack.is_empty())
                        && window.container.slots[1..10]
                            .iter()
                            .all(|stack| stack.is_empty())
                        && client.state().inventory().cursor().is_empty()
                });
            if cleared {
                break;
            }
            assert!(
                tokio::time::Instant::now() < clear_deadline,
                "timed out waiting for the authoritative empty inventory before recipe-remainder probe"
            );
            let update = client
                .next_update()
                .await
                .expect("decode inventory clear update")
                .expect("server connection remains open");
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            if update.packet.state == ProtocolState::Play {
                answer_play_control(&client, name, &data).await;
                assert_ne!(name, "kick_disconnect", "server disconnected while clearing for recipe-remainder probe: {data}");
            }
        }

        for hotbar_slot in 0..4 {
            let command = format!(
                "item replace entity mcai_click hotbar.{hotbar_slot} with minecraft:honey_bottle 1"
            );
            let response = rcon_command(&rcon_host, rcon_port, &rcon_password, &command).await;
            assert!(
                !response.to_ascii_lowercase().contains("error"),
                "RCON failed to seed honey bottle in hotbar.{hotbar_slot}: {response}"
            );
        }

        wait_for_crafting_window_slots(
            &mut client,
            crafting_window_id,
            None,
            &[
                (37, honey_bottle_id, 1),
                (38, honey_bottle_id, 1),
                (39, honey_bottle_id, 1),
                (40, honey_bottle_id, 1),
            ],
            &[],
            "server-seeded honey bottles",
        )
        .await;

        // Hotbar Swap puts the four stacks into an actual 2x2 shaped recipe
        // (crafting slots 1, 2, 4 and 5) without emulating mouse dragging.
        for (crafting_slot, hotbar_slot) in [(1_i16, 0_i8), (2, 1), (4, 2), (5, 3)] {
            let revision_before_swap = client
                .state()
                .inventory()
                .window(crafting_window_id)
                .unwrap()
                .container
                .revision;
            let swap = client
                .click_inventory(
                    crafting_slot,
                    hotbar_slot,
                    SlotClickAction::Swap,
                    false,
                    &[],
                )
                .await
                .expect("swap honey bottle into the crafting recipe input");
            assert!(
                swap.changed_slots
                    .iter()
                    .any(|entry| entry.slot == crafting_slot),
                "hotbar swap must change crafting input slot {crafting_slot}: {}",
                swap.payload()
            );
            wait_for_crafting_window_slots(
                &mut client,
                crafting_window_id,
                Some(revision_before_swap),
                &[(crafting_slot as usize, honey_bottle_id, 1)],
                &[(37 + hotbar_slot as usize)],
                "authoritative honey-bottle input swap",
            )
            .await;
        }

        wait_for_crafting_window_slots(
            &mut client,
            crafting_window_id,
            None,
            &[(0, honey_block_id, 1)],
            &[],
            "server-computed honey-block result",
        )
        .await;

        let remainder_revision_before = client
            .state()
            .inventory()
            .window(crafting_window_id)
            .unwrap()
            .container
            .revision;
        let honey_block_quick_move = client
            .quick_move_inventory_slot(0)
            .await
            .expect("quick-move the vanilla honey-block recipe result");
        assert_eq!(honey_block_quick_move.action, SlotClickAction::QuickMove);
        assert!(honey_block_quick_move.cursor.is_empty());

        wait_for_crafting_window_slots(
            &mut client,
            crafting_window_id,
            Some(remainder_revision_before),
            &[
                (0, 0, 0),
                (1, glass_bottle_id, 1),
                (2, glass_bottle_id, 1),
                (4, glass_bottle_id, 1),
                (5, glass_bottle_id, 1),
                (45, honey_block_id, 1),
            ],
            &[37, 38, 39, 40],
            "authoritative honey-block output and returned glass-bottle remainders",
        )
        .await;

        let server_has_honey_block = rcon_item_slot_matches(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "mcai_honey_block_output",
            "hotbar.8",
            "minecraft:honey_block[count=1]",
        )
        .await;
        assert!(
            server_has_honey_block
                && client.state().inventory().pending_drop_prediction_count() == 0
                && client
                    .state()
                    .inventory()
                    .window(crafting_window_id)
                    .is_some_and(|window| window.container.pending_drops.is_empty()),
            "honey-block remainder live mismatch: server_output={server_has_honey_block}, pending_drops={}, window_drops={}",
            client.state().inventory().pending_drop_prediction_count(),
            client.state().inventory().window(crafting_window_id).unwrap().container.pending_drops.len()
        );

        // A second honey bottle remains in every input stack after one craft.
        // Vanilla must divert each glass-bottle remainder into the player
        // inventory instead of overwriting the still-occupied crafting slot.
        for source_slot in [1_i16, 2, 4, 5] {
            let revision_before_move = client
                .state()
                .inventory()
                .window(crafting_window_id)
                .unwrap()
                .container
                .revision;
            client
                .quick_move_inventory_slot(source_slot)
                .await
                .expect("quick-move the previous glass-bottle remainder out of the crafting grid");
            wait_for_crafting_window_slots(
                &mut client,
                crafting_window_id,
                Some(revision_before_move),
                &[],
                &[source_slot as usize],
                "clearing the previous crafting input slot",
            )
            .await;
        }

        let clear_before_inventory_remainder = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "clear mcai_click",
        )
        .await;
        assert!(
            !clear_before_inventory_remainder.to_ascii_lowercase().contains("error"),
            "RCON failed to clear inventory before occupied-input remainder probe: {clear_before_inventory_remainder}"
        );
        let empty_player_slots = (10..46).collect::<Vec<_>>();
        // The RCON `clear` command writes inventory stacks directly; unlike a
        // slot click it does not bump the server's ScreenHandler stateId. So
        // waiting for a revision change here races the previous quick-move
        // echo and hangs whenever that echo already arrived. The empty slots
        // are the authoritative evidence; the client's own prediction cannot
        // have emptied the player tail on its own.
        wait_for_crafting_window_slots(
            &mut client,
            crafting_window_id,
            None,
            &[],
            &empty_player_slots,
            "authoritative player-inventory clear before occupied-input probe",
        )
        .await;

        for hotbar_slot in 0..4 {
            let command = format!(
                "item replace entity mcai_click hotbar.{hotbar_slot} with minecraft:honey_bottle 2"
            );
            let response = rcon_command(&rcon_host, rcon_port, &rcon_password, &command).await;
            assert!(
                !response.to_ascii_lowercase().contains("error"),
                "RCON failed to seed two honey bottles in hotbar.{hotbar_slot}: {response}"
            );
        }
        wait_for_crafting_window_slots(
            &mut client,
            crafting_window_id,
            None,
            &[
                (37, honey_bottle_id, 2),
                (38, honey_bottle_id, 2),
                (39, honey_bottle_id, 2),
                (40, honey_bottle_id, 2),
            ],
            &[],
            "server-seeded stacked honey bottles",
        )
        .await;

        for (crafting_slot, hotbar_slot) in [(1_i16, 0_i8), (2, 1), (4, 2), (5, 3)] {
            let revision_before_swap = client
                .state()
                .inventory()
                .window(crafting_window_id)
                .unwrap()
                .container
                .revision;
            client
                .click_inventory(
                    crafting_slot,
                    hotbar_slot,
                    SlotClickAction::Swap,
                    false,
                    &[],
                )
                .await
                .expect("swap stacked honey bottles into the 2x2 crafting recipe");
            wait_for_crafting_window_slots(
                &mut client,
                crafting_window_id,
                Some(revision_before_swap),
                &[(crafting_slot as usize, honey_bottle_id, 2)],
                &[(37 + hotbar_slot as usize)],
                "authoritative stacked honey-bottle input swap",
            )
            .await;
        }

        // Fill every player slot. The selected hotbar slot has four spaces
        // for glass bottles, and hotbar.8 has one space for the honey-block
        // output. Those exact capacities force one craft and no second craft.
        for slot in 0..27 {
            let command = format!(
                "item replace entity mcai_click inventory.{slot} with minecraft:stone 64"
            );
            let response = rcon_command(&rcon_host, rcon_port, &rcon_password, &command).await;
            assert!(
                !response.to_ascii_lowercase().contains("error"),
                "RCON failed to fill inventory.{slot} before remainder insertion: {response}"
            );
        }
        for slot in 0..8 {
            let item = if slot == 0 {
                "minecraft:glass_bottle 60"
            } else {
                "minecraft:stone 64"
            };
            let command = format!("item replace entity mcai_click hotbar.{slot} with {item}");
            let response = rcon_command(&rcon_host, rcon_port, &rcon_password, &command).await;
            assert!(
                !response.to_ascii_lowercase().contains("error"),
                "RCON failed to seed hotbar.{slot} before remainder insertion: {response}"
            );
        }
        let seed_one_output_room = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "item replace entity mcai_click hotbar.8 with minecraft:honey_block 63",
        )
        .await;
        assert!(
            !seed_one_output_room.to_ascii_lowercase().contains("error"),
            "RCON failed to reserve one honey-block output slot: {seed_one_output_room}"
        );

        let stone_id = vanilla_item_id("stone").unwrap();
        let mut occupied_input_inventory = Vec::new();
        for slot in 10..37 {
            occupied_input_inventory.push((slot, stone_id, 64));
        }
        occupied_input_inventory.push((37, glass_bottle_id, 60));
        for slot in 38..45 {
            occupied_input_inventory.push((slot, stone_id, 64));
        }
        occupied_input_inventory.push((45, honey_block_id, 63));
        occupied_input_inventory.extend([
            (1, honey_bottle_id, 2),
            (2, honey_bottle_id, 2),
            (4, honey_bottle_id, 2),
            (5, honey_bottle_id, 2),
            (0, honey_block_id, 1),
        ]);
        wait_for_crafting_window_slots(
            &mut client,
            crafting_window_id,
            None,
            &occupied_input_inventory,
            &[],
            "authoritative full inventory and occupied honey-bottle recipe",
        )
        .await;

        let inventory_remainder_revision = client
            .state()
            .inventory()
            .window(crafting_window_id)
            .unwrap()
            .container
            .revision;
        client
            .quick_move_inventory_slot(0)
            .await
            .expect("quick-move honey block with occupied recipe inputs");
        wait_for_crafting_window_slots(
            &mut client,
            crafting_window_id,
            Some(inventory_remainder_revision),
            &[
                (0, honey_block_id, 1),
                (1, honey_bottle_id, 1),
                (2, honey_bottle_id, 1),
                (4, honey_bottle_id, 1),
                (5, honey_bottle_id, 1),
                (37, glass_bottle_id, 64),
                (45, honey_block_id, 64),
            ],
            &[],
            "authoritative glass-bottle insertion into player inventory",
        )
        .await;

        let server_has_glass_bottles = rcon_item_slot_matches(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "mcai_remainder_inventory",
            "hotbar.0",
            "minecraft:glass_bottle[count=64]",
        )
        .await;
        let server_has_full_honey_block_stack = rcon_item_slot_matches(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "mcai_remainder_inventory_output",
            "hotbar.8",
            "minecraft:honey_block[count=64]",
        )
        .await;
        assert!(
            server_has_glass_bottles
                && server_has_full_honey_block_stack
                && client.state().inventory().pending_drop_prediction_count() == 0,
            "occupied-input remainder mismatch: glass_bottles={server_has_glass_bottles}, honey_block={server_has_full_honey_block_stack}, pending={}",
            client.state().inventory().pending_drop_prediction_count()
        );

        // Clear the occupied inputs without depending on GUI behavior, then
        // seed the final full-inventory case. No empty slot or glass-bottle
        // stack will be available, so all four container remainders must drop.
        let clear_before_full_drop = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "clear mcai_click",
        )
        .await;
        assert!(
            !clear_before_full_drop.to_ascii_lowercase().contains("error"),
            "RCON failed to clear inventory before full remainder-drop probe: {clear_before_full_drop}"
        );
        let clear_player_revision = client
            .state()
            .inventory()
            .window(crafting_window_id)
            .unwrap()
            .container
            .revision;
        wait_for_crafting_window_slots(
            &mut client,
            crafting_window_id,
            Some(clear_player_revision),
            &[],
            &empty_player_slots,
            "authoritative player-inventory clear before full remainder-drop probe",
        )
        .await;

        for source_slot in [1_i16, 2, 4, 5] {
            let revision_before_move = client
                .state()
                .inventory()
                .window(crafting_window_id)
                .unwrap()
                .container
                .revision;
            client
                .quick_move_inventory_slot(source_slot)
                .await
                .expect("quick-move remaining honey bottles into the cleared player inventory");
            wait_for_crafting_window_slots(
                &mut client,
                crafting_window_id,
                Some(revision_before_move),
                &[],
                &[source_slot as usize],
                "moving remaining honey bottles out of crafting inputs",
            )
            .await;
        }

        let clear_old_item_entities = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "kill @e[type=minecraft:item]",
        )
        .await;
        assert!(
            !clear_old_item_entities.to_ascii_lowercase().contains("error"),
            "RCON failed to clear old item entities before full remainder-drop probe: {clear_old_item_entities}"
        );
        let clear_after_input_moves = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "clear mcai_click",
        )
        .await;
        assert!(
            !clear_after_input_moves.to_ascii_lowercase().contains("error"),
            "RCON failed to clear moved honey bottles before full remainder-drop probe: {clear_after_input_moves}"
        );
        let clear_after_move_revision = client
            .state()
            .inventory()
            .window(crafting_window_id)
            .unwrap()
            .container
            .revision;
        wait_for_crafting_window_slots(
            &mut client,
            crafting_window_id,
            Some(clear_after_move_revision),
            &[],
            &empty_player_slots,
            "authoritative inventory clear before full remainder-drop setup",
        )
        .await;

        for hotbar_slot in 0..4 {
            let command = format!(
                "item replace entity mcai_click hotbar.{hotbar_slot} with minecraft:honey_bottle 2"
            );
            let response = rcon_command(&rcon_host, rcon_port, &rcon_password, &command).await;
            assert!(
                !response.to_ascii_lowercase().contains("error"),
                "RCON failed to seed final honey bottles in hotbar.{hotbar_slot}: {response}"
            );
        }
        wait_for_crafting_window_slots(
            &mut client,
            crafting_window_id,
            None,
            &[
                (37, honey_bottle_id, 2),
                (38, honey_bottle_id, 2),
                (39, honey_bottle_id, 2),
                (40, honey_bottle_id, 2),
            ],
            &[],
            "server-seeded final honey-bottle stacks",
        )
        .await;
        for (crafting_slot, hotbar_slot) in [(1_i16, 0_i8), (2, 1), (4, 2), (5, 3)] {
            let revision_before_swap = client
                .state()
                .inventory()
                .window(crafting_window_id)
                .unwrap()
                .container
                .revision;
            client
                .click_inventory(
                    crafting_slot,
                    hotbar_slot,
                    SlotClickAction::Swap,
                    false,
                    &[],
                )
                .await
                .expect("swap final honey bottles into crafting inputs");
            wait_for_crafting_window_slots(
                &mut client,
                crafting_window_id,
                Some(revision_before_swap),
                &[(crafting_slot as usize, honey_bottle_id, 2)],
                &[(37 + hotbar_slot as usize)],
                "authoritative final honey-bottle input swap",
            )
            .await;
        }

        for slot in 0..27 {
            let command = format!(
                "item replace entity mcai_click inventory.{slot} with minecraft:stone 64"
            );
            let response = rcon_command(&rcon_host, rcon_port, &rcon_password, &command).await;
            assert!(
                !response.to_ascii_lowercase().contains("error"),
                "RCON failed to fill inventory.{slot} before full remainder drop: {response}"
            );
        }
        for slot in 0..8 {
            let command = format!(
                "item replace entity mcai_click hotbar.{slot} with minecraft:stone 64"
            );
            let response = rcon_command(&rcon_host, rcon_port, &rcon_password, &command).await;
            assert!(
                !response.to_ascii_lowercase().contains("error"),
                "RCON failed to fill hotbar.{slot} before full remainder drop: {response}"
            );
        }
        let seed_final_output_room = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "item replace entity mcai_click hotbar.8 with minecraft:honey_block 63",
        )
        .await;
        assert!(
            !seed_final_output_room.to_ascii_lowercase().contains("error"),
            "RCON failed to seed final honey-block output stack: {seed_final_output_room}"
        );

        let mut full_drop_expected = Vec::new();
        for slot in 10..45 {
            full_drop_expected.push((slot, stone_id, 64));
        }
        full_drop_expected.push((45, honey_block_id, 63));
        full_drop_expected.extend([
            (1, honey_bottle_id, 2),
            (2, honey_bottle_id, 2),
            (4, honey_bottle_id, 2),
            (5, honey_bottle_id, 2),
            (0, honey_block_id, 1),
        ]);
        wait_for_crafting_window_slots(
            &mut client,
            crafting_window_id,
            None,
            &full_drop_expected,
            &[],
            "authoritative full inventory and final honey-bottle recipe",
        )
        .await;

        let full_drop_revision = client
            .state()
            .inventory()
            .window(crafting_window_id)
            .unwrap()
            .container
            .revision;
        client
            .quick_move_inventory_slot(0)
            .await
            .expect("quick-move honey block with no space for glass-bottle remainders");
        wait_for_crafting_window_slots(
            &mut client,
            crafting_window_id,
            Some(full_drop_revision),
            &[
                (0, honey_block_id, 1),
                (1, honey_bottle_id, 1),
                (2, honey_bottle_id, 1),
                (4, honey_bottle_id, 1),
                (5, honey_bottle_id, 1),
                (45, honey_block_id, 64),
            ],
            &[],
            "authoritative honey-block output and occupied inputs after remainder drops",
        )
        .await;

        let observed_glass_bottle_drops =
            wait_for_observed_drop_total(&mut client, glass_bottle_id, 4).await;
        let server_glass_bottle_drops =
            rcon_item_entity_total_count(&rcon_host, rcon_port, &rcon_password, "minecraft:glass_bottle")
                .await;
        assert!(
            observed_glass_bottle_drops == 4
                && server_glass_bottle_drops == Some(4)
                && client.state().inventory().pending_drop_prediction_count() == 0
                && client
                    .state()
                    .inventory()
                    .window(crafting_window_id)
                    .is_some_and(|window| window.container.pending_drops.is_empty()),
            "full-inventory remainder drop mismatch: observed={observed_glass_bottle_drops}, server_total={server_glass_bottle_drops:?}, pending={}, window_drops={}",
            client.state().inventory().pending_drop_prediction_count(),
            client.state().inventory().window(crafting_window_id).unwrap().container.pending_drops.len()
        );

        // Verify the ItemEntity lifecycle against the live server. First
        // remove the previous recipe-drop entities, then summon one isolated
        // stone stack so the server's entity_destroy packet has an unambiguous
        // entity ID and last-known stack.
        let clear_items_before_lifecycle = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "kill @e[type=minecraft:item]",
        )
        .await;
        assert!(
            !clear_items_before_lifecycle.to_ascii_lowercase().contains("error"),
            "RCON failed to clear item entities before lifecycle probe: {clear_items_before_lifecycle}"
        );
        let summon_lifecycle_item = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "execute at mcai_click run summon minecraft:item ~2 ~1 ~2 {Item:{id:\"minecraft:stone\",count:2}}",
        )
        .await;
        assert!(
            !summon_lifecycle_item.to_ascii_lowercase().contains("error"),
            "RCON failed to summon ItemEntity for lifecycle probe: {summon_lifecycle_item}"
        );

        let stone_id = vanilla_item_id("stone").unwrap();
        let lifecycle_deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        let mut lifecycle_entity_id = None;
        loop {
            if let Some(entity_id) = lifecycle_entity_id
                && let Some(entity) = client.state().entities().store().get(entity_id)
                && let Some(stack) = entity.item_stack.as_ref()
            {
                assert_eq!(stack.item_id, stone_id);
                assert_eq!(stack.count, 2);
                break;
            }
            assert!(
                tokio::time::Instant::now() < lifecycle_deadline,
                "timed out waiting for summoned ItemEntity stack metadata"
            );
            let remaining = lifecycle_deadline
                .saturating_duration_since(tokio::time::Instant::now());
            let update = tokio::time::timeout(remaining, client.next_update())
                .await
                .expect("timed out waiting for summoned ItemEntity metadata")
                .expect("decode summoned ItemEntity packet")
                .expect("server connection remains open during ItemEntity lifecycle probe");
            if let ClientUpdate::Entity(EntityUpdate::Spawned { entity_id }) = update.update {
                lifecycle_entity_id = Some(entity_id);
            }
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            if update.packet.state == ProtocolState::Play {
                answer_play_control(&client, name, &data).await;
                assert_ne!(
                    name, "kick_disconnect",
                    "server disconnected while waiting for summoned ItemEntity: {data}"
                );
            }
        }

        let lifecycle_entity_id = lifecycle_entity_id.expect("ItemEntity spawn was observed");
        assert_eq!(
            rcon_item_entity_total_count(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "minecraft:stone",
            )
            .await,
            Some(2),
            "RCON must confirm the live ItemEntity stack before destruction"
        );
        let destroy_lifecycle_item = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "kill @e[type=minecraft:item,limit=1,sort=nearest]",
        )
        .await;
        assert!(
            !destroy_lifecycle_item.to_ascii_lowercase().contains("error"),
            "RCON failed to destroy the summoned ItemEntity: {destroy_lifecycle_item}"
        );

        let removal_deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        let mut removal_event = None;
        loop {
            for event in client
                .state_mut()
                .inventory_mut()
                .take_item_entity_removed_events()
            {
                if event.entity_id == lifecycle_entity_id {
                    removal_event = Some(event);
                }
            }
            if removal_event.is_some() {
                break;
            }
            assert!(
                tokio::time::Instant::now() < removal_deadline,
                "timed out waiting for ItemEntity removal event for entity {lifecycle_entity_id}"
            );
            let remaining =
                removal_deadline.saturating_duration_since(tokio::time::Instant::now());
            let update = tokio::time::timeout(remaining, client.next_update())
                .await
                .expect("timed out waiting for ItemEntity destroy packet")
                .expect("decode ItemEntity destroy packet")
                .expect("server connection remains open during ItemEntity destroy probe");
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            if update.packet.state == ProtocolState::Play {
                answer_play_control(&client, name, &data).await;
                assert_ne!(
                    name, "kick_disconnect",
                    "server disconnected while waiting for ItemEntity destroy: {data}"
                );
            }
        }

        let removal_event = removal_event.expect("matching ItemEntity removal event was observed");
        assert_eq!(removal_event.entity_id, lifecycle_entity_id);
        assert_eq!(removal_event.stack.item_id, stone_id);
        assert_eq!(removal_event.stack.count, 2);
        assert_eq!(
            removal_event.cause,
            mcagent_core::player::inventory_runtime::ItemEntityRemovalCause::Undetermined
        );
        assert!(
            client
                .state()
                .entities()
                .store()
                .get(lifecycle_entity_id)
                .is_none(),
            "destroyed ItemEntity must not remain in the live entity snapshot"
        );
        assert_eq!(
            rcon_item_entity_total_count(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "minecraft:stone",
            )
            .await,
            Some(0),
            "RCON must confirm the destroyed ItemEntity no longer exists"
        );

        // The lectern is not a conventional container: place a real writable
        // book through the block's item-use path, then open its one-slot menu
        // with an empty hand. This exercises the authoritative server flow.
        client
            .send_packet(
                "close_window",
                &serde_json::json!({ "windowId": crafting_window_id }),
            )
            .await
            .expect("close the crafting table before opening Lectern");
        settle_live_screen_updates(&mut client, "crafting table closed before Lectern").await;

        let clear_before_lectern = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "clear mcai_click",
        )
        .await;
        assert!(
            !clear_before_lectern.to_ascii_lowercase().contains("error"),
            "RCON failed to clear inventory before Lectern probe: {clear_before_lectern}"
        );

        let set_lectern = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            &format!(
                "setblock {} {} {} minecraft:lectern[facing=north]",
                chest_position[0], chest_position[1], chest_position[2]
            ),
        )
        .await;
        assert!(
            !set_lectern.to_ascii_lowercase().contains("error"),
            "RCON failed to place Lectern: {set_lectern}"
        );

        let seed_lectern_book = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "item replace entity mcai_click weapon.mainhand with minecraft:writable_book[minecraft:writable_book_content={pages:['first page','second page']}] 1",
        )
        .await;
        assert!(
            !seed_lectern_book.to_ascii_lowercase().contains("error"),
            "RCON failed to seed writable book for Lectern: {seed_lectern_book}"
        );

        client
            .send_packet(
                "block_place",
                &serde_json::json!({
                    "hand": 0,
                    "location": {
                        "x": chest_position[0],
                        "z": chest_position[2],
                        "y": chest_position[1]
                    },
                    "direction": 4,
                    "cursorX": 0.0,
                    "cursorY": 0.5,
                    "cursorZ": 0.5,
                    "insideBlock": false,
                    "sequence": 10
                }),
            )
            .await
            .expect("place the writable book onto the Lectern");

        settle_live_screen_updates(&mut client, "writable book inserted into Lectern").await;
        let stored_lectern_book = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            &format!(
                "data get block {} {} {} Book",
                chest_position[0], chest_position[1], chest_position[2]
            ),
        )
        .await;
        assert!(
            stored_lectern_book.contains("minecraft:writable_book"),
            "Lectern block entity must contain the seeded writable book: {stored_lectern_book}"
        );

        client
            .send_packet(
                "block_place",
                &serde_json::json!({
                    "hand": 0,
                    "location": {
                        "x": chest_position[0],
                        "z": chest_position[2],
                        "y": chest_position[1]
                    },
                    "direction": 4,
                    "cursorX": 0.0,
                    "cursorY": 0.5,
                    "cursorZ": 0.5,
                    "insideBlock": false,
                    "sequence": 11
                }),
            )
            .await
            .expect("open the Lectern with an empty hand");

        let mut lectern_window_id = None;
        let mut lectern_content_synced = false;
        let lectern_open_deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        while lectern_window_id.is_none() || !lectern_content_synced {
            assert!(
                tokio::time::Instant::now() < lectern_open_deadline,
                "timed out waiting for server-opened Lectern: window={lectern_window_id:?}, synced={lectern_content_synced}"
            );
            let update = client
                .next_update()
                .await
                .expect("decode Lectern-open update")
                .expect("server connection remains open");
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            if update.packet.state == ProtocolState::Play {
                answer_play_control(&client, name, &data).await;
                assert_ne!(
                    name, "kick_disconnect",
                    "server disconnected while opening Lectern: {data}"
                );
                if name == "open_window" {
                    assert_eq!(
                        data["inventoryType"].as_i64(),
                        Some(17),
                        "Vanilla 1.21.1 LecternScreenHandler uses raw menu ID 17"
                    );
                    lectern_window_id = data["windowId"].as_i64().map(|id| id as u8);
                } else if name == "window_items"
                    && lectern_window_id == data["windowId"].as_i64().map(|id| id as u8)
                {
                    lectern_content_synced = true;
                }
            }
        }

        let lectern_window_id =
            lectern_window_id.expect("open_window supplied a Lectern sync ID");
        wait_for_lectern_page(&mut client, 0, "initial Lectern page property").await;
        let lectern_window = client
            .state()
            .inventory()
            .window(lectern_window_id)
            .expect("opened Lectern is present in InventoryRuntime");
        let writable_book_id = vanilla_item_id("writable_book").unwrap();
        assert_eq!(
            lectern_window.inventory_type_key.as_deref(),
            Some("minecraft:lectern")
        );
        assert_eq!(lectern_window.container.slots.len(), 1);
        assert_eq!(lectern_window.container.slots[0].item_id, writable_book_id);
        assert_eq!(lectern_window.container.slots[0].count, 1);
        assert!(!lectern_window.container.rules[0].can_insert);
        assert!(lectern_window.container.rules[0].can_take);
        assert_eq!(client.state().lectern_page().unwrap(), Some(0));

        // Vanilla quickMove for Lectern always returns EMPTY: a shift-click
        // on the only slot must leave the book in the Lectern.
        let lectern_quick_move = client
            .quick_move_inventory_slot(0)
            .await
            .expect("send Lectern's no-destination QUICK_MOVE");
        assert_eq!(lectern_quick_move.sync_id, lectern_window_id);
        assert!(lectern_quick_move.changed_slots.is_empty());
        settle_live_screen_updates(&mut client, "Lectern no-op QUICK_MOVE").await;
        let book_after_quick_move = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            &format!(
                "data get block {} {} {} Book",
                chest_position[0], chest_position[1], chest_position[2]
            ),
        )
        .await;
        assert!(
            book_after_quick_move.contains("minecraft:writable_book"),
            "Lectern QUICK_MOVE must not remove its book: {book_after_quick_move}"
        );

        client
            .click_lectern_button(LecternButton::NextPage)
            .await
            .expect("send Lectern next-page button");
        wait_for_lectern_page(&mut client, 1, "Lectern next page").await;

        client
            .click_lectern_button(LecternButton::PreviousPage)
            .await
            .expect("send Lectern previous-page button");
        wait_for_lectern_page(&mut client, 0, "Lectern previous page").await;

        client
            .click_lectern_button(LecternButton::JumpToPage(1))
            .await
            .expect("send Lectern jump-to-page button");
        wait_for_lectern_page(&mut client, 1, "Lectern jump to page one").await;

        client
            .click_lectern_button(LecternButton::TakeBook)
            .await
            .expect("send Lectern take-book button");
        settle_live_screen_updates(&mut client, "Lectern book taken").await;

        rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            &format!(
                "execute store success score mcai_lectern mcai_probe if block {} {} {} minecraft:lectern[has_book=false]",
                chest_position[0], chest_position[1], chest_position[2]
            ),
        )
        .await;
        let lectern_empty_state = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "scoreboard players get mcai_lectern mcai_probe",
        )
        .await;
        assert!(
            lectern_empty_state.contains(" has 1 "),
            "take-book button must clear Lectern has_book: {lectern_empty_state}"
        );
        let returned_book_count = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "clear mcai_click minecraft:writable_book 0",
        )
        .await;
        assert!(
            returned_book_count.contains("Found 1"),
            "taking the Lectern book must return it to player inventory: {returned_book_count}"
        );
        let clear_after_lectern = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "clear mcai_click",
        )
        .await;
        assert!(
            !clear_after_lectern.to_ascii_lowercase().contains("error"),
            "RCON failed to clear inventory after Lectern probe: {clear_after_lectern}"
        );
        settle_live_screen_updates(&mut client, "Lectern cleanup").await;

        // Exercise Beacon's dedicated payment slot, payment-item tag, three
        // synchronized properties, and Set Beacon Effect packet against Vanilla.
        client
            .send_packet(
                "close_window",
                &serde_json::json!({ "windowId": lectern_window_id }),
            )
            .await
            .expect("close Lectern before opening Beacon");
        settle_live_screen_updates(&mut client, "Lectern closed before Beacon").await;

        let clear_before_beacon = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "clear mcai_click",
        )
        .await;
        assert!(
            !clear_before_beacon.to_ascii_lowercase().contains("error"),
            "RCON failed to clear inventory before Beacon probe: {clear_before_beacon}"
        );

        let fill_beacon_base = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            &format!(
                "fill {} {} {} {} {} {} minecraft:iron_block",
                chest_position[0] - 1,
                chest_position[1] - 1,
                chest_position[2] - 1,
                chest_position[0] + 1,
                chest_position[1] - 1,
                chest_position[2] + 1
            ),
        )
        .await;
        assert!(
            !fill_beacon_base.to_ascii_lowercase().contains("error"),
            "RCON failed to construct the Beacon base: {fill_beacon_base}"
        );
        let set_beacon = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            &format!(
                "setblock {} {} {} minecraft:beacon",
                chest_position[0], chest_position[1], chest_position[2]
            ),
        )
        .await;
        assert!(
            !set_beacon.to_ascii_lowercase().contains("error"),
            "RCON failed to place Beacon: {set_beacon}"
        );

        // BeaconBlockEntity recomputes its pyramid level on its server tick.
        // Query the actual block-entity Levels field, rather than assuming the
        // first tick after setblock has already processed the full beam.
        let beacon_level_deadline = tokio::time::Instant::now() + Duration::from_secs(30);
        loop {
            rcon_command(
                &rcon_host,
                rcon_port,
                &rcon_password,
                &format!(
                    "execute store result score mcai_beacon mcai_probe run data get block {} {} {} Levels",
                    chest_position[0], chest_position[1], chest_position[2]
                ),
            )
            .await;
            let level = rcon_command(
                &rcon_host,
                rcon_port,
                &rcon_password,
                "scoreboard players get mcai_beacon mcai_probe",
            )
            .await;
            if level.contains(" has 1 ") {
                break;
            }
            assert!(
                tokio::time::Instant::now() < beacon_level_deadline,
                "Beacon pyramid did not reach level 1: {level}"
            );
            tokio::time::sleep(Duration::from_millis(250)).await;
        }

        let seed_beacon_payment = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "item replace entity mcai_click hotbar.0 with minecraft:emerald 1",
        )
        .await;
        assert!(
            !seed_beacon_payment.to_ascii_lowercase().contains("error"),
            "RCON failed to seed Beacon payment: {seed_beacon_payment}"
        );
        // Select an empty hand before right-clicking the Beacon to open it.
        client
            .select_hotbar_slot(1)
            .await
            .expect("select empty hotbar slot before Beacon interaction");
        client
            .send_packet(
                "block_place",
                &serde_json::json!({
                    "hand": 0,
                    "location": {
                        "x": chest_position[0],
                        "z": chest_position[2],
                        "y": chest_position[1]
                    },
                    "direction": 4,
                    "cursorX": 0.0,
                    "cursorY": 0.5,
                    "cursorZ": 0.5,
                    "insideBlock": false,
                    "sequence": 12
                }),
            )
            .await
            .expect("open the live Beacon with an empty hand");

        let mut beacon_window_id = None;
        let mut beacon_content_synced = false;
        let beacon_open_deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        while beacon_window_id.is_none() || !beacon_content_synced {
            assert!(
                tokio::time::Instant::now() < beacon_open_deadline,
                "timed out waiting for server-opened Beacon: window={beacon_window_id:?}, synced={beacon_content_synced}"
            );
            let update = client
                .next_update()
                .await
                .expect("decode Beacon-open update")
                .expect("server connection remains open");
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            if update.packet.state == ProtocolState::Play {
                answer_play_control(&client, name, &data).await;
                assert_ne!(
                    name, "kick_disconnect",
                    "server disconnected while opening Beacon: {data}"
                );
                if name == "open_window" {
                    assert_eq!(
                        data["inventoryType"].as_i64(),
                        Some(9),
                        "Vanilla 1.21.1 BeaconScreenHandler uses raw menu ID 9"
                    );
                    beacon_window_id = data["windowId"].as_i64().map(|id| id as u8);
                } else if name == "window_items"
                    && beacon_window_id == data["windowId"].as_i64().map(|id| id as u8)
                {
                    beacon_content_synced = true;
                }
            }
        }

        let beacon_window_id = beacon_window_id.expect("open_window supplied a Beacon sync ID");
        let beacon_window = client
            .state()
            .inventory()
            .window(beacon_window_id)
            .expect("opened Beacon is present in InventoryRuntime");
        let emerald_id = vanilla_item_id("emerald").unwrap();
        assert_eq!(
            beacon_window.inventory_type_key.as_deref(),
            Some("minecraft:beacon")
        );
        assert_eq!(beacon_window.container.slots.len(), 37);
        assert_eq!(beacon_window.container.rules[0].max_count, 1);
        assert!(beacon_window.container.rules[0].can_insert);
        assert_eq!(
            beacon_window.container.slots[28].item_id,
            emerald_id,
            "hotbar.0 payment item must be mapped to Beacon menu slot 28"
        );
        assert_eq!(beacon_window.container.slots[28].count, 1);
        wait_for_beacon_properties(&mut client, 1, None, None, "initial Beacon properties").await;

        let beacon_payment_move = client
            .quick_move_inventory_slot(28)
            .await
            .expect("quick-move one valid payment item into Beacon");
        assert_eq!(beacon_payment_move.sync_id, beacon_window_id);
        assert!(beacon_payment_move.changed_slots.iter().any(|entry| {
            entry.slot == 0 && entry.stack.item_id == emerald_id && entry.stack.count == 1
        }));
        assert!(beacon_payment_move
            .changed_slots
            .iter()
            .any(|entry| entry.slot == 28 && entry.stack.is_empty()));
        wait_for_crafting_window_slots(
            &mut client,
            beacon_window_id,
            None,
            &[(0, emerald_id, 1)],
            &[28],
            "authoritative Beacon payment-slot insertion",
        )
        .await;

        let speed_id = BeaconEffect::Speed.vanilla_1_21_1_registry_id();
        client
            .set_beacon_effects(BeaconEffect::Speed, None)
            .await
            .expect("send the Beacon primary Speed selection");
        wait_for_beacon_properties(
            &mut client,
            1,
            Some(speed_id),
            None,
            "server-selected Beacon Speed effect",
        )
        .await;
        wait_for_crafting_window_slots(
            &mut client,
            beacon_window_id,
            None,
            &[],
            &[0, 28],
            "server-consumed Beacon payment item",
        )
        .await;

        let beacon_primary = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            &format!(
                "data get block {} {} {} primary_effect",
                chest_position[0], chest_position[1], chest_position[2]
            ),
        )
        .await;
        assert!(
            beacon_primary.contains("minecraft:speed"),
            "Beacon block entity must store the selected primary effect: {beacon_primary}"
        );

        // Extend the same Beacon from level 1 to level 4. Vanilla requires
        // 9x9, 7x7, 5x5 and 3x3 mineral layers from bottom to top.
        client
            .send_packet(
                "close_window",
                &serde_json::json!({ "windowId": beacon_window_id }),
            )
            .await
            .expect("close level-1 Beacon before extending its pyramid");
        settle_live_screen_updates(&mut client, "level-1 Beacon closed before pyramid upgrade").await;

        for (radius, y_offset) in [(4, -4), (3, -3), (2, -2)] {
            let command = format!(
                "fill {} {} {} {} {} {} minecraft:iron_block",
                chest_position[0] - radius,
                chest_position[1] + y_offset,
                chest_position[2] - radius,
                chest_position[0] + radius,
                chest_position[1] + y_offset,
                chest_position[2] + radius
            );
            let result = rcon_command(&rcon_host, rcon_port, &rcon_password, &command).await;
            assert!(
                !result.to_ascii_lowercase().contains("error"),
                "RCON failed to add Beacon pyramid layer radius={radius}: {result}"
            );
        }
        wait_for_beacon_level(
            &rcon_host,
            rcon_port,
            &rcon_password,
            chest_position,
            4,
            "four-layer Beacon pyramid",
        )
        .await;

        let seed_level4_payment = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "item replace entity mcai_click hotbar.0 with minecraft:emerald 1",
        )
        .await;
        assert!(
            !seed_level4_payment.to_ascii_lowercase().contains("error"),
            "RCON failed to seed level-4 Beacon payment: {seed_level4_payment}"
        );
        client
            .select_hotbar_slot(1)
            .await
            .expect("select empty hand before reopening level-4 Beacon");
        client
            .send_packet(
                "block_place",
                &serde_json::json!({
                    "hand": 0,
                    "location": {
                        "x": chest_position[0],
                        "z": chest_position[2],
                        "y": chest_position[1]
                    },
                    "direction": 4,
                    "cursorX": 0.0,
                    "cursorY": 0.5,
                    "cursorZ": 0.5,
                    "insideBlock": false,
                    "sequence": 13
                }),
            )
            .await
            .expect("reopen the upgraded level-4 Beacon");

        let mut level4_window_id = None;
        let mut level4_content_synced = false;
        let level4_open_deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        while level4_window_id.is_none() || !level4_content_synced {
            assert!(
                tokio::time::Instant::now() < level4_open_deadline,
                "timed out reopening level-4 Beacon: window={level4_window_id:?}, synced={level4_content_synced}"
            );
            let update = client
                .next_update()
                .await
                .expect("decode level-4 Beacon-open update")
                .expect("server connection remains open");
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            if update.packet.state == ProtocolState::Play {
                answer_play_control(&client, name, &data).await;
                assert_ne!(
                    name, "kick_disconnect",
                    "server disconnected while reopening level-4 Beacon: {data}"
                );
                if name == "open_window" {
                    assert_eq!(
                        data["inventoryType"].as_i64(),
                        Some(9),
                        "reopened Beacon must use raw menu ID 9"
                    );
                    level4_window_id = data["windowId"].as_i64().map(|id| id as u8);
                } else if name == "window_items"
                    && level4_window_id == data["windowId"].as_i64().map(|id| id as u8)
                {
                    level4_content_synced = true;
                }
            }
        }

        let level4_window_id =
            level4_window_id.expect("open_window supplied the level-4 Beacon sync ID");
        wait_for_beacon_properties(
            &mut client,
            4,
            Some(speed_id),
            None,
            "level-4 Beacon retains its primary Speed effect",
        )
        .await;
        let level4_window = client
            .state()
            .inventory()
            .window(level4_window_id)
            .expect("reopened level-4 Beacon is present in InventoryRuntime");
        assert_eq!(level4_window.container.slots.len(), 37);
        assert_eq!(
            level4_window.container.slots[28].item_id,
            emerald_id,
            "reseeded emerald must map to level-4 Beacon hotbar menu slot 28"
        );
        assert_eq!(level4_window.container.slots[28].count, 1);

        let level4_payment_move = client
            .quick_move_inventory_slot(28)
            .await
            .expect("quick-move one payment item into level-4 Beacon");
        assert_eq!(level4_payment_move.sync_id, level4_window_id);
        assert!(level4_payment_move.changed_slots.iter().any(|entry| {
            entry.slot == 0 && entry.stack.item_id == emerald_id && entry.stack.count == 1
        }));
        assert!(level4_payment_move.changed_slots.iter().any(|entry| {
            entry.slot == 28 && entry.stack.is_empty()
        }));
        wait_for_crafting_window_slots(
            &mut client,
            level4_window_id,
            None,
            &[(0, emerald_id, 1)],
            &[28],
            "authoritative level-4 Beacon payment insertion",
        )
        .await;

        client
            .set_beacon_effects(BeaconEffect::Speed, Some(BeaconEffect::Speed))
            .await
            .expect("send level-4 Beacon primary Speed and secondary Speed II");
        wait_for_beacon_properties(
            &mut client,
            4,
            Some(speed_id),
            Some(speed_id),
            "server-upgraded Beacon Speed II secondary effect",
        )
        .await;
        wait_for_crafting_window_slots(
            &mut client,
            level4_window_id,
            None,
            &[],
            &[0, 28],
            "authoritative level-4 Beacon payment consumption",
        )
        .await;

        let level4_primary = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            &format!(
                "data get block {} {} {} primary_effect",
                chest_position[0], chest_position[1], chest_position[2]
            ),
        )
        .await;
        let level4_secondary = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            &format!(
                "data get block {} {} {} secondary_effect",
                chest_position[0], chest_position[1], chest_position[2]
            ),
        )
        .await;
        assert!(
            level4_primary.contains("minecraft:speed"),
            "level-4 Beacon must retain primary Speed: {level4_primary}"
        );
        assert!(
            level4_secondary.contains("minecraft:speed"),
            "level-4 Beacon must store primary-equal secondary Speed II: {level4_secondary}"
        );

        client
            .send_packet(
                "close_window",
                &serde_json::json!({ "windowId": level4_window_id }),
            )
            .await
            .expect("close level-4 Beacon after secondary effect selection");
        settle_live_screen_updates(&mut client, "level-4 Beacon closed after Speed II selection").await;

        let clear_after_beacon = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "clear mcai_click",
        )
        .await;
        assert!(
            !clear_after_beacon.to_ascii_lowercase().contains("error"),
            "RCON failed to clear inventory after level-4 Beacon probe: {clear_after_beacon}"
        );

        // Exercise the specialized 3x3 Crafter screen handler against Vanilla
        // 1.21.1. The initial property values gate the grid slot rules, and
        // slot toggles are server-authoritative Set Slot State packets.
        const CRAFTER_SEQUENCE: i32 = 14;
        let set_crafter = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            &format!(
                "setblock {} {} {} minecraft:crafter",
                chest_position[0], chest_position[1], chest_position[2]
            ),
        )
        .await;
        assert!(
            !set_crafter.to_ascii_lowercase().contains("error"),
            "RCON failed to place Crafter: {set_crafter}"
        );

        client
            .send_packet(
                "block_place",
                &serde_json::json!({
                    "hand": 0,
                    "location": {
                        "x": chest_position[0],
                        "z": chest_position[2],
                        "y": chest_position[1]
                    },
                    "direction": 4,
                    "cursorX": 0.0,
                    "cursorY": 0.5,
                    "cursorZ": 0.5,
                    "insideBlock": false,
                    "sequence": CRAFTER_SEQUENCE
                }),
            )
            .await
            .expect("interact with the live Crafter block");

        let mut crafter_window_id = None;
        let mut crafter_content_synced = false;
        let crafter_open_deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        while crafter_window_id.is_none() || !crafter_content_synced {
            assert!(
                tokio::time::Instant::now() < crafter_open_deadline,
                "timed out waiting for server-opened Crafter: window={crafter_window_id:?}, synced={crafter_content_synced}"
            );
            let update = client
                .next_update()
                .await
                .expect("decode Crafter-open update")
                .expect("server connection remains open");
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            if update.packet.state == ProtocolState::Play {
                answer_play_control(&client, name, &data).await;
                assert_ne!(
                    name, "kick_disconnect",
                    "server disconnected while opening Crafter: {data}"
                );
                if name == "open_window" {
                    assert_eq!(
                        data["inventoryType"].as_i64(),
                        Some(7),
                        "Vanilla 1.21.1 CrafterScreenHandler uses raw menu ID 7"
                    );
                    crafter_window_id = data["windowId"].as_i64().map(|id| id as u8);
                } else if name == "window_items"
                    && crafter_window_id == data["windowId"].as_i64().map(|id| id as u8)
                {
                    crafter_content_synced = true;
                }
            }
        }

        let crafter_window_id =
            crafter_window_id.expect("open_window supplied a Crafter sync ID");
        wait_for_crafter_properties(&mut client, "all ten initial Crafter properties").await;
        let crafter_window = client
            .state()
            .inventory()
            .window(crafter_window_id)
            .expect("opened Crafter is present in InventoryRuntime");
        assert_eq!(
            crafter_window.inventory_type_key.as_deref(),
            Some("minecraft:crafter_3x3")
        );
        assert_eq!(crafter_window.container.slots.len(), 46);
        assert_eq!(
            crafter_window
                .container
                .rules
                .iter()
                .take(9)
                .filter(|rule| rule.can_insert)
                .count(),
            9,
            "the default Crafter grid starts with all nine slots enabled"
        );
        assert!(!crafter_window.container.rules[45].can_take);
        assert!(crafter_window.container.rules[45].can_quick_move);
        assert!(!crafter_window.container.rules[45].can_insert);
        assert_eq!(
            client.state().crafter_properties().unwrap(),
            Some(mcagent_core::client::CrafterProperties {
                enabled_slots: [true; 9],
                triggered: false
            })
        );

        let invalid_crafter_slot = client.set_crafter_slot_enabled(9, false).await;
        assert!(
            invalid_crafter_slot.is_err(),
            "Crafter slot indices outside 0..=8 must be rejected locally"
        );

        client
            .set_crafter_slot_enabled(0, false)
            .await
            .expect("disable empty Crafter input slot zero");
        wait_for_crafter_slot_disabled(
            &mut client,
            0,
            true,
            "server disabling Crafter input slot zero",
        )
        .await;
        assert!(
            !client
                .state()
                .inventory()
                .window(crafter_window_id)
                .unwrap()
                .container
                .rules[0]
                .can_insert,
            "disabled input property must close the local insertion rule"
        );

        let stone_id = vanilla_item_id("stone").unwrap();
        let seed_crafter_stone = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "item replace entity mcai_click hotbar.0 with minecraft:stone 1",
        )
        .await;
        assert!(
            !seed_crafter_stone.to_ascii_lowercase().contains("error"),
            "RCON failed to seed Crafter input item: {seed_crafter_stone}"
        );
        wait_for_crafting_window_slots(
            &mut client,
            crafter_window_id,
            None,
            &[(36, stone_id, 1)],
            &[],
            "authoritative Crafter hotbar item seed",
        )
        .await;

        // The first grid slot is disabled. Vanilla QUICK_MOVE checks empty
        // input slots in ascending order and therefore inserts into slot 1.
        let crafter_input_move = client
            .quick_move_inventory_slot(36)
            .await
            .expect("quick-move Stone into the first enabled Crafter input");
        assert_eq!(crafter_input_move.sync_id, crafter_window_id);
        assert!(crafter_input_move.changed_slots.iter().any(|entry| {
            entry.slot == 1 && entry.stack.item_id == stone_id && entry.stack.count == 1
        }));
        assert!(
            crafter_input_move
                .changed_slots
                .iter()
                .any(|entry| entry.slot == 36 && entry.stack.is_empty())
        );
        wait_for_crafting_window_slots(
            &mut client,
            crafter_window_id,
            None,
            &[(1, stone_id, 1)],
            &[0, 36],
            "authoritative Crafter input routing past disabled slot zero",
        )
        .await;

        // Input-slot QUICK_MOVE returns items to the player tail in reverse
        // order, so the first empty destination is the last hotbar slot.
        let crafter_return_move = client
            .quick_move_inventory_slot(1)
            .await
            .expect("quick-move Crafter input back to player inventory");
        assert_eq!(crafter_return_move.sync_id, crafter_window_id);
        assert!(crafter_return_move.changed_slots.iter().any(|entry| {
            entry.slot == 44 && entry.stack.item_id == stone_id && entry.stack.count == 1
        }));
        assert!(
            crafter_return_move
                .changed_slots
                .iter()
                .any(|entry| entry.slot == 1 && entry.stack.is_empty())
        );
        wait_for_crafting_window_slots(
            &mut client,
            crafter_window_id,
            None,
            &[(44, stone_id, 1)],
            &[0, 1],
            "authoritative Crafter input return to last hotbar slot",
        )
        .await;

        client
            .set_crafter_slot_enabled(0, true)
            .await
            .expect("re-enable empty Crafter input slot zero");
        wait_for_crafter_slot_disabled(
            &mut client,
            0,
            false,
            "server re-enabling Crafter input slot zero",
        )
        .await;
        assert!(
            client
                .state()
                .inventory()
                .window(crafter_window_id)
                .unwrap()
                .container
                .rules[0]
                .can_insert,
            "enabled input property must reopen the local insertion rule"
        );

        // A single Oak Planks recipe produces an Oak Button preview. Vanilla
        // QUICK_MOVE from result slot 45 is permitted even though normal pickup
        // is forbidden; the preview stack is routed back into the input grid.
        let oak_planks_id = vanilla_item_id("oak_planks").unwrap();
        let oak_button_id = vanilla_item_id("oak_button").unwrap();
        let seed_crafter_recipe = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "item replace entity mcai_click hotbar.8 with minecraft:oak_planks 1",
        )
        .await;
        assert!(
            !seed_crafter_recipe.to_ascii_lowercase().contains("error"),
            "RCON failed to seed Crafter recipe input: {seed_crafter_recipe}"
        );
        wait_for_crafting_window_slots(
            &mut client,
            crafter_window_id,
            None,
            &[(44, oak_planks_id, 1)],
            &[],
            "authoritative Oak Planks recipe input seed",
        )
        .await;

        let oak_planks_move = client
            .quick_move_inventory_slot(44)
            .await
            .expect("quick-move Oak Planks into Crafter input slot zero");
        assert_eq!(oak_planks_move.sync_id, crafter_window_id);
        assert!(oak_planks_move.changed_slots.iter().any(|entry| {
            entry.slot == 0 && entry.stack.item_id == oak_planks_id && entry.stack.count == 1
        }));
        wait_for_crafting_window_slots(
            &mut client,
            crafter_window_id,
            None,
            &[(0, oak_planks_id, 1), (45, oak_button_id, 1)],
            &[44],
            "server-generated Oak Button result preview",
        )
        .await;

        let preview_quick_move = client
            .quick_move_inventory_slot(45)
            .await
            .expect("quick-move non-takeable Crafter preview into input grid");
        assert_eq!(preview_quick_move.sync_id, crafter_window_id);
        assert!(preview_quick_move.changed_slots.iter().any(|entry| {
            entry.slot == 1 && entry.stack.item_id == oak_button_id && entry.stack.count == 1
        }));
        assert!(
            preview_quick_move
                .changed_slots
                .iter()
                .any(|entry| entry.slot == 45 && entry.stack.is_empty()),
            "the preview source must be consumed by vanilla QUICK_MOVE"
        );
        wait_for_crafting_window_slots(
            &mut client,
            crafter_window_id,
            None,
            &[(0, oak_planks_id, 1), (1, oak_button_id, 1)],
            &[45],
            "authoritative Crafter preview QUICK_MOVE into input slot one",
        )
        .await;

        client
            .send_packet(
                "close_window",
                &serde_json::json!({ "windowId": crafter_window_id }),
            )
            .await
            .expect("close Crafter after live interaction probe");
        settle_live_screen_updates(&mut client, "Crafter closed after live probe").await;

        let remove_crafter = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            &format!(
                "setblock {} {} {} minecraft:air",
                chest_position[0], chest_position[1], chest_position[2]
            ),
        )
        .await;
        assert!(
            !remove_crafter.to_ascii_lowercase().contains("error"),
            "RCON failed to remove Crafter after probe: {remove_crafter}"
        );
        let clear_after_crafter = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "clear mcai_click",
        )
        .await;
        assert!(
            !clear_after_crafter.to_ascii_lowercase().contains("error"),
            "RCON failed to clear inventory after Crafter probe: {clear_after_crafter}"
        );

        // Exercise Vanilla's survival instant-break path with a torch. A
        // zero-hardness block breaks during attackBlock: the client sends only
        // START_DESTROY_BLOCK, not a synthetic STOP packet.
        client
            .select_hotbar_slot(0)
            .await
            .expect("synchronize the selected hotbar slot before mining");

        let set_mining_target = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            &format!(
                "setblock {} {} {} minecraft:torch",
                chest_position[0], chest_position[1], chest_position[2]
            ),
        )
        .await;
        let set_mining_target_lower = set_mining_target.to_ascii_lowercase();
        assert!(
            set_mining_target_lower.contains("changed the block")
                || set_mining_target_lower.contains("block placed"),
            "RCON did not confirm placing the mining target: {set_mining_target}"
        );
        let mining_position =
            BlockPos::new(chest_position[0], chest_position[1], chest_position[2]);
        let mining_world_position = BlockPosition::new(
            mining_position.x,
            mining_position.y,
            mining_position.z,
        );

        // Wait for the authoritative block_change to reach the client's
        // loaded WorldState. RCON confirms server placement independently;
        // this loop confirms the high-level API sees the same live block.
        let block_sync_deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        let mining_state_id = loop {
            if let Some(state_id) = client
                .state()
                .world()
                .block_state(mining_world_position)
                .expect("read mining target from loaded WorldState")
                && vanilla_block_is_air(state_id) == Some(false)
                && vanilla_block_hardness(state_id) == Some(0.0)
            {
                break state_id;
            }

            assert!(
                tokio::time::Instant::now() < block_sync_deadline,
                "timed out waiting for authoritative torch block state in ClientWorld"
            );
            let remaining = block_sync_deadline
                .saturating_duration_since(tokio::time::Instant::now());
            let update = tokio::time::timeout(remaining, client.next_update())
                .await
                .expect("timed out waiting for torch block state packet")
                .expect("decode torch block state packet")
                .expect("server connection remains open while synchronizing torch");
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            if update.packet.state == ProtocolState::Play {
                answer_play_control(&client, name, &data).await;
                assert_ne!(
                    name, "kick_disconnect",
                    "server disconnected while synchronizing torch target: {data}"
                );
            }
        };

        assert_eq!(vanilla_block_is_air(mining_state_id), Some(false));
        assert_eq!(vanilla_block_hardness(mining_state_id), Some(0.0));
        assert!(
            client.state().inventory().player_inventory_synced(),
            "high-level mining requires a complete server-authoritative player inventory sync"
        );

        // This directly exercises the new Runtime adapter: world state, held
        // hotbar stack, player attributes/effects, block registry mapping,
        // requiresTool metadata and ground state are all taken from the live
        // protocol session rather than hand-supplied break-delta inputs.
        let context = client
            .mining_break_context(mining_position, false)
            .expect("build mining context from synchronized live client state");
        assert_eq!(context.hardness, 0.0);
        assert!(context.calculate_delta().unwrap().is_infinite());
        assert!(
            context.calculate_delta().unwrap().is_sign_positive(),
            "zero-hardness survival mining must produce positive infinity"
        );

        let mining = client
            .start_mining_block_vanilla(
                mining_position,
                Face::West,
                MiningMode::Survival,
                false,
            )
            .await
            .expect("send survival mining through the high-level Runtime API");
        assert!(mining.completed);
        assert_eq!(mining.local_break, Some(mining_position));
        assert_eq!(mining.packets.len(), 1);
        assert_eq!(
            mining.packets[0].status,
            mcagent_core::player::interaction::DigStatus::Start
        );
        assert_eq!(mining.packets[0].sequence, 1);

        rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "scoreboard objectives add mcai_mining dummy",
        )
        .await;
        rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "scoreboard players set #state mcai_mining 0",
        )
        .await;
        rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            &format!(
                "execute if block {} {} {} minecraft:air run scoreboard players set #state mcai_mining 1",
                chest_position[0], chest_position[1], chest_position[2]
            ),
        )
        .await;
        let mined_state = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "scoreboard players get #state mcai_mining",
        )
        .await;
        assert!(
            mined_state.contains("has 1"),
            "Vanilla server did not confirm survival mining changed the target to air: {mined_state}"
        );
        rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "scoreboard objectives remove mcai_mining",
        )
        .await;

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

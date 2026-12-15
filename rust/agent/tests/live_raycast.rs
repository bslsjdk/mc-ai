use std::{env, time::Duration};

use mcagent_agent::AgentSession;
use mcagent_core::{
    player::{
        interaction::{BlockPos, Face, Hand},
        state::GameMode,
    },
    protocol::schema::ProtocolState,
    world::{shulker::VANILLA_1_21_1_SHULKER_BLOCK_ENTITY_TYPE_ID, state::BlockPosition},
};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    time::{Instant, timeout_at},
};

const USERNAME: &str = "mcai_raycast";
const PLAYER_UUID: &str = "00000000-0000-0000-0000-000000000043";
const TARGET: BlockPosition = BlockPosition::new(0, 65, 4);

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

async fn rcon_send(stream: &mut TcpStream, request_id: i32, packet_type: i32, payload: &str) {
    let mut packet = Vec::with_capacity(payload.len() + 14);
    packet.extend_from_slice(&((8 + payload.len() + 2) as i32).to_le_bytes());
    packet.extend_from_slice(&request_id.to_le_bytes());
    packet.extend_from_slice(&packet_type.to_le_bytes());
    packet.extend_from_slice(payload.as_bytes());
    packet.extend_from_slice(&[0, 0]);
    stream.write_all(&packet).await.expect("write RCON packet");
}

async fn rcon_command(host: &str, port: u16, password: &str, command: &str) -> String {
    let mut stream = timeout_at(
        Instant::now() + Duration::from_secs(5),
        TcpStream::connect((host, port)),
    )
    .await
    .expect("RCON connection timed out")
    .expect("connect RCON");

    rcon_send(&mut stream, 1, 3, password).await;
    let auth = timeout_at(
        Instant::now() + Duration::from_secs(5),
        rcon_read(&mut stream),
    )
    .await
    .expect("RCON authentication timed out");
    assert_eq!(auth.0, 1);
    assert_eq!(auth.1, 2);
    assert_ne!(auth.0, -1, "RCON authentication rejected");

    rcon_send(&mut stream, 2, 2, command).await;
    let response = timeout_at(
        Instant::now() + Duration::from_secs(5),
        rcon_read(&mut stream),
    )
    .await
    .expect("RCON command timed out");
    assert_eq!(response.0, 2);
    assert_eq!(response.1, 0);
    response.2
}

async fn ensure_sneak_time_objective(host: &str, port: u16, password: &str) {
    let mut create_response = String::new();
    let mut list_response = String::new();

    for _ in 0..3 {
        create_response = rcon_command(
            host,
            port,
            password,
            "scoreboard objectives add mcai_sneak_time minecraft.custom:minecraft.sneak_time",
        )
        .await;
        if create_response.contains("Created new objective") {
            return;
        }

        list_response = rcon_command(host, port, password, "scoreboard objectives list").await;
        if list_response.contains("mcai_sneak_time") {
            return;
        }

        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    panic!(
        "failed to ensure authoritative sneak_time objective; last create response: {create_response:?}; last objective list: {list_response:?}"
    );
}

async fn scoreboard_sneak_time(host: &str, port: u16, password: &str, username: &str) -> i32 {
    // The objective is created by RCON at the start of the probe and the score
    // entry only exists once the player has actually crouched, so the very
    // first query can come back empty. Retry briefly instead of panicking on
    // a transient empty RCON payload.
    for attempt in 0..20 {
        let output = rcon_command(
            host,
            port,
            password,
            &format!("scoreboard players get {username} mcai_sneak_time"),
        )
        .await;
        // Vanilla does not create a score entry until this statistic has increased.
        if output.contains("none is set") {
            return 0;
        }
        if let Some(score) = output
            .split_whitespace()
            .find_map(|part| part.parse::<i32>().ok())
        {
            return score;
        }
        if attempt == 19 {
            panic!("failed to read authoritative sneak_time score: {output}");
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    0
}

async fn wait_for_sneak_time_increase(
    host: &str,
    port: u16,
    password: &str,
    username: &str,
    previous: i32,
) -> i32 {
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut last = previous;
    while Instant::now() < deadline {
        last = scoreboard_sneak_time(host, port, password, username).await;
        if last > previous {
            return last;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!(
        "Vanilla sneak_time did not increase after start_sneaking; previous={previous}, last={last}"
    );
}

async fn wait_for_sneak_time_stable(
    host: &str,
    port: u16,
    password: &str,
    username: &str,
    initial: i32,
) -> i32 {
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut last = initial;
    let mut stable_since = Instant::now();
    while Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let current = scoreboard_sneak_time(host, port, password, username).await;
        if current != last {
            last = current;
            stable_since = Instant::now();
        } else if stable_since.elapsed() >= Duration::from_millis(750) {
            return current;
        }
    }
    panic!("Vanilla sneak_time did not settle after stop_sneaking; last={last}");
}

async fn answer_control(session: &AgentSession, state: ProtocolState, name: &str, data: &Value) {
    match (state, name) {
        (ProtocolState::Login, "success") => {
            session
                .runtime()
                .send_packet(
                    "settings",
                    &json!({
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
        (ProtocolState::Login, "login_plugin_request") => {
            let message_id = data["messageId"].as_i64().expect("plugin message ID");
            session
                .runtime()
                .send_packet(
                    "login_plugin_response",
                    &json!({ "messageId": message_id, "data": null }),
                )
                .await
                .expect("decline unsupported login plugin request");
        }
        (
            ProtocolState::Login | ProtocolState::Configuration | ProtocolState::Play,
            "cookie_request",
        ) => {
            let key = data["cookie"].as_str().expect("cookie key");
            session
                .runtime()
                .send_packet("cookie_response", &json!({ "key": key, "value": null }))
                .await
                .expect("reply to cookie request");
        }
        (ProtocolState::Configuration, "select_known_packs") => {
            session
                .runtime()
                .send_packet("select_known_packs", &json!({ "packs": [] }))
                .await
                .expect("reply with empty known-pack intersection");
        }
        (ProtocolState::Play, "chunk_batch_finished") => {
            // Vanilla acknowledges each completed chunk batch before the
            // server streams the next one. Without this reply the first batch
            // is a hard barrier and distant loaded-world queries stay unknown.
            session
                .runtime()
                .send_packet("chunk_batch_received", &json!({ "chunksPerTick": 7.0 }))
                .await
                .expect("acknowledge completed chunk batch");
        }
        (ProtocolState::Configuration | ProtocolState::Play, "keep_alive") => {
            session
                .runtime()
                .send_packet("keep_alive", &json!({ "keepAliveId": data["keepAliveId"] }))
                .await
                .expect("reply to keep-alive");
        }
        (ProtocolState::Configuration | ProtocolState::Play, "ping") => {
            session
                .runtime()
                .send_packet("pong", &json!({ "id": data["id"] }))
                .await
                .expect("reply to ping");
        }
        (ProtocolState::Configuration, "add_resource_pack") => {
            session
                .runtime()
                .send_packet(
                    "resource_pack_receive",
                    &json!({ "uuid": data["uuid"], "result": 1 }),
                )
                .await
                .expect("decline optional server resource pack");
        }
        (_, "disconnect" | "kick_disconnect") => {
            panic!("server disconnected raycast probe: {data}");
        }
        _ => {}
    }
}

async fn next_update(
    session: &mut AgentSession,
    deadline: Instant,
) -> mcagent_core::runtime::ClientPacketUpdate {
    timeout_at(deadline, session.next_update())
        .await
        .expect("timed out waiting for live server packet")
        .expect("decode and apply live server packet")
        .expect("server keeps AgentSession connection open")
}

async fn drain_updates_for_settle_window(session: &mut AgentSession, settle_for: Duration) {
    // Use a fixed deadline rather than waiting for a quiet socket. Time updates
    // and unrelated entity packets can arrive continuously in a live world;
    // they must not make this test's settling phase unbounded. Any packets
    // received during this bounded interval are still applied in order.
    let deadline = Instant::now() + settle_for;
    loop {
        match timeout_at(deadline, session.next_update()).await {
            Err(_) => return,
            Ok(Ok(Some(update))) => {
                let name = update.packet.name.as_deref().unwrap_or("<unknown>");
                let data = update.packet.data.as_ref().cloned().unwrap_or_default();
                answer_control(session, update.packet.state, name, &data).await;
            }
            Ok(Ok(None)) => {
                panic!("server closed the AgentSession during inventory click settling")
            }
            Ok(Err(error)) => panic!("failed to decode inventory click update: {error:?}"),
        }
    }
}

async fn wait_for_inventory_actions(
    session: &mut AgentSession,
    action_ids: &[u64],
    deadline: Instant,
) -> Vec<Value> {
    let mut events = Vec::new();
    loop {
        let status = session.inventory_status();
        if let Some(observed) = status["action_events"].as_array() {
            for event in observed {
                let Some(action_id) = event["action_id"].as_u64() else {
                    continue;
                };
                if action_ids.contains(&action_id)
                    && !events
                        .iter()
                        .any(|existing: &Value| existing["action_id"].as_u64() == Some(action_id))
                {
                    events.push(event.clone());
                }
            }
        }
        if events.len() == action_ids.len() {
            return events;
        }

        assert!(
            Instant::now() < deadline,
            "timed out waiting for inventory action events; expected={action_ids:?}, observed={events:?}, pending={:?}",
            session.runtime().pending_inventory_action_ids()
        );

        // Poll in short slices so the normal network reader keeps handling
        // keep-alives while take_inventory_action_events() advances deadlines.
        // Tokio TcpStream::read is cancellation-safe, so an idle slice does
        // not discard a partially received frame.
        let poll_deadline = Instant::now() + Duration::from_millis(100);
        match timeout_at(poll_deadline, session.next_update()).await {
            Err(_) => {}
            Ok(Ok(Some(update))) => {
                let name = update.packet.name.as_deref().unwrap_or("<unknown>");
                let data = update.packet.data.as_ref().cloned().unwrap_or_default();
                answer_control(session, update.packet.state, name, &data).await;
            }
            Ok(Ok(None)) => {
                panic!("server closed the AgentSession while awaiting inventory reconciliation")
            }
            Ok(Err(error)) => panic!("failed to decode inventory reconciliation update: {error:?}"),
        }
    }
}

fn rcon_slot_for_open_window(window_slot: usize, window_slot_count: usize) -> Option<String> {
    // A Crafter menu has nine input slots (0..=8), followed by the
    // player's 27 main-inventory slots, nine hotbar slots and offhand.
    // The window therefore has 46 slots: 9 + 27 + 9 + 1.
    // The final offhand slot is not part of the RCON inventory/hotbar ranges.
    let player_tail_start = window_slot_count.checked_sub(37)?;
    let offset = window_slot.checked_sub(player_tail_start)?;
    match offset {
        0..=26 => Some(format!("inventory.{offset}")),
        27..=35 => Some(format!("hotbar.{}", offset - 27)),
        _ => None,
    }
}

async fn rcon_item_slot_matches(
    host: &str,
    port: u16,
    password: &str,
    username: &str,
    holder: &str,
    slot: &str,
    item_predicate: &str,
) -> bool {
    let store = format!(
        "execute store success score {holder} mcai_pickup if items entity {username} {slot} {item_predicate}"
    );
    rcon_command(host, port, password, &store).await;
    let output = rcon_command(
        host,
        port,
        password,
        &format!("scoreboard players get {holder} mcai_pickup"),
    )
    .await;
    assert!(
        output.contains(" has 0 ") || output.contains(" has 1 "),
        "RCON item probe returned an unexpected value for {username} {slot} {item_predicate}: {output:?}"
    );
    output.contains(" has 1 ")
}

async fn rcon_block_item_slot_matches(
    host: &str,
    port: u16,
    password: &str,
    holder: &str,
    position: BlockPos,
    slot: &str,
    item_predicate: &str,
) -> bool {
    let store = format!(
        "execute store success score {holder} mcai_pickup if items block {} {} {} {slot} {item_predicate}",
        position.x, position.y, position.z
    );
    rcon_command(host, port, password, &store).await;
    let output = rcon_command(
        host,
        port,
        password,
        &format!("scoreboard players get {holder} mcai_pickup"),
    )
    .await;
    assert!(
        output.contains(" has 0 ") || output.contains(" has 1 "),
        "RCON block-slot probe returned an unexpected value at {:?} {slot} {item_predicate}: {output:?}",
        position
    );
    output.contains(" has 1 ")
}

async fn wait_for_login_and_inventory(session: &mut AgentSession) {
    let deadline = Instant::now() + Duration::from_secs(90);
    let mut joined = false;
    loop {
        let runtime = session.runtime();
        if joined
            && runtime.has_authoritative_position()
            && runtime.state().inventory().player_inventory_synced()
            && runtime.state().player().game_mode() == Some(GameMode::Creative)
        {
            return;
        }

        let update = next_update(session, deadline).await;
        let name = update.packet.name.as_deref().unwrap_or("<unknown>");
        let data = update.packet.data.as_ref().cloned().unwrap_or_default();
        if update.packet.state == ProtocolState::Play && name == "login" {
            joined = true;
        }
        answer_control(session, update.packet.state, name, &data).await;
    }
}

fn target_state(session: &AgentSession) -> Option<i32> {
    session
        .runtime()
        .state()
        .world()
        .block_state(TARGET)
        .ok()
        .flatten()
}

async fn wait_for_target_and_pose(
    session: &mut AgentSession,
    expected_state: i32,
    position: [f64; 3],
    yaw: f32,
    pitch: f32,
) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let movement = session.runtime().kinematics().movement;
        let position_matches = (movement.x - position[0]).abs() < 0.05
            && (movement.y - position[1]).abs() < 0.05
            && (movement.z - position[2]).abs() < 0.05;
        let yaw_delta = (movement.yaw - yaw + 180.0).rem_euclid(360.0) - 180.0;
        let rotation_matches = yaw_delta.abs() < 0.05 && (movement.pitch - pitch).abs() < 0.2;
        if position_matches && rotation_matches && target_state(session) == Some(expected_state) {
            // RCON teleport packets move the server-side player but do not run
            // the vanilla client-side local-player pose tick. These probe
            // locations are verified dry, with two clear blocks above the
            // floor, so the vanilla local client resolves its own pose to
            // standing. Mirror that local prediction in the headless fixture;
            // this is not a server acknowledgement or production-state write.
            session
                .runtime_mut()
                .state_mut()
                .player_mut()
                .apply_entity_metadata(&json!({
                    "metadata": [{ "key": 6, "value": 0 }]
                }))
                .expect("seed the vanilla local standing pose for the raycast probe");
            return;
        }

        let update = next_update(session, deadline).await;
        let name = update.packet.name.as_deref().unwrap_or("<unknown>");
        let data = update.packet.data.as_ref().cloned().unwrap_or_default();
        answer_control(session, update.packet.state, name, &data).await;
    }
}

async fn wait_for_piston_head_state(session: &mut AgentSession) -> i32 {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(state) = target_state(session).filter(|state| (2_023..=2_046).contains(state)) {
            return state;
        }

        let update = next_update(session, deadline).await;
        let name = update.packet.name.as_deref().unwrap_or("<unknown>");
        let data = update.packet.data.as_ref().cloned().unwrap_or_default();
        answer_control(session, update.packet.state, name, &data).await;
    }
}

async fn wait_for_shulker_context(session: &mut AgentSession, expected_state: i32) {
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut recent_packets = Vec::new();
    loop {
        let client_world = session.runtime().state().world();
        let observed_state = target_state(session);
        let observed_be_type = client_world
            .block_entity(TARGET)
            .map(|entity| entity.type_id);
        let expected_be_type = Some(VANILLA_1_21_1_SHULKER_BLOCK_ENTITY_TYPE_ID);
        let observed_progress = client_world.shulker_outline_progress(TARGET);
        if observed_state == Some(expected_state) && observed_progress == Some(0.0) {
            return;
        }

        let update = match timeout_at(deadline, session.next_update()).await {
            Ok(Ok(Some(update))) => update,
            Ok(Ok(None)) => panic!(
                "server disconnected while waiting for Shulker context: state={observed_state:?}, BE={observed_be_type:?}, registry={expected_be_type:?}, progress={observed_progress:?}, packets={recent_packets:?}"
            ),
            Ok(Err(error)) => panic!(
                "failed while waiting for Shulker context: {error:?}; state={observed_state:?}, BE={observed_be_type:?}, registry={expected_be_type:?}, progress={observed_progress:?}, packets={recent_packets:?}"
            ),
            Err(_) => panic!(
                "timed out waiting for Shulker context: expected_state={expected_state}, observed_state={observed_state:?}, BE_type_id={observed_be_type:?}, registry_type_id={expected_be_type:?}, progress={observed_progress:?}, recent_packets={recent_packets:?}"
            ),
        };
        let name = update.packet.name.as_deref().unwrap_or("<unknown>");
        let data = update.packet.data.as_ref().cloned().unwrap_or_default();
        recent_packets.push(format!(
            "{name}: action={:?}, block_id={:?}",
            data.get("action"),
            data.get("blockId")
        ));
        if recent_packets.len() > 12 {
            recent_packets.remove(0);
        }
        answer_control(session, update.packet.state, name, &data).await;
    }
}

async fn wait_for_shulker_animation_event(session: &mut AgentSession) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let animation_known = session
            .runtime()
            .state()
            .world()
            .world()
            .and_then(|world| world.shulker_animation(TARGET))
            .is_some();
        if animation_known {
            return;
        }
        let update = next_update(session, deadline).await;
        let name = update.packet.name.as_deref().unwrap_or("<unknown>");
        let data = update.packet.data.as_ref().cloned().unwrap_or_default();
        answer_control(session, update.packet.state, name, &data).await;
    }
}

#[tokio::test]
async fn agent_raycast_target_matches_live_vanilla_outline_hit_and_miss() {
    let Ok(host) = env::var("MCAI_LIVE_SERVER_HOST") else {
        eprintln!("skipping live Agent raycast test: MCAI_LIVE_SERVER_HOST is not set");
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
    let rcon_password = env::var("MCAI_RCON_PASSWORD").expect("MCAI_RCON_PASSWORD is required");

    timeout_at(Instant::now() + Duration::from_secs(150), async {
        // Build a deterministic target corridor on the disposable server.
        rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "gamerule doDaylightCycle false",
        )
        .await;
        rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "fill -2 63 -2 2 63 8 minecraft:stone",
        )
        .await;
        rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "setblock 0 65 4 minecraft:stone",
        )
        .await;
        // Spawn near the target corridor so the server does not reject a
        // large post-login teleport as excessive movement.
        rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "setworldspawn 0 64 0",
        )
        .await;
        rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "gamerule spawnRadius 0",
        )
        .await;

        let runtime = mcagent_core::runtime::ClientRuntime::connect(&host, port)
            .await
            .expect("connect live ClientRuntime");
        let mut session = AgentSession::new(runtime).expect("construct AgentSession");
        session
            .runtime_mut()
            .begin_login(&host, port, USERNAME, PLAYER_UUID)
            .await
            .expect("begin vanilla login");

        wait_for_login_and_inventory(&mut session).await;

        let no_window_close = session
            .call_tool("close_container", &json!({}))
            .await
            .expect("closing with no active container should be a safe no-op");
        assert_eq!(no_window_close["status"], "unchanged");
        assert_eq!(no_window_close["reason"], "no_active_window");

        let _teleport = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            &format!("tp {USERNAME} 0.5 64 0.5 0 1.72"),
        )
        .await;
        // RCON may execute a command but return an empty response. The
        // authoritative player pose below is the success condition.
        wait_for_target_and_pose(&mut session, 1, [0.5, 64.0, 0.5], 0.0, 1.72).await;

        let hit = session
            .call_tool("raycast_target", &json!({}))
            .await
            .expect("raycast_target should return a vanilla outline hit");
        assert_eq!(hit["status"], "hit", "unexpected target result: {hit}");
        assert_eq!(hit["block"]["x"], 0);
        assert_eq!(hit["block"]["y"], 65);
        assert_eq!(hit["block"]["z"], 4);
        assert_eq!(hit["state_id"], 1, "target is vanilla stone");
        assert_eq!(hit["face"], "north");
        assert_eq!(hit["context"]["fluid_handling"], "none");
        assert_eq!(hit["context"]["server_accepted"], Value::Null);
        let point = hit["point"].as_array().expect("hit point array");
        assert!((point[0].as_f64().unwrap() - 0.5).abs() < 0.02);
        assert!((point[2].as_f64().unwrap() - 4.0).abs() < 0.02);
        let distance = hit["distance"].as_f64().expect("hit distance");
        assert!(
            (3.4..3.7).contains(&distance),
            "unexpected hit distance {distance}"
        );

        // Remove the block and wait until the client has applied the authoritative block update.
        let _removed = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "setblock 0 65 4 minecraft:air",
        )
        .await;
        let deadline = Instant::now() + Duration::from_secs(15);
        while target_state(&session) != Some(0) {
            let update = next_update(&mut session, deadline).await;
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            answer_control(&session, update.packet.state, name, &data).await;
        }

        let miss = session
            .call_tool("raycast_target", &json!({}))
            .await
            .expect("raycast_target should report a miss after the target is removed");
        assert_eq!(
            miss["status"], "miss",
            "raycast did not clear stale target: {miss}"
        );

        // A south-facing piston head's rod extends 0.25 blocks through
        // the -Z boundary. Start in that adjacent cell and look south, so
        // the live query must find the protruding rod owned by z=4.
        let _piston = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "setblock 0 65 4 minecraft:piston_head[facing=south,short=false,type=normal]",
        )
        .await;
        // The piston-state wait below verifies the actual world update; do
        // not depend on the RCON response text being non-empty.
        let piston_state = wait_for_piston_head_state(&mut session).await;
        let _piston_teleport = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            &format!("tp {USERNAME} 0.5 64 3.5 0 18.0"),
        )
        .await;
        // Validate the resulting authoritative position below, not the RCON
        // response string, which can be empty even when the command ran.
        wait_for_target_and_pose(&mut session, piston_state, [0.5, 64.0, 3.5], 0.0, 18.0).await;
        assert_eq!(
            piston_state, 2_033,
            "expected south-facing, full-length, normal piston head state"
        );

        let protruding_hit = session
            .call_tool("raycast_target", &json!({}))
            .await
            .expect("raycast_target should hit a piston head from the adjacent cell");
        assert_eq!(
            protruding_hit["status"], "hit",
            "out-of-cell piston head was missed: {protruding_hit}"
        );
        assert_eq!(protruding_hit["block"]["x"], 0);
        assert_eq!(protruding_hit["block"]["y"], 65);
        assert_eq!(protruding_hit["block"]["z"], 4);
        assert_eq!(protruding_hit["state_id"], piston_state);
        assert_eq!(protruding_hit["face"], "north");
        let protruding_point = protruding_hit["point"]
            .as_array()
            .expect("piston head hit point array");
        assert!((protruding_point[0].as_f64().unwrap() - 0.5).abs() < 0.02);
        assert!(
            (65.375..=65.625).contains(&protruding_point[1].as_f64().unwrap()),
            "hit must lie inside the piston-head rod height: {protruding_point:?}"
        );
        assert!(
            (protruding_point[2].as_f64().unwrap() - 3.75).abs() < 0.02,
            "expected hit on the -Z protruding piston-head face: {protruding_point:?}"
        );

        // Replace the piston head with a north-facing Shulker Box and wait until
        // both its block state and its authoritative block-entity snapshot arrive.
        let _shulker = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "setblock 0 65 4 minecraft:shulker_box[facing=north]",
        )
        .await;
        // The block-state and block-entity snapshot wait below verifies the
        // actual placement, independent of the RCON response body.
        const NORTH_SHULKER_STATE: i32 = 12_562;
        wait_for_shulker_context(&mut session, NORTH_SHULKER_STATE).await;

        let _shulker_teleport = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            &format!("tp {USERNAME} 0.5 64 3.0 0 0"),
        )
        .await;
        // Validate the resulting authoritative position below; do not
        // require a particular RCON response string.
        wait_for_target_and_pose(
            &mut session,
            NORTH_SHULKER_STATE,
            [0.5, 64.0, 3.0],
            0.0,
            0.0,
        )
        .await;

        // Closed Shulker uses the unit-cube fallback. Opening it should extend
        // the north outline face exactly 0.5 blocks toward negative Z.
        let closed_hit = session
            .call_tool("raycast_target", &json!({}))
            .await
            .expect("closed Shulker raycast should hit its normal block face");
        assert_eq!(
            closed_hit["status"], "hit",
            "closed Shulker missed: {closed_hit}"
        );
        assert_eq!(closed_hit["block"]["x"], 0);
        assert_eq!(closed_hit["block"]["y"], 65);
        assert_eq!(closed_hit["block"]["z"], 4);
        assert_eq!(closed_hit["state_id"], NORTH_SHULKER_STATE);
        assert_eq!(closed_hit["face"], "north");
        let closed_point = closed_hit["point"]
            .as_array()
            .expect("closed Shulker hit point array");
        assert!(
            (closed_point[2].as_f64().unwrap() - 4.0).abs() < 0.02,
            "closed Shulker face should remain at z=4: {closed_point:?}"
        );

        session
            .interact_block(
                BlockPos::new(0, 65, 4),
                Face::North,
                [0.5, 0.5, 0.0],
                false,
                Hand::Main,
            )
            .await
            .expect("interact with the live Shulker Box");
        wait_for_shulker_animation_event(&mut session).await;

        // AgentSession::tick is the host-driven client game-tick entrypoint.
        // Advance ten 20-TPS ticks to reproduce Vanilla's 0.1F animation steps.
        for _ in 0..10 {
            tokio::time::sleep(Duration::from_millis(50)).await;
            session.tick().await.expect("advance Shulker client tick");
        }
        assert_eq!(
            session
                .runtime()
                .state()
                .world()
                .shulker_outline_progress(TARGET),
            Some(1.0),
            "Shulker should be fully opened after ten client ticks"
        );

        let opened_hit = session
            .call_tool("raycast_target", &json!({}))
            .await
            .expect("opened Shulker raycast should include its dynamic lid extension");
        assert_eq!(
            opened_hit["status"], "hit",
            "opened Shulker missed: {opened_hit}"
        );
        assert_eq!(opened_hit["block"]["x"], 0);
        assert_eq!(opened_hit["block"]["y"], 65);
        assert_eq!(opened_hit["block"]["z"], 4);
        assert_eq!(opened_hit["state_id"], NORTH_SHULKER_STATE);
        assert_eq!(opened_hit["face"], "north");
        let opened_point = opened_hit["point"]
            .as_array()
            .expect("opened Shulker hit point array");
        assert!(
            (opened_point[2].as_f64().unwrap() - 3.5).abs() < 0.02,
            "opened Shulker north outline should extend to z=3.5: {opened_point:?}"
        );
        assert!(
            (opened_hit["distance"].as_f64().unwrap() - 0.5).abs() < 0.03,
            "opened Shulker extension should be hit at 0.5 blocks: {opened_hit}"
        );

        // Prove the new AgentSession entity interaction reaches Vanilla. Spawn
        // a deterministic farmer in front of the client and wait until its
        // synchronized entity record is present before sending the normal
        // right-click interact packet.
        let existing_entities = session
            .observe_entities(16.0, false)
            .expect("observe entities before the interaction probe");
        let existing_ids = existing_entities["entities"]
            .as_array()
            .expect("entity snapshot array")
            .iter()
            .filter_map(|row| row["entity_id"].as_i64())
            .collect::<Vec<_>>();
        let _summon_response = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "summon minecraft:villager 0.5 64 1.5 {NoAI:1b,PersistenceRequired:1b,VillagerData:{type:\"minecraft:plains\",profession:\"minecraft:farmer\",level:2}}",
        )
        .await;
        // Vanilla RCON can execute a command successfully while returning an
        // empty response body. The authoritative proof is the synchronized
        // entity spawn/state observed below, not localized response text.

        // This probes the vanilla entity-interact packet and authoritative
        // merchant response. Entity camera-ray selection is supplied by the host
        // layer and is deliberately not claimed by this AgentSession test.
        let villager_deadline = Instant::now() + Duration::from_secs(15);
        let mut recent_entity_packets = Vec::new();
        let villager_id = loop {
            let snapshot = session
                .observe_entities(16.0, false)
                .expect("observe entities while waiting for the villager");
            let rows = snapshot["entities"]
                .as_array()
                .expect("observed entity rows");
            let found = rows.iter().find(|row| {
                row["entity_id"]
                    .as_i64()
                    .is_some_and(|id| !existing_ids.contains(&id))
                    && row["position"][0]
                        .as_f64()
                        .is_some_and(|x| (x - 0.5).abs() < 0.75)
                    && row["position"][2]
                        .as_f64()
                        .is_some_and(|z| (z - 1.5).abs() < 0.75)
            });
            if let Some(row) = found {
                break i32::try_from(row["entity_id"].as_i64().unwrap())
                    .expect("villager entity ID fits i32");
            }
            let update = match tokio::time::timeout_at(villager_deadline, session.next_update()).await {
                Ok(Ok(Some(update))) => update,
                Ok(Ok(None)) => panic!(
                    "server disconnected before the summoned villager was tracked; snapshot={snapshot}, recent_packets={recent_entity_packets:?}"
                ),
                Ok(Err(error)) => panic!(
                    "failed while waiting for summoned villager tracking: {error:?}; snapshot={snapshot}, recent_packets={recent_entity_packets:?}"
                ),
                Err(_) => {
                    let tracked = session
                        .runtime()
                        .state()
                        .entities()
                        .store()
                        .iter()
                        .map(|entity| {
                            let name = session.runtime().state().world().registries()
                                .registry_entry("minecraft:entity_type", entity.entity_type)
                                .map(|entry| entry.key.clone());
                            json!({
                                "entity_id": entity.entity_id,
                                "entity_type": entity.entity_type,
                                "entity_name": name,
                                "position": entity.transform.position
                            })
                        })
                        .collect::<Vec<_>>();
                    panic!(
                        "timed out waiting for summoned villager spawn; observed_snapshot={snapshot}, tracked_store={tracked:?}, existing_ids={existing_ids:?}, recent_packets={recent_entity_packets:?}"
                    );
                }
            };
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            recent_entity_packets.push(format!("{name}: {data}"));
            if recent_entity_packets.len() > 20 {
                recent_entity_packets.remove(0);
            }
            answer_control(&session, update.packet.state, name, &data).await;
        };

        let interaction = session
            .call_tool(
                "interact_entity",
                &json!({ "entity_id": villager_id, "hand": "main" }),
            )
            .await
            .expect("AgentSession should send a normal villager interaction");
        assert_eq!(interaction["status"], "sent");
        assert_eq!(interaction["action"], "interact_entity");
        assert_eq!(interaction["entity_id"], villager_id);
        assert!(
            interaction["entity_type"].is_null()
                || interaction["entity_type"] == "minecraft:villager",
            "optional entity registry name, when present, must be correct: {interaction}"
        );
        assert!(interaction["entity_type_id"].as_i64().is_some());
        assert_eq!(interaction["server_confirmed"], Value::Null);
        assert_eq!(interaction["line_of_sight_checked"], false);
        assert!(
            interaction["distance"].as_f64().unwrap()
                < interaction["reach"].as_f64().unwrap(),
            "entity interaction preflight must remain inside Vanilla reach: {interaction}"
        );

        let merchant_deadline = Instant::now() + Duration::from_secs(15);
        let mut merchant_opened = false;
        while !merchant_opened {
            let update = next_update(&mut session, merchant_deadline).await;
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            answer_control(&session, update.packet.state, name, &data).await;
            if name == "open_window" {
                assert_eq!(
                    data["inventoryType"].as_i64(),
                    Some(19),
                    "Vanilla 1.21.1 merchant interaction must open the merchant screen"
                );
                merchant_opened = true;
            }
        }

        // The merchant screen does not expose the offhand slot. Close it before
        // swapping so the active Vanilla player ScreenHandler can synchronize
        // both hand slots back to this client. The server does not echo the
        // client's own close_window packet, so mirror the local close explicitly.
        let merchant_window_id = session
            .runtime()
            .state()
            .inventory()
            .opened_window_id()
            .expect("merchant interaction opened an active screen");
        let close_result = session
            .call_tool("close_container", &json!({}))
            .await
            .expect("AgentSession should close the active Vanilla merchant screen");
        assert_eq!(close_result["status"], "sent");
        assert_eq!(close_result["window_id"], merchant_window_id);
        assert_eq!(close_result["local_state_cleared"], true);
        assert_eq!(close_result["server_confirmed"], Value::Null);
        assert_eq!(
            session.runtime().state().inventory().opened_window_id(),
            None,
            "local active-window state clears after the packet write"
        );

        // Run the offhand swap after the final raycast assertion above: Stone
        // and Emerald are intentionally not part of the raycast held-item
        // context catalogue, while this test is solely about server slot state.
        // Exercise Vanilla's F-key main-hand/offhand swap through the semantic
        // AgentSession tool. RCON only establishes a deterministic before-state;
        // success is determined from the subsequent server-authoritative slots.
        let stone_id = mcagent_core::player::inventory::vanilla_item_id("stone")
            .expect("pinned Vanilla 1.21.1 item catalog contains Stone");
        let emerald_id = mcagent_core::player::inventory::vanilla_item_id("emerald")
            .expect("pinned Vanilla 1.21.1 item catalog contains Emerald");
        let selected_slot = session
            .runtime()
            .state()
            .player()
            .selected_hotbar_slot()
            .expect("selected hotbar slot is synchronized");

        let main_hand_replace = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            &format!("item replace entity {USERNAME} weapon.mainhand with minecraft:stone"),
        )
        .await;
        assert!(
            !main_hand_replace.to_ascii_lowercase().contains("error"),
            "RCON failed to set the main hand: {main_hand_replace:?}"
        );
        let off_hand_replace = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            &format!("item replace entity {USERNAME} weapon.offhand with minecraft:emerald"),
        )
        .await;
        assert!(
            !off_hand_replace.to_ascii_lowercase().contains("error"),
            "RCON failed to set the offhand: {off_hand_replace:?}"
        );

        // RCON updates the server's equipment directly; those commands do not
        // guarantee a PlayerInventory Set Slot packet to this client. Confirm
        // the server-side before-state from player NBT instead of waiting for
        // a packet the command path is not required to emit.
        let main_hand_before = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            &format!("data get entity {USERNAME} SelectedItem"),
        )
        .await;
        assert!(
            main_hand_before.contains("minecraft:stone"),
            "server main hand was not set to Stone: {main_hand_before:?}"
        );
        let off_hand_before = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            &format!("data get entity {USERNAME} Inventory[{{Slot:-106b}}]"),
        )
        .await;
        assert!(
            off_hand_before.contains("minecraft:emerald"),
            "server offhand was not set to Emerald: {off_hand_before:?}"
        );

        let swap_result = session
            .call_tool("swap_offhand", &json!({}))
            .await
            .expect("AgentSession should send the vanilla offhand swap");
        assert_eq!(swap_result["status"], "sent");
        assert_eq!(swap_result["action"], "swap_offhand");
        // The preflight result is a packet-write receipt; authoritative slot
        // identity is checked below against the live server and client inventory.
        assert!(swap_result["last_known_client_hands"].is_object());
        assert_eq!(swap_result["server_confirmed"], Value::Null);

        // RCON is a separate connection from the client action packet. Poll
        // the server-authoritative NBT until its main-thread tick has applied
        // the action; a single immediate RCON query can legitimately observe
        // the pre-action hands even though the packet is already in flight.
        let server_swap_deadline = Instant::now() + Duration::from_secs(8);
        let (main_hand_after, off_hand_after) = loop {
            let main_hand = rcon_command(
                &rcon_host,
                rcon_port,
                &rcon_password,
                &format!("data get entity {USERNAME} SelectedItem"),
            )
            .await;
            let off_hand = rcon_command(
                &rcon_host,
                rcon_port,
                &rcon_password,
                &format!("data get entity {USERNAME} Inventory[{{Slot:-106b}}]"),
            )
            .await;
            if main_hand.contains("minecraft:emerald") && off_hand.contains("minecraft:stone") {
                break (main_hand, off_hand);
            }
            assert!(
                Instant::now() < server_swap_deadline,
                "Vanilla did not apply the offhand swap before the deadline: main={main_hand:?}, off={off_hand:?}"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        };
        assert!(main_hand_after.contains("minecraft:emerald"));
        assert!(off_hand_after.contains("minecraft:stone"));

        let swap_deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let inventory = session.runtime().state().inventory();
            let server_swapped = inventory
                .hotbar_slot(selected_slot)
                .is_some_and(|stack| stack.item_id == emerald_id && stack.count == 1)
                && inventory
                    .offhand()
                    .is_some_and(|stack| stack.item_id == stone_id && stack.count == 1);
            if server_swapped {
                break;
            }
            let update = next_update(&mut session, swap_deadline).await;
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            answer_control(&session, update.packet.state, name, &data).await;
        }

        let swapped_inventory = session.runtime().state().inventory();
        assert_eq!(
            swapped_inventory.hotbar_slot(selected_slot).unwrap().item_id,
            emerald_id,
            "authoritative server slot update must move Emerald to the selected main hand"
        );
        assert_eq!(
            swapped_inventory.offhand().unwrap().item_id,
            stone_id,
            "authoritative server slot update must move Stone to the offhand"
        );

        // Exercise Vanilla's part-sensitive INTERACT_AT form using an armor
        // stand. The relative hit is the host raycast point minus the entity
        // origin; the server's armor slot state, not the packet receipt, proves
        // that the selected body part was handled.
        // Entity types are a built-in protocol registry, not a registry_data
        // table guaranteed to arrive during login. Identify this probe entity
        // by the exact RCON-controlled spawn position instead of assuming a
        // synchronized name-to-ID mapping exists.
        let summon_stand = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "summon minecraft:armor_stand 2.0 64.0 0.5 {Tags:[\"mcai_interact_at\"]}",
        )
        .await;
        assert!(
            !summon_stand.to_ascii_lowercase().contains("error"),
            "RCON failed to summon the interact-at probe armor stand: {summon_stand:?}"
        );

        let stand_deadline = Instant::now() + Duration::from_secs(15);
        let armor_stand_id = loop {
            let update = next_update(&mut session, stand_deadline).await;
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            answer_control(&session, update.packet.state, name, &data).await;
            if name == "spawn_entity"
                && let Some(candidate) = data["entityId"]
                    .as_i64()
                    .and_then(|value| i32::try_from(value).ok())
                && let Some(entity) = session
                    .runtime()
                    .state()
                    .entities()
                    .store()
                    .get(candidate)
            {
                let position = entity.transform.position;
                if (position[0] - 2.0).abs() < 1.0e-6
                    && (position[1] - 64.0).abs() < 1.0e-6
                    && (position[2] - 0.5).abs() < 1.0e-6
                {
                    break candidate;
                }
            }
        };

        let helmet_replace = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            &format!("item replace entity {USERNAME} weapon.mainhand with minecraft:leather_helmet"),
        )
        .await;
        assert!(
            !helmet_replace.to_ascii_lowercase().contains("error"),
            "RCON failed to give the interact-at probe its helmet: {helmet_replace:?}"
        );

        let part_interaction = session
            .call_tool(
                "interact_entity_at",
                &json!({
                    "entity_id": armor_stand_id,
                    "hand": "main",
                    "relative_hit_x": 0.0,
                    "relative_hit_y": 1.8,
                    "relative_hit_z": 0.0
                }),
            )
            .await
            .expect("AgentSession should send Vanilla's part-sensitive entity interaction");
        assert_eq!(part_interaction["status"], "sent");
        assert_eq!(part_interaction["action"], "interact_entity_at");
        assert_eq!(part_interaction["entity_id"], armor_stand_id);
        let reported_hit = part_interaction["relative_hit"]
            .as_array()
            .expect("interact-at result reports its relative hit");
        assert_eq!(reported_hit.len(), 3);
        for (axis, expected) in [0.0_f64, 1.8, 0.0].into_iter().enumerate() {
            let actual = reported_hit[axis]
                .as_f64()
                .expect("relative hit coordinate is numeric");
            assert!(
                (actual - expected).abs() <= 1.0e-6,
                "relative hit axis {axis}: expected {expected}, got {actual}"
            );
        }
        assert_eq!(part_interaction["server_confirmed"], Value::Null);
        assert!(
            part_interaction["distance"].as_f64().unwrap()
                < part_interaction["reach"].as_f64().unwrap(),
            "interact-at preflight must remain inside Vanilla reach: {part_interaction}"
        );

        let armor_stand_helmet = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "data get entity @e[type=minecraft:armor_stand,tag=mcai_interact_at,limit=1] ArmorItems[3]",
        )
        .await;
        assert!(
            armor_stand_helmet.contains("minecraft:leather_helmet"),
            "Vanilla did not equip the helmet on the armor stand head slot: {armor_stand_helmet:?}"
        );

        // Exercise the AgentSession Crafter tools against the same disposable
        // Vanilla 1.21.1 server. Replace the Shulker at the raycast target with
        // a Crafter and open it using an ordinary block interaction.
        let crafter_place = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "setblock 0 65 4 minecraft:crafter",
        )
        .await;
        assert!(
            !crafter_place.to_ascii_lowercase().contains("error"),
            "RCON failed to place the Crafter: {crafter_place:?}"
        );

        let crafter_state_deadline = Instant::now() + Duration::from_secs(15);
        while target_state(&session).is_none_or(|state| state == 0 || state == NORTH_SHULKER_STATE) {
            let update = next_update(&mut session, crafter_state_deadline).await;
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            answer_control(&session, update.packet.state, name, &data).await;
        }

        session
            .interact_block(
                BlockPos::new(0, 65, 4),
                Face::North,
                [0.5, 0.5, 0.0],
                false,
                Hand::Main,
            )
            .await
            .expect("AgentSession should open the live Vanilla Crafter");

        let crafter_deadline = Instant::now() + Duration::from_secs(15);
        let crafter_properties = loop {
            if let Some(window_id) = session.runtime().state().inventory().opened_window_id() {
                let window = session
                    .runtime()
                    .state()
                    .inventory()
                    .window(window_id)
                    .expect("opened Crafter window exists");
                assert_eq!(
                    window.inventory_type_key.as_deref(),
                    Some("minecraft:crafter_3x3"),
                    "AgentSession opened the expected Vanilla Crafter menu"
                );
                // The open-screen packet can arrive before the initial
                // Window Items packet. Wait for the complete 46-slot Crafter
                // layout before asking ClientState to validate its properties.
                if window.container.slots.len() == 46
                    && let Some(properties) = session
                        .runtime()
                        .crafter_properties()
                        .expect("Crafter property query should succeed after slot sync")
                {
                    break properties;
                }
            }
            let update = next_update(&mut session, crafter_deadline).await;
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            answer_control(&session, update.packet.state, name, &data).await;
        };
        assert_eq!(crafter_properties.enabled_slots, [true; 9]);
        assert!(!crafter_properties.triggered);

        let crafter_status = session
            .call_tool("crafter_status", &json!({}))
            .await
            .expect("AgentSession should expose synchronized Crafter properties");
        assert_eq!(crafter_status["status"], "synchronized");
        assert_eq!(crafter_status["known_slots"], 9);
        assert_eq!(
            crafter_status["enabled_slots"],
            json!([true, true, true, true, true, true, true, true, true])
        );
        assert!(!crafter_status["triggered"].as_bool().unwrap());
        assert!(crafter_status["properties_complete"].as_bool().unwrap());

        let disable_slot = session
            .call_tool(
                "set_crafter_slot_enabled",
                &json!({ "slot": 0, "enabled": false }),
            )
            .await
            .expect("AgentSession should disable an empty Crafter input slot");
        assert_eq!(disable_slot["status"], "sent");
        assert_eq!(disable_slot["slot"], 0);
        assert_eq!(disable_slot["before_enabled"], true);
        assert_eq!(disable_slot["requested_enabled"], false);
        assert_eq!(disable_slot["server_confirmed"], Value::Null);

        let disabled_deadline = Instant::now() + Duration::from_secs(10);
        while session.runtime().crafter_slot_enabled(0).unwrap() != Some(false) {
            let update = next_update(&mut session, disabled_deadline).await;
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            answer_control(&session, update.packet.state, name, &data).await;
        }
        assert!(
            !session
                .runtime()
                .crafter_properties()
                .unwrap()
                .unwrap()
                .enabled_slots[0],
            "server property update must confirm the disabled slot"
        );

        let enable_slot = session
            .call_tool(
                "set_crafter_slot_enabled",
                &json!({ "slot": 0, "enabled": true }),
            )
            .await
            .expect("AgentSession should re-enable an empty Crafter input slot");
        assert_eq!(enable_slot["status"], "sent");
        let enabled_deadline = Instant::now() + Duration::from_secs(10);
        while session.runtime().crafter_slot_enabled(0).unwrap() != Some(true) {
            let update = next_update(&mut session, enabled_deadline).await;
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            answer_control(&session, update.packet.state, name, &data).await;
        }

        // Protocol 767 does not guarantee a Set Slot echo when Vanilla's
        // server-side click result matches the client's prediction. Verify
        // every operation independently through RCON (including player.cursor)
        // rather than treating missing echoes as rejected clicks.
        rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "scoreboard objectives add mcai_pickup dummy",
        )
        .await;

        let oak_planks_id = mcagent_core::player::inventory::vanilla_item_id("oak_planks")
            .expect("pinned Vanilla 1.21.1 catalogue contains Oak Planks");
        let give_planks = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            &format!("give {USERNAME} minecraft:oak_planks 4"),
        )
        .await;
        assert!(
            !give_planks.to_ascii_lowercase().contains("error"),
            "RCON failed to give the inventory pickup probe its planks: {give_planks:?}"
        );

        let source_deadline = Instant::now() + Duration::from_secs(15);
        let (source_slot, source_rcon_slot, window_slot_count) = loop {
            let window_id = session
                .runtime()
                .state()
                .inventory()
                .opened_window_id()
                .expect("Crafter ScreenHandler remains open");
            let window = session
                .runtime()
                .state()
                .inventory()
                .window(window_id)
                .expect("Crafter window remains synchronized");
            if let Some((slot, _)) = window
                .container
                .slots
                .iter()
                .enumerate()
                .skip(10)
                .find(|(_, stack)| stack.item_id == oak_planks_id && stack.count == 4)
            {
                let rcon_slot = rcon_slot_for_open_window(slot, window.container.slots.len())
                    .expect("player inventory slot maps to a Vanilla RCON slot");
                break (i16::try_from(slot).expect("Crafter inventory slot fits i16"), rcon_slot, window.container.slots.len());
            }
            let update = next_update(&mut session, source_deadline).await;
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            answer_control(&session, update.packet.state, name, &data).await;
        };
        assert_eq!(window_slot_count, 46, "Vanilla Crafter menu slot layout");
        assert_eq!(rcon_slot_for_open_window(9, 46).as_deref(), Some("inventory.0"));
        assert_eq!(rcon_slot_for_open_window(35, 46).as_deref(), Some("inventory.26"));
        assert_eq!(rcon_slot_for_open_window(36, 46).as_deref(), Some("hotbar.0"));
        assert_eq!(rcon_slot_for_open_window(37, 46).as_deref(), Some("hotbar.1"));
        assert_eq!(rcon_slot_for_open_window(45, 46), None);

        let mut pickup_action_ids = Vec::with_capacity(5);

        // Right-click a four-item stack: Vanilla takes two and leaves two.
        let right_pickup = session
            .call_tool(
                "pickup_inventory_slot",
                &json!({ "slot": source_slot, "button": 1 }),
            )
            .await
            .expect("AgentSession should right-click pick up half of the stack");
        assert_eq!(right_pickup["status"], "sent");
        assert_eq!(right_pickup["operation"], "pickup_right");
        let right_action_id = right_pickup["action_id"]
            .as_u64()
            .expect("right-click pickup creates a reconciliation action");
        pickup_action_ids.push(right_action_id);
        drain_updates_for_settle_window(&mut session, Duration::from_millis(500)).await;

        let source_two = rcon_item_slot_matches(
            &rcon_host, rcon_port, &rcon_password, USERNAME, "pick_src",
            &source_rcon_slot, "minecraft:oak_planks[count=2]",
        ).await;
        let cursor_two = rcon_item_slot_matches(
            &rcon_host, rcon_port, &rcon_password, USERNAME, "pick_cur",
            "player.cursor", "minecraft:oak_planks[count=2]",
        ).await;
        let inventory_nbt = if !source_two || !cursor_two {
            rcon_command(
                &rcon_host,
                rcon_port,
                &rcon_password,
                &format!("data get entity {USERNAME} Inventory"),
            )
            .await
        } else {
            "not needed".to_owned()
        };
        assert!(
            source_two && cursor_two,
            "Vanilla right-click half pickup mismatch: window_slot={source_slot}, rcon_slot={source_rcon_slot}, source_count_2={source_two}, cursor_count_2={cursor_two}, server_inventory={inventory_nbt}"
        );

        // Right-click one item into Crafter slot 1.
        let place_one = session
            .call_tool(
                "pickup_inventory_slot",
                &json!({ "slot": 1, "button": 1 }),
            )
            .await
            .expect("AgentSession should right-click place one plank in the Crafter grid");
        let place_action_id = place_one["action_id"]
            .as_u64()
            .expect("right-click placement creates a reconciliation action");
        pickup_action_ids.push(place_action_id);
        drain_updates_for_settle_window(&mut session, Duration::from_millis(500)).await;

        let grid_one = rcon_block_item_slot_matches(
            &rcon_host, rcon_port, &rcon_password, "pick_grid",
            BlockPos::new(0, 65, 4), "container.1", "minecraft:oak_planks[count=1]",
        ).await;
        let cursor_one = rcon_item_slot_matches(
            &rcon_host, rcon_port, &rcon_password, USERNAME, "pick_cur",
            "player.cursor", "minecraft:oak_planks[count=1]",
        ).await;
        assert!(
            grid_one && cursor_one,
            "Vanilla rejected right-click place-one: crafter_slot_1={grid_one}, cursor_count_1={cursor_one}"
        );

        // Left-click the source stack to merge the remaining cursor item.
        let merge_rest = session
            .call_tool(
                "pickup_inventory_slot",
                &json!({ "slot": source_slot, "button": 0 }),
            )
            .await
            .expect("AgentSession should left-click merge the carried plank into its source stack");
        let merge_action_id = merge_rest["action_id"]
            .as_u64()
            .expect("left-click merge creates a reconciliation action");
        pickup_action_ids.push(merge_action_id);
        drain_updates_for_settle_window(&mut session, Duration::from_millis(500)).await;

        let source_three = rcon_item_slot_matches(
            &rcon_host, rcon_port, &rcon_password, USERNAME, "pick_src",
            &source_rcon_slot, "minecraft:oak_planks[count=3]",
        ).await;
        let cursor_empty = !rcon_item_slot_matches(
            &rcon_host, rcon_port, &rcon_password, USERNAME, "pick_cur",
            "player.cursor", "minecraft:oak_planks",
        ).await;
        let grid_still_one = rcon_block_item_slot_matches(
            &rcon_host, rcon_port, &rcon_password, "pick_grid",
            BlockPos::new(0, 65, 4), "container.1", "minecraft:oak_planks[count=1]",
        ).await;
        assert!(
            source_three && cursor_empty && grid_still_one,
            "Vanilla left-click merge mismatch: source_count_3={source_three}, cursor_empty={cursor_empty}, crafter_slot_1={grid_still_one}"
        );

        // Retrieve the Crafter input item, then restore it to the source stack.
        let retrieve_one = session
            .call_tool(
                "pickup_inventory_slot",
                &json!({ "slot": 1, "button": 0 }),
            )
            .await
            .expect("AgentSession should left-click retrieve the plank from the Crafter grid");
        let retrieve_action_id = retrieve_one["action_id"]
            .as_u64()
            .expect("left-click retrieval creates a reconciliation action");
        pickup_action_ids.push(retrieve_action_id);
        drain_updates_for_settle_window(&mut session, Duration::from_millis(500)).await;

        let grid_empty = !rcon_block_item_slot_matches(
            &rcon_host, rcon_port, &rcon_password, "pick_grid",
            BlockPos::new(0, 65, 4), "container.1", "minecraft:oak_planks",
        ).await;
        let cursor_retrieved = rcon_item_slot_matches(
            &rcon_host, rcon_port, &rcon_password, USERNAME, "pick_cur",
            "player.cursor", "minecraft:oak_planks[count=1]",
        ).await;
        assert!(
            grid_empty && cursor_retrieved,
            "Vanilla left-click retrieval mismatch: crafter_slot_1_empty={grid_empty}, cursor_count_1={cursor_retrieved}"
        );

        let restore_one = session
            .call_tool(
                "pickup_inventory_slot",
                &json!({ "slot": source_slot, "button": 0 }),
            )
            .await
            .expect("AgentSession should restore the carried plank to the source stack");
        let restore_action_id = restore_one["action_id"]
            .as_u64()
            .expect("left-click restoration creates a reconciliation action");
        pickup_action_ids.push(restore_action_id);
        drain_updates_for_settle_window(&mut session, Duration::from_millis(500)).await;

        let source_four = rcon_item_slot_matches(
            &rcon_host, rcon_port, &rcon_password, USERNAME, "pick_src",
            &source_rcon_slot, "minecraft:oak_planks[count=4]",
        ).await;
        let restored_cursor_empty = !rcon_item_slot_matches(
            &rcon_host, rcon_port, &rcon_password, USERNAME, "pick_cur",
            "player.cursor", "minecraft:oak_planks",
        ).await;
        assert!(
            source_four && restored_cursor_empty && grid_empty,
            "Vanilla restoration mismatch: source_count_4={source_four}, cursor_empty={restored_cursor_empty}, crafter_slot_1_empty={grid_empty}"
        );

        // If a matching click produces no Set Slot echo, the runtime correctly
        // expires the correlation as Unconfirmed; RCON above is the independent
        // server-authoritative oracle. Accept only Confirmed or timed-out
        // Unconfirmed, never Corrected or Invalidated.
        let action_events = wait_for_inventory_actions(
            &mut session,
            &pickup_action_ids,
            Instant::now() + Duration::from_secs(15),
        ).await;
        assert_eq!(action_events.len(), pickup_action_ids.len());
        for event in action_events {
            assert!(
                event["resolution"] == "confirmed"
                    || (event["resolution"] == "unconfirmed"
                        && event["reason"] == "timeout"),
                "inventory click produced an unexpected reconciliation result: {event}"
            );
        }

    })
    .await
    .expect("live Agent raycast probe exceeded its time budget");
}

#[tokio::test]
async fn agent_movement_state_controls_vanilla_sneaking_pose() {
    let Ok(host) = env::var("MCAI_LIVE_SERVER_HOST") else {
        eprintln!("skipping live Agent movement-state test: MCAI_LIVE_SERVER_HOST is not set");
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
    let rcon_password = env::var("MCAI_RCON_PASSWORD").expect("MCAI_RCON_PASSWORD is required");
    let username = "mcai_movement";
    let player_uuid = "00000000-0000-0000-0000-000000000044";

    timeout_at(Instant::now() + Duration::from_secs(150), async {
        ensure_sneak_time_objective(&rcon_host, rcon_port, &rcon_password).await;

        let runtime = mcagent_core::runtime::ClientRuntime::connect(&host, port)
            .await
            .expect("connect live movement-state ClientRuntime");
        let mut session =
            AgentSession::new(runtime).expect("construct movement-state AgentSession");
        session
            .runtime_mut()
            .begin_login(&host, port, username, player_uuid)
            .await
            .expect("begin movement-state Vanilla login");
        wait_for_login_and_inventory(&mut session).await;

        let initial = session.observe();
        assert_eq!(initial["player"]["sprinting"], false);
        assert_eq!(initial["player"]["sneaking"], false);
        let initial_sneak_time =
            scoreboard_sneak_time(&rcon_host, rcon_port, &rcon_password, username).await;

        let crouch = session
            .call_tool(
                "set_player_movement_state",
                &json!({ "sprinting": false, "sneaking": true }),
            )
            .await
            .expect("AgentSession should request Vanilla start-sneaking");
        assert_eq!(crouch["status"], "sent");
        assert_eq!(crouch["commands"], json!(["start_sneaking"]));
        assert_eq!(crouch["server_confirmed"], Value::Null);
        assert_eq!(session.observe()["player"]["sneaking"], true);
        let crouched_sneak_time = wait_for_sneak_time_increase(
            &rcon_host,
            rcon_port,
            &rcon_password,
            username,
            initial_sneak_time,
        )
        .await;
        assert!(
            crouched_sneak_time > initial_sneak_time,
            "Vanilla did not advance sneak_time after start_sneaking"
        );

        let unchanged = session
            .call_tool(
                "set_player_movement_state",
                &json!({ "sprinting": false, "sneaking": true }),
            )
            .await
            .expect("repeating the same movement flags should be a no-op");
        assert_eq!(unchanged["status"], "unchanged");
        assert_eq!(unchanged["commands"], json!([]));

        let stand = session
            .call_tool(
                "set_player_movement_state",
                &json!({ "sprinting": false, "sneaking": false }),
            )
            .await
            .expect("AgentSession should request Vanilla stop-sneaking");
        assert_eq!(stand["status"], "sent");
        assert_eq!(stand["commands"], json!(["stop_sneaking"]));
        assert_eq!(session.observe()["player"]["sneaking"], false);
        let stopped_sneak_time = wait_for_sneak_time_stable(
            &rcon_host,
            rcon_port,
            &rcon_password,
            username,
            crouched_sneak_time,
        )
        .await;
        // A packet written to the socket is not server acceptance: the server
        // may still process a tick or two of in-flight sneaking after the
        // stop command was sent, so the settled score can exceed the last
        // crouched sample. What proves stop_sneaking took effect is that the
        // authoritative score is now constant, so sample it again for longer
        // than one server tick window and require no further increase.
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let later_sneak_time =
            scoreboard_sneak_time(&rcon_host, rcon_port, &rcon_password, username).await;
        assert_eq!(
            later_sneak_time, stopped_sneak_time,
            "Vanilla sneak_time kept increasing after stop_sneaking settled"
        );
    })
    .await
    .expect("live Agent movement-state probe exceeded its time budget");
}

/// Wait until the session's authoritative position matches the expected spawn.
async fn wait_for_player_position(session: &mut AgentSession, position: [f64; 3]) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let movement = session.runtime().kinematics().movement;
        if (movement.x - position[0]).abs() < 0.05
            && (movement.y - position[1]).abs() < 0.05
            && (movement.z - position[2]).abs() < 0.05
        {
            return;
        }
        let update = next_update(session, deadline).await;
        let name = update.packet.name.as_deref().unwrap_or("<unknown>");
        let data = update.packet.data.as_ref().cloned().unwrap_or_default();
        answer_control(session, update.packet.state, name, &data).await;
    }
}

/// The high-level craft_item tool must drive a real Vanilla crafting table
/// through ordinary Click Container packets: plan the 3x3 grid from the
/// server-synchronized recipes, take each result with a plain left-click
/// (never the shift-click loop that would overshoot), and finish with exactly
/// the requested number of items in the player inventory and an empty grid.
#[tokio::test]
async fn agent_crafts_exact_planks_at_live_crafting_table() {
    let Ok(host) = env::var("MCAI_LIVE_SERVER_HOST") else {
        eprintln!("skipping live Agent crafting test: MCAI_LIVE_SERVER_HOST is not set");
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
    let rcon_password = env::var("MCAI_RCON_PASSWORD").expect("MCAI_RCON_PASSWORD is required");
    let username = "mcai_craft";
    let player_uuid = "00000000-0000-0000-0000-000000000046";
    // A corner of the flat world far from the other live probes, so their
    // parallel RCON fixtures cannot overlap this one.
    let table = BlockPos::new(101, 64, 100);
    let stand = [100.5, 64.0, 100.5];

    timeout_at(Instant::now() + Duration::from_secs(180), async {
        // The fixture corner is far from world spawn, so its chunks are not
        // loaded until something asks for them; an RCON setblock in an unloaded
        // chunk is silently refused ("That position is not loaded"). Force-load
        // the 5x5 chunk area first so the floor and table really exist.
        for command in [
            "forceload add 96 96 104 104",
            "fill 98 62 98 102 68 102 minecraft:air",
            "fill 98 63 98 102 63 102 minecraft:stone",
            "setblock 101 64 100 minecraft:crafting_table",
        ] {
            let response = rcon_command(&rcon_host, rcon_port, &rcon_password, command).await;
            assert!(
                !response.to_ascii_lowercase().contains("error"),
                "RCON failed to prepare crafting fixture with {command}: {response}"
            );
        }

        let runtime = mcagent_core::runtime::ClientRuntime::connect(&host, port)
            .await
            .expect("connect live crafting ClientRuntime");
        let mut session = AgentSession::new(runtime).expect("construct crafting AgentSession");
        session
            .runtime_mut()
            .begin_login(&host, port, username, player_uuid)
            .await
            .expect("begin crafting Vanilla login");
        wait_for_login_and_inventory(&mut session).await;

        let _teleport = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            &format!("tp {username} {} {} {} 0 0", stand[0], stand[1], stand[2]),
        )
        .await;
        wait_for_player_position(&mut session, stand).await;

        let clear = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            &format!("clear {username}"),
        )
        .await;
        assert!(
            !clear.to_ascii_lowercase().contains("error"),
            "RCON failed to clear inventory before crafting: {clear}"
        );

        // The crafting table must be present in the client's loaded world
        // before the right-click can be validated.
        let fixture_deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let table_loaded = session
                .runtime()
                .state()
                .world()
                .block_state(BlockPosition::new(table.x, table.y, table.z))
                .ok()
                .flatten()
                .is_some_and(|state| state != 0);
            if table_loaded {
                break;
            }
            assert!(
                Instant::now() < fixture_deadline,
                "timed out waiting for the crafting table block to load at {:?}",
                table
            );
            let update = next_update(&mut session, fixture_deadline).await;
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            answer_control(&session, update.packet.state, name, &data).await;
        }

        let opened = session
            .interact_block(table, Face::West, [0.0, 0.5, 0.5], false, Hand::Main)
            .await
            .expect("right-click the live crafting table");
        assert_eq!(opened["status"], "sent");

        let oak_log_id = mcagent_core::player::inventory::vanilla_item_id("oak_log").unwrap();
        let oak_planks_id = mcagent_core::player::inventory::vanilla_item_id("oak_planks").unwrap();

        // Wait for the server-opened crafting window and its 46-slot content.
        let deadline = Instant::now() + Duration::from_secs(20);
        let window_id = loop {
            let ready = session
                .runtime()
                .state()
                .inventory()
                .opened_window()
                .and_then(|id| {
                    session
                        .runtime()
                        .state()
                        .inventory()
                        .window(id)
                        .map(|window| (id, window))
                })
                .filter(|(_, window)| {
                    window.inventory_type_key.as_deref() == Some("minecraft:crafting")
                        && window.container.slots.len() == 46
                })
                .map(|(id, _)| id);
            if let Some(id) = ready {
                break id;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for the server-opened crafting table"
            );
            let update = next_update(&mut session, deadline).await;
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            answer_control(&session, update.packet.state, name, &data).await;
        };

        let seed = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            &format!("item replace entity {username} hotbar.0 with minecraft:oak_log 3"),
        )
        .await;
        assert!(
            !seed.to_ascii_lowercase().contains("error"),
            "RCON failed to seed crafting logs: {seed}"
        );

        // Wait until the three logs are visible in the crafting window hotbar.
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let synced = session
                .runtime()
                .state()
                .inventory()
                .window(window_id)
                .is_some_and(|window| {
                    window.container.slots[37].item_id == oak_log_id
                        && window.container.slots[37].count == 3
                });
            if synced {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for the seeded oak logs in the crafting window"
            );
            let update = next_update(&mut session, deadline).await;
            let name = update.packet.name.as_deref().unwrap_or("<unknown>");
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            answer_control(&session, update.packet.state, name, &data).await;
        }

        // Two logs' worth of planks = exactly 8 planks. Three logs are in the
        // inventory, so a shift-click loop would have produced 12.
        let started = session
            .call_tool(
                "craft_item",
                &json!({ "item": "minecraft:oak_planks", "count": 8 }),
            )
            .await
            .expect("craft_item should accept the planks plan");
        assert_eq!(started["status"], "accepted", "unexpected plan: {started}");
        assert_eq!(started["result_per_craft"], 4);
        assert_eq!(started["crafts_target"], 2);

        let deadline = Instant::now() + Duration::from_secs(60);
        let mut last_crafting = json!(null);
        let mut outcome = None;
        while Instant::now() < deadline {
            let tick = session.tick().await.expect("advance crafting tick");
            last_crafting = tick["crafting"].clone();
            match last_crafting["status"].as_str() {
                Some("done") => {
                    outcome = Some("done");
                    break;
                }
                Some("failed") => {
                    outcome = Some("failed");
                    break;
                }
                _ => {}
            }
            drain_updates_for_settle_window(&mut session, Duration::from_millis(100)).await;
        }
        assert_eq!(
            outcome,
            Some("done"),
            "craft_item never finished: last crafting status {last_crafting}"
        );
        eprintln!("MCAI craft_item finished: {last_crafting}");

        // The client's authoritative view must hold exactly 8 planks in the
        // player inventory, an empty cursor, and an empty crafting grid.
        let snapshot = session.inventory_snapshot();
        let window = snapshot["active_window"].clone();
        assert_eq!(window["window_id"], json!(window_id));
        let mut planks = 0_i64;
        for slot in 10..46 {
            let stack = &window["slots"][slot]["stack"];
            if stack["item_id"] == json!(oak_planks_id) {
                planks += stack["count"].as_i64().unwrap_or(0);
            }
        }
        assert_eq!(planks, 8, "crafted planks count mismatch: {window}");
        for slot in 0..10 {
            assert_eq!(
                window["slots"][slot]["stack"]["empty"],
                json!(true),
                "crafting slot {slot} is not empty after the task: {window}"
            );
        }
        assert_eq!(window["cursor"]["empty"], json!(true));

        // And the server must agree: exactly 8 planks exist in the inventory,
        // and the unused log went back into it.
        let server_planks = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            &format!("clear {username} minecraft:oak_planks 0"),
        )
        .await;
        assert!(
            server_planks.contains("Found 8"),
            "server should hold exactly 8 crafted planks: {server_planks}"
        );
        let server_logs = rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            &format!("clear {username} minecraft:oak_log 0"),
        )
        .await;
        assert!(
            server_logs.contains("Found 1"),
            "the unused log must be returned to the inventory: {server_logs}"
        );

        let closed = session
            .call_tool("close_container", &json!({}))
            .await
            .expect("close the crafting table after the probe");
        assert_eq!(closed["status"], "sent");
    })
    .await
    .expect("live Agent crafting probe exceeded its time budget");
}

/// Login completion does not imply the first Update Health has been consumed.
/// Keep draining updates until the session holds an authoritative health value.
async fn wait_for_synchronized_health(session: &mut AgentSession) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if session.observe()["player"]["health"].is_number() {
            return;
        }
        let update = next_update(session, deadline).await;
        let name = update.packet.name.as_deref().unwrap_or("<unknown>");
        let data = update.packet.data.as_ref().cloned().unwrap_or_default();
        answer_control(session, update.packet.state, name, &data).await;
    }
}

/// A real death must not leave the bot lying on the death screen forever:
/// after the vanilla 1.5 s death-screen delay the session must send the
/// `perform_respawn` client command, the server must respawn the player, and
/// the session must observe live health and an authoritative position again.
#[tokio::test]
async fn agent_auto_respawns_after_vanilla_death() {
    let Ok(host) = env::var("MCAI_LIVE_SERVER_HOST") else {
        eprintln!("skipping live Agent respawn test: MCAI_LIVE_SERVER_HOST is not set");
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
    let rcon_password = env::var("MCAI_RCON_PASSWORD").expect("MCAI_RCON_PASSWORD is required");
    let username = "mcai_respawn";
    let player_uuid = "00000000-0000-0000-0000-000000000045";

    timeout_at(Instant::now() + Duration::from_secs(180), async {
        let runtime = mcagent_core::runtime::ClientRuntime::connect(&host, port)
            .await
            .expect("connect live respawn ClientRuntime");
        let mut session = AgentSession::new(runtime).expect("construct respawn AgentSession");
        session
            .runtime_mut()
            .begin_login(&host, port, username, player_uuid)
            .await
            .expect("begin respawn Vanilla login");
        wait_for_login_and_inventory(&mut session).await;
        wait_for_synchronized_health(&mut session).await;

        let alive = session.observe();
        let alive_health = alive["player"]["health"]
            .as_f64()
            .expect("server synchronized living health");
        assert!(alive_health > 0.0, "player was not alive: {alive}");

        let kill_command = format!("kill {username}");
        let kill = rcon_command(&rcon_host, rcon_port, &rcon_password, &kill_command).await;
        assert!(!kill.to_ascii_lowercase().contains("error"));

        let mut dead_seen = false;
        let mut respawn_requests = 0_u32;
        let mut respawned = false;
        let deadline = Instant::now() + Duration::from_secs(60);
        while Instant::now() < deadline {
            let tick = session.tick().await.expect("advance respawn probe tick");
            if tick["respawn_requested"] == json!(true) {
                respawn_requests += 1;
            }
            drain_updates_for_settle_window(&mut session, Duration::from_millis(100)).await;
            let observed = session.observe();
            let health = observed["player"]["health"].as_f64();
            if health.is_some_and(|health| health <= 0.0) {
                dead_seen = true;
            }
            let alive_again = health.is_some_and(|health| health > 0.0);
            if dead_seen && alive_again && observed["position_ready"] == json!(true) {
                respawned = true;
                break;
            }
        }

        assert!(
            dead_seen,
            "the session never observed the server-reported death"
        );
        assert!(respawn_requests >= 1, "no vanilla perform_respawn was sent");
        assert!(respawned, "the server never respawned the dead player");
        let after = session.observe();
        let after_health = after["player"]["health"].as_f64();
        assert!(after_health.is_some_and(|health| health > 0.0));
    })
    .await
    .expect("live Agent respawn probe exceeded its time budget");
}

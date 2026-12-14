//! Live navigation probe against a disposable Vanilla 1.21.1 server.
//!
//! This drives `AgentSession` navigation on a *real* loaded world, closing the
//! gap between the synthetic-unit-tested navigator and an actual client:
//! `navigate_to` plans from live chunks, every `tick_navigation` emits one
//! vanilla movement packet, and authoritative server position corrections
//! rebase the pilot through `next_update`.
//!
//! The route is reached by real client movement only — no `/tp`, `/give` or
//! other game commands drive the walk. RCON is used solely to lay a
//! deterministic floor and set the spawn, exactly as in the raycast probe.

use std::{env, time::Duration};

use mcagent_agent::AgentSession;
use mcagent_core::{
    player::state::GameMode,
    protocol::schema::ProtocolState,
    runtime::{ClientPacketUpdate, ClientRuntime},
    world::state::BlockPosition,
};
use mcagent_nav::astar::Node;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    time::{Instant, timeout_at},
};

const USERNAME: &str = "mcai_nav";
const PLAYER_UUID: &str = "00000000-0000-0000-0000-000000000044";
const START: [f64; 3] = [0.5, 64.0, 0.5];
/// `Node.y` is the feet block (air the player stands in), one above the floor.
/// Floor is at y=63, so standing nodes are y=64. The goal is deliberately far
/// enough that it starts unloaded: the bot advances in stages — plan to the
/// loaded edge, walk, let the server stream in the next chunks, then replan
/// from fresh world data until it reaches the distant goal.
const GOAL_Z: i32 = 20;
const GOAL: Node = Node::new(0, 64, GOAL_Z);
const WAYPOINT_STEP: i32 = 4;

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
            // Vanilla pauses chunk streaming until this acknowledgement.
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
            panic!("server disconnected navigation probe: {data}");
        }
        _ => {}
    }
}

async fn next_update(session: &mut AgentSession, deadline: Instant) -> ClientPacketUpdate {
    timeout_at(deadline, session.next_update())
        .await
        .expect("timed out waiting for live server packet")
        .expect("decode and apply live server packet")
        .expect("server keeps AgentSession connection open")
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

/// Physics reads one cell beyond the player AABB while collecting colliders.
const CORRIDOR_COLLISION_MARGIN: i32 = 1;

/// One cell in the collision-query neighborhood around a navigation segment.
#[derive(Debug)]
struct CorridorCell {
    x: i32,
    z: i32,
    floor: Option<i32>,
    feet: Option<i32>,
    head: Option<i32>,
    above: Option<i32>,
}

/// Return the loaded collision-query neighborhood for one route segment.
///
/// Physics expands the player's AABB by one cell while collecting potential
/// colliders. Checking only x=0 makes a partial chunk look like a complete floor;
/// require the full adjacent X/Z cells and the body/head clearance as well.
fn corridor_segment_snapshot(session: &AgentSession, from_z: i32, to_z: i32) -> Vec<CorridorCell> {
    let world = session.runtime().state().world();
    let min_z = from_z.saturating_sub(CORRIDOR_COLLISION_MARGIN);
    let max_z = to_z.saturating_add(CORRIDOR_COLLISION_MARGIN);
    (-CORRIDOR_COLLISION_MARGIN..=CORRIDOR_COLLISION_MARGIN)
        .flat_map(|x| {
            (min_z..=max_z).map(move |z| {
                let state = |y| {
                    world
                        .block_state(BlockPosition::new(x, y, z))
                        .ok()
                        .flatten()
                };
                CorridorCell {
                    x,
                    z,
                    floor: state(63),
                    feet: state(64),
                    head: state(65),
                    above: state(66),
                }
            })
        })
        .collect()
}

fn corridor_segment_is_loaded(session: &AgentSession, from_z: i32, to_z: i32) -> bool {
    let min_z = from_z.saturating_sub(CORRIDOR_COLLISION_MARGIN);
    let max_z = to_z.saturating_add(CORRIDOR_COLLISION_MARGIN);
    corridor_segment_snapshot(session, from_z, to_z)
        .into_iter()
        .all(|cell| {
            let in_collision_neighborhood =
                (-CORRIDOR_COLLISION_MARGIN..=CORRIDOR_COLLISION_MARGIN).contains(&cell.x)
                    && (min_z..=max_z).contains(&cell.z);
            in_collision_neighborhood
                && cell.floor == Some(1)
                && cell.feet == Some(0)
                && cell.head == Some(0)
                && cell.above == Some(0)
        })
}

async fn wait_for_loaded_segment(session: &mut AgentSession, from_z: i32, to_z: i32) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !corridor_segment_is_loaded(session, from_z, to_z) {
        let update_result = timeout_at(deadline, session.next_update()).await;
        let update = match update_result {
            Ok(Ok(Some(update))) => update,
            Ok(Ok(None)) => panic!(
                "server closed while loading corridor z={from_z}..={to_z}: {:?}",
                corridor_segment_snapshot(session, from_z, to_z)
            ),
            Ok(Err(error)) => {
                panic!("failed decoding world update for corridor z={from_z}..={to_z}: {error:?}")
            }
            Err(error) => panic!(
                "timed out loading corridor z={from_z}..={to_z}: {:?} ({error})",
                corridor_segment_snapshot(session, from_z, to_z)
            ),
        };
        let name = update.packet.name.as_deref().unwrap_or("<unknown>");
        let data = update.packet.data.as_ref().cloned().unwrap_or_default();
        answer_control(session, update.packet.state, name, &data).await;
    }
}

/// Consume everything the server sends within one movement window so that
/// authoritative position corrections reach the pilot before the next tick.
async fn drain_updates(session: &mut AgentSession, window: Duration) {
    let end = Instant::now() + window;
    while let Ok(Ok(Some(update))) = timeout_at(end, session.next_update()).await {
        let name = update
            .packet
            .name
            .as_deref()
            .unwrap_or("<unknown>")
            .to_owned();
        let data = update.packet.data.as_ref().cloned().unwrap_or_default();
        answer_control(session, update.packet.state, &name, &data).await;
    }
}

#[tokio::test]
async fn agent_navigation_reaches_a_goal_on_a_live_vanilla_world() {
    let Ok(host) = env::var("MCAI_LIVE_SERVER_HOST") else {
        eprintln!("skipping live navigation test: MCAI_LIVE_SERVER_HOST is not set");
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

    timeout_at(Instant::now() + Duration::from_secs(180), async {
        // Deterministic corridor: floor at y=63, feet at y=64. Spawn near the
        // start so the server does not reject the post-login placement.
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
            "fill -2 60 -2 2 63 24 minecraft:stone",
        )
        .await;
        // The preceding live_raycast probe leaves a Shulker at (0,65,4).
        // Both probes share this disposable server, so clear the full player
        // volume before the navigation test checks its corridor for air.
        rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "fill -2 64 -2 2 66 24 minecraft:air",
        )
        .await;
        rcon_command(
            &rcon_host,
            rcon_port,
            &rcon_password,
            "setworldspawn 0 64 0",
        )
        .await;
        rcon_command(&rcon_host, rcon_port, &rcon_password, "gamerule spawnRadius 0").await;

        let runtime = ClientRuntime::connect(&host, port)
            .await
            .expect("connect live ClientRuntime");
        let mut session = AgentSession::new(runtime).expect("construct AgentSession");
        session
            .runtime_mut()
            .begin_login(&host, port, USERNAME, PLAYER_UUID)
            .await
            .expect("begin vanilla login");

        wait_for_login_and_inventory(&mut session).await;

        // The configured vanilla spawn is exactly START. Avoid teleporting
        // to the same coordinates: Vanilla may emit no position correction for
        // a no-op teleport, which would leave a packet-driven wait with nothing
        // to consume. Assert the authoritative spawn sample instead.
        let spawn = session.runtime().kinematics().movement;
        assert!(
            (spawn.x - START[0]).abs() < 0.06
                && (spawn.y - START[1]).abs() < 0.06
                && (spawn.z - START[2]).abs() < 0.06,
            "vanilla spawn did not match START: ({:.3}, {:.3}, {:.3})",
            spawn.x,
            spawn.y,
            spawn.z
        );

        // Stage-by-stage advance toward the far goal ("边跑边规划"). The brain
        // picks a nearby waypoint inside the currently loaded/simulated radius,
        // the pilot drives there by real vanilla movement, then the brain picks
        // the next waypoint from freshly streamed chunks. This keeps each plan
        // short and valid, avoids route-through-void, and lets the destination
        // be changed mid-run just by changing the final goal.
        let deadline = Instant::now() + Duration::from_secs(150);
        let mut current_z = START[2].floor() as i32;
        let mut saw_moving = false;
        let mut saw_settling = false;
        let mut planning_retries = 0u32;
        let mut segments = 0;

        while current_z < GOAL_Z {
            if Instant::now() > deadline {
                panic!("staged navigation did not reach z={GOAL_Z} before deadline (stuck at {current_z})");
            }
            let next_z = (current_z + WAYPOINT_STEP).min(GOAL_Z);
            let waypoint = Node::new(0, GOAL.y, next_z);
            wait_for_loaded_segment(&mut session, current_z, next_z).await;

            if segments == 0 {
                // Survey only after the chunk-batch barrier and corridor
                // assertions, so diagnostics reflect the synchronized world.
                let survey = session
                    .call_tool("survey_terrain", &json!({ "radius": 6 }))
                    .await
                    .expect("survey_terrain after corridor load");
                eprintln!("NAV SURVEY AFTER LOAD: {survey}");
            }

            let accepted = session
                .call_tool(
                    "navigate_to",
                    &json!({ "x": waypoint.x, "y": waypoint.y, "z": waypoint.z }),
                )
                .await
                .expect("navigate_to should be accepted");
            assert_eq!(
                accepted["status"], "accepted",
                "navigate_to waypoint {next_z} was rejected: {accepted}"
            );

            // Drive this segment one tick per movement window. Authoritative
            // position corrections and newly streamed chunks arrive via next_update.
            let mut last_status = Value::Null;
            loop {
                if Instant::now() > deadline {
                    panic!("waypoint z={next_z} did not converge; last status: {last_status}");
                }
                let tick = session.tick_navigation().await.expect("tick_navigation");
                last_status = tick.clone();
                match tick["status"].as_str().unwrap_or("") {
                    "moving" => saw_moving = true,
                    "settling" => saw_settling = true,
                    "edge_done" => {}
                    // A bounded planning slice is not a failed route. Pilot
                    // retains its A* frontier and resumes it on the next tick.
                    "planning" => planning_retries = planning_retries.saturating_add(1),
                    "arrived" => break,
                    "failed" => panic!("navigation to waypoint z={next_z} failed: {tick}"),
                    other => panic!("unexpected navigation status {other:?}: {tick}"),
                }
                drain_updates(&mut session, Duration::from_millis(60)).await;
            }

            // Trust the server, not the pilot's paper arrival: confirm the
            // authoritative position actually advanced to this waypoint.
            let movement = session.runtime().kinematics().movement;
            let reached = movement.z;
            assert!(
                reached >= f64::from(next_z) - 1.5,
                "server did not accept movement to waypoint z={next_z}: player z={reached:.2}"
            );
            current_z = next_z;
            segments += 1;
            // Let the next chunks stream in before planning the following leg.
            drain_updates(&mut session, Duration::from_millis(200)).await;
        }

        eprintln!(
            "live navigation planning retries before/through movement: {planning_retries}"
        );
        assert!(
            saw_moving,
            "pilot never emitted a movement tick; route was not driven on the live world"
        );
        assert!(
            saw_settling,
            "the live waypoint entered its goal cell airborne but never emitted a neutral landing tick"
        );
        assert!(segments >= 2, "expected multi-stage advance, got {segments} segment(s)");

        // Final arrival must be confirmed by the authoritative server position.
        let movement = session.runtime().kinematics().movement;
        let dx = movement.x - (f64::from(GOAL.x) + 0.5);
        let dz = movement.z - (f64::from(GOAL.z) + 0.5);
        let distance = (dx * dx + dz * dz).sqrt();
        assert!(
            distance < 1.5,
            "server did not accept arrival at goal: player=({:.2},{:.2}) goal=({:.2},{:.2}) dist={distance:.2}",
            movement.x,
            movement.z,
            f64::from(GOAL.x) + 0.5,
            f64::from(GOAL.z) + 0.5,
        );
    })
    .await
    .expect("live navigation probe exceeded its time budget");
}

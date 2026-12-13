//! Live navigation on *natural* terrain (no RCON floor, no teleport).
//!
//! The corridor probe in `live_navigation.rs` lays a stone floor with RCON and
//! teleports the player to a flat start, so it never exercises the navigator on
//! the terrain a real server generates. On a phone against a real world the bot
//! was observed to accept `navigate_to` and then never move, because planning
//! from natural, partially-loaded terrain behaves differently.
//!
//! This probe never fills blocks or teleports the player. It navigates from
//! wherever the server spawned the player and asserts that the authoritative
//! server position actually changes. If natural terrain cannot be planned, the
//! failure and its planner reason are printed instead of silently passing.

use std::{env, time::Duration};

use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};

use mcagent_agent::AgentSession;
use mcagent_core::{protocol::schema::ProtocolState, runtime::ClientRuntime};
use serde_json::{Value, json};
use tokio::time::{Instant, timeout_at};

const USERNAME: &str = "mcai_navnatural";
const PLAYER_UUID: &str = "00000000-0000-0000-0000-000000000045";
const POSITION_OBJECTIVE: &str = "mcai_natural";

async fn rcon_read(stream: &mut TcpStream) -> (i32, i32, String) {
    let mut length = [0_u8; 4];
    stream
        .read_exact(&mut length)
        .await
        .expect("read RCON packet length");
    let length =
        usize::try_from(i32::from_le_bytes(length)).expect("RCON packet length is non-negative");
    assert!(
        (10..=4096).contains(&length),
        "RCON response length is bounded: {length}"
    );
    let mut packet = vec![0_u8; length];
    stream
        .read_exact(&mut packet)
        .await
        .expect("read RCON packet");
    let request_id = i32::from_le_bytes(packet[0..4].try_into().unwrap());
    let packet_type = i32::from_le_bytes(packet[4..8].try_into().unwrap());
    let text_end = packet[8..]
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(packet.len() - 8);
    let response = String::from_utf8_lossy(&packet[8..8 + text_end]).into_owned();
    (request_id, packet_type, response)
}

async fn rcon_send(stream: &mut TcpStream, request_id: i32, packet_type: i32, payload: &str) {
    let mut body = Vec::with_capacity(10 + payload.len());
    body.extend_from_slice(&request_id.to_le_bytes());
    body.extend_from_slice(&packet_type.to_le_bytes());
    body.extend_from_slice(payload.as_bytes());
    body.extend_from_slice(&[0, 0]);

    let mut packet = Vec::with_capacity(body.len() + 4);
    packet.extend_from_slice(&(body.len() as i32).to_le_bytes());
    packet.extend_from_slice(&body);
    stream.write_all(&packet).await.expect("write RCON packet");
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

async fn ensure_position_objective(host: &str, port: u16, password: &str) {
    let response = rcon_command(
        host,
        port,
        password,
        &format!("scoreboard objectives add {POSITION_OBJECTIVE} dummy"),
    )
    .await;
    let lower = response.to_ascii_lowercase();
    assert!(
        response.contains("Created new objective") || lower.contains("already exists"),
        "could not initialize the natural-navigation position objective: {response:?}"
    );
}

async fn rcon_position_axis(host: &str, port: u16, password: &str, axis: &str, index: u8) -> f64 {
    let holder = format!("mcai_natural_{axis}");
    let store = format!(
        "execute store result score {holder} {POSITION_OBJECTIVE} run data get entity {USERNAME} Pos[{index}] 1000"
    );
    rcon_command(host, port, password, &store).await;
    let output = rcon_command(
        host,
        port,
        password,
        &format!("scoreboard players get {holder} {POSITION_OBJECTIVE}"),
    )
    .await;
    let scaled = output
        .split_whitespace()
        .find_map(|part| part.parse::<i64>().ok())
        .unwrap_or_else(|| panic!("RCON position score is not numeric: {output:?}"));
    scaled as f64 / 1000.0
}

async fn rcon_position(host: &str, port: u16, password: &str) -> [f64; 3] {
    [
        rcon_position_axis(host, port, password, "x", 0).await,
        rcon_position_axis(host, port, password, "y", 1).await,
        rcon_position_axis(host, port, password, "z", 2).await,
    ]
}

fn terrain_goal_candidates(survey: &Value, start: [f64; 3]) -> Vec<((i32, i32, i32), f64, f64)> {
    let mut candidates = Vec::new();
    let Some(columns) = survey["columns"].as_array() else {
        return candidates;
    };

    for column in columns {
        if !column["standable"].as_bool().unwrap_or(false) {
            continue;
        }
        // `kind` is the cell at the player's current body height. A water
        // column can therefore report `kind=air` when its surface is below
        // the player. Candidate safety must use the actual landing cell.
        if matches!(
            column["surface_kind"].as_str(),
            Some("unknown" | "lava" | "water" | "hazard")
        ) {
            continue;
        }
        let (Some(x), Some(z), Some(surface_y)) = (
            column["position"]["x"].as_i64(),
            column["position"]["z"].as_i64(),
            column["surface_y"].as_f64(),
        ) else {
            continue;
        };
        let (Ok(x), Ok(z)) = (i32::try_from(x), i32::try_from(z)) else {
            continue;
        };
        let goal_y = surface_y.floor() as i32;
        // surface_y is a world-space feet height; its floored block-cell
        // coordinate is not an elevation measurement. Near an integer boundary,
        // e.g. 62.999999 vs a player at 63.0, voxel indices differ by one while
        // the physical height difference is effectively zero.
        let elevation_delta = surface_y - start[1];
        if elevation_delta.abs() < 0.7 || elevation_delta.abs() > 4.0 {
            continue;
        }
        let dx = f64::from(x) + 0.5 - start[0];
        let dz = f64::from(z) + 0.5 - start[2];
        let horizontal_distance = dx.hypot(dz);
        if !(3.0..=8.0).contains(&horizontal_distance) {
            continue;
        }
        candidates.push(((x, goal_y, z), elevation_delta, horizontal_distance));
    }

    // Prefer the smallest real elevation change first. A farther ledge or
    // cliff may be a valid target but disconnected by trees, ravines or walls;
    // short one-block changes give the live test a fair reachability probe
    // without silently degrading to a same-height walk.
    candidates.sort_by(|left, right| {
        left.1
            .abs()
            .total_cmp(&right.1.abs())
            .then_with(|| left.2.total_cmp(&right.2))
    });
    candidates.dedup_by_key(|candidate| candidate.0);
    candidates
}

#[test]
fn terrain_goal_candidates_measure_world_height_not_voxel_index() {
    let survey = json!({
        "columns": [
            {
                "standable": true,
                "kind": "air",
                "position": { "x": 3, "z": 0 },
                "surface_y": 62.999999,
                "surface_kind": "air"
            },
            {
                "standable": true,
                "kind": "air",
                "position": { "x": -3, "z": 0 },
                "surface_y": 62.0,
                "surface_kind": "air"
            },
            {
                "standable": true,
                "kind": "air",
                "position": { "x": 0, "z": 3 },
                "surface_y": 62.0,
                "surface_kind": "water"
            }
        ]
    });
    let candidates = terrain_goal_candidates(&survey, [0.5, 63.0, 0.5]);
    assert_eq!(
        candidates.len(),
        1,
        "water landing surfaces are not dry elevation goals"
    );
    assert_eq!(candidates[0].0, (-3, 62, 0));
    assert!((candidates[0].1 + 1.0).abs() < 1.0e-9);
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
                .expect("decline login plugin request");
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
            session
                .runtime()
                .send_packet("chunk_batch_received", &json!({ "chunksPerTick": 7.0 }))
                .await
                .expect("acknowledge completed natural-world chunk batch");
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
                .expect("decline resource pack");
        }
        (_, "disconnect" | "kick_disconnect") => {
            panic!("server disconnected natural-terrain probe: {data}");
        }
        _ => {}
    }
}

async fn drain_updates(session: &mut AgentSession, window: Duration) {
    let end = Instant::now() + window;
    loop {
        let update = timeout_at(end, session.next_update()).await;
        match update {
            Ok(Ok(Some(update))) => {
                let packet = update.packet;
                let name = packet.name.clone().unwrap_or_default();
                let data = packet.data.clone().unwrap_or(Value::Null);
                answer_control(session, packet.state, &name, &data).await;
            }
            Ok(Ok(None)) => panic!("server closed during natural-terrain navigation"),
            Ok(Err(error)) => panic!("failed to process natural-world packet: {error:?}"),
            Err(_) => break,
        }
    }
}

async fn wait_for_login(session: &mut AgentSession) {
    let deadline = Instant::now() + Duration::from_secs(90);
    let mut joined = false;
    loop {
        if joined && session.runtime().has_authoritative_position() {
            return;
        }
        // Block on a real packet rather than polling with a short window: the
        // login/configuration handshake needs every packet answered in order.
        let update = timeout_at(deadline, session.next_update())
            .await
            .expect("timed out waiting for live server packet")
            .expect("decode and apply live server packet")
            .expect("server keeps connection open");
        let name = update.packet.name.as_deref().unwrap_or("<unknown>");
        let data = update.packet.data.clone().unwrap_or(Value::Null);
        if update.packet.state == ProtocolState::Play && name == "login" {
            joined = true;
        }
        answer_control(session, update.packet.state, name, &data).await;
    }
}

/// Requires a live 1.21.1 server. Ignored by default so plain `cargo test`
/// stays hermetic; the live workflow runs it with `--ignored`.
#[tokio::test]
#[ignore = "requires a live Minecraft server"]
async fn natural_terrain_navigation_moves_across_real_generated_elevation() {
    let host = env::var("MCAI_LIVE_SERVER_HOST").expect("MCAI_LIVE_SERVER_HOST is required");
    let port = env::var("MCAI_LIVE_SERVER_PORT")
        .expect("MCAI_LIVE_SERVER_PORT is required")
        .parse::<u16>()
        .expect("MCAI_LIVE_SERVER_PORT must be a u16");
    let rcon_host = env::var("MCAI_RCON_HOST").expect("MCAI_RCON_HOST is required");
    let rcon_port = env::var("MCAI_RCON_PORT")
        .expect("MCAI_RCON_PORT is required")
        .parse::<u16>()
        .expect("MCAI_RCON_PORT must be a u16");
    let rcon_password = env::var("MCAI_RCON_PASSWORD").expect("MCAI_RCON_PASSWORD is required");

    timeout_at(Instant::now() + Duration::from_secs(240), async {
        ensure_position_objective(&rcon_host, rcon_port, &rcon_password).await;

        let runtime = ClientRuntime::connect(&host, port)
            .await
            .expect("connect natural-world ClientRuntime");
        let mut session = AgentSession::new(runtime).expect("construct AgentSession");
        session
            .runtime_mut()
            .begin_login(&host, port, USERNAME, PLAYER_UUID)
            .await
            .expect("begin vanilla natural-world login");

        wait_for_login(&mut session).await;
        // The client must acknowledge every chunk batch; otherwise it can stay
        // on the first spawn batch and mistake unseen columns for empty space.
        drain_updates(&mut session, Duration::from_secs(8)).await;

        let initial_client = session.runtime().kinematics().movement;
        let start = [initial_client.x, initial_client.y, initial_client.z];
        let initial_server = rcon_position(&rcon_host, rcon_port, &rcon_password).await;
        println!("normal-world spawn client={start:?}, RCON={initial_server:?}");
        let spawn_delta = (0..3)
            .map(|axis| (start[axis] - initial_server[axis]).powi(2))
            .sum::<f64>()
            .sqrt();
        assert!(
            spawn_delta < 1.5,
            "client spawn position did not converge to the server: client={start:?}, RCON={initial_server:?}"
        );

        // Wait for a fully generated neighbourhood and select a standable
        // column whose surface differs from spawn by at least one block. The
        // test therefore cannot silently degrade into another same-height walk.
        let mut candidates = Vec::new();
        let survey_deadline = Instant::now() + Duration::from_secs(30);
        while candidates.is_empty() {
            let survey = session
                .survey_terrain(8)
                .expect("survey generated natural terrain");
            let last_unknown = survey["columns"]
                .as_array()
                .map(|columns| {
                    columns
                        .iter()
                        .filter(|column| column["kind"] == "unknown")
                        .count()
                })
                .unwrap_or(0);
            candidates = terrain_goal_candidates(&survey, start);
            println!(
                "natural survey: unknown_columns={last_unknown}, elevation_candidates={}",
                candidates.len()
            );
            if let Some(columns) = survey["columns"].as_array() {
                for column in columns {
                    let offset = &column["offset"];
                    let dx = offset["x"].as_i64().unwrap_or(0);
                    let dz = offset["z"].as_i64().unwrap_or(0);
                    if dx.abs() <= 2 && dz.abs() <= 2 {
                        println!(
                            "  local dx={dx:+} dz={dz:+} kind={} surface={} standable={} pit={} step={} climbable={}",
                            column["kind"],
                            column["surface_y"],
                            column["standable"],
                            column["is_pit"],
                            column["is_step_up"],
                            column["climbable"],
                        );
                    }
                }
                println!(
                    "  first elevation candidates: {:?}",
                    candidates.iter().take(8).collect::<Vec<_>>()
                );
            }
            if !candidates.is_empty() {
                break;
            }
            assert!(
                Instant::now() < survey_deadline,
                "normal world had no loaded, standable goal with a real elevation change;                  unknown_columns={last_unknown}, survey={survey}"
            );
            drain_updates(&mut session, Duration::from_secs(2)).await;
        }

        let mut failures = Vec::new();
        let mut reached = None;
        for (goal, elevation_delta, horizontal_distance) in candidates.iter().take(12).copied() {
            println!(
                "trying natural terrain goal={goal:?}, elevation_delta={elevation_delta},                  horizontal_distance={horizontal_distance:.2}"
            );
            let accepted = session
                .call_tool(
                    "navigate_to",
                    &json!({ "x": goal.0, "y": goal.1, "z": goal.2 }),
                )
                .await
                .expect("navigate_to on generated terrain");
            assert_eq!(
                accepted["status"], "accepted",
                "navigation rejected natural terrain goal {goal:?}: {accepted}"
            );

            let route_deadline = Instant::now() + Duration::from_secs(18);
            let mut last = Value::Null;
            let mut saw_moving = false;
            loop {
                if Instant::now() >= route_deadline {
                    failures.push(format!(
                        "goal={goal:?}, timed out, last={last}"
                    ));
                    session.cancel_navigation();
                    break;
                }
                let tick = session
                    .tick_navigation()
                    .await
                    .expect("tick navigation on generated terrain");
                last = tick.clone();
                match tick["status"].as_str().unwrap_or("") {
                    "planning" => {}
                    "moving" => saw_moving = true,
                    "edge_done" => {}
                    "arrived" => {
                        reached = Some((goal, elevation_delta, saw_moving, tick));
                        break;
                    }
                    "failed" => {
                        failures.push(format!("goal={goal:?}, planner={tick}"));
                        break;
                    }
                    other => panic!("unexpected natural navigation status {other:?}: {tick}"),
                }
                drain_updates(&mut session, Duration::from_millis(60)).await;
            }
            if reached.is_some() {
                break;
            }
        }

        let (goal, elevation_delta, saw_moving, arrival) = reached.unwrap_or_else(|| {
            panic!(
                "no natural elevated goal was reachable; tried={} failures={failures:#?}",
                candidates.len().min(12)
            )
        });
        assert!(
            saw_moving,
            "pilot did not emit any movement tick on natural terrain: {arrival}"
        );

        // Let server corrections arrive, then read the entity's position from
        // the independent RCON observer. Local prediction alone is not enough.
        drain_updates(&mut session, Duration::from_millis(500)).await;
        let final_client = session.runtime().kinematics().movement;
        let final_server = rcon_position(&rcon_host, rcon_port, &rcon_password).await;
        let server_dx = final_server[0] - initial_server[0];
        let server_dy = final_server[1] - initial_server[1];
        let server_dz = final_server[2] - initial_server[2];
        let horizontal_moved = server_dx.hypot(server_dz);
        let final_goal_dx = final_server[0] - (f64::from(goal.0) + 0.5);
        let final_goal_dz = final_server[2] - (f64::from(goal.2) + 0.5);
        let final_goal_horizontal = final_goal_dx.hypot(final_goal_dz);
        let final_observation = session.observe();
        let final_survey = session
            .call_tool("survey_terrain", &json!({ "radius": 2 }))
            .await
            .expect("survey final landing state");
        let final_columns = final_survey["columns"]
            .as_array()
            .map(|columns| {
                columns
                    .iter()
                    .filter(|column| {
                        column["offset"]["x"].as_i64().unwrap_or(99).abs() <= 1
                            && column["offset"]["z"].as_i64().unwrap_or(99).abs() <= 1
                    })
                    .cloned()
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        println!(
            "natural navigation result: goal={goal:?}, requested_elevation_delta={elevation_delta},              RCON start={initial_server:?}, final={final_server:?}, client_final=({}, {}, {}),              horizontal_moved={horizontal_moved:.2}, final_goal_distance={final_goal_horizontal:.2}",
            final_client.x, final_client.y, final_client.z
        );
        println!(
            "landing diagnostic: observed_player={}, final_RCON={final_server:?}, centre_neighbourhood={final_columns:?}",
            final_observation["player"]
        );

        assert!(
            horizontal_moved > 2.0,
            "Vanilla server position did not advance: start={initial_server:?}, final={final_server:?}"
        );
        assert!(
            server_dy.abs() > 0.6,
            "the natural-world route did not traverse a real elevation change:              requested_delta={elevation_delta}, start={initial_server:?}, final={final_server:?}"
        );
        assert!(
            final_goal_horizontal < 2.0,
            "server did not arrive near the selected elevated goal {goal:?}: final={final_server:?}"
        );
    })
    .await
    .expect("normal-world terrain navigation probe exceeded its time budget");
}

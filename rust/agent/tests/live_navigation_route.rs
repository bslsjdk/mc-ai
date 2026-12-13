//! Auto-run route on a live server: one call, many waypoints.
//!
//! `navigate_to` takes one goal, so a course costs one tool round trip per leg
//! and the bot stands still between calls. `navigate_route` hands over the whole
//! ordered list at once and the tick loop arms each leg the moment the previous
//! one lands, which is what makes a run fast.
//!
//! This probe never fills blocks and never teleports the player. It surveys the
//! natural spawn, picks standable cells in a line, and asserts the player really
//! reaches the *last* waypoint while the intermediate legs are reported as
//! `waypoint` instead of `arrived`. A route that quietly stops after the first
//! leg would otherwise look like a pass.

use std::{env, time::Duration};

use mcagent_agent::AgentSession;
use mcagent_core::{
    protocol::schema::ProtocolState,
    runtime::{ClientPacketUpdate, ClientRuntime},
};
use serde_json::{Value, json};
use tokio::time::{Instant, timeout_at};

const USERNAME: &str = "mcai_navroute";
const PLAYER_UUID: &str = "00000000-0000-0000-0000-000000000046";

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
            Ok(Ok(Some(ClientPacketUpdate { packet, .. }))) => {
                let name = packet.name.clone().unwrap_or_default();
                let data = packet.data.clone().unwrap_or(Value::Null);
                answer_control(session, packet.state, &name, &data).await;
            }
            Ok(Ok(None)) => break,
            _ => break,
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
async fn an_auto_run_route_reaches_the_last_waypoint() {
    let host = env::var("MCAI_LIVE_SERVER_HOST").expect("MCAI_LIVE_SERVER_HOST is required");
    let port = env::var("MCAI_LIVE_SERVER_PORT")
        .expect("MCAI_LIVE_SERVER_PORT is required")
        .parse::<u16>()
        .expect("MCAI_LIVE_SERVER_PORT must be a u16");

    timeout_at(Instant::now() + Duration::from_secs(240), async {
        let runtime = ClientRuntime::connect(&host, port)
            .await
            .expect("connect live ClientRuntime");
        let mut session = AgentSession::new(runtime).expect("construct AgentSession");
        session
            .runtime_mut()
            .begin_login(&host, port, USERNAME, PLAYER_UUID)
            .await
            .expect("begin vanilla login");

        wait_for_login(&mut session).await;
        drain_updates(&mut session, Duration::from_secs(3)).await;

        let movement = session.runtime().kinematics().movement;
        let start = [movement.x, movement.y, movement.z];
        println!("route start at {start:?}");

        // Build the waypoint list from the survey, never from guessed offsets:
        // a hard-coded coordinate lands inside a tree or off a cliff and the
        // planner is then right to refuse it.
        //
        // The chain is built one step at a time instead of sorting by absolute
        // height. Natural spawns are often in a dip, so "only cells level with
        // the spawn" can be empty while a perfectly walkable staircase out of
        // the dip exists. Each leg may rise or drop at most one block, which is
        // exactly what the executor can climb.
        let survey = session.survey_terrain(6).expect("survey route terrain");
        let columns = survey["columns"].as_array().cloned().unwrap_or_default();
        let mut cells: Vec<(i32, i32, i32)> = Vec::new();
        for column in &columns {
            // Do NOT filter on `kind`: it describes the block at eye height, so
            // a cell you can stand on is reported as `air` (with `has_floor`
            // true and a real `surface_y`). Requiring `solid` selects exactly
            // the cells a player cannot occupy.
            let has_floor = column["has_floor"].as_bool().unwrap_or(false);
            let is_pit = column["is_pit"].as_bool().unwrap_or(true);
            if !has_floor || is_pit {
                continue;
            }
            let Some(surface) = column["surface_y"].as_f64() else {
                continue;
            };
            cells.push((
                column["position"]["x"].as_i64().unwrap_or(0) as i32,
                surface as i32,
                column["position"]["z"].as_i64().unwrap_or(0) as i32,
            ));
        }

        let mut current = (
            start[0].floor() as i32,
            start[1].floor() as i32,
            start[2].floor() as i32,
        );
        let mut waypoints: Vec<(i32, i32, i32)> = Vec::new();
        while waypoints.len() < 4 {
            let mut best: Option<(f64, (i32, i32, i32))> = None;
            for cell in &cells {
                let dx = f64::from(cell.0 - current.0);
                let dz = f64::from(cell.2 - current.2);
                let horizontal = (dx * dx + dz * dz).sqrt();
                if horizontal < 1.5 || horizontal > 4.0 {
                    continue;
                }
                if (cell.1 - current.1).abs() > 1 {
                    continue;
                }
                if waypoints.contains(cell) {
                    continue;
                }
                // Prefer the leg that gains the most ground while staying level.
                let score = horizontal - f64::from((cell.1 - current.1).abs()) * 2.0;
                if best.is_none_or(|(best_score, _)| score > best_score) {
                    best = Some((score, *cell));
                }
            }
            match best {
                Some((_, next)) => {
                    waypoints.push(next);
                    current = next;
                }
                None => break,
            }
        }
        let final_waypoint = waypoints.last().copied().unwrap_or((0, 0, 0));
        assert!(
            waypoints.len() >= 3,
            "need at least three walkable cells to build a route, got {} from {} survey              columns; spawn at {start:?}; first columns: {:?}",
            waypoints.len(),
            columns.len(),
            &columns[..columns.len().min(6)]
        );
        println!("route waypoints: {waypoints:?}");

        let payload = waypoints
            .iter()
            .map(|(x, y, z)| json!({ "x": x, "y": y, "z": z }))
            .collect::<Vec<_>>();
        let accepted = session
            .call_tool("navigate_route", &json!({ "waypoints": payload }))
            .await
            .expect("navigate_route call");
        assert_eq!(
            accepted["status"], "accepted",
            "navigate_route rejected: {accepted}"
        );
        assert_eq!(accepted["waypoints"], waypoints.len());

        let deadline = Instant::now() + Duration::from_secs(150);
        let mut legs_armed = 0usize;
        let mut last = Value::Null;
        loop {
            assert!(
                Instant::now() < deadline,
                "auto-run route never finished; last: {last}"
            );
            let tick = session.tick_navigation().await.expect("tick_navigation");
            last = tick.clone();
            match tick["status"].as_str().unwrap_or("") {
                // `planning` means the tick spent its wall-clock budget planning
                // and sent nothing. On a real server a distant leg can exceed the
                // budget, so this is a normal retry: keep ticking. It must not be
                // confused with `failed`, which is the planner's verdict.
                "moving" | "edge_done" | "planning" => {}
                // A waypoint tick is the whole point: the bot armed the next leg
                // itself, with no second tool call from the brain.
                "waypoint" => {
                    legs_armed += 1;
                    println!("auto-armed next leg: {tick}");
                }
                "arrived" => break,
                "failed" => panic!("auto-run route failed: {tick}"),
                other => panic!("unexpected status {other:?}: {tick}"),
            }
            drain_updates(&mut session, Duration::from_millis(60)).await;
        }

        let movement = session.runtime().kinematics().movement;
        let dx = movement.x - f64::from(final_waypoint.0);
        let dz = movement.z - f64::from(final_waypoint.2);
        let off = (dx * dx + dz * dz).sqrt();
        println!(
            "auto-run finished at ({:.2},{:.2}) with {} legs auto-armed, {off:.2} from the last waypoint",
            movement.x, movement.z, legs_armed
        );
        assert!(
            legs_armed >= 1,
            "the route finished without arming a single next leg: it stopped after              the first waypoint instead of running the course"
        );
        assert!(
            off < 2.0,
            "the bot stopped {off:.2} blocks from the final waypoint {final_waypoint:?}:              it ran part of the course and quit"
        );
    })
    .await
    .expect("auto-run route probe exceeded its time budget");
}

//! Live navigation on *natural* terrain (no RCON floor, no teleport).
//!
//! The corridor probe in `live_navigation.rs` lays a stone floor with RCON and
//! teleports the player to a flat start, so it never exercises the navigator on
//! the terrain a real server generates. On a phone against a real world the bot
//! accepted `navigate_to` and then never moved, because planning from natural,
//! partially-loaded terrain behaves differently.
//!
//! This probe never fills blocks and never teleports the player. It navigates
//! from wherever the server spawned the player and asserts the authoritative
//! server position actually changes. If natural terrain cannot be planned, the
//! planner reason is printed instead of the test silently passing.

use std::{env, time::Duration};

use mcagent_agent::AgentSession;
use mcagent_core::{
    protocol::schema::ProtocolState,
    runtime::{ClientPacketUpdate, ClientRuntime},
};
use serde_json::{Value, json};
use tokio::time::{Instant, timeout_at};

const USERNAME: &str = "mcai_navnatural";
const PLAYER_UUID: &str = "00000000-0000-0000-0000-000000000045";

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
async fn natural_terrain_navigation_moves_the_player() {
    let host = env::var("MCAI_LIVE_SERVER_HOST").expect("MCAI_LIVE_SERVER_HOST is required");
    let port = env::var("MCAI_LIVE_SERVER_PORT")
        .expect("MCAI_LIVE_SERVER_PORT is required")
        .parse::<u16>()
        .expect("MCAI_LIVE_SERVER_PORT must be a u16");

    timeout_at(Instant::now() + Duration::from_secs(180), async {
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

        // Natural spawn: let the world stream in around the player.
        drain_updates(&mut session, Duration::from_secs(3)).await;

        let movement = session.runtime().kinematics().movement;
        let start = [movement.x, movement.y, movement.z];
        println!("natural spawn at {start:?}");

        // Survey what the client can actually see before planning. If the world
        // is not loaded this must be visible in the failure, not a silent hang.
        let survey = session.survey_terrain(6).expect("survey natural terrain");
        let unknown = survey["columns"]
            .as_array()
            .map(|cols| cols.iter().filter(|c| c["kind"] == "unknown").count())
            .unwrap_or(0);
        println!("survey radius=6 columns with unknown chunks: {unknown}");

        // Diagnose the neighbourhood the planner will actually see. A route
        // that fails next to the player is a terrain/standing problem, not a
        // search-budget problem, so print the surface heights around the feet.
        if let Some(columns) = survey["columns"].as_array() {
            for column in columns {
                let offset = &column["offset"];
                let dx = offset["x"].as_i64().unwrap_or(0);
                let dz = offset["z"].as_i64().unwrap_or(0);
                if dx.abs() <= 2 && dz.abs() <= 2 {
                    println!(
                        "  col dx={dx:+} dz={dz:+} kind={} surface={} floor={} pit={} step={}",
                        column["kind"],
                        column["surface_y"],
                        column["has_floor"],
                        column["is_pit"],
                        column["is_step_up"],
                    );
                }
            }
        }

        // Pick a goal the survey says is actually standable. A hard-coded
        // `start + 3` lands inside a tree or off a ledge as often as not, and the
        // planner is then right to refuse it — which reads as "navigation is
        // broken" when the truth is that the goal was never a place to stand.
        let mut candidates = survey["columns"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|column| {
                let has_floor = column["has_floor"].as_bool().unwrap_or(false);
                let is_pit = column["is_pit"].as_bool().unwrap_or(true);
                let is_step_up = column["is_step_up"].as_bool().unwrap_or(true);
                if !has_floor || is_pit || is_step_up {
                    return false;
                }
                let dx = column["offset"]["x"].as_i64().unwrap_or(0).abs();
                let dz = column["offset"]["z"].as_i64().unwrap_or(0).abs();
                dx + dz >= 2 && dx + dz <= 5
            })
            .collect::<Vec<_>>();
        candidates.sort_by_key(|column| {
            column["offset"]["x"].as_i64().unwrap_or(0).abs()
                + column["offset"]["z"].as_i64().unwrap_or(0).abs()
        });
        let target = candidates.first().unwrap_or_else(|| {
            panic!(
                "no standable goal within 4 blocks of the natural spawn; survey: {:?}",
                survey["columns"]
            )
        });
        let goal = (
            target["position"]["x"].as_i64().expect("goal X") as i32,
            target["surface_y"].as_f64().expect("goal surface") as i32,
            target["position"]["z"].as_i64().expect("goal Z") as i32,
        );
        println!("navigate to {goal:?} (survey said has_floor, not a pit, not a step)");

        let accepted = session
            .call_tool(
                "navigate_to",
                &json!({ "x": goal.0, "y": goal.1, "z": goal.2 }),
            )
            .await
            .expect("navigate_to call");
        assert_eq!(
            accepted["status"], "accepted",
            "navigate_to rejected: {accepted}"
        );

        let deadline = Instant::now() + Duration::from_secs(40);
        let mut last = Value::Null;
        let mut saw_moving = false;
        let mut planning_retries = 0u32;
        loop {
            assert!(
                Instant::now() < deadline,
                "natural-terrain navigation never converged; last: {last}"
            );
            let tick = session.tick_navigation().await.expect("tick_navigation");
            last = tick.clone();
            match tick["status"].as_str().unwrap_or("") {
                "moving" => saw_moving = true,
                "edge_done" | "settling" => {}
                // The live first-state expansion may exceed its first 250 ms
                // budget on a cold natural chunk view. Pilot retries with an
                // exponentially larger, bounded budget; only the deadline or a
                // terminal planner result ends this probe.
                "planning" => planning_retries = planning_retries.saturating_add(1),
                "arrived" => break,
                "failed" => {
                    panic!("natural-terrain navigation failed with planner reason: {tick}")
                }
                other => panic!("unexpected status {other:?}: {tick}"),
            }
            drain_updates(&mut session, Duration::from_millis(60)).await;
        }

        let movement = session.runtime().kinematics().movement;
        let dx = movement.x - start[0];
        let dz = movement.z - start[2];
        let moved = (dx * dx + dz * dz).sqrt();
        println!(
            "moved {moved:.2} blocks; authoritative position now ({:.2},{:.2}); planning retries={planning_retries}",
            movement.x, movement.z
        );

        assert!(
            saw_moving,
            "pilot never emitted a movement tick on natural terrain"
        );
        assert!(
            moved > 0.5,
            "server position did not advance on natural terrain (moved {moved:.2}): the bot \
             accepted the route but the world never changed"
        );
    })
    .await
    .expect("natural-terrain probe exceeded its time budget");
}

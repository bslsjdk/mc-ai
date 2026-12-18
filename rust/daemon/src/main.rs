//! Headless bot daemon.
//!
//! Runs one `AgentSession` against a real Minecraft Java 1.21.1 server and
//! exposes a tiny HTTP bridge so an external "brain" (the assistant, a script,
//! or another process) can observe state and call the agent's semantic tools.
//!
//! Design rules inherited from the project:
//! - The server is authoritative. Consumption of packets and issuing of tools
//!   stay separate; a sent packet is never reported as a server acknowledgement.
//! - The bot is hands, the caller is the brain. Nothing here decides where to
//!   walk or what to mine on its own; it only drives ticks and forwards tools.
//! - The HTTP surface is a minimal HTTP/1.1 responder built on tokio; MCP legacy
//!   session identifiers use OS-backed UUIDv4 randomness.
//!
//! Usage:
//!   mcagent-daemon <host> <port> <username> <uuid> <http_port>
//!
//! Endpoints:
//!   GET  /health      -> {"status":"ok","protocol_version":...,"position_ready":...,"threat_level":...}
//!   GET  /messages    -> bounded server chat/title/disconnect log for the brain
//!   GET  /tools       -> {"tools":[ ... AgentSession tool definitions ... ]}
//!   GET  /observe     -> AgentSession::observe()
//!   GET  /perception  -> passively refreshed entity snapshot + threat alert
//!   GET  /threats     -> compact threat alert (nearest hostile, level, bearings)
//!   POST /call        -> body {"name":"navigate_to","arguments":{"x":0,"y":64,"z":12}}
//!                        -> AgentSession::call_tool(name, arguments)
//!   POST /mcp         -> modern stateless MCP 2026-07-28 (server/discover,
//!                        tools/list, tools/call) or legacy session-based Streamable
//!                        HTTP 2025-06-18 / 2025-03-26 (initialize, tools/list, tools/call).
//!
//! Passive perception: the drive loop refreshes the entity/threat snapshot
//! every tick using the read-only `observe_entities` tool. It sends no packets
//! and never interrupts navigation or mining, so the brain can poll the latest
//! surroundings without driving a tool call each time.

use std::{
    collections::HashMap,
    env,
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use mcagent_agent::{AgentSession, tool_definitions};
use mcagent_core::{protocol::schema::ProtocolState, runtime::ClientRuntime};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::Mutex,
    time::{Instant, timeout_at},
};

/// The single owner of the game connection.
///
/// Only the drive loop and the endpoints that actually need the session (`/call`,
/// `/observe`) touch this, because a tick can hold it for as long as a path
/// search takes.
struct Bot {
    session: AgentSession,
    /// Server text messages/titles/commands seen so far (bounded ring buffer).
    /// The brain reads these to see login instructions and other prompts.
    messages: Vec<Value>,
}

/// Everything a reader wants that is *not* worth waiting on a planning tick for.
///
/// This lives behind its own lock on purpose. A `/health` probe that queues
/// behind the tick it is probing reports "dead" exactly when the tick is doing
/// the most work, which is the opposite of what liveness means. The drive loop
/// publishes a snapshot after every tick; readers never block on the session.
struct Status {
    /// Protocol version negotiated at login. Copied here so `/health` never has
    /// to touch the session lock, not even for a constant.
    protocol_version: i32,
    /// Set true once login has reached a playable state (authoritative position).
    ready: bool,
    /// Last tick result, useful for the brain to confirm the loop is alive.
    last_tick: Value,
    /// Passively refreshed entity snapshot (read-only observe_entities).
    perception: Value,
    /// Compact threat alert derived from the latest perception snapshot.
    threats: Value,
    /// Persistent navigation diagnostic. PilotStep::Failed only survives one
    /// 50ms tick, so the reason must outlive the tick that produced it.
    nav_diag: Value,
    /// Persistent mining-approach handoff diagnostic. The `approaching` ->
    /// `mining_started` transition (look_at_block + exact outline raycast +
    /// mining handoff) lasts a single 50ms tick, so a brain polling /health
    /// would otherwise never see whether the bot walked to the target and
    /// aimed at it. Keeps the last non-idle handoff result until the next
    /// approach starts.
    approach_diag: Value,
    /// Monotonic count of completed drive-loop ticks (liveness proof).
    tick_count: u64,
    /// How many times the active route armed its own next leg since the
    /// most recent navigation task was accepted. `nav_diag` keeps only the
    /// latest frame and a `moving` tick overwrites a `waypoint` one within
    /// milliseconds, so this counter proves that the tick loop, not the caller,
    /// advanced the course.
    route_legs_armed: u64,
    /// Independent legacy Streamable HTTP sessions, mapped to the negotiated
    /// protocol version for each MCP client.
    mcp_sessions: HashMap<String, String>,
}

/// How often (in ticks) to refresh the passive perception snapshot. At ~20 tps
/// a value of 2 gives the brain a fresh view ~10 times per second.
const PERCEPTION_REFRESH_TICKS: u64 = 2;
/// Hostile mobs closer than this (blocks) count as an active threat.
const THREAT_RADIUS: f64 = 16.0;
/// Keep the most recent server text messages; enough for login prompts.
const MAX_SERVER_MESSAGES: usize = 200;

type SharedBot = Arc<Mutex<Bot>>;
type SharedStatus = Arc<Mutex<Status>>;

/// Flatten a Minecraft text component (decoded anonymousNBT as JSON) to plain
/// text. Handles strings, numeric scalars, lists, `text`, `translate` + `with`,
/// `extra` and the `$mcai_nbt` typed-scalar wrapper used by the Rust codec.
fn flatten_text(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        Value::Bool(flag) => flag.to_string(),
        Value::Array(items) => items.iter().map(flatten_text).collect(),
        Value::Object(object) => {
            if let Some(tagged) = object.get("$mcai_nbt").and_then(Value::as_object) {
                let kind = tagged.get("type").and_then(Value::as_str).unwrap_or("");
                let payload = tagged.get("value").unwrap_or(&Value::Null);
                return match kind {
                    // NBT list stores its elements under value.values. Chat
                    // components put their runs here (e.g. colored text).
                    "list" => payload.get("values").map(flatten_text).unwrap_or_default(),
                    "compound" => flatten_text(payload),
                    _ if payload.is_string() => flatten_text(payload),
                    // Numeric/style tags (bold, color flags) are not text.
                    _ => String::new(),
                };
            }
            let mut out = String::new();
            if let Some(text) = object.get("text") {
                out.push_str(&flatten_text(text));
            }
            if let Some(translate) = object.get("translate").and_then(Value::as_str) {
                out.push('[');
                out.push_str(translate);
                if let Some(with) = object.get("with").and_then(Value::as_array) {
                    for arg in with {
                        out.push(' ');
                        out.push_str(&flatten_text(arg));
                    }
                }
                out.push(']');
            }
            // `extra` may be a plain JSON array OR an NBT-wrapped list
            // object, so recurse instead of assuming an array.
            if let Some(extra) = object.get("extra") {
                out.push_str(&flatten_text(extra));
            }
            out
        }
    }
}

/// Record a server text packet into the bounded ring buffer. Keep the raw
/// decoded packet too so the brain can inspect fields we do not flatten.
fn record_message(bot: &mut Bot, kind: &str, text: String, data: &Value) {
    let entry = json!({ "kind": kind, "text": text, "raw": data });
    if bot.messages.len() >= MAX_SERVER_MESSAGES {
        bot.messages.remove(0);
    }
    bot.messages.push(entry);
}

/// Capture chat/title/disconnect packets the server sends the player. This is
/// observation only: it exposes what the brain can read, and never reacts.
/// Select the populated text component from a vanilla player_chat packet.
/// Protocol 767 can include `unsignedChatContent: null` and still provide the
/// rendered text in `plainMessage`; field presence alone is not sufficient.
fn player_chat_component(data: &Value) -> &Value {
    data.get("unsignedChatContent")
        .filter(|value| !value.is_null())
        .or_else(|| data.get("plainMessage").filter(|value| !value.is_null()))
        .or_else(|| data.get("content").filter(|value| !value.is_null()))
        .unwrap_or(&Value::Null)
}

fn capture_message_packet(bot: &mut Bot, state: ProtocolState, name: &str, data: &Value) {
    match (state, name) {
        (ProtocolState::Play | ProtocolState::Configuration, "system_chat") => {
            let text = flatten_text(&data["content"]);
            let kind = if data["isActionBar"].as_bool() == Some(true) {
                "action_bar"
            } else {
                "chat"
            };
            record_message(bot, kind, text, data);
        }
        (ProtocolState::Play | ProtocolState::Configuration, "player_chat")
        | (ProtocolState::Play | ProtocolState::Configuration, "profileless_chat") => {
            let text = flatten_text(player_chat_component(data));
            record_message(bot, "player_chat", text, data);
        }
        (ProtocolState::Play | ProtocolState::Configuration, "set_title_text") => {
            record_message(bot, "title", flatten_text(&data["text"]), data);
        }
        (ProtocolState::Play | ProtocolState::Configuration, "set_title_subtitle") => {
            record_message(bot, "subtitle", flatten_text(&data["text"]), data);
        }
        (ProtocolState::Play | ProtocolState::Configuration, "set_actionbar_text") => {
            record_message(bot, "action_bar", flatten_text(&data["text"]), data);
        }
        (_, "disconnect") => {
            record_message(bot, "disconnect", flatten_text(&data["reason"]), data);
        }
        _ => {}
    }
}

/// Reply to the vanilla control packets the server expects during login/play.
/// This mirrors the handling in the live probes; unknown packets are ignored.
async fn answer_control(session: &AgentSession, state: ProtocolState, name: &str, data: &Value) {
    match (state, name) {
        (ProtocolState::Login, "success") => {
            let _ = session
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
                .await;
        }
        (ProtocolState::Login, "login_plugin_request") => {
            if let Some(message_id) = data["messageId"].as_i64() {
                let _ = session
                    .runtime()
                    .send_packet(
                        "login_plugin_response",
                        &json!({ "messageId": message_id, "data": null }),
                    )
                    .await;
            }
        }
        (
            ProtocolState::Login | ProtocolState::Configuration | ProtocolState::Play,
            "cookie_request",
        ) => {
            if let Some(key) = data["cookie"].as_str() {
                let _ = session
                    .runtime()
                    .send_packet("cookie_response", &json!({ "key": key, "value": null }))
                    .await;
            }
        }
        (ProtocolState::Configuration, "select_known_packs") => {
            let _ = session
                .runtime()
                .send_packet("select_known_packs", &json!({ "packs": [] }))
                .await;
        }
        (ProtocolState::Configuration | ProtocolState::Play, "keep_alive") => {
            let _ = session
                .runtime()
                .send_packet("keep_alive", &json!({ "keepAliveId": data["keepAliveId"] }))
                .await;
        }
        (ProtocolState::Configuration | ProtocolState::Play, "ping") => {
            let _ = session
                .runtime()
                .send_packet("pong", &json!({ "id": data["id"] }))
                .await;
        }
        (ProtocolState::Play, "chunk_batch_finished") => {
            // Vanilla acknowledges each completed chunk batch before the
            // server streams the next one. Without this reply the first batch
            // is a hard barrier: a player teleported somewhere new (a parkour
            // start pad, a cave) never receives that terrain, and every world
            // query there stays unknown forever.
            let _ = session
                .runtime()
                .send_packet("chunk_batch_received", &json!({ "chunksPerTick": 7.0 }))
                .await;
        }
        (ProtocolState::Configuration, "add_resource_pack") => {
            let _ = session
                .runtime()
                .send_packet(
                    "resource_pack_receive",
                    &json!({ "uuid": data["uuid"], "result": 1 }),
                )
                .await;
        }
        _ => {}
    }
}

/// Derive a compact threat alert from a passive perception snapshot.
/// Only hostiles inside `THREAT_RADIUS` count, sorted nearest-first by the
/// observe_entities tool. The alert is advisory: the brain decides what to do.
fn threat_alert(perception: &Value) -> Value {
    let status = perception["status"].as_str().unwrap_or("unavailable");
    if status != "observed" {
        return json!({ "status": status, "level": "unknown", "nearby": [] });
    }

    let nearby: Vec<Value> = perception["entities"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter(|row| {
                    row["hostile"].as_bool() == Some(true)
                        && row["distance"].as_f64().is_some_and(|d| d <= THREAT_RADIUS)
                })
                .cloned()
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    let level = match nearby.first().and_then(|row| row["distance"].as_f64()) {
        Some(d) if d <= 4.0 => "critical",
        Some(d) if d <= 10.0 => "high",
        Some(_) => "warning",
        None => "clear",
    };
    let nearest = nearby.first().map(|row| {
        json!({
            "entity_id": row["entity_id"],
            "entity_name": row["entity_name"],
            "distance": row["distance"],
            "bearing": row["bearing"]
        })
    });

    json!({
        "status": "observed",
        "level": level,
        "threat_count": nearby.len(),
        "nearest": nearest.unwrap_or(Value::Null),
        "nearby": nearby
    })
}

/// Refresh the passive perception snapshot from the read-only observe_entities
/// tool. This never sends packets or touches navigation/mining, so it is safe to
/// run inline with the drive loop between ticks.
async fn refresh_perception(bot: &SharedBot, status: &SharedStatus) {
    if !status.lock().await.ready {
        return;
    }
    let snapshot = {
        let guard = bot.lock().await;
        if !guard.session.runtime().has_authoritative_position() {
            return;
        }
        match guard.session.observe_entities(THREAT_RADIUS * 2.0, false) {
            Ok(value) => value,
            Err(_) => return, // passive perception is best-effort; never crash the loop
        }
    };
    let threats = threat_alert(&snapshot);
    let mut published = status.lock().await;
    published.perception = snapshot;
    published.threats = threats;
}

/// Drive one loop: consume whatever the server sends within a tick window,
/// then advance the agent by one player tick. Keeping this as a single task
/// means packets and ticks are ordered through one `AgentSession` owner.
async fn drive(bot: &SharedBot, status: &SharedStatus) {
    // Login phase: drain packets back-to-back with a long deadline. Chunks and
    // the spawn position arrive as a burst; a short tick window here would let
    // only one packet through per window, delaying keep-alive replies until the
    // server times us out. This mirrors the live probes' login loop.
    let login_deadline = Instant::now() + Duration::from_secs(90);
    loop {
        let update = {
            let mut guard = bot.lock().await;
            match timeout_at(login_deadline, guard.session.next_update()).await {
                Ok(Ok(update)) => update,
                _ => break,
            }
        };
        let Some(update) = update else { break };
        let name = update
            .packet
            .name
            .as_deref()
            .unwrap_or("<unknown>")
            .to_owned();
        let data = update.packet.data.as_ref().cloned().unwrap_or_default();
        let state = update.packet.state;
        let mut guard = bot.lock().await;
        capture_message_packet(&mut guard, state, &name, &data);
        answer_control(&guard.session, state, &name, &data).await;
        if guard.session.runtime().has_authoritative_position() {
            drop(guard);
            status.lock().await.ready = true;
            break;
        }
    }

    // Play phase: one packet window then one agent tick, at ~20 tps.
    let mut ticks: u64 = 0;
    loop {
        let end = Instant::now() + Duration::from_millis(50);
        // Drain all packets that arrive during this tick window. Using
        // `next_update` is essential: it applies state and rebase corrections.
        loop {
            let update = {
                let mut guard = bot.lock().await;
                match timeout_at(end, guard.session.next_update()).await {
                    Ok(Ok(update)) => update,
                    _ => break,
                }
            };
            let Some(update) = update else { break };
            let name = update
                .packet
                .name
                .as_deref()
                .unwrap_or("<unknown>")
                .to_owned();
            let data = update.packet.data.as_ref().cloned().unwrap_or_default();
            let state = update.packet.state;
            let mut guard = bot.lock().await;
            capture_message_packet(&mut guard, state, &name, &data);
            answer_control(&guard.session, state, &name, &data).await;
        }

        // Advance one agent tick (navigation + mining) at ~20 tps. The session
        // lock is held for exactly this call and released before anything is
        // published, so a slow planning tick delays ticks but never a reader.
        let tick = {
            let mut guard = bot.lock().await;
            if guard.session.runtime().has_authoritative_position() {
                status.lock().await.ready = true;
            }
            guard.session.tick().await
        };
        {
            let mut published = status.lock().await;
            match tick {
                Ok(value) => {
                    // Persist the navigation outcome so a one-tick failure is
                    // still readable later instead of vanishing before the
                    // brain polls.
                    if let Some(nav) = value.get("navigation") {
                        let state = nav.get("status").and_then(Value::as_str).unwrap_or("");
                        if state == "waypoint" {
                            published.route_legs_armed = published.route_legs_armed.wrapping_add(1);
                        }
                        // `planning` and `settling` are included on purpose:
                        // planning means the A* frontier is still progressing;
                        // settling means the player is inside its goal cell but
                        // must emit neutral ticks until gravity confirms landing.
                        // Publishing both prevents /health from retaining a
                        // stale status while the active task is still advancing.
                        if matches!(
                            state,
                            "failed"
                                | "arrived"
                                | "waypoint"
                                | "edge_done"
                                | "moving"
                                | "planning"
                                | "settling"
                                | "mining_started"
                                | "approach_failed"
                        ) {
                            published.nav_diag = nav.clone();
                        } else if state == "idle"
                            && is_active_nav_status(
                                published.nav_diag.get("status").and_then(Value::as_str),
                            )
                        {
                            // Navigation disappeared without emitting `arrived` or `failed`
                            // (for example, the player died and `maybe_request_respawn`
                            // dropped the active task). Surface the drop instead of
                            // leaving `/health` frozen on a stale `planning` snapshot.
                            let respawned = value
                                .get("respawn_requested")
                                .and_then(Value::as_bool)
                                .unwrap_or(false);
                            let reason = if respawned {
                                "player died and navigation was cleared"
                            } else {
                                "navigation cleared before completion (player died or state reset)"
                            };
                            published.nav_diag = json!({
                                "status": "failed",
                                "error": reason,
                                "previous": published.nav_diag.clone(),
                            });
                        }
                        // The mining-approach handoff is a one-tick event.
                        // Persist it separately so an external brain can read
                        // the look/raycast evidence after the tick has passed.
                        if matches!(
                            state,
                            "approaching"
                                | "mining_started"
                                | "approach_failed"
                                | "waiting_for_player_state"
                                | "waiting_for_world"
                                | "waiting_for_target"
                                | "waiting_for_inventory"
                                | "target_changed"
                        ) {
                            published.approach_diag = nav.clone();
                        }
                    }
                    published.last_tick = value;
                }
                Err(error) => {
                    published.nav_diag =
                        json!({ "status": "tick_error", "error": error.to_string() });
                    published.last_tick = json!({ "status": "error", "error": error.to_string() });
                }
            }
            published.tick_count = published.tick_count.wrapping_add(1);
        }

        // Passive perception: refresh the surroundings snapshot in the
        // background. Read-only, so it never interrupts the tick we just ran.
        ticks = ticks.wrapping_add(1);
        if ticks.is_multiple_of(PERCEPTION_REFRESH_TICKS) {
            refresh_perception(bot, status).await;
        }
    }
}

fn is_active_nav_status(status: Option<&str>) -> bool {
    matches!(
        status,
        Some("accepted" | "waypoint" | "edge_done" | "moving" | "planning" | "settling")
    )
}

/// One parsed HTTP request: method, path, headers and body.
///
/// The header list is kept verbatim (lower-cased keys) because the MCP
/// endpoint needs `Mcp-Session-Id`, `MCP-Protocol-Version` and `Origin`.
struct HttpRequest {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: String,
}

impl HttpRequest {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// Read a full HTTP request (headers + optional body) from a client.
async fn read_request(stream: &mut TcpStream) -> Option<HttpRequest> {
    let mut buf = Vec::new();
    let mut chunk = [0_u8; 4096];
    let header_end;
    loop {
        let n = stream.read(&mut chunk).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(pos) = find_subslice(&buf, b"\r\n\r\n") {
            header_end = pos + 4;
            break;
        }
        if buf.len() > 1024 * 1024 {
            return None;
        }
    }
    let head = String::from_utf8_lossy(&buf[..header_end]).into_owned();
    let mut lines = head.lines();
    let request_line = lines.next()?.to_owned();
    let mut parts = request_line.split_whitespace();
    let method = parts.next()?.to_owned();
    let path = parts.next()?.to_owned();

    let mut headers: Vec<(String, String)> = Vec::new();
    let mut content_len = 0usize;
    for line in lines {
        if let Some((key, value)) = line.split_once(':') {
            let key = key.trim().to_owned();
            let value = value.trim().to_owned();
            if key.eq_ignore_ascii_case("content-length") {
                content_len = value.parse().unwrap_or(0);
            }
            headers.push((key, value));
        }
    }
    while buf.len() < header_end + content_len {
        let n = stream.read(&mut chunk).await.ok()?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let body = String::from_utf8_lossy(
        &buf[header_end..header_end + content_len.min(buf.len() - header_end)],
    )
    .into_owned();
    Some(HttpRequest {
        method,
        path,
        headers,
        body,
    })
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    (0..=haystack.len() - needle.len()).find(|&i| &haystack[i..i + needle.len()] == needle)
}

async fn write_response(
    stream: &mut TcpStream,
    status: &str,
    headers: &[(&'static str, String)],
    body: &str,
) {
    let mut response = format!("HTTP/1.1 {status}\r\n");
    if !body.is_empty() {
        response.push_str("Content-Type: application/json; charset=utf-8\r\n");
    }
    for (name, value) in headers {
        response.push_str(name);
        response.push_str(": ");
        response.push_str(value);
        response.push_str("\r\n");
    }
    response.push_str(&format!(
        "Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    ));
    let _ = stream.write_all(response.as_bytes()).await;
    let _ = stream.flush().await;
}

/// The MCP protocol version this endpoint speaks. Older clients that send a
/// different version in `initialize` still get a valid answer: the server
/// echoes the client's version when it is one it knows, otherwise it answers
/// with its own, which is what the MCP lifecycle allows.
// This is the legacy Streamable HTTP session transport. It is intentionally
// version-pinned and must not advertise 2026-07-28 until its stateless POST
// metadata contract is implemented separately.
const MCP_PROTOCOL_VERSION: &str = "2025-06-18";
const MCP_PROTOCOL_VERSIONS: [&str; 2] = ["2025-06-18", "2025-03-26"];
const MCP_MODERN_PROTOCOL_VERSION: &str = "2026-07-28";
const MAX_MCP_SESSIONS: usize = 64;
const MODERN_SERVER_NAME: &str = "mcagent-daemon";

fn modern_server_info_meta() -> Value {
    json!({
        "io.modelcontextprotocol/serverInfo": {
            "name": MODERN_SERVER_NAME,
            "version": env!("CARGO_PKG_VERSION")
        }
    })
}

fn modern_rpc_error(id: &Value, code: i64, message: &str, data: Option<Value>) -> Value {
    let mut error = json!({ "code": code, "message": message });
    if let Some(data) = data {
        error["data"] = data;
    }
    json!({ "jsonrpc": "2.0", "id": id, "error": error })
}

fn accepts_media_type(header: &str, media_type: &str) -> bool {
    header.split(',').any(|item| {
        item.split(';')
            .next()
            .is_some_and(|value| value.trim().eq_ignore_ascii_case(media_type))
    })
}

fn modern_mcp_name_source<'a>(method: &str, message: &'a Value) -> Option<&'a str> {
    match method {
        "tools/call" | "prompts/get" => message.pointer("/params/name").and_then(Value::as_str),
        "resources/read" => message.pointer("/params/uri").and_then(Value::as_str),
        _ => None,
    }
}

/// Stateless 2026-07-28 Streamable HTTP endpoint. The daemon currently advertises
/// only tools, so the modern RPC surface is discovery, tools/list and tools/call.
async fn handle_mcp_modern(
    bot: &SharedBot,
    status: &SharedStatus,
    request: &HttpRequest,
) -> HttpResponse {
    if request.method != "POST" {
        return HttpResponse::text(
            "405 Method Not Allowed",
            json!({ "error": "modern MCP Streamable HTTP accepts POST only" }).to_string(),
        );
    }

    let accept = request.header("accept").unwrap_or("");
    if !accepts_media_type(accept, "application/json")
        || !accepts_media_type(accept, "text/event-stream")
    {
        return HttpResponse::text(
            "406 Not Acceptable",
            json!({ "error": "Accept must include application/json and text/event-stream" }).to_string(),
        );
    }
    let content_type = request
        .header("content-type")
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim();
    if !content_type.eq_ignore_ascii_case("application/json") {
        return HttpResponse::text(
            "415 Unsupported Media Type",
            json!({ "error": "Content-Type must be application/json" }).to_string(),
        );
    }

    let message: Value = match serde_json::from_str(&request.body) {
        Ok(value) => value,
        Err(error) => {
            return HttpResponse::text(
                "400 Bad Request",
                modern_rpc_error(
                    &Value::Null,
                    -32700,
                    &format!("parse error: {error}"),
                    None,
                )
                .to_string(),
            );
        }
    };
    let id = message.get("id").cloned().unwrap_or(Value::Null);
    let Some(method) = message.get("method").and_then(Value::as_str) else {
        return HttpResponse::text(
            "400 Bad Request",
            modern_rpc_error(&id, -32600, "invalid request: missing method", None).to_string(),
        );
    };
    if message.get("jsonrpc").and_then(Value::as_str) != Some("2.0")
        || id.is_null()
        || !matches!(&id, Value::String(_) | Value::Number(_))
    {
        return HttpResponse::text(
            "400 Bad Request",
            modern_rpc_error(
                &id,
                -32600,
                "invalid request: expected JSON-RPC 2.0 request with an id",
                None,
            )
            .to_string(),
        );
    }

    // Standard metadata headers are routing hints and must agree with the
    // body. Reject disagreement before dispatch so intermediaries and the
    // application cannot act on different operation/tool identities.
    let Some(protocol_header) = request.header("mcp-protocol-version") else {
        return HttpResponse::text(
            "400 Bad Request",
            modern_rpc_error(&id, -32020, "Header mismatch: missing MCP-Protocol-Version", None)
                .to_string(),
        );
    };
    let Some(method_header) = request.header("mcp-method") else {
        return HttpResponse::text(
            "400 Bad Request",
            modern_rpc_error(&id, -32020, "Header mismatch: missing Mcp-Method", None)
                .to_string(),
        );
    };
    if method_header != method {
        return HttpResponse::text(
            "400 Bad Request",
            modern_rpc_error(
                &id,
                -32020,
                "Header mismatch: Mcp-Method does not match the JSON-RPC method",
                None,
            )
            .to_string(),
        );
    }

    let Some(params) = message.get("params").and_then(Value::as_object) else {
        return HttpResponse::text(
            "400 Bad Request",
            modern_rpc_error(&id, -32600, "invalid request: params must be an object", None)
                .to_string(),
        );
    };
    let Some(meta) = params.get("_meta").and_then(Value::as_object) else {
        return HttpResponse::text(
            "400 Bad Request",
            modern_rpc_error(&id, -32020, "Header mismatch: missing params._meta", None)
                .to_string(),
        );
    };
    let Some(body_protocol) = meta
        .get("io.modelcontextprotocol/protocolVersion")
        .and_then(Value::as_str)
    else {
        return HttpResponse::text(
            "400 Bad Request",
            modern_rpc_error(
                &id,
                -32020,
                "Header mismatch: missing protocolVersion in params._meta",
                None,
            )
            .to_string(),
        );
    };
    if protocol_header != body_protocol {
        return HttpResponse::text(
            "400 Bad Request",
            modern_rpc_error(
                &id,
                -32020,
                "Header mismatch: MCP-Protocol-Version does not match params._meta",
                None,
            )
            .to_string(),
        );
    }
    if protocol_header != MCP_MODERN_PROTOCOL_VERSION {
        return HttpResponse::text(
            "400 Bad Request",
            modern_rpc_error(
                &id,
                -32022,
                "unsupported protocol version",
                Some(json!({
                    "requested": protocol_header,
                    "supported": [MCP_MODERN_PROTOCOL_VERSION]
                })),
            )
            .to_string(),
        );
    }
    if !meta
        .get("io.modelcontextprotocol/clientCapabilities")
        .is_some_and(Value::is_object)
    {
        return HttpResponse::text(
            "400 Bad Request",
            modern_rpc_error(
                &id,
                -32600,
                "invalid request: params._meta.clientCapabilities must be an object",
                None,
            )
            .to_string(),
        );
    }

    if let Some(expected_name) = modern_mcp_name_source(method, &message) {
        let Some(name_header) = request.header("mcp-name") else {
            return HttpResponse::text(
                "400 Bad Request",
                modern_rpc_error(&id, -32020, "Header mismatch: missing Mcp-Name", None)
                    .to_string(),
            );
        };
        if name_header != expected_name {
            return HttpResponse::text(
                "400 Bad Request",
                modern_rpc_error(
                    &id,
                    -32020,
                    "Header mismatch: Mcp-Name does not match the request parameters",
                    None,
                )
                .to_string(),
            );
        }
    } else if request.header("mcp-name").is_some() {
        return HttpResponse::text(
            "400 Bad Request",
            modern_rpc_error(
                &id,
                -32020,
                "Header mismatch: unexpected Mcp-Name for this method",
                None,
            )
            .to_string(),
        );
    }

    let server_meta = modern_server_info_meta();
    let result = match method {
        "server/discover" => {
            rpc_result(
                &id,
                json!({
                    "resultType": "complete",
                    "supportedVersions": [MCP_MODERN_PROTOCOL_VERSION],
                    "capabilities": {
                        "tools": { "listChanged": false }
                    },
                    "_meta": server_meta,
                    "instructions": "A headless Minecraft Java 1.21.1 bot. Use observe, survey_terrain and observe_entities to inspect the world; use navigate_to, interact_block and start_mining_block to act. The server is authoritative: a sent packet is not a server acknowledgement.",
                    "ttlMs": 0,
                    "cacheScope": "private"
                }),
            )
        }
        "tools/list" => {
            rpc_result(
                &id,
                json!({
                    "resultType": "complete",
                    "tools": mcp_tools(),
                    "_meta": server_meta,
                    "ttlMs": 0,
                    "cacheScope": "private"
                }),
            )
        }
        "tools/call" => {
            let name = message
                .pointer("/params/name")
                .and_then(Value::as_str)
                .unwrap_or("");
            if name.is_empty() {
                return HttpResponse::text(
                    "400 Bad Request",
                    modern_rpc_error(&id, -32602, "invalid params: missing tool name", None)
                        .to_string(),
                );
            }
            let arguments = message
                .pointer("/params/arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            match dispatch_tool(bot, status, name, &arguments).await {
                Ok(value) => {
                    let text = value.to_string();
                    rpc_result(
                        &id,
                        json!({
                            "resultType": "complete",
                            "content": [{ "type": "text", "text": text }],
                            "structuredContent": value,
                            "isError": false,
                            "_meta": server_meta
                        }),
                    )
                }
                Err(error) => rpc_result(
                    &id,
                    json!({
                        "resultType": "complete",
                        "content": [{ "type": "text", "text": error }],
                        "isError": true,
                        "_meta": server_meta
                    }),
                ),
            }
        }
        other => {
            return HttpResponse::text(
                "404 Not Found",
                modern_rpc_error(
                    &id,
                    -32601,
                    &format!("method not found: {other}"),
                    None,
                )
                .to_string(),
            );
        }
    };

    HttpResponse::json(result.to_string())
}

/// One HTTP response. The MCP endpoint needs extra headers
/// (`Mcp-Session-Id`), which is why this is a struct and not a tuple.
struct HttpResponse {
    status: &'static str,
    headers: Vec<(&'static str, String)>,
    body: String,
}

impl HttpResponse {
    fn json(body: String) -> Self {
        Self {
            status: "200 OK",
            headers: Vec::new(),
            body,
        }
    }

    fn text(status: &'static str, body: String) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body,
        }
    }
}

/// A JSON-RPC 2.0 error object, as MCP requires for protocol-level failures.
fn rpc_error(id: &Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message }
    })
}

/// A JSON-RPC 2.0 result object.
fn rpc_result(id: &Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn new_mcp_session_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// Run one semantic tool call against the session and publish navigation
/// acceptance synchronously, exactly as `/call` does.
async fn dispatch_tool(
    bot: &SharedBot,
    status: &SharedStatus,
    name: &str,
    arguments: &Value,
) -> Result<Value, String> {
    let mut guard = bot.lock().await;
    match guard.session.call_tool(name, arguments).await {
        Ok(value) => {
            // Publish task acceptance synchronously with the tool response.
            // Otherwise /health can keep reporting the previous task's
            // terminal "arrived" after a new route has already been accepted,
            // and a brain cannot distinguish the stale terminal sample from
            // the new task's first tick.
            if matches!(name, "navigate_to" | "navigate_route" | "navigate_course")
                && value["status"] == "accepted"
            {
                let mut published = status.lock().await;
                published.nav_diag = json!({
                    "status": "accepted",
                    "tool": name,
                    "result": value,
                });
                published.route_legs_armed = 0;
            } else if name == "cancel_navigation" && value["status"] == "cancelled" {
                let mut published = status.lock().await;
                published.nav_diag = json!({ "status": "cancelled" });
            }
            // A new mining approach must clear the previous handoff evidence,
            // then publish its own acceptance synchronously with the reply.
            if name == "start_mining_block" {
                let mut published = status.lock().await;
                published.approach_diag = json!({
                    "status": value["status"],
                    "tool": name,
                    "result": value,
                });
            }
            Ok(value)
        }
        Err(error) => Err(error.to_string()),
    }
}

/// The MCP tool list: the same tools `/tools` exposes, with the OpenAI-style
/// `{"type":"function","function":{...}}` wrapper rewritten to MCP's
/// `{name, description, inputSchema}` shape.
fn mcp_tools() -> Vec<Value> {
    let mut tools: Vec<Value> = tool_definitions()
        .into_iter()
        .filter_map(|tool| {
            let function = tool.get("function")?;
            Some(json!({
                "name": function.get("name").cloned().unwrap_or(Value::Null),
                "description": function.get("description").cloned().unwrap_or(Value::Null),
                "inputSchema": function
                    .get("parameters")
                    .cloned()
                    .unwrap_or_else(|| json!({ "type": "object", "properties": {} })),
            }))
        })
        .collect();
    tools.sort_by(|left, right| left["name"].as_str().cmp(&right["name"].as_str()));
    tools
}

/// Handle one MCP JSON-RPC message. Returns the JSON-RPC response body, or
/// `None` for a notification (which the transport answers with 202).
async fn handle_mcp_message(
    bot: &SharedBot,
    status: &SharedStatus,
    message: &Value,
    initialize_session_id: Option<&str>,
) -> Option<Value> {
    let method = message.get("method").and_then(Value::as_str);
    let id = message.get("id").cloned();
    let Some(method) = method else {
        // A response from the client (we never send requests) or garbage.
        return Some(rpc_error(
            &id.unwrap_or(Value::Null),
            -32600,
            "invalid request: missing method",
        ));
    };
    // Notifications carry no id and must not get a response. The only one
    // MCP defines for a server is `notifications/initialized`; we have
    // nothing to do for it, and nothing to do for cancels either.
    let id = id?;

    match method {
        "initialize" => {
            let requested = message
                .pointer("/params/protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or(MCP_PROTOCOL_VERSION);
            let version = if MCP_PROTOCOL_VERSIONS.contains(&requested) {
                requested
            } else {
                MCP_PROTOCOL_VERSION
            };
            let Some(session_id) = initialize_session_id else {
                return Some(rpc_error(&id, -32603, "initialize session was not allocated"));
            };
            let mut published = status.lock().await;
            if published.mcp_sessions.len() >= MAX_MCP_SESSIONS {
                return Some(rpc_error(&id, -32000, "too many active MCP sessions"));
            }
            published
                .mcp_sessions
                .insert(session_id.to_owned(), version.to_owned());
            let result = json!({
                "protocolVersion": version,
                "capabilities": { "tools": { "listChanged": false } },
                "serverInfo": {
                    "name": "mcagent-daemon",
                    "title": "mc-ai Minecraft bot",
                    "version": env!("CARGO_PKG_VERSION"),
                },
                "instructions": "A headless Minecraft Java 1.21.1 bot. Call observe / survey_terrain / observe_entities to see, and navigate_to / interact_block / start_mining_block to act. The server is authoritative: a sent packet is not a server acknowledgement."
            });
            Some(rpc_result(&id, result))
        }
        "ping" => Some(rpc_result(&id, json!({}))),
        "tools/list" => Some(rpc_result(&id, json!({ "tools": mcp_tools() }))),
        "tools/call" => {
            let name = message
                .pointer("/params/name")
                .and_then(Value::as_str)
                .unwrap_or("");
            if name.is_empty() {
                return Some(rpc_error(&id, -32602, "invalid params: missing tool name"));
            }
            let arguments = message
                .pointer("/params/arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            match dispatch_tool(bot, status, name, &arguments).await {
                Ok(value) => {
                    let text = value.to_string();
                    Some(rpc_result(
                        &id,
                        json!({
                            "content": [{ "type": "text", "text": text }],
                            "structuredContent": value,
                            "isError": false,
                        }),
                    ))
                }
                Err(error) => Some(rpc_result(
                    &id,
                    json!({
                        "content": [{ "type": "text", "text": error }],
                        "isError": true,
                    }),
                )),
            }
        }
        other => Some(rpc_error(
            &id,
            -32601,
            &format!("method not found: {other}"),
        )),
    }
}

/// The Streamable HTTP transport endpoint: one URL that accepts JSON-RPC over
/// POST and, for the notifications, answers 202 with no body. There is no SSE
/// stream here (GET returns 405), which the spec allows; every response is a
/// single `application/json` object.
async fn handle_mcp(bot: &SharedBot, status: &SharedStatus, request: &HttpRequest) -> HttpResponse {
    let modern_request = request.header("mcp-protocol-version")
        == Some(MCP_MODERN_PROTOCOL_VERSION)
        || request.header("mcp-method").is_some()
        || serde_json::from_str::<Value>(&request.body)
            .ok()
            .and_then(|message| {
                message
                    .pointer("/params/_meta/io.modelcontextprotocol~1protocolVersion")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .as_deref()
            == Some(MCP_MODERN_PROTOCOL_VERSION);
    if modern_request {
        return handle_mcp_modern(bot, status, request).await;
    }

    match request.method.as_str() {
        "POST" => {}
        "GET" => {
            return HttpResponse::text(
                "405 Method Not Allowed",
                json!({ "error": "no SSE stream; POST JSON-RPC to /mcp" }).to_string(),
            );
        }
        "DELETE" => {
            let Some(session_id) = request.header("mcp-session-id") else {
                return HttpResponse::text(
                    "400 Bad Request",
                    json!({ "error": "missing Mcp-Session-Id" }).to_string(),
                );
            };
            let Some(protocol_version) = request.header("mcp-protocol-version") else {
                return HttpResponse::text(
                    "400 Bad Request",
                    json!({ "error": "missing MCP-Protocol-Version" }).to_string(),
                );
            };
            let mut published = status.lock().await;
            let Some(expected_version) = published.mcp_sessions.get(session_id) else {
                return HttpResponse::text(
                    "404 Not Found",
                    json!({ "error": "unknown MCP session" }).to_string(),
                );
            };
            if expected_version != protocol_version {
                return HttpResponse::text(
                    "400 Bad Request",
                    json!({ "error": "MCP-Protocol-Version does not match the session" }).to_string(),
                );
            }
            published.mcp_sessions.remove(session_id);
            return HttpResponse::text("204 No Content", String::new());
        }
        _ => {
            return HttpResponse::text(
                "405 Method Not Allowed",
                json!({ "error": "method not allowed" }).to_string(),
            );
        }
    }

    let message: Value = match serde_json::from_str(&request.body) {
        Ok(value) => value,
        Err(error) => {
            return HttpResponse::json(
                rpc_error(&Value::Null, -32700, &format!("parse error: {error}")).to_string(),
            );
        }
    };
    let method = message.get("method").and_then(Value::as_str).unwrap_or("");

    let initialize_session_id = if method == "initialize" {
        if message.get("id").is_none_or(Value::is_null) {
            return HttpResponse::text(
                "400 Bad Request",
                json!({ "error": "initialize must be a JSON-RPC request with an id" }).to_string(),
            );
        }
        Some(new_mcp_session_id())
    } else {
        None
    };

    // A legacy Streamable HTTP session is independent per MCP client. Every
    // post-initialize request must present both its session id and version.
    if method != "initialize" {
        let Some(session_id) = request.header("mcp-session-id") else {
            return HttpResponse::text(
                "400 Bad Request",
                json!({ "error": "missing Mcp-Session-Id" }).to_string(),
            );
        };
        let Some(protocol_version) = request.header("mcp-protocol-version") else {
            return HttpResponse::text(
                "400 Bad Request",
                json!({ "error": "missing MCP-Protocol-Version" }).to_string(),
            );
        };
        let published = status.lock().await;
        let Some(expected_version) = published.mcp_sessions.get(session_id) else {
            return HttpResponse::text(
                "404 Not Found",
                json!({ "error": "unknown MCP session" }).to_string(),
            );
        };
        if expected_version != protocol_version {
            return HttpResponse::text(
                "400 Bad Request",
                json!({ "error": "MCP-Protocol-Version does not match the session" }).to_string(),
            );
        }
    }

    match handle_mcp_message(
        bot,
        status,
        &message,
        initialize_session_id.as_deref(),
    )
    .await
    {
        Some(response) => {
            let mut http = HttpResponse::json(response.to_string());
            if let Some(session_id) = initialize_session_id {
                http.headers.push(("Mcp-Session-Id", session_id));
            }
            http
        }
        None => HttpResponse::text("202 Accepted", String::new()),
    }
}

/// Accept only exact loopback origins. Prefix matching is unsafe because
/// "localhost.attacker.example" is not localhost.
fn is_loopback_origin(origin: &str) -> bool {
    let Some((scheme, authority)) = origin.split_once("://") else {
        return false;
    };
    if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
        || authority.is_empty()
        || authority
            .chars()
            .any(|ch| matches!(ch, '/' | '?' | '#' | '@' | '\\'))
    {
        return false;
    }

    if let Some(bracketed) = authority.strip_prefix('[') {
        let Some((host, suffix)) = bracketed.split_once(']') else {
            return false;
        };
        if !suffix.is_empty() {
            let Some(port) = suffix.strip_prefix(':') else {
                return false;
            };
            if port.parse::<u16>().is_err() {
                return false;
            }
        }
        return host.parse::<std::net::Ipv6Addr>().is_ok_and(|ip| ip.is_loopback());
    }

    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) if !host.contains(':') => (host, Some(port)),
        Some(_) => return false,
        None => (authority, None),
    };
    if port.is_some_and(|value| value.parse::<u16>().is_err()) {
        return false;
    }
    host.eq_ignore_ascii_case("localhost")
        || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// The unauthenticated control bridge listens on loopback by default.
/// Binding to a LAN/public interface must be an explicit operator decision.
fn parse_http_bind_ip(value: Option<&str>) -> Result<IpAddr, std::net::AddrParseError> {
    value.unwrap_or("127.0.0.1").parse()
}

/// Handle one HTTP request and return its response.
async fn handle(bot: &SharedBot, status: &SharedStatus, request: &HttpRequest) -> HttpResponse {
    if let Some(origin) = request.header("origin")
        && !is_loopback_origin(origin)
    {
        return HttpResponse::text(
            "403 Forbidden",
            json!({ "error": "origin not allowed" }).to_string(),
        );
    }
    let path = request.path.split('?').next().unwrap_or(request.path.as_str());
    let method = request.method.as_str();
    let body = request.body.as_str();
    match (method, path) {
        ("POST", "/mcp") | ("GET", "/mcp") | ("DELETE", "/mcp") => {
            handle_mcp(bot, status, request).await
        }
        ("GET", "/messages") => {
            let guard = bot.lock().await;
            let since = guard.messages.len().saturating_sub(80);
            HttpResponse::json(
                json!({
                    "count": guard.messages.len(),
                    "messages": &guard.messages[since..],
                })
                .to_string(),
            )
        }
        // Reads only the published snapshot: a liveness probe must answer even
        // while a tick is busy planning, otherwise "health" measures the queue
        // in front of it rather than the loop behind it.
        ("GET", "/health") => {
            let published = status.lock().await;
            let response = json!({
                "status": "ok",
                "protocol_version": published.protocol_version,
                "position_ready": published.ready,
                "last_tick": published.last_tick,
                "threat_level": published.threats["level"],
                "tick_count": published.tick_count,
                "route_legs_armed": published.route_legs_armed,
                "nav_diag": published.nav_diag,
                "approach_diag": published.approach_diag,
            });
            HttpResponse::json(response.to_string())
        }
        ("GET", "/tools") => HttpResponse::json(json!({ "tools": tool_definitions() }).to_string()),
        ("GET", "/observe") => {
            let guard = bot.lock().await;
            HttpResponse::json(guard.session.observe().to_string())
        }
        ("GET", "/perception") => {
            let published = status.lock().await;
            HttpResponse::json(
                json!({
                    "status": published.perception["status"],
                    "perception": published.perception,
                    "threats": published.threats,
                })
                .to_string(),
            )
        }
        ("GET", "/threats") => {
            let published = status.lock().await;
            HttpResponse::json(published.threats.to_string())
        }
        ("POST", "/call") => {
            let request: Value = match serde_json::from_str(body) {
                Ok(value) => value,
                Err(error) => {
                    return HttpResponse::text(
                        "400 Bad Request",
                        json!({ "error": format!("invalid JSON: {error}") }).to_string(),
                    );
                }
            };
            let name = request["name"].as_str().unwrap_or("");
            if name.is_empty() {
                return HttpResponse::text(
                    "400 Bad Request",
                    json!({ "error": "missing tool name" }).to_string(),
                );
            }
            let arguments = request
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            match dispatch_tool(bot, status, name, &arguments).await {
                Ok(value) => HttpResponse::json(value.to_string()),
                Err(error) => HttpResponse::text(
                    "400 Bad Request",
                    json!({ "error": error }).to_string(),
                ),
            }
        }
        _ => HttpResponse::text(
            "404 Not Found",
            json!({ "error": "unknown endpoint" }).to_string(),
        ),
    }
}

async fn serve_http(bot: SharedBot, status: SharedStatus, bind_ip: IpAddr, http_port: u16) {
    let listener = TcpListener::bind(SocketAddr::new(bind_ip, http_port))
        .await
        .expect("bind HTTP bridge");
    loop {
        let (mut stream, _) = listener.accept().await.expect("accept HTTP connection");
        let bot = bot.clone();
        let status = status.clone();
        tokio::spawn(async move {
            if let Some(request) = read_request(&mut stream).await {
                let response = handle(&bot, &status, &request).await;
                write_response(
                    &mut stream,
                    response.status,
                    &response.headers,
                    &response.body,
                )
                .await;
            }
        });
    }
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = env::args().collect();
    if args.len() != 6 {
        eprintln!(
            "usage: mcagent-daemon <server_host> <server_port> <username> <uuid> <http_port>"
        );
        std::process::exit(2);
    }
    let host = args[1].clone();
    let port: u16 = args[2].parse().expect("server port must be u16");
    let username = args[3].clone();
    let uuid = args[4].clone();
    let http_port: u16 = args[5].parse().expect("http port must be u16");
    let http_bind_ip = env::var("MCAI_HTTP_BIND").ok();
    let http_bind_ip = parse_http_bind_ip(http_bind_ip.as_deref())
        .expect("MCAI_HTTP_BIND must be an IP literal (default: 127.0.0.1)");

    let runtime = ClientRuntime::connect(&host, port)
        .await
        .expect("connect to Minecraft server");
    let session = AgentSession::new(runtime).expect("construct AgentSession");
    let mut session = session;
    session
        .runtime_mut()
        .begin_login(&host, port, &username, &uuid)
        .await
        .expect("begin vanilla login");

    let bot = Arc::new(Mutex::new(Bot {
        session,
        messages: Vec::new(),
    }));
    let protocol_version = bot.lock().await.session.runtime().protocol_version();
    let status = Arc::new(Mutex::new(Status {
        protocol_version,
        ready: false,
        last_tick: json!({ "status": "starting" }),
        perception: json!({ "status": "unavailable" }),
        threats: json!({ "status": "unavailable", "level": "unknown", "nearby": [] }),
        nav_diag: json!({ "status": "none" }),
        approach_diag: json!({ "status": "none" }),
        tick_count: 0,
        route_legs_armed: 0,
        mcp_sessions: HashMap::new(),
    }));

    let http_bot = bot.clone();
    let http_status = status.clone();
    tokio::join!(
        drive(&bot, &status),
        serve_http(http_bot, http_status, http_bind_ip, http_port)
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn player_chat_falls_back_to_plain_message_when_unsigned_content_is_null() {
        let packet = json!({
            "unsignedChatContent": null,
            "plainMessage": "mcai synthetic chat echo",
            "content": "should not be used"
        });
        assert_eq!(
            flatten_text(player_chat_component(&packet)),
            "mcai synthetic chat echo"
        );
    }

    #[test]
    fn player_chat_prefers_non_null_unsigned_content() {
        let packet = json!({
            "unsignedChatContent": { "text": "unsigned body" },
            "plainMessage": "signed fallback"
        });
        assert_eq!(
            flatten_text(player_chat_component(&packet)),
            "unsigned body"
        );
    }

    #[test]
    fn mcp_tools_are_the_same_tool_surface_as_the_openai_style_list() {
        let mcp = mcp_tools();
        let legacy = tool_definitions();
        assert_eq!(mcp.len(), legacy.len());
        let names: Vec<&str> = mcp
            .iter()
            .filter_map(|tool| tool["name"].as_str())
            .collect();
        assert!(names.contains(&"observe"));
        assert!(names.contains(&"navigate_to"));
        assert!(names.contains(&"survey_terrain"));
        for tool in &mcp {
            assert!(tool["name"].is_string());
            assert!(tool["description"].is_string());
            assert_eq!(tool["inputSchema"]["type"], "object");
        }
    }

    #[test]
    fn json_rpc_helpers_shape_responses_as_the_protocol_requires() {
        let result = rpc_result(&json!(7), json!({ "ok": true }));
        assert_eq!(result["jsonrpc"], "2.0");
        assert_eq!(result["id"], 7);
        assert_eq!(result["result"]["ok"].as_bool(), Some(true));
        assert!(result.get("error").is_none());

        let error = rpc_error(&json!(8), -32601, "method not found: nope");
        assert_eq!(error["jsonrpc"], "2.0");
        assert_eq!(error["id"], 8);
        assert_eq!(error["error"]["code"], -32601);
        assert!(error.get("result").is_none());
    }

    #[test]
    fn session_ids_are_random_uuid_values_and_unique() {
        let first = new_mcp_session_id();
        let second = new_mcp_session_id();
        assert_ne!(first, second);
        assert!(uuid::Uuid::parse_str(&first).is_ok());
        assert!(uuid::Uuid::parse_str(&second).is_ok());
    }

    #[test]
    fn browser_origins_must_be_exact_loopback_authorities() {
        for origin in [
            "http://localhost",
            "http://localhost:5173",
            "https://LOCALHOST:8443",
            "http://127.0.0.1:8080",
            "http://127.0.0.2",
            "http://[::1]:9000",
        ] {
            assert!(is_loopback_origin(origin), "expected local origin: {origin}");
        }
        for origin in [
            "null",
            "http://localhost.attacker.example",
            "http://localhost.evil",
            "http://127.0.0.1.attacker.example",
            "http://192.168.1.20:8080",
            "https://example.com",
            "http://localhost@attacker.example",
            "http://localhost.evil:80/path",
            "http://[::2]:9000",
        ] {
            assert!(!is_loopback_origin(origin), "unexpected accepted origin: {origin}");
        }
    }

    #[test]
    fn http_bind_defaults_to_loopback_and_requires_an_ip_literal() {
        assert_eq!(parse_http_bind_ip(None).unwrap(), IpAddr::V4(std::net::Ipv4Addr::LOCALHOST));
        assert_eq!(parse_http_bind_ip(Some("0.0.0.0")).unwrap(), IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED));
        assert!(parse_http_bind_ip(Some("localhost")).is_err());
    }
}

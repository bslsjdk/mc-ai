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
//! - No new dependencies: the HTTP surface is a minimal HTTP/1.1 responder built
//!   on tokio, which the core crate already depends on.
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
//!
//! Passive perception: the drive loop refreshes the entity/threat snapshot
//! every tick using the read-only `observe_entities` tool. It sends no packets
//! and never interrupts navigation or mining, so the brain can poll the latest
//! surroundings without driving a tool call each time.

use std::{env, sync::Arc, time::Duration};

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
    /// Monotonic count of completed drive-loop ticks (liveness proof).
    tick_count: u64,
    /// How many times the active route armed its own next leg since the
    /// most recent navigation task was accepted. `nav_diag` keeps only the
    /// latest frame and a `moving` tick overwrites a `waypoint` one within
    /// milliseconds, so this counter proves that the tick loop, not the caller,
    /// advanced the course.
    route_legs_armed: u64,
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
            let text = flatten_text(
                data.get("unsignedChatContent")
                    .or_else(|| data.get("plainMessage"))
                    .or_else(|| data.get("content"))
                    .unwrap_or(&Value::Null),
            );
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
                        ) {
                            published.nav_diag = nav.clone();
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

/// Read a full HTTP request (headers + optional body) from a client.
async fn read_request(stream: &mut TcpStream) -> Option<(String, String, String)> {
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

    let mut content_len = 0usize;
    for line in lines {
        if let Some((k, v)) = line.split_once(':')
            && k.trim().eq_ignore_ascii_case("content-length")
        {
            content_len = v.trim().parse().unwrap_or(0);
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
    Some((method, path, body))
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    (0..=haystack.len() - needle.len()).find(|&i| &haystack[i..i + needle.len()] == needle)
}

async fn write_response(stream: &mut TcpStream, status: &str, body: &str) {
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes()).await;
    let _ = stream.flush().await;
}

/// Handle one HTTP request and return (status, body).
async fn handle(
    bot: &SharedBot,
    status: &SharedStatus,
    method: &str,
    path: &str,
    body: &str,
) -> (String, String) {
    let path = path.split('?').next().unwrap_or(path);
    match (method, path) {
        ("GET", "/messages") => {
            let guard = bot.lock().await;
            let since = guard.messages.len().saturating_sub(80);
            (
                "200 OK".to_owned(),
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
            });
            ("200 OK".to_owned(), response.to_string())
        }
        ("GET", "/tools") => {
            let response = json!({ "tools": tool_definitions() });
            ("200 OK".to_owned(), response.to_string())
        }
        ("GET", "/observe") => {
            let guard = bot.lock().await;
            ("200 OK".to_owned(), guard.session.observe().to_string())
        }
        ("GET", "/perception") => {
            let published = status.lock().await;
            (
                "200 OK".to_owned(),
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
            ("200 OK".to_owned(), published.threats.to_string())
        }
        ("POST", "/call") => {
            let request: Value = match serde_json::from_str(body) {
                Ok(value) => value,
                Err(error) => {
                    return (
                        "400 Bad Request".to_owned(),
                        json!({ "error": format!("invalid JSON: {error}") }).to_string(),
                    );
                }
            };
            let name = request["name"].as_str().unwrap_or("");
            if name.is_empty() {
                return (
                    "400 Bad Request".to_owned(),
                    json!({ "error": "missing tool name" }).to_string(),
                );
            }
            let arguments = request
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let mut guard = bot.lock().await;
            match guard.session.call_tool(name, &arguments).await {
                Ok(value) => {
                    // Publish task acceptance synchronously with the tool
                    // response. Otherwise /health can keep reporting the
                    // previous task's terminal "arrived" after a new route has
                    // already been accepted, and a brain cannot distinguish the
                    // stale terminal sample from the new task's first tick.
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
                    }
                    ("200 OK".to_owned(), value.to_string())
                }
                Err(error) => (
                    "400 Bad Request".to_owned(),
                    json!({ "error": error.to_string() }).to_string(),
                ),
            }
        }
        _ => (
            "404 Not Found".to_owned(),
            json!({ "error": "unknown endpoint" }).to_string(),
        ),
    }
}

async fn serve_http(bot: SharedBot, status: SharedStatus, http_port: u16) {
    let listener = TcpListener::bind(("0.0.0.0", http_port))
        .await
        .expect("bind HTTP bridge");
    loop {
        let (mut stream, _) = listener.accept().await.expect("accept HTTP connection");
        let bot = bot.clone();
        let status = status.clone();
        tokio::spawn(async move {
            if let Some((method, path, body)) = read_request(&mut stream).await {
                let (code, response) = handle(&bot, &status, &method, &path, &body).await;
                write_response(&mut stream, &code, &response).await;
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
        tick_count: 0,
        route_legs_armed: 0,
    }));

    let http_bot = bot.clone();
    let http_status = status.clone();
    tokio::join!(
        drive(&bot, &status),
        serve_http(http_bot, http_status, http_port)
    );
}

"""Live probe for the headless bot daemon's HTTP control bridge.

Starts `mcagent-daemon` against the disposable 1.21.1 server, then drives it
purely through HTTP — the same way an external "brain" would. Verifies:

  * GET  /health    -> daemon alive, protocol version, position_ready
  * GET  /tools     -> the semantic tool surface is exposed
  * GET  /observe   -> authoritative player state is readable
  * POST /call      -> `navigate_to` actually drives vanilla movement
  * POST /mcp       -> the same tools over MCP Streamable HTTP (JSON-RPC 2.0)

The bot never uses /tp, /give or any game command: RCON is not touched here.
"""

import json
import os
import subprocess
import sys
import time
import urllib.error
import urllib.request

HOST = os.environ.get("MCAI_LIVE_SERVER_HOST", "127.0.0.1")
GAME_PORT = int(os.environ.get("MCAI_LIVE_SERVER_PORT", "25570"))
HTTP_PORT = int(os.environ.get("MCAI_DAEMON_HTTP_PORT", "25590"))
DAEMON_BIN = os.environ.get(
    "MCAI_DAEMON_BIN", "rust/daemon/target/debug/mcagent-daemon"
)
USERNAME = "mcai_daemon"
UUID = "00000000-0000-0000-0000-000000000055"
BASE = f"http://127.0.0.1:{HTTP_PORT}"


def http(path, body=None, timeout=10):
    data = None if body is None else json.dumps(body).encode()
    req = urllib.request.Request(
        BASE + path,
        data=data,
        headers={"Content-Type": "application/json"},
        method="POST" if data is not None else "GET",
    )
    with urllib.request.urlopen(req, timeout=timeout) as response:
        return json.loads(response.read().decode())


def wait_health(proc, deadline):
    last = None
    while time.time() < deadline:
        if proc.poll() is not None:
            raise SystemExit(f"daemon exited early with code {proc.returncode}")
        try:
            return http("/health", timeout=2)
        except (urllib.error.URLError, TimeoutError, json.JSONDecodeError) as exc:
            last = exc
            time.sleep(0.5)
    raise SystemExit(f"daemon /health never became ready: {last}")


def wait_position_ready(deadline):
    last = None
    while time.time() < deadline:
        try:
            observe = http("/observe", timeout=2)
            if observe.get("position_ready"):
                return observe
            last = observe
        except (urllib.error.URLError, TimeoutError, json.JSONDecodeError) as exc:
            last = exc
        time.sleep(0.5)
    raise SystemExit(f"daemon never got authoritative position: {last}")



def raw_http(path, body=None, headers=None, method=None, timeout=10):
    """Like http(), but returns (status, headers, body) so MCP transport
    details (status codes, Mcp-Session-Id) can be asserted."""
    data = None if body is None else json.dumps(body).encode()
    req = urllib.request.Request(
        BASE + path,
        data=data,
        headers={"Content-Type": "application/json", **(headers or {})},
        method=method or ("POST" if data is not None else "GET"),
    )
    try:
        with urllib.request.urlopen(req, timeout=timeout) as response:
            return response.status, dict(response.headers), response.read().decode()
    except urllib.error.HTTPError as error:
        return error.code, dict(error.headers), error.read().decode()


def modern_mcp_probe():
    """Exercise the stateless 2026-07-28 transport without initialize or sessions."""
    version = "2026-07-28"
    accept = {"Accept": "application/json, text/event-stream"}

    def envelope(method, request_id, params=None, protocol=version):
        params = dict(params or {})
        params["_meta"] = {
            "io.modelcontextprotocol/protocolVersion": protocol,
            "io.modelcontextprotocol/clientInfo": {
                "name": "daemon_bridge_probe",
                "version": "1.0.0",
            },
            "io.modelcontextprotocol/clientCapabilities": {},
        }
        return {
            "jsonrpc": "2.0",
            "id": request_id,
            "method": method,
            "params": params,
        }

    def headers(method, name=None, protocol=version):
        result = {
            **accept,
            "MCP-Protocol-Version": protocol,
            "Mcp-Method": method,
        }
        if name is not None:
            result["Mcp-Name"] = name
        return result

    # Modern era starts with server/discover. It is stateless and does not
    # return a Mcp-Session-Id or ask the client to initialize.
    status, response_headers, body = raw_http(
        "/mcp",
        envelope("server/discover", 101),
        headers=headers("server/discover"),
    )
    assert status == 200, f"server/discover failed: {status} {body}"
    assert "Mcp-Session-Id" not in response_headers, (
        f"modern endpoint unexpectedly created a transport session: {response_headers}"
    )
    discover = json.loads(body)
    assert discover["jsonrpc"] == "2.0" and discover["id"] == 101, discover
    result = discover["result"]
    assert result["resultType"] == "complete", result
    assert version in result["supportedVersions"], result
    assert result["capabilities"]["tools"]["listChanged"] is False, result
    assert result["ttlMs"] == 0 and result["cacheScope"] == "private", result
    assert result["_meta"]["io.modelcontextprotocol/serverInfo"]["name"] == "mcagent-daemon", result
    print("MCP 2026-07-28 server/discover OK")

    # Any request may now be handled independently; no handshake or session
    # header is involved. Cache hints and the wire result discriminator are
    # mandatory even when the server chooses not to cache.
    status, _, body = raw_http(
        "/mcp",
        envelope("tools/list", 102),
        headers=headers("tools/list"),
    )
    assert status == 200, f"modern tools/list failed: {status} {body}"
    listing = json.loads(body)["result"]
    assert listing["resultType"] == "complete", listing
    assert listing["ttlMs"] == 0 and listing["cacheScope"] == "private", listing
    tools = listing["tools"]
    names = {tool["name"] for tool in tools}
    for required in ("observe", "navigate_to", "survey_terrain", "observe_entities"):
        assert required in names, f"modern tools/list missing {required}: {sorted(names)}"
    assert [tool["name"] for tool in tools] == sorted(tool["name"] for tool in tools), (
        "modern tools/list must have deterministic name order"
    )

    status, _, body = raw_http(
        "/mcp",
        envelope("tools/call", 103, {"name": "observe", "arguments": {}}),
        headers=headers("tools/call", "observe"),
    )
    assert status == 200, f"modern tools/call failed: {status} {body}"
    call = json.loads(body)
    assert call["id"] == 103, call
    result = call["result"]
    assert result["resultType"] == "complete" and result["isError"] is False, result
    observed = json.loads(result["content"][0]["text"])
    assert observed["player"]["position"], observed
    assert isinstance(result.get("structuredContent"), dict), result
    assert result["_meta"]["io.modelcontextprotocol/serverInfo"]["name"] == "mcagent-daemon", result
    print("MCP 2026-07-28 tools/list + tools/call OK:", observed["player"]["position"])

    # Header/body disagreement must be rejected before dispatch.
    status, _, body = raw_http(
        "/mcp",
        envelope("tools/list", 110),
        headers=headers("tools/call"),
    )
    assert status == 400 and json.loads(body)["error"]["code"] == -32020, (
        f"Mcp-Method mismatch was not rejected: {status} {body}"
    )
    status, _, body = raw_http(
        "/mcp",
        envelope("tools/call", 111, {"name": "observe", "arguments": {}}),
        headers=headers("tools/call"),
    )
    assert status == 400 and json.loads(body)["error"]["code"] == -32020, (
        f"missing Mcp-Name was not rejected: {status} {body}"
    )
    status, _, body = raw_http(
        "/mcp",
        envelope("tools/call", 112, {"name": "observe", "arguments": {}}),
        headers=headers("tools/call", "other-tool"),
    )
    assert status == 400 and json.loads(body)["error"]["code"] == -32020, (
        f"Mcp-Name mismatch was not rejected: {status} {body}"
    )
    status, _, body = raw_http(
        "/mcp",
        envelope("tools/list", 113, protocol="2026-07-29"),
        headers=headers("tools/list", protocol="2026-07-28"),
    )
    assert status == 400 and json.loads(body)["error"]["code"] == -32020, (
        f"protocol metadata/header mismatch was not rejected: {status} {body}"
    )
    status, _, body = raw_http(
        "/mcp",
        envelope("tools/list", 114, protocol="2026-07-29"),
        headers=headers("tools/list", protocol="2026-07-29"),
    )
    error = json.loads(body)["error"]
    assert status == 400 and error["code"] == -32022, (
        f"unsupported protocol version was not reported: {status} {body}"
    )
    assert error["data"]["supported"] == [version], error
    print("MCP 2026-07-28 header and version validation OK")

    # The legacy initialize method is intentionally not part of the modern
    # stateless protocol; older revisions remain covered by mcp_probe().
    status, _, body = raw_http(
        "/mcp",
        envelope("initialize", 115),
        headers=headers("initialize"),
    )
    assert status == 404 and json.loads(body)["error"]["code"] == -32601, (
        f"modern endpoint must not expose legacy initialize: {status} {body}"
    )
    status, _, _ = raw_http("/mcp", headers=headers("tools/list"))
    assert status == 405, "modern Streamable HTTP must not expose a GET stream"
    print("MCP 2026-07-28 stateless lifecycle OK")


def mcp_probe():
    """Exercise legacy Streamable HTTP sessions, version pinning and origin checks."""
    accept = {"Accept": "application/json, text/event-stream"}
    init_body = {
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "daemon_bridge_probe", "version": "1.0.0"},
        },
    }

    status, headers, body = raw_http("/mcp", init_body, headers=accept)
    assert status == 200, f"initialize failed: {status} {body}"
    first_session = headers.get("Mcp-Session-Id")
    assert first_session, f"initialize did not return Mcp-Session-Id: {headers}"
    init = json.loads(body)
    assert init["jsonrpc"] == "2.0" and init["id"] == 1, f"bad initialize response: {init}"
    result = init["result"]
    assert result["protocolVersion"] == "2025-06-18", f"unexpected version: {result}"
    assert "tools" in result["capabilities"], f"missing tools capability: {result}"
    assert result["serverInfo"]["name"] == "mcagent-daemon", f"missing serverInfo: {result}"

    # A second client must not overwrite the first client's active session.
    second_init = {
        **init_body,
        "id": 10,
        "params": {
            **init_body["params"],
            "protocolVersion": "2025-03-26",
        },
    }
    status, headers, body = raw_http("/mcp", second_init, headers=accept)
    assert status == 200, f"second initialize failed: {status} {body}"
    second_session = headers.get("Mcp-Session-Id")
    assert second_session and second_session != first_session, "MCP sessions are not independent"
    second_result = json.loads(body)["result"]
    assert second_result["protocolVersion"] == "2025-03-26", (
        f"second session did not negotiate its own protocol version: {second_result}"
    )

    def session_headers(session, version="2025-06-18"):
        return {
            **accept,
            "Mcp-Session-Id": session,
            "MCP-Protocol-Version": version,
        }

    # Notifications get 202 and no body.
    status, _, body = raw_http(
        "/mcp",
        {"jsonrpc": "2.0", "method": "notifications/initialized"},
        headers=session_headers(first_session),
    )
    assert status == 202 and body == "", f"initialized notification: {status} {body!r}"

    # Missing/incorrect session or negotiated protocol version must fail closed.
    status, _, _ = raw_http(
        "/mcp", {"jsonrpc": "2.0", "id": 2, "method": "tools/list"}, headers=accept
    )
    assert status == 400, f"tools/list without session should be 400, got {status}"
    status, _, _ = raw_http(
        "/mcp",
        {"jsonrpc": "2.0", "id": 20, "method": "tools/list"},
        headers={**accept, "Mcp-Session-Id": first_session},
    )
    assert status == 400, f"missing protocol version should be 400, got {status}"
    status, _, _ = raw_http(
        "/mcp",
        {"jsonrpc": "2.0", "id": 21, "method": "tools/list"},
        headers={**session_headers(first_session), "MCP-Protocol-Version": "2025-03-26"},
    )
    assert status == 400, "a session must stay pinned to its negotiated protocol version"
    status, _, _ = raw_http(
        "/mcp",
        {"jsonrpc": "2.0", "id": 22, "method": "tools/list"},
        headers=session_headers("not-a-real-session"),
    )
    assert status == 404, "unknown MCP sessions must not be accepted"

    status, _, body = raw_http(
        "/mcp",
        {"jsonrpc": "2.0", "id": 2, "method": "tools/list"},
        headers=session_headers(first_session),
    )
    assert status == 200, f"tools/list failed: {status} {body}"
    tools = json.loads(body)["result"]["tools"]
    names = {tool["name"] for tool in tools}
    for required in ("observe", "navigate_to", "survey_terrain", "observe_entities"):
        assert required in names, f"MCP tool {required} missing: {sorted(names)}"
    for tool in tools:
        assert isinstance(tool.get("description"), str), f"tool without description: {tool}"
        assert tool.get("inputSchema", {}).get("type") == "object", f"bad schema: {tool}"
    print("MCP tools/list OK:", len(tools), "tools")

    status, _, body = raw_http(
        "/mcp",
        {
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {"name": "observe", "arguments": {}},
        },
        headers=session_headers(first_session),
    )
    assert status == 200, f"tools/call observe failed: {status} {body}"
    call = json.loads(body)
    assert call["id"] == 3, f"wrong id echoed: {call}"
    result = call["result"]
    assert result["isError"] is False, f"observe reported an error: {result}"
    assert result["content"][0]["type"] == "text", f"no text content: {result}"
    observed = json.loads(result["content"][0]["text"])
    assert observed["player"]["position"], f"observe text is not player state: {observed}"
    assert isinstance(result.get("structuredContent"), dict), f"missing structuredContent: {result}"
    print("MCP tools/call observe OK:", observed["player"]["position"])

    # Origin checks protect every control route, not only the MCP endpoint.
    for hostile_origin in (
        "http://attacker.example",
        "http://localhost.attacker.example",
        "http://127.0.0.1.attacker.example",
    ):
        status, _, _ = raw_http(
            "/mcp",
            {"jsonrpc": "2.0", "id": 30, "method": "tools/list"},
            headers={**session_headers(first_session), "Origin": hostile_origin},
        )
        assert status == 403, f"hostile MCP Origin was accepted: {hostile_origin} -> {status}"
    status, _, _ = raw_http(
        "/call",
        {"name": "observe", "arguments": {}},
        headers={"Origin": "http://localhost.attacker.example"},
    )
    assert status == 403, "legacy /call endpoint must share the Origin guard"
    print("MCP Origin checks OK")

    # Unknown method -> JSON-RPC method-not-found, not an HTTP failure.
    status, _, body = raw_http(
        "/mcp",
        {"jsonrpc": "2.0", "id": 4, "method": "nope/never"},
        headers=session_headers(first_session),
    )
    assert status == 200, f"unknown method should be a JSON-RPC error, got {status}"
    assert json.loads(body)["error"]["code"] == -32601, f"wrong error: {body}"

    status, _, _ = raw_http(
        "/mcp", headers=session_headers(first_session)
    )
    assert status == 405, f"GET /mcp should be 405, got {status}"

    # Deleting one session must not invalidate the other.
    status, _, _ = raw_http(
        "/mcp", headers=session_headers(second_session, "2025-03-26"), method="DELETE"
    )
    assert status == 204, f"DELETE second session failed: {status}"
    status, _, body = raw_http(
        "/mcp",
        {"jsonrpc": "2.0", "id": 40, "method": "tools/list"},
        headers=session_headers(first_session),
    )
    assert status == 200, f"deleting another session invalidated the first: {status} {body}"
    status, _, _ = raw_http(
        "/mcp", headers=session_headers(first_session), method="DELETE"
    )
    assert status == 204, f"DELETE first session failed: {status}"
    print("MCP independent session lifecycle OK")

def chat_probe():
    """Verify plain chat and slash commands use distinct Vanilla packet paths."""
    marker = f"mcai-plain-chat-probe-{time.time_ns()}"
    sent = http(
        "/call",
        {"name": "send_chat", "arguments": {"message": marker}},
    )
    assert sent.get("status") == "sent" and sent.get("via") == "chat_message", (
        f"plain text did not use chat_message: {sent}"
    )
    assert sent.get("server_acknowledged") is False, (
        f"packet write must not be reported as server acknowledgement: {sent}"
    )
    assert marker not in json.dumps(sent), "send_chat must not echo private message text"

    deadline = time.time() + 8
    echoed = None
    last_messages = None
    while time.time() < deadline:
        last_messages = http("/messages", timeout=2)
        for entry in last_messages.get("messages", []):
            if marker in entry.get("text", ""):
                echoed = entry
                break
        if echoed is not None:
            break
        time.sleep(0.1)
    assert echoed is not None, (
        f"server did not echo the synthetic plain-chat marker: {last_messages}"
    )
    print("send_chat plain text echoed by the server without exposing its payload")

    command = http(
        "/call",
        {"name": "send_chat", "arguments": {"message": "/help"}},
    )
    assert command.get("status") == "sent" and command.get("via") == "chat_command", (
        f"slash-prefixed input did not use chat_command: {command}"
    )
    assert command.get("server_acknowledged") is False, (
        f"command packet write must not imply server acknowledgement: {command}"
    )
    assert "/help" not in json.dumps(command), "send_chat must not echo command text"
    print("send_chat slash command uses chat_command without echoing command text")


def main():
    proc = subprocess.Popen(
        [
            DAEMON_BIN,
            HOST,
            str(GAME_PORT),
            USERNAME,
            UUID,
            str(HTTP_PORT),
        ],
        stdout=sys.stdout,
        stderr=sys.stderr,
    )
    try:
        deadline = time.time() + 120
        health = wait_health(proc, deadline)
        assert health.get("status") == "ok", f"bad health: {health}"

        tools = http("/tools")
        names = {t["function"]["name"] for t in tools["tools"]}
        for required in ("observe", "observe_entities", "navigate_to", "cancel_navigation", "survey_terrain"):
            assert required in names, f"tool {required} missing from /tools: {sorted(names)}"

        observe = wait_position_ready(deadline)
        player = observe["player"]
        assert player.get("game_mode") == "Creative", f"unexpected game mode: {player}"
        print("daemon HTTP bridge live:", health, "tools:", len(names))

        modern_mcp_probe()
        mcp_probe()
        chat_probe()

        # The brain must be able to *see* entities through the HTTP bridge.
        # observe_entities is read-only; verify the live tool returns a well
        # formed observation shape with authoritative origin before driving.
        entities = http("/call", {
            "name": "observe_entities",
            "arguments": {"radius": 32, "hostiles_only": False},
        })
        assert entities.get("status") == "observed", f"observe_entities failed: {entities}"
        assert isinstance(entities.get("origin"), list) and len(entities["origin"]) == 3, \
            f"missing authoritative origin: {entities}"
        assert isinstance(entities.get("entities"), list), f"missing entities list: {entities}"
        for row in entities["entities"]:
            assert set(("entity_id", "entity_type", "entity_name", "hostile", "distance", "bearing")) <= row.keys(), \
                f"incomplete entity row: {row}"
        print("observe_entities via HTTP OK:",
              {"tracked": entities.get("tracked_entities"),
               "visible": entities.get("visible_count")})

        # Passive perception: the daemon refreshes the snapshot in its own
        # tick loop, so the brain can just poll /perception and /threats
        # without driving a tool call each time. Wait for it to go observed.
        perception = {"status": "unavailable"}
        per_deadline = time.time() + 10
        while time.time() < per_deadline:
            perception = http("/perception", timeout=2)
            if perception.get("status") == "observed":
                break
            time.sleep(0.2)
        assert perception.get("status") == "observed", f"passive perception never refreshed: {perception}"
        per = perception["perception"]
        assert isinstance(per.get("entities"), list) and len(per["origin"]) == 3, \
            f"bad passive snapshot: {per}"
        threats = perception["threats"]
        assert threats.get("status") == "observed", f"bad threat alert: {threats}"
        assert threats.get("level") in ("clear", "warning", "high", "critical"), \
            f"unexpected threat level: {threats}"
        assert isinstance(threats.get("nearby"), list), f"missing nearby list: {threats}"
        health2 = http("/health", timeout=2)
        assert "threat_level" in health2, f"health missing threat_level: {health2}"
        print("passive perception via HTTP OK:",
              {"visible": per.get("visible_count"),
               "threat_level": threats.get("level"),
               "health_threat": health2.get("threat_level")})

        # Drive one real navigation step through the HTTP bridge. The server
        # spawn is a flat floor, so a short goal stays inside loaded chunks.
        start = player["position"]
        goal = {
            "x": int(start[0]),
            "y": int(start[1]),
            "z": int(start[2]) + 3,
        }
        accepted = http("/call", {"name": "navigate_to", "arguments": goal})
        assert accepted.get("status") == "accepted", f"navigate_to rejected: {accepted}"
        print("navigate_to via HTTP accepted:", goal)

        moved = False
        nav_deadline = time.time() + 30
        while time.time() < nav_deadline:
            state = http("/observe", timeout=2)
            pos = state["player"].get("position")
            nav = state.get("navigation", {})
            if pos and abs(pos[2] - goal["z"]) < 2.0:
                moved = True
                break
            if nav.get("status") == "idle" and pos and abs(pos[2] - start[2]) >= 2.0:
                moved = True
                break
            time.sleep(0.25)
        assert moved, f"bot did not move toward the HTTP goal; last observe: {state}"

        # The perception worker refreshes every two drive ticks. The /observe
        # loop above can see movement before that next passive snapshot is
        # published, so wait for the asynchronous snapshot to catch up rather
        # than treating one stale-but-valid snapshot as a runtime failure.
        # Do not call /observe here: this still proves perception refreshes
        # independently while navigation is moving.
        per_after = {"status": "unavailable"}
        moved_origin = None
        perception_deadline = time.time() + 5
        while time.time() < perception_deadline:
            per_after = http("/perception", timeout=2)
            if per_after.get("status") == "observed":
                origin = per_after.get("perception", {}).get("origin")
                if (isinstance(origin, list) and len(origin) == 3
                        and abs(origin[2] - start[2]) >= 0.5):
                    moved_origin = origin
                    break
            time.sleep(0.1)
        assert moved_origin is not None, (
            f"passive perception did not follow movement within 5s: "
            f"start={start} last_snapshot={per_after}"
        )
        print("passive perception followed movement:",
              {"start_z": start[2], "origin_z": moved_origin[2]})

        cancelled = http("/call", {"name": "cancel_navigation", "arguments": {}})
        assert cancelled.get("status") in ("cancelled", "idle"), f"cancel failed: {cancelled}"
        print("daemon bridge moved the bot and accepted cancel — OK")
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            proc.kill()


if __name__ == "__main__":
    main()

"""Live probe for the headless bot daemon's HTTP control bridge.

Starts `mcagent-daemon` against the disposable 1.21.1 server, then drives it
purely through HTTP — the same way an external "brain" would. Verifies:

  * GET  /health    -> daemon alive, protocol version, position_ready
  * GET  /tools     -> the semantic tool surface is exposed
  * GET  /observe   -> authoritative player state is readable
  * POST /call      -> `navigate_to` actually drives vanilla movement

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

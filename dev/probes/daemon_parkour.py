"""Parkour probe on a real third-party parkour map (Parkour Volcano, Hielke Maps).

The bot is handed ONE destination - the last pad of the course - and nothing
else. The A* planner inside the daemon is expected to find the whole route
itself, from the start pad to that destination, and to walk it while it plans.
No per-jump waypoints, no offline route, no per-leg tool call.

Acceptance:
  * navigate_to accepts exactly one goal coordinate with profile=parkour;
  * the pilot reports arrived on its own, without any further tool call;
  * the server's authoritative position is on_ground=true within
    0.4/0.08/0.4 of the destination centre on two distinct ticks;
  * the pilot planned the route itself: stats.plans >= 1 and edges > 1.

The map's datapack moves every joining player to its lobby and offers a
`restart` scoreboard trigger that does the same teleport as the map's own
restart button. The probe fires that trigger once with the vanilla
`/trigger restart set 1` chat command; no /give, /setblock, /tp or /locate is
sent by the probe.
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
HTTP_PORT = int(os.environ.get("MCAI_DAEMON_HTTP_PORT", "25592"))
DAEMON_BIN = os.environ.get(
    "MCAI_DAEMON_BIN", "rust/daemon/target/debug/mcagent-daemon"
)
USERNAME = "mcai_parkour"
UUID = "00000000-0000-0000-0000-000000000057"
BASE = f"http://127.0.0.1:{HTTP_PORT}"

# Feet-block cell the map's own restart point drops the player on.
START_FEET = (-1, 147, 85)
# Lobby spawn the datapack teleports a joining player to.
LOBBY_FEET = (0, 162, -1)
# The one destination the bot is given: the last pad of the course.
DESTINATION = (28, 150, 87)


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


def report(level, message):
    """Publish an Actions annotation so failures are readable through the API."""
    text = str(message)
    print(text[:4000], flush=True)
    escaped = text.replace("%", "%25").replace("\r", "%0D").replace("\n", "%0A")
    print(f"::{level} title=parkour-probe::{escaped[:6000]}", flush=True)


def fail(message):
    report("error", message)
    raise SystemExit(message)


def wait_ready(proc, deadline):
    last = None
    while time.time() < deadline:
        if proc.poll() is not None:
            raise SystemExit(f"daemon exited early with code {proc.returncode}")
        try:
            observe = http("/observe", timeout=2)
            if observe.get("position_ready"):
                return observe
            last = observe
        except (urllib.error.URLError, TimeoutError, json.JSONDecodeError) as exc:
            last = exc
        time.sleep(0.5)
    raise SystemExit(f"daemon never got authoritative position: {last}")


def near(position, cell, tol_h=1.2, tol_y=1.0):
    if not position:
        return False
    cx, cy, cz = cell
    return (
        abs(position[0] - (cx + 0.5)) <= tol_h
        and abs(position[1] - cy) <= tol_y
        and abs(position[2] - (cz + 0.5)) <= tol_h
    )


def wait_near(proc, deadline, cell, label, tol_h=1.2, tol_y=1.0):
    last = None
    while time.time() < deadline:
        if proc.poll() is not None:
            raise SystemExit(f"daemon exited early with code {proc.returncode}")
        try:
            observe = http("/observe", timeout=3)
            last = observe
            if near(observe["player"].get("position"), cell, tol_h, tol_y):
                return observe
        except (urllib.error.URLError, TimeoutError, json.JSONDecodeError) as exc:
            last = exc
        time.sleep(0.25)
    raise SystemExit(
        f"bot never reached {label} {cell}; last position: "
        f"{(last or {}).get('player', {}).get('position') if isinstance(last, dict) else last}"
    )


def confirm_chunks_loaded(radius=4, deadline_seconds=60):
    deadline = time.time() + deadline_seconds
    last = None
    while time.time() < deadline:
        survey = http("/call", {"name": "survey_terrain", "arguments": {"radius": radius}})
        unknown = [c for c in survey["columns"] if c["kind"] == "unknown"]
        last = unknown
        if not unknown:
            return survey
        time.sleep(0.5)
    raise SystemExit(f"course chunks never fully loaded: {last[:4]}")


def main():
    proc = subprocess.Popen(
        [DAEMON_BIN, HOST, str(GAME_PORT), USERNAME, UUID, str(HTTP_PORT)],
        stdout=sys.stdout,
        stderr=sys.stderr,
    )
    try:
        observe = wait_ready(proc, time.time() + 150)
        print("first authoritative position:", observe["player"]["position"],
              "mode:", observe["player"].get("game_mode"))

        observe = wait_near(proc, time.time() + 90, LOBBY_FEET, "the map lobby", tol_h=4.0, tol_y=4.0)
        print("in map lobby at:", observe["player"]["position"],
              "mode:", observe["player"].get("game_mode"))

        triggered = http("/call", {
            "name": "send_chat",
            "arguments": {"message": "/trigger restart set 1"},
        })
        print("restart trigger:", json.dumps(triggered, sort_keys=True))

        observe = wait_near(proc, time.time() + 90, START_FEET, "the course start pad", tol_h=1.5, tol_y=1.2)
        print("on course start at:", observe["player"]["position"],
              "mode:", observe["player"].get("game_mode"))

        confirm_chunks_loaded()

        gx, gy, gz = DESTINATION
        accepted = http("/call", {
            "name": "navigate_to",
            "arguments": {"x": gx, "y": gy, "z": gz, "profile": "parkour"},
        })
        assert accepted.get("status") == "accepted", f"navigate_to rejected: {accepted}"
        print("single destination accepted:", json.dumps(accepted, sort_keys=True))

        goal_centre = (gx + 0.5, float(gy), gz + 0.5)
        start_health = http("/health", timeout=3)
        start_tick = start_health.get("tick_count") or 0

        landed_samples = 0
        last_diag = None
        trace = []
        last_sample_key = None
        last_observe = None
        deadline = time.time() + 900
        last_http_error = None
        position = None
        player_state = {}
        nav_stats = {}
        arrived_reported = False
        while time.time() < deadline:
            try:
                health = http("/health", timeout=10)
            except (urllib.error.URLError, TimeoutError) as exc:
                last_http_error = exc
                time.sleep(0.2)
                continue
            diag = health.get("nav_diag")
            if diag:
                last_diag = diag
            health_tick = health.get("tick_count")
            status = diag.get("status") if isinstance(diag, dict) else None
            sample_key = (health_tick // 20, status)
            if sample_key != last_sample_key:
                trace.append({
                    "health_tick": health_tick,
                    "status": status,
                    "nav": diag,
                })
                last_sample_key = sample_key
                if len(trace) > 120:
                    trace.pop(0)
                # The step log is not always reachable through the API; a small
                # number of annotations carries the live state trace instead.
                if len(trace) <= 25:
                    report("notice", f"parkour state {status} at tick {health_tick}: "
                           + json.dumps(diag, sort_keys=True)[:900])

            try:
                state = http("/observe", timeout=10)
            except (urllib.error.URLError, TimeoutError) as exc:
                last_http_error = exc
                time.sleep(0.2)
                continue
            last_observe = state
            player_state = state["player"]
            position = player_state.get("position")
            running = state.get("navigation")
            if isinstance(running, dict) and running.get("status") == "running":
                nav_stats = running
            if isinstance(diag, dict) and diag.get("status") == "arrived":
                nav_stats = {
                    "status": "arrived",
                    "plans": diag.get("plans"),
                    "replans": diag.get("replans"),
                    "edges": diag.get("edges"),
                    "ticks": diag.get("ticks"),
                    "at": diag.get("at"),
                }
            if diag and diag.get("status") == "failed":
                fail(
                    f"parkour navigation failed: {diag} "
                    f"(last_http_error={last_http_error}) "
                    f"(position={position}, on_ground={player_state.get('on_ground')}, "
                    f"navigation={json.dumps(nav_stats, sort_keys=True)}, "
                    f"trace={json.dumps(trace[-30:], sort_keys=True)})"
                )
            if diag and diag.get("status") == "arrived":
                arrived_reported = True
            grounded_at_goal = (
                position is not None
                and player_state.get("on_ground") is True
                and abs(position[0] - goal_centre[0]) < 0.4
                and abs(position[1] - goal_centre[1]) < 0.08
                and abs(position[2] - goal_centre[2]) < 0.4
            )
            landed_samples = landed_samples + 1 if grounded_at_goal else 0
            if landed_samples >= 2 and arrived_reported:
                break
            time.sleep(0.05)
        else:
            fail(
                f"parkour navigation did not finish in time: position={position}, "
                f"arrived_reported={arrived_reported}, last_diag={last_diag}, "
                f"navigation={json.dumps(nav_stats, sort_keys=True)}, "
                f"trace={json.dumps(trace[-30:], sort_keys=True)}"
            )

        end_health = http("/health", timeout=3)
        end_tick = end_health.get("tick_count") or 0
        assert landed_samples >= 2, (
            f"final position was not confirmed grounded at the destination: {position}"
        )
        assert arrived_reported, "pilot never reported arrived on its own"
        assert nav_stats.get("plans", 0) >= 1, (
            f"the pilot did not plan the route itself: {nav_stats}"
        )
        assert nav_stats.get("edges", 0) > 1, (
            f"the pilot walked only {nav_stats.get('edges')} edges, not a real route: {nav_stats}"
        )
        report("notice", "parkour single-destination navigation OK: " + json.dumps({
            "map": "Parkour Volcano (Hielke Maps, DataVersion 3953)",
            "start_feet": list(START_FEET),
            "destination": list(DESTINATION),
            "final_position": position,
            "on_ground": player_state.get("on_ground"),
            "navigation": nav_stats,
            "nav_ticks": end_tick - start_tick,
            "plans": nav_stats.get("plans"),
            "replans": nav_stats.get("replans"),
            "edges": nav_stats.get("edges"),
        }, sort_keys=True))
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            proc.kill()


if __name__ == "__main__":
    main()

"""Parkour probe on a real third-party parkour map (Parkour Volcano, Hielke Maps).

Course geometry is read out of the map's own chunk data (Anvil/NBT, all
region files scanned), not invented:

    start pad    feet cell (-1,147,85)  gravel / jungle_planks plaza
    route        39 consecutive jumps over infested_stone and oak_leaves pads
                 between x -6..26, y 141..158, z 60..89, gaps 1.0-2.16
                 blocks, dy in {-2,-1,0,+1}

Every waypoint below is a real feet-block cell whose two air blocks were
verified in the map file and whose support block is solid. The route was
extracted by scanning the world for standable cells, connecting pads that a
sprint jump can actually cross (gap <= 3.6, dy in -2..+1, straight-line air
clearance sampled through the jump arc) and taking a chain from the pad the
map's own restart point drops the player on.

How the bot gets to the start: the map's datapack teleports every joining
player to its lobby and offers a `restart` scoreboard trigger that does the
same teleport as the map's own restart button. The probe fires that trigger
once with the vanilla `/trigger restart set 1` chat command. No /give,
/setblock, /tp or /locate is ever sent; the only server interaction is the
map's own public trigger plus normal movement packets.

Acceptance is unchanged and strict: the daemon must plan and execute every
leg through the generic Pilot/Executor, the route runner must arm all 38
hand-offs itself, and the final landing must be confirmed by the server's
authoritative position as on_ground=true within 0.4/0.08/0.4 of the last
waypoint centre on two distinct ticks.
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

# Ordered feet-block waypoints read out of the map's chunk data.
WAYPOINTS = [
    (5, 148, 84),
    (9, 147, 83),
    (15, 146, 82),
    (15, 144, 80),
    (9, 145, 77),
    (12, 144, 77),
    (12, 143, 67),
    (14, 143, 65),
    (17, 143, 66),
    (18, 141, 63),
    (26, 142, 66),
    (24, 143, 66),
    (24, 144, 68),
    (24, 143, 70),
    (22, 144, 73),
    (25, 144, 83),
    (30, 144, 76),
    (28, 145, 77),
    (22, 145, 82),
    (21, 146, 83),
    (18, 147, 82),
    (15, 148, 83),
    (11, 149, 84),
    (13, 150, 84),
    (21, 151, 85),
    (18, 152, 85),
    (11, 152, 86),
    (13, 153, 86),
    (17, 154, 86),
    (19, 155, 86),
    (26, 154, 87),
    (24, 155, 87),
    (27, 156, 89),
    (29, 154, 90),
    (31, 153, 91),
    (29, 153, 89),
    (27, 154, 88),
    (30, 152, 89),
    (28, 150, 87),
]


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

        # The map's datapack moves every joining player into its lobby.
        observe = wait_near(proc, time.time() + 90, LOBBY_FEET, "the map lobby", tol_h=4.0, tol_y=4.0)
        print("in map lobby at:", observe["player"]["position"],
              "mode:", observe["player"].get("game_mode"))

        # Use the map's own restart trigger to stand on the course start pad,
        # exactly like its restart button. No /tp is sent by the probe.
        triggered = http("/call", {
            "name": "send_chat",
            "arguments": {"message": "/trigger restart set 1"},
        })
        print("restart trigger:", json.dumps(triggered, sort_keys=True))

        observe = wait_near(proc, time.time() + 90, START_FEET, "the course start pad", tol_h=1.5, tol_y=1.2)
        print("on course start at:", observe["player"]["position"],
              "mode:", observe["player"].get("game_mode"))

        confirm_chunks_loaded()

        waypoints = [{"x": x, "y": y, "z": z} for (x, y, z) in WAYPOINTS]
        first = waypoints[0]
        preview = http("/call", {
            "name": "preview_navigation",
            "arguments": {**first, "budget_ms": 1500},
        }, timeout=10)
        print("first-leg navigation preflight:", json.dumps(preview, sort_keys=True))

        accepted = http("/call", {
            "name": "navigate_route",
            "arguments": {"waypoints": waypoints},
        })
        assert accepted.get("status") == "accepted", f"navigate_route rejected: {accepted}"
        print("route accepted:", json.dumps(accepted, sort_keys=True))

        last_goal = WAYPOINTS[-1]
        goal_centre = (last_goal[0] + 0.5, float(last_goal[1]), last_goal[2] + 0.5)
        start_health = http("/health", timeout=3)
        start_tick = start_health.get("tick_count") or 0

        landed_samples = 0
        last_diag = None
        trace = []
        leg_ticks = []
        seen_armed = 0
        last_sample_key = None
        deadline = time.time() + 900
        position = None
        player_state = {}
        while time.time() < deadline:
            health = http("/health", timeout=3)
            diag = health.get("nav_diag")
            if diag:
                last_diag = diag
            armed = health.get("route_legs_armed") or 0
            health_tick = health.get("tick_count")
            status = diag.get("status") if isinstance(diag, dict) else None
            sample_key = (health_tick, status, armed)
            if sample_key != last_sample_key:
                trace.append({
                    "health_tick": health_tick,
                    "status": status,
                    "route_legs_armed": armed,
                    "nav": diag,
                })
                last_sample_key = sample_key
                if len(trace) > 200:
                    trace.pop(0)
            if armed > seen_armed:
                leg_ticks.append({
                    "legs_done": armed,
                    "tick": health_tick,
                    "nav": diag,
                })
                seen_armed = armed

            state = http("/observe", timeout=3)
            player_state = state["player"]
            position = player_state.get("position")
            if diag and diag.get("status") == "failed":
                raise SystemExit(
                    f"parkour route failed at leg {armed + 1}: {diag} "
                    f"(position={position}, on_ground={player_state.get('on_ground')}, "
                    f"velocity={player_state.get('velocity')}, "
                    f"route_legs_armed={armed}, trace={json.dumps(trace, sort_keys=True)})"
                )
            grounded_at_goal = (
                position is not None
                and player_state.get("on_ground") is True
                and abs(position[0] - goal_centre[0]) < 0.4
                and abs(position[1] - goal_centre[1]) < 0.08
                and abs(position[2] - goal_centre[2]) < 0.4
            )
            landed_samples = landed_samples + 1 if grounded_at_goal else 0
            if landed_samples >= 2 and seen_armed >= len(WAYPOINTS) - 1:
                break
            time.sleep(0.05)
        else:
            raise SystemExit(
                f"parkour route did not finish in time: legs_armed={seen_armed}/"
                f"{len(WAYPOINTS) - 1}, position={position}, last_diag={last_diag}, "
                f"trace={json.dumps(trace[-40:], sort_keys=True)}"
            )

        end_health = http("/health", timeout=3)
        end_tick = end_health.get("tick_count") or 0
        assert seen_armed == len(WAYPOINTS) - 1, (
            f"route runner armed {seen_armed} hand-offs, expected {len(WAYPOINTS) - 1}"
        )
        print("parkour route OK:", json.dumps({
            "map": "Parkour Volcano (Hielke Maps, DataVersion 3953)",
            "start_feet": list(START_FEET),
            "waypoints": len(WAYPOINTS),
            "final_feet": list(last_goal),
            "final_position": position,
            "route_legs_armed": seen_armed,
            "route_ticks": end_tick - start_tick,
            "leg_samples": leg_ticks,
        }, sort_keys=True))
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            proc.kill()


if __name__ == "__main__":
    main()

"""Daemon HTTP bridge on *natural* terrain (survival world, no RCON).

`daemon_bridge.py` runs against a flat creative world with a laid stone floor,
so it never proves the daemon can drive the bot on terrain a real server
generates. On a phone against a real survival world the daemon accepted
`navigate_to` and the player never moved.

This probe keeps the daemon's own tick loop (the thing that differs from the
in-process `live_navigation_natural` test) and drives it purely over HTTP
against a natural survival world. It fails loudly with the daemon's own
navigation diagnostic if the player does not actually move.
"""

import json
import math
import os
import subprocess
import sys
import time
import urllib.error
import urllib.request

HOST = os.environ.get("MCAI_LIVE_SERVER_HOST", "127.0.0.1")
GAME_PORT = int(os.environ.get("MCAI_LIVE_SERVER_PORT", "25570"))
HTTP_PORT = int(os.environ.get("MCAI_DAEMON_HTTP_PORT", "25591"))
DAEMON_BIN = os.environ.get(
    "MCAI_DAEMON_BIN", "rust/daemon/target/debug/mcagent-daemon"
)
USERNAME = "mcai_navnat"
UUID = "00000000-0000-0000-0000-000000000056"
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


def main():
    proc = subprocess.Popen(
        [DAEMON_BIN, HOST, str(GAME_PORT), USERNAME, UUID, str(HTTP_PORT)],
        stdout=sys.stdout,
        stderr=sys.stderr,
    )
    try:
        observe = wait_ready(proc, time.time() + 150)
        player = observe["player"]
        start = player["position"]
        print("natural spawn:", start, "mode:", player.get("game_mode"))
        assert player.get("game_mode") == "Survival", f"expected survival: {player}"

        # Let the world stream in; a daemon that plans on unloaded chunks will
        # fail here instead of silently standing still.
        time.sleep(3)

        survey = http("/call", {"name": "survey_terrain", "arguments": {"radius": 4}})
        unknown = sum(1 for c in survey["columns"] if c["kind"] == "unknown")
        print("survey radius=4 unknown columns:", unknown)

        # Pick a goal that is actually a standing position on this terrain.
        # Hard-coding start+3 can land inside a tree or over a cliff, and the
        # planner correctly refuses a goal that is not standable. The brain
        # must read the survey instead of guessing coordinates.
        candidates = [
            c for c in survey["columns"]
            if c.get("standable") is True
            and c.get("surface_kind") not in ("unknown", "water", "lava", "hazard")
            and math.hypot(c["offset"]["x"], c["offset"]["z"]) >= 2.0
            and c.get("surface_y") is not None
        ]
        assert candidates, f"no physically standable goal in survey: {survey['columns'][:8]}"
        # Prefer the least horizontal travel among cells already proven safe by
        # the same collision/headroom checks the navigation planner uses.
        candidates.sort(key=lambda c: math.hypot(c["offset"]["x"], c["offset"]["z"]))
        target = candidates[0]
        goal = {
            "x": target["position"]["x"],
            "y": int(target["surface_y"]),
            "z": target["position"]["z"],
        }
        print("standable goal from survey:", goal, "surface_y:", target["surface_y"])
        accepted = http("/call", {"name": "navigate_to", "arguments": goal})
        assert accepted.get("status") == "accepted", f"navigate_to rejected: {accepted}"
        print("navigate_to accepted:", goal)

        moved = False
        arrived = False
        last = None
        deadline = time.time() + 60
        while time.time() < deadline:
            state = http("/observe", timeout=3)
            last = state
            pos = state["player"].get("position")
            health = http("/health", timeout=3)
            diag = health.get("nav_diag") or {}
            status = diag.get("status")
            if status == "failed":
                raise SystemExit(
                    f"daemon navigation failed on natural terrain: {diag} "
                    f"(tick_count={health.get('tick_count')})"
                )
            if pos:
                dx = pos[0] - start[0]
                dz = pos[2] - start[2]
                moved = moved or (dx * dx + dz * dz) ** 0.5 > 0.8
            if status == "arrived":
                arrived = True
                break
            time.sleep(0.25)

        health = http("/health", timeout=3)
        assert health.get("tick_count", 0) > 0, f"daemon tick loop is not running: {health}"
        assert moved and arrived, (
            "daemon did not complete the natural-terrain route; "
            f"moved={moved}, arrived={arrived}; last observe: {last}; "
            f"nav_diag: {health.get('nav_diag')}; tick_count: {health.get('tick_count')}"
        )
        final = http("/observe", timeout=3)["player"]["position"]
        goal_dx = final[0] - (goal["x"] + 0.5)
        goal_dz = final[2] - (goal["z"] + 0.5)
        goal_horizontal = (goal_dx * goal_dx + goal_dz * goal_dz) ** 0.5
        goal_vertical = abs(final[1] - goal["y"])
        assert goal_horizontal < 1.25 and goal_vertical < 1.0, (
            f"daemon reported arrival away from the requested standable goal: "
            f"goal={goal}, final={final}, horizontal={goal_horizontal:.2f}, "
            f"vertical={goal_vertical:.2f}"
        )
        print("reached standable natural-terrain goal:", start, "->", final,
              "target:", goal, "tick_count:", health.get("tick_count"))

        # Auto-run route: one call hands over every waypoint and the daemon's own
        # tick loop arms each leg. This is the path a parkour run actually uses,
        # so it has to work over HTTP too, not only in-process.
        survey = http("/call", {"name": "survey_terrain", "arguments": {"radius": 6}})
        cells = []
        for column in survey["columns"]:
            if column.get("standable") is not True:
                continue
            if column.get("surface_kind") in ("unknown", "water", "lava", "hazard"):
                continue
            surface = column.get("surface_y")
            if surface is None or abs(surface - round(surface)) > 0.01:
                continue
            cells.append((
                int(column["position"]["x"]),
                int(round(surface)),
                int(column["position"]["z"]),
            ))

        current = (math.floor(final[0]), math.floor(final[1]), math.floor(final[2]))
        route = []
        while len(route) < 4:
            best = None
            for cell in cells:
                horizontal = math.hypot(cell[0] - current[0], cell[2] - current[2])
                vertical = abs(cell[1] - current[1])
                if horizontal < 1.5 or horizontal > 4.0 or vertical > 1:
                    continue
                if any((waypoint["x"], waypoint["y"], waypoint["z"]) == cell for waypoint in route):
                    continue
                score = horizontal - vertical * 2.0
                if best is None or score > best[0]:
                    best = (score, cell)
            if best is None:
                break
            current = best[1]
            route.append({"x": current[0], "y": current[1], "z": current[2]})
        assert len(route) >= 3, f"no multi-leg course on this terrain: {route}"
        final_goal = route[-1]
        payload = [{k: w[k] for k in ("x", "y", "z")} for w in route]
        accepted = http("/call", {"name": "navigate_route", "arguments": {"waypoints": payload}})
        assert accepted.get("status") == "accepted", f"navigate_route rejected: {accepted}"
        assert accepted.get("waypoints") == len(payload), f"route lost waypoints: {accepted}"
        print("navigate_route accepted:", len(payload), "waypoints ->", final_goal)

        # Count hand-overs from the daemon's monotonic counter. nav_diag only
        # stores the latest frame, which a moving tick can overwrite quickly.
        armed = 0
        deadline = time.time() + 90
        while time.time() < deadline:
            health = http("/health", timeout=3)
            armed = int(health.get("route_legs_armed", 0))
            diag = health.get("nav_diag") or {}
            status = diag.get("status")
            if status == "failed":
                raise SystemExit(f"auto-run route failed: {diag}")
            if status == "arrived":
                break
            time.sleep(0.2)
        else:
            raise SystemExit(f"auto-run route never finished: {health.get('nav_diag')}")

        pos = http("/observe", timeout=3)["player"]["position"]
        dx = pos[0] - (final_goal["x"] + 0.5)
        dz = pos[2] - (final_goal["z"] + 0.5)
        off = (dx * dx + dz * dz) ** 0.5
        vertical_off = abs(pos[1] - final_goal["y"])
        assert armed >= 1, (
            "the daemon finished the route without arming a next leg: it stopped "
            f"after the first waypoint; nav_diag: {health.get('nav_diag')}"
        )
        assert off < 1.5 and vertical_off < 1.0, (
            f"daemon stopped {off:.2f} horizontal and {vertical_off:.2f} vertical "
            f"blocks from the last waypoint {final_goal}; nav_diag: {health.get('nav_diag')}"
        )
        print("auto-run route finished:", pos, f"({armed} legs auto-armed, {off:.2} off)")
        print("natural-terrain daemon navigation OK")
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            proc.kill()


if __name__ == "__main__":
    main()
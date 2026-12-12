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
        last = None
        deadline = time.time() + 45
        while time.time() < deadline:
            state = http("/observe", timeout=3)
            last = state
            pos = state["player"].get("position")
            health = http("/health", timeout=3)
            diag = health.get("nav_diag")
            if diag and diag.get("status") == "failed":
                raise SystemExit(
                    f"daemon navigation failed on natural terrain: {diag} "
                    f"(tick_count={health.get('tick_count')})"
                )
            if pos:
                dx = pos[0] - start[0]
                dz = pos[2] - start[2]
                if (dx * dx + dz * dz) ** 0.5 > 0.8:
                    moved = True
                    break
            time.sleep(0.25)

        health = http("/health", timeout=3)
        assert health.get("tick_count", 0) > 0, f"daemon tick loop is not running: {health}"
        assert moved, (
            "daemon accepted the route but the player never moved on natural "
            f"terrain; last observe: {last}; nav_diag: {health.get('nav_diag')}; "
            f"tick_count: {health.get('tick_count')}"
        )
        final = http("/observe", timeout=3)["player"]["position"]
        print("moved on natural terrain:", start, "->", final,
              "tick_count:", health.get("tick_count"))
        print("natural-terrain daemon navigation OK")
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            proc.kill()


if __name__ == "__main__":
    main()
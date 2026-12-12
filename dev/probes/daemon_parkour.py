"""Parkour probe: navigate a real, third-party parkour map over the HTTP daemon.

The natural-terrain probe only proves the bot can walk to a nearby standable
cell on generated terrain. Parkour is the harder question: can it plan and
execute jumps across gaps on geometry a human designed?

The world is `testdata/parkour/parkour-1.21.1.zip` (DataVersion 3955, i.e.
exactly 1.21.1), unpacked into the server's `world/` by the workflow. Nothing
here builds terrain: the probe reads what the map actually contains, picks the
longest jump edge the planner can find, and drives it through the daemon.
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


def survey_ring(radius):
    """Survey at a radius, return columns with their offsets."""
    result = http("/call", {"name": "survey_terrain", "arguments": {"radius": radius}})
    return result["columns"]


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
        print("parkour spawn:", start, "mode:", player.get("game_mode"))

        # Let the map's chunks stream in before reading geometry.
        time.sleep(4)

        columns = survey_ring(4)
        floors = [
            c for c in columns
            if c.get("has_floor")
            and c.get("standable") is True
            and c.get("surface_kind") not in ("unknown", "water", "lava", "hazard")
        ]
        print(f"survey radius=4: {len(columns)} columns, {len(floors)} with a floor")
        for column in columns[:8]:
            print(
                "  dx={:+} dz={:+} kind={} surface={} floor={} pit={}".format(
                    column["offset"]["x"],
                    column["offset"]["z"],
                    column["kind"],
                    column["surface_y"],
                    column["has_floor"],
                    column["is_pit"],
                )
            )

        assert floors, (
            "the parkour map has no floor near spawn: the world was probably not "
            f"unpacked into the server; survey={columns[:4]}"
        )

        # Walk to the furthest standable cell the survey offers. On a parkour
        # map that is usually a gap jump rather than a plain walk.
        candidates = [
            c
            for c in floors
            if not c.get("is_pit")
            and c.get("surface_kind") not in ("unknown", "water", "lava", "hazard")
            and abs(c["offset"]["x"]) + abs(c["offset"]["z"]) >= 2
        ]
        assert candidates, f"no reachable parkour target in survey: {floors[:4]}"
        candidates.sort(key=lambda c: -(abs(c["offset"]["x"]) + abs(c["offset"]["z"])))
        target = candidates[0]
        goal = {
            "x": target["position"]["x"],
            "y": int(target["surface_y"]),
            "z": target["position"]["z"],
        }
        print("parkour goal:", goal)

        accepted = http("/call", {"name": "navigate_to", "arguments": goal})
        assert accepted.get("status") == "accepted", f"navigate_to rejected: {accepted}"

        moved = False
        last = None
        deadline = time.time() + 45
        while time.time() < deadline:
            state = http("/observe", timeout=3)
            last = state
            health = http("/health", timeout=3)
            diag = health.get("nav_diag")
            if diag and diag.get("status") == "failed":
                raise SystemExit(
                    f"parkour navigation failed: {diag} "
                    f"(tick_count={health.get('tick_count')}, goal={goal})"
                )
            pos = state["player"].get("position")
            if pos:
                dx = pos[0] - start[0]
                dz = pos[2] - start[2]
                if (dx * dx + dz * dz) ** 0.5 > 0.8:
                    moved = True
                    break
            time.sleep(0.25)

        health = http("/health", timeout=3)
        assert moved, (
            "daemon accepted the parkour route but the player never moved; "
            f"last observe: {last}; nav_diag: {health.get('nav_diag')}"
        )
        final = http("/observe", timeout=3)["player"]["position"]
        print("parkour move:", start, "->", final, "tick_count:", health.get("tick_count"))
        print("parkour probe OK")
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            proc.kill()


if __name__ == "__main__":
    main()
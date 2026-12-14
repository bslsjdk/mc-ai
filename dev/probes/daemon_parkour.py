"""Parkour probe: clear real jumps on a third-party parkour map.

The map is `testdata/parkour/parkour-1.21.1.zip` (DataVersion 3955, i.e. exactly
1.21.1), unpacked into the server's world by the workflow. Nothing here builds
terrain: every coordinate below was read out of the map's own chunk data.

Course geometry (world coordinates, from `Parkour/region/r.0.0.mca` and
`Parkour/entities/r.0.0.mca`):

    start platform  blocks (0,-42,0) (1,-42,0) (0,-42,1) (1,-42,1)  cyan_concrete
    start marker    entity Pos (0.5, -41.0, 0.5)  -> feet cell (0, -41, 0)
    first landing   block (0,-42,3) dark_prismarine -> feet cell (0, -41, 3)
    further landings blocks (2,-41,10) and (0,-40,13)

`level.dat` spawns at (0,-60,0), which is void. The map's own datapack handles
this: a repeating command block at (0,-44,0) tags the player `player`, and
`parkour:reset` teleports that player to the `Start` marker. A headless client
cannot press buttons, but it does not have to - the datapack does it on its own
tick. What the probe must NOT do is sample the position before that teleport
lands and call it a day; that is what made this probe pass while proving nothing.

The assertion that matters: the bot is on the course, then it plans and executes
the real jump to the next platform, and the server's authoritative position says
it landed there. A bot that cannot do this cannot play parkour at all.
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

# Read out of the map's chunk/entity data, not invented.
# Feet-block coordinates: a block at y=-42 is stood on with feet at y=-41.
START_FEET = (0, -41, 0)
FIRST_JUMP_FEET = (0, -41, 3)
FIRST_JUMP_CENTRE = (0.5, -41.0, 3.5)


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


def on_course(position):
    """True when the authoritative feet position is on the start platform."""
    if not position:
        return False
    return (
        abs(position[1] - (-41.0)) < 1.5
        and -1.0 <= position[0] <= 2.5
        and -1.0 <= position[2] <= 2.5
    )


def wait_on_course(proc, deadline):
    """Wait for the map's own datapack teleport to land the player on the start.

    The first position sample after login is the void spawn. The datapack's
    repeating command block tags the player and `parkour:reset` teleports it to
    the `Start` marker; that takes a server tick or two, so the probe polls
    instead of judging the first sample.
    """
    last = None
    while time.time() < deadline:
        if proc.poll() is not None:
            raise SystemExit(f"daemon exited early with code {proc.returncode}")
        try:
            observe = http("/observe", timeout=3)
            last = observe
            position = observe["player"].get("position")
            if on_course(position):
                return observe
        except (urllib.error.URLError, TimeoutError, json.JSONDecodeError) as exc:
            last = exc
        time.sleep(0.25)
    raise SystemExit(
        "bot never reached the parkour course; the map's datapack teleport did "
        f"not land it on the start platform. last observe: {last}"
    )


def main():
    proc = subprocess.Popen(
        [DAEMON_BIN, HOST, str(GAME_PORT), USERNAME, UUID, str(HTTP_PORT)],
        stdout=sys.stdout,
        stderr=sys.stderr,
    )
    try:
        observe = wait_ready(proc, time.time() + 150)
        spawn = observe["player"]["position"]
        print("first authoritative position:", spawn, "mode:", observe["player"].get("game_mode"))

        # The map teleports the player onto its start platform by itself.
        # Sampling once and giving up would be a probe that proves nothing.
        observe = wait_on_course(proc, time.time() + 30)
        position = observe["player"]["position"]
        player_state = observe["player"]
        print(
            "on course player state:",
            {
                "position": position,
                "velocity": player_state.get("velocity"),
                "on_ground": player_state.get("on_ground"),
                "yaw": player_state.get("yaw"),
                "pitch": player_state.get("pitch"),
                "mode": player_state.get("game_mode"),
            },
        )

        # Confirm the platform under the feet is really loaded geometry, not a
        # guessed coordinate: a planner reading unloaded chunks would refuse.
        # Chunks stream in after the teleport, so poll instead of judging the
        # first sample - that race is exactly what made this probe pass while
        # proving nothing before.
        survey = None
        unknown = None
        survey_deadline = time.time() + 30
        while time.time() < survey_deadline:
            survey = http("/call", {"name": "survey_terrain", "arguments": {"radius": 4}})
            unknown = [c for c in survey["columns"] if c["kind"] == "unknown"]
            if not unknown:
                break
            time.sleep(0.5)
        floors = [c for c in survey["columns"] if c.get("has_floor")]
        print(
            f"survey: {len(survey['columns'])} columns, {len(floors)} with a floor, "
            f"{len(unknown)} unknown"
        )
        assert not unknown, f"course chunks never fully loaded: {unknown[:4]}"

        # Print the exact course cells that determine the first edge. Aggregate
        # floor counts are not enough to distinguish a bad start pose, an
        # unloaded support block, or a block-state/collision mismatch.
        course_columns = [
            {
                "x": column["position"]["x"],
                "z": column["position"]["z"],
                "kind": column["kind"],
                "surface_y": column.get("surface_y"),
                "surface_kind": column.get("surface_kind"),
                "standable": column.get("standable"),
                "has_floor": column.get("has_floor"),
            }
            for column in survey["columns"]
            if -1 <= column["position"]["x"] <= 2
            and -1 <= column["position"]["z"] <= 4
        ]
        print("first-jump terrain columns:", course_columns)

        goal = {"x": FIRST_JUMP_FEET[0], "y": FIRST_JUMP_FEET[1], "z": FIRST_JUMP_FEET[2]}
        preview = http(
            "/call",
            {
                "name": "preview_navigation",
                "arguments": {**goal, "budget_ms": 1800},
            },
            timeout=5,
        )
        print(
            "first-jump read-only preview:",
            {
                "status": preview.get("status"),
                "error": preview.get("error"),
                "expanded": preview.get("expanded"),
                "nodes": preview.get("nodes"),
                "elapsed_ms": preview.get("elapsed_ms"),
            },
        )
        accepted = http("/call", {"name": "navigate_to", "arguments": goal})
        assert accepted.get("status") == "accepted", f"navigate_to rejected: {accepted}"
        print("first jump goal (feet block):", goal)

        arrived = False
        last_diag = None
        deadline = time.time() + 60
        while time.time() < deadline:
            health = http("/health", timeout=3)
            diag = health.get("nav_diag")
            if diag:
                last_diag = diag
            if diag and diag.get("status") == "failed":
                raise SystemExit(
                    "parkour jump failed: "
                    f"{diag} (goal={goal}, start={player_state}, "
                    f"preview={preview}, course_columns={course_columns})"
                )
            state = http("/observe", timeout=3)
            position = state["player"].get("position")
            if position and (
                abs(position[0] - FIRST_JUMP_CENTRE[0]) < 1.0
                and abs(position[2] - FIRST_JUMP_CENTRE[2]) < 1.0
                and abs(position[1] - FIRST_JUMP_CENTRE[1]) < 1.0
            ):
                arrived = True
                break
            time.sleep(0.2)

        assert arrived, (
            "bot did not land on the first parkour platform; "
            f"last position: {position}, last nav_diag: {last_diag}"
        )
        final = http("/observe", timeout=3)["player"]["position"]
        print("first parkour jump cleared:", position, "->", final)
        print("parkour probe OK")
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            proc.kill()


if __name__ == "__main__":
    main()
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
import math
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
        print("on course at:", position, "mode:", observe["player"].get("game_mode"))
        print("course entry kinematics:", json.dumps({
            "on_ground": observe["player"].get("on_ground"),
            "velocity": observe["player"].get("velocity"),
            "yaw": observe["player"].get("yaw"),
            "pitch": observe["player"].get("pitch"),
        }, sort_keys=True))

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
        print("loaded floor samples:", json.dumps([
            {
                "x": c["position"]["x"], "z": c["position"]["z"],
                "surface_y": c.get("surface_y"),
                "surface_kind": c.get("surface_kind"),
                "standable": c.get("standable"), "kind": c.get("kind"),
            }
            for c in floors
            if -1 <= c["position"]["x"] <= 2 and -1 <= c["position"]["z"] <= 4
        ], sort_keys=True))
        assert not unknown, f"course chunks never fully loaded: {unknown[:4]}"

        # The map data has three successive major landing pads. These are
        # feet-block cells (the supporting blocks are one Y lower):
        #   first  support (0,-42,3)  -> feet (0,-41,3)
        #   second support (2,-41,10) -> feet (2,-40,10)
        #   third  support (0,-40,13) -> feet (0,-39,13)
        #
        # Each leg is a separate exact route waypoint. This prevents the
        # default single-goal snap radius from silently moving a parkour target
        # back onto the previous pad.
        # Expected platform columns and the supporting map-block Y read
        # from the world. Do not convert these to feet Y by adding one:
        # slabs/steps can put the actual surface at block_y + 0.5.
        course = [
            ("first", (0, 3)),
            ("intermediate", (0, 7)),
            ("second", (2, 10)),
            ("third", (0, 13)),
        ]
        completed = []

        for index, (label, target_xz) in enumerate(course):
            target_x, target_z = target_xz

            # Survey a full 17x17 region: the next known platform is at most
            # eight blocks from the current landing. Select the exact column
            # from live collision geometry rather than guessing feet_y.
            survey = None
            target_column = None
            survey_deadline = time.time() + 30
            while time.time() < survey_deadline:
                survey = http(
                    "/call",
                    {"name": "survey_terrain", "arguments": {"radius": 8}},
                    timeout=5,
                )
                target_column = next(
                    (
                        column for column in survey["columns"]
                        if column["position"]["x"] == target_x
                        and column["position"]["z"] == target_z
                    ),
                    None,
                )
                if (
                    target_column is not None
                    and target_column.get("standable") is True
                    and isinstance(target_column.get("surface_y"), (int, float))
                ):
                    break
                time.sleep(0.5)

            floors = [column for column in survey["columns"] if column.get("has_floor")]
            region = [
                column for column in survey["columns"]
                if abs(column["position"]["x"] - target_x) <= 3
                and abs(column["position"]["z"] - target_z) <= 3
                and column.get("has_floor")
            ]
            print(
                f"{label} radius-8 survey: {len(survey['columns'])} columns, "
                f"{len(floors)} with floor; nearby surfaces: "
                + json.dumps([
                    {
                        "x": column["position"]["x"],
                        "z": column["position"]["z"],
                        "surface_y": column.get("surface_y"),
                        "surface_kind": column.get("surface_kind"),
                        "standable": column.get("standable"),
                        "drop": column.get("drop"),
                    }
                    for column in sorted(
                        region,
                        key=lambda item: (
                            (item["position"]["x"] - target_x) ** 2
                            + (item["position"]["z"] - target_z) ** 2,
                            -float(item.get("surface_y") or -1e9),
                        ),
                    )
                ], sort_keys=True)
            )

            assert target_column is not None, (
                f"{label} target column ({target_x},{target_z}) is not loaded; "
                f"nearby={region[:12]}"
            )
            assert target_column.get("standable") is True, (
                f"{label} target column ({target_x},{target_z}) has no safe "
                f"standing surface: {target_column}; nearby={region[:12]}"
            )
            surface_y = float(target_column["surface_y"])
            assert math.isfinite(surface_y), (
                f"{label} platform returned a non-finite surface height: {target_column}"
            )
            feet = (target_x, math.floor(surface_y), target_z)
            goal = {"x": feet[0], "y": feet[1], "z": feet[2]}
            print(
                f"{label} geometry-derived target: feet_cell={goal}, "
                f"surface_y={surface_y:.3f}, target_column={target_column}"
            )

            # Read-only A* preview is diagnostic only. A bounded preview that
            # returns 'planning' is not proof of no path; the live Pilot keeps
            # and advances its frontier across movement ticks.
            if index == 0:
                for diagnostic_goal in (
                    {"x": 0, "y": -41, "z": 1},
                    goal,
                ):
                    preview = http("/call", {
                        "name": "preview_navigation",
                        "arguments": {**diagnostic_goal, "budget_ms": 1000},
                    })
                    print("navigation preflight:", json.dumps({
                        "goal": diagnostic_goal, "result": preview
                    }, sort_keys=True))
            else:
                preview = http("/call", {
                    "name": "preview_navigation",
                    "arguments": {**goal, "budget_ms": 3000},
                }, timeout=6)
                print(f"{label} read-only route preview:", json.dumps({
                    "goal": goal, "result": preview
                }, sort_keys=True))
                assert preview.get("status") in ("reachable", "planning"), (
                    f"{label} has no physically verified route from the previous "
                    f"landing; refusing to issue a speculative movement command: "
                    f"goal={goal}, preview={preview}, nearby={region[:12]}"
                )

            # navigate_route uses a zero goal-snap radius. Parkour targets must
            # be the exact feet cells recorded from the map, not a nearby cell.
            accepted = http("/call", {
                "name": "navigate_route",
                "arguments": {"waypoints": [goal]},
            })
            assert accepted.get("status") == "accepted" and accepted.get("waypoints") == 1, (
                f"{label} exact parkour waypoint rejected: {accepted}"
            )
            print(f"{label} exact feet-block target accepted:", goal)

            arrived = False
            landed_samples = 0
            last_landing_tick = None
            last_diag = None
            trace = []
            last_sample_key = None
            goal_centre = (goal["x"] + 0.5, surface_y, goal["z"] + 0.5)
            deadline = time.time() + 90
            while time.time() < deadline:
                health = http("/health", timeout=3)
                diag = health.get("nav_diag")
                if diag:
                    last_diag = diag
                state = http("/observe", timeout=3)
                player_state = state["player"]
                position = player_state.get("position")
                status = diag.get("status") if isinstance(diag, dict) else None
                nav_tick = diag.get("tick") if isinstance(diag, dict) else None
                health_tick = health.get("tick_count")
                assert isinstance(health_tick, int), (
                    f"{label} health response omitted monotonic tick_count: {health}"
                )
                sample_key = (health_tick, status, nav_tick)
                if diag and sample_key != last_sample_key:
                    trace.append({
                        "health_tick": health_tick,
                        "route_legs_armed": health.get("route_legs_armed"),
                        "nav": diag,
                        "observed": {
                            "position": position,
                            "on_ground": player_state.get("on_ground"),
                            "velocity": player_state.get("velocity"),
                            "yaw": player_state.get("yaw"),
                            "pitch": player_state.get("pitch"),
                        },
                    })
                    last_sample_key = sample_key
                    if len(trace) > 120:
                        trace.pop(0)

                if diag and diag.get("status") == "failed":
                    # Failure clears the active task. Re-run the same read-only
                    # planner from the exact post-failure snapshot to distinguish
                    # a live Pilot divergence from a changed pose/world.
                    post_failure_preview = http(
                        "/call",
                        {
                            "name": "preview_navigation",
                            "arguments": {**goal, "budget_ms": 1500},
                        },
                        timeout=5,
                    )
                    raise SystemExit(
                        f"{label} parkour leg failed: {diag} "
                        f"(goal={goal}, post_failure_player={{'position': {position}, "
                        f"'on_ground': {player_state.get('on_ground')}, "
                        f"'velocity': {player_state.get('velocity')}}}, "
                        f"post_failure_preview={post_failure_preview}, "
                        f"trace={json.dumps(trace, sort_keys=True)})"
                    )

                grounded_at_goal = (
                    position is not None
                    and player_state.get("on_ground") is True
                    and abs(position[0] - goal_centre[0]) < 0.4
                    and abs(position[1] - goal_centre[1]) < 0.08
                    and abs(position[2] - goal_centre[2]) < 0.4
                )
                # Count only distinct completed daemon ticks. Re-polling the
                # same published snapshot twice cannot satisfy landing.
                if health_tick != last_landing_tick:
                    landed_samples = landed_samples + 1 if grounded_at_goal else 0
                    last_landing_tick = health_tick
                if landed_samples >= 2:
                    arrived = True
                    break
                time.sleep(0.05)

            assert arrived, (
                f"{label} bot did not land and remain grounded on its exact "
                f"parkour target; last position: {position}, "
                f"landed samples: {landed_samples}, last nav_diag: {last_diag}, "
                f"trace: {json.dumps(trace, sort_keys=True)}"
            )
            final = http("/observe", timeout=3)["player"]["position"]
            completed.append({"label": label, "feet": feet, "final": final})
            print(
                f"{label} parkour landing confirmed (two distinct grounded ticks):",
                position, "->", final
            )

        assert len(completed) == len(course), (
            f"course stopped before all major landing pads were confirmed: {completed}"
        )
        print("multi-platform parkour probe OK:", json.dumps(completed, sort_keys=True))

    finally:
        proc.terminate()
        try:
            proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            proc.kill()


if __name__ == "__main__":
    main()
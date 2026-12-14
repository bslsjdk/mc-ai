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

The assertion that matters: the bot plans and executes three ordered landings in
one navigate_route call. The route preview must replay every leg with the same
physics, the live daemon must auto-arm both hand-offs, and the server's
authoritative position must confirm a stable landing on the final platform.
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

# Feet-block cells above the three real landing blocks documented from the
# third-party map's MCA chunk data. Keeping them explicit makes route intent and
# waypoint ordering auditable instead of silently selecting nearby floor cells.
COURSE_WAYPOINTS = (
    {"x": 0, "y": -41, "z": 3},
    {"x": 2, "y": -40, "z": 10},
    {"x": 0, "y": -39, "z": 13},
)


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

        waypoints = [dict(point) for point in COURSE_WAYPOINTS]
        goal = waypoints[0]
        final_goal = waypoints[-1]

        # Keep the first-edge diagnostic from the original regression. The
        # adjacent cell is still on the 2x2 take-off platform.
        for diagnostic_goal in (
            {"x": 0, "y": -41, "z": 1},
            goal,
        ):
            preview = http("/call", {
                "name": "preview_navigation",
                "arguments": {**diagnostic_goal, "budget_ms": 1000},
            })
            print("first-edge preflight:", json.dumps({
                "goal": diagnostic_goal, "result": preview
            }, sort_keys=True))

        # Prove that the final platform requires more than one jump from the
        # actual start kinematics. This read-only preview exposes the selected
        # A* edges; a walk-only or one-jump route is not a multi-jump test.
        full_preview = http("/call", {
            "name": "preview_navigation",
            "arguments": {**final_goal, "budget_ms": 3000},
        }, timeout=10)
        assert full_preview.get("status") == "reachable", (
            "the final course platform must be reachable from the live start "
            f"state: {full_preview}"
        )
        jump_edges = [edge for edge in full_preview.get("edges", []) if edge.get("jump") is True]
        assert len(jump_edges) >= 2, (
            "the real start-to-finish path must contain at least two jump edges; "
            f"found {len(jump_edges)}: {full_preview.get('edges')}"
        )
        print("full-course path:", json.dumps({
            "nodes": full_preview.get("nodes"),
            "jump_edges": len(jump_edges),
            "edge_count": full_preview.get("edge_count"),
            "ticks": full_preview.get("ticks"),
        }, sort_keys=True))

        # Model the actual route hand-off one waypoint at a time. preview_route
        # carries the simulated endpoint position, velocity and grounded state
        # from one leg into the next, then replays each leg through Executor.
        route_preview = http("/call", {
            "name": "preview_route",
            "arguments": {"waypoints": waypoints, "budget_ms": 3000},
        }, timeout=30)
        assert route_preview.get("status") == "reachable", (
            "the complete three-landing route must be physically replayable: "
            f"{route_preview}"
        )
        legs = route_preview.get("legs", [])
        assert route_preview.get("leg_count") == len(waypoints) == len(legs), (
            f"route preview lost a waypoint: {route_preview}"
        )
        for index, (leg, expected) in enumerate(zip(legs, waypoints)):
            assert leg.get("goal") == expected, (
                f"route preview leg {index} changed its goal: {leg}"
            )
            assert leg.get("on_ground") is True, (
                f"route preview leg {index} did not finish grounded: {leg}"
            )
            print("verified route leg:", json.dumps(leg, sort_keys=True))
        print("three-landing route preview OK:", route_preview.get("total_ticks"), "ticks")

        # One daemon request starts the whole course. The tick loop must arm
        # each subsequent leg itself; the probe does not babysit individual
        # jumps with separate navigate_to calls.
        accepted = http("/call", {
            "name": "navigate_route", "arguments": {"waypoints": waypoints}
        })
        assert accepted.get("status") == "accepted", f"navigate_route rejected: {accepted}"
        assert accepted.get("waypoints") == len(waypoints), (
            f"daemon accepted the wrong waypoint count: {accepted}"
        )
        print("three-landing route accepted:", accepted)

        arrived = False
        last_diag = None
        last_observation = None
        last_armed = 0
        handoffs = []
        trace = []
        last_sample_key = None
        position = None
        deadline = time.time() + 180
        while time.time() < deadline:
            health = http("/health", timeout=3)
            diag = health.get("nav_diag")
            if diag:
                last_diag = diag
            state = http("/observe", timeout=3)
            player_state = state["player"]
            last_observation = player_state
            position = player_state.get("position")
            armed = int(health.get("route_legs_armed", 0))
            status = diag.get("status") if isinstance(diag, dict) else None

            assert armed >= last_armed, (
                f"route hand-off counter moved backwards: {last_armed} -> {armed}"
            )
            assert armed <= len(waypoints) - 1, (
                f"daemon armed more legs than requested: {armed}; {health}"
            )
            last_armed = armed

            # The daemon increments this counter only when AgentSession returns
            # PilotStep::Arrived for a waypoint and arms the next leg. Capture
            # the one-tick diagnostic when available; the monotonic counter
            # remains the durable proof if an HTTP poll misses that 50 ms frame.
            if status == "waypoint":
                at = diag.get("at")
                completed_index = armed - 1
                assert 0 <= completed_index < len(waypoints) - 1, (
                    f"unexpected waypoint hand-off: armed={armed}, diag={diag}"
                )
                expected = waypoints[completed_index]
                assert at == expected, (
                    f"route advanced from the wrong landing: expected {expected}, got {at}"
                )
                event = {
                    "completed_waypoint": at,
                    "next": diag.get("next"),
                    "armed": armed,
                    "observed_position": position,
                    "observed_on_ground": player_state.get("on_ground"),
                }
                if not handoffs or handoffs[-1].get("armed") != armed:
                    handoffs.append(event)
                    print("authoritative route hand-off:", json.dumps(event, sort_keys=True))

            sample_key = (status, diag.get("tick") if isinstance(diag, dict) else None, armed)
            if diag and sample_key != last_sample_key:
                trace.append({
                    "health_tick": health.get("tick_count"),
                    "route_legs_armed": armed,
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
                if len(trace) > 160:
                    trace.pop(0)

            if diag and status == "failed":
                post_failure_preview = http("/call", {
                    "name": "preview_navigation",
                    "arguments": {**final_goal, "budget_ms": 3000},
                }, timeout=10)
                raise SystemExit(
                    "multi-jump parkour route failed: "
                    f"nav_diag={diag}; player={player_state}; "
                    f"route_legs_armed={armed}; handoffs={handoffs}; "
                    f"post_failure_preview={post_failure_preview}; "
                    f"trace={json.dumps(trace, sort_keys=True)}"
                )
            if diag and status == "arrived":
                assert armed == len(waypoints) - 1, (
                    f"route arrived without completing every hand-off: "
                    f"armed={armed}, expected={len(waypoints) - 1}, diag={diag}"
                )
                assert diag.get("at") == final_goal, (
                    f"route reported arrival at the wrong final cell: {diag}"
                )
                arrived = True
                break
            time.sleep(0.05)

        assert arrived, (
            "daemon did not finish all three parkour landings in 180 seconds; "
            f"last position={position}, route_legs_armed={last_armed}, "
            f"last nav_diag={last_diag}, handoffs={handoffs}, "
            f"last observation={last_observation}, trace={json.dumps(trace, sort_keys=True)}"
        )
        assert last_armed == len(waypoints) - 1, (
            f"expected two automatic hand-offs, got {last_armed}"
        )

        # Final success is still based on two consecutive authoritative player
        # samples, not the planner's predicted endpoint or a packet send.
        final_centre = (
            final_goal["x"] + 0.5,
            float(final_goal["y"]),
            final_goal["z"] + 0.5,
        )
        landed_samples = 0
        final_position = None
        final_player = None
        settle_deadline = time.time() + 15
        while time.time() < settle_deadline:
            final_player = http("/observe", timeout=3)["player"]
            final_position = final_player.get("position")
            grounded_at_goal = (
                final_position is not None
                and final_player.get("on_ground") is True
                and abs(final_position[0] - final_centre[0]) < 0.4
                and abs(final_position[1] - final_centre[1]) < 0.08
                and abs(final_position[2] - final_centre[2]) < 0.4
            )
            landed_samples = landed_samples + 1 if grounded_at_goal else 0
            if landed_samples >= 2:
                break
            time.sleep(0.05)
        assert landed_samples >= 2, (
            "the route reached its terminal state but the final platform did not "
            "produce two consecutive grounded authoritative samples; "
            f"position={final_position}, player={final_player}, "
            f"landed_samples={landed_samples}"
        )
        print("parkour hand-offs:", json.dumps(handoffs, sort_keys=True))
        print("multi-jump parkour trace:", json.dumps(trace, sort_keys=True))
        print(
            "multi-jump parkour course OK:",
            final_position,
            f"({last_armed} automatic hand-offs, {len(jump_edges)} jump edges, "
            f"{route_preview.get('total_ticks')} preview ticks)",
        )
        print("parkour probe OK")
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            proc.kill()


if __name__ == "__main__":
    main()
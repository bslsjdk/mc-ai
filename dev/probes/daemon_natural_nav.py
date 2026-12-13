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
            if c.get("has_floor")
            and not c.get("is_pit")
            and not c.get("is_step_up")
            and 2 <= abs(c["offset"]["x"]) + abs(c["offset"]["z"]) <= 5
            and c.get("surface_y") is not None
            and abs(float(c["surface_y"]) - float(start[1])) <= 1.0
        ]
        candidates.sort(
            key=lambda c: (
                abs(c["offset"]["x"]) + abs(c["offset"]["z"]),
                abs(float(c["surface_y"]) - float(start[1])),
            )
        )
        assert candidates, (
            "no nearby level standable goal in survey; "
            f"spawn={start}; columns={survey['columns'][:8]}"
        )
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
        deadline = time.time() + 90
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
                moved |= (dx * dx + dz * dz) ** 0.5 > 0.8
            # Do not replace a still-running task with the route probe. The
            # old probe stopped as soon as the bot moved 0.8 blocks, then sent
            # navigate_route while navigate_to was still active. That measured
            # task cancellation and a stale start position, not route execution.
            if diag and diag.get("status") == "arrived":
                arrived = True
                break
            time.sleep(0.25)

        health = http("/health", timeout=3)
        assert health.get("tick_count", 0) > 0, f"daemon tick loop is not running: {health}"
        assert moved, (
            "daemon accepted the route but the player never moved on natural "
            f"terrain; last observe: {last}; nav_diag: {health.get('nav_diag')}; "
            f"tick_count: {health.get('tick_count')}"
        )
        assert arrived, (
            "single-goal navigation did not finish before the route phase; "
            f"last observe: {last}; nav_diag: {health.get('nav_diag')}; "
            f"tick_count: {health.get('tick_count')}"
        )
        final = http("/observe", timeout=3)["player"]["position"]
        print(
            "reached natural-terrain waypoint:",
            start,
            "->",
            final,
            "tick_count:",
            health.get("tick_count"),
        )

        # Auto-run route: one call hands over every waypoint and the daemon's own
        # tick loop arms each leg. This is the path a parkour run actually uses,
        # so it has to work over HTTP too, not only in-process.
        survey = http("/call", {"name": "survey_terrain", "arguments": {"radius": 6}})
        # A floor survey is not a reachability proof. Ask AgentSession's
        # read-only live-physics planner for a route from the *current*
        # authoritative position/velocity, then use its raw path nodes as
        # waypoints. This avoids sending the daemon behind a tree, wall or
        # overhang just because a column happens to have a floor.
        cells = []
        for column in survey["columns"]:
            if not column.get("has_floor") or column.get("is_pit"):
                continue
            if column.get("surface_y") is None:
                continue
            cells.append(
                (
                    column["position"]["x"],
                    int(column["surface_y"]),
                    column["position"]["z"],
                )
            )
        current = (int(final[0] // 1), int(final[1] // 1), int(final[2] // 1))
        candidates = []
        for cell in cells:
            dx = cell[0] - current[0]
            dz = cell[2] - current[2]
            horizontal = (dx * dx + dz * dz) ** 0.5
            if horizontal < 3.0 or horizontal > 6.0:
                continue
            if abs(cell[1] - current[1]) > 1:
                continue
            candidates.append((horizontal, cell))
        candidates.sort(key=lambda item: item[0], reverse=True)

        route = None
        preview_failures = []
        for _, candidate in candidates[:12]:
            before_preview = http("/observe", timeout=5)["player"]["position"]
            preview = http(
                "/call",
                {
                    "name": "preview_navigation",
                    "arguments": {
                        "x": candidate[0],
                        "y": candidate[1],
                        "z": candidate[2],
                        "budget_ms": 1800,
                    },
                },
                timeout=5,
            )
            after_preview = http("/observe", timeout=5)["player"]["position"]
            preview_drift = sum(
                (after_preview[axis] - before_preview[axis]) ** 2 for axis in range(3)
            ) ** 0.5
            assert preview_drift < 0.05, (
                "read-only preview changed the authoritative player position: "
                f"{before_preview} -> {after_preview} (delta={preview_drift:.3f})"
            )
            print(
                "route preview:",
                candidate,
                preview.get("status"),
                "expanded:",
                preview.get("expanded"),
                "elapsed_ms:",
                preview.get("elapsed_ms"),
            )
            if preview.get("status") != "reachable":
                preview_failures.append(
                    (
                        candidate,
                        preview.get("status"),
                        preview.get("error"),
                        preview.get("expanded"),
                        preview.get("elapsed_ms"),
                    )
                )
                continue

            path_nodes = preview.get("nodes") or []
            # The planner returns [current, ..., goal]. Every returned node is
            # a standable cell on an edge simulated with Vanilla collision
            # physics. Keep all raw nodes so subsequent route legs are short
            # and each new plan has a nearby, exact target.
            candidate_route = [
                (int(node["x"]), int(node["y"]), int(node["z"]))
                for node in path_nodes[1:]
            ]
            if len(candidate_route) >= 3:
                before_route_preview = http("/observe", timeout=5)["player"]["position"]
                route_preview = http(
                    "/call",
                    {
                        "name": "preview_route",
                        "arguments": {
                            "waypoints": [
                                {"x": node[0], "y": node[1], "z": node[2]}
                                for node in candidate_route
                            ],
                            "budget_ms": 1800,
                        },
                    },
                    timeout=20,
                )
                after_route_preview = http("/observe", timeout=5)["player"]["position"]
                route_preview_drift = sum(
                    (after_route_preview[axis] - before_route_preview[axis]) ** 2
                    for axis in range(3)
                ) ** 0.5
                assert route_preview_drift < 0.05, (
                    "sequential route preview changed the authoritative player "
                    f"position: {before_route_preview} -> {after_route_preview}"
                )
                print(
                    "sequential route preview:",
                    route_preview.get("status"),
                    "legs:",
                    route_preview.get("leg_count"),
                    "total_ticks:",
                    route_preview.get("total_ticks"),
                    "diagnostic:",
                    route_preview.get("failed_leg"),
                )
                if route_preview.get("status") == "reachable":
                    route = candidate_route
                    print(
                        "selected sequentially executable route:",
                        path_nodes,
                        "path_ticks:",
                        preview.get("ticks"),
                        "path_expanded:",
                        preview.get("expanded"),
                        "leg_results:",
                        route_preview.get("legs"),
                    )
                    break
                preview_failures.append(
                    (
                        candidate,
                        "sequential_" + str(route_preview.get("status")),
                        route_preview.get("failed_leg"),
                        route_preview.get("error"),
                        route_preview.get("completed_legs"),
                    )
                )
                continue
            preview_failures.append(
                (candidate, "too_short", len(candidate_route))
            )

        assert route is not None, (
            "no 3-leg physically reachable route could be previewed from the "
            f"current live kinematic state; candidates={candidates}; "
            f"preview_failures={preview_failures}"
        )
        final_goal = {"x": route[-1][0], "y": route[-1][1], "z": route[-1][2]}
        payload = [{"x": w[0], "y": w[1], "z": w[2]} for w in route]
        accepted = http("/call", {"name": "navigate_route", "arguments": {"waypoints": payload}})
        assert accepted.get("status") == "accepted", f"navigate_route rejected: {accepted}"
        assert accepted.get("waypoints") == len(payload), f"route lost waypoints: {accepted}"
        print("navigate_route accepted:", len(payload), "waypoints ->", final_goal)

        # `armed` counts hand-overs from the daemon's own counter: nav_diag keeps
        # only the latest frame, and a `moving` tick overwrites a `waypoint` one
        # long before this loop can poll it.
        #
        # A single slow or refused poll must not be reported as "the route
        # failed": the loop retries until the deadline and only then reports.
        # Failing fast here would blame the bot for a probe-side hiccup.
        armed = 0
        health = {}
        last_error = None
        last_progress_key = None
        last_observation = None
        deadline = time.time() + 180
        while time.time() < deadline:
            try:
                health = http("/health", timeout=5)
            except (urllib.error.URLError, TimeoutError, json.JSONDecodeError) as exc:
                last_error = exc
                time.sleep(0.2)
                continue
            armed = int(health.get("route_legs_armed", 0))
            diag = health.get("nav_diag") or {}
            status = diag.get("status")
            progress_key = (status, json.dumps(diag.get("goal"), sort_keys=True))
            if progress_key != last_progress_key:
                try:
                    last_observation = http("/observe", timeout=5)
                except (urllib.error.URLError, TimeoutError, json.JSONDecodeError) as exc:
                    last_error = exc
                print(
                    "route execution progress:",
                    diag,
                    "route_legs_armed:",
                    armed,
                    "tick_count:",
                    health.get("tick_count"),
                    "player:",
                    (last_observation or {}).get("player"),
                )
                last_progress_key = progress_key
            if status == "failed":
                raise SystemExit(
                    f"auto-run route failed: nav_diag={diag}; health={health}; "
                    f"player={(last_observation or {}).get('player')}"
                )
            if status == "arrived":
                break
            time.sleep(0.2)
        else:
            try:
                last_observation = http("/observe", timeout=5)
            except (urllib.error.URLError, TimeoutError, json.JSONDecodeError) as exc:
                last_error = exc
            raise SystemExit(
                "auto-run route never finished: "
                f"nav_diag={health.get('nav_diag')} "
                f"route_legs_armed={armed} tick_count={health.get('tick_count')} "
                f"player={(last_observation or {}).get('player')} "
                f"navigation={(last_observation or {}).get('navigation')} "
                f"last_error={last_error!r}"
            )

        pos = None
        for _ in range(30):
            try:
                pos = http("/observe", timeout=10)["player"]["position"]
                break
            except (urllib.error.URLError, TimeoutError, json.JSONDecodeError):
                time.sleep(0.5)
        assert pos is not None, "daemon never answered /observe after the route finished"
        dx = pos[0] - final_goal["x"]
        dz = pos[2] - final_goal["z"]
        off = (dx * dx + dz * dz) ** 0.5
        assert armed >= 1, (
            "the daemon finished the route without arming a next leg: it stopped "
            f"after the first waypoint; nav_diag: {health.get('nav_diag')}"
        )
        assert off < 2.0, (
            f"daemon stopped {off:.2} blocks from the last waypoint {final_goal}; "
            f"it ran part of the course and quit; nav_diag: {health.get('nav_diag')}"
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
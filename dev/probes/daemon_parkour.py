"""Parkour probe: two real jumps in one server lifetime, no reset tricks.

Course geometry verified by parsing `testdata/parkour/parkour-1.21.1.zip`
chunk data directly (Anvil/NBT, all region files scanned):

    start platform   blocks (0,-42,0) (1,-42,0) (0,-42,1) (1,-42,1)
    first landing    block  (0,-42,3)  dark_prismarine
    second landing   block  (2,-41,10) cyan_glazed_terracotta
    third landing    block  (0,-40,13) cyan_concrete

These are the ONLY non-air blocks in the playable area: the course is a
sequence of isolated pillars over the void, and the gap between the first
landing (feet y=-41, z=3) and the second (feet y=-40, z=10) is 7 blocks of
empty air. A vanilla sprint jump clears at most ~4 blocks of gap, so no
route exists between them. That is a property of the map, not of the
planner; the earlier "goal is not a standing position" error was the first
symptom of an invented three-jump route, not a planner bug.

What one server lifetime honestly proves, without inventing terrain and
without touching the map's datapack:
  attempt 1: start pad -> first landing (one-gap jump, 2 blocks centre to
             centre), planned from loaded geometry, executed through the
             Pilot/Executor physics, confirmed by the server's authoritative
             position with two consecutive grounded samples.
  attempt 2: first landing -> start pad (the same gap crossed in reverse).
             The course is one-way over the void, so repeatability is proven
             by jumping back; no relogin reset, no commands, no teleport.

Nothing here relaxes the acceptance: every landing still requires
on_ground=true within 0.4/0.08/0.4 of the goal centre on two distinct ticks.
The planner itself is untouched and fully generic: it receives whatever
terrain the client has loaded and searches jump inputs from scratch, so the
same code path serves survival navigation on any world.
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

# Feet-block cells read out of the map's chunk data, not invented.
START_FEET = (0, -41, 0)
FIRST_JUMP_FEET = (0, -41, 3)
# The reverse jump lands on the start pad's edge column at z=1: take-off at
# z=3, one air column at z=2, landing on the (0,-42,1) gray_concrete block.
REVERSE_FEET = (0, -41, 1)

COURSE = [
    ("forward", FIRST_JUMP_FEET),
    ("reverse", REVERSE_FEET),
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


def on_start_pad(position):
    if not position:
        return False
    return (
        abs(position[1] - (-41.0)) < 1.5
        and -1.0 <= position[0] <= 2.5
        and -1.0 <= position[2] <= 2.5
    )


def on_first_landing(position):
    if not position:
        return False
    return (
        abs(position[1] - (-41.0)) < 1.5
        and -1.0 <= position[0] <= 1.5
        and 2.0 <= position[2] <= 4.5
    )


def wait_on_pad(proc, deadline, predicate, label):
    last = None
    while time.time() < deadline:
        if proc.poll() is not None:
            raise SystemExit(f"daemon exited early with code {proc.returncode}")
        try:
            observe = http("/observe", timeout=3)
            last = observe
            position = observe["player"].get("position")
            if predicate(position):
                return observe
        except (urllib.error.URLError, TimeoutError, json.JSONDecodeError) as exc:
            last = exc
        time.sleep(0.25)
    raise SystemExit(
        f"bot never reached {label}; last position: "
        f"{(last or {}).get('player', {}).get('position') if isinstance(last, dict) else last}"
    )


def confirm_chunks_loaded(radius=4, deadline_seconds=30):
    survey_deadline = time.time() + deadline_seconds
    while time.time() < survey_deadline:
        survey = http("/call", {"name": "survey_terrain", "arguments": {"radius": radius}})
        unknown = [c for c in survey["columns"] if c["kind"] == "unknown"]
        if not unknown:
            return survey
        time.sleep(0.5)
    raise SystemExit(f"course chunks never fully loaded: {unknown[:4]}")


def run_one_jump(label, feet, preflight):
    """Plan, execute, and confirm one real jump. Returns the landing position."""
    confirm_chunks_loaded()

    goal = {"x": feet[0], "y": feet[1], "z": feet[2]}
    if preflight:
        preview = http("/call", {
            "name": "preview_navigation",
            "arguments": {**goal, "budget_ms": 1000},
        })
        print(f"{label} navigation preflight:", json.dumps({"goal": goal, "result": preview}, sort_keys=True))

    accepted = http("/call", {"name": "navigate_to", "arguments": goal})
    assert accepted.get("status") == "accepted", f"{label} navigate_to rejected: {accepted}"
    print(f"{label} jump goal (feet block):", goal)

    arrived = False
    landed_samples = 0
    last_diag = None
    trace = []
    last_sample_key = None
    goal_centre = (goal["x"] + 0.5, float(goal["y"]), goal["z"] + 0.5)
    deadline = time.time() + 60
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
        sample_key = (health_tick, status, nav_tick)
        if diag and sample_key != last_sample_key:
            trace.append({
                "health_tick": health_tick,
                "nav": diag,
                "observed": {
                    "position": position,
                    "on_ground": player_state.get("on_ground"),
                    "velocity": player_state.get("velocity"),
                },
            })
            last_sample_key = sample_key
            if len(trace) > 120:
                trace.pop(0)
        if diag and diag.get("status") == "failed":
            post_failure_preview = http("/call", {
                "name": "preview_navigation",
                "arguments": {**goal, "budget_ms": 1500},
            }, timeout=5)
            raise SystemExit(
                f"{label} parkour jump failed: {diag} (goal={goal}, "
                f"post_failure_player={{'position': {position}, "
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
        landed_samples = landed_samples + 1 if grounded_at_goal else 0
        if landed_samples >= 2:
            arrived = True
            break
        time.sleep(0.05)

    assert arrived, (
        f"{label} bot did not land and remain grounded on the parkour target; "
        f"last position: {position}, landed samples: {landed_samples}, "
        f"last nav_diag: {last_diag}, trace: {json.dumps(trace, sort_keys=True)}"
    )
    print(f"{label} landing confirmed (two distinct grounded ticks):", position)
    return position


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

        # The map's datapack teleports a void-spawned player onto the start pad.
        observe = wait_on_pad(proc, time.time() + 60, on_start_pad, "the start platform")
        print("on course at:", observe["player"]["position"])

        completed = []
        for index, (label, feet) in enumerate(COURSE):
            if index == 0:
                # Start of the course: the bot must be standing on the start pad.
                wait_on_pad(proc, time.time() + 30, on_start_pad, "the start platform before the forward jump")
            else:
                # Reverse jump begins from wherever the forward jump landed.
                wait_on_pad(proc, time.time() + 30, on_first_landing, "the first landing pad before the reverse jump")
            position = run_one_jump(label, feet, preflight=(index == 0))
            completed.append({"jump": label, "goal_feet": list(feet), "landed_at": position})

        assert len(completed) == len(COURSE), (
            f"not all parkour jumps were confirmed: {completed}"
        )
        print("two-jump parkour probe OK:", json.dumps(completed, sort_keys=True))
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            proc.kill()


if __name__ == "__main__":
    main()
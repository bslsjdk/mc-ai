"""End-to-end acceptance: walk to a tree, aim at it, raycast it, break it.

Drives the headless daemon purely through its HTTP control bridge, the same way
an external brain would. The only RCON use is *world preparation* (placing one
log + leaves as a stand-in for a tree and clearing the approach corridor); the
bot itself never receives /tp, /give, or any game command.

This closes the gap between "the planner has an incremental multi-goal mining
approach" and "a bot can actually get next to a tree and look at it":

  find_blocks -> start_mining_block(out of reach) -> approaching ->
  incremental navigation -> look_at_block -> raycast_target (exact block hit)
  -> start_mining_block(in reach) -> server-authoritative block change

Every assertion is against authoritative state: player position comes from
/observe (server position packets), the block disappearance is confirmed with
RCON `execute if block`, and the aim/raycast results come from the daemon's own
tick output. A successful packet write is never treated as an acknowledgement.
"""

from __future__ import annotations

import json
import math
import os
import subprocess
import sys
import time
import urllib.error
import urllib.request

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))))
from mcagent.tools.rcon import Rcon  # noqa: E402

HOST = os.environ.get("MCAI_LIVE_SERVER_HOST", "127.0.0.1")
GAME_PORT = int(os.environ.get("MCAI_LIVE_SERVER_PORT", "25570"))
HTTP_PORT = int(os.environ.get("MCAI_DAEMON_HTTP_PORT", "25591"))
DAEMON_BIN = os.environ.get(
    "MCAI_DAEMON_BIN", "rust/daemon/target/debug/mcagent-daemon"
)
RCON_HOST = os.environ.get("MCAI_RCON_HOST", "127.0.0.1")
RCON_PORT = int(os.environ.get("MCAI_RCON_PORT", "25580"))
RCON_PASSWORD = os.environ.get("MCAI_RCON_PASSWORD", "mcagent")

USERNAME = "mcai_approach"
UUID = "00000000-0000-0000-0000-000000000077"
BASE = f"http://127.0.0.1:{HTTP_PORT}"

# Six blocks away horizontally: comfortably outside Creative reach (5.0) but
# well inside the loaded view distance, so `approaching` must be triggered.
TREE_OFFSET = 6
ACCEPTANCE_TIMEOUT = 180.0
POLL_SECONDS = 0.25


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


def call(name, arguments=None, timeout=10):
    return http("/call", {"name": name, "arguments": arguments or {}}, timeout=timeout)


def report(level, message):
    """Emit an Actions annotation so failures are readable through the API.

    A CI log URL may not be reachable from every operator environment; an
    annotation travels with the check run instead. Keep the plain print too so
    the step log stays self-explanatory.
    """
    text = str(message)
    print(text[:4000], flush=True)
    escaped = text.replace("%", "%25").replace("\r", "%0D").replace("\n", "%0A")
    print(f"::{level} title=approach-probe::{escaped[:6000]}", flush=True)


def fail(message):
    report("error", message)
    raise SystemExit(message)


def wait_health(proc, deadline):
    last = None
    while time.time() < deadline:
        if proc.poll() is not None:
            fail(f"daemon exited early with code {proc.returncode}")
        try:
            return http("/health", timeout=2)
        except (urllib.error.URLError, TimeoutError, json.JSONDecodeError) as exc:
            last = exc
            time.sleep(0.5)
    fail(f"daemon /health never became ready: {last}")


def wait_position_ready(deadline):
    last = None
    while time.time() < deadline:
        try:
            observe = http("/observe", timeout=2)
            if observe.get("position_ready"):
                return observe
            last = observe
        except (urllib.error.URLError, TimeoutError, json.JSONDecodeError) as exc:
            last = exc
        time.sleep(0.5)
    fail(f"daemon never got authoritative position: {last}")


def horizontal(a, b):
    return math.hypot(a[0] - b[0], a[2] - b[2])


def distance_to_block(position, target):
    # Same metric as mining_target_distance(): eye (feet + 1.62) to block centre.
    dx = target[0] + 0.5 - position[0]
    dy = target[1] + 0.5 - (position[1] + 1.62)
    dz = target[2] + 0.5 - position[2]
    return math.sqrt(dx * dx + dy * dy + dz * dz)


def rcon():
    client = Rcon(RCON_HOST, RCON_PORT, RCON_PASSWORD)
    client.connect()
    return client


def prepare_tree(client, origin, target):
    """Place one log with a leaf cap and clear only the head-space corridor.

    The floor is deliberately untouched: standable candidates must come from
    real loaded terrain, exactly as they would around a natural tree.
    """
    ox, oy, oz = origin
    tx, ty, tz = target
    lo, hi = min(ox, tx), max(ox, tx)
    # Clear the two blocks above foot level along the straight corridor.
    print("RCON clear corridor:", client.command(
        f"fill {lo} {oy + 1} {oz} {hi} {oy + 2} {oz} minecraft:air"
    ), flush=True)
    # Clear a small pocket around the tree so leaves/cap do not block sight.
    print("RCON clear pocket:", client.command(
        f"fill {tx - 1} {ty} {tz - 1} {tx + 1} {ty + 2} {tz + 1} minecraft:air"
    ), flush=True)
    print("RCON place log:", client.command(
        f"setblock {tx} {ty} {tz} minecraft:oak_log"
    ), flush=True)
    print("RCON place leaves:", client.command(
        f"setblock {tx} {ty + 1} {tz} minecraft:oak_leaves"
    ), flush=True)
    check = client.command(f"execute if block {tx} {ty} {tz} minecraft:oak_log")
    print("RCON tree present:", check, flush=True)
    assert "failed" not in check.lower(), f"could not place the tree: {check}"


def block_is_broken(client, target):
    tx, ty, tz = target
    check = client.command(f"execute if block {tx} {ty} {tz} minecraft:oak_log")
    return "failed" in check.lower() or "no block" in check.lower()


def main():
    proc = subprocess.Popen(
        [DAEMON_BIN, HOST, str(GAME_PORT), USERNAME, UUID, str(HTTP_PORT)],
        stdout=sys.stdout,
        stderr=sys.stderr,
    )
    client = None
    try:
        deadline = time.time() + 120
        health = wait_health(proc, deadline)
        if health.get("status") != "ok":
            fail(f"bad health: {health}")

        tools = http("/tools")
        names = {t["function"]["name"] for t in tools["tools"]}
        for required in ("find_blocks", "start_mining_block", "raycast_target", "observe"):
            if required not in names:
                fail(f"tool {required} missing from /tools: {sorted(names)}")

        observe = wait_position_ready(deadline)
        start = observe["player"]["position"]
        if not (isinstance(start, list) and len(start) == 3):
            fail(f"no position: {observe['player']}")
        if observe["player"].get("game_mode") != "Creative":
            fail(f"unexpected game mode: {observe['player']}")
        report("notice", f"approach probe start: {start} mode: {observe['player']['game_mode']}")

        origin = (math.floor(start[0]), math.floor(start[1]), math.floor(start[2]))
        target = (origin[0] + TREE_OFFSET, origin[1], origin[2])
        client = rcon()
        prepare_tree(client, origin, target)

        # A find_blocks hit on the freshly placed log also proves the daemon has
        # received the authoritative chunk/block-update packets.
        search = {"blocks": ["minecraft:oak_log"], "radius": 10,
                  "y_min_offset": -4, "y_max_offset": 4, "limit": 64}
        target_json = {"x": target[0], "y": target[1], "z": target[2]}
        found = None
        wait_chunks = time.time() + 60
        while time.time() < wait_chunks:
            found = call("find_blocks", search)
            hits = [b["position"] for b in found.get("blocks", [])]
            if target_json in hits:
                break
            time.sleep(0.5)
        else:
            fail(f"daemon world model never saw the placed log: target={target} "
                 f"last find_blocks={json.dumps(found)[:1200]}")
        report("notice", "find_blocks saw the tree: " + json.dumps({
            "known_cells": found["known_cells"], "unknown_cells": found["unknown_cells"],
            "complete": found["complete"], "matches_total": found["matches_total"]}))

        initial_distance = distance_to_block(start, target)
        report("notice", f"eye-to-block distance at start: {initial_distance:.3f}")
        if initial_distance <= 5.0:
            fail("test setup must put the tree out of reach")

        accepted = call("start_mining_block", {
            "x": target[0], "y": target[1], "z": target[2], "face": "north"
        })
        report("notice", "start_mining_block: " + json.dumps(accepted)[:1200])
        if accepted.get("status") != "approaching":
            fail(f"expected the incremental approach, got: {json.dumps(accepted)[:1500]}")
        if accepted.get("approach_goal_candidates", 0) <= 0:
            fail(f"no standable approach candidates: {accepted}")

        seen_states = set()
        saw_mining_started = False
        saw_raycast_hit = False
        saw_look_change = False
        look_yaw = observe["player"].get("yaw")
        look_pitch = observe["player"].get("pitch")
        max_travel = 0.0
        min_distance = initial_distance
        last_observe = observe
        last_nav = {}
        diag = {}
        acceptance = time.time() + ACCEPTANCE_TIMEOUT
        broken = False

        while time.time() < acceptance:
            if proc.poll() is not None:
                fail(f"daemon exited during approach with code {proc.returncode}")
            try:
                last_observe = http("/observe", timeout=3)
                health = http("/health", timeout=3)
            except (urllib.error.URLError, TimeoutError, json.JSONDecodeError) as exc:
                print("poll retry:", exc, flush=True)
                time.sleep(POLL_SECONDS)
                continue

            position = last_observe["player"].get("position")
            if isinstance(position, list):
                max_travel = max(max_travel, horizontal(position, start))
                min_distance = min(min_distance, distance_to_block(position, target))
                yaw = last_observe["player"].get("yaw")
                pitch = last_observe["player"].get("pitch")
                if (yaw is not None and look_yaw is not None and abs(yaw - look_yaw) > 0.01) or \
                   (pitch is not None and look_pitch is not None and abs(pitch - look_pitch) > 0.01):
                    saw_look_change = True

            nav = health.get("last_tick", {}).get("navigation", {})
            if isinstance(nav, dict) and nav:
                last_nav = nav
                state = nav.get("status")
                if state and state not in seen_states:
                    seen_states.add(state)
                    report("notice", f"navigation state {state}: {json.dumps(nav)[:900]}")
                if state == "mining_started":
                    saw_mining_started = True
                if state in ("approach_failed", "failed", "tick_error"):
                    fail(f"approach terminated with {state}: {json.dumps(nav)[:1500]} "
                         f"nav_diag={json.dumps(health.get('nav_diag'))[:1000]}")

            diag = health.get("nav_diag") or {}
            if diag.get("status") in ("failed", "tick_error"):
                fail(f"navigation diagnostic failed: {json.dumps(diag)[:1500]}")

            # The handoff is a single 50ms tick. Read the daemon's persisted
            # diagnostic instead of hoping a poll lands on that exact frame.
            adiag = health.get("approach_diag") or {}
            astatus = adiag.get("status")
            if astatus == "mining_started":
                if not saw_mining_started:
                    saw_mining_started = True
                    report("notice", "persisted approach handoff: " + json.dumps(adiag)[:1600])
                look = adiag.get("look") or {}
                hit = adiag.get("raycast") or {}
                if hit.get("status") != "hit":
                    fail(f"aim did not produce a raycast hit: {json.dumps(hit)[:1200]}")
                if hit.get("block") != target_json:
                    fail(f"raycast hit the wrong block: {json.dumps(hit)[:1200]}")
                if look.get("status") not in ("sent", "already_aligned"):
                    fail(f"look_at_block did not aim: {json.dumps(look)[:1200]}")
                if not saw_raycast_hit:
                    saw_raycast_hit = True
                    report("notice", "handoff raycast hit the tree: " + json.dumps(hit)[:600])
            elif astatus == "approach_failed":
                fail("persisted approach failure: " + json.dumps(adiag)[:1600])

            # Independent, read-only proof that the camera now points at the log.
            if not saw_raycast_hit and isinstance(position, list) and \
                    distance_to_block(position, target) <= 3.2:
                hit = call("raycast_target", timeout=5)
                if hit.get("status") == "hit" and hit.get("block") == target_json:
                    saw_raycast_hit = True
                    report("notice", "independent raycast hit the tree: " + json.dumps(hit)[:600])

            # Server-authoritative proof: either RCON says the block is gone, or
            # the daemon's own world model (fed by block-change packets) no
            # longer reports the log at that exact cell.
            rcon_broken = client is not None and block_is_broken(client, target)
            world_broken = False
            now = call("find_blocks", search, timeout=5)
            if not now.get("truncated"):
                world_broken = target_json not in [b["position"] for b in now.get("blocks", [])]
            # Only accept a broken tree after the walk/aim/raycast handoff was
            # observed; a lone RCON result can be a stale or unrelated answer.
            if saw_mining_started and (rcon_broken or world_broken):
                broken = True
                report("notice", f"tree is broken (rcon={rcon_broken}, world_model={world_broken})")
                break

            time.sleep(POLL_SECONDS)

        summary = {
            "seen_states": sorted(seen_states),
            "max_travel": round(max_travel, 3),
            "min_distance": round(min_distance, 3),
            "saw_mining_started": saw_mining_started,
            "saw_raycast_hit": saw_raycast_hit,
            "saw_look_change": saw_look_change,
            "broken": broken,
            "last_observe": last_observe,
            "last_nav": last_nav,
            "nav_diag": diag,
        }
        report("notice", "acceptance summary: " + json.dumps(summary)[:3500])

        if not broken:
            fail("the tree was never broken (server-authoritative check); " +
                 json.dumps(summary)[:3500])
        if max_travel < 1.0:
            fail(f"the bot never actually walked toward the tree (max_travel={max_travel:.3f})")
        if min_distance > 4.85:
            fail(f"the bot never got within mining reach of the tree "
                 f"(min_distance={min_distance:.3f}, reach minus margin=4.85)")
        if not saw_mining_started:
            fail("the approach never reached the mining_started handoff (look + raycast + mine); " +
                 json.dumps(summary)[:3500])
        if not saw_look_change:
            fail("the player's view never changed while approaching")
        if not saw_raycast_hit:
            fail("no independent read-only raycast ever hit the tree")

        report("notice", f"walk-aim-mine acceptance OK: walked {max_travel:.2f} "
                         "blocks, aimed, raycast-hit and broke the tree")
    finally:
        if client is not None:
            client.close()
        proc.terminate()
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            proc.kill()


if __name__ == "__main__":
    main()

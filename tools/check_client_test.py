#!/usr/bin/env python3
"""Checks the real Fabric client run: marker order in logs and the test JSON result."""
import argparse
import json
import sys

MARKERS = [
    "MC_AI_BOOTSTRAP_STARTED",
    "MC_AI_PLUGIN_STARTED",
    "MC_AI_CLIENT_READY",
    "MC_AI_WORLD_JOINED",
    "MC_AI_WORLD_LEFT",
    "MC_AI_CLIENT_STOPPING",
    "MC_AI_PLUGIN_STOPPED",
    "MC_AI_CLIENT_STOPPED",
]
FORBIDDEN = ["MC_AI_BOOTSTRAP_FAILED", "MC_AI_TEST_WRITE_FAILED"]


def fail(message):
    print(f"FAIL: {message}")
    sys.exit(1)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--log", action="append", required=True, help="log file to scan (repeatable)")
    parser.add_argument("--json", required=True, help="mcai-client-test.json")
    parser.add_argument("--render-distance", type=int, default=4)
    args = parser.parse_args()

    lines = []
    for path in args.log:
        try:
            with open(path, "r", encoding="utf-8", errors="replace") as fh:
                lines.extend(fh.read().splitlines())
        except FileNotFoundError:
            continue
    if not lines:
        fail(f"no log content found in {args.log}")

    for marker in FORBIDDEN:
        if any(marker in line for line in lines):
            fail(f"forbidden marker present: {marker}")

    position = -1
    found = {}
    for marker in MARKERS:
        idx = None
        for i in range(position + 1, len(lines)):
            if marker in lines[i]:
                idx = i
                break
        if idx is None:
            fail(f"marker missing or out of order: {marker} (previous at line {position + 1})")
        found[marker] = lines[idx].strip()
        position = idx
    print("marker order OK:")
    for marker in MARKERS:
        print(f"  {found[marker]}")

    joined = found["MC_AI_WORLD_JOINED"]
    if "dimension=" not in joined or "session=" not in joined or "tick=" not in joined:
        fail(f"WORLD_JOINED marker missing fields: {joined}")
    if "dimension= " in joined or joined.rstrip().endswith("dimension="):
        fail(f"WORLD_JOINED dimension is empty: {joined}")

    try:
        with open(args.json, "r", encoding="utf-8") as fh:
            data = json.load(fh)
    except Exception as exc:  # noqa: BLE001
        fail(f"cannot read test json {args.json}: {exc}")

    def expect(condition, message):
        if not condition:
            fail(message)

    expect(data.get("kind") == "done", f"kind != done: {data.get('kind')}")
    expect(data.get("failure") == "", f"failure is not empty: {data.get('failure')}")
    expect(data.get("finalState") == "CLIENT_STOPPED", f"finalState: {data.get('finalState')}")
    expect(data.get("worldJoinedLogged") is True, "worldJoinedLogged is not true")
    expect(data.get("worldLeftLogged") is True, "worldLeftLogged is not true")
    expect(bool(data.get("worldJoinedDimension")), "worldJoinedDimension is empty")
    expect(data.get("finalDimensionId") == "", f"finalDimensionId: {data.get('finalDimensionId')}")
    expect(data.get("finalSessionId") == 0, f"finalSessionId: {data.get('finalSessionId')}")
    expect(isinstance(data.get("worldJoinedSession"), int) and data["worldJoinedSession"] > 0,
           f"worldJoinedSession: {data.get('worldJoinedSession')}")
    expect(isinstance(data.get("worldJoinedTick"), int) and data["worldJoinedTick"] >= 0,
           f"worldJoinedTick: {data.get('worldJoinedTick')}")
    expect(isinstance(data.get("worldLeftTick"), int)
           and data["worldLeftTick"] >= data["worldJoinedTick"],
           f"worldLeftTick: {data.get('worldLeftTick')} joined={data.get('worldJoinedTick')}")
    expect(isinstance(data.get("tickCallbackSamples"), int) and data["tickCallbackSamples"] > 0,
           f"tickCallbackSamples: {data.get('tickCallbackSamples')}")
    expect(data.get("renderDistance") == args.render_distance,
           f"renderDistance {data.get('renderDistance')} != {args.render_distance}")
    expect(data.get("gameVersion") == "1.21.1", f"gameVersion: {data.get('gameVersion')}")
    expect(data.get("protocolVersion") == 767, f"protocolVersion: {data.get('protocolVersion')}")
    expect(data.get("loader") == "fabric", f"loader: {data.get('loader')}")
    expect(data.get("adapterId") == "fabric-1.21.1", f"adapterId: {data.get('adapterId')}")
    expect(bool(data.get("loaderVersion")), "loaderVersion is empty")
    expect(isinstance(data.get("eventSequence"), int) and data["eventSequence"] > 0,
           f"eventSequence: {data.get('eventSequence')}")
    expect(isinstance(data.get("bootstrapNanos"), int) and data["bootstrapNanos"] > 0,
           f"bootstrapNanos: {data.get('bootstrapNanos')}")
    expect(isinstance(data.get("pluginStartNanos"), int) and data["pluginStartNanos"] > 0,
           f"pluginStartNanos: {data.get('pluginStartNanos')}")
    print("test json OK:")
    print(json.dumps(data, indent=2, sort_keys=True))
    print("ALL CLIENT TEST CHECKS PASSED")


if __name__ == "__main__":
    main()

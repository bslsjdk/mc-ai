"""Run the reference client's live probes against one disposable Minecraft server.

Each probe is isolated in a subprocess so a failed connection cannot leave a
reader task or stale connection state that contaminates later probes.
"""
from __future__ import annotations

import os
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
PROBES = Path(__file__).resolve().parent

CASES = [
    ("smoke.py", 45),
    ("login_compression_race.py", 90),
    ("inventory.py", 45),
    ("movement.py", 45),
    ("actions.py", 120),
    ("nbt_query.py", 60),
    ("command_tree.py", 60),
    ("chat.py", 60),
    ("lifecycle.py", 90),
    ("death_respawn.py", 45),
]


def main() -> int:
    env = os.environ.copy()
    env.setdefault("PYTHONUNBUFFERED", "1")
    env.setdefault("MCAI_SERVER_HOST", "127.0.0.1")
    env.setdefault("MCAI_GAME_PORT", "25570")
    env.setdefault("MCAI_RCON_PORT", "25580")
    env.setdefault("MCAI_RCON_PASSWORD", "mcagent")

    failures: list[str] = []
    for index, (name, timeout) in enumerate(CASES, start=1):
        print(f"\n===== [{index}/{len(CASES)}] {name} =====", flush=True)
        try:
            result = subprocess.run(
                [sys.executable, str(PROBES / name)],
                cwd=ROOT,
                env=env,
                text=True,
                stdout=subprocess.PIPE,
                stderr=subprocess.STDOUT,
                timeout=timeout,
                check=False,
            )
        except subprocess.TimeoutExpired as exc:
            output = exc.stdout or ""
            if isinstance(output, bytes):
                output = output.decode("utf-8", "replace")
            print(output, end="", flush=True)
            print(f"TIMEOUT after {timeout}s", flush=True)
            failures.append(f"{name}: timeout")
            continue

        print(result.stdout, end="", flush=True)
        if result.returncode:
            failures.append(f"{name}: exit={result.returncode}")
            print(f"FAILED (exit {result.returncode})", flush=True)
        else:
            print("PROCESS OK", flush=True)

    print("\n===== LIVE PROBE SUMMARY =====", flush=True)
    print(f"passed processes: {len(CASES) - len(failures)}/{len(CASES)}", flush=True)
    for failure in failures:
        print(f"FAIL: {failure}", flush=True)
    return 1 if failures else 0


if __name__ == "__main__":
    raise SystemExit(main())

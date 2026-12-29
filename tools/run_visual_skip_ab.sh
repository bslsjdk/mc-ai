#!/usr/bin/env bash
# Headless visual-skip A/B matrix: N rounds per mode with real 1.21.1 client via bridge IPC probe.
# Modes: none, particles, tick, particles_tick, allchanged (join/resource probe; failures recorded).
# Usage: run_visual_skip_ab.sh <launcher-bin> <agent-jar> <protocol-probe-bin> <mapping-props> <work-root> [rounds]
set -euo pipefail
LAUNCHER="$1"
AGENT_JAR="$2"
PROTOCOL_BIN="$3"
MAPPING="$4"
WORK_ROOT="$5"
ROUNDS="${6:-3}"
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
rm -rf "$WORK_ROOT"
mkdir -p "$WORK_ROOT"
ALL="$WORK_ROOT/resource-metrics.txt"
: > "$ALL"
for MODE in none particles tick particles_tick allchanged; do
  case "$MODE" in
    none)           P=0; T=0; A=0 ;;
    particles)      P=1; T=0; A=0 ;;
    tick)           P=0; T=1; A=0 ;;
    particles_tick) P=1; T=1; A=0 ;;
    allchanged)     P=0; T=0; A=1 ;;
  esac
  for ROUND in $(seq 1 "$ROUNDS"); do
    LOG="$WORK_ROOT/visual-$MODE-round-$ROUND.log"
    echo "== mode=$MODE particles=$P tick=$T allChanged=$A round=$ROUND"
    set +e
    MCAI_AGENT_HEADLESS=1 MCAI_AGENT_VISUAL_SKIP="$P" \
      MCAI_AGENT_VISUAL_SKIP_TICK="$T" MCAI_AGENT_VISUAL_SKIP_ALLCHANGED="$A" \
      "$SCRIPT_DIR/run_bridge_ipc_experiment.sh" \
      "$LAUNCHER" "$AGENT_JAR" "$PROTOCOL_BIN" "$MAPPING" "$WORK_ROOT/run-$MODE-$ROUND" \
      > "$LOG" 2>&1
    CODE=$?
    set -e
    RES=$(grep -m1 '^RESOURCE_METRICS ' "$LOG" || true)
    OK=$(grep -c 'BRIDGE_PROBE_OK' "$LOG" || true)
    echo "MODE_RESULT mode=$MODE particles=$P tick=$T allChanged=$A round=$ROUND exit=$CODE probeOk=$OK"
    if [ -n "$RES" ]; then
      echo "mode=$MODE particles=$P tick=$T allChanged=$A round=$ROUND $RES" | tee -a "$ALL"
    else
      echo "mode=$MODE particles=$P tick=$T allChanged=$A round=$ROUND RESOURCE_METRICS missing" | tee -a "$ALL"
    fi
  done
done
python3 - "$ALL" <<'PY'
import re,sys,collections
rows=collections.defaultdict(list)
for line in open(sys.argv[1]):
    m=re.search(r'mode=(\S+) particles=(\d+) tick=(\d+) allChanged=(\d+) round=(\d+) RESOURCE_METRICS (.*)', line)
    if not m or 'missing' in line: continue
    item={'mode':m.group(1),'particles':m.group(2),'tick':m.group(3),'allChanged':m.group(4),'round':int(m.group(5))}
    for k,v in re.findall(r'(\w+)=([^\s]+)', m.group(6)):
        item[k]=v
    rows[item['mode']].append(item)
for mode in sorted(rows):
    for key in ('startupMs','clientRssPeakMiB','clientRssAfterMiB','clientCpuDeltaMs'):
        vals=[]
        for r in rows[mode]:
            try: vals.append(float(r[key]))
            except Exception: pass
        if vals:
            print(f"VISUAL_SKIP_METRICS mode={mode} key={key} runs={len(vals)} avg={sum(vals)/len(vals):.2f} min={min(vals):.2f} max={max(vals):.2f} values={','.join(str(int(v)) if v.is_integer() else f'{v:.1f}' for v in vals)}")
PY

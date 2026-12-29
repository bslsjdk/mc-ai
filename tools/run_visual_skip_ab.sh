#!/usr/bin/env bash
# Headless visual-switch A/B: N rounds each of MCAI_AGENT_VISUAL_SKIP=0/1 with real 1.21.1 client.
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
for VALUE in 0 1; do
  for ROUND in $(seq 1 "$ROUNDS"); do
    LOG="$WORK_ROOT/visual-$VALUE-round-$ROUND.log"
    echo "== visual-skip=$VALUE round=$ROUND"
    MCAI_AGENT_HEADLESS=1 MCAI_AGENT_VISUAL_SKIP="$VALUE" \
      "$SCRIPT_DIR/run_bridge_ipc_experiment.sh" \
      "$LAUNCHER" "$AGENT_JAR" "$PROTOCOL_BIN" "$MAPPING" "$WORK_ROOT/run-$VALUE-$ROUND" \
      > "$LOG" 2>&1
    grep -E '^RESOURCE_METRICS|MC_AI_AGENT_VISUAL_SKIP' "$LOG" | \
      sed "s/^RESOURCE_METRICS /round=$ROUND visualSkip=$VALUE /; s/^/visual-skip=$VALUE round=$ROUND /" | tee -a "$ALL"
  done
done
python3 - "$ALL" <<'PY'
import re,sys,collections
rows=collections.defaultdict(list)
for line in open(sys.argv[1]):
    m=re.search(r'visual-skip=(\d+) round=(\d+) RESOURCE_METRICS (.*)', line)
    if not m: continue
    item={'skip':m.group(1),'round':int(m.group(2))}
    for k,v in re.findall(r'(\w+)=([^\s]+)', m.group(3)):
        item[k]=v
    rows[item['skip']].append(item)
for skip in sorted(rows):
    for key in ('startupMs','clientRssPeakMiB','clientRssAfterMiB','clientCpuDeltaMs','launcherRssPeakMiB','launcherCpuDeltaMs'):
        vals=[]
        for r in rows[skip]:
            try: vals.append(float(r[key]))
            except Exception: pass
        if vals:
            print(f"VISUAL_SKIP_METRICS visualSkip={skip} key={key} runs={len(vals)} avg={sum(vals)/len(vals):.2f} min={min(vals):.2f} max={max(vals):.2f} values={','.join(str(int(v)) if v.is_integer() else f'{v:.1f}' for v in vals)}")
PY

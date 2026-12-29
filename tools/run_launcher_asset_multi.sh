#!/usr/bin/env bash
# Multi-round launcher asset-policy metrics: N rounds of minimal and full assets, prints average/range.
# Usage: run_launcher_asset_multi.sh <launcher-bin> <work-root> <version> <java-major> [rounds]
set -euo pipefail
LAUNCHER="$1"
WORK_ROOT="$2"
VERSION="${3:-26.3}"
JAVA_MAJOR="${4:-25}"
ROUNDS="${5:-3}"
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
ALL_METRICS="$WORK_ROOT/all-metrics.txt"
rm -rf "$WORK_ROOT"
mkdir -p "$WORK_ROOT"
: > "$ALL_METRICS"
for PROFILE in minimal full; do
  for ROUND in $(seq 1 "$ROUNDS"); do
    LOG="$WORK_ROOT/run-$PROFILE-$ROUND.log"
    echo "== multi-round profile=$PROFILE round=$ROUND"
    MCAI_SDL_FIRST=1 "$SCRIPT_DIR/run_launcher_vanilla_test.sh" \
      "$LAUNCHER" "$WORK_ROOT/$PROFILE-$ROUND" "$VERSION" "$JAVA_MAJOR" "$PROFILE" > "$LOG" 2>&1
    grep -E '^(INSTALL_METRICS|JOIN_METRICS|PROCESS_METRICS|ASSET_INDEX_CHECK)' "$LOG" | \
      sed "s/^/round=$ROUND /" | tee -a "$ALL_METRICS"
  done
done
python3 - "$ALL_METRICS" <<'PY'
import re,sys
rows=[]
for line in open(sys.argv[1]):
    m=re.search(r'round=(\d+) (\w+) version=(\S+) assets=(\S+)(.*)', line.strip())
    if not m: continue
    row={'round':int(m.group(1)),'metric':m.group(2),'version':m.group(3),'profile':m.group(4)}
    for k,v in re.findall(r'(\w+)=([^\s]+)', m.group(5)):
        row[k]=v
    rows.append(row)
for profile in ('minimal','full'):
    for metric,key in (('INSTALL_METRICS','install_ms'),('JOIN_METRICS','join_ms'),('PROCESS_METRICS','rss_mb')):
        vals=[float(r[key]) for r in rows if r['metric']==metric and r['profile']==profile and key in r]
        if vals:
            print(f"MULTI_METRICS profile={profile} metric={metric} key={key} runs={len(vals)} "
                  f"avg={sum(vals)/len(vals):.2f} min={min(vals):.2f} max={max(vals):.2f} "
                  f"values={','.join(str(int(v)) if v.is_integer() else f'{v:.1f}' for v in vals)}")
PY

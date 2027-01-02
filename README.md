# mc-ai

Clean pure-Java mainline for the mc-ai project.

## Status

Stage 2: minimal vanilla launcher; Stage 3: Java Agent Bridge experiment on the real vanilla client. Phase 2 Runtime SPI / Fabric optional adapter retained.

- This branch (`mc-ai`) is a fresh root commit; it does not inherit the archived Rust history.
- The previous Rust implementation is preserved on `legacy/rust-backup-20261226`
  (history HEAD `1b5943d1bc16ed641e60156d4369d94daf7c9dd6`).
- This repository is pure Java: no Rust sources, no Rust subprocess/IPC bridge, no mixed
  Rust/Java architecture.
- Phase 1 delivered the Java 21 multi-module foundation and plugin kernel.
- Phase 2 delivers the Runtime SPI (`mc-ai-runtime-api`), a Fabric 1.21.1 client adapter
  (`mc-ai-client-fabric`) and a real client entrypoint that boots the plugin kernel, exposes the
  adapter as a `RuntimeAdapter` service and tracks real client lifecycle, world sessions,
  dimension changes and ticks.
- Stage 2 adds `mc-ai-launcher`: Mojang version/libraries/assets download with SHA-1 checks, Java runtime
  detection and Temurin install, profiles/servers config, vanilla client launch/stop/status/logs/crash
  detection, offline test account. Verified by a real vanilla 1.21.1 client CI job (Xvfb + Mesa).
- Stage 3 (start): `mc-ai-bridge-agent` attaches via `-javaagent` to the real vanilla 1.21.1 client, transforms the
  mapped tick method, reads real player state and injects forward input (real client CI job, horizontal movement 7.65 blocks).
  Headless step 1: with `-Dmcai.agent.headless=true` the Render section of `runTick` is skipped after the world is joined
  (real client CI, input still moves 7.80 blocks); Window/GL/audio init and texture loading are not disabled yet.
  Stage 4 (start): loopback IPC protocol 1.0 with token auth, per-tick player_state stream and set_input/release_input
  commands verified by a separate probe process (real client CI, horizontal movement 7.29 blocks).
  Stage 4 (cont.): bounded `request_blocks` region snapshot with chunk-loaded check, BlockState shape table
  (local multi-box collision AABBs) and surface factors (real client probe: 5x5x5 region, 7 states, 5 solid shapes).
  Surface factors aligned to GeoPath3D SurfaceProperties (known/slipperiness/velocity/jump multipliers/stepHeight);
  world_state carries worldToken/dimension/minY/maxY on world changes (probe: minecraft:overworld, -64..319).
  Stage 4 (cont.): bounded `request_entities` entity snapshot (id/type/feet position/velocity/width/height, probe: 11 entities
  incl. player); motion classification and DynamicRevision stay on the control-side GeoPath3D adapter.
  Stage 4 (cont.): incremental block/chunk packet hooks with environmentVersion/epoch/seq, per-chunk versions and
  lifecycle versions, block_delta/chunk_event, resync_begin/end, snapshot version capture (probe: env 4328 -> resync 4329).
  Stage 5 (start): `mc-ai-geopath` BridgeWorldStateSource adapter over GeoPath3D 0.6.0 (shape table, chunk states/versions,
  3x3x3 BlockChange history, resync/epoch, surface UNKNOWN); real-client probe: LOADED chunk, ground BoxShape, surfaceKnown=true.
  No real block-change delta verification yet (needs Action commands), no snapshot collector/planner wiring, no inventory/container observation or action execution.
- Not implemented yet: online Microsoft auth, full Bridge IPC/world/block/entity/action support, headless/minimal
  resources, memory benchmarks, navigation integration, MCP/tool API, dynamic plugins, GeoPath3D integration.

## Toolchain

- Java 21 LTS
- Gradle Wrapper (pinned Gradle 9.9.4, committed under `gradle/wrapper/`)
- JUnit Jupiter 6.1.3
- Fabric Loom 1.14.10 (only for `mc-ai-client-fabric`)
- Minecraft 1.21.1, Yarn 1.21.1+build.3, Fabric Loader 0.18.4, Fabric API 0.116.17+1.21.1
- GitHub Actions (`.github/workflows/ci.yml`)

## Modules

```
mc-ai-api/            pure-Java plugin API (no dependencies)
mc-ai-version-api/    pure-Java version adapter SPI, support matrix and capability model (no dependencies)
mc-ai-core/           plugin registry, dependency graph and lifecycle kernel (depends only on mc-ai-api)
mc-ai-runtime-api/    pure-Java Runtime SPI: state machine, events, snapshot, adapter contract (no dependencies)
mc-ai-client-fabric/  Fabric 1.21.1 client adapter, entrypoint and built-in runtime plugin (Loom)
mc-ai-launcher/       vanilla launcher: versions/matrix, asset policy, Java, profiles, launch/stop/status/logs (pure Java + Gson)
mc-ai-bridge-protocol/ pure-Java loopback IPC protocol 1.0 + unified operation DTOs, endpoint/auth, PlayerState, BridgeClient, BridgeProbe
mc-ai-geopath/        GeoPath3D 0.6.0 adapter: BridgeWorldStateSource (WorldStateSource) + real-client state probe
mc-ai-bridge-agent/   Java Agent (Premain + ASM): tick hook, player state read, loopback BridgeServer, input commands
docs/                 architecture, plugin API and runtime SPI documentation
```

## Build and test

The wrapper is committed; no local Gradle installation is required.

```bash
./gradlew --version
./gradlew clean build
./gradlew test
./gradlew verifyBoundaries
```

`build` compiles with `-Xlint:all -Werror` and runs the full JUnit suite (including the Fabric
adapter's pure-Java tests). `verifyBoundaries` checks the module dependency graph, source imports
and compiled bytecode: the API, core and runtime SPI must not reference Minecraft/loaders/
GeoPath3D/Rust, the Fabric module must not reference GeoPath3D/Rust, and no Rust files remain in
the Java mainline.

The Fabric client can be started in a development environment with:

```bash
./gradlew :mc-ai-client-fabric:runClient
```

Pass `-PmcaiTest=1` to enable the automated lifecycle test mode (prints `MC_AI_*` markers, joins
a world, disconnects after 20 ticks and exits, writing `mc-ai-client-fabric/build/mcai-client-test.json`).
Normal mode never exits on its own.

## Documentation

- `docs/ARCHITECTURE.md` — module boundaries, lifecycle, Runtime SPI, Fabric packaging and the
  GeoPath3D pure-Java contract.
- `docs/PLUGIN_API.md` — how to define, register and manage plugins.
- `docs/RUNTIME_SPI.md` — Runtime SPI types, state machine, event semantics, threading, shutdown
  sequence and how to add another loader adapter.
- `docs/STAGE2-LAUNCHER.md` — stage 2 launcher scope, CLI, CI evidence and known gaps.
- `docs/STAGE3-BRIDGE-AGENT.md` — Java Agent experiment scope, CI evidence and what is not proven yet.
- `docs/STAGE4-BRIDGE-IPC.md` — loopback IPC protocol, player_state stream, input commands, CI evidence and gaps.
- `docs/STAGE5-GEOPATH-ADAPTER.md` — GeoPath3D WorldStateSource adapter scope, CI evidence and remaining stage 5 work.
- `docs/GEOPATH3D_DEPENDENCY.md` — pinned GeoPath3D release artifact and SHA-256.
- `docs/round1/` — round 1 audit, architecture, Bridge/headless/memory/API/plugin/GeoPath3D proposals.


## Stage 6 task service
`mc-ai-task` adds a loopback-only resident task service for external agents: HTTP JSON-RPC
`/rpc` and MCP `/mcp` expose task submit/get/list/pause/resume/modify/cancel/get_result,
driven by the single bridge tick loop and reusing `GeoPathTaskSession`/navigation/BridgeClient.
See `docs/STAGE6-TASK-SERVICE.md` and `docs/STAGE6-API-CONTRACT.md`.
Stage 6 final evidence (head 45029be, dispatch run 53038940391): 1.21.1/26.3/26.4.1 `TASK_E2E_OK`;
26.3 soak 2 rounds 10/10 tasks success, 0 failures/exceptions/input_not_released/state_inconsistencies;
service RSS 65.7–226.5MB, threads 23–35, submit ~44ms p95 ~52ms, feedback ~96–98ms. Known limits:
no manual-takeover detection (screen open/controllable=false only gates submit NOT_READY and real Move
failure; no PLAYER_TAKEOVER), request_blocks window ±16x/±2y/±16z (5445 <=8192), paused time excluded
from timeout, no auto-reconnect, one non-terminal control task per client, modify=full program
replacement, only implemented AST nodes/conditions, `client.command` test-only close_screen
(disabled unless `--allow-test-commands`).


## Stage 7 action runtime
`mc-ai-task` adds a mixed AST interpreter and `ActionRuntime` for five game operations
(`SELECT_SLOT`, `BREAK_BLOCK`, `PLACE_BLOCK`, `USE_ITEM`, `INTERACT_ENTITY`) on the existing single
bridge reader/main-loop/service architecture, with real post-action snapshot verification (settle +
bounded retry for inventory-based verification), bounded request/queue/history limits, top-level
error codes, pause-in-flight rejection, action_cancel cleanup, dimension-priority `DIMENSION_CHANGED`,
and `/rpc service.metrics`. Old navigation programs and the 8 Stage6 MCP tools remain compatible.
See `docs/STAGE7-ACTION-API.md` / `docs/STAGE7-ACTION-RUNTIME.md`. Local `mc-ai-task` tests: 33/33;
three-version E2E run 53117016287: 1.21.1/26.3/26.4.1 all 17/17 TASK_ACTION_E2E_OK
(artifacts 18391758580/18393210336/18392981186); 15.5min soak job 164483491993 success
(artifact 18392828717): 159/159 tasks, 0 failures/exceptions/input_not_released/state_inconsistencies,
RSS 81MB->282MB peak, threads 6->14, actionHistory max 32, requestIdCache max 460.
Stage6 regression run 53119143612 (ref bfba175, stage7_action=false) all green. Full Java CI
runs on the final branch head. Local mc-ai-task tests: 33/33 (ActionRuntimeTest 5, ActionProgramTest 5,
TaskManagerTest 13, TaskProgramParserTest 4, TaskMcpEndpointTest 4, fake-bridge service tests 2).

Stage 7 client fixture evidence and lessons: `tools/STAGE7-B-EVIDENCE.md` (milk_bucket stack=1 slot
replacement, hunger/bread, interact settle/retry, in-flight `currentAction.clientAccepted`, dimension
effects→tp→fill→close_screen).

Stage 7 Stage6 regression: run 53119143612 (ref bfba175, stage7_action=false) all green
(1.21.1 job 164490200491, 26.3 job 164490200375, 26.4.1 job 164490200171, soak round1
164490200389, round2 164490200413; Stage7 jobs skipped). Authoritative code head:
bfba175 = A 427066a + B 4a9403e; later commits are docs/evidence only. Final full Java CI
runs on the final branch head.

## Stage 8 autonomy
Observation APIs (`state.get`, `inventory.get`, `entities.get`, `blocks.get`) on `/rpc`+MCP, bounded
pending/timeouts with `STALE_OBSERVATION`/`CLIENT_DISCONNECTED`, automatic bridge reconnect (old
tasks failed `CLIENT_DISCONNECTED`, new session, old tasks never restored), `USE_ITEM`/`PLACE_BLOCK`
held-item preconditions (`PRECONDITION_FAILED`, no action sent), non-idempotent retry guard
(`NON_IDEMPOTENT_RETRY`), bounded blockId cache/session invalidation. See
`docs/STAGE8-AUTONOMY.md` and `docs/STAGE8-OBSERVATION-API.md`. Stage8 real-client/soak evidence
pending (B probe/workflow); Stage6/7 regression and old 33 tests preserved.

Stage 8 semantic note: wrong held item for `USE_ITEM`/`PLACE_BLOCK` is now rejected before sending
(`REJECTED/PRECONDITION_FAILED`, no `action_use`, no later `UNVERIFIED`); Stage 7 probe regression must
assert the new precondition failure. Stage8 real-client/soak evidence pending (B probe).

Stage8 evidence (A 64a6a2c + B 3513409, integration 5e547ffb):
- three-version E2E run 53157657017: 1.21.1 job 164610827132/artifact 18407864382, 26.3 job 164610827456/artifact 18407764503, 26.4.1 job 164610827403/artifact 18409126585 all success.
- 30min soak run 53166521795 / job 164638704685 / artifact 18413911487 success: 403/403 tasks, 0 failed/exceptions/input_not_released/state_inconsistencies, replans=81 expected_planA_failures=81, obs_requests=1936 obs_errors=0, elapsed 1803280ms, phases 27/27+26/26+350/350, submit avg14.21ms p95 41ms, feedback 55.70ms, completion avg4619.25ms, RSS 86->299MB, threads 6->12, observations completed1526 failed0 timeout0 stale0 rejected0, reconnects0, blockIdCache5.
- Stage7 regression run 53158547366 17/17 TASK_ACTION_E2E_OK (failure_wrong_item -> PRECONDITION_FAILED); Stage6 regression run 53159073351 all green.
- Local mc-ai-task tests 42/42 (old 33 adapted + ObservationBrokerTest 4, Stage8ReliabilityTest 4, TaskServiceObservationReconnectFakeBridgeTest 1). Full Java CI on final head pending.

B-side Stage8 evidence: `tools/STAGE8-B-EVIDENCE.md` (authoritative code tree `5e547ffb` = A `64a6a2c`
+ B `3513409`; later commits docs/evidence only).


## Mission autonomy status
Capability/version matrix: `docs/MISSION-CAPABILITY-MATRIX.md`. Observation tools 5, actions 13;
block window ±8x/±12y/±8z (7225); GeoPath3D pin v0.6.0 + `capabilities.get`. Staged survival
fixture chain (logs→planks→sticks→table→pickaxe→stone→stone pickaxe→furnace) passed on 1.21.1
run 53226185279 (world-fixture, NOT natural from-zero). Natural-world mode is kept as an experimental/limited mode: seed=2 passed natural log→planks once
(run 53236039085) but a repeat run with a different random spawn failed with NO_PATH (53237308727);
it is reported honestly as NATURAL_LIMITATION and never replaced by console/give cheats. Local natural
code extends further (3 logs→table→wooden pickaxe→natural stone→stone pickaxe/furnace) but is not
claimed as real-client verified.
Reference external client observe + multi-step action_replan benchmark passed 1.21.1 (run 53235258134,
repairs=1); OpenAI-compatible `--model` adapter is implemented but NOT run with real credentials.
60min soak/RSS timeseries and final full CI are pending lead-run evidence; see docs/MISSION-AUDIT/-
SURVIVAL/REFERENCE-CLIENT and docs/MISSION-CAPABILITY-MATRIX.md.


## 60min soak status (passed on third attempt; first two failures kept)
Two earlier 3600s attempts FAILED and remain recorded: 53235739811 (16/807 place failures,
fixture ack race suspect; fixed by server-side barrier) and 53242984512 (4/918 consecutive place
Fail/actual air; wild passive mob obstruction hypothesis; fixed by per-fixture
`kill @e[type=!minecraft:player]` + pre-use PLACE_DIAG_BEFORE diagnostics). Third 3600s run
53251011054 @1300991 (26.3 job 164908068304, artifact 18449441962) PASSED: tasks=916 success=916
failed=0, elapsed 3600985ms, reconnects 0, no OUTBOUND_DROP/RESYNC/BACKLOG. RSS: client
1.44→1.59GB plateau (+1.9MB/+0.12% last 30min), service 84→297MB, threads stable; high client
RSS is 26.3+soft-render/JVM baseline. Final-window full 53237851002, Stage7 53238529413,
Stage6 53238788719, reference action_replan 53235258134, natural partial 53236039085 and
natural limitations are recorded; real model adapter remains unrun (credentials pending).

# MC-AI handover checkpoint

Updated: 2026-12-11
Current baseline: `a02c1dcd0aa5937a6dac2c08987e516eef88c5d8` (PR #45 squash merge).

This is a recovery anchor, not a substitute for checking the live repository.

## 1. Current repository state

- Repository: `bslsjdk/mc-ai`
- Default / active branch: `mc-ai`
- Current implementation baseline: `a02c1dcd0aa5937a6dac2c08987e516eef88c5d8`
- Primary implementation: Rust, Minecraft Java 1.21.1 / protocol 767.
- Python under `mcagent/` and `dev/probes/` remains reference/oracle and live-probe surface; new production implementation belongs on Rust.
- No open PRs immediately after merging PR #45.
- PR #45 (`feat(nav): reproduce vanilla positional outline offsets`) was marked ready after all exact-head checks passed, then squash-merged.
- The three push-triggered workflows on merge HEAD all passed: Agent Tool Runtime, Navigation Core, Navigation Client Adapter.
- PR #45 exact-head checks all passed: Rust Core, Navigation Core, Navigation Client Adapter, Agent Tool Runtime, Live Minecraft Server Probes.
- Live run `48710309487` passed its disposable 1.21.1 server job, including the explicit `AgentSession::raycast_target` probe (step 8), Rust live protocol integration, and Python reference-client probes.

## 2. Merged functionality

### Navigation and terrain
- Terrain survey reports loaded/unknown columns, surface information, pits, steps, liquids, hazards, and climbability.
- Bounded block search returns exact loaded-world coordinates, nearest first.
- Navigation uses pinned 1.21.1 collision shapes and shared physics/executor state.
- `Column.climbable` remains present after PR #41.

### Agent action surface
- `observe`, `survey_terrain`, `find_blocks`, `look_at_block`, `raycast_target`, `navigate_to`, `cancel_navigation`, mining, block interaction, item use, placement, and inventory tools are implemented in the Rust Agent layer.
- The host calls `AgentSession::tick()` at client player-tick cadence, not at LLM tool-call frequency.
- Server state remains authoritative. A sent packet is not an acknowledgement that an action succeeded.
- Observation and action stay separate: `raycast_target` is read-only and sends no movement or interaction packet.

### Camera targeting and outline geometry
- `look_at_block` uses synchronized player pose and pose-specific eye height to rotate toward a loaded block centre. It does not prove line of sight or select a hit face.
- `raycast_target` traces the current camera ray against generated Vanilla 1.21.1 OUTLINE shapes; it returns hit block/state, exact point, face, distance and inside-shape flag, or a complete miss.
- Ray inputs include synchronized position, pose eye height, yaw/pitch, game-mode reach, and both main/offhand item contexts.
- Server item registry IDs are resolved through registry keys before comparing against the pinned Vanilla item table.
- Outline geometry remains separate from navigation collision geometry.
- PR #45 added exact XZ/XYZ position-seeded outline offsets. The Rust implementation preserves Java integer/long wrapping and float intermediate behavior.
- The generated asset contains 87 positional-offset states with four official-server samples each (348 vectors). Rust regression tests compare the formulas against all 348 vectors.
- Generator: `tools/outline-data/generate.py`; extractor: `tools/outline-data/Extract.java`; workflow: `.github/workflows/generate-outline-data.yml`; asset: `rust/nav/data/block_outline_table.json`.
- Pinned Mojang server bundle SHA-1: `59353fb40c36d304f2035d51e7d6e6baa98dc05c`; official mappings SHA-1: `03f8985492bda0afc0898465341eb0acef35f570`.
- Generated inventory: 26,684 states / 1,060 blocks / 706 unique shapes / 1,863 AABBs / 87 offset states / 64 held-item alternate shapes.

## 3. Remaining raycast limitations

The implementation still fails closed rather than guessing for:
- 17 shulker-box variants (102 state IDs) whose outline reads block-entity/world data.
- 7 blocks with a separate non-empty interaction shape (59 state IDs): cauldrons, composter, hopper, and scaffolding variants. Confirm vanilla targeting semantics before changing this guard.
- Four block types with outline boxes outside their own cell: bamboo, lectern, piston head, pitcher crop.
- Fluids (current policy is equivalent to `FluidHandling.NONE`).
- Unloaded cells and unknown state IDs.

Do not remove a guard until the required context is represented in the runtime and parity is proven against the pinned Vanilla 1.21.1 oracle.

## 4. Other-agent / parallel branch preservation

Branches were compared against the post-merge `mc-ai` HEAD. A branch being behind does not mean it should be deleted; preserve divergent work and inspect its commits before any cherry-pick or merge.

### Divergent branches with unique commits
- `feat/mining-break-delta`: 3 commits ahead / 244 behind; changes 2 files. Preserve and inspect the break-progress/delta work before reusing.
- `fix/mining-static-registry-ids`: 3 ahead / 183 behind; changes `rust/src/player/mining.rs`. Preserve the mining registry-ID fix.
- `feat/nav-live-world-executor`: 10 ahead / 168 behind; changes nav-client adapter, executor, tests and workflow.
- `fix/nav-pilot-test-harness`: 7 ahead / 154 behind; overlaps the same nav-client/executor area. Compare with `feat/nav-live-world-executor`; do not merge both blindly.
- `feature/crafter-3x3`: 1 ahead / 291 behind; changes inventory/client/runtime and Vanilla behavior docs.
- `rust/crafter-3x3`: 6 ahead / 291 behind; overlaps the Crafter 3x3 implementation and adds live-server tests. Treat these as related concurrent work; reconcile once, do not duplicate.
- `fix/nav-swim-disabled-arrival`: 1 ahead / 181 behind; small executor change.
- `nav/core`: 2 ahead / 273 behind; includes extensive stale navigation implementation and committed `target/` build artifacts. Do not merge wholesale.
- `nav/physics-verified`: 3 ahead / 283 behind; old navigation/physics implementation. Preserve for evidence, not as a direct merge candidate.
- `test/runtime-mining-context-live`: 3 ahead / 184 behind; live-server tests in `rust/tests/live_server.rs`.
- `qoder/records`: 105 ahead / 859 behind, docs-only divergence. Do not merge wholesale; verified protocol findings are already preserved in `docs/records/PROTOCOL-NOTES.md`.

### Branches with no unique commits relative to current HEAD
The following compared as 0 ahead and behind-only at inspection time: `feat/agent-block-placement`, `feat/agent-block-search`, `feat/agent-block-search-current`, `feat/agent-interaction-tools`, `feat/agent-inventory-tools`, `feat/agent-live-raycast-probe`, `feat/agent-look-at-block`, `feat/agent-look-at-block-current`, `feat/agent-mining-tools`, `feat/agent-outline-raycast`, `feat/agent-terrain-survey`, `feat/agent-terrain-survey-current`, `feat/agent-tool-runtime`, `feat/mining-default-tool-components`, `feat/mining-input-adapter`, `feat/mining-input-adapter-verified*`, `feat/nav-client-world-adapter`, `feat/runtime-mining-context`, `feat/runtime-player-interactions`, `fix/crafter-partial-property-validation`, `fix/nav-climbable-live-settling-final`, `fix/nav-overhanging-colliders-current`, `fix/nav-pilot-authoritative-state-current`, `fix/nav-post-tick-liquid-arrival`, `fix/nav-restore-climbable-latest`, `fix/nav-snow-collision-shapes`, `fix/player-self-velocity-routing`, and the current mining integration branches. Recompare before reviving.
- `qoder/general-session-oqp6b7` is a historical Python/reference branch and is far behind current Rust main.

## 5. Next executable work

1. **Inspect and reconcile preserved mining branches** (`feat/mining-break-delta`, `fix/mining-static-registry-ids`, `test/runtime-mining-context-live`) against current Rust mining code. Do not cherry-pick without checking exact file overlap and live evidence.
2. **Inspect and reconcile Crafter 3x3 work** across `feature/crafter-3x3` and `rust/crafter-3x3`; use the live-server tests and current inventory action reconciliation as the oracle.
3. **Implement world-dependent shulker outlines** only after determining the exact synchronized block-entity representation available from ClientWorld; do not infer open state from block state ID alone.
4. **Resolve interaction-shape semantics** from Vanilla 1.21.1 source before deciding whether these states need a separate targeting shape or can use the extracted outline.
5. **Support out-of-cell outlines** with bounded neighbour-cell coverage and preserve super-cover DDA ordering.
6. Keep observation and action separate until packet timing and server acknowledgement behavior are verified.

## 6. Recovery / merge discipline

1. Inspect current `mc-ai` HEAD, recent commits, open PRs, all relevant branch refs, and Actions at session start.
2. Before writing a file, fetch its current blob SHA. Never overwrite a concurrent update.
3. Compare each divergent branch against current HEAD and inspect its unique commits/files before cherry-picking.
4. Merge each independently completed feature promptly after exact-head CI and required live tests pass.
5. Record commit SHAs, test evidence, remaining limitations, parallel-agent work and the next concrete task here before interruption.

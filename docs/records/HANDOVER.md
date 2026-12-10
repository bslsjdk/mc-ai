# MC-AI handover checkpoint

Updated: 2026-12-10
Implementation baseline: merge commit `c0ca4ac29b20ff47e15dfda5bfa4f7a318c3547b` (PR #43).
Previous implementation baseline: `131ae94719cbe62b9659185e0063deff35aa6929` (main before PR #43).
This document is a recovery anchor, not a substitute for checking the live repository state.

## 1. Current repository state

- Repository: `bslsjdk/mc-ai`
- Active development branch: `mc-ai`
- Primary implementation: Rust, targeting Minecraft Java 1.21.1 / protocol 767.
- Python under `mcagent/` and `dev/probes/` remains a reference/oracle and live-probe surface; new production implementation work belongs on the Rust line.
- PR #43, `feat(nav): add vanilla 1.21.1 block-outline raycasting`, merged at `c0ca4ac29b20ff47e15dfda5bfa4f7a318c3547b`.
- PR #42's pose-aware `look_at_block` was already merged and is preserved.
- PR #41's `Column.climbable` restoration and live-test settling fix was already merged.
- At the last inspection before this record update, there were no open PRs. Re-fetch the PR list when resuming.

## 2. Merged functionality

### Navigation and terrain

- Terrain survey reports loaded/unknown columns, surface information, pits, steps, liquids, hazards, and climbability as a property separate from collision kind.
- Bounded block search returns exact loaded-world coordinates, nearest first.
- Navigation uses pinned 1.21.1 collision shapes and a shared physics/executor model.
- The `Column.climbable` field is present on main after PR #41.

### Camera targeting

- `look_at_block` uses the synchronized player pose and eye-height table to turn the local camera toward a loaded block centre. It does not prove line of sight or select a hit face.
- `raycast_target` is a separate, read-only Agent tool. It traces the current camera ray through the generated Vanilla 1.21.1 OUTLINE shapes and returns the first hit block/state, exact point, face, distance, and inside-shape flag, or a complete miss.
- The ray uses synchronized position, pose eye height, yaw/pitch, mode-specific block reach, and both main/offhand item contexts.
- Server item registry IDs are converted through registry keys to the pinned vanilla item ID table; modded items cannot accidentally match a vanilla held-item special case.
- The raycast sends no movement or interaction packet. It does not mine, place, or click. A later action must independently validate its request and the server remains authoritative.

### Outline data

- Generator: `tools/outline-data/generate.py`
- Vanilla reflection extractor: `tools/outline-data/Extract.java`
- Workflow: `.github/workflows/generate-outline-data.yml`
- Asset: `rust/nav/data/block_outline_table.json`
- Mojang server bundle SHA-1: `59353fb40c36d304f2035d51e7d6e6baa98dc05c`
- Mojang official mappings SHA-1: `03f8985492bda0afc0898465341eb0acef35f570`
- Generated inventory: 26,684 states / 1,060 blocks / 706 unique shapes / 1,863 AABBs / 87 offset states / 64 held-item alternate shapes.
- Outline geometry is deliberately separate from the navigation collision geometry. Do not merge the tables or substitute one for the other.
- The extractor checks registry/state IDs, block names, property combinations, held-item names, and the official bundle's embedded hashes.

## 3. Exact verification evidence

PR #43 head: `6755d90c0b2cadbdc5aff8009784ef751633bccb`.

All five required PR workflows passed on that exact head:
- Agent Tool Runtime: format, Clippy, tests.
- Rust Core: format, tests, lint.
- Navigation Core: format, Clippy, tests.
- Navigation Client Adapter: format, Clippy, tests.
- Live Minecraft 1.21.1 integration: Rust protocol integration and Python reference-client probes.

The merge commit is `c0ca4ac29b20ff47e15dfda5bfa4f7a318c3547b`. After merge, the push-triggered Agent Tool Runtime, Navigation Core, and Navigation Client Adapter workflows also passed on the merge commit. The PR live-server workflow had already passed on the exact PR head; the live workflow is configured for pull requests and Rust-path pushes, not every top-level merge push.

The outline generator succeeded in workflow run `48607067321`, and the generated asset was committed before PR #43.

Never infer that later commits are covered by these results. Check current Actions again after every follow-up change.

## 4. Deliberate limitations — not yet full Vanilla parity

The current runtime fails closed rather than using approximate collision boxes for states with unmodelled outline context:

- 17 shulker-box variants read block-entity/world data while constructing their outline (102 state IDs).
- 7 blocks expose a separate non-empty interaction shape (59 state IDs): cauldrons, composter, hopper, and scaffolding variants.
- 87 states have a positional-offset function. The extractor captures offset metadata, but the raycast runtime currently rejects these states rather than silently ignoring offsets.
- Four block types can produce boxes outside their cell: bamboo, lectern, piston head, and pitcher crop.
- Fluid shapes are excluded (the current raycast policy is equivalent to no fluid handling).
- The current interaction path is a raycast query plus separate action tools; it is not yet a single atomic vanilla-target-and-interact operation.
- No dedicated live-server test currently calls `AgentSession::raycast_target` end-to-end. The raycaster has unit coverage, the Agent helper/tool descriptor tests pass, and the live Rust protocol suite passes, but that is not the same evidence as a direct end-to-end target query.

## 5. Other agents and branch preservation

At the last branch comparison, the following feature branches had `ahead_by=0` against `mc-ai` and were therefore stale ancestors, not sources of additional unmerged work:

- `feat/agent-block-placement`
- `feat/agent-block-search` and `feat/agent-block-search-current`
- `feat/agent-interaction-tools`
- `feat/agent-inventory-tools`
- `feat/agent-look-at-block` (superseded by PR #42)
- `feat/agent-look-at-block-current`
- `feat/agent-mining-tools`
- `feat/agent-terrain-survey` and `feat/agent-terrain-survey-current`
- `feat/agent-tool-runtime`
- `feature/agent-action-reconciliation-api`

Qoder's `qoder/general-session-oqp6b7` was far behind main and remains a historical Python reference/probe line. Qoder's `qoder/records` was a divergent docs-only branch (105 ahead / 811 behind at the comparison); it was not merged wholesale because its old handover describes an obsolete branch workflow. The verified protocol notes from that branch are preserved separately in [PROTOCOL-NOTES.md](PROTOCOL-NOTES.md).

Do not assume these branch states remain current. Compare them again before reviving any agent work.

## 6. Next executable tasks

1. **Add a direct live AgentSession raycast probe.** In an Agent-owned integration-test target, connect to the disposable 1.21.1 server, establish authoritative player pose/inventory, use RCON to place a known full-cube target at a controlled coordinate, orient the player, call `raycast_target`, and assert exact state, face, point, and distance. Add miss and unloaded/unsupported cases where the server setup can make them deterministic. Extend the live workflow to run this Agent integration target.
2. **Implement exact positional offsets.** Keep the state/position lookup bounded and deterministic; compare hit point and face against a live vanilla client or server-side oracle across representative offset blocks before removing the fail-closed guard.
3. **Model world-dependent shulker outlines.** Read the corresponding block-entity data from the synchronized world state and use the same closed/open rules as vanilla. Do not infer open state from the block ID alone.
4. **Model interaction-shape overrides.** Extract and apply the separate interaction shape for the seven affected block families, then verify the chosen hit face against Vanilla 1.21.1 behavior.
5. **Handle out-of-cell outlines** with the required neighbouring-cell coverage and maintain the DDA super-cover guarantees.
6. **Only after those checks**, consider combining raycast output with mining/place/interact tools. Keep observation and action separate until packet timing and server acknowledgement behavior are verified.

## 7. Recovery procedure

1. Read this file, then inspect `mc-ai` HEAD, the latest commits, open PRs, branch refs, and current Actions.
2. Re-open the PR #43 merge commit and current files if any details differ from this checkpoint.
3. Inspect the latest feature branches and their commit comparisons; do not revive stale branches just because they exist.
4. Start with task 1 above. Commit small, compilable increments and merge completed subtasks once their exact-head checks pass.
5. Before ending an interrupted session, update this checkpoint with the new SHA, actual test evidence, remaining blocker, and next command or task.

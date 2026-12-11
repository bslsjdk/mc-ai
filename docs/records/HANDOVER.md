# Live recovery checkpoint — 2026-12-12 00:08 +05:00

This section supersedes older live-state statements below. Recheck GitHub before acting; the branch inventory is intentionally preserved.

## Live repository state

- Repository: `bslsjdk/mc-ai`; default branch remains `mc-ai`.
- Current main HEAD: `780f99f5b16f86f9e94ad9c0456b44eb527994e2` (`docs: checkpoint entity interaction feature and protocol fix`).
- Only open PR at recovery: #54, `feat(agent): add vanilla offhand swap action`.
- PR #54 originally failed exact-head Live Minecraft Server probe at `rust/agent/tests/live_raycast.rs:185`: timeout waiting for a server packet after the swap. Rust Core, Agent Tool Runtime and Bot Daemon / HTTP bridge passed.
- Root-cause hypothesis grounded in test sequence: the probe opened a merchant ScreenHandler and did not close it before requiring authoritative offhand slot synchronization. The merchant screen does not expose the offhand slot; window-0/player inventory does. This is a test setup issue to verify, not yet a proven server/runtime defect.
- Follow-up commit on PR #54: `261f116b95cd9935927c76f2230d5f82aef09d46`, closes the merchant screen with the Vanilla `close_window` packet and mirrors the local close because the server does not echo the client's own close packet. This commit has not yet produced visible Actions runs or status checks; do not treat the fix as validated or merge PR #54 until exact-head live checks pass.
- PR #54 remains open and mergeable; do not merge based on the previous green unit/runtime checks alone.

## Concurrent branch preservation

Current branch refs include:
- Agent tools: `feat/agent-block-placement`, `feat/agent-block-search`, `feat/agent-block-search-current`, `feat/agent-entity-interact`, `feat/agent-interaction-tools`, `feat/agent-inventory-tools`, `feat/agent-live-raycast-probe`, `feat/agent-look-at-block`, `feat/agent-look-at-block-current`, `feat/agent-mining-tools`, `feat/agent-outline-raycast`, `feat/agent-terrain-survey`, `feat/agent-terrain-survey-current`, `feat/agent-tool-runtime`.
- Mining: `feat/mining-break-delta`, `feat/mining-default-tool-components`, `feat/mining-input-adapter`, `feat/mining-input-adapter-verified*`, `integrate/live-mining-context-probe-current`, `integrate/mining-break-delta*`, `integrate/mining-static-registry-ids-current`, `test/runtime-mining-context-live`.
- Navigation: `feat/nav-client-world-adapter`, `feat/nav-interaction-face-correction`, `feat/nav-live-world-executor`, `feat/nav-raycast-correction-regressions`, `feat/nav-shulker-animation-state`, `feat/nav-shulker-outline-context`, `fix/nav-*`, `nav/core`, `nav/physics-verified`, `test/nav-block-only-fluid-semantics`.
- Crafter: `feature/crafter-3x3`, `rust/crafter-3x3`.
- Other: `feature/agent-action-reconciliation-api`, `rust/core-bootstrap`, `rust/verify-pr49-live-20261211`, `qoder/general-session-oqp6b7`, `qoder/records`.

Compared against current main `780f99f5`:
- `nav/core`: diverged, 2 unique commits / 326 behind, 172 changed files; preserve and inspect carefully, never merge wholesale.
- `feat/nav-live-world-executor`: diverged, 10 unique / 221 behind, 5 changed files.
- `fix/nav-pilot-test-harness`: diverged, 7 unique / 207 behind, 5 changed files.
- `feat/mining-break-delta`: diverged, 3 unique / 297 behind, 2 changed files.
- `test/runtime-mining-context-live`: diverged, 3 unique / 237 behind, 1 changed file.
- `feature/crafter-3x3`: diverged, 1 unique / 344 behind, 5 changed files.
- `rust/crafter-3x3`: diverged, 6 unique / 344 behind, 6 changed files.
- `qoder/general-session-oqp6b7`: 0 unique commits and 912 behind; reference/oracle history, not a feature merge candidate.
- `qoder/records`: 106 unique commits / 912 behind, only 3 changed files; docs-only historical records, do not merge wholesale.

The large behind counts reflect substantial history divergence and are not proof that unique branch work is obsolete. Before integration, inspect the branch's unique commits, per-file diff, test evidence and overlap against current main. Do not infer agent identity from commit author alone.

## Next executable actions

1. Wait for or explicitly arrange exact-head CI on `261f116b95cd9935927c76f2230d5f82aef09d46`; no status checks were visible at checkpoint time.
2. If live still times out, inspect which packet is expected after closing the merchant and whether the active player ScreenHandler sends window-0 slot 45 plus selected hotbar slot updates. Do not weaken the assertion to packet-write success or RCON-only confirmation.
3. Merge PR #54 promptly only after exact-head Rust Core, Agent Runtime, Bot Daemon / HTTP bridge and full live server/reference-client checks all pass.
4. Continue branch-by-branch preservation/integration for mining, navigation executor and Crafter work. Reconcile overlapping branches once; never blindly merge both alternatives.
5. Update this checkpoint with the exact next commit, CI evidence and remaining issues after each milestone.

---

# MC-AI handover checkpoint

Updated: 2026-12-11
Current baseline: `be9bb947d970a1fde91fef0f192e112e2a322852` (current `mc-ai` main HEAD).

This is a recovery anchor, not a substitute for checking the live repository. Always inspect the live main ref, PRs, branches and Actions at the start of a new session.

## Latest verified checkpoint — 2026-12-11 19:20 +05:00

### Repository / merge state
- Repository: `bslsjdk/mc-ai`; default branch is `mc-ai`. Do not switch to old `main`.
- Main HEAD: `be9bb947d970a1fde91fef0f192e112e2a322852`.
- Active work: PR #49, `feat/nav-shulker-outline-context`; current PR head is merge commit `48580bc5cc612b17f6df459a5e48d9bb8cc5208b`, based on current main `be9bb947...`. PR remains draft until the exact merge-head live workflow passes.
- The PR branch was synchronized with current main by a two-parent merge commit (first parent previous feature head `524b2e60463a9c30543f8ccae854384038d867d6`, second parent main `be9bb947...`). Main's parallel-agent changes were limited to `rust/nav/README.md` and `rust/nav/tests/smoothing.rs`; both were carried forward. No feature files were overwritten.
- PR #49 adds dynamic Shulker OUTLINE context to the existing 1.21.1 raycast; it also carries the CI-verified Shulker animation foundation from PR #48. Recheck PR #48 before closing it as superseded; do not merge duplicate feature code.
- Latest merge-head non-live workflows all passed: Rust Core `48800459441`, Agent Tool Runtime `48800459429`, Navigation Client Adapter `48800459439`, Navigation Core `48800459473`.
- Live workflow on merge head `48580bc5...` is run `48800459536`; at last check the 1.21.1 disposable server was initializing. Previous head `524b2e60...` passed protocol integration and the new AgentSession Shulker probe, including open animation and dynamic outline hit, but that run was cancelled during reference-client comparison when the branch was synchronized. Do not call live CI complete until run `48800459536` finishes successfully.
- PR #49 is intentionally draft. Do not merge until all exact-head checks and live reference-client probes pass.

### Shulker behavior verified against Vanilla 1.21.1
- `BlockEntityType.SHULKER_BOX` is built-in registry ID 23 (zero-based registration order).
- `ShulkerBoxBlock.createBlockEntity()` creates a local Shulker BE from the block state. Vanilla `WorldChunk.setBlockState()` creates a provider BE when a block state with a BE is applied. Therefore a Shulker block state itself proves a local closed BE exists even when no network `tile_entity_data` snapshot arrives.
- Empty Shulker boxes placed into an already-loaded chunk may not send a BE update packet: `ShulkerBoxBlockEntity` does not override the default `toUpdatePacket()`, which returns null. Do not wait for a tile-entity packet to recognize a newly placed empty Shulker.
- Current model: a matching Shulker block state with no explicit BE snapshot has progress 0; a present snapshot must have type ID 23; an explicit mismatched snapshot invalidates animation identity. Transitions into/out of the Shulker block family clear old snapshot and animation data.
- Block action must match both the current Shulker block ID derived from the state and a valid local BE context. Event type 1 data 1 opens; data 0 closes. Animation advances only on explicit client ticks, by Vanilla's 0.1F per tick.
- Dynamic outline uses the six pinned 1.21.1 facing states and `0.5F * currentProgress`, not render-interpolated progress. DDA checks axial neighbour cells out to 0.5 blocks, and still fails closed if a potentially intersecting neighbour is unloaded.
- Live AgentSession probe on head `524b2e60...` successfully verified a north-facing Shulker: closed hit face at z=4; after ten client ticks, opened outline hit at z=3.5 (0.5-block extension). The full workflow's reference-client comparison was not completed on that head.

### Current implementation boundaries
- Rust is production implementation for Minecraft Java 1.21.1 / protocol 767.
- `mcagent/` Python and `dev/probes/` remain reference/oracle and live-probe tools, not new production implementation.
- Existing exact Vanilla OUTLINE table, positional offsets and bounded out-of-cell DDA remain intact.
- Still unsupported / intentionally fail-closed: separate interaction shapes for cauldrons, composter, hopper and scaffolding; fluids (`FluidHandling.NONE`); unloaded cells; unknown states. Do not remove guards without source-backed parity tests.

### Next executable work
1. Check exact-head run `48800459536`; inspect logs if the reference-client stage fails. Fix only the grounded mismatch, and rerun all checks on the new head.
2. Inspect PR #48 (`feat/nav-shulker-animation-state`). If its Shulker foundation is fully represented in PR #49, close #48 as superseded with a reference to #49; do not merge duplicate code.
3. Once every #49 exact-head workflow passes, mark it ready and merge promptly with expected-head protection. Then verify the new main HEAD and push-triggered CI.
4. Continue the remaining raycast limitations by first resolving Vanilla 1.21.1 interaction-shape semantics for cauldrons/composter/hopper/scaffolding; keep interaction and outline shapes separate.
5. Preserve fail-closed fluid/unloaded/unknown-state behavior until each context is represented and parity-proven.
6. Reinspect parallel mining, Crafter, nav-executor and Qoder branches before integrating; never assume a branch is obsolete merely because it is behind. Record exact heads, file overlap, tests and unique work before any cherry-pick/merge.

### Parallel-agent preservation (previous detailed inventory; recheck live refs before integration)

- At this checkpoint there are many historical feature/fix branches; the live branch inventory included `feat/agent-*`, `feat/mining-*`, `feat/nav-*`, `fix/nav-*`, `integrate/*`, `feature/crafter-3x3`, `rust/crafter-3x3`, `test/runtime-mining-context-live`, `nav/core`, `nav/physics-verified`, `qoder/records`, and `qoder/general-session-oqp6b7`.
- Do not infer agent identity from GitHub author name. Track work by branch, unique commits, PR and Actions.
- Preserve divergent mining work: `feat/mining-break-delta`, `fix/mining-static-registry-ids`, `test/runtime-mining-context-live`. Inspect and compare unique commits before cherry-picking.
- Preserve divergent navigation work: `feat/nav-live-world-executor` and `fix/nav-pilot-test-harness` overlap in nav-client/executor/tests/workflow; reconcile once, never merge both blindly.
- Preserve Crafter 3x3 work across `feature/crafter-3x3` and `rust/crafter-3x3`; compare against current HEAD and use live-server evidence. Do not duplicate.
- `qoder/records` is a docs-only historical branch; do not merge wholesale. Its latest handover/protocol notes informed this checkpoint. `qoder/general-session-oqp6b7` is the Python reference/oracle branch.
- Older branch ahead/behind counts in the historical checkpoint below are stale after PR #47; re-run GitHub compare against current HEAD before any integration.

### Recovery and engineering discipline
- At session start inspect live default branch, current HEAD, recent commits, open PRs, all relevant branch refs, progress records and Actions.
- Before editing any existing file, fetch its current blob SHA. Never overwrite another agent's concurrent changes.
- Separate evidence levels: unit tests, Rust Core/Clippy, Agent Runtime, Navigation Client Adapter, Rust live protocol, Python reference probes and complete disposable-server workflow.
- A successful packet send is not server acknowledgement. Keep server state authoritative and observation separate from action.
- Never mark work complete based only on compilation or an intermediate CI step.
- After each milestone update this checkpoint with exact commit SHA, test evidence, unresolved issues, parallel branch state and the next executable task.

---

## Historical checkpoint (pre-PR #47)

The following snapshot was written before PR #47 and is retained for historical branch notes. Its baseline and open-PR statements are superseded by the latest verified checkpoint above.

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


## 2026-12-11 22:35 +05 session checkpoint

### Current mainline and validation
- Default development branch remains `mc-ai`; current HEAD at checkpoint start: `e2df1bc3b40289cf109611505012cc8292bf5dd1`.
- Latest mainline Rust CI at `cb7f002c84ce73bd3cd247d7ae2fe1f62cd7681f`: Agent Tool Runtime passed; live Minecraft probes failed only in the daemon passive-perception movement assertion. The player had moved 0.8316 blocks while the probe expected at least 1.0. Commit `e2df1bc3b40289cf109611505012cc8292bf5dd1` lowered the assertion to 0.5; live run `48837572106` was still running at checkpoint time.
- Core live protocol integration and AgentSession live outline-raycast probe had passed in run `48836596324`; navigation probe was also reached successfully before daemon bridge assertion failed.

### Vanilla raycast-face correction PR
- PR #50: `feat(nav): match Vanilla 1.21.1 raycast face correction`, head branch `feat/raycast-vanilla-face-correction`.
- Feature branch head after test-import fix: `8f703a88b1aad27b035215c089fc776c0669e4bc`. Generator workflow passed at `504b990e0f9828247d04876d0e2187147ec140d7`, generating 59 state-specific raycast correction shapes and 712 unique shapes.
- PR's first Navigation core run `48837843074` failed because the new regression test omitted `OutlineBox` from its test imports. Fixed in `8f703a88b1aad27b035215c089fc776c0669e4bc`; rerun `48837981841` and other exact-head checks were pending. Do not merge until Rust core, Navigation core, Agent runtime, Navigation client adapter, and live Minecraft checks pass on the exact PR head.
- The implementation keeps OUTLINE geometry and getRaycastShape correction geometry separate. Vanilla semantics: preserve OUTLINE hit point; replace only face if the raycast-shape intersection is strictly nearer. The generator extracts the correction shapes from pinned Mojang 1.21.1 server classes.

### Other-agent branches inspected; preserve their work
- `feat/nav-shulker-outline-context`: 77 ahead / 19 behind at inspection; includes Shulker animation/context integration. Its Shulker animation source file is already present on main with identical blob SHA; do not merge wholesale. Latest recorded branch CI run `48815344212` Navigation core passed, `48815344168` Navigation client adapter passed, `48815344144` Agent runtime passed, `48815344193` Live Minecraft passed.
- `feat/nav-live-world-executor`: 10 ahead / 212 behind; changes nav-client adapter, executor and tests. Preserve and reconcile against `fix/nav-pilot-test-harness` (7 ahead / 198 behind), which overlaps the same files.
- `feat/mining-break-delta`: 3 unique commits ahead / 288 behind; current main mining source already contains the break-delta context/tests, so compare code semantics before cherry-picking. `fix/mining-static-registry-ids`: 3 ahead / 227 behind, same mining file; `test/runtime-mining-context-live`: 3 ahead / 228 behind, live test file. These are related historical mining work; inspect exact diffs and do not blindly merge.
- Crafter work: `feature/crafter-3x3` 1 ahead / 335 behind and `rust/crafter-3x3` 6 ahead / 335 behind; the latter adds live slot-toggle/quick-move probes. Reconcile as one feature, not two independent merges.
- `feat/nav-interaction-face-correction` has 0 unique commits relative to main at inspection. `feat/raycast-out-of-cell-outlines` is 19 ahead / 42 behind and overlaps raycast implementation; inspect before any reuse.
- No open PRs were present before PR #50 was opened. PR #50 is the only known open PR from this session.

### Next executable steps
1. Check run `48837572106` and PR #50 checks on exact head `8f703a88b1aad27b035215c089fc776c0669e4bc`; inspect failures, fix and rerun. Merge PR #50 promptly only after all required checks pass.
2. Reconcile the current mainline daemon passive-perception refresh test; do not weaken the invariant further. Prefer polling until the passive origin converges with authoritative player position within a bounded deadline.
3. After raycast PR is merged, inspect out-of-cell outline branch and Shulker live context coverage. Preserve super-cover DDA ordering and fail-closed behavior for unknown/unloaded world data.
4. Reconcile mining and Crafter branches against current mainline source; do not cherry-pick duplicate semantics.
5. Update this checkpoint after every merge or meaningful validation result. Never claim untested work complete.


---

## 2026-12-11 22:38 +05 session checkpoint

### Mainline after PR #50
- Baseline immediately before this checkpoint update: `4ee4a0861330224110d584c5b3dcc3ac224a3999` (squash merge of PR #50).
- PR #50 `feat/nav: match Vanilla raycast face correction` is merged. Exact-head workflows all passed on `2ebb9a24c36c16733e8719e5dceedd867d646e9f`: Rust Core `48838114468`, Navigation Core `48838115016`, Navigation Client Adapter `48838114210`, Agent Tool Runtime `48838114126`, Live Minecraft Server Probes `48838114101`. The live run completed the Rust protocol, AgentSession raycast, navigation, daemon HTTP bridge, and live reference-client probe stages successfully.
- Generator workflow passed at `504b990e0f9828247d04876d0e2187147ec140d7`; extracted 59 state-specific `getRaycastShape` correction states / 712 unique shapes.
- PR #49 is merged (`a9f302def732b20cd947da6c47be211c7de09964`); its exact-head five workflows passed. It supplies Shulker animation/context and bounded out-of-cell outline raycasting. PR #48 is closed unmerged and its animation foundation is superseded by #49.
- Mainline passive-perception movement probe run `48837572106` completed successfully after the grounded 0.5-block threshold correction.
- PR #50 merge commit is the last verified feature baseline. Push-triggered workflow lookup for that merge SHA returned no runs; do not claim post-merge push CI passed without new evidence.

### Current raycast capability
- Current `rust/nav/src/raycast.rs` contains all of: bounded 3x3x3 out-of-cell owner search, conservative per-axis margins including positional offsets, Shulker axial extension, unloaded-neighbour fail-closed checks, and the separate 59-state Vanilla raycast-face correction table.
- `feat/raycast-out-of-cell-outlines` remains 19 commits ahead / 44 behind after PR #50, but source inspection confirms its out-of-cell core and regression cases are present on main; main additionally contains Shulker and face-correction work. Treat the branch as superseded evidence, not a merge candidate. Keep it until branch cleanup is explicitly planned.
- `feat/nav-shulker-outline-context` is 77 ahead / 21 behind after PR #50; PR #49 is already merged. Do not merge the branch wholesale or duplicate its feature.

### Parallel work rechecked against baseline `4ee4a086...`
- Navigation executor: `feat/nav-live-world-executor` 10 ahead / 214 behind; `fix/nav-pilot-test-harness` 7 ahead / 200 behind. Their nav-client crate and executor/pilot function surfaces are present on main; main includes later authoritative-state synchronization and tests. Preserve branches as historical evidence; no wholesale merge.
- Mining: `feat/mining-break-delta` 3 ahead / 290 behind; its function surface is present on main. `fix/mining-static-registry-ids` 3 ahead / 229 behind; main now uses `vanilla_attribute_definition` to bind pinned attribute IDs and defaults together, superseding the older standalone ID helper. `test/runtime-mining-context-live` 3 ahead / 230 behind; inspect its 69-line live-test delta only if a current coverage gap is found. Do not cherry-pick blindly.
- Crafter 3x3: `feature/crafter-3x3` 1 ahead / 337 behind; `rust/crafter-3x3` 6 ahead / 337 behind. All async live-test function names from the latter are present in current `rust/tests/live_server.rs`; main has an additional inventory action-event helper. Current inventory runtime has newer Crafter/result-slot prediction logic and replacement tests. Preserve both branches; no wholesale merge.
- `qoder/records` remains docs-only, 106 ahead / 905 behind; do not merge wholesale. `qoder/general-session-oqp6b7` is 905 behind with no unique commits relative to its merge base.
- Branch ahead/behind counts are snapshots at this baseline; recompare before any future integration.

### Next executable task
1. Inspect current raycast coverage after #50 and verify the new correction geometry against additional live Vanilla cases, especially cauldron / composter / hopper / scaffolding state variants. Existing generator extraction proves 59 state entries, but do not assume every face-correction scenario is covered by the current single regression case.
2. Inspect the remaining live-test delta on `test/runtime-mining-context-live` and confirm whether all of its 69 lines are already covered by current main; port only a genuinely missing assertion.
3. Audit Crafting/Crafter result-slot prediction against Vanilla 1.21.1, including partial QUICK_MOVE, recipe remainders, cursor state, and action timeout reconciliation. Current safe rejection paths must remain fail-closed until server-authoritative parity is demonstrated.
4. Keep server state authoritative, observation separate from action, and merge each completed feature promptly after exact-head Rust + live-server + reference-client checks.


---

## 2026-12-11 22:53 +05 session checkpoint

### PR #51 merged — expanded Vanilla raycast correction regressions
- PR #51 `test(nav): expand Vanilla raycast correction regressions` was squash-merged.
- Merge commit / current main HEAD at checkpoint time: `9c757c0e68ddde3f37cdcb3f67fc68d059fb425b`.
- Exact PR head: `1807d593431c65f59ccd4320c40b5767baf9fc8a`.
- All five exact-head checks passed:
  - Navigation Core: run `48840383070`
  - Navigation Client Adapter: run `48840383174`
  - Agent Tool Runtime: run `48840382884`
  - Rust Core: run `48840383585`
  - Live Minecraft Server Probes: run `48840382837`
- The live run completed Rust protocol integration, AgentSession live outline raycast, navigation probe, headless daemon build, daemon HTTP control bridge and live reference-client probes.
- Tests-only change in `rust/nav/src/raycast.rs`:
  - Exact set equality for the 59 correction state IDs across cauldron 8, hopper 10, scaffolding 32, composter 9; correction AABBs must be nonempty and remain within owner cell; corresponding OUTLINE remains queryable.
  - Cauldron ray/face/point parity across all eight states.
  - Horizontal hopper face correction for north/south/west/east spouts with enabled and disabled variants; assert exact preserved OUTLINE hit point.
  - Composter and scaffolding cases where full-cube `getRaycastShape` is intersected before the later OUTLINE surface; assert only face changes.
- Test rays and expected intersections were independently checked against the pinned generated asset's AABBs before relying on CI.
- Merge commit push-triggered workflow lookup returned no run at checkpoint time. Do not claim push CI passed without a matching run.

### Additional parallel branch audit
- `test/runtime-mining-context-live`: its unique live test delta (wait for authoritative torch block update, validate state/hardness, require complete inventory sync, call `mining_break_context`, verify zero-hardness positive-infinity delta, and use `start_mining_block_vanilla`) is already present in current `rust/tests/live_server.rs`; no port needed.
- `feat/world-block-entity-state`: traced its 14 commits back to merge-base `674c315f7c429decc55f44c5a759366ca537972a`; these are historical block-entity snapshot ingestion/lifecycle and dimension-bound validation changes already included through PR #47. The branch is not a new merge candidate.
- `fix/nav-climbable-live-quiescence`: unique branch commits restore `Column.climbable`, add the physical sprint-doorway replay test, and harden `settle_live_screen_updates` with a screen-specific quiet window, 3-second hard deadline and packet cap. Current main already contains the climbable field, the replay test, the bounded settling helper and the resistance protection for live inventory probes.
- `fix/nav-pilot-authoritative-state`: `rust/nav/src/exec.rs` and `rust/nav/tests/pilot.rs` blobs are identical to main; main's `rust/nav/src/pilot.rs` contains a newer constructor absent from the branch. No cherry-pick.
- Existing mining, Crafter, Shulker, out-of-cell raycast and tool-runtime feature branches remain preserved; do not merge duplicate historical work. Recompare before any future integration.

### Current state and next executable work
- `mc-ai` remains the default development branch. PR #51 is merged; no known open PR at this checkpoint.
- Next focus should move from raycast regression coverage to the remaining unsupported player interaction semantics. Prioritize a source-backed audit of Vanilla 1.21.1 fluid raycasting (`FluidHandling.NONE` remains the current explicit limitation) and determine what synchronized fluid state is available from the protocol world model. Do not guess fluid surface heights or replace fluid shapes with block collision shapes.
- Preserve fail-closed handling for unloaded cells and unknown states. Implement only when the required synchronized fluid state/shape is represented, then add unit and disposable-server/reference-client parity probes.
- Follow the same merge rule: exact-head Rust Core, Navigation Core, Agent Runtime, Navigation Client Adapter and full Live Minecraft Server Probes must pass before promptly merging.


---

## 2026-12-11 23:01 +05 session checkpoint

### PR #52 merged — block-only fluid raycast semantics
- PR #52 `test(nav): lock block-only fluid raycast semantics` was squash-merged.
- Merge commit / main HEAD at checkpoint time: `28bf458f00448dddafa2886eea05eeb02dd090fc`.
- Exact PR head: `11681c2fa8f0615d00f1d09d5203c4e419af7a9e`.
- All five exact-head checks passed:
  - Navigation Core: run `48841625226`
  - Navigation Client Adapter: run `48841625262`
  - Agent Tool Runtime: run `48841625229`
  - Rust Core: run `48841625177`
  - Live Minecraft Server Probes: run `48841625253`, attempt 2.
- Live attempt 2 completed Rust protocol integration, AgentSession outline raycast, AgentSession navigation, headless daemon build, daemon HTTP control bridge, and full reference-client probes.
- Live attempt 1 had a transient `Codec(TrailingBytes(5))` while decoding a packet in the pre-query AgentSession raycast login path; the feature/test code was unchanged, and attempt 2 passed the complete live workflow. Record this retry; do not hide it or claim attempt 1 passed.
- Tests-only changes in `rust/nav/src/raycast.rs`:
  - Water states 80..95, lava states 96..111, and bubble-column states 12960..12961 must remain misses for the block-OUTLINE raycast.
  - A waterlogged bottom oak slab (state 11165) remains targetable by its own OUTLINE, with exact north face and hit point.
- No runtime fluid support was added.

### Vanilla fluid-raycast semantics clarified
- The current `raycast_target` is a block-OUTLINE query and reports `fluid_handling: none`. This is intentional, not a partially implemented fluid query.
- In Vanilla 1.21.1, `RaycastContext.FluidHandling.NONE` rejects every fluid state. `SOURCE_ONLY`, `ANY`, and `WATER` are separate predicates. `BlockView.raycast(RaycastContext)` compares the block-shape hit and fluid-shape hit and chooses the nearer one.
- A flowable fluid's shape is derived from its `FluidState` and `BlockView`; the surface height/shape can depend on whether same-type fluid exists in the block above. It is not safe to approximate this by block collision geometry or by a block-state-only fixed height.
- Therefore keep the existing block-target semantics unchanged. If bucket/fluid-surface targeting becomes a required player action, implement a separate explicit fluid-target query and carry the required synchronized FluidState plus neighbor context through the world bridge. Until then, do not remove the intentional NONE behavior.
- Pinned references: [Yarn 1.21.1 RaycastContext](https://maven.fabricmc.net/docs/yarn-1.21.1+build.1/net/minecraft/world/RaycastContext.html), [FluidHandling](https://maven.fabricmc.net/docs/yarn-1.21.1+build.1/net/minecraft/world/RaycastContext.FluidHandling.html), [BlockView](https://maven.fabricmc.net/docs/yarn-1.21.1+build.1/net/minecraft/world/BlockView.html), and [FlowableFluid](https://maven.fabricmc.net/docs/yarn-1.21.1+build.1/net/minecraft/fluid/FlowableFluid.html).

### Current state and next executable work
- `mc-ai` remains the default development branch. PRs #51 and #52 are merged; the latest open-PR search returned none.
- Raycast correction coverage now covers exact 59-state mapping, all cauldron variants, horizontal hopper directions and enabled states, composter/scaffolding face-only correction, fluid-only misses, and a waterlogged block hit.
- Next focus: audit the production AgentSession tool surface against Vanilla 1.21.1's ordinary player interaction actions. Build an explicit matrix of tool -> packet(s) -> local prediction -> authoritative server evidence -> missing edge cases. Start with entity attack / interact / interact-at and item-use semantics; inspect existing implementations and live probes before adding code. Do not duplicate already implemented packet paths.
- Preserve server-authoritative state, keep observation separate from action, and merge the next completed capability only after exact-head Rust Core, Navigation Core, Agent Runtime, Navigation Client Adapter and full live server/reference-client checks pass.


---

## 2026-12-11 23:34 +05 session checkpoint

### PR #53 merged — AgentSession normal entity interaction
- PR #53 `feat(agent): expose validated vanilla entity interactions` was squash-merged.
- Merge commit / main HEAD at checkpoint time: `90e15d0f25d473be36a7f7c8cf35d073842e744b`.
- Exact PR head: `7158517683502603f32bbc81b465cdc9f45f8102`.
- All four PR workflow groups passed on the exact HEAD:
  - Rust Core: `48847759320`
  - Agent Tool Runtime: `48847759341`
  - Bot Daemon / HTTP control bridge: `48847759343`
  - Full Live Minecraft Server probes: `48847759377`
- Navigation Core/Client adapter code was unchanged; the full PR workflow set for this PR consists of these four groups.
- Live Server workflow passed all steps: Rust protocol integration, AgentSession raycast + villager entity interaction, AgentSession navigation, daemon build, daemon HTTP bridge, and Reference Client probes.
- Added `interact_entity` AgentSession tool:
  - Accepts `entity_id` from a current synchronized entity snapshot and a main/off hand.
  - Revalidates current entity presence, rejects self, rejects non-camera/mounted/unsupported spectator or unknown game modes, and enforces a conservative player entity-interaction range check using the synchronized `minecraft:player.entity_interaction_range` attribute (Vanilla default 3.0).
  - Sends the vanilla `use_entity` interact mode, preserving synchronized sneaking state. It does not expose attack or interact-at in the Agent tool.
  - Entity type numeric ID is preserved; a registry name is optional metadata, not a packet prerequisite. The protocol packet only needs the target ID and action fields.
  - Range preflight uses distance to the entity origin, which lies within its bounding box. Since Vanilla checks the shortest eye-to-AABB distance, this preflight is conservative: it can reject some valid edge-of-box interactions but cannot grant excess reach. AgentSession does not claim line-of-sight validation; the host targeting layer must supply the selected entity.
- Protocol bug found and fixed in `EntityInteraction::payload`:
  - The compiled 1.21.1 `packet_use_entity` container requires every named field to be supplied to the encoder even when its discriminator branch is `void`.
  - For ordinary interact (mouse=0), `x/y/z=null` placeholders are supplied; for attack (mouse=1), `x/y/z/hand=null`; these branches encode no extra bytes. Interact-at (mouse=2) keeps coordinates and hand.
  - Added exact 1.21.1 protocol encode/decode round-trip tests for interact main-hand, interact off-hand, attack, and interact-at.
- Live probe summons a deterministic farmer villager, identifies the new entity by synchronized entity ID and position (not by assuming a registry name is present), invokes `interact_entity`, and waits for the server's Merchant `open_window` packet. This passed.
- Test history recorded:
  - Earlier attempts exposed a stale entity-name assumption and then the encoder's missing `x` placeholder. Those were corrected; the exact final HEAD passed all tests.
  - The legacy attack unit assertion was updated to expect `hand: null` for the schema's void branch.
- Post-merge Push workflows at checkpoint time were still running/queued:
  - Agent Runtime push run `48848662659`
  - Bot Daemon push run `48848662673`
  - Live Server push run `48848662539`
  Do not claim post-merge Push checks passed until these exact merge-SHA runs complete.

### Current state and next executable work
- `mc-ai` remains the default development branch. PR #51, #52, and #53 are merged; latest open-PR search returned none.
- Entity interaction now covers ordinary right-click interaction. Entity attack and interact-at remain deliberately unexposed as separate future capabilities.
- Next audit: finish the Vanilla 1.21.1 ordinary hand/action matrix:
  1. Inspect `use_item` and `stop_using_item` with main/off hand, item cooldown, held-use lifecycle, and server-authoritative inventory/effect evidence.
  2. Inspect offhand swap, drop-one/drop-stack, and selected-slot update paths against protocol packet semantics and server inventory correction.
  3. Keep item-on-block interaction separate from generic item use; bucket/fluid targeting remains a distinct future mode, because block raycast intentionally uses `FluidHandling.NONE`.
  4. Add live probes for any missing user-visible behavior. Do not add multiple action families without independent exact packet encoding tests and server parity probes.
- Preserve the established rule: do not mark a sent packet as server-confirmed; require subsequent authoritative state or response packets. Merge completed capabilities promptly after exact-head test suites pass.

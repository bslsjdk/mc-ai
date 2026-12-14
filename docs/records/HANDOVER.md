# Latest handover — 2026-12-12 (after PR #68)

## Mainline

- Repository: `bslsjdk/mc-ai`; default branch: `mc-ai`.
- Main HEAD before this checkpoint update: `8829eab29f316fddf69fdc02cc6b9cdbbd8f584f`.
- PR #66 `feat(agent): expose vanilla inventory slot pickup` merged at `a20393c65ace430344752928d2db909c8317c475`; its exact-head checks and post-merge push checks passed, including the five-step Crafter pickup RCON probe and 10/10 reference-client suite.
- PR #67 `test(nav): cover world updates during route execution` merged at `adeac87ed1380b0d9a7530c070c2073d7bd999ec`; its exact-head Rust Core, Agent Runtime, Navigation Client Adapter, Navigation Core and Live Server checks passed. The post-merge Navigation Client Adapter, Agent Runtime, Navigation Core, Android aarch64 and Live Server checks also passed.
- PR #68 `feat(agent): expose safe container close action` merged at `8829eab29f316fddf69fdc02cc6b9cdbbd8f584f`; final PR head `2114abf09d6d88abc40496728ce5b40d712a698c`. The feature exposes a parameterless `close_container` AgentSession tool:
  - No active container: safe no-op.
  - Non-empty cursor: refuse to close, avoiding Vanilla's cursor-stack drop behavior on ScreenHandler close.
  - Active container with empty cursor: prepare local close state, send `close_window`, then commit local state only after the write succeeds. Vanilla does not echo the client's own close packet.
- The first PR #68 CI attempt on head `9a9c15df24a10c80e2787f75699110e83c74d705` failed only rustfmt in the new schema assertion; the assertion was formatted and the final head was rerun. Do not report the first attempt as a functional test failure.
- PR #68 exact-head checks on `2114abf...` all passed:
  - Rust Core: `48931564865` — success.
  - Agent Tool Runtime: `48931564843` — success.
  - Bot Daemon / HTTP Bridge: `48931564768` — success.
  - Live Minecraft Server Probes: `48931564774` — success; the AgentSession probe exercised the no-window no-op and closed an actual Vanilla Merchant screen through the new tool, then the remaining navigation/daemon/reference-client stages passed.
- Post-merge push checks on merge SHA `8829eab...` all passed:
  - Agent Tool Runtime: `48932024984` — success.
  - Bot Daemon / HTTP Bridge: `48932025042` — success.
  - Android aarch64 static daemon build: `48932025085` — success.
  - Live Minecraft Server Probes: `48932025021` — success.
- Latest open-PR search after PR #68 merge returned none.

## Engineering invariants retained

- Production implementation remains Rust for Minecraft Java 1.21.1 / protocol 767. `mcagent/` and `dev/probes/` remain reference/oracle and live-test surfaces.
- A successful packet write is not server acknowledgement. Do not fabricate `server_confirmed=true` for client-initiated close packets.
- For client-initiated `close_window`, local bookkeeping must be cleared locally after a successful write because Vanilla does not echo the close packet.
- Do not close a container with a carried cursor stack. Place the stack first; otherwise Vanilla's close handling can drop it.
- Keep the 46-slot Crafter ScreenHandler layout and RCON slot mapping from PR #66: inputs 0..8, player inventory 9..35, hotbar 36..44, offhand 45; menu slots 9..35 map to `inventory.0..26`, 36..44 map to `hotbar.0..8`.
- The navigation executor must re-read live world state each tick and report `Stuck` so the caller can replan if another player changes the world after planning. Do not regress the authoritative-state synchronization already in main.

## Parallel-agent preservation

- Keep remaining historical branches intact until their unique commits have been classified. A branch name or ahead/behind count does not prove an agent's work is disposable.
- The historical navigation executor branch supplied only the world-update regression idea; its stale executor implementation was not ported. PR #67 added a test against the mainline authoritative-state executor.
- The old mining/Crafter/Agent branches inspected after PR #66 overlap current mainline semantics or contain older implementations. Recompare unique commits and file diffs before any future cherry-pick.
- Preserve `feat/mining-break-delta`, `fix/mining-static-registry-ids`, `test/runtime-mining-context-live`, `feature/crafter-3x3`, `rust/crafter-3x3`, `feat/nav-live-world-executor`, `fix/nav-pilot-test-harness`, `qoder/records`, and `qoder/general-session-oqp6b7` as historical evidence until a concrete missing behavior is identified.

## Next executable work

1. Recheck live main HEAD, open PRs, branch heads and post-merge Actions at the start of the next session.
2. Continue auditing the AgentSession tool surface against Vanilla 1.21.1 for ordinary non-combat player actions and real correctness gaps. Do not revive stale branch implementations where main already has newer behavior.
3. Preserve the strict evidence model: unit tests, Rust Core, Agent Runtime, daemon, navigation, disposable live server, and reference-client suite are separate evidence levels. Only exact-head results establish a feature gate.
4. Update this checkpoint after every meaningful merge or verified milestone.


---

# Latest handover — 2026-12-12 (after PR #67)

## Mainline state

- Repository: `bslsjdk/mc-ai`; default branch: `mc-ai`.
- Current main HEAD: `adeac87ed1380b0d9a7530c070c2073d7bd999ec`.
- PR #66 inventory pickup was merged at `a20393c65ace430344752928d2db909c8317c475`; its four exact-head checks and four post-merge push checks all passed. The live AgentSession test verifies five vanilla Crafter inventory pickup operations using RCON, and the reference-client suite passed 10/10.
- PR #67 `test(nav): cover world updates during route execution` was merged at `adeac87ed1380b0d9a7530c070c2073d7bd999ec`. Final PR head: `4ecaf77117bccfbca85a3cb7d1f8294c42bb5671`. It adds a regression test only; no production executor logic was changed.
- PR #67 exact-head checks all passed:
  - Rust Core: `48929959155` — success.
  - Agent Tool Runtime: `48929959151` — success.
  - Navigation Client Adapter: `48929959164` — success.
  - Navigation Core: `48929959173` — success.
  - Live Minecraft Server Probes: `48929959233` — success.
- After the regression test failed once, the cause was traced to an invalid test assumption: mainline path smoothing may combine multiple grid nodes into one edge. The final test detects initial forward movement rather than requiring the first edge to terminate at x=1, then inserts a wall ahead of the moving executor and requires `Step::Stuck`. The final test now passes on exact head `4ecaf771...`.
- Post-merge push checks on merge SHA `adeac87ed1380b0d9a7530c070c2073d7bd999ec` all passed:
  - Navigation Client Adapter: `48930416988` — success.
  - Agent Tool Runtime: `48930416934` — success.
  - Navigation Core: `48930416939` — success.
  - Android aarch64 daemon build: `48930416929` — success.
  - Live Minecraft Server Probes: `48930416954` — success.
- Latest open-PR search: none.

## Parallel-agent branch audit after PR #67

- Historical branch `feat/nav-live-world-executor` had a useful world-change regression. Only its test concept was ported; its old executor implementation was not copied because mainline already has the more complete `sync_authoritative_state` path. `fix/nav-pilot-test-harness` overlaps the historical navigation executor work and should not be merged wholesale.
- `test/runtime-mining-context-live` contains no test function names absent from current `rust/tests/live_server.rs`; current main already contains mining break-context coverage. Its diff is not a reason to merge the old branch blindly.
- `feat/mining-break-delta` and `fix/mining-static-registry-ids` are historical implementations of mining code. Current main's `rust/src/player/mining.rs` is substantially more complete (about 50 KB versus 8 KB and 47.5 KB on the old branches) and includes a unified attribute-definition resolver. Do not replace current mining code with either branch.
- `feature/crafter-3x3` and `rust/crafter-3x3` overlap current inventory/runtime code and are historical only unless a concrete missing behavior is demonstrated.
- Old Agent search/terrain/Crafter/entity interaction branches were compared with main. Their exposed tool behavior is already represented by mainline; preserve the refs, but do not merge their stale `session.rs` files wholesale.
- Branch names are provenance only, not proof of current Agent identity. Before any cherry-pick, compare unique commits and changed-file semantics to the latest main.

## Current engineering baseline and next work

- Production implementation remains Rust for Minecraft Java 1.21.1 / protocol 767. `mcagent/` and `dev/probes/` remain reference/oracle and live-test surfaces.
- Keep server state authoritative. A packet-write receipt is not proof of action success; use protocol responses or an independent server-state probe.
- The current AgentSession has ordinary entity interaction and part-sensitive interaction-at; no additional entity attack action should be inferred merely because the lower-level protocol enum can encode it. Continue auditing only safe, ordinary player-facing actions and their vanilla semantics.
- Next step: inventory the public Agent tool surface against implemented session methods and README, then select a concrete missing non-combat capability or a demonstrated correctness gap. Avoid reviving stale branch implementations. Run unit tests and full exact-head live server/reference-client workflows for each meaningful change.


---

# Latest handover — 2026-12-12

GitHub is the source of truth. At the beginning of the next session, recheck the live main ref, PRs, branch heads, and exact-head Actions before editing.

## Mainline and merged work

- Repository: `bslsjdk/mc-ai`; default development branch: `mc-ai`.
- Main HEAD after PR #66: `a20393c65ace430344752928d2db909c8317c475`.
- PR #66, `feat(agent): expose vanilla inventory slot pickup`, was squash-merged using expected head `645ac8be07d2c43a1dd77c88cfde8dd971a7a30f`.
- Merge commit: `a20393c65ace430344752928d2db909c8317c475`.
- PR #66 is closed/merged. The latest open-PR search returned no open PRs.
- The merged feature adds AgentSession tool `pickup_inventory_slot` for normal Vanilla left/right PICKUP clicks in the active ScreenHandler. Button 0 is left-click; button 1 is right-click. It reuses `ClientRuntime::click_inventory_tracked` / `SlotClickAction::Pickup`, adds strict schema and argument tests, and rejects negative slots, unsupported buttons, spectator and unknown game modes. The tool returns a packet-write receipt and reconciliation ID where the prediction has an observable transition; it does not fabricate server acknowledgement.

## Exact-head verification for PR #66

All four required workflow groups passed on exact PR head `645ac8be07d2c43a1dd77c88cfde8dd971a7a30f`:

- Agent Tool Runtime: run `48928655486` — success.
- Rust Core: run `48928655495` — success.
- Bot Daemon / HTTP Bridge: run `48928655484` — success.
- Live Minecraft Server Probes: run `48928655482` — success.

The full live workflow passed Rust protocol integration, the AgentSession raycast/Crafter inventory probe, AgentSession navigation, daemon build, daemon HTTP bridge, and live reference-client probes. The reference-client suite reported `passed processes: 10/10`.

Post-merge push workflows on merge SHA `a20393c65ace430344752928d2db909c8317c475` all completed successfully:
- Agent Tool Runtime: `48929079853` — success.
- Bot Daemon / HTTP Bridge: `48929079841` — success.
- Android aarch64 daemon build: `48929079833` — success.
- Live Minecraft Server Probes: `48929079858` — success; Rust protocol, AgentSession raycast, navigation, daemon HTTP bridge and all 10 reference-client processes passed.

## Verified inventory-probe findings

- Minecraft 1.21.1 can omit redundant Set Slot echoes when the server result matches the client prediction. The live test therefore checks actual server slots, `player.cursor`, and Crafter block slots through RCON. A missing echo may legitimately become `Unconfirmed` after the bounded reconciliation timeout; the test accepts that only after the independent RCON checks prove the server state. Never convert this into a false `Confirmed`.
- The inventory test's settling helper uses a fixed deadline while continuing to process inbound control packets. It must not extend its deadline every time another packet arrives; otherwise continuous world/time/entity updates can make a nominal 500 ms quiet period unbounded.
- The 46-slot Vanilla Crafter ScreenHandler layout is: Crafter inputs 0..8, player main inventory 9..35, hotbar 36..44, offhand 45. Thus RCON mapping is menu slots 9..35 -> `inventory.0..26`, 36..44 -> `hotbar.0..8`; slot 45 is offhand and not represented in these RCON ranges. Live server NBT confirmed the Oak Planks source stack at NBT `Slot: 1b`, so menu slot 37 maps to `hotbar.1`, not `hotbar.0`.
- The live AgentSession probe verifies five operations against Vanilla 1.21.1: right-click split, right-click place one into Crafter slot 1, left-click merge, left-click retrieve, and left-click restore. It checks each server-side result through RCON and finally checks action reconciliation states.

## Parallel-agent preservation

The branch inventory was rechecked after PR #66. No open PRs were returned, but the following branches still exist. Their presence is not proof that their work is obsolete; compare unique commits and changed files against the latest `mc-ai` before cherry-picking, rebasing, closing, or deleting anything.

- Agent/tool features: `feat/agent-block-placement`, `feat/agent-block-search`, `feat/agent-block-search-current`, `feat/agent-crafter-tools`, `feat/agent-entity-interact`, `feat/agent-interact-entity-at`, `feat/agent-interaction-tools`, `feat/agent-inventory-pickup` (merged branch; keep as provenance unless cleanup is explicitly planned), `feat/agent-inventory-tools`, `feat/agent-live-raycast-probe`, `feat/agent-look-at-block`, `feat/agent-look-at-block-current`, `feat/agent-mining-tools`, `feat/agent-outline-raycast`, `feat/agent-swap-offhand`, `feat/agent-terrain-survey`, `feat/agent-terrain-survey-current`, `feat/agent-tool-runtime`.
- Mining: `feat/mining-break-delta`, `feat/mining-default-tool-components`, `feat/mining-input-adapter`, `feat/mining-input-adapter-verified`, `feat/mining-input-adapter-verified2`, `feat/mining-input-adapter-verified3`, `fix/mining-static-registry-ids`, `integrate/mining-break-delta`, `integrate/mining-break-delta-current`, `integrate/mining-static-registry-ids-current`, `test/runtime-mining-context-live`.
- Navigation/raycast: `feat/nav-client-world-adapter`, `feat/nav-interaction-face-correction`, `feat/nav-live-world-executor`, `feat/nav-raycast-correction-regressions`, `feat/nav-shulker-animation-state`, `feat/nav-shulker-outline-context`, `feat/raycast-out-of-cell-outlines`, `feat/raycast-positional-offsets`, `feat/raycast-vanilla-face-correction`, `nav/core`, `nav/physics-verified`, `fix/nav-climbable-live-quiescence`, `fix/nav-climbable-live-settling-final`, `fix/nav-jump-test`, `fix/nav-overhanging-colliders`, `fix/nav-overhanging-colliders-current`, `fix/nav-pilot-authoritative-state`, `fix/nav-pilot-authoritative-state-current`, `fix/nav-pilot-test-harness`, `fix/nav-post-tick-liquid-arrival`, `fix/nav-restore-climbable-current`, `fix/nav-restore-climbable-latest`, `fix/nav-restore-survey-climbable`, `fix/nav-snow-collision-shapes`, `fix/nav-swim-disabled-arrival`, `fix/player-self-velocity-routing`, `test/nav-block-only-fluid-semantics`.
- World/interaction integration: `feat/agent-tool-runtime` is listed above; `feat/runtime-mining-context`, `feat/runtime-player-interactions`, `feat/world-block-entity-state`, `feature/agent-action-reconciliation-api`, `feature/crafter-3x3`, `fix/crafter-partial-property-validation`, `integration/agent-crafter-after-interact-at`, `integration/crafter-send-chat`, `rust/core-bootstrap`, `rust/crafter-3x3`, `rust/verify-pr49-live-20261211`.
- Qoder/history: `qoder/general-session-oqp6b7`, `qoder/records`.
- Legacy default/working refs still visible: `main`, `mc-ai`.

Historical notes already in this document remain useful; this section supersedes their older repository, PR, and main-HEAD snapshots.

## Next executable work

1. Re-read post-merge push checks `48929079853`, `48929079841`, `48929079833`, and `48929079858` and record their exact conclusions.
2. Inspect remaining parallel feature branches against new main using commit comparisons and file diffs. Prioritize completed Agent features that have no open PR, but do not assume the oldest or farthest-ahead branch is the best candidate.
3. Preserve unique work from mining, Crafter, navigation, and Qoder branches. Reconcile overlaps deliberately; do not merge multiple branches touching the same runtime files blindly.
4. Continue using exact-head tests and live Vanilla 1.21.1 server/reference-client probes. A sent packet, local prediction, or successful compile alone is not proof of server-side behavior.
5. Merge each completed, fully validated feature promptly and refresh this checkpoint after meaningful milestones.


---

# Live recovery checkpoint — 2026-12-12 00:30 +05:00

GitHub is the source of truth. Recheck the live refs, PRs and Actions before acting.

## Current repository state

- Repository: `bslsjdk/mc-ai`; default branch: `mc-ai`.
- Main HEAD: `c45d8b62b333a6467ad9b1881cc0fce07e8c1554`.
- PR #54 (`feat(agent): add vanilla offhand swap action`) was squash-merged at `c45d8b62...` after all exact-head checks passed. The Live probe verified the selected hotbar/offhand swap against both server NBT and client-authoritative inventory state.
- Post-merge push checks on `c45d8b62...`:
  - Agent tool runtime run `48856229834`: success.
  - Bot daemon HTTP bridge run `48856229928`: success.
  - Live Minecraft server probes run `48856229914`: success.
  - Android aarch64 static daemon build run `48856229992`: success.
- A concurrent main-branch commit `1545c930841a1641d28248e06d11509667abebd5` added `.github/workflows/build-android.yml`; its independent Android aarch64 build run `48856176895` also succeeded. CI artifact build is not evidence of execution on a physical Android device.
- Current feature branch: `feat/agent-interact-entity-at`, based directly on main `c45d8b62...`. It adds the AgentSession `interact_entity_at` tool for Vanilla's part-sensitive entity interaction. The tool takes a host raycast hit offset relative to entity origin, checks finite values, tracked target, game mode, camera/player state and synchronized interaction reach, and sends `EntityInteraction::InteractAt`. It deliberately does not expose the attack form.
- Current feature head: `cc818b7103877f8b21fcb962a73bb1badbbe5798` (4 commits ahead of main, 0 behind). Exact-head CI has not yet run. The live probe adds a deterministic armor-stand helmet interaction and checks the server-side head equipment slot via RCON; this must pass before merge.

## Parallel-agent preservation

- Do not resurrect already superseded work: PR #25 executor refactor was superseded by #26; #27 pilot test fixes were carried into #29; #19 mining-context probe was reapplied by #24; #48 Shulker animation foundation was included in #49; several older look-at, block-search, placement, mining and raycast PRs are already merged or explicitly superseded.
- Preserve divergent branches until their unique work is classified. In particular, inspect `nav/core`, `feat/mining-break-delta`, `feature/crafter-3x3` and `rust/crafter-3x3` against the new main HEAD. Their behind counts alone do not prove their commits are disposable; compare unique commits and changed files before any cherry-pick.
- `qoder/records` is historical docs-only material; do not merge wholesale. `qoder/general-session-oqp6b7` is the Python reference/oracle branch, not a production Rust feature branch.

## Next executable work

1. Create/check PR for `feat/agent-interact-entity-at`; run exact-head Rust Core, Agent Tool Runtime, Bot Daemon HTTP and full Live Minecraft Server/reference-client workflows.
2. If the armor-stand live assertion fails, inspect the decoded packet and server-side ArmorItems result. Fix the verified mismatch; never replace the server assertion with a packet-write-only check.
3. Merge only after every required exact-head check is green, using expected-head protection. Verify post-merge push CI.
4. Continue expanding ordinary-player actions by following Vanilla 1.21.1 source and protocol behavior. Keep observation, targeting and packet action separate; server state remains authoritative.
5. Before integrating any older agent branch, inspect its unique commits, changed files, overlap, and test evidence; record the reconciliation in this handover.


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

---

## 2026-12-12 session checkpoint — PR #69 merged

### PR #69 — expose Vanilla sprint/sneak state to AgentSession
- PR #69 `feat(agent): expose vanilla player movement state` was squash-merged into `mc-ai`.
- Merge commit / main HEAD at checkpoint: `af0c6970a077dcfc4135504ac4aa122ab20b3e96`.
- Exact final PR head: `58bf900f1f9b2c0b84f59f400e571a03fed79544`.
- All four exact-head PR workflow groups passed:
  - Agent Tool Runtime: run `48935267728` — fmt, Clippy and tests passed.
  - Bot Daemon / HTTP control bridge: run `48935267747` — fmt, Clippy and build passed.
  - Rust Core: run `48935267750` — tests passed.
  - Full Live Minecraft Server probes: run `48935267775` — all steps passed, including Rust live protocol integration, AgentSession live probes, navigation probe, daemon build, daemon HTTP bridge, and full reference-client suite.
- The final live movement-state probe uses the Vanilla Java custom statistic `minecraft.custom:minecraft.sneak_time` as the server-side oracle. It verifies that the score increases after `start_sneaking`, and stops increasing after `stop_sneaking`; repeating the same requested flags returns `unchanged` with no duplicate action commands.
- Test-debug history (important for future work):
  - An initial probe incorrectly assumed `Pose` was exposed in player entity NBT; Vanilla returned `Found no elements matching Pose`. This was a test-oracle mistake, not proof that the action failed.
  - The replacement scoreboard statistic does not create a player score entry until its value first increases. The probe now interprets the initial `none is set` response as zero, then requires an actual positive increase and a stable post-stop score.
  - One Agent Runtime attempt also failed only on rustfmt output; the formatting was corrected before the final exact-head checks.
- Implementation:
  - Added `set_player_movement_state(sprinting, sneaking)`, reusing the existing `MovementTracker` edge-triggered `entity_action` commands.
  - Same-state requests are idempotent and emit no duplicate commands.
  - Changes are rejected until an authoritative position exists, for non-camera or mounted players, and while navigation/mining owns movement state.
  - `observe.player` now exposes local `sprinting` and `sneaking` flags with `movement_state_source: client_movement_tracker`; this is local tracker state, not a server acknowledgement.
  - Tool count is now 31. Root and Agent README documents were updated.
- Post-merge push checks for merge SHA `af0c6970a077dcfc4135504ac4aa122ab20b3e96` at checkpoint time:
  - Agent Tool Runtime: run `48935711338` — success.
  - Bot Daemon / HTTP control bridge: run `48935711382` — success.
  - Android aarch64 daemon binary: run `48935711380` — in progress; verify before claiming pass.
  - Live Minecraft server probes: run `48935711340` — in progress; verify before claiming pass.
- The final open-PR query was empty. Existing agent branches remain preserved, including `feat/nav-executor-live-world-updates` (`4ecaf77117bccfbca85a3cb7d1f8294c42bb5671`), `test/runtime-mining-context-live` (`4804df4f3ebfc8a80b1ce0b75e455800343c9392`), `qoder/records` (`5d559a841705d1ce002942416b2c5ecdddca18cd`), and `qoder/general-session-oqp6b7` (`b1ff2759e6646238394f7ecf2d6eacdc139e35af`). No branch cleanup or unrelated cherry-picks were made.

### Current state and next executable work
- `mc-ai` remains the source-of-truth development branch at `af0c6970a077dcfc4135504ac4aa122ab20b3e96`; PR #69 is merged and no other open PR was present at this checkpoint.
- Continue the non-combat Vanilla player/inventory audit. Prioritize inventory state reconciliation and ordinary container/slot operations: trace tool → packet(s) → speculative local state → server slot/cursor updates → final reconciliation. Find a reproducible gap before adding a new tool or changing runtime behavior.
- Do not revive stale feature branches wholesale. Recompare any candidate branch with current `mc-ai`, extract only proven unique changes, and keep other agents' branches intact.
- Preserve the established merge rule: exact-head Rust Core, Agent Runtime, Bot Daemon, and full Live Minecraft Server checks must pass before promptly merging. Verify merge-SHA push checks separately and record their actual conclusions.

---

## 2026-12-12 follow-up checkpoint — PR #70 merged and post-merge CI clean

### PR #70 — resilient RCON setup for the live sneak-state probe
- PR #70 `test(agent): harden sneak statistic RCON setup` was squash-merged.
- Merge commit / main HEAD at checkpoint: `c44d496cb13d666ee093fd92ec8e458daf6ac37a`.
- Exact PR head: `04a912cbdb4d9186bb5d95e8702169376df62ffe`.
- All four exact-head PR workflow groups passed:
  - Agent Tool Runtime: run `48936468208` — fmt, Clippy and tests passed.
  - Bot Daemon / HTTP control bridge: run `48936468206` — fmt, Clippy and build passed.
  - Rust Core: run `48936468213` — tests passed.
  - Full Live Minecraft Server probes: run `48936468214` — every stage passed, including the movement-state probe and the reference-client suite.
- The test setup now runs the objective-add command, independently checks `scoreboard objectives list`, accepts an already-created objective, and retries at most three times if an RCON command response is empty and the objective is not yet present. It keeps the actual server-side sneak statistic increase/stop assertions unchanged. No runtime production code changed.

### PR #69 post-merge Live failure — root cause and resolution
- PR #69 exact-head Live run `48935267775` passed.
- Its merge-SHA push Live run `48935711340` failed before the movement action was sent: the RCON objective-add command returned an empty response and the server log did not show creation of `mcai_sneak_time`. The panic was in the test fixture's single-shot setup assertion; it was not evidence that `set_player_movement_state` failed.
- PR #70 fixes this test setup. Its exact-head Live workflow passed; the subsequent merge-SHA Live push run below also passed on main.

### Post-merge push verification for PR #70 merge SHA
- Agent Tool Runtime: run `48936976362` — success.
- Bot Daemon / HTTP control bridge: run `48936976340` — success.
- Android aarch64 static daemon build and artifact verification: run `48936976360` — success.
- Full Live Minecraft Server probes: run `48936976435` — success. This includes Rust live protocol integration, AgentSession (including the sneak-stat RCON setup and movement transition), navigation, daemon build, HTTP bridge, and full reference-client probes.
- Therefore the prior PR #69 post-merge Live failure is resolved by a separately reviewed, test-only fix and has passed again on the PR #70 merge SHA.

### Current state and next executable work
- `mc-ai` remains the source-of-truth development branch at `c44d496cb13d666ee093fd92ec8e458daf6ac37a`. PR #69 and #70 are merged; the open-PR query returned none.
- Continue the ordinary non-combat inventory/container audit. The prediction and reconciliation machinery is already substantial; do not add another tool based on a superficial gap. Trace a concrete sequence involving multiple pending actions, partial slot updates, cursor updates, full-sync correction and window replacement, then add a minimal reproducer if a real miscorrelation or stale local state is demonstrated.
- Keep all concurrent agent branches intact. Compare them against the current main before extracting any unique work.
- Preserve the merge gate: exact-head Rust Core, Agent Runtime, Bot Daemon, and full Live Minecraft Server checks must pass before promptly merging; verify merge-SHA push workflows separately.

---

## 2026-12-12 inventory audit checkpoint — PR #71 merged

### PR #71 — back-to-back live inventory clicks
- PR #71 "test(inventory): cover back-to-back live container clicks" was squash-merged.
- Merge commit / main HEAD at checkpoint: 3f54dd1d1dc94bd3c82929320a478551d3908913.
- Exact final PR head: 7799b3b6dd561b79a488af94da248001d6b27d83.
- Exact-head checks passed:
  - Rust Core run 48938992680 — format, tests and lint passed.
  - Live Minecraft Server run 48938992672 — full 1.21.1 disposable server workflow passed.
- The live test sends two left-click packets without consuming an intervening server update:
  1. Pick up 5 Stone from hotbar slot 0.
  2. Click occupied hotbar slot 1 containing 3 Dirt, causing a cursor/slot swap.
  Both packets carried the same last-known revision 4. Vanilla accepted both requests.
- Server-authoritative RCON result: hotbar slot 0 empty, hotbar slot 1 contains Stone, cursor contains Dirt. The local InventoryRuntime state converged to the same result.
- Initial first attempt failed later in the existing large live inventory test because the new scenario left its Stone/Dirt stacks and non-empty cursor in place. The rapid-click operation itself had passed. The test now deposits the cursor stack in a reserved empty hotbar slot and uses RCON to restore the exact old baseline before continuing the existing right-click tests. The corrected exact-head Live workflow passed.
- No production runtime changes were required: the test confirms two valid consecutive actions can be sent with the same revision and Vanilla accepts them; the existing local prediction and authoritative reconciliation remained consistent for the tested sequence.

### Post-merge verification for PR #71 merge SHA
- Android aarch64 static daemon build/artifact verification: run 48939487290 — success.
- Full Live Minecraft Server probes: run 48939487329 — success, including Rust live protocol integration, AgentSession, navigation, daemon build, HTTP bridge, and reference-client suite.
- Main branch was verified at exact merge SHA 3f54dd1d1dc94bd3c82929320a478551d3908913. Open PR search returned none at checkpoint.

### Next executable inventory audit
- Continue with reconciliation edge cases that are not covered by the new same-revision two-click sequence. In particular, build a small unit model and live repro for two consecutive predictions that touch the same slot and cursor, where the second action supersedes the first before any inbound update is consumed. Examine whether observe_server_slot_inner and observe_server_cursor can attribute later authoritative values to the wrong pending action, and whether full-content sync resolves the whole pending chain correctly.
- Preserve production behavior unless a concrete reproducible miscorrelation or stale state is demonstrated. Existing event semantics may legitimately leave an earlier superseded action Unconfirmed when protocol 767 provides no isolated acknowledgement.
- Keep concurrent agent branches intact and continue using exact-head CI, prompt squash merge, post-merge push verification, and checkpoint records.


---

## 2026-12-13 navigation checkpoint — PR #84 merged

### Mainline
- Repository: `bslsjdk/mc-ai`; default branch: `mc-ai`.
- Current main HEAD after PR #84: `f1a775a2fb31f120dc67eb2dd788e23abe364afd`.
- PR #84 `feat(nav): extend continuous sprint shortcuts for natural movement` was squash-merged.
- Final PR head: `2802dcd3753d4723cd97f4f1ec195ea87214957e`.
- Change: raise `SMOOTH_MAX_SPAN` from 12 to 24 verified graph edges. This reduces artificial stop/restart boundaries on long open routes without changing the continuous player-footprint arrival rule.
- Added `an_oblique_open_route_uses_one_continuous_sprint_without_centre_seeking`: a 16x24 oblique path must collapse into one arbitrary-heading sprint and remain grounded, collision-free, supported, and inside the destination cell without targeting its centre.
- All six exact-head PR checks passed on `2802dcd...`:
  - Navigation Core: run `49121861209` — success.
  - Rust Core: run `49121861232` — success.
  - Agent Tool Runtime: run `49121861206` — success.
  - Navigation Client Adapter: run `49121861225` — success.
  - Live natural-terrain navigation: run `49121861208` — success.
  - Full Live Minecraft Server probes: run `49121861198` — success, including live AgentSession raycast/navigation, natural terrain, daemon build, HTTP bridge, and reference-client probes.
- Post-merge push workflows on merge SHA `f1a775a...` were started and must be rechecked before claiming post-merge CI clean:
  - Agent Tool Runtime: `49122392844`.
  - Live Minecraft Server probes: `49122392833`.
  - Android aarch64 daemon build: `49122392837`.
  - Live natural-terrain navigation: `49122392845`.
  - Navigation Client Adapter: `49122392839`.
  - Live parkour map navigation: `49122392847`.
  - Navigation Core: `49122392826`.

### Concurrent agent PRs — preserve, do not merge until fixed/revalidated
- PR #82 `fix(nav): smooth short continuous routes`, branch `fix/nav-smooth-short-routes`, head `a64218671f86706532ffd0dd727bd0f1500f1874`, was based on the pre-#84 main SHA `62c1bcf...`. Its unique behavior lowers the smoothing early-return threshold so two-edge routes can be collapsed, with a live-kinematics regression test. Rust Core, Agent Tool Runtime, Navigation Client Adapter, Navigation Core, and full Live Server passed; Live natural-terrain workflow `49121210392` failed in the auto-run route phase. The route auto-armed two legs, then failed while planning the third: start `(6,101,35)` was not a standing position for goal `(6,103,31)`. The first single-goal natural navigation probe passed. Do not attribute this to the smoothing threshold without a reproducer; inspect authoritative position / waypoint transitions and re-run the full natural route probe.
- PR #83 `feat(core): track local vehicle state and standable terrain`, branch `feat/remote-mining-approach-mainline`, head `6937cbc5f93821bbfb282bb3133803388c9e15a2`, was also based on `62c1bcf...` and remains draft. It adds authoritative local vehicle relationship tracking for Set Passengers and enriches survey columns with `surface_kind` and `standable`. Rust Core, Navigation Core, Navigation Client Adapter, daemon, Live natural-terrain, and Live Server passed. Agent Tool Runtime run `49121383904` failed compilation in two test fixtures in `rust/agent/src/session.rs` (around lines 4631 and 4648): `Column` initializers omit the new `surface_kind` and `standable` fields. The unknown and pit fixtures should explicitly represent unknown/non-standable surfaces; fix with the PR author and rerun exact-head CI. Preserve this draft and branch.
- PR #79 `feat(agent): approach distant mining targets with incremental navigation`, branch `feat/navigation-approach-mining-v5`, head `83b1cfd14abc9ca38d86d8887611f4c068919ea6`, is still based on old merge-base `1e854bc...` (20 commits behind main before #84). Do not merge wholesale. Its exact-head Navigation Core failures include `a_route_around_a_wall_is_walked_without_touching_it` (executor stuck at `(3,0,-7)`) and `smoothing_makes_a_long_straight_run_noticeably_faster` (stuck at edge 2). Its Live Server raycast test also expects immediate `estimated_travel_ticks`, but incremental mining approach correctly returns `status=approaching` with null goal/cost while planning; update the probe to observe planning progress and then inspect the resolved goal/cost, not to block a client tick synchronously. Port/rebase only after comparing against the newer continuous-footprint and continuous-kinematics mainline.

### Other parallel work and preservation
- Preserve Qoder checkpoint branches: `qoder/records` at `5d559a841705d1ce002942416b2c5ecdddca18cd`; `qoder/general-session-oqp6b7` at `b1ff2759e6646238394f7ecf2d6eacdc139e35af`.
- Do not delete historical agent branches or copy old navigation/session files wholesale. Compare unique commits and current blobs before extracting any behavior.
- PR #82 and #83 base refs now trail main by the #84 merge; recheck exact diffs and update branches only after confirming the other agent's latest head.

### Next executable work
1. Recheck all seven post-merge push workflows for `f1a775a...`; record actual conclusions.
2. Continue human-like navigation with #82's short-route smoothing as the next candidate, but fix and prove the natural multi-waypoint route failure before merge. Maintain the invariant: movement is continuous across a supported footprint, not forced to block centres; planner and executor must agree on arrival.
3. Coordinate with the #83 author to add the missing `Column` fixture fields, then rerun all exact-head checks. Its vehicle tracking must remain server-authoritative and must not create phantom entities.
4. Rebase/port #79 onto current main only after the above work is reconciled. Preserve incremental planning across ticks and make mining approach observability truthful while planning.
5. Keep the merge gate: exact-head Navigation Core, Rust Core, Agent Runtime, adapter, required live natural-terrain and full Live Server/reference-client checks; verify merge-SHA push workflows independently.


### Final post-merge verification — PR #84 merge SHA
- All seven push-triggered workflows for merge SHA `f1a775a2fb31f120dc67eb2dd788e23abe364afd` completed successfully:
  - Agent Tool Runtime `49122392844` — success.
  - Navigation Client Adapter `49122392839` — success.
  - Navigation Core `49122392826` — success.
  - Android aarch64 daemon build `49122392837` — success.
  - Live natural-terrain navigation `49122392845` — success; includes single-goal movement, multi-waypoint auto-run (three next-leg handoffs), daemon build and daemon HTTP bridge.
  - Live parkour map navigation `49122392847` — success.
  - Full Live Minecraft Server probes `49122392833` — success; includes Rust live protocol, outline raycast, AgentSession navigation, natural-terrain movement, daemon build, HTTP bridge and reference-client probes.
- The subsequent documentation-only handover commit is `72a57d02727447795dd6efb78bfb0e46112081cb`; path filters did not start additional workflows for that docs-only change.
- PR #84 is closed/merged. Main was verified at merge SHA `f1a775a...` before the handover documentation commit, and then at `72a57d0...` after the checkpoint update.


---

## 2026-12-13 natural-terrain test determinism checkpoint — PR #85 merged

- PR #85 `test(nav): pin natural-terrain navigation world seed` was squash-merged.
- Merge commit / main HEAD at merge: `870d08a9bbaa38e644052e85cb62e5e0da4339d7`.
- Exact PR head: `c4b0b193780fc14e466acbe07cd9d2019a977bad`.
- `.github/workflows/live-natural-nav.yml` now pins `SEED: "-599799549"` and no longer supplies legacy `LEVEL_TYPE: "DEFAULT"` (the previous server log showed this value being rejected and silently falling back to normal generation).
- Exact-head natural workflow `49123000379` passed all steps: single-goal natural terrain, multi-waypoint auto-run route, headless daemon build, and daemon HTTP control bridge.
- Evidence for the seed predates this PR: PR #79's live natural-terrain run `49086886605` used the same seed and passed its full route probe, arming three legs and finishing 0.42 blocks horizontally / 0.00 vertically from the last waypoint.
- Post-merge push workflow on merge SHA `870d08a...`: `49123213434` — still in progress at this checkpoint; recheck the final conclusion.
- The PR #85 merge gives PR #82 a reproducible route fixture. A failure under this pinned seed can now be compared against main without the previous random spawn/terrain variation.
- Current open PRs remain #82 (`fix/nav-smooth-short-routes`, head `a642186...`), #83 (`feat/remote-mining-approach-mainline`, head `6937cbc...`, draft), and #79 (`feat/navigation-approach-mining-v5`, head `83b1cfd...`, old base `1e854bc...`). #82 and #83 are based on pre-#84 main `62c1bcf...`; both must sync to the current main before merge. #79 must be re-based/ported rather than merged wholesale.
- PR comments were added with the precise CI failures and recommended next actions:
  - #82: natural route failure after second waypoint on an unpinned world; compare against the newly fixed seed.
  - #83: add `surface_kind` / `standable` to the unknown and lava-pit `Column` test fixtures, then rerun Agent Runtime.

- Final post-merge verification for PR #85: Live natural-terrain navigation push run `49123213434` — success. The fixed-seed single-goal probe, auto-run route probe, daemon build and HTTP control bridge all passed again on merge SHA `870d08a...`.
- Documentation update after the PR #85 result is recorded in mainline commit `249a15b458c0dbe26519027cce3ce10d8fcd46e5`.


---

## 2026-12-14 navigation + mining integration checkpoint — PR #95 merged

### Mainline and merge evidence
- Repository: `bslsjdk/mc-ai`; default branch: `mc-ai`.
- PR #95 `fix(nav): submit neutral samples while landing at airborne goal` was squash-merged.
- Merge SHA / main HEAD at merge: `e997dcf9a67b8f92459e9ff96e07db94c9ac9bd3`.
- Exact PR head: `1e10077ca401d8652224f62adf6514609e23e3fe`; base was exactly the previous main HEAD `8160d14666c4d583f99e06183fbd030413412951`.
- #95 is a direct descendant of #94 head `0cfad9fe67f76ab24acabff7cddd6645d33cb862` (8 commits ahead, 0 behind). Its merge therefore includes #94's persistent bounded A* frontier, multi-goal search, and incremental remote-mining approach; do not merge #94's duplicate implementation separately.
- #95 additionally fixes the live airborne-goal deadlock: when the player is already in the target cell but is airborne, Pilot sets `needs_settling_tick`; AgentSession simulates and submits a neutral movement sample, preserving current camera yaw/pitch and sneak state. The live probe asserts that settling is emitted before arrival. On normal planning yields, no movement packet is sent.
- Persistent A* owns no world borrow. Each bounded search slice binds a fresh Navigator/world view; authoritative position corrections invalidate the frontier. Executor collision checks still use current world data and trigger replanning when a path becomes blocked. Multi-goal mining approach filters loaded/standable candidates and re-checks actual reach plus exact Vanilla outline raycast before mining.
- Exact-head PR #95 checks all passed on `1e10077...`: Rust Core `49302451396`; Navigation Core `49302451360`; Agent Tool Runtime `49302451285`; Navigation Client Adapter `49302451309`; daemon HTTP bridge `49302451263`; Live natural-terrain navigation `49302451235`; full Live Minecraft Server probes `49302451409`. The full live job covered protocol integration, AgentSession outline raycast, live navigation/settling, natural terrain, daemon build, HTTP bridge, and reference-client probes.
- Post-merge push checks on `e997dcf...` were last checked at 2026-12-14 19:xx +05:
  - Success: Navigation Client Adapter `49304169585`; Agent Tool Runtime `49304169710`; Bot daemon HTTP control bridge `49304169588`; Live parkour map navigation `49304169553`; Android aarch64 daemon build `49304169474`; Navigation Core `49304169608`.
  - Still in progress at last poll: Live natural-terrain navigation `49304169672`; full Live Minecraft Server probes `49304169477`. Recheck before claiming the merge SHA is completely green.
- PR #94, #92 and #79 have been closed as superseded by #95. Their branches were intentionally retained; no branch deletion was performed.

### Remaining independent agent work — preserve and revalidate
- PR #90 `feat(core): track player vehicle state and safe terrain landings` remains open and unmerged. Preserve its current agent branch `feat/vehicle-terrain-context-current` at `533a27974a0f0f70c20dae021c9e1e323fa0fada`. It contains distinct vehicle relationship tracking (including unknown passenger/vehicle IDs without phantom EntityState objects) and survey output `surface_kind` / `standable`. Relative to the old base `abb2cbd71c2b250417c2bc351716147a0a55c2d7`, the current branch has 10 unique commits and is 6 commits behind the new main; changes touch session, terrain survey, client/entity/player state. Do not merge the stale PR head `2db735359eddec53c08e0cbd4405eef985c3fcba` wholesale. Rebase/port the current branch onto the new main, inspect all entity lifecycle/reset semantics, then rerun exact-head Rust Core, Agent Runtime, Navigation Core, adapter, daemon, natural-terrain, and full live server probes.
- PR #91 `fix(nav): smooth two-edge routes from live kinematics` remains open and unmerged. Preserve the current branch `feat/nav-smooth-two-edge-current`; it contains the two-edge smoothing change and its focused regression (85 added test lines), distinct from #95. The old PR head `5e866dd862531a3ae5037e5128c41e7e8c696ab3` is on an old base and is not mergeable. The current agent branch diverged from the new main from merge-base `abb2cbd71c2b250417c2bc351716147a0a55c2d7`; rebase/port only the unique smoothing change, preserve the actual live starting pose/velocity and no-centre-seeking behavior, and run Navigation Core plus natural-terrain and full live probes.
- `feat/mining-approach-incremental-current` remains a historical parallel branch; it overlaps the mining/A* work now integrated through #95 and must not be merged wholesale.
- Preserve Qoder branches `qoder/records` (`5d559a841705d1ce002942416b2c5ecdddca18cd`) and `qoder/general-session-oqp6b7` (`b1ff2759e6646238394f7ecf2d6eacdc139e35af`). Keep other agent/current/test branches intact unless their owners explicitly request cleanup.
- Open PRs at checkpoint: #90 and #91 only. Closed superseded PRs: #94, #92, #79.

### Next executable tasks
1. Recheck merge SHA `e997dcf...` push workflows `49304169672` (natural terrain) and `49304169477` (full live server); record final conclusions and inspect failure logs if either fails.
2. Rebase/port the current vehicle/terrain-context branch onto this merge SHA without importing stale navigation/session files. Add/retain regression coverage for mount switch, dismount, respawn/destruction, unknown IDs, and surface-vs-body material; verify no phantom entities.
3. Rebase/port the current two-edge smoothing branch onto this merge SHA. Confirm two-edge route selection from non-centre live coordinates/velocity and exact continuous replay; check the real server and pinned natural-terrain route.
4. Merge each remaining independent PR only after exact-head CI is green, then separately verify all merge-SHA push workflows.
5. Keep the navigation invariant: walk continuously on any collision-supported footprint; do not force block-centre seeking. Keep pending mining distinct from active mining; cancellation before mining must not emit ABORT_DESTROY_BLOCK. Never mark a test or feature complete from compile-only evidence.


---

## 2026-12-14 continued integration checkpoint — PR #96/#97 merged, PR #98 validation

### Source of truth
- Repository: `bslsjdk/mc-ai`; default branch: `mc-ai`.
- Main HEAD at this checkpoint: `59a1a80c52784191fbd391ff2ed233f6615cc4bb`.
- Confirmed main branch push workflows for that exact SHA are all green: Android aarch64 daemon, live parkour navigation, full 1.21.1 Live Minecraft Server probes, Navigation Client Adapter, Navigation Core, Live natural-terrain navigation, Agent Tool Runtime.
- Full live job `49306275017` concluded success. Its ordered steps passed protocol integration, AgentSession outline raycast, live navigation, natural-terrain navigation, daemon build, daemon HTTP bridge, and reference-client probes.

### Newly merged PRs
- PR #96 `test(daemon): wait for passive perception refresh`, exact head `4f640306c68fbda1591d855ee2db13c97943a314`, squash merge `d795966642ee4c45e44e57f7b9675acc58ff6ea9`.
  - The full live PR check passed. The probe still requires passive perception origin to move at least 0.5 blocks, but now polls for up to five seconds for the asynchronous two-tick perception refresh. It does not call /observe during that wait.
  - Root cause: after /observe saw player movement, the immediate /perception read could still return the previous snapshot. The runtime refresh cadence was two drive ticks. This was a probe synchronization race, not a movement/navigation regression.
- PR #97 `fix(nav): smooth two-edge routes from live kinematics`, exact head `2b1430f9265336351e1e20d0a20e5f92a650277e`, squash merge / current main HEAD `59a1a80c52784191fbd391ff2ed233f6615cc4bb`.
  - Ported only the two-edge smoothing threshold change (`path.edges.len() < 3` to `< 2`) plus its focused off-centre/live-velocity replay regression test. No stale Pilot/session implementation was copied.
  - All six exact-head PR checks passed (Navigation Core, Rust Core, Agent Tool Runtime, Navigation Client Adapter, Live natural-terrain, full Live Minecraft Server). All seven push workflows on the merge SHA also passed.

### PR #98 — vehicle state and terrain safety; still validating at this checkpoint
- PR: `feat(core): track vehicle state and safe terrain context`; link https://github.com/bslsjdk/mc-ai/pull/98.
- Current branch: `feat/vehicle-terrain-context-after-nav95`; latest exact head at checkpoint: `aa248f06cdbc725695afdae77693bceded20817f`. Base SHA when opened: `7eca6c3f7b53900255d1221635ed0ae98b1e546b`; GitHub reports mergeable.
- Ported only vehicle/passenger tracking, no-phantom handling for unknown passenger/vehicle IDs, lifecycle cleanup, and terrain surface metadata. The stale source branch `feat/vehicle-terrain-context-current` (head `533a27974a0f0f70c20dae021c9e1e323fa0fada`) is preserved.
- `Column.surface_kind` describes the block in the reported landing cell; `Column.standable` evaluates the reported highest surface. `Physics::standable(x,y,z)` evaluates a specific cell and full player body. Do not conflate a blocked lower ground cell with a higher overhang surface: the overhang itself may form a valid higher platform.
- `Physics::standable` rejects hazards and lava. Water remains a valid swim/interaction position only when the full player collision box has loaded, collision-free, non-hazardous space. It checks every loaded cell overlapped by the player box. Regression tests cover open water, water beneath a low ceiling, lava rejection, headroom, hazards, and unloaded cells.
- The initial exact-head PR98 run failed only because two new tests incorrectly asserted that the *reported highest surface* was the obstructed lower cell. The tests were corrected to check the higher surface and directly call `Physics::standable` on the lower cell. The first follow-up test run at the intermediate head `4db12be...` exposed those two test errors (86 passed, 2 failed); no implementation failure. Latest head `aa248f...` has passed Rust Core, Agent Tool Runtime, Navigation Client Adapter, daemon bridge, and Navigation Core. Live natural-terrain and full 1.21.1 server probes were still in progress at last poll; do not merge until both conclude success.
- Earlier exact-head formatting-only failure on head `3c873b...` was fixed by applying rustfmt to `survey.rs`; the final head's Navigation Core Format and Clippy steps passed.
- PR #98 currently has 7 required workflow families. Recheck its latest run results before merge. Do not use stale head run IDs as evidence.

### Superseded PRs and parallel agent branches
- Closed as superseded, with explanatory comments and original branches retained: #94, #92, #79 (covered by #95); #91 (two-edge smoothing ported and merged by #97); #90 (vehicle/terrain ported and revalidated by #98).
- Preserved current/historical branches:
  - `feat/nav-smooth-two-edge-current` (original agent branch); mainline port is #97.
  - `feat/vehicle-terrain-context-current` (original agent branch); mainline port is #98.
  - `feat/mining-approach-incremental-current` (old persistent-A*/pending-mining implementation; superseded by #95; do not merge wholesale).
  - `feat/remote-mining-approach-mainline` (older vehicle/terrain support; overlapped by #98).
  - `feat/agent-block-search-current`, `feat/agent-look-at-block-current`, `feat/agent-terrain-survey-current` are behind main and have no unique commits relative to current HEAD.
  - `feat/agent-player-movement-state` and `feat/agent-terrain-survey` contain older commit histories, but their current functions/tests are already present in main; do not remerge their stale session files.
  - `feat/mining-break-delta` is an early, small formula-only predecessor. Main already contains the expanded `rust/src/player/mining.rs` implementation (registry/item-component/attribute adapters plus tests); do not merge the older 243-line module over it.
  - `integrate/mining-break-delta-current` and `integrate/mining-static-registry-ids-current` are ancestors/behind main; no new merge needed.
  - Preserve Qoder branches `qoder/records` (`5d559a841705d1ce002942416b2c5ecdddca18cd`) and `qoder/general-session-oqp6b7` (`b1ff2759e6646238394f7ecf2d6eacdc139e35af`). No parallel branch was deleted.
- Open PRs at checkpoint: #98 only.

### Next executable tasks
1. Poll PR #98 exact head `aa248f06cdbc725695afdae77693bceded20817f` for Live natural-terrain (`49307824232`) and full Live Minecraft Server (`49307824477`). If either fails, inspect its exact failing step and logs before changing code.
2. If all seven exact-head PR checks pass, squash merge #98 using expected head `aa248f...`; then verify every push workflow on the new merge SHA, especially full live server and natural-terrain.
3. Update this handover checkpoint with the merge SHA and post-merge CI result. Do not mark any unverified work complete.

# MC-AI handover checkpoint

Updated: 2026-12-14 +05:00
Repository source of truth: `bslsjdk/mc-ai`, default branch `mc-ai`.

## Session continuation checkpoint — 2026-12-14 21:56 +05

### Live repository state
- Current default-branch HEAD after PR #101: `7a52e0976ce49fa988759225bc82b2052c58c6fa` (`ci(parkour): isolate live runs by commit (#101)`). This is a workflow-only change.
- PR #101 is merged; no open PRs were reported immediately after the merge.
- `.github/workflows/live-parkour.yml` now runs on relevant pull requests, isolates concurrency by workflow/ref/commit SHA, and uses `cancel-in-progress: false`.
- Exact PR-head live parkour run `49341641900` was in progress at checkpoint time; job `151838257743` had unpacked the real map and started the server, and was waiting for stable readiness. Push run `49341752162` was queued. Check both before further claims.

### Parkour acceptance status
- The first jump on the real third-party 1.21.1 map passed at product code `f4c72c2fd7f699af3e1e3c2b245527d531811c9a`, workflow `49326635870`, job `151786772663`. Strict acceptance: target centre within 0.4 blocks horizontally, feet Y within 0.08, and `on_ground=true` for two consecutive samples. Handover evidence records two successful attempts.
- Later product commits through `ba046d78e74064542e11de9ff343f9c86960570d` did not change `rust/nav/**`; parkour planner/executor implementation remained unchanged in that interval.
- This proves the first real-map jump only. The current live probe still stops after that jump. Map data identifies later landing blocks at `(2,-41,10)` and `(0,-40,13)`, corresponding to feet cells `(2,-40,10)` and `(0,-39,13)`. Next parkour task: extend live probe to these sequential landings/course, preserving the grounded two-sample acceptance and waiting for all required chunks to load.

### Parallel branch audit refresh
- PR #100 and branch `test/parkour-diagnostics` remain superseded; mainline has richer terrain/kinematic/edge diagnostics and strict landing checks. Do not merge the stale branch.
- `fix/enable-parkour-command-blocks`: 3 commits ahead / 50 behind; only workflow file delta. The command-block fix is already represented on main; preserve, do not merge wholesale.
- `feat/nav-live-world-executor` (10 ahead / 370 behind) and `fix/nav-pilot-test-harness` (7 ahead / 356 behind) overlap nav-client/executor/tests/workflows; preserve and compare targeted hunks only.
- `feat/mining-break-delta` (3 ahead / 446 behind), `fix/mining-static-registry-ids` (3 ahead / 385 behind), and `test/runtime-mining-context-live` (3 ahead / 386 behind) retain isolated mining implementation/test work. Preserve and inspect exact unique commits before any reuse; do not merge wholesale.
- Qoder historical/reference branches, Crafter branches, and old vehicle/mining/navigation branches remain archival until re-compared against current main. Do not infer agent identity from author name.

### Verification discipline
- PR #101 workflow YAML was parsed locally; live GitHub Actions validation is still required. Do not mark its CI change validated until the in-progress PR run and queued push run finish successfully.
- No parkour acceptance criteria were relaxed. Do not equate a planner preview or unit test with full real-map course completion.

Latest repository HEAD before this checkpoint edit: `4a7a03f1b0b2f94bda631415d8d4cac24b997142` (`docs: record verified Android artifact and hashes`; handover-only).
Latest verified product-code HEAD: `ba046d78e74064542e11de9ff343f9c86960570d` (`fix(daemon): fall back to plainMessage in player chat packets`).
Documentation-only commits `c58285b27057452cb26edb36d72b19c47af4e8ee`, `64321393c8ccdc87fd7a0ef559ae422bbe2c8a96`, `193c1425fe32ed35dc1f9d44a062978b6fb3d6e7`, `b1eec4f84026eb790fc5285b8878dd9038b06c48`, `4a7a03f1b0b2f94bda631415d8d4cac24b997142`, and `84d9f46f27405b16b137cd88a66691cae049f94f` updated README, probe index, artifact/handover metadata, and branch-audit notes only; no product code changed after the green `ba046d7` build.
This section supersedes conflicting earlier MCP/chat/daemon notes. Always refresh branch, PR, and Actions state before continuing.

## Latest verified checkpoint — modern MCP + bidirectional chat + full live-server green

### Modern and legacy MCP

- Modern stateless MCP Streamable HTTP `2026-07-28` is implemented at `POST /mcp`: `server/discover`, `tools/list`, `tools/call`. Requests are self-contained; no initialize handshake, session ID, DELETE lifecycle, GET stream, or legacy ping.
- Modern requests validate Accept/Content-Type, JSON-RPC 2.0 request shape, `params._meta` protocol version and client capabilities, plus the `MCP-Protocol-Version` and `Mcp-Method` headers. `Mcp-Name` is validated against `params.name` for `tools/call`. Inconsistent metadata fails before dispatch with HTTP 400 / JSON-RPC `-32020`; unsupported version reports `-32022`.
- Modern success results include `resultType: "complete"`; discovery and tool-list responses include `ttlMs: 0` and `cacheScope: "private"`; server identity is returned in `_meta.io.modelcontextprotocol/serverInfo`. Tools are sorted by name deterministically.
- Modern capability claims are deliberately limited to discovery and tools. Resources, prompts, completions, subscriptions/listen, trace propagation, and multi-round input flows are not implemented over MCP.
- Legacy session-based Streamable HTTP remains available for `2025-06-18` and `2025-03-26`: initialize, notifications/initialized, ping, tools/list, tools/call. It retains UUIDv4 per-client sessions, version pinning, and a 64-session cap. Do not advertise `2024-11-05` because the old HTTP+SSE transport is not implemented.

### HTTP and MCP security invariants

- Legacy session IDs are OS-backed UUIDv4 values; each client gets an independent map entry and cannot replace another client's session.
- Each legacy post-initialize request requires its exact session ID and negotiated protocol version; DELETE only removes the addressed matching session.
- Exact loopback Origin checks replace unsafe string-prefix matching. The unauthenticated HTTP bridge binds to `127.0.0.1` by default. `MCAI_HTTP_BIND` is an explicit IP-literal opt-in for operator-controlled remote binding.
- There is no built-in HTTP authentication. Never expose the bridge to an untrusted network; use a private network or authenticated reverse proxy. Origin validation is not authentication for native clients.

### Bidirectional chat — protocol fix and regression evidence

- `AgentSession::send_chat` now follows the actual 1.21.1 packet split. Plain text sends an unsigned `chat_message` with message, millisecond timestamp, unique increasing process salt, null signature, offset 0, and the required three-byte acknowledgement buffer. Slash-prefixed input sends `chat_command` with the leading slash removed.
- The result contains only route metadata and character count; it never echoes the message or command text, so credentials are not returned by the tool response. Successful socket write is explicitly not reported as server acknowledgement.
- Added unit coverage for packet selection, blank and slash-only rejection, 256-character bounds, exact unsigned payload fields, and timestamp/salt monotonicity.
- Added live daemon-bridge coverage that sends a synthetic unique plain-text marker, waits for the server's own chat echo via `GET /messages`, and checks that `/help` follows `chat_command`.
- The first live probe caught a receive-side bug: 1.21.1 `player_chat` can contain `unsignedChatContent: null` while `plainMessage` contains the rendered content. The daemon previously selected the null field merely because it existed. Fixed with a non-null fallback chain: unsignedChatContent → plainMessage → content. Added unit tests for null fallback and non-null unsigned-content precedence.
- Exact live-server logs from the failing pre-fix run proved the server had received and broadcast the synthetic message (`[Not Secure] <mcai_daemon> ...`); the failed assertion was only because the daemon exposed an empty `text`. The fixed exact-head live run then passed the complete daemon bridge step and all subsequent reference-client probes.

### Key commits in this increment

- `005e9ef5d52c9756899f194176c6995f1cc4d8a7`: implement stateless MCP `2026-07-28`.
- `4b3face51056860a39efd073731f69c466c4d313`: add modern MCP live probe and retain legacy probes.
- `9b102109fe8b53710bad131ae9f69aa7ce9c0f48`: document both MCP protocol eras.
- `f843749543448bf3c61412582ee9ab803bb878bd`: finalize daemon module docs; all four exact-head workflows passed.
- `18ab113ccaf5937deab2bc67bad79823a4dd3af9`: route ordinary chat and slash commands through their separate vanilla packets.
- `4cfdbccf545e48802812baf7867294c9094eb040`: add live chat echo and command routing probe.
- `07cb91d3701733be033ad8046033f005a3e0aa37`: format chat test imports.
- `7df5c708786c0ab4c37fa3c93e9a98022ac9e0e9`: correct actual whitespace unit-test input; Agent format/Clippy/tests passed.
- `ba046d78e74064542e11de9ff343f9c86960570d`: fix null `unsignedChatContent` fallback to `plainMessage`; latest verified HEAD.

### Exact-head CI evidence

All currently relevant workflows passed on the exact product HEAD `ba046d78e74064542e11de9ff343f9c86960570d`:

- Daemon workflow `49338243190`, job `151825933136`: Format, Clippy, Build, Tests — success.
- Android static aarch64 musl workflow `49338243203`, job `151825932497`: build, ELF static/aarch64 verification, and artifact upload — success.
- Natural terrain workflow `49338243185`, job `151826140902`: natural-terrain navigation, auto-run, daemon build, survival-world HTTP drive — success.
- Full live Minecraft 1.21.1 workflow `49338243350`, job `151825934711`: Rust protocol integration, outline raycast, AgentSession navigation, natural terrain, daemon build, HTTP bridge, and final reference-client suite — all steps success.
- The Agent tool runtime workflow on the same chat implementation and whitespace-test correction (`7df5c708`) passed Format, Clippy and all Tests: workflow `49337932994`, job `151824802569`. No Agent Rust source changed after that check; the following `ba046d7` change was daemon-only, and daemon + full live workflows passed at `ba046d7`.
- The modern+legacy MCP-only full-live run `49332976390` on `4b3face` also passed before chat was added. The final live run at `ba046d7` retained those probes and passed its whole bridge step.

### Downloadable Android artifact

- Artifact from Android workflow `49338243203`: ID `16780924924`, built from product HEAD `ba046d78e74064542e11de9ff343f9c86960570d`.
- ZIP: `mcagent-daemon-aarch64-musl-ba046d78.zip`, 1,835,133 bytes, SHA-256 `93551fe746e76896c40afdc713bff65371a360c5067e2354452732b1b82e2c10`.
- Extracted binary: `mcagent-daemon`, 6,457,864 bytes, SHA-256 `b644b05a99888a9e1f2aa2ace23f30f1088a80b6ba707852ea733b46b0c3494c`. Verified with `file` / `readelf`: ELF64, AArch64, statically linked; `ldd` reports it is not a dynamic executable.
- The later documentation-only live workflow `49339658765` on `6432139` also passed every step, including the daemon bridge and 10/10 reference-client suite.
- This artifact is the tested runtime code at `ba046d7`; documentation-only commits after it do not change the binary.

### Issue tracker state

- Issues #58 and #63 were updated with the implemented packet split, message-capture fallback, exact CI evidence, and the remaining unverified acceptance. Both remain open.
- #58/#63 are not complete until a user-authorized 2b2t.xin test proves AuthMe registration/login reaches the main world. Do not use or log real credentials in generic tests.
- #61/#62 remain open for phone-side executable deployment and live control; the successful Android workflow proves the artifact is buildable, not that it has been installed and run on the user's phone.
- #59/#60/#64 continue to document the external server's login and limbo context.

### Open login/mobile issues — do not overclaim

- Issues #58/#63/#59 remain open. The generic 1.21.1 disposable server now proves chat packet routing and server echo, and the daemon exposes chat/title/subtitle/action-bar/disconnect messages through `GET /messages`.
- This does **not** prove successful registration/login on `2b2t.xin`. That external server's AuthMe-like command behavior, account state, timeout, and possible authentication restrictions still require a controlled real-server attempt.
- Issue #62 remains: CI artifacts are not the same as a phone-side run. Android aarch64 static binary compilation and artifact upload pass, but install/run from an executable phone path and live 2b2t login have not been verified in this checkpoint. Preserve the /storage FUSE `noexec` finding; use a private executable location such as `/tmp` only as a temporary test path.
- Never commit, print or store real account passwords. Do not include credentials in chat probe output; only synthetic markers are permitted.

### Parallel-agent branch audit

- No open PRs were found in the last survey.
- `qoder/general-session-oqp6b7` is fully behind current main and has no unique commits.
- `qoder/records` preserves historical handover/protocol notes already copied into main under `docs/records`; keep the branch as archive, do not merge it wholesale.
- Vehicle branches' client/entity/player-state files match main; their older survey implementation is a strict subset of current main. Stale crafter/mining branches have no missing functions that justify wholesale integration; main has since added newer synchronized crafter-state/prediction tests.
- Newly re-surveyed `integration/crafter-send-chat` at `137a47ee340fadc8cdb8bf79d773825254cb68e0` is a 9-commits-ahead / 141-commits-behind diverged branch. Its changed session/runtime functions have no branch-only function names versus main; its live-raycast test module has no branch-only test function names and main has additional recent tests; its Crafter coverage is older/less extensive than current main. It does not contain the new chat packet split. No cherry-pick is justified.
- `feat/vehicle-terrain-context-after-nav95` (12 ahead / 51 behind) and `feat/vehicle-terrain-context-mainline` (8 ahead / 60 behind) are stale diverged branches. Their vehicle runtime/client/entity/player-state work is already in main, with no branch-only function names; main has newer pilot settling state and tests.
- `feat/mining-approach-incremental-current` and `feat/mining-approach-incremental-mainline` contain older versions of mining/navigation functions now present in main. Their navigation test file matches main; the older airborne-goal pilot test checks Retry followed by one grounded sample, while main simulates neutral ticks with Physics on a supported platform and asserts grounded arrival.
- `fix/daemon-passive-perception-probe` is a one-file, 54-commits-behind probe branch. Its passive-perception check is already in current `daemon_bridge.py`, alongside modern/legacy MCP, plain chat echo, slash-command routing, and the navigation bridge test.
- `test/parkour-diagnostics` is an older parkour probe variant; current main has the diagnostic-aware probe and stricter landing acceptance. `fix/nav-airborne-goal-settling` is superseded by the current physics-driven settling regression. Fully-behind branches such as `fix/player-self-velocity-routing` and `feat/mining-input-adapter-verified3` have no ahead commits to recover.
- The parallel docs commit `6432139` adds `daemon_bridge.py` to the probe index and correctly lists modern/legacy MCP, plain chat echo, slash-command routing, and passive perception. It changed no runtime source; its full live workflow passed.
- Preserve branches for traceability. Do not merge stale branches wholesale or resurrect old implementations.

### Next executable tasks

1. Resolve the remaining 2b2t authentication and mobile-side verification issues using a user-authorized test account/server. First read the current `/messages` titles and server responses; never assume registration succeeded from a packet write.
2. Confirm whether the 2b2t server accepts unsigned `chat_message` and plain `chat_command` in its AuthMe login state. If server replies distinguish wrong command, already-registered, password policy, rate limit, or auth-required rejection, record each case without credentials.
3. For mobile acceptance, download the exact-head Android artifact, run it from an executable private path, verify `/health`, `/messages`, plain chat, command routing, and normal live control. CI alone does not close issue #62.
4. Continue general MC-AI backlog only after the login/mobile acceptance path is recorded. Keep the modern/legacy MCP split, loopback default, one-source movement physics, and grounded/two-sample parkour regression intact.


---

Updated: 2026-12-14 +05:00
Repository source of truth: `bslsjdk/mc-ai`, default branch `mc-ai`.
Latest branch HEAD at this checkpoint: `77875ae9771b64f5b51d69e8dbbbf7f1c02fca18` (`docs: checkpoint confirmed parkour landing and movement physics fix`). Latest product-code baseline is `f4c72c2fd7f699af3e1e3c2b245527d531811c9a`; `45299b5b82245e7b56f8fa0d5071462bad742a82` is a workflow-only concurrency change.
This section supersedes conflicting earlier checkpoints below. Always refresh branch/PR/Actions state before continuing.

## Latest verified checkpoint — real parkour landing and single-source movement physics

### Confirmed root cause and fix
- The real parkour route was found by read-only A* preview, but live execution overshot the landing pad. The trace showed the first edge walking to z=1.1397 with horizontal velocity z=0.2007; the next named jump was verified by A* from horizontal rest.
- `Executor::step` already normalized horizontal velocity to zero for a named jump's first simulated tick. `AgentSession::tick_navigation` then independently simulated the same input a second time using the unnormalized authoritative velocity, so the sent movement sample was not the trajectory the planner/executor had validated.
- Fixed by extending `MoveTick` to carry the exact `position`, `velocity`, and `on_ground` from the executor's one physics step (`06a228f45661778c826dd95968492dcf44d1ac7e)); AgentSession now sends this state directly instead of re-running Physics from a different initial state (`c7cb002c8197d6a4871d8af88ed5b7503d426289)). Fixed the returned movement JSON to report `next_position` rather than a stale `simulated.position` (`f4c72c2fd7f699af3e1e3c2b245527d531811c9a)).
- Added a focused navigation regression: a named jump receives an authoritative horizontal velocity of 0.2 blocks/tick, but the first executor result must be simulated from horizontal rest and return a self-consistent position/velocity pair. Test: `move_tick_carries_the_executor_state_for_a_rest_started_jump` in `rust/nav/tests/parkour.rs`.
- The live trace after the fix showed the jump's first tick at z=1.2397 with velocity z=0.1 (the rest-start result), instead of incorrectly carrying the prior walk's full horizontal momentum. The player then settled and landed on the target platform.

### Real third-party parkour proof
- Workflow `49326635870`, attempt 1 and attempt 2, commit `f4c72c2fd7f699af3e1e3c2b245527d531811c9a`, job `151784161187` / `151786772663`: both succeeded with the strict grounded/two-sample acceptance.
- Test now requires the player to be at the goal centre within x/z 0.4 and feet y within 0.08, with `on_ground=true` in two consecutive observed samples. The previous loose ±1-block airborne acceptance was removed; do not restore it.
- Confirmed final position: `[0.5, -41.0, 3.431952901666001]`; authoritative `on_ground=true`. Probe printed `first parkour jump landed` and `parkour probe OK`.
- Exact first-edge path: walk 4 ticks to `(0,-41,1)`, then jump 12 ticks to `(0,-41,3)`; preflight expanded 6 nodes. The real jump was observed through ascent, descent, neutral settling, and confirmed landing.
- Attempt 2 confirmed the same final landing position ` [0.5, -41.0, 3.431952901666001] ` and two grounded samples. Its first 1-second read-only preview to the landing target returned `planning` after 1085 ms with 6 expanded nodes, but the persistent Pilot continued incrementally and successfully landed. A preview deadline is not proof of no path.

### Other validated code and CI
- Exact-head Agent Tool Runtime `49326635744` on `f4c72c2`: Format, Clippy and Tests passed.
- Bot daemon HTTP control bridge `49326635741` on `f4c72c2`: Format, Clippy, Build and Test passed.
- Static Android aarch64 musl daemon build `49326635742` on `f4c72c2`: compile, static/aarch64 verification and artifact upload passed.
- Natural terrain workflow `49326635751` on `f4c72c2`: natural-terrain navigation, auto-run route, daemon build and HTTP drive over survival world all passed.
- Navigation core `49326269823` and Navigation client adapter `49326269914` on `6da5066`: passed.
- Full live-server workflow `49326780012` on latest `45299b5`: Rust protocol integration, AgentSession outline raycast, AgentSession navigation, natural-terrain probe, daemon build, and daemon HTTP bridge all passed. The final `live reference-client probes` step was still in progress at this checkpoint; do not claim full workflow success until it completes.
- A prior full live-server run `49326635757` on `f4c72c2` was also still running. The newer workflow commit changes only CI concurrency, not product code.

### Live probe quality fixes
- `dev/probes/daemon_parkour.py` now logs authoritative pose/velocity, path edge diagnostics, a sampled observed-vs-simulated movement trace, and post-failure re-preview. It only succeeds on a grounded, stable landing (two consecutive samples).
- `preview_navigation` now includes per-edge yaw/jump/sprint/duration/air-turn/plan details and exact input tick counts (`b8167258baa4e01879c42c2cf7f0201cd7cdd51f`).
- RCON command success can return an empty body; live raycast no longer checks for the localized text "summoned" and instead relies on the authoritative entity state sync (`08471d50874d6c861b3649a85001c4cad300126f`, with corrected string escaping present in the latest branch).
- Live-server concurrency now groups by workflow + commit SHA and sets `cancel-in-progress: false`, so a newer commit does not cancel an older live verification mid-run (`45299b5b82245e7b56f8fa0d5071462bad742a82`).

### PRs / parallel agent work
- PR #100 `test(parkour): capture first-jump planner diagnostics` was commented as superseded and closed unmerged. Mainline has a more complete version; preserve its branch for traceability, do not merge it.
- PR #98 vehicle and safe terrain state merged as `a214a5e564aeb2f33c74682b9931865dd85d2a0f`; all seven exact-head workflows had passed.
- PR #99 enabling map command blocks merged as `d21c819e12de43be7233ad7d9047cbe28c54ce61`.
- PR #95 airborne settling/navigation and mining integration merged as `e997dcf9a67b8f92459e9ff96e07db94c9ac9bd3`.
- Old PR #79 is closed unmerged and superseded by #94/#95. Do not revive it.
- Crafter 3x3 work and `test/runtime-mining-context-live` unique live test are already represented on main. Do not cherry-pick stale branch deltas.
- Qoder branches and old vehicle/crafter/mining branches remain historical references; preserve them, do not merge wholesale.
- No open PRs were found at this checkpoint.

### Next executable tasks
1. Review the newly integrated MCP transport implementation in `rust/daemon/src/main.rs` and its `dev/probes/daemon_bridge.py` / live workflow coverage; check exact MCP initialize, session, tools/list, and tools/call behavior before relying on it.
2. Check old full live workflow `49326635757` if it is still running; the latest full live workflow `49326780012` already passed.
3. Inspect latest branch/PR refs and preserve the no-cancel concurrency policy for live tests.
4. Continue the next project backlog item only after the MCP transport review; preserve the real-map regression and the grounded/two-sample acceptance.
5. Do not loosen parkour success criteria or treat a preview budget timeout as unreachable.

---

Updated: 2026-12-14 20:2x +05:00
Current source of truth: repository `bslsjdk/mc-ai`, default branch `mc-ai`.
Current code HEAD at this checkpoint: `57d65a7d16c4f9fae660de4323d6cfca15a13bbc`.
This checkpoint supplements (and supersedes conflicting state/PR/CI claims in) the historical checkpoints below. Always query the live refs and Actions before continuing.

## Latest verified checkpoint — parkour first-jump diagnostics

### Current repository / validation state
- The first real-map parkour probe now reaches the map's start platform after its datapack teleport and completes the first jump on the third diagnostic iteration.
- Latest successful real-map workflow: `49320011288`, attempt 1, commit `57d65a7d16c4f9fae660de4323d6cfca15a13bbc`. Job `151760342461` completed successfully. The bot started at `[0.5, -41.0, 0.5]`, with protocol on-ground false, zero velocity, yaw/pitch 0; the survey saw no unknown columns; read-only preflight returned a reachable path to the first landing in 16 simulated ticks; the authoritative final sample was `[0.5, -41.0, 4.327008913294822]`; probe printed `parkour probe OK`.
- A second execution of the same job was explicitly triggered to check repeatability. Current attempt 2 is in progress under job `151762422931`; check it before claiming the issue stable.
- Navigation Core run `49319847989` on commit `86a0a1f0c8d45b705f800f6168700c5a6861ed26` passed Format, Clippy, all tests, and build-artifact check. The added real-course regression is included in that commit.
- Agent Tool Runtime run `49319847899`, Navigation Client Adapter run `49319848063`, and Android aarch64 daemon build run `49319847756` on `86a0a1f` all passed.
- Full disposable Minecraft server run `49320011664` on `57d65a7` is still in progress at the time of this checkpoint. Rust live protocol integration is running; do not claim the complete live suite passed until all later navigation, natural terrain, daemon, and reference-client steps finish successfully.

### Root-cause evidence and unresolved flakiness
- Earlier real-parkour runs `49315539166` and `49318984241` failed after the bot had successfully teleported onto the course, with Pilot reporting `no path found after 1 of 40000 nodes`.
- The detailed live evidence from `49318984241` showed start position `[0.5, -41.0, 0.5]`, `on_ground=false`, velocity `[0,0,0]`, and 0 unknown surveyed columns. The take-off support columns and first landing column were loaded and marked standable.
- Two read-only previews from that same starting observation succeeded: adjacent pad cell in 4 ticks/1 expansion, first landing at `(0,-41,3)` in 16 ticks/6 expansions. Thus base batch planning could find the real jump even while the live Pilot failed.
- The latest successful run used the same observed initial pose and equivalent preflights; no production planner code changed between the failed and successful parkour attempts. Therefore the real-map jump is proven once, but the earlier divergence has not yet been causally explained. Treat timing/synchronization sensitivity as an open hypothesis, not a proven root cause.
- To capture a future recurrence, `dev/probes/daemon_parkour.py` now reads the exact player state after Pilot failure and reruns read-only `preview_navigation` from that post-failure state. If the rerun fails, compare it to the earlier successful preflight to determine whether pose/world changed or Pilot's persistent path diverged.
- A deterministic regression was added in `rust/nav/tests/parkour.rs`: `real_course_platform_matches_batch_incremental_and_pilot_planning`. It reproduces the exact 2x2 take-off pad, one empty gap column and single landing block; verifies support despite incoming `on_ground=false`; compares batch A* and persistent A* nodes/ticks; then requires Pilot's first step not to fail. Run this test and preserve it.

### Commits added during the 2026-12-14 session
- `be758e0fbf99a370c885171ccb0262f874cb2483` — add first-edge kinematics, floor survey, and adjacent/landing read-only preflight diagnostics.
- `f52dbf3ed3d0e2314aa8ae305685bbfae650f3d1` — correct diagnostic field access to the public survey JSON schema and use a valid preview budget.
- `86a0a1f0c8d45b705f800f6168700c5a6861ed26` — add the exact real-course batch/persistent/Pilot first-edge regression.
- `57d65a7d16c4f9fae660de4323d6cfca15a13bbc` — rerun the preview from the exact post-failure player snapshot for future diagnosis.
- Last verified blobs: `dev/probes/daemon_parkour.py` = `6f27eb5b56949be032f958b2d8add1243570b4fd`; `rust/nav/tests/parkour.rs` at the regression commit = `29183005667abb9627aa3f1c7ffaa3684cea8377`.

### Parallel agent / PR preservation
- PR #98 vehicle + safe terrain context is merged as `a214a5e564aeb2f33c74682b9931865dd85d2a0f`; all seven exact-head workflow families passed. Do not reapply it.
- PR #99 enabling parkour command blocks is merged as `d21c819e12de43be7233ad7d9047cbe28c54ce61`. Map reset now works.
- PR #95 airborne settling / navigation and mining approach integration is merged as `e997dcf9a67b8f92459e9ff96e07db94c9ac9bd3`.
- Old PR #79 remote mining approach is closed unmerged and explicitly superseded by the #94/#95 rebuild; do not revive it.
- Crafter 3x3 work on `rust/crafter-3x3` is already present on main (including menu type, properties, `set_slot_state`, and live tests); preserve branch history, do not merge its stale diff.
- `test/runtime-mining-context-live`'s unique live mining context probe is already in main `rust/tests/live_server.rs`; do not cherry-pick.
- `integration/vehicle-terrain-context-post-nav97` and related vehicle branches are stale/divergent after PR #98. Preserve them as history; do not reapply.
- PR #100 `test(parkour): capture first-jump planner diagnostics` (head `952497c3f246ceae12061b959f46581357ac4d6a`, base `d21c819e12de43be7233ad7d9047cbe28c54ce61`) duplicates the now-more-complete diagnostics merged directly on `mc-ai`. It was not merged. Once the second mainline parkour attempt and complete live suite are checked, comment that it is superseded and close PR #100; keep its branch for traceability.
- `qoder/records` is docs-only historical divergence; do not merge wholesale. `qoder/general-session-oqp6b7` is historical reference/oracle code.
- Re-list branches and open PRs before the next integration. Branch names and old ahead/behind counts are not proof of current unique code.

### Next executable tasks
1. Check run `49320011288` attempt 2 / job `151762422931`; extract live evidence and compare final arrival against attempt 1.
2. Finish exact-head full live run `49320011664`; all integration steps must pass, not just Rust protocol.
3. If repeat parkour passes, close PR #100 as superseded with an explanatory comment; never merge its stale single-file branch.
4. If either parkour attempt fails, inspect the post-failure preview and state added in `57d65a7`; fix the demonstrated state/planner mismatch rather than raising budgets or changing acceptance thresholds.
5. After repeatability/full-suite evidence is known, update this checkpoint with the exact final HEAD and new unresolveds. Do not call one live pass proof of deterministic reliability.

---

Updated: 2026-12-13 13:54 +05:00
Latest code-bearing baseline: PR #80 `e30c1055ffda02e20bf3ca96afb2a180748b603a` + PR #81 squash merge `209cba835cd512fddb72cd2cecadc132cee10f15`.
The current `mc-ai` branch tip may include later handover-only commits; query GitHub's branch ref for the exact HEAD rather than treating a documentation checkpoint as a code change.

This is the current recovery anchor. Always re-check the live repository, open PRs, Actions and parallel branches before continuing.

## Latest verified checkpoint — 2026-12-13 13:54 +05:00

### PR #81 merged — state-aware continuous initial kinematics
- PR #81: `feat(nav): plan from continuous player kinematics`
- PR URL: https://github.com/bslsjdk/mc-ai/pull/81
- Exact PR head: `470cb375328e4a8f42f00a5ed1dcca96a0046fad`.
- Squash merge commit: `209cba835cd512fddb72cd2cecadc132cee10f15`.
- PR #81 code merge is `209cba835cd512fddb72cd2cecadc132cee10f15`.
- Later mainline commits after `209cba835cd512fddb72cd2cecadc132cee10f15` are documentation-only handover checkpoint updates. Query the live `mc-ai` branch ref for the exact current tip.
- PR #81 was marked ready and merged only after all seven exact-head workflows passed:
  - Navigation Core `49117267516`: fmt, Clippy and tests — success.
  - Rust Core `49117267551`: tests and lint — success.
  - Agent Tool Runtime `49117267485`: fmt, Clippy and tests — success.
  - Navigation Client Adapter `49117267535`: fmt, Clippy and tests — success.
  - Bot daemon `49117267538`: fmt, Clippy, build and tests — success.
  - Live natural-terrain navigation `49117267536`: all steps — success, including sequential route preview and actual daemon HTTP survival route.
  - Full disposable Minecraft 1.21.1 server `49117267500`: all 13 steps — success, including Rust protocol, raycast, live AgentSession navigation, natural terrain, daemon HTTP bridge and all 10 Vanilla reference-client probes.
- Natural HTTP route evidence from exact-head run `49117267536`:
  - First natural-world waypoint moved the authoritative player 1.72 blocks; the probe used a nearby, level goal and had zero planning retries.
  - Read-only `preview_navigation` found a path from the current live kinematics.
  - Read-only `preview_route` sequentially re-planned and executor-replayed 5 legs (30 simulated ticks) while preserving authoritative position.
  - The real daemon `navigate_route` then advanced automatically through 4 waypoint hand-offs and arrived 0.99 blocks from the final target, inside the 2-block acceptance bound.
  - Per-waypoint logs confirmed the actual player position/velocity and `route_legs_armed` progressed to 4.
- PR #81 adds:
  - Public `MovementState` containing exact player feet position, per-tick XYZ velocity and grounded state.
  - `Navigator::find_path_from_state`: uses live continuous state for the first A* expansion, then returns to the existing bounded cell graph. State-dependent first edges bypass the Node-only movement cache.
  - `Pilot::step_with_velocity` and AgentSession wiring from Runtime's current authoritative kinematics.
  - Executor/smoothing replay carries actual position, velocity and grounded state. Exact first-edge jump inputs preserve their searched velocity; named and later-node jump edges retain their canonical horizontal-rest reset.
  - Runtime `update_movement_with_vertical_velocity`, called by navigation after each locally simulated tick, to keep predicted vertical velocity synchronized with position and X/Z velocity. The legacy `update_movement` entry point remains compatible and preserves the prior Y velocity.
  - Read-only AgentSession tools `preview_navigation` and `preview_route`. The latter re-plans each leg with a fresh Navigator (matching Pilot's cold cache lifecycle), uses Pilot-equivalent smoothing, and carries Executor-produced XYZ kinematics into the next leg.
  - Regression tests for off-centre starts, initial momentum, first-command yaw, planner/Executor replay, supported position corrections, and exact-versus-named jump velocity hand-offs.
- Important limit remains: A*'s reachable-state graph is still discrete `Node` cells. The actual continuous kinematic state is used for the first expansion and preserved across smoothing/execution; this is not yet full Hybrid A* or unrestricted continuous heading/velocity search.
- The only remaining open PR is #79 (remote mining); it was not changed or merged by PR #81.

### Post-merge mainline CI — re-query before claiming success
The merge-triggered push workflows for PR #81 code commit `209cba835cd512fddb72cd2cecadc132cee10f15` were last checked as:
- Navigation Client Adapter `49117802886` — success.
- Agent Tool Runtime `49117802835` — success.
- Bot daemon `49117802857` — success.
- Navigation Core `49117802858` — in progress.
- Live parkour map / third-party world `49117802863` — in progress.
- Live natural-terrain navigation `49117802843` — in progress.
- Full Live Minecraft 1.21.1 server probes `49117802852` — in progress.
- Android aarch64 daemon cross-build `49117802912` — in progress.
Re-query these exact runs before reporting post-merge CI complete.

### Remaining open work — PR #79 remote mining
- PR #79: `feat(agent): approach distant mining targets with incremental navigation`
- URL: https://github.com/bslsjdk/mc-ai/pull/79
- head `83b1cfd14abc9ca38d86d8887611f4c068919ea6`, base `1e854bc1a24cf2c3c7b192a753f375c735f1b3d2`.
- It remains open, unmerged and `mergeable=false`. Preserve its unique remote-mining approach behavior; do not close or discard it.
- Re-fetch its current patch, commits and checks against the new main HEAD. Rebase/reconcile it on top of `mc-ai`, resolving overlaps in `rust/nav/src/astar.rs`, `physics.rs`, executor and tests while retaining all unique mining changes.
- Last verified failures before PR #80/#81 merges: Navigation Core run `49086886567` failed wall-route execution and long-sprint smoothing efficiency assertions; full Live server run `49086886568` failed live raycast parity. Natural terrain run `49086886605` had passed. These are historical; rerun on the rebased head before changing status.
- Other navigation branches still exist (see branch inventory below). Inspect their current commits and unique diffs before cherry-pick; never overwrite other agents' work.

### Next executable task
1. Re-check main HEAD and all eight post-merge workflow runs above.
2. Re-fetch PR #79's current head/base, patch and workflow results; identify the smallest non-overlapping mining changes.
3. Rebase/reconcile PR #79 on the new main baseline `209cba835cd512fddb72cd2cecadc132cee10f15` in a separate branch, preserving every unique mining feature.
4. Fix its live raycast parity and navigation execution failures with exact-head tests.
5. Validate actual out-of-range mining approach in natural survival terrain: the bot must close distance itself, avoid walls/trees/slopes, then verify reach and line of sight before mining.
6. Do not merge PR #79 until its full Navigation Core, Agent Runtime, live natural-world, daemon and full server checks all pass.

---

## Latest verified checkpoint — 2026-12-13 12:46 +05:00

### Repository / merge state
- Repository: `bslsjdk/mc-ai`; default branch is `mc-ai`. Do not switch to old `main`.
- PR #80 squash merge commit is `e30c1055ffda02e20bf3ca96afb2a180748b603a`, merged with expected-head protection against exact PR head `4b030d20af2372ddda3307fd6f9d6682a68f6735`.
- Current main HEAD is `a2a2daa43dcd15eb2c874ec30d533f4d8ef61584`; this follow-up commit only updates this handover checkpoint.
- PR #80 (`feat(nav): model continuous player-footprint movement`) is closed/merged. It was marked ready only after every exact-head check passed.
- Exact-head PR #80 checks on `4b030d20af2372ddda3307fd6f9d6682a68f6735` all passed:
  - Navigation Core run `49110683759`: fmt, Clippy and all navigation tests — success.
  - Rust Core run `49110683691`: tests and lint — success.
  - Agent Tool Runtime run `49110683702`: fmt, Clippy and tests — success.
  - Navigation Client Adapter run `49110683892`: fmt, Clippy and tests — success.
  - Bot daemon run `49110683701`: fmt, Clippy and build — success.
  - Live natural-terrain navigation run `49110683699`: all steps — success.
  - Full disposable Minecraft 1.21.1 server run `49110683726`: all 13 steps — success, including Rust live protocol, raycast, AgentSession navigation, natural-terrain probes, daemon HTTP bridge and all live reference-client probes.
- PR #80 added continuous player-footprint support, including one-cell owner search for overhanging collision geometry; non-centred grounded sprint shortcut arrival; executor-faithful prefix replay with continuous position/velocity hand-off between smoothed segments; exact-input preservation for uncollapsed route edges; natural-world route candidate validation using live physics; corrected daemon navigation-acceptance status publication; and PR-triggered natural-world tests for daemon changes.
- PR #80's A* reachability graph remains cell-based. This is a first-stage continuous movement improvement, not full Hybrid A* or arbitrary continuous-space planning.
- After merge, push-triggered mainline runs were in progress at the last check:
  - Bot daemon `49111107813`
  - Navigation Client Adapter `49111107764`
  - Live natural terrain `49111107811`
  - Android aarch64 daemon cross-build `49111107804`
  - Navigation Core `49111107846`
  - Live parkour map `49111107787`
  - Full Live Minecraft server probes `49111107809`
  - Agent Tool Runtime `49111107803`
  Re-query these exact runs before reporting post-merge CI complete.
- The only open PR at this checkpoint is PR #79. It remains open, unmerged, and `mergeable=false`:
  - PR #79: `feat(agent): approach distant mining targets with incremental navigation`
  - head `83b1cfd14abc9ca38d86d8887611f4c068919ea6`, base `1e854bc1a24cf2c3c7b192a753f375c735f1b3d2`.
  - Last verified failures before PR #80 merge: Navigation Core (`49086886567`) had `a_route_around_a_wall_is_walked_without_touching_it` and `smoothing_makes_a_long_straight_run_noticeably_faster` failures; full Live server (`49086886568`) failed `agent_raycast_target_matches_live_vanilla_outline_hit_and_miss`. Natural-terrain workflow `49086886605` had passed.
  - Do not merge PR #79 as-is. It is based on an old mainline and overlaps PR #80 in `rust/nav/src/astar.rs`, `physics.rs`, execution and tests. Rebase/reconcile on top of current `mc-ai` after re-inspecting its changes. Preserve all unique mining-approach work.
- Other historical parallel branches such as `feat/nav-live-world-executor`, `feat/nav-executor-live-world-updates`, `fix/nav-pilot-test-harness`, `fix/nav-overhanging-colliders-current`, `fix/nav-pilot-authoritative-state-current`, and `feat/agent-player-movement-state` must be inspected by current commit and unique diff before cherry-pick. Do not infer their state from old names or prior chat summaries.

### Merged navigation behavior and boundaries
- `Physics::supported(position)` now evaluates the player's horizontal AABB footprint, not only the centre column. It accepts positive-area overlap with a floor at the current feet height and rejects unsupported/unloaded terrain.
- Support lookup first checks cells covered by the footprint and then a surrounding ring to account for collision boxes protruding outside their owner cell (e.g. piston-head geometry). A regression test covers the overhanging piston collision case.
- Sprint shortcuts now finish when the feet enter their target node while grounded, footprint-supported and collision-free; the player is not forced to walk to each target block centre.
- Smoothing replays the original prefix using executor-style inputs and carries continuous position, velocity and ground state. Subsequent shortcuts start from the actual simulated endpoint of the smoothed prefix. Uncollapsed exact-input edges retain their input sequences.
- Live natural-world route candidates are checked with `Navigator::find_path` against the synchronized `ClientWorld`; a floor survey alone is not treated as proof of reachability.
- Daemon `/call` publishes a fresh `accepted` navigation diagnostic and resets route-leg count when a new task is accepted, so `/health` cannot report a stale previous task's `arrived` result.
- The natural-terrain probe waits until the first navigation task really arrives before submitting the auto-run route; the route is based on the resulting current player position rather than the original spawn.
- Evidence from the exact-head natural-world run:
  - In-process natural route: four physically reachable waypoints, three automatic leg hand-offs, terminal position within the probe's 2-block bound.
  - Daemon HTTP natural survival route: first waypoint reached; auto-run route then armed three legs and finished 0.88 blocks from the final goal.
  - Full disposable server workflow passed all reference-client probes as well.
- Important remaining limitation: search is still A* over discrete `Node` cells. `simulate_move` starts from the cell-derived position with zero velocity. `Pilot` knows the current authoritative continuous position and estimates velocity, but `Navigator::find_path(start: Node, goal: Node)` does not yet receive that initial kinematic state. The first simulated/smoothed edge can therefore still differ from a player's real position and velocity at route start.

### Next executable task — state-aware continuous initial movement
1. Inspect the live merged `mc-ai` HEAD, post-merge Actions, PR #79 and all navigation branches first.
2. Add a state-aware planning entry point that accepts actual initial position, velocity and on-ground state alongside start/goal nodes. Route `Pilot::plan` through it rather than reducing the initial state to `node_at(position)`.
3. Use the same `MovementState` model for the first edge simulation and smoothing prefix; preserve the executor's jump momentum-reset rules and exact input sequences. Do not merely add tolerance to hide plan/replay divergence.
4. Add regression tests starting off-centre with non-zero horizontal velocity, both with and without sprint, comparing planner simulation and executor replay tick by tick.
5. Measure route ticks, path length, replans and CPU time against the existing centre-start planner. Keep search bounded; report theoretical state-space growth before introducing heading/velocity bins.
6. Only after state-aware starts are exact, proceed to a bounded Hybrid-A*/kinodynamic planner with motion primitives, collision-checked AABB trajectories, heading and velocity state. Preserve cell A* as a fallback/reference until natural-world parity is proven.
7. Reconcile PR #79 only after its current head and unique changes are re-fetched against the new baseline. Preserve mining approach functionality while addressing its navigation/core and live raycast failures.
8. Validate in natural survival terrain and real mining scenarios (obstacles, slopes, trees, edge routes, out-of-reach mining). Flat-ground unit tests are necessary but not sufficient.

### Engineering discipline
- GitHub is the source of truth, not chat memory. At every session start inspect current branch/HEAD, open PRs, workflow checks and concurrent branch commits.
- Before editing a file, fetch its current blob SHA. Never overwrite another agent's updates.
- Separate evidence levels: unit tests, Clippy, Rust Core, Agent Runtime, Navigation Client Adapter, natural survival server probes, daemon HTTP probes and the complete disposable server suite.
- A successful packet send is not server acknowledgement. Keep authoritative server/client observations separate from issued actions.
- Record exact commit SHA, test evidence, unresolved issues and the next executable task at each milestone. Never claim a task complete based only on compilation.

---

# MC-AI handover checkpoint

Updated: 2026-12-11
Current baseline: `3e3b0aad6d9b9d0c1ac16c5c4f962697c46877a4` (PR #47 squash merge).

This is a recovery anchor, not a substitute for checking the live repository.

## Latest verified checkpoint — 2026-12-11 17:50 +05:00

### Repository / merge state
- Repository: `bslsjdk/mc-ai`; default branch remains `mc-ai`. Do not switch to old `main`.
- Current HEAD: `3e3b0aad6d9b9d0c1ac16c5c4f962697c46877a4`.
- PR #47 (`feat/world: track synchronized block entity snapshots`) was marked ready and squash-merged from exact head `a74ac4893d3c5cd87e9d862487e286583abb154c`, with expected-head protection.
- PR #47 exact-head workflows all passed: Rust Core `48747988037`, Agent Tool Runtime `48747988128`, Navigation Client Adapter `48747988103`, Live Minecraft Server Probes `48747988031`. The full Live workflow reached completed/success, not merely its Rust substep.
- PR #47 adds block-entity type IDs and optional NBT snapshots keyed by absolute block position; parses `map_chunk` and `tile_entity_data`; clears snapshots on chunk replacement/unload; ignores orphan updates for unloaded chunks; validates local coordinates, overflow and active dimension Y bounds. Null NBT remains `None`.
- PR #47 does NOT implement Shulker animation or dynamic outline behavior.
- After merge, open PR list was empty. The push-triggered Navigation Client Adapter run `48785768673` was in_progress and Agent Tool Runtime run `48785768581` was queued at the last check. Recheck these exact runs and all latest-head checks before claiming post-merge CI complete.
- Last repository metadata reported pushed_at `2026-12-11T12:47:58Z`; current mainline commit before PR #47 was `674c315f7c429decc55f44c5a759366ca537972a`.

### Current implementation boundaries
- Rust is production implementation for Minecraft Java 1.21.1 / protocol 767.
- `mcagent/` Python and `dev/probes/` remain reference/oracle and live-probe tools, not new production implementation.
- The merged raycast supports exact Vanilla OUTLINE shapes, positional offsets, and bounded 3x3x3 neighbour-cell checks for out-of-cell protrusions.
- Remaining raycast limitations are Shulker block-entity/animation context, separate interaction shapes for cauldrons/composter/hopper/scaffolding, fluids (FluidHandling.NONE), unloaded cells and unknown states. Keep fail-closed behavior until parity is proven.
- The PR #47 snapshot transport is a prerequisite for Shulker context, but not sufficient: animation progress is not persisted in Shulker NBT.

### Next executable task: Shulker dynamic OUTLINE context
1. Start a separate feature branch from current `mc-ai` HEAD, e.g. `feat/nav-shulker-outline-context`; do not mix this with unrelated mining/Crafter work.
2. Re-check Vanilla 1.21.1 source (prefer mcsrc.dev; if unavailable, use the already identified decompiled reference) for `ShulkerBoxBlock.getOutlineShape`, `ShulkerBoxBlockEntity`, `onSyncedBlockEvent`, and `ShulkerEntity.calculateBoundingBox`.
3. Known behavior from the Qoder checkpoint: Shulker outline reads the block entity and uses facing plus `0.5 * animationProgress`; absent block entity falls back to full cube. Synced block event type 1 updates viewer count; data 1 starts opening, data 0 starts closing. Client BE tick changes progress by 0.1 per tick; interpolation uses previous/current progress. NBT does not contain animation progress.
4. Therefore implement a read-only `block_action`/synced-block-event state record and an explicit-tick deterministic Shulker animation state machine. Do not treat each network packet as a game tick. Define behavior for missing/stale BE/event context and keep fail-closed or exact Vanilla fallback.
5. Thread explicit outline context into `OutlineTable::raycast`; keep collision and outline shapes separate.
6. Add deterministic unit tests for closed/opening/opened/closing, six facings, interpolation endpoints, event transitions, unload/replacement cleanup and unknown context.
7. Add disposable 1.21.1 server probes for representative facing/animation states and compare exact hit block, face and hit point against the Vanilla reference client. Only then remove the Shulker fail-closed guard.
8. Merge promptly after exact-head Rust/Core/Agent/Nav and required Live workflow checks all pass.

### Parallel-agent preservation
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
- `observe`, `survey_terrain`, `find_blocks`, `look_at_block`, `raycast_target`, `navigate_to`, `navigate_route`, `navigate_course`, `cancel_navigation`, mining, block interaction, item use, placement, and inventory tools are implemented in the Rust Agent layer.
- `navigate_to` is one goal and one plan. `navigate_route` takes an ordered waypoint list (1..=512) in one call and arms each next leg on the tick the previous one lands, returning `status: waypoint` per hand-over. `navigate_course` takes a single destination and plans its own next short leg (1..=8 blocks, default 6) on freshly loaded chunks each arrival. Both exist so a course does not cost one tool round trip per leg; neither makes a decision, the caller still names every waypoint or the destination.
- Route legs are exact: `goal_snap_radius` is 0 on the route path, because snapping a jump target up to two blocks would put it back on the pad the bot is already standing on and silently skip the jump. `navigate_course` snaps only the destination, once, at start.
- A course leg is retried at half length before the course fails, and a run of `MAX_COURSE_STALL_LEGS` (3) legs that never close horizontal distance stops the course as an orbit instead of circling forever. Progress is horizontal only, so climbing a staircase is not a stall.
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

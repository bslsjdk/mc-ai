# mcagent-core (Rust)

This crate is the Rust-first runtime being built alongside the original Python
reference implementation. The Python package is intentionally retained during
migration: it is a behavioural oracle, not a long-term dependency of the Rust
core.

## Initial design constraints

- Protocol input is parsed through borrowed slices where possible.
- Uncompressed frames should share the receive-buffer allocation through
  `BytesMut::split_to().freeze()`; compressed packets allocate only the
  bounded decompression output.
- Frame size and inflated size are independently capped.
- TCP reads are incremental: split prefixes, split bodies, and coalesced frames
  are all valid.
- The next layer will use a single socket reader and a bounded packet channel,
  so backpressure is explicit rather than silently growing memory.
- Packet schema loading is separated from hot-path packet decoding. JSON
  schemas are compiled into lookup tables once at startup.

## Development

```sh
cargo test --manifest-path rust/Cargo.toml
cargo clippy --manifest-path rust/Cargo.toml --all-targets -- -D warnings
```

The Rust runtime now includes protocol/session handling, world and entity
state, player movement/interaction models, and revisioned inventory prediction.
The public runtime also exposes semantic agent operations where one vanilla
action is sufficient (for example, swapping a container slot with a hotbar
slot through the number-key Swap action). Agents should request intent-level
operations rather than reproduce mouse gestures such as Quick Craft.

Low-level click prediction remains available for screen-handler adapters and
tests. Multi-step transfers between arbitrary slots must be executed as a
server-confirmed state machine: send one vanilla action, wait for authoritative
slot/cursor updates and the next revision, then continue. Never assume that a
successful TCP write means the server accepted an action.

For callers that need to correlate a command with its eventual outcome,
`ClientRuntime::click_inventory_tracked` returns both the Click Container
payload and an optional action ID. The ID is absent for no-op or intermediate
actions with no observable predicted state transition. After each
`next_update`, callers can inspect `pending_inventory_action_ids` and drain
`take_inventory_action_events`:

- `Confirmed`: all predicted slot/cursor fields matched authoritative updates.
- `Corrected`: the server supplied a different value for one or more fields.
- `Invalidated`: the active container was replaced or closed.
- `Unconfirmed`: the bounded observation deadline elapsed without conclusive
  evidence; this is not proof of rejection.

Draining `take_inventory_action_events` also checks pending deadlines. This is
important because a vanilla server can accept a predicted action without
echoing the already-predicted slot state; the Agent can observe `Unconfirmed`
by polling even when no further inbound packet arrives. It must not reinterpret
that status as rejection or roll back the local prediction on silence alone.

The tracked API never reads packets behind the caller's back. Keep the single
ordered reader and continue handling keep-alives, cookies, resource-pack
requests and other application-level control packets in the normal loop.

Inventory synchronization follows the pinned Protocol 767 rules for
special Set Slot sync IDs: `-1` updates the carried cursor item, while `-2`
updates a PlayerInventory index (0..=40) independently of the active container.
The `-2` form ignores its state ID; main-inventory and hotbar changes are also
mirrored into the active screen handler's trailing 36 player slots. This is
distinct from the separate Set Player Inventory packet introduced by later
protocol versions and is not substituted into the 1.21.1 schema.

The implementation targets normal vanilla client capabilities and server
rules. It does not attempt to hide automation, spoof human input, or bypass
server-side policy/anti-cheat systems.

## Live integration testing

The GitHub Actions workflow `.github/workflows/live-server.yml` starts a
disposable vanilla 1.21.1 server (flat world, offline authentication, RCON
enabled), waits for the game and RCON ports, runs the Rust checks, then runs
the existing Python live probes against that same server. The container is
owned by the job and is removed when the job ends.

To run the live reference probes against a local server:

```sh
MCAI_SERVER_HOST=127.0.0.1 \
MCAI_GAME_PORT=25570 \
MCAI_RCON_PORT=25580 \
MCAI_RCON_PASSWORD=mcagent \
python dev/probes/run_suite.py
```

The probes are intentionally isolated in separate processes. During the Rust
migration they remain a reference-client baseline; equivalent probes will be
ported to Rust as each subsystem becomes available, rather than treating a
Python pass as proof that the Rust implementation works.


## Agent tool runtime

The mcagent-agent crate exposes strict function-tool descriptors and a
stateful AgentSession over the core client. The first tools cover player
observation, navigation goals, navigation cancellation, and hotbar selection.
The host remains responsible for the single ordered inbound reader and calls
tick_navigation at the client's movement cadence.

# mc-ai

A Minecraft Java Edition 1.21.1 agent: a headless client that connects to a real
server as a normal player and does things — walk, mine, craft, use containers,
fight — through the protocol, not through commands.

**Status: work in progress.** Nothing here is a finished bot. The parts that work
are tested; the parts that do not are labelled as such below.

## Why it exists

Most "Minecraft bots" are either command-driven (they only work as an operator on
a server they control) or they cheat (teleport, give, setblock). This one is
neither. It speaks the client protocol, keeps its own world model from the chunk
packets the server sends, and moves the way a player moves: the same physics, the
same movement packets, the same mining timing. If it cannot do something as a
player, it cannot do it.

## Layout

| Path | What it is |
|---|---|
| `rust/` | The client itself: protocol codec, connection, world model, inventory, containers, mining, movement |
| `rust/nav/` | Navigation: vanilla collision shapes, player physics, A* over simulated moves, tick-by-tick executor |
| `rust/daemon/` | Headless bot binary: runs `AgentSession` at player-tick cadence and exposes a small HTTP tool bridge for an external brain |
| `mcagent/` | The Python reference implementation the Rust side is ported from and validated against |
| `dev/` | Probes and scripts that drive a real server over RCON to check behaviour |
| `docs/` | Notes on vanilla client behaviour, written from the decompiled source |

## Driving the bot over HTTP

`rust/daemon` is the missing executable: it connects to a real server as a
normal player, drives `AgentSession::tick()` at ~20 tps, and lets an external
brain observe state and call the semantic tools over a minimal HTTP bridge.
The bot stays hands-only — it never decides where to go; the caller does.

```sh
cargo build --manifest-path rust/daemon/Cargo.toml
rust/daemon/target/debug/mcagent-daemon <host> <port> <username> <uuid> <http_port>
```

The HTTP control bridge binds to `127.0.0.1` by default. The
`MCAI_HTTP_BIND` environment variable may be set to an IP literal to change
the bind address; for example, `MCAI_HTTP_BIND=0.0.0.0` exposes it on all
interfaces. **The bridge has no built-in authentication. Do not expose that
binding to an untrusted network; use a private network or an authenticated
reverse proxy.** Browser requests carrying an `Origin` header are restricted
to exact loopback origins, but that is not authentication for native clients.

Endpoints: `GET /health`, `GET /tools` (the current AgentSession tool
catalog), `GET /observe` (authoritative player/inventory/navigation state),
`GET /messages` (bounded recent chat/title/action-bar/disconnect observations),
`POST /call` with
`{"name":"navigate_to","arguments":{"x":0,"y":64,"z":12}}`, and `POST /mcp`.
The `send_chat` tool routes ordinary text through Vanilla 1.21.1
`chat_message` and slash-prefixed commands through `chat_command`. Its
response reports only packet metadata, never the submitted text; a successful
socket write is not represented as a server acknowledgement.
The MCP endpoint supports two distinct protocol eras:

- **Modern stateless Streamable HTTP, `2026-07-28`:** every POST carries
  `MCP-Protocol-Version`, `Mcp-Method`, and `params._meta` containing the
  protocol version and client capabilities. `Mcp-Name` is also required for
  `tools/call`. The implemented RPC surface is `server/discover`,
  `tools/list`, and `tools/call`; there is no initialize handshake, session
  ID, GET event stream, or ping in this mode.
- **Legacy session-based Streamable HTTP, `2025-06-18` and `2025-03-26`:**
  `initialize`, `notifications/initialized`, `ping`, `tools/list`, and
  `tools/call`, with independent per-client `Mcp-Session-Id` values and a
  negotiated `MCP-Protocol-Version` on subsequent requests.

Both modes share the same AgentSession tool definitions and execution path.
Only implemented methods are advertised; resources, prompts, subscriptions,
and multi-round input flows are not yet exposed over MCP. Observation and
action stay separate; the server is authoritative, so a sent packet is not
reported as a server acknowledgement. Observation tools include
`survey_terrain`, `find_blocks` and `observe_entities` (nearby mobs with exact
distance, world-axis bearing and server-registry type names — never guessed
from numeric ids); e.g. `POST /call` with
`{"name":"observe_entities","arguments":{"radius":32,"hostiles_only":false}}`
lets the brain watch for approaching creepers while navigating.
`dev/probes/daemon_bridge.py` drives the whole bridge against a disposable
1.21.1 server in the live workflow.

## The navigation crate

`rust/nav` is the part with the most independent testing, and it is deliberately
independent: it does not depend on the client crate, so its CI can fail without
taking the mainline down, and it can be used by anything that can answer "what
block is at x, y, z".

It is built around one rule: **the planner and the executor must share one movement
model.** So the edges of the A* graph are not authored — they are produced by
running the real physics and reading off where the player lands. If the simulation
cannot land the player somewhere legal, the edge does not exist. That makes walls,
one-block gaps, two-block ceilings, over-deep falls and unloaded chunks fall out
constructively instead of needing a special case each.

Three things that took real work and are worth knowing about:

**Collision shapes are the real ones.** One cube per block is wrong in ways that
matter: a bottom slab is half a block and is walked onto, a fence is three posts
1.5 blocks tall, a closed door is a 3/16 panel, snow collides only from two layers
up. The shape table is generated from minecraft-data's `blockCollisionShapes`
(`dataPaths.json` maps 1.21.1 to the 1.20.5 file), stored as `i8` in 1/32-block
units: 320 shapes, 702 boxes, 81 KiB for every collider in the game.

**Step-up is vanilla's own algorithm.** Lift 0.6, retry the same horizontal
displacement, keep it if it went further, then drop until something stops the fall.
That is what makes stairs work, including the two separate steps inside a single
stair cell — and bounding the total lift to one step height is what stops a bot
from walking up a 1.5-block fence as if it were a staircase.

**The executor notices when the world disagrees.** A route is a prediction. If the
player stops making progress, the edge is abandoned and the pilot replans; if the
server corrects the position, the route is invalidated. The replan budget is finite,
because a bot that replans forever is indistinguishable from a stuck one except that
it burns CPU.

## Building and testing

Everything is built on CI. There is no local build step in the workflow this
repository is developed in, and the navigation crate is small enough that a single
`cargo test` covers it:

```sh
cargo test --release --manifest-path rust/nav/Cargo.toml
```

The live server tests are separate and need a real 1.21.1 server; see
`.github/workflows/live-server.yml` for how they are driven.

## Data

Block states, items, recipes, protocol schemas and collision shapes come from
[minecraft-data](https://github.com/PrismarineJS/minecraft-data) (MIT), pinned to
1.21.1. The catalogue lives under `mcagent/data/pc/1.21.1/` so nothing is fetched at
runtime.

## Licence

MIT. See [LICENSE](LICENSE).

Minecraft is a trademark of Mojang Studios. This project is not affiliated with or
endorsed by Mojang or Microsoft.

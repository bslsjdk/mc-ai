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
| `mcagent/` | The Python reference implementation the Rust side is ported from and validated against |
| `dev/` | Probes and scripts that drive a real server over RCON to check behaviour |
| `docs/` | Notes on vanilla client behaviour, written from the decompiled source |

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

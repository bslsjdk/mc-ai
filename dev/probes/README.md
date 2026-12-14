# Live probes

These are the scripts that actually validated the client against a running
server. They are deliberately kept: they are the fastest way to prove a change
did not break the wire format, and each one documents a case that was wrong at
some point.

They are not unit tests. They need a server, they take real wall-clock seconds,
and several of them assert on coordinates that depend on where the bot happens to
spawn. `tests/` holds the parts that can run without a server.

## Server

The probes assume a vanilla 1.21.1 server (or Paper) started with:

```
online-mode=false
enforce-secure-profile=false
network-compression-threshold=256
view-distance=8
spawn-protection=0
enable-rcon=true
rcon.password=mcagent
```

Two instances were used while developing:

| world | game port | RCON | notes |
| --- | --- | --- | --- |
| overworld | 25565 | 25575 | normal terrain, used by `smoke.py` |
| superflat | 25570 | 25580 | flat ground at y=-60, used by everything else |

`server/setup_server.py` is meant to bring exactly this up and is still on the
todo list; until then start the jar by hand with the flags above. Some probes
drive the server through RCON to create the situation they then verify from the
client side, which is the point: the server is the authority and the probe reads
back what the server actually did.

## Probes

| script | what it proves |
| --- | --- |
| `smoke.py` | raw login + configuration + first chunks, no `Bot` layer involved |
| `login_compression_race.py` | 10 joins in a row; catches the compression-threshold race, where `compress` and `login_success` share a TCP segment |
| `movement.py` | walk/sprint distance, block target under crosshair, dig, chat receive, tick budget |
| `actions.py` | chest stash/take with window-slot translation, creative slot write, flight, unsigned chat, tab completion |
| `lifecycle.py` | `close_window` round trip, then death and respawn |
| `death_respawn.py` | the auto-respawn chain with event timings: death detected, respawn sent 1.5 s later, back to full health |
| `nbt_query.py` | `query_block_nbt` on a plain block (no reply NBT) and on a chest (`Items`), plus `query_entity_nbt` |
| `inventory.py` | slot stream decoding straight off the wire |
| `chat.py` | reference-client chat component flattening and the signed-chat packet layout |
| `daemon_bridge.py` | Rust daemon HTTP drive, modern stateless and legacy MCP transports, server-side plain-chat echo, slash-command packet routing, passive perception |
| `command_tree.py` | `declare_commands`: root literals live in `extraNodeData.name`, and the tree a non-op receives is filtered by permission |

## Running

```sh
python3 server/setup_server.py --superflat     # or use the existing /data/server/flat
python3 dev/probes/movement.py
```

Each script prints packet counters and ends with the connection stats dict, in
which `decode_errors` must be 0.

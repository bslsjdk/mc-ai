# Parkour test world

`parkour-volcano.zip` is a third-party Minecraft parkour map, not something we
built. Source: Hielke Maps — **Parkour Volcano** (downloaded copy, 2024-07
snapshot).

- `level.dat` `DataVersion` = 3953 (Minecraft 1.21), `LevelName` = `Parkour Volcano`.
- World root inside the archive is `Parkour Volcano/`; its datapack ships packed
  as `Parkour Volcano/datapacks/main.zip` and the workflow expands it to
  `world/datapacks/main/` because a vanilla server only reads loose folders.
- Spawn `(0, 162, -1)`; the map's own datapack teleports joining players into
  its lobby and exposes a public `restart` scoreboard trigger that puts the
  player on the course start pad at feet `(-1, 147, 85)`.
- The course is hand-built over lava: a plaza, then a chain of `infested_stone`
  and `oak_leaves` pads between x -6..26, y 141..158, z 60..89.

Why it is here: the previous `parkour-1.21.1.zip`
(Snake-EyE-12/Minecraft-InfiniteParkour) is a *runtime generated* infinite
parkour — its datapack `setblock`s the next platform every tick, so the static
chunk data only holds the first four pads. It cannot prove continuous complex
geometry. Parkour Volcano is a static, hand-built map whose whole course is
present in the chunk data, so the probe can read real geometry and run a long
consecutive route.

Route used by `dev/probes/daemon_parkour.py`: 29 jumps extracted from the map's
chunk data (standable-cell scan, then pad-to-pad hops with gap <= 3.6, dy in
-2..+1 and sampled straight-line air clearance), starting on the map's own
restart pad. Every waypoint's two air blocks and solid support were verified
against the map file.

Licence: the upstream map is a public community map share; this copy is kept
only for automated testing.

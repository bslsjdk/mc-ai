# Parkour test world

`parkour-1.21.1.zip` is a third-party Minecraft parkour map, not something we
built. Source: https://github.com/Snake-EyE-12/Minecraft-InfiniteParkour
(`InfiniteParkour.zip`, `main` branch).

- `level.dat` `DataVersion` = 3955, which is exactly Minecraft 1.21.1.
- Level name `Parkour`, spawn `(0, -60, 0)`.
- Contains 3 infinite parkour runs plus its own datapack under `Parkour/datapacks/`.

Why it is here: hand-built flat corridors only prove the bot can walk. A real
parkour map proves it can clear gaps, climb steps and chain jumps on geometry a
human designed. The live workflow unpacks this into the server's `world/` so the
probe navigates a real course instead of a synthetic one.

Licence: the upstream repository is a public map share; this copy is kept only
for automated testing.

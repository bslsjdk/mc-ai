# Vanilla 1.21.1 outline data

This directory contains a pinned extractor for the **outline shapes** used by
Vanilla 1.21.1 block targeting. It is deliberately separate from
`rust/nav/data/block_table.json`, which contains collision shapes for movement.

## Reproduce

Use Python 3.10+, JDK 21+, and curl:

```sh
python3 tools/outline-data/generate.py --work-dir /tmp/mcai-outline
```

The generator downloads the Mojang 1.21.1 server bundle and official server
mappings, checks both pinned SHA-1 hashes, checks the bundle's embedded
SHA-256 hashes, then asks the bundled vanilla classes for every block state's
outline shape. It verifies each extracted registry ID, state ID, block name,
and property combination against `mcagent/data/pc/1.21.1/blocks.json`; held-item
alternatives are verified against `items.json`.

The output is `rust/nav/data/block_outline_table.json`. The workflow
`.github/workflows/generate-outline-data.yml` runs the same generator on this
feature branch and commits the generated table when it changes.

## Important limits recorded in the asset

The extractor audits whether an outline reads the world or non-held-item
`CollisionContext` methods, records non-empty interaction shapes, records
position-dependent offset limits, and records outline boxes that can extend
outside their block cell. Those are not silently treated as ordinary static
boxes. The runtime raycaster must fail closed for a state whose context or
interaction behavior has not yet been modeled.

This first data asset does not claim that the Rust raycaster is already
equivalent to the full Vanilla interaction pipeline. The interaction layer
must also match the current player's shape context, positional offset,
fluid policy, and any special interaction-shape behavior before it can be
used to drive a click.

## Attribution

`Extract.java` and the adapted generation logic are based on the MIT-licensed
`RosegoldMC/minecraft-data.cr` block-outline extractor. The upstream MIT
license is included in this directory.

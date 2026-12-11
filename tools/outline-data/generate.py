#!/usr/bin/env python3

import argparse
import hashlib
import itertools
import json
import math
import os
from pathlib import Path, PurePosixPath
import shutil
import subprocess
import tempfile
import zipfile


SOURCES = {
    # Mojang-published Minecraft 1.21.1 server bundle and official mappings.
    "1.21.1": ("59353fb40c36d304f2035d51e7d6e6baa98dc05c", "03f8985492bda0afc0898465341eb0acef35f570"),
}
SCRIPT = Path(__file__).resolve().parent
ROOT = SCRIPT.parents[1]
DATA = ROOT / "mcagent/data/pc"
OFFSET_SAMPLE_POSITIONS = (
    (0, 0, 0),
    (91, 17, -31),
    (-22, 65, 100),
    (7, 0, 12),
)


def fetch(path, sha1):
    if not path.exists():
        path.parent.mkdir(parents=True, exist_ok=True)
        url = f"https://piston-data.mojang.com/v1/objects/{sha1}/{path.name}"
        staging = path.with_suffix(path.suffix + ".part")
        try:
            subprocess.run(["curl", "-q", "--fail", "--silent", "--show-error", "--location", "--proto", "=https",
                            "--proto-redir", "=https", "--max-time", "120", "--output", staging, url], check=True)
            verify_hash(staging, "sha1", sha1)
            staging.replace(path)
        finally:
            staging.unlink(missing_ok=True)
    else:
        verify_hash(path, "sha1", sha1)
    return path


def verify_hash(path, algorithm, expected):
    digest = hashlib.new(algorithm)
    with path.open("rb") as file:
        for chunk in iter(lambda: file.read(1 << 20), b""):
            digest.update(chunk)
    if digest.hexdigest() != expected:
        raise ValueError(f"{algorithm} mismatch: {path}")


def classpath(bundle, directory, version):
    result = []
    with zipfile.ZipFile(bundle) as archive:
        for kind in ("versions", "libraries"):
            entries = archive.read(f"META-INF/{kind}.list").decode().splitlines()
            if not entries:
                raise ValueError(f"Missing bundled {kind} in {bundle}")
            for line in entries:
                digest, name, relative = line.split("\t")
                entry = PurePosixPath(relative)
                if entry.is_absolute() or ".." in entry.parts or entry.suffix != ".jar":
                    raise ValueError(f"Unexpected bundle entry: {relative}")
                if kind == "versions" and (len(entries) != 1 or name != version):
                    raise ValueError(f"Unexpected bundled Minecraft version {name}")
                path = directory / kind / entry
                path.parent.mkdir(parents=True, exist_ok=True)
                with archive.open(f"META-INF/{kind}/{relative}") as source, path.open("xb") as file:
                    shutil.copyfileobj(source, file)
                verify_hash(path, "sha256", digest)
                result.append(path)
    return result


def bare_name(name):
    namespace, value = name.split(":", 1)
    if namespace != "minecraft" or not value:
        raise ValueError(f"Not a vanilla registry key: {name}")
    return value


def numbers(raw):
    return tuple(number(value) for value in raw.rstrip(",").split(",")) if raw else ()


def number(raw):
    value = float(raw)
    if not math.isfinite(value):
        raise ValueError(f"Invalid outline coordinate: {raw}")
    return int(value) if value.is_integer() else value


def boxes(raw):
    coords = numbers(raw)
    result = tuple(coords[i:i + 6] for i in range(0, len(coords), 6))
    for box in result:
        if len(box) != 6 or any(lo >= hi for lo, hi in zip(box[:3], box[3:])):
            raise ValueError(f"Invalid shape box: {box}")
    return result


def state_properties(block):
    properties = block["states"]
    values = [prop.get("values", ["true", "false"] if prop["type"] == "bool" else []) for prop in properties]
    if any(len(vals) != prop["num_values"] for vals, prop in zip(values, properties)):
        raise ValueError(f"Incomplete shard state properties for {block['name']}")
    return [tuple(sorted(zip((prop["name"] for prop in properties), combo))) for combo in itertools.product(*values)]


def read_assets(version, path, audit_lines):
    blocks = json.loads((DATA / "1.21.1/blocks.json").read_text())
    items = {item["name"]: item["id"] for item in json.loads((DATA / "1.21.1/items.json").read_text())}
    shapes = {(): 0, ((0, 0, 0, 1, 1, 1),): 1}
    asset = {"shapes": None, "blocks": [], "offsets": [], "offsetSamples": [], "held": [], "raycastShapes": []}
    property_order_differences = []
    extended = set()
    raw_raycast_shapes = []
    state_count = 0
    with path.open() as rows:
        for block_id, block in enumerate(blocks):
            name = block["name"]
            expected = state_properties(block)
            observed = []
            state_shapes = []
            for state_id in range(block["minStateId"], block["maxStateId"] + 1):
                row = next(rows, "").rstrip("\n")
                bid, sid, key, props, raw, raw_offset, item, raw_held, raw_offset_samples, raw_raycast = row.split("\t")
                if state_id != state_count or (int(bid), int(sid), bare_name(key)) != (block_id, state_id, name):
                    raise ValueError(f"Registry mismatch for {version} {name}: expected {(block_id, state_id)}, got {row}")
                observed.append(tuple(tuple(prop.split("=", 1)) for prop in props.rstrip(",").split(",") if prop))
                shape = boxes(raw)
                raycast_shape = boxes(raw_raycast)
                if raycast_shape:
                    if any(
                        coordinate < 0.0 or coordinate > 1.0
                        for box in raycast_shape
                        for coordinate in box
                    ):
                        raise ValueError(
                            f"Raycast correction shape leaves its owning cell at {name} state {state_id}; "
                            "extend the bounded DDA model before adding it"
                        )
                    raw_raycast_shapes.append((state_id, raycast_shape))
                horizontal, vertical = numbers(raw_offset) if raw_offset else (0, 0)
                if raw_offset:
                    if horizontal < 0 or vertical < 0:
                        raise ValueError(f"Negative outline offset maximum for {name} state {state_id}")
                    asset["offsets"].append((state_id, horizontal, vertical))
                    samples = [numbers(sample) for sample in raw_offset_samples.split(";") if sample]
                    if len(samples) != len(OFFSET_SAMPLE_POSITIONS) or any(len(sample) != 3 for sample in samples):
                        raise ValueError(f"Missing or invalid vanilla offset samples for {name} state {state_id}")
                    asset["offsetSamples"].append((state_id, samples))
                elif raw_offset_samples:
                    raise ValueError(f"Unexpected offset samples without an outline offset for {name} state {state_id}")
                state_shapes.append(shapes.setdefault(shape, len(shapes)))
                candidates = [shape]
                if item:
                    item = bare_name(item)
                    if item not in items:
                        raise ValueError(f"Unknown held item {item} for {name} state {state_id}")
                    held_shape = boxes(raw_held)
                    asset["held"].append((state_id, items[item], item, shapes.setdefault(held_shape, len(shapes))))
                    candidates.append(held_shape)
                shift = min(horizontal, 0.25)
                for candidate in candidates:
                    for x1, y1, z1, x2, y2, z2 in candidate:
                        lo, hi = min(x1 - shift, y1 - vertical, z1 - shift), max(x2 + shift, y2, z2 + shift)
                        if lo < 0 or hi > 1:
                            extended.add(name)
                state_count += 1
            if observed != expected:
                if sorted(observed) != sorted(expected):
                    raise ValueError(f"State property coverage mismatch for {version} {name}")
                property_order_differences.append(name)
            asset["blocks"].append(state_shapes[:1] if len(set(state_shapes)) == 1 else state_shapes)
        if rows.readline():
            raise ValueError(f"Unexpected extra vanilla states for {version}")
    raycast_state_ids = [state_id for state_id, _ in raw_raycast_shapes]
    if len(raycast_state_ids) != 59 or raycast_state_ids != sorted(set(raycast_state_ids)):
        raise ValueError(
            f"Expected 59 unique Vanilla raycast-correction states, got {len(raycast_state_ids)}"
        )
    for state_id, raycast_shape in raw_raycast_shapes:
        asset["raycastShapes"].append((state_id, shapes.setdefault(raycast_shape, len(shapes))))
    asset["shapes"] = list(shapes)
    asset["offsetSamplePositions"] = [list(position) for position in OFFSET_SAMPLE_POSITIONS]
    offset_state_ids = [int(row[0]) for row in asset["offsets"]]
    sample_state_ids = [int(row[0]) for row in asset["offsetSamples"]]
    if sample_state_ids != offset_state_ids:
        raise ValueError("Vanilla offset samples do not cover the exact offset-state set")
    expanded = [-1] * state_count
    for block, block_shapes in zip(blocks, asset["blocks"]):
        lo, hi = int(block["minStateId"]), int(block["maxStateId"])
        expected_count = hi - lo + 1
        if len(block_shapes) == 1 and expected_count > 1:
            block_shapes = block_shapes * expected_count
        if len(block_shapes) != expected_count:
            raise ValueError(f"Outline count mismatch for {block['name']}: {len(block_shapes)} vs {expected_count}")
        expanded[lo:hi + 1] = block_shapes
    if any(shape_id < 0 for shape_id in expanded):
        raise ValueError("At least one vanilla state has no generated outline shape")
    def names_from_audit(prefix):
        for line in audit_lines:
            if line.startswith(prefix):
                return {
                    token.rsplit(":", 1)[-1]
                    for token in line.rsplit(": ", 1)[-1].split()
                    if token.startswith("minecraft:")
                }
        return set()

    def states_for_names(names):
        return [
            state_id
            for block in blocks
            if block["name"] in names
            for state_id in range(int(block["minStateId"]), int(block["maxStateId"]) + 1)
        ]

    world_names = names_from_audit("outline reads world:")
    out_of_cell_names = set(extended)
    asset["stateShapes"] = expanded
    asset["maxState"] = state_count - 1
    asset["formatVersion"] = 1
    asset["minecraftVersion"] = version
    asset["outOfCellOutlines"] = sorted(extended)
    asset["propertyOrderDifferences"] = sorted(property_order_differences)
    raycast_names = names_from_audit("nonempty raycast shape")
    expected_raycast_names = {
        "cauldron",
        "water_cauldron",
        "lava_cauldron",
        "powder_snow_cauldron",
        "composter",
        "hopper",
        "scaffolding",
    }
    if raycast_names != expected_raycast_names:
        raise ValueError(f"Unexpected Vanilla raycast-shape block set: {sorted(raycast_names)}")
    unsupported = {
        "worldDependent": states_for_names(world_names),
        "positionalOffset": sorted({int(row[0]) for row in asset["offsets"]}),
        "outOfCell": states_for_names(out_of_cell_names),
    }
    for category, ids in unsupported.items():
        if ids != sorted(set(ids)) or any(state_id < 0 or state_id >= state_count for state_id in ids):
            raise ValueError(f"Invalid {category} state classification")
    held_states = sorted({int(row[0]) for row in asset["held"]})
    if held_states != sorted(set(held_states)) or any(state_id < 0 or state_id >= state_count for state_id in held_states):
        raise ValueError("Invalid held-item context state classification")
    asset["unsupportedStates"] = unsupported
    asset["heldContextStates"] = held_states
    del asset["blocks"]
    print(f"{version}: {state_count} states, {len(blocks)} blocks, {len(shapes)} shapes, "
          f"{len(asset['offsets'])} positional offsets, {len(asset['held'])} held alternatives, "
          f"{len(asset['raycastShapes'])} raycast correction states")
    print(f"  Out-of-cell outlines: {', '.join(sorted(extended))}")
    if property_order_differences:
        print(f"  Shard property order differs from vanilla numeric IDs: {', '.join(property_order_differences)}")
    return asset


def main():
    parser = argparse.ArgumentParser(description="Extract pinned Vanilla 1.21.1 block outline shapes (Python 3.10+, JDK 21+, curl).")
    parser.add_argument("--work-dir", type=Path, required=True, help="scratch directory for downloads and Java runtime")
    parser.add_argument("--check", action="store_true", help="check the generated asset without writing it")
    args = parser.parse_args()
    selected = ["1.21.1"]
    work = args.work_dir.resolve()
    work.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="block-outlines-", dir=work) as directory:
        run = Path(directory)
        subprocess.run(["javac", "-d", run, SCRIPT / "Extract.java"], cwd=run, check=True)
        generated = {}
        for version in dict.fromkeys(selected):
            sha1, mappings_sha1 = SOURCES[version]
            cached = work / f"vanilla-{version}"
            bundle = fetch(cached / "server/server.jar", sha1)
            mappings = fetch(cached / "meta/server.txt", mappings_sha1) if mappings_sha1 else "-"
            vanilla = classpath(bundle, run / version, version)
            data, audit = run / f"{version}.tsv", run / f"{version}.audit"
            subprocess.run(["java", "-cp", os.pathsep.join(map(str, [run, *vanilla])), "rosegold.outlines.Extract",
                            mappings, data, audit], cwd=run, check=True)
            path = run / f"{version}.json"
            audit_lines = audit.read_text(encoding="utf-8").splitlines()
            asset = read_assets(version, data, audit_lines)
            asset["audit"] = audit_lines
            path.write_text(json.dumps(asset, separators=(",", ":"), ensure_ascii=True) + "\n", encoding="utf-8")
            generated[version] = path
            for line in asset["audit"]:
                print(f"  {line}")
        destination = ROOT / "rust/nav/data/block_outline_table.json"
        generated_path = generated["1.21.1"]
        destination.parent.mkdir(parents=True, exist_ok=True)
        if args.check:
            if not destination.exists() or destination.read_bytes() != generated_path.read_bytes():
                raise ValueError(f"Generated asset differs: {destination}")
        else:
            shutil.copyfile(generated_path, destination)


if __name__ == "__main__":
    main()

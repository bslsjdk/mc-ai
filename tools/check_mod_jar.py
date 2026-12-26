#!/usr/bin/env python3
"""Validates the final remapped Fabric mod jar produced by mc-ai-client-fabric."""
import json
import sys
import zipfile

REQUIRED_CLASSES = [
    "io/mcai/api/McAiPlugin.class",
    "io/mcai/core/PluginManager.class",
    "io/mcai/runtime/RuntimeAdapter.class",
    "io/mcai/runtime/AbstractRuntimeAdapter.class",
    "io/mcai/fabric/McAiFabricClient.class",
    "io/mcai/fabric/FabricRuntimeAdapter.class",
    "io/mcai/fabric/McAiRuntimePlugin.class",
]


def fail(message):
    print(f"FAIL: {message}")
    sys.exit(1)


def main():
    if len(sys.argv) != 2:
        fail("usage: check_mod_jar.py <mod.jar>")
    jar = sys.argv[1]
    try:
        z = zipfile.ZipFile(jar)
    except Exception as exc:  # noqa: BLE001
        fail(f"cannot open jar {jar}: {exc}")
    names = set(z.namelist())
    if "fabric.mod.json" not in names:
        fail("fabric.mod.json missing from jar")
    meta = json.loads(z.read("fabric.mod.json").decode("utf-8"))
    if meta.get("id") != "mc-ai":
        fail(f"unexpected mod id: {meta.get('id')}")
    if meta.get("environment") != "client":
        fail(f"unexpected environment: {meta.get('environment')}")
    entry = meta.get("entrypoints", {}).get("client", [])
    if entry != ["io.mcai.fabric.McAiFabricClient"]:
        fail(f"unexpected client entrypoint: {entry}")
    depends = meta.get("depends", {})
    for key in ("fabricloader", "minecraft", "java", "fabric-api"):
        if key not in depends:
            fail(f"missing dependency {key} in fabric.mod.json")
    if not isinstance(meta.get("version"), str) or "${" in meta["version"]:
        fail(f"version was not expanded: {meta.get('version')}")
    for cls in REQUIRED_CLASSES:
        if cls not in names:
            fail(f"missing bundled class: {cls}")
    # The production jar must be intermediary-mapped, not a development (named) jar.
    fabric_bytes = z.read("io/mcai/fabric/McAiFabricClient.class")
    intermediary = fabric_bytes.count(b"net/minecraft/class_")
    named = fabric_bytes.count(b"net/minecraft/client/MinecraftClient")
    if intermediary == 0:
        fail("jar is not intermediary-mapped (no net/minecraft/class_ references)")
    if named != 0:
        fail("jar still contains named Minecraft references (development jar?)")
    print(f"OK: {jar} mod={meta['id']} version={meta['version']} entries={len(names)} "
          f"intermediaryRefs={intermediary}")


if __name__ == "__main__":
    main()

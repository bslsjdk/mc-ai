#!/usr/bin/env python3
"""Generates the small mapping properties file used by mc-ai-bridge-agent from the official
client mappings (ProGuard format) of a Minecraft version.

Usage: gen_agent_mapping.py <client_mappings.txt> <out.properties>
"""
import sys


def parse(path):
    classes = {}
    cur = None
    with open(path, encoding="utf-8") as handle:
        for raw in handle:
            line = raw.rstrip("\n")
            if not line.strip():
                continue
            if not line.startswith(" ") and " -> " in line:
                left, right = line.split(" -> ")
                cur = {"orig": left, "obf": right.rstrip(":"), "fields": {}, "methods": {}}
                classes[left] = cur
            elif line.startswith("    ") and cur is not None and " -> " in line:
                left, right = line.strip().split(" -> ")
                if "(" in left:
                    # [line:line:]returnType name(args) -> obf
                    sig = left.split(" ", 1)[1]
                    cur["methods"][sig] = right
                else:
                    # type name -> obf
                    parts = left.split(" ")
                    cur["fields"][parts[-1]] = right
    return classes


def need(classes, name):
    if name not in classes:
        raise SystemExit("missing class in mappings: " + name)
    return classes[name]


def main():
    if len(sys.argv) != 3:
        raise SystemExit("usage: gen_agent_mapping.py <client_mappings.txt> <out.properties>")
    classes = parse(sys.argv[1])
    out = []

    def put(key, value):
        out.append(f"{key}={value}")

    mc = need(classes, "net.minecraft.client.Minecraft")
    put("minecraft.class", mc["obf"])
    put("minecraft.tick", mc["methods"]["tick()"])
    put("minecraft.runTick", mc["methods"]["runTick(boolean)"])
    put("minecraft.playerField", mc["fields"]["player"])
    put("minecraft.levelField", mc["fields"]["level"])
    put("minecraft.screenField", mc["fields"]["screen"])

    lp = need(classes, "net.minecraft.client.player.LocalPlayer")
    put("localplayer.class", lp["obf"])
    put("localplayer.inputField", lp["fields"]["input"])

    inp = need(classes, "net.minecraft.client.player.Input")
    put("input.class", inp["obf"])
    for field in ("leftImpulse", "forwardImpulse", "up", "jumping"):
        put("input." + field, inp["fields"][field])

    ent = need(classes, "net.minecraft.world.entity.Entity")
    put("entity.class", ent["obf"])
    for method in ("getX", "getY", "getZ", "getDeltaMovement", "getYRot", "getXRot", "onGround"):
        put("entity." + method, ent["methods"][method + "()"])

    vec = need(classes, "net.minecraft.world.phys.Vec3")
    put("vec3.class", vec["obf"])
    for field in ("x", "y", "z"):
        put("vec3." + field, vec["fields"][field])

    with open(sys.argv[2], "w", encoding="utf-8") as handle:
        handle.write("# generated from official client mappings; do not edit\n")
        handle.write("\n".join(out) + "\n")
    print(f"wrote {len(out)} mapping entries to {sys.argv[2]}")


if __name__ == "__main__":
    main()

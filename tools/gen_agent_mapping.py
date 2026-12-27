#!/usr/bin/env python3
"""Generates the small mapping properties file used by mc-ai-bridge-agent from the official
client mappings (ProGuard format) of a Minecraft version.

Usage: gen_agent_mapping.py <client_mappings.txt> <out.properties>
"""
import re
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
                cur = {"orig": left, "obf": right.rstrip(":"), "fields": {}, "methods": {}, "members_raw": []}
                classes[left] = cur
            elif line.startswith("    ") and cur is not None and " -> " in line:
                left, right = line.strip().split(" -> ")
                left = re.sub(r"^\d+:\d+:", "", left)
                cur["members_raw"].append((left, right))
                if "(" in left:
                    # [line:line:]returnType name(args) -> obf
                    sig = left.split(" ", 1)[1]
                    cur["methods"][sig] = right
                else:
                    # type name -> obf
                    parts = left.split(" ")
                    cur["fields"][parts[-1]] = right
    return classes


def pick(cls, prefix):
    for left, right in cls["members_raw"]:
        if left.startswith(prefix):
            return right
    raise SystemExit(f"missing member in {cls['orig']}: {prefix}")


def pick_method(cls, name):
    for left, right in cls["members_raw"]:
        if re.search(r"(^|\s)" + re.escape(name) + r"\(\)$", left):
            return right
    raise SystemExit(f"missing method {name}() in {cls['orig']}")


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

    level = need(classes, "net.minecraft.client.multiplayer.ClientLevel")
    put("level.class", level["obf"])
    put("level.getChunkSource", pick(level, "net.minecraft.client.multiplayer.ClientChunkCache getChunkSource"))
    put("level.getBlockState", pick(need(classes, "net.minecraft.world.level.Level"), "net.minecraft.world.level.block.state.BlockState getBlockState"))

    bp = need(classes, "net.minecraft.core.BlockPos")
    put("blockpos.class", bp["obf"])
    vec3i = need(classes, "net.minecraft.core.Vec3i")
    put("vec3i.class", vec3i["obf"])
    for getter in ("getX", "getY", "getZ"):
        put("vec3i." + getter, vec3i["methods"][getter + "()"])

    bs = need(classes, "net.minecraft.world.level.block.state.BlockState")
    put("blockstate.class", bs["obf"])
    bsb = need(classes, "net.minecraft.world.level.block.state.BlockBehaviour$BlockStateBase")
    put("blockstate.getBlock", pick(bsb, "net.minecraft.world.level.block.Block getBlock()"))
    put("blockstate.getCollisionShape", pick(bsb, "net.minecraft.world.phys.shapes.VoxelShape getCollisionShape(net.minecraft.world.level.BlockGetter,net.minecraft.core.BlockPos,net.minecraft.world.phys.shapes.CollisionContext)"))
    put("blockstate.isAir", bsb["methods"]["isAir()"])
    put("blockgetter.class", need(classes, "net.minecraft.world.level.BlockGetter")["obf"])
    cc = need(classes, "net.minecraft.world.phys.shapes.CollisionContext")
    put("collisioncontext.class", cc["obf"])
    put("collisioncontext.empty", cc["methods"]["empty()"])
    vs = need(classes, "net.minecraft.world.phys.shapes.VoxelShape")
    put("voxelshape.class", vs["obf"])
    put("voxelshape.toAabbs", vs["methods"]["toAabbs()"])
    aabb = need(classes, "net.minecraft.world.phys.AABB")
    put("aabb.class", aabb["obf"])
    for field in ("minX", "minY", "minZ", "maxX", "maxY", "maxZ"):
        put("aabb." + field, aabb["fields"][field])
    block = need(classes, "net.minecraft.world.level.block.Block")
    put("block.class", block["obf"])
    put("block.getFriction", block["methods"]["getFriction()"])
    put("block.getSpeedFactor", block["methods"]["getSpeedFactor()"])
    put("block.getJumpFactor", block["methods"]["getJumpFactor()"])
    ccm = need(classes, "net.minecraft.client.multiplayer.ClientChunkCache")
    put("clientchunkcache.class", ccm["obf"])
    put("clientchunkcache.getChunk", pick(ccm, "net.minecraft.world.level.chunk.LevelChunk getChunk"))
    cs = need(classes, "net.minecraft.world.level.chunk.status.ChunkStatus")
    put("chunkstatus.class", cs["obf"])
    put("chunkstatus.FULL", cs["fields"]["FULL"])

    lvl = need(classes, "net.minecraft.world.level.Level")
    put("level.dimension", pick(lvl, "net.minecraft.resources.ResourceKey dimension()"))
    rk = need(classes, "net.minecraft.resources.ResourceKey")
    put("resourcekey.class", rk["obf"])
    put("resourcekey.location", pick(rk, "net.minecraft.resources.ResourceLocation location()"))
    lha = need(classes, "net.minecraft.world.level.LevelHeightAccessor")
    put("levelheight.class", lha["obf"])
    put("levelheight.getMinBuildHeight", pick(lha, "int getMinBuildHeight()"))
    put("levelheight.getMaxBuildHeight", pick(lha, "int getMaxBuildHeight()"))

    put("level.entitiesForRendering", pick(level, "java.lang.Iterable entitiesForRendering()"))
    ent2 = need(classes, "net.minecraft.world.entity.Entity")
    for method in ("getId", "getType", "getX", "getY", "getZ", "getDeltaMovement", "getBbWidth",
                   "getBbHeight", "isAlive", "isRemoved"):
        put("entity." + method, pick_method(ent2, method))
    put("registry.class", need(classes, "net.minecraft.core.Registry")["obf"])
    put("registry.getKey", pick(need(classes, "net.minecraft.core.Registry"), "net.minecraft.resources.ResourceLocation getKey("))
    bir = need(classes, "net.minecraft.core.registries.BuiltInRegistries")
    put("builtinregistries.class", bir["obf"])
    put("builtinregistries.ENTITY_TYPE", bir["fields"]["ENTITY_TYPE"])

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

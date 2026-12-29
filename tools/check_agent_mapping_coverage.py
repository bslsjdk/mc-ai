#!/usr/bin/env python3
"""Static check: every mapping key referenced by mc-ai-bridge-agent sources exists in a generated
agent mapping properties file. Also reports keys present in the mapping but not referenced.

Usage: check_agent_mapping_coverage.py <agent-mapping.properties> <bridge-agent-src-dir>
"""
import pathlib
import re
import sys

KEY_PATTERN = re.compile(r'(?:required|mappingProperty)\("([a-zA-Z0-9_.-]+)"\)|MAPPING\.getProperty\("([a-zA-Z0-9_.-]+)"\)')
# packet hook keys are built dynamically as packetlistener.<handler>[.desc]
PACKET_DYNAMIC = {"packetlistener."}
# 1.21.1 vs 26.3 alternate key sets (resolved conditionally in BridgeHooks).
ALTERNATE_KEYS = {
    "minecraft.screenField", "minecraft.guiField", "gui.screen", "gui.setScreen",
    "input.leftImpulse", "input.forwardImpulse", "input.up", "input.jumping", "input.shiftKeyDown",
    "input.keyPresses", "input.moveVector", "inputstate.class", "inputstate.moveClass",
    "levelheight.getMinBuildHeight", "levelheight.getMaxBuildHeight",
    "levelheight.getMinY", "levelheight.getMaxY",
    "localplayer.drop", "localplayer.startUsingItem", "gamemode.dropItem", "minecraft.startUseItem",
    "localplayer.isHandsBusy", "localplayer.isUsingItem", "localplayer.getUseItemRemainingTicks",
    "minecraft.hitResultField", "gamemode.isDestroying", "gamemode.ensureHasSentCarriedItem",
    "gamemode.carriedIndexField", "gamemode.interact.arity", "entityhitresult.class",
    "player.experienceLevel", "player.experienceProgress", "player.totalExperience",
    "itemstack.getDamageValue", "itemstack.getMaxDamage", "itemstack.getEnchantments",
    "itemstack.getComponents", "datacomponentmap.get", "datacomponentgetter.class", "datacomponentgetter.get", "component.getString",
    "itemenchantments.entrySet", "itemenchantments.class", "enchantment.description",
    "datacomponents.class", "datacomponents.CUSTOM_NAME", "builtinregistries.ENCHANTMENT",
    "registry.byId", "level.registryAccess", "registryaccess.class", "registryaccess.registryOrThrow",
    "registries.ENCHANTMENT", "idmap.class", "idmap.byId", "serverboundrenameitempacket.class",
    "localplayer.connection", "packetlistener.send",
    "levelrenderer.class", "levelrenderer.allChanged", "levelrenderer.tick", "particleengine.class",
    "particleengine.tick",
    "gamemode.clickMenuButton", "enchantmentmenu.class", "enchantmentmenu.costs",
    "enchantmentmenu.enchantClue", "enchantmentmenu.levelClue", "anvilmenu.class",
    "anvilmenu.setItemName", "builtinregistries.ENCHANTMENT", "registry.byId", "minecraft.optionsField", "options.keyUse", "keymapping.class",
    "keymapping.setDown", "keymapping.isDown", "gamemode.interact", "gamemode.click",
    "containerinput.class", "containerinput.PICKUP", "containerinput.QUICK_MOVE",
    "containerinput.SWAP", "containerinput.CLONE", "containerinput.THROW",
    "containerinput.QUICK_CRAFT", "containerinput.PICKUP_ALL", "containermenu.containerId",
    "audio.library.class", "audio.library.init", "soundengine.class", "soundengine.loadLibrary",
}


def main():
    if len(sys.argv) != 3:
        raise SystemExit("usage: check_agent_mapping_coverage.py <mapping.properties> <bridge-agent-src-dir>")
    mapping_path = pathlib.Path(sys.argv[1])
    src_dir = pathlib.Path(sys.argv[2])
    used = set()
    for path in sorted(src_dir.rglob("*.java")):
        text = path.read_text(encoding="utf-8")
        for match in KEY_PATTERN.finditer(text):
            key = match.group(1) or match.group(2)
            used.add(key)
    present = set()
    for line in mapping_path.read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if not line or line.startswith("#") or "=" not in line:
            continue
        present.add(line.split("=", 1)[0].strip())
    missing = sorted(k for k in used if k not in present and k not in PACKET_DYNAMIC)
    unexpected = [k for k in missing if k not in ALTERNATE_KEYS]
    conditional = [k for k in missing if k in ALTERNATE_KEYS]
    unused = sorted(k for k in present if k not in used and k not in PACKET_DYNAMIC
                    and not k.startswith("packetlistener.") and k not in ALTERNATE_KEYS
                    and not k.endswith(".ctor") and k not in {"blockupdate.getBlockState", "localplayer.class"})
    print(f"source_keys={len(used)} mapping_keys={len(present)} missing={len(missing)} "
          f"missing_unexpected={len(unexpected)} missing_conditional={len(conditional)} unused={len(unused)}")
    if unexpected:
        print("MISSING_UNEXPECTED: " + ", ".join(unexpected))
    if conditional:
        print("MISSING_CONDITIONAL(alternate version keys): " + ", ".join(conditional))
    if unused:
        print("UNUSED: " + ", ".join(unused))
    # packetlistener.<handler> and .desc are checked separately as pairs.
    handlers = ("handleBlockUpdate", "handleChunkBlocksUpdate", "handleLevelChunkWithLight", "handleForgetLevelChunk")
    missing_packets = []
    for handler in handlers:
        if "packetlistener." + handler not in present or "packetlistener." + handler + ".desc" not in present:
            missing_packets.append(handler)
    if missing_packets:
        print("MISSING_PACKET_HOOKS: " + ", ".join(missing_packets))
    sys.exit(1 if unexpected or missing_packets else 0)


if __name__ == "__main__":
    main()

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


def pick_args(cls, name):
    for left, right in cls["members_raw"]:
        if re.search(r"(^|\s)" + re.escape(name) + r"\(", left):
            return right
    raise SystemExit(f"missing method {name}(...) in {cls['orig']}")


def pick_ctor(cls, args):
    for left, right in cls["members_raw"]:
        if left.startswith("void <init>(" + args + ")"):
            return right
    raise SystemExit(f"missing constructor ({args}) in {cls['orig']}")


def need(classes, name):
    if name not in classes:
        raise SystemExit("missing class in mappings: " + name)
    return classes[name]


def has_class(classes, name):
    return name in classes


def try_pick(cls, prefix):
    try:
        return pick(cls, prefix)
    except SystemExit:
        return None


def try_pick_args(cls, name):
    try:
        return pick_args(cls, name)
    except SystemExit:
        return None


def try_pick_method(cls, name):
    try:
        return pick_method(cls, name)
    except SystemExit:
        return None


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
    start_use = try_pick_method(mc, "startUseItem")
    if start_use is not None:
        put("minecraft.startUseItem", start_use)
    put("minecraft.playerField", mc["fields"]["player"])
    put("minecraft.levelField", mc["fields"]["level"])
    if "screen" in mc["fields"]:
        put("minecraft.screenField", mc["fields"]["screen"])
        put("minecraft.setScreen", pick_args(mc, "setScreen"))
    else:
        # 26.3: screen moved to Minecraft.gui; setScreen -> setScreenAndShow
        gui = need(classes, "net.minecraft.client.gui.Gui")
        put("minecraft.guiField", mc["fields"]["gui"])
        put("gui.screen", pick_method(gui, "screen"))
        put("gui.setScreen", pick_args(gui, "setScreen"))
        put("minecraft.setScreen", pick_args(mc, "setScreenAndShow"))
    put("minecraft.gameMode", mc["fields"]["gameMode"])
    if "options" in mc["fields"]:
        put("minecraft.optionsField", mc["fields"]["options"])
    options = classes.get("net.minecraft.client.Options")
    if options is not None and "keyUse" in options["fields"]:
        put("options.keyUse", options["fields"]["keyUse"])
    keymapping = classes.get("net.minecraft.client.KeyMapping")
    if keymapping is not None:
        set_down = try_pick_args(keymapping, "setDown")
        if set_down is not None:
            put("keymapping.class", keymapping["obf"])
            put("keymapping.setDown", set_down)
            is_down = try_pick_method(keymapping, "isDown")
            if is_down is not None:
                put("keymapping.isDown", is_down)
    inv = need(classes, "net.minecraft.client.gui.screens.inventory.InventoryScreen")
    put("inventoryscreen.class", inv["obf"])

    lp = need(classes, "net.minecraft.client.player.LocalPlayer")
    put("localplayer.class", lp["obf"])
    put("localplayer.inputField", lp["fields"]["input"])
    if "drop(boolean)" in lp["methods"]:
        put("localplayer.drop", lp["methods"]["drop(boolean)"])
    start_using = try_pick_args(lp, "startUsingItem")
    if start_using is not None:
        put("localplayer.startUsingItem", start_using)
    busy = try_pick_method(lp, "isHandsBusy")
    if busy is not None:
        put("localplayer.isHandsBusy", busy)
    using = try_pick_method(lp, "isUsingItem")
    if using is not None:
        put("localplayer.isUsingItem", using)
    remaining = try_pick_method(lp, "getUseItemRemainingTicks")
    if remaining is not None:
        put("localplayer.getUseItemRemainingTicks", remaining)
    mc_hit = mc["fields"].get("hitResult")
    if mc_hit is not None:
        put("minecraft.hitResultField", mc_hit)

    if has_class(classes, "net.minecraft.client.player.Input"):
        inp = need(classes, "net.minecraft.client.player.Input")
        put("input.class", inp["obf"])
        for field in ("leftImpulse", "forwardImpulse", "up", "jumping", "shiftKeyDown"):
            put("input." + field, inp["fields"][field])
    else:
        # 26.3: LocalPlayer.input is ClientInput (keyPresses record + moveVector Vec2)
        for name in ("net.minecraft.client.player.ClientInput", "net.minecraft.world.entity.player.Input"):
            need(classes, name)
        ci = need(classes, "net.minecraft.client.player.ClientInput")
        put("input.class", ci["obf"])
        put("input.keyPresses", ci["fields"]["keyPresses"])
        put("input.moveVector", ci["fields"]["moveVector"])
        put("inputstate.class", need(classes, "net.minecraft.world.entity.player.Input")["obf"])
        put("inputstate.moveClass", need(classes, "net.minecraft.world.phys.Vec2")["obf"])

    ent = need(classes, "net.minecraft.world.entity.Entity")
    put("entity.class", ent["obf"])
    for method in ("getX", "getY", "getZ", "getDeltaMovement", "getYRot", "getXRot", "onGround",
                   "isInWater", "isInLava", "isSwimming", "isPassenger",
                   "getGravity", "maxUpStep", "getBlockPosBelowThatAffectsMyMovement",
                   "isCrouching", "isSprinting", "getEyeHeight"):
        put("entity." + method, ent["methods"][method + "()"])
    for method in ("setYRot", "setXRot", "setSprinting"):
        put("entity." + method, pick_args(ent, method))
    living = need(classes, "net.minecraft.world.entity.LivingEntity")
    put("livingentity.class", living["obf"])
    living_remaining = try_pick_method(living, "getUseItemRemainingTicks")
    if living_remaining is not None:
        put("localplayer.getUseItemRemainingTicks", living_remaining)
    living_using = try_pick_method(living, "isUsingItem")
    if living_using is not None and "localplayer.isUsingItem" not in [line.split("=", 1)[0] for line in out]:
        put("localplayer.isUsingItem", living_using)
    put("livingentity.isFallFlying", pick_method(living, "isFallFlying"))
    is_sleeping = try_pick_args(living, "isSleeping")
    if is_sleeping is not None:
        put("livingentity.isSleeping", is_sleeping)
    fft = try_pick(living, "int getFallFlyingTicks()")
    if fft is not None:
        put("livingentity.getFallFlyingTicks", fft)
    gm = need(classes, "net.minecraft.client.multiplayer.MultiPlayerGameMode")
    put("gamemode.class", gm["obf"])
    drop_item = try_pick_args(gm, "dropItem")
    if drop_item is not None:
        put("gamemode.dropItem", drop_item)
    put("gamemode.useItem", pick_args(gm, "useItem"))
    put("gamemode.useItemOn", pick_args(gm, "useItemOn"))
    put("gamemode.attack", pick_args(gm, "attack"))
    # container slot click: 1.21.1 handleInventoryMouseClick(...,ClickType,...), 26.3 handleContainerInput(...,ContainerInput,...)
    click_name = try_pick_args(gm, "handleInventoryMouseClick")
    click_type_name = None
    if click_name is not None:
        click_type_name = "net.minecraft.world.inventory.ClickType"
    else:
        click_name = try_pick_args(gm, "handleContainerInput")
        click_type_name = "net.minecraft.world.inventory.ContainerInput"
    if click_name is not None and has_class(classes, click_type_name):
        click_type = need(classes, click_type_name)
        put("gamemode.click", click_name)
    release_use = try_pick_args(gm, "releaseUsingItem")
    if release_use is not None:
        put("gamemode.releaseUsingItem", release_use)
    click_button = try_pick_args(gm, "handleInventoryButtonClick")
    if click_button is not None:
        put("gamemode.clickMenuButton", click_button)
    player_mode = try_pick_method(gm, "getPlayerMode")
    if player_mode is not None:
        put("gamemode.getPlayerMode", player_mode)
    sbp_name = "net.minecraft.network.protocol.game.ServerboundSetBeaconPacket"
    if has_class(classes, sbp_name):
        sbp = need(classes, sbp_name)
        put("serverboundsetbeaconpacket.class", sbp["obf"])
        put("serverboundsetbeaconpacket.ctor", pick_ctor(sbp, "java.util.Optional,java.util.Optional"))
    mobeff_name = "net.minecraft.world.effect.MobEffects"
    if has_class(classes, mobeff_name):
        me = need(classes, mobeff_name)
        put("mobeffects.class", me["obf"])
        speed_field = me["fields"].get("SPEED", me["fields"].get("MOVEMENT_SPEED"))
        if speed_field is not None:
            put("mobeffects.speed", speed_field)
    tm_name = "net.minecraft.client.renderer.texture.TextureManager"
    if has_class(classes, tm_name):
        tm = need(classes, tm_name)
        tm_reload = try_pick_args(tm, "reload")
        if tm_reload is not None:
            put("texturemanager.class", tm["obf"])
            put("texturemanager.reload", tm_reload)
    mm_model_name = "net.minecraft.client.resources.model.ModelManager"
    if has_class(classes, mm_model_name):
        mm_model = need(classes, mm_model_name)
        put("modelmanager.class", mm_model["obf"])
        lbm = try_pick(mm_model, "java.util.concurrent.CompletableFuture loadBlockModels(net.minecraft.server.packs.resources.ResourceManager,java.util.concurrent.Executor)")
        if lbm is not None:
            put("modelmanager.loadBlockModels", lbm)
    bpc_name = "net.minecraft.world.item.context.BlockPlaceContext"
    if has_class(classes, bpc_name):
        bpc = need(classes, bpc_name)
        put("blockplacecontext.class", bpc["obf"])
        put("blockplacecontext.ctor", pick_ctor(bpc, "net.minecraft.world.entity.player.Player,net.minecraft.world.InteractionHand,net.minecraft.world.item.ItemStack,net.minecraft.world.phys.BlockHitResult"))
        bpc_can = try_pick_method(bpc, "canPlace")
        if bpc_can is not None:
            put("blockplacecontext.canPlace", bpc_can)
        bpc_pos = try_pick_method(bpc, "getClickedPos")
        if bpc_pos is not None:
            put("blockplacecontext.getClickedPos", bpc_pos)
    bi_name = "net.minecraft.world.item.BlockItem"
    if has_class(classes, bi_name) and has_class(classes, bpc_name):
        bi = need(classes, bi_name)
        put("blockitem.class", bi["obf"])
        gps = try_pick(bi, "net.minecraft.world.level.block.state.BlockState getPlacementState(net.minecraft.world.item.context.BlockPlaceContext)")
        if gps is not None:
            put("blockitem.getPlacementState", gps)
        upd = try_pick(bi, "net.minecraft.world.item.context.BlockPlaceContext updatePlacementContext(net.minecraft.world.item.context.BlockPlaceContext)")
        if upd is not None:
            put("blockitem.updatePlacementContext", upd)
        cp = try_pick(bi, "boolean canPlace(net.minecraft.world.item.context.BlockPlaceContext,net.minecraft.world.level.block.state.BlockState)")
        if cp is not None:
            put("blockitem.canPlace", cp)
    if has_class(classes, "net.minecraft.client.gui.screens.ReceivingLevelScreen"):
        put("receivingscreen.class", need(classes, "net.minecraft.client.gui.screens.ReceivingLevelScreen")["obf"])
    if has_class(classes, "net.minecraft.network.protocol.game.ServerboundClientCommandPacket"):
        cc = need(classes, "net.minecraft.network.protocol.game.ServerboundClientCommandPacket")
        put("clientcommand.class", cc["obf"])
        if "net.minecraft.network.protocol.game.ServerboundClientCommandPacket$Action" in classes:
            cca = need(classes, "net.minecraft.network.protocol.game.ServerboundClientCommandPacket$Action")
            put("clientcommand.action", cca["obf"])
            if "PERFORM_RESPAWN" in cca["fields"]:
                put("clientcommand.PERFORM_RESPAWN", cca["fields"]["PERFORM_RESPAWN"])
        put("containerinput.class", click_type["obf"])
        for click_name_key in ("PICKUP", "QUICK_MOVE", "SWAP", "CLONE", "THROW", "QUICK_CRAFT", "PICKUP_ALL"):
            if click_name_key in click_type["fields"]:
                put("containerinput." + click_name_key, click_type["fields"][click_name_key])
    interact_name = try_pick(gm,
            "net.minecraft.world.InteractionResult interact(net.minecraft.world.entity.player.Player,net.minecraft.world.entity.Entity,net.minecraft.world.InteractionHand)")
    interact_arity = 3
    if interact_name is None:
        interact_name = try_pick(gm,
                "net.minecraft.world.InteractionResult interact(net.minecraft.world.entity.player.Player,net.minecraft.world.entity.Entity,net.minecraft.world.phys.EntityHitResult,net.minecraft.world.InteractionHand)")
        interact_arity = 4
    if interact_name is not None:
        put("gamemode.interact", interact_name)
        put("gamemode.interact.arity", str(interact_arity))
        if interact_arity == 4:
            ehr = need(classes, "net.minecraft.world.phys.EntityHitResult")
            put("entityhitresult.class", ehr["obf"])
    put("gamemode.startDestroyBlock", pick_args(gm, "startDestroyBlock"))
    put("gamemode.continueDestroyBlock", pick_args(gm, "continueDestroyBlock"))
    put("gamemode.stopDestroyBlock", pick_method(gm, "stopDestroyBlock"))
    destroying = try_pick_method(gm, "isDestroying")
    if destroying is not None:
        put("gamemode.isDestroying", destroying)
    ensure_carried = try_pick_method(gm, "ensureHasSentCarriedItem")
    if ensure_carried is not None:
        put("gamemode.ensureHasSentCarriedItem", ensure_carried)
    if "carriedIndex" in gm["fields"]:
        put("gamemode.carriedIndexField", gm["fields"]["carriedIndex"])
    hand = need(classes, "net.minecraft.world.InteractionHand")
    put("interactionhand.class", hand["obf"])
    put("interactionhand.MAIN_HAND", hand["fields"]["MAIN_HAND"])
    put("interactionhand.OFF_HAND", hand["fields"]["OFF_HAND"])
    direction = need(classes, "net.minecraft.core.Direction")
    put("direction.class", direction["obf"])
    for name in ("DOWN", "UP", "NORTH", "SOUTH", "WEST", "EAST"):
        put("direction." + name, direction["fields"][name])
    bhr = need(classes, "net.minecraft.world.phys.BlockHitResult")
    put("blockhitresult.class", bhr["obf"])
    put("blockhitresult.ctor", pick_ctor(bhr, "net.minecraft.world.phys.Vec3,net.minecraft.core.Direction,net.minecraft.core.BlockPos,boolean"))
    vec = need(classes, "net.minecraft.world.phys.Vec3")
    put("vec3.ctor", pick_ctor(vec, "double,double,double"))
    bp2 = need(classes, "net.minecraft.core.BlockPos")
    put("blockpos.ctor", pick_ctor(bp2, "int,int,int"))
    put("livingentity.getAttributeValue", pick_args(living, "getAttributeValue"))
    for key_name, cls_obj, method_name in (
            ("livingentity.getHealth", living, "getHealth"),
            ("livingentity.getMaxHealth", living, "getMaxHealth"),
            ("livingentity.getActiveEffects", living, "getActiveEffects"),
            ("livingentity.isBlocking", living, "isBlocking")):
        picked = try_pick_method(cls_obj, method_name)
        if picked is not None:
            put(key_name, picked)
    air_entity = need(classes, "net.minecraft.world.entity.Entity")
    air = try_pick_method(air_entity, "getAirSupply")
    if air is not None:
        put("entity.getAirSupply", air)
    water_method = try_pick_method(air_entity, "isInWater")
    if water_method is not None:
        put("entity.isInWater", water_method)
    max_air = try_pick_method(air_entity, "getMaxAirSupply")
    if max_air is not None:
        put("entity.getMaxAirSupply", max_air)
    put("livingentity.getEffect", pick_args(living, "getEffect"))
    put("holder.class", need(classes, "net.minecraft.core.Holder")["obf"])
    attrs = need(classes, "net.minecraft.world.entity.ai.attributes.Attributes")
    put("attributes.class", attrs["obf"])
    put("attributes.JUMP_STRENGTH", attrs["fields"]["JUMP_STRENGTH"])
    put("attributes.MOVEMENT_SPEED", attrs["fields"]["MOVEMENT_SPEED"])
    put("attributes.SNEAKING_SPEED", attrs["fields"]["SNEAKING_SPEED"])
    player = need(classes, "net.minecraft.world.entity.player.Player")
    put("player.class", player["obf"])
    if "foodData" in player["fields"]:
        put("player.foodData", player["fields"]["foodData"])
        food = need(classes, "net.minecraft.world.food.FoodData")
        put("fooddata.class", food["obf"])
        fl = try_pick_method(food, "getFoodLevel")
        if fl is not None:
            put("fooddata.getFoodLevel", fl)
        fs = try_pick_method(food, "getSaturationLevel")
        if fs is not None:
            put("fooddata.getSaturationLevel", fs)
    put("player.getInventory", pick_method(player, "getInventory"))
    for exp_field in ("experienceLevel", "experienceProgress", "totalExperience"):
        if exp_field in player["fields"]:
            put("player." + exp_field, player["fields"][exp_field])
    put("player.containerMenu", player["fields"]["containerMenu"])
    put("player.closeContainer", pick_method(player, "closeContainer"))
    put("containerscreen.class", need(classes, "net.minecraft.client.gui.screens.inventory.ContainerScreen")["obf"])
    menu = need(classes, "net.minecraft.world.inventory.AbstractContainerMenu")
    put("containermenu.class", menu["obf"])
    put("containermenu.slots", menu["fields"]["slots"])
    if "containerId" in menu["fields"]:
        put("containermenu.containerId", menu["fields"]["containerId"])
    slot = need(classes, "net.minecraft.world.inventory.Slot")
    put("slot.class", slot["obf"])
    put("slot.getItem", pick_method(slot, "getItem"))
    inv = need(classes, "net.minecraft.world.entity.player.Inventory")
    put("inventory.class", inv["obf"])
    put("inventory.items", inv["fields"]["items"])
    put("inventory.selected", inv["fields"]["selected"])
    stack = need(classes, "net.minecraft.world.item.ItemStack")
    put("itemstack.class", stack["obf"])
    put("itemstack.getItem", pick_method(stack, "getItem"))
    put("itemstack.getCount", pick_method(stack, "getCount"))
    put("itemstack.isEmpty", pick_method(stack, "isEmpty"))
    for method_key, method_name in (("itemstack.getDamageValue", "getDamageValue"),
                                    ("itemstack.getMaxDamage", "getMaxDamage"),
                                    ("itemstack.getEnchantments", "getEnchantments"),
                                    ("itemstack.getComponents", "getComponents")):
        picked = try_pick_method(stack, method_name)
        if picked is not None:
            put(method_key, picked)
    for key_name, cls_name, meth_name in (
            ("component.getString", "net.minecraft.network.chat.Component", "getString"),
            ("itemenchantments.entrySet", "net.minecraft.world.item.enchantment.ItemEnchantments", "entrySet"),
            ("enchantment.description", "net.minecraft.world.item.enchantment.Enchantment", "description")):
        if has_class(classes, cls_name):
            picked = try_pick_method(need(classes, cls_name), meth_name)
            if picked is not None:
                put(key_name, picked)
    for ckey, cname in (("component", "net.minecraft.network.chat.Component"),
                        ("datacomponenttype", "net.minecraft.core.component.DataComponentType"),
                        ("datacomponentmap", "net.minecraft.core.component.DataComponentMap"),
                        ("enchantment", "net.minecraft.world.item.enchantment.Enchantment")):
        if has_class(classes, cname):
            put(ckey + ".class", need(classes, cname)["obf"])
    if has_class(classes, "net.minecraft.world.level.Level"):
        lvl_cls = need(classes, "net.minecraft.world.level.Level")
        put("worldlevel.class", lvl_cls["obf"])
        picked = try_pick_method(lvl_cls, "registryAccess")
        if picked is not None:
            put("level.registryAccess", picked)
    if has_class(classes, "net.minecraft.core.RegistryAccess"):
        ra = need(classes, "net.minecraft.core.RegistryAccess")
        put("registryaccess.class", ra["obf"])
        for rkey, rsig in (
                ("registryOrThrow", "net.minecraft.core.Registry registryOrThrow(net.minecraft.resources.ResourceKey)"),
                ("lookupOrThrow", "net.minecraft.core.Registry lookupOrThrow(net.minecraft.resources.ResourceKey)")):
            picked = try_pick(ra, rsig)
            if picked is not None:
                put("registryaccess." + rkey, picked)
    for ckey, cname in (("packet", "net.minecraft.network.protocol.Packet"),):
        if has_class(classes, cname):
            put(ckey + ".class", need(classes, cname)["obf"])
    if has_class(classes, "net.minecraft.core.registries.Registries"):
        regs = need(classes, "net.minecraft.core.registries.Registries")
        put("registries.class", regs["obf"])
        if "ENCHANTMENT" in regs["fields"]:
            put("registries.ENCHANTMENT", regs["fields"]["ENCHANTMENT"])
    if has_class(classes, "net.minecraft.core.IdMap"):
        idmap = need(classes, "net.minecraft.core.IdMap")
        put("idmap.class", idmap["obf"])
        picked = try_pick(idmap, "java.lang.Object byId(int)")
        if picked is not None:
            put("idmap.byId", picked)
    if has_class(classes, "net.minecraft.network.protocol.game.ServerboundRenameItemPacket"):
        sr = need(classes, "net.minecraft.network.protocol.game.ServerboundRenameItemPacket")
        put("serverboundrenameitempacket.class", sr["obf"])
    if "connection" in lp["fields"]:
        put("localplayer.connection", lp["fields"]["connection"])
    has_perm = try_pick_method(lp, "hasPermissions")
    if has_perm is not None:
        put("localplayer.hasPermissions", has_perm)
    if has_class(classes, "net.minecraft.client.multiplayer.ClientPacketListener"):
        plc = need(classes, "net.minecraft.client.multiplayer.ClientPacketListener")
        cmd = try_pick(plc, "void sendCommand(java.lang.String)")
        if cmd is not None:
            put("packetlistener.sendCommand", cmd)
    for send_cls_name in ("net.minecraft.client.multiplayer.ClientCommonPacketListenerImpl",
                          "net.minecraft.client.multiplayer.ClientPacketListener"):
        if has_class(classes, send_cls_name):
            send = try_pick(need(classes, send_cls_name), "void send(net.minecraft.network.protocol.Packet)")
            if send is not None:
                put("packetlistener.send", send)
                break
    if has_class(classes, "net.minecraft.core.component.DataComponentMap"):
        dcm = need(classes, "net.minecraft.core.component.DataComponentMap")
        picked = try_pick(dcm, "java.lang.Object get(net.minecraft.core.component.DataComponentType)")
        if picked is not None:
            put("datacomponentmap.get", picked)
    if has_class(classes, "net.minecraft.core.component.DataComponentGetter"):
        dcg = need(classes, "net.minecraft.core.component.DataComponentGetter")
        picked = try_pick(dcg, "java.lang.Object get(net.minecraft.core.component.DataComponentType)")
        if picked is not None:
            put("datacomponentgetter.class", dcg["obf"])
            put("datacomponentgetter.get", picked)
    if has_class(classes, "net.minecraft.core.component.DataComponents"):
        dcomp = need(classes, "net.minecraft.core.component.DataComponents")
        put("datacomponents.class", dcomp["obf"])
        if "CUSTOM_NAME" in dcomp["fields"]:
            put("datacomponents.CUSTOM_NAME", dcomp["fields"]["CUSTOM_NAME"])
    if has_class(classes, "net.minecraft.world.item.enchantment.ItemEnchantments"):
        put("itemenchantments.class", need(classes, "net.minecraft.world.item.enchantment.ItemEnchantments")["obf"])
    bir_local = need(classes, "net.minecraft.core.registries.BuiltInRegistries")
    if "ENCHANTMENT" in bir_local["fields"]:
        put("builtinregistries.ENCHANTMENT", bir_local["fields"]["ENCHANTMENT"])
    reg_local = need(classes, "net.minecraft.core.Registry")
    by_id = try_pick(reg_local, "java.lang.Object byId(int)")
    if by_id is not None:
        put("registry.byId", by_id)
    if has_class(classes, "net.minecraft.world.inventory.EnchantmentMenu"):
        enchant_menu = need(classes, "net.minecraft.world.inventory.EnchantmentMenu")
        put("enchantmentmenu.class", enchant_menu["obf"])
        for fkey in ("costs", "enchantClue", "levelClue"):
            if fkey in enchant_menu["fields"]:
                put("enchantmentmenu." + fkey, enchant_menu["fields"][fkey])
    if has_class(classes, "net.minecraft.world.inventory.AnvilMenu"):
        anvil_menu = need(classes, "net.minecraft.world.inventory.AnvilMenu")
        put("anvilmenu.class", anvil_menu["obf"])
        anvil_rename = try_pick_args(anvil_menu, "setItemName")
        if anvil_rename is not None:
            put("anvilmenu.setItemName", anvil_rename)
    bir_local = need(classes, "net.minecraft.core.registries.BuiltInRegistries")
    if "ENCHANTMENT" in bir_local["fields"]:
        put("builtinregistries.ENCHANTMENT", bir_local["fields"]["ENCHANTMENT"])
    reg_local = need(classes, "net.minecraft.core.Registry")
    by_id = try_pick_args(reg_local, "byId")
    if by_id is not None:
        put("registry.byId", by_id)
    bir2 = need(classes, "net.minecraft.core.registries.BuiltInRegistries")
    put("builtinregistries.ITEM", bir2["fields"]["ITEM"])
    effects = need(classes, "net.minecraft.world.effect.MobEffects")
    put("mobeffects.class", effects["obf"])
    if "JUMP" in effects["fields"]:
        put("mobeffects.JUMP", effects["fields"]["JUMP"])
    else:
        put("mobeffects.JUMP", effects["fields"]["JUMP_BOOST"])
    effectInstance = need(classes, "net.minecraft.world.effect.MobEffectInstance")
    put("mobeffectinstance.class", effectInstance["obf"])
    put("mobeffectinstance.getAmplifier", pick_method(effectInstance, "getAmplifier"))
    for key_name, method_name in (("mobeffectinstance.getDuration", "getDuration"),
                                  ("mobeffectinstance.getEffect", "getEffect")):
        picked = try_pick_method(effectInstance, method_name)
        if picked is not None:
            put(key_name, picked)
    holder = need(classes, "net.minecraft.core.Holder")
    holder_value = try_pick_method(holder, "value")
    if holder_value is not None:
        put("holder.value", holder_value)
    if "MOB_EFFECT" in bir2["fields"]:
        put("builtinregistries.MOB_EFFECT", bir2["fields"]["MOB_EFFECT"])

    level = need(classes, "net.minecraft.client.multiplayer.ClientLevel")
    put("level.class", level["obf"])
    level_base = need(classes, "net.minecraft.world.level.Level")
    level_accessor = classes.get("net.minecraft.world.level.LevelAccessor")
    for key, cls, sig in [
            ("level.getRainLevel", level_base, "float getRainLevel(float)"),
            ("level.getThunderLevel", level_base, "float getThunderLevel(float)"),
            ("level.getDifficulty", level_accessor if level_accessor is not None else level_base,
             "net.minecraft.world.Difficulty getDifficulty()")]:
        found = try_pick(cls, sig)
        if found is None:
            found = try_pick(level, sig)
        if found is None and cls is not level_base:
            found = try_pick(level_base, sig)
        if found is not None:
            put(key, found)
    # day time: 1.21.1 has Level.getDayTime(); 26.x may only expose LevelAccessor.dayTime().
    day_classes = [level_base, level, level_accessor] if level_accessor is not None else [level_base, level]
    day_found = None
    for sig in ("long getDayTime()", "long dayTime()"):
        for cls in day_classes:
            day_found = try_pick(cls, sig)
            if day_found is not None:
                break
        if day_found is not None:
            break
    if day_found is not None:
        put("level.getDayTime", day_found)
    # 26.x: dayTime()/getDayTime() removed; time comes from ClientLevel.clockManager() + registry WorldClocks.OVERWORLD.
    cm = try_pick(level, "net.minecraft.client.ClientClockManager clockManager()")
    if cm is None:
        cm = try_pick(level, "net.minecraft.world.clock.ClockManager clockManager()")
    if cm is not None and "net.minecraft.world.clock.WorldClocks" in classes:
        put("level.clockManager", cm)
        wc = classes["net.minecraft.world.clock.WorldClocks"]
        if "OVERWORLD" in wc["fields"]:
            put("worldclocks.class", wc["obf"])
            put("worldclocks.OVERWORLD", wc["fields"]["OVERWORLD"])
        for cn in ("net.minecraft.core.RegistryAccess", "net.minecraft.core.HolderGetter",
                   "net.minecraft.core.HolderGetter$Provider"):
            rg = classes.get(cn)
            if rg is None:
                continue
            got = try_pick(rg, "net.minecraft.core.Holder$Reference getOrThrow(net.minecraft.resources.ResourceKey)")
            if got is not None:
                put("registry.getOrThrow", got)
                break
        cc = classes.get("net.minecraft.client.ClientClockManager")
        if cc is not None:
            gi = try_pick(cc, "net.minecraft.client.ClientClockManager$ClientClockInstance getInstance(net.minecraft.core.Holder)")
            if gi is None:
                gi = try_pick(cc, "net.minecraft.world.clock.ClockInstance getInstance(net.minecraft.core.Holder)")
            if gi is not None:
                put("clockmanager.getInstance", gi)
        ci = classes.get("net.minecraft.client.ClientClockManager$ClientClockInstance")
        if ci is not None:
            tt = try_pick(ci, "long totalTicks()")
            if tt is not None:
                put("clockinstance.totalTicks", tt)
    put("level.getChunkSource", pick(level, "net.minecraft.client.multiplayer.ClientChunkCache getChunkSource"))
    put("level.getBlockState", pick(need(classes, "net.minecraft.world.level.Level"), "net.minecraft.world.level.block.state.BlockState getBlockState"))
    put("level.getEntity", pick_args(level, "getEntity"))
    enabled_feat = try_pick_method(need(classes, "net.minecraft.world.level.Level"), "enabledFeatures")
    if enabled_feat is None:
        enabled_feat = try_pick_method(level, "enabledFeatures")
    if enabled_feat is not None:
        put("level.enabledFeatures", enabled_feat)
    inv_bounds = try_pick(need(classes, "net.minecraft.world.level.Level"),
            "boolean isInValidBounds(net.minecraft.core.BlockPos)")
    if inv_bounds is not None:
        put("level.isInValidBounds", inv_bounds)
    wb_get = try_pick(need(classes, "net.minecraft.world.level.Level"), "net.minecraft.world.level.border.WorldBorder getWorldBorder")
    if wb_get is None:
        wb_get = try_pick(level, "net.minecraft.world.level.border.WorldBorder getWorldBorder")
    if wb_get is not None:
        put("level.getWorldBorder", wb_get)
    if has_class(classes, "net.minecraft.world.level.border.WorldBorder"):
        wb = need(classes, "net.minecraft.world.level.border.WorldBorder")
        put("worldborder.class", wb["obf"])
        wb_in = try_pick(wb, "boolean isWithinBounds(net.minecraft.core.BlockPos)")
        if wb_in is not None:
            put("worldborder.isWithinBounds", wb_in)
    fh_name = "net.minecraft.world.entity.projectile.FishingHook"
    if has_class(classes, fh_name):
        fh = need(classes, fh_name)
        put("fishinghook.class", fh["obf"])
        for fk in ("biting", "nibble", "timeUntilHooked", "DATA_BITING"):
            if fk in fh["fields"]:
                put("fishinghook." + fk, fh["fields"][fk])
        ent_cls = need(classes, "net.minecraft.world.entity.Entity")
        ed_get = try_pick_method(ent_cls, "getEntityData")
        if ed_get is not None:
            put("entity.getEntityData", ed_get)
        sed_name = "net.minecraft.network.syncher.SynchedEntityData"
        if has_class(classes, sed_name):
            sed = need(classes, sed_name)
            put("synchedentitydata.class", sed["obf"])
            sed_get = try_pick(sed, "java.lang.Object get(net.minecraft.network.syncher.EntityDataAccessor)")
            if sed_get is None:
                sed_get = try_pick_args(sed, "get")
            if sed_get is not None:
                put("synchedentitydata.get", sed_get)
        for mk, mn in (("fishinghook.isOpenWaterFishing", "isOpenWaterFishing"),
                       ("fishinghook.getHookedIn", "getHookedIn")):
            picked = try_pick_method(fh, mn)
            if picked is not None:
                put(mk, picked)
    mm_name = "net.minecraft.world.inventory.MerchantMenu"
    if has_class(classes, mm_name):
        mm = need(classes, mm_name)
        put("merchantmenu.class", mm["obf"])
        mo_name0 = "net.minecraft.world.item.trading.MerchantOffer"
        if has_class(classes, mo_name0):
            put("merchantoffer.class", need(classes, mo_name0)["obf"])
        for key, name in (("merchantmenu.getOffers", "getOffers"),
                          ("merchantmenu.getTraderLevel", "getTraderLevel"),
                          ("merchantmenu.getTraderXp", "getTraderXp")):
            picked = try_pick_method(mm, name)
            if picked is not None:
                put(key, picked)
    mo_name = "net.minecraft.world.item.trading.MerchantOffer"
    if has_class(classes, mo_name):
        mo = need(classes, mo_name)
        for key, name in (("merchantoffer.getCostA", "getCostA"),
                          ("merchantoffer.getCostB", "getCostB"),
                          ("merchantoffer.getResult", "getResult"),
                          ("merchantoffer.getUses", "getUses"),
                          ("merchantoffer.getMaxUses", "getMaxUses"),
                          ("merchantoffer.isOutOfStock", "isOutOfStock")):
            picked = try_pick_method(mo, name)
            if picked is not None:
                put(key, picked)
    item_name = "net.minecraft.world.item.Item"
    if has_class(classes, item_name):
        item_cls = need(classes, item_name)
        put("item.class", item_cls["obf"])
        pov = try_pick(item_cls, "net.minecraft.world.phys.BlockHitResult getPlayerPOVHitResult(net.minecraft.world.level.Level,net.minecraft.world.entity.player.Player,net.minecraft.world.level.ClipContext$Fluid)")
        if pov is not None:
            put("item.getPlayerPOVHitResult", pov)
    fluid_name = "net.minecraft.world.level.ClipContext$Fluid"
    if has_class(classes, fluid_name):
        fl = need(classes, fluid_name)
        put("clipcontextfluid.class", fl["obf"])
        if "ANY" in fl["fields"]:
            put("clipcontextfluid.ANY", fl["fields"]["ANY"])
    blk = need(classes, "net.minecraft.world.level.block.Block")
    req = try_pick(blk, "net.minecraft.world.flag.FeatureFlagSet requiredFeatures")
    if has_class(classes, "net.minecraft.world.flag.FeatureElement"):
        fe = need(classes, "net.minecraft.world.flag.FeatureElement")
        put("featureelement.class", fe["obf"])
        is_en = try_pick(fe, "boolean isEnabled(net.minecraft.world.flag.FeatureFlagSet)")
        if is_en is not None:
            put("featureelement.isEnabled", is_en)
        if req is None:
            req = try_pick_method(fe, "requiredFeatures")
    if req is not None:
        put("block.requiredFeatures", req)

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
    loc = try_pick_method(rk, "location")
    if loc is not None:
        put("resourcekey.location", loc)
    else:
        put("resourcekey.location", pick_method(rk, "identifier"))
    lha = need(classes, "net.minecraft.world.level.LevelHeightAccessor")
    put("levelheight.class", lha["obf"])
    if "int getMinBuildHeight()" in [left for left, _ in lha["members_raw"]]:
        put("levelheight.getMinBuildHeight", pick(lha, "int getMinBuildHeight()"))
        put("levelheight.getMaxBuildHeight", pick(lha, "int getMaxBuildHeight()"))
    else:
        # 26.3: getMinBuildHeight/getMaxBuildHeight renamed to getMinY/getMaxY (max is inclusive)
        put("levelheight.getMinY", pick_method(lha, "getMinY"))
        put("levelheight.getMaxY", pick_method(lha, "getMaxY"))

    put("level.entitiesForRendering", pick(level, "java.lang.Iterable entitiesForRendering()"))
    for vis_key, vis_class_name, vis_methods in (
            ("levelrenderer", "net.minecraft.client.renderer.LevelRenderer", ("allChanged", "tick")),
            ("particleengine", "net.minecraft.client.particle.ParticleEngine", ("tick",))):
        if has_class(classes, vis_class_name):
            vis = need(classes, vis_class_name)
            put(vis_key + ".class", vis["obf"])
            for vis_method in vis_methods:
                picked = try_pick_method(vis, vis_method)
                if picked is not None:
                    put(vis_key + "." + vis_method, picked)
    ent2 = need(classes, "net.minecraft.world.entity.Entity")
    for method in ("getId", "getType", "getX", "getY", "getZ", "getDeltaMovement", "getBbWidth",
                   "getBbHeight", "isAlive", "isRemoved"):
        put("entity." + method, pick_method(ent2, method))
    put("registry.class", need(classes, "net.minecraft.core.Registry")["obf"])
    reg = need(classes, "net.minecraft.core.Registry")
    get_key = try_pick(reg, "net.minecraft.resources.ResourceLocation getKey(")
    if get_key is None:
        get_key = try_pick(reg, "net.minecraft.resources.Identifier getKey(")
    if get_key is None:
        get_key = pick_args(reg, "getKey")
    put("registry.getKey", get_key)
    bir = need(classes, "net.minecraft.core.registries.BuiltInRegistries")
    put("builtinregistries.class", bir["obf"])
    put("builtinregistries.ENTITY_TYPE", bir["fields"]["ENTITY_TYPE"])
    put("builtinregistries.BLOCK", bir["fields"]["BLOCK"])

    pl = need(classes, "net.minecraft.client.multiplayer.ClientPacketListener")
    put("packetlistener.class", pl["obf"])
    add_name = "net.minecraft.network.protocol.game.ClientboundAddEntityPacket"
    if has_class(classes, add_name):
        addp = need(classes, add_name)
        put("addentity.class", addp["obf"])
        for mk, mn in (("addentity.getId", "getId"), ("addentity.getType", "getType"),
                       ("addentity.getX", "getX"), ("addentity.getY", "getY"),
                       ("addentity.getZ", "getZ")):
            mm = try_pick_args(addp, mn)
            if mm is not None:
                put(mk, mm)
    if has_class(classes, "net.minecraft.world.flag.FeatureFlagSet"):
        put("featureflagset.class", need(classes, "net.minecraft.world.flag.FeatureFlagSet")["obf"])
    is_feat = try_pick(pl, "boolean isFeatureEnabled(net.minecraft.world.flag.FeatureFlagSet)")
    if is_feat is not None:
        put("packetlistener.isFeatureEnabled", is_feat)
    for handler, packet in (("handleBlockUpdate", "net.minecraft.network.protocol.game.ClientboundBlockUpdatePacket"),
                            ("handleChunkBlocksUpdate", "net.minecraft.network.protocol.game.ClientboundSectionBlocksUpdatePacket"),
                            ("handleLevelChunkWithLight", "net.minecraft.network.protocol.game.ClientboundLevelChunkWithLightPacket"),
                            ("handleForgetLevelChunk", "net.minecraft.network.protocol.game.ClientboundForgetLevelChunkPacket"),
                            ):
        put("packetlistener." + handler, pick_args(pl, handler))
        put("packetlistener." + handler + ".desc", "(" + "L" + need(classes, packet)["obf"] + ";)V")
    pcp_name = "net.minecraft.network.protocol.game.ServerboundPlayerCommandPacket"
    if has_class(classes, pcp_name):
        pcp = need(classes, pcp_name)
        put("serverboundplayercommandpacket.class", pcp["obf"])
        put("serverboundplayercommandpacket.ctor", pick_ctor(pcp, "net.minecraft.world.entity.Entity,net.minecraft.network.protocol.game.ServerboundPlayerCommandPacket$Action"))
        act_name = pcp_name + "$Action"
        if has_class(classes, act_name):
            act = need(classes, act_name)
            put("playercommandaction.class", act["obf"])
            if "START_FALL_FLYING" in act["fields"]:
                put("playercommandaction.START_FALL_FLYING", act["fields"]["START_FALL_FLYING"])
    add_handler = "handleAddEntity"
    add_packet = "net.minecraft.network.protocol.game.ClientboundAddEntityPacket"
    if has_class(classes, add_packet):
        put("packetlistener." + add_handler, pick_args(pl, add_handler))
        put("packetlistener." + add_handler + ".desc",
            "(" + "L" + need(classes, add_packet)["obf"] + ";)V")
    rem_handler = "handleRemoveEntities"
    rem_packet = "net.minecraft.network.protocol.game.ClientboundRemoveEntitiesPacket"
    if has_class(classes, rem_packet):
        put("packetlistener." + rem_handler, pick_args(pl, rem_handler))
        put("packetlistener." + rem_handler + ".desc",
            "(" + "L" + need(classes, rem_packet)["obf"] + ";)V")
        remcls = need(classes, rem_packet)
        put("removeentities.class", remcls["obf"])
        rem_get = try_pick_args(remcls, "getEntityIds")
        if rem_get is not None:
            put("removeentities.getEntityIds", rem_get)
    put("blockupdate.class", need(classes, "net.minecraft.network.protocol.game.ClientboundBlockUpdatePacket")["obf"])
    bu = need(classes, "net.minecraft.network.protocol.game.ClientboundBlockUpdatePacket")
    put("blockupdate.getPos", pick_method(bu, "getPos"))
    put("blockupdate.getBlockState", pick_method(bu, "getBlockState"))
    sec = need(classes, "net.minecraft.network.protocol.game.ClientboundSectionBlocksUpdatePacket")
    put("sectionpacket.class", sec["obf"])
    put("sectionpacket.runUpdates", pick_args(sec, "runUpdates"))
    load = need(classes, "net.minecraft.network.protocol.game.ClientboundLevelChunkWithLightPacket")
    put("chunkloadpacket.class", load["obf"])
    x_get = try_pick_method(load, "getX")
    if x_get is None:
        x_get = pick_method(load, "x")
    z_get = try_pick_method(load, "getZ")
    if z_get is None:
        z_get = pick_method(load, "z")
    put("chunkloadpacket.getX", x_get)
    put("chunkloadpacket.getZ", z_get)
    forget = need(classes, "net.minecraft.network.protocol.game.ClientboundForgetLevelChunkPacket")
    put("forgetpacket.class", forget["obf"])
    put("forgetpacket.posField", forget["fields"]["pos"])
    cp = need(classes, "net.minecraft.world.level.ChunkPos")
    put("chunkpos.class", cp["obf"])
    put("chunkpos.x", cp["fields"]["x"])
    put("chunkpos.z", cp["fields"]["z"])

    vec = need(classes, "net.minecraft.world.phys.Vec3")
    put("vec3.class", vec["obf"])
    for field in ("x", "y", "z"):
        put("vec3." + field, vec["fields"][field])

    sound_engine = classes.get("net.minecraft.client.sounds.SoundEngine")
    if sound_engine is not None:
        load_library = try_pick_method(sound_engine, "loadLibrary")
        if load_library is not None:
            put("soundengine.class", sound_engine["obf"])
            put("soundengine.loadLibrary", load_library)

    with open(sys.argv[2], "w", encoding="utf-8") as handle:
        handle.write("# generated from official client mappings; do not edit\n")
        handle.write("\n".join(out) + "\n")
    print(f"wrote {len(out)} mapping entries to {sys.argv[2]}")


if __name__ == "__main__":
    main()

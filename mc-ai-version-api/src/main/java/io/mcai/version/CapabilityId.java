package io.mcai.version;

import java.util.regex.Pattern;

/** Stable capability identifier shared by version adapters and the external contract. */
public record CapabilityId(String id) implements Comparable<CapabilityId> {
    private static final Pattern PATTERN = Pattern.compile("[a-z][a-z0-9_.-]*");

    public static final CapabilityId PLAYER_STATE = of("player.state");
    public static final CapabilityId INVENTORY = of("inventory");
    public static final CapabilityId HOTBAR_EQUIP = of("inventory.hotbar_equip");
    public static final CapabilityId INVENTORY_MOVE = of("inventory.move");
    public static final CapabilityId INVENTORY_EQUIP = of("inventory.equip");
    public static final CapabilityId WORLD_BLOCKS = of("world.blocks");
    public static final CapabilityId ENTITIES = of("world.entities");
    public static final CapabilityId MOVEMENT = of("player.movement");
    public static final CapabilityId LOOK = of("player.look");
    public static final CapabilityId BLOCK_BREAK = of("block.break");
    public static final CapabilityId BLOCK_PLACE = of("block.place");
    public static final CapabilityId ITEM_USE = of("item.use");
    public static final CapabilityId ITEM_DROP = of("item.drop");
    public static final CapabilityId ITEM_PICKUP = of("item.pickup");
    public static final CapabilityId CONTAINER = of("container");
    public static final CapabilityId CRAFTING = of("crafting");
    public static final CapabilityId ENTITY_ATTACK = of("entity.attack");
    public static final CapabilityId ENTITY_INTERACT = of("entity.interact");
    public static final CapabilityId EXECUTION_RESULTS = of("execution.results");
    public static final CapabilityId CAPABILITY_DISCOVERY = of("capability.discovery");
    public static final CapabilityId CLIENT_WORLD_JOIN = of("client.world_join");
    public static final CapabilityId PLAYER_SURVIVAL = of("player.survival");
    public static final CapabilityId FISHING = of("fishing");
    public static final CapabilityId ENCHANTING = of("enchanting");
    public static final CapabilityId ANVIL = of("anvil");
    public static final CapabilityId BOW = of("bow");
    public static final CapabilityId GOLDEN_APPLE = of("golden_apple");
    public static final CapabilityId PLAYER_EXPERIENCE = of("player.experience");
    public static final CapabilityId PLAYER_RESPAWN = of("player.respawn");
    public static final CapabilityId SHIELD = of("shield");
    public static final CapabilityId GAME_MODE = of("game.mode");
    public static final CapabilityId FISHING_BITE = of("fishing.bite");
    public static final CapabilityId VEHICLE_MOUNT = of("vehicle.mount");
    public static final CapabilityId GRINDSTONE = of("grindstone");
    public static final CapabilityId STONECUTTER = of("stonecutter");
    public static final CapabilityId LOOM = of("loom");
    public static final CapabilityId VILLAGER_TRADES = of("villager.trades");
    public static final CapabilityId TRADE_SELECT = of("trade.select");
    public static final CapabilityId SMITHING = of("smithing");
    public static final CapabilityId CARTOGRAPHY = of("cartography");
    public static final CapabilityId BEACON = of("beacon");
    public static final CapabilityId BREWING = of("brewing");
    public static final CapabilityId POTION_EFFECT = of("potion_effect");
    public static final CapabilityId CROSSBOW = of("crossbow");
    public static final CapabilityId TRIDENT = of("trident");
    public static final CapabilityId ELYTRA = of("elytra");
    public static final CapabilityId BED = of("bed");

    public CapabilityId {
        if (id == null || !PATTERN.matcher(id).matches()) {
            throw new IllegalArgumentException("invalid capability id: " + id);
        }
    }

    public static CapabilityId of(String id) {
        return new CapabilityId(id);
    }

    @Override
    public int compareTo(CapabilityId other) {
        return id.compareTo(other.id);
    }
}

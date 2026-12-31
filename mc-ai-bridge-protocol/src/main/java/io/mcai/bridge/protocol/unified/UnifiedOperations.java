package io.mcai.bridge.protocol.unified;

/** Stable capability and operation names for the unified external interface. */
public final class UnifiedOperations {
    public static final String MESSAGE_OPERATION_REQUEST = "operation_request";
    public static final String MESSAGE_OPERATION_RESULT = "operation_result";
    public static final String MESSAGE_ACTION_RESULT = "action_result";
    public static final String MESSAGE_CAPABILITY_REQUEST = "request_capabilities";
    public static final String MESSAGE_CAPABILITY_SNAPSHOT = "capabilities_snapshot";
    public static final String MESSAGE_ERROR = "api_error";

    public static final String PLAYER_STATE = "player.state";
    public static final String INVENTORY = "inventory";
    public static final String HOTBAR_EQUIP = "inventory.hotbar_equip";
    public static final String WORLD_BLOCKS = "world.blocks";
    public static final String ENTITIES = "world.entities";
    public static final String MOVEMENT = "player.movement";
    public static final String LOOK = "player.look";
    public static final String BLOCK_BREAK = "block.break";
    public static final String BLOCK_PLACE = "block.place";
    public static final String ITEM_DROP = "item.drop";
    public static final String ITEM_PICKUP = "item.pickup";
    public static final String CONTAINER = "container";
    public static final String CRAFTING = "crafting";
    public static final String ENTITY_ATTACK = "entity.attack";
    public static final String ENTITY_INTERACT = "entity.interact";
    public static final String INVENTORY_MOVE = "inventory.move";
    public static final String INVENTORY_EQUIP = "inventory.equip";
    public static final String ACTION_BREAK = "action_break";
    public static final String SELECT_SLOT = "select_slot";
    public static final String ACTION_DROP = "action_drop";
    public static final String CLICK_CONTAINER_SLOT = "click_container_slot";
    public static final String ACTION_INTERACT = "action_interact";
    public static final String ACTION_USE_HOLD = "action_use_hold";
    public static final String ACTION_USE = "action_use";
    public static final String ACTION_ATTACK = "action_attack";
    public static final String ITEM_USE = "item.use";
    public static final String CLICK_MENU_BUTTON = "click_menu_button";
    public static final String ANVIL_RENAME = "anvil_rename";
    public static final String PLAYER_EXPERIENCE = "player.experience";
    public static final String PLAYER_RESPAWN = "player.respawn";
    public static final String RESPAWN_PLAYER = "respawn_player";
    public static final String SHIELD = "shield";
    public static final String SHIELD_BLOCK = "shield_block";
    public static final String GAME_MODE = "game.mode";
    public static final String SET_GAME_MODE = "set_game_mode";
    public static final String FISHING_STATE = "fishing.state";
    public static final String VILLAGER_TRADES = "villager.trades";
    public static final String TRADE_SELECT = "trade.select";
    public static final String TRADE_SELECT_COMMAND = "trade_select";
    public static final String BEACON_EFFECT = "beacon.effect";
    public static final String BEACON_EFFECT_COMMAND = "beacon_effect";
    public static final String ELYTRA_FLY = "elytra.fly";
    public static final String ELYTRA_FLY_COMMAND = "elytra_fly";
    public static final String INVENTORY_MOVE_COMMAND = "inventory_move";
    public static final String INVENTORY_EQUIP_COMMAND = "inventory_equip";
    public static final String EXECUTION_RESULTS = "execution.results";
    public static final String CAPABILITY_DISCOVERY = "capability.discovery";
    public static final String CLIENT_WORLD_JOIN = "client.world_join";

    private UnifiedOperations() {
    }
}

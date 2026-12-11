# Vanilla 1.21.1 client behavior reference

This document records implementation requirements derived from Minecraft Java 1.21.1 client behavior. It is a behavioral specification for the Rust headless client; it is not copied game source.

## Target and source hierarchy

- Target: Minecraft Java Edition 1.21.1, protocol 767, data version 3955.
- Primary inspection surface: https://mcsrc.dev/ . It downloads the selected Mojang game JAR in the browser and decompiles it locally with Vineflower.
- Cross-check source mirror: https://github.com/Soumeh/1.21.1-Deobfuscated . This is a 1.21.1 Yarn-mapped Vineflower decompilation, a community mirror and not an official Mojang source distribution.
- Name/mapping lookup: https://mappings.dev/1.21.1/
- Wire-format reference: https://minecraft.wiki/w/Java_Edition_protocol/Packets

Do not treat the existing Python package as the specification. It is a second implementation and a differential-test oracle only. If Python behavior disagrees with the 1.21.1 vanilla client, inspect the vanilla behavior and protocol packet before changing Rust.

## Vanilla call-chain findings

### Connection and protocol phases

The vanilla client has distinct Handshaking, Status, Login, Configuration, and Play phases. Login success is not the point at which the client is ready to play.

ClientConnection owns the connection pipeline, packet listener, per-direction protocol state, and compression pipeline. It can transition inbound and outbound protocol state separately. A Rust session must therefore serialize state transitions with packet processing; it must not decode a packet using whichever state happens to be current after a later transition.

ClientCommonNetworkHandler handles behavior shared across phases, including keep-alive replies, common ping/pong, cookies, server transfer, disconnects, custom payloads, and resource-pack requests. These are not optional details for a robust multiplayer client.

ClientConfigurationNetworkHandler processes dynamic registries, synchronized tags, enabled feature flags, and known-pack negotiation. On the Ready packet it constructs the Play listener with the resolved registry context, transitions inbound to Play, sends the Ready acknowledgement, and transitions outbound to Play. Reconfiguration from Play must also be supported.

### Play state and world model

ClientPlayNetworkHandler is the vanilla packet-to-client-state dispatcher. Its responsibilities span:

- initial game join: dimension, dimension type, world properties, view/simulation distance, player entity ID, game mode, abilities, and spawn metadata;
- chunk data: chunk coordinates, section data, heightmaps, block entities, and light data;
- separate biome and light updates, chunk unloads, block updates, and block-entity updates;
- entity spawn/removal, relative movement, teleport, velocity, metadata, equipment, attributes, effects, passengers, and camera changes;
- player health, food/experience, abilities, death/respawn, and position corrections;
- inventory/container synchronization, chat, commands and suggestions, recipes, advancements, scoreboard, teams, boss bars, maps, trades, and other server-driven state.

A packet decoder alone is insufficient. Each accepted packet must update a coherent local state model and emit an event to the agent layer.

### Player movement

ClientPlayerEntity.sendMovementPackets does not blindly send a full position packet every tick. It sends sprint and sneak state transitions only when those states change. It tracks the last reported position and rotation, sends a position update when squared displacement exceeds the vanilla threshold or the 20-tick reminder fires, chooses the minimal packet form (position, look, both, or ground-only), and tracks on-ground changes. Vehicle movement has a distinct packet representation.

When the server corrects the player, the client interprets each position/rotation flag as relative or absolute, applies the correction, sends the teleport confirmation, and immediately sends a full movement acknowledgement. The Rust implementation must preserve this ordering.

### Block and entity interaction

ClientPlayerInteractionManager synchronizes the selected hotbar slot before interactions. Survival mining is a state machine: start, repeated local progress updates, stop on completion, or abort on cancellation/change of target. Creative mode has a different fast-break path.

Vanilla wraps relevant world interactions in a monotonically increasing pending-update sequence. The sequence is sent with block-breaking and block-use actions so the client prediction and server acknowledgement can be reconciled. Do not implement these actions as isolated packet constructors without a sequence manager.

Block use, item use, entity attack, entity interaction, and interaction-at-location are distinct operations and distinct packet forms. Hand, hit vector, facing, sneaking state, held item, cooldown, game mode, and world-border checks can affect the action.

#### Vanilla block-outline raycast and hit-face correction

`BlockView.raycast(RaycastContext)` first intersects the `OUTLINE` shape. When that succeeds, `BlockView.raycastBlock` separately intersects `BlockState.getRaycastShape(world, pos)`. If the second intersection is strictly closer to the ray start, Vanilla keeps the original OUTLINE hit position and changes only the hit face to the second shape's face. The secondary shape is therefore a face-correction input, not a replacement for the outline and not the same API as `getInteractionShape`.

For Minecraft 1.21.1, the pinned raycast-shape overrides cover cauldrons, composters, hoppers and scaffolding. The generated outline asset stores those 59 state-specific correction shapes separately from the OUTLINE geometry. Rust applies the same strict distance comparison and preserves the OUTLINE point. Collision geometry remains a third, independent shape family.

Primary source inspection: [BlockView.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/world/BlockView.java), [RaycastContext.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/world/RaycastContext.java), [AbstractBlock.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/block/AbstractBlock.java), [AbstractCauldronBlock.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/block/AbstractCauldronBlock.java), [ComposterBlock.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/block/ComposterBlock.java), [HopperBlock.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/block/HopperBlock.java), and [ScaffoldingBlock.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/block/ScaffoldingBlock.java). These are decompiled community references for the pinned 1.21.1 target.

### Containers and inventory

A container is not just a map of slot IDs. Vanilla maintains a screen sync ID, revision, cursor stack, selected slot, and local predicted slot contents. For a click it snapshots the old slots, applies the click to its local screen handler, computes the changed-slot map, then sends the sync ID, revision, clicked slot, button, action type, changed stacks, and cursor stack. Server responses reconcile the prediction.

The Rust inventory model must preserve item components, count, damage, custom data, cursor state, container type, slot layout, revision, and sync ID. It must model the action types (pickup, quick move, swap, clone, throw, quick craft, and pickup-all), not just left/right click.

#### Crafting-result QUICK_MOVE call chain

A shift-click on crafting result slot 0 is one Click Container action with the QUICK_MOVE mode, not a sequence of client-generated clicks. Vanilla's `ScreenHandler.internalOnSlotClick` calls the handler's `quickMove`, then repeats internally while the returned source stack is non-empty and the result slot still contains the same item type. Item identity, rather than count or components, controls this repeat condition.

For `CraftingScreenHandler.quickMove` on result slot 0:

1. Copy the current result stack and attempt `insertItem(result, 10, 46, true)`. The reverse traversal is screen slots 45 down to 10: hotbar first, then main inventory. Existing compatible stacks are merged before the first eligible empty slot is used.
2. If no item moved, return without consuming ingredients. If some but not all output moved, the crafting still succeeds for that recipe; the remaining output is dropped into the world.
3. The result-slot callbacks run, then `CraftingResultSlot.onTakeItem` consumes one item from each non-empty cell of the positioned/cropped crafting input.
4. Each recipe remainder is placed into its now-empty original input slot; if the input remains and has the same item and components, the remainder is merged into it. Otherwise the remainder is inserted into PlayerInventory. Its insertion order is selected hotbar slot, offhand, then compatible main-inventory stacks, then the first empty main-inventory slot. Any remainder that still cannot fit is dropped.
5. The screen handler recalculates the next result. The enclosing click loop repeats while the next result has the same item type as the original result.

The Rust planner models the whole loop as one local transaction and sends one vanilla QUICK_MOVE packet. It uses a bounded iteration guard, refuses unknown recipe serializers and unknown remainder behavior, records predicted output/remainder drops separately, and waits for server updates to establish the authoritative result. A successful socket write is not evidence that the server accepted the click.

#### Anvil / ForgingScreenHandler QUICK_MOVE and result authority

Vanilla 1.21.1 registers the Anvil menu as raw ScreenHandler type ID 8. Its 39 slots are input 0, input 1, output 2, and the 36 player slots 3..38.

The source handler is the shared `ForgingScreenHandler`:

1. QUICK_MOVE from either input slot scans player slots 3..38 in forward order (main inventory, then hotbar).
2. QUICK_MOVE from output slot 2 scans player slots 3..38 in reverse order (hotbar, then main inventory).
3. A player-inventory source scans input slots 0 then 1. Both Anvil inputs accept normal items; the shared handler asks `getSlotFor` for the first input slot and then calls `insertItem` over the half-open range `[0, 2)`, allowing the second input only when the first cannot accept the stack.
4. Anvil output is not an ordinary takeable slot. `AnvilScreenHandler.canTakeOutput` requires a positive level cost and either creative mode or enough experience levels. `onTakeOutput` consumes the first input, consumes the appropriate repair-material count from the second input (or clears it), subtracts XP outside creative mode, and applies the Anvil durability/damage chance.

The Rust adapter validates the 39-slot layout and models the three QUICK_MOVE routes. It disables local take/insert prediction for output slot 2 because the output stack, level cost, repair-material usage, and Anvil side effect are server-computed. This does **not** suppress the vanilla click packet: the action is sent, and the server's authoritative window updates decide whether it succeeded. Do not treat the unchanged local prediction as a server rejection.

Primary source inspection: [ForgingScreenHandler.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/screen/ForgingScreenHandler.java), [AnvilScreenHandler.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/screen/AnvilScreenHandler.java), and [ScreenHandlerType.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/screen/ScreenHandlerType.java). These are decompiled community reference sources for the pinned 1.21.1 target, not an official Mojang source distribution.

Primary source inspection: [CraftingScreenHandler.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/screen/CraftingScreenHandler.java), [ScreenHandler.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/screen/ScreenHandler.java), [CraftingResultSlot.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/screen/slot/CraftingResultSlot.java), and [PlayerInventory.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/entity/player/PlayerInventory.java). These are decompiled community reference sources for the pinned 1.21.1 target, not an official Mojang source distribution.

## Capability target

“Everything a normal player can do” means all protocol-visible gameplay capabilities exposed by a headless client, not reproducing the graphical renderer, audio engine, keyboard UI, or the game's visual screens. The AI-facing API should expose the same underlying operations and authoritative state.

| Capability group | Required behavior |
|---|---|
| Connection | Status, offline login, online authentication/encryption, compression, keep-alive, ping/pong, cookies, custom payloads, resource packs, transfer, reconnect, clean disconnect |
| Configuration | Dynamic registries, tags, feature flags, known packs, registry-aware codec context, transition to Play and reconfiguration |
| World perception | Dimensions, chunk sections, palettes, heightmaps, biomes, lighting, block states, block entities, border, time, weather, spawn |
| Player state | Position, rotation, velocity, ground state, health, food, experience, game mode, abilities, effects, attributes, cooldowns, vehicle/passenger state |
| Movement | Walk, strafe, sprint, sneak, jump, swim, climb, fly where allowed, glide, mount/dismount, vehicle control, server correction and teleport confirmation |
| Blocks | Ray targeting, mine start/continue/stop/abort, place, use, interact with block entities, sign/book editing, container open/close |
| Items | Select hotbar, main/off hand, use/release, drop, pickup observation, item components, stack and durability tracking |
| Containers | Click actions, cursor, drag/quick-craft, shift-click, hotbar swap, double-click pickup, crafting, anvil, enchanting, smithing, loom, merchant and horse screens |
| Entities | Spawn/despawn, movement, look, metadata, attributes, equipment, effects, health/status, passenger links, attack and interact |
| Communication | Chat, signed chat/session state, command execution, command tree, tab-completion suggestions, system/game messages |
| Server systems | Recipes, advancements, statistics, scoreboard, teams, boss bars, maps, trade offers, resource packs and common custom payload handling |

Client-only rendering and sound are deliberately outside the first headless implementation. They can later be exposed as optional perception products, but must not block protocol/gameplay parity.

## Rust architecture constraints

1. **One ordered session actor.** It owns protocol phase, packet dispatch, compression/encryption transition, teleport confirmations, and sequence counters. Other tasks send commands through bounded channels.
2. **Typed authoritative state.** Keep world, player, entity, inventory, registry and session state separate. Packet handlers update state and emit typed events.
3. **Prediction is explicit.** Movement and inventory/block interaction can have local predicted state, but every prediction must carry the matching server sequence/revision so it can be reconciled or rolled back.
4. **Registry-aware decoding.** Item stacks, block states, components, dimensions, registry holders and chunk palettes cannot be fully decoded using a schema-only JSON plan; the active registry context is part of the decoder.
5. **No guessed packets.** Every packet encoder/decoder is versioned against the checked-in 1.21.1 schema and tested with captured vectors plus a real 1.21.1 server.
6. **Hot path allocation budget.** Frame parsing and packet dispatch should use borrowed slices/Bytes where possible. Convert to owned agent-facing values only when data enters persistent world/entity/inventory state.
7. **Server truth wins.** Local prediction improves responsiveness; authoritative server updates and confirmations resolve the final state.

## Delivery order and acceptance tests

1. **Session lifecycle:** handshake, Login Start, compression transition, Login Success, Login Acknowledged, Configuration negotiation, Ready handshake, Play, reconfiguration, disconnect. Test offline mode first; test authenticated online mode separately.
2. **Registry and codecs:** full network NBT with size/depth bounds and tag-type preservation, registry-aware values, item stack/components, entity metadata and chunk section palettes.
3. **World/entity state:** join, chunk load/unload, block/biome/light update, spawn/move/remove entities, attributes/effects/equipment, player correction.
4. **Player control:** movement packet selection, sprint/sneak transitions, teleport confirmation, hotbar sync, mining sequence, block use, item use, entity interaction.
5. **Inventory and screens:** open/close, full slot sync, revisioned clicks with changed-slot prediction, crafting and special container actions.
6. **Full player parity:** chat/commands, recipes, advancements, scoreboard, maps, trades, books/signs, resource packs and common custom payload handling.

Every milestone gets (a) unit tests, (b) differential vectors from the vanilla 1.21.1 behavior, (c) a live vanilla server probe that verifies the server-side result, and (d) regression coverage. A subprocess exiting successfully is not enough; each probe must assert the feature it claims to test.


## ItemEntity stack metadata and drop reconciliation (protocol 767)

The live Vanilla 1.21.1 server confirms the following clientbound sequence and decoded fields:

1. The spawn_entity packet creates the entity with registry type ID **58** for minecraft:item in the pinned 1.21.1 static entity-type table.
2. The entity_metadata packet contains an entry with key 8, type "item_stack", and a sibling value object holding the normal decoded Slot structure. The type field is not nested inside value.
3. Entity registers eight base tracked-data entries (indexes 0 through 7); ItemEntity registers its STACK entry immediately after them, therefore metadata index 8.
4. The Vanilla server used by the live probe did not send minecraft:entity_type as a Configuration registry. ClientState therefore prefers a dynamic minecraft:item registry mapping when present, and otherwise uses the pinned 1.21.1 fallback ID 58. This fallback is version-specific; do not reuse it for another protocol/version.
5. Item stacks decoded from entity metadata use the same checked-in 1.21.1 item catalogue for intrinsic max stack sizes as inventory stacks, with the explicit max_stack_size component taking precedence.

### Prediction versus observed world drops

InventoryRuntime records newly predicted drops from both crafting side effects and vanilla Throw clicks. A drop event becomes Observed only after a nearby ItemEntity stack update with the same item/component identity and sufficient count is received. The current matching window is an 8-block radius and is bounded by a 10-second observation timeout; unmatched predictions become Unobserved and are removed from the pending list.

This is a proximity-and-stack correlation heuristic, not a server transaction ID. Protocol 767's ItemEntity metadata does not carry a click/action ID or guaranteed thrower identity to this client, so the runtime must not claim a mathematically certain causal link between a particular click and a particular entity. Merged entities can satisfy multiple compatible predictions when the observed count covers their aggregate count. An entity outside the observation radius or with a different stack is not treated as evidence.

### Validation evidence

- Rust Core on code SHA e7c4a9fd7b095ce1e4095fbac3068c185750aef3: Format and Clippy passed; 218 library tests and 3 integration tests passed. [Core Actions run](https://github.com/bslsjdk/mc-ai/actions/runs/48279418858)
- Rust Live Server integration on the same SHA: the disposable Vanilla 1.21.1 server confirmed single-item Throw (Stone ×1) and full-stack Throw (Dirt ×3), and the client observed the corresponding ItemEntity STACK metadata. [Live Actions run](https://github.com/bslsjdk/mc-ai/actions/runs/48279419057)
- Python reference-client probes: 10/10 passed in the same Live workflow; container cleanup also passed.


#### BrewingStandScreenHandler slot rules and QUICK_MOVE

Vanilla 1.21.1 registers the Brewing Stand menu as raw ScreenHandler type ID 11. Its 41 slots are potion/bottle slots 0..2, ingredient slot 3, fuel slot 4, player main inventory slots 5..31, and hotbar slots 32..40.

The menu's slot predicates are distinct:

- Slots 0..2 accept Potion, Splash Potion, Lingering Potion, or Glass Bottle, with a hard per-slot maximum of one item.
- Slot 3 accepts any ingredient recognized by `BrewingRecipeRegistry.isValidIngredient`. The Vanilla `registerDefaults` list resolves to 21 item IDs in protocol 767: glowstone dust, redstone, nether wart, breeze rod, slime block, stone, cobweb, golden carrot, fermented spider eye, magma cream, rabbit foot, sugar, turtle helmet, pufferfish, glistering melon slice, spider eye, ghast tear, blaze powder, phantom membrane, gunpowder, and dragon's breath.
- Slot 4 accepts only Blaze Powder. Blaze Powder is also a valid ingredient, so the same item can route to slot 3 when slot 4 cannot accept more.

The source handler's QUICK_MOVE branch order is:

1. A source in slots 0..4 returns to player slots 5..40 in reverse order (hotbar first).
2. A player-source Blaze Powder stack tries slot 4 first, then slot 3 if the fuel slot cannot accept it and the current BrewingRecipeRegistry accepts it as an ingredient.
3. Any other recognized brewing ingredient goes to slot 3.
4. Potion variants and Glass Bottles go to slots 0..2.
5. Other items in main inventory slots 5..31 move to hotbar slots 32..40; other items in hotbar slots 32..40 move to main inventory slots 5..31.

This follows both `BrewingStandScreenHandler.quickMove` and `ScreenHandler.insertItem`. In particular, insertion first merges compatible existing stacks across the target range, then walks every eligible empty slot in order, placing as much as each slot permits until the source stack is exhausted. Since PotionSlot has a max count of one, QUICK_MOVE of a stack of three Glass Bottles fills all three empty potion slots in one operation.

The Brewing Stand block entity also has a separate fuel state. In Vanilla 1.21.1, on the server tick, when its fuel property is zero and slot 4 contains Blaze Powder, it sets the fuel property to 20 and decrements the slot-4 stack by exactly one item. This is a block-entity side effect, not part of the menu's QUICK_MOVE insertion routine. Therefore a 60-item stack moved into an empty fuel slot is initially predicted locally as 60, but the authoritative server state becomes 59 with fuel=20 after the block-entity tick. The client must accept that authoritative update rather than treating it as a menu-routing mismatch.

The Rust adapter validates the 41-slot layout, applies the three PotionSlot allowlist/max-count rules, applies the pinned Vanilla ingredient allowlist to slot 3, restricts slot 4 to Blaze Powder, and implements the source-sensitive QUICK_MOVE order. The ingredient allowlist is derived from the pinned Vanilla 1.21.1 `BrewingRecipeRegistry.registerDefaults` entries; datapack/modded additions are not guessed and need an explicitly synchronized extension before local prediction can handle them. Server-side validation remains authoritative.

Primary source inspection: [BrewingStandScreenHandler.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/screen/BrewingStandScreenHandler.java), [BrewingRecipeRegistry.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/recipe/BrewingRecipeRegistry.java), [ScreenHandler.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/screen/ScreenHandler.java), and [ScreenHandlerType.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/screen/ScreenHandlerType.java). These are decompiled community reference sources for the pinned 1.21.1 target, not an official Mojang source distribution.
#### MerchantScreenHandler slot rules and QUICK_MOVE

Vanilla 1.21.1 registers Merchant as raw ScreenHandler type ID **19**. The menu has 39 slots: first trade input 0, second trade input 1, trade output 2, player main inventory 3..29, and hotbar 30..38.

The `MerchantScreenHandler.quickMove` source has four distinct branches:

1. Either trade input slot 0 or 1 returns its stack to player slots 3..38 in forward order (main inventory first, then hotbar).
2. Trade output slot 2 returns its stack to player slots 3..38 in reverse order (hotbar first, then main inventory).
3. A player main-inventory source in slots 3..29 moves only to hotbar slots 30..38.
4. A player hotbar source in slots 30..38 moves only to main-inventory slots 3..29.

Notably, shift-clicking a player item does **not** autofill either merchant input slot. Ordinary left/right pickup still works on the two input slots because they are standard `Slot` instances. The handler also overrides `canInsertIntoSlot` to return false for every slot, which rejects the three stages of Quick Craft drag distribution even though direct pickup and the handler's internal `insertItem` transfers still work.

The trade output is not an ordinary takeable inventory slot. It is a `TradeOutputSlot`: it cannot accept inserted items, and taking it calls `TradeOffer.depleteBuyItems`, updates merchant trade usage/statistics, and awards merchant experience. The actual result stack depends on the selected offer, its current uses, the two input stacks, and server merchant state. The Rust adapter therefore validates the 39-slot layout, leaves the two normal input slots usable, disables speculative take/insert for output slot 2, and makes Merchant Quick Craft a local no-op while still allowing the original vanilla click packets to reach the server. It does not fabricate a trade result or decrement trade inputs locally.

Primary source inspection: [MerchantScreenHandler.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/screen/MerchantScreenHandler.java), [TradeOutputSlot.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/screen/slot/TradeOutputSlot.java), [MerchantInventory.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/village/MerchantInventory.java), and [ScreenHandlerType.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/screen/ScreenHandlerType.java). These are decompiled community reference sources for the pinned 1.21.1 target, not an official Mojang source distribution.
#### LoomScreenHandler slot rules and QUICK_MOVE

Vanilla 1.21.1 registers Loom as raw ScreenHandler type ID **18**. The menu has 40 slots: banner input 0, dye input 1, banner-pattern item input 2, result 3, player main inventory 4..30, and hotbar 31..39.

The three input slots are class-restricted: slot 0 accepts `BannerItem`, slot 1 accepts `DyeItem`, and slot 2 accepts `BannerPatternItem`. For the pinned Vanilla 1.21.1 catalog, these correspond to 16 banner item IDs, 16 dye IDs, and 8 banner-pattern item IDs. The Rust adapter builds these allowlists from the exact versioned item catalog; it does not treat any max-stack-one item as a banner pattern.

The QUICK_MOVE branches are:

1. Input slots 0..2 return to player slots 4..39 in forward order.
2. Output slot 3 returns to player slots 4..39 in reverse order.
3. A player `BannerItem`, `DyeItem`, or `BannerPatternItem` targets only its corresponding input slot (0, 1, or 2). If that slot is occupied or rejects the stack, the handler does not fall back to the general inventory transfer.
4. Other player items in main-inventory slots 4..30 move to hotbar 31..39; items in hotbar 31..39 move to main inventory 4..30.

The output stack is derived from the chosen banner pattern and is created by adding a `BannerPatterns` data component to a copy of the banner. Taking the output consumes one banner and one dye and may reset the selected pattern. The adapter therefore keeps output take/insert prediction disabled and waits for the server's authoritative component-bearing result and input updates. The ordinary input slots remain directly usable; unlike Merchant, Loom does not blanket-reject Quick Craft, so its per-slot predicates remain the relevant constraint.

Primary source inspection: [LoomScreenHandler.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/screen/LoomScreenHandler.java), [BannerPatternItem.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/item/BannerPatternItem.java), [DyeItem.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/item/DyeItem.java), and [ScreenHandlerType.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/screen/ScreenHandlerType.java). These are decompiled community reference sources for the pinned 1.21.1 target, not an official Mojang source distribution.

#### CartographyTableScreenHandler slot rules and QUICK_MOVE

Vanilla 1.21.1 registers Cartography Table as raw ScreenHandler type ID **23**. Its 39 slots are filled-map input 0, material input 1, result 2, player main inventory 3..29, and hotbar 30..38.

Input slot 0 accepts only `FilledMapItem`. Input slot 1 accepts only Paper, an empty Map item, or Glass Pane. The output slot cannot accept input, and the handler's `canInsertIntoSlot` rejects Quick Craft onto the result inventory while leaving the two normal input slots available.

The QUICK_MOVE branches are:

1. Input slots 0 and 1 return to player slots 3..38 in forward order.
2. Output slot 2 returns to player slots 3..38 in reverse order.
3. A player Filled Map targets only input slot 0.
4. A player Paper, empty Map, or Glass Pane targets only input slot 1.
5. Other main-inventory items in slots 3..29 move to hotbar 30..38; other hotbar items in slots 30..38 move to main inventory 3..29.

The result is not determined by item IDs alone. The handler reads the server-side `MapState`: Paper scales an unlocked map only while its scale is below the maximum; Glass Pane locks an unlocked map; an empty Map creates a two-map copy. The result also carries map post-processing data components. Taking the result consumes one item from each input. The Rust adapter therefore accepts the specialized input classes and models source routing, but leaves result creation, result extraction, and input consumption authoritative to the server.

Primary source inspection: [CartographyTableScreenHandler.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/screen/CartographyTableScreenHandler.java), [FilledMapItem.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/item/FilledMapItem.java), and [ScreenHandlerType.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/screen/ScreenHandlerType.java). These are decompiled community reference sources for the pinned 1.21.1 target, not an official Mojang source distribution.

#### Current implementation evidence

- Core run [48312094445](https://github.com/bslsjdk/mc-ai/actions/runs/48312094445) on code SHA `d8cdb3b`: Format, 242 library tests, 3 integration tests, and Clippy all passed. Merchant, Loom, and Cartography focused tests passed.
- Live run [48312094522](https://github.com/bslsjdk/mc-ai/actions/runs/48312094522) on the same code SHA: Rust live protocol integration, Python reference-client probes, and container cleanup all passed.
- The Live workflows above exercise the existing end-to-end client/server suite; they are not dedicated click-through probes for every newly modeled menu. Brewing has its own server-side menu probe; Merchant, Loom, and Cartography still need individual open-window/slot-action probes before their menu-specific server behavior can be called live-verified.

#### LecternScreenHandler slot, page property, and button behavior

Vanilla 1.21.1 registers Lectern as raw ScreenHandler type ID **17**. Unlike most container menus, the handler has exactly **one** slot: the lectern's book slot 0. It does not append the player's main inventory or hotbar. The backing Lectern inventory rejects insertion (isValid is always false), limits the book stack to one, and allows taking the existing book with an ordinary slot click.

LecternScreenHandler.quickMove always returns an empty stack. Therefore QUICK_MOVE from its only slot has no destination and must not be approximated as a generic inventory transfer. The adapter validates the one-slot layout, disables local insertion prediction, preserves normal take prediction for slot 0, and returns an empty QUICK_MOVE target list.

The screen handler has one synchronized property: property **0** is the current zero-based page. The client receives it through the 1.21.1 craft_progress_bar / Set Container Property packet. The adapter stores property updates per active window and exposes the page only after it has been synchronized. Old-window property packets are ignored.

Lectern button IDs are **1** = previous page, **2** = next page, **3** = take book, and **100 + pageIndex** = jump to a zero-based page. Taking the book removes it from the lectern and inserts it into the player's inventory, or drops it when inventory insertion fails. Page changes are clamped by LecternBlockEntity to the book's actual page range and update the lectern's powered/redstone state. The Rust runtime sends the vanilla enchant_item button-click packet and does not locally guess page count or predict the take-book side effects.

Primary source inspection: [LecternScreenHandler.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/screen/LecternScreenHandler.java), [LecternBlockEntity.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/block/entity/LecternBlockEntity.java), and [ScreenHandlerType.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/screen/ScreenHandlerType.java). These are decompiled community reference sources for the pinned 1.21.1 target, not an official Mojang source distribution.

#### StonecutterScreenHandler slot rules and QUICK_MOVE

Vanilla 1.21.1 registers Stonecutter as raw ScreenHandler type ID **24**. Its 38 slots are input 0, result 1, player main inventory 2..28, and hotbar 29..37.

Input slot 0 accepts a stack directly; the handler's player-inventory QUICK_MOVE path is more selective. It checks whether the synchronized recipe manager has any `minecraft:stonecutting` recipe whose ingredient matches the source item. The Rust client extracts the expanded ingredient item IDs from `declare_recipes`. Until that recipe snapshot arrives, a non-empty player-source QUICK_MOVE returns `StonecuttingKnowledgeUnavailable` rather than guessing.

The QUICK_MOVE branches are:

1. Input slot 0 returns to player slots 2..37 in forward order.
2. Result slot 1 returns to player slots 2..37 in reverse order.
3. A player item with a stonecutting recipe targets only input slot 0; if that target cannot accept it, there is no fallback to the general inventory route.
4. Other main-inventory items in slots 2..28 move to hotbar 29..37; other hotbar items in slots 29..37 move to main inventory 2..28.

The result is selected through the Stonecutter recipe UI. Taking it unlocks the selected recipe, consumes one input item, and refreshes the result. The adapter therefore disables speculative take/insert for result slot 1; recipe selection, output creation, input consumption, and result refresh remain server-authoritative.

Primary source inspection: [StonecutterScreenHandler.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/screen/StonecutterScreenHandler.java), [StonecutterBlock.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/block/StonecutterBlock.java), and [ScreenHandlerType.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/screen/ScreenHandlerType.java). These are decompiled community reference sources for the pinned 1.21.1 target, not an official Mojang source distribution.


#### BeaconScreenHandler slot, payment tag, properties, and effect selection

Vanilla 1.21.1 registers Beacon as raw ScreenHandler type ID **9**. Its 37 slots are payment slot 0, player main inventory 1..27, and hotbar 28..36. The payment slot accepts only items in the synchronized `minecraft:item / minecraft:beacon_payment_items` tag and caps its stack at one. Until that tag is present, the Rust adapter keeps insertion disabled and refuses to guess payment-item QUICK_MOVE matches.

Vanilla QUICK_MOVE from payment slot 0 targets player slots 1..36 in reverse order (hotbar first). A player item targets payment slot 0 only when the payment slot is empty, the source stack count is exactly one, and its item ID is in the synchronized payment tag. Otherwise, player main slots 1..27 shuttle to hotbar 28..36, and hotbar slots 28..36 shuttle to main slots 1..27. The adapter mirrors those source-specific branches and never treats a whole stack as a valid payment.

The handler synchronizes three properties: property 0 is Beacon pyramid level; property 1 is the primary status-effect registry ID plus one; property 2 is the secondary status-effect registry ID plus one. Zero in either effect property represents no selected effect. The client exposes effect IDs as zero-based registry IDs after decoding this offset.

Effect selection uses the dedicated 1.21.1 `set_beacon_effect` packet, not a generic ScreenHandler button packet. Its `primary_effect` and `secondary_effect` fields are optional zero-based raw IDs from the built-in `minecraft:mob_effect` registry. That registry is static in Vanilla 1.21.1 and is **not** sent in Configuration `registry_data`; looking it up in the dynamic registry store is therefore incorrect. The raw IDs follow `StatusEffects` bootstrap declaration order: Speed=0, Haste=2, Strength=4, Jump Boost=7, Regeneration=9, and Resistance=10. The ScreenHandler property values encode a selected effect as raw ID + 1, while `set_beacon_effect` sends the raw ID itself.

The primary effect tier requirements are Speed/Haste at level 1, Resistance/Jump Boost at level 2, Strength at level 3, and Regeneration at level 4. At level 4 the secondary button upgrades the currently selected primary effect to level II; the secondary effect ID must therefore equal the primary effect ID. The UI does not offer an independent fixed secondary-effect list. The runtime checks the active Beacon window, synchronized properties, payment slot, payment tag, and pyramid level before sending. Payment consumption and resulting property changes remain server-authoritative.

Primary source inspection: [BeaconScreenHandler.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/screen/BeaconScreenHandler.java), [BeaconBlockEntity.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/block/entity/BeaconBlockEntity.java), [BeaconScreen.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/client/gui/screen/ingame/BeaconScreen.java), and [ScreenHandlerType.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/screen/ScreenHandlerType.java). These are decompiled community reference sources for the pinned 1.21.1 target, not an official Mojang source distribution.


#### CrafterScreenHandler input slots, properties, and recipe preview

Vanilla 1.21.1 registers the Crafter menu as raw ScreenHandler type ID **7**. It has **46** slots: the row-major 3×3 input grid at 0..8, player main inventory at 9..35, hotbar at 36..44, and a display-only recipe preview at slot 45.

Crafter handler properties 0..8 each encode an input slot: **0 = enabled**, **1 = disabled**. Property **9** is the triggered flag. The server sends all ten values through Set Container Property (`craft_progress_bar`); the client exposes them only when all ten have arrived. Property updates also immediately adjust local insertion rules, including when they arrive before the initial full slot snapshot.

The UI changes enabled state through the dedicated 1.21.1 `set_slot_state` packet, with `slot_id`, `window_id`, and `state` fields. The boolean means enabled. Vanilla server-side `CrafterBlockEntity.setSlotEnabled` only changes an empty input slot, so the Rust command API rejects occupied slots and invalid indices before sending. The server property update remains authoritative.

CrafterInputSlot accepts insertion only while its corresponding property is enabled. The result preview at slot 45 is display-only for ordinary clicks: it cannot be taken or inserted. However, `CrafterScreenHandler.quickMove` explicitly treats slot 45 as a valid QUICK_MOVE source and routes its preview stack into input slots 0..8. The adapter models this exception with a separate `SlotRule.can_quick_move` permission; it does not grant ordinary take permission. The recipe preview is calculated by the server's active crafting recipe manager, so this client keeps the output server-authoritative rather than inventing a local result.

QUICK_MOVE behavior follows `CrafterScreenHandler.quickMove`: input slots 0..8 route to player slots 9..44 in reverse order; player slots 9..44 route to input slots 0..8 in forward order; preview source slot 45 also routes to input slots 0..8 in forward order. Disabled input slots remain in the ordered route but reject insertion through their per-slot rules, preserving vanilla destination traversal.

Redstone triggering and crafting are block behaviors, not menu actions. A rising redstone edge sets the triggered state and schedules a server tick; the server resolves the recipe, distributes output/remainders, consumes inputs, and clears the crafting animation state. The Rust menu API exposes the synchronized trigger property but does not predict block-level crafting or output spawning.

Primary source inspection: [CrafterScreenHandler.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/screen/CrafterScreenHandler.java), [CrafterInputSlot.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/screen/slot/CrafterInputSlot.java), [CrafterOutputSlot.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/screen/slot/CrafterOutputSlot.java), [CrafterBlockEntity.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/block/entity/CrafterBlockEntity.java), [CrafterBlock.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/block/CrafterBlock.java), and [ScreenHandlerType.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/screen/ScreenHandlerType.java). These are decompiled community reference sources for the pinned 1.21.1 target, not an official Mojang source distribution.


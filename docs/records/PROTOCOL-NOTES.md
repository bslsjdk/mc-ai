# Vanilla 1.21.1 protocol notes

> Historical, evidence-labelled notes transferred from `qoder/records` at commit
> `151e764ccc07de661c2abb73b791890269356628` on 2026-12-10.
> These notes preserve verified findings from prior live probes, packet-byte
> captures, and minecraft-data comparisons. Re-run the relevant probe before
> relying on a detail after changing protocol versions or schemas.

Evidence tags:
- `live`: exercised against a live 1.21.1 server.
- `bytes`: checked against captured raw packet bytes.
- `data`: compared with minecraft-data and/or vanilla implementation.

## 1. Packet schemas and field names

- The schema is split into top-level `types / handshaking / status / login / configuration / play`; `play.{toClient,toServer}.types` uses `packet_*` keys. Strip the `packet_` prefix for most packet names, but the special registration name for `packet_common_settings` is `settings`, not `common_settings`. `live`
- Some fields are wrapped as two-element lists such as `["native", {...}]` (minecraft-data's native escape form). Expand this wrapper when loading schemas; otherwise relative paths for `compareTo` and `count` are wrong. `data`
- In `declare_commands`, a root command's literal name is at `node["extraNodeData"]["name"]`; `node["name"]` is not present. The server only sends command branches allowed by the current permission level. A small command tree can be a permissions issue, not an encoding issue. `live`
- In `declare_recipes`, each recipe ID is stored in the `name` field, not `recipeId`. The corrected mapper decoded 1,290 recipes in the original probe. `live`
- `SpawnInfo` fields include `dimension, name, hashedSeed, gamemode, previousGamemode, isDebug, isFlat, death, portalCooldown`. Its `gamemode` is a string name such as `"survival"`; `game_state_change.gameMode` is a varint integer. Do not mix the representations. `live`
- Two known minecraft-data issues were recorded and handled by schema overrides rather than broad code guesses:
  - Anonymous NBT was represented as `anonOptionalNbt`, adding a presence byte that vanilla does not send for these fields. This affected six types, including sign updates and container lore. Captured bytes began with the compound tag directly. `bytes`
  - The recipe type table retained the removed 1.21.1 `crafting_special_repairitem` entry, shifting subsequent IDs by one. `data`

## 2. Encoding details

- `position` is a packed bit field whose wire order is x, z, y, not x, y, z. Passing a positional triple can silently swap y and z. Project convention: represent `position` as a named dictionary. `bytes`
- Fixed-length `buffer` / `ByteArray` fields use `{"count": N}` to mean exactly N bytes with no length prefix (examples include the 256-byte chat signature and 3-byte acknowledged-chat buffer). Encoding them as variable-length arrays adds a prefix and can make the server ignore the packet. The encoder pads/truncates to the fixed size. `bytes`
- A string `count` can be a relative-scope path; it is only known during decode. The codec must distinguish a scope reference from a numeric count.
- For optional NBT compounds, a `TAG_End` where a compound is expected is decoded as `None`. This allows bare-tag optional compounds to work (for example, querying a normal block returns `nbt: None`). `live`

## 3. Login and compression

- The server can put `login_compression` and `login_success` into the same TCP segment. Switch framing at the moment the compression packet is decoded, not later in a login coroutine, or the second frame may be decoded using the old framing mode. The recorded live probe completed ten consecutive logins without this failure. `live`
- With `online-mode=false`, the server does not send `encryption_request`; the encryption path is not used. For unsigned chat in the offline test server, `enforce-secure-profile=false` is also required. `live`

## 4. Chunks and block states

- The number of chunk sections, whether biomes are inline, and the presence of `trust_edges` are version-dependent. In 1.21.1, light's `trust_edges` is a boolean and sky/block arrays are ordered by section.
- 1.21.1 no longer sends a separate constant `chunk_biomes` sub-chunk packet. An all-zero biome array is valid.
- A block's state IDs form a contiguous range beginning at `minStateId`. Properties form a mixed-radix index in which the final property changes fastest; boolean property order is `true, false`. This was checked against captured chunk data. `bytes`

## 5. Entities and player state

- `update_health` has no `entityId`; it always refers to the local player. A captured packet decoded as health 0.0, food 20, saturation 14.6 and was cross-checked against RCON entity data. `bytes`
- The observed death flow is `death_combat_event` plus `update_health(0.0)`, followed by the client sending `client_command{actionId: perform_respawn}`; the server then responds with `respawn`, `login`, and position updates. The server does not respawn the client automatically. `live`
- Entity type on the wire is a `type_id` varint, not a string name. A name table is a separate data source; where the table is unavailable, the historical reference implementation emitted a fallback such as `entity#58`. `live`
- `set_passengers` / `attach_entity` determine riding relationships. The local player's own passenger list is the reverse-direction evidence for what the player is riding.

## 6. Containers and inventory

- A container window's final 36 slots are the player's inventory: 27 main-inventory slots followed by 9 hotbar slots. For a container with 54 preceding slots, the first hotbar slot is 54, not 36. Use `player_base = total_slots - 36`. `live`
- In window 0 (the player's own inventory), shift-click is a no-op because there is no other container destination. Moving items internally requires the appropriate pickup/place click sequence. `live`
- The 1.21 `ContainerClickType` values recorded for this protocol are `0 pick, 1 shift, 2 number, 3 clone, 4 throw, 5 drag, 6 subtask`. Do not use obsolete pre-1.17 tables.
- The server does not echo the client's own `close_window` packet. Clear local open-window state locally when closing; otherwise a stale window ID can remain. `live`
- Internal `ItemStack` fields are `item_id` and `count`, not `itemId` / `itemCount`. An empty item is represented as a stack with count zero, not necessarily `None`.

## 7. Mining and movement

- `block_dig.status` is a normal varint: `0 start, 1 abort_edit, 2 finish, 3 drop_stack, 4 drop_item, 5 release, 6 swap_hands`. Cancelling a break must send abort; merely stopping local input can leave the server's break state active. `live`
- The observed mining sequence is face target → select correct tool → `dig_start` → wait for server-side progress → `dig_finish`. Sending finish without sufficient progress can be ignored by the server. `live`
- Client prediction must match server movement or the server corrects the client. The historical probe measured walking at 4.14 blocks/s and sprinting at 5.647 blocks/s over one second; one position packet was accepted without rubber-banding. `live`
- Do not settle a player onto terrain in an unloaded chunk. The old reference implementation used a pending-settle state and froze until the relevant chunk arrived, avoiding a predicted fall into the void. `live`

## 8. Chat and tab completion

- In 1.21.1, serverbound `chat_message` includes signature, acknowledged-chat buffer, message, timestamp, and the key-signature sequence. With secure profiles disabled on the test server, the signature can be absent, but the three-byte acknowledged buffer remains required. `bytes`
- Reply to signed chat with `acknowledge_chat`; otherwise the server's unacknowledged-message count can accumulate.
- Play-state `tab_complete` has `transactionId, start, length, matches[{match, tooltip}]`. Configuration-state `chat_suggestions` is a different packet with `action, entries[]`. Do not wait for one when the other is expected. `live`

## 9. Permissions and abilities

- `abilities.flags` is an i8 bit mask: `0x01 invulnerable, 0x02 flying, 0x04 allow_flying, 0x08 creative`. A Creative observation of `0x0d` corresponds to invulnerable + allow-flying + creative. `live`
- For deterministic integration tests, use RCON for server setup commands such as `/setblock`, `/damage`, and `/op`, rather than depending on player permissions. `live`

## 10. Previously unresolved observations

These were explicitly retained as observations rather than promoted to protocol rules:

- `query_block_nbt` returned a packet with `nbt: None` for a normal grass block and a compound for a chest. A prior timeout was suspected to occur before the target chunk had finished loading; check chunk availability before treating an NBT timeout as a codec bug. `live`
- Attribute name mapping such as `generic.max_health` to `Entity.max_health` was working, but modifier arithmetic (base + add + multiply-base + multiply-total) had only a simplified implementation and needed more probes.
- Several utility packets (`select_trade / enchant / set_beacon / generate_structure / spectate`) had been encoded against the schema but lacked a real business-flow validation. Do not mark them operational solely from schema-level tests.

---

When changing packet schemas or upgrading beyond protocol 767, treat these notes as hypotheses to revalidate, not as cross-version guarantees.

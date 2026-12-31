# P1 · 外部统一接口契约（Bridge 协议扩展）

- 范围：在现有 `mc-ai-bridge-protocol` 回环 IPC（协议 1.0，UTF-8 JSON 行帧）上扩展统一操作接口；**先文档/接口，后由客户端侧实现**。
- 模块：`mc-ai-bridge-protocol` 新增 `io.mcai.bridge.protocol.unified` 纯 Java DTO；版本能力模型见 `mc-ai-version-api` / `docs/P1-VERSION-ADAPTER-SPI.md`。
- 向后兼容：保留现有 `player_state`、`set_input`、`set_look`、`release_input`、`request_inventory`、`inventory_snapshot`、`request_blocks`、`blocks_snapshot`、`block_delta`、`request_entities`、`entities_snapshot`、`request_container`、`container_snapshot`、`action_use`、`action_attack`、`close_screen` 等消息；新增的 `operation_request` / `operation_result` / `request_capabilities` / `capabilities_snapshot` 是可选能力，旧 agent 不支持时返回明确 `UNSUPPORTED` 错误而不是假装成功。

## 1. 统一消息

- `operation_request{requestId, operation, arguments:{...}, deadlineTick?}`（下行，**外层统一入口**）→ 先回 `operation_accepted{requestId, deadlineTick}`（可并入 result 前的事件），最终必须回 `operation_result`。
  - **当前实现对齐（B p4 `ae7ac67` 已补齐）**：控制侧 `UnifiedControlClient.executeOperation(operation, arguments, timeoutMs)` 对动作 op 及 `player.state`/`inventory`/`container`/`capability.discovery`/`world.blocks`/`world.entities` 均发送原生 `operation_request`，等待匹配 requestId 的 `operation_result` 并解析为 `OperationResult`（中间 `action_result` 仍入 history）；超时返回 TIMEOUT + error{code=TIMEOUT, reason=TIMEOUT}，不把静默当成功。`world.blocks`/`world.entities` 的 arguments 分别为 minX/minY/minZ/maxX/maxY/maxZ 和 radius，Agent 转 request_blocks/request_entities 并包装 observation=snapshot。`item.pickup` 由控制侧轮询 inventory 验证（Agent 返回 UNSUPPORTED 表示非一等命令）；`executeAction` 直接命令+action_result 保留给兼容/进度场景。
  - Agent 侧 `request_capabilities` 已返回 `capabilities_snapshot`；当前 Agent 快照把 `crafting`/`item.pickup` 标 UNAVAILABLE（两者为控制侧组合/等待验证语义，非一等 agent 命令；真实工作台/熔炉/拾取证据在 place 探针；不宣称一等能力）；`action_use_hold` requestId→action_result/operation_result 已由 B 补齐（`88ccb8e`/`ae7ac67`），控制侧 `actionUseHold` 可等待。
- `operation_result{requestId, operation, state, verified, detail, error?, observation?, tick}`：
  - `state`：REQUESTED/ACCEPTED/RUNNING/VERIFIED/FAILED/UNSUPPORTED/TIMEOUT/CANCELLED。
  - `verified=true` 只在真实游戏状态变化/观测验证通过后出现；不把“API 调用没抛异常”当成功。
  - `error{code, message, retryable, reason}`，reason 枚举：NOT_IMPLEMENTED/VERSION_UNSUPPORTED/LOADER_UNSUPPORTED/ENVIRONMENT_MISSING/NOT_VERIFIED/DISABLED_BY_CONFIGURATION/PROTOCOL_UNSUPPORTED/INTERNAL_ERROR。
- `request_capabilities{}` → `capabilities_snapshot{version, adapterId, loader, capabilities:[{id, availability, detail, degradations, error?}]}`；availability 与 `CapabilityAvailability` 同义。
- `api_error{requestId?, operation?, error}` 用于协议级错误；未知能力/版本不匹配必须给缺失原因。
- `action_result{requestId, action, status, ticks, reason?, errorCode?, stateDelta?}`（稳定动作结果；由带 requestId 的动作命令产生）：
  - `action` 为动作命令名（如 `action_break`、`select_slot`、`action_drop`、`click_container_slot`、`action_interact`、`inventory_move`、`inventory_equip`、`action_use`、`action_attack`）；
  - `status`：ACCEPTED / STARTED / COMPLETED / FAILED / REJECTED；`ticks` 为动作开始后经过的客户端 tick；
  - `reason`/`errorCode`：FAILED/REJECTED 必须带 errorCode（可附人类可读 reason）；不支持能力用 REJECTED + `UNSUPPORTED`/`NOT_IMPLEMENTED`，超时用 FAILED + `TIMEOUT`；
  - `stateDelta`：真实游戏观测变化（如 `{beforeBlockId, afterBlockId, pos:{x,y,z}}`、`{inventory:{slot,itemId,delta}}`、`{selectedSlot}`、`{container:{slot,itemId,count}}`、`{entity:{id,dead}}`、`{screen}`）；COMPLETED 必须至少带 `stateDelta` 真实证据或 reason；
  - 兼容策略：协议仍为 1.0，`action_result` 与上述命令为**可选增量消息**，不改变旧消息语义；旧 Agent 收到新命令回 `REJECTED`/`UNSUPPORTED`；新 Agent 对旧 `action_use`/`action_attack` 可继续发既有 `block_delta`/`entities_snapshot`/`inventory_snapshot` 而不强制 `action_result`；未来不兼容变更才升 major。

Java DTO（`io.mcai.bridge.protocol.unified`）：`OperationRequest`、`OperationResult`、`ApiError`、`CapabilityInfo`、`CapabilitySnapshot`、`ExecutionState`、`ErrorReason`、`UnifiedOperations`，均带 `toJson()`/`from(JsonObject)` 与单测往返校验。

## 2. 操作清单与验证要求

| 操作名 | 能力 ID | 参数（arguments） | 真实结果验证（observation/证据） |
|---|---|---|---|
| `client.world_join` | client.world_join | 无/启动 | 真实客户端进入单人世界/世界会话证据（launcher/agent 日志），当前 26.3 仅此项已验证 |
| `player.state` | player.state | 无/订阅 | 现有 `player_state` 流：tick/位置/速度/朝向/onGround/尺寸/潜行疾跑/eyeHeight |
| `inventory` | inventory | 无 | `inventory_snapshot` 槽位内容；操作后对比 slot/itemId/count |
| `inventory.move` / `inventory.equip` | inventory.move / inventory.equip | fromSlot/toSlot/slot/armorSlot | inventory_snapshot 前后槽位差异 |
| `inventory.hotbar_equip` | inventory.hotbar_equip | slot/hand/armorSlot | 选中槽/装备变化通过 `player_state`/inventory 快照确认 |
| `world.blocks` | world.blocks | minX..maxZ 区域 | `blocks_snapshot` 状态、chunk loaded 标记、blockId/shape_entry |
| `world.entities` | world.entities | radius | `entities_snapshot`（id/type/feet/velocity/alive） |
| `player.movement` | player.movement | forward/sideways/jump/sprint/sneak + deadline | 使用现有 `set_input`/`release_input`；以位置/速度/输入回显与 deadline 验证，失败/超时释放输入 |
| `player.look` | player.look | yaw/pitch | `set_look` 后 `player_state.yaw/pitch` 在容差内 |
| `block.break` | block.break | x,y,z,face? | 目标方块状态变化（`block_delta`/快照）+ 掉落/物品变化；未变则 TIMEOUT/FAILED |
| `block.place` | block.place | x,y,z,face,hand? | 目标位置方块变为预期 blockId + inventory 对应物品减少 |
| `item.use` | item.use | hand, target? (x,y,z,face) | `action_use` 后方块/实体/容器界面/物品变化验证 |
| `item.drop` | item.drop | slot, count? | inventory 减少 + 世界实体/物品变化 |
| `item.pickup` | item.pickup | radius/entityId? | inventory 增加 + 实体消失/数量变化 |
| `container` | container | x,y,z / action(open/close/transfer) | `container_snapshot` 内容变化/界面打开关闭（`player_state.screen`） |
| `crafting` | crafting | recipe/slots, tablePos? | 输出槽/背包物品变化；工作台界面/配方匹配；缺失实现返回 NOT_IMPLEMENTED |
| `entity.attack` | entity.attack | entityId | `entities_snapshot` 目标 alive/health/消失 + 攻击反馈 |
| `entity.interact` | entity.interact | entityId, hand? | 实体/容器/交易/骑乘状态变化或界面打开 |
| `execution.results` | execution.results | requestId? | 统一 `operation_result`/`action_result` 状态/验证/错误查询；终态不可逆 |
| `capability.discovery` | capability.discovery | 无 | `capabilities_snapshot` 与版本描述一致；缺失能力返回原因 |

新增协议命令（schema 已落 `mc-ai-bridge-protocol`/本文档，客户端侧 Agent 按此实现）：
- `action_break{requestId, x, y, z, face?}` → `action_result`；`stateDelta` 必须含方块前后 blockId（`block_delta`/快照交叉验证）。
- `select_slot{requestId, slot}` → `stateDelta:{selectedSlot}`（快捷栏/选中槽真实变化）。
- `action_drop{requestId, slot?, all?}` → `stateDelta:{inventory:{slot,itemId,delta}}`（物品掉落/减少）。
- `click_container_slot{requestId, slot, button, clickType?}` → 按原版 `ContainerInput`/`AbstractContainerMenu.clicked` 槽位语义（button 0/1/2、clickType 如 PICKUP/QUICK_MOVE/SWAP/THROW/QUICK_CRAFT/PICKUP_ALL；客户端需映射枚举）；`stateDelta` 含容器/背包变化与 `screen`。
- `action_interact{requestId, entityId?, hand?, x?, y?, z?, face?}` → 非攻击交互（实体用 `interact`/`useItemOn` 真实结果，`stateDelta` 实体/方块/界面变化）。
- `inventory_move{requestId, fromSlot, toSlot}`、`inventory_equip{requestId, slot, armorSlot}` → `stateDelta` 槽位物品变化；能力缺失返回 REJECTED/UNSUPPORTED。
- `action_use`/`action_attack` 新增 **requestId** 支持：带 requestId 时 Agent 必须回 `action_result`（action=命令名，COMPLETED 带真实物品/方块/界面 stateDelta，FAILED/REJECTED 带错误码），旧无 requestId 行为保持。
- `action_use_hold{requestId?, hand?, ticks}`：**正式命令**（不再只是探针专用）；按住使用物品 ticks 个客户端 tick（1..200），终态回 `action_result`（COMPLETED 需物品消耗/状态变化 stateDelta，TIMEOUT/FAILED 给原因）；`UnifiedControlClient.actionUseHold` 已支持；B 的 1.21.1 真实客户端 milk 验证通过，requestId→action_result 待 B 补。
- `item.pickup`：归属**观察/等待校验操作**（不是客户端主动命令；原版自动拾取由客户端逻辑完成）；`UnifiedControlClient.executeOperation("item.pickup",{itemId,timeoutMs})` 轮询 `inventory_snapshot` 验证物品数量增加后返回 VERIFIED + 前后差值，未观察到返回 TIMEOUT；Agent 无需实现拾取动作。
- `click_container_slot` 的 `clickType`：使用 `ContainerClickType` 枚举（PICKUP/QUICK_MOVE/SWAP/CLONE/THROW/QUICK_CRAFT/PICKUP_ALL）；B p3 已在 1.21.1 完成全部映射并通过真实客户端工作台/熔炉探针（run `52398560041` / place job `162081390581`：CRAFT/QUICK_MOVE/SWAP/THROW/RIGHT_CLICK/FURNACE），26.3 clickType 支持仍待 26.3 探针验证；不支持的类型必须返回 REJECTED/UNSUPPORTED，能力声明不得提前宣称。
- 附魔/铁砧剩余 schema（B 下一轮解锁，未真机验证前不宣称）：
  - `SlotComponents` 已有 `enchantments:Map<String,Integer>`、`damage`、`maxDamage`、`customName`（B `4604153` 先发射 damage/maxDamage；enchantments/customName 待 B 发射，不得伪造）；`container_snapshot` 顶层可选 `enchantOptions:[{slot,levelCost,enchantmentId,level}]`（DTO `EnchantOption`，控制侧 `enchantOptions(snapshot)` 解析）。
  - 新命令 `click_menu_button{requestId?, buttonId}`：走原版菜单按钮点击（附魔台选项/按钮），带 requestId 时回 `action_result`/`operation_result`；`anvil_rename{requestId?, text}`：走原版铁砧改名发包，回 `action_result`/`operation_result`（COMPLETED 需 `components.customName` 变化证据）；两者已加入 `UnifiedOperations` 常量和控制侧 `clickMenuButton`/`anvilRename`，Agent 未实现前返回 UNSUPPORTED/NOT_IMPLEMENTED，不提前写能力矩阵。
- 生存状态字段决定（回应 B 下一轮需求，协议 DTO `PlayerVitals` 已落，控制侧 `playerVitals()` 解析）：在 `player_state` 作为**可选增量**字段提供 `health`、`maxHealth`、`foodLevel`、`saturation`、`airSupply`、`maxAirSupply`、`effects:[{effect,amplifier,duration}]`（`effect` 为 registry key；缺省表示未知，不当作 0；解析兼容旧 `id` 字段），不进入 `action_result` 核心；Agent 实现并真机验证后才登记相关能力。
- XP/经验字段决定（回应 B 的 `CLIENT-XP-COMPONENT-PROTOCOL-REQUIREMENTS.md`；协议 DTO 已落 `PlayerExperience`/`SlotComponents`，控制侧 `UnifiedControlClient.playerExperience()`/`slotComponents(snapshot,slot)` 解析）：**不加入 `action_result`/`operation_result` 核心字段**（避免动作结果 schema 膨胀）；采用**可选增量扩展**：`player_state` 可增 `experienceLevel`(int)、`experienceProgress`(float 0..1)、`totalExperience`(int)，Agent 未提供时按未知处理；槽位/item 组件作为可选增量对象 `components`（`enchantments`/`damage`/`customName` 等）加在 `inventory_snapshot`/`container_snapshot` 的槽位条目中，旧客户端忽略未知字段；附魔/铁砧/钓鱼的 `click_menu_button{buttonId}`、`anvil_rename{text}` 作为**规划命令常量**（协议 1.0 增量、暂不宣称支持，Agent 未实现时回 UNSUPPORTED/NOT_IMPLEMENTED）；`container_snapshot` 可选增加 `enchantOptions:[{slot,levelCost,enchantmentId,level}]`；`entities_snapshot` 钓鱼浮标可用现有 `type`，可选 `bobber` 状态字段不阻塞；实现并取得真实客户端证据后再在能力矩阵登记，当前 P1 不宣称 XP/附魔/铁砧/钓鱼能力。
- P1 新能力协议/控制侧（先落 schema+mapping，B 真机未过前矩阵保持 NOT_VERIFIED）：
  - `player.experience`（观察，控制侧已实现）：`UnifiedControlClient.executeOperation("player.experience")` 从最新 `player_state` 可选字段 `experienceLevel/experienceProgress/totalExperience`（+foodLevel/saturation）构造 `PlayerExperience.toJson()` 返回 `OperationResult{state=VERIFIED, observation=...}`；字段缺失返回 `UNSUPPORTED/NOT_VERIFIED`，不伪造；Agent 无需新增命令。
  - `player.respawn`（动作，wire `respawn_player`）：Agent 执行原版重生（`ServerboundClientCommandPacket(PERFORM_RESPAWN)` 路径），`stateDelta` 需玩家 controllable/死亡屏消失证据；控制侧 `respawnPlayer(timeoutMs)` 通过统一 `operation_request` 发送；未实现/未验证前 Agent 回 UNSUPPORTED/NOT_IMPLEMENTED。
  - `shield.block`（动作，wire `shield_block`）：args `{ticks, hand?}`，Agent 持盾举盾 ticks 个客户端 tick，需验证 blocking/耐久/击退或 stateDelta；控制侧 `shieldBlock(ticks,hand,timeout)`；未实现前 UNSUPPORTED。
  - `game.mode`（动作，wire `set_game_mode`）：args `{mode}`（survival/creative/adventure/spectator），Agent 仅在服务端允许/有权限时执行，并用玩家能力/state 变化验证；无权限/不支持回 REJECTED/UNSUPPORTED；控制侧 `setGameMode(mode,timeout)`；未实现前 UNSUPPORTED。
  - 上述能力已在 `CapabilityId` 声明（`player.experience`/`player.respawn`/`shield`/`game.mode`），26.3/26.4.1 矩阵在 B 真机探针通过前一律 UNAVAILABLE/NOT_VERIFIED。
- P2 协议/控制侧（先 schema，B 真机未过前矩阵 NOT_VERIFIED）：
  - `fishing.state` / `fishing.bite`（观察）：B `df45a24` 已在 `world.entities` 的 `fishing_bobber` 输出可选真实字段 `bobberBiting/bobberNibble/bobberTimeUntilHooked/bobberOpenWater/bobberHooked`；控制侧 `executeOperation("fishing.state")` 汇总为 `{bobberPresent,bobberCount,biteObserved,bobberBiting?,bobberNibble?,bobberTimeUntilHooked?,bobberOpenWater?,bobberHooked?}`（字段缺失不输出）；`CapabilityId.FISHING_BITE` 已声明并在矩阵中保持 UNAVAILABLE/NOT_VERIFIED 直到 opt-in 真机 `MC_AI_OPS_FISH_BITE=1` 拿到真实 `biting=true` + reel 后 bobber 消失。
  - `villager.trades`（观察，待 B 实现 agent）：`operation_request{operation:"villager.trades"}` 返回 `observation={offers:[{index,itemCostA:{itemId,count},itemCostB:{itemId,count},result:{itemId,count},uses,maxUses,tradeable}],villagerLevel,xp,emeraldBalance?}`；控制侧 `villagerTrades(timeout)`；无交易菜单回 NOT_APPLICABLE/UNSUPPORTED。
  - `trade.select`（动作，wire `trade_select`）：args `{offerIndex}`，agent 在交易菜单选择 offer 并（按 schema）QuickMove 结果槽；`operation_result`/`action_result` 带 `stateDelta{offerIndex,resultItem,resultCount,tradesUsed}`；控制侧 `selectTrade(offerIndex,timeout)`；权限/无菜单 REJECTED/NOT_APPLICABLE。
  - 专用菜单（砂轮/切石机/织布机/锻造台/制图台）复用 `container`/`click_container_slot`；B `eb2568a` 已加锻造台 opt-in（40 槽菜单、template+diamond_sword+netherite_ingot → slot3 netherite_sword、QUICK_MOVE、库存净变化、关屏）；`CapabilityId.SMITHING` 已声明 NOT_VERIFIED；B `e8dcdc2` 加制图台 opt-in（map+paper→slot2 产物/QUICK_MOVE/库存变化/关屏），`CapabilityId.CARTOGRAPHY` 声明 NOT_VERIFIED；B `fbfe5af` 加信标 opt-in（3x3 iron 金字塔+beacon+iron_ingot→BeaconMenu 支付槽→button0→验证 player_state.effects 真实 speed→关屏），`CapabilityId.BEACON` 已声明 NOT_VERIFIED；B `c6e0e94` 实现 `beacon.effect`/`beacon_effect`（ServerboundSetBeaconPacket primary `speed`，control 方法 `beaconEffect(primary,timeout)`；不使用 click_menu_button，因 BeaconMenu 无 clickMenuButton override）；P2 下一项酿造/药水：`CapabilityId.BREWING`/`POTION_EFFECT` 已声明 NOT_VERIFIED；B opt-in `MCAI_OPS_BREWING=1` 将复用 `container`/`click_container_slot` 验证 5 槽酿造台（water bottle+nether wart→awkward potion→加材料→效果药水→QUICK_MOVE 取物/库存变化），药水效果通过 `player_state.effects` 验证；不新增专用 agent 命令；未真机不标 supported。下一批 P2 能力 ID/schema（未真机前矩阵 NOT_VERIFIED）：`crossbow`（装填/射击/箭数/耐久/实体/命中验证；B `67bfdf87` 已加 opt-in `MCAI_OPS_CROSSBOW=1`，A 已加 26.x/1.21.1 opt-in CI step）、`trident`（B `aac43bbb` 已加 opt-in `MCAI_OPS_TRIDENT=1` 投掷：hold25+显式 release→验真实 minecraft:trident 实体+库存1→0；loyalty 收回/耐久暂未做；A 已加三版 opt-in CI step 与 strict `TRIDENT_OK`）、`elytra`（B `cc3e4a26`/`7631b2e`：`player_state.flying` 本为 `LivingEntity.isFallFlying`（非 creative flight），新增 `fallFlying`/`fallFlyingTicks`；新增操作 `elytra.fly`/`elytra_fly`（direct+operation_request allowlist+screenOpen，发原版 `ServerboundPlayerCommandPacket(START_FALL_FLYING)`；A 已加 `UnifiedOperations.ELYTRA_FLY`/`ELYTRIA_FLY_COMMAND` 与 `elytraFly(timeout)`）；探针 `ELYTRA_STATE`/`DIAG_ELYTRA_CHEST_YES/NO`/`ELYTRA_FLY_SENT`，仍要求真实 `flying/fallFlying=true`，矩阵 NOT_VERIFIED，当前 diagnostic-only）、`bed`（B `7631b2e` 已加 opt-in `MCAI_OPS_BED=1`：setblock red_bed/time midnight/difficulty peaceful→useBlock 床脚→轮询 `player_state.sleeping=true`→醒来→`BED_RESPAWN_READY` kill+respawn→验证重生在床 6 格内→BED_OK；A 三版 opt-in CI step(diagnostic-only 首轮)+strict 待真机证据；player_state 新增 `sleeping` mapping；未验 NOT_VERIFIED）；复用 `action_use_hold`/`action_use`/`container`/`click_container_slot`/entities/player_state，props 由 B 探针实现；未验不标 supported。制箭台（fletching table）原版 1.21.1/26.x 无 GUI/配方，不做假探针，文档记录不在能力范围；B `2488763` 已加 loom opt-in（40 槽菜单/banner/dye/pattern/slot3 产物/QUICK_MOVE/关屏）；`CapabilityId.LOOM` 已声明 NOT_VERIFIED；B `2488763` 还加 headless `modelBlockModels` future-skip 实验（默认关，仅显式 `-Dmcai.agent.resourceSkip.modelBlockModels=true`，CI `resource-skip-model-ab` 做 off/on 3 轮 join+metrics A/B，未证收益前不宣称）；B `5b56be8` 已加 `MCAI_OPS_STONECUTTER=1` 真机探针（38 槽菜单、slot0 放 stone、click_menu_button buttonId=0 选配方、slot1 产物、QUICK_MOVE、库存 stone 减少/产物增加、关屏）；`CapabilityId.STONECUTTER` 已声明并保持 NOT_VERIFIED 直到 opt-in 证据；B `f1c05fa` 已加 `MCAI_OPS_GRINDSTONE=1` 真机探针（39 槽菜单、slot0/1 放剑、slot2 结果、QUICK_MOVE、库存 2→1、关屏）；`CapabilityId.GRINDSTONE` 已声明并保持 NOT_VERIFIED 直到 opt-in 证据；载具控制：`vehicle.mount`（能力 ID `vehicle.mount`，矩阵 NOT_VERIFIED；B `MCAI_OPS_MOUNT=1` 真机探针复用 entity.interact + player_state.passenger + input sneak 验证马车上下马，不新增 agent 命令；boat/minecart 基线证据后定义 vehicle.control）；均先不标 supported。
- 握手版本兼容策略：协议仍为 **1.0**（Agents 握手只接受 1.0）；本次新增的 `action_result`、`action_use_hold`、`action_use/action_attack` 的 requestId 字段、`operation_request/result` 均为**可选增量能力**，不改变旧消息字段/语义，旧 Agent 对未知命令回 `REJECTED/UNSUPPORTED` 或不响应（控制侧超时给 TIMEOUT 错误，不当成功）；新 Agent 对旧无 requestId 命令保持旧行为。能力差异通过 `capabilities_snapshot`/版本矩阵报告；未来不兼容协议改动必须升 MAJOR 并通过握手拒绝旧版本，不静默降级。

通用规则：
- 每个 request 都有唯一 `requestId` 与 deadline；超时返回 `TIMEOUT` 并附带真实观测/未完成原因，客户端侧必须释放输入/关闭临时状态。
- 能力声明为 UNAVAILABLE/NOT_IMPLEMENTED 的操作必须在接受请求前/当 tick 返回 `UNSUPPORTED` + error/reason，不执行副作用、不伪装成功。
- 版本特有扩展使用带命名空间的 operation/能力 ID（`<namespace>.<name>`），不得改变上表通用语义；能力列表由 `capabilities_snapshot` 动态发现。
- 观察数据只传结构化必要字段（不传图片/声音/重复世界数据）；按需请求并带上界。

## 3. 与现有实现的衔接（与客户端侧 Agent B 协同）

- 已存在消息（player_state/inventory/block/entity/container/action_use/action_attack/set_input/set_look）继续可用；`operation_request` 的 action 操作由 Agent 侧映射到原版 `MultiPlayerGameMode`/`Player` 调用，并在后续 tick 用真实观测校验后发 `operation_result`。
- 版本能力模型（`mc-ai-version-api`）与协议能力 ID 对齐（字符串常量一致；协议侧不依赖版本 API 模块，保持纯协议 DTO）；客户端侧启动/连接后通过 `request_capabilities` 上报当前版本/loader/能力声明。
- 外层 operation_request 的 agent 侧映射约定（与 B 对齐）：
  - 收到 `operation_request{requestId, operation, arguments, deadlineTick?}` 时，把 `arguments` 平铺为等价直接命令 `{type: operation, requestId, ...arguments}` 走现有分发；动作 op 同名映射（`action_break/select_slot/action_drop/click_container_slot/action_interact/inventory_move/inventory_equip/action_use/action_attack/action_use_hold`）。
  - 观察 op 映射：`player.state`→最新 player_state；`inventory`→request_inventory/inventory_snapshot；`world.blocks`（arguments minX/minY/minZ/maxX/maxY/maxZ）→blocks_snapshot；`world.entities`（radius）→entities_snapshot；`container`（x/y/z 可选）→container_snapshot；`capability.discovery`→`request_capabilities{requestId?}` 返回 `capabilities_snapshot`（version 可来自 `mcai.agent.gameVersion` 或 unknown，不可用能力必须带 error/reason）；`item.pickup` 由控制侧轮询 inventory 验证（agent 不处理）。
  - 终态：动作 op 继续发 `action_result`（进度/细节），终态后补 `operation_result{requestId, operation, state, verified, detail, error?, observation, tick}`；COMPLETED→VERIFIED+observation=stateDelta；FAILED→FAILED+error{code,message,retryable,reason}；REJECTED 且 errorCode=UNSUPPORTED/NOT_IMPLEMENTED→UNSUPPORTED，否则 FAILED；超时→TIMEOUT。`error.reason` 支持 NOT_IMPLEMENTED/INVALID_ARGUMENT/TIMEOUT/ACTION_FAILED/NOT_VERIFIED/ENVIRONMENT_MISSING/VERSION_UNSUPPORTED/LOADER_UNSUPPORTED/DISABLED_BY_CONFIGURATION/PROTOCOL_UNSUPPORTED/INTERNAL_ERROR。
- 控制侧可调用实现：`mc-ai-bridge-protocol` 的 `io.mcai.bridge.protocol.unified.UnifiedControlClient`（单线程控制侧 facade）：
  - `connect(endpoint)`、`hello()`、`drain()`、`awaitControllablePlayerState(timeoutMs)` 观察玩家状态；
  - `requestInventory/requestBlocks/requestEntities/requestContainer/requestCapabilities` 按 requestId 等对应 snapshot；
  - `setInput/setLook/releaseInput` 控制；
  - `executeAction(action, arguments, timeoutMs)` 发送带 requestId 的动作命令并等待 `action_result` 终态（STARTED/ACCEPTED 中间态记录在 history）；超时返回 FAILED/TIMEOUT ActionResult，绝不把无响应当成功；
  - 便捷方法 `actionBreak/selectSlot/actionDrop/clickContainerSlot/actionInteract/inventoryMove/inventoryEquip`。
  - 已用脚本化回环 TCP 对端单测（`UnifiedControlClientTest`，5 tests total protocol）验证观察/快照/动作结果/拒绝/超时；真实客户端动作结果由 B 的 21.1/26.3 ops 探针按同 schema 验证并回填。
  - `request_capabilities` 由 agent 后续实现；在实现前客户端 `requestCapabilities` 超时返回 null/保留已有 snapshot，能力缺失可通过版本矩阵/`CapabilitySnapshot`/`action_result.errorCode=UNSUPPORTED` 获得。
- 控制侧（GeoPath3D/任务层）负责把统一操作转成具体任务；Agent B 实现新操作并回填真实客户端证据。

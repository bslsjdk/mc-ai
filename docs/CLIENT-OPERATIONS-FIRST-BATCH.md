# 第一批真实玩家操作（1.21.1 真实客户端）

日期：2026-12-28 · 范围：Agent B（Bridge Agent 操作执行 + 真实客户端探针）
原则：能力声明 → 调用命令 → 执行状态/日志 → 成功/失败反馈 → 真实游戏状态变化验证 → 异常恢复；
不使用模拟测试冒充真实客户端验收。协议新增响应消息由 Agent A 落协议；当前先复用已有
`block_delta`/`blocks_snapshot`/`inventory_snapshot`/`player_state` 与 Agent 日志。

## 1. 能力矩阵（本轮落地/已有/未做）

| 能力 | 状态 | 命令/探针 | 真实状态变化验证 |
|---|---|---|---|
| 方块放置 | 已有（本轮回归） | `action_use`（block hit）；`GeoPathPlaceProbe` 真实客户端 | `block_delta` + `request_blocks` 读取目标格 `minecraft:stone` + 背包石头 -1 |
| 方块破坏 | **本轮新增** | `action_break {x,y,z,face}`；`GeoPathOpsProbe`（CI `geopath-place-probe` 内） | 真实 `startDestroyBlock/continueDestroyBlock` 后 `block_delta` 且 `request_blocks` 目标不再为 `minecraft:stone`（air） |
| 快捷栏选择 | **本轮新增** | `select_slot {slot:0..8}`；`GeoPathOpsProbe` | `request_inventory.selectedSlot` 由 0 变 1 再回 0 |
| 丢弃物品 | **本轮新增** | `action_drop {fullStack}`；`GeoPathOpsProbe` | 真实 `LocalPlayer.drop(boolean)` 后 `request_inventory` 石头计数 -1 |
| 背包/容器读取 | 已有 | `request_inventory` / `request_container`；`GeoPathContainerProbe` | chest 屏幕打开 + `request_container` 快照 + 关闭 |
| 实体攻击 | 已有 | `action_attack {entityId}`；`GeoPathEntityProbe` | 实体从 `request_entities` 存活变为死亡 |
| 物品使用（持续 hold use） | **本轮新增** | `action_use_hold {ticks,hand}`（每 tick 调原版 `useItem`）；`GeoPathOpsProbe` | 面包数量真实减少（`GEO_OPS_PROBE_USE`） |
| 物品拾取 | **本轮新增（真实客户端）** | 服务器 `summon minecraft:item`（dirt）到玩家脚边；`GeoPathOpsProbe` | `request_inventory` 出现 dirt 数量增加（`GEO_OPS_PROBE_PICKUP`） |
| 装备/背包移动 | **本轮新增** | `move_item {fromSlot,toSlot,button}`（经 `MultiPlayerGameMode.handleInventoryMouseClick`/`handleContainerInput` 原版槽位点击）；`GeoPathOpsProbe` | `request_container` 验证胸甲从背包槽移到护甲槽 6、源槽清空（`GEO_OPS_PROBE_EQUIP`） |
| 实体非攻击交互 | **本轮新增** | `action_interact {entityId,hand}`（原版 `MultiPlayerGameMode.interact`）；`GeoPathOpsProbe` | 牛 + 空桶 → `milk_bucket` + 桶 -1（`GEO_OPS_PROBE_INTERACT`） |
| 容器槽位点击（clickType 完整） | **本轮新增** | `click_container_slot {slot,button,clickType}`：PICKUP/QUICK_MOVE/SWAP/THROW/CLONE/QUICK_CRAFT/PICKUP_ALL；`GeoPathOpsProbe` | 左键/右键/Shift/数字键/丢弃均按真实槽位变化验证（见 `docs/CLIENT-CRAFTING-FURNACE.md`） |
| 工作台合成 | **本轮新增（真实客户端）** | 打开 crafting_table 界面 + `inventory_move` 放 oak_log + `click_container_slot QUICK_MOVE` 取 output；`GeoPathOpsProbe` | 结果槽 oak_planks×4、Shift 后结果槽空且背包 planks+4、右键取半/丢弃/数字键交换真实验证 |
| 熔炉熔炼 | **本轮新增（真实客户端）** | 打开 furnace 界面 + raw_iron/coal 入槽 + 等 215 tick；`GeoPathOpsProbe` | 输出槽 iron_ingot×1、raw_iron 2→1、coal 2→1（XP 未暴露，见缺口） |

## 2. 本轮新增实现细节

- `BridgeHooks` 新增映射键（`tools/gen_agent_mapping.py` 1.21.1 官方 client mappings 生成）：
  `gamemode.startDestroyBlock`、`gamemode.continueDestroyBlock`、`gamemode.stopDestroyBlock`、
  `localplayer.drop`；复用已有 `blockstate.isAir`。新增命令：
  - `action_break`：解析 x/y/z/face（缺参数或目标为空气记录 `MC_AI_AGENT_BREAK_ERROR/SKIP`，
    不抛穿到 tick 主循环），`startDestroyBlock` 启动，随后每个客户端 tick 调用
    `continueDestroyBlock` 推进真实破坏进度；最多 200 tick，完成/中断写入
    `MC_AI_AGENT_BREAK_DONE`（含 ticks、broken、startTick、pos）；打开界面时中止并记录
    `MC_AI_AGENT_BREAK_ABORTED`。
  - `select_slot`：0..8 写回 `Inventory.selected` 字段（原版快捷栏选中），越界/异常记录
    `MC_AI_AGENT_SELECT_SLOT_ERROR` 不崩溃。
  - `action_drop`：调用 `LocalPlayer.drop(boolean)`，记录 `MC_AI_AGENT_DROP dropped=...`。
- 所有新增命令单独 `try/catch`，畸形/越界命令只记录错误，不破坏后续命令；`GeoPathOpsProbe`
  在正常操作后再发“对空气破坏 + 非法 slot 99”，验证 agent 仍可响应 `request_inventory`、
  `selectedSlot` 保持 0。
- `GeoPathOpsProbe`（`mc-ai-geopath`，`GeoPathStateProbe --ops` 分发）真实客户端流程：
  等可控玩家 → 服务器控制台给石头 → 选空气格放在地面石头上（`action_use`）→ 验证
  `block_delta`/`blocks_snapshot`/背包 -1 → `select_slot` 1/0 验证 → `action_break` 验证
  `block_delta`/air → `action_drop` 验证背包 -1 → 畸形命令恢复验证 → `GEO_OPS_PROBE_OK`。
- 接入现有 CI job：`tools/run_geopath_place_probe.sh` 在原有 place probe 通过后、同一真实
  客户端/服务器会话里运行 `--ops` 探针，并把输出追加到 artifact `probe.out`；没有改
  `.github/workflows/ci.yml`（B 不抢改共享 CI）。

## 2.1 与 A 的 P1 统一接口对齐（PR #128 `c617cbf`）

- A 已落 `mc-ai-bridge-protocol` 的 `ActionResult`/`ActionStatus` 与
  `docs/P1-UNIFIED-API-CONTRACT.md`；B 侧 `BridgeHooks` 已按该 schema 对带 `requestId` 的命令发送
  `action_result{requestId, action, status, ticks, reason?, errorCode?, stateDelta}`（不带
  requestId 时保持旧行为，不破坏既有探针）：
  - `action_break`：`STARTED` + 结束 `COMPLETED/FAILED`（`stateDelta.beforeBlockId/afterBlockId/pos`）；
  - `select_slot`：`COMPLETED`（`stateDelta.selectedSlot`）；
  - `action_drop {slot?, all?}`：支持 A 的 `slot`/`all` 字段并回 `stateDelta.inventory`；
  - `action_interact`：回 `stateDelta.entityId/hand/result`（真实实体结果由探针验证）；
  - `move_item`（旧别名）+ A 名称 `inventory_move {fromSlot,toSlot}`、
    `inventory_equip {slot,armorSlot}`、`click_container_slot {slot,button,clickType?}`：
    使用原版槽位点击并回 `stateDelta.inventory/container`；`clickType` 目前只实现 `PICKUP`，
    其他返回 `REJECTED/UNSUPPORTED`。
- 仍待 A 落/对齐：`operation_request`/`operation_result` 外層（item.use/block.place 等 operation
  名）、action_use 的 requestId 回执（旧消息可选）、`item.pickup` 的 action_result 归属
  （本轮由探针通过服务器 summon item + inventory_snapshot 验证）；`action_use_hold` 是 B 的扩展
  命令（不在 A schema 中）。

## 2.2 operation_request / operation_result 与能力声明（本轮对齐）

- `request_capabilities{requestId?}` → `capabilities_snapshot{version, adapterId, loader, capabilities[]}`
  （`player.state` 等 AVAILABLE；`crafting`/`item.pickup` 标 UNAVAILABLE+NOT_IMPLEMENTED，表示
  不是 Agent 一等 operation；`item.pickup` 由控制侧用 inventory 轮询验证）。
- `operation_request{requestId, operation, arguments}`：动作 op `action_break`/`select_slot`/
  `action_drop`/`click_container_slot`/`action_interact`/`inventory_move`/`inventory_equip`/
  `action_use`/`action_attack`/`action_use_hold` 转成等价直接命令并执行；终态后补外层
  `operation_result{requestId, operation, state, verified, detail, error?, observation, tick}`
  （action_result COMPLETED→VERIFIED，FAILED/REJECTED 映射 error/reason，STARTED 只发 action_result）；
  观察 op `player.state`/`inventory`/`container`/`capability.discovery` 直接回 VERIFIED+observation；
  `world.blocks`/`world.entities` 暂回 UNSUPPORTED（需后续把 sampler 包进 operation_result），
  `item.pickup` 回 UNSUPPORTED；未知 op 回 UNSUPPORTED/NOT_IMPLEMENTED。
- 真实客户端探针验证（run `52400801843` place job `162089212729`）：`GEO_OPS_PROBE_CAPABILITIES ok=true`、
  `GEO_OPS_PROBE_OPERATION state=VERIFIED verified=true ok=true`（`select_slot` operation 外层经
  action_result+operation_result 返回 observation.selectedSlot=1）。
- `action_use`/`action_attack` 带 requestId 时已回 `action_result`；`action_use_hold` 带 requestId 仍未
  回 action_result（下一轮补），`action_use_hold` 是否作为 A schema 正式命令待 A 确认。

## 3. 协议缺口（需 Agent A 落地）

1. 稳定 `action_result` 响应消息（建议字段：`type=action_result, requestId, action, status
   (ACCEPTED/STARTED/COMPLETED/FAILED/REJECTED), ticks, reason/errorCode, stateDelta`）：
   当前 `action_use`/`action_break`/`action_drop` 没有带 requestId 的完成/失败回执，探针只能
   靠日志与状态变化推断；需要 A 在 bridge-protocol 增加命令/响应 schema 与版本兼容说明。
2. 将 `action_break`、`select_slot`、`action_drop` 及后续 container slot click / entity
   interact 的命令与错误码写入协议文档/能力声明（当前是 Agent 侧新增命令，握手协议版本未变）。
3. 后续 container/crafting/furnace/equip 需要协议级槽位操作命令与结果反馈（含 server
   container 同步校验）；本轮已先用原版 `handleInventoryMouseClick`/`handleContainerInput` 路径
   提供 `move_item` 命令；需 A 将其纳入协议文档/能力声明并定义槽位操作结果回执。
4. 本轮新增命令建议 schema（供 A 落协议）：
   - `action_use_hold {ticks?:1..200, hand?:main|off, requestId?}` -> `action_result`（含 calls/ticks、消费/使用结果）；
   - `action_interact {entityId, hand?:main|off, requestId?}` -> `action_result`（Result 类型/实体状态变化）；
   - `move_item {fromSlot, toSlot, button?:0, requestId?}` -> `action_result`（slotBefore/slotAfter/containerId）。

## 4. 真实客户端证据

- **真实客户端已通过**：分支 `phase2/agent-b-p1`，commit `2fa87cb0f9a9ef5c99443933f94f0202e26167e0`，
  CI run `52365000154`，job `geopath-place-probe` `161967410109` success；探针输出（artifact `probe.out`）：
  - `GEO_PLACE_PROBE_OK`（原有放置探针回归）
  - `GEO_OPS_PROBE_PLACE block=minecraft:stone state=5 stoneBefore=15 stoneAfter=14 ok=true`
  - `GEO_OPS_PROBE_SELECT slot1=1 slot0=0 ok=true`
  - `GEO_OPS_PROBE_BREAK block=minecraft:air state=4 beforeState=5 ok=true`
  - `GEO_OPS_PROBE_DROP stoneBefore=30 stoneAfter=29 ok=true`
  - `GEO_OPS_PROBE_RECOVERY selectedSlot=0 invReadable=true ok=true`
  - `GEO_OPS_PROBE_OK`
  同 run 其余 18 个 job 全部 success（`client-memory-longrun` skipped），含 headless/state/nav/mode/
  container/entity/delta/task/program 等真实客户端回归。
- `GEO_OPS_PROBE` 从真实客户端状态验证（block_delta + blocks_snapshot + inventory_snapshot），
  未用模拟环境；原始 client/server 日志在 artifact `geopath-place-probe`。
- **最终真实客户端验收通过**（p2 commit `0f905f8207e19427427fe0eac1c87e7829be4dea`，CI run
  `52392403372`，`geopath-place-probe` job `162060712365` success；同一真实客户端/服务器会话）：
  - `GEO_PLACE_PROBE_OK`（旧放置回归）
  - `GEO_OPS_PROBE_PLACE block=minecraft:stone state=5 stoneBefore=31 stoneAfter=30 ok=true`
  - `GEO_OPS_PROBE_SELECT slot1=1 slot0=0 ok=true`
  - `GEO_OPS_PROBE_BREAK block=minecraft:air state=4 beforeState=5 ok=true`
  - `GEO_OPS_PROBE_DROP stoneBefore=30 stoneAfter=29 ok=true`
  - `GEO_OPS_PROBE_RECOVERY selectedSlot=0 invReadable=true ok=true`
  - `GEO_OPS_PROBE_USE milkBefore=2 milkAfter=1 hotbarSlot=1 ok=true`（持续 use 真实消耗）
  - `GEO_OPS_PROBE_PICKUP dirt=2 ok=true`（服务器 summon item → 真实拾取）
  - `GEO_OPS_PROBE_EQUIP fromSlot=40 toSlot=6 armorItem=minecraft:diamond_chestplate sourceAfter=null ok=true`
  - `GEO_OPS_PROBE_INTERACT cowId=23 milk=2 bucketBefore=2 bucketAfter=1 ok=true`（原版 interact 牛+桶）
  - `GEO_OPS_PROBE_OK`
  - 关键修复：`action_use_hold` 必须保持原版 `Options.keyUse` 按下（否则 `Minecraft.handleKeybinds`
    在 `player.isUsingItem()` 且 keyUse 未按下时每 tick `releaseUsingItem` 取消使用）；`select_slot`
    需经 `MultiPlayerGameMode.ensureHasSentCarriedItem` 同步服务端选中槽；break 完成后必须
    `stopDestroyBlock` 清 `isDestroying`；`run_geopath_place_probe.sh` 的 dedicated server
    需 `spawn-animals=true`（否则刷出的 cow 会被 `ServerLevel.tickNonPassenger` 丢弃）。
- 本地静态/编译：`mc-ai-bridge-agent` + `mc-ai-geopath` 主源码 `javac -Xlint:all` 通过；
  真实客户端是否通过以上述 CI 为准（不以本地静态检查冒充真实客户端验收）。

## 4. 第四轮（2026-12-29）：耕种/养殖 + 协议收尾

- 耕种：锄地→播种→骨粉→收获真实方块/stateId 验证（`docs/CLIENT-FARMING-BREEDING.md`）；
- 养殖：两头牛喂小麦→等待小牛实体（request_entities 数量 2→3）；
- 协议：`action_use_hold` requestId STARTED/COMPLETED/FAILED；world.blocks/world.entities
  operation_result 包装；界面打开时 operation_request/capabilities；`docs/CLIENT-XP-COMPONENT-PROTOCOL-REQUIREMENTS.md`
  列出附魔台/铁砧/钓鱼所需 XP/组件/改名/附魔按钮字段给 A。
- 附魔台、铁砧、钓鱼未做：等 A 对 XP/组件/rename/click_menu_button 的协议决策；本轮不伪造支持。

## 5. 第五轮（2026-12-29）：导航 recovery 修复 + 红石/载具探针

- blockchange 导航 recovery 失败根因与修复见 `docs/CLIENT-BLOCKCHANGE-RECOVERY-FIX.md`（near-goal
  单 waypoint 合成可执行 path；未降低到达判据）；修复后 blockchange/place/delta 全 success。
- 新探针阶段：红石 lever→相邻 redstone_lamp 的真实 stateId 开关验证；minecart 通过原版物品使用
  放在地面后验证 `entities_snapshot` 出现 `minecraft:minecart`（真机证据待 CI 结果；不胜提前宣称）。
- 26.3 packet hook 根因：identity mapping 点分 class 名 vs ClassFileTransformer 斜杠名；已在
  `BridgeAgent` + `PacketHookTransformer` 归一化（`220b7b0`），加 `PACKET_SETUP` 诊断日志。

- 红石/矿车真机通过（`docs/CLIENT-REDSTONE-VEHICLE.md`）：`REDSTONE_ON 14→16`/`OFF 14`、
  `VEHICLE_MINECART placed=true`；矿车需点击 rail 方块（`MinecartItem.useOn` 要求 BlockTags.RAILS）。

## 2. 武器/消耗品真实操作（2026-12-29，待真机验证）
- 阶段 21 弓：`BOW_READY` 清背包+给 bow/arrow 5；选弓、瞄准、`action_use_hold ticks=30`（requestId）→ 验证 action_result COMPLETED、`entities_snapshot` 出现 `minecraft:arrow`、arrow 数量减少、弓 `components.damage` >0；`BOW_OK`；判据未放宽。
- 阶段 22 金苹果：`APPLE_READY` 清背包+给 golden_apple 1；选物品、`action_use_hold ticks=40` → 验证 action_result COMPLETED、`player_state.effects` 含 `minecraft:absorption` 或 `minecraft:regeneration`、金苹果数量归 0；`APPLE_OK`。
- 能力声明、异常恢复（超时/FAILED/物品缺失）分别由对应阶段明确失败；未真机通过前不登记 capabilities。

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
| 容器槽位点击/工作台合成/熔炉 | 部分：底层 `move_item` 槽位点击已具备；合成/熔炉配方流程未做 | 需 A 的 `action_result` + 槽位命令 schema | 待实现 |
| 工作台合成 | **未做** | 需 container 交互 + 合成输出槽验证 | 待实现 |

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
- 本地静态/编译：`mc-ai-bridge-agent` + `mc-ai-geopath` 主源码 `javac -Xlint:all` 通过；
  真实客户端是否通过以上述 CI 为准（不以本地静态检查冒充真实客户端验收）。

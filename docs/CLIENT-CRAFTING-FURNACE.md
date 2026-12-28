# 工作台合成 / 熔炉熔炼 / 完整槽位点击（1.21.1 真实客户端）

日期：2026-12-29 · 范围：Agent B（Bridge Agent 操作执行 + 真实客户端探针）
状态：真实客户端已通过（`geopath-place-probe` CI，非模拟）。

## 1. 命令与槽位语义

- `click_container_slot {requestId?, slot, button, clickType?}`：通过原版
  `MultiPlayerGameMode.handleInventoryMouseClick(containerId, slot, button, ClickType, player)`
  （1.21.1；26.3 mapping 自动改用 `handleContainerInput`/`ContainerInput`）执行槽位点击。
  `clickType` 支持（全部由映射枚举转发）：`PICKUP`（左键 button=0 / 右键 button=1）、
  `QUICK_MOVE`（Shift 移动）、`SWAP`（数字键 hotbar 0..8）、`THROW`（Q 丢弃 button=0/1）、
  `CLONE`、`QUICK_CRAFT`、`PICKUP_ALL`；button 越界/不支持返回 `REJECTED INVALID_ARGUMENT/UNSUPPORTED`。
- `inventory_move {requestId?, fromSlot, toSlot, button?}` / `inventory_equip {requestId?, slot, armorSlot}`
  （`move_item` 为旧别名）：源槽 click 取出 + 目标槽 click 放入；带 requestId 回 `action_result`
  （`stateDelta.inventory` 含 from/to 前后 itemId/count）。
- `request_container` 响应新增可选 `containerId`（不改变旧字段/协议 1.0）；`request_inventory`
  在容器界面打开时也可响应（原实现只在无界面 tick 处理，导致 Shift 移动后读背包超时）。
- `click_container_slot`/`inventory_move`/`inventory_equip` 在容器界面打开时由
  `releaseWhileScreenOpen` 处理（不释放输入、不操作玩家移动），但仍不处理攻击/移动命令。
- `action_result` 按 A `docs/P1-UNIFIED-API-CONTRACT.md` 发送（带 requestId）：
  `stateDelta.container` 包含 slot/beforeItemId/afterItemId/beforeCount/afterCount/clickType/button；
  `select_slot` 会通过 `ensureHasSentCarriedItem` 同步服务端选中槽。

## 2. 真实客户端流程（GeoPathOpsProbe 内）

1. `GEO_OPS_PROBE_CRAFT_READY`：脚本 `setblock ... crafting_table` + `give oak_log 1`；
   探针确认方块为 `minecraft:crafting_table`、`action_use` 打开界面、`request_container`
   验证 `size>=46 && containerId!=0`；`inventory_move` 把 oak_log 放入 3x3 网格槽 1；验证结果槽 0
   为 `minecraft:oak_planks`×4。
2. `click_container_slot` QUICK_MOVE 点击结果槽 0（Shift 左键）：验证结果槽空且背包
   planks +4；右键 PICKUP 点击 planks 栈（button=1）：验证栈数量 4→2；SWAP 数字键在
   背包槽与 hotbar 槽间交换并换回；THROW 丢弃一个石头（29→28）。
3. `GEO_OPS_PROBE_FURNACE_READY`：脚本 `setblock ... furnace` + `give raw_iron 2` + `give coal 2`；
   探针确认方块、打开界面（`size>=39 && containerId!=0`）、把 raw_iron 放入槽 0、coal 放入槽 1；
   等待 215 client tick 后验证输出槽 2 为 `minecraft:iron_ingot`×1、raw_iron 2→1、coal 2→1；关闭界面。
4. 全程玩家位置不变、无模拟调用；失败会返回非零并附 server/client log。

## 3. 真实客户端证据（CI）

- run `52398560041`（commit `920a49e`，分支 `phase2/agent-b-p3`）`geopath-place-probe`
  job `162081390581` **success**（同 run delta `162081390605` success）：
  - `GEO_OPS_PROBE_CRAFT_RECIPE logSlot=42 result=minecraft:oak_planks count=4 ok=true`
  - `GEO_OPS_PROBE_QUICK_MOVE planksBefore=0 planksAfter=4 resultEmpty=true ok=true`
  - `GEO_OPS_PROBE_THROW slot=37 countBefore=29 countAfter=28 ok=true`
  - `GEO_OPS_PROBE_RIGHT_CLICK slot=45 countBefore=4 countAfter=2 ok=true`
  - `GEO_OPS_PROBE_FURNACE_LOAD input=minecraft:raw_iron fuel=minecraft:coal ok=true`
  - `GEO_OPS_PROBE_FURNACE output=minecraft:iron_ingot count=1 rawLeft=1 coalLeft=1 ok=true`
  - `GEO_OPS_PROBE_CRAFT_OK`、`GEO_OPS_PROBE_FURNACE_OK`、`GEO_OPS_PROBE_OK`
- 最终 run `52400801843`（commit `f357ad9`，job `geopath-place-probe` `162089212729` success，
  含 A main merge）全部通过：
  - `GEO_OPS_PROBE_SWAP sourceSlot=38 hotbarStoneSlot=37 button=0 ok=true`（数字键交换并换回）
  - `GEO_OPS_PROBE_THROW slot=37 countBefore=29 countAfter=28 ok=true`
  - `GEO_OPS_PROBE_RIGHT_CLICK slot=45 countBefore=4 countAfter=2 ok=true`
  - `GEO_OPS_PROBE_FURNACE output=minecraft:iron_ingot count=1 rawLeft=1 coalLeft=1 ok=true`
  - `GEO_OPS_PROBE_CAPABILITIES ok=true`、`GEO_OPS_PROBE_OPERATION state=VERIFIED verified=true ok=true`
  - `GEO_OPS_PROBE_CRAFT_OK`/`FURNACE_OK`/`OPS_OK`；同 run 18 success + 1 skipped，仅 A 的
    `launcher-vanilla-263-test` 收尾中。SWAP 的 earlier skipped 不再作为通过依据。
- 限制/缺口：经验（XP）未通过协议暴露（`player_state`/`inventory_snapshot` 无 XP 字段），
  熔炉只验证输入/燃料消耗与输出物品，不验证 XP；需 A 决定是否加 XP 字段。
- 26.3 的 crafting/furnace/clickType 尚未真实客户端验证（26.3 state probe 已通过，见
  `docs/CLIENT-VERSION-26.3-PREP.md`）；26.3 `ContainerInput` 枚举已在 mapping 中覆盖。

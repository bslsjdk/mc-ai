# 耕种 / 养殖真实客户端探针（1.21.1）

日期：2026-12-29 · 范围：B（真实客户端操作探针 `GeoPathOpsProbe`）

## 命令/状态验证
- 耕种（`GEO_OPS_PROBE_FARM_READY` 后脚本 `setblock dirt`+`give diamond_hoe/wheat_seeds/bone_meal`）：
  1. `select_slot` 选锄头 → `action_use` 对泥土块（face=up）→ `request_blocks` 验证方块变为
     `minecraft:farmland`（`GEO_OPS_PROBE_FARM_TILL`）；
  2. 选小麦种子 → `action_use` 对耕地 → 验证上方方块变为 `minecraft:wheat`（`FARM_PLANT`）；
  3. 选骨粉 → 连续 4 次 `action_use` 对作物 → 比较 `stateIdAt` 前后变化（`FARM_BONEMEAL`；
     只验证 age/state 变化，不依赖具体 age 数字）；
  4. `action_break` 收获 → 验证 wheat 消失（`FARM_HARVEST`）。
- 养殖（`GEO_OPS_PROBE_BREED_READY` 后脚本 `summon` 两头 `NoAI` 牛 + `give wheat 2`）：
  `select_slot` 小麦 → `action_interact` 两头牛 → 轮询 `request_entities`（radius 8）等待
  cow 数量 ≥3（40s 窗口，`BREED`）；验证真实出生的小牛实体，不仅看互动返回。
- 与既有 ops 相同：失败打印 `GEO_OPS_PROBE_FAILED` 并返回非零；不伪造支持。

## 证据/限制
- 初版证据见本轮 CI run/job（交接 §13）；若某一步失败，继续按日志修探针/命令，不把计划当通过。
- 经验/等级（XP）与物品组件（附魔、损坏值、自定义名）协议未暴露；见
  `docs/CLIENT-XP-COMPONENT-PROTOCOL-REQUIREMENTS.md`，附魔台/铁砧排在需求对齐后。
- 钓鱼/耕地水分/动物成长等未在本轮覆盖；26.3 未验证。

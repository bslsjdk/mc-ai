# 附魔台/铁砧等所需的协议字段需求（B → A）

日期：2026-12-29 · 范围：给 Agent A 的协议缺口清单（B 不擅自改 protocol 模块）

## 1. 经验/等级（附魔台、铁砧费用）
当前 `player_state` / `inventory_snapshot` / `container_snapshot` 都没有 XP 字段；附魔台需要
`xpLevel >= cost` 与 `xpProgress` 验证，铁砧修理/改名消耗等级也需要观测。建议 `player_state` 增加可选字段：
- `experienceLevel` (int)、`experienceProgress` (float 0..1)、`totalExperience` (int)；
- 可选 `foodLevel` (int)、`saturation` (float) 供食物/恢复类验证。
向后兼容：旧字段不变，新增字段可缺省；`player_state` 持续每 tick 发送，探针可在操作前后比较等级变化。

## 2. 物品组件（附魔结果、铁砧合并/改名、钓鱼耐久）
`inventory_snapshot`/`container_snapshot` 槽位目前只有 `slot/itemId/count`，看不到附魔/损坏/名称：
- 建议每槽位增加可选 `components` 或最小字段：`enchantments`（id→level）、`damage`/`maxDamage`、
  `customName`（字符串/null）；或 `itemStackNbt` 摘要。附魔台验证需要“附魔后 itemId 不变但
  enchantments 非空/等级增加”；铁砧验证 `customName` 变更与合并后 `damage` 降低/附魔合并。
- 附魔台选项（`EnchantmentMenu` 的 3 个提示槽：等级需求/附魔 id）目前不在 `container_snapshot`；
  可加 `enchantOptions`（每项 `{slot, levelCost, enchantmentId, level}`）或让 Agent 侧发
  `enchantment_options` 事件；需要新命令 `click_menu_button {buttonId}`（原版
  `MultiPlayerGameMode.handleInventoryButtonClick` / `ContainerButtonClick` 路径）以选择附魔。
- 铁砧改名需要原版 `ServerboundRenameItemPacket`（`AnvilMenu.setItemName`/客户端 EditBox 文本）：
  建议给 Agent 命令 `anvil_rename {text}`（或 `rename_item {containerId, slot, text}`），
  B 收到后在 Agent 侧调用原版重命名发送路径并回 action_result；铁砧合并（两件损坏工具）可先用
  `click_container_slot`/`inventory_move` 完成，输出槽 2 验证依赖上面的组件字段。
- 钓鱼：`entities_snapshot` 已有 `type`（`minecraft:fishing_bobber`），`world.blocks` 可验证水面；
  抛竿/收竿用现有 `action_use`/`action_use_hold` 即可；若需浮标咬钩/收杆状态可加可选字段，不阻塞。

## 3. 其他对齐
- `item.pickup`：Agent 返回 `UNSUPPORTED`，控制侧按 inventory 轮询验证（已按 A 约定）。
- `world.blocks`/`world.entities` operation 包装已实现（Agent 侧 `operationRequest` 直接回
  `operation_result`，observation 为原 snapshot）；仍待 A 在客户端真机/单测覆盖。
- `action_use_hold` 带 requestId 已回 STARTED/COMPLETED/FAILED action_result（COMPLETED 带
  calls/using stateDelta），是否纳入正式 schema 请 A 确认。
- operation_request 在界面已打开时也已接入 `releaseWhileScreenOpen`（容器点击/移动/观察）。
- 附魔台/铁砧/钓鱼排下一轮；先拿到本节字段/命令后再做真机验收，不提前宣称支持。


## 4. 进展（2026-12-29）
- A PR #131 已落 `PlayerExperience`/`SlotComponents` DTO 并决定可选增量；B `4604153` 已发射
  `player_state.experienceLevel/experienceProgress/totalExperience`，以及
  inventory_snapshot/container_snapshot 槽位的 `components{damage,maxDamage}`。
- 尚未发射 `components.enchantments`/`customName`；`click_menu_button{buttonId}`、`anvil_rename{text}`、
  `enchantOptions` 尚未实现；附魔台/铁砧真机仍在下一轮，等这些字段后接。


## 5. 生存状态字段（2026-12-29 第七轮）
- A PR #133 增 `PlayerVitals`/`EnchantOption` DTO 与控制侧 schema；`player_state` 可选增量
  `health/maxHealth/foodLevel/saturation/airSupply/maxAirSupply/effects`（缺省未知不当 0）。
- B 已发射：health/maxHealth/foodLevel/saturation/airSupply/maxAirSupply/effects
  （`effects` 数组元素 `{effect,amplifier,duration}`，effect 为 registry key）；映射 1.21.1 217 条 /
  26.3 219 条。`GeoPathOpsProbe` 新增 `GEO_OPS_PROBE_SURVIVAL` 真机检查（待 CI job 结果）。
- 仍需 A 合 PR #133 后控制侧解析验证；真实生存变化（饥饿/伤害/药水效果/空气耗尽）尚未做，
  下一轮补；`enchantOptions`/`click_menu_button`/`anvil_rename` 与 enchantments/customName 组件仍待接。

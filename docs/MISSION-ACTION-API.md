# Mission 动作扩充 API（mc-ai）

## DROP_ITEM（首项，已实现待真机）
- AST：`{"type":"DROP_ITEM","item":"minecraft:bread","slot":0,"fullStack":false,"timeoutMs":...}`
- 语义：先观察 `inventory.get` 做前置（`slot` 省略时用 selectedSlot；该槽位必须确实是 `item`，否则 `REJECTED/PRECONDITION_FAILED`，不发送 `action_drop`）；随后发送真实 `action_drop {slot?,fullStack?}`；`COMPLETED` 后等待 3 个 player_state tick 并观察 inventory；非 fullStack 要求 item 总数减少 >=1，fullStack 要求减少 >= 前置该槽位堆叠数；证据不足 `UNVERIFIED`，数量不对 `MISMATCH`（库存同步可重试最多5次）；取消/超时/非幂等重试规则沿用 ActionRuntime（TIMEOUT/FAILED/CANCELLED 记歧义签名，Retry/Fallback 同签名 `NON_IDEMPOTENT_RETRY`）。`action_drop` 带 slot 时 BridgeHooks 会选中该快捷栏槽位（真实副作用）；前置失败不发送。
- 测试：`Stage8ReliabilityTest.dropItemPreflightAndInventoryVerification`（正确前置发送+完成后 inventory 5→4 VERIFIED；错槽位 REJECTED/PRECONDITION_FAILED 不发 action_drop）；parser 验证。真实客户端验证待做（空手/手持 log 采集、掉落物观察/拾取、2x2 合成链）。
- 后续：OPEN_INVENTORY/CLICK_SLOT/CLOSE_SCREEN（2x2 合成/容器）、MOVE/EQUIP、ATTACK_ENTITY（真实 health/dead/掉落后置）、CRAFT/SMELT/TRADE；均复用 ActionRuntime 前置/后置/取消/非幂等。

## 容器/背包动作（已实现待真机）
- `OPEN_INVENTORY {}`：发 `open_inventory`（BridgeHooks 新增 requestId ack）；前置 `request_container`，完成后等 3 ticks 再 `request_container`，验证 `open=true`；失败/超时复用 ActionRuntime。
- `CLOSE_SCREEN {}`：发 `close_screen`（加 requestId ack）；完成等 3 ticks 后 `request_container`，验证 `open=false`。
- `CLICK_SLOT {slot 0..255, button 0..8=0, clickType=PICKUP|QUICK_MOVE|SWAP|THROW|QUICK_CRAFT|PICKUP_ALL|CLONE, timeoutMs?}`：发 `click_container_slot`；前置 container 快照，完成后等 3 ticks 再看 container，要求 open=true、containerId 不变、slots 确有变化（changedSlots 记录）；无变化 MISMATCH，观察不足 UNVERIFIED；最多 3 次验证重试。
- `MOVE_ITEM {fromSlot,toSlot,button?,timeoutMs?}`：发 `inventory_move`；同样容器前后快照验证 changedSlots>0。
- `EQUIP_ITEM {slot,armorSlot,button?,timeoutMs?}`：发 `inventory_equip`；同样容器前后快照验证 changedSlots>0。
- 语义：`open=true,size=46,containerId=0` 表示玩家背包屏幕（`open_inventory`）；容器/工作台打开时对应容器菜单；`open=false,size=0,slots=[]` 表示无屏幕，不伪造空容器（见 STAGE8-OBSERVATION-API）。`capabilities.get` 的 `mcai.actions` 已更新为 13 个（含 attack_entity/use_block + drop_item/open_inventory/close_screen/click_slot/move_item/equip_item；真机 assertions 待下一轮）；真机 2x2 合成/3x3/熔炉探针与 ATTACK/生存从零链待跑；本地 mc-ai-task 47/47、agent 边界 token 扫描 0 命中。

## 真机探针场景（新增，待跑）
- GeoPathAutonomyProbe `runE2e` 新增 `mission_inventory_actions`（在 non_idempotent 之后、disconnect 之前，使用 overworld 夹具；fixture 额外 hotbar.4 oak_log 2 / hotbar.5 bread 2 / hotbar.6 diamond_chestplate 1）：OPEN_INVENTORY→container open/size；MOVE_ITEM log槽→2x2 槽1→container 结果槽0 oak_planks>=4；CLICK_SLOT slot0 QUICK_MOVE→inventory planks>=4 且结果槽空；EQUIP_ITEM chestplate槽→armorSlot 6→container slot6 diamond_chestplate；CLOSE_SCREEN→open=false；DROP_ITEM bread slot5→inventory bread 2→1 + entities.get 出现 minecraft:item（itemEntitySeen 记录）。所有动作要求 COMPLETED + actionVerification VERIFIED；场景结果未真机前不写已验证。

## 屏幕打开时的任务提交语义（screen/container 闭环）
- 保留 Stage6 旧语义：screen open（`host.controllable()==false`）时普通任务（Move/LookAt/SelectSlot/Break/Place/Use/Interact/Drop 及仅 WAIT）仍返回 `NOT_READY "player not controllable (screen open)"`；旧测试保持。
- 新增：仅含屏幕/容器安全动作的程序可提交——动作节点只能是 `OPEN_INVENTORY/CLOSE_SCREEN/CLICK_SLOT/MOVE_ITEM/EQUIP_ITEM`（可用 WAIT/STOP/SEQUENCE/LOOP/NESTED_LOOP/CONDITIONAL/RETRY/FALLBACK/SUBROUTINE 包装，不允许 MOVE/LOOK_AT/非安全动作）；`ActionProgram.screenSafe()` 判定；这样外部 AI 可 open_inventory→container.get→分步提交 click/move/equip/close，不卡死。ActionRuntime 在屏幕打开时通过 BridgeHooks `releaseWhileScreenOpen` 执行这些命令（输入保持释放）。
- 单测：`screenOpenAllowsOnlyContainerSafeActionPrograms`（WAIT/MOVE 仍 NOT_READY；CLOSE_SCREEN/CLICK_SLOT 可提交）；本地 mc-ai-task 48/48。probe `mission_inventory_actions` 已改为分步提交，需真机复验。

## ATTACK_ENTITY（已实现待真机）
- AST：`{"type":"ATTACK_ENTITY","entityId":5|"entityType":"minecraft:cow","timeoutMs":...}`；ActionRuntime 前置观察 inventory + entities（按 entityId/entityType 解析目标），发送真实 `action_attack {entityId}`；COMPLETED 后等 3 ticks 再 `request_entities`。
- 后置：优先 entity `health`（EntitySampler 新增 optional health/maxHealth 反射，映射 `livingentity.getHealth/getMaxHealth`；读不到则缺失=不可观察）；healthAfter<healthBefore 或 alive true→false 才 VERIFIED；health 不可观察且仍 alive → `UNVERIFIED`（不把 attack COMPLETED 当命中）；目标消失也 `UNVERIFIED`（可能死亡也可能 despawn/unload，不证明死亡/掉落）；health 明确未下降/alive仍true -> MISMATCH；实体不在前置目标 -> REJECTED；3 次有界验证重试；取消/超时/非幂等复用。单测 `attackEntityVerifiesHealthDecreaseAndRejectsMissingEvidence`（49/49）；probe 新增 `mission_attack_entity`（cow before/after health 比较），待真机三版本验证；掉落物仅由 entities item 实体/观察另行验证，不把 ACK 当掉落证明。

## USE_BLOCK（打开工作台/熔炉/容器，已实现待真机）
- AST：`{"type":"USE_BLOCK","position":{"x":..,"y":..,"z":..},"face":"UP|DOWN|...","hand":"main|off","timeoutMs":...}`；发送真实 `action_use {x,y,z,face,u=0.5,v=0.5,hand}`（BridgeHooks 按目标方块打开菜单，不消耗/放置物品）；前置 `request_container`；COMPLETED 等 3 ticks 再 `request_container`；要求 `open=true && containerId != 0`（区别于玩家背包 containerId=0）→ VERIFIED；否则 MISMATCH；容器观察不足 UNVERIFIED/重试；取消/超时/非幂等复用。用于 3x3 工作台/熔炉/箱子菜单开启（随后用 CLICK_SLOT/MOVE_ITEM/EQUIP/CLOSE_SCREEN 组合）。`capabilities_get.mcai.actions` 现为 13（含 attack_entity/use_block）；单测 `useBlockOpensContainerAndVerifiesMenu`，mc-ai-task 50/50；真机待跑，未写已验证。

## USE_BLOCK 3x3 真机探针场景（新增，待跑）
- AutonomyProbe 在 mission_attack_entity 后新增 `mission_use_block_3x3_pickaxe`：fixture resetBase + hotbar.4 crafting_table 1 + inventory.0/1/2 oak_planks 1 + inventory.3/4 stick 1（**仅动作语义验证夹具，不代表从零生存证据**）；PLACE_BLOCK 放 crafting_table 到 (bx+1,by,bz-1) → USE_BLOCK 打开菜单（验证 USE_BLOCK COMPLETED/VERIFIED 且 container open=true/containerId!=0）→ 按 container 快照动态找 3 planks+2 sticks 槽 → 5 个 MOVE_ITEM 放入 3x3 槽 1/2/3/5/8 → 结果槽 0 为 wooden_pickaxe → CLICK_SLOT QUICK_MOVE → inventory 有 wooden_pickaxe → CLOSE_SCREEN open=false；全部要求 COMPLETED/VERIFIED；真机结果未出前不写已验证。

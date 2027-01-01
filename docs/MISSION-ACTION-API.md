# Mission 动作扩充 API（mc-ai）

## DROP_ITEM（首项，已实现待真机）
- AST：`{"type":"DROP_ITEM","item":"minecraft:bread","slot":0,"fullStack":false,"timeoutMs":...}`
- 语义：先观察 `inventory.get` 做前置（`slot` 省略时用 selectedSlot；该槽位必须确实是 `item`，否则 `REJECTED/PRECONDITION_FAILED`，不发送 `action_drop`）；随后发送真实 `action_drop {slot?,fullStack?}`；`COMPLETED` 后等待 3 个 player_state tick 并观察 inventory；非 fullStack 要求 item 总数减少 >=1，fullStack 要求减少 >= 前置该槽位堆叠数；证据不足 `UNVERIFIED`，数量不对 `MISMATCH`（库存同步可重试最多5次）；取消/超时/非幂等重试规则沿用 ActionRuntime（TIMEOUT/FAILED/CANCELLED 记歧义签名，Retry/Fallback 同签名 `NON_IDEMPOTENT_RETRY`）。`action_drop` 带 slot 时 BridgeHooks 会选中该快捷栏槽位（真实副作用）；前置失败不发送。
- 测试：`Stage8ReliabilityTest.dropItemPreflightAndInventoryVerification`（正确前置发送+完成后 inventory 5→4 VERIFIED；错槽位 REJECTED/PRECONDITION_FAILED 不发 action_drop）；parser 验证。真实客户端验证待做（空手/手持 log 采集、掉落物观察/拾取、2x2 合成链）。
- 后续：OPEN_INVENTORY/CLICK_SLOT/CLOSE_SCREEN（2x2 合成/容器）、MOVE/EQUIP、ATTACK_ENTITY（真实 health/dead/掉落后置）、CRAFT/SMELT/TRADE；均复用 ActionRuntime 前置/后置/取消/非幂等。

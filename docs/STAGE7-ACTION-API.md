# Stage 7 Action API 契约（初版，供 B 探针并行）

阶段分支：`stage7/action-runtime`（基线 `05d044b6` + 审计 `cfe58fe`）。本文件是 A/B 接口冻结初版；
实现可微调，任何字段变化立即通知 B。旧任务/旧程序请求完全兼容（旧 JSON AST、旧 8 个 MCP tools、
旧快照字段保留）。

## 1. 任务 AST 新增五类操作节点
节点可放在任何旧节点（SEQUENCE/LOOP/NESTED_LOOP/CONDITIONAL/RETRY/FALLBACK/SUBROUTINE/STOP、
MOVE/WAIT/LOOK_AT）内；旧纯导航程序继续走原 `GeoPathTaskSession` 语义不变。含操作节点的程序由
mc-ai-task 混合 AST 解释器执行（仍复用同一 host/世界/导航/条件求值器），未知节点/条件拒绝不变。

```json
{"type":"SELECT_SLOT","slot":0}
{"type":"BREAK_BLOCK","position":{"x":1,"y":-60,"z":2},"face":"UP","timeoutMs":15000}
{"type":"PLACE_BLOCK","position":{"x":2,"y":-60,"z":2},"block":"minecraft:cobblestone","face":"WEST","slot":0,"timeoutMs":15000}
{"type":"USE_ITEM","item":"minecraft:bread","hand":"main","holdTicks":1,"timeoutMs":15000}
{"type":"INTERACT_ENTITY","entityId":42,"hand":"main","timeoutMs":15000}
{"type":"INTERACT_ENTITY","entityType":"minecraft:cow","hand":"main","expect":{"itemGain":{"minecraft:milk_bucket":1}},"timeoutMs":15000}
```
- `SELECT_SLOT`: `slot` 必填 int 0..8；无其他必填。
- `BREAK_BLOCK`: `position {x:int,y:int,z:int}` 必填；`face` 可选 `UP|DOWN|NORTH|SOUTH|EAST|WEST`（默认按目标面自动选服务端可见面，不默认化缺失坐标）；`timeoutMs` 可选。
- `PLACE_BLOCK`: `position`=目标放置格（block position，不得为已有不可替换方块/空气由服务端判定）；`block` 必填资源 id（如 `minecraft:cobblestone`）；`face` 可选（目标相邻面）；`slot` 可选 0..8（若给需先选槽并验证）；`timeoutMs` 可选。
- `USE_ITEM`: `item` 必填资源 id（须与手持槽一致，不一致拒绝/VERIFIED 失败）；`hand` 可选 `main|off` 默认 `main`；`holdTicks` 1..200 默认 1（>1 用 action_use_hold）；`timeoutMs` 可选。
- `INTERACT_ENTITY`: `entityId`(int) 与 `entityType`(string 如 `minecraft:cow`) 至少一个；`hand` 可选；`expect` 可选：`itemGain:{itemId:count}`、`itemLoss:{itemId:count}`（验真实 inventory 变化），无可靠证据时 `verificationState=UNVERIFIED` 不伪造 COMPLETED 真实成功；`timeoutMs` 可选。
- 参数非法 → `INVALID_ARGUMENT`/`PROGRAM_INVALID`（不默认化缺失必填、不越界、不未知 face/hand）。

## 2. 操作/动作状态与语义
- 生命周期：`CREATED → QUEUED → RUNNING → COMPLETED | FAILED | REJECTED | TIMEOUT | CANCELLED`。
- `actionId` 唯一（`a-<seq>`），`operationType`：`select_slot|break_block|place_block|use_item|interact_entity`。
- 区分：`clientAccepted`（收到 ACCEPTED/STARTED）、`executionResult`（action_result 终态或本地超时/失败）、`verificationState`（VERIFIED/MISMATCH/UNVERIFIED/PENDING/NOT_APPLICABLE），`verificationDetails`（新鲜快照证据）。
- **真实成功判定**（`action_result COMPLETED` 仅是执行回执，不当作真实成功）：
  - select_slot：`request_inventory`（匹配 requestId）返回 `selectedSlot==slot` → VERIFIED；否则 MISMATCH。
  - break_block：发 action_break 后等 action_result 终态，再 `request_blocks` 目标位置为 air（或新鲜 block_delta 目标 air 且未被客户端回滚；MISMATCH 记失败）；不把预预测当结果。
  - place_block：action_use 指向相邻点击面后，`request_blocks` 目标 position blockId==block → VERIFIED；不匹配 MISMATCH。
  - use_item：action_use/action_use_hold 后比较前后 `request_inventory` 数量/槽或玩家状态证据；有消耗/使用证据 VERIFIED，否则 UNVERIFIED（明确写 `verificationState=UNVERIFIED`，任务可继续但 `verificationOk=false`，不伪造成功）。
  - interact_entity：pre `request_entities` 按 entityType 匹配（多个同类型时取最新快照中首个匹配；找不到/不唯一需明确 REJECTED 或文档说明，实现取首个并记录；如要求唯一需扩展 expect）；action_interact 后 `request_inventory` 对比 `expect.itemGain/itemLoss`；满足 VERIFIED，不满足 MISMATCH；无 expect/无可靠证据 UNVERIFIED；entityId 直接使用给定值。
- MISMATCH/UNVERIFIED 不当作真实执行成功；`BREAK_BLOCK/PLACE_BLOCK/SELECT_SLOT` 无证据即任务 FAILED（errorCode `ACTION_MISMATCH`/`ACTION_REJECTED`/`ACTION_TIMEOUT` 等），`USE_ITEM/INTERACT_ENTITY` 可带 `allowUnverified?:true` 才把 UNVERIFIED 当步骤通过（默认 false，未通过则 FAILED/UNVERIFIED 明确错误）。文档与实现一致。

## 3. 快照字段（task.get / get_result / list 兼容扩展）
保留 Stage6 全部字段，新增（顶层，兼容）：
```json
"currentAction": {
  "actionId":"a-1","operationType":"break_block","operationState":"RUNNING",
  "requestId":"task-1-a-1","startedAt":0,"startedAtMs":0,"finishedAt":0,"finishedAtMs":null,
  "clientAccepted":true,"executionResult":"COMPLETED","verificationState":"PENDING",
  "verificationDetails":null,"errorCode":null,"errorMessage":null,"retryable":true
},
"lastActionResult": { ... same shape or null ... },
"actions": [ ... bounded history (max 32) ... ],
"lastErrorCode":"", "lastErrorMessage":"",
"actionQueueLength":0, "pendingActionId":null,
"metrics": {"actionQueue":0,"actionHistory":0,"pending":0,"requestIdCache":0,"feedbackCount":0,"actionsCompleted":0,"actionsFailed":0,"actionsUnverified":0}
```
- 时间字段双写 epoch ms（`startedAtMs`/`finishedAtMs`）与秒（`startedAt`/`finishedAt`，兼容任务书）。
- `verificationDetails` 为结构化对象（snapshotType/requestId/expected/actual/evidence）；`errorCode/errorMessage` 为顶层错误摘要（`error` 对象仍保留）。
- `actions` 上限 32、旧值按 createdAt 淘汰；pending/requestId cache 有界（见 runtime 文档）。
- 旧任务结果/旧 programVersion 的 action_result 按 requestId 绑定 `taskId/actionId/programVersion`，不污染新版本/新任务。

## 4. RPC/MCP 兼容与新增
- 旧 `/rpc` 方法与 8 个 MCP tools 名称/入参完全不变；`task.get`/`task.get_result`/`task.list` 返回新增字段。
- 新增 internal `/rpc` 方法（非 MCP tools、token 保护）：`service.metrics` → `{rssBytes,heapUsedBytes,heapCommittedBytes,threads,actionQueue,actionHistory,pending,requestIdCache,feedbackCount,tasks,...}`；`operation.cancel {taskId, actionId?}` 可选（见 runtime；任务取消走 `task.cancel`）。
- 错误码新增：`ACTION_REJECTED, ACTION_FAILED, ACTION_TIMEOUT, ACTION_MISMATCH, ACTION_UNVERIFIED, ACTION_CANCELLED, ACTION_IN_FLIGHT, ACTION_NOT_FOUND, UNSUPPORTED_ACTION`（旧错误码保留）。
- 暂停语义：`task.pause` 在仅有 Move/Wait 等可暂停阶段成功；若当前有已发送且不可安全冻结的 action in-flight → 拒绝 `TASK_STATE_INVALID`（message/detail 说明 in-flight actionId）或安全终止 action（发出 `action_cancel`，等终态/超时后 CANCELLED 并释放输入），文档/实现一致；不冻结任务计时让客户端继续执行。
- 取消/超时/断开/世界/维度变化：发 `action_cancel` 精确 wire `{type:"action_cancel", requestId:"cancel-<actionId>", targetRequestId:"<被取消 action 的 requestId>", action?:"action_break"|"action_use_hold"}`（A 必带自身 requestId 与 targetRequestId）；B 回 cancel 命令自身 action_result（COMPLETED/REJECTED/FAILED；瞬时动作 REJECTED/errorCode=NOT_CANCELLABLE），被取消原操作回 `action_result status=FAILED errorCode=CANCELLED`；ActionRuntime 将原 requestId 的 errorCode=CANCELLED 映射为 State.CANCELLED（不是 status CANCELLED）；screen-open 时 B 自行取消原请求，A 不依赖 screen-open 下 action_cancel；释放输入，清理 pending/verification，不自动恢复旧操作；旧任务 FAILED 优先级：维度变化 → `DIMENSION_CHANGED`，仅世界 token 变 → `WORLD_CHANGED`。
- 消息路由（唯一 reader→有界队列→主循环）：按 `type`+`requestId` 路由；`action_result/operation_result/inventory_snapshot/blocks_snapshot/entities_snapshot/container_snapshot` 交给 ActionRuntime/世界源，其它未知类型仍不丢弃无关消息；重复/迟到/未知 requestId 记录并忽略，不完成任何操作。所有 `client.send` 仅在主循环线程（HTTP 线程只入队）。

## 5. 兼容性/版本
- `protocolVersion` 保持 `1.0`（新增字段向后兼容）；旧客户端/旧请求/旧程序不需要改动。
- 旧纯导航 AST 仍由 `ProgramCompiler.compile` 校验并走 `GeoPathTaskSession`；含操作节点由 mc-ai-task 混合解释器执行并以同一快照结构返回。

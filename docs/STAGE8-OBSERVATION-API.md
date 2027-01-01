# Stage 8 观察 API / 可靠性 / 重连 契约（A 实现）

基分支 `stage8/autonomy`（含 lead WIP `294fad3` 与本阶段 A 实现）。只改 `mc-ai-task/**`、`docs/STAGE8-*`、README；
B 的 Stage8 探针/脚本/workflow 另行合入；不改 GeoPath3D。

## 1. 观察 API（/rpc + MCP，token，主循环 outbox，无新 reader/线程）
工具（MCP tools/list 会列出，共 12 tools：原 8 task.* + 4 观察）：
- `state.get {}`：无需桥接往返；返回最新真实 player_state + clientId/sessionId/worldToken/dimension/connected/observedAtMs/ageMs/fresh(<=1000ms)/tick/player。
- `inventory.get {timeoutMs?}`：发送 `request_inventory`，匹配 `inventory_snapshot`（requestId `obs-api-N`）。
- `entities.get {radius?=8,timeoutMs?}`：radius 1..32，发送 `request_entities`，匹配 `entities_snapshot`。
- `blocks.get {minX,minY,minZ,maxX,maxY,maxZ,timeoutMs?}`：发送 `request_blocks`，匹配 `blocks_snapshot`；体积 <=5445 且必须在当前玩家 ±16 x / ±2 y / ±16 z 跟踪窗口内；响应保留 `states` 数值数组，并新增 `blockIds` 对象（stateId 字符串 -> blockId 名称，来自 shape_entry，缓存上限 4096/会话切换清理）与 `blocks` 数组（每个坐标 `{x,y,z,blockId}`，stateId<=0 为 `minecraft:air`，未知为 `unknown#<stateId>`）供外部 AI 直接读取方块名；也带 observedAtMs/clientId/sessionId/worldToken/dimension/fresh=true。
- timeoutMs 50..9000（默认 3000）；pending 上限 32；超时 `OBSERVATION_TIMEOUT`；桥错误 `OBSERVATION_FAILED`；pending 超限 `OBSERVATION_LIMIT`；断开 `CLIENT_DISCONNECTED`；跨 client/session/world/dimension 变化 `STALE_OBSERVATION`；迟到/未知 requestId 忽略并计入 metrics。
- 错误码新增：`PRECONDITION_FAILED, NON_IDEMPOTENT_RETRY, STALE_OBSERVATION, OBSERVATION_TIMEOUT, OBSERVATION_FAILED, OBSERVATION_LIMIT`。
- `service.metrics`（/rpc，非 MCP）字段：`rssBytes,heapUsedBytes,heapCommittedBytes,threads,connected,reconnects,tasks,activeTaskId,queueLength,actionQueue,actionHistory,pending,requestIdCache,feedbackCount,blockIdCache,observationsPending,observationsCompleted,observationsFailed,observationsTimedOut,observationsStale,observationsIgnored,observationsRejected,observationsMaxPending,observationConnected,observationBlockIdCache`。

## 2. 自动重连
reader EOF → `onClientDisconnected`（旧任务 FAILED/`CLIENT_DISCONNECTED`、ActionRuntime.cancelAll+invalidateSession、观察 pending `CLIENT_DISCONNECTED`、actionOutbox/testCommands 清理、输入释放）→ HTTP 保持可查（state.get connected=false）→ 主循环每 500ms 重读 endpoint 文件并重连 → hello/world_state/first player_state/（仅 controllable 时）request_blocks 匹配 snapshot 握手（screen open 时等待 controllable 并重试，block_error 重试）→ `DirectTickHost.rebind`/新 world source/新 sessionId → `onSessionStarted`（reconnects++）→ 新任务/观察可提交；旧任务不恢复。`service.metrics` `reconnects`/`connected`。shutdown hook 关闭 API/当前/旧 client；旧 reader 线程随 socket close 退出，不新增每任务线程。

## 3. Action 可靠性
- 前置：`USE_ITEM` 预观察 inventory 校验 hand(main=selectedSlot / off=slot40) 槽位物品 == `item`；`PLACE_BLOCK` 校验 selectedSlot 物品 == `block`；不一致 `REJECTED/PRECONDITION_FAILED`（不发送 action_use、不消耗/不放错方块）；顶层任务失败 errorCode 传播 `PRECONDITION_FAILED`。
- 非幂等重试保护：mutating 动作（break_block/place_block/use_item/interact_entity）发生 TIMEOUT/FAILED/CANCELLED（歧义/可能已生效）记录签名 `op|params`；Retry/Fallback 再次执行相同签名直接 `NON_IDEMPOTENT_RETRY` 不再发送动作（顶层 errorCode/lastErrorCode 传播）；`REJECTED` 允许重试，`SELECT_SLOT` 幂等允许重试；Fallback 不同动作允许；modify/reset 清除记录。外部 AI 应观察真实状态后重新规划。
- 缓存：`ActionRuntime.blockIds` 上限 4096；`invalidateSession` 清 blockIds/seen/pending/obsKind；`TaskManager` disconnect/world/dimension/session 清理并维护 reconnects。
- Stage7 旧 AST/8 MCP tools/旧快照字段兼容；Stage6/7 既有 33 测试保留通过（本阶段新增观察/可靠性/重连测试后总计 42+，以源码/CI 为准）。

## 4. 已知限制
- 仅保留 screen/controllable 不可控状态；手动键盘移动接管检测已按用户要求移除；不自动恢复旧任务；无持久化；单客户端单控制任务；`client.command` 仅测试命令（--allow-test-commands）；`blocks.get` 需在跟踪窗口/体积限制内；观察 pending 上限 32、迟到忽略；`WORLD_CHANGED`-only 真实客户端不可由命令单独触发，仍以 fake-bridge 单测覆盖；Stage8 真机/长稳结果由 B 探针/lead 后续填入，未出前不宣称。

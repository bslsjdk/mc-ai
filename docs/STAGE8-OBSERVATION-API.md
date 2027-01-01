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
- Stage7 语义变化（已文档化）：`USE_ITEM`/`PLACE_BLOCK` 手持不匹配现在在发送前被前置校验拒绝 `REJECTED/PRECONDITION_FAILED`（不再发送 action_use，也不再事后得到 `UNVERIFIED`/`ACTION_UNVERIFIED`）；Stage7 真机 `failure_wrong_item` 场景需按新语义断言，B 的 Stage7 回归探针按此跑；Stage7 其余场景/旧 AST/8 MCP tools 兼容保留。
- 仅保留 screen/controllable 不可控状态；手动键盘移动接管检测已按用户要求移除；不自动恢复旧任务；无持久化；单客户端单控制任务；`client.command` 仅测试命令（--allow-test-commands）；`blocks.get` 需在跟踪窗口/体积限制内；观察 pending 上限 32、迟到忽略；`WORLD_CHANGED`-only 真实客户端不可由命令单独触发，仍以 fake-bridge 单测覆盖；Stage8 真机/长稳结果由 B 探针/lead 后续填入，未出前不宣称。


## 5. 实现对齐（head a614607 + B 2a4f0cc，真机/长稳占位）
- 观察 API 实现在 `ObservationBroker` + `TaskMcpEndpoint`（4 工具 + `/rpc`/MCP；`service.metrics` 字段名以实现为准：`observationsPending/observationsCompleted/observationsFailed/observationsTimedOut/observationsStale/observationsIgnored/observationsRejected/observationsMaxPending/observationConnected/observationBlockIdCache`；B probe 2a4f0cc 已对齐 `observationsMaxPending` key）。
- 自动重连边界：连接失败/拒绝/EOF/握手失败均关闭 candidate 并 500ms 重试，旧任务已 FAILED/CLIENT_DISCONNECTED 不恢复；重连握手期间 HTTP 保持可查（`state.get` connected=false/fresh=false 不抛异常，观察 pending 在断开时已 CLIENT_DISCONNECTED）；仅当玩家 controllable 才发 request_blocks，screen open 时等待并可 3s 重试、`blocks_error` 清 pending 重试；成功握手要求 hello/world_state/first player_state/匹配 blocks_snapshot，再 rebind/新 session/worldToken/`onSessionStarted`（`reconnects++`）；旧 reader 随 socket 关闭退出，无每任务线程；shutdown hook 关闭 API/client。fake-bridge E2E `TaskServiceObservationReconnectFakeBridgeTest` 覆盖：观察四工具、断开旧任务失败+HTTP 存活、新 endpoint 重连、reconnects>=1、新 session/world、旧任务不恢复、新任务完成。
- 非幂等重试/前置/缓存：`Stage8ReliabilityTest` 覆盖错手持不发送 action（USE_ITEM/PLACE_BLOCK）、正确手持发送、blockId 缓存<=4096+invalidateSession 清零、TIMEOUT 后 Retry 同签名 `NON_IDEMPOTENT_RETRY` 且 action_break 只发 1 次、REJECTED 允许重试发送 2 次并验证成功、TaskManager 重连 metric。
- 本地 `mc-ai-task` JUnit 42/42；Stage6/7 既有 33 测试保留通过。Stage8 真机三版本/重连/非幂等/前置/维度/soak 结果待 B/lead 数据填入，不提前宣称；完整 CI/合并由 lead。


## 6. Stage8 真机证据（只写已跑出的；其余占位）
- **1.21.1 首次真机全绿**：run `53156842040` / integration `a5bb38bb`（A `a614607` + B `2a4f0cc`）/ artifact `18408787965` `stage8-autonomy-e2e-1.21.1`：观察 API 四工具真值/错误/并行、前置无副作用、Plan A 失败→观察→Plan B VERIFIED/停止、非幂等重试保护、断开+重启自动重连（session-1→session-2、reconnects=1、旧任务不恢复、新任务 VERIFIED）、真实 `DIMENSION_CHANGED`+新会话观察 全过。
- **三版本 E2E 全绿**（full run `53157657017`，integration `a5bb38bb` = A `a614607` + B `2a4f0cc`）：1.21.1 job `164610827132`/artifact `18407864382`、26.3 job `164610827456`/artifact `18407764503`、26.4.1 job `164610827403`/artifact `18409126585` 均 success。
- **Stage7 1.21.1 回归 success**（run `53158547366` / job `164613605536` / ref `stage8/autonomy` @`64a6a2c` / artifact `18409401744`）：17/17 `TASK_ACTION_E2E_OK`；`failure_wrong_item` 已按新语义 FAILED + `PRECONDITION_FAILED`（use_item REJECTED/NOT_APPLICABLE，expected diamond_sword held iron_pickaxe），其余 Stage7 场景全 ok。
- **Stage6 回归全绿**（run `53159073351`，ref `stage8/autonomy` @`64a6a2c`，stage7_action=false/stage8_action=false）：1.21.1 job `164615275430`、26.3 job `164615275056`、26.4.1 job `164615275316`、soak1 job `164615275331`、soak2 job `164615275280` 全 success；Stage8/7 jobs skipped。
- 30min soak attempt1（run `53157657017` / job `164610827360` / artifact `18409039966`）**failure 定位为 B 探针 soak 统计 bug，不是 A 运行时**：被计 failed 的 mode=3 任务日志均 `state=COMPLETED` 且 place/use/interact/select VERIFIED；B 探针 postObsOk 对 mode3 错要求 break_block（mode3 PlanB 无 break）导致 80 个成功任务被算 failed；另 6 个 PlanA 校验条件偶发 false（obsErrors=6，PlanA 均合法 PRECONDITION_FAILED）。运行数据：402 tasks/0 异常/0 输入未释放/0 状态不一致；elapsed 1800997ms；RSS 89→302MB、heap peak 170MB、threads 6→10；queues/history/cache 正常；observations pending max1/completed 1446/failed0/timeout0/stale0/rejected0；reconnects0；blockIdCache5。B 修统计/PlanA 条件后重跑。
- 30min soak attempt2（run `53161950431` / job `164624298598`）failure 仍为 **B 探针/夹具问题，不是 A 运行时**：`tasks=402 success=402 failed=0 exceptions=0 input_not_released=0 state_inconsistencies=0 elapsed_ms=1806560`，所有任务 COMPLETED；仅 5 个 PlanA 校验因 `cobble=65`（之前 break stone 掉落 cobblestone 未清被捡起）被误记 obsErrors；PlanA 均合法 FAILED/PRECONDITION_FAILED。B 修 fixture `kill @e[type=minecraft:item]` + PlanA 用 before/after inventory 对比后重跑；**30min soak 成功结果未出，不提前宣称**。

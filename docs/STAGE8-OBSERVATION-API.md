# Stage 8 观察 API / 可靠性 / 重连 契约（A 实现）

基分支 `stage8/autonomy`（含 lead WIP `294fad3` 与本阶段 A 实现）。只改 `mc-ai-task/**`、`docs/STAGE8-*`、README；
B 的 Stage8 探针/脚本/workflow 另行合入；不改 GeoPath3D。

## 1. 观察 API（/rpc + MCP，token，主循环 outbox，无新 reader/线程）
工具（MCP tools/list 会列出，共 12 tools：原 8 task.* + 4 观察）：
- `state.get {}`（`player` 为 BridgeHooks player_state 原样透传；新增 additive 可选字段 `timeOfDay`（ticks 0..24000；1.21.1 用 Level.getDayTime，26.x 用 ClientLevel.clockManager+WorldClocks.OVERWORLD+ClientClockInstance.totalTicks，若可读）、`rainLevel`/`thunderLevel`（0..1）、`difficulty`（lowercase）；映射/反射不可读时字段缺失=unknown，不默认 0/clear）；无需桥接往返；返回最新真实 player_state + clientId/sessionId/worldToken/dimension/connected/observedAtMs/ageMs/fresh(<=1000ms)/tick/player。
- `inventory.get {timeoutMs?}`：发送 `request_inventory`，匹配 `inventory_snapshot`（requestId `obs-api-N`）。
- `entities.get {radius?=8,timeoutMs?}`：radius 1..32，发送 `request_entities`，匹配 `entities_snapshot`。
- `blocks.get {minX,minY,minZ,maxX,maxY,maxZ,timeoutMs?}`：发送 `request_blocks`，匹配 `blocks_snapshot`；体积 <=7569 且必须在当前玩家 ±14 x / ±4 y / ±14 z 跟踪窗口内；响应保留 `states` 数值数组，并新增 `blockIds` 对象（stateId 字符串 -> blockId 名称，来自 shape_entry，缓存上限 4096/会话切换清理）与 `blocks` 数组（每个坐标 `{x,y,z,blockId}`，stateId<=0 为 `minecraft:air`，未知为 `unknown#<stateId>`）供外部 AI 直接读取方块名；也带 observedAtMs/clientId/sessionId/worldToken/dimension/fresh=true。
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
- 其它已知限制/口径：`raceObs=OK` 不强制 STALE（并发观察 OK 或 STALE_OBSERVATION 均可，跨会话 STALE 由 fake-bridge 单测覆盖）；`WORLD_CHANGED`-only 真实客户端不可由命令单独触发，仅 fake-bridge 单测；soak 为单轮 30min；client RSS 仅首尾采样；`metrics.tasks` 为有界历史 32；前置失败 `PRECONDITION_FAILED` 与非幂等 `NON_IDEMPOTENT_RETRY` 已按新语义写入。
- Stage7 语义变化（已文档化）：`USE_ITEM`/`PLACE_BLOCK` 手持不匹配现在在发送前被前置校验拒绝 `REJECTED/PRECONDITION_FAILED`（不再发送 action_use，也不再事后得到 `UNVERIFIED`/`ACTION_UNVERIFIED`）；Stage7 真机 `failure_wrong_item` 场景需按新语义断言，B 的 Stage7 回归探针按此跑；Stage7 其余场景/旧 AST/8 MCP tools 兼容保留。
- 仅保留 screen/controllable 不可控状态；手动键盘移动接管检测已按用户要求移除；不自动恢复旧任务；无持久化；单客户端单控制任务；`client.command` 仅测试命令（--allow-test-commands）；`blocks.get` 需在跟踪窗口/体积限制内；观察 pending 上限 32、迟到忽略；`WORLD_CHANGED`-only 真实客户端不可由命令单独触发，仍以 fake-bridge 单测覆盖；Stage8 真机/长稳结果由 B 探针/lead 后续填入，未出前不宣称。


## 5. 实现对齐（head a614607 + B 2a4f0cc，真机/长稳占位）
- 观察 API 实现在 `ObservationBroker` + `TaskMcpEndpoint`（4 工具 + `/rpc`/MCP；`service.metrics` 字段名以实现为准：`observationsPending/observationsCompleted/observationsFailed/observationsTimedOut/observationsStale/observationsIgnored/observationsRejected/observationsMaxPending/observationConnected/observationBlockIdCache`；B probe 2a4f0cc 已对齐 `observationsMaxPending` key）。
- 自动重连边界：连接失败/拒绝/EOF/握手失败均关闭 candidate 并 500ms 重试，旧任务已 FAILED/CLIENT_DISCONNECTED 不恢复；重连握手期间 HTTP 保持可查（`state.get` connected=false/fresh=false 不抛异常，观察 pending 在断开时已 CLIENT_DISCONNECTED）；仅当玩家 controllable 才发 request_blocks，screen open 时等待并可 3s 重试、`blocks_error` 清 pending 重试；成功握手要求 hello/world_state/first player_state/匹配 blocks_snapshot，再 rebind/新 session/worldToken/`onSessionStarted`（`reconnects++`）；旧 reader 随 socket 关闭退出，无每任务线程；shutdown hook 关闭 API/client。fake-bridge E2E `TaskServiceObservationReconnectFakeBridgeTest` 覆盖：观察四工具、断开旧任务失败+HTTP 存活、新 endpoint 重连、reconnects>=1、新 session/world、旧任务不恢复、新任务完成。
- 非幂等重试/前置/缓存：`Stage8ReliabilityTest` 覆盖错手持不发送 action（USE_ITEM/PLACE_BLOCK）、正确手持发送、blockId 缓存<=4096+invalidateSession 清零、TIMEOUT 后 Retry 同签名 `NON_IDEMPOTENT_RETRY` 且 action_break 只发 1 次、REJECTED 允许重试发送 2 次并验证成功、TaskManager 重连 metric。
- 本地 `mc-ai-task` JUnit 42/42；Stage6/7 既有 33 测试保留通过。Stage8 真机三版本/重连/非幂等/前置/维度/soak 结果待 B/lead 数据填入，不提前宣称；完整 CI/合并由 lead。


## 6. Stage8 真机证据（最终已跑出）
- **三版本 E2E 全绿**：full run `53157657017` / integration `a5bb38bb`（A `a614607` + B `2a4f0cc`）：1.21.1 job `164610827132`/artifact `18407864382`、26.3 job `164610827456`/artifact `18407764503`、26.4.1 job `164610827403`/artifact `18409126585` 均 success。
- **Stage8 1.21.1 首次 E2E**：run `53156842040` / integration `a5bb38bb` / artifact `18408787965` `stage8-autonomy-e2e-1.21.1`：19 checks 全过（观察四工具、前置无副作用、PlanA失败→观察→PlanB VERIFIED、非幂等保护只发一次 BREAK_STARTED、断开重启自动重连 session-1→session-2/reconnects=1/旧任务不恢复、真实 `DIMENSION_CHANGED`+新会话观察）。
- Stage8 mission 观察扩展 1.21.1 真机（run 53203524689, job 164755886362, artifact 18426822593）19 checks 全过：env fields `timeOfDay=388/rain=0/thunder=0/peaceful`；container `open=false→open_inventory open=true size46 containerId0→close_screen open=false`；capabilities.get 0.6.0/17 entries/SWIM requestMode false；26.3 full 首跑（run 53204991256）capabilities/container/其余 18 checks 通过，仅 26.x `getDayTime` 映射缺失（已加 dayTime() 回退，待重跑）；26.4.1 同待。**以下 Stage8 原始证据保留**。
- **Stage8 30min soak 最终成功**：run `53166521795` / integration `5e547ffb`（A `64a6a2c` + B `3513409`）/ job `164638704685` success / artifact `18413911487`：`tasks=403 success=403 failed=0 exceptions=0 input_not_released=0 state_inconsistencies=0 replans=81 expected_planA_failures=81 obs_requests=1936 obs_errors=0 elapsed_ms=1803280 phases=27/27,26/26,350/350 submit_avg=14.21ms p95=41ms feedback_avg=55.70ms completion_avg=4619.25ms max6169ms RSS86→299MB peak heap_peak159.5MB threads6→12 actionQueue0/actionHistory32/pending0/requestIdCache377/feedback4356 observationsPending_max1/completed1526/failed0/timeout0/stale0/rejected0 reconnects0/blockIdCache5 connected=true`；`TASK_AUTONOMY_SOAK_OK`；jcmd 末期 heap used ~115MB/total 248MB。
- 失败修正过程（保留记录，不作为成功证据）：soak attempt1（run `53157657017` job `164610827360` artifact `18409039966`）为 B 探针 mode3 统计 bug（80 个 COMPLETED+VERIFIED 任务被误计 failed，6 个 PlanA 校验偶发 false 均合法 PRECONDITION_FAILED）；attempt2（run `53161950431` job `164624298598`）运行时 402/402 成功但 5 个 PlanA 校验因 break 掉落 cobblestone 被捡起（cobble=65）误记 obsErrors，B 修 fixture `kill @type=item` + before/after 对比后最终 403/403 成功。运行时数据始终正常（0 异常/输入未释放/状态不一致）。
- **Stage7 1.21.1 回归 success**：run `53158547366` / job `164613605536` / ref `stage8/autonomy` @`64a6a2c` / artifact `18409401744`：17/17 `TASK_ACTION_E2E_OK`；`failure_wrong_item` 已按新语义 FAILED + `PRECONDITION_FAILED`（use_item REJECTED/NOT_APPLICABLE），其余 Stage7 场景全 ok。
- **Stage6 回归全绿**：run `53159073351` / ref `stage8/autonomy` @`64a6a2c`（stage7_action=false/stage8_action=false）：1.21.1 job `164615275430`、26.3 job `164615275056`、26.4.1 job `164615275316`、soak1 job `164615275331`、soak2 job `164615275280` 全 success；Stage8/7 jobs skipped。
- 本地 `mc-ai-task` JUnit **42/42**（旧 33 适配 + ObservationBrokerTest 4、Stage8ReliabilityTest 4、TaskServiceObservationReconnectFakeBridgeTest 1）；完整 Java CI 以最终分支 head 为准（结果未出前不填）。


## 7. B 证据与最终代码树
- B 最终证据：`tools/STAGE8-B-EVIDENCE.md`（`stage8/client` `48cd869`，含三版本 E2E、自动重连、30min soak 数据、fixture 经验：milk_bucket stack1 槽位、掉落物清理、PlanA before/after、Wait/Observation 时序等）。
- 权威代码树：integration `5e547ffb` = A `64a6a2c` + B `3513409`；之后提交仅 `docs/STAGE8-*`/`README`/`tools/STAGE8-B-EVIDENCE.md`/交接证据变化，无产品代码变化。最终完整 Java CI 以本分支最终 head 为准（结果未出前不填）。


## 8. 总任务增量：container.get（mission/autonomy）
- 新增工具 `/rpc`+MCP `container.get {x?,y?,z?,timeoutMs?}`：经主循环 outbox 发 `request_container`，匹配 `container_snapshot`（requestId `obs-api-N`）；响应含 `open`（新加：当前是否打开容器/菜单，false 时 slots 为空不能当“空容器”）、`size`、`slots`（slot/itemId/count/components）、`containerId`（打开时）、`enchantOptions`（若适用）、`fresh/observedAtMs/clientId/sessionId/worldToken/dimension`。未打开时 `open=false`、size=0、slots=[]（`open` 基于当前 screen 是否有菜单，不是 player.containerMenu 非空；Minecraft 无屏幕时 containerMenu 仍为 inventoryMenu，若不判断 screen 会把未打开误报 open=true）；不伪造空容器。Agent `BridgeHooks.handleRequestContainer` 增加 additive `open` 字段；现有请求/响应向后兼容。
- 观察工具现共 5 个（state/inventory/entities/blocks/container）+ 8 任务工具（13 MCP tools）；本地 mc-ai-task 43/43。
- 仍待：state 的 timeOfDay/weather/difficulty（agent 尚未发）、装备/offhand 枚举核对、真实客户端容器打开/关闭/配方动作验证。详见 `docs/MISSION-AUDIT.md` 优先级。

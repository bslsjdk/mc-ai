# Stage 6 — 常驻任务服务（A 平台/任务运行时）设计与审计

基线：`24e3bdd3`。范围：`settings.gradle`、根 `build.gradle`（仅如需）、新模块
`mc-ai-task/**`、`.github/workflows/ci.yml`、`docs/STAGE6-*`、README。**不修改**
`mc-ai-geopath/src/**`、`mc-ai-bridge-agent/**`、`tools/**` 与 GeoPath3D 仓库。

## 1. 审计结论与复用
- 每任务执行器复用 `io.mcai.geopath.GeoPathTaskSession`（tick 解释器、PAUSE/RESUME/
  CANCEL/MODIFY、步骤栈）；不重写解释器。
- 导航复用 `GeoPathNavigationSession` + `BridgeWorldStateSource`，IPC 复用
  `mc-ai-bridge-protocol` 的 `BridgeClient`/`BridgeEndpoint`/`PlayerState`。
- GeoPath3D 规划/恢复机制由导航 session 负责；`TaskManager` 只处理任务生命周期、
  超时、幂等、会话绑定、观察快照与输入释放。

## 2. TaskManager（纯同步，单主循环驱动）
- 无每任务线程；bridge reader 线程只把消息放入队列，唯一主循环严格按每个真实 `player_state` 调用一次 `tick(nowMs)`；非 player_state 只 apply 到 world source；空闲只调用 `checkTimeouts(nowMs)`（wall-clock，不推进解释器）。
- 状态机：`CREATED → QUEUED/RUNNING`；`RUNNING ⇄ PAUSED`；`TIMEOUT`；终态
  `COMPLETED/FAILED/CANCELLED/TIMEOUT` 不可变。
- 单客户端同一时刻最多一个非终态控制任务（PAUSED 仍占控制权）；队列按
  priority 高→低、同优先级 FIFO；不抢占运行中任务。提交结果可直接 RUNNING
  （空闲）或 QUEUED（排队）。
- `requestId`/`idempotencyKey` 必填；同 key+同 payload 返回原 taskId/snapshot
  不重执行；同 key 不同 payload → `IDEMPOTENCY_CONFLICT`；幂等表有界+TTL
  （默认 10 分钟、最多 512 条，可配置）；提交 API 串行化（单线程 HTTP 执行器或锁）。
- `taskId` 独立生成且不复用；历史/队列有界（默认 history 32、max tasks 64，可配置）。
- 超时：任务级 `timeoutMs` 默认 120000，从进入 RUNNING（含恢复后累计 active 时间）
  计时；可选步骤超时 `stepTimeoutTicks`；超时统一 `TIMEOUT`，释放输入，记录
  `failedStep` 与 `error.code=TIMEOUT`。
- 控制：`pause` 立即释放输入；`resume` 从当前步骤继续；`cancel` 幂等（重复 cancel
  返回 CANCELLED；对其它终态返回 `TASK_ALREADY_TERMINAL`）；`modify` 需要
  `expectedVersion`，旧版本 `STALE_VERSION`，成功后 `version++` 并重启解释器；
  原 PAUSED 保持 PAUSED 且释放输入；终态拒绝所有修改/恢复。
- 执行异常捕获 → `FAILED`/`EXECUTOR_ERROR`，释放输入；下一任务不受污染。
- 会话绑定：TaskRecord 绑定 `clientId+sessionId+worldToken+dimension`（来自
  GeoPathTaskBridgeHost/source）。`onClientDisconnected` → 终止全部非终态
  （active+queued）`FAILED/CLIENT_DISCONNECTED`，释放输入，清队列；服务继续可查询，
  不自动恢复旧任务。`onWorldChanged`/`onDimensionChanged` → 旧会话非终态
  `FAILED/WORLD_CHANGED` 或 `DIMENSION_CHANGED`，释放输入；新任务绑定新会话。
  屏幕打开/`controllable=false` 仅作为可控制性门控：submit 返回 `NOT_READY`，真实客户端
  MOVE 会因 screen open 失败并由正常执行失败路径处理；**不实现手动接管检测/事件**
  （不生成 `PLAYER_TAKEOVER`，不会因打开界面而把 active/queued 任务置为接管终态）。
  `onAgentDisconnect` 不影响任务（HTTP 无状态）。客户端进程重启/桥断开后不自动恢复。
  shutdown 释放输入。
- 快照字段：`protocolVersion, taskId, requestId, idempotencyKey, clientId,
  sessionId, worldToken, dimension, state, programVersion, feedbackSeq,
  currentStep, currentStepPath, progress{steps,completed,stepTicks,stackDepth},
  player{x,y,z,tick,onGround,controllable,...}, createdAtMs/updatedAtMs/
  startedAtMs/finishedAtMs, lastResult, error{code,message,detail,step},
  failedStep, canContinue, needReplan, queuePosition`。`feedbackSeq` 每次状态/进度/
  结果变化单调递增；旧 version modify 拒绝。

## 3. 程序 JSON AST 与编译器
`TaskProgramParser` 将 JSON AST 转为 `ProgramNode`/subroutines，并用
`ProgramCompiler.compile(root, subs, caps, caps.limits())` 校验；支持节点：
`SEQUENCE, MOVE(WALK/SPRINT/SNEAK; target WORLD_POSITION/BLOCK_CENTER),
WAIT, LOOK_AT, LOOP, NESTED_LOOP, CONDITIONAL, RETRY, FALLBACK, SUBROUTINE, STOP`。
条件：`TICK_AT_LEAST, ON_GROUND, BLOCK_AT, DISTANCE_TO, POSITION_IN_REGION,
AND, OR, NOT, ITERATION_AT_LEAST, VARIABLE_EQUALS, ENTITY_NEAR, VELOCITY_BELOW`。
未实现节点/条件明确 `UNSUPPORTED_NODE`/`UNSUPPORTED_CONDITION`；拒绝伪造
（挖矿/建造/交易等）。大小/深度/节点上限与清晰编译错误；schema 见
`STAGE6-API-CONTRACT.md`。

## 4. TaskApi + TaskMcpEndpoint + TaskServiceMain
- JDK `HttpServer` 仅 loopback，每服务随机 bearer token；请求体上限 512KB；endpoint
  文件含 `url/mcpUrl/rpcUrl/token/protocolVersion`。
- `/mcp`：MCP JSON-RPC `initialize/ping/tools/list/tools/call`；tools：
  `task.submit/task.get/task.list/task.pause/task.resume/task.modify/task.cancel/
  task.get_result`，独立 serverInfo `mc-ai-task-service`。
- `/rpc`：`{protocolVersion,requestId,method,params}` →
  `{protocolVersion,requestId,ok,data|error}`，与 MCP 共享实现。
- 错误码：`INVALID_ARGUMENT/NOT_FOUND/CONFLICT/STALE_VERSION/
  IDEMPOTENCY_CONFLICT/TASK_STATE_INVALID/TASK_ALREADY_TERMINAL/NOT_READY/
  CLIENT_DISCONNECTED/SESSION_CHANGED/TIMEOUT/UNSUPPORTED_NODE/
  UNSUPPORTED_CONDITION/PROGRAM_INVALID/UNAUTHORIZED/INTERNAL_ERROR`。
- Token 鉴权（`Authorization: Bearer <token>` + `/rpc` 同）；参数/状态/并发校验；
  HTTP 返回仅是控制面结果，不当作真实执行成功；真实成功由 `COMPLETED` +
  `lastResult`/官方探针验证。
- `TaskServiceMain --endpoint <bridge-endpoint.json> --api-endpoint <path>
  [--max-history] [--max-tasks] [--idempotency-ttl-ms] [--default-timeout-ms]
  [--max-step-ticks]`：连接 bridge（复用 GeoPathTaskBridgeHost tick-driven 模式），
  启动 HTTP，写端点文件，打印 `MC_AI_TASK_SERVICE_READY`；唯一主循环线程 tick；
  HTTP 固定 2 线程有界 executor；断开保持 HTTP 可查询、不自动重连/恢复旧任务。

## 5. 已知协作依赖（B）
需要 B 在 `mc-ai-geopath` 提供：`GeoPathTaskSession.Progress progress()`/步骤路径；
`GeoPathTaskBridgeHost` 的 `boolean tickDriven` 构造、`PlayerState applyMessage(JsonObject)`、
`worldIdentity()/worldDimension()/lastState()/note()`；本模块以适配层兼容，
在 B 接口落地前用 fake host 做单测/集成测试，真实客户端 CI job 由 B 提供
`tools/run_geopath_task_service_probe.sh` 后接入（job 名协调）。


## 6. 线程与背压（PR #157 评审补充）
- 线程：bridge reader（阻塞 `client.read()`，可靠检测 EOF；不执行任务逻辑）+ 唯一主循环 tick 线程（每次 player_state tick 一次；空闲只 checkTimeouts）+ HTTP 固定 2 线程 executor + shutdown hook 线程；无每任务线程。
- reader→主循环队列有界 4096（`LinkedBlockingQueue`），满时 reader 阻塞形成背压，不静默丢消息；world source 自身 resync/seq 机制仍可恢复世界状态。
- 空闲 `checkTimeouts` 不修改 updatedAtMs/feedbackSeq（仅到点超时才终态变化）；仅 player_state tick 或控制操作改变反馈。
- `client.command` 仅 `/rpc`、token 鉴权、`--allow-test-commands` 开启，白名单仅 `close_screen`（用于维度切换后清理残留加载界面），入队由主循环发送；未开启 TASK_STATE_INVALID；CI/test-only，不进 MCP tools、不用于手动接管。


## 7. 1.21.1 真机证据与已知限制（head 036ffbc，run 53036612998）
- E2E 全部 ok=true（移除手动接管后为 11 场景）：auth_required、pause_resume_move（COMPLETED）、mcp_interface、modify_stale_and_apply（STALE_VERSION/version1/COMPLETED）、modify_paused_preserved、cancel（CANCELLED）、timeout（TIMEOUT）、idempotency（同 taskId/IDEMPOTENCY_CONFLICT）、queue_priority（onlyOne/order）、dimension_switch（WORLD_CHANGED）、client_disconnect（CLIENT_DISCONNECTED、serviceAlive=true）；`TASK_E2E_OK`。
- 资源：service RSS 128.5MB、threads 27、CPU 12.5%（42s e2e 含启动）。
- 限制：request_blocks 窗口 ±16 x / ±2 y / ±16 z（33×5×33=5445 ≤ BlockSampler 8192）；外部任务 MOVE 目标需在窗口内；不实现手动接管检测（screen open/不可控仅作 submit NOT_READY 与真实 Move 失败门控，无 PLAYER_TAKEOVER）；client.command 仅 close_screen 且 CI/test-only；paused 期间不计 task timeout；桥断开后不自动重连/不恢复旧任务；单客户端同一时刻仅一个非终态控制任务；modify=整程序替换+重启解释器；仅支持已实现节点/条件，其它 UNSUPPORTED_*。

## 8. 最终三版本 + soak 证据（head 45029be，dispatch run 53038940391）
- 1.21.1 job 164233350484 success（artifact 18360486047）：`TASK_E2E_OK`，12 场景全过（含 dimension 新会话 waitReady、disconnect serviceAlive=true）；该历史 12 场景包含已于后续提交移除的 player_takeover 场景。
- 26.3 job 164233350801 success（artifact 18361195464）：`TASK_E2E_OK`。
- 26.4.1 job 164233350777 success（artifact 18361825320）：`TASK_E2E_OK`。
- soak 26.3 round1 job 164233350716 success（artifact 18360611196）、round2 job 164233350805 success（artifact 18360162049）：两轮均 `tasks=10 success=10 failed=0 exceptions=0 input_not_released=0 state_inconsistencies=0`。
  - r1：submit_avg 44.30ms p95 52ms、feedback_avg 96.00ms、completion_avg 5563.70ms；service_rss 66.7→222.9MB、threads 24→34、CPU delta 5920ms/59.5s。
  - r2：submit_avg 44.60ms p95 54ms、feedback_avg 97.90ms、completion_avg 5576.30ms；service_rss 65.7→226.5MB、threads 23→35、CPU delta 6450ms/59.7s；client RSS sleep ~1.41–1.46GB、threads 38/39→34/35。
- Java CI（run 53038839557，head 45029be）：attempt1 整体仅 `client-memory-longrun-versions (26.3)` 失败，根因是既有 `GeoPathProgramProbe` round 40 在长时间 move 到 x=240.5 附近报 `move failed: recovery failed: PLAYER_STATE_UNSTABLE player moved while collecting the new snapshot`，随后 rendered cycle2 缺 failures=0/rounds 统计；该 probe 走 `GeoPathProgramRunner`/`GeoPathBridgeHost`，与 Stage6 TaskSession/BridgeHost tick 改动无关（同长稳中 task probe 多次通过、26.4.1 longrun 通过、其余 43 个 Java CI job success）。已对同 head 执行 `rerun-failed-jobs`（未放宽/删除测试），**attempt2 completed success**；此为既有长稳不稳定点，非 Stage6 失败。
- PR #157 已合并：merge commit `40d20a2846bcce2269b641541a812d70843d02ac`（main HEAD）；三版本+两轮 soak run 53038940391 全 success。

## 9. 2027-01-01 后续变更：移除手动接管检测
- 用户决定不做「手动接管」：原实现只能以 `player_state.controllable=false`（打开界面）近似判断，手动键盘移动检测不到，语义不可靠。
- 已移除：`PLAYER_TAKEOVER` 错误码、`TaskManager.onPlayerTakeover`、服务主循环的接通 takeover 回调、E2E `player_takeover` 场景与脚本 takeover 协调、`client.command` 的 `open_inventory` 入口。
- 保留：屏幕打开/不可控时 submit 仍返回 `NOT_READY`；真实客户端 MOVE 在 screen open 时仍由 host 返回失败并走正常任务失败/释放输入路径；`client.command` 仅保留 `close_screen` 供维度场景测试清理残留界面（`--allow-test-commands`，不进 MCP工具）。
- E2E 场景数由 12 变为 11；三版本结果以本次提交的新 CI/dispatch run 为准（历史 45029be 的 12 场景证据仍保留在上文，不冒充新 head 的验证）。

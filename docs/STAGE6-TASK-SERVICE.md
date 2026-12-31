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
  `onPlayerTakeover`（真实客户端 `!controllable`/screen open）→ 立即停止 active，
  queued 失效/`FAILED/PLAYER_TAKEOVER`，释放输入；不永久断开 connected；屏幕仍打开时 submit 返回
  NOT_READY，关闭后新任务可提交；可观测接管信号为
  screen/controllable，手动移动未检测为已知限制。`onAgentDisconnect` 不影响任务
  （HTTP 无状态）。客户端进程重启/桥断开后不自动恢复。shutdown 释放输入。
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
- `client.command` 仅 `/rpc`、token 鉴权、`--allow-test-commands` 开启，白名单 open_inventory/close_screen，入队由主循环发送；未开启 TASK_STATE_INVALID；CI/test-only，不进 MCP tools。


## 7. 1.21.1 真机证据与已知限制（head 036ffbc，run 53036612998）
- E2E 全部 ok=true：auth_required、pause_resume_move（COMPLETED）、mcp_interface、modify_stale_and_apply（STALE_VERSION/version1/COMPLETED）、modify_paused_preserved、cancel（CANCELLED）、timeout（TIMEOUT）、idempotency（同 taskId/IDEMPOTENCY_CONFLICT）、queue_priority（onlyOne/order）、player_takeover（PLAYER_TAKEOVER）、dimension_switch（WORLD_CHANGED）、client_disconnect（CLIENT_DISCONNECTED、serviceAlive=true）；`TASK_E2E_OK`。
- 资源：service RSS 128.5MB、threads 27、CPU 12.5%（42s e2e 含启动）。
- 限制：request_blocks 窗口 ±16 x / ±2 y / ±16 z（33×5×33=5445 ≤ BlockSampler 8192）；外部任务 MOVE 目标需在窗口内；takeover 仅检测 `controllable=false`/screen open（手动移动未检测为已知限制）；client.command 为 CI/test-only；26.3/26.4.1 matrix + soak 结果待 workflow_dispatch 完成后补充。

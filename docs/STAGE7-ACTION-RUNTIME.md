# Stage 7 Action Runtime 设计（初版）

范围：`mc-ai-task/**` + `docs/STAGE7-*` + README（A）；不改 geopath/src、agent、tools、workflow。
复用 Stage6 唯一 bridge reader→有界队列(4096)→主循环；**不新建 reader/桥接线程**，不并发写 socket。

## 1. 组件
- `ActionRuntime`：操作队列/生命周期/requestId 关联/发送/观察请求/验证/取消/超时/有界历史与缓存；
  所有发送通过主循环注入的 `Consumer<JsonObject>`（实际 `BridgeClient.send` 在主循环执行）。
- `ActionProgramParser`/`MixedProgram`：五类操作节点解析+校验；旧 AST 检测无操作节点时仍走
  `ProgramCompiler`+`GeoPathTaskSession`（旧测试/行为不变）；含操作节点构建混合 AST，保留
  GeoPath3D `ProgramNode` 兼容构造/校验，解释器复用 `GeoPathTaskSession.Host`/条件求值语义与
  `ConditionEvaluator`。
- `HybridTaskExecutor`：解释 Sequence/Move/Wait/LookAt/Loop/NestedLoop/Conditional/Retry/Fallback/
  Subroutine/Stop + 五类操作；Move 通过 host.move（复用现有导航/BridgeWorldStateSource），Wait 按
  player_state tick，LookAt 通过 host.lookAt/lookSettled，条件用 `ConditionEvaluator`；操作节点调用
  ActionRuntime 并在完成/失败/超时/取消时推进；进度字段与旧快照一致（currentStep/currentStepPath/
  progress/feedbackSeq）。
- `TaskManager`：程序解析产生 `CompiledProgram` 或 `ActionProgram`；任务 tick/暂停/取消/修改/超时/
  断开/世界/维度回调统一驱动 executor 并清理 in-flight action；快照新增 currentAction/lastActionResult/
  actions/metrics 等字段。
- `TaskServiceMain`：主循环消息按 type+requestId 路由：先/同时交给 `DirectTickHost.applyMessage`
  （世界源/玩家状态），再把 action_result/operation_result/inventory_snapshot/blocks_snapshot/
  entities_snapshot/container_snapshot 交给 `ActionRuntime`；响应式观察请求入队由主循环发送。
- `service.metrics`（/rpc，非 MCP）：RSS/heap/threads/actionQueue/actionHistory/pending/
  requestIdCache/feedbackCount/actionsCompleted/Failed/Unverified，供 15min soak。

## 2. 状态与不变量
- 状态：`CREATED → QUEUED → RUNNING → COMPLETED | FAILED | REJECTED | TIMEOUT | CANCELLED`。
- `requestId = task-<taskId>-a-<actionSeq>`（绑定 taskId/actionId/programVersion），进入 pending map；
  重复/迟到/未知 requestId 只记入 metrics/日志，不改变任何 action。requestId 缓存有界（最多 512，
  TTL 120s）；action history 32；queue 最多 64（按 task 串行：同一任务一次一个 in-flight action；
  队列满 → submit `ACTION_QUEUE_FULL`/CONFLICT 明确错误）。
- 超时：任务级按累计 RUNNING 时间（PAUSED 不计时，同 Stage6）；操作级 `timeoutMs` 默认 15000，
  从发送开始按 wall-clock 计；超时发 `action_cancel`（若支持），标记 TIMEOUT/retryable，按节点重试/
  Fallback 语义处理；取消/断开/世界/维度/修改清理 pending/verification。
- 暂停：Move/Wait/LookAt 可暂停（释放输入，暂停期间不推进、不发送/验证 action）；若存在 in-flight
  不可冻结 action（已发送但未终态/未验证），`task.pause` 直接拒绝 `TASK_STATE_INVALID`（detail 带
  actionId/requestId，不改变任务状态、不冻结计时），客户端继续执行但任务保持 RUNNING；安全冻结仅
  在没有 pending action 时。取消/超时/断开/世界/维度始终允许并清理。
- 修改（MODIFY）：有 in-flight action 时拒绝 `STALE_VERSION`/`TASK_STATE_INVALID`（不静默丢弃旧
  操作）；无 in-flight 时替换程序、version++、重启解释器，旧 requestId 结果因绑定旧版本被忽略。
- 重试/Fallback：节点级 `RETRY {maxAttempts, body}` / `FALLBACK {alternatives}` 由混合解释器实现，
  操作失败重试生成新 actionId/requestId，旧结果不会完成新 action；`FAILED` 时记录 failedStep、
  currentAction/lastActionResult、error。
- 维度/世界：主循环同时记录 worldToken/dimension 前后值；若 dimension 变化优先报
  `DIMENSION_CHANGED`（即使 worldToken 同帧也变），仅 worldToken 变报 `WORLD_CHANGED`；旧非终态任务
  FAILED 并清理 action、发 action_cancel、释放输入；新任务绑新 sessionId/worldToken/dimension。
- 验证：观察请求使用独立 `obs-<actionId>-<n>` requestId 等待匹配快照（受 action timeout 约束）；
  不使用 agent `operation_result VERIFIED`/`action_result COMPLETED` 直接当真实成功；验证失败
  MISMATCH/UNVERIFIED 明确写 verificationState/error。

## 3. 分层与依赖
- `mc-ai-task` 依赖现有 `mc-ai-geopath`（TaskSession/BridgeHost/ProgramCompiler/条件求值器）、
  `mc-ai-bridge-protocol`（BridgeClient/DTO/UnifiedOperations 常量）、GeoPath3D jar；不修改它们。
- 旧程序（无操作节点）完全走旧路径，Stage6 的 21 个测试保持通过；新测试覆盖五类节点/混合解释器/
  ActionRuntime/路由/暂停取消/验证/超时/请求隔离/历史上限/fake bridge 服务级集成。
- 资源：单主循环 + reader + 2 HTTP + shutdown hook（同 Stage6）；ActionRuntime 无新线程，队列/历史/
  缓存均设上限；长稳指标通过 service.metrics 与日志记录，供 B 15min soak 采集。
- 与 B 对齐：B 提供 action_cancel 终态回执/action_break 终态补全/agent 观察响应；A 不依赖未就绪
  能力时对 UNVERIFIED 明确标注，不伪造成功。


## 4. 最终实现状态（head 427066a）
- 已实现：`ActionRuntime`（生命周期/队列/pending/requestId 缓存/取消/超时/settle+有界重试/唯一 obs requestId/有界历史32/队列64/seen 512+TTL 120s）；`ActionProgram` 混合 AST 解析+解释器（五类操作+全部旧节点）；`TaskManager` 接入（action 程序 tick/pause 拒绝 in-flight TASK_STATE_INVALID 保持 RUNNING/resume/cancel/modify/超时/断开/世界/维度清理、快照字段、顶层 errorCode/lastErrorCode、`onBridgeMessage`）；`TaskServiceMain` 唯一主循环路由（action/snapshot 消息同时进 ActionRuntime 与 host/source；actionOutbox 主循环发送；outbox 满抛 `ACTION_QUEUE_FULL` 不静默丢；初始 request_blocks 在首条 player_state 后立即发；维度优先 DIMENSION_CHANGED）；`TaskMcpEndpoint` `/rpc service.metrics`（token，非 MCP）。
- 验证时序细节：use_item/interact_entity 在 action_result COMPLETED 后等 3 个 player_state tick 或 150ms wall-clock，再观察；失败在有界重试 5 轮内（每轮 2 tick/100ms、新 obs id 带 verifyAttempts）；`ActionRuntime.tick` 由 TaskManager.checkTimeouts/主循环推进 wall-clock，不阻塞、不无限等待；超时仍 TIMEOUT；MISMATCH/UNVERIFIED 不放宽为成功。
- 测试：`mc-ai-task` **33/33**（ActionRuntimeTest **5**、ActionProgramTest **5**、TaskManagerTest **13**、TaskProgramParserTest **4**、TaskMcpEndpointTest **4**、TaskServiceFakeBridgeTest **1**、TaskServiceActionFakeBridgeTest **1**）。Stage6 既有测试未删除/弱化。
- 集成边界：**A 侧实现边界**不改 `mc-ai-geopath/src/**`、`mc-ai-bridge-agent/**`、`tools/**`、workflow；**B 侧另行合入**，最终 PR 包含 bridge-agent/geopath probe/tools/workflow 变更；**GeoPath3D 仓库未改**；B 分支 `stage7/action-client` 已 merge，保留 `docs/STAGE7-AUDIT.md` 与 A 文档。
- 真机/长稳：最终三版本 E2E 全绿（§5：run `53117016287`，1.21.1/26.3/26.4.1 均 17/17 `TASK_ACTION_E2E_OK`）、15.5min soak 成功（§5：159/159 tasks、0 失败/异常/未释放/不一致）、Stage6 回归 run `53119143612` 全绿（§6）；仅完整 Java CI 以最终 head 为准（结果未出前不填未来结果）。


## 5. 1.21.1 最终真机证据（已跑出）
- run `53116685254` / integration `bfba175` = A `427066a` + B `4a9403e`；job `164482460083` success；artifact `18391494123`；`GEO_ACTION_PROBE_OK` / `TASK_ACTION_E2E_OK`，**17/17 全过**。
- `main_combined_mcp` COMPLETED：select_slot / break_block / place_block 全 VERIFIED；`use_item` milk_bucket **1→0 VERIFIED**；`interact_entity` cow **milk_bucket gain 1 VERIFIED**；`actions=9`；`get_result complete=true`。
- 其它场景：top-level `ACTION_TIMEOUT`；真实跨维度精确 `FAILED/DIMENSION_CHANGED` + 新维度任务；disconnect `FAILED/CLIENT_DISCONNECTED` 且 `service.metrics` 可查；pause/resume、in-flight pause 拒绝 `TASK_STATE_INVALID`；in-flight break/use_hold cancel 且 client 日志 **`MC_AI_AGENT_CANCEL` 4 行**；break air/缺实体/错物品、占用格 place MISMATCH、after-cancel 新任务、idempotency 全过。
- 纠错过程：早期 1.21.1 为 16/17，唯一失败 interact gain=0 经定位是 B fixture `give milk_bucket 2` 导致 stack1 占两槽、空桶被挤到 slot4；B `4a9403e` 改 `item replace entity Tester hotbar.N` 精确槽位后最终 17/17 全过（非 A 代码/验证问题）；A 的 settle+重试保留。
- **三版本 E2E 全绿**（run `53117016287`，integration `bfba175` = A `427066a` + B `4a9403e`）：
  - 1.21.1 job `164483492195` success，artifact `18391758580`；
  - 26.3 job `164483492341` success，artifact `18393210336`；
  - 26.4.1 job `164483492307` success，artifact `18392981186`；
  - 三版本 probe 均 17/17 `GEO_ACTION_PROBE_OK`/`TASK_ACTION_E2E_OK`：main 五类操作 VERIFIED（use_item milk_bucket 1→0、interact gain milk_bucket 1）、timeout 顶层 `ACTION_TIMEOUT`、精确 `DIMENSION_CHANGED`、disconnect+service.metrics。
- **15.5min soak 成功**（run `53117016287` / job `164483491993` success / artifact `18392828717` `stage7-action-soak-26.3`）：
  - `GEO_ACTION_PROBE_SOAK_PERF tasks=159 success=159 failed=0 exceptions=0 input_not_released=0 state_inconsistencies=0 elapsed_ms=934586 phases=startup:21/21,warmup:20/20,stable:118/118 submit_ms_avg=1.20 p95=3 max=20 feedback_ms_avg=42.82 completion_ms_avg=4558.81 max=5997 service_rss_kb_start=81004 peak=282288 service_heap_used_bytes_peak=167657184 service_threads_start=6 peak=14 actionQueue_max=0 actionHistory_max=32 pending_max=0 requestIdCache_max=460 feedbackCount_max=2826`
  - `GEO_ACTION_PROBE_SOAK_OK` / `TASK_ACTION_SOAK_OK`；artifact 内 jcmd GC.heap_info 收尾 heap used ~65–82MB/total 248MB，proc NLWP 21→34，`alive_after_probe=yes`。
  - 说明/限制：JVM 无强制 GC，heap used 随 GC 时点波动（非泄漏判定）；service_threads 为 probe 侧 /proc 线程数口径（NLWP 21→34 vs 服务 metrics threads_start=6 peak=14 口径不同）；requestIdCache max 460 ≤ 512 上限、actionHistory max 32 = 上限、actionQueue/pending max 0（串行任务无积压）、feedback 2826 单调。Stage6 回归由 B 随后单独跑；完整 Java CI 待最终 head 触发。


## 6. B 真机证据与 fixture 经验（B `9f59cc4`，`tools/STAGE7-B-EVIDENCE.md`）
- B 最终分支包含三版本+soak 完整证据：run 53117016287（1.21.1 job 164483492195/artifact 18391758580、26.3 job 164483492341/artifact 18393210336、26.4.1 job 164483492307/artifact 18392981186 均 17/17 TASK_ACTION_E2E_OK；soak job 164483491993/artifact 18392828717：159/159、0 失败/异常/未释放/不一致、elapsed 934586ms、RSS 81004→282288KB peak、heap peak 167657184B、threads 6→14、actionQueue max0、actionHistory max32、pending max0、requestIdCache max460、feedbackCount max2826、jcmd total 253952KB/Metaspace~8.3MB、alive_after_probe=yes）。
- fixture 经验（避免误判 A 代码）：milk_bucket max stack 1 不能 `/give 2`（改 `/item replace entity Tester hotbar.0..3` 精确槽位）；满饥饿度 bread 不能消耗（改 milk_bucket hold40）；USE_ITEM 前 LOOK_AT 天空；interact/use_item 验证需 settle+有界重试（A 427066a）；in-flight 场景等 `currentAction.clientAccepted`；跨维度 effects→tp→1s fill→2s close_screen。
- **Stage6 回归全绿**（run `53119143612`，ref `bfba175`，`stage7_action=false`）：task-service-e2e 1.21.1 job `164490200491` success、26.3 job `164490200375` success、26.4.1 job `164490200171` success、soak round1 job `164490200389` success、round2 job `164490200413` success；Stage7 jobs skipped。
- 权威代码 head 为 A `427066a` + B `4a9403e` 的 integration `bfba175`；后续 docs/evidence 提交仅文档变化。最终完整 Java CI 以本分支最终 head 为准（结果未出前不填）。

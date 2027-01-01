# Stage 8 自主任务执行闭环（优化后的执行范围）

## 0. 任务书审计与优化
原任务书 `/storage/emulated/0/项目/mc-ai-autonomous-task-stage8.md` 是开放式的“完善自主能力”，没有可核对接口/验收边界，且与 Stage 7 重叠、与既有 `stage8/rss-evidence` 分支同名容易混淆。按仓库真实能力收敛如下（不重做 Stage 7，不做无收益架构重构）：

- **闭环职责**：外部 AI 负责目标理解与计划；mc-ai 服务负责真实观察、执行、验证、失败分类、安全重规划接口（task.modify 运行中无 in-flight 时替换 / 失败后重新 task.submit）和安全停止。**不在服务内重造高层 Minecraft 规划器**。
- **确认的真实缺口**（以 main `1f48a40b` 审计）：
  1. TaskService `/rpc`/MCP 只有 `task.*`，没有 `player_state`/`inventory`/`world.blocks`/`entities` 真实观察接口；外部 AI 无法“观察当前真实状态→重规划”。
  2. 客户端断开后服务只保留 HTTP、无自动重连；客户端重启后必须手工重启服务。
  3. ActionProgram Retry/Fallback 可重复执行同一非幂等动作（超时/验证失败/执行歧义后可能重复破坏/消耗）。
  4. `USE_ITEM`/`PLACE_BLOCK` 发送前没有校验手持物品/方块，可能用错物品或在目标格放错方块后才在事后验证失败；错误手持物品可能误消耗。
  5. `ActionRuntime.blockIds` 随 shape_entry 无限增长且跨世界/重连不清；观察/会话缓存缺少失效清理。
  6. `WORLD_CHANGED`（worldToken-only）真机未单独触发；真实维度覆盖 `DIMENSION_CHANGED`；仅 fake-bridge 覆盖 world-only（继续如实记录）。
- **验收范围**：真实观察 API（4 工具）+ 断开自动重连（旧任务 CLIENT_DISCONNECTED、新会话可跑、不自动恢复）+ 非幂等重试保护（`NON_IDEMPOTENT_RETRY`）+ `USE_ITEM/PLACE_BLOCK` 手持前置（`PRECONDITION_FAILED`，不发送动作/不误消耗）+ 会话缓存清理/有界 + 三版本真实客户端闭环 E2E + 长稳（>=20/30min）+ 既有 Stage6/7 回归 + 完整 CI。
- **不纳入**：服务内高层规划/寻路重写；无边界持久化/断点恢复；重复造 Stage 7 操作引擎；无关模块。

## 1. 观察 API（/rpc + MCP，token，同一主循环 outbox，无新 reader/线程）
- `state.get {}`：最新真实 player_state + clientId/sessionId/worldToken/dimension/connected/observedAtMs/ageMs/fresh/tick（无需桥接往返，带新鲜度）。
- `inventory.get {timeoutMs?}`：真实 `request_inventory` 快照（requestId 匹配）。
- `entities.get {radius?, timeoutMs?}`：真实 `request_entities`（radius 1..32）。
- `blocks.get {minX,minY,minZ,maxX,maxY,maxZ,timeoutMs?}`：真实 `request_blocks`，限制体积 <= 5445 且必须在当前玩家 ±16/±2/±16 跟踪窗口内（避免世界数据无限累积）。
- 观察请求 ID 前缀 `obs-api-`，与 ActionRuntime `obs-<actionId>` 隔离；pending 最多 32，默认超时 3s、最大 9s；超时/错误/迟到/未知安全处理；请求跨 client/session/world/dimension 变化返回 `STALE_OBSERVATION`，断开返回 `CLIENT_DISCONNECTED`；`service.metrics` 增加 observationsPending/Completed/Failed/TimedOut/Stale/Ignored/Rejected/MaxPending/Connected、connected/reconnects、blockIdCache。
- 新错误码：`PRECONDITION_FAILED, NON_IDEMPOTENT_RETRY, STALE_OBSERVATION, OBSERVATION_TIMEOUT, OBSERVATION_FAILED, OBSERVATION_LIMIT`。
- 外部 AI 闭环：`state/inventory/blocks/entities` 观察 → 提交/修改计划 → `task.get`/`get_result`（progress/actions/currentAction/needReplan/error）→ 失败后观察并 `task.modify`（RUNNING 且无 in-flight）或新 `task.submit` → 验证 → 停止。

## 2. 可靠性与资源
- **自动重连**：reader EOF → `onClientDisconnected`（旧任务 FAILED/CLIENT_DISCONNECTED、ActionRuntime.cancelAll/invalidate、观察 pending CLIENT_DISCONNECTED、输入释放尝试）→ HTTP 保持可查；主循环重读 endpoint 文件重连（500ms 退避），重新完成 hello/world_state/first player_state/request_blocks 握手，重建 host/world source/window/session，`onSessionStarted` 允许新任务；旧任务不自动恢复；shutdown 退出；无多余 reader 线程；metrics `reconnects`。
- **非幂等重试保护**：ActionProgram 在同一任务内记录 mutating 动作（break/place/use/interact）发生歧义失败（TIMEOUT/FAILED/CANCELLED）的动作签名；Retry/Fallback 再次试图执行相同动作签名时直接失败 `NON_IDEMPOTENT_RETRY`，不再发送动作；`REJECTED`（无副作用拒绝/前置失败）允许重试；`SELECT_SLOT` 幂等允许重试；modify/reset 清除记录；外部 AI 应观察真实状态后重新规划。
- **前置条件**：`USE_ITEM` 发送前校验对应 hand 槽位物品与 `item` 一致；`PLACE_BLOCK` 发送前校验主手选中物品与 `block` 一致；不一致 `REJECTED/PRECONDITION_FAILED`，不发送 action、不消耗/不放错方块；预观察快照仍带 `inventoryBefore` 供后续验证。
- **状态清理**：`ActionRuntime.invalidateSession` 清 blockIds/seen/pending/obsKind；blockIds 上限 4096；观察 broker 会话切换/断开清理；任务历史/幂等/ActionRuntime 历史上限保持；不新增线程/持久化。

## 3. 真实客户端验证（1.21.1/26.3/26.4.1 + soak）
- 真实观察 API 值/工具列表/参数越界/无权限；闭环：计划失败（前置条件/错误手持）→ 观察真实 inventory/blocks/entities → 重新提交/修改计划 → 验证成功 → 停止；`needReplan`/失败步骤/actions 检查。
- 非幂等重试保护真实场景（如 obsidian break timeout 后 Retry 被 `NON_IDEMPOTENT_RETRY` 拒绝，只发出一个动作）。
- 前置误用无副作用（错误手持 item 不消耗、不发送 action）。
- 断开+重启客户端：旧任务 FAILED/CLIENT_DISCONNECTED；服务 HTTP 保持；自动重连（新 endpoint 文件/新 session/world）；观察恢复、新任务成功；旧任务不自动恢复。
- 真实维度 `DIMENSION_CHANGED`；观察跨会话 STALE/当前新会话观察正确；`WORLD_CHANGED`-only 真实客户端不可由命令单独触发，如实记录并保留 fake-bridge 单测。
- 长稳：26.3 rendered，>=20/30min 连续混合任务（观察/组合操作/失败重规划/导航/空闲），采集 RSS/heap/threads/队列/历史/pending/requestId/观察/重连/延迟/失败/输入/一致性；严格 elapsed。
- 回归：保留 Stage7 `GeoPathActionProbe` 的 e2e 关键场景与 soak、Stage6 baseline/回归；现有 33 单测不退化。

## 4. 文件/模块所有权与并行（lead 协调）
- **A（mc-ai 子代理）**：分支 `stage8/autonomy`（承接 lead 初始 WIP）；只改 `mc-ai-task/**`、`docs/STAGE8-*`、`README.md`；负责观察 API/重连/非幂等保护/前置条件/缓存清理/单元与 fake-bridge 集成测试/文档；不碰 `mc-ai-bridge-agent/**`、`mc-ai-geopath/**`、`tools/**`、workflow、`stage8/rss-evidence`。
- **B（geopath3d 子代理）**：分支 `stage8/client`；只改 `mc-ai-geopath/**` Stage8 探针、`tools/**` Stage8 脚本/证据、`.github/workflows/task-service-e2e.yml` Stage8 jobs（保留 Stage6/7 jobs）或新增注册工作流；必要时只读核对 agent 行为；不改 `mc-ai-task/**`、不改 A docs；不碰其它分支。
- **Lead**：审计/优化任务、集成分支/测试、真机触发与 artifacts 核对、完整 CI、PR 合并、main/分支清理、交接与最终报告。所有真机结论以新 commit/run/artifact 为准。

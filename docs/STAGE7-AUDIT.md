# Stage 7 开工审计（Minecraft 游戏操作任务运行时）

日期：2027-01-01 · 审计人：lead · 仓库：`bslsjdk/mc-ai` · 基线：`05d044b620da814fac3190a68d387a31eac68cb4`

## 1. GitHub 真实状态

- 默认分支 `mc-ai`，HEAD `05d044b620da814fac3190a68d387a31eac68cb4`（与任务书预期一致）。
- 远程分支 52 个；历史 Stage 分支仍在，另有 `stage8/rss-evidence`（其他/后续分支，本次不动）。本次开发分支 `stage7/action-runtime`。
- 开放 PR：0。最近合并：PR #159（移除手动接管检测，merge `05d044b6`）、PR #158（Stage6 文档）、PR #157（Stage6 任务服务，merge `40d20a2`）。
- 最近 Actions：main 在 `05d044b6` 的 push `Java CI` run `53099667499` success、`task-service-e2e` run `53099667527` success；PR #159 的 `Java CI` run `53091604630` 44/44 success、`task-service-e2e` dispatch run `53091627538`（三版本+两轮 soak）success。旧失败/取消 run 已在 Stage6 记录，不能当作新提交证据。
- 工作区：本地分支 `stage7/action-runtime` 从 main 建；无本地 build/target 产物。

## 2. 模块与测试现状

- 模块：`mc-ai-task`（application，依赖 `mc-ai-bridge-protocol`、`mc-ai-geopath`、Gson、固定 GeoPath3D 0.5.0 jar）、`mc-ai-bridge-protocol`（纯协议/DTO/UnifiedControlClient）、`mc-ai-bridge-agent`（BridgeHooks/BridgeServer/agent jar）、`mc-ai-geopath`（导航/探针/任务 host/session）、launcher、core 等。
- 当前 `@Test` 数量（源码统计）：`mc-ai-bridge-protocol` 7、`mc-ai-bridge-agent` 6、`mc-ai-geopath` 42、`mc-ai-task` 21、core 40、runtime-api 8、launcher 15、client-fabric 5、version-api 5，共 149。
- 边界：`verifyBoundaries` 要求 `mc-ai-bridge-protocol` 等纯模块不引用 Minecraft/GeoPath3D；`mc-ai-task` 是新模块，不在旧边界检查列表内但应保持同样的协议/适配分层；本阶段不得修改 GeoPath3D 仓库。

## 3. 现有操作能力与实现位置

`mc-ai-bridge-agent/src/main/java/io/mcai/bridge/agent/BridgeHooks.java` 是实际客户端执行点；`mc-ai-bridge-protocol/.../unified/` 是控制侧 DTO/facade；`GeoPathOpsProbe`/`GeoPathPlaceProbe`/`GeoPathEntityProbe` 是已有真机验证探针。

| 能力 | Agent 命令/操作名 | 当前回执 | 真实状态来源（已有探针如何验） |
|---|---|---|---|
| 选择快捷栏 | `select_slot {slot,requestId}` / `inventory.hotbar_equip` | `action_result`：越界 `REJECTED INVALID_ARGUMENT`；成功 `COMPLETED` + `stateDelta.selectedSlot` | `request_inventory` 的 `selectedSlot`；`Inventory.selected`+`syncCarriedSlot`；`GeoPathOpsProbe` |
| 破坏方块 | `action_break {x,y,z,face?,requestId}` / `block.break` | `STARTED`，随后 `tickBlockBreak` 最多 200 tick 发 `COMPLETED/FAILED`（`stateDelta.beforeBlockId/afterBlockId/pos`） | 新鲜 `request_blocks`/`block_delta` 目标变 air；`GeoPathOpsProbe`；`watchBreakRevert` 只记日志 |
| 放置方块 | `action_use {x,y,z,face?,u/v?,hand?,requestId}` / `block.place` | 当前**立即**回 `COMPLETED`，reason 为 `useItemOn result=...`，无 stateDelta | 真实目标格需以 `request_blocks`/`block_delta` 验证；库存变化可选；`GeoPathOpsProbe` 已手工验证 |
| 使用物品 | `action_use {hand?,requestId}` 或 `action_use_hold {ticks,hand,requestId}` / `item.use` | `action_use` 立即 `COMPLETED`；`action_use_hold` 发 `STARTED`，每 tick 调 use，结束时 `COMPLETED/FAILED`（含 calls/using） | 物品消耗/效果需 `inventory_snapshot`/`player_state` 验证；`GeoPathOpsProbe` 用面包数量减少、真机证据见 `CLIENT-OPERATIONS-FIRST-BATCH.md` |
| 实体交互 | `action_interact {entityId,hand?,requestId}` / `entity.interact` | 成功即回 `COMPLETED`，`stateDelta.entityId/hand/result`（原版交互枚举字符串） | 真实结果需 inventory/entities/container 验证；`GeoPathOpsProbe` 用牛+桶→`milk_bucket` 数量变化；村民交易另走 `trade.select`，打开界面不等于交易成功 |

其它已存在动作/结果（Stage7 不必重新实现，可复用）：`action_drop`、`action_attack`、`click_container_slot`、`inventory_move/equip`、`action_use_hold`、`operation_request`、`request_inventory/blocks/entities/container/capabilities`、`trade.select`、`game.mode`、`player.respawn`、`shield.block`、`beacon.effect`、`elytra.fly`、`fishing.state` 等。

### 3.1 真实客户端验证证据（现有，不是本次重验）

- `docs/CLIENT-OPERATIONS-FIRST-BATCH.md` 及 `docs/P1-CAPABILITY-GAPS.md` 记录：三版本/1.21.1 真机 `GeoPathOpsProbe`/`GeoPathPlaceProbe` 已通过 place/break/select/use/interact 等操作（含 `request_blocks`/`block_delta`/`request_inventory` 状态验证）；CI 现有 `geopath-place-probe*`、`geopath-optin-probe*`、`geopath-entity-probe*`、`external-agent-probe*` 等 job。
- `tools/run_geopath_place_probe.sh` 是当前夹具范式：通过 dedicated server stdin 发 `give Tester ...`/`setblock`/`summon`，探针输出 marker 后脚本补物品/方块/实体，探针再以真实快照判定。
- Stage6 `GeoPathTaskServiceProbe` + `run_geopath_task_service_probe.sh` 已真实验证任务服务生命周期（暂停/恢复、修改、取消、超时、幂等、队列、断开、维度变换），但**没有把操作节点接进任务 AST**；当前任务 E2E 仅 MOVE/WAIT/LOOK_AT 等导航/等待节点。

## 4. 当前 TaskService 消息架构与 Action Runtime 缺口

- `TaskServiceMain`：唯一 Bridge reader 线程阻塞 `BridgeClient.read()` → 有界队列 4096（满时背压）→ 唯一主循环；主循环对消息调用 `DirectTickHost.applyMessage`（`BridgeWorldStateSource.apply` + `lastState`）并按 `player_state` 调 `TaskManager.tick`，其它消息只做超时检查；`client.send` 仅主循环（测试命令队列）和 host 内部（主循环 tick）执行。
- **缺口**：主循环不识别 `action_result`/`operation_result`/`inventory_snapshot`/`entities_snapshot`/`container_snapshot` 的 requestId 关联；这些消息目前被忽略或仅尝试应用到 world source；没有操作队列、操作生命周期、结果验证、取消、迟到/重复/未知 requestId 处理；没有按任务版本隔离操作结果。
- `UnifiedControlClient`：单线程同步 facade，自己 `bridge.poll()` 并等待响应/超时；`ingest` 只保存最新 player/blockDelta/caps 和 action result；`results` 与 `history` 无上限；`operation_result` 不进入 ingest；不能在 TaskService 旁再建一个读取线程/连接。Stage7 应提取/实现**共享消息分发**（复用现有唯一 reader/主循环），不要把同步等待逻辑直接套到常驻服务上。
- `TaskManager`/`GeoPathTaskSession`：`Task` 持有 `ProgramCompiler.CompiledProgram + GeoPathTaskSession`；`GeoPathTaskSession` 只解释 GeoPath3D 的 `ProgramNode`（Sequence/Move/Wait/LookAt/Loop/NestedLoop/Conditional/Retry/Fallback/Subroutine/Stop）；`TaskProgramParser` 只把旧 JSON AST 编译到 `ProgramCompiler`，未知节点返回 `UNSUPPORTED_NODE`。**五类操作节点无法用现有 GeoPath3D ProgramNode 表示；这是 Stage7 核心实现缺口**（不能修改 GeoPath3D）。
- `TaskMcpEndpoint` 现有 8 个 `task.*` 工具（submit/get/list/pause/resume/modify/cancel/get_result），独立于 `PluginMcpEndpoint`；snapshot 尚无当前操作/操作结果/验证状态字段。
- `GeoPathTaskBridgeHost` 有 `tickDriven`、`applyMessage`、`lastState`/`note`/`worldStateSource`；`GeoPathTaskSession` 有 pause/resume/cancel/modify、Progress；均无 action 回调。

## 5. 已发现缺陷与无法确认事项

### 5.1 Agent/Bridge 操作响应缺陷（需 Stage7 修复或由 ActionRuntime 防御）

1. `action_break`：缺 xyz、目标 air、异常、screen-open 中止路径不发送终态 `action_result`（当前只打日志/不发送），运行时会等到超时；`watchBreakRevert` 只记日志，破坏后服务端回滚可能被误认为成功。
2. `action_interact`：缺 entityId、实体不存在、异常路径不回终态结果；成功 `COMPLETED` 不等于真实交互效果（如挤奶/交易）。
3. `action_use`（放置/使用）：发送即回 `COMPLETED`，无 stateDelta；放置失败/物品不足/目标占用也可能只是 `useItemOn result=...`；`action_use_hold` 只报告 calls/using，未验证物品消耗或效果。
4. `operation_request` 外层使用单组静态 `outerOperationRequestId/outerOperationName`；并发操作会互相覆盖；`sendActionResult COMPLETED` 把外层 `operation_result` 标为 `VERIFIED`，这不是真实状态验证（旧客户端兼容保留，但 Stage7 ActionRuntime 不能以此作为真实成功）。
5. 无动作取消命令：break/use_hold 在客户端进行中时，除打开界面外无法安全停止；`action_break` screen-open 中止没有终态回执；任务取消/超时/断开需要发送取消并释放输入。
6. `UnifiedControlClient` 的 `results`/`history` 无上限、`action_result` 重复/迟到会覆盖；`operation_result` 不 ingest；不能直接用于常驻服务。
7. 超时/重复/未知 requestId 在当前 agent/protocol 中无明确统一处理；ActionRuntime 必须自己关联并忽略过期结果。

### 5.2 Task/Stage6 遗留缺口

1. 任务 AST/解释器不支持操作节点；需设计 mc-ai 侧混合程序 AST 或扩展方式，同时保持旧导航程序语义/旧 JSON 兼容。
2. 暂停/修改语义未覆盖 in-flight 动作：不能只暂停 TaskManager 计时让客户端继续执行；不能安全暂停的操作需要明确拒绝或安全终止策略；修改任务时旧版本操作结果不得污染新版本。
3. 取消/超时/断开/世界/维度变化时没有 action 清理/取消/输入释放路径；需要 ActionRuntime 与 TaskManager 的会话事件统一。
4. `TaskServiceMain` 先比较 `worldToken` 再比较 `dimension`；Stage6 真机跨维度观察到 `WORLD_CHANGED`，`DIMENSION_CHANGED` 未在真实客户端单独触发（只有 fake 单测）；Stage7 要求真实维度专项验收，不能以 WORLD_CHANGED 替代。
5. Stage6 soak 只有 2 轮各 10 任务、约 60s/轮，没有 15 分钟以上连续 soak，也没有 JVM heap、操作队列长度、历史数量、requestId/feedback 缓存计数；RSS 在短轮内仍增长，不能判定稳定/泄漏。
6. 手动接管检测已按用户要求移除，不恢复；屏幕打开/不可控仅保留 submit NOT_READY 与 Move 失败路径。
7. `TaskServiceProbe` 当前 11 场景全为任务生命周期/导航类，没有五类操作组合任务验收；`client.command` 仅测试用 `close_screen`（维度残留界面清理），不得用来替代真实游戏操作。

### 5.3 无法在本次审计中确认/需真机确认

- 1.21.1/26.3/26.4.1 上五类操作在 TaskService 组合任务中的真实状态/时序（本次需重新跑，不以旧单操作探针替代）。
- `action_use` 放在目标格相对面/物品选择、`action_interact` 实体 ID 稳定性、`action_break` 服务端回滚时序，需真实客户端 fixture 验证。
- 15 分钟以上 RSS/JVM heap 平台期与维度变化专项，需新 CI soak/job 数据。

## 6. Stage7 预计改动边界（先定接口再并行）

- **A（平台/运行时）**：`mc-ai-task/**`：统一消息分发/ActionRuntime（无第二 reader/线程）、操作生命周期/队列/requestId 关联/超时/取消/清理、五类操作节点与真实状态验证、任务 AST/解释器扩展（保留旧程序兼容）、TaskManager/TaskMcpEndpoint 反馈字段、fake-bridge 集成测试；`docs/STAGE7-ACTION-RUNTIME.md`、`docs/STAGE7-ACTION-API.md`、`README.md`。
- **B（客户端/探针）**：`mc-ai-bridge-agent/src/main/java/io/mcai/bridge/agent/BridgeHooks.java`（操作终态回执完整性、`action_cancel`、必要的状态证据；不改变既有无 requestId 行为）、`mc-ai-geopath` 的任务/操作 E2E 探针与夹具、`tools/run_geopath_*action*`、`.github/workflows/task-service-e2e.yml`（或独立 Stage7 workflow）、真机三版本+15min soak+DIMENSION_CHANGED 证据。
- **Lead**：审计/设计/接口契约、审查、集成、完整 CI、合并 main、清理分支与最终报告。
- 不修改 GeoPath3D；不删除/弱化既有测试；不把测试用 `client.command` 当真实操作；所有关键结论以新 commit SHA 的 CI/真机 artifacts 为准。

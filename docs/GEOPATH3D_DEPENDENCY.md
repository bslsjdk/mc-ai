# GeoPath3D 依赖记录（mc-ai 侧）

- 依赖方向：mc-ai 依赖固定版本的 GeoPath3D 制品；GeoPath3D 不依赖 mc-ai。
- 允许 `import io.geopath3d.*` 的模块：`mc-ai-geopath`、`mc-ai-task`（含 capabilities.get 使用 GeoPath3D 0.6.0 的 CapabilityMatrix）；业务/协议纯模块不得引入。
- 当前 pin 制品来源：GitHub Release `v0.6.0`（https://github.com/bslsjdk/GeoPath3D/releases/tag/v0.6.0；历史 v0.5.0 及更早见下文版本记录）；`v0.4.6`/`v0.4.5`/`v0.4.1`/`v0.4.0`/`v0.3.9`/`v0.3.2`/`v0.3.1`/`v0.3.0`/`v0.2.0`/`v0.1.0` 为上一版制品
- 发布基线：GeoPath3D `bootstrap` @ `5aacfe4483`（含契约 rev3 修订、旧 MC/Fabric 适配归档移除、release workflow）
- 协议版本：`io.geopath3d.api.ProtocolVersion` MAJOR=1 / MINOR=0；当前 pin 制品 MANIFEST：`GeoPath3D-Protocol-Version: 1.0`、`Implementation-Version: 0.6.0`

## 固定制品与校验

| 文件 | 大小 | SHA-256 |
|---|---:|---|
| `geopath3d-0.1.0.jar` | 626,233 字节 | `f2c5b82ebdd1025c98a21cc19ac5df4de5b614e091a4f6ce957ed5ff8ebe6256` |
| `geopath3d-0.1.0-sources.jar` | 308,776 字节 | `7fb41c95e9ac49a6f407544e45baf3cb325a9cc0aaaf2af53958d7349bc11e78` |
| `SHA256SUMS` | 180 字节 | 随 Release 提供（裸文件名，`sha256sum -c` 通过） |

2026-12-27 mc-ai 侧实际下载并校验：`sha256sum -c SHA256SUMS` 两个文件均 OK；jar 内 306 个 class，含 `io/geopath3d/api/ProtocolVersion.class`，MANIFEST 字段与上表一致。

## 0.1.0 的内容范围

只含低层集成契约已实现部分：`WorldStateSource`、`PlayerState`、`EntityObservation`、`IncrementalSnapshotCollector`、`NavigationCoordinator`、`NavigationExecutionController`、`RecoverySession`、`MotionParameters`、动态实体预测等，以及 `ProtocolVersion`。

**不含**：`Capabilities`、`PlanOutput`、`GoalSpec`/`GoalResolver`、`ProgramCompiler`/`ConditionEvaluator`、`InteractionPlanner`（契约 §11–§16，排期阶段 5/6）。因此：

- 阶段 5 的 `mc-ai-geopath` 适配器实现时，需升级到含 `Capabilities`/`PlanOutput` 的 GeoPath3D 版本，并更新本文件中的版本号与 SHA-256；不把 0.1.0 当作可完成规划集成的版本。
- 适配器启动时校验 `ProtocolVersion.MAJOR == 1`，不匹配拒绝加载并明确报错。

## 获取方式（CI/构建时，不提交 jar 到 mc-ai 仓库）

```sh
curl -fSL -o geopath3d-0.1.0.jar \
  https://github.com/bslsjdk/GeoPath3D/releases/download/v0.1.0/geopath3d-0.1.0.jar
echo "f2c5b82ebdd1025c98a21cc19ac5df4de5b614e091a4f6ce957ed5ff8ebe6256  geopath3d-0.1.0.jar" | sha256sum -c -
```

sources.jar 仅用于对照公开接口，不复制 GeoPath3D 源码进 mc-ai。

## v0.2.0（阶段 5 引擎接口首批，2026-12-27）

- 发布基线：GeoPath3D `bootstrap` @ `6b4c926`；协议版本仍 `1.0`，向后兼容新增。
- `geopath3d-0.2.0.jar`：SHA-256 `7ec88e9508ab9b5d0a2351852d02ced159dd9e8ca20b085393366745b11789d4`，334 classes；MANIFEST `GeoPath3D-Protocol-Version: 1.0` / `Implementation-Version: 0.3.3`。
- `geopath3d-0.2.0-sources.jar`：SHA-256 `dffbd8542d003b7728f95d6fed1faf187716b2dae51ae98aea3db1e6fecda12c`。
- mc-ai 侧已下载并核对两个 SHA-256 与 Release `SHA256SUMS` 一致；jar 内含 `Capabilities`、`PlanOutput`、`GoalResolver` 等类。
- 新增：`Capabilities`（10 种 GoalType；移动模式 WALK/STEP_UP/STEP_DOWN/JUMP/FALL/WAIT/STOP/LOOK_AT；SPRINT/SNEAK/SWIM/CLIMB 明确不支持；Limits 含 maxScheduleLeadTicks=600、atRestVelocityThreshold=0.003、maxProgramDepth=16、maxInteractionReach=4.5、eyeHeight=1.62）、`GoalSpec`/`GoalResolver`、`PlanOutput`/`PlanStatus`、`GeoPath3D.planOutput(...)`/`resolveGoal`/`capabilities`/`PlannerRequest.withGoal`。
- 仍缺（阶段 6）：SPRINT/SNEAK 规划、`ProgramCompiler`/`ConditionEvaluator`、`InteractionPlanner`；`PlanOutput` 的 `timedPath`/`regionVersion` 目前为空/由调用方补、`validUntilTick=-1`（按 environmentVersion 校验）。阶段 5 接入执行器前需要这些字段可用的版本。
- mc-ai 的 `mc-ai-geopath` 适配器在阶段 5 实现时固定到 `0.2.0`（或更新的兼容版本），并在本文件更新实际使用的版本号与 SHA-256。

## v0.3.0（阶段 5 接入版本，2026-12-27）

- 发布基线：GeoPath3D `bootstrap` @ `9bc0d13`；协议版本仍 `1.0`，向后兼容新增。
- `geopath3d-0.3.0.jar`：SHA-256 `ef105fb18bb8419b583b49f59e50962e6ebb0ba662524cb53498e49313f17829`，383 classes；MANIFEST `GeoPath3D-Protocol-Version: 1.0` / `Implementation-Version: 0.3.3`。
- `geopath3d-0.3.0-sources.jar`：SHA-256 `bdbf2665e1a4fbb263a80362089f76601a752b0bb0c0710dd351367b2be61e93`。
- mc-ai 侧已下载并核对两个 SHA-256 与 Release 一致；jar 含 `Capabilities`/`PlanOutput`/`GoalResolver`/`program`/`interaction` 等类。
- 新增：
  - PlanOutput 门禁字段：`planOutput(...)` 重载支持 `regionVersion`/`timedPath`/`validUntilTick`；revision 不一致 → `STALE`；`validUntilTick<0` 且带 timedPath 时默认 `planStartTick + maxScheduleLeadTicks(600)`；preconditions 增 `timed_path`/`region_version`。
  - §15 复杂移动程序：`ProgramNode`（Sequence/Loop/NestedLoop/Conditional/Wait/Task/Subtask/Retry/Fallback/Move/Stop/LookAt；PAUSE/RESUME/CANCEL/MODIFY 非 AST 节点）、`ConditionEvaluator`、`ProgramCompiler`（子程序内联、maxProgramDepth=16、maxWaitTicks、maxIterationsPerLoop、maxProgramNodes=4096、maxProgramSteps=1,000,000）、`CompiledProgram`。
  - §16 交互规划：`InteractionPlanner.planPlace/planBreak/planContainer/planEntityInteract`，输出站位/朝向/眼距/容差、前置条件、结构化 `Verification`（blockPos/expectedState/timeoutTicks/verifyMethod/expectedItemDelta/expectedScreen）；`BlockDescriptor` 不透明。
  - `Capabilities.Limits` 新增 `maxProgramSteps`（构造签名变化；mc-ai 只读取，无影响）。
- 仍不支持：SPRINT/SNEAK（Capabilities 明确不支持，编译器拒绝）、SWIM/CLIMB；交互规划不含工具/权限/背包检查；程序运行时调度（循环计数/暂停恢复取消修改）归 mc-ai。
- mc-ai 阶段 5 实现 `mc-ai-geopath` 时固定到 `0.3.0`（或更新的兼容版本），并更新本文件中的版本号与 SHA-256。

## v0.3.1（阶段 5 接入版本，2026-12-27）

- 发布基线：GeoPath3D `bootstrap` @ `6d6f0ed`；协议版本仍 `1.0`，向后兼容补丁。
- `geopath3d-0.3.1.jar`：SHA-256 `754703c2d57031bc855acd6661ae25aabb48345ab8476b93271367b78b4fec8f`，383 classes；MANIFEST `GeoPath3D-Protocol-Version: 1.0` / `Implementation-Version: 0.3.3`。
- `geopath3d-0.3.1-sources.jar`：SHA-256 `dba9207fe662aa4e7214b4776e8346c251e27b7e8c76330c73ad98a43af5ff2b`。
- mc-ai 侧已下载并核对两个 SHA-256 与 Release 一致。
- 相对 0.3.0 的改动：
  1. `regionVersion.reliable()==false` → 状态 `STALE`（静态路径与时序结果两条路径都拒绝，不再只是 precondition 标记）。
  2. `timedPath` 的路径 revision 或 waypoints 与规划路径不一致 → `STALE`。
  3. 带 GoalSpec 的重载里 `ctx.snapshot().revision() != request.snapshot().revision()` → `STALE`（目标解析与规划必须用同一快照）。
  4. `Capabilities.supportedPlanKinds` 补上 `PROGRAM_COMPILE`、`INTERACTION_PLACE/BREAK/CONTAINER/ENTITY`。
- 阶段 5 的 `mc-ai-geopath` 固定到 `0.3.1`（或更新的兼容版本），并在本文件更新实际使用的版本号与 SHA-256。

## v0.3.2（阶段 5 接入版本，2026-12-27）

- 发布基线：GeoPath3D `bootstrap` @ `b42ee77`；协议版本仍 `1.0`，向后兼容补丁。
- `geopath3d-0.3.2.jar`：SHA-256 `18a273f43d79cb574d31d9d12b4737c4e2e9165c040529f79e1d95a53d79572d`，383 classes；MANIFEST `GeoPath3D-Protocol-Version: 1.0` / `Implementation-Version: 0.3.3`。
- `geopath3d-0.3.2-sources.jar`：SHA-256 `2efdbeb3ed131fa85c945b69478915194d21d28dfb06628776dca936cdcf7640`。
- mc-ai 侧已下载并核对两个 SHA-256 与 Release 一致。
- 相对 0.3.1 的改动：
  - 修正 `PlanOutput.environmentVersion` 语义：统一为规划快照内容版本（`path.environmentRevision()`）；`regionVersion` 作为独立 live token 只做 `reliable()` 门禁；live 一致性由 `RegionVersion.matches`/`PathVersionGate` 负责（0.3.1 直接把 `regionVersion.environmentVersion()` 与 `path.environmentRevision()` 比较会误判 STALE）。
  - 新增 `docs/ADAPTER_GUIDE.md`：WorldStateSource 实现清单、分片采集、GoalResolver+PlanOutput、NavigationExecutionController 执行循环、RecoverySession.Ports、ProgramCompiler/ConditionEvaluator、InteractionPlanner、常见坑与代码片段。
  - 新增 `IntegrationChainTest`：WorldStateSource → IncrementalSnapshotCollector → GoalResolver → PlanOutput → NavigationExecutionController 的纯 Java 参考链路。
- 阶段 5 的 `mc-ai-geopath` 固定到 `0.3.2`（或更新的兼容版本），按 `ADAPTER_GUIDE.md` 实现，并在本文件更新实际版本号与 SHA-256。

## v0.3.3（阶段 5 接入版本，2026-12-27）

- 发布基线：GeoPath3D `bootstrap` @ `b0cae8e`；协议版本仍 `1.0`，API 未变，仅修门禁漏洞。
- `geopath3d-0.3.3.jar`：750,965 字节，383 classes，SHA-256 `9ff6730727fd04bfca2adc4995cbaf55100ffd3e761c16dd546ecf9fae4b0efd`；MANIFEST `GeoPath3D-Protocol-Version: 1.0` / `Implementation-Version: 0.3.3`。
- `geopath3d-0.3.3-sources.jar`：SHA-256 `71e46c069492d790297b7d68ee2b13d89972d13b51926266da4a252bdff177ac`。
- mc-ai 侧已下载并核对两个 SHA-256 与 Release 一致；`sha256sum -c` 通过。
- 修复：`PathVersionGate.evaluate` 在"路径区块版本变了、`changeTrackingComplete=true`、但 `changes` 为空"时原来会放行，现在保守 `STALE`（reason 含 "no change records"）。
- 对适配器的要求（阶段 5 `mc-ai-geopath` 必须遵守）：
  - 每递增一次 `chunkVersion` 必须配一条能解释该版本的 `BlockChange`（3×3×3 受影响区域记录满足）；
  - `resync`/epoch 后历史清空时 `changesBetween` 必须返回 `complete=false` 或给出解释性记录；
  - 新增 `ChangeGateIntegrationTest` 覆盖 3×3×3 区域、chunk_refresh 整列、版本变但空记录、历史截断、reliable=false、world/dimension 切换、UNLOADED、控制器无关变化继续 RUNNING / 走廊变化 STALE 并 releaseInput、ChangeRange 不完整 STALE。
- 阶段 5 固定 `0.3.9`；`mc-ai-geopath` 实现时更新实际版本号与 SHA-256。

## v0.3.4（阶段 5 当前固定版本，2026-12-27）

- 发布基线：GeoPath3D `bootstrap` @ `4e8cb5a`；协议版本仍 `1.0`，无 API 变更（仅失败诊断字符串与文档）。
- `geopath3d-0.3.4.jar`：751,109 字节，383 classes，SHA-256 `9da995e889b753f69f205d73d92ffea170324d0e8b3fc09e805e815b9c725f28`；MANIFEST `GeoPath3D-Protocol-Version: 1.0` / `Implementation-Version: 0.3.4`。
- `geopath3d-0.3.4-sources.jar`：SHA-256 `355261aa9d0d7087e4aa68c816810b40ca91a72b5a6871948863fc602581ad30`。
- mc-ai 侧已下载并核对两个 SHA-256 与 Release 一致；Actions run `52058011347` success，GeoPath3D 全量 682/682 测试通过。
- 变化：`CompactTemporalActionPlanner` 失败信息拆出 `edgeRejected/horizonRejected/supportRejected/firstEdgeReject/firstReason`；`predictionWindowEnd` 是整条计划允许到达的 tick 上限（不是观测有效期），`ADAPTER_GUIDE` §9 第 10 条已注明。
- mc-ai 的 CI/build 已切到 `geopath3d-0.3.4.jar` 并校验该 SHA-256。

## v0.3.5（阶段 5 当前固定版本，2026-12-27）

- 发布基线：GeoPath3D `bootstrap` @ `f5168f1`；协议版本仍 `1.0`，仅新增 `NavigationExecutionController.setJumpLaunchWindowTicks(int)`（默认 3，范围 1..40），向后兼容。
- `geopath3d-0.3.5.jar`：751,220 字节，383 classes，SHA-256 `d5c28e42bc559c6da0888445a8d72d244fa538ae32c3f0caed115d4540ef200b`；MANIFEST `GeoPath3D-Protocol-Version: 1.0` / `Implementation-Version: 0.3.5`。
- `geopath3d-0.3.5-sources.jar`：SHA-256 `83e3fa18f3eae1c326ee1059824c112c203cb554c426aa51b014fc494b703a69`。
- mc-ai 侧已下载并核对两个 SHA-256 与 Release 一致；Actions run `52060813154` success，GeoPath3D 全量 685/685 测试通过（含 `JumpLaunchWindowTest`）。
- mc-ai 的 CI/build 已切到 `geopath3d-0.3.5.jar` 并校验该 SHA-256；探针控制器设置 `setJumpLaunchWindowTicks(6)`。

## v0.3.6（阶段 5 当前固定版本，2026-12-27）

- 发布基线：GeoPath3D `bootstrap` @ `108a127`；协议版本仍 `1.0`，向后兼容。
- `geopath3d-0.3.6.jar`：751,361 字节，383 classes，SHA-256 `af77915be8a71990674b22516da00d34ef70f2e06fddd3df2958f3063b3421b8`；MANIFEST `GeoPath3D-Protocol-Version: 1.0` / `Implementation-Version: 0.3.6`。
- `geopath3d-0.3.6-sources.jar`：SHA-256 `efe7e09d8f0da771c1334190780c17c07005f506d870d8553d9f95336ff855ce`。
- mc-ai 侧已下载并核对两个 SHA-256 与 Release 一致；Actions run `52073639313` success，GeoPath3D 全量 688/688 测试通过。
- 变化：快照采集完成/PLANNING/READY_TO_RESUME 前玩家仍在滑动或离地时，不再直接 `PLAYER_STATE_UNSTABLE` 终态失败，而是取消当前采集/规划并有界重试回 INVALIDATED；重试耗尽才报该失败。`ReplanStateMachine` 新增 `SNAPSHOT_REFRESH→INVALIDATED`、`PLANNING→INVALIDATED`。
- mc-ai 的 CI/build 已切到 `geopath3d-0.3.6.jar` 并校验该 SHA-256。

## v0.3.7（阶段 5 当前固定版本，2026-12-27）

- 协议版本仍 `1.0`，纯内部算法/诊断改动，API 不变。
- `geopath3d-0.3.7.jar`：753,580 字节，384 classes，SHA-256 `14f843268df333ea7ea627d0dd8bae1a3d00dde084e00497d1bab67a0917c4c4`（与 Release `SHA256SUMS` 一致）；MANIFEST `GeoPath3D-Protocol-Version: 1.0` / `Implementation-Version: 0.3.7`。
- `geopath3d-0.3.7-sources.jar`：SHA-256 `529c5be8b13ad7f3739f02c1d33934378d357ecb1ba5131c849e91153e72eeeb`。
- 变化：四个时间扩展规划器状态位置改为起点锚定的整数格点（消除动作终点误差累积）；距当前状态 ≤1.5 格时直接尝试到精确目标；动态障碍列表为空时不生成 WAIT 转移。
- mc-ai 的 CI/build 已切到 `geopath3d-0.3.7.jar` 并校验该 SHA-256。

## v0.3.8（阶段 5 当前固定版本，2026-12-27）

- 协议版本仍 `1.0`，API 兼容；发布提交 `2476835`，tag `v0.3.8`，Actions run `52095908796` success，全量 693/693 测试通过。
- `geopath3d-0.3.8.jar`：755,337 字节，384 classes，SHA-256 `f22c81a318f99b6300b7dfa16c2725ae76be8cc6d2998ae49c07d9a2b7d0ecce`；MANIFEST `GeoPath3D-Protocol-Version: 1.0` / `Implementation-Version: 0.3.8`。
- `geopath3d-0.3.8-sources.jar`：SHA-256 `7136f708597039df50ea7de2b5c4bf9d5a74faadbaa912af3c1a5a83c5a303a0`。
- 变化：`InteractionPlanner.planPlace` 改为环形采样（r=0.6..reach、24 方向、3 高度），先过滤掉“玩家碰撞箱与目标格 AABB 相交”的站位再按 eyeDistance 排序取前 8；新增 `placeStandsNeverOverlapTheTargetCell` 测试。超平坦放地面方块时最近合法站位在相邻格中心。
- mc-ai 的 CI/build 已切到 `geopath3d-0.3.8.jar` 并校验该 SHA-256；`GeoPathPlaceProbe` 去掉自加的碰撞箱过滤，直接用 `eyeDistance` 最小站位。

## 引擎侧性能基线（阶段 8，0.3.8，2026-12-27）

- 来源：GeoPath3D 提交 `eb4cd61`，workflow `benchmark-stage8` run `52121435483` success；报告 artifact `geopath3d-benchmark-stage8/stage8-baseline.txt`，文档 `docs/STAGE8-PERFORMANCE-BASELINE.md`（提交 `7de04a8`）。
- 环境：Linux x86_64 4 核 AMD EPYC 9V45，OpenJDK 21.0.13.1，`-Xmx1g -XX:+UseG1GC`，`reps=5 rounds=12 slice=512`，采集区域 33×3×33 块（9 区块列），合成平地世界。
- 数字（P50 / P95 / 每次分配）：
  - 快照采集+构建（512 块/片，7 片）：6.19 ms / 7.12 ms / 1.79 MB
  - 静态规划 `planOutput`（A*，8 格）：1.33 ms / 1.95 ms / 0.17 MB
  - 动态规划（CompactTemporal，空障碍）：112.4 ms / 334.4 ms / 185.6 MB
  - 动态规划（1 个静止障碍）：484.5 ms / 720.8 ms / 1324.2 MB
  - 执行控制 tick（带 RegionVersion/ChangeRange 门禁）：0.007 ms / 0.057 ms / 6.5 KB
  - 长稳 12 轮（每轮采集+静态+动态+一次世界变更）：P50 77.3 ms / P95 100.3 ms / 213 MB/轮
  - 长稳 retained heap 强制 GC 后稳定 10.8–11.2 MB（无泄漏），线程数稳定 6，GC 41 次共 127 ms（G1 ~3 ms/次）
- 口径：这是**引擎纯 Java 基准**，不含客户端/渲染/Bridge 内存；合计内存目标 1 GB 需要和真实客户端长跑数据一起算。
- 发现：动态规划分配是绝对大头（空障碍 186 MB/次、1 障碍 1.32 GB/次），GC 压力主要来自这里；静态链路很快（采集 6 ms、静态规划 1.3 ms、tick 7 µs）。GeoPath3D 侧下一步做动态规划临时对象分配优化（目标单次 ~10 MB 量级）后重跑同一基准对比。

### 阶段 8 优化 step 1+2 对比（0.3.8，未发新版本，2026-12-27）

- 来源：GeoPath3D 提交 `28e9d64`，run `52123790019`（`benchmark-stage8` success），文档 `docs/STAGE8-PERFORMANCE-BASELINE.md` 提交 `0778015`；API/语义/门禁不变，693/693 测试通过。
- 改动：`JumpDynamics.step` 内联 `movementInputToVelocity`；`stepColliders`/`stepHeights` 每线程复用；`SnapshotMotionQuery.atFeet`/`velocityMultiplierAt` 单条目位置缓存；`ActionTrajectoryVerifier` 复用 replay/sweep 列表（合并两次 `stretch` 数值不等价，已回退）。
- 分配对比（与 CPU 无关，可直接比）：动态规划空障碍 928.2 → 903.6 MB（-2.6%）；1 障碍 6621.2 → 6498.3 MB（-1.9%）；长稳 12 轮 2561.4 → 2474.6 MB（-3.4%）；retained heap 10.8–11.2 → 10.9–11.3 MB（无泄漏）。
- 耗时不可比：两次 runner CPU 型号不同（EPYC 9V45 vs 9V74），P50 差异是机器差异。下一步做彻底零分配改造（可变盒/状态缓冲/Sample 缓冲）后再同型号对比。

### 阶段 8 零分配改造 step 3b（0.3.8，未发新版本，2026-12-27）

- 来源：GeoPath3D 提交 `46211be`，run `52131629641`（`benchmark-stage8` success，同 commit 的 build/benchmark/benchmark-phase2 也 success），文档 `881c020`；测试 697/697 通过（新增 `StepFastEquivalenceTest` 2400 组随机 step 逐位对拍、`ActionGeneratorEquivalenceTest` 63 个接受动作/500+ tick 用旧 step 重放逐位对拍）。
- 新旧构建对拍：`dec2bf8` 旧构建 vs `46211be` 新构建，同场景集导出 1317 行数值 diff 完全一致。
- 云端基准（CPU XEON 8573C，`-Xmx1g`，reps=5 rounds=12）：动态规划空障碍 97.88 MB/5 次 = 19.58 MB/次（基线 185.6 MB/次，-89.5%，P50 131 ms）；1 障碍 557.61 MB/5 次 = 111.5 MB/次（基线 1324.2 MB/次，-91.6%，P50 435 ms）；长稳 12 轮 246.18 MB（基线 2561.4 MB，-90.4%）；retained heap 10.6 MB 稳定，线程 6；静态规划 0.79 MB/5 次；controller tick 0.13 MB/20 次。
- 耗时跨 run 不可比（基线 EPYC 9V45、step1+2 EPYC 9V74、这次 XEON 8573C）；本地同机对比空障碍 P50 565→473 ms、1 障碍 3191→1780 ms。
- API 只新增向后兼容的 default/重载方法（`SpatialIndex.forEachBox(double×6,…)`、`EnvironmentMotionQuery.atFeet/velocityMultiplierAt(double×3)`、`SupportModel.isSupported(profile,x,y,z)`、`SupportSurfaceIndex.anyMatch(double×6,…)`、`DynamicObstacle.boundsOverBox`、`CollisionDetector.tolerance()`、`WaitAction.validTicks/buildPrefix`）；旧 public `step`/`resolve`/`resolveAxes`/`collectColliders`/`buildPrefixes` 保留语义不变。边界行为无语义变化（`WaitAction.validTicks` 保留最长等待过 verifier 规则；`ConstantVelocityObstacle.boundsOverBox` 保留 UNKNOWN 抛错→保守处理）。
- 待办：mc-ai 侧探针回归需要该 commit 的 jar（当前只有 0.3.8 release），等 GeoPath3D 发布新 jar 或提供 artifact 后把 pin 切过去跑一遍 `geopath-*`。

## v0.3.9（阶段 5 当前固定版本，2026-12-27）

- 协议版本仍 `1.0`，门禁/语义不变；发布 tag `v0.3.9`，提交 `e7f1864`（代码与零分配 step 3b 的 `46211be` 一致，只改版本号与文档），release run `52132540974` success，测试 697/697 通过。
- `geopath3d-0.3.9.jar`：781,632 字节，391 classes，SHA-256 `6a878cd279b4af03e8abbceeb933422c955b21b123d84c16c723e2f17bbed8bd`；`geopath3d-0.3.9-sources.jar` SHA-256 `c951e43facf818f27f8c17e5764a6aa029bb115cd11678e969476d036968cc59`；MANIFEST `GeoPath3D-Protocol-Version: 1.0` / `Implementation-Version: 0.3.9`。
- mc-ai 的 CI/build 已切到 `geopath3d-0.3.9.jar` 并校验该 SHA-256；探针回归（commit `deaf6c0`，run `52134700785`）15 个 job 全成功：build、fabric×2、launcher、headless、bridge-ipc、geopath state/nav/blockchange/delta/place/program/container/entity/task-probe，行为与 0.3.8 一致。

### 阶段 8 长稳 200 轮（0.3.9，2026-12-27）

- 来源：GeoPath3D 提交 `c9a6c1d`，run `52135790316`（`benchmark-stage8` success，artifact `17986408850`，CPU EPYC 9V74，`-Xmx1g`，rounds=200），文档 `docs/STAGE8-PERFORMANCE-BASELINE.md` §9 提交 `dad5e68`。
- 长稳 200 轮：P50 49.6 ms、P95 59.5 ms、max 67.8 ms；合计分配 4078 MB（20.4 MB/轮）。
- retained heap 每 33 轮采样：11.0 → 10.7 → 10.7 → 10.7 → 10.7 → 10.7 MB，200 轮无增长；线程数始终 6；GC 66 次共 245 ms（G1 ~3.7 ms/次，线性无堆积）。
- 同 run：快照 6.76 ms / 8.41 MB、静态 1.24 ms / 0.79 MB、动态空障碍 82.7 ms / 97.85 MB、1 障碍 384.3 ms / 554.68 MB、controller tick 0.007 ms / 0.13 MB。
- 引擎侧长稳证据已齐；待 mc-ai 真实客户端长跑内存数据一起对 mc-ai + MC + 引擎合计 ~1 GB 预算。

## v0.4.0（阶段 7 扩展接口版本，2026-12-28）

- 制品：`geopath3d-0.4.0.jar` 786,380 字节，SHA-256 `74a53849d9f800d2d47699862fe499d6bae8b474c77fedcf903f8facb7390e3e`，392 classes；协议 1.0，`Implementation-Version: 0.4.0`。
- 公开新增：`io.geopath3d.api.extension.PlanningExtension`（id/version/goalTypes/movementModes/actionKinds/planKinds/resolveGoal），`GeoPath3D.withExtensions(ext...)` / `new GeoPath3D(policy, List<PlanningExtension>)` / `extensions()`，扩展能力合并进 `capabilities()`，声明 GoalType 的扩展优先于内置 GoalResolver。
- mc-ai 侧评估：`mc-ai-geopath` 现有 28 个测试在 0.4.0 下直接编译通过并全绿（javac `-Xlint:all -Werror`，本地）；0.3.9 → 0.4.0 无破坏性 API 变化，不需要新增适配层；0.4.1 同样本地编译+28/28 通过（含 SNEAK/SPRINT 引擎支持）。
- 本轮将 mc-ai pin 从 0.3.9 升到 0.4.0；扩展点注册（`mc-ai-geopath` 代表插件注册 `PlanningExtension`）与 0.4.1 模式适配待后续接入。

## v0.4.1（SNEAK/SPRINT 引擎侧支持，2026-12-28）

- 制品：`geopath3d-0.4.1.jar` 789,495 字节，SHA-256 `c2bb02ece0bcfeaeec9f991bad0064345571f559dd12b8f0397e87720777d7e7`，392 classes；协议 1.0，`Implementation-Version: 0.4.1`。
- 新增（向后兼容）：`MotionParameters` 的 18 参构造与 `sprintGroundSpeedFactor`(1.3)/`sneakGroundSpeedFactor`(0.3)/`sneakEdgeBackOff`(0.05)；`ActionGenerator.generate(...,MovementMode)`、`ActionMotionChecker(...,MovementMode)`、`MinecraftPlayerProfiles.fromStateForMode(...)`、`ProgramNode.Move(mode,goal)`、`NavigationExecutionController.Output.sprint()/sneak()`；`Capabilities` 不变（SPRINT/SNEAK 仍标 UNSUPPORTED，待真客户端探针后由 0.5.0 双方确认加入）。
- mc-ai 侧评估与验证：现有 `mc-ai-geopath` 测试在 0.4.1 下本地 `-Xlint:all -Werror` 编译通过；pin 从 0.4.0 升到 0.4.1（`866a97a`）。适配器已接入：`276ba60` 把 `Output.sprint()/sneak()` 写回 bridge 5 参 `set_input` 并改用 18 参 `MotionParameters`（sprint 1.3 / sneak 0.3 / edgeBackOff 0.05）；`3bf958b` 为 `GeoPathNavigationSession` 增加 SPRINT/SNEAK 模式规划（基于 0.4.1 `TemporalActionPlanner` + `fromStateForMode` + `ActionMotionChecker(mode)`）并把 `ProgramNode.Move.mode` 经 `TaskSession`/`ProgramRunner` 传到 `GeoPathTaskBridgeHost`。本地 geopath 测试 30/30 全绿（含 SPRINT/SNEAK 模式规划与输出 flag 测试）；真实客户端 SNEAK/SPRINT 探针（WALK vs SPRINT tick、SNEAK 边缘/1.5 高缝隙）尚未补，`Capabilities` 仍不宣称支持 SPRINT/SNEAK。

## v0.4.6（PHASE-44 边界修复，2026-12-28）

- 制品：`geopath3d-0.4.6.jar` 792,502 字节，SHA-256 `7389547133dbfac666374273e37198059cf8e07550fdd5c15c3e9f41a8bd87e3`，协议 1.0，`Implementation-Version: 0.4.6`；公开 API 签名与 0.4.5 逐行一致（相对于 0.4.1 无破坏性变更，见 GeoPath3D `docs/COMPATIBILITY-0.4.1-TO-0.4.5.md` §5/§7）。
- 运行时修复：UNKNOWN 实体预测保守包络按 `speed * max(0, hi - observedTick)` 计算（避免宽相剪枝漏风险）；`RecoverySession` 的 `dynamicRiskInEnvelope` 始终检查，不再依赖 revision 支持。
- mc-ai pin 升级：PR #121（commit `1f958a1`，merge `476671186ba71bd224f3c031b8338fcd5394083e`）把 CI/build/README/文档从 0.4.1 切到 0.4.6 并校验上述 SHA-256；两个 CI run `52304140598`、`52304101427` 全部 success（build + 单测 + 全部 `geopath-*` 真客户端探针，含 mode/delta/place/blockchange/nav/entity/container/program/task/takeover/state）。本地用 0.4.6 jar 并 `-Xlint:all -Werror` 编译 geopath，单测 30/30 通过（升级当时）。
- `Capabilities` 仍不含 SPRINT/SNEAK（UNSUPPORTED）；`api.request()...mode()` 的 facade 简化与扩展点 `PlanningExtension` 注册仍留待后续（不属于本 pin PR）。

## v0.4.7（PHASE-45/46 边界加固，2026-12-28）

- 制品：`geopath3d-0.4.7.jar` 793,049 字节，SHA-256 `54266cf489b0a6f93445b3394f821e3fbaf5bd74e51efc83ae0800a185f22499`（tag `v0.4.7` → `7f3d51b64427b021dc3ef3bd469cff4419b738b3`）；sources SHA-256 `0624b0ed59b30581afacbe321e2b1f2d682b4a1b820c6b7a5d0637d8dbd099d0`；协议 1.0，`Implementation-Version: 0.5.0`；公开 API 签名与 0.4.6 逐行一致，`Capabilities` 仍不含 SPRINT/SNEAK。
- 引擎修复：`EntityObservation` 构造拒绝负/无限 `errorRatePerTick`；`PathVersionGate` 对未被变更记录覆盖的变化 path chunk 保守 STALE；`RecoverySession` 非计划 Output 携带真实 generation/requestId（PHASE-45/46，733/733 测试）。
- mc-ai pin 升级：PR #123（head `b416f8c`，merge `36faa8a278a586e00183f1c98fa833c15fc53979`）将 CI/build/README/文档从 0.4.6 切到 0.4.7 并校验上述 SHA-256；两个 CI run `52310134540`、`52310127509` 全部 success（build + 单测 + 全部 `geopath-*` 真客户端探针）；blockchange 场景 A 因 0.4.7 PHASE-45 保守 `PathVersionGate` 改为允许 GATE stale→RECOVERY→RECOVERED 路径。本地用 0.4.7 jar `javac -Xlint:all -Werror` 编译 geopath、单测 30/30 通过。

## 0.4.7 pin 后的 0.5.0 能力表门禁（2026-12-28）

- `GeoPathNavigationSession` 在 SPRINT/SNEAK 模式规划前检查 `GeoPath3D.capabilities().supportedMovementModes()`；0.4.7 时 `Capabilities` 不含 SPRINT/SNEAK，默认 session 直接拒绝并给出 `not supported by capabilities (pre-open gate)`；升 pin 到 0.5.0 后 Capabilities 声明 SPRINT/SNEAK，默认 session 按声明允许模式规划，SWIM/CLIMB 仍被拒绝。
- 探针证据（commit `6ea173a`，run `52340232591` 全绿，`geopath-mode-probe` job `161882076938`）见 `docs/STAGE5-GEOPATH-ADAPTER.md`「0.5.0 能力表证据补全」；能力表仍未开启，待 GeoPath3D 复核与双方确认后才升级 0.5.0。

## v0.5.0（Capabilities 开 SPRINT/SNEAK，2026-12-28）

- 制品：`geopath3d-0.5.0.jar` 793,076 字节，SHA-256 `0b790f7c6b64faa4f5c3ac825770111d0f3df243b4b3c87ddfff5d8ca7ce7b44`；sources SHA-256 `0645fddcc3c85323f92c8087dde4e8b7a9e2256fa3b99a7e4e74d67ec2224bb9`；tag `v0.5.0`（release commit `3a4ff9a` 复核通过后的发布）；协议 1.0。
- 变更：`Capabilities.supportedMovementModes()` 加入 SPRINT、SNEAK；SWIM/CLIMB 仍 UNSUPPORTED；facade `PlannerRequestBuilder.mode(SPRINT|SNEAK)` 可用、SWIM/CLIMB 构造请求即拒绝。
- mc-ai 侧 pin 升级 PR 验证：CI/README/build.gradle 切到 v0.5.0 并校验 SHA；本地 0.5.0 下 geopath 36/36 单测通过（含 capabilities 断言、facade mode(SPRINT|SNEAK)、SWIM/CLIMB 拒绝）；真实客户端全部 `geopath-*` 探针（含 mode probe 开表后断言）全绿，详见 `docs/STAGE5-GEOPATH-ADAPTER.md`「0.5.0 开表与 pin 升级」。


## v0.6.0（能力矩阵 API，mission 升级 pin）
- 发布：GeoPath3D bootstrap `bb6a740b92c838e84c864d434fc066cf12cfc94d`，tag `v0.6.0`，release run `53202312412` success；协议 1.0 addditive，entries 427。
- 制品：`geopath3d-0.6.0.jar` 798,932 字节，SHA-256 `138f35fae5b0daaa52e5ff39a8f2aa417c567a3293caa9ca2ce181fcd5e9e805`；sources 374,260 字节 SHA-256 `7239769f4ea57409e15f30ca009b1ef93f030360482a06a852e4696a642e67d5`；SHA256SUMS 一致；`Implementation-Version: 0.6.0`。
- 新增 additive API：`GeoPath3D.capabilityMatrix()` / `CapabilityMatrix`（`SUPPORTED/UNVERIFIED/UNSUPPORTED`+reason、`requestModeSupported`、`movement()`、`entries()`）、`Capabilities.supportsRequestMode()/requestModeSupported()`；request-mode 仅 WALK/SPRINT/SNEAK；`movement.swim/climb/fly/lava`、`vehicle.boat/minecart/horse` = UNSUPPORTED+reason；未知 id Optional.empty；`PlannerRequestBuilder.mode` 只接受 request-mode（STEP_UP/JUMP/FALL/WAIT/STOP/LOOK_AT 抛 IAE，不静默降级）。
- mc-ai pin：所有 Gradle/CI/workflow 下载与 SHA256 校验切到 v0.6.0（新 SHA）；新增 `capabilities.get` 观察/能力查询（/rpc+MCP）返回 GeoPath3D 能力矩阵 entries/supported/unverified/unsupported + mc-ai 动作/观察工具/协议/版本；旧 `Capabilities`/导航行为兼容；三版本真机回归待跑（先 26.3 主，随后 1.21.1/26.4.1），未跑前不写验证通过。

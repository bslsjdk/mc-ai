# 阶段 5 起步 · mc-ai-geopath：WorldStateSource 适配器

- 状态：**真实客户端探针通过**（2026-12-27，提交 `a63599b`，CI run `52045822416` 全绿）
- 模块：`mc-ai-geopath`（唯一允许 `import io.geopath3d.*` 的模块；依赖固定 GeoPath3D `0.3.8` jar + Gson + `mc-ai-bridge-protocol`）
- 依赖校验：CI 下载 `geopath3d-0.3.8.jar` 并核对 SHA-256（`f22c81a3…ecce`）；jar 不入库（`libs/` 已 gitignore）

## 1. 实现

`BridgeWorldStateSource implements io.geopath3d.runtime.WorldStateSource`，消费 Bridge 消息：

| Bridge 消息 | 适配器行为 |
|---|---|
| `shape_entry` | 写入 stateId → 局部多盒 AABB + `SurfaceProperties`（`known=false` → `UNKNOWN`） |
| `blocks_snapshot` | 按区域 dense 数组填充各区块方块表；写 `chunkVersions[]` 的 `chunkVersion`/`chunkLifecycleVersion`；区块 LOADED；若引用的 state 缺形状表 → 该区块 `UPDATING`；更新 `environmentVersion`/`epoch`/`reliable`；可靠且 epoch 一致的快照作为新历史基线 |
| `chunk_state{loaded:false}` | 移除该区块 → `UNLOADED` |
| `block_delta` | 更新被改格 stateId；本区块版本取消息值、8 邻接区块版本各 +1；记录 3×3×3 受影响区域 `BlockChange`（version=事件 `environmentVersion`，kind=`block_update`） |
| `chunk_event` | load/refresh → 区块置 `UPDATING` 并清方块表（重新拉到匹配 lifecycle 的快照才 LOADED）；unload → 移除；记录整列区块 `BlockChange`（minY/maxY 用世界范围） |
| `world_state` | 更新 worldToken/dimension/minY/maxY/version/epoch/reliable；worldToken 变化 → 清空模型与历史 |
| `resync_begin/end` | begin：`reliable=false`、清历史/区块版本表、历史基线 = 新版本；end：清历史、基线 = 新版本、恢复 reliable；旧基线 `changesSince` 返回 null → `changesBetween` 为 incomplete |
| 流完整性 | 校验 `seq` 连续、`droppedOutbound` 不变、`epoch` 一致、`reliable=true`；任何破坏 → `reliable=false` 且历史失效，直到新的可靠快照/resync |

- `collisionShapeAt`：区块未 LOADED → null；空气/无碰撞 → null；多盒加方块坐标转世界坐标、不合并；LOADED 区块里未采样的方块返回保守整格立方体（不当作空气）；缺失 shape 的 state → 保守整格。
- `surfacePropertiesAt`：`known=false` 或未采样 → null/UNKNOWN。
- `chunkState`：模型里没有的区块 → `UNLOADED`；load/refresh 后未补齐 → `UPDATING`。
- `changesSince(v)`：resync 中/历史失效/`v` 早于基线或大于当前版本 → null；否则返回 `version > v` 的变更；`changesBetween` 的 `toVersion = 当前 environmentVersion()`，null → incomplete。
- `worldIdentity()`=worldToken、`worldDimension()`=dimension、`minY/maxY` 来自 world_state。

## 2. 验证

- 单元测试（CI build job，全部通过）：快照→LOADED/形状世界坐标/空气 null/表面属性/版本；`block_delta` 版本与邻接递增 + 完整 ChangeRange（3×3×3）；`chunk_event` UPDATING/整列/UNLOADED；seq 跳号 → incomplete 直到 resync；resync 后旧基线仍 incomplete；未知表面 → UNKNOWN。
- 真实客户端探针 `geopath-state-probe`（脚本 `tools/run_geopath_state_probe.sh`，CI run `52045822416`，job `160925383208`）：
  - `GEO_STATE_PROBE_PLAYER x=87.5 y=139.0 z=-34.5 block=87,139,-35`
  - `GEO_STATE_PROBE_SNAPSHOT ... minX=85 minY=130 minZ=-37 sizeX=5 sizeY=11 sizeZ=5 ... loadedBlocks=275`
  - `GEO_STATE_PROBE chunk=LOADED groundY=138 shape=BoxShape surfaceKnown=true environmentVersion=24 chunkVersion=0 lifecycle=0 shapes=10 chunks=1 stateId=9 atFeetMinus1=9 reliable=true world=w-3736870f-... dimension=minecraft:overworld minY=-64 maxY=319`
  - `GEO_STATE_PROBE_OK`、`geopath state probe passed`
- 同 run 其余作业（build、bridge-ipc-experiment、headless-experiment、launcher-vanilla-test、fabric 两个）全绿。

## 3. 修过的真实缺陷（记录）

1. `blocks_snapshot` 的 `minY/maxY` 被 worldInfo 的世界高度范围（-64..319）覆盖，导致适配器所有方块查找偏移；改为只复制 worldToken/dimension（`69e5de3`）。
2. 探针方向尝试计数在每次重试时被重置为 0，永远只试前进方向；已修（`a63599b`）。
3. 快照历史基线：可靠且 epoch 一致的快照现在作为新历史基线（修单元测试暴露的 `complete=false`）。
4. 适配器边界检查允许固定 jar 的 file dependency。

## 4. 链路接入：collector → GoalResolver → PlanOutput → NavigationExecutionController（`570f68e`）

- `GeoPathNavigationSession`：每 tick 从 Bridge `player_state` 构造 GeoPath `PlayerState`；`IncrementalSnapshotCollector` 分片采集（区域由调用方给出）；采集完成且一致后 `GoalResolver.resolve` + `GeoPath3D.planOutput(...)`，仅 `executable()` 时 `controller.start`；执行期每 tick 计算 `RegionVersion.captureForChunks(pathChunkKeys)`、`changesBetween`、`LocalSupportQuery.isSupported`、`coverage.covers`、前方阻挡，交给 `controller.tick`，输出 forward/sideways/yaw/jump。
- 关键点：`ExecutionHandle` 的 RegionVersion 必须 `subset(pathChunkKeys)`，否则 `PathVersionGate` 报 `path chunk missing`（直接传采集器的全区域版本会 STALE）；handle、每 tick live、恢复 resume 三处统一用 `PATH_CHUNK_MARGIN=0.5`（之前 resume 用 0.9、live 用 0.5 会在贴区块边界的路径上触发 `path chunk missing`）；恢复 resume 时若 `subset` 后 `chunkCount != keys.size()` 则 `recovery.invalidate` 重新采集，不用缺 chunk 的 handle 执行；采集期间世界版本移动（`versionStillMatches()` false）时丢弃并重启采集（最多 8 次），不把混合时点数据交给规划；`retry(goal)` 在已采集一致快照上换目标重规划。
- 协议补 `set_look{yaw,pitch}`（`entity.setYRot/setXRot`）；`isFallFlying` 的映射在 `LivingEntity` 而非 `Entity`，mapping 生成器已修正。
- `GeoPathNavProbe`（`--nav` 模式）+ `tools/run_geopath_nav_probe.sh` + CI `geopath-nav-probe`：真实客户端上 13×11×13 区域，从快照里扫描脚下有支撑、脚/头两格为空、距玩家 2–6 格的候选目标（高度 -2..+2，由近到远），失败时 `retry(goal)` 复用已采集快照换目标重规划（不重新采集），控制器输出经 `set_look`/`set_input` 回写客户端，探针先等 20 tick 世界版本稳定，再重新 `request_blocks` 取一份新快照才开始；采集遇到 0 个已加载区块、collector inconsistency、版本持续移动时要求刷新快照（`GEO_NAV_PROBE_REFRESH`），探针每轮排空已缓冲消息只保留最新 `player_state`，检测到 tick 跳号（gap>1）释放输入并 `reset(goal)` 重规划；执行期 FAILED（位移 <0.5）换下一个候选目标，STALE 或已移动后 FAILED 用 `reset(goal)` 重新采集并重规划（最多 4 次）；JUMP 动作窗口 3 tick，0.3.5 提供 `setJumpLaunchWindowTicks` 后可放宽到 6–8；到达判定剩余距离 ≤ 0.6 且位移 ≥ 2 格。
- 规划改为后台线程：`GeoPathNavigationSession` 用 `NavigationCoordinator`（单线程 daemon executor）提交静态规划，每 tick 查 `pending.isDone()`，结果经 `acceptResult(..., 当前区域 RegionVersion, 当前 DynamicRevision)` 与 `PlanScheduleGate.validate` 后才 `controller.start`；`retry/reset/release` 会 `cancelActive()`。新增 `Phase.PLANNING`。动态分支已启用：Agent 从真实玩家读 gravity/stepHeight/jumpVelocity/groundSpeed/groundSlipperiness（其余用原版常量），Bridge `player_state` 新增 motion 字段；`player_state` 缺 motion 或脚下区块未加载 → `motion=null` 走静态规划。`motion!=null` 且快照有 surface properties 时 `coord.submit(..., motion, DynamicAdapter.obstacles(entities, token, dim, tick), tick, tick+20)`（无实体传空 list）；`predictionWindowEnd = sessionTick + Capabilities.limits().maxScheduleLeadTicks()`（600，不是观测有效期；之前用 +20 导致所有边被判超窗）；实体 `validToTick = observedTick + 600`；仅当障碍列表为空且动态 REJECTED 时回退静态规划，障碍非空失败直接报错不忽略实体；执行期 `RunningDynamicMonitor` 与 `RecoverySession.Ports` 未接。
- 本地：桥接/geopath 模块 `javac` 编译通过；`GeoPathNavigationSessionTest` 在合成平地上完成 采集→规划→controller RUNNING（`forward>0`、yaw 有限）；`PlayerStateTest` 旧/新字段用例通过。
- 云端验证（commit `570f68e`，CI run `52049089944` 全绿，`geopath-nav-probe` job `160935955750`）：
  - `GEO_NAV_PROBE_START x=102.500 y=146.000 z=-40.500`，三个方向目标 `UNREACHABLE` 后候选 3（-Z 方向 5 格）成功；
  - `GEO_NAV_PROBE_TICK tick=70 phase=RUNNING ... running 1/8` → `tick=100 ... running 7/8` → `GEO_NAV_PROBE_RESULT ticks=109 moved=4.531 remaining=0.557 phase=RUNNING detail=running 8/8` → `GEO_NAV_PROBE_OK`；
  - 同一 run 的 `geopath-state-probe` 输出新字段：`width=0.6000000238418579 height=1.7999999523162842 onGround=true inWater=false inLava=false flying=false swimming=false passenger=false`。

## 5. 实体观测映射（`BridgeEntityObservations`）

- `entities_snapshot{entityId,type,x,y,z,vx,vy,vz,width,height,alive,finite}` → `EntityObservation`：局部盒 `BoxShape(AABB.of(-w/2,0,-w/2,w/2,h,w/2))`，`position`=脚底，`velocity`=vx,vy,vz，`observedTick`=snapshot.tick，`validToTick=tick+20`；非 finite、dead、宽高非法跳过。
- 运动分类用 `EntityMotionTracker.Config(3,0.08,0.02,0.02,0.12,4.0,3.0)`，`record(entityId,tick,pos,vel)` → `fromClassification`（UNKNOWN 保持 `unknownMotion`，绝不当静止）；缺席实体 `retainOnly(present)` 遗忘；`validToTick=tick+600`（覆盖规划窗口，20 是刷新间隔不是有效期）；UNKNOWN 也保持 600 有效期（否则 unknownMotion 的固定 +20 会在 40 tick 快照间把未知实体从障碍表里丢掉）。
- 实体集合/位置/速度/类型变化时 `DynamicRevision.bump()`；`GeoPathNavigationSession.setEntities(map)` 传入 `GoalContext.withEntities`，并记录 `planDynamicRevision()`。实体映射由 `BridgeEntityObservationsTest` 覆盖；`GeoPathNavProbe` 暂不请求 `request_entities`（避免附近未分类实体让动态规划按 UNKNOWN 拒绝，探针只验证空障碍动态链路）。
- 本地：`BridgeEntityObservationsTest`（映射、修订 bump/不变、缺席遗忘、非 finite/dead 跳过）与既有测试全过。
- 云端（commit `8b065a7`，超平坦探针世界 + RecoverySession 接入，run `52063695982` / `52063700323`）：全部 job 成功；`GEO_NAV_PROBE_START x=-6.500 y=-60.000 z=5.500 goal=-8.500,-60.000,3.500`、`GEO_NAV_PROBE_RESULT ticks=46 moved=2.331 remaining=0.498 phase=RUNNING detail=running 2/2`、`GEO_NAV_PROBE_OK`，日志无 `dynamic planning rejected`（动态时间扩展规划直接成功）。更早（commit `8a82a56`，0.3.5，`setJumpLaunchWindowTicks(6)`，run `52061850966` / `52061857226`）：全部 job 成功（build、geopath-nav-probe、geopath-state-probe、bridge-ipc-experiment、headless、launcher、fabric）。更早（commit `762c365`，GeoPath3D 0.3.4，run `52060355682` / `52060360319`）：`geopath-nav-probe`、`geopath-state-probe` 均成功（JUMP 时序修复后）；`bridge-ipc-experiment` 在一个 run 仍出现既有的 `no blocks_snapshot received` 抖动。更早（commit `3a905a0`，0.3.4，run `52059541306` / `52059546302`）：`geopath-nav-probe`、`geopath-state-probe` 均成功；动态规划产出的 JUMP 动作在真实客户端偶尔来不及触发（`jump did not launch within the jump window`），探针改为短位移失败后换下一个候选目标。更早（commit `f2fe434`，0.3.3，run `52058521607` / `52058528377`）：动态时间扩展规划（空障碍列表，窗口 `sessionTick+600`）真实客户端成功，无静态回退：`GEO_NAV_PROBE_RESULT ticks=181 moved=3.064 remaining=0.573 phase=RUNNING detail=running 4/4`、`GEO_NAV_PROBE_OK`；`geopath-nav-probe` 日志无 `dynamic planning rejected`。更早（commit `213d333`）证据：`geopath-nav-probe`、`geopath-state-probe`、`bridge-ipc-experiment` 等全部成功；真实客户端探针需处理世界加载期的版本抖动：等区域版本稳定 20 tick、重取快照、`reset(goal)` 重规划、版本不可靠时发 `resync` 再取快照。

## 6. RecoverySession.Ports（`BridgeRecoveryPorts`）

- `startSnapshot(minX..maxZ)` 按传入区域新建 `IncrementalSnapshotCollector` 并包成 `SnapshotSession`（collectSlice/isComplete/inconsistency/snapshot/coverage/completedVersion/contentRevision/cancel/范围全部转发）；`chunkStatus()`：`!source.reliableChunkVersions()` → `CHUNK_VERSION_UNRELIABLE`，未完成 → `CHUNK_RELOADING`，coverage 有 UNLOADED → `CHUNK_UNLOADED`，否则 `CHUNK_READY`。
- `liveVersion(minX,minZ,maxX,maxZ)` = `RegionVersion.capture(source, token, dim, ...)`（与 collector 矩形区域 chunk 集合一致）；`changesBetween`/`supportsChangeTracking` 转发 source；`currentDynamicRevision()` = `DynamicRevision.current()`；`dynamicRiskInEnvelope` 按 Phase33 语义（过期→true；UNKNOWN/非有限 errorRate → `conservativeBoundsOver(now, now+40)` 与剩余体积相交；否则取 `[max(now, validFrom), min(now+40, validTo)]`，窗口不覆盖→true）。
- `submitPlan(generation, snapshot, start, goal)`：后台单线程 executor 用不可变 `EnvironmentSnapshot` 建 `SnapshotMotionQuery` + `MinecraftPlayerProfiles.fromState(start, motion, query, hasSurfaceProperties)`，`CompactTemporalActionPlanner.Config(ASTAR, 12000, 60, 5, 0.2, true)`，`plan(start.feet(), goal, startTick, obstacles, startTick+600, cancelSupplier)`；无实体传空 list；`PlanHandle` 返回 `timedPath()`/`dynamicRevision()`，`usable()` = success + `PathValidator` VALID，`cancel()` 置标志并取消 future。worker 不碰 `WorldStateSource`。
- 本地：`BridgeRecoveryPortsTest` 在合成平地走 `beginExecution → invalidate → tick` 到 `readyPath != null`，验证 `timedPath != null`、`dynamicRevision >= 0`、`version/coverage` 非空、`PlanScheduleGate.validate(..., 600)` 通过。
- 探针世界改为超平坦（`level-type=minecraft:flat`、`generate-structures=false`、`spawn-protection=0`），去掉随机地形抖动；此前曾出现 33 个候选目标全部 `NO_PATH`/动态拒绝（run `52063033954`）。
- 已接进 `GeoPathNavigationSession`：controller 进入 STALE/FAILED/PAUSED 时停 controller（PAUSED 先 stop）、`coordinator.cancelActive()`、释放输入并 `recovery.invalidate(...)`；恢复每 tick `recovery.tick(RealState, ports)`，BRAKING/AIRBORNE_RECOVERY 注入输出，`readyPath != null` 时先过 `PlanScheduleGate` 再用 `o.version().subset(pathChunkKeys(...,0.9))` 重建 controller；`isTerminalFailure()` 上报并 FAILED；同一目标只 `beginExecution` 一次，`retry/reset` 重建恢复会话。

## 7. 真实 block_delta 探针（`GeoPathDeltaProbe` + `run_geopath_delta_probe.sh`）

- 专用服务器常驻（`online-mode=false`、`level-seed=12345`、`level-type=minecraft\:flat`、`generate-structures=false`、`spawn-protection=0`、`server-port=25565`、`enforce-secure-profile=false`），客户端 launcher `--server 127.0.0.1:25565` 直连。
- 探针取基线快照后打印 `GEO_DELTA_TARGET x y z`；脚本往服务器 stdin 写 `setblock x y z minecraft:stone`，3 秒后写 `minecraft:air`。
- 探针校验：收到目标 `block_delta` 的 `stateId` 与随后 `request_blocks` 快照同位置一致、`environmentVersion` 递增、被改区块 + 8 邻接 `chunkVersion` 全部递增（3×3=9 个），输出 `GEO_NAV_PROBE_DELTA pos=... env=...`、`GEO_NAV_PROBE_DELTA_VERIFY ...`、`GEO_NAV_PROBE_DELTA_OK`、`GEO_NAV_PROBE_OK`；CI job `geopath-delta-probe` 同时断言 `block_delta` 条数 >0 与 OK。
- 云端（commit `81e6282`，run `52065429283` / `52065434930`）：`geopath-delta-probe` 两个 run 均成功：`GEO_DELTA_TARGET -7 -60 -8`、`GEO_NAV_PROBE_DELTA pos=-7,-60,-8 stateId=4 env=113`、`GEO_NAV_PROBE_DELTA_VERIFY stateMatches=true snapshotState=4 deltaState=4 env=112->113 bumpedChunks=9 ...`、`GEO_NAV_PROBE_DELTA_OK`、`GEO_NAV_PROBE_OK`；同 run 的 nav/state probe 也绿。修复过程：先等客户端连服务器（容忍 socket 超时），再在 options.txt 加 `skipMultiplayerWarning:true` 跳过多人警告界面。
- 云端（commit `87766b8`，PR run `52071453577` 全绿；push run `52071448782` 的 blockchange 场景 B 偶发失败）：`geopath-blockchange-probe` 场景 A `GEO_NAV_PROBE_DELTA_SEEN` → `GATE ok adopted env=2->3` → `ARRIVED ticks=224` → `OK`；场景 B `GATE stale block changed in path corridor at 12,-60,4 affected=[11..13,-61..-59,3..5]` → `RECOVERY INVALIDATED/SNAPSHOT_REFRESH/PLANNING` → `RECOVERED state=RUNNING` → `ARRIVED ticks=348` → `OK`（`1461d1d` 的干净证据）；场景 C（石墙后 0.3s 撤回）`RECOVERY INVALIDATED` → 规划重试 → `ARRIVED ticks=532` → `OK`；`geopath-delta-probe` 新增 `fill` 路径：`GEO_DELTA_FILL_TARGET -1 -61 8 2 -61 11`、`GEO_NAV_PROBE_FILL_VERIFY deltas=2 env=37->52`、`GEO_NAV_PROBE_FILL_OK`。
- 已知偶发：push run 场景 B 出现 `recovery failed: PLAYER_STATE_UNSTABLE player moved during planning`（恢复规划期间玩家仍在滑行，`acceptResult` 判移动 >0.5）随后探针报 `manual takeover / screen open`。处理：Agent 在屏幕打开时恢复原始输入并丢弃排队命令（`ping` 仍应答）、打 `MC_AI_AGENT_SCREEN`；`player_state` 带 `screen` 类名；探针在 `controllable=false` 时先发 `release_input` 并打 `GEO_NAV_PROBE_SCREEN`，进入恢复时也主动释放输入。已观测到的屏幕：`fob`=ReceivingLevelScreen（加载，曾因丢弃 ping 导致 bridge-ipc 失败，已修），`fnh`=DeathScreen（玩家死亡）；根因是超平坦默认预设会刷怪（史莱姆/夜怪），所有探针脚本已加 `difficulty=peaceful`、`spawn-monsters=false`、`spawn-animals=false`、`spawn-npcs=false`；`run_bridge_ipc_experiment.sh` 也改为常驻超平坦服务器 + `--server` 直连，去掉随机地形抖动。GeoPath3D 0.3.6 会把移动中的玩家改为有界重试回 INVALIDATED（待 pin）。
- 导航中破坏场景（`run_geopath_blockchange_probe.sh`，CI job `geopath-blockchange-probe`）：探针进入 RUNNING 后写 ready 文件并暂停 controller tick，脚本据此往服务器 stdin 写 `setblock`，探针收到 `block_delta` 后恢复 tick 开始行走。场景 A 在走廊外（同区块地面）改方块 → `GEO_NAV_PROBE_GATE ok adopted` + ARRIVED；场景 B 在路径前方放墙 → `GATE stale` → `RECOVERY ...` → `RECOVERED` → ARRIVED。

- 云端（commit `4a35b86`，GeoPath3D 0.3.6，run `52074535701` / `52074539877`）：build、`geopath-blockchange-probe`（场景 A/B/C）、`geopath-delta-probe`（含 fill）、`geopath-nav-probe`、`geopath-state-probe` 全部成功；push run 的 `bridge-ipc-experiment` 因随机地形下落 37.8 格后 `no blocks_snapshot received` 偶发失败（PR run 成功，既有地形抖动）。

- 云端（commit `5dd3cb0`，run `52075356859` / `52075364251`）：全部 job 成功（build、geopath-blockchange/nav/state/delta-probe、bridge-ipc-experiment、headless-experiment、launcher-vanilla-test、fabric 两个）；探针世界已关刷怪，bridge-ipc 改用常驻超平坦服务器。

- 执行期动态校验：`GeoPathNavigationSession.execute` 在 controller 有当前动作且存在实体观测时，用 `RunningDynamicMonitor.check(action, actionTick, nowTick, nowTick+600, activeProfile, DynamicAdapter.obstacles(...))`，`verdict.risk()` 直接走 `enterRecovery("dynamic risk: ...")`；恢复的 `submitPlan` 本来就传 `DynamicAdapter.obstacles(entities,...)`（无实体为空 list）。
- 仍缺：容器观测与操作命令（`request_container`/`action_use`/`action_attack`）、阶段 6 程序/交互运行时。
- 已知偶发（commit `a3efd33` 的 PR run `52077713564` 场景 B）：恢复期间玩家移动触发 `player moved while collecting the new snapshot` 二次 INVALIDATED，随后 controller `failed: front blocked`，恢复规划 `no time-expanded path within budget (unsupported=194751 edgeRejected=194751 ...)` 重试耗尽；同提交 push run 通过。

- 背包观测：Bridge 新增 `request_inventory` → `inventory_snapshot{requestId, selectedSlot, slots:[{slot,itemId,count}]}`（Agent 反射 `player.getInventory()`、`inventory.items/selected`、`ItemStack.getItem/getCount/isEmpty`、`BuiltInRegistries.ITEM`）；探针启动时请求并打印 `GEO_NAV_PROBE_INVENTORY`。
- 操作命令已实现：`action_use`（`gameMode.useItemOn` 带 BlockHitResult / `useItem`）、`action_attack`（`level.getEntity` + `gameMode.attack`）；delta probe 末尾用 `give Tester minecraft:stone 1` + `action_use` 对脚下地面右键，等待新位置 `block_delta` 并校验 `GEO_NAV_PROBE_USE_OK`。容器快照也已实现：`request_container{requestId,x?,y?,z?}` → `container_snapshot{requestId,x?,y?,z?,size,slots:[{slot,itemId,count}]}`（反射 `player.containerMenu`、`AbstractContainerMenu.slots`、`Slot.getItem`），探针启动时请求并打印 `GEO_NAV_PROBE_CONTAINER`。

- 云端（commit `ddab40d`，run `52081279721` / `52081285659`）：全部 job 成功；`geopath-delta-probe` 验证真实放置：`GEO_DELTA_USE_TARGET 12 -60 -10`、`GEO_NAV_PROBE_USE_VERIFY placed=true env=5->38`、`GEO_NAV_PROBE_USE_OK`（先 `give Tester minecraft:stone 1`，再 `action_use` 对脚下地面右键，等新位置 `block_delta`）。

- 云端（commit `5e46c85`，GeoPath3D 0.3.7，run `52082121901` / `52082128572`）：build、`bridge-ipc-experiment`、`geopath-nav/state/delta-probe` 成功；`geopath-blockchange-probe` 的 push run 成功，PR run 场景 A 出现 `RECOVERY INVALIDATED recovery: failed: action trajectory deviation=2.988` → ARRIVED ticks=128 → OK（断言要求无 RECOVERY 判失败）。根因是探针 ready-hold 期间没有释放输入：hold 的 22 个客户端 tick 玩家走了 4.06 格，恢复 tick 时 controller 看到的偏差 2.988 > hardDeviation 2.0。已修：进入 hold 时发 `release_input` 并跳过该拍输入（之后收到 `block_delta` 再恢复 `session.tick`）。

- 云端（commit `4c6de7d`，run `52083118644` / `52083124244`）：build、`bridge-ipc-experiment`、`geopath-nav/state/delta-probe` 成功；`geopath-blockchange-probe` 的 PR run 成功（hold 释放输入修复生效，无 deviation 失败），push run 出现 `GATE stale path chunk missing: ChunkKey[x=0, z=0]`（恢复后新 handle 的 path chunk 不在恢复快照的 version 集合里）→ 恢复重试后 FAILED，随后探针按接近判定 `ARRIVED ticks=122 moved=1.92`，但 `moved < 2.0` 导致判失败。

- 云端（commit `710ffa9`，run `52084022649` / `52084027614`）：全部 job 成功（build、geopath-blockchange/nav/state/delta-probe、bridge-ipc-experiment）；三处 `pathChunkKeys` 统一 margin=0.5，恢复 resume 校验 `subset` 后 chunk 数，探针位移判定改为 `remaining <= 0.6 || moved >= 0.8 * 初始距离`。

- 云端（commit `cef43df`，run `52087350983` / `52087358611`）：全部 job 成功；`geopath-nav-probe` 真实客户端日志出现 `GEO_NAV_PROBE_INVENTORY selected=0 items=0`、`GEO_NAV_PROBE_CONTAINER size=46 items=0`（玩家未打开容器时为背包菜单 46 槽）。修复过程：delta 脚本改为等探针 `GEO_NAV_PROBE_DELTA_OK` 后再写 `air`（之前固定 sleep 3 导致验证快照读到已撤回的 air）；探针把 `request_inventory`/`request_container` 放到新快照之后发送，并在 poll 排空路径也记录这两个快照。

- `shape_entry` 新增 `blockId`（Agent 用 `BuiltInRegistries.BLOCK` 的 key 填，`minecraft:stone` 等），适配器缓存 `stateId→blockId` 并提供 `blockId(stateId)`/`blockIdAt(x,y,z)`；delta 探针 `GEO_NAV_PROBE_DELTA_VERIFY` 多打 `blockId=...`；单测 `BridgeWorldStateSourceTest.blockIdsFollowShapeEntries` 通过。
- 交互验证助手（`InteractionVerifier`）：`chooseStand(stands, maxEyeDistance)` 选 `eyeDistance` 最小且 ≤4.5 的站位；`blockChanged`/`itemDelta`（期望格式 `itemId:delta`，如 `minecraft:stone:-1`）/`screenOpened`（全类名或简单类名后缀匹配）/`entityInteracted` 按 `Verification` 校验真实反馈；单测 `InteractionVerifierTest` 通过。runner 失败时返回节点路径（如 `Sequence[2]/Retry[1]`）+ 原因。
- 程序运行时（`GeoPathProgramRunner`）：按 `CompiledProgram.root` 递归执行 Sequence/Move/Wait/LookAt/Stop/Conditional/Loop/NestedLoop/Retry/Fallback/Task/Subtask；Move 调 `Host.moveTo(GoalSpec)`（由导航会话实现，等 ARRIVED）、Wait 调 `Host.waitTicks(n)`、LookAt 调 `Host.lookAt(yaw,pitch)`、条件用 `ConditionEvaluator.evaluate(cond, host.state())`；步数上限按 `CompiledProgram.stepBound()` 只计叶子原语；未知子程序/超界/深度超限返回失败。`ProgramState` 由 Host 提供（脚底位置、速度、onGround、tick、blocks、entityPositions、variables）；循环 `iterationCount` 目前由 Host 维护，runner 不写回。单测 `GeoPathProgramRunnerTest`（Sequence/Conditional/Retry/Fallback/子程序/重试耗尽）通过。

- 云端（commit `30d35f2`，run `52088613729` / `52088620601`）：全部 job 成功（build、geopath-blockchange/nav/state/delta-probe、bridge-ipc-experiment）；本地 `PROGRAM_RUNNER_TEST_OK` 与 `ALL_TESTS_OK`。

- 云端（commit `714cb40`，run `52089567692` / `52089574509`）：全部 job 成功；本地 `PROGRAM_RUNNER_TEST_OK`、`INTERACTION_VERIFIER_TEST_OK`。

- 云端（commit `96b7076`，run `52090602333` / `52090609656`）：全部 job 成功；`geopath-delta-probe` 真实客户端输出 `GEO_NAV_PROBE_DELTA_VERIFY stateMatches=true snapshotState=4 deltaState=4 blockId=minecraft:stone env=2->3 bumpedChunks=9 ...`（`shape_entry.blockId` 生效）。

- 端到端放置探针（`GeoPathPlaceProbe`，`--place`，脚本 `run_geopath_place_probe.sh`，CI job `geopath-place-probe`）：GeoPath3D 0.3.9 起 `planPlace` 站位不再与目标格相交，探针直接用 `eyeDistance` 最小站位。真实客户端证据（commit `e109cd6`，run `52096411438`）：`GEO_PLACE_PROBE_PLAN status=OK stands=8 target=-4,-60,-10` → `STAND feet=-3.025,-60.0,-8.677 yaw=150 pitch=59.61 eye=1.878` → `ARRIVED` → `LOOK_OK` → `INV_BEFORE {minecraft:stone=16}` → `action_use` → `DELTA pos=-4,-60,-10 stateId=5` → `VERIFY blockId=minecraft:stone expected=minecraft:stone blockOk=true` → `INV_DIFF {minecraft:stone=-1}` → `GEO_PLACE_PROBE_OK`。

- 程序运行时 Host 接线（`GeoPathBridgeHost`）：`moveTo` 新建 `GeoPathNavigationSession`（`reset` 语义）并泵桥接消息直到 ARRIVED/FAILED；`waitTicks`/`lookAt` 先 `release_input` 且不推进导航会话，`lookAt` 等 yaw/pitch 到 2° 容差；`state()` 从最新 `player_state` + `blockIdAt` 采样重建 `ProgramState`。`GeoPathProgramProbe --program` + `tools/run_geopath_program_probe.sh` + CI job `geopath-program-probe`：真实客户端 `Move(东 4 格) → Wait(5) → LookAt(90,0) → Move(回起点)`，`GEO_PROGRAM_PROBE_RESULT ok=true note=program complete`、`GEO_PROGRAM_PROBE_OK`。
- 云端（commit `7ade0c0`，run `52098870663` / `52098876990`）：全部 job 成功（含 geopath-place-probe、geopath-program-probe）；place probe 修复：忽略 target 格 stateId 与操作前相同的陈旧 `block_delta`，`GEO_PLACE_PROBE_DELTA pos=6,-60,-3 stateId=5 before=4`、`VERIFY blockOk=true`、`INV_DIFF {minecraft:stone=-1}`、`GEO_PLACE_PROBE_OK`。

- 端到端容器探针（`GeoPathContainerProbe`，`--container`，脚本 `run_geopath_container_probe.sh`，CI job `geopath-container-probe`）：`InteractionPlanner.planContainer(ContainerRequest(chest, x,y,z, "ContainerScreen", 120))` → 选最近站位 → 导航 → `set_look` → `action_use` 对箱子朝玩家一侧的方块面 → 等 `player_state.screen=ContainerScreen` → `request_container`（1.21.1 箱子菜单 63 槽 = 27 箱 + 36 背包）→ `close_screen` → 等 `screen` 清空 → `GEO_CONTAINER_PROBE_OK`。
- 云端（commit `5d74fd9`，run `52103199549`）：全部 job 成功；`geopath-container-probe` 输出 `GEO_CONTAINER_PROBE_TARGET 1 -60 7`、`PLAN status=OK stands=8`、`STAND feet=1.975,-60.0,8.3227 eye=1.134`、`ARRIVED`、`LOOK_OK`、`USE face=south`、`SCREEN class=ContainerScreen`、`VERIFY screenOk=true expected=ContainerScreen`、`SNAPSHOT size=63`、`CLOSED true`、`GEO_CONTAINER_PROBE_OK`。
- 修复过程（commit `9bf28ac`、`5d74fd9`）：`Player.closeContainer()` 是 protected，必须 `getDeclaredMethod` + `setAccessible`（否则 `resolve()` 抛 `NoSuchMethodException` 整个 agent 失效，所有探针 hello 后超时）；`close_screen` 还需调 `Minecraft.setScreen(null)` 才会真正关掉客户端界面；`AbstractContainerScreen` 子类映射统一为 `ContainerScreen` 并让 `close_screen`/`request_container` 在屏幕打开时也放行。
- 端到端实体探针（`GeoPathEntityProbe`，`--entity`，脚本 `run_geopath_entity_probe.sh`，CI job `geopath-entity-probe`）：探针打印玩家坐标 `GEO_ENTITY_PROBE_POS` 与 `GEO_ENTITY_PROBE_READY`，脚本 `summon minecraft:sheep <x+3> <y> <z> {Health:1.0f,NoAI:1b,Silent:1b,PersistenceRequired:1b}`；探针 `request_entities` → `BridgeEntityObservations` → `planEntityInteract(EntityRequest(id, "dead", 120))` → 导航站位 → `set_look` → `action_attack` → 再次 `request_entities` 确认实体消失/`alive=false` → `entityInteracted` 校验 → `GEO_ENTITY_PROBE_OK`。
- 目标实体踩坑（根因）：`ServerLevel.tickNonPassenger` 会丢弃 `spawn-animals=false` 时的 Animal（羊）和 `spawn-npcs=false` 时的 NPC（村民）——所以之前村民/羊召唤后 1 秒内消失（`execute if entity` 变 `Test failed`），本地无玩家在线时区块不 tick 所以看不出来；盔甲架不是 Animal 所以保留，但 `ArmorStand.hurt` 对非创造模式玩家的攻击直接返回 false（打不掉）。实体探针服务端改为 `difficulty=easy` + `spawn-monsters=false` + `spawn-animals=true` + `spawn-npcs=true`，脚本召唤后 `execute if entity` 轮询确认（最多 8 次），探针观测到羊后再隔 400ms 复核一次仍存在才规划。早先 `9e6fb7a`/`70d0d7c` 的“成功”其实是羊被服务端丢弃后被当成 `dead=true` 的误报，`deaf6c0` 起才是真通过。调试期间加的 `handleAddEntity`/`EntityLookup`/`setRemoved`/`addEntity` 等钩子已全部移除，只保留探针本身。
- 召唤时机坑：玩家进世界后几秒内召唤的生物仍会被服务端丢弃（服务端日志 `Summoned new Sheep` 后 1 秒 `Test failed`，客户端同 tick 收到 `ClientboundRemoveEntitiesPacket`）；脚本改为 READY 后等 3 秒再召唤，并在 3 秒后补召唤一次（两次都在同一坐标，探针取任一存在的羊）。第一次 `9e6fb7a` 的"成功"其实是误报：羊被服务端丢弃后被当成 `dead=true`；补召唤后 `entityId=3` 是第二次召唤的羊，攻击后才真正消失。
- 云端（commit `deaf6c0`，run `52134700785` 全 15 个 job 成功，job `161209864267`，GeoPath3D 0.3.9 pin）：`geopath-entity-probe` 真通过：`entity sheep persisted on attempt 1` → `GEO_ENTITY_PROBE_POS 5 -60 -9` → `OBSERVED entityId=2 entities=2` → `PLAN status=OK stands=8` → `STAND feet=7.45,-60,-8.5 yaw=-90 pitch=34.44 eye=1.273 verify=ENTITY_INTERACTED expected=dead` → `ARRIVED` → `LOOK_OK` → `VERIFY entityId=2 dead=true expected=dead verified=true` → `GEO_ENTITY_PROBE_OK`。

- 任务生命周期运行时（`GeoPathTaskSession`，tick 驱动解释器）：状态 `CREATED → RUNNING ⇄ PAUSED → COMPLETED|FAILED|CANCELLED`；`pause()` 立即停止推进并 `host.releaseInput()`，`resume()` 从当前步骤继续，`cancel()` 终止并释放输入，`modify(program, expectedVersion)` 乐观并发（版本不符或已终止返回 false，成功 `version++` 并换新程序从头解释）；Move 为异步（每 tick 调 `host.move(goal, tick)` 返回 RUNNING/ARRIVED/FAILED），Wait 按 tick 计数，LookAt 等朝向收敛（60 tick 超时）；Retry/Fallback/Loop/Conditional/Subroutine 语义与 `GeoPathProgramRunner` 一致，失败带帧路径。单测 `GeoPathTaskSessionTest` 5 项通过（完成、暂停释放输入/恢复、取消、版本冲突与 MODIFY 重跑、Retry+Fallback）。

- 任务生命周期探针（`GeoPathTaskProbe`，`--task`，`GeoPathTaskBridgeHost`，脚本 `run_geopath_task_probe.sh`，CI job `geopath-task-probe`）：真实客户端三场景——A `Move → Wait → LookAt` 中途 PAUSE 10 tick（`movedWhilePaused=0.0`）后 RESUME 到 COMPLETED（`ticks=98`）；B `Move` 8 tick 后 MODIFY：旧版本被拒、`expectedVersion=0` 成功 `version=1` 并改跑 `Wait → LookAt` 到 COMPLETED（`ticks=3`）；C `Move` 10 tick 后 CANCEL，`movedAfterCancel=0.21` 玩家停下。云端（commit `67491b3`，run `52104947833`）：`geopath-task-probe` 成功，`GEO_TASK_PROBE_OK`。

## 8. 尚未做（阶段 5 剩余）

- 已完成（2026-12-28 补全）：
  - 实体动态障碍：WALK 的 `NavigationCoordinator`、SPRINT/SNEAK 的 `TemporalActionPlanner` 都接收 `DynamicAdapter.obstacles(...)`；执行期 `RunningDynamicMonitor` 对当前 action 检查动态风险（`sessionTick + maxScheduleLeadTicks`），风险直接进入 recovery。单测 `modePlanningFeedsEntityObstaclesToTemporalPlanner`、`runningModeActionChecksDynamicMonitor` 覆盖。
  - 后台规划线程：模式规划在提交前拷贝 obstacle 列表并只捕获不可变 `EnvironmentSnapshot`；单测 `backgroundModePlanningReadsOnlyTheImmutableSnapshot` 断言后台线程不读 `WorldStateSource`。`BridgeRecoveryPorts` 也在调用线程构建快照后提交后台规划。
  - `RecoverySession.Ports`：`BridgeRecoveryPorts` 已实现快照收集、live version、change tracking、dynamic revision、`dynamicRiskInEnvelope`、后台 `submitPlan`（含 `TimedPath` 校验），经 `GeoPathNavigationSession.recoveryTick` 实际接线，`BridgeRecoveryPortsTest` 覆盖。
  - 变更账本：mc-ai 的桥接流带 agent 显式 `environmentVersion`/`chunkVersion`/`chunkLifecycleVersion`/`epoch`/`seq`/`droppedOutbound`，因此由 `BridgeWorldStateSource` 维护同契约的有界历史与完整性校验（epoch、seq 连续、丢弃计数、eviction floor；`BridgeWorldStateSourceTest` 覆盖），不直接改用自动编号的 `io.geopath3d.runtime.WorldChangeLog`；语义等价且保留桥接显式版本号。
  - `reliableChunkVersions` 覆盖完整性：Agent 侧 `hookError` 会把 tracker 标为 unreliable，包钩子无法安装（`markHooksFailed`）会永久 `hooksUnavailable` 并让 world_state/snapshot/resync 都报 unreliable；`IncrementalTrackerTest` 覆盖。队列溢出/出站丢弃仍会把 reliable 置 false。
- 仍未做/后续：
  - 真实方块变化（破坏/放置）已由 delta/place 探针验证触发 `block_delta`；无画面进一步（不建 Window/GL/音频）、最小资源、内存基准待阶段 8。
  - `chunkVersion`/`lifecycle` 为 0 的情况（加入后未发生该区块事件）属正常初始值；按 `RegionVersion` 语义无需非零基线。
  - `WorldChangeLog` 若未来出现直接读实时世界的适配器可复用；桥接适配器当前自持等价账本。
  - `PlanningExtension` 扩展点注册与 `api.request()...mode()` facade 简化仍待后续。

## 9. 阶段 8 客户端侧内存长跑（真实原版客户端 + Bridge + GeoPath3D 探针）

- 工具：`tools/run_client_memory_longrun.sh` + CI job `client-memory-longrun`（workflow_dispatch input `longrun=true`、`longrun_minutes` 才跑，matrix `rendered` + `headless` 两个 profile）：专用超平面服务器 + 真实客户端（Xvfb、`--memory 512`、当前 pin 的 GeoPath3D agent），循环跑 nav/task/program 探针（task 每 3 轮、program 每 4 轮），每轮采样客户端进程 `VmRSS`、线程数、`jstat -gc` used 堆与 GC 计数，开头/结尾各强制 GC 一次看 retained heap。`headless` profile 传 `-Dmcai.agent.headless=true`，要求日志出现 `MC_AI_AGENT_RENDER_SKIPPED` 标记（无画面）否则失败。
- 云端数据（run `52142808890`，commit `834b90b`，job `161235937282` success，20 分钟）：**106 轮全部成功**（nav 62、task 22、program 22，0 失败），客户端 tick 24280。
- 内存：RSS 首轮 1137.6 MB → 峰值 1222.9 MB（第 23 轮，软件渲染 MESA 缓冲）→ 稳定在 1195 MB 左右；首 10 轮均值 1141.2 MB、末 10 轮均值 1195.7 MB（+54 MB 后走平）。used 堆 219.6–481.6 MB 波动（512MB 堆上限正常回收）。线程 43–46 稳定。
- retained heap（强制 GC 后）：baseline 244.8 MB → 结束 233.0 MB（-11.6 MB，无泄漏）。
- 结论：Bridge（agent 在客户端 JVM 内）+ GeoPath3D 全链路在真实客户端 20 分钟高强度探针下无泄漏、无线程/GC 堆积；软件渲染 LLVMpipe 的 GL 缓冲是 RSS 主要来源（硬件渲染下应更低）。合计 ~1GB 预算结论：`--memory 512` 下客户端 JVM used 堆 ≤480 MB + metaspace ~96 MB，服务器 JVM 1GB 上限（实际 used ~230-400 MB），引擎 retained ~11 MB——真实硬件渲染客户端整体可控，详细对账待硬件渲染数据。
- 首次长跑（run `52138012529`，commit `3281262`）暴露 Bridge IPC 重连 bug：探针退出后 agent 的旧 writer 线程会把重连的新 socket 误判为已连接，后续探针全部卡死；已修（`closeClient` 按 socket 归属过滤 + 断开时中断 writer + 重连时重发 `world_state`，commit `8d4c3a7`），修复后 106 轮全过。

### 2026-12-28 软件渲染 vs 无画面 20 分钟实测（GeoPath3D 0.4.6，commit `654cd7e`）

- workflow_dispatch run `52309919636`（ref `mc-ai`，`longrun_minutes=20`）两个 matrix job 均 success：
  - `rendered`（Xvfb + Mesa llvmpipe 软渲染）：job `161778390897`，91 轮，88 轮探针 OK（3 轮 `GEO_STATE_PROBE_ERROR path with >=2 waypoints required`，已由后续 recovery 单 waypoint 守卫修复）；RSS 首轮 1114.9 MB → 峰值 1281.8 MB → 末轮 1246.2 MB，首 10 轮均值 1154.5 MB、末 10 轮均值 1245.8 MB；线程 45–49；used 堆 223.5–475.4 MB；强制 GC 后 retained heap 241,223K → 230,594K（-10,629K），Metaspace used 94.2 MB → 96.1 MB。
  - `headless`（agent render-skip，日志 `headless render-skip active: 23 markers`）：job `161778391052`，95 轮，93 轮 OK（2 轮同一单 waypoint recovery 错误，已修）；RSS 首轮 1092.2 MB → 峰值 1160.2 MB → 末轮 1140.5 MB，首 10 轮均值 1108.0 MB、末 10 轮均值 1158.2 MB；线程 40–47；used 堆 224.8–464.5 MB；retained heap 230,178K → 230,813K（+635K，稳定），Metaspace used 93.8 MB → 95.3 MB。
- 对比：render-skip 相对软渲染末 10 轮均值低约 87.6 MB、峰值低约 121.6 MB；客户端 RSS 仍约 1.1–1.28 GB（大头是 JVM 堆上限/元空间/原生库/GL 上下文与窗口系统，渲染帧缓冲只是一部分）。
- 硬件渲染限制：GitHub `ubuntu-latest` runner 没有 GPU，Xvfb 下只能用 Mesa llvmpipe 软渲染，无法在 CI 实测真实 GPU 硬件渲染 RSS；硬件渲染数据仍需 GPU runner 或真实设备补测。合计 ~1GB 预算的缺口需按“客户端 RSS + 服务器 JVM 实际 used”分进程对账，不能只看引擎堆。

## ARRIVED 状态一致性修复与真实客户端验收（2026-12-28）

- 问题：旧 `GeoPathNavProbe` 在玩家距目标 ≤0.6 且高度差 ≤0.5 时自行打印 `ARRIVED` 并退出，即使 `NavigationExecutionController` 仍 `RUNNING`（旧日志：`moved=8.444 remaining=0.556 phase=RUNNING`）；最终成功判定还接受 `moved ≥ 0.8×初始距离` 而未要求终态。
- 修复（commit `2b48113`）：
  - 删除探针基于距离自行宣称到达的分支，只有 `GeoPathNavigationSession.phase() == ARRIVED`（即控制器状态 `ARRIVED`）才进入到达流程；`GEO_NAV_PROBE_OK` 必须通过终态校验。
  - 新增 `NavigationArrivalVerifier`：分别校验 session phase=ARRIVED、controller state=ARRIVED、水平距离 ≤0.6、目标高度差 ≤0.5、`onGround=true`、`LocalSupportQuery.isSupported=true`、移动输入已释放；失败/STALE/手动接管即使位置在容差内也不接受。
  - 到达时显式发 `release_input` 并输出 `GEO_NAV_PROBE_INPUT_RELEASED`；结果行打印 `phase`、`controller`、`onGround`、`inputReleased`、水平/垂直误差。
  - `NavigationArrivalVerifierTest` 先复现旧风险（RUNNING + 0.55 格内被拒），覆盖 FAILED/STALE、输入未释放、水平/高度超差、未着地、无支撑；`GeoPathNavigationSessionTest` 新增手动接管终态断言。
- 真实 Fabric 客户端证据（run `52279256319` job `161675716192`，commit `2b48113`；同 commit 另一 run `52279249629` 也成功）：
  - `GEO_NAV_PROBE_START x=4.500 y=-60.000 z=-2.500 goal=13.500,-60.000,-2.500`
  - 途中路径失效重规划：`GEO_NAV_PROBE_RECOVERY state=INVALIDATED detail=recovery: failed: action WALK exceeded its trajectory by 20 ticks` → `SNAPSHOT_REFRESH` → `PLANNING` → `GEO_NAV_PROBE_RECOVERED state=RUNNING`（后续 `running 1/1`）
  - 最终：`x=13.489 y=-60.000 z=-2.500`、`moved=8.989 remaining=0.011 vertical=0.000 phase=ARRIVED controller=ARRIVED onGround=true inputReleased=true`、`GEO_NAV_PROBE_ARRIVAL_CHECK accepted=true`、`GEO_NAV_PROBE_OK`
- 手动接管真实客户端探针（commit `488bba4`，run `52282513279` job `161686470785`，CI job `geopath-takeover-probe`）：
  - 起点 `x=6.500 y=-60.000 z=1.500`，目标 `15.500,-60.000,1.500`；tick 30 发送 `open_inventory` 打开真实容器界面触发接管
  - `GEO_NAV_PROBE_TAKEOVER_DETECTED ticks=32 phase=FAILED controller=STOPPED inputHeld=false detail=manual takeover / screen open`、`GEO_NAV_PROBE_RESULT ... phase=FAILED controller=STOPPED inputReleased=true`、`GEO_NAV_PROBE_TAKEOVER_NOT_ARRIVED phase=FAILED arrived=false`、`GEO_NAV_TAKEOVER_PROBE_OK`
  - 说明：手动接管调用 `session.release()` → `controller.stop()`，控制器终态为 `STOPPED`（会话 `FAILED`），不是 `ARRIVED`。
- 任务取消真实客户端证据（run `52279919167` job `161677918654`，job `geopath-task-probe` success）：`GEO_TASK_PROBE_PAUSE_OK ticks=98`、`GEO_TASK_PROBE_CANCEL cancelled=true state=CANCELLED movedAfterCancel=0.2766`、`GEO_TASK_PROBE_CANCEL_OK`、`GEO_TASK_PROBE_OK`。
- 仍存在：超时（deadline）场景的独立真实客户端探针未单独建立（由 verifier 拒绝非 ARRIVED 终态保证不会误报成功）；路径失效重规划在 nav 探针中触发并恢复成功属实测，不是合成数据。

## 0.5.0 能力表证据补全（2026-12-28，按 GeoPath3D `docs/0.5.0-CAPABILITY-OPEN-CHECKLIST.md` §2）

- 状态：本 PR（PR #125）当时 **Capabilities 保持 SPRINT/SNEAK UNSUPPORTED，未开 0.5.0**；它修复探针口径与能力门禁并补齐真实客户端证据。随后 GeoPath3D 第二轮复核通过（bootstrap `3a4ff9a`，2.1–2.9 全过、2.10 不阻塞，契约 §18 双方确认已写）并发布 `v0.5.0`；开表后的 0.5.0 pin 验证见下一节。
- 真实客户端证据：commit `6ea173a`，run `52340232591`（push）全 job success，`geopath-mode-probe` job `161882076938`；逐 tick 日志在 job artifacts 的 `probe.out`（`GEO_MODE_PROBE_STEADY_TICK` / `OUTPUT` / `EDGE` / `EDGE_REPLAY`）。
- 根因与修复（2.2/2.4 速度口径）：
  - 旧探针按导航执行统计（`distance/movingTicks` + 导航减速/启动制动），WALK 0.0594 b/t 不是真实稳态速度；改成 raw `set_input{forward=1}`、无规划器、无转向、平坦地面的逐 tick 测量：先 30 tick 稳定、再 40 tick 采样，`dx = (x_i - x_{i-1})/Δtick`，断言相邻 `player_state.tick` 差=1、输入回显恒定（`inputForward=1`、sneak/sprint 与请求一致）、位置单调。
  - 实测稳态：WALK **0.21586 b/t**（引擎/原版约 0.215）；SPRINT **0.28062**，比值 **1.3000**（判据 [1.235,1.365]）；SNEAK **0.06476**，比值 **0.3000**（判据 [0.285,0.315]）；SNEAK+SPRINT 同时置位按 SNEAK **0.06476**，报告 `sneaking=true sprinting=false`；SNEAK bbox 高 **1.5**、eyeHeight **1.27**。探针同时上报 `forwardImpulse` 注入后的有效输入回显（`inputForward/inputSneak/inputSprint`，Agent 在 `player_state` 中新增，均为实际安装到原版 Input 的值；sneak 时按 `attributes.SNEAKING_SPEED` 只缩放一次 0.3）。
- 2.3 跳跃：一次输入后找 `inputJump=true` tick，比较 `dxJump - dxGround`；WALK/SNEAK/SNEAK+SPRINT = 0.0000，SPRINT **0.2000**（判据 ±0.02），`sprintVsWalkJumpDx=0.2648`（含 1.3 基础速度差）。
- 2.5 平台边缘（3x3 stone 平台，y=by+3）：SNEAK 八个方向（E/W/S/N/SE/NW/NE/SW）全程 `onGround=true`、y 不掉、停在边缘，过悬 0.2766–0.2944 格（≤0.3），末 10 tick 位移 0（`lastStep=0`，实际位移速度清零）；注意原版上报的 `deltaMovement` 仍为 sneak 稳态残值 0.0354（位置不再移动），探针同时记录 `reportedDeltaMovement`，不把它误判为移动速度。同平台 WALK/SPRINT 均掉落（`fell=true`，minY=-60）。东向 SNEAK 轨迹重放 `maxPosError=3.74e-09`、`maxVelError=0.0353577`（仅上述边缘残值差），`sneakEdgeBackOff=0` 的累计模拟掉落（minYNoBackOff=-60）。
- 2.6 缝隙：1.50 顶板缝隙 WALK/SPRINT 被挡、SNEAK 通过（sneakEnd 穿过、height=1.5、onGround）；低于 1.50 的缝隙：真实客户端实测 2 层雪地板上表面 y=by+0.125（`floorY=-59.875`），顶板底面 by+1.5，净空 **1.375**，SNEAK 被挡（end x 停在入口）。原版方块碰撞面无法精确构造 1.49（1 层雪无碰撞、地毯无碰撞、实心碰撞高度是粗粒度网格），1.49 精确边界由 GeoPath3D 引擎单测覆盖；本探针明确记录 `exact149Note` 与实测 clearances。
- 2.7 逐 tick 重放对拍：真实客户端 rest-to-rest（起始/结束 onGround、水平速度≈0、输入回显对齐）采集 WALK/SPRINT/SNEAK，构造 `ActionTrajectory.Sample`/`Action`（WALK 不带 mode，SPRINT/SNEAK 带 mode）；`ActionTrajectoryVerifier` 全部 **VALID**，独立 `JumpDynamics.step` 重放最大误差：WALK pos 4.5e-9/vel 1.2e-8、SPRINT pos 1.4e-8/vel 2.0e-8、SNEAK pos 3.7e-9/vel 4.8e-9（容差 1e-6，tick 差=1）；篡改 mode（SPRINT→WALK、SNEAK→WALK、WALK→SPRINT）与 BOGUS mode 全部 **INVALID**。
- 2.8 输出/清零/门禁：`NavigationExecutionController.Output.sprint()/sneak()` 通过真实 bridge 5 参 `set_input` 回写；WALK 动作 param 无 mode、输出无 sprint/sneak；SPRINT 正常执行 `sprintOut/Input=true` 到 ARRIVED；SNEAK 正常执行 `sneakOut/Input=true` 到 ARRIVED；SPRINT 中途 `pause()` → PAUSED 且输入清零；SNEAK 手动接管（failure/STOPPED）输入清零；到达输入清零（`cleared=true`）；单元测试覆盖 TaskSession pause/cancel、动态风险 recovery `releaseInput` 与失败 releasing。
- 2.9 能力门禁：`GeoPath3D.capabilities()` 输出 `supportedModes` 不含 SPRINT/SNEAK/SWIM/CLIMB（`sprintAbsent=true sneakAbsent=true swimAbsent=true climbAbsent=true`）；默认 `GeoPathNavigationSession` 在模式规划前检查 `capabilities().supportedMovementModes()`，未声明时直接 FAILED（detail 含 `not supported by capabilities`），探针实测 `adapterRejectsUndeclaredSprint=true adapterRejectsUndeclaredSneak=true`；探针不再拷贝 Capabilities 手动加模式（旧 `compile()` 覆盖已删除），模式输出/重放均由低层引擎 harness 直接驱动，`facadeModeUsed=false`；SWIM/CLIMB 被 `ActionMotionChecker` 以 IllegalArgumentException 拒绝（`swimRejected=true climbRejected=true`）。
- 2.10：RSS ~1.1–1.28GB、无硬件 GPU、OS 级沙箱与 `PlanningExtension` 注册按既有记录留待后续，不阻塞能力表。



## 0.5.0 开表与 pin 升级（2026-12-28，GeoPath3D v0.5.0）

- GeoPath3D 第二轮复核通过（bootstrap `3a4ff9a`；2.1–2.9 全过、2.10 不阻塞）并发布 `v0.5.0`：`geopath3d-0.5.0.jar` SHA-256 `0b790f7c6b64faa4f5c3ac825770111d0f3df243b4b3c87ddfff5d8ca7ce7b44`（sources SHA-256 `0645fddcc3c85323f92c8087dde4e8b7a9e2256fa3b99a7e4e74d67ec2224bb9`），`Capabilities.supportedMovementModes()` 新增 `SPRINT`/`SNEAK`，`SWIM`/`CLIMB` 仍不支持。
- mc-ai 侧升 pin 0.4.7 → 0.5.0（PR，见下）：CI/README/build.gradle/文档切到 v0.5.0 并校验上述 SHA；`GeoPathNavigationSession` 仍先读 `capabilities().supportedMovementModes()`，默认 session 现在允许已声明的 SPRINT/SNEAK，并对未声明的 SWIM/CLIMB 继续拒绝（`not supported by capabilities (pre-open gate)` 对未声明模式保持有效）。
- 开表后真实验证项：
  - `GeoPath3D.capabilities().supportedMovementModes()` 包含 SPRINT/SNEAK；不含 SWIM/CLIMB（探针 `GEO_MODE_PROBE_CAPABILITY_GATE supportedModes=... sprintDeclared=true sneakDeclared=true swimAbsent=true climbAbsent=true`）。
  - facade `PlannerRequestBuilder.mode(SPRINT|SNEAK)` 构造请求并 `plan` 出有效路径；`mode(SWIM|CLIMB)` 被 builder 以 IllegalArgumentException 拒绝（探针 `GEO_MODE_PROBE_FACADE_MODE` / `FACADE_SUMMARY`）。
  - 适配器默认 session 对 SPRINT/SNEAK 进入 RUNNING，并在模式规划前通过 `api.request()...mode(mode).build()` 校验 facade 模式请求（SWIM/CLIMB 仍被能力门禁拒绝；探针 `GEO_MODE_PROBE_CAPABILITY_GATE_ADAPTER adapterSprintAllowed=true adapterSneakAllowed=true adapterRejectsUndeclaredSwim=true adapterRejectsUndeclaredClimb=true`）。
  - 全部 `geopath-*` 探针（含 `geopath-mode-probe` 的稳态、jump、平台边缘、缝隙、逐 tick 重放、输出清零）全绿；单元测试 36/36（新增 facade mode 验证与 0.5.0 capabilities 断言）。
  - 0.5.0 capabilities 变化后，mode probe 的四模式稳态/重放/输出证据仍与 0.4.7 时一致（探针只依赖引擎 API，不修改引擎）。

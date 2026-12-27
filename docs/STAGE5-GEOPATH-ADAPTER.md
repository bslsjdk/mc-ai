# 阶段 5 起步 · mc-ai-geopath：WorldStateSource 适配器

- 状态：**真实客户端探针通过**（2026-12-27，提交 `a63599b`，CI run `52045822416` 全绿）
- 模块：`mc-ai-geopath`（唯一允许 `import io.geopath3d.*` 的模块；依赖固定 GeoPath3D `0.3.3` jar + Gson + `mc-ai-bridge-protocol`）
- 依赖校验：CI 下载 `geopath3d-0.3.3.jar` 并核对 SHA-256（`9ff67307…b0efd`）；jar 不入库（`libs/` 已 gitignore）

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

## 4. 尚未做（阶段 5 剩余）

- 未接入 `IncrementalSnapshotCollector` → `GoalResolver` → `PlanOutput` → `NavigationExecutionController`（下一块）。
- `EntityObservation`（`EntityMotionTracker` 分类、UNKNOWN、validToTick、DynamicRevision）的映射与每 tick 驱动未做。
- Bridge 的 `player_state` 已补 `width/height/inWater/inLava/flying/swimming/passenger`（`PlayerState` 旧消息按 0.6×1.8 与全 false 兼容）；把这些字段映射到 GeoPath `PlayerState` 并每 tick 驱动尚未做。
- `RecoverySession.Ports`、`WorldChangeLog`、`RegionVersion.captureForChunks` 未接；`reliableChunkVersions` 目前只来自 Agent 的钩子安装+无丢弃判断，覆盖完整性待联调。
- 真实方块变化（破坏/放置）触发 `block_delta` 未验证（等 Action 命令）；物品栏/容器观测、Action 命令与结果验证、无画面进一步（不建 Window/GL/音频）、最小资源、内存基准仍未做。
- `chunkVersion`/`lifecycle` 为 0 的情况（加入后未发生该区块事件）属正常初始值；阶段 5 联调时按 `RegionVersion` 语义确认是否需要非零基线。

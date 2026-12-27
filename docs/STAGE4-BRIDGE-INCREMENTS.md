# 阶段 4 · 增量事件与版本语义设计（待实现）

- 状态：**已实现并通过真实客户端 CI**（2026-12-27，提交 `3463692`，CI run `52037871376`）
- 目标：给阶段 5 的 `WorldStateSource`（`changesBetween`/`changesSince`、`environmentVersion`、`chunkVersion`、`chunkLifecycleVersion`、`reliableChunkVersions`）提供可证明完整的增量数据

## 1. 版本模型（控制侧 / Agent 共享定义）

| 字段 | 语义 | 递增条件 |
|---|---|---|
| `environmentVersion` (long) | 世界内容版本，单调非降 | 任意方块状态变化（含邻接形状受影响）、区块加载/卸载/整包刷新、世界/维度切换、resync 开始 |
| `chunkVersion(x,z)` (long) | 单个区块内容版本 | 区块内方块变化；**邻接形状影响**（栅栏/墙/楼梯/门/活板门等）保守地同时递增该区块及其 8 个邻居 |
| `chunkLifecycleVersion(x,z)` (long) | 区块生命周期版本 | 区块加载/卸载/整包刷新（即使内容相同） |
| `reliableChunkVersions` (bool) | 钩子是否覆盖全部碰撞相关变化 | 仅当方块更新、chunk delta、区块加载/卸载钩子全部安装成功，且自上次 resync 以来无丢弃/缺口时为 true；否则 false |

世界切换/维度切换：`worldToken` 重新生成、所有版本重置为新会话的初值（控制侧旧历史作废）。

## 2. 事件来源（Agent 侧钩子，需真实客户端验证）

- 方块更新：`ClientPacketListener.handleBlockUpdate(ClientboundBlockUpdatePacket)` 入口记录 `packet.getPos()` 到本 tick 待处理集合；tick 末尾用 `level.getBlockState(pos)` 读取真实状态并映射为 `stateId`（未见过则先发 `shape_entry`）。
- 多块更新：`ClientPacketListener.handleChunkDeltaUpdate(ClientboundSectionBlocksUpdatePacket)` 入口记录包内所有位置（逐位置处理，上限与区块大小一致）。
- 区块加载/卸载/整包刷新：`handleLevelChunkWithLight`（加载/刷新）、`handleForgetLevelChunk`（卸载）入口记录 chunk 坐标；tick 末尾发 `chunk_event`。
- 所有钩子只记录参数/坐标，不复制世界；tick 末尾统一发事件，单 tick 上限（如 4096 条）超出则标 `dropped=true` 并停止发增量，等待 resync。

## 3. 协议消息

```
block_delta  {requestId?, seq, tick, worldToken, environmentVersion, chunkVersion, chunkLifecycleVersion,
              pos:[x,y,z], stateId, chunkX, chunkZ, kind:"block_update"|"delta_update"}
chunk_event  {seq, tick, worldToken, environmentVersion, kind:"load"|"unload"|"refresh",
              chunkX, chunkZ, chunkLifecycleVersion, chunkVersion}
world_state  {worldToken, dimension, minY, maxY, environmentVersion, reliableChunkVersions, tick}
resync_begin {epoch, worldToken, environmentVersion, tick}      // 控制侧清空增量历史，complete=false
resync_end   {epoch, worldToken, environmentVersion, tick}
```

- `seq`：状态流单调序号（只对 block_delta/chunk_event/world_state/resync_* 计数），控制侧发现跳号 → 增量流不完整。
- 背压：出站队列满时丢弃并记 `droppedOutbound`，下一个可达消息带 `gap=true`；控制侧收到 gap 或跳号后把后续 `ChangeRange.complete` 置 false，触发 `resync` 或保守 STALE。
- 控制侧有界历史（如 4096 条）：`changesBetween(from)` 若 `from` 早于最早保留版本、或期间有 gap/epoch 变化 → `complete=false`。

## 4. 控制侧（阶段 5 适配器）映射

- `WorldStateSource.changesSince(v)` / `changesBetween(v)` 返回 `ChangeRange(from,to,changes,complete,note)`；`BlockChange` 受影响区域：被改方块 + 8 邻域（保守覆盖邻接形状），或整列区块（由事件 kind 决定）。
- `supportsChangeTracking()` 仅在握手声明并成功安装全部钩子时为 true。
- `reliableChunkVersions()` 直接取 `world_state.reliableChunkVersions`；为 false 时核心走保守失效。
- 实体/玩家事件与方块增量分开发（玩家 `player_state` 每 tick；实体 `entities_snapshot` 按请求）。

## 5. 验收计划（实现后）

- 真实客户端：探针/测试命令触发一次方块变化（如通过 Action 命令破坏一个方块），验证收到 `block_delta`（pos/stateId 与随后 `request_blocks` 一致）、`environmentVersion` 与 `chunkVersion` 递增、邻接区块版本递增。
- 断流/重连：人为断开再重连后 `resync_begin/end`，旧版本 `changesBetween` 返回 `complete=false`。
- 世界/维度切换：`worldToken` 变化、版本重置。
- 仍待阶段 5：`ChangeRange` 与 GeoPath3D `RegionVersion`/`PathVersionGate` 的联合测试。

## 6. 实现与实测结果

实现（`mc-ai-bridge-agent`）：
- `PacketHookTransformer` 在 `ClientPacketListener` 的 `handleBlockUpdate` / `handleChunkBlocksUpdate` / `handleLevelChunkWithLight` / `handleForgetLevelChunk` 入口插入钩子（按映射的 name+descriptor 精确匹配）；钩子只记录 BlockPos/区块坐标，不复制世界。
- `IncrementalTracker`：`environmentVersion`（初始 1）、`epoch`、`seq`、每区块 `chunkVersion`/`chunkLifecycleVersion`；方块变化保守递增该区块 + 8 邻接区块的 `chunkVersion`；`block_delta`/`chunk_event` 带版本、`reliable`、`droppedOutbound`；`resync` 命令回 `resync_begin`/`resync_end` 并递增 epoch/environmentVersion、清空待处理事件与区块版本表；出站丢弃计数变化 → `reliable=false`。
- `blocks_snapshot` 同一次主线程采样里带 `environmentVersion`/`epoch`/`reliable` 和区域内每个区块的 `{chunkX, chunkZ, chunkVersion, chunkLifecycleVersion}`（`chunkVersions` 数组）；每次快照对引用到的 state 重新发 `shape_entry`，避免控制侧后连时缺形状表。
- `world_state` 带 `environmentVersion`/`epoch`/`reliableChunkVersions`/`droppedOutbound`。
- 映射生成器新增 packet handler/packet/ChunkPos 条目，共 100 项。

真实客户端探针（run `52037871376`，提交 `3463692`）：
- 普通模式：`BRIDGE_PROBE_BLOCKS ... environmentVersion=4328 versionedChunks=2`、`BRIDGE_PROBE_RESYNC epoch=3 environmentVersion=4329 reliable=true`、`BRIDGE_PROBE_ENTITIES count=5 hasPlayer=true`、`BRIDGE_PROBE_OK`
- headless 模式：`environmentVersion=25 versionedChunks=1`、resync 后 `environmentVersion=38`、`headless render-skip markers present: 14 lines`、`BRIDGE_PROBE_OK`
- 同 run 其余作业（build、launcher、fabric 两个、headless）全部 success。

## 7. 已知限制 / 待做

- 方块更新钩子只在客户端主线程记录"被改坐标"，tick 末尾读真实状态；**尚未**用真实方块变化（如破坏/放置）验证 `block_delta` 事件（等 Action 命令实现后一起验）。`chunk_event` 在真实加入世界时已有（`versionedChunks`/`environmentVersion` 增长可证）。
- 控制侧 `changesBetween`/`ChangeRange`/`complete` 逻辑、3×3×3 BlockChange 区域、chunk_event 整列区域由阶段 5 `mc-ai-geopath` 适配器实现；Agent 只发原始事件与版本。
- `reliableChunkVersions` 目前只反映"钩子安装 + 无出站丢弃 + 未 resync"；未验证钩子在所有客户端路径（如世界加载中）的覆盖完整性，阶段 5 联调前保守处理。
- 钩子类名/方法按 1.21.1 映射生成；版本升级需重新生成并验证。
- 仍无 Action 命令、物品栏/容器观测、二进制编码、分片采集。

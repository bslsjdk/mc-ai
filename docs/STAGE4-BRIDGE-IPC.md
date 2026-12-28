# 阶段 4 起步 · Bridge 回环 IPC、玩家状态流与输入命令

- 状态：**真实原版客户端联调通过**（2026-12-27）
- 模块：`mc-ai-bridge-protocol`（纯 Java + Gson）、`mc-ai-bridge-agent`（扩展）、`tools/run_bridge_ipc_experiment.sh`
- CI：`Java CI` run `52026114203`（提交 `9139d9e`，含方块区域快照）全绿；`bridge-ipc-experiment` job `160861644511` **success**（此前 IPC 首版为 run `52024499004` / `4125021`）

## 1. 实现内容

### 协议（`mc-ai-bridge-protocol`，协议版本 1.0）
- 帧：UTF-8 换行分隔 JSON（`JsonLines`），单帧上限 1 MiB，超限拒绝。
- 端点文件（`BridgeEndpoint`）：`{port, token, pid, protocolVersion}`，由 Agent 写到 `-Dmcai.agent.endpointFile=<path>`；只绑定 `127.0.0.1`，token 每次启动随机 16 字节十六进制。
- 握手：控制侧发 `{"type":"auth","protocol":"1.0","token":...}`；Agent 校验 token 与协议版本，成功回 `{"type":"hello","protocol":"1.0","agent":"mc-ai-bridge-agent",...}`；不匹配回 `auth_rejected` 并断开。
- 上行：`player_state{tick,x,y,z,vx,vy,vz,yaw,pitch,onGround,controllable,screen,width,height,inWater,inLava,flying,swimming,passenger,gravity,stepHeight,jumpVelocity,groundSpeed,groundSlipperiness,airSpeed,sprintAirSpeed,worldToken,dimension}`（每 tick 一条，来自真实玩家；`controllable = screen == null`；`width/height` 是碰撞箱宽高，`flying` 是鞘翅滑翔 `isFallFlying`；`screen` 是打开中的界面类名，空串表示可控）；屏幕打开时 Agent 恢复原始输入并丢弃排队的 AI 命令（不再只排队，避免注入的 Input 在暂停/加载界面持续前进），并打 `MC_AI_AGENT_SCREEN <class>` 日志；`pong{id}`。旧 Agent 缺新字段时控制侧按 0.6×1.8 站立默认与全 false 读取；motion 字段缺失或脚下区块未加载时为 NaN/缺省，适配器退回静态规划（不伪造 0.6）。motion 字段来自真实玩家：`getGravity`、`maxUpStep`、`getAttributeValue(JUMP_STRENGTH/MOVEMENT_SPEED)`（含 Jump Boost）、`getBlockPosBelowThatAffectsMyMovement` 方块 `getFriction`；airSpeed/sprintAirSpeed 用原版常量 0.02/0.026。
- 下行：`set_input{forward,sideways,jump}`、`set_look{yaw,pitch}`（直接设置真实玩家朝向，供寻路执行器对准路径）、`release_input`、`ping{id}`、`request_inventory{requestId}`。
- 上行：`inventory_snapshot{requestId, selectedSlot, slots:[{slot, itemId, count}]}`（非空槽位，slot 为 `inventory.items` 下标，itemId 形如 `minecraft:stone`）；空背包时 `slots=[]`。
- 操作命令：`action_use{hand, x?, y?, z?, face?, u?, v?}`（带 x/y/z 时对指定方块面调用 `gameMode.useItemOn`，否则 `gameMode.useItem` 对空气使用）、`action_attack{entityId}`（`gameMode.attack`）；结果用 `block_delta`/`inventory_snapshot`/`player_state.screen`/`entities_snapshot` 验证。
- 关闭界面：`close_screen`（`player.closeContainer()` + `Minecraft.setScreen(null)`，关掉箱子/背包等界面并清掉客户端 `screen`）。
- 界面打开期间 `set_input`/`set_look`/`action_*`/`request_blocks` 仍被丢弃，只应答 `ping`，并额外放行 `close_screen` 与 `request_container`（否则开着箱子既读不到容器也关不掉）。`player_state.screen` 对 `AbstractContainerScreen` 子类统一报 `ContainerScreen`（映射 `containerscreen.class`），其他界面报混淆类名（如 `fob`=ReceivingLevelScreen）。
- 容器观测：`request_container{requestId,x?,y?,z?}` → `container_snapshot{requestId,x?,y?,z?,size,slots:[{slot,itemId,count}]}`（读取玩家当前 `containerMenu` 的 `slots`，空槽位省略；未打开容器时返回玩家背包菜单 41 格；`SCREEN_OPENED` 验证用 `player_state.screen` 的界面类名）。
- Agent 的 `processCommands` 每 tick 排空命令队列（上限 256），保证 `set_look`/`set_input` 当 tick 生效；`BridgeClient.poll()` 非阻塞读已缓冲帧；`BridgeClient`（控制侧连接、握手、收发）；`BridgeProbe`（CI 探针：连接 → 握手 → ping/pong → 等 10 个 onGround 的 player_state → 发送前进输入 40 tick → release → 校验水平位移 ≥ 1 格）。

### Agent 侧（`mc-ai-bridge-agent`）
- `BridgeServer`：`ServerSocket(0, 1, loopback)`，单连接；accept 线程 + 每连接读线程 + 写线程全部 daemon；出站队列 `ArrayBlockingQueue(1024)`（满则丢弃并计数），命令队列上限 256。
- `BridgeHooks.onClientTick`：每 tick 采样真实玩家状态并 `player_state` 入队；从命令队列最多取 8 条在客户端主线程执行：
  - `set_input`：替换原版 `Input` 对象（`forwardImpulse`/`leftImpulse`/`up`/`jumping`），保存原输入对象；
  - `release_input`：恢复原输入对象；
  - `ping`：回 `pong`。
- **屏幕打开时命令留在队列里**（不丢弃、不提前应用），`screen == null` 后才处理；避免在加载界面期间把输入吃掉。
- 客户端主线程不做网络等待；所有 socket 读写都在 daemon 线程。

## 2. 实验证据（真实原版 1.21.1，Xvfb + Mesa，离线测试账号）

CI 作业 `bridge-ipc-experiment`（run `52024499004`，job `160856526072`）：
- 启动原版客户端并附加 `-javaagent` + `-Dmcai.agent.endpointFile=...`。
- 探针独立进程连接回环端口，日志：
  - `BRIDGE_PROBE_ENDPOINT port=36537 pid=3186`
  - `BRIDGE_PROBE_HELLO {"type":"hello","protocol":"1.0","agent":"mc-ai-bridge-agent","gameVersion":""}`
  - `BRIDGE_PROBE_PONG`
  - `BRIDGE_PROBE_INPUT_ON tick=69`
  - `BRIDGE_PROBE_INPUT_OFF tick=109`
  - `BRIDGE_PROBE_MOVED dx=0.0000 dy=-1.0000 dz=7.2941 horizontal=7.2941`
  - `BRIDGE_PROBE_OK`、`bridge ipc experiment passed`
- 同 run 其余作业（build、launcher-vanilla-test、bridge-agent-experiment、headless-experiment、fabric 两个）全部 success。
- 失败迭代记录：第一次探针在加载界面打开时（tick 66）发送输入，只移动 0.2 格；修正为 Agent 在 `screen != null` 时暂存命令、探针在 40 tick 窗口内持续发送 `set_input`，之后通过。

## 3. 证明了什么

- 原版客户端 JVM 内的 Agent 能通过回环 TCP + token 认证与独立控制进程通信（协议 1.0 握手）。
- 真实玩家状态以每 tick 一条 `player_state` 流式上报，控制侧可读取（tick/位置/速度/朝向/onGround）。
- 控制侧 `set_input` 经 IPC 生效，玩家实际水平移动 7.29 格；`release_input` 恢复输入。
- 队列有界、网络在 daemon 线程、主线程只做入队/出队。

## 4. 还没做（阶段 4 剩余）

- **没有**区块/方块状态/碰撞形状采集（`ShapeTable`/`ChunkSnapshot`/`BlockDelta`/`ChunkEvent`），没有 `WorldStateSource` 适配数据。
- **没有**实体/物品栏/容器观测；没有 `Action` 命令（破坏/放置/使用/攻击/交互）与结果验证。
- **没有**按请求范围采集、增量合并、背压重同步（`RESYNC_REQUIRED`）；当前是固定每 tick 玩家状态 + 简单丢弃计数。
- 协议目前只有 JSON 文本帧，没有二进制紧凑编码；`player_state` 每 tick 全量一条（小，但有界优化空间）。
- 只在 Linux x64 + Xvfb + Mesa 验证；`gameVersion` 未填（可由启动器传入 `-Dmcai.agent.gameVersion`）。
- 这些是阶段 4 后续工作；完成后才能给 `mc-ai-geopath` 提供 WorldStateSource 数据并进入阶段 5 联调。

## 5. 方块区域快照（`request_blocks` / `blocks_snapshot`）

在回环 IPC 上新增按需区域采样（阶段 4 状态采集的第一块）：

- 控制侧命令：`{"type":"request_blocks","requestId":"...","minX":..,"minY":..,"minZ":..,"maxX":..,"maxY":..,"maxZ":..}`；区域体积上限 **8192 方块**，超限回 `blocks_error`（有界；大范围应分片请求）。
- Agent 在客户端主线程逐块采样（`BlockSampler`）：
  - 区块加载状态：`ClientChunkCache.getChunk(cx, cz, ChunkStatus.FULL, false)`；未加载区块的方块状态为 `-1`，并发 `chunk_state{chunkX,chunkZ,loaded:false}`；未加载区块不当空气。
  - 方块状态：`Level.getBlockState(BlockPos)`；按 `BlockState` 实例身份去重为 `stateId`（表上限 4096）。
  - 新状态首次出现时发 `shape_entry{stateId, air, blockId, boxes:[[minX,minY,minZ,maxX,maxY,maxZ],...], surface:{known, slipperiness, velocityMultiplier, jumpVelocityMultiplier, stepHeight}}`（`blockId` 形如 `minecraft:stone`，来自 `BuiltInRegistries.BLOCK` 的 key，供 `BLOCK_CHANGED` 验证）；`boxes` 为 `BlockState.getCollisionShape(level,pos,CollisionContext.empty()).toAabbs()` 的**方块局部坐标多盒**（不合并外接盒；空碰撞/空气为空数组），接收方加方块坐标得到世界坐标。
  - 表面属性对齐 GeoPath3D `SurfaceProperties`：`slipperiness`=Block.getFriction、`velocityMultiplier`=Block.getSpeedFactor、`jumpVelocityMultiplier`=Block.getJumpFactor、`stepHeight`=0.0（与旧 Fabric 适配器一致）；空气发 known=true 的原版中性值（0.6/1.0/1.0/0.0）；读取异常/非有限值发 `known=false`，不发伪造默认值。
  - 世界信息：世界/维度切换时发 `world_state{worldToken, dimension, minY, maxY, tick}`（worldToken 每世界会话随机生成、切换必变）；`blocks_snapshot` 与 `player_state` 带 worldToken/dimension，`blocks_snapshot` 另带 minY/maxY。
  - 快照：`blocks_snapshot{requestId, minX,minY,minZ, sizeX,sizeY,sizeZ, order:"x-fastest,z,y", unloadedBlocks, loadedBlocks, states:[stateId...]}`；`states` 长度 = 体积，顺序 x 最快、再 z、再 y。
- 真实客户端探针（run `52028750184`，提交 `801131b`，PR #116；早前 `52027516623` 同结果）在玩家周围请求 5×5×5 区域并实测：
  - `BRIDGE_PROBE_BLOCKS entries=4 loadedBlocks=125 solidShapes=3 states=125 worldToken=w-d4cac522-... dimension=minecraft:overworld minY=-64 maxY=319`
  - 即 4 个不同 BlockState、125 块全部来自已加载区块、3 个 state 带非空碰撞盒、数组长度 125，世界身份/维度/高度范围正确。
  - 同次探针移动验证通过（`BRIDGE_PROBE_MOVED ... horizontal=5.7275`，≥1 格阈值）。
  - 稳定性修正：探针曾在加载界面仍打开时就开始 40 tick 输入窗口（只移动 0.2 格）。现在 `player_state` 带 `controllable`，探针等 `onGround && controllable`，并在观察到实际位移后才开始计数 40 tick；`52028750184` 通过。

### 还没做（续）

- **增量**：方块更新事件（`BlockDelta`/`ChunkEvent`，含邻接形状受影响邻居/整列）、版本号、`complete/incomplete` 标记、背压重同步（`RESYNC_REQUIRED`）——当前只有按需快照，没有持续增量流。
- **实体/物品栏/容器观测**：`EntityObservation`（id/type/位置/速度/包围盒/运动模型 UNKNOWN 等）、背包与容器内容。
- **动作执行**：破坏/放置/使用/攻击/交互命令与真实结果验证。
- **表面属性未知语义**：已加 `known` 标记与读取异常处理；模组/流体是否应强制 UNKNOWN 仍需按真实方块判定（目前原版流体读取的是流体方块自身的 Block 属性）。
- **协议**：仍是 JSON 文本帧；`request_blocks` 在主线程一次处理（8192 上限），需要分片/时间片；`chunkVersion`/`chunkLifecycleVersion` 尚未纳入。

## 6. 实体观测快照（`request_entities` / `entities_snapshot`）

- 控制侧命令：`{"type":"request_entities","requestId":"...","radius":32}`；半径 1..64，最多 256 个实体。
- Agent 主线程（`EntitySampler`）：遍历 `ClientLevel.entitiesForRendering()`，跳过 removed/!alive 与半径外实体；读取
  `entityId`、`type`（`BuiltInRegistries.ENTITY_TYPE` 的注册表 key，如 `minecraft:zombie`/`minecraft:player`）、脚底位置
  `x/y/z`、速度 `vx/vy/vz`（方块/tick）、`width`/`height`、`alive`、`finite`；本地玩家不在列表时补入（玩家也是世界实体）。
- 响应：`entities_snapshot{requestId, tick, radius, worldToken, dimension, entities:[{entityId,type,x,y,z,vx,vy,vz,width,height,alive,finite}...]}`。
- **运动模型不在这里判定**：Agent 只给原始观测；`EntityMotionTracker.record` / `EntityObservation.fromClassification` /
  `unknownMotion` / `validToTick` / 误差界 / `DynamicRevision.bump()` 由控制侧（阶段 5 的 `mc-ai-geopath` 适配器）按 GeoPath3D
  语义处理——无法证明的未来加速度上界必须是 UNKNOWN，不能拿历史最大值冒充。
- 真实客户端探针（run `52032793306`，提交 `e8005d9`，PR #117；首测 run `52030418071`）实测：`BRIDGE_PROBE_ENTITIES count=11 hasPlayer=true`，同次
  `BRIDGE_PROBE_BLOCKS entries=7 loadedBlocks=125 solidShapes=6 states=125 ...`、`BRIDGE_PROBE_MOVED ... horizontal=7.2869`。
- 实体消失/卸载：快照对比由控制侧 `tracker.forget/retainOnly` 处理，不伪造"静止在最后位置"；增量实体更新与 `DynamicRevision`
  仍待阶段 5 适配器实现。

## 7. CI 稳定性修正（探针）

- 随机出生点可能正对墙/树，单一前进方向 40 tick 只能移动 0.2 格；探针改为按 前→右→后→左 最多尝试 4 个方向（每个 40 tick），任一方向水平位移 ≥1 格即通过（`BRIDGE_PROBE_ATTEMPT` 记录每次尝试）。
- 旧的无 IPC `forwardTicks` 实验（`bridge-agent-experiment`）有同类竞态且已被 IPC 探针覆盖，已从 CI 作业中移除（脚本 `tools/run_bridge_agent_experiment.sh` 保留供手动使用）；`headless-experiment` 改为用 IPC 探针 + `-Dmcai.agent.headless=true`，并额外校验 `MC_AI_AGENT_RENDER_SKIP_INSTALLED`/`MC_AI_AGENT_RENDER_SKIPPED` 标记。
- 最新 CI：run `52032793306`（PR）/`52032790043`（push），提交 `e8005d9`，全部作业 success；合并 `2ce778b`。

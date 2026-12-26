# 阶段 4 起步 · Bridge 回环 IPC、玩家状态流与输入命令

- 状态：**真实原版客户端联调通过**（2026-12-27）
- 模块：`mc-ai-bridge-protocol`（纯 Java + Gson）、`mc-ai-bridge-agent`（扩展）、`tools/run_bridge_ipc_experiment.sh`
- CI：`Java CI` run `52024499004`（提交 `4125021`）全绿；`bridge-ipc-experiment` job `160856526072` **success**

## 1. 实现内容

### 协议（`mc-ai-bridge-protocol`，协议版本 1.0）
- 帧：UTF-8 换行分隔 JSON（`JsonLines`），单帧上限 1 MiB，超限拒绝。
- 端点文件（`BridgeEndpoint`）：`{port, token, pid, protocolVersion}`，由 Agent 写到 `-Dmcai.agent.endpointFile=<path>`；只绑定 `127.0.0.1`，token 每次启动随机 16 字节十六进制。
- 握手：控制侧发 `{"type":"auth","protocol":"1.0","token":...}`；Agent 校验 token 与协议版本，成功回 `{"type":"hello","protocol":"1.0","agent":"mc-ai-bridge-agent",...}`；不匹配回 `auth_rejected` 并断开。
- 上行：`player_state{tick,x,y,z,vx,vy,vz,yaw,pitch,onGround}`（每 tick 一条，来自真实玩家）；`pong{id}`。
- 下行：`set_input{forward,sideways,jump}`、`release_input`、`ping{id}`。
- `BridgeClient`（控制侧连接、握手、收发）；`BridgeProbe`（CI 探针：连接 → 握手 → ping/pong → 等 10 个 onGround 的 player_state → 发送前进输入 40 tick → release → 校验水平位移 ≥ 1 格）。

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

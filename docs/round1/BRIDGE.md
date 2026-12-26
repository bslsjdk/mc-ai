# 第一轮 · Minecraft Bridge 与原版客户端启动方案（阶段 1）

- 状态：**方案草案 + 实验计划**，Java Agent 路线尚未实测，结论以阶段 3 的真实客户端实验为准
- 原则：直接使用官方原版客户端的登录、联网、世界与游戏逻辑；不重写客户端/协议；不强制模组加载器；不在客户端主线程做重活；Bridge 增量、有界

## 1. 结论（方案选择）

1. **主路线**：JVM 启动参数注入 Java Agent（`-javaagent:mc-ai-bridge-agent.jar`），在类加载期用 ASM 转换原版客户端的目标类，挂接 tick/世界变更/输入钩子，经 loopback IPC 与 mc-ai 控制进程通信。不安装 Fabric/Forge，不改原版 jar 文件。
2. **备选/可选**：现有 `mc-ai-client-fabric` 保留为可选适配器（生命周期层），不删除、不扩成主路径；只有当 Java Agent 在真实实验中出现无法绕过的限制时，才把"带加载器的可选适配器"作为替代方案提交实验证据后再协商。
3. **客户端启动与联网**：mc-ai 启动器负责版本/库/资源下载、完整性校验、Java 管理、认证、启动参数、进程与日志；游戏内登录、服务器连接、区块同步全部由原版客户端自己完成。
4. **无画面/静音**：同样通过 Agent 注入实现，但**必须先做可行性实验**（见 `HEADLESS_RESOURCES.md`），不能只删资源文件就宣称完成。

## 2. Java Agent 方案

### 2.1 进程与制品

- `mc-ai-bridge-agent.jar`：`Premain-Class: io.mcai.bridge.agent.BridgeAgent`，`Can-Redefine-Classes: false`（只在加载期转换，不做 retransform，降低复杂度）。
- 启动参数：`-javaagent:/path/mc-ai-bridge-agent.jar`，参数通过 `-Dmcai.agent.port=0`（0 = 自动选端口）、`-Dmcai.agent.tokenFile=<0600 文件>`、`-Dmcai.agent.mapping=<本地缓存映射表>`、`-Dmcai.agent.mode=normal|headless` 传入；端口与 token 由 launcher 生成并写进权限 0600 的文件，不写命令行明文。
- Agent 依赖：JDK 21 + ASM（打包进 agent jar，约几百 KB）+ `mc-ai-bridge-protocol`；**不依赖** Fabric/Forge/NeoForge、Minecraft 类（编译期不引用）、GeoPath3D。
- Agent 不做规划、不做网络客户端、不复制整个世界；只做"读状态 + 写输入 + 执行交互 + 增量上报"。

### 2.2 类名/方法定位（混淆问题）

- 原版客户端 jar 是混淆的（`net.minecraft.client.Minecraft` 等在 jar 里是短名）。方案：launcher 按版本下载 Mojang 官方 `client_mappings`（version json 的 `downloads.client_mappings`），在本地缓存目录生成**只含钩子目标的紧凑表**（官方名→混淆名、方法名/描述符、字段名），路径通过 `-Dmcai.agent.mapping` 传给 Agent；不在仓库/制品里分发完整映射或客户端 jar。
- 版本校验：映射表带 `gameVersion`/`protocolVersion`/映射哈希；与运行中的客户端版本不一致时 Agent 拒绝启用 Bridge 钩子并明确报错（`BRIDGE_VERSION_MISMATCH`），不静默降级。
- 钩子目标先在阶段 3 实验确认（官方名参考）：
  - `net.minecraft.client.Minecraft`：tick 方法（每 tick 末尾）、构造/启动流程（无画面注入点）、`run`/停止
  - `net.minecraft.client.multiplayer.ClientLevel`：tick、方块更新、区块加载/卸载、实体加入/移除
  - `net.minecraft.client.multiplayer.ClientPacketListener`：区块数据、方块更新、断线
  - `net.minecraft.client.player.LocalPlayer`：位置/速度/朝向/碰撞箱/状态读取
  - `net.minecraft.client.multiplayer.MultiPlayerGameMode`：破坏/放置/交互/使用物品的调用点（或由 Agent 在主线程反射调用）
  - 容器：`AbstractContainerScreen`/`ScreenHandler` 同步后的读取（或 `player.currentScreenHandler`）
- 注入方式：ASM `ClassVisitor` 在目标方法入口/出口插入对 Agent 静态钩子类的调用（`BridgeHooks.onClientTick()` 等）；只注入少量方法，不重写原逻辑。若某目标方法是 final/private/被内联，记录实际失败并换用相邻公开调用点（例如 `ClientLevel.tickEntities`、`ClientPacketListener` 回调），实验后定稿。

### 2.3 钩子职责

- **主线程 tick 钩子**：推进会话 tick；执行主线程命令队列中到期的命令；采样玩家状态；采集本 tick 的变更；入队发送。单次钩子耗时有上限（目标：P99 < 1 ms 量级，阶段 3/4 实测），超限计数并降级（丢弃非关键采样、标记数据不完整）。
- **事件钩子**：区块加载/卸载/整包刷新、方块更新、实体加入/移动/移除、容器打开/关闭/内容同步、断线/世界切换、维度切换。
- **状态表**：`BlockState` 是静态的（碰撞形状/摩擦/速度/跳跃乘子由方块与状态决定），Agent 为每个遇到的 BlockState 生成 `stateId`，首次出现时发送 `ShapeTable` 条目：碰撞盒列表（世界坐标相对方块的局部盒，多盒保留，**不合并**）、`surfaceProperties{friction, speedFactor, jumpFactor}`（读不到/未知则标记 unknown）、液体/固体标志；之后快照/增量只引用 `stateId`。这样碰撞形状不按 tick 重复计算和传输。
- **采样范围**：只采集请求的、有界的区域（默认以玩家为中心 64×64 水平、垂直可配置，最大上限写死）；不扫全图；不复制完整世界；未加载区块明确上报 `UNLOADED`。
- **输入写入**：在主线程钩子里写玩家输入（`forward/sideways/jump/sneak/sprint/yaw/pitch`）；优先直接写原版 `Input`/`KeyboardInput` 字段或替换输入对象，避免模拟系统按键；执行前保存原输入状态，释放时恢复。
- **交互执行**：放置/破坏/使用物品/攻击/与方块或实体交互/开关容器/点击槽位，统一走原版 `MultiPlayerGameMode` 与 `ClientPlayerEntity` 的公开调用路径；每次操作带 `requestId`，返回 `accepted` 后由后续 tick 的真实世界状态验证（方块是否变成预期状态、物品栏是否变化、容器是否打开、实体是否受影响），不把"调用没抛异常"当成功。
- **结果验证**：Agent 上报 `ActionObservation`（目标位置前后 BlockState、玩家位置/速度、物品栏哈希或差异、容器界面状态），mc-ai 任务层判定 `verified`/超时/失败。

### 2.4 线程与安全

- 世界读取、输入写入、交互调用只在客户端主线程（tick 钩子）执行；网络线程上的回调（如断线）只投递到主线程队列。
- Agent 内部线程上限：1 个 IPC 读线程 + 1 个 IPC 写线程 + 1 个看门狗（可选）；全部有生命周期，客户端停止时关闭。
- 队列全部有界：命令队列按请求数上限；状态发送队列按帧数/字节上限；溢出时丢弃可合并的增量并标记 `RESYNC_REQUIRED`，由 mc-ai 重新请求全量范围快照，**绝不阻塞客户端 tick**。
- IPC 只绑定 `127.0.0.1`；握手校验 token（每次启动随机）；拒绝其他连接；不开放到局域网。
- 命令有截止时间（tick 数）；过期命令丢弃并回 `EXPIRED`；任务取消/断线时立即释放所有输入。

## 3. Bridge IPC 协议（草案 v1，待与 `mc-ai-bridge-protocol` 模块定稿）

- 传输：TCP loopback，单连接；帧格式：`magic(4) + protocolVersion(u16) + type(u8) + flags(u8) + length(u32) + payload`；`length` 有上限（例如 8 MiB），超限断开并报错。
- 编码：控制消息 JSON（UTF-8，字段稳定、可演进）；高频数据（区块状态数组、方块增量）用紧凑二进制段；所有消息带 `tick`、`worldToken`、`dimension`。
- 握手：`Hello{protocolMajor, protocolMinor, gameVersion, protocolVersion, worldToken?, dimension?, tick, capabilities}` ↔ `HelloAck{accepted, sessionId, limits}`；版本不兼容直接拒绝并给出原因。
- 上行（Agent → mc-ai）：
  - `ShapeTable{entries:[{stateId, boxes[], surface, flags}]}`
  - `ChunkSnapshot{chunkX, chunkZ, chunkVersion, lifecycleVersion, minY, maxY, palette[], states[]}`（按请求范围分片）
  - `BlockDelta{pos, stateId, chunkVersion, tick}`（同 tick 同位置合并）
  - `ChunkEvent{chunkX, chunkZ, kind: LOAD/UNLOAD/UPDATE, lifecycleVersion, tick}`
  - `PlayerState{tick, feet, velocity, yaw, pitch, box, onGround, inWater, inLava, flying, swimming, passenger, health, food, gameMode}`
  - `EntitySpawn/EntityUpdate/EntityRemove{id, type, box, pos, velocity, tick, observedTick, validToTick, motionQuality: KNOWN/UNKNOWN}`
  - `InventoryDelta` / `ContainerState`
  - `ActionObservation{requestId, kind, target, before, after, tick}`
  - `Error{code, message, tick}`
- 下行（mc-ai → Agent）：
  - `RequestSnapshot{region, tick, requestId}`（带范围与优先级）
  - `SetInput{forward, sideways, jump, sneak, sprint, yaw?, pitch?, expiresTick}`
  - `ReleaseInput{requestId}`
  - `Action{requestId, kind, target{pos, face, blockPos, entityId, slot...}, expiresTick}`
  - `Cancel{requestId}` / `Shutdown`
- 错误码至少：`BRIDGE_VERSION_MISMATCH`、`BRIDGE_NOT_READY`、`WORLD_NOT_JOINED`、`CHUNK_UNLOADED`、`INVALID_ARGUMENT`、`UNSUPPORTED_ACTION`、`EXPIRED`、`RESYNC_REQUIRED`、`INTERNAL_ERROR`。
- 协议版本：`protocolMajor.protocolMinor`；不兼容变更升 major，新增可选字段/消息升 minor；双方在握手校验 major，minor 取较小能力集。

## 4. 原版客户端启动与联网（mc-ai-launcher）

### 4.1 安装与完整性

- 版本清单：`version_manifest_v2.json` → 指定版本 json（默认 1.21.1）；校验 sha1（清单）与 sha256/sha1（文件，按 Mojang 提供字段）。
- 下载项：客户端 jar（`downloads.client`）、libraries（按 OS/arch 规则筛选 artifact 与 natives，解压 natives 到版本目录）、资源索引（assetIndex，约 0.4 MB）与所需资源对象、log4j 配置、Java 运行时（见 4.2）。
- 目录布局：`<root>/versions/<id>/`、`<root>/libraries/`、`<root>/assets/{indexes,objects}/`、`<root>/config/<profile>/`；可配置根目录。
- 完整性检查：逐文件哈希校验；缺失/损坏才重下；不删除原版 jar 内部类。

### 4.2 Java 管理

- 读取版本 json 的 `javaVersion.majorVersion`（1.21.1 为 21）；优先使用系统已安装的 Java 21，其次下载/管理受信任的 Java 运行时（如 Eclipse Temurin JDK/JRE 21，按 OS/arch 选包，校验 sha256，安装到 mc-ai 管理的目录），记录版本/路径/来源哈希。
- 支持多 Java 安装、选择、校验（`java -version` 输出解析）、卸载。

### 4.3 账号认证与联网

- 正版账号：Microsoft OAuth 设备码流程（用户打开链接输入码）→ Xbox Live → XSTS → Minecraft services 登录 → 获取 accessToken/uuid/name；refresh token 存用户配置目录（0600），不写日志、不进仓库；token 过期自动刷新；支持多账号配置。
- 测试/离线：仅用于本地单人/局域网测试（`--accessToken 0 --userType legacy`），明确标记"非正版会话"，不得用于线上多人服务器。
- 服务器连接：启动参数 `--server <host> --port <port>` 或 `--quickPlayMultiplayer <host:port>`（1.21.1 支持 Quick Play，阶段 2 实测确认）；Agent 侧也可通过客户端连接界面/网络处理器 API 连接、断开、重连；连接状态、玩家列表、服务器地址由客户端真实状态上报。
- 客户端管理：配置（profile）保存版本/游戏目录/Java/启动参数/服务器地址/模式；启动、停止（优先 Agent 优雅关闭，其次进程终止）、退出码、日志尾部读取、崩溃识别（崩溃报告头、JVM fatal error、非零退出码）；游戏配置与存档目录管理（列表/备份/恢复）。

### 4.4 启动参数

- classpath = 版本库 + 客户端 jar；主类 `net.minecraft.client.main.Main`；`--username --version <id> --gameDir --assetsDir --assetIndex --uuid --accessToken --userType --versionType`。
- 附加：`-javaagent:...`、`-Dmcai.*`、JVM 内存参数（按 `MEMORY_PLAN.md` 实测后定）；无画面模式参数（阶段 3 实验后定）。
- 默认不开启 Fabric/Forge；用户显式选择可选适配器时才走对应加载器配置。

## 5. 阶段 3 实验矩阵（必须真实运行、附日志/CI 链接）

| 编号 | 实验 | 通过标准 | 失败时记录 |
|---|---|---|---|
| E1 | 原版 1.21.1 启动（Xvfb + Mesa 软件 GL，离线测试账号，单人世界） | 进入标题/世界，日志出现完成加载，能退出 | 完整日志、退出码、环境 |
| E2 | 附加 `-javaagent`，premain 注册转换器并转换 `Minecraft` tick 方法 | 日志出现 agent 标记与 tick 钩子计数 | 类名/方法名/转换异常 |
| E3 | 读玩家坐标/速度/朝向并在主线程回传 | 与客户端日志/位置一致，误差在浮点范围 | 采样失败原因 |
| E4 | 读指定方块状态与碰撞形状（含楼梯/半砖/栅栏/门） | 与已知测试世界一致 | 不一致样例 |
| E5 | 注入前进/跳跃输入并释放 | 玩家位置实际变化，释放后停止 | 是否被原版输入覆盖/拒绝 |
| E6 | 关渲染/关音频注入（分步：关 render tick → 不建 Window → 不初始化 SoundSystem） | 每步客户端能启动、进世界、Tick、联网 | 调用链、崩溃栈、回退方案 |
| E7 | 最小资源集合（分类开关） | 找出真正必需的资源集合，不崩溃 | 缺失文件与崩溃日志 |
| E8 | 内存基准（见 `MEMORY_PLAN.md`） | 记录 PSS/堆/Native/线程/GC | 数据与瓶颈 |

## 6. 与 Fabric 模块的关系

- 保留 `mc-ai-client-fabric`（生命周期/会话/维度/tick + 真实客户端测试），作为**可选适配器**。
- 现有 `RuntimeAdapter` 服务仍由该插件注册；Bridge 协议不依赖 Fabric 类型。
- 不把 Fabric 加入基础启动流程；不把现有 Fabric 模块扩成"所有功能必须经过它"。

## 7. 未验证项（必须如实跟踪）

- premain 能否在客户端类加载前完成所需转换（类加载顺序、引导类加载器、ASM 版本）。
- 混淆映射表能否稳定覆盖 1.21.1 目标类/方法；版本升级的维护成本。
- 原版输入对象结构（`Input`/`KeyboardInput`）在 1.21.1 的实际字段与覆盖方式。
- 交互调用路径（破坏/放置/容器/实体）在主线程的正确调用点与返回值语义。
- 无画面模式是否能省到预算内，还是必须保留 Xvfb/软件 GL。
- 上述全部以阶段 3/4 的真实实验为准，本轮不宣称已通过。

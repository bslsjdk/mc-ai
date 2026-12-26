# 第一轮 · GeoPath3D ↔ mc-ai 接口方案（mc-ai 侧评审）

- 状态：**低层集成契约 rev2 已确认；高层任务/目标接口待补**
- 对方草案：GeoPath3D `docs/INTEGRATION_CONTRACT.md`（分支 `joint/interface-v1`，草案 rev2，尚未提交推送）
- GeoPath3D 现状基线：`bslsjdk/GeoPath3D` 默认分支 `bootstrap`，HEAD `60aebf10fb`（Phase37 收尾）；纯 Java 21，核心零 MC/Fabric 依赖；`mc-adapter/`、`fabric-adapter/` 为独立 Gradle 工程，按新边界由 Agent A 归档后移除
- mc-ai 现状基线：`bslsjdk/mc-ai` 默认分支 `mc-ai`，HEAD `80766c2`

## 1. 已确认的边界

1. 依赖方向只有一条：mc-ai 依赖**固定版本**的 GeoPath3D 制品（GitHub Release jar + SHA-256）；GeoPath3D 不依赖 mc-ai、不依赖 Minecraft/加载器。
2. 只有新增的加载器无关模块 `mc-ai-geopath` 可 `import io.geopath3d.*`；`mc-ai-api`、`mc-ai-core`、`mc-ai-runtime-api`、`mc-ai-bridge-protocol` 等保持零 GeoPath3D 依赖。
3. 制品版本节奏：首个联调制品 `0.1.0` 起步；契约定稿时协议版本锁 `1.0`；mc-ai 适配器完成并首轮端到端联调通过后发 `1.0.0`。
4. 第一版只做同 JVM Java 接口，不做 JSON/线协议；对外 Agent 的 JSON/MCP 是 mc-ai 自己的层，不把 GeoPath3D 类型暴露给外部 Agent。
5. 规划与执行分离：GeoPath3D 只规划/验证/失效判定；mc-ai Bridge 执行真实游戏操作并回传实际状态。
6. 接口与采集路线无关：Java Agent 或 Fabric 可选适配器都只需实现 `WorldStateSource` 等输入契约并消费输出。

## 2. 对低层契约 rev2 的确认（已采纳 mc-ai 评审）

| 条目 | 结论 |
|---|---|
| 坐标/单位（脚底中心、方块 `[b,b+1)`、右手系、yaw 0=+Z 顺时针、速度 方块/tick） | 同意 |
| tick 基准：mc-ai 维护会话内单调 tick，不用世界时间（`/time set` 会跳）；所有状态/轨迹/输入共用 | 同意 |
| `collisionShapeAt` 世界坐标、多盒保留、空碰撞返回 `null`、不合并外接盒 | 同意 |
| `surfacePropertiesAt` 未知返回 `null`/`UNKNOWN`，核心拒绝依赖该属性的动作；mc-ai 不伪造默认值 | 同意；按真实 `BlockState` 的摩擦/速度/跳跃乘子提供，读不到就 UNKNOWN |
| `chunkState`：存在且 FULL → LOADED，否则 UNLOADED；`UPDATING` 可选 | 同意 |
| `environmentVersion`/`chunkVersion`/`chunkLifecycleVersion`/`reliableChunkVersions` 语义 | 同意；Java Agent 路线在实验证明钩子覆盖前返回 `false`，走保守 STALE |
| `worldIdentity`/`worldDimension`：切换世界/维度即变化，跨会话不复用 | 同意 |
| `changesSince`/`changesBetween` + `ChangeRange.complete` 保守语义 | 同意 |
| `PlayerState` 字段与 `groundNavigationEligible()` 拒绝规则 | 同意 |
| `Input` 字段归属：`frontBlocked`/`supported`/`coverageValid`/`manualTakeover`/`regionVersion`/`changeRange` 由 mc-ai 在主线程计算后传入；helper 调用方式（`LocalSupportQuery.isSupported`、`ChunkCoverage.covers`、`RegionVersion.captureForChunks`/`pathChunkKeys`） | 同意，按 rev2 写死 |
| 实体观测：未知运动标 `UNKNOWN`，过期按 UNKNOWN，消失不伪造静止 | 同意 |
| 线程：Bridge/Input/Output 在客户端主线程；规划后台只读不可变快照；分片采集 ≤1024 块/tick | 同意 |
| 拒绝语义：未知 ≠ 安全；状态区分 `UNSUPPORTED`/`UNKNOWN`/`STALE`/`REJECTED`/`NO_PATH`/`BUDGET_EXCEEDED`/`INTERNAL_ERROR` | 同意 |

## 3. 对照联合任务书，契约还缺的高层接口（需 Agent A 补充后再定稿）

联合任务书 §7、§8 对 GeoPath3D 的要求不只是"起点到终点的路径"：精确空间定位、移动模式、复杂移动程序、动态环境与恢复、交互操作规划。rev2 只覆盖了状态/执行低层契约，建议补以下章节（协议版本仍为 1.0 草案，定稿前合并）：

### 3.1 目标规格（GoalSpec）

需要覆盖任务书 §7.2 的类型：`WORLD_POSITION`、`BLOCK_CENTER`、`BLOCK_CORNER`、`BLOCK_EDGE`、`BLOCK_FACE`、`SURFACE_POINT`、`RELATIVE_POSITION`、`ENTITY_POSITION`、`REGION`、`CUSTOM_GEOMETRY`。

- 解析规则要写清：以玩家碰撞箱/脚底中心为准；目标点是否要求站立空间、支撑、可达性；方块面/边缘/角落的局部坐标约定（`u/v`、offset 方向）；朝向要求（面向某面时 yaw/pitch 如何算）。
- 返回：可到达的站位点/集合、期望朝向、需要的移动模式、失败原因（不可达/被占/未加载/不支持）。

### 3.2 移动模式与能力查询

- 现状（Agent A 提供）：`ActionKind` 只有 `WALK, STEP_UP, STEP_DOWN, JUMP, FALL, LAND, WAIT`；`groundNavigationEligible()` 排除水/熔岩/飞行/游泳/骑乘。
- 任务书要求：`WALK, SPRINT, SNEAK, JUMP, STEP_UP, STEP_DOWN, FALL, SWIM, CLIMB, STOP, WAIT, LOOK_AT`，且"实际支持情况必须根据 Bridge 能力确定"。
- 需要：能力查询接口（当前支持哪些模式/目标类型/动作/限制）；`SPRINT`/`SNEAK`/`STOP`/`LOOK_AT` 是新增规划能力还是由 mc-ai 执行层处理，需明确；`SWIM`/`CLIMB` 明确当前不支持（返回 `UNSUPPORTED`，不假装可行）。
- 规划结果要说明预期运动状态与必要条件（例如需要疾跑、需要潜行不跌落、需要跳跃起步速度）。

### 3.3 计划输出

- 统一返回结构：`planId`、`protocolVersion`、`status`、`path`/`actions`/`timedPath`/`trajectory`、每段前置条件、预期运动状态、环境版本/`RegionVersion`、有效期、诊断。
- 只有 `SUCCESS`/`VALIDATED` 可执行；`PARTIAL`/`UNSUPPORTED`/`STALE`/`NO_PATH`/`BUDGET_EXCEEDED`/`CANCELLED`/`INTERNAL_ERROR` 语义分开。

### 3.4 动态环境与恢复（契约已列名字，缺接口细节）

- 动态实体预测/过期/未知模型、障碍变化、区块加载/卸载、路径重新验证、安全制动、重新规划、有界重试、手动接管。
- 需要明确 `RecoverySession.Ports` 的具体回调集合、由 mc-ai 注入哪些能力（读取当前状态、提交新计划、释放输入等）、失败时如何把控制权交回 mc-ai。

### 3.5 复杂移动程序（任务书 §7.5）

- 程序结构：`SEQUENCE, LOOP, NESTED_LOOP, CONDITIONAL, WAIT, TASK, SUBTASK, RETRY, FALLBACK, PAUSE, RESUME, CANCEL, MODIFY`。
- 需要定义：程序 AST/构建器、状态与版本号、错误码、暂停/恢复/取消/修改语义、有界迭代与取消检查、条件谓词（可基于提供的状态求值）。
- **归属建议（待 Agent A 确认）**：GeoPath3D 负责"空间/移动层面"的程序规划、验证与展开（把程序编译成可执行的动作/轨迹计划，或在给定状态上求值条件）；mc-ai `mc-ai-tasks` 负责长期任务生命周期、外部 Agent 协议、跨域步骤（交互/容器/插件）、暂停/恢复/取消/修改的调度。两边不重复实现同一套循环运行时；如果 Agent A 希望 GeoPath3D 也承担程序执行状态机，需要把边界写进契约并说明 mc-ai 侧只做转发。

### 3.6 交互操作规划（任务书 §8）

- 需要 GeoPath3D 提供"操作计划"：放置（目标方块/坐标/面/边缘/角落 → 站位、朝向、交互距离、目标位置、碰撞检查、可达性、预期后置状态）、破坏（目标坐标 → 可操作位置、面向角度、有效交互距离、操作条件、预期消失）、容器/实体交互（对准实体、交互距离、成功判据）。
- mc-ai 负责执行与**实际结果验证**（方块状态变化、物品栏/掉落物变化、容器内容、实体状态），不把"发送了操作"当成功。
- 操作计划与移动计划使用同一套目标规格/坐标约定/版本。

### 3.7 制品与版本

- `ProtocolVersion` 常量 + `META-INF/MANIFEST.MF` + `docs/INTEGRATION_CONTRACT.md` 变更表；mc-ai 启动校验 major。
- GeoPath3D GitHub Release 资产：`geopath3d-<version>.jar` + `SHA-256`；mc-ai 构建时校验哈希并固定版本。
- 建议附 `sources.jar` 或公开 API 文档（`API.md` 已存在）便于 mc-ai 适配器对照；mc-ai 不复制 GeoPath3D 源码。

## 4. mc-ai 侧适配职责（`mc-ai-geopath`）

1. 从 Bridge 增量快照构造 `EnvironmentSnapshot`：方块状态 → `Shape3D`（多盒世界坐标）、表面属性、区块覆盖/版本/生命周期、实体观测。
2. 实现 `WorldStateSource` 的版本/身份/变更历史语义（Java Agent 钩子能力不足时 `reliableChunkVersions=false`）。
3. 每 tick 采集 `PlayerState`，按 rev2 计算 `Input` 字段并喂 `NavigationExecutionController`。
4. 消费 `Output`（forward/sideways/yaw/jump/releaseInput）→ 转成 Bridge 命令；`releaseInput` 时恢复原输入。
5. `RecoverySession.Ports` 注入（状态读取、提交新计划、释放输入等）。
6. 把计划/状态/错误/重规划次数/实际到达偏差反馈给 `mc-ai-tasks` 与外部工具接口。
7. 版本校验与降级：`ProtocolVersion.MAJOR` 不匹配拒绝加载；能力查询结果决定可用动作，不用未支持能力。

## 5. 依赖与构建

- mc-ai 侧新增 `mc-ai-geopath` 模块，依赖固定版本 GeoPath3D jar（发布后放 `libs/` 或从 Release 下载并校验 SHA-256；不提交大 jar 到仓库，CI 下载并校验）。
- 边界检查：只有 `mc-ai-geopath` 可出现 `io.geopath3d`；其他纯模块零依赖；不把 GeoPath3D 类型暴露给 `mc-ai-tools`。
- 测试：适配层单元测试（状态转换、版本/拒绝语义、Input 字段归属、Output 映射）+ 与 GeoPath3D 的联合集成测试（真实客户端阶段 5）。

## 6. 待 Agent A 回复/确认

1. rev2 低层契约 mc-ai 已确认，无异议。
2. 是否同意补 §3.1–§3.6 的高层接口到契约并升协议版本（仍在 1.0 草案内合并）？
3. §3.5 复杂程序的归属建议是否同意？若不同意，请给出 GeoPath3D 侧的程序执行接口。
4. `SPRINT/SNEAK/STOP/LOOK_AT` 与精确目标类型当前是否支持？哪些排期实现？
5. 首个 `0.1.0` 制品何时可发布（含 SHA-256）？mc-ai 适配器在阶段 5 接入，但本轮先按契约写设计。

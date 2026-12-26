# 第一轮 · 系统架构与职责边界（阶段 1）

- 状态：**方案草案**，待与 GeoPath3D（Agent A）互审后定稿
- 基线：`bslsjdk/mc-ai` @ `80766c2`（默认分支 `mc-ai`）
- 目标版本：Minecraft Java Edition 1.21.1（协议 767），Java 21；版本号可配置，不写死在协议里

## 1. 核心定位

mc-ai 是**轻量、可扩展、由外部 AI Agent 驱动的 Minecraft 启动与控制平台**：

- 不内置大语言模型，不内置 Agent，不在 Tick 循环里做模型推理；
- 不重写 Minecraft 客户端，不重写 Minecraft 网络协议客户端；
- 直接启动官方原版客户端，由 Bridge 采集状态、执行操作；
- 空间规划交给独立的纯 Java 引擎 GeoPath3D；
- 所有跨进程/跨模块边界都使用带版本号的结构化协议。

## 2. 系统总览

```
外部 AI Agent（用户/第三方提供，不计入内存预算）
        │  MCP / JSON-RPC / HTTP 工具接口（JSON Schema，协议 v1）
        ▼
┌─────────────────────────── mc-ai 控制进程（预算 128 MB 内含 GeoPath3D）───────────────────────────┐
│ mc-ai-tools        外部 Agent 工具接口：请求 ID、任务 ID、幂等、超时、并发控制、版本协商          │
│ mc-ai-tasks        任务运行时：结构化程序、循环/条件/重试/回退、暂停/恢复/取消/修改、有界迭代      │
│ mc-ai-launcher     版本/资源下载、完整性校验、Java 管理、认证、启动参数、进程管理、日志/崩溃检测   │
│ mc-ai-resources    最小资源模式 + 能力包/资源包（视觉/音频/模型）安装、校验、卸载、恢复             │
│ mc-ai-plugins      插件发现/安装/更新/卸载、依赖与冲突、权限、隔离宿主、错误隔离与回滚              │
│ mc-ai-geopath       GeoPath3D 适配器：状态转换、规划请求、结果/有效性/错误、恢复接线（唯一引用点）  │
│ mc-ai-core / api    插件内核、服务注册、配置、事件总线、有界队列                                    │
└───────────────┬───────────────────────────────────────────────────────────────┬────────────────────┘
                │ Bridge IPC（127.0.0.1，带 token，版本化帧协议，增量/有界）      │ 固定版本 GeoPath3D jar
                ▼                                                               ▼
┌────────────── mc-ai Bridge Agent（-javaagent，客户端 JVM 内）──────────────┐   ┌──────────────────────────┐
│ 字节码注入：tick 钩子、世界/区块/方块/实体变更钩子、输入写入、交互执行      │   │ GeoPath3D（纯 Java）      │
│ 状态表（BlockState→碰撞形状/表面属性，按需增量下发）、主线程命令队列        │   │ 空间建模、碰撞、可达性、   │
│ 无画面/静音注入（实验后确定）                                              │   │ 路径、动态实体、动作、     │
└───────────────────────────────┬───────────────────────────────────────────┘   │ 失效检测、恢复、任务规划   │
                                ▼                                               └──────────────────────────┘
                    Minecraft 原版客户端 JVM（预算 768 MB，含 Native）
                    （官方登录、联网、世界、物理、Tick；渲染/音频尽量关闭）
                                │
                                ▼
                    用户的世界（局域网开放）或多人服务器
```

内存预算、模块名和进程边界都是**设计预算**，不是已测量结果；原版客户端最低稳定内存要按 `MEMORY_PLAN.md` 实测后再定最终分配。

## 3. 两种运行形态（必须区分）

| 形态 | 含义 | 实现 |
|---|---|---|
| 共用客户端 | AI 控制用户当前正在玩的同一个角色 | 用户的客户端进程带 `-javaagent` 启动，或对已启动进程 attach（后续评估）；一个客户端只有一个角色 |
| 独立客户端 | AI 作为世界里的第二个玩家 | 独立客户端进程 + 独立合法账号会话；单人世界由用户"对局域网开放"后加入，多人服务器用正常认证加入 |

不能假设一个客户端会话能凭空产生第二个玩家；多人服务器遵守服务器权限、账号限制、反作弊规则。

## 4. 职责边界

### 4.1 外部 AI Agent（用户提供）

理解自然语言、分析目标、制定高层任务、决定调用哪些工具、根据结果调整目标。mc-ai 只接收结构化机器指令。

### 4.2 mc-ai（Agent B）

启动器、下载器、Java/版本/配置/进程管理、Bridge（Agent + IPC）、状态采集、输入与操作执行、结果验证、GeoPath3D 集成适配、Java 插件系统、MCP/API/工具接口、资源与能力包管理、任务运行时、内存/CPU 优化。

禁止：修改 GeoPath3D 仓库；重写 Minecraft 客户端或协议客户端；内置 LLM/Agent；把 Fabric 或其他加载器作为基础功能强制依赖。

### 4.3 GeoPath3D（Agent A）

纯 Java、零 Minecraft/加载器依赖；空间状态建模、碰撞与可达性、路径搜索与优化、动态实体预测、复杂移动程序规划、路径失效检测、自动恢复与重规划、精确位置/几何操作规划、标准化规划接口。

禁止：改 mc-ai 仓库；加 Fabric/Forge/NeoForge/Quilt 依赖；依赖 Minecraft 官方类/映射/客户端；写启动器/网络客户端；调用游戏 API 执行操作；变成自然语言 Agent。

### 4.4 职责边界上的三个待协商点

1. **复杂程序归属**：任务书 §7.5 把结构化程序（SEQUENCE/LOOP/NESTED_LOOP/CONDITIONAL/…）写在 GeoPath3D 章节，§3 又把"任务执行管理"给 mc-ai。建议：GeoPath3D 负责**移动/空间层面的程序规划与验证**（给定状态输出可执行的动作/轨迹序列，并能对移动程序求值/展开/校验）；mc-ai 的 `mc-ai-tasks` 负责**任务生命周期**（外部程序解析、跨域步骤调度、暂停/恢复/取消/修改、版本、错误码、与交互操作编排），不把外部 Agent 调用放进 Tick。两者用协议区分：GeoPath3D 程序 = 空间/动作程序；mc-ai 任务 = 含交互与外部编排的长期任务。
2. **交互操作规划**：§8 说"GeoPath3D 负责计算空间可达性和操作规划，Bridge 负责执行"。需要 GeoPath3D 提供"操作计划"（目标坐标/方块面/边缘/角落、站位、朝向、交互距离、前置条件、预期后置条件），mc-ai 负责执行与实际状态确认。
3. **移动模式能力**：WALK/STEP_UP/STEP_DOWN/JUMP/FALL/WAIT 已在 GeoPath3D 存在；SPRINT/SNEAK/SWIM/CLIMB/LOOK_AT/STOP 及精确目标类型（BLOCK_CORNER/EDGE/FACE/SURFACE_POINT/RELATIVE/ENTITY_POSITION/REGION/CUSTOM_GEOMETRY）需要 GeoPath3D 明确哪些已支持、哪些待实现，并暴露能力查询。

## 5. mc-ai 模块规划

### 5.1 现有模块（保留）

- `mc-ai-api`：插件契约（`McAiPlugin`、`PluginDescriptor`、`PluginContext`、服务注册）。后续扩展权限、扩展点、生命周期事件，保持零依赖。
- `mc-ai-core`：插件内核、依赖排序、失败回滚、服务注册表。后续加配置、有界事件队列、任务注册、诊断。
- `mc-ai-runtime-api`：加载器无关的生命周期 SPI（状态机/事件/快照/tick）。**不塞世界数据**。
- `mc-ai-client-fabric`：可选 Fabric 适配器，保留现状（生命周期/会话/维度/tick + 测试模式），不扩成主路径。

### 5.2 新增模块（按阶段落地）

| 模块 | 职责 | 依赖约束 |
|---|---|---|
| `mc-ai-bridge-protocol` | Bridge IPC 数据契约与编解码：帧格式、版本、快照/增量、命令/结果、错误码；纯 Java | 零 MC/加载器/GeoPath3D 依赖 |
| `mc-ai-bridge-agent` | `-javaagent` 入口（Premain）、ASM 字节码转换、映射表、tick/事件钩子、状态表、主线程命令队列、loopback IPC 服务、无画面/静音注入 | 只依赖 JDK、ASM、`mc-ai-bridge-protocol`；不依赖 Fabric/GeoPath3D |
| `mc-ai-launcher` | 版本清单/资源下载与完整性校验、Java 运行时管理、认证（设备码流程/测试离线账号）、启动参数、进程启动/停止/监控、日志与崩溃检测、配置与存档管理、服务器地址管理 | 纯 Java + JDK HTTP；不依赖加载器 |
| `mc-ai-resources` | 资源分类、最小模式、能力包/资源包清单、哈希校验、依赖、安装/卸载/恢复 | 纯 Java |
| `mc-ai-geopath` | 唯一 `import io.geopath3d.*` 的模块：实现 `WorldStateSource`、采集 `PlayerState`/`EntityObservation`、提交 `NavigationExecutionController.Input`、消费 Output、RegionVersion 门禁、RecoverySession Ports | 固定版本 GeoPath3D jar；不依赖 MC/加载器 |
| `mc-ai-tasks` | 任务模型与运行时：程序 AST、状态机、迭代上限、取消、暂停/恢复/修改、版本、错误码、结果反馈 | 纯 Java；通过接口调用 Bridge/GeoPath3D |
| `mc-ai-tools` | 外部 Agent 工具层：JSON Schema、MCP（stdio / streamable HTTP）、HTTP JSON-RPC、请求 ID/幂等/超时/并发/权限 | 纯 Java |
| `mc-ai-plugins` | 动态插件发现/安装/更新/卸载、依赖与冲突、权限、隔离宿主（独立进程）、日志、回滚 | 依赖 `mc-ai-api/core` |
| `mc-ai-host` | 进程入口（CLI/守护进程）：装配启动器、Bridge 连接、任务、工具接口、资源、插件；提供状态查询 | 组装层 |

边界规则（写进 `verifyBoundaries`）：

1. `mc-ai-api`、`mc-ai-core`、`mc-ai-runtime-api`、`mc-ai-bridge-protocol`、`mc-ai-tasks`、`mc-ai-resources`、`mc-ai-tools` 零 Minecraft/加载器/GeoPath3D 依赖。
2. 只有 `mc-ai-geopath` 可 import `io.geopath3d.*`。
3. 只有 `mc-ai-bridge-agent` 可引用 Minecraft 客户端类名/映射（编译期不依赖 Minecraft 类，用字符串/映射表；或仅测试期依赖）。
4. `mc-ai-client-fabric` 保持现状边界；不再扩大。
5. `mc-ai-bridge-protocol` 不出现 `net.minecraft`/`net.fabricmc`/`io.geopath3d` 类型；Minecraft 版本差异只体现为数据字段与能力标志。

### 5.3 模块依赖图（目标）

```
mc-ai-api ──▶ mc-ai-core
mc-ai-runtime-api（独立）
mc-ai-bridge-protocol（独立）
mc-ai-bridge-agent ──▶ mc-ai-bridge-protocol
mc-ai-launcher（独立）
mc-ai-resources（独立）
mc-ai-geopath ──▶ GeoPath3D jar（固定版本）
mc-ai-tasks ──▶ mc-ai-bridge-protocol（接口）
mc-ai-tools ──▶ mc-ai-tasks / launcher / resources / plugins（接口）
mc-ai-host ──▶ 全部（组装）
mc-ai-client-fabric ──▶ mc-ai-api/core/runtime-api（可选适配器，保留）
```

## 6. 关键流程

### 6.1 外部 Agent 发起一次任务

1. Agent 调 `submit_task`（或高层 `move_to` 等工具），带 `requestId`/`idempotencyKey`。
2. `mc-ai-tools` 校验 schema、版本、权限、并发；`mc-ai-tasks` 创建任务（taskId + version）。
3. 任务运行时读取当前状态（Bridge 增量快照 + 版本/可靠性），需要空间规划时调用 `mc-ai-geopath`。
4. GeoPath3D 返回计划（路径/动作/tick 轨迹 + 前置条件 + 预期运动状态）。
5. `mc-ai-tasks` 通过版本门禁后，把每 tick 输入交给 Bridge Agent；Agent 在客户端主线程写入输入/调用交互 API。
6. 每 tick 反馈真实玩家状态/世界变化；失效时触发制动/恢复/重新规划（GeoPath3D `RecoverySession`）。
7. 结果用实际游戏状态验证（位置、方块变化、物品栏变化），不是"发了包就算成功"。
8. Agent 可查询状态、暂停/恢复/修改/取消；任务结束返回最终状态、错误码、重规划次数、实际到达位置。

### 6.2 一次 Tick 内的顺序（客户端主线程）

1. Agent 的 tick 钩子运行：推进会话 tick 计数；应用上一 tick 排队的命令（有界、带截止时间）；采集请求范围内状态；把增量放入有界发送队列。
2. 非阻塞写入 IPC socket；队列满则标记"增量流不完整"，由 mc-ai 侧触发重同步，绝不阻塞客户端 tick。
3. mc-ai 控制进程收到增量后更新快照；规划/验证在后台线程只读不可变快照；结果经版本门禁后下发下一条命令。
4. 禁止在客户端主线程做路径搜索、网络等待、大规模数据计算、世界整体复制。

### 6.3 断线/重连/世界切换

- 断线：Bridge 立即上报 session 结束；mc-ai 取消活动任务并释放输入；旧快照作废；重连后新 sessionId/worldIdentity，不复用旧状态。
- 维度切换：worldIdentity/dimension 变化；GeoPath3D 门禁判 STALE；任务按策略暂停或失败，不盲目继续。

## 7. 分阶段路线（按任务书 §11，含本轮）

| 阶段 | 内容 | 验收要点 | 状态 |
|---|---|---|---|
| 0 | 仓库现状审计 | 远端状态、代码、测试、债务报告 | **本轮完成** |
| 1 | 架构与接口协商 | 11 项交付物、双方互审、接口规范定稿 | **本轮进行中** |
| 2 | 最小启动器 | 真实启动原版 1.21.1 客户端（无 Fabric）、安装/Java/配置/日志/退出 | 待评审后开工 |
| 3 | 最小资源与无画面 | 资源分类、最小下载、Java Agent 注入实验、无画面/静音实验、内存基准 | 待 |
| 4 | Bridge 与结构化状态 | 玩家/区块/方块/实体采集、增量更新、操作执行、结果确认；真实客户端测试 | 待 |
| 5 | GeoPath3D 接口与集成 | 状态转换、请求/结果、有效性、动态变化、任务状态、错误、取消恢复、结果验证 | 待 |
| 6 | 复杂动作与任务程序 | 多段移动、连续动作、嵌套循环、条件、精确定位、放置/破坏/容器、动态修改、暂停恢复、异常恢复 | 待 |
| 7 | 插件系统 | 动态加载/安装/更新/权限/隔离；AI 生成插件编译→测试→授权→加载 | 待 |
| 8 | 性能与长期稳定性 | 总内存/CPU/GC/线程/缓存/区块增量/规划耗时/延迟/长稳 | 待 |

## 8. 技术风险与验证办法

| 风险 | 影响 | 验证/缓解 |
|---|---|---|
| Java Agent 无法在不改原版的前提下完成全部注入（类加载顺序、final/private 方法、混淆名） | Bridge 主方案受阻 | 阶段 3 做最小实验：premain 注入 → 转换 `MinecraftClient` → tick 钩子 → 读玩家坐标 → 注入输入；记录具体失败（类/方法/异常），给出 Fabric 可选适配器或启动参数替代方案，再协商 |
| 原版客户端无法真正无画面运行（GLFW/GL/Mesa 依赖） | 无画面模式无法达标 | 分步实验：只关渲染 tick → 不创建 Window → 不初始化 SoundSystem；每步验证客户端能启动、进世界、联网、Tick；失败则记录调用链并改用 Xvfb/软件 GL 作为退路 |
| 删资源导致初始化崩溃 | 最小资源模式不可用 | 以资源索引 + 分类实验确定必需集合，不直接删客户端 JAR 内部类；只通过启动器选择下载；每类资源做开/关对照启动 |
| 1GB 内存目标达不到 | 验收失败 | 先测原版客户端最低稳定内存（-Xmx 扫描 + PSS/NMT），再分配预算；超预算提交实测数据和瓶颈，不伪造 |
| 微软认证流程复杂/需要浏览器 | 无法自动登录 | 设备码流程 + 本地回调；测试用离线账号只用于单人/局域网测试，不用于线上服务器；不把凭据写进仓库/日志 |
| GeoPath3D 能力缺口（移动模式、精确目标、复杂程序、动态实体） | 导航验收不达标 | 阶段 1 接口协商时列能力矩阵；Agent A 在 GeoPath3D 侧补；mc-ai 只适配不重写 |
| 混淆/版本变化导致映射失效 | Agent 升级即坏 | 映射表随版本生成并校验版本号；版本不匹配明确报错，不静默降级 |
| 插件安全（ClassLoader 不是沙箱） | 恶意/AI 插件风险 | 权限模型 + 不可信插件独立进程 + 编译/测试/授权流程 + 审计日志 |
| 手机/CI 环境差异（proot、无 GPU、内存限制） | 测试结果不能代表真实环境 | 明确区分单元/集成/真实客户端测试；记录测试环境；云端 CI 用 Xvfb + 软件 GL，手机只跑轻量单元测试 |
| 任务书要求与现有 GeoPath3D 契约不一致 | 返工 | 以本轮接口文档和双方评审记录为准，协议版本变更留痕 |

## 9. 本轮不做的事

- 不做大规模重构、不删除 Fabric 模块、不修改 GeoPath3D 仓库。
- 不在本轮实现启动器/Bridge/插件动态加载（阶段 2 起按评审结果推进）。
- 不把未验证的注入/无画面结论写成"已完成"；所有实验结论必须附日志/CI 链接。

# 阶段 3/4 起步 · Java Agent Bridge 注入实验

- 状态：**真实原版客户端实验通过**（2026-12-27）
- 模块：`mc-ai-bridge-agent`（Premain Agent + ASM 9.7.1，只依赖 ASM；不依赖 Fabric/Minecraft 类/GeoPath3D）
- 分支：`stage3/headless-experiment`（提交 `09ad322`，基于已合并的 `stage3/bridge-agent-experiment` / PR #112）
- CI：`Java CI` run `52021057997`（`e6d1f0c`，PR #113 合并前最后一次）全绿；首次通过为 run `52020025957`（`09ad322`）

## 1. 做了什么

1. **Agent 入口**：`Premain-Class: io.mcai.bridge.agent.BridgeAgent`；通过 `-javaagent:<jar>` 附加到原版客户端 JVM，启动时读取 `-Dmcai.agent.mapping=<properties>` 并注册 `ClassFileTransformer`。
2. **映射驱动**：`tools/fetch_client_mappings.py` 按版本从 Mojang 下载官方 `client_mappings`（校验 SHA-1）；`tools/gen_agent_mapping.py` 生成紧凑映射表（23 项：Minecraft 类/tick 方法/player 字段、LocalPlayer input 字段、Input 类及字段、Entity 位置/速度/朝向/onGround、Vec3 字段）。Agent 源码与字节码都不含 `net.minecraft` 等游戏类型引用（`verifyBoundaries` 检查通过）。
3. **字节码注入**：在映射出的客户端 `tick()` 方法入口插入 `BridgeHooks.onClientTick(this)` 调用（ASM `ClassWriter.COMPUTE_MAXS`，不修改原有逻辑；失败只记录 `MC_AI_AGENT_TRANSFORM_ERROR`，不崩溃）。
4. **钩子行为**：
   - 每个客户端 tick 计数（`MC_AI_AGENT_TICK`，每 20 tick 采样一次）。
   - 通过映射字段/方法读取真实玩家状态：脚底坐标、速度（`getDeltaMovement`）、yaw/pitch、onGround。
   - 可选输入注入（`-Dmcai.agent.forwardTicks=N`）：首次拿到玩家时保存原 `input` 对象，替换为新的原版 `Input` 实例（`forwardImpulse=1.0`，`leftImpulse=0.0`，`up=true`），N tick 后恢复原 `input`；记录 `MC_AI_AGENT_INPUT_ON/OFF` 与位移。
   - 钩子内所有异常被捕获并限次记录（`MC_AI_AGENT_HOOK_ERROR`），不向游戏线程抛出。

## 2. 实验证据（真实原版 1.21.1 客户端，Xvfb + Mesa）

CI 作业 `bridge-agent-experiment`（脚本 `tools/run_bridge_agent_experiment.sh`）：

- 安装原版 1.21.1 + 官方 server jar 生成单人世界，离线测试账号 `Tester`，`--quickPlaySingleplayer world`。
- 启动参数附加 `-javaagent:mc-ai-bridge-agent-0.1.0-SNAPSHOT.jar`、`-Dmcai.agent.mapping=...`、`-Dmcai.agent.forwardTicks=40`、`-Dmcai.agent.logEvery=20`。
- 日志实测（job `160828963152`）：
  - `MC_AI_AGENT_PREMAIN target=fgo.t mapping=.../agent-mapping.properties`
  - `MC_AI_AGENT_TRANSFORMED fgo.t`
  - `MC_AI_AGENT_RESOLVED client=fgo player=geb input=gdz`
  - `MC_AI_AGENT_INPUT_ON tick=54 pos=95.5000,142.0000,-36.5000`
  - `MC_AI_AGENT_INPUT_OFF tick=94 pos=95.5000,140.2315,-28.8522 moved=0.0000,-1.7685,7.6478`
  - `MC_AI_AGENT_TICK tick=60 pos=... vel=0.0000,-0.0784,0.1104 yaw=0.00 pitch=0.00 onGround=true`
- 断言：premain/transform/resolve 标记存在；input on/off 存在；水平位移 ≥ 1 格（实测 7.65 格）；至少 2 个带玩家的 tick 采样；无 agent 错误标记；停止后无崩溃报告。结果 `bridge agent experiment passed`。

## 3. 这个实验证明了什么

- Java Agent 可以在**不改原版 jar、不装 Fabric/Forge** 的前提下附加到原版 1.21.1 客户端，并在类加载期成功转换映射出的客户端 tick 方法。
- 钩子在客户端主线程运行，能读到真实玩家状态（位置/速度/朝向/onGround）。
- 通过替换原版 `Input` 对象注入前进输入，玩家实际移动（40 tick 水平 7.65 格），并在结束后恢复原输入对象。
- 映射表生成 + 版本校验链路可复现（CI 每次从官方映射重新生成，不把 Mojang 映射文件提交进仓库）。

## 4. 这个实验没有证明什么（未做，按后续阶段）

- **没有**实现完整 Bridge IPC 协议（loopback 连接、握手、快照/增量、命令队列、有界队列、背压）；当前只有日志标记。
- **没有**区块/方块/碰撞形状/实体/容器/物品栏采集，也**没有**破坏/放置/交互执行与结果验证。
- **没有**无画面/静音注入实验（E6）、最小资源集合（E7）、内存基准（E8）。
- 输入注入只是阶段 3 的可行性验证，不是最终输入 API（最终需要按 tick 下发、到期释放、手动接管检测等）。
- 映射只针对 1.21.1；版本升级需重新生成映射并重新验证。当前实验只验证了 Linux x64 + Xvfb + Mesa 软件 GL。
- 实验日志显示客户端进入世界后从 y=142 落到 y=140.23（正常落地），不是崩溃。

## 5. 下一步

1. 阶段 3 余项：无画面/静音注入实验（分步）、最小资源分类与下载、内存基线测量（`docs/round1/HEADLESS_RESOURCES.md`、`MEMORY_PLAN.md`）。
2. 阶段 4：按 `docs/round1/BRIDGE.md` 实现 `mc-ai-bridge-protocol`（loopback IPC、版本握手、有界队列）+ Agent 状态采集（玩家/区块/方块形状表/实体/物品栏/容器）与操作执行、结果验证；在真实客户端做集成测试。
3. 之后进入阶段 5：`mc-ai-geopath` 适配（GeoPath3D 固定版本 `0.3.0`，见 `docs/GEOPATH3D_DEPENDENCY.md`）。

## 6. 无画面实验（E6 第一步：跳过 Render 段）

- 实现：`RenderSkipTransformer` 只在 `-Dmcai.agent.headless=true` 时注册；在映射出的 `runTick(boolean)`（`fgo.c`）里、tick 段结束之后、`"Render"` profiler 段之前插入检查：`BridgeHooks.skipRender()` 为 true 时 `POP; RETURN`（ASM `COMPUTE_FRAMES` + 使用被转换类加载器的 `getCommonSuperClass`）。`skipRender()` 计数并每 60 次打印 `MC_AI_AGENT_RENDER_SKIPPED count=N`，每次 sleep 2ms 避免无帧率限制时空转。
- 关键修正 1：**世界加入前不跳过渲染**。第一次实现无条件跳过 Render 段，真实客户端日志停在 `Reloading ResourceManager: vanilla`、`player=null`（1.21.1 的资源重载/Quick Play 完成回调由渲染路径驱动）。改为 `onClientTick` 首次读到玩家后才把 `renderSkipActive` 置 true；启动/加载阶段照常渲染，进入世界后跳过 Render 段。
- 关键修正 2：**加载界面关闭且落地后才注入输入/跳过渲染**。第二次 CI 出现 `player != null` 但加载界面仍开着，40 tick 输入只移动 0.2 格。改为 `screenField == null && onGround` 且连续 5 个合格 tick 后才开始输入；`renderSkipActive` 也只在 `screen == null` 时置 true。修正后 run `52021057997` 通过。
- CI 作业 `headless-experiment`（run `52020025957`，job `160842259159`）实测：
  - `MC_AI_AGENT_RENDER_SKIP_INSTALLED fgo.c`
  - `MC_AI_AGENT_RENDER_SKIPPED count=60`、`count=120` …（确认 Render 段被跳过）
  - 玩家进入世界，输入注入 40 tick：`moved dx=0.0000 dy=-1.0000 dz=7.8023 horizontal=7.8023`
  - `agent experiment checks passed`、`bridge agent experiment passed`，无崩溃报告
- 这一步证明了什么：进入世界后跳过客户端 `runTick` 的整个 Render 段，tick/网络/世界/玩家逻辑与输入注入仍然工作。
- 这一步没有证明什么：没有跳过 Window/GLFW/GL 初始化，没有禁用纹理上传/着色器/声音设备初始化（启动阶段仍然完整渲染与初始化音频）；没有测内存收益；只在 Linux x64 + Xvfb + Mesa 软件 GL 验证。窗口/GL 不创建、资源不下载属于后续步骤（需先证明客户端在无 GL 下仍能完成资源重载/Quick Play）。

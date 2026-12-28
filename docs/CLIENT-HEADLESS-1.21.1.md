# 客户端无画面模式（1.21.1）现状与资源实测

日期：2026-12-28 · 范围：Agent B（mc-ai-bridge-agent / 真实客户端 / 无画面）
结论先行：当前无画面模式是**声明式降级方案**——保留 Xvfb 隐藏/离屏窗口与 GL 初始化，
在 `Minecraft.runTick(boolean)` 的 `Render` 段前由 `RenderSkipTransformer` 提前返回，
世界加载完成后跳过整段游戏画面渲染；**不是真正去掉 GL/窗口的无头客户端**。逻辑 tick、
物理/碰撞、实体、网络同步、交互、状态采样与输入回显保持原版客户端执行。
注意：Agent 侧已支持 `-Dmcai.agent.headless=true` 的 render-skip，但 launcher 侧（Agent A 范围）
目前仍需脚本/CI 显式传该 JVM 属性；“默认无画面、图像模式可选”的默认化需 A 在 launcher
启动参数/配置层落地（B 不修改 launcher），本轮先交付证据与 B 侧机制。

## 1. 实现机制（现状代码）

- `mc-ai-bridge-agent` 在 `-Dmcai.agent.headless=true` 时注册 `RenderSkipTransformer`：
  目标为 mapping 里的 `minecraft.class` + `minecraft.runTick`（1.21.1 为 `runTick(boolean)`），
  找到 profiler 字符串常量 `"Render"` 后插入 `BridgeHooks.skipRender()` 检查；为 true 则
  `POP` 掉 profiler 字符串后 `RETURN`，跳过 Render 段及其后的 `sound` 等段。
- `BridgeHooks.skipRender()` 仅在 `headless && renderSkipActive` 时返回 true；
  `renderSkipActive` 在世界已加入且当前没有打开的界面（`screen == null`）的客户端 tick 中置位。
  这样保留启动/资源重载/quick-play 阶段的渲染路径（1.21.1 的资源重载完成依赖 render 路径），
  避免世界加载卡死。
- 与 launcher 协作：Agent 侧已支持 `-Dmcai.agent.headless=true`；launcher 默认无画面与
  `--rendered`/`--headless false` 图像模式由 Agent A 落地（其分支 `p1/platform` `4019a89`）。
  B 侧 `tools/run_client_memory_longrun.sh`（rendered 模式）与 `tools/run_bridge_ipc_experiment.sh`
  （非 headless 路径）已加入 `--rendered` 能力探测：launcher `--help` 含 `--rendered` 时显式传，
  旧 launcher 未支持时自动不传，避免 rendered 基线被新默认无画面吞掉。
- 无画面仍通过 launcher 启动**真实原版客户端**，在 `xvfb-run` + Mesa llvmpipe 软件 GL 下运行；
  未删除任何必需文件、未改游戏逻辑、未关闭客户端。可选图像渲染模式（不传 headless / 不设该
  属性）保持原样，可用于截图/视觉输入。
- 输入注入、状态采样、区块/方块 tracker、实体/容器/交互探针在 headless 下走同一套
  Bridge 代码路径；2026-12-28 的 `headless-experiment` 与 20 分钟长跑（rendered vs headless）
  均验证世界加入、移动、导航、容器/实体探针可运行（详见交接与 Stage 8 文档）。

## 2. 依赖与当前无法去掉的部分（诚实降级记录）

1. **GL/窗口上下文**：1.21.1 客户端在 `Minecraft` 构造/启动阶段创建 GLFW 窗口与 OpenGL 上下文
   （`com.mojang.blaze3d`），并在资源重载、字体/纹理/模型加载阶段依赖 GL 调用；不修改
   Minecraft 内部 renderer/资源管线就无法只靠 agent 跳过 GL 初始化。当前仍由 Xvfb 提供虚拟
   display + Mesa llvmpipe 软件渲染；没有真实 GPU 的 CI runner 只能测该路径。
2. **音频**：当前通过 `options.txt` 把 `soundCategory_master` 设为 0.0、`narrator:0` 降低
   OpenAL 输出，但未卸载/跳过 OpenAL 原生库初始化；需要版本级音频设备替换/禁用才会完全省掉。
3. **纹理/模型/粒子**：世界加入前仍需资源加载；render-skip 仅跳过世界加入后的逐帧绘制，
   因此纹理/模型显存和部分初始化开销仍在。
4. **`Render` 之后的逻辑**：1.21.1 的 `runTick` 中 Render 段之后的 `sound`/`mouse`/`frame` 等
   主要是渲染与窗口/声音更新；跳过它们不影响已验证的 Bridge 状态与移动/交互探针，但如果
   未来依赖 `sound`/`frame` 中的副作用的版本需要重新核对（1.21.1 现有证据未发现）。
5. 以上均**不是真正无头**；在文档和对外能力声明中必须标为“无画面默认（render-skip 降级）”，
   不得宣称“去掉 GL/窗口”。

## 3. 资源实测口径与数据

CI job `headless-experiment` 的脚本 `tools/run_bridge_ipc_experiment.sh` 现在会额外输出
`RESOURCE_METRICS`：启动耗时（从启动到 endpoint 就绪，含 launcher 安装外的启动段）、
launcher 进程与客户端 JVM 进程分开的启动前/峰值/结束 RSS 与探针期间 CPU 增量（`/proc/<pid>`）。
外部 probe 进程不计入客户端 RSS；桥接 Agent 在客户端 JVM 内（计入客户端 RSS）。

已有 20 分钟长跑基线（Stage 8，run `52309919636`，commit `654cd7e`，Mesa llvmpipe，512MB 堆）：
- rendered：RSS 首 1114.9 MB → 峰值 1281.8 MB → 末 1246.2 MB；首/末 10 轮均值 1154.5/1245.8 MB；
  retained heap 241,223K → 230,594K（无泄漏）。
- headless（render-skip）：RSS 首 1092.2 MB → 峰值 1160.2 MB → 末 1140.5 MB；首/末 10 轮均值
  1108.0/1158.2 MB；retained heap 230,178K → 230,813K（稳定）。
- 说明：上述是 20 分钟多轮探针长跑（含多次规划/交互）；headless 相对软渲染末 10 轮均值低约
  87.6 MB、峰值低约 121.6 MB；客户端整体 RSS 仍约 1.1–1.28 GB，低于硬件 GPU 的预算缺口
  仍是后续优化方向，不阻塞能力开发（管理员口径）。
- 本轮单次真实客户端实测（run `52365000154`，commit `2fa87cb`，headless job `161967409831` success）：
  - `RESOURCE_METRICS headless=1 startupMs=2018 clientRssBeforeMiB=124.3 clientRssPeakMiB=1066.2
    clientRssAfterMiB=1066.3 clientCpuDeltaMs=40080 launcherRssBeforeMiB=2.1 launcherRssPeakMiB=2.1
    launcherRssAfterMiB=2.1 launcherCpuDeltaMs=0`、`headless render-skip markers present: 25 lines`、
    `BRIDGE_PROBE_OK`。
  - 后续修正（run `52367711506`，commit `b911125`，headless job `161976085833` success）：
    `RESOURCE_METRICS headless=1 startupMs=1147 clientRssBeforeMiB=200.3 clientRssPeakMiB=1080.7
    clientRssAfterMiB=1080.6 clientCpuDeltaMs=25960 launcherRssBeforeMiB=73.4 launcherRssPeakMiB=73.4
    launcherRssAfterMiB=72.4 launcherCpuDeltaMs=10`、`headless render-skip markers present: 23 lines`、
    `BRIDGE_PROBE_OK`；脚本现在按 `io.mcai.launcher.Main` 识别 launcher JVM 与 supervisor。
    （首轮 run `52365000154` 的 `launcherPid` 实际是 `xvfb-run` supervisor 2.1 MB，已不再是口径。）
  - 外部 probe 进程 RSS 已另行在长跑中不混入客户端；agent 在客户端 JVM 内计入客户端 RSS。
    `startupMs` 是 endpoint 就绪时间（含 agent premain/快速进入服务器前的启动段），不是完整首帧；
    客户端 RSS 在探针周期内 200→峰值 1080.7 MB，探针期间客户端 JVM CPU 25.96 s（多线程/软渲染
    包含资源与渲染线程）；launcher JVM 73.4 MB RSS / CPU 10 ms。

## 3.1 音频初始化跳过实验（headless 深化）

- 依据 1.21.1 官方 mappings 定位 `net.minecraft.client.sounds.SoundEngine.loadLibrary()` 与
  `com.mojang.blaze3d.audio.Library.init(String,boolean)`：世界加入前 `SoundEngine.reload()`
  会调用 `loadLibrary()`，后者调用 OpenAL `Library.init` 打开设备/上下文。
- 本轮新增 `MethodSkipTransformer`：headless 时把 `SoundEngine.loadLibrary()`（`()V`）替换为
  立即 `RETURN`；客户端仍构造 `SoundEngine`/`SoundManager`，但不会调用 OpenAL 初始化，
  SoundEngine 保持未加载（原版在音频启动失败时已有 loaded=false 的降级路径）。安装日志：
  `MC_AI_AGENT_SOUND_SKIP_INSTALLED`（mapping 缺键时 `MC_AI_AGENT_SOUND_SKIP_SKIPPED`）。
- 这是**音频降级实验**：不声称真正无头；是否可保持全部逻辑/交互以真实客户端探针与 headless CI
  结果为准（若 1.21.1 回归失败则回退/改为可选项）。26.3 的 `SoundEngine.loadLibrary` 映射键
  已在 26.3 generator 覆盖中验证存在，但 26.3 真实客户端未验证，不提前宣称生效。
- 实测（run `52375026748`，commit `385e74c`，headless job `162001488429` success）：client log
  出现 `MC_AI_AGENT_SOUND_SKIP_INSTALLED gvc.j`、`MC_AI_AGENT_RENDER_SKIP_INSTALLED fgo.c`、
  `MC_AI_AGENT_RESOLVED`、`BRIDGE_PROBE_OK`、`headless render-skip markers present: 18 lines`；
  不再出现 OpenAL `Failed to open OpenAL device` 错误。资源：`startupMs=2017
  clientRssBeforeMiB=134.6 clientRssPeakMiB=1088.3 clientRssAfterMiB=1094.6 clientCpuDeltaMs=38420
  launcherRss...73.5/72.2MB`。与未跳过音频的 headless 单次（run `52367711506`：startup 1147ms、
  peak 1080.7MB、CPU 25.96s）相比**未观察到 RSS 降低**（CI 无音频设备，原本 OpenAL 初始化就失败；
  跳过只避免失败初始化开销/错误日志；CPU/启动波动噪声）；真实音频设备上的收益未测，不能宣称
  省内存。
- 纹理/模型/字体、GL 上下文与窗口仍在初始化（render-skip 只跳绘制）；要完全去掉需更深层
  资源/渲染器替换，仍记为降级方案。

## 4. 后续方向（按版本实测，不套用单一版本）

- 继续降低：只加载逻辑所需的资源（资源包/字体/纹理按需）、在确认不影响世界加载的前提下
  把 render-skip 提前到更早的资源重载阶段、尝试禁用 OpenAL 初始化。
- 真正无头（1.21.1 需深度替换 renderer/窗口管理层，超出当前 agent 注入边界）：评估 Fabric
  客户端侧 renderer 禁用/mixin 方案 vs 代理 GL 空实现；在拿到硬件 GPU/真实设备后补齐
  GPU 与 hardware-rendering RSS 数据。
- 版本差异：26.x 的窗口/GPU 初始化改为 `com.mojang.renderpearl`/`GpuSurface`，`Minecraft` 有
  `renderFrame(boolean)` 与新 `runTick` 结构；26.3 的无画面需单独验证，见
  `docs/CLIENT-VERSION-26.3-PREP.md`，不得直接沿用 1.21.1 的 render-skip 结论。

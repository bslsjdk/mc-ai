# 真正无窗口/无 GL 无头可行性研究（1.21.1 / 26.x，2026-12-29）

结论：**当前 agent 侧无法在不重写 launcher/Minecraft 启动路径的前提下移除窗口/GL 上下文**；现有 `-Dmcai.agent.headless=true` 是“跳渲染合成/音频库初始化”的声明式降级，不是真无头。最小可行路线仍是 Xvfb（1.21.1）或 SDL offscreen + Mesa EGL（26.x）+ agent 跳渲染；真无头需要 launcher 侧新后端/字节码替换，风险高，列为后续独立实验。

## 1. 1.21.1 启动/硬依赖证据
- launcher `CommandBuilder` 的 headless 只追加 `-Dmcai.agent.headless=true`（`mc-ai-launcher/src/main/java/io/mcai/launcher/CommandBuilder.java:93-100`），不改客户端窗口/GL 初始化；脚本 `run_bridge_ipc_experiment.sh`/`run_geopath_*` 仍包 `xvfb-run` + `LIBGL_ALWAYS_SOFTWARE=1` + Mesa GL。
- 1.21.1 映射：`com.mojang.blaze3d.platform.Window -> fam`、`net.minecraft.client.Minecraft -> fgo`、`com.mojang.blaze3d.systems.RenderSystem`。
- `javap -c fam`（Window 构造）实测调用链：
  `GLFW.glfwGetPrimaryMonitor` → `glfwDefaultWindowHints` → `glfwWindowHint` → **`glfwCreateWindow`** → **`glfwMakeContextCurrent`** → **`GL.createCapabilities`** → `RenderSystem.maxSupportedTextureSize` → 窗口/输入回调注册。
  这些在 `new Window(...)` 内同步执行；无可用 display/GL 时直接失败，之后才轮到 agent 的 `Minecraft.runTick` render-skip。
- `Minecraft.<init>(GameConfig)` 创建 `Window` 字段并构造 `GameRenderer`/`LevelRenderer`/资源管理器/字体/纹理/模型/实体渲染器/粒子等；`runTick` 的 Render 调用被 `RenderSkipTransformer` 跳过，但构造期 `Window` 与 GL 资源初始化已发生。
- 现有 headless 指标（1.21.1，之前 A/B）：跳音频/跳 Render 合成 RSS 约 1.07–1.09GiB，与未跳音频差异在噪声内；rendered 长跑均值约高 170–200MiB；大头是 JVM/GL/窗口/纹理/模型/字体/区块资源，不是单个 particle tick。

## 2. 26.x 评估
- launcher 支持 SDL offscreen + dummy audio（`SDL_VIDEODRIVER=offscreen`/`SDL_AUDIODRIVER=dummy`，longrun 已透传；launcher 文档记录 26.3/26.4.1 join under SDL offscreen + Mesa EGL）。
- 仍存在 offscreen 窗口对象和 Mesa GL/EGL 上下文；客户端渲染器/资源初始化仍跑；`run_geopath_state_probe.sh` 已输出同口径 `RESOURCE_METRICS`（startup/RSS/CPU），待 A CI 采集 26.3/26.4.1 数据。
- 进一步去窗口需改 SDL/EGL 创建路径（launcher 侧）并确保 Minecraft 初始化不依赖显示表面；当前无安全开关。

## 3. 可跳过/延迟候选与风险
1) **音效**：已做（`SoundEngine.loadLibrary` no-arg void 跳过，headless 默认）。
2) **渲染合成**：已做（`Minecraft.runTick` Render 前缀跳过）；`ParticleEngine.tick` 默认跳；`LevelRenderer.tick/allChanged` 拆分 opt-in 默认关（历史同时跳导致 1.21.1 join player=null，需真机 join/ops 回归后才可测）。
3) **字体/纹理/模型**：`FontManager.reload/prepare`、`TextureManager.reload/preload`、`ModelManager.reload/loadBlockModels/loadBlockStates` 均返回 `CompletableFuture`，不是 no-arg void；需要 future-aware 注入（返回已完成 empty/placeholder 并保证 apply/relaunch 不 NPE），会破坏屏幕构造/资源集依赖（容器/附魔/铁砧 GUI），风险高，本轮不做默认。
4) **窗口/GL 初始化**：`Window` 构造硬依赖 GLFW/GL；`RenderSystem`/`GameRenderer`/`LevelRenderer` 与资源加载假设 GL 可用。要真无 GL 需替换 Window/GL 后端或使 Minecraft 构造不创建 Window（大量字段/状态/输入依赖），超出 agent 模块可安全改动范围；不可行，不建议硬做。
5) **26.x**：可继续用 SDL offscreen/dummy audio；进一步去表面需 launcher 实验，默认不做。

## 4. 降级方案/下一步
- 保持默认：1.21.1 Xvfb + Mesa、26.x SDL offscreen/dummy audio + agent headless render-skip；不宣称“真无头”。
- 下一步可做且可回退：A 用 visual-skip 矩阵（particles-only/tick-only/allChanged-only/tick+particles）在 1.21.1 各跑多轮 + 旧 place/ops 回归；任何破坏 join 的模式保持默认关；26.3/26.4.1 用 `RESOURCE_METRICS` 采同口径数据。
- 更长期的 future-aware 资源加载跳过单独开实验分支，先证明 GUI/容器/附魔/铁砧构造不依赖被跳资源，再谈收益；无数据不宣称省内存。

# 无画面/资源优化研究（1.21.1 / 26.3，2026-12-29）

## 1. 已做机制（声明式降级，不是真无头）
- launcher 默认 headless（`--rendered` 可选）；1.21.1 agent：
  - `RenderSkipTransformer`：在 `Minecraft.runTick` 的 Render 调用前提前返回（保留 tick/逻辑/网络）；
  - `MethodSkipTransformer`：headless 时把 `SoundEngine.loadLibrary()` 替换为立即 RETURN，跳过 OpenAL 初始化；
  - 窗口/GL 上下文仍创建（Xvfb/Mesa 软件 GL）；纹理/字体/模型/粒子/实体渲染器仍初始化。
- 26.3：真实客户端 headless 走同一 render-skip（`MC_AI_AGENT_RENDER_SKIP_INSTALLED`/`RENDER_SKIPPED` 真机 grep 通过），
  但 26.3 仍同时启动 SDL offscreen/EGL（A launcher）；state probe/GEO_STATE_PROBE_OK 通过。

## 2. 实测指标（CI，单次；噪声大，非长跑均值）
| 版本/模式 | 证据 | startupMs | client RSS peak | client CPU delta | launcher RSS |
|---|---|---|---|---|---|
| 1.21.1 headless（跳音频+跳合成渲染）run `52428901066` job `162183783093` | `BRIDGE_PROBE_OK` | 3183 | 1071.0 MiB | 24.03 s | 73.2 MiB |
| 1.21.1 headless 未跳音频 run `52367711506` | `BRIDGE_PROBE_OK` | 1147 | 1080.7 MiB | 25.96 s | — |
| 1.21.1 跳音频 run `52375026748` | `BRIDGE_PROBE_OK` | 2017 | 1088.3 MiB | 38.42 s | 72.2 MiB |
| 1.21.1 rendered 长跑 run `52369599044` 末段均值 | 20 分钟长跑 | — | 1245.8 MiB 均值/1281.8 峰 | — | — |
| 26.3 headless state probe run `52428901066` job `162183783210` | `GEO_STATE_PROBE_OK`，render-skip markers | 未采集 RESOURCE_METRICS | 未采集 | 未采集 | 未采集 |
- 结论：跳音频/跳 Render 合成**未观察到 RSS 显著下降**；rendered 长跑均值约比 headless 高 ~170–200MB（窗口/GL/渲染缓存仍占大头）；
  client RSS 峰值约 1.07GB 主要来自 JVM/Minecraft 启动+区块/实体/资源加载，GL/纹理/模型/字体仍在。
- 指标脚本：`tools/run_bridge_ipc_experiment.sh`（`RESOURCE_METRICS`）；26.3 目前缺同口径 `RESOURCE_METRICS`，需要 A 加
  metrics 采集或把脚本参数化到 26.3 的 state probe。

## 3. 可探索的视觉跳过点（按风险/收益）
1. **区块网格/实体/粒子渲染器**：1.21.1 `LevelRenderer`/`SectionRenderDispatcher` 的网格构建与 `renderLevel` 已在 render-skip 后不执行，
   但 `LevelRenderer`/`BlockRenderDispatcher`/`EntityRenderers`/`ParticleEngine` 仍在构造期初始化；可继续在构造期跳过不必要资源/任务
   （需逐方法映射，风险中高，不能破坏客户端 tick/网络/容器/操作）。
2. **资源包纹理/字体/模型加载**：`TextureManager`/`FontManager`/`ModelManager` 是内存大头之一；若 headless 下跳过或延迟加载，
   需确认 GUI/容器界面构造（`setScreen`/`open_inventory`/合成/熔炉/附魔）不依赖字体/纹理，否则会破坏真实操作；建议先用可选开关实验。
3. **GL/窗口初始化**：彻底无窗口（EGL/offscreen/无 GL）收益最大，但要改 launcher/Minecraft 启动路径（A 侧权限），且需确保
   `Minecraft.tick`/网络/世界逻辑不依赖 GL；目前 launcher headless 仍有 GL（Xvfb/Mesa 或 26.3 SDL offscreen+EGL）。
4. **JVM 堆/GC 参数**：`-Xmx512` 已由脚本限制；RSS 仍 ~1GB 主要是 native/GL/JVM 开销，调整堆/GC 收益需长跑实测。
5. **26.3**：当前 SDL offscreen + EGL 有 GL 上下文；26.3 资源最小化/资产加载 A 已做（minimal 21MB/full 477MB 对照）；B 侧需补
   26.3 同口径资源指标与 render-skip 对比。

## 4. 当前状态/下一步
- 已落地：1.21.1 跳音频 + render-skip；26.3 state/headless 真机通过。
- 未落地：跳过纹理/字体/模型/粒子/实体渲染器、无窗口 GL 替代、26.3 资源指标；下一轮需先做可回退开关 + CI A/B 对比（同版本 rendered/headless、长跑均值/峰值/启动/CPU），
  以真实操作探针（place/ops/container）不回归为硬约束。

## 5. 下一项可回退开关（2026-12-29，默认关闭）
- 结构事实：`FontManager`/`TextureManager`/`ModelManager` 的资源加载入口 `reload(...)` 均返回 `CompletableFuture`（`prepare/loadBlockModels/loadBlockStates` 同理），不是 no-arg void，不能直接用现有 `MethodSkipTransformer` 跳过；要做需 future-aware 注入（返回已完成的 empty/placeholder 结果并确保后续 apply 不 NPE），风险高，留作后续独立实验。
- 本轮落地拆分 `LevelRenderer` 跳过开关（默认全关，先真机 join/基础 ops 再谈 A/B）：
  - `-Dmcai.agent.visualSkip.levelRendererTick=true`（仅跳 `LevelRenderer.tick`）
  - `-Dmcai.agent.visualSkip.levelRendererAllChanged=true`（仅跳 `LevelRenderer.allChanged`）
  - 旧 `-Dmcai.agent.visualSkip.levelRenderer=true` 仍同时开两者（历史实验，曾导致 1.21.1 join player=null，不推荐默认）。
- A/B 接入点：`tools/run_bridge_ipc_experiment.sh` 已透传 `MCAI_AGENT_VISUAL_SKIP_TICK` / `MCAI_AGENT_VISUAL_SKIP_ALLCHANGED`；`run_visual_skip_ab.sh` 每次调用该脚本，A 可在 job env 设置任一 flag 对 `RESOURCE_METRICS` 做多轮对比（先 `tick`-only，保留旧 ops 回归）。当前**没有任何收益结论**，只有开关和接入点。

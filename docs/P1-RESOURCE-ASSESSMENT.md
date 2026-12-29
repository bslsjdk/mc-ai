# P1 · 资源与无画面评估（26.3 / 26.4.1）

日期：2026-12-29 · 范围：launcher 资源/启动/内存/CPU、资产最小化、长稳、VisualSkip 矩阵、真无头边界。

## 1. 已实测结论（保持可复现）

- 26.3 launcher 真实进世界（run 52476687818 等）：minimal assets 21MB/50 objects vs full 477MB/5149（index 488MB），**下载量明确收益**（99% 对象跳过；sounds=0、nonEnLang=0）；join/RSS 3 轮区间重叠，不能说 minimal 更快或更省内存（minimal RSS 均 1376.8MB vs full 1411.1MB，均含波动）。
- 26.4.1 launcher（run 52476687818 job 162341650171）：minimal 11MB/35 objects、join 25472ms、RSS 1297.8MB；full 475MB/5404 objects、join 25358ms、RSS 1234.7MB；同样下载收益明确、内存无明确收益。
- 26.3/26.4.1 longrun（10min/profile，peaceful + recovery 修复后，run `52516605557` job `162480070606`/`162480070553`；job success 但仍需按 fail_class 看）：
  - 26.3 rendered 46 rounds，44 ok / 2 failed（均 nav `REPLAN_RETRY_EXHAUSTED`），RSS avg 1622.6MB（1599.4-1633.5）、threads 45-49、heap max 480.9MB；26.3 headless 47 rounds，45 ok / 2 failed（同样 `REPLAN_RETRY_EXHAUSTED`），RSS avg 1487.1MB（1455.3-1498.2）、threads 39-46、heap max 459.5MB。
  - 26.4.1 rendered 47 rounds，46 ok / 1 failed（nav `REPLAN_RETRY_EXHAUSTED`），RSS avg 1371.3MB（1324.4-1385.6）、threads 47-54、heap max 473.8MB；26.4.1 headless 47 rounds，44 ok / 3 failed（同样 `REPLAN_RETRY_EXHAUSTED`），RSS avg 1311.3MB（1277.8-1331.5）、threads 41-51、heap max 468.8MB。
  - 合计 179/187（约 95.7%）probe 成功；残留失败分类全部是 nav `REPLAN_RETRY_EXHAUSTED`（远距离/随机目标重规划重试耗尽），不再是 DeathScreen/player_not_controllable；RSS 10min 基本平稳；仍未宣称长稳稳定，待 B 继续修 REPLAN_RETRY 后重跑。
- 历史 10min/profile（peaceful 修复前，run 52499056670）：26.3 rendered 3/11、headless 9/18；26.4.1 rendered 6/15、headless 7/15，失败以 DeathScreen/player_not_controllable/other 为主（slime 击杀/输入残留/历史 recovery 卡死，已由 B 512b9ba/ea7efa1/280ef6f 部分修复）。
- 28. 历史 5min/profile（run 52487873198）：
  - 26.3 rendered：13 rounds；RSS avg 1629.2MB（1580.7-1671.7）、threads 42-49、heap max 443MB；探针 10 ok/3 failed。
  - 26.3 headless：8 rounds；RSS avg 1535.7MB（1489.8-1554.8）、threads 39-46、heap max 400.8MB；4 ok/4 failed。
  - 26.4.1 rendered：12 rounds；RSS avg 1368.4MB（1329.1-1402.7）、threads 44-54、heap max 472.9MB；6 ok/6 failed。
  - 26.4.1 headless：12 rounds；RSS avg 1326.4MB（1304.1-1344.7）、threads 41-51、heap max 432.5MB；8 ok/4 failed。
  - 失败分类（需 B 修稳定性）：`player never became controllable`（屏幕打开/DeathScreen 后，26.3 headless 轮 6-8、26.4.1 rendered 轮 10-12 等）；`NO_PATH`/`INTERNAL_ERROR` 规划失败（26.3 headless 本轮 5、26.4.1 rendered 7）；`move failed`/task pause（26.3 rendered 8、26.4.1 rendered 8-9）。**RSS 5min 内无持续增长**，job success 不代表探针全过；后续用 B 修复后重跑并记录真实失败率。
- VisualSkip 矩阵（1.21.1，5 模式各 3 轮，run 52487873198 job 162378957885）：none/particles/tick/particles_tick/allchanged 全部 join+探针成功；clientRssPeak 均 1060.3/1046.6/1042.8/1049.7/1046.3MB；clientCpuDelta 均 34170/33230/33370/34140/34307ms；差异在 1-2% 噪声内，无明确收益；默认只保留 ParticleEngine skip，LevelRenderer tick/allChanged 为 opt-in。

## 2. Launcher 侧还能省什么（评估）

- **JVM heap/GC 参数**：launcher 默认 `-Xms512m -Xmx512m`（`--memory` 可调）；长稳 heap used 220-470MB，峰值接近/超过 384MB，降到 384 有 OOM/GC 抖动风险且 RSS 主要来自 native/GL/线程，收益不明；默认不改。`--jvm-arg` 已允许外部传 `-XX:+UseSerialGC`/`-Xmx` 做实验；若要转默认必须有 A/B 证据。
- **资产按需**：已最小化到 35/50 objects（仅保留启动/逻辑所需）；继续跳字体/纹理/模型会风险渲染与资源加载（且 26.x reload/prepare/loadBlockModels 返回 CompletableFuture，现有 no-arg void transformer 跳不了），列为 future-aware 独立实验，不默认做。
- **音频库**：headless 已由 agent 跳过 SoundEngine.loadLibrary（1.21.1/26.x）+ minimal 跳过声音资产；rendered 模式仍需 OpenAL/SoundEngine 初始化且不影响逻辑，默认不动；`-Dmcai.agent.headless=true` 已默认启用。
- **窗口/GL（真无头）**：B `docs/CLIENT-TRUE-HEADLESS-FEASIBILITY.md` + launcher 侧评估：1.21.1 GLFW/GL 在 Minecraft 构造期初始化（glfwGetPrimaryMonitor→glfwCreateWindow→glfwMakeContextCurrent→GL.createCapabilities），launcher 参数/启动前注入无法低风险去掉；26.x SDL_VIDEODRIVER=offscreen 是离屏窗口 + EGL 软件 GL，不是真无头；render-skip 只能称“声明式无画面降级”。更彻底的隐藏窗口/无 GL 方案需重写 launcher/Minecraft 启动路径或 future-aware 资源跳过，风险高，留后续独立实验；当前按版本如实标注降级。
- **稳定性/CPU**：longrun 失败来自探针/屏幕/死亡状态而非 RSS 持续增长；需先修稳定性再评估长稳 CPU/内存。

## 3. 证据入口

- CI：`launcher-vanilla-263-test`、`launcher-vanilla-2641-test`、`launcher-asset-multi-263`、`headless-visual-skip-ab`、`client-memory-longrun-versions (26.3/26.4.1)`、`external-agent-probe-263/2641`。
- 工具：`tools/run_launcher_vanilla_test.sh`、`tools/run_launcher_asset_multi.sh`、`tools/run_visual_skip_ab.sh`、`tools/run_client_memory_longrun.sh`、`tools/run_external_agent_probe.sh`。

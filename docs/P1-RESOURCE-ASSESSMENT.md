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

## 4. 内存大头分析与下一步验收（2026-12-29 更新）

- 10min 长稳（peaceful + recovery 修复，run `52516605557`）：RSS 26.3 rendered 均 1622.6MB / headless 1487.1MB，26.4.1 rendered 1371.3MB / headless 1311.3MB；heap max 约 460-481MB；线程 39-54。**RSS 中约 0.9-1.1GB 是 JVM 堆外部分**：GL/纹理/模型/字体/native LWJGL、线程栈、GC/代码缓存等；heap 仅占约 1/3。说明继续调 `-Xmx`/GC 参数最多影响约 500MB 堆部分，对总 RSS 收益有限，且 `--memory` 已可调、降 `-Xmx` 有 OOM/GC 抖动风险（当前 heap max ~481MB 贴近 512MB 上限）——**默认不改 JVM/GC 参数，无 A/B 证据不宣称收益**。
- 已做的低风险项：minimal 资产（26.3 21MB/50 objects、26.4.1 11MB/35 objects，跳过声音/非英文语言）、headless 默认 `-Dmcai.agent.headless=true`（render-skip+音频库跳过）、VisualSkip 拆分 opt-in（1.21.1 5 模式 join 全过、资源差异在噪声内，无明确收益）。
- 评估过但暂不默认：跳字体/纹理/模型（26.x CompletableFuture 资源加载需 future-aware 注入，风险高）、GLFW/窗口隐藏/无 GL 真无头（需重写启动路径）、`-XX:+UseSerialGC`/降低 `-Xms`（需显式 opt-in A/B 长稳，先不改默认）。
- **长稳下一验收标准**：26.3 与 26.4.1 各 rendered+headless 10min，连续 2 轮（每轮 40+ probe 轮次）**0 个 probe 失败**（按 `fail_class` 统计；任何 `REPLAN_RETRY_EXHAUSTED`/DeathScreen/player_not_controllable 均算失败）；RSS/heap 10min 无持续增长（首末差在运行波动内）；失败轮日志 `failure-round-*.txt`/client-stdout/server.log 必须可复现；未达到前只报实测失败率，不报“长稳通过”。
- 实测残留失败：8/187（4.3%）全部 nav `REPLAN_RETRY_EXHAUSTED`，失败轮已发 B（artifact `18144884784`/`18145556606`，所有 fail 在 tick≈235 第一次 replan 即 3/3 耗尽）。

## 5. render-skip 与游戏逻辑的真实边界（ReceivingLevelScreen）

- 1.21.1 重生/切维度时客户端进入 `ReceivingLevelScreen`（映射类 fob）；其 `tick()` 每 tick 检查构造传入的 `BooleanSupplier`（1.21.1 依赖 `LevelRenderer.hasRenderedAllChunks()`）或 30 秒 fallback 才 `close()`。`-Dmcai.agent.headless=true` 的 render-skip 使 `hasRenderedAllChunks()` 永不成立，因此该屏在 headless 下会卡住直到 30s fallback，早于 pending respawn 超时。
- 修复（B `f8fa4fc`）：仅当 pending respawn、screen 为 `ReceivingLevelScreen` 且 `health>0` 时 agent 主动 `setScreen(null)`（打 `MC_AI_AGENT_RESPAWN_DISMISS_RECEIVING_SCREEN`），其他界面不碰、判据未放宽。
- 结论/边界：render-skip 不是“纯渲染无关”，原版存在把渲染就绪状态（`LevelRenderer.hasRenderedAllChunks`/加载遮罩/区块淡入等）当作逻辑门控的路径；任何更彻底的资源/渲染跳过都必须审计这类逻辑依赖，逐个补显式且带健康/状态前提的收口，否则会出现“画面跳过导致游戏流程卡住”。这也是不把 render-skip 称作真无头的另一条实测理由。


## 6. 2 轮 10min 长稳验收记录（PR #141 run 52541278857，含 f8fa4fc/93873ef）

- 三版 place（含 XP/game.mode/shield/respawn）全部 success；26.3/26.4.1 长稳 job success，但内部仍有 nav 残留（未达 0 失败验收）：zero-length recovery 返回 ARRIVED 后 session 仍 RUNNING/controller FAILED（`session phase is RUNNING, not ARRIVED`）；26.4.1 另有 `ARRIVED ... horizontal distance 0.615/0.683/0.738 exceeds 0.60`。待 B 修状态同步/到达收尾后重跑；当前仍不把长稳标稳定。


## 7. modelBlockModels future-skip A/B（1.21.1，默认关）

- 开关：`-Dmcai.agent.headless=true -Dmcai.agent.resourceSkip.modelBlockModels=true`（或 env `MCAI_AGENT_RESOURCE_SKIP_MODEL_BLOCKMODELS=1`）；仅显式开启，默认 false。
- CI job `resource-skip-model-ab`（run 52654048267，job 162946560707）：off/on 各 3 轮 join + 旧 BridgeProbe 全部 exit=0/probeOk；client RSS peak off 均 1057.1MB（1040.9-1087.7）、on 均 1046.4MB（1037.7-1054.9）；client CPU delta off 均 37053ms、on 均 38033ms。
- 结论：join/旧 ops 不破坏，但 RSS/CPU 差异在噪声内、无明确收益；**默认保持关、不宣称收益**，开关保留可回退（真无头/资源跳过未来实验）。


## 8. 最终 PR #142 长稳（run 52671958790）
- 26.3 job 163005701021：46/46/47/47 rounds，4 cycle 全 0 失败；26.4.1 job 163005701006：46/47/48/48 rounds，4 cycle 全 0 失败；RSS/heap 与此前 10min 区间一致（~1.3-1.6GB / heap ~480MB），10min 平稳。


## 9. textures reload future-skip A/B（默认关，待跑）
- B `356aff7` 加 `-Dmcai.agent.resourceSkip.textures=true` / env `MCAI_AGENT_RESOURCE_SKIP_TEXTURES`：`FutureSkipTransformer` nullResult 替换 `TextureManager.reload` 为 completedFuture(null)；默认 false；三版本 mapping 已验证。
- A 加 CI job `resource-skip-textures-ab`：1.21.1 headless join+旧 ops 3 轮 off/on，记录 `RESOURCE_SKIP_TEXTURES_RESULT`/`RESOURCE_METRICS`/`RESOURCE_SKIP_CONFIG`/`FUTURE_SKIP_TEXTURES`；破坏 join/ops 则保持默认关并记录；收益未测出前不宣称。


### 9.1 textures reload skip A/B 实测（run 52763962801 job 163312920214，2026-12-30）
- off/on 各 3 轮，join/旧 BridgeProbe 均有 RESOURCE_METRICS（完成；job success）；client RSS peak off 均 1057.5MB（1085.6/1040.7/1046.3）、on 均 1049.4MB（1056.1/1055.7/1036.4）；client CPU delta off 均 24797ms、on 均 25723ms。
- 结论：差异在波动内且 on CPU 略高——**无收益**；默认保持关（`resourceSkip.textures=false`），不宣称收益；开关保留可回退。


## 10. PR #146 最终确认（run 52777266492）
- 长稳 2-cycle：26.3 job 163357634471 48/48 rounds 0 失败；26.4.1 job 163357634547 49/49 rounds 0 失败。
- textures skip A/B（job 163348971428）与 modelBlockModels A/B 均无收益、默认关；资源默认不做 JVM/资产改动。


## 11. JVM 参数 A/B（1.21.1 headless，默认不改）
- CI job `resource-jvm-params-ab`：baseline、`-XX:+UseSerialGC`、`-XX:ReservedCodeCacheSize=64m`、`-XX:CompressedClassSpaceSize=64m`、`-XX:ActiveProcessorCount=2`，各 3 轮 join+旧 ops+`RESOURCE_METRICS`（通过 `JAVA_TOOL_OPTIONS` 注入子 JVM）；结果出来后再评估是否值得作为 opt-in 开关，默认不改（当前无证据）。


### 11.1 JVM 参数 A/B 实测（run 52807147388 job 163459943327，1.21.1 headless，3 轮均值）
- baseline：RSS peak 1054.0MB，CPU 26790ms，startup 1682ms（首轮冷启动拉高均值）。
- `-XX:+UseSerialGC`：RSS peak **923.0MB**，CPU 21723ms（RSS -131MB / CPU -19%）。
- `-XX:ReservedCodeCacheSize=64m`：1049.4MB / 24910ms（无收益）。
- `-XX:CompressedClassSpaceSize=64m`：1045.6MB / 24147ms（无收益）。
- `-XX:ActiveProcessorCount=2`：**1003.9MB / 18587ms**（RSS -50MB / CPU -31%，3 轮均 join+probe OK）。
- 结论：serialgc 降 RSS 明显、activecpu2 降 CPU/RSS 明显；但均为单次 3 轮实验，**默认不改/不宣称收益**，仅作为后续默认关的 opt-in 候选；需要更多轮次/真机稳定性复测再决定。


## 12. JVM activecpu2/serialgc 组合 5 轮 A/B（PR #151 run 52875529024 job 163691666232）
- 1.21.1 headless，各 5 轮，join+旧 ops 全部通过，15/15 日志含 `BRIDGE_PROBE_OK`+`RESOURCE_METRICS`（strict 校验通过）。
- activecpu2（`-XX:ActiveProcessorCount=2`）：RSS peak 均 1009.1MB，CPU 均 23058ms。
- serialgc（`-XX:+UseSerialGC`）：RSS peak 均 919.6MB，CPU 均 26120ms。
- combo（两者同时）：RSS peak 均 **877.1MB**（872.1-892.9），CPU 均 **20840ms**（19950-21580）。
- 对比此前 baseline 1054.0MB/26790ms：combo 约 -177MB（-17%）/ -5950ms（-22%）；serialgc 最省 RSS（~920MB）但 CPU 比 combo 高；activecpu2 单用省 CPU 明显。
- 结论：仍未改默认（属候选启动参数，需真机稳定性/兼容性确认）；记录为后续默认关 opt-in 候选，不宣称定论。


## 13. 26.3/26.4.1 JVM combo 深化 A/B（PR #153 run 52918659313）
- 作业 `resource-jvm-combo-versions` 两个版本均 success：baseline vs combo（`-XX:ActiveProcessorCount=2 -XX:+UseSerialGC`）各 2 轮 10min headless 长稳，全部 `failures=0`（每 cycle 47-48 rounds），combo 下 10min 渲染长稳 failure=0，combo 下 grindstone/brewing/crossbow 三个真实 opt-in 操作 strict 通过。
- 26.3：baseline 首轮 RSS 1594.2MB/threads45、次轮 1486.8MB/45；combo 两轮 **1299.6/1307.3MB，threads 35**（RSS 约 -300~-380MB，线程 45→35），2 轮均 0 失败。
- 26.4.1：baseline 首轮 1309.8MB/threads50、次轮 1110.6MB/40；combo 两轮 1118.8/1106.9MB、threads40（首轮线程 50→40，RSS 次轮基本持平 ~1110 vs 1107；波动大），2 轮均 0 失败。
- 组合结论：combo 在三版均不破坏 join/旧 ops/长稳/代表 opt-in（grindstone/brewing/crossbow）；26.3/1.21.1 收益明显（RSS/线程/CPU），26.4.1 仅首轮线程与少量 RSS 收益、需更多轮确认；**默认不改**，继续保持候选、若后续采用需默认关 opt-in 参数+更多真机稳定性验证。


## 14. Launcher JVM profile 与 headless 默认 combo（PR #155 起）
- `--jvm-profile standard|combo`（或 env `MCAI_JVM_PROFILE`，支持 `--jvm-profile combo` 与 `=combo`）；`combo` 向客户端 JVM 追加 `-XX:ActiveProcessorCount=2`、`-XX:+UseSerialGC`；`--jvm-arg` 保留并去重；未知 profile 报 `INVALID_ARGUMENT`。
- **默认策略（PR #155 起）**：headless 启动默认 `combo`；`--rendered` 默认 `standard`；`--jvm-profile standard` 或 `MCAI_JVM_PROFILE=standard` 显式回退 standard；`--jvm-profile combo`/env combo 可对 rendered 强行 combo。单测 `JvmProfiles.resolve/argsFor/parseOptions`。
- 依据：1.21.1 baseline 1054MB/26790ms → combo 877.1MB/20840ms（5 轮）；26.3 baseline 1602/1479MB threads48/45 → combo 1328/1287MB threads35（launcher flag 2 轮 + 之前 2 轮）；26.4.1 baseline 1309/1110MB threads50/40 → combo 1118/1107MB threads40（波动）；三版长稳 2-cycle、代表 opt-in（grindstone/brewing/crossbow）均 0 失败。用户规则要求默认运行时改动需真机验证 join/基础 ops：上述数据满足，故 headless 默认启用 combo；任何回归可通过 `--jvm-profile standard`/`MCAI_JVM_PROFILE=standard` 一行回退。
- 回退：`--rendered` 或 `--jvm-profile standard` 或 `MCAI_JVM_PROFILE=standard`。

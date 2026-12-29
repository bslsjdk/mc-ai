# 26.3 客户端侧版本准备（映射 / mapped hooks 核查）

日期：2026-12-28 · 范围：Agent B（客户端侧；launcher 版本安装/Java 运行时/CI 由 Agent A 落地）
状态：**未验证（unverified / 仅静态准备）**——本机没有 26.3 真实客户端启动能力（见阻塞），
本文不宣称 26.3 为 `supported`；1.21.1 仍是唯一真实客户端回归基线。

## 1. 实时数据（本机核实）

- Mojang manifest（`version_manifest_v2.json`）：`latest.release = 26.4.1`；
  **本次第一目标按用户指定为 26.3**（26.3 是 release，但不是当前 latest.release；26.4.1 随后跟进）。
- 26.3 version JSON：
  - `releaseTime = 2026-09-15T11:23:02+00:00`，`type = release`，`mainClass =
    net.minecraft.client.main.Main`，`assets = 34`，`libraries = 114`；
  - `javaVersion = {component: java-runtime-epsilon, majorVersion: 25}`；
  - downloads 仅 `client`（41,483,720 B，SHA-1 `e877b6a07acd633fb3bb475002175cec036e7b87`）与
    `server`（62,294,556 B，SHA-1 `33680f5f2ac32864d6d7cf5e56a705fdb3e05f4c`）；
  - **没有 `client_mappings` / `server_mappings`**。对比：1.21.11 仍有官方 mappings；
    26.1/26.2/26.3/26.4/26.4.1 均没有。现有 `tools/fetch_client_mappings.py` 对 26.3 会因
    `version_json["downloads"]["client_mappings"]` 缺失而失败。
- 下载并 SHA-1 核对 26.3 `client.jar`（本地 `/tmp/mc2641/client-26.3.jar`）：41,483,720 B，
  SHA-1 与 metadata 一致；解包 34,227 entries / 11,383 classes，其中 `net/minecraft/*`
  10,737 个 class，顶级包 `net/minecraft`、`com/mojang`；无 ProGuard 映射文件。

## 2. 关键发现：26.3 client.jar 未混淆（不需要 client_mappings）

26.3 `client.jar` 直接包含官方命名类，例如 `net/minecraft/client/Minecraft.class`、
`net/minecraft/client/player/LocalPlayer.class`、`net/minecraft/world/entity/Entity.class`、
`net/minecraft/world/entity/player/Player.class`、`net/minecraft/client/multiplayer/MultiPlayerGameMode.class`
等，因此映射来源不是“下载缺失的 mappings”，而是**未混淆 jar 的自身官方名字（identity mapping）**。
- 可行替代方案：新增“从 client.jar 直接生成 agent mapping properties”的路径（读取类/成员名，
  identity 映射），不再依赖 ProGuard `client_mappings`；现有 `gen_agent_mapping.py` 的键集合
  可复用，但需要按下面差异做键/名称适配。
- 这不是伪造支持：26.3 仍需真实客户端启动/进入世界/探针验证；在验证前只能标 `experimental/unverified`。

## 3. 26.3 与 1.21.1 的实际映射/机制差异（jar 字节码核对）

1. **Java 25**：class file major version **69**（1.21.1 为 65/Java 21）；`javaVersion.majorVersion=25`。
   当前 CI 配置 Java 21，launcher 需要安装/选择 Java 25 runtime；这是 26.3 真实客户端启动的
   首要阻塞（Agent A/launcher 范围）。
2. **Minecraft**：
   - `net.minecraft.client.Minecraft` 仍有 public `player/level/gameMode` 字段、`tick()`；
   - **没有 `screen` 字段**（当前 BridgeHooks 需要 `minecraft.screenField` 才能做接管/界面检测）；
     `setScreen(Screen)` 改为 `setScreenAndShow(Screen)`；
   - 渲染入口改变：新增 public `renderFrame(boolean)`，仍有 private `runTick(boolean)`（含
     `"Render"` profiler 标记）与 `tick()`；render-skip 的 `runTick` 目标/标记需在真实 26.3
     客户端重新验证，不能直接照搬结论；
   - 窗口/GPU 改为 `com.mojang.renderpearl` / `windowSurface()` / `GpuSurface`，无画面降级方案
     需单独记录。
3. **输入注入（最大机制差异）**：
   - `LocalPlayer.input` 类型从 `net.minecraft.client.player.Input` 变为
     `net.minecraft.client.player.ClientInput`；后者字段 `keyPresses` 为
     `net.minecraft.world.entity.player.Input` record（`forward/backward/left/right/jump/shift/sprint`
     7 个 boolean），另有 protected `moveVector`（`Vec2`）；
   - `ClientInput.tick()` 为空实现，`getMoveVector()` 返回 `moveVector`；`LocalPlayer.applyInput()`
     同时读取 `getMoveVector()`（移动）与 `keyPresses.jump()`；
   - 现有 BridgeHooks 的 `input.leftImpulse/forwardImpulse/up/jumping/shiftKeyDown` 字段注入在
     26.3 全部不存在，必须改为：构造 `Input` record 写 `keyPresses` + 写 `moveVector`
     （按 sneak 速度缩放），并同步真实 `sprinting`/`sneaking` 状态；`inputForward` 回显改为
     BridgeHooks 自身记录。
4. **资源标识符重命名**：`net.minecraft.resources.ResourceLocation` → `Identifier`；
   `ResourceKey.location()` → `identifier()`（`registry()`、`registryKey()` 并存）；
   `Registry.getKey` 返回 `Identifier`；现有 `resourcekey.location` 映射键需改为 `identifier`。
5. **Inventory 私有化**：26.3 `Inventory.items` / `selected` 为 private；读取需用
   `getItem(int)`/`getSelectedSlot()`（或反射 setAccessible），写入 slot 需 `setItem(int, ItemStack)`；
   1.21.1 的 publicField 映射方式在 26.3 不可直接复用。
6. **掉落/效果属性键**：`MobEffects.JUMP` → `JUMP_BOOST`；26.3 `LocalPlayer.drop(boolean)`
   不存在（`MultiPlayerGameMode.dropItem(LocalPlayer,boolean)` 取代），1.21.1 的 `localplayer.drop`
   映射/`action_drop` 需要版本分支；`Attributes.JUMP_STRENGTH/MOVEMENT_SPEED/SNEAKING_SPEED`
   名称保留。`LivingEntity.getEffect/getAttributeValue` 仍存在。
7. **容器/交互 API**：
   - `AbstractContainerMenu.slots` 仍 public；`Slot.getItem` 存在；`clicked(int,int,ClickType,Player)`
     改为 `clicked(int,int,ContainerInput,Player)`（后续槽位操作需新枚举映射）；
   - `MultiPlayerGameMode` 仍有 `useItem/useItemOn/attack`，新增 `interact(Player,Entity,EntityHitResult,InteractionHand)`、
     `startDestroyBlock/continueDestroyBlock/stopDestroyBlock`、`dropItem(LocalPlayer,boolean)`；
     B 侧第一批操作的 26.3 映射可用于后续实体交互/丢弃，但需要真实客户端验证；
   - `InventoryScreen(Player)` 仍在；`ContainerScreen` 构造参数变化（`ChestMenu, Inventory, Component`）。
8. **包/网络 handler**：`ClientPacketListener` 的 `handleBlockUpdate/handleChunkBlocksUpdate/
   handleLevelChunkWithLight/handleForgetLevelChunk` 仍存在；4 个 packet 类名仍存在
   （`ClientboundBlockUpdatePacket` 等）；`Vec3` 仍有 public `x/y/z` 字段与 `(double,double,double)`；
   `BlockState`/`BlockBehaviour$BlockStateBase`、`ChunkStatus.FULL`、`ClientChunkCache`、`Entity`/
   `Attributes`/`MobEffects` 等类存在。仍需逐键静态核查与真实客户端 RESOLVED 日志确认。

## 4. 适配方案与阻塞

**B 侧已提交的准备（分支 `phase2/agent-b-p1`，未在真实 26.3 客户端验证）**
1. **未混淆 jar → ProGuard 风格 identity mappings → agent mapping**：
   - `tools/synth_mappings_from_jar.py <client.jar> <out-mappings.txt>`：轻量 classfile 解析器，
     从 26.3 `client.jar` 生成 157,241 行 ProGuard 风格映射（14 MB）；
   - `tools/gen_agent_mapping.py` 增加 26.3 兼容回退且不改变 1.21.1 输出（本地 diff 0）：
     `Minecraft.gui`/`Gui.screen`/`setScreenAndShow`、`ClientInput.keyPresses` +
     `input.moveVector`/`Input` record/Vec2、`ResourceKey.identifier`、`Registry.getKey` 返回
     `Identifier`、`LevelHeightAccessor.getMinY/getMaxY`（inclusive）、`MobEffects.JUMP_BOOST`、
     chunk packet `x()/z()`、`MultiPlayerGameMode.dropItem`；
   - 实测（第二批操作/音频键追加后）：`synth_mappings_from_jar.py` 157,241 行 → `gen_agent_mapping.py`
     成功产出 **192 mapping 条目**；`python3 tools/check_agent_mapping_coverage.py <mapping> mc-ai-bridge-agent/src/main/java/io/mcai/bridge/agent`
     输出 `missing_unexpected=0`（仅 10 个 1.21.1 专用条件键缺失，均为版本分支的另一侧）；
     1.21.1 官方 mappings 输出 178 条目且与改动前旧键值 diff 0；
2. **BridgeHooks 双路径适配**（保持 1.21.1 路径不变）：mapping 含 `minecraft.guiField`/`gui.screen`
   时通过 `gui.screen()` 检测界面、`setScreenAndShow` 开关界面；含 `input.keyPresses` 时用
   `Input` record + `ClientInput.moveVector` 注入并回显；`Inventory.items/selected` 通过
   declared-field 回退访问；`levelheight.getMaxY` inclusive 语义；`localplayer.drop` 缺失时用
   `gamemode.dropItem(LocalPlayer,boolean)`；26.3 映射 172 项全部生成，本地 `javac -Xlint:all` 通过；
3. 映射覆盖检查：`tools/check_agent_mapping_coverage.py` 静态检查 bridge-agent 源码引用的全部
   mapping 键；26.3 输出 `source_keys=188 mapping_keys=194 missing_unexpected=0`（10 个条件键为
   1.21.1 专用分支）；1.21.1 输出同样 `missing_unexpected=0`。新键包含
   `soundengine.class/soundengine.loadLibrary`（headless 音频跳过实验）、
   `gamemode.click`/`containerinput.class`/`containerinput.PICKUP`、`containermenu.containerId`。
4. 探针脚本版本参数化：`tools/run_geopath_state_probe.sh` / `tools/run_geopath_place_probe.sh`
   支持 `MCAI_MC_VERSION`（默认 1.21.1）、`MCAI_JAVA`（26.3 server 需 Java25）、
   `MCAI_LAUNCHER_ARGS`（例如 `--rendered` 或等待 A 的默认 headless 开关）；
   1.21.1 默认调用保持原样；
5. 26.3 真实客户端 CI job 仍需 A 落地（launcher install/launch 26.3 + Java25；render-skip 26.3
   验证；见上方阻塞）；在真实客户端日志出现 `MC_AI_AGENT_RESOLVED`/状态/探针 OK 之前，26.3 只记
   `unverified`。

**需要 Agent A / 管理员**
- launcher 支持安装并启动 26.3（下载 client/server/libraries/natives、Java 25 runtime、
  quick-play/server 参数；当前 CI 用 Java 21 不能加载 major 69 的客户端）；
- 新增 CI job（使用本分支的 client probe 脚本/新映射生成器）并在 26.3 真实客户端上跑
  state/nav/ops 探针；在此之前 26.3 记为 `unverified`，不是 `supported`。
- 更新版本下载脚本：26.3 无 official mappings，不要调用 `fetch_client_mappings.py 26.3`；
  改用客户端 jar 的 identity 映射生成路径（B 提供脚本/键表）。

## 4.1 26.3 真实客户端首轮失败与根因（A run `52373279313` job `161995375025`）

- 现象：launcher 26.3 + Java25 能安装/启动/进入渲染/生成世界，但 probe `GEO_STATE_PROBE_HELLO` 后
  `SocketTimeoutException`；client log 只有 `MC_AI_AGENT_PREMAIN target=net/minecraft/client/Minecraft.tick`、
  `MC_AI_AGENT_IPC_LISTENING/CONNECTED`，没有 `MC_AI_AGENT_RESOLVED`/player_state。
- 根因（从 artifact `geopath-state-probe-263` client-stdout.log 定位）：
  `MC_AI_AGENT_TRANSFORM_ERROR java.lang.IllegalArgumentException: Unsupported class file major version 69`
  —— `mc-ai-bridge-agent/build.gradle` 打包的 ASM 9.7.1 不支持 Java 25（major 69），
  `MinecraftTickTransformer` 未完成转换，`Minecraft.tick` 没有注入 `onClientTick`；不是 hook 目标错。
- 修复（最终方案，避免新增 Maven 依赖被 429）：保留 CI 已缓存的 **ASM 9.7.1**，新增
  `ClassVersionCompat.normalize`（仅把 class 头 major>68 归一化为 68 后交给 ASM；Minecraft
  26.3 类字节码无新常量池 tag，JVM25 接受重新输出的 major-68 class）；四个 transformer
  （MinecraftTick/PacketHook/RenderSkip/MethodSkip）统一使用。本地用 **ASM 9.7.1** 对 26.3
  `client-26.3.jar` 实测全部转换成功：
  - `Minecraft.tick` 151,134 B（`MC_AI_AGENT_TRANSFORMED net.minecraft.client.Minecraft.tick`）
  - `Minecraft.runTick` render-skip 151,188 B（`MC_AI_AGENT_RENDER_SKIP_INSTALLED`）
  - `ClientPacketListener` 4 个 packet hook 174,264 B（`MC_AI_AGENT_PACKET_HOOKS_INSTALLED count=4`）
  - `SoundEngine.loadLibrary` 28,290 B（`MC_AI_AGENT_SOUND_SKIP_INSTALLED`）
- 注：先试过 ASM 9.11.1/9.9，但 CI 的 Maven Central 对未缓存版本返回 429 导致 job build 失败；
  9.7.1 + ClassVersionCompat 不需要新下载，更稳。
- 第二次真实客户端失败（A run `52379484575` job `162016715973`）：`Minecraft.tick` 已转换成功，
  但 `MC_AI_AGENT_HOOK_ERROR java.lang.NoSuchFieldException: x`（5 次）；根因 26.3
  `net.minecraft.world.level.ChunkPos` 是 Record，`x/z` 为 private final，BridgeHooks 用
  `getField` → 改 `fieldAny`（declared+setAccessible）；审计其余：`AABB`/`Vec3` 字段仍 public，
  `Inventory.items/selected`、`ForgetLevelChunkPacket.pos`、`ContainerMenu.containerId` 已用
  fieldAny/declared。
- **26.3 真实客户端 state probe 已通过**：A 的 PR #129 分支 `p1/263-probe`（merge `fc4facfd`，含
  p2 的 `51d4597`）job `geopath-state-probe-263` `162044449790` **completed success**（run 见 A 交接）。
  这验证了 26.3 identity 映射生成、`Minecraft.tick`/runTick/packet hook 入口、ChunkPos/私有字段
  `fieldAny`、`gui.screen` 与 26.3 基础状态采样在真实客户端可运行。**状态仍按分层口径**：
  26.3 目前仅 state probe/world join 有真实证据（A 的 version matrix 记 EXPERIMENTAL）；无画面/
  导航/第一批操作/container 等 26.3 证据未齐，B 不宣称 26.3 全能力 supported；后续用最新 192
  条目映射（含 options/keyUse、carried slot、startUseItem 等键）重跑并补操作/无画面证据。

## 5. 本机验证证据

- manifest 实时查询（26.3 release URL `.../bf32ea63.../26.3.json`）；
- `client-26.3.jar` SHA-1 核对 `e877b6a07acd633fb3bb475002175cec036e7b87`；
- jar 内容检查：11,383 classes / 10,737 `net/minecraft/*`，`net/minecraft/client/Minecraft.class`
  等官方命名类；`javap` 核对上述方法/字段差异（JDK21 javap 可读 major 69 字节码）；
- 以上均为静态/字节码证据，**不是 26.3 真实客户端运行验收**；真实客户端验证待 A 的 Java 25 +
  launcher/CI 支持后补。
- 本地静态检查（commit `2fa87cb` + 本文件更新的 follow-up）：`synth_mappings_from_jar.py` 对
  26.3 jar 成功输出 157,241 行；`gen_agent_mapping.py` 对 26.3 synth 输出 172 条目；对 1.21.1
  官方 mappings 输出与改动前 **diff 0**；`javac -Xlint:all` 通过；40/40 bridge-agent+geopath
  单测通过。真实 26.3 客户端未跑（阻塞见 §4）。


## 6. 26.3 后续待补

- 最新 mapping 已扩展到 198 条目（含完整 `ContainerInput` 7 个 clickType、`options.keyUse`、
  `ensureHasSentCarriedItem`、`startUseItem`、`startUsingItem` 等）；26.3 state probe 已通过，
  但尚需用最新 mapping 重跑并补 26.3 的 place/ops/crafting/furnace/container 与 headless 证据。
- 26.3 操作/容器/无画面未验证前仍按 A 的版本分层（EXPERIMENTAL）记录，不宣称全能力 supported。


## 7. 26.3 packet hook 安装根因（本轮定位，A 协作）

- 26.3 place-probe 无 block_delta 且 client log 无 `PACKET_HOOKS_INSTALLED`；根因有两层，均为
  identity mapping 点分名 vs JVM 内部斜杠名：
  1. `packetlistener.class=net.minecraft.client.multiplayer.ClientPacketListener`（点分）直接传给
     `PacketHookTransformer`，transform 收到的 `className` 是 `net/minecraft/.../ClientPacketListener`
     永远不匹配 → 类虽加载但 transformer 不处理（state/headless 不需要 packet hook 所以没暴露）。
  2. 修 target 归一化后 `PACKET_HOOKS_INSTALLED` 命中但 `count=0`：`packetlistener.*.desc` 的
     descriptor 也是点分 `(Lnet.minecraft...Packet;)V`，JVM 方法描述符是斜杠
     `(Lnet/minecraft/...Packet;)V` → `hooksByMethodKey.get(name+desc)` 永远 miss。
- 修复（`220b7b0`/`d590975`）：`BridgeAgent` 对 target 和 desc 做 `.`→`/`，`PacketHookTransformer`
  构造器也统一归一化 target 和 hook key；加 `PACKET_SETUP`/`PACKET_TRANSFORMER_ADDED`/`SKIPPED`/
  `PACKET_TARGET_MISMATCH` 诊断日志。
- 待 A 用 `d590975`/`a5fde3d` 重跑 26.3 place/ops/crafting/furnace：预期
  `MC_AI_AGENT_PACKET_HOOKS_INSTALLED ... count=4` 和 block_delta 出现；拿到真机证据前 26.3 仍
  EXPERIMENTAL（state/headless 已成功）。


## 8. 26.3 真机 ops 全套（除 boat，2026-12-29）

- A PR #132 run `52420669124` job `geopath-place-probe-263` `162156196885` success（主线 `aedc1af`）：
  place/select/break/drop/recovery/use(milk 2→1)/pickup/equip/interact/craft/furnace/farm/breed/
  redstone/minecart 全 ok；`CAPABILITIES`/`OPERATION`/`HOLD_RESULT`/`OPERATION_BLOCKS`/
  `OPERATION_ENTITIES`/`OPERATION_SCREEN` 全 ok；`BOAT_SKIPPED reason=unresolved_BoatItem_prediction_collision`
  如实跳过（1.21.1 boat 也未解，不宣称）。
- 26.3 已有真机证据：launcher、state、headless render-skip、place/ops/crafting/furnace/farm/breed/
  redstone/minecart/operation 包装；仍 EXPERIMENTAL（boat、钓鱼、附魔台/铁砧、矿车动力未验证），
  不提前写 supported。packet hook 根因修复 `220b7b0`/`d590975`（点分名/描述符归一化）、interact
  4 参修复 `6cb0547`。


## 9. 26.3 PR #132 合并（2026-12-29）
- A PR #132 merge `0f6c478`：26.3 place/ops/crafting/furnace job 重新加入，真机 run `52420669124`
  job `162156196885` success（除 boat 显式 SKIPPED）；证据见交接 §15/§16；26.3 仍 EXPERIMENTAL。

## 26.3 支持矩阵（2026-12-29，B）
- 已真机通过（main c9d8065/后续）：place/select/break/drop/recovery/milk/cow interact/pickup/equip/craft/furnace/farm/breed/redstone/operation 包装、state/headless、生存真实变化（damage/effects/food/eat/air 三层水柱）、external-agent-probe-263 E2E。
- NOT_VERIFIED（不得标 supported）：boat（`MCAI_OPS_BOAT=1` 诊断待真机；默认 BOAT_SKIPPED）、矿车动力（`MCAI_OPS_MINECART_POWER=1` opt-in；空车/单格与 3 格轨道仍 moved=0，机制未解）、附魔台/铁砧（`7a26e40` 探针待真机）、entity.attack（entity probe 代码走 `action_attack`，26.3 需以 entity probe job 真机证据为准）、钓鱼已由 `FISH_OK` 真机通过（若后续回归则撤回）。
- `run_geopath_state_probe.sh` 现在打印 `RESOURCE_METRICS version=... headless=... startupMs=... clientRss... clientCpuDeltaMs`，供 26.3 headless 资源指标采集；`run_geopath_entity_probe.sh` 支持 `MCAI_MC_VERSION`/`MCAI_LAUNCHER_ARGS` 以跑 26.3 entity.attack probe。

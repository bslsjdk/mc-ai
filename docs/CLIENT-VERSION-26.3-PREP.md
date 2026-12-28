# 26.3 客户端侧版本准备（映射 / mapped hooks 核查）

日期：2026-12-28 · 范围：Agent B（客户端侧；launcher 版本安装/Java 运行时/CI 由 Agent A 落地）
状态：**未验证（unverified / 仅静态准备）**——本机没有 26.3 真实客户端启动能力（见阻塞），
本文不宣称 26.3 为 `supported`；1.21.1 仍是唯一真实客户端回归基线。

## 1. 实时数据（本机核实）

- Mojang manifest（`version_manifest_v2.json`）：`latest.release = 26.3`（任务书初稿时点
  `26.4.1`；用户指定优先 26.3）。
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
6. **容器/交互 API**：
   - `AbstractContainerMenu.slots` 仍 public；`Slot.getItem` 存在；`clicked(int,int,ClickType,Player)`
     改为 `clicked(int,int,ContainerInput,Player)`（后续槽位操作需新枚举映射）；
   - `MultiPlayerGameMode` 仍有 `useItem/useItemOn/attack`，新增 `interact(Player,Entity,EntityHitResult,InteractionHand)`、
     `startDestroyBlock/continueDestroyBlock/stopDestroyBlock`、`dropItem(LocalPlayer,boolean)`；
     B 侧第一批操作的 26.3 映射可用于后续实体交互/丢弃，但需要真实客户端验证；
   - `InventoryScreen(Player)` 仍在；`ContainerScreen` 构造参数变化（`ChestMenu, Inventory, Component`）。
7. **包/网络 handler**：`ClientPacketListener` 的 `handleBlockUpdate/handleChunkBlocksUpdate/
   handleLevelChunkWithLight/handleForgetLevelChunk` 仍存在；4 个 packet 类名仍存在
   （`ClientboundBlockUpdatePacket` 等）；`Vec3` 仍有 public `x/y/z` 字段与 `(double,double,double)`；
   `BlockState`/`BlockBehaviour$BlockStateBase`、`ChunkStatus.FULL`、`ClientChunkCache`、`Entity`/
   `Attributes`/`MobEffects` 等类存在。仍需逐键静态核查与真实客户端 RESOLVED 日志确认。

## 4. 适配方案与阻塞

**B 侧准备步骤（后续提交）**
1. 新增未混淆 jar → agent mapping 生成器（identity + 26.3 键适配：`setScreenAndShow`、
   `resourcekey.identifier`、`input.keyPresses`/`moveVector`、`Inventory` getter/setter）；
2. `BridgeHooks` 增加版本分支/新映射键：26.3 输入用 `ClientInput`+`Input` record、`screen`
   通过新屏幕访问/`setScreenAndShow` 检测、Inventory 用公共 getter/setter；
3. render-skip 针对 26.3 `runTick/renderFrame` 重新验证，单独写 26.3 无画面文档；
4. 新增 26.3 真实客户端 CI job（需 A 提供 launcher 26.3 + Java 25）。

**需要 Agent A / 管理员**
- launcher 支持安装并启动 26.3（下载 client/server/libraries/natives、Java 25 runtime、
  quick-play/server 参数；当前 CI 用 Java 21 不能加载 major 69 的客户端）；
- 新增 CI job（使用本分支的 client probe 脚本/新映射生成器）并在 26.3 真实客户端上跑
  state/nav/ops 探针；在此之前 26.3 记为 `unverified`，不是 `supported`。
- 更新版本下载脚本：26.3 无 official mappings，不要调用 `fetch_client_mappings.py 26.3`；
  改用客户端 jar 的 identity 映射生成路径（B 提供脚本/键表）。

## 5. 本机验证证据

- manifest 实时查询（26.3 release URL `.../bf32ea63.../26.3.json`）；
- `client-26.3.jar` SHA-1 核对 `e877b6a07acd633fb3bb475002175cec036e7b87`；
- jar 内容检查：11,383 classes / 10,737 `net/minecraft/*`，`net/minecraft/client/Minecraft.class`
  等官方命名类；`javap` 核对上述方法/字段差异（JDK21 javap 可读 major 69 字节码）；
- 以上均为静态/字节码证据，**不是 26.3 真实客户端运行验收**；真实客户端验证待 A 的 Java 25 +
  launcher/CI 支持后补。

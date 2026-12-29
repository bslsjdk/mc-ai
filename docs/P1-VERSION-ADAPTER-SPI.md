# P1 · 版本适配 SPI 与统一能力模型

- 模块：`mc-ai-version-api`（纯 Java，无第三方依赖，无 game/loader 引用；`verifyBoundaries` 强校验）
- 目标：核心不绑定单一版本；每个版本由独立适配描述/适配器声明，能力动态检测，新增版本原则上只加描述/适配模块。
- 支持矩阵与证据原则：**SUPPORTED 必须有真实客户端/CI 证据**（`VersionDescriptor` 构造时强制）；模拟测试不能把版本标为 supported；未验只能 EXPERIMENTAL/UNVERIFIED/UNSUPPORTED。

## 1. 当前支持矩阵（修订后：面向当前最新版 + 后续新版本）

| 版本 | 角色 | 支持级别 | Java | 证据/说明 |
|---|---|---|---|---|
| 26.3 | PRIMARY_TARGET | SUPPORTED（launcher + agent state + place/ops/crafting/furnace 真实客户端证据；能力按项验证） | 25 | 用户指定优先适配；launcher run 52367346480/job 161974787848、state run 52385359944/job 162036891705、place/ops run 52420669124/job 162156196885（`GEO_PLACE_PROBE_OK`、CRAFT/FURNACE/FARM/BREED/REDSTONE/MINECART/operation wrappers 通过；boat gated `BOAT_SKIPPED`，钓鱼/附魔/铁砧/矿车动力未验）；可用能力：`client.world_join`、`player.state`、`inventory`、`inventory.hotbar_equip`、`inventory.move`、`inventory.equip`、`world.blocks`、`world.entities`、`player.movement`、`player.look`、`block.break`、`block.place`、`item.use`、`item.drop`、`item.pickup`、`container`、`crafting`、`entity.interact`、`execution.results`、`capability.discovery`、`player.survival`、`fishing`、`enchanting`、`anvil`、`bow`、`golden_apple`（place job 162261511514/52476687818/52487873198 验证）；`entity.attack`、矿车动力、boat 等未验证保持 NOT_VERIFIED；见 `docs/P1-26.3-LAUNCHER.md` |
| 1.21.1 | REGRESSION_BASELINE | SUPPORTED | 21 | 既有真实客户端 launcher/bridge/geopath 证据（run 52352301733 等）只作回归基线，不是主要目标 |
| 26.4.1 及后续新版本 | 后续跟进 | UNVERIFIED/EXPERIMENTAL（按需注册描述） | 以 version json 为准 | 26.4.1 已核对 manifest（Java 25、assets 36），待 26.3 验收后跟进，不宣称 supported |
| 旧版本（1.20.1/1.18.2/1.16.5/1.12.2/1.8.9 等） | UNSUPPORTED | 明确不做 | - | 用户明确“旧版本没人玩，别做旧版本适配”；旧格式兼容不投入 |

新增新版本流程：
1. 拉取实时 `version_manifest_v2.json` 与目标 version json，确认 `javaVersion.majorVersion`、`assets`、`libraries`、`arguments`/`mainClass` 格式。
2. 在 `LauncherVersionCatalog` / `BuiltinVersionMatrix` 注册一个 `VersionDescriptor` + `VersionAdapter`（声明 version id、role、supportLevel、loader、javaMajor、assetsIndex、features、capability declarations、evidence/degradation）。
3. 用真实客户端 CI 产出证据（run/job/日志），再把 `VersionEvidence(REAL_CLIENT/CI_PIPELINE)` 写入描述；在此之前状态只能是 EXPERIMENTAL/UNVERIFIED。
4. 若 version json 格式有变化，在 launcher 解析/适配层或新 `VersionAdapter` 模块处理；不把单版本逻辑写进核心。

## 2. SPI 类型（`io.mcai.version`）

- `VersionDescriptor`：`id, adapterId, family, role, supportLevel, loader, javaMajor, assetsIndex, features, evidence, capabilities, degradations, unsupportedReason`。
  - SUPPORTED 必须有 `REAL_CLIENT` 或 `CI_PIPELINE` 证据，且不得带 unsupportedReason；UNSUPPORTED 必须给原因和 UNSUPPORTED role。
- `VersionAdapter`：`adapterId()`、`descriptor()`、`supports(versionId)`、`detectCapabilities(CapabilityDetectionContext)`。
- `VersionAdapterRegistry`：按 versionId 解析 adapter/descriptor，按需检测能力；拒绝重复 version/adapterId、拒绝 adapterId 与 descriptor 不一致。
- `CapabilityId`：稳定字符串能力 ID（可扩展，版本特有扩展不破坏通用接口）：
  `client.world_join`、`player.state`、`inventory`、`inventory.hotbar_equip`、`inventory.move`、`inventory.equip`、`world.blocks`、`world.entities`、`player.movement`、`player.look`、`block.break`、`block.place`、`item.use`、`item.drop`、`item.pickup`、`container`、`crafting`、`entity.attack`、`entity.interact`、`execution.results`、`capability.discovery`。
- 能力登记/执行模型：
  - 声明：`CapabilityDeclaration(capability, availability, declaredBy, detail, degradations, evidence, error)`；
    `CapabilityAvailability` = AVAILABLE / EXPERIMENTAL / UNAVAILABLE / NOT_IMPLEMENTED；非 AVAILABLE 必须有 `CapabilityError`。
  - 检测：`CapabilityDetector` + `CapabilityDetectionContext(versionId, loader, clientAvailable, headless, environment)` → `CapabilityReport`；报告给出 `callable()`、`missingReason()`、`missing()`、`degradations()`。
  - 调用/执行/结果验证：`CapabilityExecution(requestId, capability, operation, OperationState, verified, detail, error)`；`OperationState` = REQUESTED/ACCEPTED/RUNNING/VERIFIED/FAILED/UNSUPPORTED/TIMEOUT/CANCELLED；VERIFIED 必须 `verified=true`，FAILED 必须有 error，UNSUPPORTED/TIMEOUT 必须带原因/detail。
  - 错误/缺失原因：`CapabilityError(code, message, retryable, MissingReason)`；`MissingReason` = NOT_IMPLEMENTED/VERSION_UNSUPPORTED/LOADER_UNSUPPORTED/ENVIRONMENT_MISSING/NOT_VERIFIED/DISABLED_BY_CONFIGURATION/PROTOCOL_UNSUPPORTED/INTERNAL_ERROR。
  - 降级信息：`Degradation(capability, mode, reason, impact)`（例如无硬件 GPU 时 `xvfb-mesa-software-gl`、无画面降级 render-skip），必须如实声明，不冒充真正无头。
- 启动器侧：`LauncherVersionCatalog` 注册内置描述并在 `install` 时按 descriptor 拒绝 UNSUPPORTED/未注册版本（`--allow-unverified-version` 仅显式实验），写安装 marker 的 supportLevel/role/adapter/asset 信息；`matrix`、`capabilities --version` 命令输出矩阵与能力报告。

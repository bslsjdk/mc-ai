# 第一轮 · mc-ai 仓库现状审计（阶段 0）

- 审计日期：2026-12-27
- 审计对象：`bslsjdk/mc-ai`（默认分支 `mc-ai`）
- 审计方式：GitHub API 核对远端 + 本地 clone `git fetch` 后对齐 `origin/mc-ai` 逐文件阅读
- 基线 HEAD：`80766c2600253e2ece518f6b4975c1a0200437e3`（`Phase 2: Runtime SPI and Fabric 1.21.1 client bootstrap (#108)`）
- 结论：仓库干净、CI 绿；现有代码只有"插件内核 + 运行时生命周期 SPI + Fabric 适配器"，没有启动器、Bridge、世界状态、输入控制、Agent 接口、资源管理、GeoPath3D 集成。可复用部分是插件内核和生命周期状态机；Fabric 模块定位为**可选适配器**，不是最终 Bridge。

## 1. 远端状态

| 项 | 实际值 |
|---|---|
| 默认分支 | `mc-ai` |
| 分支（共 2 个） | `mc-ai` @ `80766c2`；`legacy/rust-backup-20261226` @ `1b5943d1bc16ed641e60156d4369d94daf7c9dd6` |
| 开放 PR | 0 |
| 最近提交 | `80766c2` Phase 2 合并；`af68870`、`941a9bc`、`1db722e` Phase 2 过程提交；`ddc6b1f` Phase 1 合并；`829e4dd`；`e68785b` 全新根提交 |
| Actions（workflow `Java CI`） | 最近一次 `mc-ai` push run `51986627901` **success**（2026-12-26T18:01:41Z 起）；run 10 |
| 历史失败 | Phase 2 过程提交 `1db722e` 的 run `51980497409` failure，后续提交修复；当前 HEAD 无失败 |
| 本地 clone | 原先停在旧 Rust 历史的 `1b5943d`（工作区干净），已 `git reset --hard origin/mc-ai` 对齐到 `80766c2` |

`git ls-remote --heads origin` 只有上面两个分支；本地残留的 `codex/crafting-2x2-support`、`nav/continuous-state-fix` 是旧 Rust 时期的本地分支，远端已不存在。

## 2. 代码清单（约 2452 行 Java，含测试）

| 模块 | 依赖 | 内容 | 可复用性 |
|---|---|---|---|
| `mc-ai-api` | 无 | `McAiPlugin`、`PluginDescriptor`（id/version/apiVersion/dependencies/optionalDependencies/capabilities）、`PluginContext`（registerService/findService）、`PluginDependency`、`PluginState`、`PluginCapability`、`PluginApiVersion`、`PluginValidation`、`PluginException` | 插件契约可复用；缺权限、扩展点、动态加载 |
| `mc-ai-core` | 仅 `mc-ai-api` | `PluginManager`：显式注册、依赖图校验、Kahn 拓扑排序（字典序确定性）、启动失败回滚、逆序停止、类型化服务注册表、`findService` | 可复用为插件内核底座 |
| `mc-ai-runtime-api` | 无 | `RuntimeAdapter`、`AbstractRuntimeAdapter`、`RuntimeStateMachine`、`RuntimeState`、`RuntimeEvent`/`RuntimeEventType`/`RuntimeEventListener`/`RuntimeEventDispatcher`、`RuntimeSnapshot`、`RuntimeDescriptor` | 生命周期状态机可复用；**不含**世界快照、方块、实体、输入、移动 |
| `mc-ai-client-fabric` | `mc-ai-api`、`mc-ai-core`、`mc-ai-runtime-api` + Fabric Loom 1.14.10 / MC 1.21.1 / Yarn 1.21.1+build.3 / Fabric Loader 0.18.4 / Fabric API 0.116.17+1.21.1 | `McAiFabricClient` 入口、`FabricRuntimeAdapter`、`McAiRuntimePlugin`、`fabric.mod.json`；测试模式（`-PmcaiTest=1`、`mcai.test=1`）输出 `MC_AI_*` 标记与 `mcai-client-test.json` | 可保留为**可选适配器**；只能做生命周期/会话/维度/tick 跟踪 |
| `tools/` | — | `prepare_client_world.sh`（Fabric server 生成世界）、`run_client_test.sh`（Xvfb + Mesa 软件 GL 跑 Fabric 客户端）、`run_isolated_jar_test.sh`（隔离 Loom 工程加载最终 remap jar）、`check_client_test.py`、`check_mod_jar.py`、`summarize_tests.py` | 真实客户端测试脚手架可复用到 Java Agent 实验 |
| `.github/workflows/ci.yml` | — | `build`（`./gradlew clean build verifyBoundaries --no-daemon`，`-Xlint:all -Werror`，JUnit 汇总，检查 remap jar）、`fabric-client-test`（Xvfb 真实 Fabric 客户端，join world 20 tick 后断开退出）、`fabric-client-jar-test`（隔离工程加载最终 jar 再跑一次） | CI 模式可复用；触发分支需扩展 |

测试文件 3 个，共 30 个 `@Test`：

- `mc-ai-core/.../PluginManagerTest.java`：17
- `mc-ai-runtime-api/.../RuntimeApiTest.java`：8
- `mc-ai-client-fabric/.../RuntimePluginIntegrationTest.java`：5

`mc-ai-api` 没有独立测试目录（校验逻辑由 `PluginManagerTest` 间接覆盖）。本轮没有在本地重跑 Gradle（手机内存限制，见 memory 规则）；以上测试数来自源码 `@Test` 统计，CI 结果以 run `51986627901` 为准。

## 3. 现有 Fabric 模块审计结论

1. **它做了什么**：`onInitializeClient` 启动插件内核并注册 `RuntimeAdapter` 服务；监听 `CLIENT_STARTED`、`END_CLIENT_TICK`、`JOIN`、`DISCONNECT`、`AFTER_CLIENT_WORLD_CHANGE`、`CLIENT_STOPPING`；维护状态机、sessionId、维度、单调 tick 计数、事件序列；`DISCONNECT` 可能来自网络线程，已 `client.execute` 切回主线程；tick 回调做防御性掉线检测；测试模式写 JSON。
2. **它没做什么**：不读玩家/世界/方块/实体，不发输入，不操作方块/容器，不做路径规划，不加载外部插件，不做资源/无画面。
3. **边界合规**：`verifyBoundaries` 禁止纯模块出现 Minecraft/Fabric/GeoPath3D/Rust token，禁止 Fabric 模块出现 geopath3d/rust token；当前全部通过。新增 `mc-ai-geopath` 时边界检查要加"只有该模块可引用 `io.geopath3d`"的规则。
4. **定位判断**：Fabric 模块依赖 Fabric Loader，不能作为"不强制模组加载器"的默认接入；按任务书保留为可选适配器，不删除、不再扩大成主路径。现有 `mc-ai-runtime` 插件和 Runtime SPI 可作为可选适配器的生命周期层。

## 4. 缺口清单（相对联合总任务）

| 任务要求 | 现状 |
|---|---|
| 启动器：版本安装/下载/完整性/Java 管理/配置/启动关闭/状态/日志/崩溃/存档 | 无 |
| 账号认证、服务器连接管理、断线重连 | 无 |
| Bridge：玩家/世界/方块/区块/实体/输入/交互/结果验证 | 无（Runtime SPI 只到生命周期） |
| Java Agent / Instrumentation 接入 | 未研究、未实验 |
| 无画面模式、最小资源下载、能力包/资源包管理 | 无 |
| 内存预算与实测 | 无（只有测试 JSON 里记录 join 时堆占用） |
| GeoPath3D 集成 | 无（现有文档只声明边界） |
| 外部 Agent 工具接口（MCP/JSON） | 无 |
| 任务运行时（程序、循环、条件、暂停/恢复/取消/修改） | 无 |
| 插件发现/安装/更新/卸载/权限/隔离 | 无（Phase 2 明确不做） |
| 配置、日志、诊断 | 无 |

## 5. 技术债务与观察

1. **Runtime SPI 只覆盖生命周期**，直接扩展它承担世界状态会污染纯 Java 边界；建议新增独立 `mc-ai-bridge-protocol`（纯 Java 数据契约）而不是把 Minecraft 数据塞进 `mc-ai-runtime-api`。
2. **CI 触发范围窄**：`push` 只监听 `mc-ai`、`phase1/**`、`phase2/**`，新分支不触发 push CI；走 PR 或扩展 workflow 分支过滤。
3. **测试模式与 Loom `runClient` 绑定**：没有原版（无 Fabric）启动测试脚手架；Java Agent 实验需要新建一套"下载原版 + 启动 + 校验"的 CI 作业。
4. **插件内核无动态加载、无权限、无隔离**：Phase 2 文档已声明；需要单独设计（进程隔离、权限模型、安装/回滚）。
5. **版本固定**：MC 1.21.1、Yarn build.3、Loader 0.18.4、Fabric API 0.116.17 只在 `mc-ai-client-fabric/build.gradle` 里；原版启动器和 Bridge Agent 需要自己的版本/映射表管理。
6. **README/docs 仍描述 Phase 2**：本轮新增 `docs/round1/` 不修改既有文档语义，待方案评审通过后再更新。
7. **`verifyBoundaries` 的 token 检查较粗**（对 `.gradle`/`.java` 文本做 contains），新增模块时注意命名和注释里不要出现禁用词。

## 6. 本轮结论

- 可复用：插件 API/内核、Runtime 状态机与事件模型、Fabric 真实客户端测试脚手架、边界检查思路。
- 需要新建：启动器、Java Agent Bridge、Bridge 协议、任务运行时、外部 Agent 工具层、资源/能力包管理、GeoPath3D 适配模块。
- 不做：不把 Fabric 模块扩成主路径；不在本轮做大规模重构；不修改 GeoPath3D 仓库。

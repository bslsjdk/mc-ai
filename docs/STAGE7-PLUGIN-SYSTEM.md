# 阶段 7 插件系统（进行中）

日期：2026-12-28
分支：`stage5/geopath-adapter`（PR #120）
规范：`docs/round1/PLUGIN_SYSTEM.md`；边界：GeoPath3D `docs/STAGE7-PLUGIN-BOUNDARY.md`（`3f9c4cb`）

## 已实现（mc-ai-core `io.mcai.core.plugin`，28 个 core 测试全过）

- `PluginPermission`：七项权限枚举（`READ_GAME_STATE`…`EXECUTE_SYSTEM`），危险权限标记。
- `PluginFile` / `PluginManifest` / `PluginManifestParser`：plugin.json 解析与校验（id/版本/apiVersion 兼容/entrypoint 格式/文件 sha256/依赖去重）；不依赖 gson（core 内置迷你 JSON 读写器，保持纯模块边界）。
- `PluginGrants`：按插件 id 记录授权（version + contentHash + 权限集），版本/哈希/权限变化后旧授权失效，需重新确认。
- `PluginStore`：受管插件目录 `<root>/<id>/<version>/`，安装（staging + 原子 move + sha256 校验，失败不留半安装）、更新（严格升版本，成功后删旧版本）、卸载（被依赖时拒绝）、启用列表 `.state/enabled.json`、事务日志 `.state/transactions.log`。
- `PluginClassLoader`：child-first（插件 jar 优先，`io.mcai.api` 与 JDK 委托父加载器）；ClassLoader 不是安全沙箱，隔离靠独立进程（后续）。
- `PluginLoader` / `PluginHost`：从安装目录实例化 entrypoint（授权校验后才加载）、注册进 `PluginManager`（依赖排序/失败回滚复用 Phase 1 内核）、`loadEnabled()`、unload 时关 classloader。
- `PluginOperations`：外部 Agent 工具面（`plugin.list/install/update/enable/disable/uninstall`）；enable 需先有匹配授权，disable 清 enabled 标记并卸载但保留文件与授权记录。

## 测试

- `PluginStoreTest`（7）：安装/启用/禁用/卸载、哈希不匹配无残留、缺依赖/重复安装拒绝、被依赖时拒绝卸载、更新替换旧版本（enabled 保留）、manifest 校验（坏 id/未知权限/不兼容 API）、授权在更新后需重新确认。
- `PluginHostTest`（2）：无授权拒绝加载 → 授权后加载/启动/停止（隔离 classloader 内真实 FixturePlugin jar）/卸载；坏 entrypoint 报 PluginException 不残留。
- `PluginOperationsTest`（2）：list/install/update/enable/disable/uninstall 全流程（含 enable 需授权、坏 entrypoint 保持 enabled 标记与 NOT_LOADED 状态）、被依赖时拒绝卸载。

## 工具面补齐（本轮）

- `PluginLog`：按插件 id 的有界日志（256 条上限、新到旧查询、按 id 清理），`PluginHost` 记录加载/启停/卸载与失败原因，不写凭据。
- `PluginToolSurface`：`plugin.get_capabilities`（apiVersion、工具表、权限枚举、已安装能力包）、`plugin.verify`（清单/文件哈希/依赖与危险权限检查）、`plugin.get_errors`、`plugin.request_grant` / `plugin.get_grants` / `plugin.confirmGrant`（危险权限只返回待确认，必须按精确 contentHash 用户确认后才落 grant）、`plugin.check` 校验入口；MCP/HTTP 传输层尚未接线。
- `PluginStore.sha256Public` 供调用方做来源文件哈希校验。
- core 测试 28 → 30 全过（`javac -Xmx512m -Xlint:all -Werror`）。

## 独立插件宿主进程（本轮）

- `PluginHostProcess` + `PluginHostMain`：第三方/AI 插件在独立 JVM 运行，子进程 classpath 只包含 `mc-ai-api`、`PluginHostMain` 和插件自己的 jar；有界堆（32–512 MB）、READY/启动超时（默认 10s）、5s 优雅停止后强杀、stdin/stdout 行协议 START/STOP/PING，日志有界收集。
- `PluginHostMain.IsolatedContext` 不向宿主注册服务、不暴露宿主类、游戏状态或凭据；崩溃只影响子进程。
- 真实子进程集成测试 `PluginHostProcessTest`（31/31 core 测试全过，含 START/STOP 标记验证、坏堆与缺 api jar 拒绝）。
- 注意：当前 `PluginHostProcess` 是独立能力，尚未接入 `PluginHost.load()` 的默认路径；宿主侧运行第三方插件时需由上层用 `apiJar` + `PluginHostMain` 引导 jar 启动。

## MCP/HTTP 传输层（本轮）

- `PluginMcpEndpoint`：JDK `HttpServer` 仅监听 loopback、每进程一次性 bearer token、256KB 请求体上限，端点文件写 `url`/`token`（权限由调用方目录控制）。
- 支持 JSON-RPC `initialize`、`ping`、`tools/list`、`tools/call`、`resources/list`、`resources/read`（`mcai://plugins/capabilities`、`mcai://plugins/grants`）；工具调用结果序列化为 MCP content 文本，`isError` 标明失败并写进有界插件日志。
- 工具表收敛为真实已实现的 13 个（删除尚未落地的 `create_project`/`build`/`test` 占位）。
- `PluginMcpEndpointTest` 真实 HTTP 覆盖鉴权拒绝、initialize、tools/list、tools/call、resources/read、未知方法与缺参；core 测试 31 → 32 全过。

## 独立宿主默认路径（本轮）

- `PluginIsolationConfig`（apiJar + 可选 bootstrapJar + 32–512MB 堆 + ready 超时 + isolated 判定），`PluginHost` 新增构造参数；命中的插件在 `loadEnabled()`/`load()` 时走独立 JVM，授权校验不变。
- `startAll()` 向子进程发 `START`，`stopAll()`/`unload()`/`close()` 发 `STOP` 并关闭子进程；隔离插件状态区分 `LOADED` / `STARTED` / `FAILED`，不注册进主进程 `PluginManager`。
- `PluginHostIsolationTest` 用真实子 JVM 覆盖无授权拒绝、默认加载路径、START/STOP 标记与状态流转；core 测试 32 → 33 全过。
- 说明：子进程与宿主之间的权限 RPC 边界仍待接入（当前子进程只看到 api + 自己的 jar + PluginHostMain，生命周期命令走 stdin/stdout）。

## AI 插件工具链（本轮）

- `PluginDeveloperTools`：`plugin.create_project` 生成 mc-ai-api 模板工程（主类 + 自测类 + 占位 manifest）、`plugin.build` 用 JDK 编译器（≤64 源文件、60s 超时、`-Xlint:all -Werror`）打包 `plugin.jar` 并把真实 sha256 写回 manifest、`plugin.test` 独立类加载器运行生成的自测、`plugin.check` 检查清单/文件哈希/API 兼容/依赖/已安装冲突。
- 工具表恢复为 16 个真实工具，经 `PluginToolSurface` 与 `PluginMcpEndpoint` 对外可用。
- `PluginDeveloperToolsTest` 端到端覆盖 create_project → build → test → check → install → request_grant/confirm_grant → enable → disable → uninstall；core 测试 33 → 34 全过。
- 注意：`plugin.test` 只运行插件自测，不执行真实客户端集成测试；该边界保持只有授权后在受控流程里才能进真实客户端。

## 隔离插件权限 RPC 边界（本轮）

- `mc-ai-api` 新增零依赖接口 `PluginHostRpc`（`call(method, argsJson) -> json`），隔离子进程通过 `PluginContext.findService(PluginHostRpc.class)` 获取；`PluginHostMain` 以 `RPC`/`RPC_RESULT` 行协议转发给宿主。
- `PluginRpcBroker` 在宿主侧做默认拒绝的权限门禁：`game.read_state→READ_GAME_STATE`、`game.control_player→CONTROL_PLAYER`、`files.read→ACCESS_FILES`、`config.modify→MODIFY_CONFIG`、`system.execute→EXECUTE_SYSTEM`；未授权/未知能力返回 `DENIED` 并写有界日志，后端数据由 `PluginRpcBroker.Backend` 注入，传输层不携带游戏数据。
- `PluginIsolationConfig` 增加可选 backend；`PluginHost` 为每个隔离插件构造 broker 并传给子进程。
- 新增 `PluginRpcBrokerTest`（2 项）与 `PluginHostIsolationTest.hostRpcIsPermissionGatedForIsolatedPlugins`（真实子 JVM：授权插件拿到后端结果、未授权插件拿到 DENIED 且不触达后端）；core 测试 34 → 37 全过。

## 权限授权确认流（本轮）

- `PluginGrantRequests`：外部 Agent 调用 `plugin.request_grant` 只生成 `PENDING` 请求（带 requestId、版本、contentHash、权限、10 分钟过期、最多 64 条待处理）；同一插件待处理时复用请求。
- UI 层接口 `approveGrant(requestId)` / `denyGrant(requestId)`，批准时重新核对已安装 contentHash，变化则标记 `STALE` 并拒绝；拒绝/过期后不可再批准。
- MCP 工具表移除可被外部 Agent 自行调用的 `plugin.confirm_grant`，新增只读 `plugin.get_grant_requests`，授权仍只能由 UI 层点确认。
- `PluginGrantRequestsTest`（批准/拒绝/过期/哈希变更）与更新后的工具面、工具链测试全过；core 测试 37 → 39。

## 真实客户端插件验收（本轮）

- `PluginDevCli`（`mc-ai-core` application 入口）提供 create-project / build / test / check / install [--approve] / enable，用于自动化环境走完整创建→构建→自测→检查→安装→授权→启用流程。
- `mc-ai-client-fabric` 启动时读取 `-Dmcai.plugins.dir`：用 `PluginStore` 扫描、`PluginHost` 逐插件授权加载并启动（单个失败不影响其它插件和客户端），关闭时停止释放；输出 `MC_AI_PLUGIN_HOST_READY`、`MC_AI_PLUGIN_STARTED id=...`、`MC_AI_EXTERNAL_PLUGINS_STOPPED` 标记。
- CI 新增 `plugin-client-probe` job：构建 CLI → 生成示例插件 `example.client` 并 build/test/check → `install --approve` → Xvfb 真实 Fabric 客户端带插件目录启动 → 校验插件加载/启动/停止标记。
- 云端 run `52272240099` / `52272234302` 的 `plugin-client-probe` 均 success（build 也绿；其余探针当时在跑）。

## 安全边界审计（本轮）

- 详见 `docs/PLUGIN-SECURITY-BOUNDARY.md`：独立 JVM 提供故障/资源隔离与 API 级权限门禁，但不是安全沙箱；子进程环境变量已清空（新增 `PluginHostEnvironmentTest`，core 测试 39 → 40 全过）；文件/网络/子进程无 OS 级限制，未审核插件在 OS 级隔离可用前不应视为安全可执行。
- 可信插件（同进程）与受限插件（独立 JVM）在产品文档中分开描述。

## 尚未做（阶段 7 剩余）

- 示例视觉/音频能力包的真实客户端按需安装验收。
- `mc-ai-geopath` 对接 GeoPath3D 0.4.0 扩展接口（`PlanningExtension`）；0.4.0 pin 已切换并完成真实客户端 CI（run `52279919167` / `52279913761` 全成功），扩展注册待接入，协议 1.0。

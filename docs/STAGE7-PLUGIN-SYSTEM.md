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

## 尚未做（阶段 7 剩余）

- MCP/HTTP 工具接线（`plugin.get_capabilities`、`plugin.get_errors`、resources 能力包）。
- 独立插件宿主进程（AI 生成/第三方插件隔离），当前同进程 child-first loader。
- AI 生成插件模板/编译/测试工具链（`plugin.create_project`/`plugin.build`/`plugin.test`/`plugin.check`）。
- 日志按插件 id 收集与查询；权限授权的 UI 确认流（当前由测试/调用方直接写 grant）。

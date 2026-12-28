# 插件安全边界审计（阶段 7）

日期：2026-12-28。范围：`mc-ai-core` 的 `PluginHostProcess` / `PluginHostMain` / `PluginRpcBroker` / `PluginIsolationConfig` / `PluginGrantRequests`。

## 结论

当前实现提供的是**故障与资源隔离 + API 级权限门禁**，不是安全沙箱。

| 插件类型 | 执行方式 | 能依赖的保证 | 不能宣称的保证 |
|---|---|---|---|
| 可信插件（内置 / 经人工审核） | 宿主同进程，child-first `PluginClassLoader` | 清单校验、授权记录（contentHash 绑定）、生命周期回滚、日志 | 同进程插件可访问完整宿主 JVM，权限枚举只是 API 约定 |
| 受限插件（第三方 / AI 生成） | 独立 JVM `PluginHostProcess` | 独立地址空间与崩溃隔离；classpath 仅 `mc-ai-api` + 自身 jar + `PluginHostMain`；堆/直接内存 32–512MB 有界；清空继承环境变量；宿主能力只能经 `PluginHostRpc` → `PluginRpcBroker` 默认拒绝 | 独立 JVM 不是安全沙箱：插件仍以宿主用户身份运行，可直接读写文件、访问网络、启动子进程 |

因此：**在没有 OS 级隔离（独立低权限用户 / 容器 / seccomp / 只读挂载 / 禁网）之前，不应把不可信插件当作可安全执行。** 独立 JVM 与 `-Xmx` 只能防故障和部分内存失控，不能防恶意代码。

## 威胁模型与逐项检查

对手：恶意或 AI 生成的插件代码（可编译任意 Java、可调用 JDK 与 `mc-ai-api`）。资产：宿主/用户文件与凭据、网络身份、宿主进程、游戏状态与操作权限。

| 威胁 | 当前控制 | 实测/代码依据 | 残余风险 |
|---|---|---|---|
| 读取宿主环境变量、凭据 | `PluginHostProcess` 启动子进程前 `builder.environment().clear()`，不传 `GITHUB_TOKEN`/`HOME`/`PATH`；测试标记改为 `-D` 参数 | `PluginHostEnvironmentTest` 断言 `envSize=0` 且无 GITHUB_TOKEN/HOME/PATH | 同用户插件仍可读宿主文件（如 `~/.dsh/.credentials.yaml`）与同用户 `/proc` 中可读内容 |
| 直接读写文件系统 | `ACCESS_FILES` 仅约束 RPC `files.read`；没有 OS 级文件限制 | `PluginRpcBroker.CAPABILITIES` | 插件可绕过 RPC 直接用 `java.nio.file` 访问任意宿主可读写路径 |
| 直接访问网络 | `DOWNLOAD_RESOURCES` 仅约束 RPC；没有网络隔离 | 同上 | 插件可直接打开 Socket/HTTP，外传数据或下载载荷 |
| 启动其他进程 | 无限制 | — | 插件可用 `ProcessBuilder` 启动任意子进程（含 fork 压力） |
| 绕过权限 RPC 调用宿主能力 | 宿主游戏/配置/文件能力只在 `PluginHostMain` 内经 `PluginRpcBroker.handle()` 提供，按清单授予权限默认拒绝；未知能力/未授权返回 `DENIED` 并记日志 | `PluginRpcBrokerTest`、`PluginHostIsolationTest.hostRpcIsPermissionGatedForIsolatedPlugins` | 插件无法伪造宿主调用，但仍可自行实现等价副作用（文件/网络/进程） |
| 内存/直接内存失控 | `-Xmx{heap}m` 与 `-XX:MaxDirectMemorySize={heap}m`，范围 32–512MB；提前/就绪错/停止超时（5s 优雅后强杀）；日志有界 256 条 | `PluginHostProcessTest`、`PluginHostIsolationTest` | CPU、线程数、子进程和本地内存未限制 |
| 崩溃牵连宿主 | 独立 JVM 崩溃只标记该插件 `FAILED`/记日志，不影响宿主和其它插件 | 隔离加载/卸载测试 | 同进程可信插件崩溃会牵连宿主（设计上仅用于可信插件） |
| 危险权限自行批准 | 外部 Agent 只能 `plugin.request_grant` 生成 `PENDING`（10 分钟过期、最多 64 条）；批准/拒绝只能由 UI 层 `approveGrant`/`denyGrant` 调用；MCP 工具表不暴露 `confirm_grant`；批准时重核 contentHash，变更标 `STALE` | `PluginGrantRequestsTest`、`PluginToolSurfaceTest`、`PluginMcpEndpointTest` | UI 层自身的鉴权取决于宿主界面；grant 仅按权限名字校验，不限制插件绕过 RPC 的直接能力 |

## 当前限制方案与未做

- 已做：清空子进程环境变量、独立 classpath、堆/直接内存上限、超时与强制停止、日志上限、默认拒绝的 RPC 权限表、请求/确认分离的授权流程、独立 JVM 故障隔离。
- 未做（需按真实运行平台验证后选择实现，不在本机引入无效伪沙箱）：
  - Linux/Android 上的 OS 级隔离：专用低权限用户、容器/namespace、seccomp、只读挂载、禁用网络、cgroup 内存/CPU/进程数限制；
  - 每次插件执行的完整审计与可回滚的沙箱镜像；
  - Java `SecurityManager`（JDK 21 已弃用/默认禁用，不作为长期方案）。
- 产品文档与对外口径必须写清：**“独立 JVM / 内存上限 / 权限 RPC = 资源与 API 边界，不是安全沙箱”**；需要运行不可信插件时，先由宿主/平台提供并验证 OS 级隔离，再开放给未审核插件。

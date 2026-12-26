# 阶段 2 · mc-ai 最小启动器

- 状态：**已实现并通过真实原版客户端 CI 验证**（2026-12-27）
- 模块：`mc-ai-launcher`（纯 Java，只依赖 Gson；不依赖 Minecraft/Fabric/GeoPath3D）
- 基线：`mc-ai` @ `c568b46`（第一轮文档合并后）

## 1. 已实现

| 能力 | 实现 |
|---|---|
| 版本清单/版本 json | 拉取 Mojang `version_manifest_v2.json`，解析 1.21.1 风格 `arguments`/`libraries`/`downloads`/`assetIndex`/`javaVersion`/`logging` |
| 规则求值 | `rules` 按 OS 名/架构/版本与 features 求值（allow/disallow） |
| 原版客户端下载安装 | 客户端 jar、按规则筛选的 libraries（含 LWJGL natives 库）、资源索引、全部资源对象、log4j 配置，逐文件 SHA-1/大小校验，临时文件 + 原子替换 |
| 可选服务端 jar | `install --server` 下载同版本官方 server jar（用于测试世界生成） |
| Java 环境管理 | 检测 `JAVA_HOME`/`PATH` 的 Java 与版本号；`java-install` 从 Adoptium 下载 Eclipse Temurin JRE、SHA-256 校验、解压、校验可执行；`java-list` 列出系统/受管运行时；启动时按版本 `javaVersion.majorVersion` 选择 |
| 游戏配置管理 | `mc-ai-config.json`：profile（版本、游戏目录、Java 路径、内存、JVM 参数、服务器）与服务器地址列表 |
| 启动参数构造 | 按版本 json 构造 classpath、JVM 参数（含 natives/library path、log4j 配置）、主类与游戏参数，替换全部占位符；支持额外 JVM/游戏参数 |
| 客户端启动/退出 | `ProcessBuilder` 启动原版 `net.minecraft.client.main.Main`；stdout/stderr 重定向到日志；写 session 文件（pid/日志/游戏目录/版本/时间）；`stop` 发送终止并等待退出；`status` 查询存活；启动器退出时清理子进程 |
| 日志/崩溃 | 有界日志尾部读取（256 KiB/指定行数）；崩溃检测（Minecraft Crash Report、JVM fatal error、main 异常、OOM、非零退出码；SIGTERM/SIGINT 不算崩溃） |
| 账号 | 离线测试账号（`OfflinePlayer:<name>` 生成 UUID，token `0`，`legacy` 类型）；仅用于本地单人/离线测试；正版微软认证**未实现**（见 §3） |
| 服务器地址 | 配置保存/列出；启动参数 `--server host:port` 转成 1.21.1 的 `--quickPlayMultiplayer host:port`（未在 CI 验证连接） |
| 可选 Fabric | 不安装、不依赖；原版启动路径与 Fabric 模块互不影响 |

CLI 入口：`mc-ai-launcher`（`./gradlew :mc-ai-launcher:installDist` 生成 `build/install/mc-ai-launcher/bin/mc-ai-launcher`），命令见 `Main --help`。

## 2. 验证证据

CI workflow `Java CI` 的 `launcher-vanilla-test` 作业（脚本 `tools/run_launcher_vanilla_test.sh`）：

1. `install --version 1.21.1 --server`：下载并校验客户端 jar、56 个适用 libraries、3913 个资源对象、log4j 配置、server jar。
2. `java-install --major 21`：下载并校验 Temurin JRE 21，`java-list` 列出；客户端用该受管 Java 启动。
3. 用官方 1.21.1 server jar 生成单人世界并复制到 `saves/world`。
4. Xvfb + Mesa 软件 GL 下用启动器启动**原版**客户端（无 Fabric），离线测试账号，`--quickPlaySingleplayer world`。
5. 日志出现 `Tester joined the game`、`Time elapsed:`、`Loaded 2 advancements` → 确认进入世界。
6. `stop --session` → 客户端退出（exit 143），`status` 显示 `alive: false`；日志无崩溃报告。
7. 结论：`vanilla client test passed`。

对应 CI：`Java CI` run `52009624679`（提交 `3ac95e1`，`launcher-vanilla-test` job `160808950384`）success；build job `160808696116` success。
（首次跑通为 run `52008437571`；`52009624679` 追加了受管 Java 安装并在启动时实际使用：`installed java 21 at .../root/java/temurin-21-linux-x86_64/bin/java`。）

## 3. 未实现/未验证（如实记录）

- **微软正版认证流程未实现**：目前只能离线账号；连接正版多人服务器需要后续实现设备码 OAuth → Xbox Live → XSTS → Minecraft services，并做真实账号验证。`launch` 不带 `--offline` 时明确返回 `AUTH_NOT_IMPLEMENTED`，不伪装支持。
- **连接多人服务器未在 CI 验证**：`--quickPlayMultiplayer` 参数已按 1.21.1 支持的方式生成，但没有跑真实连接测试；阶段 4 补。
- **无画面/最小资源**未做（阶段 3）；当前启动会下载全部 3913 个资源对象并正常初始化渲染/音频（CI 用 Xvfb + Mesa 软件 GL）。
- **Java 安装**只在 CI Linux x64 上验证；macOS/Windows 的 zip 解压分支未实测。
- 内存实测未做（阶段 3/8）；CI 里内存参数仅 512 MB 用于跑通。
- 多版本并行安装/切换、世界存档管理、崩溃报告上传等仅做了基础或未做；按后续阶段补。

## 4. 下一步（阶段 3）

按 `docs/round1/BRIDGE.md` E1–E8、`HEADLESS_RESOURCES.md` R1–R5、`MEMORY_PLAN.md`：Java Agent 注入实验、无画面/静音注入、最小资源集合、内存基准。

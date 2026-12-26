# 第一轮交付：mc-ai 侧报告与方案索引

- 日期：2026-12-27
- 基线：`bslsjdk/mc-ai` 默认分支 `mc-ai` @ `80766c2`
- 范围：联合任务书阶段 0（仓库审计）与阶段 1（架构与接口协商）的 mc-ai 侧交付；本轮不做大规模重构
- 对方仓库：`bslsjdk/GeoPath3D`（Agent A 负责，mc-ai 未修改）

## 交付物对照（联合任务书 §14）

| # | 要求 | 本文档 |
|---|---|---|
| 1 | 两个仓库的实际现状报告 | mc-ai 侧：`STATUS-AUDIT.md`；GeoPath3D 侧由 Agent A 提交 |
| 2 | 完整系统架构 | `ARCHITECTURE.md` §2–§6 |
| 3 | 两个 Agent 的职责边界 | `ARCHITECTURE.md` §4（含三个待协商点） |
| 4 | Bridge 技术方案 | `BRIDGE.md`（Java Agent 主路线 + 实验矩阵 E1–E8） |
| 5 | 原版客户端启动与联网方案 | `BRIDGE.md` §4 + `ARCHITECTURE.md` §3 |
| 6 | 无画面与最小资源方案 | `HEADLESS_RESOURCES.md` |
| 7 | 1GB 内存预算及实测计划 | `MEMORY_PLAN.md` |
| 8 | GeoPath3D 与 mc-ai 的接口协议 | `GEOPATH3D_INTERFACE.md`（低层 rev2 已确认；高层 §7/§8 待补） |
| 9 | 插件系统接口方案 | `PLUGIN_SYSTEM.md` |
| 10 | 分阶段开发路线 | `ARCHITECTURE.md` §7 |
| 11 | 当前技术风险及验证办法 | `ARCHITECTURE.md` §8 |

外部 Agent 工具接口（联合任务书 §10）：`AGENT_API.md`。

## 版本兼容方案（汇总）

| 边界 | 版本载体 | 兼容规则 |
|---|---|---|
| 外部 Agent ↔ mc-ai | `protocolVersion`（JSON/MCP），初始 `1.0` | major 不兼容；minor 只增可选字段/工具；启动协商，不兼容明确报错 |
| mc-ai ↔ GeoPath3D | GeoPath3D jar `ProtocolVersion` 常量 + MANIFEST + 契约文档；制品 `0.1.0` 起步，定稿锁协议 `1.0`，联调通过后发 `1.0.0` | 只依赖固定版本 jar + SHA-256；启动校验 major；不静默降级 |
| mc-ai 控制进程 ↔ Bridge Agent | Bridge 帧协议 `protocolMajor.protocolMinor`，握手校验 major，minor 取能力交集 | 不兼容拒绝启用 Bridge 并报 `BRIDGE_VERSION_MISMATCH` |
| 插件 ↔ mc-ai | `PluginApiVersion`（现有：同 major、minor ≤ 当前） | 现有规则沿用；插件描述符带权限与依赖版本范围 |
| Minecraft 版本 | 启动器版本清单 + 映射表带 `gameVersion`/`protocolVersion`/映射哈希 | 版本不匹配拒绝启用 Bridge 钩子；不猜混淆名 |
| 无画面/资源能力包 | 包清单带 `version`/`gameVersion`/文件哈希/依赖 | 校验后启用；可卸载/恢复默认 |

## 本轮明确未做/未验证

- Java Agent 注入、无画面、最小资源、内存实测：只有方案与实验计划（阶段 3 执行），**没有任何"已通过"结论**。
- 启动器、Bridge、任务运行时、工具层、动态插件：未实现（阶段 2–7）。
- GeoPath3D 契约 rev3 已双方确认（`a88f2a6` 合入 `bootstrap`，含 GoalSpec/移动模式/PlanOutput/程序/交互规划接口）；`v0.1.0` 制品发布中，发布后核对 SHA-256 并固定版本。
- 本地没有重跑 Gradle（手机内存限制）；现有代码状态以云端 CI run `51986627901`（success）和源码审计为准。

## 下一步（等待评审）

1. 用户/评审确认本轮方案后，进入阶段 2：`mc-ai-launcher` 最小启动器（真实启动原版 1.21.1，不依赖 Fabric）。
2. 阶段 3 按 `BRIDGE.md` E1–E8 与 `HEADLESS_RESOURCES.md` R1–R5 做真实实验并提交日志/CI 链接。
3. 阶段 5 接入 GeoPath3D 时，按含 `Capabilities`/`PlanOutput` 的版本升级固定依赖并核对 SHA-256。

[![](https://img.shields.io/badge/powered_by-dsh-4D6BFE?style=flat-square&logo=deepseek&logoColor=white)](https://github.com/deepseek-ai/deepseek-harness)

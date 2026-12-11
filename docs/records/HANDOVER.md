# 最新检查点 — 2026-12-11 13:50 +05:00（PR #46 已合并；PR #47 方块实体同步验收中）

## 当前真实主线

- 仓库：`bslsjdk/mc-ai`。
- 当前开发主线：`mc-ai`，HEAD `674c315f7c429decc55f44c5a759366ca537972a`。
- 旧 `main` 仍是 `9b7e93535d658cc6484503e9fa1ddfff88d3ffee`；不要切回旧分支，不要重置或强推。
- Python 参考实现仍在 `qoder/general-session-oqp6b7`，作为行为 Oracle；长期交接仍在 `qoder/records`。

## 本轮已完成 — PR #43/#44/#45/#46

以下 PR 均已合并到 `mc-ai`：

- PR #43 `feat(nav): add vanilla 1.21.1 block-outline raycasting`，合并于 2026-12-10。
- PR #44 `test(agent): verify raycast_target against live Minecraft 1.21.1`，合并于 2026-12-11 03:41 UTC。
- PR #45 `feat(nav): reproduce vanilla positional outline offsets`，合并于 2026-12-11 07:22 UTC。
- PR #46 `feat(nav): raycast bounded out-of-cell outlines`，合并提交 `674c315f7c429decc55f44c5a759366ca537972a`。

PR #46 的最终 head 是 `d9059e1e692b4caf4ca11a4a2e91133842cc566d`，五项 workflow 全部 success：Rust Core、Navigation Core、Agent Tool Runtime、Navigation Client Adapter、Live Minecraft Server。真实服务器探针验证南向活塞头的 -Z 越界杆，从相邻方块单元瞄准，检查 block/state/face/hit point。测试位置经过生成形状表复核：state 2033 的杆延伸到所属方块 z=-0.25，故从相邻 -Z 单元观察，命中面为 north，世界 z=3.75。曾经的 +Z 测试方向是错误的，已修正后才合并。

PR #46 的射线实现：
- 生成表在加载时推导每轴最大正/负越界边界。
- DDA cell 的候选 owner 限定在 3x3x3 邻域。
- broad phase 使用候选方块在当前 DDA cell 内的实际 protrusion slab，而不是整块扩张盒；再由精确 AABB 和位置偏移计算 narrow phase。
- 找到最近命中后缩短后续候选的射线区间。
- 未加载且确实可能影响射线的候选仍 fail-closed；与越界 slab 不相交的未加载邻居不应制造误报。
- 位置依赖的 bamboo 对角越界有固定坐标回归测试。
- `raycast_target` 只读，不发送移动或交互包；position-less `outline()` 对越界状态继续 fail-closed。

## 当前开发 — PR #47：Block Entity snapshots

- PR：`https://github.com/bslsjdk/mc-ai/pull/47`。
- 分支：`feat/world-block-entity-state`。
- 当前 head：`a74ac4893d3c5cd87e9d862487e286583abb154c`。
- base：`mc-ai` HEAD `674c315f7c429decc55f44c5a759366ca537972a`。
- PR 仍为 Draft、Open、mergeable；尚未合并。

实现内容：
- `WorldState` 保存按绝对 `BlockPosition` 索引的 `BlockEntitySnapshot`，包含原始 block-entity type ID 与可选 NBT `Value`。
- `map_chunk.blockEntities` 以 chunk-local X/Z、absolute Y 解码，转换为绝对世界坐标。
- `tile_entity_data` 增量更新相同快照。
- 完整 chunk 替换时清理该 chunk 的旧 block entities；chunk unload 时清理；不允许在未加载 chunk 中产生 orphan snapshot。
- 校验 chunk-local X/Z 范围、坐标乘加溢出、维度 Y 范围；异常 chunk block-entity 元数据在 chunk 插入前拒绝，避免部分修改。
- NBT 为 null 时明确保留为 `None`，不伪造空 compound。
- 新增负 chunk 坐标、增量更新、chunk replacement、unload、unloaded update、null NBT、非法 local 坐标和越界 Y 测试。

### PR #47 最新 head 的 CI 证据

- Rust Core run `48747988037`：success。
- Agent Tool Runtime run `48747988128`：success。
- Navigation Client Adapter run `48747988103`：success。
- Live Minecraft Server run `48747988031`：仍 in_progress；Rust live protocol integration 已 success，AgentSession live outline raycast probe 已 success，Python reference-client probes 正在运行。**不得把 Live workflow 标记为整体 success，直到 probes、cleanup 和 job 全部终态。**
- 早期 head 的 rustfmt 失败已逐条修正；最新 head `a74ac48` 的 Rust Core Format/Test/Lint 已通过。不要把旧 SHA 的格式失败误记为最新 head 失败。

下一步：
1. 轮询 Live run `48747988031`，确认 Python reference-client probes、cleanup、job 终态。
2. 如果最终 success，重新读取 PR #47 head、base、mergeable 和 checks；head 必须仍是 `a74ac4893d3c5cd87e9d862487e286583abb154c`。
3. 将 PR #47 标记 ready，再以 expected-head SHA 合并；若 Live 失败，先读 job logs，修真实根因。
4. PR #47 仅完成 block entity 数据传输与存储，不代表 Shulker 动态轮廓已完成。

## 下一项研究 — Shulker Box 动态 OUTLINE

mcsrc.dev 的 1.21.1 Shulker 类页面在当前检索环境无法读取，已按既定回退规则使用 1.21.1 Yarn decompiled reference：
- `https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/block/ShulkerBoxBlock.java`
- `https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/block/entity/ShulkerBoxBlockEntity.java`
- `https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/entity/mob/ShulkerEntity.java`

已核实的行为：
- `ShulkerBoxBlock.getOutlineShape` 从位置读取 `ShulkerBoxBlockEntity`；有 BE 时使用 `getBoundingBox(state)`，没有 BE 时回退 full cube。
- `ShulkerBoxBlockEntity.getBoundingBox` 使用 `ShulkerEntity.calculateBoundingBox(1.0F, facing, 0.5F * animationProgress)`；最大向 facing 方向扩展 0.5 block。
- `onSyncedBlockEvent(type,data)` 仅在 type=1 时更新 viewerCount；data=1 开始 OPENING，data=0 开始 CLOSING。
- 每个 client block-entity tick，OPENING progress 增加 0.1，达到 1 后 OPENED；CLOSING 减少 0.1，达到 0 后 CLOSED。getAnimationProgress(delta) 在 prev/current progress 之间插值。
- Shulker BE 的 NBT read/write 处理 inventory/loot table，没有把 animation progress 写入 NBT。因此 tile_entity_data 快照本身不足以恢复打开动画；还需要处理 `block_action` / synced block event，并有明确的 client tick/插值模型。
- `block_action` 协议字段为 location、byte1、byte2、blockId；对 Shulker 的 type=1、data=viewerCount 的映射来自上述 1.21.1 参考实现。实现时仍要用 pinned protocol schema 和真实服务器探针复核。
- 不得把 collision shape 当 outline shape；Shulker 的动态 outline 必须从 BE animation progress 和 facing 得出。

下一阶段推荐顺序：
1. PR #47 合并后，单独开 `feat/nav-shulker-outline-context`。
2. 先实现并测试 block_action 的只读 world-state 记录及 Shulker 动画状态机；用显式 tick 输入做确定性测试，避免用每个网络 packet 假装一个 game tick。
3. 把动画状态接入 `OutlineTable::raycast` 的显式上下文；无 BE/无事件/状态不确定时 fail-closed 或按 Vanilla 的 full-cube fallback 明确处理。
4. 用 1.21.1 disposable server 测试 closed、opening、opened、closing 四种状态、六个 facing、越界命中位置与插值边界。
5. 只有 server probe 与 reference-client 结果一致后，才声称 Shulker 动态 outline 完成。

## 并行 Agent / branch 状态（以本轮 GitHub compare 为准）

所有比较基于当前 `mc-ai` HEAD `674c315`：

- `feat/agent-mining-tools`：ahead 0 / behind 114，已在主线；不 cherry-pick。
- `feat/agent-block-placement`：ahead 0 / behind 104，已在主线；不 cherry-pick。
- `feat/agent-interaction-tools`：ahead 0 / behind 100，已在主线；不 cherry-pick。
- `feat/agent-inventory-tools`：ahead 0 / behind 120，已在主线；不 cherry-pick。
- `feat/agent-look-at-block-current`：ahead 0 / behind 52，已在主线；不 cherry-pick。
- `feat/agent-terrain-survey-current`：ahead 0 / behind 88，已在主线；不 cherry-pick。
- `feat/agent-outline-raycast`：ahead 0 / behind 15，PR #43 已合并；不重复合并。
- `feat/raycast-positional-offsets`：ahead 9 / behind 4，PR #45 已合并；保留历史分支，不把分叉提交重新合并。
- `integrate/mining-break-delta-current`：ahead 0 / behind 235，已在主线；不 cherry-pick。
- `fix/nav-overhanging-colliders-current`：ahead 0 / behind 226，已在主线；不 cherry-pick。
- `feature/crafter-3x3`：ahead 1 / behind 294；PR #4 已关闭且未合并。保留其唯一独有提交，不能直接合并旧分支；先与主线做三方核对。
- `fix/crafter-partial-property-validation`：ahead 0 / behind 263；PR #5 已合并，不重复移植。
- `qoder/general-session-oqp6b7`：ahead 0 / behind 862；Python Oracle 历史分支，无独有提交。
- `qoder/records`：ahead 105 / behind 862，仅保存记录文件；不得合并到功能主线。
- 旧 `main` SHA `9b7e935`，不要切换开发目标。
- 只按分支、提交、PR、Actions 记录协作状态；不要仅凭 GitHub 作者账号猜测背后是哪一个 Agent。

## 本轮纪律

- PR #46 已完成合并，PR #47 仍未合并。
- Rust Core、Agent Runtime、Navigation Client Adapter、Live Server 是不同证据等级，分别记录。
- Live Rust probe success 不等于整个 Live workflow success；必须等待 Python reference probes 和 cleanup。
- 每个独立功能及时合并；不得覆盖其他 Agent 的独有分支。
- 本节为当前最新检查点；下面旧检查点保留为历史记录，不再代表当前 HEAD。

---

# 最新检查点 — 2026-12-10（Terrain survey 已合并；Block search PR 验收中）

## 当前真实主线
- 仓库：`bslsjdk/mc-ai`；默认开发分支：`mc-ai`。
- 主线 HEAD：`6b247c29b4131526473fe6104b76d58520dc59aa`。
- PR #35 Terrain Survey 已合并，merge commit 即当前 HEAD；不要再将 `feat/agent-terrain-survey-current` 标记为待合并。
- 本检查点没有重置、强推或覆盖任何现有分支。

## PR #35 — Terrain survey 已正式完成
- PR：`https://github.com/bslsjdk/mc-ai/pull/35`。
- 最终功能分支 head：`c2c55e2c91090a5cb49f519f5ebd7139affda229`；合并提交：`6b247c29b4131526473fe6104b76d58520dc59aa`。
- 设计：只读地形观察，默认半径 3、范围 0..=8；使用导航的真实碰撞形状；返回 surface/drop/pit/step/climbable/liquid/hazard/unknown facts；未加载区域不作空气推断；不发移动或交互包。
- 原 PR Navigation CI 失败根因是 `survey.rs` 重复定义同一测试（E0428）；删除重复测试后在最终 head `c2c55e2` 上，Rust Core、Agent Tool Runtime、Navigation Core、Navigation Client Adapter、Live Minecraft Server 五项全绿。
- 合并后的主线 push workflows：Navigation Client Adapter run `48593302945`、Agent Tool Runtime `48593302808`、Navigation Core `48593302643` 均 success。

## PR #36 — Bounded named block search（当前待 Live 终验）
- PR：`https://github.com/bslsjdk/mc-ai/pull/36`。
- 功能分支：`feat/agent-block-search-current`。
- 当前 head：`1afccd5c8f6d2707a4f5c29fdc6e5e0e6397ac06`；base：`mc-ai` HEAD `6b247c29b4131526473fe6104b76d58520dc59aa`；compare ahead 11 / behind 0；PR open、mergeable true，尚未合并。
- 功能：Agent 新增只读 `find_blocks` 工具，按 Vanilla 1.21.1 方块名解析 pinned `blocks.json` 的 state-ID inclusive ranges；接受裸名称和 `minecraft:` 前缀；未知/Modded 名称明确报错。
- 限制：1..=16 种目标名；水平半径 0..=12；Y offset 各在 -16..=16、纵向跨度最多 16；最大扫描体积为 `(2*12+1)^2 * 17 = 10,625` cells；默认半径 8 对应 `17*17*17 = 4,913` cells；输出最多 64 个 nearest-first 候选。
- 结果：精确 block name/state ID/坐标/水平距离，另有 `matches_total`、`returned`、`truncated`。
- 完整性：新增 `ScanReport` 与 `find_ranges_with_stats`，统计 `known_cells` / `unknown_cells`；Agent 输出 `complete = (unknown_cells == 0)`。因此“0 个匹配且 complete=false”只能说明已知区域没匹配到，不能推断整个体积不存在目标。测试覆盖 known/unknown 计数不把 unknown 当空气。
- 性能边界：旧 `find` / `find_ranges` 保持原来的快速路径，不承担额外的 known/unknown 计数；只有 Agent 明确请求报告时才维护统计。统计路径单次遍历同时查找和计数，无第二次全 volume 扫描。
- 单元测试覆盖名称解析/去重、边界验证、volume、nearest-first、limit 截断、unloaded cell accounting、坐标溢出、完整性标志。

### PR #36 当前 head 的 CI 证据
- Rust Core run `48595318866`：success（Format/Test/Lint 全通过）。
- Agent Tool Runtime run `48595318969`：success（Format/Clippy/Tests 全通过）。
- Navigation Client Adapter run `48595318943`：success。
- Navigation Core run `48595319006`：success（Format/Clippy/tests/无 build artifacts 全通过）。
- Live Minecraft Server run `48595319126`：Rust live protocol integration 已 success；截至本检查点，Python reference-client probes 正在运行，workflow 尚未结束。**不得把它写成完整 Live success，也不得仅凭 Core/Agent/Navigation 单测合并 PR。**
- 较早 head `67e7c0f` 的 Navigation Core run `48594887564` 失败仅是 `rust/nav/src/lib.rs` re-export 的 rustfmt 排版；后续 commit `4271138` 已修复，最新 head `1afccd5` 的 Navigation Core run 已通过。
- 更早 head `941104a` 的 Agent Runtime 曾因 `find_ranges` origin 类型从 `[f64;3]` 改为 `(f64,f64,f64)` 后成功；当前 head `1afccd5` 上 Agent Runtime 全绿。旧 SHA 上的失败/取消不代表当前 head 失败。

## 并行 Agent / branch 保护
- `qoder/records` 只保存交接文档与协议笔记，不承载功能代码。
- `qoder/general-session-oqp6b7` 保留 Python reference client 和 live probes，作为行为 Oracle；不能把 Python probe 通过当作 Rust Agent 专有工具通过。
- GitHub 分支列表包含 `feat/*`、`fix/*`、`integrate/*`、`nav/*`、`rust/*`、`test/*` 与 Qoder 工作分支。提交作者账号不能证明背后实际是哪一个 Agent；只按 branch、commit、PR、Actions 记录，不猜测身份。
- 旧分支 `feat/agent-block-search` 是早期从旧主线创建的过期探索分支；当前有效功能分支是 `feat/agent-block-search-current`。不要将旧分支合并或重置。
- 旧 `nav/core`、`nav/physics-verified`、`feature/crafter-3x3` 等分支仍须按历史 HANDOVER 的对比规则处理，不能直接合并。

## 下一步执行顺序
1. 轮询 PR #36 的 Live run `48595319126`，直到 Python reference probes、cleanup 和 workflow 整体终态确定。
2. 若 Live workflow success，重新读取 PR #36 head/mergeable，校验仍是 `1afccd5`，再以 expected-head SHA 合并。
3. 合并后核对 `mc-ai` 新 HEAD 与主线 push workflows，更新本 HANDOVER 的 SHA 和最终证据。
4. 下一关键能力是自主方块目标定位/视线瞄准。当前 block-search 只返回方块坐标，`place_block` / `interact_block` / 高层挖掘仍由 host 提供命中面与 hit point；不要使用 collision shape 冒充 Vanilla outline shape。先根据 pinned 1.21.1 源码确认 outline raycast、eye position、yaw/pitch 和 fluid handling，再实现可测试的 target acquisition。
5. 保持小 PR：功能完成就提交、CI、真实服务器验证后及时合并；不能攒到最后集中合并。

## 本轮纪律
- 以当前仓库分支和 Actions 为事实，不以聊天记忆替代。
- Core、Agent、Navigation、Live 的验证范围分开记载。
- packet 写出、本地预测、单测和真实服务器状态是不同证据等级。
- 当前 checkpoint 中 Live run 尚未结束；不要声称 PR #36 已验证完成。

---

# 最新检查点 — 2026-12-10 21:25 +05:00（Terrain survey PR 修复重复测试，CI 验收中）

## 当前真实功能主线
- 仓库：`bslsjdk/mc-ai`。
- 默认开发分支：`mc-ai`（不是旧的 `main`）。
- 本次恢复时主线 HEAD：`d35fd98aae483358f1f6d9fc6ea6f334e6d7e58d`。
- 最新主线提交为 `style(nav): end scan.rs with a newline`；前一提交 `7ce10e7` 新增 bounded block scan（精确坐标、最近优先、范围匹配、忽略未加载格）。
- 不重置分支、不 force-push，不把旧 `main` 或历史 `rust/core-bootstrap` 当作当前主线。

## 本次恢复核对
- README 显示项目目标仍是 Minecraft Java 1.21.1 / protocol 767 的独立客户端，Rust 为主实现，Python 保留作行为参考和测试 Oracle。
- 当前 Agent 已提供 observe、navigate、mining、placement、inventory、block/item interaction 等语义工具。
- 最新主线 Actions（SHA `d35fd98`）：Navigation core #128 success；Agent tool runtime #34 success；Navigation client adapter #34 success。#127 被取消，不当作失败。
- 主线当前已有 navigation executor、bounded block scan；terrain survey 尚在 PR #35，不能写成已合并。
- 最新公开 PR：#35 `feat(agent): expose bounded terrain survey observations`，base `mc-ai`，head 分支 `feat/agent-terrain-survey-current`。

## PR #35 — Terrain survey（当前修复状态）
- PR URL：`https://github.com/bslsjdk/mc-ai/pull/35`。
- 原 head `c6aae242` 的 Navigation CI run `48588855122` 失败。已读取 job log，根因明确：`rust/nav/src/survey.rs` 中测试 `climbable_semantics_are_preserved_independently_of_collision_kind` 被重复定义两次（E0428），不是功能逻辑或 Clippy lint。
- 在原分支上只做最小修复：删除重复测试块，并将保留测试改用已有 `LADDER` / `VINE` 常量。
- 修复提交：`c2c55e2c91090a5cb49f519f5ebd7139affda229`，消息 `fix(nav): remove duplicate terrain survey test`。
- 改动文件只有 `rust/nav/src/survey.rs`；通过 GitHub Contents API 更新文件，保留其他 PR 文件和分支历史。
- 当前 head `c2c55e2` 的 PR workflows：Rust core `48592025094`、Agent tool runtime `48592025103`、Navigation core `48592025188`、Navigation client adapter `48592025345`、Live Minecraft server probes `48592025222`。记录时均为 in_progress；必须重新查询终态后才能验收。
- PR #35 相对当前主线 compare 为 diverged：ahead 8 / behind 2，merge base 为 `c9ac369`；PR 信息曾返回 `mergeable=false`。CI 全绿后仍需处理与当前主线的同步/mergeability，不能直接假设可合并。
- survey 的设计边界：半径严格 0..=8，默认 3，最大 289 列；只读，不发移动或交互包；使用同一 collision-shape 表；未加载区域保持 Unknown；climbable 与碰撞类别独立。

## 并行 Agent / 分支工作保护
- `qoder/records` 是长期交接文档分支，不承载功能代码；本次更新仅记录进度。
- `qoder/general-session-oqp6b7` 历史 Python 客户端与 live probes 作为行为 Oracle；Qoder 提交 `b1ff275` 明确迁移了 10 个 live probe 脚本出 /tmp。
- GitHub 分支还包含 `feat/*`、`fix/*`、`integrate/*`、`nav/*`、`rust/*`、`test/*` 及 Qoder 分支。提交作者元数据不能证明一个 GitHub 账号背后是哪一个 Agent；只记录分支和提交，不臆测 Agent 身份。
- 历史 HANDOVER 已明确：旧 `nav/core`、`nav/physics-verified`、`feature/crafter-3x3` 等分支不可直接合并；先比较独有提交和当前主线，不覆盖其他 Agent 的工作。

## 下一步执行顺序
1. 查询 PR #35 head `c2c55e2` 五个 workflow 的最终状态；若失败，读取对应 job logs，按根因修复。
2. 若五项通过，处理 PR #35 落后主线 2 个提交的问题；保持独立功能提交和历史，不强推覆盖。
3. 确认 PR #35 可合并后合入 `mc-ai`，检查新主线 SHA 和对应 Actions。
4. 后续优先把 terrain survey 的只读观测和 navigation planner/pilot 的决策闭环衔接起来；survey 本身不应替 Agent 决定跳跃、搭桥或绕行。
5. 每个独立功能及时合并；每个阶段更新本文件，记录准确 SHA、测试证据、未完成事项和下一项可执行任务。

## 本轮纪律
- Core 单测、Clippy、格式、Live 1.21.1 真实服务器测试分别记录。
- 不把 packet write、本地预测、单测或另一个 SHA 的 CI 通过冒充服务器确认。
- 不覆盖并行分支，不重置默认开发分支。
- 本检查点记录了恢复时事实；CI 尚未结束，不得标记 PR #35 完成。

---

# 最新检查点 — 2026-12-10 13:16 UTC（Static registry mining 修复与 Navigation executor 修复并行验收）

## 当前真实主线

- 仓库：`bslsjdk/mc-ai`；默认开发分支：`mc-ai`。
- 当前主线 HEAD：`96e1ca1c1bf840126718a4e714999fe0012d5228`。
- 本轮没有重置、强推或覆盖主线；所有新修复均在独立分支 / PR 中。
- 上一版记录中 PR #18 等编号已过期；以本节的 PR #19、#21、#22 为当前状态。

## 当前主线新增的并行 Navigation 工作

主线最近由并行工作流加入：
- `682c9a3354` — `ci(nav): run the executor suite`
- `f79cfe4462` — `feat(nav): tick-by-tick executor with stall detection and replan`
- `96e1ca1c1b` — `style(nav): apply rustfmt`

Navigation 目前已有逐 tick executor：重放 Planner 的 MovePlan、检测卡住、服务器位置校正后 resync，并将无法继续的边交给调用方重新规划。

### 已发现并修复的 Navigation 回归

- Main 上 Navigation run `48553841397` 失败；Clippy 通过。
- physics_live_numbers：20/20；collision_shapes：11/11；navigation：17/17；water_diagnostics：3/3。
- execution：9/10。唯一失败：`an_executor_without_swimming_gets_stuck_instead_of_pretending`。
- 根因：`Executor::step` 虽然在 `swim=false` 时不发送跳跃输入，但仍无条件把 `in_liquid` 当成有效到达条件，因此可能在水里错误报告 Arrived。
- 修复 PR #22：`fix(nav): do not report arrival in water when swimming is disabled`。
- 分支：`fix/nav-swim-disabled-arrival`；head `0fba24ccca378d7d5e6503a4c4dd45520148ef53`。
- 修复逻辑：仅在 `on_ground || (config.swim && in_liquid)` 时允许完成边。
- PR #22 的 Navigation、Rust Core、Live workflows 正在运行：分别 run `48554327604`、`48554327834`、`48554327686`。尚未验收，不得标记通过。

## Mining Live failure 的根因与修复

PR #19 在真实 1.21.1 Live probe 中失败，错误：
`MiningAdapter(MissingBlockRegistryEntry("minecraft:torch"))`。

根因不是 torch 特例或挖掘公式，而是静态注册表与动态配置注册表混用：
- 1.21.1 的 Block、Item、Attribute、MobEffect 是内置静态注册表；不能假设 Configuration 的 `registry_data` 会提供这些注册表。
- Tags packet 提供 tag 成员 ID，不等于同步了完整 registry entries。
- 原 mining adapter 错误地从 `RegistryStore` 动态映射读取 Block / Item / Attribute / MobEffect ID。

PR #21 修复：
- Block ID 从 pinned `blocks.json` 解析；BlockState ID 与 Block registry ID 保持分离。
- Item ID 从 pinned `items.json` 解析；未知 ID 继续 fail-closed。
- Attribute ID 按 pinned 1.21.1 bootstrap 顺序解析。已核对：`player.block_break_speed=5`、`player.mining_efficiency=19`、`player.submerged_mining_speed=28`。
- MobEffect 静态 ID：Haste=2、Mining Fatigue=3。
- 单元测试改为真实静态 ID，刻意不提供虚构的动态 registry_data payload。

PR #21：
- 标题：`fix(mining): resolve protocol 767 static registry IDs`。
- 分支：`integrate/mining-static-registry-ids-current`。
- 最新 head：`9a52c7579ecc0ba430b9b515767087bd1250f10f`。
- 最新 Core run `48554409675` 正在执行；Live run `48554409682` pending。
- 较早 Core 尝试分别因 rustfmt 和 `PlayerMiningModifiers::from_player` 参数误改导致失败；rustfmt 已修正，参数作用域编译错误也已修正。只有最新 head 的新 run 可以作为验收证据。
- PR #20 是同一修复在主线推进前创建的过期分支，已关闭为 superseded；原分支保留，没有 force-push。

PR #19：
- 标题：`test(live): verify high-level mining context against vanilla server`。
- 分支：`test/runtime-mining-context-live`，head `4804df4f3ebfc8a80b1ce0b75e455800343c9392`。
- Core run `48469415534` success；Live run `48469415451` failure，根因是上述静态 Block registry lookup。
- PR #21 合并后，必须将 PR #19 分支更新到新主线并重跑 Live；不能把 PR #21 的静态映射单测通过等同于 PR #19 的真实服务器挖掘验证通过。

## 其他分支与 Agent 工作保护

- `qoder/general-session-oqp6b7` 相对当前主线没有独有提交（behind 678）；Python reference / probe 历史已进入主线，不要重复移植。
- `qoder/records` 仅保存交接和协议笔记，不承载功能代码。
- `nav/core` 与 `nav/physics-verified` 是旧分支；分别仍有 2 / 3 个独有提交，但落后主线 92 / 102 个提交。旧 `nav/core` 比较结果还包含大量 `target/` 编译产物。不要直接合并这些旧分支；当前 Navigation executor 已经在主线上。
- `feature/agent-action-reconciliation-api` 与 `rust/core-bootstrap` 相对当前主线无独有提交；不要从旧分支重复拷贝。
- `feature/crafter-3x3` 仍有 1 个独有提交且落后 110 个提交，只有确认它包含尚未进入主线的功能后才处理。
- GitHub 提交作者只能显示账号，不能仅凭提交元数据判断同一账号背后具体是哪一个 Agent。记录工作流和分支，不推断 Agent 身份。

## 下一步执行顺序

1. 等待 PR #21 最新 head `9a52c757` 的 Core 与 Live；先修复最新 run 的真实失败，不要合并未通过的代码。
2. PR #21 Core + Live 都通过后合并；随后更新 PR #19 到新主线，重跑其专门的真实服务器挖掘探针。
3. 等待 PR #22 的 Navigation、Rust Core、Live 三项 CI。全绿后合并；若失败，按真实失败点修复，不放宽负向测试。
4. PR #19 的 Live probe 通过后，记录服务端确认 torch 从方块变为空气的证据，再合并。
5. 下一阶段把 Navigation executor 接入 ClientRuntime：从 ClientWorld 读取已加载区块、用服务器权威 position/ground 状态启动与 resync、每 tick 发原版 movement input、Stuck 时由上层重新规划。未加载区块不得当空气；服务器校正后不得继续旧 edge。
6. 后续继续补普通玩家能力：目标选择与视线验证、挖掘/交互、容器和物品管理、战斗与生存状态；每个功能都按单测、Core CI、真实 1.21.1 Live probe 分层验收。

## 本轮纪律

- 不将 Core 单测通过当作 Live 通过。
- 不把 PR open / workflow in_progress 当作完成。
- 不覆盖并行 Agent 已提交的主线工作。
- 每个独立修复在验证后及时合并，并同步本交接记录。
- 旧章节保留作为历史，不回写成当前状态。

---

# 最新检查点 — 2026-12-10（Mining defaults 已合并；ClientRuntime 高层挖掘 API PR #18 验收中）

## 主线与仓库同步

- GitHub 默认开发分支：`mc-ai`。
- 当前 `mc-ai` HEAD：`4fabc5c20a6eb43fe7981b4feac4f59be84f4468`。
- `main` 已通过 expected-SHA fast-forward 同步到同一 SHA：`5b7bfbaa1d17626cb6177ba2bc64af7e2d2329fb` → `4fabc5c20a6eb43fe7981b4feac4f59be84f4468`；没有 force push。
- 长期记录分支：`qoder/records`；Python 行为 Oracle：`qoder/general-session-oqp6b7`。
- 分支、PR 和 Actions 只显示 GitHub 账号归属，无法单凭提交元数据分辨同一账号背后的不同 Agent。并行分支继续保留，不覆盖其他工作线。

## 已完成并合入主线

### PR #17 — 本地玩家 entity_velocity 路由

- PR：[fix(runtime): route local player velocity updates](https://github.com/bslsjdk/mc-ai/pull/17)，已合并。
- merge commit：`c6937f3e8024345f2b8eb548d58e7af5cda60c19`。
- 根因：Join Game 的本地玩家存于 PlayerState，而非远程 EntityStore；服务端向本地玩家发送 `entity_velocity` 时，旧路由错误地交给远程实体表，导致 `MissingEntity(2)`。
- 修复：PlayerState 接收本地 entity_velocity，按协议 767 的 signed-short / 8000 scale 解码；ClientState 对本地实体 ID 单独分发；ClientRuntime 将速度同步到 PlayerKinematics；Join Game / respawn 清理旧速度。
- 最新 PR SHA `95588de5bf81c94f78200683a87ff2600679f00f` 的 Core run `48466783302` success；Live run `48466783230` success，Rust live integration 与 Python reference probes 均通过。

### PR #16 — Vanilla 默认工具组件与 requiresTool 数据

- PR：[feat(mining): resolve vanilla default tool components and tool-required blocks](https://github.com/bslsjdk/mc-ai/pull/16)，已合并。
- merge commit：`4fabc5c20a6eb43fe7981b4feac4f59be84f4468`。
- 合并前验证 head：`9487f6bd55801cefd4cce95a7b27b37284abf9e5`。
- 代码内容：同步 item registry 的物品默认 ToolComponent；六种 ToolMaterial 的工具规则；Sword/Shears/Mace/Trident 特例；356 个 Vanilla 1.21.1 `requiresTool()` 方块名及继承解析；显式组件覆盖与未知 modded defaults fail-closed。
- 重要 ID 规则：chunk palette 的 BlockState ID 与 ToolComponent / block tag 使用的 `minecraft:block` registry ID 不同。通过 pinned block-state range 的 block name，再用动态 registry 解析 block ID。回归测试明确覆盖 oak_leaves 的 state ID 237..=264 与独立 Block registry ID。
- 最终该 SHA 的 Core run `48467608153` success：Format/Test/Clippy 全绿。Live run `48467608166` success：临时 1.21.1 服务器、Rust live integration、Python reference probes 和 cleanup 全部完成。
- 后续 `mc-ai` 与 `main` 均同步到合并提交。

## 当前开发 — PR #18：ClientRuntime 高层挖掘上下文

- PR：[feat(runtime): build mining break context from synchronized client state](https://github.com/bslsjdk/mc-ai/pull/18)，open。
- 功能分支：`feat/runtime-mining-context`。
- 当前 head：`c1ed4a1c72e4429e223bc079980ae79b970c3761`。
- 本分支以当前主线 `4fabc5c2` 为第一父提交，并保留开发分支原 HEAD `7d8f7bf5` 为第二父提交；合并后 compare 为 ahead 4 / behind 0，无历史重写。
- 改动文件：`rust/src/player/inventory_runtime.rs`、`rust/src/player/mining.rs`、`rust/src/runtime.rs`。

### 实现

1. InventoryRuntime 新增 `player_inventory_synced`。只有完整的 window-0 `window_items` 被接受后才标记 true；特殊 -2 Set Slot 局部更新不能把初始空槽误认为已知空手。新增回归测试。
2. Mining 数据层新增 `vanilla_block_is_air`，基于 pinned 1.21.1 block-state range 识别 `air`、`cave_air`、`void_air`；未知/Modded state 返回 None，不臆测为空气。
3. ClientRuntime 新增：
   - `mining_break_context(position, submerged)`；
   - `start_mining_block_vanilla(position, face, mode, submerged)`；
   - `tick_mining_block_vanilla(submerged)`。
4. 高层接口从已加载 WorldState 获取 block state；从完整同步的玩家 inventory 获取选中 hotbar stack；再结合动态 Block/Item registry、ToolComponent defaults、属性/效果、精确 requiresTool metadata 和当前 PlayerKinematics 计算 break delta。
5. 未加载 block、未同步 inventory、未初始化 position/ground 状态、未知 block state、不可用 selected hotbar item 均返回明确错误，不默认为空气或空手。
6. Creative mode 绕过 survival break-speed 计算，复用现有瞬间破坏状态机；旧低层 start/tick API 保留。

### 当前验收状态（只针对 head `c1ed4a1c`）

- Core run `48468555644`（run #628）：Format success、Rust tests success、Clippy success，job success。
- Live run `48468555648`（run #589）：截至本检查点仍 in_progress。容器启动、Checkout、Python/Rust setup、临时服务器与 RCON 端口检查全部 success；`Run Rust live protocol integration` 仍在执行；Python probes 尚未开始。
- 旧 head `765fb576`、`575ce19`、`52db45d` 的 Core format failures 均已按 rustfmt 日志修复；对应 Live 因后续 push 取消的记录不作为当前 head 验收证据。
- **重要限制：即使本次 Live workflow 全绿，当前既有 Rust live suite 仍未直接调用新加的 `start_mining_block_vanilla` / `tick_mining_block_vanilla`。不能据此声称高层挖掘入口已经获得专门真实服务器验证。**

### PR #18 下一步

1. 轮询 Live run `48468555648`。若失败，先读 Rust live integration 的实际 panic/log；若成功，记录 Rust + Python probes 的完整终态。
2. 增加专门 Live probe：在已加载区块中用 RCON 放置已知 Vanilla block，等待客户端 WorldState 收到权威 block state，确认完整 inventory sync、selected slot、player attrs/effects、position/ground 状态均已就绪，然后调用 `start_mining_block_vanilla`，由 RCON 断言服务端方块最终转为空气。该探针应替代现有挖掘测试中的手工 `f32::INFINITY` break delta，而不是只增加一条没有服务端断言的单测。
3. 同一探针加入 Creative path 的独立断言，确保无需读取 survival mining modifiers。
4. 专门 probe 通过后，再合并 PR #18；合并后重新检查 `mc-ai` / `main` SHA 和 Core + Live 终态。
5. 后续再建 FluidState / submerged occupancy 模型，使 submerged 可以从真实世界快照推导；不要现在猜水下状态。
6. Reach、world border、ray targeting、adventure-mode restrictions 仍是调用方职责，下一阶段按 1.21.1 源码和真实服逐项接入。

---

# 最新检查点 — 2026-12-09（Mining adapter 已合并；雪层碰撞数据 PR #15 验证中）

## 默认分支与同步状态
- GitHub 默认分支：`mc-ai`。
- 当前 `mc-ai` 与 `main` 均为 `79bc6d627ef3e66993995c8a270b794f7e629328`。
- PR #13 合并后，`main` 从 `abac2a05fbd340d1ad26854ac90169c6da62bcf7` 通过 expected-SHA fast-forward 同步到 `79bc6d62`；无 force push。
- 用户/其他 Agent 并行推进的 Navigation 代码和分支均保留，没有覆盖或重置。

## Navigation：围栏碰撞修复已进主线；完整 shape suite 补数据中
- 围栏穿透根因：fence/wall collision shape 可从所属 block cell 向上延伸到 1.5 格；玩家脚部进入下一 Y cell 后，原 collect/free_box 查询漏掉下方所属 cell。
- 其他 Agent 已把 overhang fix 推进默认分支：commit `d3b07daa77c381eed67e84d876a21fd728cff832`；Navigation run `48380745827` success。
- 随后将 `collision_shapes` 纳入 Navigation workflow。首次新 suite run `48381595460` 发现 snow layer test 的预期有误；依据 1.21.1 SnowBlock 源码，layer 1 的 collision shape 确实为空，layers 2..8 高度依次为 4,8,12,16,20,24,28 个 1/32 单位。
- 当前 PR #15：[fix(nav): restore snow layer collision state mappings](https://github.com/bslsjdk/mc-ai/pull/15)。
- source branch：`fix/nav-snow-collision-shapes`，head `18cb10fc974110775bfc9b07c73728b429a1e489`；base `79bc6d627ef3e66993995c8a270b794f7e629328`，当前默认分支已因 PR #13 合并推进到 `79bc6d62`，合并前需重查 mergeability。
- PR #15 Core run `48383362879` success；Navigation run `48383363616` 与 Live run `48383362949` 正在运行。
- 修复状态表：state 5772（1 layer）保持 empty；state 5778（7 layers）从错误的 inset cube 改为 24/32 高度的完整 footprint box；state 5779（8 layers）保持 28/32 高度。shape320 是 flat six-coordinate box，不是嵌套数组。
- 原始 fence jump test 未放宽、未删除。PR #14 因默认分支先行包含 overhang fix 已关闭为 superseded，分支保留。

## Navigation 之前已验证的部分
- PR #3：[fix(nav): validate jump clearance and water crossings](https://github.com/bslsjdk/mc-ai/pull/3)，已 merged。
- jump peak、water traversal、water-edge path assertion 的早期修复已合入。
- Navigation workflow push trigger 已包含默认分支 `mc-ai`。

## Crafter：主线实现与增量修复均已合并
- 旧 PR #4 已关闭为 superseded，source branch `rust/crafter-3x3` 保留。
- 主线已有 Crafter 3×3 布局、十项服务端属性、输入槽 enable state、preview slot 45 QUICK_MOVE exception、行为文档和真实 1.21.1 Live probe。
- PR #5：[fix(crafter): validate and expose partial slot properties](https://github.com/bslsjdk/mc-ai/pull/5)，merge commit `e55364ec68834d150f10a47078f5af48e771e2f5`。
- Core run `48369012670` success；Live run `48369012583` success。

## Runtime player interaction API：已合并
- PR #6：[feat(runtime): expose vanilla mining and interaction actions](https://github.com/bslsjdk/mc-ai/pull/6)，merge commit `b7f195c63658503e1f568766b409573a774c4b51`。
- Core run `48373113996` success；Live run `48373113994` success。
- ClientRuntime 新增 mining START/TICK/ABORT、block/item use、entity interaction、stop-using-item APIs；runtime 共享 PendingUpdateSequence，selected-hotbar sync 去重。

## Mining break-delta 公式：PR #9 已合并
- PR #9：[feat(mining): model vanilla block break delta](https://github.com/bslsjdk/mc-ai/pull/9)，merge commit `abac2a05fbd340d1ad26854ac90169c6da62bcf7`。
- Core run `48376253752` attempt 2 success：279 tests + 3 integration tests passed；Live run `48376253719` attempt 2 success。
- 公式覆盖 ToolComponent speed、条件 mining efficiency、Haste、Mining Fatigue、block-break-speed、submerged speed、airborne /5、/30 与 /100 divisor；保留硬度 -1、0 的 IEEE-754 边界。

## Mining input adapter：PR #13 已合并
- PR #13：[feat(mining): resolve authoritative break context inputs](https://github.com/bslsjdk/mc-ai/pull/13)，merge commit `79bc6d627ef3e66993995c8a270b794f7e629328`。
- Core run `48379678827` success；Live run `48379678840` attempt 2 success，Rust live protocol integration 与 Python reference-client probes 全绿。
- 新增 Vanilla 1.21.1 block-state hardness resolver：从 pinned `blocks.json` 构建 OnceLock 排序区间表，parse 一次后用 partition_point 做 O(log N) lookup；未知/Modded state 返回 unknown。
- 新增 ToolComponent 显式数据解析：ordered rules、defaultMiningSpeed、damagePerBlock、block ID lists 和同步 block tags；speed 与 correctDropForBlocks 使用独立 first-match scans。
- 新增 PlayerMiningModifiers：从同步 attribute/mob_effect registry IDs 和 PlayerState 解析 mining efficiency、block-break-speed、submerged-mining-speed、Haste、Mining Fatigue。
- 新增 `build_mining_break_context` 组装公式上下文。
- 修正 Live test 的竞态：客户端 click 本地预测不是服务端确认；等待 Set Slot / Window Items 对 stash slot 和 cursor 的 authoritative ack 后才发 RCON clear，避免两个独立连接乱序。

## 并行分支保护
- 用户的 `nav/core` 曾报告 HEAD `e41c6b1fd256bbe469856842e0b9e306a07c7096`；不得覆盖或重置。
- `nav/physics-verified`、`feature/crafter-3x3`、`rust/crafter-3x3`、`qoder/general-session-oqp6b` 等旧分支保留。
- PR #7/#8/#10/#11/#12/#14 关闭不等于删除 source branches。
- `main` 与 `mc-ai` 当前同步；未来同步必须先读最新 expected SHA，再 fast-forward。

## 下一步可执行任务
1. 轮询 PR #15 Navigation run `48382861005` 与 Live run `48382861115`；失败时读日志，按 SnowBlock 1.21.1 源码校正数据，不放宽测试。
2. PR #15 全部通过后重查当前 base/mergeability，合并到 `mc-ai`，再将 `main` fast-forward 到最终 merge SHA。
3. 下一功能线：补完整 Vanilla 默认 ItemStack ToolComponent catalog（pickaxe/axe/shovel/hoe/sword/shears 等），从 1.21.1 ToolMaterials/Items source 精确映射；未知 modded item 继续 fail closed。
4. 生成精确 Block.Settings.toolRequired 元数据，并把 submerged/on_ground 从 WorldState/MovementTracker 接入 ClientRuntime mining tick。
5. 补不同工具、Haste/Fatigue、水下/离地的 Live probes。每个里程碑记录准确 HEAD、CI 终态和下一步。


---

# 最新检查点 — 2026-12-09（Mining formula 已合并；输入适配器 PR #12 验证中）

## 默认分支与同步状态
- GitHub 默认分支：`mc-ai`。
- 当前 `mc-ai` HEAD：`ad4f2a4d2a14c9ea3f248cc2fdc01d06690cc5f2`。
- 当前 `main` HEAD：`abac2a05fbd340d1ad26854ac90169c6da62bcf7`，比默认分支落后 2 个 Navigation-only commits；待功能 PR 合并后再以最新 expected SHA fast-forward。
- 无 force push；用户/其他 Agent 的 Navigation 代码和分支均保留。

## Navigation：围栏碰撞用例仍失败，尚未解决
- 最近失败 run：`48377191234`，head `96c15cdee1cf43cd9bf1de107ea4b1bf53518fcb`。
- 失败项：`a_fence_is_taller_than_a_jump_so_it_cannot_be_crossed`，期望 x<2.0，60 tick 后实测 x=13.034170027727694；同一 suite 其余 19 项通过。
- 随后 Navigation 自动 rustfmt commits 将当前默认分支推进至 `ad4f2a4d`，但未有对应 green Navigation run。不能把 Navigation 当前状态标为通过。
- 沿 fence state/shape mapping、AABB collect/clip、jump/grounded transition 查根因；不要放宽断言或删除测试。本轮未改 `rust/nav/**`，避免与并行 Agent 冲突。

## Navigation 之前已验证的部分
- PR #3：[fix(nav): validate jump clearance and water crossings](https://github.com/bslsjdk/mc-ai/pull/3)，已 merged。
- jump peak、water traversal、water-edge path assertion 的早期修复已合入。
- Navigation workflow push trigger 已包含默认分支 `mc-ai`。
- 后续 Navigation commits `c706e10ad339b8dd97c564bf5742934f24ce19c7`、`2bfcd56d50cf0b5c39c51454d2f7b13aed11e428` 已在主线。

## Crafter：主线实现与增量修复均已合并
- 旧 PR #4 已关闭为 superseded，source branch `rust/crafter-3x3` 保留。
- 主线已有 Crafter 3×3 布局、十项服务端属性、输入槽 enable state、preview slot 45 QUICK_MOVE exception、行为文档和真实 1.21.1 Live probe。
- PR #5：[fix(crafter): validate and expose partial slot properties](https://github.com/bslsjdk/mc-ai/pull/5)，merge commit `e55364ec68834d150f10a47078f5af48e771e2f5`。
- Core run `48369012670` success：268 library tests + 3 integration tests，Format/Clippy 全绿。
- Live run `48369012583` success：Rust live protocol integration 与 Python reference-client probes 全绿。

## Runtime player interaction API：已合并
- PR #6：[feat(runtime): expose vanilla mining and interaction actions](https://github.com/bslsjdk/mc-ai/pull/6)，已 merged，merge commit `b7f195c63658503e1f568766b409573a774c4b51`。
- Core run `48373113996` success：270 unit tests + 3 integration tests，Format/Clippy 全绿。
- Live run `48373113994` success：Rust live protocol integration 和 Python reference-client probes 全绿。
- ClientRuntime 已新增 mining START/TICK/ABORT、block/item use、entity interaction、stop-using-item APIs；runtime 共享 PendingUpdateSequence，selected-hotbar sync 去重。

## Mining break-delta 公式：PR #9 已合并
- 原 PR #7 落后并 diverged 8 commits，保留 source branch；PR #8 关闭为 superseded，保留 source branch。
- PR #9：[feat(mining): model vanilla block break delta](https://github.com/bslsjdk/mc-ai/pull/9)，已 merged，merge commit `abac2a05fbd340d1ad26854ac90169c6da62bcf7`。
- Core run `48376253752` attempt 2 success：279 tests + 3 integration tests passed，Format/Clippy 全绿。
- Live run `48376253719` attempt 2 success：Rust live protocol integration 与 Python reference-client probes 全绿。
- 公式覆盖 ToolComponent speed、条件 mining efficiency、Haste、Mining Fatigue、block-break-speed、submerged speed、airborne /5、/30 与 /100 divisor；保留硬度 -1、0 的 IEEE-754 边界。

## Mining input adapter：PR #12 验证中
- PR #10、#11 因格式/测试迭代关闭为 superseded，所有 source branches 保留。
- 当前 PR #12：[feat(mining): resolve authoritative break context inputs](https://github.com/bslsjdk/mc-ai/pull/12)。
- source branch：`feat/mining-input-adapter-verified2`，head `d89ae24fad2157c7cbacbf0fcde471bfbf76438d`；base 当前 `mc-ai` head `ad4f2a4d2a14c9ea3f248cc2fdc01d06690cc5f2`；GitHub 报告 mergeable=true。
- Core run `48378810685`、Live run `48378810858` 正在运行；两者 head 均为 `d89ae24`。
- 新增 Vanilla 1.21.1 block-state hardness resolver：从 pinned `blocks.json` 构建 OnceLock 排序区间表，parse 一次后用 partition_point 做 O(log 1060) lookup；未知/Modded state 返回 unknown。
- 新增 ToolComponent 解析：ordered rules、defaultMiningSpeed、damagePerBlock、block ID lists 和同步 block tags；speed 与 correctDropForBlocks 使用独立 first-match scans。
- 新增 PlayerMiningModifiers：从同步 attribute/mob_effect registry IDs 和 PlayerState 解析 mining efficiency、block-break-speed、submerged-mining-speed、Haste、Mining Fatigue。
- 新增 `build_mining_break_context` 组装公式上下文。
- 明确限制：非空物品若无显式 tool component，默认 item component 未物化，返回 `UnknownDefaultToolComponent`；`requires_tool`、submerged、on_ground 仍由调用方提供。当前 block catalog 不包含 Block.Settings.toolRequired 精确标志。
- PR #11 曾暴露一个测试语义错误：已知 tag 不包含当前 block 时应返回 defaultMiningSpeed，只有 tag 本身未同步时才返回 UnknownBlockTag；PR #12 已修正此断言。

## 并行分支保护
- 用户的 `nav/core` 曾报告 HEAD `e41c6b1fd256bbe469856842e0b9e306a07c7096`；不得覆盖或重置。
- `nav/physics-verified`、`feature/crafter-3x3`、`rust/crafter-3x3`、`qoder/general-session-oqp6b` 等旧分支保留。
- PR #7/#8/#10/#11 关闭不等于删除 source branches。
- `main` 与 `mc-ai` 当前有 2 个 Navigation commits 的差异；同步时必须先读最新 expected SHA，再 fast-forward。

## 下一步可执行任务
1. 轮询 PR #12 Core `48378810685` 和 Live `48378810858`；失败时读日志定位根因，修复后对新 head 重跑。
2. 两项 success 后合并 PR #12 到 `mc-ai`，再将 `main` fast-forward 到最终 merge SHA。
3. 补完整 Vanilla 默认 ItemStack component catalog 和精确 toolRequired 元数据；未知 modded data 继续 fail closed。
4. 把 mining context 接入 ClientRuntime mining tick，补不同工具、Haste/Fatigue、水下/离地的 live probes。
5. Navigation fence failure 独立修复；不能把测试放宽当作修复。


---

# 最新检查点 — 2026-12-09（Tracked Inventory Action API 独立 PR：Core + Live 全绿，尚未合入主线）

## 本轮独立开发

- 功能分支：`feature/agent-action-reconciliation-api`
- 当前 HEAD：`cd30dae5931c25f885e25ae3c5c8d0ca8930d6fe`
- Draft PR：[#1 feat(runtime): expose tracked inventory action reconciliation](https://github.com/bslsjdk/mc-ai/pull/1)
- PR base：`rust/core-bootstrap`，创建时 base HEAD 为 `c055436235a8399af67e8ae24201884ea222b19d`。
- **尚未合并**。当前主线 `rust/core-bootstrap` 仍为 `c055436235a8399af67e8ae24201884ea222b19d`；本轮没有写入主线或导航分支。

### 实现内容

- 保留原有 `ClientRuntime::click_inventory` 签名和行为，新增向后兼容的 `click_inventory_tracked`，返回 `(ClickPacket, Option<action_id>)`。
- 新增 `pending_inventory_action_ids` 和 `take_inventory_action_events`，将既有的 `Confirmed / Corrected / Invalidated / Unconfirmed` 结果暴露给 Agent 调用层。
- tracked API 不自行读取网络包；调用方继续驱动唯一、有序的 `next_update`，并负责 keep-alive、cookie、resource-pack 等协议控制包。
- 修复静默 action timeout：`InventoryRuntime::take_action_events()` 在 drain 前检查 deadline。服务器没有回显槽位包时，即使没有新的 inbound packet，Agent 轮询也能得到 `Unconfirmed/Timeout`；该状态不会被解释为拒绝，也不会因沉默回滚本地预测。
- README 记录 action ID 生命周期和协议边界；Live 测试覆盖单件与整堆丢弃。

### 实际验证证据

- Rust Core run [48347693554](https://github.com/bslsjdk/mc-ai/actions/runs/48347693554)：**success**。Format、Rust tests、Clippy 全绿；测试日志为 267 项 + 3 项，均 0 failures。
- Live run [48347693507](https://github.com/bslsjdk/mc-ai/actions/runs/48347693507)：**success**。
  - Rust live integration：3 passed / 0 failed。
  - Python reference-client probes：10/10 passed；各 probe 的连接统计 `decode_errors=0`。
- 调试中曾有 Live run [48346899224](https://github.com/bslsjdk/mc-ai/actions/runs/48346899224) 失败。实际包轨迹表明丢弃后客户端收到 ItemEntity 的 velocity/movement/metadata，但没有收到 `Set Slot` 或 `Window Items`；与此同时 RCON 验证源槽数量改变，且客户端观察到掉落实体。原先错误地要求 `Confirmed`，忽略了 1.21.1 这次没有槽位回显。后续改为验证 `Unconfirmed/Timeout`，保留“服务器没有通过客户端库存包确认”这一事实；修正后的 Core 与 Live 均通过。
- 这条测试明确区分：RCON/ItemEntity 证明服务器执行了丢弃；客户端 action event 的 `Unconfirmed` 只说明客户端没有收到足够的权威库存回显，**不是拒绝或成功的正面协议确认**。

### 下一步与限制

1. PR #1 保持 Draft，不自动合并。评审/合并前，主线仍以 `rust/core-bootstrap` 实际 HEAD 为准。
2. 后续可以给语义化快捷方法（如 drop、quick-move、hotbar transfer）增加 tracked 变体，避免 Agent 只能通过通用 click API 获得 action ID。
3. 再将 action ID/event 与上层 Agent 工具命令生命周期关联；不得新增第二个网络 reader，也不能把 socket write 当成服务器接受。
4. 本检查点记录的是独立 PR 的状态，不能外推为 Rust 主线已经具备这些新增 API。

---

# 最新检查点 — 2026-12-09（主线 Crafter 全绿；Navigation 物理修复隔离分支验证中）

## 主线已验证

- 主开发分支：`rust/core-bootstrap`
- 当前 HEAD：`c055436235a8399af67e8ae24201884ea222b19d`（行为文档修订）
- 最近代码验证提交：`d5498d350bab817f8d7601a37fe11d26802cfdae`
- Core run `48341185440`：success，Format、全部测试、Clippy 全绿。
- Live run `48341185338`：success，Rust 1.21.1 server integration 与 Python reference-client probes 全绿。
- Crafter preview slot 45 的 Oak Button 真实结果栈 QUICK_MOVE 已验证：服务端生成 preview、客户端 QUICK_MOVE、结果进入输入格、preview 清空。

## Crafter 当前语义

- `SlotRule.can_quick_move` 与 `can_take` 分离；Crafter preview slot 45 禁止普通点击拿取/插入，但允许 QUICK_MOVE 来源。
- preview 45 的目标为输入槽 0..8；disabled 输入格通过正常插入规则过滤。
- 玩家槽 9..44 和 preview 45 的目标路由依赖九个 enabled 属性全部同步；未同步时 fail-closed。
- Live 已验证：禁用 slot 0 后玩家 QuickMove 跳过该格放入 slot 1；输入槽 QuickMove 返回 hotbar 最后槽 44；重新启用 slot 0；Oak Planks 生成 Oak Button preview 并从 slot 45 QuickMove 到 slot 1。
- Vanilla 行为文档已同步上述例外。

## Navigation 独立分支

- `nav/core` 有并行提交反复重置的情况；物理修复放在隔离分支 `nav/physics-verified`，基于 `b396559933ea0edf571fbce1c11977eca576ed5a` 建立，避免互相覆盖。
- 当前隔离分支 HEAD：`2fa61813440a9c91836f06a869b8b3ee7c25e7e2`。
- Navigation run `48344909906`（SHA `2fa6181`）当前 in_progress；Format/Clippy/Test 尚未取得终态。
- 修复内容：
  - `snap_to_standing` 垂直双向搜索。
  - 未加载坐标由 Vec 改为 HashSet，查询平均 O(1)。
  - 水道放到玩家脚部层 y=0，地板留在 y=-1；路径必须实际经过水体。
  - wall/unloaded/budget 测试使用真实障碍 footprint 和有效加载边界。
  - 火焰 hazard 检查从 torch state 2355 改为 fire state 2360。
  - walk/sprint 测试比较每 tick position delta，而不是 post-drag velocity。递推 (v_{n+1}=d(v_n+a))；实际位移为 (v_n+a)，稳态位移 (a/(1-d))，保存速度 (ad/(1-d))。
  - `supported()` 只把已知 solid block 当作地面支撑；未知格仍是碰撞阻挡，但不再冒充地面。
  - GridWorld 只模拟整方块，0.6 step 不可能跨过 1.0 高整方块；测试改为验证此约束。
  - Clippy step-up 嵌套 if 已合并；一次函数签名括号遗漏已修复，当前代码等待 CI 复核。
- 旧 Navigation run `48342149647` 中路径规划测试 17/17 通过；physics_live_numbers 5 项失败，以上根因均已处理但尚未取得最终全绿证据。

## 下一步

1. 轮询 Navigation run `48344909906`；若失败，读取首个实际 panic 并修复，不要放宽物理约束。
2. Navigation 全绿后比较 `nav/core...nav/physics-verified`，开 PR/合并时保留并行分支的新增内容。
3. 补真实 1.21.1 服务端移动执行探针，验证规划边可被执行器复现。
4. 主线继续下一个未覆盖的普通非战斗玩家行为；每项功能保持源码依据、状态模型、单测、真实服务端和 reference-client 验证链路。
5. 每个里程碑同步 HEAD、CI 终态、测试证据、未解决问题和下一条可执行任务。

---

# 最新检查点 — 2026-12-09（主线 Crafter 全绿；Navigation 物理修复已隔离验证）

## 主线已验证

- 主开发分支：`rust/core-bootstrap`
- 当前 HEAD：`c055436235a8399af67e8ae24201884ea222b19d`（行为文档修订）
- 最近代码验证提交：`d5498d350bab817f8d7601a37fe11d26802cfdae`
- Core run `48341185440`：success，Format、全部测试、Clippy 全绿。
- Live run `48341185338`：success，Rust 1.21.1 server integration 与 Python reference-client probes 全绿。
- Crafter preview slot 45 的 Oak Button 真实结果栈 QUICK_MOVE 已验证：服务端生成 preview、客户端 QUICK_MOVE、结果进入输入格、preview 清空。

## Crafter 当前语义

- `SlotRule.can_quick_move` 与 `can_take` 分离；Crafter preview slot 45 禁止普通点击拿取/插入，但允许 QUICK_MOVE 来源。
- preview 45 的目标为输入槽 0..8；disabled 输入格通过正常插入规则过滤。
- 玩家槽 9..44 和 preview 45 的目标路由依赖九个 enabled 属性全部同步；未同步时 fail-closed。
- Live 已验证：禁用 slot 0 后玩家 QuickMove 跳过该格放入 slot 1；输入槽 QuickMove 返回 hotbar 最后槽 44；重新启用 slot 0；Oak Planks 生成 Oak Button preview 并从 slot 45 QuickMove 到 slot 1。
- Vanilla 行为文档已同步上述例外。

## Navigation 独立分支

- `nav/core` 在本轮被并行提交反复重置到基础导航提交；为避免物理修复被覆盖，已从最新基线 `b396559933ea0edf571fbce1c11977eca576ed5a` 建立隔离分支 `nav/physics-verified`。
- 当前隔离分支 HEAD：`6716350bb1f862200fb6c8d7d05fafe8f868b89b`。
- Navigation run `48344707330`（SHA `6716350`）当前 queued/in progress，尚无 Format/Clippy/Test 终态。
- 修复内容：
  - `snap_to_standing` 垂直双向搜索。
  - 未加载坐标由 Vec 改为 HashSet，查询平均 O(1)。
  - 水道放到玩家脚部层 y=0，地板留在 y=-1；路径必须实际经过水体。
  - wall/unloaded/budget 测试使用真实障碍 footprint 和有效加载边界。
  - 火焰 hazard 检查从 torch state 2355 改为 fire state 2360。
  - walk/sprint 速度测试比较每 tick position delta，而不是 post-drag velocity。递推关系为 (v_{n+1}=d(v_n+a))，实际位移为 (v_n+a)；稳态位移为 (a/(1-d))，而保存速度为 (ad/(1-d))。
  - `supported()` 只把已知 solid block 当作地面支撑；未知格仍是碰撞阻挡，但不再冒充地面。
  - GridWorld 只建模整方块，0.6 step 不可能跨过 1.0 高整方块；测试改为验证此约束。
  - Clippy 的 step-up 嵌套 if 已合并为 let-chain。
- 旧 Navigation run `48342149647` 中路径规划测试 17/17 通过；physics_live_numbers 5 项失败，以上根因均已在隔离分支处理。
- 下一步：等待隔离分支 CI；全绿后比较 `nav/core...nav/physics-verified` 并开 PR/合并，避免直接覆盖并行工作。

## 下一步

1. 轮询 Navigation run `48344707330`；若失败，读取首个实际 panic 并修复，不要放宽物理约束。
2. Navigation 全绿后将 `nav/physics-verified` 合入 `nav/core`，保留并行分支上的其他新增内容。
3. 补真实 1.21.1 服务端移动执行探针，验证规划边可被执行器复现。
4. 主线继续下一个未覆盖的普通非战斗玩家行为；每项功能保持源码依据、状态模型、单测、真实服务端和 reference-client 验证链路。
5. 每个里程碑同步 HEAD、CI 终态、测试证据、未解决问题和下一条可执行任务。

---

# 最新检查点 — 2026-12-09（Crafter 主线全绿；Navigation 物理测试修正待验证）

## 主线已验证

- 主开发分支：`rust/core-bootstrap`
- 当前 HEAD：`c055436235a8399af67e8ae24201884ea222b19d`（行为文档修订）
- 最近代码验证提交：`d5498d350bab817f8d7601a37fe11d26802cfdae`
- Core run `48341185440`：success，Format、全部测试、Clippy 全绿。
- Live run `48341185338`：success，Rust 1.21.1 server integration 与 Python reference-client probes 全绿。
- Crafter preview slot 45 的 Oak Button 真实结果栈 QUICK_MOVE 已验证：服务器生成 preview、客户端 QUICK_MOVE、结果进入输入格、preview 清空。

## Crafter 当前语义

- `SlotRule.can_quick_move` 与 `can_take` 分离；Crafter preview slot 45 禁止普通点击拿取/插入，但允许 QUICK_MOVE 来源。
- preview 45 的目标为输入槽 0..8；disabled 输入格通过正常插入规则过滤。
- 玩家槽 9..44 和 preview 45 的目标路由依赖九个 enabled 属性全部同步；未同步时 fail-closed。
- Live 已验证：禁用 slot 0 后玩家 QuickMove 跳过该格放入 slot 1；输入槽 QuickMove 返回 hotbar 最后槽 44；重新启用 slot 0；Oak Planks 生成 Oak Button preview 并从 slot 45 QuickMove 到 slot 1。
- Vanilla 行为文档已同步上述例外。

## Navigation 独立分支

- 分支：`nav/core`
- 当前 HEAD：`385c8b63d31127fd3a669f6a1efdb13f9c8832e5`
- 最近完整 Test run `48342149647`：17 项路径规划测试通过；物理数字测试失败 5 项。根因已定位并在当前 HEAD 修复：
  - Fire hazard spot-check 用了 state 2355（torch），真正 fire state 从 2360 开始；测试改为 2360。
  - walk/sprint 测试读取的是 friction 后的内部 velocity（约 0.1203 / 0.1563），却拿它与实际每 tick 位移（约 0.22 / 0.286）比较。移动顺序是先用未 drag 速度移动，再乘 friction 保存状态；测试现在比较最后一 tick 的 position delta。
  - `supported()` 把未知方块当作有效地面。碰撞阶段将未知区域当作阻挡是保守正确的，但未知格不能证明脚下有支撑；当前只接受已知 solid block 作为 ground support。
  - step-height 测试要求 0.6 step 跨过 1.0 高整方块，违背原版高度约束；GridWorld 只模拟 full cubes，因此测试改为验证 0.6 step 不能跨整方块（必须 jump）。
- `GridWorld.unloaded` 已从 Vec 改为 HashSet，未加载坐标查询从 O(k) 线性扫描降为平均 O(1)。
- 水道测试已把水放在玩家脚部层 y=0，地板保持 y=-1。
- Navigation run `48344060669`（SHA `385c8b6`）当前 in_progress；Format、Clippy、Test 尚未取得终态，不能标记 Navigation 全绿。
- `snap_to_standing` 已改为垂直双向搜索。

## 下一步

1. 轮询 Navigation run `48344060669`；若失败，读取首个实际 panic 并修正，不要放宽物理约束。
2. 如果 walk/sprint 仍偏离，分别记录 position delta 与 post-drag velocity，避免混用。
3. 若 Navigation 全绿，补真实 1.21.1 服务端移动执行探针，验证规划边可被执行器复现。
4. 主线继续下一个未覆盖的普通非战斗玩家行为；每项功能保持源码依据、状态模型、单测、真实服务端和 reference-client 验证链路。
5. 每个里程碑同步 HEAD、CI 终态、测试证据、未解决问题和下一条可执行任务。

---

# 最新检查点 — 2026-12-09（主线 Crafter 全绿；Navigation 物理验证修正待 CI）

## 主线已验证

- 主开发分支：`rust/core-bootstrap`
- 当前 HEAD：`c055436235a8399af67e8ae24201884ea222b19d`（Crafter 行为文档修订）
- 最近代码验证提交：`d5498d350bab817f8d7601a37fe11d26802cfdae`
- Core run `48341185440`：success，Format、全部测试、Clippy 全绿。
- Live run `48341185338`：success，Rust 1.21.1 server integration 与 Python reference-client probes 全绿。
- Crafter preview slot 45 的 Oak Button 真实结果栈 QUICK_MOVE 已验证：服务端生成 preview、客户端 QUICK_MOVE、结果进入输入 slot 1、preview 清空。

## Crafter 当前语义

- `SlotRule.can_quick_move` 与 `can_take` 分离；Crafter preview slot 45 禁止普通点击拿取/插入，但允许 QUICK_MOVE 来源。
- preview 45 的目标为输入槽 0..8；disabled 输入格通过正常插入规则过滤。
- 玩家槽 9..44 和 preview 45 的目标路由依赖九个 enabled 属性全部同步；未同步时 fail-closed。
- Live 已验证：禁用 slot 0 后玩家 QuickMove 跳过该格放入 slot 1；输入槽 QuickMove 返回 hotbar 最后槽 44；重新启用 slot 0；Oak Planks 生成 Oak Button preview 并从 slot 45 QuickMove 到 slot 1。
- Vanilla 行为文档已同步上述例外。

## Navigation 独立分支

- 分支：`nav/core`
- 当前 HEAD：`9b00a287d6c0f020459d880243d93e18864ddaf2`
- 最近 Navigation run `48342149647`（SHA `708b65a`）：17 项路径规划测试通过；物理数字测试失败 5 项。失败根因已逐项定位：
  - Fire hazard spot-check 用了 state 2355（torch），真正 fire state 从 2360 开始；测试改为 2360。
  - walk/sprint 测试读取的是 friction 后的内部 velocity（约 0.1203 / 0.1563），却拿它与实际每 tick 位移（约 0.22 / 0.286）比较。模型的移动顺序是先用未 drag 的速度移动，再乘 friction 保存状态；测试改为测最后一 tick 的 position delta。
  - `supported()` 把未知方块当作有效地面。碰撞阶段将未知区域当作阻挡是保守正确的，但未知格不能证明脚下有支撑；已改为只接受已知 solid block 作为 ground support。
  - step-height 测试要求 0.6 step 跨过 1.0 高整方块，违背原版高度约束；GridWorld 只模拟 full cubes，因此测试改为验证 0.6 step 不能跨整方块（必须 jump）。
- Navigation run `48343485979`（SHA `9b00a28`）当前 queued；Format/Test/Clippy 尚未取得新终态。
- `snap_to_standing` 已改为垂直双向搜索；未加载区域查询使用 HashSet；水道放在玩家脚部层 y=0，地板在 y=-1。

## 下一步

1. 轮询 Navigation run `48343485979`。若测试失败，按实际 panic 和位置/速度状态修复，不要放宽物理约束。
2. 如果 walk/sprint 仍偏离，先核对 position delta、post-drag velocity、真实服务端每 tick 位移这三个量，禁止混用。
3. 若 Navigation 全绿，补真实 1.21.1 服务端移动执行探针，验证规划边可被执行器复现。
4. 主线继续下一个未覆盖的普通非战斗玩家行为；每项功能保持源码依据、状态模型、单测、真实服务端和 reference-client 验证链路。
5. 每个里程碑同步 HEAD、CI 终态、测试证据、未解决问题和下一条可执行任务。

---

# 最新检查点 — 2026-12-09（Crafter 实服通过；Navigation 水体测试修正待验证）

## 主线

- 主开发分支：`rust/core-bootstrap`
- 当前 HEAD：`c055436235a8399af67e8ae24201884ea222b19d`（文档修订）
- 最近代码验证提交：`d5498d350bab817f8d7601a37fe11d26802cfdae`
- Core run [48341185440](https://github.com/bslsjdk/mc-ai/actions/runs/48341185440)：**success**，Format、全部测试、Clippy 全绿。
- Live run [48341185338](https://github.com/bslsjdk/mc-ai/actions/runs/48341185338)：**success**，Rust 1.21.1 server integration + Python reference-client probes 全绿。
- Crafter preview slot 45 已通过真实服务端生成 Oak Button preview、QUICK_MOVE 到输入格、服务端同步 preview 清空的端到端验证。

## Crafter 核心语义

- `SlotRule.can_quick_move` 与 `can_take` 分离；Crafter preview slot 45 禁止普通点击拿取/插入，但允许 QUICK_MOVE 来源。
- slot 45 的 QUICK_MOVE 目标是输入槽 0..8；目标 disabled 状态仍通过正常插入规则过滤。
- 玩家槽 9..44 和 preview 45 的目标路由依赖九个 enabled 属性全部同步；未同步时 fail-closed。
- 真实服务端探针已验证禁用 slot 0 后物品跳过到 slot 1、输入槽 QUICK_MOVE 返回 hotbar 最后槽 44、重新启用 slot 0，以及 preview 45 的 Oak Button QuickMove。
- Vanilla 行为文档已同步，不再错误描述 preview 45 没有 QUICK_MOVE 路由。

## Navigation 独立分支

- 分支：`nav/core`
- 当前 HEAD：`708b65a92230327029cfaa5c9e0f0d48676aa3e3`
- Navigation run [48340943163](https://github.com/bslsjdk/mc-ai/actions/runs/48340943163)（SHA `4e4f482`）：Format、Clippy 通过；Test 16/17 通过，唯一失败为 water test 无法生成路径，且耗时 320.57 秒。
- 该失败来自水道测试的高度放置：水在 y=-2，玩家身体从 y=0 开始，测试没有让玩家实际进入液体。已把水道移到玩家脚部层 y=0，地板仍保持 y=-1 实心。
- `GridWorld.unloaded` 从 Vec 改为 HashSet，避免每次 block_state 查询线性扫描未加载位置列表；未加载位置数量为 k 时，查询从 O(k) 降为平均 O(1)。
- 修复后的 Navigation run [48342149647](https://github.com/bslsjdk/mc-ai/actions/runs/48342149647)：当前 **in_progress**，Format 和 Clippy 已通过，Test 仍在执行；尚不能标记 Navigation 全绿。
- `snap_to_standing` 已修复为垂直双向搜索；wall、unloaded、water、budget 测试边界已按已加载区域和真实障碍范围调整。

## 下一步

1. 轮询 Navigation run `48342149647`。如果 water 仍失败，读取精确路径/物理状态，检查水体检测、游泳加速度和站立节点，而不是再改测试断言。
2. 若 Navigation 全绿，增加真实 1.21.1 服务端移动执行探针，验证规划 edge 与执行器可复现。
3. 主线继续选择下一个未覆盖的普通非战斗玩家行为；每项功能都要有源码依据、状态模型、单测、真实服务端和 reference-client 证据。
4. 每个里程碑更新此文件的 HEAD、CI 终态、未解决问题和下一条可执行任务。

---

# 最新检查点 — 2026-12-09（Crafter preview QUICK_MOVE 真实服务器端到端通过）

## 主线状态

- 主开发分支：`rust/core-bootstrap`
- 当前 HEAD：`c055436235a8399af67e8ae24201884ea222b19d`（最新提交为行为文档修订）
- 代码验证基线：`d5498d350bab817f8d7601a37fe11d26802cfdae`
- 进度记录分支：`qoder/records`
- Core run [48341185440](https://github.com/bslsjdk/mc-ai/actions/runs/48341185440)：**success**，Format、全部测试、Clippy 全通过。
- Live run [48341185338](https://github.com/bslsjdk/mc-ai/actions/runs/48341185338)：**success**，Rust disposable-server integration 与 Python reference-client probes 全通过。
- 文档修订提交 `c055436` 修正 Crafter preview slot 45 的行为描述；未改代码。

## Crafter 本轮实现与实服证据

- 修正 QUICK_MOVE 单测方向混淆：玩家背包源槽（9..44）→ 输入格需要九个 enabled 属性全部同步；输入格源槽（0..8）→ 玩家背包不依赖这些属性。
- 对照 Vanilla 1.21.1 `CrafterScreenHandler.quickMove` 与 `CrafterOutputSlot` 后，确认 preview slot 45 虽然拒绝普通 pickup/take 和 insertion，但 vanilla QUICK_MOVE 仍允许把它作为来源，目标是输入格 0..8。
- 主线 `SlotRule` 新增独立 `can_quick_move`；普通槽默认 false，Crafter preview slot 45 显式 true。容器 QuickMove 源校验允许 `can_take || can_quick_move`，不放开普通点击。
- preview source slot 45 的 QuickMove 路由为输入格 0..8；如果输入格 enabled 状态未全部同步，玩家源槽和 preview 源槽均 fail-closed。
- 新增单测：非 takeable 但允许 QUICK_MOVE 的来源可以转移；Crafter preview 源槽目标为 0..8；属性未知时 preview 路由拒绝。
- 新增真实服务器端到端探针：打开 raw menu ID 7 / 46 槽；同步十个属性；禁用 slot 0；从玩家背包 QUICK_MOVE 时跳过禁用槽放入 slot 1；输入槽 QUICK_MOVE 返回 hotbar 最后槽 44；重新启用 slot 0；随后将 Oak Planks 放入 slot 0，由服务器生成 Oak Button preview slot 45，再对 slot 45 执行 QUICK_MOVE，确认 Oak Button 被转入输入 slot 1 且 preview 清空。
- `d5498d3` 的 Core + Live 全绿，故 preview slot 45 不只是路由单测，而是有真实服务端输出栈的端到端证据。
- `docs/vanilla-1.21.1-client-behavior.md` 已更新：preview 45 不可普通拿取/插入，但可以 QUICK_MOVE 到输入格。

## 其他已验证功能

- Lectern、Beacon（含 level-4 secondary effect）、Stonecutter 和 Crafter 菜单/动作探针已集成主线 Live；结果仍由服务端权威状态回读确认。
- 独立 Crafter 功能分支 `rust/crafter-3x3` 的 Core run `48337839235` 与 Live run `48337839424` 也已通过；主线现有完整专项证据，不依赖临时分支。
- 主线之前的 Crafter QUICK_MOVE 误断言与 Clippy 风格问题均已修正；当前 Core 不存在已知失败。

## Navigation 独立分支

- 导航实现位于独立 `nav/core` 分支和 `rust/nav` crate，不属于主线 Core/Live workflow。
- 已修复 `snap_to_standing` 只向上搜索的真实 bug：现在垂直双向搜索，代价中按 `2*abs(dy)` 加权。
- 导航障碍测试修正为按真实墙体 footprint 判断；未加载区覆盖完整测试地形；水道测试要求路径确实经过水体；预算测试的 goal 放在已加载地面范围内。
- 当前 `nav/core` HEAD：`4e4f482c054f4d4e89e06c9c57e74a291a4f50ec`。
- Navigation run `48340943163`：Format、Clippy 已通过，Test 仍在执行；不能标记 Navigation 全绿。
- 之前观察到 `GridWorld.unloaded` 使用 Vec 做线性 contains；当未加载区样本增多时，碰撞查询成本是 O(k)。后续可改 HashSet 以将平均查询降到 O(1)，但需用基准验证实际收益。

## 下一步

1. 继续轮询 Navigation run `48340943163`；若 Test 失败，按具体 panic 修正物理/边界模型，不要简单放宽断言。
2. 若 Navigation 全绿，增加真实 server/player movement probe：验证模拟路径的边/动作能被执行器复现，而不仅是 GridWorld 单测。
3. 回到主线继续检视下一个未覆盖的普通非战斗玩家行为；优先补充服务端行为和状态同步，不要只扩大菜单 ID 清单。
4. 每个里程碑同步更新本文件：当前 HEAD、Core/Live/Navigation run 终态、测试证据、未解决项、下一条可执行任务。

---

# 最新检查点 — 2026-12-09（Crafter 预览槽 QUICK_MOVE 原版语义修复，主线 Core + Live 全绿）

## 主线状态

- 主开发分支：`rust/core-bootstrap`
- 当前 HEAD：`bc758f082728c793c23e994e07df3998d4a383cf`
- 进度记录分支：`qoder/records`
- Core run [48340113373](https://github.com/bslsjdk/mc-ai/actions/runs/48340113373)：**success**，Format、全部测试、Clippy 全通过。
- Live run [48340113370](https://github.com/bslsjdk/mc-ai/actions/runs/48340113370)：**success**，Rust 1.21.1 disposable-server integration、Python reference-client probes 和清理步骤全通过。

## 本轮 Crafter 修正

- 先修正 QUICK_MOVE 单测方向混淆：玩家背包源槽（9..44）→ Crafter 输入格需要九个输入格 enabled 属性全部同步；Crafter 输入源槽（0..8）→ 玩家背包不依赖这些属性。
- 主线专项 Live 探针最初直接从功能分支复制，编译暴露出两条分支 API 不一致：主线的 `CrafterProperties` 使用 `enabled_slots`，而功能分支使用 `disabled_slots`；主线尚无 `can_quick_move`。
- 对照 Vanilla 1.21.1 `CrafterScreenHandler.quickMove` 和 `CrafterOutputSlot` 后，确认 preview slot 45 虽然拒绝普通 pickup/take 和 insertion，但原版 QUICK_MOVE 仍把它当来源，将预览物品路由到输入槽 0..8。
- 已在主线 `SlotRule` 增加独立的 `can_quick_move` 权限；普通槽默认 false，Crafter preview slot 45 显式 true。容器 QuickMove 源校验现在允许 `can_take || can_quick_move`，不会因此放开普通点击。
- Crafter source slot 45 的 QuickMove 目标修正为 0..8；如果输入格 enabled 状态尚未全部同步，玩家源槽和 preview 源槽均 fail-closed。
- 新增非 takeable 但允许 QUICK_MOVE 的 ContainerState 单测；更新 Crafter 布局/路由单测与主线 Live 属性探针；文档同步原版例外语义。
- 主线提交 `bc758f0` 的 Core 与 Live 均全绿，当前 Crafter 专项探针覆盖 raw menu ID 7、46 槽、十个属性、禁用/重新启用 slot 0、跳过禁用格插入、输入槽逆序取回、preview slot 的 QUICK_MOVE 权限与目标路由。

## 其他已验证功能

- Lectern、Beacon（含 level-4 secondary effect）和 Stonecutter 的原版菜单/动作探针已集成在主线 Live 测试中；对应行为仍由服务端权威快照确认。
- 独立 Crafter 功能分支 `rust/crafter-3x3`：Core run `48337839235` success、Live run `48337839424` success；主线现在也有独立完整证据。

## Navigation 独立分支

- 导航实现位于独立 `nav/core` 分支和 `rust/nav` crate，不属于主线 Core/Live workflow。
- 初始 Navigation 测试暴露了测试边界问题和一个真实 bug：`snap_to_standing` 只向上搜索，无法把目标位置吸附到其下方的合法站立格。
- 后续提交已将吸附搜索改为垂直双向，并正在调整有限障碍/未加载区测试边界；最近的 Navigation run `48340726625` 在 rustfmt 阶段失败，已修正格式，当前分支 HEAD 为 `4e4f482c054f4d4e89e06c9c57e74a291a4f50ec`，需要继续检查新 CI 的 Test 结果。
- 早期 Navigation 失败还包括墙体/水道/未加载区只覆盖有限宽度，A* 合法绕行；预算测试的 goal 超出已加载平地范围。修正测试时必须保留真实的 fail-closed 语义，不要把这些问题改成宽松通过。

## 下一步

1. 轮询 `nav/core` 当前 HEAD `4e4f482` 的 Navigation CI；如果 Test 仍失败，逐项检查剩余根因，不以修改断言掩盖导航碰撞错误。
2. 主线下一步可继续增加 Crafter preview slot 45 的实际结果栈 QUICK_MOVE 服务端探针：用一项原版配方生成 preview，再验证它被 QUICK_MOVE 插入输入格并由服务器同步。
3. 随后继续评估尚未覆盖的普通非战斗玩家行为；每项功能必须遵循源码核对、状态模型、协议动作、单测、真实服务器和 reference-client 验证链路。

---

# 最新检查点 — 2026-12-09（Crafter 主线专项 Live 探针接入）

## 当前分支与提交

- 主开发分支：`rust/core-bootstrap`
- 当前 HEAD：`918ce44f05e4892abde20a8c863bf185a202b76e`
- 进度记录分支：`qoder/records`

## 本轮根因修复

- Core run `48336838606` 的 266 项测试中，Crafter QUICK_MOVE 单测有一处方向混淆：玩家背包源槽（9..44）→ 输入格必须等待九个 disabled 状态全部同步；输入格源槽（0..8）→ 玩家背包不依赖 disabled 状态，原版始终允许取出。
- 原实现已正确区分；失败断言却要求未同步状态时 Crafter 源槽 0 的取出路由为空。修正测试为断言其目标是玩家槽 9..44 的逆序。
- Clippy 又指出两处可读性规则：合并嵌套 if-let，以及使用 Range::contains。已按建议改写，不改变逻辑。
- Core run `48339021207`（SHA `0c6d0e6`）最终 success：Format、266 tests、Clippy 全通过。

## Crafter 主线 Live 覆盖

- 独立功能分支 `rust/crafter-3x3` 的 Core run `48337839235` success；Live run `48337839424` success，证明 Crafter 专项实服探针通过。
- 为避免专项探针只存在于临时功能分支，已将同一探针移入主线 `rust/core-bootstrap`，提交 `918ce44f05e4892abde20a8c863bf185a202b76e`。
- 新增等待十个 Crafter 属性、等待单槽 disabled 状态的 helper；真实服务器流程验证 raw menu ID 7、46 槽、九个默认启用输入格、preview slot 45 的权限、无效 slot 本地拒绝、服务端禁用 slot 0、玩家 QUICK_MOVE 自动跳过禁用 slot 0 放入 slot 1、Crafter 输入格 QUICK_MOVE 返回 hotbar 最后槽 44、重新启用 slot 0。
- 本次新提交触发 Core run `48339307207`（queued）与 Live run `48339307326`（pending）；不得提前标记为主线 Live 通过。

## 其他当前状态

- `rust/core-bootstrap` 当前 HEAD 的 Live 基线提交 `df48d70` 已通过完整 Live run `48336838362`（Rust integration + Python reference-client probes）。
- Lectern 与 Beacon 的专项流程在此前已进入主线 Live 集成；Crafter 探针现在也加入同一主线 live test。
- 另有独立 Navigation core run `48338810356` 在 SHA `5504a95` 失败；它不属于本轮 Crafter 修改，后续需单独检查该功能分支的首个错误，不能把失败归因到 Crafter。

## 下一步

1. 轮询 Core `48339307207` 与 Live `48339307326`，以 SHA `918ce44` 的最终状态为准。
2. 若 Core 失败，优先检查 rustfmt / test / clippy 首个错误；若 Live 失败，重点检查 Crafter raw menu、属性顺序、`set_slot_state`、QuickMove 后服务端槽位快照。
3. 两条流水线全绿后，记录主线 Crafter Core + Live 证据，再选择下一个未覆盖的原版非战斗玩家行为继续开发。
4. 单独检查 Navigation core run `48338810356` 的失败，确认是否与主线共享代码或仅是功能分支问题。

---

# 最新检查点 — 2026-12-09（Crafter 核心全绿，Live 专项执行中）

## 分支状态
- Crafter 功能分支：`rust/crafter-3x3`
- Crafter 当前 HEAD：`390d2151e00911b488d5c9ada3a64934f1d9cda9`
- 进度记录分支：`qoder/records`

## Crafter 已实现
- Vanilla 1.21.1 raw ScreenHandler type ID 7，46 槽：输入 0..8、玩家主背包 9..35、hotbar 36..44、预览 45。
- 十个同步属性：0..8 为输入格 disabled 标志，9 为 triggered 标志。
- 属性先于 `window_items` 到达时先缓存；完整 46 槽同步后按缓存属性配置输入格规则，避免未初始化槽越界。
- 输入格初始按未同步状态 fail-closed；服务端属性 0/1 分别启用/禁用对应输入格。
- 新增 `set_slot_state` API，参数 `slot_id`、`window_id`、`state`，不做乐观状态修改，等待服务端属性回包。
- QUICK_MOVE 输入格 0..8 → 玩家槽 9..44 逆序；玩家槽 9..44 及结果预览源 45 → 输入格 0..8 正序。
- 结果预览 45 不允许普通拿取或插入，但 vanilla QuickMove 仍可能将该槽作为来源；`SlotRule.can_quick_move` 将此能力与普通 `can_take` 分开表达。
- 已添加单槽位、属性解码、前置属性到达、输入格开关、quick-move 路由及协议包编码测试；行为说明写入 `docs/vanilla-1.21.1-client-behavior.md`。

## 验证
- Core run [48337839235](https://github.com/bslsjdk/mc-ai/actions/runs/48337839235)，SHA `390d215`：**success**，Format、271 tests、Clippy 全通过。
- Live run [48337839424](https://github.com/bslsjdk/mc-ai/actions/runs/48337839424)，同一 SHA：当前 **in_progress**，容器初始化中。待执行真实 1.21.1 服务端窗口打开、十属性同步、slot 0 禁用/启用、物品跳过禁用格进入 slot 1、输入槽返回 hotbar.8 的专项探针。
- 未获得 Live 最终成功前，Crafter 不能标记为端到端完成。

## 下一步
1. 等待 Live run `48337839424` 终态。
2. 若失败，读取 server integration 日志定位方块交互、菜单 raw ID、属性、Set Slot State、QUICK_MOVE 或服务端回包差异，再修复。
3. Live 成功后同步终态与证据，并把 Crafter 功能合并到主开发分支；合并后重新跑 Core 与 Live。
4. 后续继续从 1.21.1 实际源码评估其他非战斗菜单/玩家行为，不以菜单 ID 支持清单代替真实交互测试。


---

# 最新检查点 — 2026-12-09（Beacon 四级副效果 Core + Live 完整通过）

## 当前分支
- 功能分支：`rust/core-bootstrap`
- 当前 HEAD：`fd05f71748b7ce260342cbac8602aaf3796cdb3a`
- 进度记录分支：`qoder/records`

## Beacon 完成状态
- 基础 level-1 Beacon：菜单 ID 9 / 37 槽，payment tag 白名单、QUICK_MOVE 路由、静态效果 ID 映射、属性同步及服务端支付消耗均已实服验证。
- 四级金字塔：9×9、7×7、5×5、3×3 基座由 RCON 放置，并等待服务端 block entity `Levels=4`。
- 四级效果升级：重新打开 Beacon、重新支付 Emerald，发送 Speed + Speed，确认服务端把 primary 与 secondary 都保存为 `minecraft:speed`，客户端属性同步为 level=4、primary raw ID 0、secondary raw ID 0。
- 服务器状态经过双重验证：ScreenHandler property 0/1/2 与 block entity `primary_effect` / `secondary_effect` NBT；支付槽和玩家槽同步显示消费完成。
- Beacon raw effect IDs 是 Vanilla 1.21.1 静态 registry 的 ID：Speed=0、Haste=2、Strength=4、Jump Boost=7、Regeneration=9、Resistance=10。它不经 Configuration `registry_data` 下发。

## 通用本地玩家效果修复
- Join Game 直接建立 PlayerState，不建立远程 EntityStore 本地玩家记录；此前 Beacon 的合法 `entity_effect` / `remove_entity_effect` 被误路由到 EntityStore，导致 `MissingEntity(2)`。
- `PlayerState.effects` 现在保存本地玩家效果，分发层按本地 player entity ID 将效果包路由到 PlayerState，远程实体仍使用 EntityStore。
- Join Game / Respawn 清理旧效果；PlayerState 和 ClientState 新增本地/远程分流、效果移除和重生清理测试。

## 最新 CI（当前 HEAD）
- Core run [48334307439](https://github.com/bslsjdk/mc-ai/actions/runs/48334307439)：**success**，Format、全部 Test、Clippy 全绿。
- Live run [48334307486](https://github.com/bslsjdk/mc-ai/actions/runs/48334307486)：**success**，Rust disposable-server integration、Python reference-client probes、checkout cleanup、容器清理全部成功。
- 因此 Beacon level-1 基础流程和 level-4 secondary effect 升级均有当前 HEAD 的 Core + Live 证据。

## 下一步
1. 继续检视尚未完全专项实服验证的原版普通菜单，优先选择不重复已有功能的下一个 ScreenHandler。
2. 按固定链路推进：1.21.1 源码行为 → 槽位/属性数据模型 → 协议命令 → 单元测试 → disposable-server Live → Python reference-client probes。
3. 每项菜单单独记录其 Core/Live 证据；通用 Live 回归不代表每个菜单都已专项通过。

---

# 最新检查点 — 2026-12-09（本地玩家效果分流修复，四级 Beacon Rust Live 已通过）

## 当前分支
- 功能分支：`rust/core-bootstrap`
- 当前 HEAD：`fd05f71748b7ce260342cbac8602aaf3796cdb3a`
- 进度记录分支：`qoder/records`

## 本地玩家效果状态修复
- 上一个四级 Beacon Live run [48333114820](https://github.com/bslsjdk/mc-ai/actions/runs/48333114820) 失败于合法的本地玩家 `entity_effect` 包：Join Game 直接创建 PlayerState，不会创建远程 EntityStore 实体，所以旧的通用 EntityRuntime 路由返回 MissingEntity。
- ClientState 已扩展本地实体包分流：当 `entityId == PlayerState.entity_id` 时，`entity_effect` / `remove_entity_effect` 交给 PlayerState；远程实体仍走 EntityStore。
- PlayerState 新增 `effects: BTreeMap<i32, EntityEffect>`，保存本地玩家效果 ID、放大等级、剩余 tick、ambient、粒子和图标标志；Join Game/Respawn 清空本地效果。
- 新增 PlayerState 单测与 ClientState 本地/远程分流测试，验证本地效果插入、移除、重生清理，以及远程实体效果仍进入 EntityStore。

## 四级 Beacon Live
- Live 探针使用真实 9×9、7×7、5×5、3×3 四层铁块基座，等待服务器 block entity Levels=4。
- 重新打开 37 槽 Beacon 菜单，保留并验证 primary Speed；插入 emerald 支付后设置 Speed + Speed；确认 property 0/1/2、支付消耗及 primary_effect/secondary_effect NBT。
- 上一次失败时服务器日志确认基座三层成功填充（81、49、25 blocks）；真正阻断是客户端未处理本地玩家 entity_effect。修复后当前 Rust disposable-server integration 已 **success**。

## 当前验证（HEAD）
- Core run [48334307439](https://github.com/bslsjdk/mc-ai/actions/runs/48334307439)：**success**，Format、Test、Clippy 全成功。
- Live run [48334307486](https://github.com/bslsjdk/mc-ai/actions/runs/48334307486)：**in_progress**；Rust live protocol integration **success**；Python reference-client probes **in_progress**；cleanup 未结束。
- 四级 Beacon 尚不能标记 Live 全验证，直到 Python probes + cleanup 全部成功。

## 下一步
1. 轮询 Live run `48334307486`，确认 Python reference-client probes 和 cleanup 终态。
2. 如果 Python probe 失败，检查它是否覆盖 Beacon 改动以及首个实际错误；不要用 Rust integration success 替代完整 Live success。
3. Live 完整通过后，将四级 Beacon 标记为 Core + Live 通过；之后继续普通非战斗菜单或其他原版状态同步功能。

---

# 最新检查点 — 2026-12-09（本地玩家状态效果路由修复）

## 代码状态
- 开发分支：`rust/core-bootstrap`
- 当前 HEAD：`fd05f71748b7ce260342cbac8602aaf3796cdb3a`
- 进度记录分支：`qoder/records`

## 根因与修复
- Beacon 四级金字塔 Live 扩展在重开 Beacon 时，服务器向本地玩家（Join Game 直接创建，未经过 Spawn Entity）发送 `entity_effect`。
- 原 `ClientState` 只将本地玩家的 metadata/attributes 路由到 `PlayerState`；`entity_effect` / `remove_entity_effect` 落入远端 EntityStore，因本地玩家 ID 不存在而触发 `MissingEntity`。
- `PlayerState` 现在以 effect ID 为键维护服务端权威 `EntityEffect`；解析 amplifier、duration、ambient、show_particles、show_icon 标志，并支持移除与查询。
- 本地玩家效果包按 entityId 路由到 PlayerState；远端实体仍由 EntityStore 处理。Join Game / respawn 清理旧效果。
- 新增 PlayerState 单测和 ClientState 分发测试，覆盖效果增删、标志位、respawn 清理，以及远端实体仍走远端 store。

## 验证状态
- Core run [48334307439](https://github.com/bslsjdk/mc-ai/actions/runs/48334307439)，SHA `fd05f71`：**success**；Format、全部 tests、Clippy 全通过。
- Live run [48334307486](https://github.com/bslsjdk/mc-ai/actions/runs/48334307486)，SHA `fd05f71`：当前 **in_progress**；容器初始化阶段。待执行 Rust live integration 和 Python reference-client probes。
- Beacon 基础 Core + Live SHA `e50441f` 的此前双绿证据仍保留；本次四级 Speed II 扩展的最新 Live 以 `fd05f71` 工作流终态为准。

## 下一步
1. 等待 Live run `48334307486` 终态；确认四级 Beacon reopen + Speed II + payment consumption + cleanup 全链路通过。
2. 若失败，依据新服务端日志继续修复，不要跳过。
3. 通过后更新本文件为最终终态，并开始 Crafter 3x3 ScreenHandler 开发：raw type ID 7、46 slots、10 synced properties、set_slot_state、server-only result preview、vanilla QUICK_MOVE。


---

# 最新检查点 — 2026-12-09（本地玩家 entity_effect 路由修复，四级 Beacon Live 重跑中）

## 当前分支
- 功能分支：`rust/core-bootstrap`
- 当前 HEAD：`fd05f71748b7ce260342cbac8602aaf3796cdb3a`
- 进度记录分支：`qoder/records`

## 当前根因
- 四级 Beacon Live run [48333114820](https://github.com/bslsjdk/mc-ai/actions/runs/48333114820) 失败于 `rust/tests/live_server.rs:6659`：服务器发出 `entity_effect`，entityId 为本地玩家 ID 2；ClientState 把它送进远程 `EntityStore`，返回 `MissingEntity(2)`。
- 根因：Join Game 会直接建立 PlayerState，不会建立远程 EntityStore 记录；既有分发层只把本地玩家的 `entity_metadata` 与 `entity_update_attributes` 特殊路由到 PlayerState，漏了 `entity_effect` 和 `remove_entity_effect`。

## 修复内容
- `PlayerState` 新增 `effects: BTreeMap<i32, EntityEffect>`，作为本地玩家权威效果快照。
- 新增 `apply_entity_effect` / `remove_entity_effect`，按实体 ID 校验后解码 effect ID、amplifier、duration 和 flags。
- Join Game / Respawn 清空旧本地效果。
- `ClientState::apply_inbound` 在通用 EntityRuntime 之前将目标为本地玩家实体 ID 的效果包路由到 PlayerState；非本地远程实体仍使用 EntityStore。
- 新增 PlayerState 效果解码/移除/重生清理测试，以及 ClientState 本地与远程实体分流回归测试。

## 四级 Beacon 专项
- Live 新测试已按 9×9、7×7、5×5、3×3 层搭建 4 级 Beacon，RCON 确认 server block entity Levels=4 后重新打开 raw menu ID 9。
- 重新插入 Emerald payment，再调用 Speed + Speed 选择 level-II secondary；验证 property 0/1/2、支付消耗、primary_effect 和 secondary_effect NBT。
- 上一轮 Live 的四级流程已成功搭建三个新增层（服务器日志确认填充 81/49/25 个 block），失败发生在重新开菜单等待包时处理本地玩家 entity_effect；这部分已定位并修复。

## 当前验证
- 前一提交的四级 Beacon Core run [48333114986](https://github.com/bslsjdk/mc-ai/actions/runs/48333114986)：**success**；Live [48333114820](https://github.com/bslsjdk/mc-ai/actions/runs/48333114820)：**failure**，具体根因如上。
- 当前 HEAD 的 Core run [48334307439](https://github.com/bslsjdk/mc-ai/actions/runs/48334307439)：Format、Test、Clippy 均 success；workflow 正在完成 checkout cleanup。
- 当前 HEAD 的 Live run [48334307486](https://github.com/bslsjdk/mc-ai/actions/runs/48334307486)：目前 Docker container initialization；Rust Live integration 与 Python probes 尚未开始。
- 当前提交尚无四级 Beacon Live 成功证据，不得标记为已验证。

## 下一步
1. 轮询 Core `48334307439` 与 Live `48334307486` 的最终状态。
2. Live 的 Rust 实服集成应验证本地 entity_effect 能正确写入 PlayerState；随后四级 Beacon 流程继续验证双效果 NBT 与支付消耗。
3. 若再失败，检查最早 panic 和其对应 packet；不要在测试中吞掉合法服务端包。
4. Live 完整通过（Rust + Python + cleanup）后，更新此检查点并标记四级 Beacon 完成。

---

# 最新检查点 — 2026-12-09（Beacon Core + Live 全绿，转入 Crafter）

## 仓库状态
- 功能分支：`rust/core-bootstrap`
- 当前 HEAD：`b5032c661fb18ea91253250aa0ac3d6c3c030b45`
- 进度记录分支：`qoder/records`

## 已验证完成：Beacon
- Vanilla 1.21.1 ScreenHandler raw ID 9，37 槽：payment 0、玩家 main 1..27、hotbar 28..36。
- payment 槽上限 1，仅允许同步 `minecraft:item / minecraft:beacon_payment_items` tag 中物品；tag 未同步时 fail-closed。
- QUICK_MOVE 路由与原版分支顺序一致。
- 三个服务端属性：0=金字塔等级，1/2=primary/secondary effect raw ID + 1；客户端解码为 zero-based ID。
- 专用 `set_beacon_effect` 包；payment 消耗和 effect properties 完全由服务端决定。
- 静态 Vanilla 1.21.1 status-effect registry ID 已核对；四级 secondary 与 primary 相同表示 II，不允许独立选择另一个 secondary。
- Live 探针实际完成 level-1 Speed 选择和 payment 消耗，再扩建 9x9/7x7/5x5/3x3 金字塔至 level 4，支付第二件物品，选择 Speed + Speed II，并核对服务端属性及 block entity NBT。

## 最终验证证据
- Core run [48331885982](https://github.com/bslsjdk/mc-ai/actions/runs/48331885982)，SHA `e50441f`：**success**，Format、260 tests、Clippy 全通过。
- Live run [48331885959](https://github.com/bslsjdk/mc-ai/actions/runs/48331885959)，SHA `e50441f`：**success**，Rust disposable-server integration、Python reference-client probes、容器清理全部通过。
- 因此 Beacon 可标记为 **Core + Live 已验证**。旧记录中的“Python probes 进行中”已经过期。

## 当前开发任务：Crafter
已核对 1.21.1 原版源码：
- ScreenHandler 注册顺序 raw ID 7，菜单 46 槽：输入网格 0..8、玩家 main 9..35、hotbar 36..44、结果预览 45。
- 属性 delegate 共 10 项：0..8 各输入格 disabled state（0 enabled / 1 disabled），9 表示 triggered。
- C2S slot-state packet 名为 `set_slot_state`，字段 `slot_id`、`window_id`、`state`；服务端只接受空输入槽的 enable/disable 请求。
- 输入预览结果由服务器配方管理器计算；结果槽 45 是预览，不允许拿取/插入。
- QUICK_MOVE：输入格 0..8 → 玩家槽 9..44 逆序；玩家槽 9..44 → 输入格 0..8 正序；输出预览槽不允许拿取。
- 原版输入槽还有动态堆叠/空槽约束；开发时要检查 `CrafterBlockEntity.isValid/betterSlotExists`，不要把普通九宫格的全部插槽规则直接套用。

## 下一步
1. 实现 Crafter 的 46 槽布局、10 个属性解析、输入槽禁用状态同步及 `set_slot_state` 动作 API。
2. 按原版源码实现 QUICK_MOVE，结果槽保持服务端预览/不可取。
3. Core 测试覆盖属性边界、单槽状态按钮数据包、disabled slot 不可写和槽路由；Live 测试验证 raw menu ID 7、属性同步、关闭/启用输入格、物品移动和服务器配方预览。
4. 只有当前 SHA 的 Core + Live 都成功后，才标记 Crafter 完成。


---

# 最新检查点 — 2026-12-09（Beacon 四级副效果 Live 探针，CI 中）

## 分支状态
- 功能分支：`rust/core-bootstrap`
- 当前 HEAD：`b5032c661fb18ea91253250aa0ac3d6c3c030b45`
- 进度记录分支：`qoder/records`

## 已验证基线
- Beacon 基础路径提交 `e50441fdbdddba934e5a3a31be2d6f6b779d02e2)：Core [48331885982](https://github.com/bslsjdk/mc-ai/actions/runs/48331885982) **success**，Live [48331885959](https://github.com/bslsjdk/mc-ai/actions/runs/48331885959) **success**。Live 包含 Rust 1.21.1 服务端集成、Python reference-client probes、容器清理。
- Beacon 静态效果 raw ID 使用原版 1.21.1 注册顺序：Speed=0、Haste=2、Strength=4、Jump Boost=7、Regeneration=9、Resistance=10；效果属性同步值为 raw ID+1。
- Lectern Core + Live 在提交 `477e6628a51e10c0b5e88f969f097bcb24f68434` 已成功。

## 新增四级 Beacon 覆盖
- Live 测试从现有 level-1 Beacon 状态开始，先关闭旧窗口，再通过 RCON 分层添加铁块：底层 9×9（y-4）、下一层 7×7（y-3）、再上层 5×5（y-2），保留原有 3×3（y-1）。
- 通过服务端 block entity `Levels` NBT 和 scoreboard polling 等待实际 pyramid level=4，不假设方块更新后立即完成扫描。
- 重新放入 emerald、重新打开 Beacon、验证 raw menu ID 9 / 37 槽和已保存 primary Speed。
- QUICK_MOVE 放入一件支付物品，再调用 `set_beacon_effects(Speed, Some(Speed)))。
- 期望服务端同步属性：level=4、primary=Speed raw ID 0、secondary=Speed raw ID 0（ScreenHandler 属性 wire value 两者均为 1）。
- 交叉检查 payment 被消费、客户端 property 0/1/2 的值，以及 Beacon block entity 的 `primary_effect` 和 `secondary_effect` NBT 都为 `minecraft:speed`。
- 本轮新增功能提交：`04c40cffaf945092f77e89218684056581c9721b`；随后去除旧 Beacon window 的重复 close，最新 HEAD 为上方 `b5032c66`。

## 当前 CI
- Core run [48333114986](https://github.com/bslsjdk/mc-ai/actions/runs/48333114986)，当前 HEAD：queued / 尚未启动。
- Live run [48333114820](https://github.com/bslsjdk/mc-ai/actions/runs/48333114820)，当前 HEAD：in_progress / 初始化阶段。
- 该四级副效果探针尚未取得 CI 证据，不得标记为通过。

## 下一步
1. 检查 Core `48333114986`：先看 Format、Test、Clippy 是否全绿。
2. 检查 Live `48333114820`：Rust disposable-server integration、Python reference-client probes 和 cleanup 全部成功后才算四级 Beacon 闭环。
3. 若 Live 失败，按最早 panic 定位，重点检查 4 层基座坐标/方块层、Beacon level 更新时机、重新打开窗口同步、支付重新插入、属性 1/2 以及 NBT secondary effect。
4. 全绿后将 Beacon 标记为 Core + Live 完成，再从已检查的普通非战斗菜单继续。

---

# 最新检查点 — 2026-12-09（Beacon 静态效果 ID 修复，Core 全绿，Live Python 探针中）

## 当前分支
- 功能分支：`rust/core-bootstrap`
- 当前 HEAD：`e50441fdbdddba934e5a3a31be2d6f6b779d02e2`
- 进度记录分支：`qoder/records`

## Beacon 实现
- 1.21.1 raw menu ID 9，37 槽：payment 0、玩家 main 1..27、hotbar 28..36。
- Payment slot 只接受同步 `minecraft:item / minecraft:beacon_payment_items` tag，容量 1；tag 缺失时失败关闭。
- QUICK_MOVE 精确对应原版 PaymentSlot 和玩家槽位路由。
- 属性 0=Beacon pyramid level，属性1/2=primary/secondary registry raw ID + 1；客户端按属性协议偏移解码。
- `BeaconEffect` 有六种原版效果；`ClientRuntime::set_beacon_effects` 发送专用 `set_beacon_effect` 包，服务端消费支付物品并回传结果。
- 静态效果 ID 已基于 1.21.1 `StatusEffects.java` 注册顺序核对：Speed=0、Haste=2、Strength=4、Jump Boost=7、Regeneration=9、Resistance=10。注意这是静态 `Registries.STATUS_EFFECT`，不在 Configuration `registry_data` 包内；不能从动态 RegistryStore 查询。
- 原版界面源码显示 level 4 的 secondary button 将当前 primary effect 提升为 II，所以 secondary 只能与 primary 相同。
- 行为说明写入 `docs/vanilla-1.21.1-client-behavior.md`。

## 验证
- Core run [48331885982](https://github.com/bslsjdk/mc-ai/actions/runs/48331885982)，SHA `e50441f`：**success**，Format、260 tests、Clippy 均通过。
- Live run [48331885959](https://github.com/bslsjdk/mc-ai/actions/runs/48331885959)，SHA `e50441f`：截至本检查点 **in_progress**；Docker/RCON/Rust 环境与端口等待通过；Rust disposable-server integration **success**；Python reference-client probes 正在执行；cleanup 未结束。
- 较早 Live run [48329192751](https://github.com/bslsjdk/mc-ai/actions/runs/48329192751)，SHA `eec9786` 曾失败于错误地查询动态 `minecraft:mob_effect` registry。已改为正确的静态 1.21.1 raw ID 映射。
- `dfab6dc` 的 Core：Format、260 tests success，但 Clippy 报 `registry_key` 私有方法 dead_code；在 `e50441f` 将其公开后 Core 全绿。
- Beacon 不能标记为 Live 全验证，直到当前 Live workflow 的 Python reference-client probes 和 cleanup 都成功。

## 下一步
1. 继续轮询 Live run `48331885959`，查看 Python reference-client probes 与 cleanup 终态。
2. 若失败，检查该 workflow 的最早错误日志；如果 Rust 集成已通过，重点判断 Python probe 是否和本轮 Beacon 改动相关。
3. 当前 Live 通过后，为四级 Beacon 补实服测试：完整 9x9/7x7/5x5/3x3 金字塔，放入支付物品，选择 primary=Speed、secondary=Speed，确认两个属性和 block entity NBT 均为 Speed。
4. 完成四级验证后才标记 Beacon Core + Live 全覆盖，再继续下一个普通非战斗菜单。

---

# 最新检查点 — 2026-12-09（Beacon 静态效果注册表修复，CI 验证中）

## 仓库状态
- 功能分支：`rust/core-bootstrap`
- 当前 HEAD：`e50441fdbdddba934e5a3a31be2d6f6b779d02e2`
- 进度记录分支：`qoder/records`
- 前一项 Lectern：Core [48324612951](https://github.com/bslsjdk/mc-ai/actions/runs/48324612951) 与 Live [48324613578](https://github.com/bslsjdk/mc-ai/actions/runs/48324613578) 均通过，已完成 Core + Live 验证。

## Beacon 当前实现
- Vanilla 1.21.1 Beacon raw ScreenHandler type ID 9，37 槽：payment 0、玩家主背包 1..27、hotbar 28..36。
- Payment slot 限制为单件，仅允许同步 tag `minecraft:item / minecraft:beacon_payment_items` 中的物品；tag 不可用时关闭插入并拒绝猜测 QUICK_MOVE。
- Beacon QUICK_MOVE 分支对齐 `BeaconScreenHandler.quickMove`：payment 槽返还 hotbar 优先的反向玩家槽；玩家仅在支付槽为空、源堆叠数量恰为 1 且物品在 payment tag 时进入支付槽；其余主背包/快捷栏互转。
- 同步属性 0=金字塔等级、1=primary raw effect ID + 1、2=secondary raw effect ID + 1；客户端解码后暴露 zero-based raw effect IDs。
- `BeaconEffect` 覆盖 Speed、Haste、Resistance、Jump Boost、Strength、Regeneration，并校验金字塔等级和 level-4 secondary 只能选择与 primary 相同的效果。
- `ClientRuntime::set_beacon_effects` 使用独立 `set_beacon_effect` 数据包；支付消耗与属性变化仍由服务端处理。
- 已补 Beacon 槽位/QUICK_MOVE/属性同步单测、效果 ID 与 tier 规则单测、数据包 schema 编解码单测，以及 Live 实服流程（搭建 level-1 Beacon、放入 emerald、选择 Speed、验证服务端效果和支付消耗）。

## 本轮根因与修复
- 旧 Live run [48329192751](https://github.com/bslsjdk/mc-ai/actions/runs/48329192751)，SHA `eec9786`：Core success，Live failure。失败发生在 Beacon 菜单和支付物品插入成功之后，Live 测试尝试从动态 RegistryStore 查询 `minecraft:mob_effect/minecraft:speed`，结果为 None。
- 1.21.1 源码确认 `Registries.STATUS_EFFECT` 由 `StatusEffects::registerAndGetDefault` 初始化，是内建静态 registry，不属于 Configuration `registry_data` 下发内容。
- 已按 `StatusEffects.java` 声明/注册顺序核对 raw IDs：Speed=0、Haste=2、Strength=4、Jump Boost=7、Regeneration=9、Resistance=10。ScreenHandler 属性编码为 raw ID+1；`set_beacon_effect` 包发送 raw ID。
- 新实现使用明确的 Vanilla 1.21.1 静态 ID 映射，并在单测中锁定六个 ID；Live 探针不再依赖不存在的动态注册表。
- 新提交后 Format 已通过、260 项单测通过；此前 Clippy 报告 `registry_key` 私有方法变成 dead code，现已将其设为公开查询 API。当前 HEAD 的 Clippy 尚未取得最终结果。

## 当前 CI（当前 HEAD）
- Core run [48331885982](https://github.com/bslsjdk/mc-ai/actions/runs/48331885982)，SHA `e50441f`：最近一次观察为 in_progress；Format success、Test success、Clippy in_progress。
- Live run [48331885959](https://github.com/bslsjdk/mc-ai/actions/runs/48331885959)，SHA `e50441f`：最近一次观察为 in_progress；Docker 容器初始化中，游戏端口等待和 Rust Live integration 尚未开始。
- 不得把 Beacon 标记为 Live 通过，直到当前 HEAD 的 Live workflow 完整 success（Rust disposable-server integration、Python reference-client probes、cleanup 全成功）。

## 下一步
1. 先轮询 Core `48331885982` 和 Live `48331885959`。
2. 若 Clippy 失败，按日志修复并重跑；若 Live 失败，读取最早 panic 和服务器日志，重点看效果 raw ID、set_beacon_effect、服务端 property 更新、payment 消耗。
3. 当前 Live 通过后，再扩展 level-4 Beacon secondary effect 实服验证（当前 Live 只覆盖 level-1 primary Speed）。
4. Beacon Core + Live 完整通过后，再进入下一种普通非战斗交互菜单；源码、模型、协议、Core、Live 必须闭环验证。

---

# 最新检查点 — 2026-12-09（Lectern 专项 Core + Live 全绿）

## 仓库状态
- 功能分支：rust/core-bootstrap
- 当前 HEAD：477e6628a51e10c0b5e88f969f097bcb24f68434
- 进度记录分支：qoder/records

## Lectern 已实现
- Vanilla 1.21.1 raw menu type ID 17，单槽书本菜单，不附加玩家背包尾部。
- Payment/book slot 规则：禁止插入，单个栈上限 1，允许取出。
- 容器属性 0 保存服务端同步的零起始页码；只接受当前 active window 的 craft_progress_bar 属性包，迟到的旧窗口属性包被忽略。
- ClientState::lectern_page() 暴露已同步页码；未同步时返回 None。
- LecternButton 通过 enchant_item 按钮包映射上一页=1、下一页=2、取书=3、跳到 pageIndex=100+pageIndex。
- QUICK_MOVE 目标为空；原版讲台 quickMove 返回 ItemStack.EMPTY。常规 slot take 和取书按钮的状态变化均由服务端权威处理。
- 通用库存窗口同步的 tail_base 使用 checked_sub，修复 Option::then_some 的 eager evaluation 在 total=1 时计算 1-36 导致的下溢。
- 回归单测 lectern_quick_move_click_is_a_safe_noop_for_one_slot_window 覆盖非空讲台书槽 QUICK_MOVE。
- Live 的取书后 has_book=false 检查通过 execute store success score 写入 scoreboard，再 scoreboard players get 读取，不再依赖 say 广播文本。

## 最终验证
- Core run [48324612951](https://github.com/bslsjdk/mc-ai/actions/runs/48324612951)，SHA 477e662：**success**，Format、全部 Test、Clippy 全通过。
- Live run [48324613578](https://github.com/bslsjdk/mc-ai/actions/runs/48324613578)，SHA 477e662：**success**，Rust 1.21.1 disposable-server integration、Python reference-client probes、容器清理全部通过。
- 较早的 Live 失败已定位并关闭：
  1. 48323346607：单槽点击路径 then_some eager subtraction 下溢，后续由 checked_sub 和回归单测修复。
  2. 48324075660：游戏侧讲台取书成功，但 RCON test 把 say 广播当作命令响应；随后改用 scoreboard 状态读取并在 48324613578 全绿。
- Lectern 现在可以标记为 **Core + Live 已验证**。

## 下一步
1. 评估 BeaconScreenHandler（raw type ID 9）：1 个 payment slot + 36 个玩家背包槽，3 个服务端属性、payment item tag 和 set_beacon_effect 协议包。
2. 先从 1.21.1 源码确认 slot/QUICK_MOVE/tag/button 数据契约，再实现同步模型和专用动作 API。
3. Core + Live 验证后再进入 Crafter 等其他菜单；未实测的菜单不能宣称 Live 完成。

---

# 最新检查点 — 2026-12-09（Lectern 服务端状态断言修正）

## 仓库状态
- 功能分支：rust/core-bootstrap
- 当前 HEAD：477e6628a51e10c0b5e88f969f097bcb24f68434
- 进度记录分支：qoder/records

## 已完成修复
- 单槽 Lectern QUICK_MOVE 会经过通用库存同步路径；此前 bool::then_some(total - PLAYER_TAIL_SLOTS) 的参数被提前计算，在 total=1 时下溢。
- 已改为 total.checked_sub(PLAYER_TAIL_SLOTS)，并加入 lectern_quick_move_click_is_a_safe_noop_for_one_slot_window 回归测试。
- 最新 Core run [48324075717](https://github.com/bslsjdk/mc-ai/actions/runs/48324075717)，SHA 1f965c2：success，Format、Test、Clippy 全通过。
- Live run [48324075660](https://github.com/bslsjdk/mc-ai/actions/runs/48324075660)，SHA 1f965c2：failure，但已通过 Lectern 打开、页码动作、取书动作并到达清空状态检查；之前下溢已不再发生。
- 该 Live failure 的断言使用 execute if block ... run say，错误地假定广播文本会成为 RCON 命令响应。服务端日志实际出现 MCAI_LECTERN_EMPTY，说明 has_book=false 条件已成立。
- 已改用 execute store success score mcai_lectern mcai_probe if block ... minecraft:lectern[has_book=false]，然后通过 scoreboard players get 读取 0/1；避免混淆广播日志与 RCON 响应。
- 新提交 SHA：477e6628a51e10c0b5e88f969f097bcb24f68434。

## Lectern 覆盖范围
- Raw menu type ID 17，单槽书本布局。
- 服务端 property 0 页码同步；旧窗口 property 包丢弃。
- 按钮 ID 1/2/3/100+pageIndex 对应上一页、下一页、取书、跳页。
- 真实客户端 Use Item On 放书、空手开屏。
- 单槽 QUICK_MOVE no-op；取书之后服务器 has_book=false 和玩家物品归还检查。
- 当前页码变更、跳页、取书路径均已运行到上一轮 Live 的 block-state assertion；RCON scoreboard 断言修正后需重新完整跑通。

## 当前验证
- Core run [48324612951](https://github.com/bslsjdk/mc-ai/actions/runs/48324612951)，SHA 477e662：in_progress / queued 检查中。
- Live run [48324613578](https://github.com/bslsjdk/mc-ai/actions/runs/48324613578)，SHA 477e662：in_progress / queued 检查中。
- 不得将 Lectern 专项标记为 Live 通过，直到上述 Live run 以 success 终态结束。

## 下一步
1. 检查 Core run 48324612951 与 Live run 48324613578。
2. 若 Live 再失败，读取最早的 Rust test panic，不用后续容器日志替代失败根因。
3. 若 scoreboard 的值为 1，继续检查取回书本的 RCON clear 计数与菜单关闭/玩家背包同步。
4. 所有实服流程成功后才将 Lectern 标记为 Core+Live 验证完成。
5. 然后再评估下一项普通非战斗交互能力。

---

# 最新检查点 — 2026-12-09（Lectern 单槽 QUICK_MOVE 边界修复）

## 仓库状态
- 功能分支：`rust/core-bootstrap`
- 当前 HEAD：`1f965c2ba3792ca6b78010544fcc5eec005098e5`
- 进度记录分支：`qoder/records`

## 本轮修复
- Lectern 的 ScreenHandler 只有 1 个书槽，不附加 36 格玩家背包尾部。
- Live run `48323346607` 曾在 `runtime_inventory_clicks_match_live_server_slot_and_cursor_state` 中失败，日志定位到 `inventory_runtime.rs` 的 `(total >= PLAYER_TAIL_SLOTS).then_some(total - PLAYER_TAIL_SLOTS)`。
- 根因：Rust 的 `bool::then_some(value)` 会立即求值参数；即使条件为 false，单槽布局仍先计算 `1 - 36`，触发整数下溢。
- 已改为 `total.checked_sub(PLAYER_TAIL_SLOTS)`，保持容器不足 36 槽时 tail_base 为 None。
- 新增 `lectern_quick_move_click_is_a_safe_noop_for_one_slot_window` 回归测试，验证非空讲台槽位 QUICK_MOVE 不产生变更且不会崩溃。

## Lectern 已实现能力
- Raw menu type ID 17，单槽布局和不可插入规则。
- `craft_progress_bar` property 0 服务端同步当前页；旧窗口属性包忽略。
- `ClientState::lectern_page()` 读取已同步页码；未同步时返回 None。
- `LecternButton` 封装按钮 1=上一页、2=下一页、3=取书、100+pageIndex=跳页；通过 1.21.1 `enchant_item` 包发送。
- QUICK_MOVE 目标为空；常规书本取出由普通 slot click/服务器流程权威处理。
- 行为文档已写入 `docs/vanilla-1.21.1-client-behavior.md`。

## 最新验证
- Core run [48324075717](https://github.com/bslsjdk/mc-ai/actions/runs/48324075717)，SHA `1f965c2`：**success**，Format、Test、Clippy 全通过，含新增单槽 QUICK_MOVE 回归测试。
- Live run [48324075660](https://github.com/bslsjdk/mc-ai/actions/runs/48324075660)，SHA `1f965c2`：最新检查时仍 **in_progress**；Docker 容器、Rust 环境和游戏端口等待已通过，Rust live protocol integration 正在执行。
- 先前 `4db589b` Core run [48322334420](https://github.com/bslsjdk/mc-ai/actions/runs/48322334420) 与 Live run [48322334213](https://github.com/bslsjdk/mc-ai/actions/runs/48322334213) 均 **success**，但那时尚未加入讲台专项 Live 探针。

## 当前 Live 专项探针覆盖
- RCON 放置 Lectern，给玩家主手写入带两页内容的 writable_book。
- 客户端通过真实 Use Item On 放置书，再空手打开菜单。
- 验证菜单 ID 17、单槽和书本同步、初始页 0。
- 发送无目标 QUICK_MOVE，验证书仍留在 Lectern。
- 发送下一页、上一页、跳至页 1，等待服务端 property 0 更新。
- 发送取书按钮，验证 Lectern has_book=false 且 writable_book 返回玩家背包。
- 此探针只有在 Live run 最终 success 后才能标记为实服通过；若失败按日志定位，不得降级为只看 Core 结果。

## 下一步
1. 轮询 Live run `48324075660` 的终态。
2. 若失败，先判断失败发生在讲台探针之前还是之后；若之后，检查 writable_book SNBT、Use Item On sequence、菜单打开、property 更新与取书回包。
3. 若通过，将 Lectern 标记为 Core+Live 已验证。
4. 然后继续补齐其他普通非战斗菜单或通用方块交互状态验证；不要扩展到未验证的自定义服务器行为。
5. 每个菜单按源码、布局、状态同步、用户动作、Core、Live 证据闭环。

---

# 最新检查点 — 2026-12-09 14:24 UTC（Lectern 菜单与真实交互探针）

## 仓库状态

- 功能分支：`rust/core-bootstrap`
- 当前 HEAD：`b830da2ea7f05ab984a0335a1582d557209013d7`
- 进度记录分支：`qoder/records`
- Stonecutter 基线：Core CI `48319535128` 与 Live CI `48319535258` 均成功。

## Lectern 当前实现

- Vanilla 1.21.1 Lectern ScreenHandler raw type ID 为 17；菜单只有一个书槽 0，不带玩家背包尾部。
- `InventoryWindow.properties: BTreeMap<i16, i16>` 保存容器属性；`craft_progress_bar` 更新只作用于当前活动 window，旧 window 属性包会忽略。
- 属性 0 表示服务端同步的零起始页码；`ClientState::lectern_page()` 返回同步值，属性尚未到达时为 `None`。
- `LecternButton` 对应按钮 1=上一页、2=下一页、3=取书、100+pageIndex=跳页。运行时通过 1.21.1 的 `enchant_item` button-click 包发送，不本地推测页数，也不预测取书副作用。
- Lectern 只有 1 个槽位；禁止向槽位插入、本地保留取出能力；QUICK_MOVE 路由验证单槽布局后返回空目标，与原版 `quickMove` 返回 EMPTY 一致。
- 已增加 InventoryRuntime 单测、ClientState 页码同步单测、按钮 ID 边界单测；行为文档补入 1.21.1 源码核对结果。

## 最新验证

- 基础功能提交 `4db589b162989131875a42cc8515d57b106ffd85`：Core CI `48322334420` 成功（Format、Test、Clippy）；Live CI `48322334213` 成功（Rust server integration 与 reference-client probes）。
- 当前 HEAD `b830da2ea7f05ab984a0335a1582d557209013d7` 在上次检查时：Core CI `48323346809` 正在执行；Format 已通过，Test 正在执行，Clippy 待执行。Live CI `48323346607` 容器初始化中。
- 最新 Live 探针已添加，但尚未取得成功证据：通过 RCON 种入 writable book，模拟玩家对讲台放书、空手开屏；验证菜单 raw ID 17、单槽物品同步、无效 QUICK_MOVE、上一页/下一页/跳页和取书归还玩家背包。
- 初始页属性可能晚于 `window_items` 抵达，因此 Live 测试显式等待属性 0，而不是假设数据包顺序。

## 下一步（按顺序）

1. 轮询 Core CI `48323346809` 与 Live CI `48323346607`，先以当前 HEAD 的最终状态为准。
2. 若 Core 失败，检查具体编译/测试日志并修复；若 Live 失败，重点排查书本组件 SNBT、方块交互 sequence、讲台页属性同步、取书后的 block state 和背包归还。
3. CI 终态确定后，立即把准确结论同步到本文件；未通过的 Live 探针不得标记为完成。
4. 在 Lectern 专项 Live 通过后，继续完善通用交互动作的服务端权威状态回读和菜单生命周期测试。


---

# 最新检查点 — 2026-12-09 14:05 UTC（Stonecutter 配方选择与结果取出）

## 代码分支

- 功能主线：`rust/core-bootstrap`
- 当前 HEAD：`3d372ccda5fc46c82944e33fb1e4c632f76bf70f`
- 进度记录分支：`qoder/records`

## Stonecutter 当前能力

- `RecipeRuntime` 保留服务端 `declare_recipes` 中 Stonecutting 配方的声明顺序、输入 item IDs 和结果 ItemStack。
- `ClientState::stonecutter_recipe_candidates()` 根据当前输入槽返回有序候选。
- `ClientRuntime::select_stonecutter_recipe(index)` 使用 1.21.1 的通用 ScreenHandler button-click 包（协议名 `enchant_item`，字段 `windowId` + `enchantment`）选择结果；不本地伪造输出。
- Stonecutter 输出槽保持服务端权威。取出时由服务端处理配方解锁、输入消耗、结果刷新和声音。
- Live 探针扩展为：放入 Stone、从服务端候选中选择第一个配方、核对输出 item ID 与结果数量、QUICK_MOVE 取出结果、确认输入被消耗，再验证 Dirt 的普通背包路由。
- 结果数量从服务器声明的 recipe result 读取，不硬编码为 1。

## 验证状态

- Core run [48319535128](https://github.com/bslsjdk/mc-ai/actions/runs/48319535128)，SHA `3d372ccd`：**success**，Format、Test、Clippy 全部通过。
- Live run [48319535258](https://github.com/bslsjdk/mc-ai/actions/runs/48319535258)，SHA `3d372ccd`：**in_progress**；容器、Rust 环境与游戏端口等待已通过；Rust live protocol integration **success**；Python reference-client probes 正在运行，cleanup 尚未结束。
- 之前基础 Stonecutter 菜单/QUICK_MOVE Live run [48317951854](https://github.com/bslsjdk/mc-ai/actions/runs/48317951854)，SHA `ec02a7e6`：**success**，确认菜单 ID 24、38 槽、Stone 输入路由、Dirt fallback 和输入返回。
- Stonecutter 源码行为文档已写入 `docs/vanilla-1.21.1-client-behavior.md`；`runtime.rs` 支持清单也已列入 Stonecutter。

## 下一步

1. 等待 Live run `48319535258` 终态。
2. 若失败，先检查服务端 `declare_recipes` 的候选顺序与 `ButtonClickC2SPacket` 索引是否一致，再检查输出数量和目标槽位；不要猜测或本地强制修改结果。
3. Live 通过后，Stonecutter 可标记为端到端验证完成。
4. 后续优先推进 Lectern 或其他非战斗类菜单，继续按源码、数据模型、协议动作、Core、Live 闭环推进。


---

# 最终状态更新 — 2026-12-09（文档提交 CI）

主代码分支 `rust/core-bootstrap` 当前 HEAD：`6cbeaef1a7c8766f5cd648a6f74bf83b60171969`。

- Core run [48312861719](https://github.com/bslsjdk/mc-ai/actions/runs/48312861719)：**success**。文档/支持列表提交后 Format、Test、Clippy 全部通过。
- Live run [48312861729](https://github.com/bslsjdk/mc-ai/actions/runs/48312861729)：截至本更新仍 **in_progress**；Rust live protocol integration 已 success，Python reference-client probes 正在执行，cleanup 尚待完成。
- 功能代码 SHA `d8cdb3b` 的 Core 和 Live 两条完整工作流已双绿（Core `48312094445`、Live `48312094522`）；后者包含 Rust 实服、Python reference-client probes 和 cleanup 全成功。
- `6cbeaef` 仅同步 `rust/src/runtime.rs` 支持清单和 `docs/vanilla-1.21.1-client-behavior.md` 的 Loom/Cartography 细节，不改功能实现。上述 `d8cdb3b` 验证证据仍然有效。

当前未解决的工程任务仍是为 Merchant、Loom、Cartography 各自建立独立真实窗口交互 probe；目前只完成源码建模、Core 测试和通用 Live 回归。不要将通用 Live 回归误报为三个菜单均完成菜单级实测。

---
# 最新检查点 — 2026-12-09（Cartography Live 完成，行为文档同步）

## 代码分支状态

- 主开发分支：`rust/core-bootstrap`
- 最新 HEAD：`6cbeaef1a7c8766f5cd648a6f74bf83b60171969`
- `6cbeaef` 是纯文档/支持清单更新，基于已通过验证的功能代码 SHA `d8cdb3ba716f5ae2daf3f46ad4fbe8ad51c07ce3`，没有改变库存算法。
- 进度记录分支：`qoder/records`

## 已验证功能代码

- Core run [48312094445](https://github.com/bslsjdk/mc-ai/actions/runs/48312094445)：SHA `d8cdb3b`，Format、242 library tests、3 integration tests、Clippy 全成功。
- Live run [48312094522](https://github.com/bslsjdk/mc-ai/actions/runs/48312094522)：同一 SHA `d8cdb3b`，Rust 1.21.1 live protocol integration、Python reference-client probes、容器清理全成功。
- Brewing 的玻璃瓶 QUICK_MOVE 多空槽填充、热栏第9格返还槽确定性以及既有酿造台实服探针均已通过上述 Live 流水线。60 Blaze Powder 最终剩59是服务器激活燃料时消费1个的预期行为。
- Merchant、Loom、Cartography 都已完成菜单 ID/槽位布局/专用 QUICK_MOVE 分支/Core 单测；其中 Merchant 有四项专项测试，Loom 三项，Cartography 三项。它们尚无各自独立的真实 UI 点击探针，因此不得写成“各菜单 Live 专项通过”。

## 本轮实现细节

- Merchant ID19 / 39 槽：输入0/1正向返还、结果2逆向返还、玩家主背包/快捷栏分区互转；玩家 QUICK_MOVE 不填充交易输入；Quick Craft 被原版全局禁止；TradeOutputSlot 的扣料、交易次数和商人经验由服务端负责。
- Loom ID18 / 40 槽：BannerItem/DyeItem/BannerPatternItem 三种输入类别白名单；输入正序返还、输出逆序返还；特殊物品目标槽被占用时不回退到通用库存；BannerPatterns 结果和输入消耗交给服务端。
- Cartography ID23 / 39 槽：Filled Map 输入0；Paper/Map/Glass Pane 输入1；输出2不做本地 take/insert；Filled Map 与三种材料只进入对应输入槽；地图缩放/锁定/复制依赖服务器 MapState 与组件。
- `rust/src/runtime.rs` 支持清单现已包括 Loom、Cartography Table；`docs/vanilla-1.21.1-client-behavior.md` 已补充这两个 ScreenHandler 的源码行为与引用。

## 纯文档提交的待验证 CI

- 最新 HEAD `6cbeaef` 触发 Core [48312861719](https://github.com/bslsjdk/mc-ai/actions/runs/48312861719) 和 Live [48312861729](https://github.com/bslsjdk/mc-ai/actions/runs/48312861729)。截至本检查点，两者均为 queued/in_progress；它们验证文档提交后的完整分支状态，但不改变已经通过的功能代码 SHA `d8cdb3b` 的验证证据。

## 下一步

1. 检查 `48312861719` / `48312861729` 最终状态；若失败先判断是否与文档提交有关，不要覆盖既有功能验证证据。
2. 为 Merchant、Loom、Cartography 分别补独立服务端窗口 probe。Merchant 需生成带职业的村民并验证 open_window/raw menu ID19、交易输入同步及主背包/快捷栏 QUICK_MOVE；不要在本地预测 TradeOutputSlot 副作用。Loom 与 Cartography 则用 RCON 放置方块并交互，验证真实菜单打开、输入路由和服务器回传。
3. 下一菜单优先评估 Grindstone。它的输入谓词是 damageable 或带附魔物品，结果会移除非诅咒附魔、调整 repair cost、消费输入并生成经验；必须先找到足够完整的物品/组件能力模型，不能用 max stack=1 近似 damageable。
4. 保持模型闭环：读取 1.21.1 实现 → 划分槽规则和路由状态 → 明确本地预测边界 → Core tests → 独立 Live probe → 更新 checkpoint。

---
# 最新进度检查点 — 2026-12-09（Brewing / Merchant / Loom / Cartography）

## 代码分支与当前 HEAD

主开发分支：`rust/core-bootstrap`
本检查点对应代码 SHA：`d8cdb3ba716f5ae2daf3f46ad4fbe8ad51c07ce3`
进度记录分支：`qoder/records`

## 本轮完成

### Brewing Stand

- 对齐 Vanilla 1.21.1 `ScreenHandler.insertItem` 两阶段算法：先合并已有兼容堆叠，再按目标顺序填满多个空槽，直至源物品耗尽。
- 修复一次 QUICK_MOVE 将 3 个玻璃瓶分配到 3 个一物品药水槽的行为。
- 修复 Live 测试对 hotbar.8 目标槽未清空的前置条件漏洞。现在先通过 RCON 清空 hotbar.8，再等待客户端窗口槽40确认为空，最后验证空瓶返还的反向优先级。
- Blaze Powder 60 变 59 的观察归因于 Brewing Stand 服务端消耗 1 个粉末并设置 fuel=20，这是服务端预期状态，不应当按库存路由错误处理。

### MerchantScreenHandler（菜单 ID 19，39 槽）

- 输入 0/1 → 玩家槽 3..38 正向；输出 2 → 玩家槽 3..38 逆向。
- 主背包 3..29 → 快捷栏 30..38；快捷栏 30..38 → 主背包 3..29。玩家 QUICK_MOVE 不会自动填充交易输入。
- 交易输出 `TradeOutputSlot` 的取出会扣减交易输入、更新商人交易统计并发放经验；本地禁用输出预测，仍发送原版点击包，等服务端回传权威结果。
- `canInsertIntoSlot=false` 覆盖整个 Merchant 菜单，因此 Quick Craft 拖拽不做本地预测；普通直接点击输入槽仍可用。

### LoomScreenHandler（菜单 ID 18，40 槽）

- 槽位：旗帜输入0、染料输入1、图案输入2、输出3、主背包4..30、快捷栏31..39。
- 按 Vanilla 1.21.1 的具体物品类建立白名单：16 种旗帜、16 种染料、8 种 BannerPatternItem。
- 输入0..2 → 玩家4..39 正向；输出3 → 玩家4..39 逆向；玩家物品先按旗帜/染料/图案类别路由到对应唯一输入槽，其他物品再在主背包和快捷栏之间互转。
- 特殊分类物品目标槽满或不匹配时不会错误回退到普通库存区域。输出依赖选定图案和 BannerPatterns 组件；本地不生成结果，也不提前扣除旗帜/染料。

### CartographyTableScreenHandler（菜单 ID 23，39 槽）

- 槽位：Filled Map 输入0、材料输入1、结果2、主背包3..29、快捷栏30..38。
- 输入0仅接受 `filled_map`；输入1只接受 `paper`、`map`、`glass_pane`；结果槽禁止本地 take/insert 预测。
- 输入0/1 → 玩家3..38 正向；结果2 → 玩家3..38 逆向；玩家 Filled Map 只进入槽0，三种材料只进入槽1，其他物品走主背包/快捷栏互转。
- 地图结果由服务端地图状态（是否锁定、缩放等级及地图组件）决定；本地不伪造结果，不扣输入。
- 菜单 ID 与槽位映射来自固定目标版本 1.21.1 的 `ScreenHandlerType` 静态注册顺序；未知类型仍 fail-closed，不猜测路由。

## 验证证据

- Core [48312094445](https://github.com/bslsjdk/mc-ai/actions/runs/48312094445)：**success**，对应 SHA `d8cdb3b`。Format、Test、Clippy 全通过；日志显示 242 个 library tests + 3 个 integration tests 全部通过。Cartography、Loom、Merchant 专项测试均为 `ok`。
- Loom 前一完整 Live [48311063829](https://github.com/bslsjdk/mc-ai/actions/runs/48311063829)：**success**，对应 SHA `7028b03`。Rust live protocol integration、Python reference-client probes 和清理步骤均成功。此 SHA 已包含 Brewing 返还槽确定性修复和 Loom 菜单模型。
- 当前 Cartography Live [48312094522](https://github.com/bslsjdk/mc-ai/actions/runs/48312094522)：截至本检查点仍为 **in_progress**，对应 SHA `d8cdb3b`。容器初始化、Checkout、Python/Rust 环境和 Game/RCON 等待均完成；Rust live integration 正在执行，Python reference-client probes 尚未开始。不能将 Cartography 这版标记为 Live 已通过。
- Earlier Cartography Core run `48311824520` 曾因 helper 返回 `&HashSet` 却错误调用 `Arc::clone(&HashSet)` 而编译失败；修复提交 `d8cdb3b` 已通过上述 Core run。该历史失败已由当前 Core 成功覆盖。

## 尚未完成 / 下一步

1. 检查 Cartography Live run `48312094522` 的最终状态，分别确认 Rust live integration、Python reference-client probes、cleanup 是否成功。若失败，先读取失败测试与 RCON 服务端状态再修。
2. 当前 Merchant、Loom、Cartography 均已有源码对账和 Core 单测，但还没有各自独立的真实交互窗口探针。后续应逐个增加可重复 server-side 场景，不能从 Brewing 的 Live 通过推断这些菜单也通过。
3. 下一种候选菜单：Grindstone / Cartography / Stonecutter。Grindstone 输入槽要求可损坏或带附魔物品，结果会移除非诅咒附魔、重置修复成本并产生经验；不能仅凭物品 ID 白名单伪造该行为。Cartography 已建模；后续优先做能用同步 recipe/registry 信息严谨处理的菜单。
4. 每个菜单继续执行：核对 1.21.1 源码 → 定义槽位与状态约束 → 路由分支 → 本地预测边界 → Core tests → 可重复 Live probe → 更新此检查点。

---
# 最新进度检查点 — 2026-12-09 13:16 UTC

## 本轮进展：Brewing QUICK_MOVE 对账修正 + MerchantScreenHandler 接入

功能主线：`rust/core-bootstrap`
当前代码 HEAD：`372c1a075f1f747ce46911f7adb528476cf00dec`
进度记录分支：`qoder/records`

### Brewing Stand：插入顺序与返还目标确定性

1. 通用 `ContainerState::quick_move` 先遍历所有目标合并兼容堆叠，再按目标顺序遍历所有空槽，直到源堆叠耗尽。此行为对应 Vanilla 1.21.1 `ScreenHandler.insertItem` 的两阶段插入。对于 maxCount=1 的 PotionSlot，3 个玻璃瓶一次 QUICK_MOVE 会分配到三个空药水槽，不会在第一个空槽后提前停止。
2. Live 返还槽探针此前在 `02ef3aa` 失败于“必须进入窗口槽 40”的本地预测断言。旧测试没有先保证 hotbar.8 为空，目标槽假设不成立。现在测试先通过 RCON 清空 `hotbar.8`，并等待客户端同步确认窗口槽 40 为空，再执行瓶子返回；断言附带 changed_slots 和玩家 tail 诊断。
3. 单测现在实际执行从 Brewing slot 0 返回玩家库存，检查逆序目标序列 `(5..41).rev()`，以及一个瓶子进入槽 40、来源槽清空。该测试属于本次 Core 通过的测试集合。

### MerchantScreenHandler：菜单规则与 QUICK_MOVE

1. 根据 pinned Vanilla 1.21.1 `ScreenHandlerType` 注册顺序，raw menu ID 19 映射到 `minecraft:merchant`。窗口固定 39 格：交易输入 0/1、结果 2、主背包 3..29、快捷栏 30..38。
2. QUICK_MOVE 分支按原版实现区分：输入 0/1 返回玩家区间 3..38 正向遍历；结果 2 返回该区间逆向遍历；主背包 3..29 只转入快捷栏 30..38；快捷栏 30..38 只转入主背包 3..29。玩家物品 shift-click 不会自动填入交易输入槽。
3. 交易输出使用 `TradeOutputSlot`。其结果依赖交易 offer、剩余次数、输入物品、商人状态，并在取出时扣除购买物品、增加交易统计和商人经验。Rust 客户端将输出槽 2 的本地 take/insert 预测禁用，但仍发送原版点击包，等待服务端权威更新。
4. `MerchantScreenHandler.canInsertIntoSlot` 对所有槽位返回 false，因此 Quick Craft 拖拽分配的三个阶段必须作为本地预测 no-op；普通左/右键直接放置到两个标准输入 Slot 仍然允许。已增加针对该差异的单测。
5. `rust/src/player/inventory_runtime.rs` 新增 merchant menu-key、39 格布局校验、专用 QUICK_MOVE 路由与四个 Merchant 专项测试。`rust/src/runtime.rs` 支持列表及 `docs/vanilla-1.21.1-client-behavior.md` 已同步。

### 当前验证状态（必须区分）

- Core run [48309995646](https://github.com/bslsjdk/mc-ai/actions/runs/48309995646)：**success**，对应代码 SHA `372c1a0`。Format、Test、Clippy 均成功；236 个 library tests + 3 个 integration tests 通过。四个 Merchant 专项测试全部为 ok。
- Live run [48309995433](https://github.com/bslsjdk/mc-ai/actions/runs/48309995433)：**in_progress**，对应同一代码 SHA `372c1a0`。截至本检查点，容器初始化和 Checkout 已成功，Rust setup 正在进行；尚未进入 game port/RCON wait、Rust live integration、Python reference probes，因此不能宣称本轮实服通过。
- 先前 Live run [48307133728](https://github.com/bslsjdk/mc-ai/actions/runs/48307133728) 在 SHA `02ef3aa` 失败于 Brewing bottle return 本地断言；失败暴露的是测试未清空目标 hotbar.8 的前置条件漏洞。不能将该历史失败覆盖为成功。

### 当前未解决事项与下一条可执行任务

1. 等待并检查 Live run `48309995433` 的 Rust live integration、Python reference-client probes 和 cleanup 终态；若返还瓶子仍不在槽 40，使用失败诊断中的 changed_slots/player_tail 判定是同步、源物品或路由问题。
2. Merchant 当前已完成源码建模和 Core 单测，但尚无真实 Villager/Merchant 窗口的 Live probe。下一项应建立可重复村民交易场景，先验证 raw menu ID 19、39 格窗口和服务端交互，再验证玩家主背包/快捷栏 QUICK_MOVE 及输入槽返回路径。交易输出取出及经验/交易次数副作用仍必须以服务端权威状态为准。
3. Merchant Live probe 通过后，再推进下一种专用 ScreenHandler（优先 Loom 或 Horse），每项先锁定 1.21.1 源码的槽位顺序、Slot predicate、quickMove 分支，再写单测和实服探针。
4. 当前代码仍不应声称 Merchant trade result 在客户端可预测；交易价格/offer 数据的完整 client-side model 与 server reconciliation 不是本轮工作范围。

---
# 最新进度检查点 — 2026-12-09 12:14 UTC

## 本轮完成：AnvilScreenHandler 槽位策略、QUICK_MOVE 与 Vanilla 实服验证

Rust 功能主线：`rust/core-bootstrap`
当前代码 HEAD：`9d7216d9fb0190103f484358e4c9207596e8074c`
进度记录分支：`qoder/records`

### 实现内容

1. 根据 Vanilla 1.21.1 的 `ScreenHandlerType` 注册顺序，将 raw menu ID 8 映射为 `minecraft:anvil`。
2. Anvil 固定 39 格：输入槽 0/1、结果槽 2、玩家主背包 3..29、快捷栏 30..38。
3. 接入 ForgingScreenHandler 的 QUICK_MOVE 源码顺序：
   - 输入槽 0 或 1 → 玩家槽 3..38 正向遍历；
   - 结果槽 2 → 玩家槽 38..3 逆向遍历；
   - 玩家槽 3..38 → 输入槽 [0, 1] 正向尝试，第一格不接受时再尝试第二格。
4. 输入槽保留普通物品放入规则；结果槽本地预测禁用取出/插入，防止在客户端伪造铁砧结果、经验消耗、修复材料扣除或铁砧损坏副作用。原版点击包仍会发送；是否成功由服务器权威窗口更新决定。无预测变化不等于服务器拒绝。
5. 新增 3 个单测：`anvil_menu_applies_forging_slots_and_defers_output_prediction`、`anvil_quick_move_routes_match_forging_handler_source_logic`、`anvil_routes_reject_wrong_layout_and_out_of_range_source`。
6. 更新 `rust/src/runtime.rs` 支持 handler 文档，并在 `docs/vanilla-1.21.1-client-behavior.md` 记录源码调用链和验证边界。引用的是 1.21.1 社区反混淆源码，不宣称为 Mojang 官方源码。

### 实服验证证据

新增 Vanilla 1.21.1 Live 场景，以 RCON 在打开 Anvil 前写入 hotbar.0 Stone×5、hotbar.1 Dirt×7、hotbar.2 Cobblestone×11：
- 服务端打开 raw menu ID 8，窗口 39 格；
- RCON seed 检查全部为 true；客户端同步快照为 slot 30=(Stone ID 1,count 5)、slot 31=(Dirt ID 28,count 7)、slot 32=(Cobblestone ID 35,count 11)；
- QUICK_MOVE hotbar.0 与 hotbar.1 后，服务端源槽均被消费，分别进入 Anvil 输入槽 0、1；
- 两个输入槽占满后，对 hotbar.2 的 QUICK_MOVE 不改变窗口，本地无预测槽变化，RCON 确认 Cobblestone×11 仍留在原槽。

首次 Live 尝试曾在等待初始 Anvil 热栏快照时超时（菜单 ID/槽数断言已通过）。后续加入 RCON seed 与客户端槽快照联合诊断，第二次运行得到三项 RCON=true、客户端槽位与物品数量完全匹配，并通过完整 Live。未把第一次失败隐藏，也未据此错误修改槽位索引。

### 当前 CI（HEAD 9d7216d）

- Core run [48298831083](https://github.com/bslsjdk/mc-ai/actions/runs/48298831083)：**success**。Format、Test、Clippy 全部成功；228 个单元测试 + 3 个集成测试通过，3 个 Anvil 测试均为 ok。
- Live run [48298839975](https://github.com/bslsjdk/mc-ai/actions/runs/48298839975)：**success**。Rust live_server 3/3 通过；Python reference probes 10/10 通过；容器 cleanup 成功。

### 当前状态与下一任务

Anvil 的菜单识别、输入槽放置、玩家背包 QUICK_MOVE 方向以及双输入槽占用保护，已由单测和 Vanilla 实服验证。铁砧结果计算/重命名/附魔兼容性/XP cost/消耗材料/铁砧耐久损坏等完整语义仍由服务器负责，客户端当前不做本地结果预测。

下一项按菜单覆盖计划推进 Brewing Stand（raw menu ID 11，待再次对照 1.21.1 注册表和源码核验）：5 个专用槽 + 36 个玩家槽，共 41 格。先精确建模药水槽（Potion/Splash/Lingering/Glass Bottle、单格上限 1）、动态配料槽、Blaze Powder 燃料槽，再核对 BrewingStandScreenHandler 的每个 QUICK_MOVE 分支和原版 `insertItem` 返回值语义。配料合法性依赖 BrewingRecipeRegistry，不能拿静态猜测代替服务端知识；未知/未同步时必须 fail-closed。随后再推进 Merchant、Horse/Donkey 等 handler。

继续遵守：未知菜单不猜路由；菜单布局先校验总格数和源索引；本地预测与服务器权威状态分开；没有 RCON/服务端可见证据时明确注明验证边界；每个里程碑写入本分支再继续。

---

# 最新进度检查点 — 2026-12-09 11:41 UTC

## 本轮新增：EnchantingScreenHandler 槽位策略与 QUICK_MOVE

Rust 主线：`rust/core-bootstrap`
当前代码 HEAD：`526a8e9e68c3a87af6259c48839ebfe3f48175dd`

### 实现

1. 为 Vanilla 1.21.1 ScreenHandler raw type ID 13 注册 `minecraft:enchantment`，固定窗口布局为 38 格：2 个附魔输入格 + 36 个玩家库存格。
2. 槽位策略：
   - slot 0 是普通物品输入槽，但 max_count=1；
   - slot 1 只允许 `minecraft:lapis_lazuli`；
   - 两个菜单输入槽 QUICK_MOVE 到玩家库存尾部，逆序遍历；
   - 玩家库存中的青金石优先进入 slot 1；
   - 其他非空堆叠只在 slot 0 为空时进入 slot 0；原版只移动 1 件；
   - slot 0 已占用时，其他物品 QUICK_MOVE 无路由，不覆盖原物品。
3. 将 Enchanting handler 接入 `InventoryRuntime::quick_move_targets`，并更新 ClientRuntime 支持菜单说明。
4. 新增单测覆盖 raw type ID、38 格布局、slot 0 max_count、slot 1 lapis 限制、菜单输入到玩家库存的逆序路由、玩家物品的目标槽分类、slot 0 占用后的 no-op，以及非法布局/越界源槽。

### 实服测试

新增 Vanilla 1.21.1 Live Server 场景：
- RCON 在打开菜单前把 lapis×5 放入 hotbar.0、stone×3 放入 hotbar.1。
- 与 Enchanting Table 交互，验证服务器打开 raw menu ID 13、窗口 38 格。
- 对 lapis 源槽执行 QUICK_MOVE；RCON 断言服务器 hotbar.0 已不再含 lapis；本地预测快照显示 slot 1 为 lapis×5、slot 29 为空。
- 对 stone 源槽执行 QUICK_MOVE；RCON 断言服务器 hotbar.1 剩余 stone×2；本地预测快照显示 slot 0 为 stone×1、slot 1 保留 lapis×5。
- slot 0 已占用时再次 QUICK_MOVE；动作应无变化，RCON 继续确认 hotbar.1 为 stone×2。

**验证边界：**RCON 可直接读取玩家库存源槽，因此实服验证了源槽变化和“只移动 1 件”的数量结果；EnchantingScreenHandler 的两个内部输入格不是玩家 NBT 槽，本轮没有独立的服务器端目标槽读取接口。目标格内容由本地预测快照表示，不能把它写成直接读取的服务器槽位证据。测试不再等待一个可能不会发送的冗余 set_slot 回包，而是在点击前排空初始窗口同步，并用 RCON 验证服务器玩家源槽状态。

### CI 状态

- Core run [48293265418](https://github.com/bslsjdk/mc-ai/actions/runs/48293265418)：**success**。Format、Clippy 成功；225 个 library tests + 3 个 integration tests 全部通过。
- Live run [48293265427](https://github.com/bslsjdk/mc-ai/actions/runs/48293265427)：截至本检查点仍为 **in_progress**；服务器启动、Rust setup 成功，**Run Rust live protocol integration 已 success**；Python Reference-client probes 仍在运行，不能把整条 Live workflow 写成 success。
- 期间出现的失败均已区分并修正：最初 Live 用例在点击后等待 revision 更新超时；随后用服务器 RCON 断言源槽变化来验证 Vanilla 已接受的操作。Core 另一次因调试变量未使用导致 Clippy 失败，已删除未使用变量；当前 HEAD 的 Core 完整通过。

### 下一条可执行任务

1. 等待并检查 Live run 48293265427 的 Python Reference probes 与 cleanup 最终状态。
2. 实现并验证 AnvilScreenHandler（输入槽、第二输入槽、输出槽取出限制和 QUICK_MOVE 目标顺序），先按 1.21.1 源码建立槽位/菜单模型，再增加真实服务器窗口探针。
3. 后续依序补齐 Brewing Stand、Merchant、Horse/Donkey 等 ScreenHandler；每种菜单都要区分直接点击规则与 QUICK_MOVE 路由，未知行为 fail-closed。
4. 保持预测与服务器权威状态分离。没有可读取的服务器目标槽证据时，明确记录验证边界，不把预测写成服务器确认。

---

# 最新进度检查点 — 2026-12-09 10:34 UTC

## 本轮新增：合成 QUICK_MOVE 部分插入实服探针

Rust 主线 HEAD：46aea0c534b6d5a99daa5989f2ad60d82b3e1a45。
本轮主要测试提交：46aea0c534b6d5a99daa5989f2ad60d82b3e1a45。

### 实服测试建模与原版语义修正

1. 为 crafting result QUICK_MOVE 增加 Vanilla 1.21.1 Live Server 场景：背包 36 个格子全满，其中两个木板兼容堆栈分别有 2 和 4 个空位；2 个橡木原木在 crafting grid 中，产出为每次 4 个木板。
2. 第一次 craft 将 4 个木板合并到两个兼容堆栈；第二次 craft 只能再插入 2 个，剩余 2 个必须掉落。两根原木都被消耗，结果槽变空，两个木板堆栈都到 64，ItemEntity 为 oak_planks×2。
3. 上一次错误测试只留一个 62/64 堆栈，期望一次 QUICK_MOVE 连续消耗两根原木并掉落 6 个。真实 Vanilla 语义是：第一轮插入 2 并掉落 2；下一轮由于完全没有可插入空间，insertItem 返回 false，循环停止，第二根原木保留、结果槽仍有 4 个。该失败是测试预期错误，不是实现 bug。新测试用两个兼容堆栈构造总容量 6，确保第一轮完整插入、第二轮部分插入后溢出 2。
4. Live test 还检查客户端预测 drop 事件经 ItemEntity stack metadata 关联为 Observed，且 pending drop 数归零；服务端通过 RCON 验证两个满堆栈和世界实体数量。

### 当前验证

- 当前代码 SHA 46aea0c534b6d5a99daa5989f2ad60d82b3e1a45：Core run [48282087773](https://github.com/bslsjdk/mc-ai/actions/runs/48282087773) Format、Test、Clippy 全部成功。
- 当前代码 SHA 46aea0c534b6d5a99daa5989f2ad60d82b3e1a45：Live run [48282088555](https://github.com/bslsjdk/mc-ai/actions/runs/48282088555) 尚在 Initialize containers 阶段；尚未执行 Rust Live Server integration，不得宣称实服验证通过。
- 旧版单堆栈错误预期对应 Live run [48281545906](https://github.com/bslsjdk/mc-ai/actions/runs/48281545906)，Rust live test 失败在测试断言；诊断后的修正版已改用双堆栈总容量 6。

### 下一条可执行任务

1. 等待并检查 run 48282088555；若 RCON 或 ItemEntity 对账失败，按失败断言定位，不能跳过实服验证。
2. 实服验证 water_bucket remainder：输入格有空间时返回原输入格；输入格被其他剩余输入占据时进入玩家库存；玩家库存满且不能合并时生成 Bucket ItemEntity。
3. 为 ItemEntity destroy/pickup/merge 建立生命周期事件，清除已拾取/合并的实体观察状态，避免 Agent 将不存在的物品实体当作仍在地面。
4. 继续补充 anvil/enchant/merchant/horse 等 ScreenHandler 的真实槽位策略和 Live probes。

---
# 最新进度检查点 — 2026-12-09 10:22 UTC

## 本轮完成：库存预测掉落与真实 ItemEntity 对账

当前 Rust 功能主线：rust/core-bootstrap，HEAD=9a1d0ff266a37de1108430065965a33b26a72938。
本轮代码清理提交：8dc9110426bec90ede053ff5b8ab2f3b7e3a07b9；协议行为笔记提交：9a1d0ff266a37de1108430065965a33b26a72938。

### 关键根因与修复

1. Vanilla 1.21.1 的 ItemEntity 静态实体类型 ID 是 58。当前服务端未向客户端发送 minecraft:entity_type Configuration registry，因此运行时现在优先读取动态 registry；若无映射，则使用 pinned 1.21.1 的静态回退 ID 58。
2. Entity 的基础 tracked-data 字段占索引 0..7，ItemEntity 的 STACK 是索引 8。真实 entity_metadata 条目的结构是同级字段 key、type、value；type=item_stack，value 为完整 Slot。原先实现错误地从 value 内部读取 type/value，导致 live server 解析失败。现在已按真实解码结构读取。
3. 实体 ItemStack 的默认 max_count 改用与库存相同的 1.21.1 item catalogue；自定义 max_stack_size component 仍覆盖目录默认值。避免钻石剑等 intrinsic max_count=1 的物品被实体解码成 64。
4. InventoryRuntime 现在从普通 Throw 点击的源槽数量差计算掉落数量；合成溢出和 remainder drop 仍从 pending_drops 记录。实际 ItemEntity stack 更新按物品及组件身份、数量和 8 格方块半径匹配，并在 10 秒后将未匹配预测标为 Unobserved。这个匹配是邻近与堆栈一致性启发式，并非服务器提供的点击事务 ID；不得描述成绝对因果证明。
5. ClientRuntime 仅在已知玩家权威位置后才执行邻近对账；实体/堆栈快照复制后才可变借用库存。临时 DROP TRACE 输出已在清理提交移除，live assertions 保留。

### 当前验证证据

- 先前包含诊断输出的完整验证 SHA e7c4a9fd7b095ce1e4095fbac3068c185750aef3：
  - Core run [48279418858](https://github.com/bslsjdk/mc-ai/actions/runs/48279418858)：Format、Clippy 成功；218 个库测试 + 3 个集成测试全部通过。
  - Live run [48279419057](https://github.com/bslsjdk/mc-ai/actions/runs/48279419057)：Rust Live Server integration 成功；Python Reference probes 10/10；cleanup 成功。实服测试确认 Stone×1 与 Dirt×3 的 ItemEntity metadata 都被客户端观察并关联。
- 移除临时诊断输出后的当前代码 SHA 8dc9110426bec90ede053ff5b8ab2f3b7e3a07b9：
  - Core run [48280105233](https://github.com/bslsjdk/mc-ai/actions/runs/48280105233)：Format、Clippy 成功；218 个库测试 + 3 个集成测试全部通过。
  - Live run [48280105063](https://github.com/bslsjdk/mc-ai/actions/runs/48280105063)：在本检查点更新时间，服务器初始化、Checkout、Python/Rust setup、RCON 连通性均成功；Rust live integration 正在执行，尚未记录终态。9a1d0ff 为其后的文档提交，不改变代码。

### 当前代码限制

- 丢弃实体关联依赖 8 格空间邻近与 item/components/max-count 匹配；若同一地点存在同种物品的自然掉落、其他玩家掉落或服务端合并实体，协议没有提供 owner/action token 供严格归因。事件语义因此是 Observed/Unobserved，而不是 ServerAccepted(action_id)。
- 当前 live server 已实测 Throw 单件与整堆；合成部分输出溢出和桶类 remainder 的实际实体/槽位路线仍只有 Rust 规则测试，尚待 RCON live probe。
- Inventory action timeout 只记 Unconfirmed，不回滚可能已被服务器接受的预测；没有 vanilla 每点击 ACK。完整快照和对应槽/cursor 更新仍负责状态对账。
- pending drop 与 action/event 队列都有限容量；超时可清理未观察记录，但仍需进一步完善实体 despawn/pickup 后的生命周期事件。
- minecraft:entity_type 的静态回退 58 只适用于本项目固定的 Vanilla 1.21.1 / protocol 767；其他版本必须用各自映射。

### 下一条可执行任务

1. 等待并核验 run 48280105063 的 Rust live integration、Python Oracle 和 cleanup 最终状态。
2. 将 crafting partial-output overflow 与 water-bucket remainder（回到输入格、进背包、背包满后掉落）补成真实 Vanilla 1.21.1 RCON live tests。
3. 为 ItemEntity destroy/pickup/merge 建立独立生命周期事件，防止已观察实体消失后 Agent 仍将该预测视为世界中存在。
4. 扩展准确 ScreenHandler slot policy（anvil/enchant/merchant/horse 等），每种 handler 都以服务器实际窗口和 live probe 作为验收依据。

---
# MC-AI 长期交接记录（当前状态）

> **最新检查点：2026-12-09 09:02 UTC（14:02 UTC+5）**
> **功能开发分支：`rust/core-bootstrap`**
> **当前 HEAD：`e3a2a07245d2550c3423ce7c1b4fedbf8c74a72a`**
> **最后一个代码/测试提交：`2a63eefea71dd9f17e8837de926a9ae77fddb3de`**
> **记录分支：`qoder/records`**
> **Python Oracle：`qoder/general-session-oqp6b7`**

## 0. 当前恢复点：Crafting result QUICK_MOVE 已实现并通过服务器验证

### 0.1 核心行为

经核对 Minecraft Java 1.21.1 的 `ScreenHandler.internalOnSlotClick`、`CraftingScreenHandler.quickMove`、`CraftingResultSlot.onTakeItem` 和 `PlayerInventory.insertStack`，结果槽 Shift-Click 的实际行为是：一次客户端 QUICK_MOVE 点击触发服务端 ScreenHandler 内部重复执行 `quickMove`，直到没有物品移动、结果为空，或结果物品类型改变。客户端不应为每次合成重复发送点击包。

当前 Rust 实现：
- `RecipeRuntime::plan_crafting_result_quick_move` 在本地一次性模拟完整的原版重复循环，使用 1024 次上限保护异常状态。
- 输出插入按结果槽 quick-move 的反向玩家槽顺序模拟：屏幕槽 45→10（快捷栏优先，再主背包）；先合并所有兼容堆叠，再使用第一个可用空槽，不把一个输出任意分散到多个空槽。
- 输出完全无法移动时不消耗输入；只要发生部分移动，原版仍会消耗一轮配方并将未插入输出记录为 world-drop 预测。
- 每轮消耗 3×3 配方输入各 1 个；剩余容器优先放回刚清空的原输入格，与残留输入同物品/组件时合并，否则按 PlayerInventory 顺序插入（选中快捷栏→副手→已有匹配堆叠→首个空主库存格）。仍无法插入的余量记录为 world-drop 预测。
- 每轮后重新匹配下一次结果；只在下一个结果物品 ID 与本次结果相同时继续，和原版外层循环的物品身份判断一致。
- `InventoryRuntime::predict_click_with_crafting` 已把该 planner 接到工作台结果槽 `QUICK_MOVE`，产生一个最终 Click Container 数据包；`ClientRuntime` 仍只发送一次原版点击。预测状态只在 socket 写成功后提交，服务器更新仍决定权威状态。
- 未知 serializer、特殊/模组配方、未知 remainder、歧义结果继续 fail-closed，不猜测。

### 0.2 本轮提交

- `33fabbc50d2001538d140149751b68485fd09e54` — `feat(recipes): model vanilla crafting shift-click loop`。
- `d8b8bd984027afd6d04e032c4cad18f346c8d373` — 重复合成、部分输出、满背包和 remainder 测试。
- `00cedcdddbce5ecaa7919ffa94200724c69f5f51` — `feat(inventory): predict crafting result shift-click`。
- `e556db1ffc42e45e83537a3c46ed2ab32575f86b` — InventoryRuntime 集成预测测试。
- `0b75af8899f09bf981ffeaa7e15b3e8796769ea7` — 对真实服务器增加重复合成 Shift-Click 测试。
- `759972a56005fafccfd4fe921144e3fd567643fa` — 修正跨模块调用私有 `ItemStack::split_off` 的编译错误，改为在事务内显式维护堆叠数量。
- `324144c08d37596683e14b980c763324d26fe69d`、`fba3ff5feb06926726c616fad8b0bbda8d4ab607`、`49ca5a9eb26c060b2509527be11f583f61011574`、`9739aa0767fc258424e71909ace13b084b9dfc71`、`2a63eefea71dd9f17e8837de926a9ae77fddb3de` — 修正测试中的 Vanilla remainder/物品守恒预期并格式化。
- `e3a2a07245d2550c3423ce7c1b4fedbf8c74a72a` — 把已核实的 Shift-Click 调用链写入 `docs/vanilla-1.21.1-client-behavior.md`；该提交只改文档，功能代码与最后验证过的 `2a63eef` 相同。

### 0.3 验证证据

最后一个包含功能代码的提交 `2a63eefea71dd9f17e8837de926a9ae77fddb3de`：

| 验证 | 结果 | 证据 |
| --- | --- | --- |
| Rust Format | success | [Core run 48266156154](https://github.com/bslsjdk/mc-ai/actions/runs/48266156154) |
| Rust library tests | **200 passed, 0 failed** | Core job 148172024714 |
| Rust additional integration tests | **3 passed, 0 failed** | Core job 148172024714 |
| Clippy | success | Core run 48266156154 |
| Disposable Vanilla 1.21.1 server + RCON | success | [Live run 48266156106](https://github.com/bslsjdk/mc-ai/actions/runs/48266156106) |
| Rust live protocol integration | success | Live job 148172055960, step 7 |
| Python reference-client probes | **10/10 passed** | Live job 148172055960, step 8 |
| Container cleanup | success | Live run 48266156106 |
| Complete Live workflow | **success** | [Live run 48266156106](https://github.com/bslsjdk/mc-ai/actions/runs/48266156106) |

真实服务器用例：先把 3 个 oak log shift-click 进工作台，普通拾取一轮结果后将 cursor 清空，保留 2 个 oak log；RCON 清空玩家库存后，对结果槽执行一次 QUICK_MOVE。服务器最终 hotbar.8 为 `oak_planks × 8`，客户端收到的权威窗口 revision、结果槽、输入槽、hotbar tail 和 cursor 均与预期一致。Rust live integration 中 3 个测试全部通过。

单测额外覆盖：3 轮普通合成、逆序槽位合并、只能部分插入时的输出掉落、满背包不消耗输入、水桶 remainder 进入玩家库存、背包无法接收的桶余量 world-drop，以及最后一个水桶回到被清空的原输入格。以上 drop/remainder 的复杂组合目前有单测覆盖；真实服务器 live 用例覆盖的是可完整插入的重复合成流程。

开发过程中保留的失败证据与修正：最初 CI 发现格式问题；随后发现对私有 `split_off` 的跨模块调用；测试又揭示 QUICK_MOVE 的 remainder 在输入格被清空时应返回原输入格，而不是统一丢到世界。上述问题均修正后，Core 200+3 与完整 Live 工作流通过。失败运行没有被标记为成功。

### 0.4 明确边界

- 当前只对已建模的 Vanilla shaped/shapeless 配方执行预测。未知/特殊/模组 serializer 和未知 remainder 不开放预测。
- `pending_drops` 是客户端预测的掉落记录，不等于服务端实体已生成；服务端 item entity 仍是最终事实。
- socket 写成功不等于服务器接受。运行时会继续处理服务器 slot/window 同步，但还没有通用的 Agent 级 click transaction waiter、超时/拒绝/回滚 API。
- live 已验证常规 oak-planks 多轮合成；满背包部分输出、桶 remainder 掉落等极端情形目前是纯函数单测，尚未逐项做 RCON live 验证。

### 0.5 下一条可执行任务

**做库存操作的权威确认与预测协调层，然后补齐 crafting QUICK_MOVE 的 live 边界用例。**

1. 为每次库存动作记录 sync ID、发出时 revision、source/action、预测 changed slots/cursor 和本地预测快照。
2. 从唯一网络读取路径收集服务器 `set_slot` / `window_items` 更新；只有目标槽与 cursor 达到相应权威条件时才完成动作。注意特殊窗口 ID -1/-2 的语义及每个 ScreenHandler 独立的 revision。
3. 在超时、窗口被替换、revision 跳变、服务端拒绝或预测不一致时，丢弃预测副本并要求权威重同步；不要用后续旧包覆盖新窗口。
4. 把 predicted `pending_drops` 与实体 spawn/velocity/state 更新关联，明确生命周期，避免预测掉落记录长期残留或误报为真实掉落。
5. 补 RCON live：满背包无插入不消耗输入；部分输出插入后服务端确实生成剩余 item entity；water bucket remainder 分别返回输入格、进入玩家库存、背包满时掉落。
6. 加载测试后再评估多模组 recipe serializer 的扩展接口；未知行为继续拒绝，不能根据结果图标推断。

恢复纪律保持不变：功能代码只进 `rust/core-bootstrap`，进度记录只进 `qoder/records`；每个功能提交后分别验证 Format/Test/Clippy/Rust live/Python Oracle；服务器真值高于本地预测。

---

# 历史交接记录（2026-12-09 08:34 UTC 之前）

> **最新检查点：2026-12-09 08:34 UTC（13:34 UTC+5）**
> **开发分支：`rust/core-bootstrap`**
> **当前 HEAD：`b0e742448f66ede0f1b205f5074f6ebfbf77a1ff`**
> **记录分支：`qoder/records`**
> **Oracle 分支：`qoder/general-session-oqp6b7`**

## 0. 当前恢复点（2026-12-09 08:34 UTC）

### 0.1 Rust 主线近况

Python 参考客户端继续保留为行为 Oracle；Rust 是新功能主线。最近一轮主线完成了以下工作：

- b05f40e / e50694c / e90249b：把普通 crafting result Pickup 事务规划器接入 ClientRuntime.click_inventory，并把服务端确认的 selected hotbar slot 作为明确上下文；缺少权威选择值时拒绝预测。
- 500fe45 / 6c5fcac / f0700ab / a3ba412：对特殊、未知或未建模的 crafting serializer 采取保守处理；验证下一轮 crafting grid 的结果唯一且可预测后才更新本地 result slot。
- 7666bac：给 live crafting pickup 状态等待加超时，避免测试无限等待。
- 738a8d8：熔炉、熔炉高炉、烟熏炉的 slot 规则接入同步 cooking recipe 与 fuel tags。输入槽只接受对应菜单类型的可烹饪输入；燃料槽只接受同步 fuel 集合及空桶，空桶最大堆叠数为 1；输出槽只允许取出。
- 07812c6：为熔炉直接点击规则增加单元回归测试。
- 1617887 / 0efeeaa：新增真实 1.21.1 live probe，验证直接拾取 cobblestone 后尝试放入燃料槽会被拒绝，并能把物品放回玩家快捷栏。

### 0.2 当前验证状态

当前 Rust HEAD：b0e742448f66ede0f1b205f5074f6ebfbf77a1ff

| 验证 | 状态 | 证据 |
| --- | --- | --- |
| Rust Format | success | [Core run 48261619886](https://github.com/bslsjdk/mc-ai/actions/runs/48261619886) |
| Rust library tests | **192 passed, 0 failed** | Core job 148156648219 |
| Rust additional integration tests | **3 passed, 0 failed** | Core job 148156648219 |
| Clippy | success | [Core run 48261619886](https://github.com/bslsjdk/mc-ai/actions/runs/48261619886) |
| Live server setup + RCON | success | [Live run 48261620137](https://github.com/bslsjdk/mc-ai/actions/runs/48261620137) |
| Rust live protocol integration | success | Live run 48261620137, step 7 |
| Python reference-client probes | **10/10 passed** | Live run 48261620137, step 8 logs |
| Live container cleanup | success | Live run 48261620137 |
| Complete Live workflow | **success** | [Live run 48261620137](https://github.com/bslsjdk/mc-ai/actions/runs/48261620137) |

CI history retained:
- HEAD 0efeeaa Core run 48261136892 passed (192 + 3, Format, Clippy); Live run 48261136758 failed in the new probe because the assertion expected the furnace fuel slot to retain exactly coal[count=3]. That was an unstable assertion: the furnace can consume fuel while the probe runs; it did not establish that cobblestone was accepted.
- The probe was corrected in b0e7424 to assert the actual invariant: cobblestone is absent from furnace fuel slot and remains in player hotbar.2. Current Core passed (192 + 3, Format, Clippy); current Rust live integration passed; Python reference probes passed 10/10; disposable server cleanup passed. The complete Live workflow is successful.
- Earlier cancelled workflows remain cancelled, not successful.

### 0.3 下一条开发任务

**Implement crafting-result Shift-Click as a separate server-confirmed transaction state machine.** Do not reuse the single-Pickup planner:

1. Read and document the exact Vanilla 1.21.1 CraftingScreenHandler.quickMove and CraftingResultSlot.onTakeItem ordering from the pinned source references.
2. Model reverse player-slot insertion order (screen slots 45 down to 10), partial transfer, cursor invariants, per-craft ingredient consumption, recipe re-evaluation, remainder insertion and explicit world-drop outcomes.
3. Determine the repeat condition for successive crafts and stop when output cannot be fully/partly inserted, the recipe changes, or server state becomes ambiguous.
4. Treat each iteration as a server-confirmed action: wait for authoritative slot/cursor/revision updates before planning the next iteration. A successful socket write is not server acceptance.
5. Keep unsupported special/modded serializers, unknown remainders, and unmodeled side effects fail-closed.
6. Add pure planner tests for full transfer, partial transfer, inventory full, multiple crafts, remainder, recipe exhaustion, ambiguous next recipe and item conservation.
7. Add a live 1.21.1 + RCON test proving actual shift-click output, input consumption and resulting inventory contents. Only then remove the current result-slot Shift-Click refusal.

### 0.4 固定恢复纪律

- 功能代码只提交到 rust/core-bootstrap；长期记录只提交到 qoder/records。
- 每次恢复先检查当前 HEAD、最新 commit、实际源码和对应 Actions。
- Rust 单测、Clippy、Rust live server integration、Python Oracle probes 分开记录。
- 不把 Python Oracle 测试通过当作 Rust 功能通过；不把 socket write 成功当作服务器接受。
- 每个功能提交后同步记录 SHA、测试证据、失败尝试、剩余问题和下一项可执行任务。

---
## 0. 本轮最新进度（2026-12-09 04:45 UTC）

### 0.1 已完成：RecipeRuntime 基础配方知识和匹配

当前版本继承的实现：

- 解析 Vanilla 1.21.1 `minecraft:crafting_shaped` 和 `minecraft:crafting_shapeless` 的 ID、group、category、ingredients 和 result。
- shaped 模式把 wire 的 `gridWidth × gridHeight` 分组正确还原为原版 `RawShapedRecipe` 行优先布局；支持 3×3 平移、水平镜像和空格约束。
- shapeless 模式用至多 9 格的子集 DP 精确分配候选 ingredient，最多 (2^9=512) 状态，避免贪心误配。
- 只在唯一配方匹配时返回结果；畸形配方不会部分覆盖之前的有效配方快照。
- 全空 shaped recipe 不匹配空工作台。

固定 Vanilla 1.21.1 remainder knowledge：
- water_bucket → bucket
- lava_bucket → bucket
- milk_bucket → bucket
- dragon_breath → glass_bottle
- honey_bottle → glass_bottle

分类为 `KnownNone`、`Known(ItemStack)`、`Unknown`；非 pinned Vanilla ID 不会被错误判为“无 remainder”。bucket max stack 16、glass bottle max stack 64，从 1.21.1 item catalog 取得。

### 0.2 本轮新增：单次 crafting result Pickup 纯事务规划器

新增主线提交：

- `cba29d8b6f1f0eb11d475942d4ebe56a04ef2900` — `feat(recipes): plan single crafting result pickups`
- `a4b5177bd79ffc3b04871ea71e609a353da4a7c6` — rustfmt 格式修正
- `5c28e58438d2ceac9b269346a18b1887c68815f8` — 去掉不稳定的 `i32::div_ceil`，使用兼容表达式 `n / 2 + n % 2`，并移除未使用导入。

`RecipeRuntime::plan_crafting_result_take` 是纯函数式事务规划，不直接发包，也不修改调用方快照：
- 要求 9 格工作台、41 格 PlayerInventory 快照和有效 selected hotbar index。
- 要求当前工作台恰好匹配一个已同步 shaped/shapeless recipe；要求服务器当前结果与同步 recipe result 的物品/组件/数量一致。
- 左键移动完整输出；右键空光标时移动 (lceil outputCount/2 ceil)。无论拿到完整或半组，都只执行一轮配方输入消耗。
- 光标已有同类物品时，结果槽禁止部分拿取，必须完整容纳输出，否则返回 no-op；不同类光标也返回 no-op。
- 对输入逐格消费 1 个物品；若输入格被消耗空，则 remainder 放回原输入格；若输入格还剩相同 item+components，则按原版合并；否则进入玩家背包。
- 玩家背包插入顺序按 1.21.1 `PlayerInventory.insertStack` 建模：当前快捷栏格 → 副手 → 主背包中已有可堆叠物品 → 第一个空主背包格；不把盔甲格当作普通物品存放位。
- remainder 行为 Unknown 时拒绝； remainder 无法放入背包、原版将会丢弃到世界时，返回 `WorldDropRequired`，不静默抛弃物品。
- 所有事务先在克隆状态上模拟，错误不会改变原始输入数据。

**当前没有把这个 planner 接入 `InventoryRuntime.click` 或 `ClientRuntime.click_inventory`。** 工作台结果槽点击仍由 `CraftingResultPredictionUnavailable` 安全拒绝。该 planner 只覆盖单次普通左/右键 Pickup，不覆盖 Shift-Click 的反复合成循环、creative 模式、副作用统计/配方解锁或掉落实体。

### 0.3 当前验证状态

当前 Rust HEAD `5c28e58438d2ceac9b269346a18b1887c68815f8`：

| 验证 | 状态 | 证据 |
| --- | --- | --- |
| Rust Core Format | success | [Core run 48230661299](https://github.com/bslsjdk/mc-ai/actions/runs/48230661299) |
| Rust library tests | **182 passed, 0 failed** | Core job log |
| Rust additional integration tests | **3 passed, 0 failed** | Core job log |
| Clippy | success | Core run 48230661299 |
| Live server setup + RCON ready | success | [Live run 48230661276](https://github.com/bslsjdk/mc-ai/actions/runs/48230661276) |
| Live Rust protocol integration | success | Live run 48230661276 |
| Live Python reference-client probes | **10/10 passed** | Live run 48230661276 job logs |
| Live container cleanup | success | Live run 48230661276 |
| Complete Live workflow for HEAD 5c28e58 | **success** | [Live run 48230661276](https://github.com/bslsjdk/mc-ai/actions/runs/48230661276) |

Previous supported checkpoint:
- HEAD `67642e88b41b937a3bec3d224e4892e3308815bf` Core run [48229933036](https://github.com/bslsjdk/mc-ai/actions/runs/48229933036) success: 177 library tests + 3 integration tests, Format and Clippy all passed.
- Same HEAD Live run [48229933023](https://github.com/bslsjdk/mc-ai/actions/runs/48229933023) full success: Rust live protocol integration passed; Python reference-client probes **10/10 passed**; post steps and Stop containers passed.
- Earlier HEAD `87f2e46` Live run [48227864404](https://github.com/bslsjdk/mc-ai/actions/runs/48227864404) also completed successfully.

Recent CI failure history:
- `b30709d` failed Format; fixed by `2e0ce15`.
- `2e0ce15` compiled tests without a local ItemStack test import; fixed by `1bc4b36`.
- `1bc4b36` had 172 pass / 1 fail because an old test passed malformed `crafting_shaped data: {}`; parser rejection was correct; fixture fixed in `9b1001b`.
- `cf79946` remainder additions initially failed rustfmt; fixed in `3820ab8`.
- `cba29d8` initially failed rustfmt; fixed in `a4b5177`. Its follow-up compile then revealed unstable `i32::div_ceil` and one unused test import; fixed in `5c28e58`.
- `5c28e58` Core now passes 182 + 3 and Clippy. No failed test remains in current Core run.
- Live workflows canceled by newer pushes are not counted as success.

### 0.4 接入前的阻断点与下一步

架构检查确认：
- `ClientState` 已同时拥有 `InventoryRuntime`、`RecipeRuntime` 和 `PlayerState`。
- `PlayerState` 已从 `held_item_slot` 包记录 `selected_hotbar_slot`。
- 但是 `ClientRuntime.click_inventory` 当前直接调用 `InventoryRuntime.predict_click`；这个路径没有把 recipe snapshot 和 selected hotbar context 传给 inventory predictor。
- `InventoryRuntime.click` 仍在 crafting result slot 0 有输出时提前返回 `CraftingResultPredictionUnavailable`。

接入 result Pickup 前要补齐：
1. 在 `ClientState` / `ClientRuntime` 增加显式上下文转接，缺少 selected-hotbar 权威值时拒绝，不默认为 0。
2. 明确支持的 click mode/button 范围：只允许普通 Pickup 左/右键；Quick Move、Swap、Throw、Quick Craft 暂不放开。
3. planner 还要能生成完整的下一帧 screen-handler 差异，包括 crafting result slot 在输入扣除后的重新计算。若后续结果不唯一、存在未建模特殊/模组 recipe type 或输出不明，则拒绝整个本地预测。
4. 处理 46 槽工作台布局、player inventory tail 与 canonical player inventory 的镜像；Click Container changedSlots 只能包含当前 ScreenHandler 可见槽，offhand / armor 不能假装是当前窗口槽。
5. 对 server 同步结果槽、cursor、输入格及背包 tail 做原子状态更新；packet socket 写入成功后才提交本地副本，保持当前架构约束。
6. 先用单测比较 exact expected packet payload，再通过 Vanilla 1.21.1 disposable server + RCON 验证普通原料、water bucket 和 honey bottle remainder；通过前不拆除现有安全拒绝。
7. 后续另做 Shift-Click 输出事务：逆序插入 10..45、可能部分输出、onTakeItem 副作用、剩余输出掉落和 ScreenHandler 自动重复 crafting 循环；不得套用普通 Pickup planner。

---

# 历史检查点（按时间倒序保留）

> **恢复/开发检查点：2026-12-09 04:39 UTC（09:39 UTC+5）**
> **Rust 主线：`rust/core-bootstrap`**
> **Rust HEAD：`67642e88b41b937a3bec3d224e4892e3308815bf`**
> **记录分支：`qoder/records`**
> **Python Oracle：`qoder/general-session-oqp6b7`**

## 0. 最新检查点（2026-12-09 04:39 UTC）

### RecipeRuntime：1.21.1 shaped / shapeless 配方建模已完成基础阶段

本轮主线提交链：

- `b30709d` — 解析并保留 Vanilla shaped / shapeless crafting recipes；增加 shaped offset/mirror、shapeless exact matching、原子替换和测试。
- `2e0ce15`、`1bc4b36`、`9b1001b` — 依次修复 rustfmt、测试模块 ItemStack 导入、旧测试中的畸形 shaped recipe fixture。错误根因均已由 CI 日志确认。
- `a965ddd`、`cf79946`、`2b82a4f`、`3820ab8` — 共享 Vanilla item catalog 查询，并增加固定 crafting remainder 的已知/未知建模；最后一次提交只修正 rustfmt。
- `7f6361b` — 修复 protocol wire matrix 与原版 row-major 配方矩阵之间的方向映射；新增非对称 2×2 回归测试。
- `67642e8` — 拒绝全空 shaped recipe 与空网格的匹配，并增加回归测试。

实现范围：

1. `RecipeRuntime.apply_declare_recipes` 现在解析并保留 `minecraft:crafting_shaped` 与 `minecraft:crafting_shapeless` 配方的 ID、group、category、ingredient 候选物品和 result ItemStack；原有 smelting/blasting/smoking 集合逻辑保留。
2. shaped 数据包按 `gridWidth × gridHeight` 分组；实现先按协议实际扁平写入顺序还原 row-major 矩阵，再进行匹配。不能直接把 JSON 外层数组当成 Java 的 y 行数组。
3. shaped 匹配支持 3×3 工作台的平移、水平镜像、空格约束和网格外多余物品拒绝；所有 ingredient 都为空时永不匹配。
4. shapeless 通过最多 9 个占用格的子集 DP 做精确二分匹配，状态上限为 (2^9=512)，避免候选集合重叠导致贪心分配失败。
5. `matching_crafting_recipes` 返回所有匹配项；`unique_crafting_recipe` 仅在恰好一个匹配项时返回，歧义时不猜结果。
6. 配方快照解析先写入临时集合，所有受支持的 cooking/crafting 数据均解析成功后才整体替换；畸形数据不会污染上一个有效快照。
7. 新增 `CraftingRemainderKnowledge`：
   - `KnownNone`：空输入或已知 Vanilla 无固定 remainder 的物品；
   - `Known(ItemStack)`：有固定 Vanilla remainder 的物品；
   - `Unknown`：不在 pinned Vanilla 1.21.1 item catalog 中的 ID；可能是 Modded，不能把它当成无 remainder。

### Vanilla 1.21.1 固定 remainder 知识

核对 `Items.java` 中 `Item.Settings.recipeRemainder` 的实际注册，固定物品级映射共五项：

| 输入 | remainder |
| --- | --- |
| water_bucket | bucket |
| lava_bucket | bucket |
| milk_bucket | bucket |
| dragon_breath | glass_bottle |
| honey_bottle | glass_bottle |

remainder stack 的 maxCount 从 pinned `items.json` 读取：bucket 为 16，glass_bottle 为 64。powder_snow_bucket、鱼桶等不能因为外观或行为相似就擅自套用这张表。Modded item 当前返回 Unknown。

相关源码交叉核对：
- [1.21.1 Items.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/item/Items.java)
- [1.21.1 Recipe.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/recipe/Recipe.java)
- [1.21.1 CraftingResultSlot.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/screen/slot/CraftingResultSlot.java)
- [1.21.1 CraftingScreenHandler.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/screen/CraftingScreenHandler.java)
- [1.21.1 RawShapedRecipe.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/recipe/RawShapedRecipe.java)
- [1.21.1 CraftingRecipeInput.java](https://github.com/Soumeh/1.21.1-Deobfuscated/blob/main/minecraft/src/net/minecraft/recipe/input/CraftingRecipeInput.java)

### 当前验证（Rust HEAD `67642e8`）

| 验证 | 结果 | 证据 |
| --- | --- | --- |
| Rust Core Format | success | [Core run 48229933036](https://github.com/bslsjdk/mc-ai/actions/runs/48229933036) |
| Rust 单元测试 | **177 passed, 0 failed** | Core job logs |
| Rust 其他集成测试 | **3 passed, 0 failed** | Core job logs |
| Clippy | success | Core run 48229933036 |
| Live：容器启动与 RCON 就绪 | success | [Live run 48229933023](https://github.com/bslsjdk/mc-ai/actions/runs/48229933023) |
| Live：Rust protocol integration | success | Live run 48229933023, step 7 |
| Live：Python reference-client probes | **in progress at checkpoint** | Live run 48229933023, step 8 |
| Live：container cleanup | pending | Live run 48229933023 |
| 完整 Live workflow | **not yet concluded** | Python probes and cleanup pending |

重要：旧检查点中的 `87f2e46` Live workflow 现在已经实际完成成功（Rust protocol integration、Python reference probes、cleanup 均通过）。本轮新的 `67642e8` Live workflow 不能提前写成功，必须等 probe 和 cleanup 结果。

CI 失败历史与根因：
- `b30709d`：Format 失败，rustfmt 指出新增测试与解析函数的排版差异。
- `2e0ce15`：Format 修复后编译失败，新增 tests module 忘记导入 ItemStack；`1bc4b36` 修复。
- `1bc4b36`：172 passed、1 failed；旧 cooking test 使用 `data: {}` 的畸形 shaped recipe，严格 parser 正确拒绝；`9b1001b` 修为协议合法 fixture。
- remainder 知识代码初版：Format 发现两处排版差异；`3820ab8` 修复。
- `7f6361b`：Core 176 个 library tests + 3 个 integration tests 通过；`67642e8` 增加全空 shaped pattern 测试后，当前 Core 为 177 + 3 全通过。
- 不隐藏失败尝试；不得把被后续 push 取消的 Live workflow 计为通过。

### 仍未完成：合成结果槽事务预测

当前 `inventory_runtime.rs` 中工作台结果槽点击与 Quick Move 仍明确返回 `CraftingResultPredictionUnavailable`。本轮只完成配方与 remainder 知识层，**没有开放结果槽预测**。

从 1.21.1 `CraftingResultSlot.onTakeItem` 核对出的事务顺序：
1. 先对结果 ItemStack 执行 onCrafted / 统计合成数量 / 解锁配方。
2. 将输入库存裁剪成最小的 positioned recipe input。
3. 取得按 positioned input 顺序排列的 remainder 列表。
4. 遍历裁剪后的输入位置：每个非空输入消耗 1 个；若原输入在消耗后为空，remainder 放回原输入格。
5. 若原输入仍有剩余且与 remainder 的 item+components 相同则合并；否则把 remainder 插入 PlayerInventory。
6. PlayerInventory 放不下 remainder 时，服务端把 remainder 丢到世界中。当前客户端预测器没有完整的世界掉落副作用事务，不能静默丢弃或假装插入成功。

后续实现前还必须确认：
- shaped 配方必须用 positioned/cropped input 对齐 remainder 序列，不能简单把 9 个输入格与结果 remainder 数组按 1..9 机械对应。
- Vanilla shaped/shapeless remainder 默认由输入 item 的 `getRecipeRemainder` 决定；Modded recipe 可覆盖行为，所以 Unknown 或特殊 recipe 必须拒绝本地事务预测。
- 普通 Pickup 与 Quick Move 是两条不同路径。普通结果槽：左键取完整输出；右键取 ceil(outputCount/2)，但都只消费一轮配方输入；光标已有物品时，结果槽不可插入，也不可部分取走。
- Quick Move：CraftingScreenHandler 先逆序插入玩家槽 10..45；未能完整转移时，如果已转移部分，仍会触发结果槽 onTakeItem，剩余 output 可能掉落；ScreenHandler 还可能重复 Quick Move 以继续合成。不能将它简化成一次普通 pickup。
- 背包满时 remainder 的掉落需要真实表示；若尚未集成掉落实体/事件状态，先拒绝会造成掉落的本地预测。

下一阶段执行顺序：
1. 先补 Live run 48229933023 的 Python reference probes 与 cleanup 最终结果，并更新本文件。
2. 在 inventory runtime 中构建纯函数 crafting transaction planner：输入当前 9 格、cursor、输出、唯一匹配 recipe、remainder knowledge、player inventory snapshot；返回新状态或明确的 Unsupported/WorldDropRequired 原因，不直接写 packet。
3. 从原版源码实现 remainder 对齐、输入逐格扣除、输入格回填及 PlayerInventory.insertStack 的确切顺序。
4. 为左/右键、输出堆叠数大于 1、光标容量不足、多个 remainder、背包满、Modded Unknown、ambiguous recipe、shift-click 部分输出分别写单测。
5. 对 planner 做随机/穷举状态对比：输入格与输出堆叠边界，保证任何拒绝路径不修改原库存；任何成功路径的物品数量守恒（消耗的配方输入、生成的输出、remainder、明确的 world-drop event 分别计数）。
6. 先通过 Core，再用真实 1.21.1 disposable server + RCON 验证至少普通 plank 和 bucket remainder。通过前不开放结果槽发送。
7. 后续才做 Throw/Drop、Pickup All 和 inventory reconciliation。

### 固定执行纪律

- 开发只提交到 `rust/core-bootstrap`；交接记录只提交到 `qoder/records`。
- 每次恢复重新读取 HEAD、源码、最新 Core/Live Actions 和 checkpoint，不依赖聊天推测。
- 每项可见功能配单测；协议/服务器行为还必须有真实 1.21.1 + RCON 验证。
- 进度记录保留完整 SHA、CI 证据、测试计数、未完成项与下一条可执行任务。
- 测试未执行、失败、取消或仍在运行时如实标注；编译成功不等于功能成功。
- Agent 目标是普通玩家能力与服务器权威兼容，不伪造世界状态，不绕过服务端规则或反作弊。

---

# 历史检查点（按时间倒序保留）

> **恢复/开发检查点：2026-12-09 04:24 UTC（09:24 UTC+5）**
> **Rust 主线：`rust/core-bootstrap`**
> **Rust HEAD：`87f2e46d0dd93003397c524853674d2d33350c68`**
> **记录分支：`qoder/records`**
> **Python Oracle：`qoder/general-session-oqp6b7`**

## 0. 最新检查点（2026-12-09 04:24 UTC）

### CraftingScreenHandler 专用 Quick Move 已实现；Core 与 Rust Live 集成通过

代码分支本轮提交：

- `aef8dde322d1085790d5d601eec5ad72890d1626` — 初版 CraftingScreenHandler adapter 与 4 个单测。
- `42429f4a50c6ff7f3de5ab404d34384c0fe24f28` — rustfmt 修正。
- `3ff014ac4bd9e7b14e73b8453e0abf0600642948` — 增加真实 1.21.1 工作台集成测试，并修复 Clippy 的 range-loop lint。
- `87f2e46d0dd93003397c524853674d2d33350c68` — 对照原版 1.21.1 源码修正 crafting input → player inventory 的遍历方向。

实现范围：

1. Vanilla Java 1.21.1 的 `ScreenHandlerType.CRAFTING` raw menu ID 为 **12**；工作台布局固定验证为 **46 槽**：结果 0、输入 1..=9、玩家主背包 10..=36、快捷栏 37..=45。
2. 输入槽 1..=9 → 玩家背包 10..=45：**正序**。
3. 玩家主背包/快捷栏 10..=45 → 合成输入槽 1..=9：先尝试输入网格；只有网格完全不能接收时才回退到另一玩家背包区域。若网格能接收，即使只接收部分，也不再执行 fallback，匹配 Vanilla 的 `insertItem` 返回语义。
4. 玩家主背包 10..=36 无法放入输入网格时 → 快捷栏 37..=45 正序；快捷栏 37..=45 无法放入输入网格时 → 主背包 10..=36 正序。
5. 结果槽 0 的 Quick Move 明确拒绝；结果槽有非空输出时，通用 click prediction 也明确拒绝。结果槽规则同时禁止通用 QuickCraft 插入和 Pickup All 误收集。
6. **没有伪造合成结果预测。** `CraftingResultSlot.onTakeItem` 会触发配方材料消耗、剩余物品处理、放回输入格/玩家背包以及溢出掉落；这些行为尚未完整建模，因此当前不允许客户端本地预测取出结果槽。
7. 未知菜单和错误槽位布局继续明确拒绝；raw ID 映射只保证 Vanilla Java 1.21.1，不宣称兼容任意 Mod 注册表顺序。

新增 4 个工作台单元测试：

- `crafting_handler_routes_player_and_input_slots_using_vanilla_order`：46 槽布局、输入槽正序、玩家→网格优先级、网格满时的 main/hotbar fallback。
- `crafting_input_quick_move_is_predicted_but_result_side_effects_are_rejected`：输入转移预测、结果 Quick Move 与结果 Pickup 的拒绝。
- `crafting_pickup_all_excludes_the_result_slot`：双击收集不会错误吸走合成结果。
- `crafting_adapter_rejects_wrong_layout_and_out_of_range_sources`：45 槽错误布局和越界来源拒绝。

真实 1.21.1 服务器测试扩展 `runtime_inventory_clicks_match_live_server_slot_and_cursor_state`：

- 服务端打开工作台，确认 raw menu ID 12、46 槽同步。
- RCON 将 3 个橡木原木放入玩家 hotbar.0。
- 客户端 Quick Move 将其移入输入槽 1。
- 服务端重新计算出 4 个橡木木板结果，客户端收到的权威窗口状态与预测输入一致。
- 客户端尝试对结果槽 Quick Move 时，本地在发送前拒绝预测。

### 最新 CI（必须以当前 HEAD 为准）

| 验证 | Commit | 结果 | 证据 |
| --- | --- | --- | --- |
| Rust Core Format/Test/Clippy | `87f2e46` | **success** | [Core run 48227864232](https://github.com/bslsjdk/mc-ai/actions/runs/48227864232) |
| Rust 单元测试 | `87f2e46` | **169 passed, 0 failed** | Core job logs |
| Clippy | `87f2e46` | **success** | Core run 48227864232 |
| Rust Live protocol integration | `87f2e46` | **step success** | [Live run 48227864404](https://github.com/bslsjdk/mc-ai/actions/runs/48227864404), step 7 |
| Python reference-client probes | `87f2e46` | **in progress at checkpoint** | Live run 48227864404, step 8 |
| 完整 Live Server workflow | `87f2e46` | **not yet concluded** | Python probes and container cleanup pending |

失败/中断尝试透明记录：

- `aef8dde`：首次 Format 检查指出两处 rustfmt 差异；单测已通过，但 Clippy 指出 `needless_range_loop`。
- `42429f4`：修复格式后，169 项单测通过；Clippy 的 range-loop lint 仍失败。
- `3ff014a`：修复 Clippy 并加入真实工作台测试；Core CI 通过，但该提交对应的 Live workflow 在 Rust Live 阶段前被后续提交取消。
- `87f2e46`：修正输入槽到玩家背包的遍历方向后，Core Format/Test/Clippy 全部通过，169 项单测通过；最新 Live workflow 的 Rust 集成步骤成功，Python probes 尚未结束。
- 不得把 `87f2e46` 的完整 Live workflow 记为成功，除非 step 8 和容器清理最终通过。

### 下一阶段：合成结果的可验证建模

当前 `RecipeRuntime` 只保留 smelting/blasting/smoking 输入集合；`declare_recipes` 中的 `crafting_shaped` / `crafting_shapeless` 当前被忽略。因此不能仅凭结果槽同步的 ItemStack 就安全预测取出行为。

下一步按依赖顺序：

1. 扩展 `RecipeRuntime`，保留 1.21.1 crafting shaped/shapeless 配方的 ID、输入形状/匹配规则和结果。
2. 核对协议 `declare_recipes` 对 ingredients、result、recipe type 的实际结构；配方匹配必须处理空格、shaped pattern 平移、shapeless 多重集合和 item components。
3. 建立 recipe remainder 知识来源。先覆盖有确定 Vanilla remainder 规则的物品；未知/Modded remainder 不得猜测。
4. 建立合成结果槽事务预测：按配方消耗每个输入、计算 remainder、尝试回填输入槽、再按 Vanilla 顺序插入玩家背包，空间不足时模拟服务端丢弃副作用；任何无法完整计算的配方继续拒绝。
5. 用真实 1.21.1 服务端测试普通木板、工作台、工具耐久/桶类 remainder 等场景，再开放结果槽 Quick Move 与 Pickup。
6. 之后进入 Throw/Drop 单件与整堆真实服验证、Pickup All 真实服验证、inventory reconciliation。

### 固定执行纪律

- 开发只提交到 `rust/core-bootstrap`；交接记录只提交到 `qoder/records`。
- 每个功能必须配套单测；涉及协议/服务端行为时必须有真实 1.21.1 + RCON 验证。
- 每次恢复先查 Rust HEAD、代码、最新 Core/Live Actions 和本文件，不从聊天记录推断当前进度。
- 测试尚未执行、跳过或正在运行时，必须如实记录；不能把编译成功等同于功能成功。

---
> **恢复/开发检查点：2026-12-09 03:08 UTC+5**
> **Rust 主线：`rust/core-bootstrap`**
> **Rust HEAD：`076fd14eb89e625aed967d15c6e9fd48e48b6a5d`**
> **记录分支：`qoder/records`**
> **Python Oracle：`qoder/general-session-oqp6b7`**

## 0. 最新检查点（2026-12-09 03:06 UTC+5）

### Hopper 专用 Quick Move adapter 已实现；真实服务器 Rust 集成通过

- `51a43d7`：修正 Quick Move 空槽阶段，严格匹配 1.21.1 `ScreenHandler.insertItem`：先按遍历顺序合并所有兼容的非空堆叠；剩余物品只放入第一个可插入空槽后停止，不再继续分散到后续空槽。并在变更前完整验证目标索引，非法目标不会留下部分状态变更。
- `0be4a4d`：再对照原版实现修正合并阶段资格判断：Vanilla 合并到已有同物品+组件堆叠时不调用 `Slot.canInsert`；`canInsert` 只约束空槽放置。新增单测覆盖这一差异。
- `356204a`：为 1.21.1 Vanilla 菜单加受版本约束的 raw ID → handler key 映射；Hopper ID=16。依据 `ScreenHandlerType` 静态注册顺序及 `SimpleRegistry.add` 使用 `rawIdToEntry.size()` 作为 raw ID 的代码。`minecraft:menu` 并未在 Configuration Registry Data 中同步，因此不能从 `ClientWorld` 的同步注册表中查询它。
- `3984617`：移除错误的 `minecraft:menu` 动态同步注册表查找。
- `076fd14`：真实服测试改为让服务器在打开新 ScreenHandler 时按 Vanilla 顺序自动关闭旧屏幕，不等待 C2S Close Screen 不会发出的 ACK。
- Hopper 结构：5 个 Hopper 槽 `0..4`，玩家尾部 36 槽，合计 41；Hopper→玩家遍历 `[5,41)` 逆序，玩家→Hopper 遍历 `[0,5)` 正序。`quick_move_inventory_slot` 现在通过具体 handler key 选择 adapter；未识别的 numeric ID 明确拒绝，不猜通用布局。

### 源码依据

- `HopperScreenHandler` 构造 5 个 Hopper 槽，后接玩家 27 main + 9 hotbar；quickMove 的两条 `insertItem` 调用分别是 `[inventory.size(), slots.size())` 的逆序和 `[0, inventory.size())` 的正序。
- `ScreenHandler.insertItem`：第一趟仅匹配已有同物品/组件堆叠并尊重 `getMaxItemCount`；第二趟检查 `canInsert`，空槽放入一次后即停止。
- `ScreenHandlerType` 的 Vanilla 1.21.1 声明顺序中，generic_9x1..generic_3x3 为 ID 0..6；Hopper 位于声明序列第 17 个，raw ID 16。`SimpleRegistry.add` 明确以当时 `rawIdToEntry.size()` 作为新条目的 raw ID。
- 当前 ID 映射只覆盖 Vanilla 1.21.1 及已实现的菜单类型；没有 Modded menu registry handshake。不可把它描述成对任意模组注册顺序都通用；未来需要有模组侧实际 registry/key 或经验证的握手，未支持的类型继续拒绝。

### 当前验证（Rust HEAD `076fd14`）

- Rust Core [48218016152](https://github.com/bslsjdk/mc-ai/actions/runs/48218016152)：**success**。Format、Test、Clippy 全通过；144 passed，0 failed。新增/关键用例包括 Hopper ID=16 路由、5+36 布局、未知 ID 拒绝、第一空槽终止、已有堆叠合并不检查 `canInsert`、非法路由无部分变更。
- Live Server [48218016285](https://github.com/bslsjdk/mc-ai/actions/runs/48218016285)：**success**。临时 vanilla 1.21.1 服务端与 RCON 启动成功；Rust live protocol integration **3 passed, 0 failed**；Python reference-client probes **10/10 passed**；服务器容器与网络清理步骤通过。新增 Hopper 实测从服务端打开窗口，验证 `inventoryType=16`、41 槽同步、Hopper→玩家与玩家→Hopper 的本地预测及 RCON 权威库存结果。
- 先前 `48213303196` 失败的根因是把 `minecraft:menu` 当成 Configuration 同步注册表；`48217732999` 失败的根因是错误等待客户端发出的 Close Screen 包获得 ACK。两处均已从实现/测试中修正；不得把这两次失败隐去或当成成功。

### 下一步

1. 检查 [48218016285](https://github.com/bslsjdk/mc-ai/actions/runs/48218016285) 的 Python reference-client probes 最终结果；如果通过，记录完整 Live workflow success；如果失败，只修复具体 probe 根因。
2. Hopper adapter 已取得 Rust live + RCON 证据；下一类容器先研究 Furnace/Blast Furnace/Smoker。其 `AbstractFurnaceScreenHandler` 的路由依赖 recipe smeltability 与 fuel 分类，不能套 Hopper 的统一双向范围；需要先确定 recipes 同步/燃料标签数据来源，并实现 slot 1 的燃料过滤与 bucket=1 上限，再写真实服测试。
3. 后续补 inventory reconciliation：服务端拒绝/纠正、迟到 Set Slot、revision mismatch、窗口关闭竞态；继续补 block/entity semantic interaction。
4. 所有功能只进入 `rust/core-bootstrap`；本文件只进入 `qoder/records`。每个独立功能提交后同步 SHA、测试证据、边界和下一可执行任务。未跑测试不标完成。

---
> **恢复/开发检查点：2026-12-09 02:23 UTC+5**
> **Rust 主线：`rust/core-bootstrap`**
> **Rust HEAD：`8c0e78779e82bf97d10cb0411eb5ad611303120d`**
> **记录分支：`qoder/records`**
> **Python Oracle：`qoder/general-session-oqp6b7`**

## 0. 最新检查点（2026-12-09 02:23 UTC+5）

### 已完成并验证：物品堆叠上限真实服务器测试

- Rust Core [48211785120](https://github.com/bslsjdk/mc-ai/actions/runs/48211785120)：**success**，Format、Test、Clippy 全通过；138 passed，0 failed。
- Live Server [48211785115](https://github.com/bslsjdk/mc-ai/actions/runs/48211785115)：**success**，临时 vanilla 1.21.1 服务端启动、Rust live integration、Python reference probes 及清理步骤全部成功。
- 新增的 Rust live 断言已在服务器确认：bucket 15+4 合并为 16、cursor 保留 3；water_bucket 的堆叠上限为 1，不能合并/覆盖。Python probes 10/10。
- 失败的前置尝试 `7e998ae` 因 Clippy `get_first` lint 失败，已由 `8c0e787` 修正；失败历史保留，不将失败提交记作通过。

### 新一轮 Hopper 源码核对（尚未实现）

- 先检查 `mcsrc.dev`，但其页面在当前检索通道没有可读取源码内容；因此本轮补用 1.21.1 deobfuscated 源码镜像进行交叉核验，不能把网站无法读取误称为源码不存在。
- `HopperScreenHandler` 明确构造 5 个 Hopper 槽，后接玩家主背包 27 格和快捷栏 9 格，总槽位数为 41；索引范围为 Hopper `0..5`、玩家尾部 `5..41`。
- 原版 `quickMove`：Hopper 槽向玩家槽范围 `[5, 41)` 倒序插入；玩家槽向 Hopper `[0, 5)` 正序插入。
- 原版 `ScreenHandler.insertItem` 先按给定方向遍历匹配的非空堆叠，再按相同方向寻找空槽；空槽阶段只填充第一个可插入槽后停止。现有 `ContainerState::quick_move` 的第二阶段会继续分散剩余数量，存在差异，需要修正并增加回归测试。
- ScreenHandler 类型使用 `minecraft:menu` 注册表；不能在有注册表同步数据时只依赖固定 numeric ID 判断 Hopper。当前 inventory runtime 尚未保存 `inventoryType` 对应注册表 key。

### 下一项执行任务

1. 将 `minecraft:menu` registry entry key 从 ClientState 传给打开的 InventoryWindow，使菜单识别不依赖服务器/模组环境下可能变化的数值 ID。
2. 实现 Hopper adapter：验证 5+36=41 槽位布局，Hopper→玩家逆序、玩家→Hopper正序；未知/专用菜单继续明确拒绝。
3. 修正快速转移算法，使其与 1.21.1 `ScreenHandler.insertItem` 一致：先合并全部兼容堆叠，再只填充第一个可用空槽；同时在执行前验证目标索引，避免错误目标导致部分变更。
4. 为 registry key 解析、Hopper 双向路由、错误布局/越界源槽和空槽只填一个分别增加单元测试；再通过真实 vanilla 1.21.1 server + RCON 验证 Hopper 两个方向的最终权威库存。
5. 功能代码只进入 `rust/core-bootstrap`；本文件只进入 `qoder/records`。任何只通过单元测试或 socket write 的结果都不得标成真实服务器已接受。

---
> **恢复/开发检查点：2026-12-09 02:18 UTC+5**
> **Rust 主线：`rust/core-bootstrap`**
> **Rust HEAD：`8c0e78779e82bf97d10cb0411eb5ad611303120d`**
> **记录分支：`qoder/records`**
> **Python Oracle：`qoder/general-session-oqp6b7`**

## 0. 最新检查点（2026-12-09 02:18 UTC+5）

### 本轮完成：增加物品特定堆叠上限的真实服务器验证

- `7e998ae`：扩展 `runtime_inventory_clicks_match_live_server_slot_and_cursor_state`，利用临时原版 1.21.1 服务器和 RCON 验证：
  - 桶（bucket）从 15 + 4 合并时只能到 16，剩余 3 留在 cursor；
  - 水桶（water_bucket）最大堆叠数为 1，拿着一个再点另一个时不得合并或覆盖；
  - 测试检查 Rust 解码得到的 `max_count`，本地预测结果，以及服务端实际 chest slot / player cursor 状态。
- `8c0e787`：修正 Clippy 的 `get_first` lint，将首槽位读取改为 `.first()`。初次 CI 中 Format 和 138 项测试通过，但 Clippy 因该 lint 失败；修正后 Rust Core CI 已重新通过。
- 之前的实现 `c787330` 已从固定 64 改为使用锁定的 1.21.1 item catalog（一次解析、HashMap 平均 O(1) 查询），并支持 `minecraft:max_stack_size` 组件覆盖；`c3dd04a` / `12df02d` 已覆盖桶、组件覆盖和 quick-craft 单元测试。本轮补的是原版服务端权威状态证据，不把单元测试冒充真实服验证。

### 当前验证（HEAD `8c0e787`）

- Rust Core [48211785120](https://github.com/bslsjdk/mc-ai/actions/runs/48211785120)：**success**。Format、Test、Clippy 全通过；138 passed，0 failed。
- Live Server [48211785115](https://github.com/bslsjdk/mc-ai/actions/runs/48211785115)：**in_progress**。临时 vanilla 1.21.1 服务端与 RCON 已启动；Rust live protocol integration step **success**，包含新增的桶 / 水桶堆叠上限断言。Python reference-client probes step 仍在执行，因此整条 Live workflow 尚不能记为 success。
- 最近完整通过基线仍是 [48147710023](https://github.com/bslsjdk/mc-ai/actions/runs/48147710023)：Rust live integration 与 Python reference probes 10/10 均通过；但该基线不包含本轮新增的堆叠上限实服断言。

### 当前边界与下一步

1. 等待并检查 [48211785115](https://github.com/bslsjdk/mc-ai/actions/runs/48211785115) 的 Rust live protocol integration；若失败，读取失败日志，修复根因后重跑，不能降低断言。
2. Live 全通过后，将该结果写入本记录；确认 bucket=16、cursor=3、water_bucket=1 的服务器权威状态均成立。
3. 下一项按依赖推进 specialized ScreenHandler adapters：先核对 1.21.1 hopper / furnace 的槽位布局、canInsert/canTake、物品上限和 quick-move 顺序，再分别做单测与真实服务器验证。
4. 继续补 inventory reconciliation（服务端拒绝/修正、迟到 Set Slot、revision mismatch、窗口关闭竞态）以及 block/entity semantic interaction。
5. 功能代码只进入 `rust/core-bootstrap`；长期进度只进入 `qoder/records`。每个独立功能完成后立即同步记录 SHA、测试证据、边界和下一任务。

---
> **恢复/开发检查点：2026-12-09 01:08 UTC+5**
> **Rust 主线：`rust/core-bootstrap`**
> **Rust HEAD：`34b1378d7a2a0407e52ad7212e00df1a5599a20a`**
> **记录分支：`qoder/records`**
> **Python Oracle：`qoder/general-session-oqp6b7`**

## 0. 最新检查点（2026-12-09 01:08 UTC+5）

### 本轮完成：将 MovementTracker 接入 ClientRuntime

- `019fd5b`：新增 `MovementTracker::reset(sample)`，用于服务器位置校正后重建 movement comparison baseline；测试证明校正后相同 sample 不会重复发包，后续真实位移会基于新位置触发。
- `d83aba2`：ClientRuntime 增加 `movement_tracker` 和 `update_movement(sample)`：
  - 必须先收到 Join Game、拥有 player entity ID；没有 ID 时返回 `MissingPlayerEntityId`，不构造虚假的实体身份。
  - 先在克隆 tracker 上计算本 tick 输出。
  - 按 Vanilla 顺序依次发 `entity_action` 的 sprint/sneak edge commands，再发 MovementTracker 选择的最小移动包（position/look/position_look/flying）。
  - 所有选定 packet socket write 成功后才提交 tracker 与 kinematics；这证明 socket write，不代表服务器接受。
- `d83aba2` 还在收到服务器 `position` correction 并完成 Teleport Confirm + Position Look ack 后调用 `movement_tracker.reset(corrected_sample)`，防止下一次本地 sample 与服务器已拒绝的旧位置比较。
- `34b1378`：扩展 loopback integration test。假服务器发送绝对位置校正；客户端先按序回传 Teleport Confirm + 完整 Position Look；随后传入 x 增加 0.5 且 sprint/sneak 开启的 sample；服务端测试端检查两个 entity_action 的顺序和内容（Start Sprinting、Start Sneaking），最后检查 Position 包使用校正后的新坐标基线。

### 当前验证（HEAD `34b1378`）

- Rust Core [48147709864](https://github.com/bslsjdk/mc-ai/actions/runs/48147709864)：**success**。Format、Test、Clippy 全部通过；Rust 单元测试 **138 passed, 0 failed**；集成测试二进制 3 passed（没有 live 环境变量的 skip 路径，不单独作为真实服证据）。
- Live Server [48147710023](https://github.com/bslsjdk/mc-ai/actions/runs/48147710023)：截至本记录写入时，**Rust live protocol integration step success**；临时 1.21.1 server 与 RCON 启动/端口等待通过；Python reference probes step 仍为 **in_progress**，因此完整 workflow 不能记为 success。
- 先前 `4750918` 完整验证基线仍有效：Core [48146745736](https://github.com/bslsjdk/mc-ai/actions/runs/48146745736) success；Live [48146745695](https://github.com/bslsjdk/mc-ai/actions/runs/48146745695) success，Rust live integration 3 passed、Python probes 10/10。

### 仍需注意的边界

- `update_movement` 接收的是上层物理/输入系统给出的 post-physics `MovementSample`；本轮只负责 Vanilla 包选择、命令顺序和 tracker baseline，不是完整物理模拟器。
- 当前 `PlayerKinematics` 的 velocity_y 由 correction 模型维护；MovementSample 只带 velocity_x/z（对 vehicle sentinel 以及相关包选择）。未来整合完整 physics state 时要统一速度字段所有权。
- 位置 correction 和 MovementTracker 已通过 loopback 进行顺序验证，但 movement API 尚没有单独的真实服务器移动距离/RCON 对照测试。Python live probes 仍在跑，也不等价于 Rust movement runtime 的真实服证明。

### 下一步

1. 查询 `48147710023` 最终 workflow 状态；若 Python 10/10 通过，将其加入完整 Live 证据；若失败，先看失败的具体 probe。
2. 增加 Rust movement 真实服测试：通过 RCON 固定初始玩家坐标，发送可控样本（walk/sprint/sneak），通过服务器坐标或权威状态验证位移和 ground 状态；区分客户端 packet write 与服务端位置结果。
3. 将移动输入 API 与未来物理模型/Agent intent API 衔接，继续覆盖跳跃、游泳、攀爬、飞行/滑翔、载具控制；每类必须遵循 Vanilla 包和服务端允许状态。
4. specialized ScreenHandler 适配继续按依赖推进：hopper / furnace / crafting 的 slot rules 与 quick-move routes，逐类源码核对+真实服务器验证。
5. 库存 reconciliation：服务端拒绝/修正、迟到 Set Slot、revision mismatch、窗口关闭竞态。
6. 功能代码只进入 Rust 主线；本文件只进入 records 分支。

---


> **恢复/开发检查点：2026-12-09 00:59 UTC+5**
> **Rust 主线：`rust/core-bootstrap`**
> **Rust HEAD：`475091846716066e626dcc2b7491f404b6594c5d`**
> **记录分支：`qoder/records`**
> **Python Oracle：`qoder/general-session-oqp6b7`**

## 0. 最新检查点（2026-12-09 00:59 UTC+5）

### Position Correction 根因修复现已完整验证

- 先前 Live run `48145377452` 的实际失败是等待箱子的 `open_window` 超时。对照 1.21.1 服务端源码，发现 `ServerPlayNetworkHandler.onPlayerInteractBlock` 在 `requestedTeleportPos != null` 时不会调用容器交互。
- 根因：Rust `ClientRuntime::next_update` 没有处理 Play 的 `position`（Player Position And Look）包。已有的 `player/correction.rs` 只是未接入的数学模型；缺少 Teleport Confirm 时，服务端一直保持待确认的传送状态，后续 block use 会被忽略。
- `29313a5` 将修正接到唯一网络读取路径。收到 Play `position` 时：
  1. 验证并解析坐标、yaw/pitch、teleportId 和 x/y/z/yaw/pitch 五个 relative flags；
  2. 使用 `PositionCorrection::apply` 计算绝对/相对位置、角度与速度；
  3. 严格按顺序发送 `teleport_confirm`，再发送完整 `position_look`；
  4. 两次 socket write 成功后才提交新的本地 `PlayerKinematics`。
- `ClientPacketUpdate.position_correction` 返回本次校正信息，`ClientRuntime::kinematics()` 提供当前校正后的状态。
- `5f53ea6` 扩展 loopback 测试：模拟 Play→Configuration→Play 后发送位置修正；服务端测试端严格验证先收到正确 teleport ID 的 Teleport Confirm，再收到准确坐标/角度且 onGround=false 的完整位置确认。
- `3542af7` / `4750918` 为格式修正。

### 最新验证：HEAD `4750918`

- Rust Core [48146745736](https://github.com/bslsjdk/mc-ai/actions/runs/48146745736)：**success**。Format、Test、Clippy 全通过；**137 passed, 0 failed**。无环境变量的 live test binary 3 passed 属于 skip 路径，不单独算真实服验证。
- Live Server [48146745695](https://github.com/bslsjdk/mc-ai/actions/runs/48146745695)：**success**。
  - 临时 vanilla 1.21.1 服务器和 RCON 正常启动；
  - Rust live protocol integration：**3 passed, 0 failed**；
  - Python reference-client probes：**10/10 passed**；
  - 临时服务器容器和网络已清理。
- Rust live test `runtime_inventory_clicks_match_live_server_slot_and_cursor_state` 包含实际 chest 测试：客户端打开服务端箱子，验证 `open_window.inventoryType=2`（generic_9x3）和 63 个槽位；分别执行 chest→player 与 player→chest Quick Move，并通过 RCON 验证两边最终权威物品/数量。该测试随 Live integration step 成功，因此本轮 generic chest 快速转移已有真实 1.21.1 服务端证据。
- 先前 `09bb884` Live failure 的 chest `open_window` timeout 由 Position Correction 集成修复；失败记录保留，不覆盖历史。

### 当前已实现能力与边界

- Rust protocol/session、world/chunk、entity/player/inventory 模型和运行时。
- Agent 背包语义 API：`quick_move_inventory_slot(source_slot)`。
- Quick Move 仅对 1.21.1 generic_9x1..generic_9x6 与 generic_3x3 路由；其他 specialized ScreenHandler 明确拒绝，不猜 slot rules。
- Generic container 方向：容器槽→玩家尾部 36 格逆序；玩家尾部→容器槽正序。
- 库存特殊 Set Slot ID、玩家/容器 revision 独立性、越界 packet 拒绝和库存全量同步维度校验已有回归覆盖。
- Position correction 现在能 ACK 并更新 `ClientRuntime` 的 kinematics。但下一阶段必须把实际移动输入/预测也接到同一 kinematics 与 movement tracker，避免相对 correction 基于陈旧本地位置。

### 下一步（依赖顺序）

1. **Movement runtime integration**：让 ClientRuntime 的本地移动、Sprint/Sneak 状态和 MovementTracker 共享/更新 PlayerKinematics；确保 correction 之后重置 tracker 基线，服务端位置变化不会被旧采样覆盖。
2. **Specialized ScreenHandler adapters**：按原版源码和协议逐类实现 hopper / furnace / crafting 等 quick-move 规则，包括槽位布局、canInsert/canTake、物品栈上限和遍历顺序；每类加单测与真实服务器验证。
3. **Block/entity use API**：把 block interaction、ray/hit 数据、sequence 管理和实体交互提升为语义接口；必须保留服务端规则与权威状态确认。
4. **Inventory reconciliation**：覆盖服务端拒绝/修正、迟到 Set Slot、revision mismatch、窗口关闭竞态。
5. 维持代码分支 / 记录分支分离；每项独立功能先 Core，再 live，再更新本文件。

---


> **恢复/开发检查点：2026-12-09 00:56 UTC+5**
> **Rust 主线：`rust/core-bootstrap`**
> **Rust HEAD：`475091846716066e626dcc2b7491f404b6594c5d`**
> **记录分支：`qoder/records`**
> **Python Oracle：`qoder/general-session-oqp6b7`**

## 0. 最新检查点（2026-12-09 00:56 UTC+5）

### 本轮根因修复：接入 Vanilla Position Correction

- 上一 Rust Live run `48145377452` 在 chest quick-move 探针里超时，等待 `open_window`。此前的判断“Block Use packet 参数不对”只是候选原因，并未证实。
- 对照 1.21.1 `ServerPlayNetworkHandler.onPlayerInteractBlock` 发现：服务器会在收到 `PlayerPositionLook` 后，直到收到 `Teleport Confirm` 才清除 `requestedTeleportPos`；在此期间，`onPlayerInteractBlock` 明确拒绝 block interaction。
- 项目虽已有 `player/correction.rs` 数学模型，但 `ClientRuntime::next_update` 没有接收/应用 `position` packet，也没有发 `teleport_confirm` + 完整 `position_look`。这是独立客户端的真实功能缺口，也是 chest 不打开的根因。
- `29313a5` 将校正逻辑接入唯一网络 reader：
  - 解析 x/y/z、yaw/pitch、teleportId 及五个 relative flags。
  - 用已有 `PositionCorrection::apply` 计算绝对/相对坐标与角度，并保留/清零对应速度分量。
  - 严格按 Vanilla 顺序发送 `teleport_confirm`，再发送 `position_look`，两者都完成 socket write 后才提交本地 kinematics。
  - `ClientPacketUpdate.position_correction` 暴露本次校正结果；`ClientRuntime::kinematics()` 暴露最新运动状态。
- `5f53ea6` 扩展了 loopback runtime 测试：模拟 Play→Configuration→Play reconfiguration 后发送绝对位置修正；假服务器严格检查先收到正确 teleport ID 的 Teleport Confirm，再收到坐标/角度匹配且 onGround=false 的完整 Position+Look acknowledgement。
- `3542af7`、`4750918` 仅修正 rustfmt。

### 当前验证（HEAD `4750918`）

- Rust Core [48146745736](https://github.com/bslsjdk/mc-ai/actions/runs/48146745736)：**success**。Format、Test、Clippy 全通过；Rust 单元测试 **137 passed, 0 failed**，集成测试二进制 3 passed（无 live 环境变量的 skip 路径，不单独算真实服证明）。
- Live Server [48146745695](https://github.com/bslsjdk/mc-ai/actions/runs/48146745695)：截至本检查点整体 **in_progress**。临时 1.21.1 服务器启动、RCON 和端口准备全部通过；**Rust live protocol integration step 已 success**，其中包含实际开箱、识别 `generic_9x3` / 63 槽位、箱子→玩家和玩家→箱子的 Quick Move，以及 RCON 服务端最终槽位断言。Python reference probes 仍在执行，整条 workflow 尚不能标成 success。
- 之前 `09bb884` Live run [48145377452](https://github.com/bslsjdk/mc-ai/actions/runs/48145377452) 的 `open_window` timeout 已被上述修复覆盖；不把失败历史删除或改写。

### 当前已具备的 Agent 背包能力

- semantic API：`quick_move_inventory_slot(source_slot)`，仅支持 1.21.1 generic_9x1..generic_9x6 和 generic_3x3。
- generic container 方向：容器自身槽位→玩家尾部 36 格逆序；玩家尾部→容器自身槽位正序。
- 其他 ScreenHandler 暂时明确拒绝，不猜槽位和筛选规则。
- 真实箱子测试已经通过 Rust Live integration，预测与服务端 RCON 权威库存一致。

### 下一步

1. 查询 `48146745695` 的最终状态；确认 Python reference probes 也完成后再将 Live workflow 记为 success。
2. 继续把 PlayerKinematics 与实际 movement controller / tracker 整合：本轮已保证服务器 correction 能更新本地状态并按序确认，但还要确保本地移动输入更新同一 kinematics 基线，避免后续 relative correction 加到陈旧位置。
3. 按 1.21.1 原版具体 ScreenHandler 逐类增加 specialized quick-move adapter，建议先评估 hopper / furnace；每类都必须有准确 slot layout、canInsert/canTake、stack limit 和遍历顺序，以及真实服务器验证。
4. 继续补 block/entity use API，并基于真实服务端的权威更新做预测 reconciliation。
5. 功能代码只进入 Rust 主线；本文件只进入 records 分支。

---


> **恢复/开发检查点：2026-12-09 00:35 UTC+5**
> **Rust 主线：`rust/core-bootstrap`**
> **Rust HEAD：`5334fa681394c421b6ab260b1603530946a4140d`**
> **记录分支：`qoder/records`**
> **Python Oracle：`qoder/general-session-oqp6b7`**

## 0. 最新检查点（2026-12-09 00:35 UTC+5）

### 本轮开发 A：移除重复 Throw live probes

- `37d43b4` 后的 Live run `48135491211` 失败在后来附加的重复整堆 Throw 检查：服务端源槽已清空，但地面掉落实体查询没有在超时前观察到 Dirt×4。
- 深入检查 `rust/tests/live_server.rs` 后发现，原有库存集成流程在前面已经完整覆盖了单件 Throw 和整堆 Throw，并用服务端槽位 + item entity 检查真实结果。追加的第二份 Throw 测试是重复覆盖，且增加了受 item entity 拾取/查询时序影响的冗余逻辑。
- `6c6d5c3` 删除重复测试块，保留原有的真实服务器 Throw 测试；没有删除已有覆盖。

### 本轮开发 B：拒绝越界库存同步包

- `ebcbf28`：在 `InventoryRuntime` 增加服务端库存包边界校验：
  - window 0 的全量同步必须正好包含 46 个玩家 ScreenHandler 槽位。
  - 普通 window 0 Set Slot 必须位于 0..45。
  - 当前活动容器 Set Slot 必须位于该容器实际槽位范围。
  - 同一活动容器已建立槽位布局后，后续全量同步不得改变槽位总数。
  - 新增明确错误类型 `InvalidSlotIndex`、`InvalidSlotCount`；校验发生在 mutation 之前，避免错误包造成半更新。
- `5334fa6`：新增 3 个回归测试，覆盖玩家槽位越界、活动容器槽位越界、玩家 window 0 全量同步槽位数错误，并断言失败后 revision 与库存内容不变。

### 当前验证（HEAD `5334fa6`）

- Rust Core run [48143402319](https://github.com/bslsjdk/mc-ai/actions/runs/48143402319)：**success**。Format/Test/Clippy 全通过；单元测试 **131 passed, 0 failed**；集成测试二进制 3 passed（没有 live 环境变量的 skip 运行，不算真实服验证）。
- Live Server run [48143402156](https://github.com/bslsjdk/mc-ai/actions/runs/48143402156)：**in_progress**。临时 1.21.1 服务已启动，端口等待通过；Rust live protocol integration 正在执行，Python reference probes 尚未开始。
- `37d43b4` Live run `48135491211` failure 的根因是重复的附加 Throw test，而非原有 Throw 实现；原有单件/整堆 Throw 探针在该次运行中已越过，失败只发生在尾部重复测试。
- HEAD `5334fa6` 的 live 结果尚未取得，不能将 Core 通过外推为 Live 通过。

### 下一步

1. 检查 `48143402156` 的 Rust live protocol integration 与 Python reference probes 最终状态。
2. 如果原有 Throw 测试通过，记录其准确服务端断言；若失败，按原始测试日志定位，不降低断言。
3. 如果 live 全通过，再进入下一批真实容器 ScreenHandler 测试（箱子/熔炉）并按具体 vanilla slot rules 验证 quick-move；不能套用通用槽位顺序。
4. 随后推进库存权威状态 reconciliation：必须根据协议和实测区分本地 socket 写出、客户端预测、服务端 correction/full sync；不要臆造不存在的 click ACK。
5. 功能代码只进入 Rust 主线；本文件只进入 records 分支。

---


> **恢复/开发检查点：2026-12-08 18:55 UTC**
> **Rust 主线：`rust/core-bootstrap`**
> **Rust HEAD：`37d43b4b0a73881f74f3ebbc309572f19119a70f`**
> **记录分支：`qoder/records`**
> **Python Oracle：`qoder/general-session-oqp6b7`**

## 0. 最新检查点（2026-12-08 18:55 UTC）

### Throw 真实服测试与 revision 夹具修正

- `02351f8`：新增单件/整堆 Throw 真实服务器验证，使用不同物品类型并通过 RCON 检查源槽与地面 item entity。
- `02351f8` Core 首次失败：127 passed / 1 failed。失败断言把活动容器 revision 22 错误地期待到 window-0 player revision。
- 根因确认是测试夹具遗漏 window-0 初始全量同步；Protocol 767 的特殊 `windowId=-2` 更新忽略 stateId，不能把活动容器 revision 复制给玩家 inventory。
- `37d43b4` 修正夹具：先给 window 0 建立 revision 14，再打开 revision 22 的容器，验证 36 个主背包/快捷栏槽位镜像正确，同时 player revision 保持 14。没有修改运行时实现或放宽映射断言。

### 当前 HEAD `37d43b4` 验证

- Core run [48135491186](https://github.com/bslsjdk/mc-ai/actions/runs/48135491186)：**success**。Format、Test、Clippy 全部通过；Rust 单元测试 **128 passed, 0 failed**。集成测试二进制 3 passed（无 live 环境变量时是 skip 路径，不算真实服验证）。
- Live run [48135491211](https://github.com/bslsjdk/mc-ai/actions/runs/48135491211)：**in_progress**；临时 1.21.1 容器正在初始化，尚未运行 Rust live integration。
- 旧提交 `02351f8` 的 Live run [48135231889](https://github.com/bslsjdk/mc-ai/actions/runs/48135231889) 在 Rust live integration 中途被新 push 取消；没有 Throw 真实服结果。
- 旧提交 `02351f8` 的 Core run [48135231969](https://github.com/bslsjdk/mc-ai/actions/runs/48135231969) 为 failure，已由 `37d43b4` 的测试夹具修正解决；不要覆盖失败历史。

### 下一步

1. 等待并检查 `48135491211` 的 Rust live integration 与 Python reference probes。
2. 如果 Throw 的 RCON 检查失败，读取 workflow logs，定位实际实体生成/查询或库存更新时序；不降低断言。
3. Live 通过后更新本文件，记录完整证据。
4. 然后推进库存 server-authoritative reconciliation：拒绝/修正、迟到 Set Slot、revision mismatch、窗口关闭竞态。
5. 功能代码只进入 Rust 主线；长期记录只进入 records 分支。

---


> **恢复/开发检查点：2026-12-08 18:54 UTC**
> **Rust 主线：`rust/core-bootstrap`**
> **Rust HEAD：`37d43b4b0a73881f74f3ebbc309572f19119a70f`**
> **记录分支：`qoder/records`**
> **Python Oracle：`qoder/general-session-oqp6b7`**

## 0. 最新检查点（2026-12-08 18:54 UTC）

### Throw 真实服测试与测试夹具修正

- `02351f8`：为现有 Rust 1.21.1 live inventory 流程新增单件/整堆 Throw 服务端验证。Stone×3 丢弃 1 个后要求服务端 hotbar.1 为 Stone×2 且 item entity 为 Stone×1；Dirt×4 整堆丢弃后要求源槽为空且 item entity 为 Dirt×4。
- `02351f8` 的 Core CI Format 成功，但 Test 失败：127 passed / 1 failed。失败项是 `player_inventory_sync_id_mirrors_all_36_main_and_hotbar_slots_into_open_window`，断言玩家 revision 为 22，实际为 0。
- 根因是测试夹具没有先给 window 0 建立独立 revision 基线，却错误地期待特殊 `windowId=-2` 更新把活动容器 revision 22 复制到玩家 inventory。协议规则要求 `-2` 忽略 stateId，玩家与活动容器 revision 独立；运行时代码行为正确。
- `37d43b4` 只修正测试夹具：先对 window 0 应用 stateId=14 的全量同步，再开箱并应用容器 revision 22；最后断言玩家 revision 仍为 14。没有放宽槽位映射断言，也没有改运行时代码。
- 真实服 run `48135231889`（对应 `02351f8`）已通过临时服务器启动和端口等待，Rust live integration 正在执行；它可能会因新提交触发 concurrency cancellation。其结果仍需单独检查，不能外推到 `37d43b4`。

### 当前 HEAD 验证

- `37d43b4` Core run `48135491186`：**in_progress**，尚未取得 Format/Test/Clippy 最终结果。
- `02351f8` Core run `48135231969`：**failure**，127 passed / 1 failed；失败原因及夹具修正见上。
- `02351f8` Live run `48135231889`：截至本检查点 Rust live integration **in_progress**，临时服务器和端口等待均成功。
- 不得把任何仍在运行的 workflow 记为成功。

### 下一步

1. 检查 `37d43b4` Core run `48135491186` 的最终 Format/Test/Clippy。
2. 检查 `02351f8` Live run `48135231889` 的 Rust live integration 是否完成；若完成，检查 Throw 两项 RCON 断言是否通过。即使通过，也要在记录中注明测试代码 SHA 是 `02351f8`，不是最新 Core 修复 SHA。
3. 若 `37d43b4` Core 通过，再确保最新 HEAD 有完整 Live workflow；若旧 Live run 被取消，则用最新 HEAD 重新触发 live 验证。
4. 后续优先处理库存 server-authoritative reconciliation：拒绝/修正、迟到 Set Slot、revision mismatch、窗口关闭竞态。
5. 功能代码只进入 Rust 主线；交接记录只进入 records 分支。

---


> **恢复/开发检查点：2026-12-08 18:52 UTC**
> **Rust 主线：`rust/core-bootstrap`**
> **Rust HEAD：`02351f850bda719225565276b9283e3c2c936e10`**
> **记录分支：`qoder/records`**
> **Python Oracle：`qoder/general-session-oqp6b7`**

## 0. 最新检查点（2026-12-08 18:52 UTC）

### 本轮开发：Throw 单件/整堆真实服务器验证

- 从旧记录恢复时先核对了仓库：默认分支仍是 Python Oracle；Rust 功能主线是 `rust/core-bootstrap`；长期记录分支是 `qoder/records`。
- Rust 前一 HEAD `b821f745` 已包含 Protocol 767 玩家库存特殊同步 ID `-2` 的修复，以及 revision 隔离回归测试；当前 Rust 主线 HEAD 更新为 `02351f8`。
- 新提交 `02351f8` 在 `rust/tests/live_server.rs` 的现有临时 1.21.1 真实服库存集成流程中增加 Throw 验证：
  - `drop_one_inventory_item(37)`：从 hotbar.1 的 Stone×3 丢弃单件，断言预测源槽为 2，并通过 RCON 验证服务端源槽 Stone×2、世界 item entity Stone×1。
  - `drop_inventory_stack(38)`：从 hotbar.2 的 Dirt×4 丢弃整堆，断言预测源槽清空，并通过 RCON 验证服务端源槽为空、世界 item entity Dirt×4。
  - 两种物品使用不同 ID，避免 RCON 查询把两个掉落实体混淆。
- 这是测试代码提交，不代表 Throw 已通过真实服验证。

### 当前验证状态（提交 `02351f8`）

- Rust Core workflow：run `48135231969`，Format **success**；Test **in_progress**；Clippy 尚未开始。
- Live Server workflow：run `48135231889`，临时 1.21.1 服务容器仍在初始化；Rust live integration 和 Python reference probes 尚未开始。
- 两条 workflow 均未完成；不能把此提交记为测试通过。
- 之前 `b821f745` 的 Core/Live runs `48132081735` / `48132081973` 均因后续 push 被取消，不作为成功或失败证据。

### 下一步

1. 先检查 `48135231969` 和 `48135231889` 的最终状态。
2. 如果 Core Test/Clippy 失败，读取具体 job logs，修复后再推送。
3. 如果 Live Rust integration 失败，重点核对 RCON `data get entity ... Item.count` 的输出格式、丢弃实体的生成与拾取延迟；不要降低断言来掩盖失败。
4. Live 通过后，将最终 run 状态和具体证据补写到本文件。
5. 再继续完善库存 reconciliation：服务端拒绝/修正、迟到 Set Slot、revision mismatch、窗口关闭竞态。
6. 功能代码只进入 Rust 主线；本文件只进入 records 分支。

---


> **恢复/开发检查点：2026-12-08**
> **Rust 主线：`rust/core-bootstrap`**
> **Rust HEAD：`4f3870ea7fc90cb705dfb34139d132d06a7807ab`**
> **记录分支：`qoder/records`**
> **Python Oracle：`qoder/general-session-oqp6b7`**

## 0. 最新检查点（2026-12-08）

### 本轮实现：Protocol 767 Set Slot 特殊同步 ID

- Minecraft 1.21.1 的 `ClientboundContainerSetSlotPacket` 特殊 ID：`CARRIED_ITEM = -1`、`PLAYER_INVENTORY = -2`。来源：1.21.1 packet mappings 与协议文档。
- 原实现只处理了 `-1`；合法的 `-2` 会落入 u8 window ID 转换并被错误拒绝。
- `4f3870e` 已实现 `-2`：
  - slot 解释为 PlayerInventory 索引 0..=40，而不是 player-screen 的 slot id。
  - 映射回 window 0 canonical slot。
  - 如果存在活动容器，主背包/快捷栏会同步到活动 ScreenHandler 的尾部 36 格；盔甲/副手只更新 canonical player inventory。
  - 忽略该特殊包的 stateId，不推进 window 0 或活动容器 revision。
  - 非法索引拒绝并返回 `InvalidPlayerInventorySlot`。
- 扩展 `sync_window_slot_from_player_slot`，现在可镜像 main inventory 和 hotbar，而不只是 hotbar。
- 新增 3 项回归测试，覆盖 PlayerInventory 0/9/40 索引、容器打开时 main/hotbar/offhand 镜像、非法索引；当前 Core 测试共 **126 passed, 0 failed**。

### 当前验证

- 当前 HEAD `4f3870e` Core run [48131120526](https://github.com/bslsjdk/mc-ai/actions/runs/48131120526)：**success**；Format、Test、Clippy 全部通过，126 个单元测试通过，集成测试二进制 3 passed。
- 当前 HEAD `4f3870e` Live run [48131120194](https://github.com/bslsjdk/mc-ai/actions/runs/48131120194)：**in_progress**；临时 1.21.1 容器仍在初始化。该 `-2` 分支目前由 Core 单测验证，真实服 Live 尚未运行。
- 上一稳定完整基线 HEAD `0691b19` 的 Core [48128845775](https://github.com/bslsjdk/mc-ai/actions/runs/48128845775) 与 Live [48128845762](https://github.com/bslsjdk/mc-ai/actions/runs/48128845762) 均 success。
- 不把中间提交 `28230eb` / `05acb80` 的格式或测试失败当作当前代码状态；后续提交已修正测试与格式。

### 下一步

1. 检查当前 Live run `48131120194` 的临时服务器、Rust integration 和 Python reference probes 最终状态。
2. 完善特殊 Set Slot 同步的完整索引映射测试（PlayerInventory 0..=40），确保每个槽位都映射到正确的 window-0 slot；同时检查活动窗口尾部 36 格映射。
3. 继续审计库存 reconciliation：Window 0 / 活动 ScreenHandler revision 的归属、权威更新到来时 pending prediction 的处理、迟到包和窗口关闭竞态。先厘清协议是否存在正向确认包；不能假设 TCP 写入成功或“没有纠正包”就是服务端已确认。
4. 不同协议版本的新包（例如后续版本的 Set Player Inventory）不要混入 1.21.1 协议 767，版本扩展需有独立 schema/适配。
5. 每个可独立验证的改动提交 Rust 主线，再同步本文件；测试证据分单测、Core CI、Rust live integration、Python reference probes。


---

> **恢复/开发检查点：2026-12-08 17:55 UTC**
> **Rust 主线：`rust/core-bootstrap`**
> **Rust HEAD：`463d99c49706067f6b06e4b026f144ded119fc07`**
> **记录分支：`qoder/records`**
> **Python Oracle：`qoder/general-session-oqp6b7`**

## 0. 最新检查点（2026-12-08 17:55 UTC）

本节优先于历史记录。下次恢复先核对 Rust HEAD、Actions 和本文件。

### 本轮目标调整

- Agent 不需要通过鼠标拖动模拟玩家输入；应向 Agent 暴露语义级操作（例如“把当前容器槽位交换到快捷栏第 N 格”），底层仍使用 vanilla 原生动作与协议。
- Quick Craft/拖动保留为原版客户端能力/协议兼容功能，不作为 Agent 的默认操作路径。
- 只实现普通玩家可用的原版能力，尊重服务器规则；不做真人伪装、反作弊检测规避或绕过服务器策略。
- Agent 观察数据应尽量用可读的结构化状态；动作结果要区分“本地写出成功”和“服务端权威确认”。

### 当前提交

- `8bb4309`：在 `ClientRuntime` 增加 `swap_inventory_with_hotbar(source_slot, hotbar_slot)` 语义级方法。内部校验 hotbar 范围 0..=8，再映射到原版 `SlotClickAction::Swap` 的一次 Click Container 操作；不模拟鼠标拖动。
- `463d99c`：更新 `rust/README.md`，明确 Agent intent API 与低层点击/Quick Craft 的边界；任意槽位多步移动必须逐步等待服务端权威更新与 revision，不可将 TCP 写入成功当作服务器接受。
- 前序 `8e1fa5e`：清理真实服库存测试重复代码；该 HEAD 的 Core 与 Live Server attempt 2 已通过。
- 前序 `fe1789e`：新增真实服 number-key Swap 测试，RCON seed Stone×3 / Dirt×4，并验证客户端预测与服务端权威槽位。
- 前序 `12df02d`：Quick Craft 堆叠限制回归测试，覆盖 bucket 16 与 `minecraft:max_stack_size=8`。
- 最新完整验证基线 `8e1fa5e`：Core run `48123001113` attempt 2 success；Live Server run `48123001141` attempt 2 success。
- 当前 HEAD `463d99c` 的 Core run `48123770634` 与 Live Server run `48123770239` 截至本记录时均为 **in_progress**。Format 已通过；Core 正在 Test，Live 正在初始化临时 1.21.1 服务。不得提前标记通过。
- `8bb4309` 对应 workflow 因紧接着推送 README 更新而取消；最终验证以包含该代码的 HEAD `463d99c` 对应两条 workflow 为准。
- 本轮未修改 Python Oracle 或默认分支。

### 下一步

1. 检查 `48123770634` 和 `48123770239` 的最终状态与 job logs。Core 若失败，定位 Test/Clippy；Live 若失败，区分容器启动、Rust live integration、Python reference probes。
2. 若当前 HEAD CI 通过，继续将更多 Agent 操作提升为语义级 API，而不是让模型拼接 slot/button/mode：
   - `move_to_hotbar` / `swap_with_hotbar`（先定义“移动”与“交换”区别，避免误操作）。
   - 对具体 ScreenHandler 提供经过源码/真实服验证的 `quick_move` 路由；不可猜测容器槽位顺序。
   - 任意槽位 `move_to_slot` 使用逐步状态机：发送一个 vanilla 操作，等待权威 slot/cursor/revision 更新，再执行下一步。
3. 下一批优先覆盖容器、装备、合成与交互的高层意图，并为每个意图提供 precondition、结果和失败原因。
4. 保持 server-authoritative reconciliation：拒绝/修正、迟到回包、revision 不匹配、窗口关闭竞态。
5. 每个独立功能先提交 Rust 主线，再同步此文件；区分单测、Clippy/格式和真实服证据。

---

> **恢复核对：2026-12-08 17:53 UTC**
> **Rust 主线：`rust/core-bootstrap`**
> **Rust HEAD：`8e1fa5e27c0daa0b33220f524fb0f228de51eaaa`**
> **记录分支：`qoder/records`**
> **Python Oracle：`qoder/general-session-oqp6b7`**

## 0. 最新恢复检查点（2026-12-08 17:53 UTC）

本节为唯一当前入口。每次恢复都必须重新核对 Rust HEAD、Actions 和本文件，不能照抄旧 run 状态。

- 仓库默认分支仍是旧 Python Oracle：`qoder/general-session-oqp6b7`；Rust 功能主线是 `rust/core-bootstrap`；长期记录分支是 `qoder/records`。
- 当前 Rust HEAD：`8e1fa5e27c0daa0b33220f524fb0f228de51eaaa`。
- 当前提交链：`12df02d` 为 Quick Craft 增加物品堆叠上限测试；`fe1789e` 增加真实服 hotbar number-key Swap；`8e1fa5e` 修复 live 测试末尾重复 loop 尾部。
- Rust Core run [48123001113](https://github.com/bslsjdk/mc-ai/actions/runs/48123001113)，attempt 2：**success**。Format、Test、Clippy 全部成功；**114 passed, 0 failed**。测试包括 vanilla/component max stack、Quick Craft 左/右拖拽位域，以及 Quick Craft 对 max_count 的限制。
- Rust Live Server run [48123001141](https://github.com/bslsjdk/mc-ai/actions/runs/48123001141)，attempt 2：截至本检查点整体 **in_progress**。服务器/RCON启动成功，`Run Rust live protocol integration` 已 **success**；该步骤包含 Quick Craft 三阶段拖拽和新加的 number-key Swap。`Run live reference-client probes` 仍在运行，不能把整条 workflow 写成 success。
- 已完整成功的最近基线：commit `a0dc978eaddbf9df542865a3a5a5df877b8bc77e`，Core run [48122221362](https://github.com/bslsjdk/mc-ai/actions/runs/48122221362) success（113 passed）；Live run [48122221424](https://github.com/bslsjdk/mc-ai/actions/runs/48122221424) success，Rust live integration success，Python reference-client probes **10/10**。
- Quick Craft 的协议根因：`ContainerState::quick_craft` 曾将 stage/mode 位域拆反。Protocol 767 的低两位是 stage、高两位是 drag mode；正确左拖拽序列为 `0,1,2`，右拖拽为 `4,5,6`。`31b9afde` 的首次真实服失败由该错误导致，服务器 RCON 显示 hotbar 已空、cursor 仍持有物品、目标槽为空。修复提交 `1d70515`，真实服序列修复 `a0dc978`。当前 Rust live step 已通过这一行为。
- 新增真实服务器 Swap：window0 slot33 / `inventory.24` 的 Stone×3 与 hotbar button1 / `hotbar.1` 的 Dirt×4 互换。测试会校验本地预测的两个 changed slots 和最终客户端状态，并由 RCON 对两个服务端槽位分别做物品/count 断言。当前 HEAD 的 Rust live integration 步骤已成功，因此此 Swap 用例通过。
- 物品栈上限：从固定 `mcagent/data/pc/1.21.1/items.json` 一次构建 `OnceLock<HashMap<i32,i32>>`，1,333 个 vanilla item id 平均 O(1) 查 max_count；支持 `minecraft:max_stack_size` 组件覆盖值 1..=99。未知 modded item ID 目前暂时 fallback 64，后续接动态 registry。
- 本轮未修改 Python Oracle 或默认分支。所有 server 行为验收仍以真实 1.21.1 server + RCON 权威状态为准，不把 packet write 或本地预测当成功。

### 下一步执行顺序

1. 先检查 Live run `48123001141` 的最终 workflow 结果；目前 Rust live integration 已成功，Python reference probes 仍在运行。
2. 为 Throw 增加真实服测试：分别验证丢弃单件与整堆，检查源槽数量变化及世界 item entity 的生成，避免只验证预测。
3. 为 Pickup All 增加服务端 RCON 验证：从多个同类 partial stacks 收集到 cursor，覆盖 left/right 顺序和 max_count 上限。
4. Quick Move 必须在真实打开的箱子/熔炉等容器中，按具体 vanilla ScreenHandler 的 slot routing 测试；window0 shift-click 是 no-op，不能套通用规则。
5. 给各类 ScreenHandler 提供真实 slot rules（canTake/canInsert/maxCount）和 quick-move 顺序；当前通用默认 rule 不能代表熔炉燃料格、输出格等特殊槽。
6. 将未知 modded item ID 的 max_count fallback 64 替换为协商注册表查表；随后推进服务端 revision/reconciliation、迟到包和关闭窗口竞态。
7. 单独记录 Core Format/Test/Clippy、Rust live integration、Python Oracle；每个新节点提交 Rust 主线后再同步记录分支。

---

## 1. 项目目标和约束

开发一个可以让外部大语言模型 / Agent 真正操作 Minecraft Java 的**独立客户端**，不是服务端插件或服务端 Mod。

- 首个目标版本：Minecraft Java **1.21.1，protocol 767**。
- 主实现语言：**Rust**。旧 Python 客户端保留作行为参考、数据参考和测试 Oracle，不把 Python 已通过的测试当作 Rust 已通过。
- 先完整做好 vanilla 客户端闭环，再设计模组扩展；模组兼容不能污染 vanilla 核心。
- 目标能力覆盖普通玩家可做的操作：观察世界和实体、移动/视角/跳跃/潜行/疾跑、挖掘/放置/交互、背包/容器/合成、聊天/命令、探索/导航、战斗/生存、载具等。
- Agent 最终通过工具接口调用真实客户端运行时；“发出数据包”不等于“服务器接受”，更不等于“游戏状态已改变”。
- 代码和记录分离：功能代码只提交到 Rust 主线；长期报告只提交到记录分支。
- 一个完整的小功能、修复或可独立验证的阶段完成后立即提交，避免长时间积攒未提交改动。
- 测试结论必须分开写：源码实现、Rust 单测、Clippy/格式、真实服务器验证。没有证据的状态不能写“完成”。

## 2. 分支职责

| 分支 | 职责 | 规则 |
| --- | --- | --- |
| `rust/core-bootstrap` | **当前 Rust 功能主线** | 新 Rust 功能和修复都在这里 |
| `qoder/records` | 长期进度、交接、协议笔记 | 只放文档，不放功能代码 |
| `qoder/general-session-oqp6b7` | 历史 Python 客户端和 live probes | 作为行为参考和 Oracle，不作为新 Rust 功能主线 |

仓库默认分支仍是 `qoder/general-session-oqp6b7`，不要因为它是默认分支就把它当成当前 Rust 主线。

- [Rust 开发分支](https://github.com/bslsjdk/mc-ai/tree/rust/core-bootstrap)
- [长期记录分支](https://github.com/bslsjdk/mc-ai/tree/qoder/records)
- [本交接文件](HANDOVER.md)
- [协议笔记](PROTOCOL-NOTES.md)

## 3. 当前 Rust 代码结构

当前源码至少包含以下模块（恢复时仍需按 HEAD 实际检查）：

```
rust/src/
  lib.rs
  session.rs
  runtime.rs
  client.rs
  protocol/
    buffer.rs codec.rs frame.rs nbt.rs schema.rs
  net/
    connection.rs transport.rs
  world/
    chunk.rs registry.rs runtime.rs state.rs
  entity.rs
  entity_runtime.rs
  player/
    correction.rs
    interaction.rs
    inventory.rs
    inventory_runtime.rs
    movement.rs
    state.rs
```

### 已实现并进入 Rust 主线的能力

1. **协议与帧处理**：协议 767 schema、握手/登录/配置/游戏阶段、VarInt、NBT、压缩帧和帧边界解析。
2. **异步网络连接**：TCP transport、压缩切换、有界 outbound writer queue、状态感知连接。
3. **协议 Session**：Login → Configuration → Play 的阶段转换和服务器要求的确认；支持重新进入 Configuration。
4. **世界模型**：动态 registry、维度几何、区块和生物群系调色板、方块更新/多方块更新、区块卸载、坐标查询。
5. **实体模型**：出生、相对移动、传送、速度、朝向、metadata、装备、属性、效果、乘客关系和实体销毁。
6. **统一客户端状态**：`ClientState::apply_inbound` 将解码后的包分派到世界、实体、玩家和库存运行时。
7. **ClientRuntime**：`runtime.rs` 将 `MinecraftConnection` 与 `ClientState` 组合，单读者顺序接收包、更新状态并确认协议阶段；保留收到的原始 decoded packet 给调用者处理 keepalive、cookie、resource pack 等策略包。
8. **PlayerState**：维护本地玩家 entity ID、gamemode、health、food、saturation、XP、abilities 和快捷栏选择；重生时使过期 vitals 失效。
9. **InventoryRuntime 服务端同步**：维护玩家 46 格背包、当前窗口、容器内容、cursor 和 revision；解码 `window_items`、`set_slot`、`open_window`、`open_horse_window`、`close_window`。
10. **库存一致性保护**：容器尾部 36 格映射到玩家 27 格主背包 + 9 格快捷栏；窗口替换后忽略旧窗口迟到包；打开其他窗口时，窗口 0 的特殊更新仅接受快捷栏/副手；玩家槽位和当前容器副本、cursor 快照同步。
11. **点击预测入口**：`InventoryRuntime::click` 使用已有 `ContainerState::click` 生成协议 767 的 Click Container payload。处理玩家背包与当前容器视图，补齐 Swap 涉及的玩家库存 changed slots，并同步预测后的窗口尾部与 cursor。
12. **事务式点击发送**：`InventoryRuntime::predict_click` 在克隆状态中执行预测；`ClientRuntime::click_inventory` 先生成预测包并发送，只有网络 writer 的 `write_all` 成功后才将预测副本提交为当前库存状态。
13. **发送完成确认**：`PacketSender::send_bytes` 通过 oneshot 等待单一 writer task 的写入完成；不再将“进入 mpsc 队列”误报成“写入 socket 成功”。写入成功仍不代表服务器接受，游戏状态仍需 clientbound 包权威确认。
14. **真实服务器点击验证（新增）**：`rust/tests/live_server.rs` 新增 `runtime_click_is_confirmed_by_live_server_slot_and_cursor_updates`。它用 RCON 向独立测试玩家快捷栏放入石头，再调用 ClientRuntime 的点击接口，最后等待服务器权威更新确认槽位清空和 cursor 收到物品。该测试随当前提交运行，尚未有最终 CI 结果。

### 最近完成的关键修复

**A. 重生后清理旧实体**

提交：`40f2984312101d1379512e9958c5059fcd7d42bb`

成功应用 respawn 并切换维度后，重置 EntityRuntime，避免服务器复用实体 ID 时 Agent 读到旧世界残留；保留当前本地玩家实体 ID。该修复有回归测试。

**B. 统一连接和客户端状态**

提交：`ab32f116bcea38d9c18720f411800fcfbf3eed8e`，后续模块导出和格式提交分别见历史记录。

新增 ClientRuntime 门面和 loopback 测试，覆盖压缩切换、Login Success、Finish Configuration、Play→Configuration reconfiguration。注意：当前 Runtime 还是由调用方驱动的单读者 facade，**还不是完整的后台 actor/命令通道执行器**。

**C. 玩家状态快照**

提交：`fa2fc5ee6aaa66d806f5dffa71e6940b89350598`，格式修正提交：`72d4e044887431a06489c617eb3d123b5a74fd26`。

新建 `player/state.rs` 并接入 ClientState。玩家状态未收到服务器权威值前使用 Option，避免把默认零值冒充真实游戏状态。

**D. 库存同步和点击预测**

服务端同步初版提交：`675bdeaa8e82f4b352c182fb9a9a6e9baac0594b`；随后经过 Clippy、测试 fixture、窗口/光标一致性等修正，细节可看本分支最近提交历史。

点击预测功能提交：`4f726962835b86f7caa21e501ae485a0a107c110`。
格式修正提交：`98f9a7c3f978750405d8108b7a57dc5c99104047`。

**E. 事务式点击发送和 socket 写入确认**

功能提交：`1f8e50b4570acd5c9cdc1c00f11675673cc2d84d`；rustfmt 修正：`bd53e47d2c4630c554de15914f79a0c07e68ff4e`。

**F. 真实服务器库存点击 probe**

提交：`dc33c0e77abd99b2d4bb761a81922d47d692c567`。
- 新 live probe 使用独立用户名 `mcai_click`，避免和普通连接测试冲突。
- 通过临时服务的 RCON 将石头放入 hotbar.0，等待 clientbound 库存更新。
- 通过 `ClientRuntime::click_inventory(36, 0, Pickup, ...)` 执行拾取。
- 必须观察到服务端回包窗口 0 / slot 36 变空，以及 cursor（windowId=-1, slot=-1）变成 1 个物品，才认为服务端接受。
- 测试工作流把 RCON 端点和密码通过 step env 传入，不写入代码或仓库配置文件。CI 结果目前 pending。

- `PacketSender` 的 bounded queue 元素携带 oneshot completion；`send_bytes` 等到 writer task 的 `write_all` 成功才返回。
- `InventoryRuntime::predict_click` 克隆当前库存并返回 `(predicted_state, ClickPacket)`，不会预先污染权威快照。
- `ClientRuntime::click_inventory` 先预测，再调用 `send_packet("window_click", payload)`；只有 `write_all` 成功后才替换本地 InventoryRuntime。
- 增加了预测非侵入性单测，验证原状态不变、预测副本改变。
- 这只证明客户端完成了 socket write；服务器是否接受点击还必须通过后续 `set_slot` / `window_items` / revision 回包确认。当前尚未做真实服务器库存点击 live probe。

新增三类点击回归测试：
- 玩家背包 Swap 必须在 changedSlots 里报告两个位置。
- 打开箱子时，Swap 到快捷栏必须同步玩家快捷栏副本和当前容器尾部。
- 从容器尾部玩家快捷栏槽取物，必须更新 canonical player inventory 和 cursor。

**重要限制：事务式发送已经完成；真实服务器库存点击 probe 已加入，但当前提交 #135 尚无结果。服务器拒绝/修正后的完整 reconciliation 仍未完成。**

## 4. 当前测试状态

| 验证 | 代码 SHA | 结果 | 证据 |
| --- | --- | --- | --- |
| Rust Core Format/Test/Clippy | `8e1fa5e` | **success** | [Core run 48123001113](https://github.com/bslsjdk/mc-ai/actions/runs/48123001113), attempt 2 |
| Rust 单元测试 | `8e1fa5e` | **114 passed, 0 failed** | Core job logs |
| Rust live protocol integration | `8e1fa5e` | **success** | [Live run 48123001141](https://github.com/bslsjdk/mc-ai/actions/runs/48123001141), attempt 2, step 7 |
| Python reference-client probes | `8e1fa5e` | **in_progress** | Live run 48123001141, step 8 |
| 完整 Live Server workflow | `8e1fa5e` | **in_progress** | 等待 Python probes 与 cleanup 完成 |
| 完整 Core + Live workflow | `a0dc978` | **success** | [Core 48122221362](https://github.com/bslsjdk/mc-ai/actions/runs/48122221362); [Live 48122221424](https://github.com/bslsjdk/mc-ai/actions/runs/48122221424) |

已在真实 1.21.1 server + RCON 上通过的 Rust inventory 行为包括左键整堆 pickup、右键取半、右键放置一个、Quick Craft 三阶段分配，以及 number-key Swap。服务器与预测一致时可能不回显 set-slot，因此用 RCON 验证权威槽位/cursor。

Core 中的 `tests/live_server.rs` test binary 在无服务器环境下可能只运行 skip cases；只有 Live Server workflow 中启动临时服务器并执行 Rust live integration 的结果才算真实服证据。

每次恢复必须重新读取最新 Actions，不能把表中某一 commit 的成功外推到后续 SHA。

## 5. 当前尚未完成的关键任务（按依赖排序）

1. **等待当前 Live workflow 完成**：Rust live integration 已 success；Python probes 尚在运行。
2. **Throw**：补单件/整堆丢弃的真实服务器测试，验证源槽数量与 item entity 生成。
3. **Pickup All**：补多个 partial stacks 收集到 cursor 的服务端行为测试，并验证 cursor max_count。
4. **ScreenHandler adapter / Quick Move**：箱子、熔炉、工作台、铁砧、附魔台、村民、马/驴等要提供准确 slot rules 和 quick-move target ordering；必须先打开相应容器再测。Window 0 的 shift-click 已知 no-op。
5. **库存权威状态 reconciliation**：处理 server correction/rejection、迟到 set-slot、revision mismatch、窗口关闭竞态；send success 不等于 server accepted。
6. **动态 item registry**：把 modded item ID 的 max_count fallback 64 替换为协商 registry metadata。
7. **统一 Agent observation**：聚合 PlayerState、InventoryRuntime、WorldState、EntityRuntime，提供有版本/时间信息的可序列化快照。
8. **运行时 actor 与 Agent 工具**：有界 command queue、唯一网络 reader、命令/响应生命周期管理，再接外部 Agent/MCP tools。
9. **完整普通玩家能力**：配方/合成、导航、战斗、生存、载具、在线认证/secure profile、聊天签名和模组扩展。

## 6. 性能和正确性原则

- 热路径避免不必要分配：优先借用切片、复用缓冲区、避免 JSON 中间对象重复构建；但可读性和正确性先于未经测量的微优化。
- TCP 是字节流：必须覆盖 fragmented prefix/body 和多个 coalesced frames。
- 压缩帧同时限制输入 frame size 和 inflate 后大小。
- 接收队列和命令队列必须有界，定义 backpressure。
- 对预测状态与服务器权威状态分层；所有交互都要有明确 ack、超时、拒绝和回滚/重同步策略。
- 对每项优化记录基准、输入规模、CPU/分配开销和正确性约束；不能凭“Rust 理论上更快”下结论。
- 代码通过编译不等于功能成功；单测通过不等于真实服务器接受。

## 7. 每次中断后的固定恢复流程

### 开始工作

1. 读取本文件和 `PROTOCOL-NOTES.md`。
2. 检查 `rust/core-bootstrap` 当前 HEAD、最近提交、目录和实际源码。
3. 查询该 HEAD 对应的 Rust Core 与 Live Server Actions。
4. 对照源代码确认最近提交，而不是只看 commit message。
5. 从第 5 节找第一条未完成、依赖已满足的任务；先写出验收条件和回归测试。

### 开发期间

1. 每完成一个可独立验证的功能或修复，立即提交到 `rust/core-bootstrap`。
2. 每次功能提交后查看 CI；失败时读取失败步骤和日志，定位根因并修复，不跳过检查。
3. 一项功能至少配套单元测试；涉及协议/生命周期/服务端行为时必须补 live probe。
4. 不攒大提交；尽量让每个提交保持可编译。
5. 一个功能提交后，更新本分支交接报告的代码 SHA、完成情况、证据和下一项任务。

### 阶段结束 / 准备停止

1. 查询最新 Rust 主线 HEAD 和对应 CI 最终状态。
2. 更新本文件：最新 SHA、通过的测试、仍在运行/失败的验证、明确的未完成项、下一条可直接执行任务。
3. 将本文件提交到 `qoder/records`。
4. 最终给用户报告 Rust 代码提交 SHA、records 文档提交 SHA 和 CI 链接。

**恢复只依赖本文件 + Rust 主线 HEAD + 最新 Actions。聊天记录是辅助信息，不是项目进度数据库。**

## 8. 历史参考

- `PROTOCOL-NOTES.md`：已核实的 Minecraft 1.21.1 协议陷阱。修改协议行为前先查。
- `qoder/general-session-oqp6b7`：Python 行为参考客户端和历史 live probes。
- 历史已发现的 slot translation、respawn entity reset、NBT、压缩竞态、position bitfield 问题仍是 Rust 回归清单。

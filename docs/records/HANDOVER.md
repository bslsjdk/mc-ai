# MC-AI 长期交接记录（当前状态）

> **最后核对：2026-12-08 16:55 UTC**
> **代码仓库：`bslsjdk/mc-ai`**
> **Rust 主线：`rust/core-bootstrap`**
> **记录分支：`qoder/records`**
> **当前 Rust HEAD：`7a25092557bb7815d89b3adb71e517e028f960b2`**

## 0. 最新恢复检查点（2026-12-08 16:55 UTC）

本节是最新状态，优先级高于下方历史记录；CI 状态严格以对应 run 的最终结论为准。

- Rust 功能主线：`rust/core-bootstrap`
- 当前 Rust HEAD：`7a25092557bb7815d89b3adb71e517e028f960b2`
- 长期记录分支：`qoder/records`
- Python Oracle：`qoder/general-session-oqp6b7`；默认分支仍指向旧 Python Oracle，不代表 Rust 主线。
- 核心格式修复 `78c8d43133d17bf53db1a13a8e7a44489d9b13ee)：Rust Core #179 / run `48109296668` success。
- 本地玩家 metadata 修复：`fe95a887a20fdc7f2a6ee09eae0f84609bc2db1d`、`6674769bd6704c6470dd394861e2e3d5ac9c3ae1`。真实服务器 #142 / run `48109561108` 越过 `entity_metadata` 后在 `entity_update_attributes` 失败。
- 本地玩家属性支持：`c5b49ffb40d99ce89fe15d38177e315b81147b00`、`a214b1bf73c4e90920a92e02eae893498500d1aa`、`98d5f81d5230a422c8bef54c9c7602af5c90a589`。共享解析器 `EntityRuntime::decode_attribute_updates` 同时服务 local PlayerState 与远端 EntityStore；Join/Respawn 清理本地旧属性。
- Core #185 / run `48111149347`：failure 仅发生于 Format。CI 给出的差异是 `client.rs` 测试模块末尾 `}}` 被拆成两个作用域闭合，以及 `PlayerState::apply_attribute_updates` 函数签名应折成一行。测试、Clippy 均 skipped，不能称为逻辑测试失败。
- 诊断提交 `7198738db10c921d1943ec96f9b79ba2ab6c3efd`：新增 live test 的 outbound Click Container payload、相关 inbound inventory packet 和服务端状态诊断。真实服务器 #146 / run `48111149427` 失败于无库存确认，输出的点击 payload 为 `windowId=0,stateId=2,slot=36,button=0,mode=0`，`changedSlots=[(36, empty)]`，`cursorItem=stone x1`。点击后接收到了 advancements、experience、update_time、player_info、keep_alive，但没有 `set_slot` 或 `window_items`。客户端在超时前没有被服务器断开。
- #146 的 RCON `data get entity mcai_click Inventory` 返回空列表，不能据此推断在线玩家库存为空或点击已生效；该查询对当前问题无效，已经替换为 `clear mcai_click minecraft:stone 0` 的只读匹配计数。
- 最新提交 `7a25092557bb7815d89b3adb71e517e028f960b2`：
  - 修复 Core #185 暴露的两处 rustfmt 差异。
  - Live fixture 在点击前通过 RCON 将测试玩家切换到 Survival，排除 Creative 模式界面/点击处理差异。
  - 失败诊断现在记录库存相关回包，并用不清除物品的 `clear ... 0` 查询判断服务端是否仍持有 Stone。
- 对 1.21.1 的协议 schema 核对：仓库 `mcagent/data/pc/1.21.1/protocol.json` 中 serverbound `packet_window_click` 字段顺序为 `windowId,stateId,slot,mouseButton,mode,changedSlots(location,item),cursorItem`。目前日志中的 payload 字段名和结构与 schema 一致；但尚未拿到服务端处理后的库存验证，也未证明 wire 编码对真实服务器完全正确。
- Core #186 / run `48111857141` 与 Live Server #147 / run `48111857171`（commit `7a250925...`）刚刚排队，尚无最终结果。

### 当前下一步

1. 先确认 Core #186 的 Format、全部单测、Clippy 是否全过。任何新格式差异一次修正完再推送。
2. 等待 Live #147；重点看 RCON `clear ... 0` 是找到 0 还是 1 个 Stone，以及是否有库存权威回包。Survival 切换仅改变测试模式，不代表点击已修复。
3. 若服务端仍找到 1 个 Stone：对照 Click Container 的真实编码、当前 Menu syncId/stateId 与服务端日志，继续追踪服务端为何未处理该包；不要只改预测状态。
4. 若服务端找到 0 个 Stone：说明槽位操作很可能已在服务端执行，接着调查光标状态与服务端回包同步语义，必要时增加第二次点击/完整窗口重同步验证。
5. 只有观察到服务端权威状态（槽位与 cursor）后，才算库存点击闭环通过。然后再做拒绝/修正、revision 不一致、延迟回包与窗口关闭竞态。
6. 每个独立修复立即提交 Rust 主线并同步本文件；pending、cancelled、skipped 绝不记录成通过。

这是项目长期交接的唯一入口。恢复开发时从本检查点开始，并重新读取真实分支与 CI；不要根据聊天记忆或默认分支推断当前状态。

## 0. 最新恢复检查点（2026-12-08）

本节覆盖下方旧测试表中尚未更新的状态；每次恢复优先读本节，再查 GitHub Actions。

- Rust 功能主线：`rust/core-bootstrap`
- 当前 Rust HEAD：`21132f3285e3a19ea55fcd8404e06899cf5d0be4`
- 长期记录分支：`qoder/records`
- Python Oracle：`qoder/general-session-oqp6b7`
- Rust Core run：[#176 / 48105722023](https://github.com/bslsjdk/mc-ai/actions/runs/48105722023)，状态：success（Format、105 单测、Clippy 全部通过；live-test binary 在 Core job 中未配置服务器环境，属于 skip）
- Live Server run：[#137 / 48105722094](https://github.com/bslsjdk/mc-ai/actions/runs/48105722094)，状态：failure。失败发生在测试 harness 的 Configuration 分支：`feature_flags` 已由 ClientRuntime 应用到 ClientState，但 probe 把它当作 unexpected packet panic；尚未执行到库存点击断言。
- 前一提交 `7c955e5` 的 Rust Core #175：Format 成功、105 个单测成功；3 个 live-test binary 测试目标因未配置 live server env 而 skip（不能算服务器验收）；Clippy 在 `rust/tests/live_server.rs:480` 报 `collapsible_if`，已由 `c893a55` 合并条件修复。新 CI 尚未验证。
- 前一提交 `7c955e5` 的 Live Server run `48105488886`：已被新 push 的 concurrency 规则取消，不作为功能验收证据。
- 已在 `21132f3` 修复 probe：明确允许 `registry_data`、`tags`、`feature_flags` 通过（这些包已由 ClientRuntime 写入 ClientState）。Rust Core run [#177 / 48106130475](https://github.com/bslsjdk/mc-ai/actions/runs/48106130475) 与 Live Server run [#138 / 48106130188](https://github.com/bslsjdk/mc-ai/actions/runs/48106130188) 已排队。库存点击仍未获得真实服务器验收证据。

### 下一步唯一执行顺序

1. 等待并检查 Rust Core `48106130475` 和 Live Server `48106130188` 的最终状态。
2. 若 Core 检查失败，读取 job log 并按诊断修复；若通过，记录 Format、单测和 Clippy 结果。
3. 检查 live-server probe 是否真的在 disposable 1.21.1 服务器完成库存点击；若失败，按 RCON seed、客户端登录、配置阶段、点击发送、服务端 slot/cursor 回包逐段定位。
4. 点击闭环通过后，下一项开发为服务端权威状态 reconciliation：处理拒绝/修正、延迟回包、revision 不匹配、窗口关闭竞态。随后再扩展箱子等容器点击。
5. 每个独立功能提交到 Rust 主线后，立即更新本文件并提交到 `qoder/records`。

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

### 当前检查点 `98f9a7c3f978750405d8108b7a57dc5c99104047`

| 验证 | 结果 | 证据 |
| --- | --- | --- |
| Rust Core #171（代码检查点 `98f9a7c`） | **成功** | [Actions #171](https://github.com/bslsjdk/mc-ai/actions/runs/48103439173) |
| Rust 单元测试 | **104 passed, 0 failed** | #171 job logs |
| Rust live-test binary 内测试 | **2 passed, 0 failed** | #171 job logs（集成测试二进制；不是独立临时服务器 workflow） |
| Format | 成功 | #171 |
| Clippy `-D warnings` | 成功 | #171 |
| Live Minecraft server disposable integration #132 | **成功** | [Live Server #132](https://github.com/bslsjdk/mc-ai/actions/runs/48103439123) |
| 当前 Rust Core #173（检查点 `bd53e47`） | **运行中，尚无结果** | [Actions #173](https://github.com/bslsjdk/mc-ai/actions/runs/48104428459) |
| 当前 Live Minecraft server #134（检查点 `bd53e47`） | **运行中，尚无结果** | [Live Server #134](https://github.com/bslsjdk/mc-ai/actions/runs/48104428650) |

区分：Rust Core #173 中的 2 个 `tests/live_server.rs` 测试只是该测试二进制在本地/默认环境中的结果；真实 disposable server workflow #134 已单独成功。当前 #135 新增真实点击行为验证，必须等待最终结果。

更早的验证证据：
- Rust Core #154 / Live Server #115：重生清理修复阶段。
- Rust Core #157 / Live Server #118：ClientRuntime 阶段。
- Rust Core #159 / Live Server #120：PlayerState 阶段。
- Rust Core #169：库存状态同步基础阶段。
- Rust Core #171：点击预测包装器阶段。

每次恢复时都要读最新 run，而不是照搬这张表。旧 run 记录只作历史证据。

## 5. 当前尚未完成的关键任务（按依赖排序）

1. **检查当前真实库存点击 live probe #135**：读取 Rust Core #174 / Live Server #135 的最终状态；若失败，读取具体步骤日志，区分 RCON 初始化、登录、槽位 seed、点击写入、服务器回包和状态断言。不能把 send 成功当作服务器接受。若通过，再扩展容器窗口（箱子）点击。发送失败不能留下虚假的本地预测。
2. **点击确认与 reconciliation**：收到服务器 `set_slot` / `window_items` / revision 后，以服务器权威状态覆盖或修正预测；处理拒绝、延迟回包、revision 不匹配和窗口关闭竞态。明确预测成功 ≠ 服务器接受。
3. **ScreenHandler 适配器**：为箱子、熔炉、工作台、铁砧、附魔台、村民、马/驴等实现准确 slot rules 和 quick-move target 顺序。当前 `quick_move_targets` 由调用方提供，不能随便用通用猜测。
4. **物品 Registry 元数据**：ItemStack 当前默认 max_count=64；后续必须由 1.21.1 registry/item data 得到真实 max stack size，避免不可堆叠或特殊物品错误预测。
5. **统一观察快照**：将 PlayerState、InventoryRuntime、WorldState、EntityRuntime 聚合成可序列化、带时间/版本信息的 Agent observation。
6. **运行时 actor/命令队列**：当前 ClientRuntime 是调用方驱动的单读者 facade；后续需要单一网络 reader + 有界 command channel + 有序 writer/状态 actor，处理断线、超时、取消、关闭和 backpressure。
7. **Agent/MCP 工具面**：提供连接状态、观察、移动、看向、挖掘、放置、交互、库存点击、聊天等工具；所有工具调用必须真正连到运行时，不得返回假成功。
8. **Rust live probes**：逐项把 Python 参考 probes 迁移到 Rust，先覆盖连接、压缩、状态初始化、玩家移动、挖掘、方块交互、容器打开/关闭、库存点击和服务器回读。
9. **完整普通玩家能力**：配方/合成执行、导航、战斗、生存和载具闭环。
10. **在线认证和模组适配**：在 vanilla 主线稳定后处理在线认证、secure profile、聊天签名/acknowledgement 和 modded payload/registry 扩展。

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

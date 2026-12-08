# MC-AI 长期交接记录（当前状态）

> **最后核对：2026-12-08**
> **代码主线：`rust/core-bootstrap`**
> **本记录分支：`qoder/records`**
> **当前代码检查点：`40f2984312101d1379512e9958c5059fcd7d42bb`**
>
> 本文件是当前状态的唯一交接入口。旧的 Python 客户端仍然保留作行为参考和测试 Oracle，
> 但新功能必须优先进入 Rust 主线。不要根据后文的 Python 历史记录误判 Rust 已经实现了同等功能。

## 1. 项目目标和不可变约束

开发一个能让外部大语言模型 / Agent 真正操作 Minecraft Java 的**独立客户端**，不是服务端插件或服务端 Mod。

- 首个目标版本：Minecraft Java **1.21.1（protocol 767）**。
- 主实现语言：**Rust**。Python 代码保留作参考实现、协议行为对照和既有 live probe。
- 直接连接原版服务器；测试以真实服务器回包和服务器最终状态为准。
- 后续要支持模组环境，但当前先把原版客户端能力完整做扎实；模组适配不能反过来污染 vanilla 核心。
- Agent 必须通过明确的工具接口操控客户端，不能把“能发数据包”误认为“Agent 已经能玩游戏”。
- 最终能力面应覆盖普通玩家可进行的操作：移动、视角、姿态、挖掘、方块/实体交互、放置、背包和容器、合成、聊天/命令、探索、导航、战斗、生存状态、载具等。
- **边开发边提交、边验证边提交**。一个功能或可独立验证的修复完成，就提交到 Rust 分支；随后更新本分支的交接记录。
- 任何“完成”都必须区分：源码已实现、单元测试通过、真实服务器验证通过。三者不能混为一谈。

## 2. 分支职责（非常重要）

| 分支 | 职责 | 规则 |
| --- | --- | --- |
| `rust/core-bootstrap` | **当前 Rust 功能开发主线** | 所有新 Rust 功能和修复提交到这里 |
| `qoder/records` | 长期进度、交接、协议笔记 | 只放文档，不放功能代码 |
| `qoder/general-session-oqp6b7` | 之前的 Python 客户端和 live probes 基线 | 作为行为参考，不作为新 Rust 功能主线 |

仓库默认分支目前是 `qoder/general-session-oqp6b7`，这不代表它是当前开发主线。
每次开始工作都必须显式检查 `rust/core-bootstrap` 的最新 HEAD，而不是依赖默认分支。

相关位置：
- 当前 Rust 代码：[rust/core-bootstrap](https://github.com/bslsjdk/mc-ai/tree/rust/core-bootstrap)
- 本交接分支：[qoder/records](https://github.com/bslsjdk/mc-ai/tree/qoder/records)
- 协议踩坑笔记：[PROTOCOL-NOTES.md](PROTOCOL-NOTES.md)

## 3. 当前 Rust 实现状态

截至检查点 `40f2984312101d1379512e9958c5059fcd7d42bb`，仓库已包含以下 Rust 模块：

```
rust/
  Cargo.toml
  src/
    lib.rs
    session.rs                 # 双向协议阶段状态机
    client.rs                  # 统一世界/实体客户端状态
    protocol/
      buffer.rs codec.rs frame.rs nbt.rs schema.rs
    net/
      connection.rs transport.rs
    world/
      chunk.rs registry.rs runtime.rs state.rs
    entity.rs entity_runtime.rs
    player/
      correction.rs interaction.rs inventory.rs movement.rs
  tests/
    live_server.rs
```

### 已经进入 Rust 主线的能力（以源码为依据）

1. **协议与帧层**：1.21.1 schema 驱动的 packet 编解码、VarInt/基础 buffer、NBT、帧边界处理。
2. **传输层**：异步 TCP transport、压缩帧处理、状态感知连接；未压缩包尽量共享接收缓冲区，帧大小和解压大小有上限。
3. **协议阶段**：Handshake → Login → Configuration → Play，以及方向切换时先写确认包再改变 outbound 状态；支持重新进入 Configuration 的状态模型。
4. **世界状态**：动态 registry、维度信息、区块解码、方块更新和多方块更新。
5. **实体状态**：出生、移动、传送、速度、朝向、元数据、装备、属性、效果、乘客关系和销毁包。
6. **玩家基础模型**：移动预测/校正、挖掘状态机和序列号、物品堆叠、容器点击预测。
7. **统一状态入口**：`ClientState::apply_inbound` 将 decoded packet 分派给世界与实体模型。

注意：这些描述代表相应 Rust 模块存在，并不自动代表完整可运行的 Agent 客户端已经完成。需要继续将连接生命周期、玩家控制器、状态分发与 Agent 工具执行真正组装起来。

### 本次恢复后完成的修复

提交：`40f2984312101d1379512e9958c5059fcd7d42bb`

`fix(client): clear stale entity state on respawn`

根因：`ClientState` 收到 `respawn` 后，`ClientWorld` 会切换维度并重建世界状态，但之前没有清空 `EntityRuntime`。Minecraft 服务器可以在之后重新使用实体 ID；若旧实体记录残留，Agent 可能把旧世界中的位置、元数据或装备误当作新世界状态。

修复：只有在 `respawn` 已成功应用并返回 `DimensionChanged` 后，才将实体运行时重置为默认空状态。保留当前连接的 `player_entity_id`。

回归测试：在统一客户端状态测试中，先生成并移动实体 99，再应用 respawn；断言实体表为空、玩家实体 ID 仍为 7。

## 4. CI / 测试现状

以下状态是本次检查时观察到的状态，不得在后续交接中自动改写成“全部通过”：

| 工作流 | Run | 检查点 | 当时状态 |
| --- | ---: | --- | --- |
| Rust core | 154 | `40f2984` | 运行中；Format 步骤已通过，Test 正在执行 |
| Live Minecraft server probes | 115 | `40f2984` | 运行中；等待一次性 1.21.1 Flat 服务器集成测试 |

CI 链接：
- [Rust core #154](https://github.com/bslsjdk/mc-ai/actions/runs/48098009167)
- [Live server #115](https://github.com/bslsjdk/mc-ai/actions/runs/48098009193)

后续恢复时先重新读取这两个 run 的最终结果。只有 Rust 单测 / clippy 与 live server workflow 的真实结果都确认后，才能记录相应通过状态。

### Python 参考验证

`qoder/general-session-oqp6b7` 上的 Python 客户端曾通过多项真实 1.21.1 服务器探针，包括登录压缩竞态、移动、挖掘、容器槽位、死亡重生、NBT 查询、命令树权限和聊天。详细输出仍以历史 `HANDOVER` / `dev/probes` 为参考。
**这些 Python probe 通过不能作为 Rust 同等功能已经通过的证据。** Rust 必须逐项建立自己的 live test。

## 5. 仍未完成的核心工作

按实际依赖排序：

1. **连接与客户端运行时组装**：建立一个明确的连接/session actor，统一拥有 `MinecraftConnection`、`ProtocolSession` 和 `ClientState`；按协议顺序接收包、应用状态、发送转换确认。处理断线、超时、取消和关闭。避免多个任务争抢同一个 socket reader。
2. **Rust live-server 覆盖**：将 Python 参考 probes 按能力迁移为 Rust 集成测试。第一阶段覆盖 Status/Login/Configuration/Play、压缩切换、首区块、重生、实体更新、移动和挖掘。
3. **Agent 工具层 / MCP**：实现稳定的观察快照、工具 schema、JSON-RPC stdio 服务和 CLI。工具必须调用真实运行时操作，不能只返回假结果或“计划成功”。
4. **完整玩家控制器**：将 movement、interaction、inventory 的模型接到 packet sender 和服务端确认；做到移动、视角、跳跃、潜行/疾跑、挖掘、放置、攻击、交互、容器、装备、丢弃、聊天/命令等可执行闭环。
5. **路径导航**：基于已加载区块、方块碰撞、玩家尺寸、跳跃/台阶和危险区域建立导航图；提供 goto/follow/reach。优先保证可达性和服务端状态同步，再优化路径长度。
6. **真实合成执行器**：配方已存在 Python 参考数据中，但 Rust 端仍需把材料放入 2×2 / 3×3 网格、点击、收取结果，并验证槽位结果。
7. **数据完整性**：实体 type ID → 名称、方块/方块状态碰撞形状、物品属性/工具速度、效果和属性 modifier 运算，均需对 1.21.1 数据与 vanilla 行为核实。
8. **在线认证与签名聊天**：当前参考服务器使用 offline mode 且关闭 secure profile。真正连接需要在线认证、加密握手和适用的聊天签名/acknowledgement 流程；不能把测试配置当成所有服务器的兼容性。
9. **模组支持**：在原版能力稳定后，定义自定义 payload、注册表和协议扩展接口；逐个模组适配，保留 vanilla 隔离边界。

## 6. 性能和正确性原则

- 热路径优先解析借用切片，避免不必要的 JSON 中间对象和重复分配；协议 schema 在启动时编译，不在每个 packet 热路径重复解析。
- TCP 是字节流：必须正确处理 prefix/body 被拆分、多个 frame 合并到一次 read 的情况。
- 压缩帧同时限制 wire frame size 和 inflate 后的最大大小，避免恶意或异常数据导致无界分配。
- 接收队列必须有界，并有明确 backpressure；不能让慢消费者造成内存持续增长。
- 对预测状态和服务端权威状态分层；凡是需要确认的交互都定义 ack / timeout / rollback 行为。
- 用真实 1.21.1 服务端抓包、回读状态和可复现测试校验行为。包成功写入 socket ≠ 服务器接受 ≠ 游戏状态发生预期变化。
- 每个优化记录基准数据、正确性约束和实测结果；不能只凭“Rust 理论上更快”判断优化成功。

## 7. 每次中断后的固定恢复流程

### 开始工作

1. 读取本文件和 `PROTOCOL-NOTES.md`。
2. 读取 `rust/core-bootstrap` 最新 HEAD、分支 refs 和最近提交；不要沿用此文中的旧 SHA。
3. 查看该 HEAD 对应的 Rust core / live server Actions 结果。
4. 对照源码确认最近提交的真实内容，不能只读 commit message。
5. 从“仍未完成的核心工作”中选择最前面的可执行任务；先建立测试和验收条件。

### 开发期间

1. 一个独立功能或修复完成后立即提交到 `rust/core-bootstrap`。
2. 如果 CI 发现问题，先定位失败步骤和根因，再修复并提交；不要把失败 run 隐藏或误记成通过。
3. 每一个会改变对外行为的代码功能都配套单元测试；协议/生命周期/服务端行为还要补 live test。
4. 不把一个未完成的大功能堆成长期未提交工作区。

### 阶段结束 / 准备停止

1. 更新本文件：最新 Rust SHA、完成内容、测试结果、未解决问题、下一条具体任务。
2. 将本文件提交到 `qoder/records`。
3. 在最终报告里同时给出 Rust 代码提交 SHA 和 records 文档提交 SHA。

**最低恢复要求：下一次只看这个分支的当前 HANDOVER、Rust 主线最近提交和 CI，就能知道从哪里继续；不依赖聊天记录。**

## 8. 历史参考资料

- `PROTOCOL-NOTES.md`：经过真实服务器/字节/数据源核实的 Minecraft 1.21.1 协议陷阱，继续有效；改动协议行为前先查阅。
- `qoder/general-session-oqp6b7`：Python 行为参考客户端、完整 serverbound 动作面和 10 个历史 live probes。
- Python 实测中发现的 slot translation、respawn 实体重置、NBT、压缩竞态、position bitfield 等坑仍然是 Rust 迁移时的回归清单。

# MC-AI 长期交接记录（当前状态）

> **恢复核对：2026-12-08 17:51 UTC**
> **Rust 主线：`rust/core-bootstrap`**
> **Rust HEAD：`8e1fa5e27c0daa0b33220f524fb0f228de51eaaa`**
> **记录分支：`qoder/records`**
> **Python Oracle：`qoder/general-session-oqp6b7`**

## 0. 最新恢复检查点（2026-12-08 17:51 UTC）

本节优先于下方历史检查点。每次恢复必须重新检查分支 HEAD、Actions 和记录分支，不可只依赖本文件。

- 仓库默认分支仍是旧 Python Oracle：`qoder/general-session-oqp6b7`。Rust 功能主线为 `rust/core-bootstrap`，长期记录分支为 `qoder/records`。
- 当前 Rust HEAD：`8e1fa5e27c0daa0b33220f524fb0f228de51eaaa`。
- 本轮提交链：
  - `12df02d`：为 Quick Craft 添加回归测试，覆盖 vanilla bucket max_count=16 与 `minecraft:max_stack_size=8` 组件覆盖；按协议 stage 0/1/2 操作序列验证槽位与 cursor 数量。
  - `fe1789e`：新增真实服 hotbar number-key Swap 测试。RCON 分别 seed player inventory.24 的 Stone×3 和 hotbar.1 的 Dirt×4；Rust 发送 slot 33 / button 1 的 Swap；同时断言预测 payload、客户端状态和服务器 RCON 权威槽位数量。
  - `8e1fa5e`：移除 live inventory 测试末尾重复的循环尾部，修正测试结构。
- 最近完整成功基线（commit `a0dc978`）：Core run `48122221362` success；Live Server run `48122221424` success，Rust live integration 与 Python reference-client probes 两个步骤均通过。
- 对 `12df02d` 的 Core run `48122877162`：第一次 attempt 被取消，但日志明确显示 Format 通过、**114 passed / 0 failed**、Clippy 命令成功完成；取消发生在 Clippy 之后，不能将 workflow 整体标为 success。Attempt 2 截至本检查点仍在运行。
- 对 `12df02d` 的 Live Server run `48122877120`：第一次 attempt 在容器初始化阶段被取消；attempt 2 截至本检查点仍在运行。
- 对当前 HEAD `8e1fa5e`：Core run `48123001113` 与 Live Server run `48123001141` 的 attempt 1 被取消；已请求重跑单个 job，attempt 2 截至本检查点为 pending/queued。不能把它们记为通过。
- 当前新增 Swap 测试还没有可确认的真实服务器 CI 结果；必须等待当前 HEAD 对应的 Live Server workflow 完整成功。
- 本轮只改 Rust 主线测试代码与本记录；没有改 Python Oracle 或默认分支。

### 下一步执行顺序

1. 首先检查当前 HEAD `8e1fa5e` 对应的 Core run `48123001113` 和 Live Server run `48123001141` 的 attempt 2 最终状态。若再次取消，读取 job 日志并只重跑取消的 job；若失败，按实际失败步骤定位。
2. 若通过，记录 114+ 单测、Format、Clippy 和 Rust live-server 的独立结果；Swap 真实服断言必须确认 RCON 数量 predicate 成功。
3. Quick Craft 目前有本地单元测试，但还没有 Rust 真实服权威验证。下一项应将 stage 0/1/2 drag 流程加入 live-server integration，使用服务器权威槽位数量验证，不只检查客户端预测。
4. 随后扩展 Throw、Pickup All 的真实服务器测试；Quick Move 必须先打开具体容器并使用该 ScreenHandler 的真实 slot 路由。
5. 再处理库存状态 reconciliation：拒绝/修正、迟到回包、revision 不匹配、窗口关闭竞态。socket write 成功不等于服务端接受。
6. 每个独立功能先提交 Rust 主线，再同步本文件；单测、Clippy/格式、真实服结果必须分开记录。

---

> **恢复核对：2026-12-08 17:50 UTC**
> **Rust 主线：`rust/core-bootstrap`**
> **Rust HEAD：`12df02da95bba89c4882a4b3955dfb7eb7c35b0d`**
> **记录分支：`qoder/records`**
> **Python Oracle：`qoder/general-session-oqp6b7`**

## 0. 最新恢复检查点（2026-12-08 17:50 UTC）

本节优先于下方历史检查点。每次恢复仍需重新检查分支 HEAD 和 Actions。

- 仓库默认分支仍是旧 Python Oracle：`qoder/general-session-oqp6b7`；不能用默认分支判断 Rust 进度。
- Rust 功能主线：`rust/core-bootstrap`；长期记录分支：`qoder/records`；Python 行为参考：`qoder/general-session-oqp6b7`。
- 当前 Rust HEAD：`12df02da95bba89c4882a4b3955dfb7eb7c35b0d`。
- 新提交 `12df02d`：为 `ContainerState::quick_craft` 增加物品堆叠上限回归测试，覆盖 vanilla bucket 的 max_count=16，以及 `minecraft:max_stack_size=8` 组件覆盖。按真实协议序列发送 stage 0 / stage 1 / stage 2，断言槽位和 cursor 的最终数量。
- 上一提交 `a0dc978` 修复 Protocol 767 quick-craft button 位域解析，并把 live quick-craft 测试编码改成 stage 0/1/2 的真实按钮值。
- 上一基线 Core run `48122221362`：success（Format、Test、Lint 全通过）。
- 上一基线 Live Server run `48122221424`：success（Rust live protocol integration 与 Python reference-client probes 两个步骤均通过）。
- 新提交的 Core run `48122877162`：截至本检查点 **in_progress**；新回归测试尚未得到 CI 结果。
- 新提交的 Live Server run `48122877120`：截至本检查点 **in_progress**；不得把它记为通过。
- 该回归测试只证明本地预测模型在单元测试中的堆叠限制；尚未证明 Quick Craft 的 Rust 客户端操作已通过真实服务器验收。
- 没有修改 Python Oracle 或默认分支。

### 下一步执行顺序

1. 检查 Core run `48122877162` 和 Live Server run `48122877120` 的最终结果。若 Core 失败，读取日志修复；若 live 失败，分清 Rust live integration 与 Python reference probes 的失败阶段。
2. 若新单测通过，下一项是把 Quick Craft stage 0/1/2 操作加入 Rust live-server integration，以服务器权威槽位数量验证最终结果；不能只依赖本地预测。
3. 随后依次扩展 Swap、Throw、Pickup All 的真实服务器验证；Quick Move 必须先打开具体容器并使用对应 ScreenHandler 的真实 slot 路由，禁止通用猜测。
4. 继续做服务端权威状态 reconciliation：拒绝/修正、迟到回包、revision 不匹配、窗口关闭竞态。socket write 成功不代表服务端接受。
5. 每个独立功能先提交 Rust 主线，再同步本文件；单测、Clippy/格式、真实服结果分开记录。

---

> **最后核对：2026-12-08 17:51 UTC**
> **代码仓库：`bslsjdk/mc-ai`**
> **Rust 主线：`rust/core-bootstrap`**
> **记录分支：`qoder/records`**
> **当前 Rust HEAD：`8e1fa5e27c0daa0b33220f524fb0f228de51eaaa`**

## 0. 最新恢复检查点（2026-12-08 17:51 UTC）

本节为当前唯一恢复入口；下方均为历史记录。恢复时先重查当前 branch HEAD 和 Actions。

- Rust 功能主线：`rust/core-bootstrap`
- 当前 Rust HEAD：`8e1fa5e27c0daa0b33220f524fb0f228de51eaaa`。
- 已完成验证的基线 `a0dc978eaddbf9df542865a3a5a5df877b8bc77e`：Core run [48122221362](https://github.com/bslsjdk/mc-ai/actions/runs/48122221362) **success**（Format、Test、Clippy，全 **113 passed / 0 failed**）；Live run [48122221424](https://github.com/bslsjdk/mc-ai/actions/runs/48122221424) **success**，Rust 1.21.1 integration success，Python reference probes **10/10**。
- `31b9afde` 的首次 Quick Craft live 测试失败；失败根因是 quick-craft button 的 stage/mode 位域反转。已修复在 `1d70515c49b5c75f2615a5574b4d14d07aad0a38`，真实服序列更新在 `a0dc978eaddbf9df542865a3a5a5df877b8bc77e`。服务器真实流程使用左键 start/add/finish = `0,1,2`；左/右键按阶段与模式的协议位域拆包；RCON 权威状态验证成功。
- 并行新增的提交 `12df02da95bba89c4882a4b3955dfb7eb7c35b0d` 补了 `quick_craft_respects_vanilla_and_component_stack_limits`：验证 bucket 15+cursor4 最终 16/3，组件 max_stack_size=8 时 7+3 最终 8/2。该提交已包含在当前 HEAD。
- Swap 真实服务器测试新增于 `fe1789ecd44fee50b9e867a76179723d21a78531`，随后 `8e1fa5e27c0daa0b33220f524fb0f228de51eaaa` 清理了插入时重复的 loop 尾部。测试将玩家背包槽 `inventory.24` (window slot 33) 的 Stone×3 与 `hotbar.1` 的 Dirt×4 交换，要求 Click Container 预测同时更改槽33和槽37，再由 RCON 核对两边。**当前还未通过 CI/真实服验证。**
- 当前 HEAD CI：Core run [48123001113](https://github.com/bslsjdk/mc-ai/actions/runs/48123001113) 与 Live run [48123001141](https://github.com/bslsjdk/mc-ai/actions/runs/48123001141) 在本检查点均为 **in_progress**；Format 步骤已通过，Test 和服务器集成尚未完成。前序 SHA 的取消状态不代表当前 HEAD 的验证结果。
- 物品栈上限实现：`OnceLock<HashMap<i32,i32>>` 从固定 1.21.1 `items.json` 一次加载 1,333 个 vanilla item 上限，运行时平均 O(1)；支持 `minecraft:max_stack_size` 组件 1..=99。未知 modded ID 当前回退64，需要后续接动态 item registry。

### 下一步执行顺序

1. 先拿到 HEAD `8e1fa5e2` 的 Core 和 Live 两条 workflow 最终结果；若失败，按具体 CI 日志修复，不能引用旧 SHA 的成功。
2. Swap 若通过，继续为 Throw（丢弃单件/整堆）补真实服 RCON 检查；随后补 Pickup All。
3. Quick Move 必须在真实打开的容器中按具体 vanilla ScreenHandler 的 slot route 测试；窗口0 shift-click 已知 no-op。
4. 具体 ScreenHandler adapter 需要提供每个 slot 的 canTake/canInsert/maxCount，而不是沿用所有 slot 默认 allow/64。
5. 将未知 modded item ID 的 max stack fallback 64 替换为协商注册表查表；继续推进 revision reconciliation、迟到包和关闭窗口竞态。
6. 每个里程碑分别记录 Core Format/Test/Clippy、Rust live server、Python Oracle；只有全链路实际通过后才能标 success。

## 0. 历史恢复检查点（2026-12-08 17:48 UTC）

本节为当前唯一恢复入口，优先于下方旧记录。恢复时必须重新核对 HEAD 和 Actions；这里的进行中状态不得推断为最终成功。

- Rust 功能主线：`rust/core-bootstrap`
- 当前 Rust HEAD：`a0dc978eaddbf9df542865a3a5a5df877b8bc77e`。
- 近期库存栈上限修复：`c7873302d060b7a4727746ee05c94148f01e1d14`；rustfmt：`6c009618fb9a7963cebdd9e9635bdecc7ed4e156`；栈上限行为测试：`c3dd04a269bcef7ebe6082b3f280874eef1edd08`。
- Quick Craft live probe：`31b9afde50c9531c7950f3b8d7bc256a62feacee` 初次真实服失败（Live run [48121062492](https://github.com/bslsjdk/mc-ai/actions/runs/48121062492)）。RCON 最终状态为两个目标槽均无 Stone、hotbar 已空、cursor 仍有 Stone，说明客户端预测并没有被服务器执行。
- 根因已确认：`ContainerState::quick_craft` 把协议 767 的 quick-craft button 两个位域拆反。旧代码把 bits 2..3 当 stage、bits 0..1 当 mode；服务器实际约定是低两位 stage、高两位 mode。旧测试的 `0,4,4,8` 只是在错误解释下自洽，服务器把后续包解释为重新开始拖拽。
- 修复提交：`1d70515c49b5c75f2615a5574b4d14d07aad0a38`（stage/mode 位域解码修正并更新左键单测），`a0dc978eaddbf9df542865a3a5a5df877b8bc77e`（更新真实服序列）。现在左键拖拽按钮为 start/add/end = `0,1,2`；右键为 `4,5,6`。新增右键拖拽单测，防止位域再次反转。
- Rust Core run [48122221362](https://github.com/bslsjdk/mc-ai/actions/runs/48122221362)：**success**。Format、Test、Clippy 全部通过；Rust 单测 **113 passed, 0 failed**，左键拖拽和右键拖拽测试均成功。
- Live Server run [48122221424](https://github.com/bslsjdk/mc-ai/actions/runs/48122221424)：截至本检查点总 workflow 为 **in_progress**；服务器启动、RCON、Rust 工具链准备成功；**`Run Rust live protocol integration` 已 success**，其中 Quick Craft 三阶段拖拽通过真实 1.21.1 服务器步骤。`Run live reference-client probes`（Python Oracle）仍在运行，不能把整条 workflow 写成 success。
- 物品 max stack 修复仍然有效：从 `mcagent/data/pc/1.21.1/items.json` 只解析一次，`OnceLock<HashMap<i32,i32>>` 平均 O(1) 查表；覆盖 vanilla 1、16、64 堆叠限制，并支持 `minecraft:max_stack_size` 组件 1..=99。未知 modded item id 当前仍回退 64，后续应由协商注册表提供动态 max stack 信息。
- 真实服点击已有证据：左键取整堆、依赖点击放入玩家槽、右键取半、右键放置一个、Quick Craft 左键拖拽。所有真实服断言均以 RCON 槽位/cursor 为准；服务器与预测一致时可能不回显槽位包。

### 下一步执行顺序

1. 先核对 Live run `48122221424` 最终状态；它在本检查点只有 Rust integration 通过，Python reference probes 仍进行中。
2. 增加真实服 Swap（数字键交换）用例：验证容器槽与 hotbar 槽双向互换，并通过 RCON 验证两边 item id/count；然后做 Throw 单件/整堆的服务端验证。
3. 继续补 Pickup All；Quick Move 必须在真实打开的容器中按具体 vanilla ScreenHandler slot route 验证。Window 0 的 shift-click 已知 no-op。
4. 检查 quick-craft 的 slot rule：现有 `rules` 默认值是通用 allow/64，具体菜单的 canInsert/canTake/maxCount 仍需要由 ScreenHandler adapter 提供；不能把所有 GUI 槽位都假定相同。
5. 后续实现动态 item registry max stack，替换未知 modded item id 回退 64；再推进 revision/reconciliation、迟到包和关闭窗口竞态。
6. Core Format/Test/Clippy、Rust live integration、Python reference probes 必须分别记录；每个独立功能提交 Rust 主线后立即同步本文件。

## 0. 历史恢复检查点（2026-12-08 17:36 UTC）

本节为 17:36 UTC 的历史检查点，仅供追溯；当前状态以上方 17:51 UTC 检查点为准。

- Rust 功能主线：`rust/core-bootstrap`
- 当前 Rust HEAD：`6c009618fb9a7963cebdd9e9635bdecc7ed4e156`
- 本轮功能提交：`c7873302d060b7a4727746ee05c94148f01e1d14`（为 1.21.1 物品栈上限建立目录查表）；后续格式修正：`6c009618fb9a7963cebdd9e9635bdecc7ed4e156`。
- Rust Core run [48119833062](https://github.com/bslsjdk/mc-ai/actions/runs/48119833062)：**success**。Format、Test、Clippy 全部成功；Rust 单元测试 **110 passed, 0 failed**。其中 Core job 内的 3 个 live-test binary case 没有服务器环境，不作为真实服验收证据。
- Live Server run [48119833346](https://github.com/bslsjdk/mc-ai/actions/runs/48119833346)：截至本检查点仍为 **in_progress**。服务容器、Minecraft 端口与 RCON 准备成功；步骤 `Run Rust live protocol integration` 已 **success**；步骤 `Run live reference-client probes` 仍在运行。因此不得把整条 workflow 记录为 success。
- 作为上一提交的独立真实服证据：Core run [48119039995](https://github.com/bslsjdk/mc-ai/actions/runs/48119039995) 与 Live Server run [48119040076](https://github.com/bslsjdk/mc-ai/actions/runs/48119040076) 均 **success**；该 live 流程包含左键转移、右键从 5 个物品取半（2 留槽、3 到 cursor）以及右键放置 1 个（cursor 剩 2）的服务端 RCON 数量断言。
- 新增物品栈上限：从仓库固定的 `mcagent/data/pc/1.21.1/items.json` 加载 1,333 个 vanilla item id → stackSize，借助 `OnceLock<HashMap<i32, i32>>` 只初始化一次；每个新解码 ItemStack 使用平均 O(1) 查找，不再把所有物品都当作 64 堆叠。数据分布为 stackSize=1：183 项、16：45 项、64：1,105 项。
- `minecraft:max_stack_size` 组件可覆盖 vanilla 目录默认值，支持直接整数和带 `value` 的对象；只接受 1..=99，非法值会报错。新增测试覆盖 stone、bucket、water bucket、ender pearl、diamond sword、组件覆盖与非法值。
- 当前边界：未出现在 vanilla 目录中的 modded item ID 暂时回退到 64；后续应由已协商的动态 item registry 提供运行时映射，不能把静态 vanilla 表当作模组注册表。
- 本次没有修改 Python Oracle、默认分支或其他源码模块。

### 下一步执行顺序

1. 先重新检查 Live Server run `48119833346` 的最终结果；只在完整 workflow 结束后记录总结果。Rust live integration 步骤已通过，但该 workflow 当时的 Python reference probes 仍在运行。
2. 为栈上限添加行为级回归：验证 max_count=16 的 bucket 堆叠在槽位已 15 时最多只能合并 1 个；验证 max_stack_size 组件覆盖值同样限制 pickup/merge/quick-craft，而不只是验证字段被正确解析。
3. 扩展库存动作的真实服务器权威验收：Swap、Throw、Quick Craft、Pickup All；Quick Move 需要先打开具体容器，并按对应 vanilla ScreenHandler 的 slot 路由测试。窗口 0 的 shift-click 已知是 no-op，不能用通用规则伪造。
4. 继续做预测与服务端权威状态 reconciliation：处理拒绝/修正、迟到回包、revision 不匹配、窗口关闭竞态；网络 write 成功不等于服务端接受。
5. 每个独立功能完成并经过相应验证后，立即提交 Rust 主线并同步本文件。Core 单测、Clippy/格式、真实服务器测试必须分开记录。

## 0. 历史恢复检查点（2026-12-08 17:27 UTC）

本节为 17:27 UTC 的历史检查点，仅供追溯；当前状态以上方最新检查点为准。

- Rust 功能主线：`rust/core-bootstrap`
- 当前 Rust HEAD：`9ea4fa96137d0e2ee3047732f5785ce686566c7b`
- 长期记录分支：`qoder/records`；本次记录更新前 HEAD：`8b3ed06fe23dab5bbdcc0908fff4bbba4ad10b93`
- Python Oracle：`qoder/general-session-oqp6b7`；默认分支仍是旧 Python Oracle，不代表 Rust 主线。
- Core #193 / run `48117201290`（commit `6a0750b`）：Format、Test、Lint success。
- Core #194 / run `48117681577`（commit `9ea4fa9`）：Format、Test、Lint success。
- Live #155 / run `48117681662`（commit `9ea4fa9`）：**整条 workflow success**。Rust real-server integration 3/3 passed；Python live reference-client probes 10/10 passed。环境启动、MC 端口、RCON、Rust 工具链均通过。
- Live #155 库存点击用例 `runtime_inventory_clicks_match_live_server_slot_and_cursor_state`：服务端 RCON scoreboard probe 的权威结果：
  - 初始 RCON seeded hotbar slot 0：Stone×1；Rust 收到 `set_slot(windowId=0,stateId=2,slot=36)`。
  - 第一次左键点击 payload：`windowId=0,stateId=2,slot=36,button=0,mode=0`；精确 wire bytes：`0e 00 02 00 24 00 00 01 00 24 00 01 01 00 00`。
  - 第一次点击后服务端读数：`hotbar.0=false`，`player.cursor=true`。
  - 第二次左键将 cursor 中 Stone 放入 window slot 35（玩家 `inventory.26`）；服务端读数：`hotbar.0=false`、`inventory.26=true`、`player.cursor=false`。
  - 点击后观察到的库存回包列表为空；这是正常结果：服务器与客户端预测一致时不需要发送槽位校正包。验收依据是服务端权威槽位，而不是强制等待 `set_slot` / `window_items`。
  - 测试输出：`test result: ok. 3 passed; 0 failed`。
- Live #154 / run `48117201598`（commit `6a0750b`）失败原因仅为测试误判 RCON objective 创建文本（服务器实际返回 `Created new objective [mcai_probe]`，测试当时只接受 `Added new objective`），因此未执行槽位探测；已在 `9ea4fa9` 修正，Live #155 验收通过。
- 协议字节 Core 测试覆盖：1.21.1 protocol 767 serverbound `window_click` packet id `0x0e`；slot36/stateId2 的完整实际字节为上述十六进制序列。字段顺序依据仓库 `mcagent/data/pc/1.21.1/protocol.json`。
- 本地玩家 metadata 修复提交：`fe95a887a20fdc7f2a6ee09eae0f84609bc2db1d`、`6674769bd6704c6470dd394861e2e3d5ac9c3ae1`。本地玩家属性与共享解析器提交：`c5b49ffb40d99ce89fe15d38177e315b81147b00`、`a214b1bf73c4e90920a92e02eae893498500d1aa`、`98d5f81d5230a422c8bef54c9c7602af5c90a589`。真实服务器登录测试已越过本地玩家 metadata 与 attributes 初始化。
- 库存诊断/协议测试提交历史：`7198738db10c921d1943ec96f9b79ba2ab6c3efd`、`7a25092557bb7815d89b3adb71e517e028f960b2`、`c6b5832c1dc7a1eb1fc5893f9b51cb5a26d00937`、`17368448e8ef4a2e76190134b9a53be26ecdbfca`、`d6513eeba7575f3cfd21c0e0a04278d8e5454ea7`、`2885ec16a1973dfcf05064242efbf0e759100a2c`、`9b1fd15464fde82b1fba526cdc95538bbb3f4f04`、`a97cc68f0a57bbbc049f1868e5b68f23f6c244a4`、`6a0750bbb41c86687c41181afb93915c9cae94cf`、`9ea4fa96137d0e2ee3047732f5785ce686566c7b`。
- 架构语义：客户端预测副本只在 socket writer 的 `write_all` 成功后提交；这代表写入本地 socket 成功，不代表服务端接受。服务器端点击结果可能静默，验证必须查看服务端状态。库存窗口尾部 player inventory 镜像与原始窗口 stateId 分开处理。

### 当前下一步

1. 先扩展真实服点击用例：右键从奇数堆叠取半（5 → cursor 3 + source 2），再右键往空槽放 1（cursor 2 + target 1），用服务端 `execute if items` 的 count predicate 或等价可靠查询验证数量，不只验证物品存在。
2. 继续验证 Quick Move/Shift-click、Swap、Throw、Quick Craft、Pickup All 等操作。单元测试预测逻辑与真实服权威结果分层；每一种操作至少有一个真实服务端验收。
3. 库存状态生命周期：检查 revision / stateId 同步、窗口替换/关闭、迟到包、服务器完整重同步、窗口尾部 slots 与玩家 canonical inventory 镜像。协议 stateId 只从服务器更新；不得本地擅自递增。
4. 在扩大菜单种类前先完成通用库存动作验证，再覆盖 chest、furnace、crafting、anvil、merchant 等不同 slot layout/规则。
5. 库存稳定后再按普通玩家能力矩阵继续推进 block/entity interaction、movement、survival/combat、crafting、vehicles/navigation 等；Agent 的决策与长期记忆继续留在外部 Agent tool，mc-ai 专注执行、观测与状态。
6. 每个独立功能立即提交 Rust 主线并同步本文件；pending、cancelled、skipped 不得记录为通过。

这是项目长期交接的唯一入口。每次恢复必须从本节开始，重新核对 Rust、records、Python Oracle 三个分支和最新 Actions；默认分支不能用来推断 Rust 状态。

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

# 协议笔记 · 1.21.1（protocol 767）

写在这里的都是**踩过并且核实过**的。每条后面标了证据来源：
`live` = 对着本地服务器实测，`bytes` = 抓到的原始字节核过，`data` = minecraft-data
与原版实现不一致。

## 1. 包定义与 schema

* 文件结构：顶层 `types / handshaking / status / login / configuration / play`，
  `play.{toClient,toServer}.types` 用 `packet_*` 作为键。包名要去掉 `packet_` 前缀，
  但 **`packet_common_settings` 注册名是 `settings`**——按前缀规则推会推错。
  `live`
* 有些字段是 `["native", {...}]` 这种二元 list 包装（minecraft-data 的 "native" 转义），
  装载时必须展开，否则 `compareTo`/`count` 的相对路径全乱。`data`
* `declare_commands` 的根字面量在 **`node["extraNodeData"]["name"]`**，`node["name"]`
  这个键根本不存在。而且服务器**只发当前权限允许的分支**：非 op 收到 10 条根命令，
  `op` 之后 82 条。所以 `command.unknown.command` 优先怀疑权限，不是编码。
  `live`（`dev/probes/command_tree.py`）
* `declare_recipes` 的每条配方把 id 放在 **`name`** 字段里，不是 `recipeId`。
  修好 mapper 偏移之后能解出 1290 条。`live`
* `SpawnInfo` 字段：`dimension, name, hashedSeed, gamemode, previousGamemode, isDebug,
  isFlat, death, portalCooldown`。注意 **`gamemode` 是 mapper，解出来是字符串名**
  （`"survival"`），而 `game_state_change` 里的 `gameMode` 是 varint（整数）。
  同一个概念两种类型，混用必错。`live`
* minecraft-data 的两个已知错误（用 override 修，不改代码）：
  * 匿名 NBT 全写成 `anonOptionalNbt`（多一个 presence 字节），原版直接写裸 tag；
    影响 6 个类型（sign update、`set_container_items` 的 lore 等）。
    `bytes`：`0a 0a 00 09 'back_text'…` —— 第一个 `0a` 就是 `TAG_Compound`，不是 presence。
  * 配方类型表还留着 1.21.1 已删除的 `crafting_special_repairitem`，其后所有 id 偏 1。
    `data`

## 2. 编解码细节

* **`position` 是位域，字段顺序是 x, z, y**（不是 x, y, z）。传 `(x, y, z)` 三元组会
  把 y 和 z 静默换掉，坐标看着"合理"但是错的，服务器只会把你传到别的地方。
  本项目的规则：**`position` 永远用 dict**。`bytes`
* **定长 `buffer`/`ByteArray`**：args 里给 `{"count": 256}` / `{"count": 3}` 表示
  "正好 N 字节，不带长度前缀"（chat signature 256、TeleportConfirm acknowledged 3）。
  如果按"变长 + 前缀"编码，会多写 1 个字节，服务器直接丢弃该包——现象是"包发了但
  什么都没发生"。编码器现在会 pad/截断到固定长度。`bytes`
  验证：无签名 chat_message = 23 字节，结尾 `00 00 00`。
* `count` 写成字符串时那是 scope 路径（引用别的字段），只在解码时有值，编码器要区别对待。
* NBT：`TAG_End` 出现在期望 compound 的位置时返回 `None`，这让"可选 compound"在
  裸 tag 模式下也能正常工作（普通方块 `query_block_nbt` → `nbt: None`）。`live`

## 3. 压缩与登录

* 服务器经常把 `login_compression`（阈值）和 `login_success` 放进**同一个 TCP 段**。
  如果按"处理完 compress 包之后再切帧格式"的队列式写法，第二个帧就会按未压缩解码并失败。
  修法是在**解码那一刻**切换 framing（`connection._dispatch` 里），而不是在 login
  协程里。`live`：连续 10 次登录全干净。
* offline 模式：`online-mode=false` 时服务器不发 `encryption_request`，`crypto.py`
  这条路不走；配合 `enforce-secure-profile=false` 才能发无签名聊天。

## 4. 世界与区块

* `map_chunk` 的 section 数、biomes 是否内联、trust_edges 的有无都跟版本有关，
  1.21.1 里 light 的 `trust_edges` 是 bool 且 sky/block 数组按 section 数排。
* 1.21.1 不再单独发 `chunk_biomes` 的常量子区，全 0 的 biome 数组是合法的。
* `blocks.json` 的 state id：一个方块是 `minStateId` 开始的连续区间，区间内是属性的
  混合进制索引，**最后一个属性变化最快**，bool 属性顺序是 `true, false`。
  `bytes`（对照录制区块验证）

## 5. 实体

* `update_health` **没有 entityId**——它永远指我们自己。原始字节
  `00 00 00 00 14 41 69 99 9a` = `health 0.0, food 20, saturation 14.6`。
  `bytes`（对 RCON `data get entity ActBot Health` 核过）
* 死亡流程：`death_combat_event` + `update_health(0.0)`，之后客户端发
  `client_command{actionId: perform_respawn}`，服务器回 `respawn` + `login` +
  一批 `position`。服务端**不会**替我们复活，也没有等待时间的限制。`live`
* 实体类型不是名字，是 `type_id` varint（例如 `58`）。名字表要另外的数据源，
  本项目还缺 `entity_types.json`，所以 `type_name()` 现在退化成 `entity#58`。`live`
* `set_passengers` / `attach_entity` 决定骑乘关系；我们自己身上的 passengers 才是
  "我骑在什么上面"的反向信息来源。

## 6. 容器 / 背包

* **任何容器界面的末尾都是同样 36 个玩家槽位**（先 27 个主背包，再 9 个 hotbar）。
  所以 `player_base = total_slots - 36`：箱子（54+9+27+…）里 hotbar 第 0 格是 **54**，
  不是 36。用 window-0 的编号去点 window-1 会静默不动。`live`
* 在 window 0（自己背包）里 **shift-click 是 no-op**——没有另一个容器可以送。
  玩家内部挪动要用真正的点击对（pick + place）。`live`
* 1.21 的 `ContainerClickType`：`0 pick, 1 shift, 2 number, 3 clone, 4 throw, 5 drag, 6 subtask`
  （旧文档里的 0..7 表是 1.17 之前的）。
* **服务器不会回显我们自己发的 `close_window`**。窗口的本地状态必须客户端自己清，
  否则 `inventory.opened` 永远挂着一个已经关掉的窗口 id。`live`
* `ItemStack` 的字段名是 **`item_id` 和 `count`**（不是 `itemId`/`itemCount`）；
  空物品是 `count = 0` 的槽位，不是 `None`。

## 7. 挖掘与物理

* `block_dig.status`（普通 varint，不是枚举）：`0 start, 1 abort_edit, 2 finish,
  3 drop_stack, 4 drop_item, 5 release, 6 swap_hands`。
  中途取消要发 **abort**，只停 input 会让服务器端一直挂着破坏动画。
* 挖掘时序：面向方块 → 手持正确工具 → `dig_start` → 等 server 的进度 → `dig_finish`。
  未验证直接 `dig_finish` 服务器会忽略（不是报错）。
* 客户端预测必须和服务端一致，否则被拉回：实测走 1s = 4.14 格、疾跑 1s = 5.647 格，
  服务器只收到一个 `position` 包且**没有 rubber-banding**，说明预测被完全接受。`live`
* 落在未加载区块上时不要做 settle，否则会掉进虚空（本项目用 `pending_settle` +
  区块未加载就冻结来解决）。`live`

## 8. 聊天 / tab

* `chat_message`（serverbound）在 1.21.1 里是 signature + acknowledged + message +
  timestamp + keySIGNATURES 那套；`enforce-secure-profile=false` 时签名发 None 即可，
  但 `acknowledged` 那 3 个字节必须存在（见 §2 定长 buffer）。
* `acknowledge_chat`：收到签名聊天要回，否则服务器累积未确认消息会踢。
* clientbound `tab_complete`：`transactionId, start, length, matches[{match, tooltip}]`；
  configuration 阶段是另一个包 `chat_suggestions`：`action, entries[]`。
  两个别混用——等错包就会超时。`live`

## 9. 权限相关

* `abilities.flags` 是 i8 位掩码：`0x01 invulnerable, 0x02 flying, 0x04 allow flying,
  0x08 creative`（创造模式下观测到 `0xd` = 0x1|0x4|0x8）。
* 命令、`/setblock`、`/damage`、`/op` 这些在测试里都走 RCON，比等权限干净。

## 10. 还没搞清楚的（下次别当成 bug）

* `query_block_nbt`：**没有 block entity 的方块也会回包**，回的是 `nbt: None`
  （实测普通草方块 → `{'transactionId': 1, 'nbt': None}`，箱子 → `{'Items': []}`）。
  早期有一次超时报错，之后一直没复现，怀疑是当时目标区块还没加载完；等 NBT 之前先确认
  那一格所在 chunk 已经收到。这条留着，别一超时就怀疑编解码。
* 属性（`entity_update_attributes`）里 `generic.max_health` 到 `Entity.max_health` 的
  映射已经通，但 modifiers 的运算（base + add + multiply_base + multiply_total）只做了
  简化版，需要更多实测。
* 一些 util 包（`select_trade / enchant / set_beacon / generate_structure / spectate`）
  已经把字节发对了 schema，但**没有真实业务场景验证**，服务器回没回、回什么都还没看。

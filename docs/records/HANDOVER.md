# 交接记录 · 1.21.1 客户端

> 这个分支（`qoder/records`）专门放进度记录和踩坑笔记，不放功能代码。
> 代码在 `qoder/general-session-oqp6b7`（从该分支 HEAD 切出来，所以这里也能看到全部源码）。
> 记录截止：2026-12-07。

## 0. 一句话状态

一个能连上原版 1.21.1 服务器、把玩家能做的操作全部发出去、并且服务端认下来的
**纯客户端**已经跑通并且实测过；剩下的是"让 agent 真正会玩"的那一层（寻路、合成、
观察快照的 agent 接口/MCP）和一些数据补齐（实体名、碰撞分类）。

## 1. 目标（原始需求）

1. 让 AI agent 能玩的 Minecraft Java **客户端**——直接连服务器，不是服务端 mod/plugin。
2. 服务器由我搭（已完成，见 §2）。
3. 客户端由我自己写（协议实现/适配是我写的代码，不是引第三方 protocol 库）。
4. 以后要能加载模组，适配层也由我写；**当前明确推迟**，先做原版。
5. 支持玩家能做的**全部操作**（移动、挖掘、放置、攻击、背包、合成、聊天/命令……）。
6. 目标版本先做 **1.21.1**。
7. **边上传仓库边测**——每块验证过就推，不等全部做完。

## 2. 环境状态（沙箱里，重启会丢）

| 实例 | 目录 | jar | 游戏端口 | RCON | 说明 |
| --- | --- | --- | --- | --- | --- |
| overworld | `/data/server` | `server-1.21.1.jar` | 25565 | 25575 | 正常地形，pid 2424 |
| superflat | `/data/server/flat` | `server-1.21.1.jar` | 25570 | 25580 | 平地，地面 y=-60，pid 3140 |

两台都用：`online-mode=false`、`enforce-secure-profile=false`、
`network-compression-threshold=256`、`view-distance=8`、`spawn-protection=0`、
RCON 密码 `mcagent`。测试账号 **ActBot**（在 flat 上被 `op` 过）。

注意两个"我自己造的坑"：早期测试用 `setblock` 把出生点下面的方块换掉过，导致 ActBot
卡在 y=-61 的洞里死掉；已经用 `fill 0 -61 0 15 -61 15 minecraft:grass_block` 修好，
另外 flat 的 `difficulty` 被测试脚本改成了 `hard`（`damage ... player_attack` 在和平难度
下会返回"Target is invulnerable"，别误判成客户端 bug）。

## 3. 仓库结构

```
mcagent/
  protocol/   buffer.py nbt.py codec.py schema.py   ← 纯协议，无状态
  net/        transport.py connection.py login.py crypto.py
  world/      world.py chunk.py blocks.py items.py  ← 方块/区块/物品模型
  player/     physics.py inventory.py controller.py ← 状态 + 动作面
  entities.py                                       ← 实体追踪
  bot.py                                            ← 组装成能跑的客户端
  events.py                                         ← 极简事件总线
  tools/rcon.py                                     ← RCON 客户端（测试用）
  data/pc/1.21.1/   protocol.json blocks.json items.json foods.json
                    materials.json attributes.json recipes.json version.json
  data/overrides/1.21.1.json                        ← 版本差异=数据补丁
dev/probes/    10 个对着真服务器跑的验证脚本（见 §6）
tests/         test_physics.py test_inventory.py + data/（录制的真实包）
```

约 6000 行 Python（不含 vendored 数据）。`mcagent/agent/` 目前是空壳，只有 `__init__.py`。

## 4. 提交历史（代码分支）

| commit | 内容 |
| --- | --- |
| `99579cc` | schema 驱动的 codec、transport、login（handshake→login→configuration→play） |
| `85b0903` | 世界/区块/方块/物品/实体模型，全部对着真服抓包校验 |
| `30de9ef` | 物理（vanilla 形状）+ 背包模型 |
| `36e2e8a` | **登录压缩竞态修复**（见笔记 §压缩） |
| `a0a663b` | **定长 buffer 编码修复**（签名 256B、acknowledged 3B） |
| `5ae01a4` | 容器槽位翻译、respawn 清实体、World 接受 tuple/dict/Entity |
| `356f0f8` | `controller.py`：完整 serverbound 动作面（1111 行，96 个方法） |
| `b2925e9` | `bot.py`：pump + 20Hz tick + `observe()` 快照（543 行） |
| `b1ff275` | `dev/probes/`：验证脚本入库 |

## 5. 已经做完并且实测过什么

### 5.1 协议层（不靠手写 packet 定义）

`mcagent/data/pc/1.21.1/protocol.json`（vendored minecraft-data）是唯一事实来源，
`schema.py` 把它装载成可用结构，`codec.py` 按名字编解码任意 packet。版本/模组差异
一律走 **数据覆盖**（`data/overrides/1.21.1.json` 里的 `replace_types` / `patch_mappers`），
不改代码——这是为后面模组适配留的口子。

已经证明的两处"数据源本身是错的"：

* 匿名 NBT：minecraft-data 全用 `anonOptionalNbt`（前面多一个 presence 字节），
  原版服务器直接写裸 tag。签名更新、`set_container_items` 的 lore 都会错。
  覆盖成 `anonymousNbt`，影响 6 个类型。
* 配方表：minecraft-data 还留着 1.21.1 已经删掉的 `crafting_special_repairitem`，
  导致其后所有 id 偏 1。修完 `declare_recipes` 1290 条全部解出。

### 5.2 网络

握手、登录（offline 模式）、configuration 阶段（`register_payload`/`finish_config`/
动态 registry）、play 阶段、压缩阈值切换、分包重组。压缩开关在 **解码时刻**生效，
因为服务器经常把 `compress` 和 `login_success` 塞在同一个 TCP 段里。
`crypto.py`（RSA/shared-secret）有，但 offline 下不走。

### 5.3 世界状态

`map_chunk`（含 24 section、block entities、light 的 trust/unsupported 边）、
`unload_chunk`、`block_change`、`multi_block_change`、`chunk_biomes`、`update_light`、
`update_view_position`、动态 registry（dimension/damage_type/enchantment/instrument 等）、
`blocks.json` 的 state-id 区间推导（最后一个 property 变化最快、bool 是 `true,false`）。

### 5.4 玩家动作面（`controller.py`）

* 移动/视角：`walk/hop/stop/set_input/look_at/face_block/send_position/tick`，客户端预测
  + `teleport`/`teleport_confirm` 对齐，服务器完全接受预测（只收到一个 `position` 包，
  没有橡皮筋）。
* 姿态：`set_flying/update_abilities/set_abilities/set_settings`（abilities 位：
  0x01 invulnerable, 0x02 flying, 0x04 allow flying, 0x08 creative）。
* 交互：`swing/use_hand/release_use/place/use_block/attack/interact/interact_at`。
* 挖掘：`dig_start/dig_abort/dig_finish/dig`（status: 0 start,1 abort,2 finish,
  3 drop stack,4 drop one,5 release,6 swap hands）、`drop_item/swap_hands`。
* 容器：`click/quick_move/stash/take/number_click/throw_slot/clone_stack/drag/move_to/
  swap_slots/open_block/close_container/pick_up_cursor`（1.21 的 click type：
  0 pick,1 shift,2 number,3 clone,4 throw,5 drag,6 subtask）。
* 背包/选择：`select_hotbar/select_item/set_creative_slot`。
* 合成：`craft/display_recipe/set_slot_state`（见 §7 未完成里的"真正的合成"）。
* 聊天：`say/command/acknowledge_chat/tab_complete`，包含 1.21 的签名/无签名消息布局。
* NBT：`query_block_nbt/query_entity_nbt`，`write_sign/write_book/name_item/pick_block`。
* 载具：`steer/steer_boat/dismount/mounted`。
* 杂项：`respawn/keep_alive/pong/request_stats/chunk_batch_received/
  resource_pack_response/custom_payload/spectate/set_difficulty/lock_difficulty/
  select_trade/enchant/set_beacon/open_advancement_tab/generate_structure/summary`。

### 5.5 `bot.py`：把它变成"一个能跑的客户端"

单个 reader pump 把入站包同时喂给状态机和 waiter；20Hz 的 tick 驱动预测；
`observe(radius)` 出 JSON-able 快照（`player/vitals/inventory/around/chunks/chat/time/connection`）；
`on/wait/wait_until/every_tick` 是 agent 层的挂钩；死亡自动 `perform_respawn`。

## 6. 验证证据（`dev/probes/`，全部 0 decode errors）

| 脚本 | 实测输出 |
| --- | --- |
| `login_compression_race.py` | 连续 10 次登录全干净，无卡 configuration |
| `movement.py` | 走 1s = **4.14** 格，疾跑 1s = **5.647** 格；`ticks 105 / sent 57`；`rx 114 tx 65 decode_errors 0` |
| `actions.py` | 箱子 `stash True` → 槽位 `{0: wheat×40, 54: dirt×8, 55: diamond_pickaxe×1}` → `take back True`；tab → `entries ['time']`；`time add` 生效；give 成功；`dig {'ok': True, 'block': 'dirt', 'ticks': 15, 'harvestable': True}`；结尾 `rx 376 tx 30 decode_errors 0` |
| `lifecycle.py` | `open {..., 'windowId': 1, 'type': 2, 'slots': 63}`、`sent close True` → `opened now None`；`recipes 1290` |
| `death_respawn.py` | `damage → Applied 100.0`；`saw dead at 0.05`、`death 0.00 / respawning +1.51 / respawn +1.51`；`after hp 20.0` |
| `nbt_query.py` | 普通方块 `nbt: None`、箱子 `nbt: {'Items': []}`；`query_entity_nbt` 拿到完整实体 NBT（`Pos/Health/Motion/Item/Air/OnGround/UUID/Age…`） |
| `command_tree.py` | 非 op 10 条根命令，`op` 后 82 条；证明"unknown command"是权限不是编码 |
| `inventory.py` / `chat.py` / `smoke.py` | 槽位流、聊天组件扁平化、原始 login+首区块 |

`update_health` 的解码用字节对字节核过：原始 `00 00 00 00 14 41 69 99 9a` →
`{'health': 0.0, 'food': 20, 'foodSaturation': 14.6}`，与 RCON
`data get entity ActBot Health` 的 `0.0f` 一致。

## 7. 没做 / 已知缺陷（按建议优先级）

1. **agent 层（`mcagent/agent/`）是空的**。`Bot.observe()` 已经备好，缺：观察快照→
   文本/JSON 的稳定格式、tool schema、MCP stdio 的 JSON-RPC 服务、CLI。这是"能给
   agent 用"的最后一步。
2. **寻路（`mcagent/player/pathfind.py`）没有**。A\* over world model，加
   `goto/follow/reach`。现在只有"往前走的预测"，没有"到某地去"。
3. **合成只到"发请求"**。`craft/display_recipe` 会发 `craft_recipe_request` /
   `displayed_recipe`，但 2×2/3×3 grid 的摆放（`place_ingredient` + 真点击 +
   拿产物）没实现。1290 条 `declare_recipes` 已经在 `bot.recipes` 里，够用了。
4. **实体类型名没解析**：`type_id: 58` 这种，因为缺 `entity_types.json`。
   做法：拿 vendored `entities.json` + `language.json` 生成 id→name 映射；如果实体
   数据不全，用 `/summon` + 读 `spawn_entity` 反查。目前只能从 NBT 里看出
   （`query_entity_nbt` 返回 `Item` 就说明是 item 实体）。
5. **`blocks.NON_SOLID` 分类不全**：`ladder`、`scaffolding`、`lever` 在里面没问题，
   但 `farmland`/`dirt_path`（有碰撞高度）和 `spawner`（实体可穿、玩家不可）等仍是
   按名字硬编码的近似，没和 1.21.1 的真实碰撞数据核对过。物理里"能不能踩上去"依赖它。
6. **`tests/test_decode_vectors.py` 不存在**，但 `data/overrides/1.21.1.json` 和
   `blocks.py` 的注释都引用了它。素材是有的：`tests/data/packets/` 里已经录了
   `0x77_declare_recipes.bin`(108270B)、`0x13_window_items.bin`、两个 `map_chunk`，
   `index.json` 记了 state/方向/包名/长度。缺的只是"离线重放这些字节"的那个测试——
   补上它，`replace_types`/`patch_mappers` 这两个覆盖就从"实机验证"升级成"回归测试"。
7. **`server/setup_server.py` 没写**（`server/` 是空目录）。§2 的参数现在靠手工。
8. **`README.md` / 顶层 `docs/` 没写**（本记录在 `docs/records/`，但缺"怎么用"）。
9. **聊天签名没做**：现在靠 `enforce-secure-profile=false`。要连真服/需要签名的服，
   得实现 last-message 链 + RSA/Mojang 签名流程；`crypto.py` 只覆盖了登录那一段。
10. **模组适配**按需求推迟。口子已经留好：新增一个版本的 `protocol.json` + 一个
    override 文件即可，代价取决于模组装进 vanilla packet 里的自定义 payload 有多少
    （需要 `custom_payload` 分发，这个包客户端已经会发了）。
11. **没有渲染**。这是有意的——agent 靠 `observe()` 的世界模型，不需要画面。

## 8. 建议的下一步顺序

| 顺序 | 做什么 | 验收标准 |
| --- | --- | --- |
| 1 | `tests/test_decode_vectors.py`（素材已在 `tests/data/packets/`） | `pytest` 离线全绿；故意还原 override 会变红 |
| 2 | `entity_types.json` 生成 + `entities.type_name()` | probe 里 `entity 1515 item` 而不是 `58` |
| 3 | 真实合成：grid 摆放 + 取产物 | 从木板合成工作台，槽位里出现产物 |
| 4 | `pathfind.py` + `goto/follow/reach` | `goto(20, -60, 20)` 到达且不卡；掉坑能绕 |
| 5 | `mcagent/agent/`：快照 + tool schema + MCP stdio + CLI | 另一个进程用 MCP 驱动这个 bot 走完"挖矿→合成→放置" |
| 6 | `blocks` 碰撞数据核对 | `farmland/dirt_path/spawner` 行为与原版一致 |
| 7 | `server/setup_server.py` + `README.md` | 一条命令从空目录起一个 flat 服 |

## 9. 五分钟上手

```sh
# 起一个 1.21.1 服务器（参数见 §2），然后：
python3 dev/probes/smoke.py          # 原始协议：login + 首区块
python3 dev/probes/movement.py       # 完整 Bot：走、跑、挖、看
python3 dev/probes/actions.py        # 箱子/创造/命令/tab
```

```python
import asyncio
from mcagent.bot import Bot

async def main():
    async with Bot("127.0.0.1", 25570, "ActBot") as bot:
        await asyncio.sleep(2.0)                 # 等区块
        await bot.player.walk("north")
        await asyncio.sleep(1.0)
        await bot.player.walk("stop")
        print(bot.observe(16))

asyncio.run(main())
```

协议层面的坑都在同目录的 `PROTOCOL-NOTES.md`。

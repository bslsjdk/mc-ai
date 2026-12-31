# P1 · 原版能力缺口与优先级（26.3 / 26.4.1 / 1.21.1）

日期：2026-12-29 · 状态按真实客户端探针证据；未验不标 supported。

## 已真机验证（26.3/26.4.1）
`client.world_join`、`player.state`、`inventory`、`inventory.hotbar_equip`、`inventory.move`、`inventory.equip`、`world.blocks`、`world.entities`、`player.movement`、`player.look`、`block.break`、`block.place`、`item.use`、`item.drop`、`item.pickup`、`container`、`crafting`、`entity.interact`、`execution.results`、`capability.discovery`、`player.survival`、`fishing`、`enchanting`、`anvil`、`bow`、`golden_apple`。

## 未验证 / 缺口（按优先级）
- **P0（已存在探针/实现但未验）**：`entity.attack`（26.3 无真机证据；1.21.1/其它版本需统一回归）、矿车动力（`MINECART_POWER_SKIPPED`，`MCAI_OPS_MINECART_POWER=1` 才启用）、`boat`（`BOAT_SKIPPED`，BoatItem 放置预测碰撞未解）。
- **P1（原版常用但无 operation/探针）**：盾牌（使用/举盾格挡与耐久/击退）、弩（上弦/装填/射击）、三叉戟（投掷/召回）、鞘翅滑翔、载具（船/矿车动力与转向）、游戏模式切换（creative/spectator/adventure，需权限校验）、玩家经验/等级 operation（`player_state` 已有 experienceLevel/Progress/totalExperience 字段，但无独立 `player.experience` 能力/操作）、死亡/重生/睡眠（床边交互）。
- **P2（容器/交互细分）**：村民交易、铁砧/附魔台以外的专用菜单（织布机/切石机/制图台/锻造台）、马/羊驼等坐骑、钓鱼咬钩状态与收杆事件（当前 cast/bobber 真实实体已验证，咬钩时序未验）、红石/命令方块等管理操作（超出生存 Agent 范围）。
- 已有能力缺口：`world.blocks`/`world.entities` operation 输出已验证；`container_snapshot.components`（damage/maxDamage/enchantments/customName）三版已验证；`enchantOptions` 已验证；`action_result/operation_result` 统一外层已验证。

## 协调建议
1. B 先修长稳残留 nav `REPLAN_RETRY_EXHAUSTED`（8 个失败轮证据已发），实现 26.3/26.4.1 10min 多轮 0 fail 后再加新能力。
2. P0：补 26.3 `entity.attack` 探针/回归；boat/矿车动力按原版机制另设独立夹具，失败不阻塞 place/ops。
3. P1：优先盾牌、弩、游戏模式、`player.experience` operation、载具；当前 P2 控制侧已落 `fishing.state`（bobber 存在性 + B 的 bobberBiting/nibble/timeUntilHooked/openWater/hooked 真实字段透传）、`fishing.bite` 能力 ID（矩阵 NOT_VERIFIED，待 `MCAI_OPS_FISH_BITE=1` 真机）、`villager.trades`/`trade.select` 协议与控制方法（B 待实现 agent）；每项先落能力 ID + 协议/控制侧映射 + 真实探针再升级矩阵。当前已落协议/控制侧 + agent 实现（PR #141 合并后 26.3/26.4.1 矩阵按 place 证据 AVAILABLE；1.21.1 同 run place 也通过）：`player.experience` 观察（控制侧从 player_state 解析，place 阶段 23 实测 level 28→33）、`player.respawn`（wire respawn_player；阶段 26 实测死亡屏→重生 controllable/health>0）、`shield.block`（wire shield_block；阶段 25 实测 blockingSeen=true/after=false）、`game.mode`（wire set_game_mode；阶段 24 实测 creative→survival）；控制侧方法 `UnifiedControlClient.playerExperience()/respawnPlayer()/shieldBlock()/setGameMode()`。1.21.1 ReceivingLevelScreen(fob) 在 render-skip 下依赖 hasRenderedAllChunks 卡住，仅 pending respawn+health>0 时主动清屏。


## 26.3/26.4.1 P2 真机证据（run 52671958790）
- opt-in 双版本全过（26.3 job 163005700984 / 26.4.1 job 163005700942）：boat 放置/上下船；minecart power `moved=1.060`（server `MC_RAIL_POWERED_TRUE`/`MC_RAIL_SHAPE_NS`/`MC_RAIL_SOUTH_STONE`）；fishing bite `biting=true inWater=true blockAt=water`（约 24-26s，5x5 水柱）；villager trades（offers=2/level=2/TRADE_RESULT COMPLETED）；mount（passenger=true/dismounted=true）；grindstone（MENU 3槽/TAKE 2→1）；stonecutter（stone→chiseled_stone_bricks 4→0/产物0→4）；loom（MENU/产物/TAKE 输入清空+bannerCount=1+pattern 保留）。默认仍不启用 boat/minecart power/fishbite/villager/mount/grindstone/stonecutter/loom 的 opt-in 探针（`*_SKIPPED` 默认保持）。
- 能力 ID：`fishing.bite`、`vehicle.mount`、`grindstone`、`stonecutter`、`loom`、`villager.trades`、`trade.select` 在 26.3/26.4.1 矩阵标 AVAILABLE；**1.21.1 opt-in 未跑，版本矩阵明确未验（不标 supported）**；agent capabilities_snapshot 为全版本同一列表（B 970e775），1.21.1 以版本矩阵为准。
- 资源实验 `resource-skip-model-ab`（run 52654048267 job 162946560707）：modelBlockModels skip 默认关，off/on 各 3 轮 join+旧 ops 全过、RSS/CPU 差异噪声内无收益，不宣称收益。


## 1.21.1 opt-in 真机证据（PR #144 run 52734813451，job 163213861536）
- 1.21.1 通过：boat（minecraft:boat 实体类型）、minecart power（moved=1.060）、fishbite（biting=true/blockAt=water）、mount、grindstone、stonecutter、loom、smithing（netherite_sword/TAKE 净变化）、cartography（filled_map/paper→filled_map/TAKE/OK）、beacon（BEACON_SELECT COMPLETED → speed 效果 duration217 → BEACON_OK）。
- 1.21.1 未过：villager trades（VILLAGER_SCAN 仍无 villager；server summon 成功但客户端实体快照未跟踪/坐标异常，待 B 查）；对照 26.3/26.4.1 villager trades 已过。
- 26.x beacon：仅 BEACON_EFFECT 发送，未拿到 BEACON_OK/speed 效果（26.3/26.4.1 未验，不标 AVAILABLE）；1.21.1 beacon 已验。
- 基线矩阵：1.21.1 AVAILABLE 加 fishing.bite/vehicle.mount/grindstone/stonecutter/loom/smithing/cartography/beacon；villager.trades/trade.select 1.21.1 未验。
- external-2641 本轮通过：`EXT_PROBE_BREAK state=VERIFIED verified=true target=-6,-61,0 blockId=minecraft:air deltaKeys=3 attempts=1 ok=true`，无 BREAK_REVERTED；确认 attempt1 偶发是 immediate snapshot 时序竞争（agent BREAK_DONE broken=true 未回滚），ExternalAgentProbe 轮询修复有效。


## 26.3/26.4.1/1.21.1 酿造与信标真机证据（PR #146 run 52777266492）
- 1.21.1 job 163357635297：beacon（BEACON_EFFECT speed=true duration216 → BEACON_OK）；brewing（STAGE1 wartConsumed=true → STAGE2 sugarConsumed=true → BREWING_OK）；villager 仍 FAILED（VILLAGER_SCAN 仍无 villager，1.21.1 未验）。
- 26.4.1 job 163357635274：villager OK、beacon OK（speed duration218）、brewing OK。
- 26.3 job 163357635310：villager OK、beacon OK（speed duration217）、brewing OK。
- 能力矩阵：26.3/26.4.1 `brewing`/`potion_effect`/`beacon` 按证据 AVAILABLE；1.21.1 baseline 加 `brewing`/`potion_effect`（beacon 已有）；1.21.1 `villager.trades`/`trade.select` 仍未验；26.x opt-in 步骤中 survival air 偶发（`underwater airSupply did not decrease`）记录为 fixture 波动，不阻塞 place/能力。
- textures A/B（job 163348971428）：off/on 各3轮 join 完成，RSS peak off 1057.5/on 1049.4MB、CPU 24797/25723ms，无收益默认关（详见资源评估）。


## crossbow 真机证据（PR #148 run 52807147388）
- 1.21.1/26.3/26.4.1 均 `CROSSBOW_READY` → `CROSSBOW_RESULT arrowSeen=true arrows=5->4 ok=true` → `CROSSBOW_OK`；能力 `crossbow` 三版 AVAILABLE。
- air 偶发修复：三版 optin 全部 `SURVIVAL_AIR ... pos=... ok=true`（水柱加 stone 围挡后不再浮出）；1.21.1 villager 仍失败（VILLAGER_SCAN 无 villager + step Terminated），保持未验。


## 1.21.1 villager 技术限制（PR #150 调查结论）
- 1.21.1 真机：server `Summoned new Farmer`/`DIAG_VILLAGER_EXISTS`/`data get` 确认 villager 在 (0,-60,9) 真实存在；同区域 sheep/pig client `MC_AI_AGENT_ENTITY_RAW` 可见，但 **plain（无 NBT）与 NBT villager 都不出现在 client `entitiesForRendering()`**，无 `ENTITY_SKIP`；SCAN 15s 全无 villager。
- 定位：1.21.1 客户端对 villager 类型的实体同步/创建问题（非 NBT/坐标/扫描/序列化）。1.21.1 `villager.trades`/`trade.select` 保持未验、不标 supported；1.21.1 opt-in 强制 job 不含该步骤（其余 12 项仍严格校验），26.x 仍强制含 villager。根因后续由 B 继续查 client spawn/entity storage。


## trident 探针（PR #150，待真机）
- 能力 `trident` NOT_VERIFIED；B `MCAI_OPS_TRIDENT=1` 阶段37 投掷（真实 trident 实体+库存减少），CI 三版 strict 校验 `GEO_OPS_PROBE_TRIDENT_OK`；loyalty/耐久未实现不宣称。


## trident 真机证据（PR #150 run 52866515194）
- 1.21.1/26.3/26.4.1 均通过 strict 校验 `GEO_OPS_PROBE_TRIDENT_OK`（投掷真实 trident 实体 + 库存 1→0）；`trident` 三版 AVAILABLE；loyalty 收回/耐久未实现不宣称。


## PR #151 最终（trident + JVM combo）
- run 52875529024 全绿：三版 place/entity/external 通过；三版 optin 严格校验通过（含 trident）；长稳 2-cycle 0 失败；JVM combo A/B 15/15 日志通过 strict。
- trident 矩阵 1.21.1/26.3/26.4.1 AVAILABLE；1.21.1 villager 仍为 diagnostic-only（技术限制，不标 supported）。


## elytra / add-entity 诊断（PR #153，待真机）
- `MCAI_OPS_ELYTRA=1` 三版 opt-in + strict `GEO_OPS_PROBE_ELYTRA_OK`；`elytra` 未验前 NOT_VERIFIED。
- 1.21.1 villager：B 新增 add-entity packet 诊断 `MC_AI_AGENT_ADD_ENTITY`（默认只打 villager 类型），用于区分服务端没发 spawn 包 vs 客户端创建/移除；仍保持未验/技术限制。


## elytra 探针（PR #153 调查）
- 三版 `ELYTRA_EQUIP` 已通过（container slot36→chest6），`ELYTRA_AIRBORNE=true`，但 `player_state.flying=false`（y 在 -58~-59 震荡、inWater/inLava=false；server tp 到 y+10 客户端 y 轴不同步，改 jump-glide 后仍未触发）。elytra 保持 NOT_VERIFIED、不标 supported；探针暂 diagnostic-only（不阻塞 strict），待 B 修触发后恢复强制。
- 1.21.1 mount 曾在某轮偶发 `horse mount did not set passenger`，其余轮通过；记录为波动待查。


## elytra.fly / bed / 1.21.1 villager 新证据（PR #154）
- B `7631b2e`：1.21.1 villager REMOVE 根因——脚本 BOW/TRIDENT/CROSSBOW `kill @e[type=!player]` 延后到 VILLAGER 后误杀新 summon；已改按类型清理（不碰 villager），待重跑验证（若过则按证据标 supported）。
- elytra.fly 操作 A 已加 schema/control；三版 elytra diagnostic 待重跑取 `DIAG_ELYTRA_CHEST_YES/NO`/`ELYTRA_STATE`/`ELYTRA_FLY_SENT`/`ELYTRA_RESULT`。
- bed（MCAI_OPS_BED=1）三版 diagnostic step 已加；`sleeping`/`fallFlying`/`fallFlyingTicks` player_state 字段；未验不标。


## PR #154/155 bed/elytra/villager 证据
- elytra：26.3/26.4.1 AVAILABLE（PR #154 run 52968354184 attempt2：`ELYTRA_FLY_SENT` → `flying=true fallFlyingTicks=1 ok=true`）；1.21.1 仍失败（FLY_SENT 后 flying=false fallFlyingTicks=0；B d56597a 重发 elytra.fly 重试中），1.21.1 未验不标。
- bed：1.21.1/26.4.1 AVAILABLE（PR #154：BED_SLEEP→WAKE→RESPAWN dist≈1.41→BED_OK）；26.3 bed 未见（基础 BOW 阶段 arrow 库存同步时机失败，B d56597a 已修 drain；待重跑，不标）。bed 三版仍 diagnostic-only，待 26.3 BED_OK 后 strict。
- 1.21.1 villager：清理改按类型后仍无 villager；B d56597a 已加 server 2s/5s 存活诊断，待重跑；未验不标。


## PR #155 真机与根因（run 52991590914 + B f43afb0）
- **1.21.1 villager 根因**：place probe server.properties 的 `spawn-npcs=false` 导致 1.21.1 服务端约 2s 后移除 NPC（villager 被移除、sheep/cow 保留；server log 无 kill、2s 后 @e[type=villager] 空；client 先 add 后收到服务端 remove）。B `f43afb0` 改 `spawn-npcs=true`，待重跑验证；evidence 前 1.21.1 villager 不标 supported。
- **elytra 三版通过**（含 1.21.1：`ELYTRA_FLY_SENT n=1→n=2` → `flying=true fallFlyingTicks=1` → `ELYTRA_OK`）；矩阵 1.21.1/26.3/26.4.1 加 ELYTRA AVAILABLE，strict 校验 `GEO_OPS_PROBE_ELYTRA_OK`。
- **bed 三版通过**（26.3/26.4.1 BED_OK；1.21.1 BED_OK）；矩阵三版加 BED AVAILABLE，strict 校验 `GEO_OPS_PROBE_BED_OK`。
- 26.3 boat step FISH 阶段 `fishing_rod missing from hotbar`：热键栏满、rod 落主背包；B f43afb0 加主背包 9..35 fallback move_item 到空 hotbar；26.4.1 mount horse 未驯服/无鞍随机 passenger 失败；B f43afb0 summon 加 `{Tame:1b,Temper:100,SaddleItem:{id:"minecraft:saddle",count:1},PersistenceRequired:1b}`；待重跑验证。


## 1.21.1 villager 真机恢复（PR #155 run 53002368571）
- place probe 根因 `spawn-npcs=false` 改 true 后：`VILLAGER_SCAN` 见 villager@-7.0,-1.0、`VILLAGER_TRADES status=VERIFIED offers=2 level=2`、`TRADE_RESULT status=COMPLETED tradesUsed=0 ok=true`、`VILLAGER_OK`。
- 矩阵 1.21.1 baseline 加 `villager.trades`/`trade.select` AVAILABLE；1.21.1/26.x optin strict 均加入 `GEO_OPS_PROBE_VILLAGER_OK`（移除 1.21.1 diagnostic-only 标记与 debug env）。

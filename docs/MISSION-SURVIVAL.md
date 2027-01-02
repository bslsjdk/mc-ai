# 真实生存/分段基准探针（mission）

## 明确区分（禁止混淆）
- **staged 世界夹具模式**（`mission_survival=true`，默认）：runner 用 server console 在玩家周围 y=by-1 铺 7×7 stone 地板接住掉落物（防止掉洞穴/水），再在玩家相邻地面放 oak_log×3 + stone×11（石镐3+熔炉8），`clear Tester`/time/weather 后由 `tools/mission_survival_probe.py` 从空背包执行真实动作。**这是分段基准/环境夹具，不是“从零生存”，不是全通关**；artifact/日志不标 fromZero=true；不得当作总任务书“从零生存”证据。用途：先验证真实采集/拾取/2x2/工作台/3x3/熔炉链路。
- **自然生成世界模式**（`mission_survival=true && mission_survival_natural=true`）：normal 世界（seed 424242），只 `clear Tester`/kill item/time/weather；**无 setblock/give/item replace/teleport/effect/经验/进度作弊**；`mission_survival_probe.py --natural` 只用公开 `blocks.get` 搜索玩家 ±8x/±12y/±8z 窗口内自然 oak_log，`MOVE` 走近，真实 `BREAK_BLOCK` 采集/拾取，再做 2x2 planks；找不到自然树或不可达/拾取失败会返回 `NATURAL_LIMITATION`/`ERROR` 如实失败。当前自然模式**仅覆盖 natural log→gather→planks 部分**；自然 stone/石镐/熔炉/装备链路尚未自动化（需自然暴露石头+导航/挖掘），未写全通关；不同 seed/出生点可调整，但资源必须自然存在。
- 拾取：共享 `collect_items`（staged/natural）：有界等待 + `entities.get` 找 `minecraft:item` 实体并 MOVE 到其位置拾取，打印 pickup_move/pickup_shortfall/剩余 item；不再只站着轮询。
- **staged 覆盖段**：空手采 3 logs→拾取→2x2 planks→sticks→crafting_table→放工作台→USE_BLOCK 3x3→木镐→选木镐破 11 stone→拾取→石镐→熔炉 craft；未含装备/熔炼/下界末地；世界夹具 stone 部分在 y+3..5，真实可达/拾取可能失败，按 artifacts 修。

## 运行
- workflow：`task-service-e2e.yml` dispatch `stage8_action=true, mission_survival=true`（staged）或再加 `mission_survival_natural=true`（natural）；1.21.1 job 运行 `run_geopath_autonomy_probe.sh ... survival|survival-natural`，artifacts 含 `survival-client.jsonl/.out`。
- 直接：`tools/run_geopath_autonomy_probe.sh <launcher> <agent> <geopath-probe-bin> <mapping> <task-service> <work-dir> survival`（或 `survival-natural`）。
- probe 仅用公开 `/rpc`+`/mcp` HTTP（同目录 `mission_reference_client.Client`），不 import Java；输出 JSONL `segment_ok`/`error`/`termination`。

## 当前状态
- staged 版本与 natural 部分版本**均未真机验证**（本轮新增，待 dispatch）；USE_BLOCK/3x3 木镐 staged-fixture 动作语义真机 1.21.1 已通过（run 53219144824 @f7d147e），不是从零证据。


## 真机证据（staged survival 1.21.1 全链通过）
- run `53226185279`（@92daf39，job 164828256991，artifact 18436471050）success：`survival-client.out` `{"termination":"OK","segment":"furnace","observations":3,"tool_calls":419,"repairs":0,"errors":0}`；segments `logs/planks/sticks/crafting_table/wooden_pickaxe/stone/stone_pickaxe/furnace` 全 `segment_ok`；`GEO...` 无错误。
- **明确口径**：staged 世界夹具（console 7x7? 11x11 floor + oak_log×3 + stone×11；clear player/time/weather；无 give/xp/advancement）；**不是从零自然生存/不是全通关**；自然世界模式仅 log→planks 部分，待真机。
- **可靠标志真机根因/恢复**：`MC_AI_AGENT_WORLD_STATE reliableChunkVersions=true droppedOutbound=0 epoch=2 hooksFailed=false` → `MC_AI_AGENT_OUTBOUND_DROP droppedOutbound=1 capacity=1024 type=block_delta`（121 fill+破坏突发）→ `WORLD_STATE epoch=3 droppedOutbound=1` → `MC_AI_TASK_SERVICE_RESYNC reason=unreliable after=player_state pendingBlockReq=...` → 后续拾取/石镐/熔炉全成功。outbound 队列 1024 在突发 block_delta 下 drop 1 条是真限制（不隐藏）；auto-resync 恢复路径真机有效；若 soak 中频繁 drop 再评估背压/容量（不盲目加）。


## natural 世界 seed 记录（资源必须自然存在，无 setblock/give/teleport/effect）
- seed `424242`（首跑 run 53226737776 @92daf39, art 18434919652）：spawn 玩家 (8,110,7)，窗口内自然 oak_log 仅在 y=108（比玩家低 2 层，超出 ±4y blocks 窗口/stand target 下方不可观察）；修复后按 `NATURAL_LIMITATION` 如实拒绝低 2 层树。
- seed `12345`（run 53227644767 @87e4fc2, art 18436751709）：玩家 (93,145,-33)，窗口内 `oakLogsAll=[]`，无自然树邻接 → `NATURAL_LIMITATION`。
- 候选待真机筛选（尚未验证，不声称可用）：`42`（lead 已 dispatch @f30c558 待结果）、`123`、`2024`、`777`；要求 normal 世界 spawn 附近 ±8x/±12y/±8z 有与玩家同层/±1 层自然 oak_log 且相邻可站立。可用 workflow input `mission_survival_seed=<seed>` 逐个验证。
- natural 当前仅实现自然 log 搜索→MOVE→BREAK→拾取→2x2 planks；自然 stone/石镐/熔炉/装备扩展待 natural log→planks 真机通过后继续（自然石头需同窗口/可站立可达，否则如实 limitation）。

## 背压/可靠流修复（natural outbound drop 629）
- 真机 natural @20256e0 出现 629 次 `OUTBOUND_DROP block_delta`（capacity 1024）：自然世界初始/地形更新突发 block_delta，`IncrementalTracker.flush` 一 tick 无界发送 pendingBlocks（上限 4096）> 出站队列。
- 修复：agent flush 每 tick 最多发 128 个 block_delta / 64 个 chunk_event，剩余保留到后续 tick（`MC_AI_AGENT_BLOCK_FLUSH_BACKLOG` 每 20 tick 记录积压）；不盲目增容量；pending 上限仍 4096，极端突发仍可能 unreliable→auto-resync 恢复。outbound capacity 仍 1024；真实 drop 计数/blocks flush backlog 待新 run 验证。

## natural 真机进展与限制（@bdeb310）
- run `53233788696`/art `18438409047`：outbound drop 修复生效（无 OUTBOUND_DROP；`BLOCK_FLUSH_BACKLOG pendingBlocks=1803/642/1142... perTickLimit=128 dropped=0`）。
- 候选 21 根，stand 检查通过但 MOVE 失败详情为 `GOAL_BLOCKED`/`UNREACHABLE`/`NO_PATH`（自然山地 spawn 玩家高、树在悬崖/树叶下方，GeoPath3D 正常判定不可达），非 reliability/窗口 bug。
- 改进候选排序：同层±1 优先，再水平距离/高度/3D 距离；stand 检查拒绝 leaves/_log 地面与上方 head 非 air（避免树冠/树干上误站），并记录 checks；仍不可达则如实 NATURAL_LIMITATION/换 seed（2024 等由 lead/后续真实 run 验证，不预填）。
- 自然 stone/石镐/熔炉/装备仍待自然 log→planks 真机通过后扩展；reference action_replan/60min+ soak+15s RSS 待真机。


## natural seed 2024 / 后续候选
- seed `2024`（run `53234150026` @bdeb310, art 18438539046）：37 候选，MOVE `NO_PATH`/`GOAL_BLOCKED`（山地/树冠不可达，非 reliability；outbound drop 0，限流有效）。
- seed `0`（@ab6250）已由 lead dispatch 待结果；不预填。
- natural 候选排序已改为同层±1优先、再水平/高度/3D 距离；stand 拒绝 leaves/_log 地面与 head 非 air。
- 若多个自然 seed 均不可达：如实 `NATURAL_LIMITATION`，不 setblock/give/teleport/effect；可继续换正常世界 seed（要求平坦 spawn + 附近可站自然树）。natural stone/石镐/熔炉/装备仍待自然 log→planks 通过后扩。

## 本地 1.21.1 server spawn 附近自然树筛选（不跑客户端；非真机证据）
- 工具 `tools/screen_spawn_seeds.py`：读取 server 生成的 level.dat + region 文件，在 spawn ±8x/±12y/±8z 内统计 natural oak_log 与可站相邻候选（stand 规则同 probe；**不包含实际寻路可达性**，因此仅作候选初筛）。
- 结果（本地 server 1.21.1，seed -> spawn/logs/standable_logs/stone）：0 -> (-32,67,0)/34/6/1125（但真机 @ab6250 实际 spawn/寻路仍 NO_PATH，说明需真机验证）；2 -> (-32,66,0)/156/25/1717；999 -> (16,63,16)/32/12/1816；3 -> (0,80,0)/16/1/230；42/1/123/777/555/314159 -> 0~3 个日志或 0 可站候选。
- **候选建议先真机验证 seed 2、999**（未验证，不声称可用）；若仍 NO_PATH/GOAL_BLOCKED，则如实记录 natural 模式仅能部分/限制，staged 全链有效不冒充从零。


## natural seed=2 真机通过（仅 log→planks 部分，@dbaf2cd）
- run `53236039085`（ref mission/natural-test @dbaf2cd，job 164860183120，art 18439703778）：`survival-client.out` `{"termination":"OK","mode":"natural_partial","observations":4,"tool_calls":57,"repairs":0,"errors":0}`；player (-24,67,1)，`natural_scan` 自然树；`natural_move_done log [-27,67,2] COMPLETED` → `natural_break_done COMPLETED` → `segment_ok logs=1` → `segment_ok planks=4`；无 setblock/give/teleport/effect。**仅 natural log→planks 部分，不是完整自然生存链。**
- 本地已扩展 natural probe（未推、未真机）：采集 3 根自然 log（同/相邻自然树，候选遍历/stand 检查）→ 2x2 planks 12 → sticks/table（helper 修复）→ 放置工作台到相邻 air 地面（不用玩家脚下）→ USE_BLOCK→3x3 木镐 → 当前窗口重新 blocks.get 找自然 stone 并按距离+standable 选候选 → 选木镐 BREAK 石头/collect_items 拾取 11 cobble → 回工作台石镐 + 熔炉；成功输出 `mode=natural_complete`，若石不可达/不够则 `NATURAL_LIMITATION`（含 stoneFound/tried/broken/cobble）；不 setblock/give；11 cobble=石镐3+熔炉8。
- 仍限制：自然石需窗口内且可站立可达；若 `NO_PATH/GOAL_BLOCKED`/石不足如实 limitation；装备/铁/深层矿/Nether 未含；本地 commit 待 soak 结束后推。


## 自然世界随机 spawn 结论（限制/部分，不作为 CI 阻塞）
- seed=2 同 seed 两次真机：run `53236039085`（@dbaf2cd，art 18439703778）成功 natural log→planks（`mode=natural_partial`）；run `53237308727`（@7f70a46，art 18441057671）随机 spawn 变为 `(-37,73,6)`，20 候选 MOVE 全 `NO_PATH`（自然树在山地/树冠不可达；errors 非 reliability；outbound drop 0）。
- 结论：Minecraft 正常世界随机 spawn/地形/树冠使当前简单 MOVE 的 natural 从零链不稳定；**不再无限调窗口/seed**；保留 `mission_survival_natural` 作为可试用/限制模式，成功 partial run 与失败 limitation/seed 日志都如实记录；不把 natural 全链作为阻塞/CI 必过；不 setblock/give/teleport/effect；staged 全链是世界夹具（非从零）但有效，不冒充从零。
- 当前 natural 代码本地已扩到 3 log→planks12/sticks/table→放工作台→木镐→自然 stone 11→石镐+熔炉（未真机）；因随机 spawn 可达性不宣称完成；最终 full 三版本回归在临时 ref `mission/natural-test @7f70a46` 待结果。


## 60min soak 失败尝试（run 53235739811，未通过；修复待重跑）
- run `53235739811`（@dbaf2cd，26.3 job `164859205407`，artifact `18442927941`）FAILED：`tasks=807 success=791 failed=16 exceptions=0 input_not_released=0 state_inconsistencies=0 replans=161 expected_planA_failures=161 obs_requests=3872 obs_errors=0 elapsed_ms=3601585`；失败多为 mode1/2/3 `place_block=FAILED/MISMATCH expected cobblestone actual air`；server.log 2435 次 `Could not set the block`；iter787 `state=FAILED error=ACTION_FAILED actions=[]`。
- 根因嫌疑：fixture ack 由脚本写完命令后 sleep 0.2 立即写，不代表 server 执行完成；长稳后期 GC/tick 卡顿 >200ms 时 fixture `setblock air`/clear 与任务动作竞态。
- 修复（本地未真机）：脚本在 fixture 命令后追加 server 侧唯一屏障 `say MCAI_FIXTURE_DONE_<seq>`，等待 `server.log` 出现该标记后才写 `fixture.ack`（12s 超时则脚本失败不继续）；probe settle 700→200ms；`GEO_AUTONOMY_PROBE_SOAK_TASK_FAIL` 增加 fixtureSeq/lastErrorCode/errorMessage/currentAction/lastActionResult/player；需先短 soak（1200s）验证 0 failed 再 3600s 最终；失败 run/art 保留不删，60min 未通过不写 success。


## 60min soak（旧失败 run 53235739811/art 18442927941）RSS 时间序列分析（参考，不算通过）
- artifact 内 `rss-timeseries.tsv` 241 samples / 3600s（15s）。
- client RSS：起步 ~1,415,860 KB，前 ~450s 升至 ~1,810,804 KB，之后 1.78–1.83GB 平台，末 1,832,840 KB；后 1800s 从 1,780,528→1,832,840 KB（+52MB，约+3%，末段略有上升但非快速线性增长，需新 run 复核）；client threads 37→33 稳定。高 RSS 主要是 26.3 客户端 + 软渲染/JVM 堆基线；service RSS 79MB→290MB 后稳定 ~290MB，service threads 26→29–32。
- 该 run 因 fixture race 16 failures 失败，不当作 60min 通过证据；仅作为 RSS 基线和泄漏趋势参考；新 3600s run 需再次核对完整时间序列并如实写。


## 第二次 60min soak 失败（run 53242984512/art 18446085941，未通过；新假设待短 run 验证）
- run `53242984512`（@92bae44，26.3 job 164882369784，art 18446085941）FAILED：tasks=918 success=914 failed=4，replays184/obs_requests4408/obs_errors0/elapsed3604959；4 个连续失败 iter 843/846/847/848 为 place_block MISMATCH actual air（`MC_AI_AGENT_USE_BLOCK result=Fail[] target=-8,-60,-4 targetId=air selected=cobblestonex64`；`PLACE_DIAG` 为使用后日志：target air → canPlace=true/placement=null；成功时 target=cobblestone→canPlace=false/placement=cobblestone）。玩家位置 (-8.68,-5.68)/(-8.74,-5.78)/(-9.44,-5.67) 轻微漂移；fixture barrier 生效（无 timeout），outbound drop 0/reconnects 0。
- **假设（尚未验证，不写入成功/根因定论）**：superflat `spawn-animals=true` 会自然生成野生被动生物；`baseFixture` 原先只 kill item+cow，未清其它生物；长跑到 iter843 时野生生物走到 placement target (-8,-60,-4) 内，客户端 `BlockItem.canPlace`/`isUnobstructed` 检测 LivingEntity 碰撞 → `gameModeUseItemOn Fail[]`/placement=null，生物走开后恢复；第一轮 16 次亦呈簇状。
- 本地修复：`baseFixture` 改为 `kill @e[type=!minecraft:player]`（每轮清 item/cow/野生被动生物，之后再 summon 测试 cow；保留 spawn-animals=true 以免影响其它 Stage6/7/8 预期）；agent action_use 增加使用前 `MC_AI_AGENT_PLACE_DIAG_BEFORE`（target/targetId/player/item/canPlace/updatedCanPlace/placement + target 附近实体列表）；gen mapping 增 optional `blockitem.canPlace`。**待短 run 验证后再确认根因/是否 0 failed，不提前写 60min 成功**；旧两次失败（53235739811/art18442927941、53242984512/art18446085941）保留。


## 第三次 3600s soak 成功（@1300991，run 53251011054）
- run **53251011054**（ref `mission/natural-test @1300991`，`stage8_action=true, stage8_soak=true, stage8_soak_seconds=3600`）26.3 soak job **164908068304** success，artifact **18449441962**；1.21.1 e2e job 164908068045 同 run success（确认 `kill @e[type=!minecraft:player]` fixture 语法正常）。
- `SOAK_PERF tasks=916 success=916 failed=0 exceptions=0 input_not_released=0 state_inconsistencies=0 replans=183 expected_planA_failures=183 obs_requests=4396 obs_errors=0 elapsed_ms=3600985 phases=startup:31/31,warmup:30/30,stable:855/855 submit_avg13.63 p95 41 max47 feedback_avg54.73 completion_avg4694.72 max6519 service_rss_kb_start=88820 peak=297344 heap_peak=160790832 threads6→10 actionQueue0/history32/pending0/rid423/feedback9906 obsPendingMax1/Completed3488/Failed0/TimedOut0/Stale0/Rejected0 reconnects0 blockIdCache5 connected=true`；`GEO_AUTONOMY_PROBE_SOAK_OK`/`TASK_AUTONOMY_SOAK_OK`；`PLACE_DIAG_BEFORE ... nearby=[]` 正常；client/task 日志 grep `OUTBOUND_DROP`/`MC_AI_TASK_SERVICE_RESYNC`/`BLOCK_FLUSH_BACKLOG` 均 0。
- RSS 时间序列（artifact `rss-timeseries.tsv`，241 samples/3600s/15s）：client RSS 起步 1,439,796KB → 60s 1,586,784KB → 1.59GB 平台，末 1,591,028KB；后 1800s 1,589,144→1,591,028KB（**+1,884KB，约 +0.12%**，稳定），client threads 37→33。service RSS 84,348→297,216KB（peak 297,416），service threads 26→28–30。对比旧失败 run 1（client 1.78–1.83GB 平台、后30min +52MB/+3%；service 79→290MB），新 run 平台更低且末段几乎不涨；高 client RSS 为 26.3+软渲染/JVM 基线，无持续泄漏迹象。
- 前两次失败与本次对比：① 53235739811/art18442927941 tasks807 failed16（fixture ack race，92bae44 server barrier 修复）；② 53242984512/art18446085941 tasks918 failed4（连续 place Fail/actual air；假设=未清理野生被动生物阻挡 placement AABB，1300991 每轮 `kill @e[type=!minecraft:player]` + 使用前 `PLACE_DIAG_BEFORE`）；③ 本次 **916/916 failed=0**，`PLACE_DIAG_BEFORE nearby=[]` 正常，修复验证成功；旧两次失败 run/art 如实保留，不删除、不冒充成功。

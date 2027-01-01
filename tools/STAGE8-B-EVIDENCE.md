# Stage 8 B 侧真实客户端证据（自主任务执行闭环：观察 / 重规划 / 重连 / 重试保护）

基线：main `1f48a40`；B 分支 `stage8/client`；最终证据提交待定（`stage8/client` 指向含本文的 commit）。A 代码为 `stage8/autonomy`（a614607 + 后续 docs-only），与 B 通过临时集成分支合并验证。

## 1. 结果总览

| 阶段 | Run | Job | 结果 | Artifact |
|---|---|---|---|---|
| Stage8 1.21.1 首跑（integration a5bb38b=A a614607+B 2a4f0cc） | 53156842040 | stage8-autonomy-e2e (1.21.1) 164608262003 | success，16 scenarios/19 assertions + `TASK_AUTONOMY_E2E_OK` | 18408787965 |
| Stage8 full 三版本（integration a5bb38b） | 53157657017 | 1.21.1 164610827132 | success | 18407864382 |
| | | 26.3 164610827456 | success | 18407764503 |
| | | 26.4.1 164610827403 | success | 18409126585 |
| Stage8 30min soak 试跑①（探针统计 bug，失败记录保留） | 53157657017 | 164610827360 | failure（探针统计 bug，见 §4） | 18409039966 |
| Stage8 30min soak 试跑②（fixture 掉落物，失败记录保留） | 53161950431 | 164624298598 | failure（仅 5 obsErrors，运行时 402/402；见 §4） | 18412645748 |
| Stage8 最终 soak + 1.21.1 baseline | 53166521795 | 1.21.1 164638705069 / soak 164638704685 | **全部 success** | 18411694065 / 18413911487 |
| Stage7 1.21.1 回归 | 53158547366 | stage7-action-e2e (1.21.1) 164613605536 | success，17/17 + `TASK_ACTION_E2E_OK` | 18409401744 |
| Stage6 回归（Stage6 三版本+两轮 soak） | 53159073351 | 1.21.1 164615275430 / 26.3 164615275056 / 26.4.1 164615275316 / soak r1 164615275331 / soak r2 164615275280 | 全部 success（Stage7/8 skipped） | 18409476738 / 18408274645 / 18408953929 / 18410290173 / 18410066607 |

## 2. Stage8 真机 E2E 场景（probe 16 个 scenario 全 ok，覆盖 19 项断言；三版本全 ok）

1. `auth_required`：无 token HTTP 401 / UNAUTHORIZED。
2. `observation_tools_listed`：MCP `tools/list` 含 `state.get, inventory.get, entities.get, blocks.get` + task.*。
3. `state_get_values`：真实 player 坐标/session/worldToken/dimension/connected=true/fresh=true/ageMs>=0/observedAtMs>0/tick>0。
4. `inventory_get_values`：真实槽位 slot0 iron_pickaxe、slot1 cobblestone 64、slot2 milk_bucket 1、slot3 bucket 1、selectedSlot。
5. `entities_get_values`：entities 含 cow（entityId/type/坐标，alive=true）。
6. `blocks_get_values`：blocks 解码 `minecraft:stone`（break 目标）/`minecraft:air`（参考空位）/`minecraft:air`（place 前）/`minecraft:cobblestone`（参考）正确，fresh=true。
7. `observation_errors`：noToken=UNAUTHORIZED；blocks 窗口外/体积超大/entities radius 越界/timeoutMs 越界=INVALID_ARGUMENT。
8. `observation_parallel_with_task`：任务 RUNNING 时并行 state/inventory/blocks/entities 均成功，随后任务 CANCELLED。
9. `precondition_wrong_item_no_side_effect`：SELECT_SLOT0 后 USE_ITEM milk_bucket（错误手持）→ task FAILED/errorCode=PRECONDITION_FAILED、needReplan=true、use_item REJECTED/NOT_APPLICABLE、clientAccepted=false（expected milk_bucket / held iron_pickaxe）、观察 milk_bucket 1→1。
10. `precondition_wrong_block_no_side_effect`：SELECT_SLOT2 后 PLACE_BLOCK cobblestone（错误手持）→ FAILED/PRECONDITION_FAILED、place REJECTED/NOT_APPLICABLE、目标格 air→air、cobblestone 仍 64。
11. `planA_failure_and_observation`：Plan A 失败后通过观察 API 读取真实 inventory/blocks/entities：cobblestone=64、target=air、cow 存在。
12. `closed_loop_replan_verified_stop`：观察后 Plan B（SELECT_SLOT1/PLACE_BLOCK/USE_ITEM milk_bucket hold40/INTERACT_ENTITY cow）COMPLETED，select/place/use(1→0)/interact(gain milk_bucket 1) 全 VERIFIED；最终观察 place target=cobblestone==cobbleRef、milk_bucket=1；task.list.activeTaskId=null、无 currentAction（停止，无后续无关动作）。
13. `non_idempotent_retry_guard`：RETRY(maxAttempts2) BREAK_BLOCK obsidian timeoutMs=700 → task FAILED，errorCode/lastErrorCode=NON_IDEMPOTENT_RETRY，actions=[break_block=TIMEOUT/PENDING!"ACTION_TIMEOUT"]；真实观察 obsidian→obsidian；脚本 strict 统计 client log `MC_AI_AGENT_BREAK_STARTED pos=retryX,retryY,retryZ` == 1（只发出一个 action_break）。
14. `disconnect_auto_reconnect`：in-flight USE_ITEM 时脚本 kill client 并二次 launch 新 endpoint → 旧 task FAILED/CLIENT_DISCONNECTED、HTTP alive、state.get connected=true/fresh=true 且 session-1→session-2、new worldToken、service.metrics connected=true 且 reconnects=1、重连后 inventory/entities/blocks 观察成功、新任务 USE_ITEM VERIFIED、旧任务仍 FAILED 不自动恢复。
15. `real_dimension_changed_and_observations`：in-flight action 时切 nether → task 精确 FAILED/DIMENSION_CHANGED；新 state dimension=minecraft:the_nether、sessionId/worldToken 变化；nether blocks.get 平台 stone 非 air；新任务 SELECT_SLOT COMPLETED/VERIFIED；并发 race inventory.get 记录 OK（未强制 STALE，见已知限制）。
16. `pending_observation_race_recorded`：如实记录 race 结果（本次 OK）；确定性 STALE_OBSERVATION 由 A fake-bridge 测试覆盖。
17. `action_history_bounded`/主组合等价字段：actions 数组存在且有界（Stage8 closed-loop actions=7；Stage7 主组合 actions=9）；快照 error/lastActionResult/verification 字段由 A runtime 单测/真机验证。
18. 观察与前置/重试语义错误码：`PRECONDITION_FAILED`、`NON_IDEMPOTENT_RETRY`、`DIMENSION_CHANGED`、`CLIENT_DISCONNECTED` 顶层 errorCode/lastErrorCode 均按契约出现。
19. 三版本（1.21.1/26.3/26.4.1）均通过上述全部场景 + `TASK_AUTONOMY_E2E_OK`。

（注：probe 输出 16 个 `GEO_AUTONOMY_PROBE_SCENARIO ok=true` 行；下面 17/18/19 项是其中的字段/错误码断言，不是额外 scenario；详见 artifacts probe.out。）

## 3. Stage8 30min Soak（26.3 rendered combo）

- 最终 run **53166521795**（ref `stage8/client-e2e` @ `5e547ff` = A 64a6a2c + B 3513409）：
  - `stage8-autonomy-e2e (1.21.1)` job 164638705069 **success**，artifact 18411694065（16 scenarios/19 assertions 全 ok + TASK_AUTONOMY_E2E_OK）。
  - `stage8-autonomy-soak (26.3 20-30min)` job 164638704685 **success**，artifact **18413911487**，`GEO_AUTONOMY_PROBE_SOAK_OK` / `TASK_AUTONOMY_SOAK_OK`。
- `GEO_AUTONOMY_PROBE_SOAK_PERF`：
```
tasks=403 success=403 failed=0 exceptions=0 input_not_released=0 state_inconsistencies=0
replans=81 expected_planA_failures=81 obs_requests=1936 obs_errors=0
elapsed_ms=1803280
phases=startup:27/27,warmup:26/26,stable:350/350
submit_ms_avg=14.21 submit_ms_p95=41 submit_ms_max=44
feedback_ms_avg=55.70
completion_ms_avg=4619.25 completion_ms_max=6169
service_rss_kb_start=86316 service_rss_kb_peak=299456
service_heap_used_bytes_peak=159527704
service_threads_start=6 service_threads_peak=12
actionQueue_max=0 actionHistory_max=32 pending_max=0
requestIdCache_max=377 feedbackCount_max=4356
observationsPending_max=1 observationsCompleted_max=1526
observationsFailed_max=0 observationsTimedOut_max=0
observationsStale_max=0 observationsRejected_max=0
reconnects=0 blockIdCache_max=5 connected=true
```
- 严格时长 `elapsed_ms=1803280 >= 1800000`（>=30min；>=1200s 要求也满足），所有阶段失败 0（startup 27/27、warmup 26/26、stable 350/350）；81 次 intentional PlanA PRECONDITION_FAILED→观察→PlanB COMPLETED 全计 expected_planA_failures/replans，不计 failed；403 个 task 全部 COMPLETED/VERIFIED + 最终观察一致。
- 每 15s `service.metrics` 采样：RSS 86MB→峰值 299MB（startup 快涨，之后稳定段 298-299MB 平台，最后 100s ~0.15MB 波动）；heap used 峰值 159.5MB；service.metrics threads 6→12，proc NLWP 21→31；actionQueue=0、actionHistory 恒 32、pending=0、requestIdCache 峰值 377（随任务有界）、feedbackCount 4356、observationsCompleted 1526、observationsFailed/TimedOut/Stale/Rejected 全 0、observationsPending 峰值 1、reconnects=0、blockIdCache 5、connected=true。
- 每 60s `jcmd GC.heap_info`：初期/末期 heap total 253952K、末期 used 114598K、Metaspace used 8814K（startup 3.3MB→~8.8MB）；`alive_after_probe=yes`（service pid 3459，after RSS 299512KB/NLWP31）。
- 混合模式每 5 轮：观察-only、组合操作任务（SELECT/BREAK/PLACE/USE milk_bucket hold40/INTERACT cow）、导航+操作、PlanA 失败→观察→PlanB、空闲+观察；fixture 每轮清 item/cow、固定 hotbar、重置方块。

## 4. 历史失败记录（探针/fixture 问题，不当作成功证据）

- **试跑① run 53157657017 / job 164610827360 / artifact 18409039966**：`tasks=402 success=322 failed=80 ... obs_errors=6 elapsed_ms=1800997`。根因是 B 探针 soak 统计 bug：mode3（Plan A 失败→Plan B）Plan B 没有 break_block，但 `postObsOk` 仍要求 break_block VERIFIED，80 个已 COMPLETED 的 mode3 任务被误计 failed；另 `postObsOk` 对 mode!=3 有 `"FAILED".equals(state(done))` 错误兜底。运行时真实数据本身正常（402 任务执行，0 exception/input/state，obs failed/timeout/stale/rejected=0，elapsed 1800997ms）。修正：按模式要求 required actions、所有主任务必须 COMPLETED+VERIFIED+最终观察一致；移除 FAILED 兜底；PlanA 预期失败单独计 expected_planA_failures/replans；PlanA 观察 5×200ms 有界重试并记录子项。
- **试跑② run 53161950431 / job 164624298598 / artifact 18412645748**：`tasks=402 success=402 failed=0 exceptions=0 input_not_released=0 state_inconsistencies=0 replans=75 obs_errors=5 elapsed_ms=1806560 phases=startup:27/27,warmup:26/26,stable:349/349 ... service_rss_kb_start=84192 peak=298760 heap_used_peak=163153072 threads 6→9 ... observationsCompleted_max=1506 / Failed=0/TimedOut=0/Stale=0/Rejected=0 ...`。唯一失败是 5 个 PlanA `obsErrors`：日志 `cobble=65 target=air air=air cow=true state=FAILED errorCode=PRECONDITION_FAILED`。根因是 fixture 未清 break stone 掉落 cobblestone 物品实体，被玩家捡到导致 inventory 64→65；PlanA 本身前置拒绝、无副作用，不是 A 观察错误。修正：`baseFixture` 首行 `kill @e[type=minecraft:item]`；PlanA 前 `inventory.get` 记录 beforeCobble，PlanA 后要求 afterCobble==beforeCobble（失败日志输出 before/after），保留 target/cow/PRECONDITION 断言与有界重试。

## 5. Fixture / 时序经验（真实客户端）

- hotbar 必须用 `/item replace entity Tester hotbar.N with ...` 固定槽位；`milk_bucket` 最大堆叠 1，`/give 2` 会占两格把 bucket 挤到 slot4（Stage7 踩过）。
- 满饥饿度下 bread 不能作为消耗验证；用 `milk_bucket` + holdTicks=40（always edible；use 1→0，interact cow 0→1）。
- USE_ITEM 前 LOOK_AT 天空，避免准星命中 cow/方块导致开始不了使用。
- 动作后观察要等真实同步/有界重试（A `427066a` settle/retry；Stage8 PlanA 观察也有界重试）。
- in-flight 场景等待 `currentAction.clientAccepted=true` 再触发取消/维度/断开。
- 跨维度：先 effects（fire_resistance/slow_falling/resistance）→ tp nether y=120 → 1s 后 fill 平台 → 2s 后 `close_screen`（测试清理）重试；保证客户端不死/清残留界面；`close_screen` 不用于操作验收。
- `baseFixture` 清 cow/掉落物（kill item 首行）避免掉落物累积/被拾取影响 inventory 统计。
- 真实断开重连：脚本对同一 work/game 目录二次 launch（新 endpoint 文件、独立 client-reconnect log），服务自动重连；旧任务保持 FAILED/CLIENT_DISCONNECTED 不恢复。

## 6. 已知限制

- 真实 worldToken-only（`WORLD_CHANGED` 非维度）无法用 server stdin 单独触发；真实覆盖 `DIMENSION_CHANGED`，`WORLD_CHANGED`-only 仅由 A fake-bridge 单测覆盖。
- 跨会话 pending observation 的 `STALE_OBSERVATION` 在真机 race 中本次记录为 `OK`（未确定性触发），确定性覆盖由 A fake-bridge 测试提供；探针如实记录 race 结果不伪造 STALE。
- 断开重连复用同一 dedicated server/world 文件，但客户端重启产生新 session/worldToken；不验证跨进程服务重启恢复（不纳入 Stage8 范围）。
- Soak 为单轮 30min（~1800s、400+ task/observation 混合）；不是多小时泄漏测试；RSS 后期接近平台，但更长轮次未测。客户端 RSS 仅开始/结束采样，未每 15s 采样。
- Stage7 回归 `failure_wrong_item` 现在返回顶层 `PRECONDITION_FAILED` 且 action REJECTED/NOT_APPLICABLE/clientAccepted=false（不再是 ACTION_UNVERIFIED）；Stage7 probe 原断言（FAILED+errorCode 非空+action 非 COMPLETED/VERIFIED）已兼容，无需改探针。
- `service.metrics` 的 `tasks` 为有界任务历史计数（soak 中显示 32），探针另按实际提交计数（taskCount）；metrics 中 `observationsMaxPending` 为观察 pending 峰值（探针兼容读取）。
- `client.command` 仅 `/rpc` + `--allow-test-commands` 白名单 `open_inventory/close_screen`，Stage8 只用 close_screen 清理维度残留界面。

## 7. 命令/入口

- Stage8 probe：`GeoPathAutonomyProbe`（`mc-ai-geopath/src/main/java/io/mcai/geopath/`），只走 task service `/rpc` + `/mcp`；fixture 通过 `fixture.request/ack` 文件由 runner 转发 dedicated server stdin。
- 脚本：`tools/run_geopath_autonomy_probe.sh <launcher-bin> <agent-jar> <geopath-probe-bin> <mapping> <task-service-bin> <work-dir> [e2e|soak] [soak-seconds]`；env `MCAI_MC_VERSION`、`MCAI_JAVA`、`MCAI_LAUNCHER_ARGS`、`MCAI_AUTONOMY_MODE`、`MCAI_SOAK_SECONDS`（默认 1800）。
- 已注册 workflow `.github/workflows/task-service-e2e.yml` 新增 inputs：`stage8_action`（true 跳过 Stage6/7 并跑 Stage8 1.21.1 baseline）、`stage8_full`（26.3/26.4.1）、`stage8_soak`（26.3 20-30min）、`stage8_soak_seconds`（默认 1800）；jobs：`stage8-autonomy-e2e (1.21.1)`、`stage8-autonomy-e2e-versions (26.3/26.4.1)`、`stage8-autonomy-soak (26.3 20-30min)`。Stage6/7 jobs 与默认 push/PR 行为保留；job 级 if 不使用 matrix context。
- 直接 probe：`java -cp "$GEO_HOME/lib/*" io.mcai.geopath.GeoPathAutonomyProbe --api-endpoint <api-endpoint.json> --mode e2e|soak --fixture-request <file> --fixture-ack <file> --out-dir <dir> --service-pid <pid> [--soak-seconds N]`。
- 回归：
  - Stage7 1.21.1：同一 registered workflow `stage7_action=true, stage7_full=false, stage7_soak=false, stage8_action=false`。
  - Stage6：`stage7_action=false, stage8_action=false`（baseline/versions/soak 同 run，Stage7/8 skipped）。

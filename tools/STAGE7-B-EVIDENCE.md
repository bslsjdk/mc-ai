# Stage 7 B 侧真实客户端证据（操作任务运行时）

基线：`05d044b6`；B 分支 `stage7/action-client`；最终 Stage7 证据提交 `bfba175`（integration = A `427066a` + B `4a9403e`），PR/最终合并由 lead/A 完成。

## 1. 结果总览（run `53117016287`，ref `stage7/action-client-e2e` @ `bfba175`）

| Job | 版本 | 结果 | Artifact |
|---|---|---|---|
| `stage7-action-e2e (1.21.1)` (164483492195) | 1.21.1 | success，17/17 checks + `TASK_ACTION_E2E_OK` | 18391758580 |
| `stage7-action-e2e (26.3)` (164483492341) | 26.3 | success，17/17 + `TASK_ACTION_E2E_OK` | 18393210336 |
| `stage7-action-e2e (26.4.1)` (164483492307) | 26.4.1 | success，17/17 + `TASK_ACTION_E2E_OK` | 18392981186 |
| `stage7-action-soak (26.3 15min+)` (164483491993) | 26.3 | success，159/159 tasks + `TASK_ACTION_SOAK_OK` | 18392828717 |

独立 1.21.1 基线 run `53116685254` / job 164482460083 / artifact 18391494123 同样 17/17 + `TASK_ACTION_E2E_OK`。

## 2. 三版本真机 17 checks（每版本全 ok）

- `auth_required`：无 token HTTP 401 / UNAUTHORIZED。
- `main_combined_mcp`：外部 MCP `tools/call task.submit` 提交 SEQUENCE：
  `SELECT_SLOT0 → BREAK_BLOCK stone → WAIT4 → SELECT_SLOT1 → PLACE_BLOCK cobblestone(air 目标) → SELECT_SLOT2 → LOOK_AT sky → USE_ITEM milk_bucket(holdTicks40) → SELECT_SLOT3 → LOOK_AT0 → INTERACT_ENTITY cow(expect itemGain milk_bucket:1)`。
  结果 `COMPLETED`，`get_result.complete=true`，`actions=9`（<=32）：
  - break_block `COMPLETED/VERIFIED {"expectedBlock":"minecraft:air","actualBlock":"minecraft:air"}`
  - place_block `COMPLETED/VERIFIED {"expectedBlock":"minecraft:cobblestone","actualBlock":"minecraft:cobblestone"}`
  - use_item `COMPLETED/VERIFIED {"item":"minecraft:milk_bucket","before":1,"after":0}`
  - interact_entity `COMPLETED/VERIFIED {"gain_minecraft:milk_bucket":1}`
  - select_slot 各次均 `COMPLETED/VERIFIED expectedSelectedSlot==actualSelectedSlot`
- `action_history_bounded`：`actions` 数组存在且 <=32。
- `failure_break_air`：task FAILED，顶层 errorCode 非空，break_block REJECTED `TARGET_AIR`，非 VERIFIED。
- `failure_missing_entity`：entityId 999999 → task FAILED，`NOT_FOUND`。
- `failure_wrong_item`：SELECT_SLOT0 后 USE_ITEM diamond_sword → task FAILED `ACTION_UNVERIFIED`。
- `mismatch_place_occupied`：目标格已被 stone 占用时 PLACE_BLOCK 期望 cobblestone → `FAILED/MISMATCH {"expectedBlock":"minecraft:cobblestone","actualBlock":"minecraft:stone"}`，errorCode `ACTION_MISMATCH`。
- `pause_resume_move_action`：MOVE+SELECT+BREAK 期间 pause → PAUSED、drift=0.00、resume 后 COMPLETED 且 break VERIFIED。
- `inflight_action_pause_policy`：in-flight obsidian break 时 pause → 拒绝 `TASK_STATE_INVALID` 且任务保持 RUNNING；随后 cancel → CANCELLED。
- `cancel_inflight_break`：in-flight obsidian break → task.cancel → `CANCELLED`；break action `CANCELLED/PENDING!"ACTION_CANCELLED"`；客户端日志 `MC_AI_AGENT_CANCEL`。
- `after_cancel_new_task`：取消后新任务可 `COMPLETED`。
- `cancel_inflight_use_hold`：SELECT_SLOT2 + USE_ITEM milk_bucket holdTicks200 in-flight（等待 `currentAction.clientAccepted=true`）→ cancel → CANCELLED；use_item `CANCELLED/PENDING!"ACTION_CANCELLED"`。
- `action_timeout`：BREAK_BLOCK obsidian timeoutMs=700 → task FAILED，顶层 `errorCode=ACTION_TIMEOUT`、action `TIMEOUT/PENDING!"ACTION_TIMEOUT"`。
- `action_idempotency`：同 key 同 payload 返回原 taskId；同 key 不同 program → `IDEMPOTENCY_CONFLICT`。
- `real_dimension_changed`：in-flight action 时真实跨 nether（安全平台/effects/close_screen 清理）→ task FAILED，**顶层 `errorCode=DIMENSION_CHANGED`（精确，不是 WORLD_CHANGED）**；use_item `CANCELLED/NOT_APPLICABLE!"CANCELLED"`。
- `new_dimension_task`：跨维度后新会话提交 SELECT_SLOT 任务 `COMPLETED/VERIFIED`。
- `client_disconnect`：in-flight action 时停止客户端 → task FAILED `CLIENT_DISCONNECTED`，`service.metrics` 仍可查，旧任务 stable FAILED 无自动继续。
- 客户端日志检查：e2e 严格检查 `MC_AI_AGENT_CANCEL` 出现（1.21.1/26.3/26.4.1 均 4 行）。

## 3. 15min+ Soak（run `53117016287` / job 164483491993，26.3 rendered combo，930s 目标）

`GEO_ACTION_PROBE_SOAK_PERF`：
```
tasks=159 success=159 failed=0 exceptions=0 input_not_released=0 state_inconsistencies=0
elapsed_ms=934586
phases=startup:21/21,warmup:20/20,stable:118/118
submit_ms_avg=1.20 submit_ms_p95=3 submit_ms_max=20
feedback_ms_avg=42.82
completion_ms_avg=4558.81 completion_ms_max=5997
service_rss_kb_start=81004 service_rss_kb_peak=282288
service_heap_used_bytes_peak=167657184
service_threads_start=6 service_threads_peak=14
actionQueue_max=0 actionHistory_max=32 pending_max=0
requestIdCache_max=460 feedbackCount_max=2826
```
- 阶段：startup 0-120s 21/21，warmup 120-240s 20/20，stable 240s+ 118/118；strict `elapsed_ms=934586 >= 900000`。
- Soak 交替执行组合操作任务（SELECT/BREAK/PLACE/USE milk_bucket/INTERACT cow）与含 MOVE 导航的混合任务，每轮 fixture 重置 hotbar/方块/牛；每 15s 采 `service.metrics`，每 60s `jcmd GC.heap_info`。
- 服务 RSS：81004KB→峰值 282288KB（约 79→276MiB），JVM heap used 峰值 167657184B（约 160MiB）；jcmd 末期 heap total 253952KB、Metaspace ~8.3MB。RSS 在 startup 快速上涨后 stable 段趋于 ~281-282MB 平台（末 100s 仅 ~0.7MB 波动），未见持续线性增长。
- `service.metrics` threads 6→峰值14（JVM 内部线程计数）；proc NLWP 21→34；alive_after_probe=yes。
- 历史/缓存有界：actionHistory 恒 32、actionQueue=0、pending=0、requestIdCache 峰值 460（随任务有界）、feedbackCount 2826；无失败/异常/未释放输入/状态不一致。
- 客户端：26.3 rendered combo，client initial RSS ~1.41GB / 36 threads（client-metrics.txt）；服务与客户端均存活到 probe 结束。

## 4. 关键 fixture/探针经验（真实客户端坑）

1. **`milk_bucket` 最大堆叠 1**：`/give Tester milk_bucket 2` 会占两个槽位，把后续 `bucket` 挤到下一格，导致 SELECT_SLOT3 选到 milk_bucket、cow.interact 返回 PASS 不挤奶。改为 `/item replace entity Tester hotbar.0..3 with ...` 精确固定槽位（pickaxe/cobblestone 64/milk_bucket 1/bucket 1）。
2. 满饥饿度下 bread 不是 alwaysEdible，`startUseItem` 不会开始使用 → 不能作为消耗验证；用 milk_bucket（always edible）且 holdTicks=40（>32 tick 使用时长）。
3. USE_ITEM 前 LOOK_AT 天空避免准星命中牛/方块导致开始不了使用。
4. 操作验证需在 action_result 后等待/重试 inventory/entities 同步（A `427066a` 有界 settle/retry；interact cow 在真实服务器同步延迟下才稳定 VERIFIED）。
5. in-flight 场景等待 `currentAction.clientAccepted=true`（或 executionResult 非空）后再 pause/cancel/维度切换/断开，避免在 pre-inventory 阶段触发。
6. 跨维度专项需先 effects（fire_resistance/slow_falling/resistance）再 tp nether y=120，tp 1s 后 fill 平台，2s 后 `close_screen`（测试清理）重试；保证客户端不死/残留界面清除，新会话可控。
7. 维度事件可能同时改变 worldToken 与 dimension；A runtime 优先返回 `DIMENSION_CHANGED`，探针严格断言不接受 `WORLD_CHANGED` 替代。

## 5. 命令/入口

- 独立 workflow 文件 `.github/workflows/task-action-e2e.yml`（合并到默认分支后可用）；PR 阶段通过已注册 `.github/workflows/task-service-e2e.yml` 的 workflow_dispatch inputs 运行：
  - `stage7_action=true, stage7_full=false, stage7_soak=false`：仅 Stage7 1.21.1 baseline；
  - `stage7_full=true`：26.3/26.4.1；
  - `stage7_soak=true, stage7_soak_seconds=930`：15min+ soak；
  - `stage7_action=false`：Stage6 原有 jobs（回归）。
- 脚本：`tools/run_geopath_task_action_probe.sh <launcher> <agent-jar> <geopath-bin> <mapping> <task-service-bin> <work-dir> [e2e|soak] [soak-seconds]`。
- 探针：`java -cp "$GEO_HOME/lib/*" io.mcai.geopath.GeoPathActionProbe --api-endpoint <api-endpoint.json> --mode e2e|soak --fixture-request <file> --fixture-ack <file> --out-dir <dir> --service-pid <pid> [--soak-seconds N]`。
- 探针仅走任务服务 `/rpc` + `/mcp`；fixture 命令经 `fixture.request/ack` 由 runner 转 server stdin；`client.command` 仅维度残留界面清理，不用于操作验收。
- Agent 改动：`mc-ai-bridge-agent/.../BridgeHooks.java`（终态回执完整性/action_cancel）、`ActionReceipts.java` + `ActionReceiptsTest`（4/4 本地）。

## 6. 已知限制

- 真实 worldToken-only 变化（非维度）无法用 server stdin 单独触发；由真实维度专项 + A fake-bridge `WORLD_CHANGED` 测试覆盖。
- 维度跨 nether 真机只观察到 `DIMENSION_CHANGED`；`WORLD_CHANGED` 仅 fake-bridge/A 单测。
- Soak 为单轮 ~15.6min、159 任务；未做多小时泄漏验证；RSS 平台判断基于最后 100s 波动。
- client RSS/threads 在 soak 仅在开始/结束采样（client-metrics.txt），未像 service.metrics 每 15s 采样。
- 客户端进程按 launcher `started pid=` 采样；e2e disconnect 后 client 进程已退出。

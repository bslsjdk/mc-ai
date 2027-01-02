# Reference external client / benchmark（mission）

`tools/mission_reference_client.py` 是**独立外部客户端**：只用 Python 标准库 `urllib` 调用公开 loopback `/rpc` 与 `/mcp` HTTP，不 import 任何 mc-ai Java 类/内部包；读取 api-endpoint json（rpcUrl/mcpUrl/token）或由外部启动脚本提供。

## 用法
```bash
python3 tools/mission_reference_client.py --api-endpoint /path/api-endpoint.json \
  --scenario observe --out /tmp/mission-reference-log.jsonl
python3 tools/mission_reference_client.py --api-endpoint /path/api-endpoint.json \
  --scenario benchmark --task-file tools/mission_benchmarks/observe_smoke.json --out /tmp/bench.jsonl
```
- `observe`：`tools/list`（MCP）→ `capabilities.get` → `state.get` → `inventory.get` → `entities.get(radius=8)` → 玩家周围 ±1 `blocks.get` → `container.get`。
- `benchmark`：按 JSON steps 调用公开 RPC/MCP；支持 observe/submit/call；`repair` 在预期 `PRECONDITION_FAILED` 等失败时重新观察后提交修复程序，并把 `repair` 事件写入日志。样例 `tools/mission_benchmarks/observe_smoke.json`（只读观察，不改世界）。
- 日志 JSONL：`tool_call`（rpc/mcp、method、ok/error）、`observation`（工具+摘要）、`action`（taskId/finalState/errorCode）、`repair`（原因/重新观察）、`termination`（status/elapsedMs/stats）。stdout 输出最终 stats JSON。

## 模型无关与真实模型
- 当前脚本策略/JSON benchmark 是模型无关的；不读取任何模型凭据，不伪造模型输出。
- 真实模型适配器：`--model --goal "<目标>"` 使用 OpenAI-compatible `/chat/completions`（`MCAI_MODEL_BASE_URL` / `MCAI_MODEL_API_KEY` / `MCAI_MODEL_NAME` 从环境读取；不写死、不记录/不打印 key；`tool_calls` 只允许公开工具/RPC，记录 `model_call`/`tool_call`/`tool_result`/`observation`/`termination_reason` 日志，模型缺失凭据明确报错退出不伪造）。真实模型尚未运行（等用户/lead 提供凭据），无模型证据。
- 真机接入：`tools/run_geopath_autonomy_probe.sh` 在 task service ready 后、probe 前以独立 Python 进程运行 `--scenario observe`，输出 `reference-client.jsonl`/`.out` 并纳入 Stage8 autonomy 1.21.1/full/soak artifacts；终止非 OK 则脚本失败。

## 真实生存从零基准设计（待真机脚本/证据）
- 世界：正常生存、固定 seed/peaceful 或安全初始化，可用 `/kill @e[type=item]` 与平台清理等**环境**初始化，但**不得给玩家物品/经验/进度、不得 set 玩家位置以外作弊、不得预置终局物资**。
- 分段（每段可由 reference client 以公开接口提交任务+观察验证）：
  1. 空背包空手采 log（真实 BREAK_BLOCK + 掉落物实体观察/拾取，验证 inventory 得到 oak_log；不能用 give）。
  2. 玩家背包 2x2：open_inventory → MOVE_ITEM/CLICK_SLOT 将 log 放入 2x2 槽 → 观察 result 槽 planks → QUICK_MOVE 输出 → 验证 inventory oak_planks；接着 sticks/crafting_table（对照真实槽位索引；1.21.1/26.3/26.4.1 分别真机验证）。
  3. 放置 crafting_table → 打开 3x3 菜单 → 木镐（planks+sticks）→ QUICK_MOVE 输出 → 验证 inventory 木镐；采石（真实 BREAK_BLOCK 石头+拾取）→ 石镐。
  4. 熔炉：crafting_table 合成 furnace → 放置 → 打开菜单 → 放木炭/矿石 → 燃料 → 观察输出槽/取出；装备：MOVE_ITEM/EQUIP_ITEM 到 armor 槽并观察。
  5. 交付：inventory + blocks + state 校验子目标；外部 AI 可在失败（PRECONDITION_FAILED/NON_IDEMPOTENT_RETRY/STALE）后重新观察、重新规划（修复事件计数）；下界/末地/末影龙为可选挑战，未做不冒充完成。
- 当前状态：**仅提供了 reference client + observe benchmark 框架与上述设计；真实生存从零探针/benchmark 真机结果尚未跑出，未写已验证。** 旧 Stage8 fixture 的 give/setblock 场景不能冒充从零。


## 多步真实动作/失败修复/终止 benchmark（脚本策略）
- `tools/mission_benchmarks/action_replan.json`：观察 state/inventory → 真实提交 WAIT 任务(COMPLETED) → 提交 SELECT_SLOT 0 + USE_ITEM barrier（真实任务，前置校验 EXPECTED `FAILED/PRECONDITION_FAILED`，无副作用）→ 观察 inventory → `repair` 重新规划提交 SELECT_SLOT 0(COMPLETED) → 观察 + service.metrics 停止。只走公开 MCP/RPC；JSONL 记录 `repair`/`action`/`observation`/`termination`。
- `run_geopath_autonomy_probe.sh` 真机 job 在 observe 之后运行该 benchmark，输出 `reference-actions.jsonl/.out` 并纳入 artifacts；缺失 repair 事件或非 OK 则 job 失败。模型 adapter 仍未真实模型运行（等凭据），脚本策略与模型策略分开记录。
- 60min+ soak/周期 RSS：runner 在 probe 循环每 15s 采样 `client_rss_kb/client_threads/service_rss_kb/service_threads` 到 `rss-timeseries.tsv`（artifact）；可用 workflow `stage8_soak=true, stage8_soak_seconds=3600` 或 2×1800s 跑；真机长稳结果未出前不写已验证。


## 真机待跑/已就绪项（不预填结果）
- 标准 Stage8 1.21.1 default e2e（`stage8_action=true, full=false, soak=false`，不设 mission_survival）将运行 reference observe + `action_replan` benchmark（`reference-client.jsonl/.out`、`reference-actions.jsonl/.out`）与 15s `rss-timeseries.tsv`；当前 @ab6250/head 尚未有该 run 结果。
- 60min+ soak：`stage8-autonomy-soak` job timeout-minutes=120 足够 3600s（+setup）；dispatch `stage8_action=true, stage8_soak=true, stage8_soak_seconds=3600`（或两轮 1800）；artifacts 已含 `rss-timeseries.tsv` 与 reference benchmark 日志；真实结果待跑，不预填。
- 真实模型层仍未运行（等用户/lead 提供 endpoint/key）；不能算真实模型证据。


## 真机结果（已跑）
- **标准 Stage8 1.21.1 e2e**：run `53235258134`（@dbaf2cd，job 164857603247，artifact 18440500929）success：
  - observe `termination=OK observations=6 tool_calls=7 repairs=0 errors=0`
  - **action_replan benchmark** `termination=OK observations=5 tool_calls=19 repairs=1 errors=0`；JSONL 记录 `wrong_item_failure FAILED/PRECONDITION_FAILED` → `repair` → 重提 `COMPLETED`；只公开 MCP/RPC
  - `rss-timeseries.tsv` 格式正常（client_rss_kb/threads/service_rss_kb/threads，15s 采样）；capabilities 13 actions、attack/workbench/2x2 等 Stage8 场景全过
- 60min soak：lead 已 dispatch `stage8_action=true, stage8_full=false, stage8_soak=true, stage8_soak_seconds=3600`（26.3 soak job；artifact 将含 rss-timeseries.tsv）；**结果未出，不预填**。

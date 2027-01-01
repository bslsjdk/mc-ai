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
- 可选真实模型适配器**未启用**：`--model` 会明确报错退出（需要 lead 提供模型 endpoint/key 及选定模型适配器；不擅自读取 DSH 凭据）。真实模型闭环（模型选择工具→观察→规划→修复/停止）在具备外部模型条件后接入，并记录同样事件日志。

## 真实生存从零基准设计（待真机脚本/证据）
- 世界：正常生存、固定 seed/peaceful 或安全初始化，可用 `/kill @e[type=item]` 与平台清理等**环境**初始化，但**不得给玩家物品/经验/进度、不得 set 玩家位置以外作弊、不得预置终局物资**。
- 分段（每段可由 reference client 以公开接口提交任务+观察验证）：
  1. 空背包空手采 log（真实 BREAK_BLOCK + 掉落物实体观察/拾取，验证 inventory 得到 oak_log；不能用 give）。
  2. 玩家背包 2x2：open_inventory → MOVE_ITEM/CLICK_SLOT 将 log 放入 2x2 槽 → 观察 result 槽 planks → QUICK_MOVE 输出 → 验证 inventory oak_planks；接着 sticks/crafting_table（对照真实槽位索引；1.21.1/26.3/26.4.1 分别真机验证）。
  3. 放置 crafting_table → 打开 3x3 菜单 → 木镐（planks+sticks）→ QUICK_MOVE 输出 → 验证 inventory 木镐；采石（真实 BREAK_BLOCK 石头+拾取）→ 石镐。
  4. 熔炉：crafting_table 合成 furnace → 放置 → 打开菜单 → 放木炭/矿石 → 燃料 → 观察输出槽/取出；装备：MOVE_ITEM/EQUIP_ITEM 到 armor 槽并观察。
  5. 交付：inventory + blocks + state 校验子目标；外部 AI 可在失败（PRECONDITION_FAILED/NON_IDEMPOTENT_RETRY/STALE）后重新观察、重新规划（修复事件计数）；下界/末地/末影龙为可选挑战，未做不冒充完成。
- 当前状态：**仅提供了 reference client + observe benchmark 框架与上述设计；真实生存从零探针/benchmark 真机结果尚未跑出，未写已验证。** 旧 Stage8 fixture 的 give/setblock 场景不能冒充从零。

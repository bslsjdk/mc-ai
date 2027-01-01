# Stage 6 API 契约（Task Service）

协议版本：`1.0`。所有 JSON 字段为 camelCase。HTTP 仅绑定 `127.0.0.1` 随机端口。

## 1. 端点文件（`--api-endpoint`）
```json
{
  "protocolVersion": "1.0",
  "url": "http://127.0.0.1:PORT",
  "mcpUrl": "http://127.0.0.1:PORT/mcp",
  "rpcUrl": "http://127.0.0.1:PORT/rpc",
  "token": "<random 256-bit hex>",
  "serverInfo": {"name": "mc-ai-task-service", "version": "0.1.0"}
}
```
鉴权：`Authorization: Bearer <token>`；缺失/错误 → `UNAUTHORIZED`（MCP 用 JSON-RPC
error code -32001 / HTTP 401）。

## 2. `/rpc` 直接 JSON-RPC 风格
请求：`{"protocolVersion":"1.0","requestId":"req-1","method":"task.submit","params":{...}}`
响应成功：`{"protocolVersion":"1.0","requestId":"req-1","ok":true,"data":{...}}`
失败：`{"protocolVersion":"1.0","requestId":"req-1","ok":false,"error":{"code":"...","message":"...","detail":"..."}}`

示例：
```bash
TOKEN=$(python3 -c "import json;print(json.load(open('/tmp/api-endpoint.json'))['token'])")
curl -s -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"protocolVersion":"1.0","requestId":"r1","method":"task.submit","params":{"requestId":"req-1","idempotencyKey":"k1","priority":10,"program":{"root":{"type":"WAIT","ticks":20}}}}' \
  http://127.0.0.1:PORT/rpc
```

## 3. MCP `/mcp`（Streamable/JSON-RPC 2.0 JSON 响应）
- `initialize` → `{protocolVersion:"2025-06-18", capabilities:{tools:{}}, serverInfo:{name:"mc-ai-task-service",version:"0.1.0"}}`
- `ping` → `{}`
- `tools/list` → tools：`task.submit, task.get, task.list, task.pause, task.resume, task.modify, task.cancel, task.get_result`
- `tools/call` `{name, arguments}` → `{content:[{type:"text",text:"<json snapshot/result>"}], isError:false}`
MCP curl:
```bash
curl -s -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"task.get","arguments":{"taskId":"t-1"}}}' \
  http://127.0.0.1:PORT/mcp
```

## 4. 方法
- `task.submit` params：`requestId`（必填）, `idempotencyKey`（必填）, `clientId`（可选，默认当前唯一客户端）, `priority`（可选，默认 0）, `timeoutMs`（可选，默认 120000）, `stepTimeoutTicks`（可选）, `program`（必填，AST）或 `programVersion`（可选 client-side label）。
  返回 `TaskSnapshot`；排队时 `state=QUEUED`，获得控制权后 `RUNNING`。幂等：同 key+同 payload 返回原 snapshot；同 key 不同 payload → `IDEMPOTENCY_CONFLICT`。
- `task.get` params `{taskId}` → snapshot
- `task.list` params `{state?, clientId?, includeTerminal?}` → `{tasks:[snapshot...], queue:[taskId...]，total, activeTaskId}`
- `task.pause` `{taskId}` → snapshot（非 RUNNING → `TASK_STATE_INVALID`；立即释放输入）
- `task.resume` `{taskId}` → snapshot（非 PAUSED → `TASK_STATE_INVALID`）
- `task.modify` `{taskId, expectedVersion, program}` → snapshot（旧 version → `STALE_VERSION`; terminal → `TASK_ALREADY_TERMINAL`; 版本++，重启解释器；PAUSED 保持 PAUSED）
- `task.cancel` `{taskId}` → snapshot；重复 cancel 返回 CANCELLED（幂等）；其它终态 → `TASK_ALREADY_TERMINAL`
- `task.get_result` `{taskId}` → `{taskId,state,lastResult,error,failedStep,finishedAtMs}`；未终态返回当前快照+`TASK_STATE_INVALID`? 约定：非终态返回 `{state,...}` 且 `complete:false`（不伪成功）；终态 `complete:true`。

## 5. Snapshot
```json
{
  "protocolVersion":"1.0","taskId":"t-...","requestId":"req-1","idempotencyKey":"k1",
  "clientId":"client","sessionId":"session","worldToken":"world","dimension":"minecraft:overworld",
  "state":"RUNNING","programVersion":0,"feedbackSeq":7,
  "currentStep":"Move","currentStepPath":"Sequence[0]/Move",
  "progress":{"steps":3,"completed":1,"stepTicks":20,"stackDepth":2},
  "player":{"x":0.5,"y":-60.0,"z":0.5,"tick":123,"onGround":true,"controllable":true,"inWater":false,"flying":false},
  "createdAtMs":0,"updatedAtMs":0,"startedAtMs":0,"finishedAtMs":null,
  "lastResult":null,"error":null,"failedStep":null,
  "canContinue":true,"needReplan":false,"queuePosition":null
}
```
`currentStep/currentStepPath/progress` 来自 `GeoPathTaskSession.Progress`（B Stage6 接口：currentStep/currentStepPath/currentStepTicks/stepsCompleted/stackDepth；snapshot 中 progress.steps = progress.completed = stepsCompleted，stepTicks = max(currentStepTicks, manager stepTicks)，stackDepth = frame 数；queued 任务为 0）。
`feedbackSeq` 每次状态/进度/结果变化递增，客户端应忽略旧 `programVersion`/`feedbackSeq`。
状态：`CREATED/QUEUED/RUNNING/PAUSED/COMPLETED/FAILED/CANCELLED/TIMEOUT`。
错误对象：`{code,message,detail,step}`；`error.code` 同错误码表。
`canContinue` 仅在 RUNNING/PAUSED 为 true；终态 false。`needReplan` 在 PAUSED/MODIFY 后为 true（提示外部 Agent 可重规划；不影响自动继续）。

## 6. 程序 AST
顶层：`{"root": <Node>, "subroutines": {"name": <Node>}}`
Node：
```json
{"type":"SEQUENCE","steps":[<Node>...]}
{"type":"MOVE","mode":"WALK|SPRINT|SNEAK","target":{"type":"WORLD_POSITION","x":1.5,"y":-60,"z":2.5}}
{"type":"MOVE","mode":"WALK","target":{"type":"BLOCK_CENTER","x":1,"y":-60,"z":2}}
{"type":"WAIT","ticks":20}
{"type":"LOOK_AT","yaw":90,"pitch":0}
{"type":"LOOP","maxIterations":3,"until":{"type":"ITERATION_AT_LEAST","count":2},"body":<Node>}
{"type":"NESTED_LOOP","maxOuterIterations":2,"maxInnerIterations":2,"until":<Cond>,"body":<Node>}
{"type":"CONDITIONAL","condition":<Cond>,"then":<Node>,"else":<Node>}
{"type":"RETRY","maxAttempts":3,"body":<Node>}
{"type":"FALLBACK","alternatives":[<Node>,<Node>]}
{"type":"SUBROUTINE","name":"walk","params":{}}
{"type":"STOP"}
```
Condition：
```json
{"type":"ON_GROUND"}
{"type":"TICK_AT_LEAST","tick":100}
{"type":"BLOCK_AT","x":1,"y":-61,"z":2,"expected":"minecraft:grass_block"}
{"type":"DISTANCE_TO","x":5.5,"y":-60,"z":0.5,"maxDistance":2.0}
{"type":"POSITION_IN_REGION","minX":0,"minY":-61,"minZ":0,"maxX":5,"maxY":-59,"maxZ":5}
{"type":"AND","conditions":[...]}
{"type":"OR","conditions":[...]}
{"type":"NOT","condition":<Cond>}
{"type":"ITERATION_AT_LEAST","count":2}
{"type":"VARIABLE_EQUALS","name":"k","value":"v"}
{"type":"ENTITY_NEAR","entityId":123,"maxDistance":3.0}
{"type":"VELOCITY_BELOW","maxSpeed":0.1}
```
未实现类型 → `UNSUPPORTED_NODE`/`UNSUPPORTED_CONDITION`；超限/编译失败 → `PROGRAM_INVALID`（detail 含 errors）。AST 大小上限 512KB、节点 512、递归深度 64；GeoPath3D 编译额外应用 `caps.limits()`。

## 7. 错误码
`INVALID_ARGUMENT, NOT_FOUND, CONFLICT, STALE_VERSION, IDEMPOTENCY_CONFLICT,
TASK_STATE_INVALID, TASK_ALREADY_TERMINAL, EXECUTOR_ERROR, NOT_READY,
CLIENT_DISCONNECTED, SESSION_CHANGED, WORLD_CHANGED, DIMENSION_CHANGED,
TIMEOUT, UNSUPPORTED_NODE, UNSUPPORTED_CONDITION, PROGRAM_INVALID,
UNAUTHORIZED, INTERNAL_ERROR`。
- `needReplan`：终态 FAILED/TIMEOUT 为 true（真实失败可重规划）；COMPLETED/CANCELLED/PAUSED/RUNNING 与 modify 成功为 false。
- 会话绑定：clientId/sessionId/worldToken/dimension 必须非空，否则 submit `NOT_READY`；屏幕打开/不可控 submit `NOT_READY`；world/dimension 变化后旧任务 FAILED（WORLD_CHANGED/DIMENSION_CHANGED）并生成新 sessionId，新任务绑定新会话，不自动恢复旧任务。
- tick：仅每个真实 `player_state` 推进一次 session；非 player_state 消息只更新 world source；空闲只做 wall-clock 超时检查。
- `client.command`（仅 `--allow-test-commands` 且 token 鉴权，`/rpc` only，不进 MCP tools）：`{type:"close_screen"}` 经唯一 bridge 连接转发真实 agent 命令（仅维度切换场景清理残留加载界面）；未开启返回 `TASK_STATE_INVALID`。CI/test-only。手动接管检测不实现，无 `PLAYER_TAKEOVER` 错误码/事件；屏幕打开/不可控时 submit 仍返回 `NOT_READY`，真实 MOVE 走正常执行失败路径。
- MCP `tools/call` 业务错误返回 `{content:[{type:"text",text:"{\"code\":...}"}],isError:true}`；协议/未知方法仍 JSON-RPC error。

# 第一轮 · 外部 Agent 结构化工具接口方案（阶段 1）

- 状态：**接口草案 v1**（JSON Schema 草案，尚未实现）
- 定位：mc-ai 只接受结构化机器指令；自然语言理解与高层决策由外部 Agent 完成；不在 mc-ai 内置 LLM/Agent
- 传输：本地 MCP（stdio 与 streamable HTTP 二选一/都支持）+ 本地 HTTP JSON-RPC（`127.0.0.1`，token 认证）；不默认监听外部网络

## 1. 协议总则

- 协议版本：`protocolVersion = "1.0"`（与 Bridge 协议、GeoPath3D 协议各自独立版本号，互不混用）；请求/响应带版本，服务端校验 major，minor 取较小能力集。
- 所有请求带：`requestId`（UUID，客户端生成，响应原样返回）、可选 `taskId`、可选 `idempotencyKey`、可选 `deadlineMs`、可选 `clientId`。
- 响应统一结构：
  ```json
  {"protocolVersion":"1.0","requestId":"...","ok":true,"data":{...}}
  ```
  失败：
  ```json
  {"protocolVersion":"1.0","requestId":"...","ok":false,
   "error":{"code":"STALE_STATE","message":"world session changed","retryable":false,"details":{...}}}
  ```
- 错误码：`INVALID_ARGUMENT`、`NOT_FOUND`、`CONFLICT`、`PERMISSION_DENIED`、`NOT_READY`、`STALE_STATE`、`TIMEOUT`、`CANCELLED`、`UNSUPPORTED`、`PLANNING_FAILED`、`EXECUTION_FAILED`、`VERIFICATION_FAILED`、`INTERNAL_ERROR`、`RATE_LIMITED`。
- 幂等：写操作（启动/停止/安装/卸载/提交任务/修改任务）要求或接受 `idempotencyKey`；重复 key 返回首次结果，不重复执行。
- 超时：每个工具调用有服务端默认超时；长任务通过 `submit_task` 返回 `taskId` 后轮询/订阅状态，不阻塞单次调用。
- 并发：每个客户端会话同一时刻只允许一个"控制者"；同一角色的输入/动作/任务互斥，冲突返回 `CONFLICT`；只读查询可并发。
- 权限：每个工具声明所需权限（见 `PLUGIN_SYSTEM.md` 的权限模型），危险操作（启动/停止客户端、安装插件、执行系统操作、控制玩家）需要显式授权记录。
- 数据有效性：所有状态响应带 `{tick, worldToken, dimension, revision, reliable, ageTicks}`；调用方在 `reliable=false` 或 `ageTicks` 过大时应按 `STALE_STATE` 处理。

## 2. 工具清单（按任务书 §10）

### 2.1 启动器管理

| 工具 | 参数要点 | 返回 |
|---|---|---|
| `launcher.list_installed_versions` | — | 版本列表（id、路径、完整性） |
| `launcher.list_available_versions` | `type?` | 远端清单（id、类型、发布时间） |
| `launcher.install_version` | `version`, `profile?` | 任务/进度（下载、校验、安装） |
| `launcher.remove_version` | `version` | 结果（是否被占用） |
| `launcher.manage_java` | `action: list/install/select/remove`, `version?`, `path?` | Java 列表/结果 |
| `launcher.create_profile` | `{name, version, gameDir?, javaPath?, jvmArgs?, server?}` | profile |
| `launcher.start_client` | `{profile, mode: normal/headless, account?}` | `sessionId`, pid, 状态 |
| `launcher.stop_client` | `{sessionId, force?}` | 状态 |
| `launcher.get_runtime_status` | `{sessionId?}` | 进程/连接/世界/模式/健康 |
| `launcher.read_logs` | `{sessionId?, lines?, level?}` | 有界日志尾 |
| `launcher.connect_server` | `{sessionId, host, port}` | 结果（连接中/已连接/失败） |
| `launcher.disconnect_server` | `{sessionId}` | 结果 |
| `launcher.reconnect_server` | `{sessionId}` | 结果 |

### 2.2 游戏状态

`game.get_player_state`、`game.get_inventory`、`game.get_chunks`、`game.get_block`、`game.get_blocks`（有界区域）、`game.get_entities`、`game.get_dimension`、`game.get_position`、`game.get_data_validity`。

统一返回：数据 + 有效性字段；区块查询必须能返回 `LOADED/UPDATING/UNLOADED`；方块查询返回 `stateId`、碰撞盒（局部坐标，世界偏移由坐标给出）、表面属性（或 `unknown`）；实体返回位置/速度/包围盒/`motionQuality: KNOWN|UNKNOWN`/`observedTick`/`validToTick`。

### 2.3 导航与任务

| 工具 | 参数要点 |
|---|---|
| `task.submit` | `{program, clientId?, priority?}` → `{taskId, version}` |
| `task.get` | `{taskId}` → 状态/进度/当前步骤/重规划次数 |
| `task.get_path` | `{taskId}` → 当前计划（路径/动作/tick 轨迹/前置条件/有效期） |
| `task.pause` | `{taskId, expectedVersion?}` |
| `task.resume` | `{taskId, expectedVersion?}` |
| `task.modify` | `{taskId, expectedVersion, patch}`（只在步骤边界生效） |
| `task.cancel` | `{taskId}`（幂等；立即释放输入） |
| `task.get_result` | `{taskId}` → 完成/失败/取消 + 实际结果 + 验证证据 |
| `nav.move_to` | 高层便捷工具：目标规格 + 选项 → 内部转成任务 |

### 2.4 游戏操作

`game.move`（相对/绝对移动，结构化目标）、`game.sneak`、`game.sprint`、`game.jump`、`game.look_at`（yaw/pitch 或目标坐标/方块面）、`game.place_block`（目标坐标 + 面/边缘/角落 + 物品）、`game.break_block`（目标坐标）、`game.open_container`、`game.close_container`、`game.interact_entity`、`game.verify_action`。

- 所有操作返回 `accepted`（已进入客户端执行）与 `verified`（实际状态确认）分开；`verified` 需要真实状态证据（位置变化、方块变化、物品栏/容器变化、实体状态）。
- 交互距离、目标可达性、碰撞与站位检查由规划/执行前检查完成，失败返回明确错误码。

### 2.5 插件与资源

`plugin.list`、`plugin.get_capabilities`、`plugin.install`、`plugin.update`、`plugin.enable`、`plugin.disable`、`plugin.uninstall`、`plugin.get_errors`、`resources.install_pack`、`resources.uninstall_pack`、`resources.list_capabilities`。

## 3. 目标规格（导航/操作的统一坐标模型）

```json
{"kind":"WORLD_POSITION","x":0.5,"y":64.0,"z":0.5}
{"kind":"BLOCK_CENTER","block":[10,64,-3]}
{"kind":"BLOCK_CORNER","block":[10,64,-3],"corner":"min_y_min_x_min_z","offset":0.05}
{"kind":"BLOCK_EDGE","block":[10,64,-3],"edge":"north_top","offset":0.05}
{"kind":"BLOCK_FACE","block":[10,64,-3],"face":"up","offset":0.05}
{"kind":"SURFACE_POINT","block":[10,64,-3],"face":"up","u":0.5,"v":0.5,"offset":0.0}
{"kind":"RELATIVE_POSITION","dx":1.0,"dy":0.0,"dz":0.0,"reference":"player"}
{"kind":"ENTITY_POSITION","entityId":123,"safeDistance":2.0}
{"kind":"REGION","min":[0,60,0],"max":[10,70,10]}
{"kind":"CUSTOM_GEOMETRY","shape":"...","frame":"world"}
```

解析规则（脚底中心、玩家碰撞箱、站立空间、可达性、朝向）由 GeoPath3D 接口层定义并版本化；mc-ai 只做传输与 Minecraft 坐标转换。所有坐标单位：方块；方块单元 `[b, b+1)`。

## 4. 任务程序模型（结构化 AST，草案）

```json
{"kind":"SEQUENCE","steps":[
  {"kind":"MOVE_TO","target":{"kind":"BLOCK_CENTER","block":[10,64,5]},"mode":"WALK"},
  {"kind":"SNEAK","enabled":true},
  {"kind":"WAIT","ticks":20},
  {"kind":"LOOP","count":3,"steps":[{"kind":"MOVE_TO","target":{"kind":"RELATIVE_POSITION","dx":2,"dy":0,"dz":0}}]},
  {"kind":"CONDITIONAL","if":{"predicate":{"kind":"BLOCK_AT","pos":[10,64,7],"is":"minecraft:air"}},
   "then":[{"kind":"PLACE_BLOCK","item":"minecraft:cobblestone","target":{"kind":"BLOCK_FACE","block":[10,63,7],"face":"up"}}],
   "else":[{"kind":"BREAK_BLOCK","target":{"kind":"WORLD_POSITION","x":10,"y":64,"z":7}}]},
  {"kind":"RETRY","maxAttempts":3,"backoffTicks":10,"steps":[{"kind":"MOVE_TO","target":{"kind":"ENTITY_POSITION","entityId":123,"safeDistance":2.0}}]},
  {"kind":"FALLBACK","primary":[...],"fallback":[...]}
]}
```

- 支持：`SEQUENCE`、`LOOP`（`count` 或 `while` 谓词 + `maxIterations`）、`NESTED_LOOP`（嵌套 LOOP 表达）、`CONDITIONAL`、`WAIT`、`TASK`/`SUBTASK`（引用已定义任务）、`RETRY`、`FALLBACK`、`MOVE_TO`/`LOOK_AT`/`SNEAK`/`SPRINT`/`PLACE_BLOCK`/`BREAK_BLOCK`/`OPEN_CONTAINER`/`INTERACT_ENTITY` 等原语。
- `PAUSE`/`RESUME`/`CANCEL`/`MODIFY` 是任务生命周期操作，不是 AST 节点；`MODIFY` 通过 `task.modify` 替换/插入步骤，带 `expectedVersion` 乐观并发。
- 无限循环必须写 `maxIterations`（有界），运行时按迭代执行并检查取消；不允许无界递归。
- 任务状态：`CREATED → RUNNING ⇄ PAUSED → COMPLETED | FAILED | CANCELLED`；每次修改 `version++`；错误带步骤路径（如 `steps[2].then[0]`）。
- 谓词至少：`BLOCK_AT`、`PLAYER_POSITION_IN_REGION`、`ENTITY_NEARBY`、`HEALTH_AT_LEAST`、`INVENTORY_CONTAINS`、`TASK_STATUS`、`AND/OR/NOT`、`TIME_OF_DAY`（后续扩展）；谓词求值在本地 Tick/步骤边界完成，不每 Tick 调外部 Agent。

## 5. MCP 映射

- `tools/list` 返回上述工具的 JSON Schema（含输入/输出、权限、是否幂等、默认超时）。
- `tools/call` 调用同一套实现；长任务返回 `taskId`，用 `task.get`/`task.get_result` 查询，或提供 `task.wait`（服务端等待有界时间，超时返回当前状态）。
- 资源/提示词（prompts/resources）首版不实现；`server/discover` 可按 MCP 规范后续补充。
- HTTP 与 MCP 共用同一协议层和错误码；不维护两套语义。

## 6. 兼容与版本

- 工具名/字段只增不改语义；不兼容变更升 `protocolVersion` major；新增可选字段/工具升 minor。
- 启动时校验外部 Agent 的协议版本（MCP 协商或 `protocolVersion` 字段），不兼容明确报错。
- 工具目录可查询（`tools/list` / `mcai.describe`），Agent 不应硬编码未在目录中声明的工具。
- 本轮不实现；阶段 2 先提供启动器/状态查询最小工具集，阶段 4–6 逐步补全。

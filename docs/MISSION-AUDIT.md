# mc-ai 总任务基线审计（A）

基线：`mission/autonomy` 基于 `mc-ai` main `8d7d1b03623fc12dfe60d87ce765ad0270da6c74`（Stage 8 PR #161 合并）；GitHub 开放 PR 0（A 查询时）。本文件只记录经代码/证据核对的事实；后续每项修复后同步更新。

## 1. 观察能力矩阵

| 能力 | 状态 | 实现/证据 | 限制/缺口 |
|---|---|---|---|
| 玩家位置/速度/朝向/onGround/controllable/screen/尺寸/水中/熔岩/flying/fallFlying/fallFlyingTicks/swimming/passenger/sneaking/sprinting/eyeHeight/输入回显/worldToken/dimension/tick | 已完成（原始字段透传） | `BridgeHooks.sendPlayerState` 约2883-3000行；`ObservationBroker.stateGet` 返回最新 player_state + 顶层 session/fresh/ageMs/tick；Stage8 真机 run 53156842040/53157657017 | `state.get` 把 `player` 原样透传；缺结构化字段 schema/单位文档（需补 docs）；`fresh` 仅按 1000ms 时龄，无 `observedAtTick` 差 |
| 生命/最大生命/饥饿/saturation/氧气/状态效果/经验/游戏模式/blocking/sleeping | 部分（数据已在 player_state 里但无独立契约/状态语义文档；反射失败时字段缺失=未知） | `BridgeHooks.sendPlayerState` 约2935-2980行（health/maxHealth/foodLevel/saturation/airSupply/maxAirSupply/effects/experience*/gameMode/blocking/sleeping）；`state.get` 原样透传 | 缺字段时未区分“该版本不支持/暂不可观察/0”；无 `effects` 类型 schema 文档；无独立 `player.get` 便捷结构；需约定缺失语义并在 docs/测试覆盖 |
| 时间/天气/难度 | 部分（已加 additive 反射字段，待真机/mapping 验证） | `BridgeHooks` 新增可选反射：`level.getDayTime`→`timeOfDay`（ticks）、`level.getRainLevel`→`rainLevel`(0..1)、`level.getThunderLevel`→`thunderLevel`(0..1)、`level.getDifficulty`→`difficulty`（lowercase）；`tools/gen_agent_mapping.py` 增加可选 mapping key（版本缺方法则字段缺失=unknown，不伪造）；`state.get` 透传在 `player` 对象内 | 需 1.21.1/26.3/26.4.1 mapping 重新生成+真机验证字段存在/单位；1.21.1 真机 run 53202597575 已验证 `state_environment_values ok=true`（timeOfDay=402, rainLevel=0.0, thunderLevel=0.0, difficulty=peaceful）；修正 mapping 声明类 Level/LevelAccessor；26.3/26.4.1 full（run 53205816319 @9833b0a）rain/thunder/difficulty 已可读，但 26.x 已移除 Level.getDayTime/dayTime()（真实 26.3 jar 核实）；已实现 26.x 真实时间路径 `ClientLevel.clockManager()` + `WorldClocks.OVERWORLD` + `RegistryAccess.getOrThrow` + `ClientClockInstance.totalTicks()%24000`（`gen_agent_mapping.py` 生成 26.3 keys 已本地验证：level.clockManager/worldclocks/registry.getOrThrow/clockmanager.getInstance/clockinstance.totalTicks；1.21.1 仍 level.getDayTime=aa）；待 26.3/26.4.1 真机复验；缺省仍为 unknown |
| `inventory.get`（快捷栏/堆叠/选中槽/装备/offhand） | 部分 | `BridgeHooks.handleRequestInventory` ~1988-2020：slots `{slot,itemId,count}` + `addSlotComponents(entry,stack)`；selectedSlot；Stage8 真机 19 checks 通过 | 装备槽/offhand 是否在 slots 索引完整取决于 BridgeHooks 的 inventory 枚举（index 0..范围内含 armor/offhand? 需核对实现并补测试/文档）；组件 `components` 只含部分字段（`addSlotComponents`）；无物品数量总量摘要；响应 requestId 不匹配/超时由 ObservationBroker 处理 |
| `entities.get`（掉落物/实体状态） | 部分 | `EntitySampler` 返回 entities_snapshot `{entityId,type,x,y,z,vx,vy,vz,...}`（`EntitySampler.entityJson`）；radius 1..32；Stage8 真机 cow 观察通过 | 实体状态字段有限（是否含 item stack、health、velocity enough? 需核对 EntitySampler 完整字段）；无按类型过滤/分页；大半径有界但上限32格 |
| `blocks.get` | 已完成（有界+解码） | `ObservationBroker.blocksGet` 体积<=5445、玩家窗口 ±16/±2/±16；响应 `states`+`blockIds`+`blocks:[{x,y,z,blockId}]`；Stage8 真机 stone/air/cobblestone 通过 | 需在 `shape_entry` 覆盖不足时 `unknown#id`（不假装空气）；无增量/订阅；深层世界需按需多次小窗口；窗口外明确 INVALID_ARGUMENT |
| 容器/屏幕菜单观察 | 部分（已加 `container.get`，待真机） | BridgeHooks `request_container` ~2088-2112 返回 `container_snapshot {size,containerId,slots,enchantOptions?}`；`open_inventory`/`close_screen`/`click_menu_button`；player_state 有 `screen`/`controllable`；Stage5 `GeoPathOpsProbe`/`GeoPathPlaceProbe` 真机验证容器/配方等 | 已新增 `container.get`（mission/autonomy 首增量）：BridgeHooks 增加 `open` 字段，ObservationBroker/Endpoint 支持 `/rpc`+MCP，未打开 `open=false` 不伪造空容器；仍缺 screen 菜单类型结构化、真实客户端真机验证；`request_container` 需坐标/当前打开菜单（`request_container` 无坐标可能读当前 screen）；需新增观察工具 + 快照新鲜度/范围/不可观察语义（未打开 → NOT_READY/UNOBSERVABLE），并保证不把未打开当空容器；不新增 reader/线程 |
| 未知/过期/范围/新鲜度语义 | 部分 | `ObservationBroker` 已有 STALE_OBSERVATION / CLIENT_DISCONNECTED / OBSERVATION_TIMEOUT / OBSERVATION_FAILED / OBSERVATION_LIMIT / INVALID_ARGUMENT；state fresh/ageMs；blocks 窗口/体积；pending32/timeout 50..9000 | 缺 container/menu 与未知字段 `unknown` 语义；缺 state 字段级缺省/版本来源；缺观察快照 `source/version` 字段（可选）；需补 docs/测试；无持久化缓存（符合不无限缓存） |

## 2. 动作与任务能力矩阵

现有 Task AST/ActionRuntime（`ActionProgram`/`ActionRuntime`）仅五类动作：`SELECT_SLOT`、`BREAK_BLOCK`、`PLACE_BLOCK`、`USE_ITEM`、`INTERACT_ENTITY`，均已有前置/后置验证/取消/超时/非幂等重试保护（Stage7/8 真机 + 42 单测）。BridgeHooks 已实现但未接入 Task AST/ActionRuntime 的真实操作（按代码核实）：

| 能力 | Bridge 命令/实现位置 | Task Runtime 状态 | 真实证据 | 接入优先级 |
|---|---|---|---|---|
| 物品丢弃 | `action_drop`（BridgeHooks ~2461-2508，slot/fullStack/all；dropSlot 0..8） | 未实现 AST/ActionRuntime | Stage5 文档/探针有 action_drop 能力记录（需核 Stage5 probe 具体通过场景） | 高：背包整理/生存清空；验证世界 item 实体/库存减少 |
| 攻击实体 | `action_attack {entityId}`（BridgeHooks ~2342-2358，仅 invoke attack 立即 COMPLETED+stateDelta） | 未实现 | 旧能力表有 entity.attack；无真实后置验证（实体受伤/死亡需 entities/health 观察） | 中高：战斗链路；需真实验证（实体血/死亡/掉落，不能把 COMPLETED 当成功） |
| 物品移动/装备/快捷栏 | `inventory_move`/`move_item`/`inventory_equip`（~2646）；`select_slot`（~2439，已接入） | 部分（仅 SELECT_SLOT） | Stage5 OpsProbe 有 inventory/equip 真机步骤 | 高：装备/背包管理，VERIFY inventory snapshot 槽位变化 |
| 容器/工作台/熔炉/交易菜单点击 | `click_container_slot`（~2648）；`click_menu_button`；`close_screen`；`open_inventory`; `request_container`；`trade.select`（UnifiedControlClient/Stage5 probe；BridgeHooks能力快照 available `container`, `click_container_slot`, `click_menu_button`, `trade.select`, `anvil_rename`） | 未实现（无 CONTAINER_CLICK/OPEN/CRAFT/SMELT/TRADE AST） | Stage5 `GeoPathOpsProbe` 真机有 crafting/furnace/anvil/enchant/brewing/trade 等已通过（`docs/CLIENT-OPERATIONS-FIRST-BATCH.md`/`P1-CAPABILITY-GAPS.md`；能力快照 `crafting` 标 UNAVAILABLE 作为一等 operation，需用容器菜单步骤组合） | 高：制作/熔炼/容器/交易是生存主线；先加 CONTAINER_OPEN/CLICK_SLOT/MENU_BUTTON/CLOSE + 观察验证，CRAFT/SMELT 作为有验证的高层动作（不重复造引擎，映射真实 menu click） |
| 交易选单 | `trade.select`（Stage5 真机 Probe；需屏幕/trade 状态） | 未实现 | Stage5/Stage8 单测有 `GeoPathTaskSession`? 无 AST；真机 GeoPathOpsProbe villager trade 通过 | 中：INTERACT 实体→交易菜单→select；验证输出物品 |
| 使用/食物/药水/盾/鞘翅 | `action_use`/`action_use_hold`/`shield.block`/`elytra.fly`（BridgeHooks/UnifiedControlClient；Stage5-7 真机） | 部分：USE_ITEM 已接入（消耗验证）；shield/elytra 未接入 AST | Stage7 elytra/bed 真机；Stage5 golden_apple/brewing/shield 探针 | 中：生存防御/保命；优先 shield/elytra 作为可选动作，验证真实效果（非 ACK） |
| 游戏模式/重生/钓鱼/容器等 | `operation_request` game.mode/player.respawn；`fishing.state`；Stage5 probe | 未接入 Task AST（无需全部接入） | Stage5/6 真机 | 低：不作为生存主链路必须；复活/模式设置需权限/语义清楚，避免作弊冒充 |
| 制作/熔炼（高层） | 无独立 crafting/smelting agent command（capabilities `crafting` UNAVAILABLE）；需通过容器菜单 click 序列实现 | 未实现 | Stage5 OpsProbe crafting/furnace 已验证用容器菜单步骤可工作；需在 Task AST 有有界高层动作或组合节点+验证 | 高（在容器菜单动作后） |
| 前置/后置验证/取消/非幂等/输入释放 | ActionRuntime 已对五类动作实现；Stage8 有 precondition/non-idempotent | 新动作必须复用同一规则，不绕过 | Stage7/8 真机 + 42 单测 | 每个新动作必须补同类测试/fake 验证 |

## 3. 外部 AI / 基准能力矩阵

| 能力 | 状态 | 证据/位置 | 缺口 |
|---|---|---|---|
| MCP/RPC 公共接口 | 已完成（Stage6-8） | `TaskMcpEndpoint`：`/mcp`（8 task tools + 4 observation tools）、`/rpc`（task.*/state.get/inventory.get/entities.get/blocks.get/service.metrics/client.command test-only）；token/loopback | 缺 reference external client；缺 benchmark runner/多步脚本/评测记录；MCP 需外部客户端实测（当前真机 probe 是内部 Java 直连 HTTP） |
| 内部真机探针 | 已完成 | `GeoPathAutonomyProbe`/`run_geopath_autonomy_probe.sh`/Stage8 evidence；`GeoPathActionProbe`/`run_geopath_task_action_probe.sh`；Stage8 三版本 + 30min soak | 这些是内部 Java 探针（调用 /rpc+/mcp HTTP），不是“外部 AI/工具调用客户端”；缺模型无关 reference client + benchmark（observation/tool call/repair/termination 日志） |
| 真实模型运行 | 未验证/缺外部条件 | 仓库无模型端点/凭据；任务书要求模型无关 | 如需真实模型基准需 lead/用户提供模型 endpoint/key（或允许用本地兼容端点）；不能伪造模型输出；可先提供 reference client + 录制/脚本化多步 benchmark 与可选模型适配接口 |

### 基准/评测缺失
仓库目前无独立外部客户端仓库/工具：没有只走公开 `/rpc` 或 `/mcp`、不引用内部 Java 类的 reference client；没有可复现多步 benchmark（目标序列、观察调用、动作调用、失败修复、终止判定、日志/统计）；没有版本化 benchmark 结果文件。Stage8 的内部探针调用公开 HTTP 接口但仍属于内部 Java probe，不能替代外部 AI 基准。

## 4. 综合生存任务/长稳/版本

| 项 | 状态 | 证据 | 缺口/限制 |
|---|---|---|---|
| 真实生存模式综合任务 | 未实现 | Stage7/8 fixture 用 server 命令 `give`/`setblock`/`summon`/`effect` 构造场景（`run_geopath_task_action_probe.sh`/`run_geopath_autonomy_probe.sh`）；Stage8 Plan A/B 是单场景重规划 | 需要至少一个真实生存模式跨子目标任务（从空/基础背包开始，不用预置终局物资/作弊；可确定性种子/服务端初始环境，但玩家物品/进度需真实采集制作）；建议可控分段：采集木头→工作台→木镐→石镐→装备/食物/放置/容器使用→交付验证；下界/末地/末影龙为可选挑战/分段，若做不到如实说明 |
| 长稳与客户端 RSS 周期采样 | 部分 | Stage8 30min soak run 53166521795（403/403、0 errors、elapsed 1803280ms、RSS 86→299MB、heap peak159.5MB、threads6→12、observations completed1526、reconnects0）；client RSS 仅首尾 | 需要 >=60min 或 2×30min 多轮 soak；客户端 RSS/heap/threads 周期采样（probe metrics 已有 server/client 首尾，需周期样本）；监控积压/缓存/重连/失败一致；长稳结果待 B/lead 真机跑 |
| 版本能力矩阵 1.21.1/26.3/26.4.1 | 部分（Stage8 E2E 三版本已过） | Stage8 full run 53157657017 三版本 success；Stage8 soak 26.3；Stage6/7 回归三版本 success；文档 STAGE8-OBSERVATION-API/README 已记部分 | 需按最终能力矩阵列 supported/unsupported/unverified（新观察字段/新动作/26.3 主玩与 1.21.1/26.4.1 差异；反射可选字段缺失语义）；docs 有过时描述需修正（README/旧 STAGE 文档）；GeoPath3D pin 已升级 v0.6.0（SHA256 校验，能力矩阵 API；三版本真机回归待跑）；SWIM/CLIMB/载具仍 UNSUPPORTED，不声称支持 |
| GeoPath3D 协作 | 已固定 | mc-ai pin 已升 v0.6.0（`geopath3d-0.6.0.jar` SHA256 校验）；B 改为仅写 GeoPath3D | A 不改 GeoPath3D；如需要 SWIM/CLIMB/载具/新 API 先与 lead 约定版本化契约；现有 SWIM/CLIMB 未验证 |

## 5. 第一优先实现顺序（基于缺口与依赖）
1. **观察缺口（先低成本高收益）**：补 `state.get` 字段契约/缺失语义文档 + BridgeHooks 增加真实 timeOfDay/weather/difficulty（如版本可反射）并在 state.get 返回；新增 `container.get`（当前打开菜单/容器快照，未打开→NOT_READY/UNOBSERVABLE，字段 slots/containerId/size/enchantOptions，不把未知当空）及 `menu`/screen 可观察性；核对 inventory 装备/offhand/组件与 entities 字段并文档化；补 ObservationBroker/HTTP/fake-bridge 测试（有界/新鲜/范围/过期/容器未打开/超时）。
2. **生存动作扩充（复用 BridgeHooks 已有验证能力）**：优先 `DROP_ITEM`（验证 item 实体/库存减少）、`MOVE_ITEM/EQUIP`（验证槽位）、`ATTACK_ENTITY`（验证实体血量/死亡/掉落，不能把 attack COMPLETED 当成功）、`CONTAINER_OPEN/CLICK_SLOT/MENU_BUTTON/CLOSE`（验证容器/配方输出）；再高层 `CRAFT`/`SMELT`/`TRADE_SELECT`（映射真实菜单操作并验证输出，避免在服务内重建 planner）；每个节点接入 ActionProgram/ActionRuntime 前置/后置/取消/非幂等 + 单测 + fake-bridge + 真机探针；旧 AST/42 测试不退化。
3. **reference external client + 多步 benchmark**：独立于内部 Java 类，仅通过公开 `/rpc`/`/mcp` HTTP+token 执行；先提供模型无关、可复现脚本/日志（观察→计划→动作→验证→失败修复→终止），支持可选模型 endpoint（凭据缺失如实记录）；benchmark 场景覆盖简单观察/导航/采集/制作/放置/容器/实体交互/失败恢复/长任务；记录 tool call/observation/repair/termination 统计。
4. **真实生存综合任务**：在无预置终局物资/不作弊前提下的真实验生存跨子目标任务（可重复分段真实任务；禁止 give 物品冒充从零；确定性世界种子/安全环境初始化可接受但需文档明确）；结果/失败/重规划/停止证据。
5. **60min+ 长稳与客户端周期 RSS**：>=60min 或 2 轮 30min+；周期采集 client RSS/heap/threads 与 service metrics（observations/pending/history/reconnects/cache）；混合观察/组合动作/导航/失败重规划/取消；严格 elapsed 和一致性检查；失败尝试如实记录。
6. **版本能力矩阵与文档**：在 1.21.1/26.3/26.4.1（26.3 主）按真实证据更新 supported/unsupported/unverified、字段缺失/版本差异、限制；修正 README/旧文档过时描述；最终完整 CI/真实证据/PR 交 lead 核对。

## 6. 无法在 A 本仓库内立即验证/需外部条件
- 真实外部模型调用需要模型 endpoint/凭据（当前仓库/环境无）；可先交 reference client + 脚本化 benchmark 与模型适配接口，不伪造模型输出。
- 下界/末地/末影龙完整通关受模型能力/世界随机/时长影响；先交可重复真实生存分段任务，如未完整通关如实标注。
- GeoPath3D 新运动能力（SWIM/CLIMB/载具）需 B 在 GeoPath3D 实现/发布新版本并 pin 证据；A 不自行升级。
- 真实客户端三版本/长稳/最终 CI 由 lead 协调触发与核对；本审计先给基线，不以计划冒充实测。


## 7. 真机证据（mission，截至 aff2e56 前代码树）
- **三版本 full 全绿**：run `53214094907`（`mission/autonomy` @`ebb898a`）三 jobs success：1.21.1 art `18431900781`（timeOfDay=377/rain0/thunder0/peaceful）、26.3 art `18430689802`（timeOfDay=363）、26.4.1 art `18431970424`（timeOfDay=535）；三版本 `capabilities_get ok version=0.6.0 entries=17 swimRequestMode=false actions=5`（该次 probe 断言时 actions 仍为 5；后续 aff2e56 起 capabilities actions 更新为 11，待下一轮真机断言）、`container_get_open_closed ok`（closed open=false/size0→open open=true size46/containerId0→afterOpen=false）、Stage8 全部场景 `GEO_AUTONOMY_PROBE_OK/TASK_AUTONOMY_E2E_OK`。
- 已验证：26.x `timeOfDay` clock 路径、GeoPath3D v0.6.0 pin/capabilities.get、1.21.1 回归、container.get/env 字段。
- 尚未真机验证（仅本地单测/编译）：DROP_ITEM、OPEN_INVENTORY、CLOSE_SCREEN、CLICK_SLOT、MOVE_ITEM、EQUIP_ITEM、ATTACK_ENTITY、2x2 玩家背包合成/工作台/熔炉真实动作链、真实生存从零基准、reference client 真机运行、60min+ soak/客户端周期 RSS 采样；不得写已验证。

## 8. mission 证据更新
- 三版本 full run `53215146214`（@14893d4）三 jobs success：1.21.1 art 18431607254 timeOfDay=484、26.3 art 18431681403 timeOfDay=383、26.4.1 art 18430933517 timeOfDay=467；capabilities actions=11 真机断言通过。
- 新动作 1.21.1 真机通过：run `53216877368`（@63dd3c1，job 164798234830，artifact 18431842629）`mission_inventory_actions ok=true`（open/logSlot40/chestSlot42/move2x2=true/takePlanks=true/planks=8/equip=true/close=true/drop=true/bread2→1/itemEntitySeen=true）；2x2 玩家背包合成/QUICK_MOVE/装备/关闭/丢弃真实链路首次真机通过；26.3/26.4.1 同场景待跑。ATTACK_ENTITY/health 后置仅本地测试，待真机，未写已验证。

- **2x2/容器动作三版本真机全绿**：run `53217365783`（@63dd3c1）三 jobs success：1.21.1 art 18432319609、26.3 art 18432926296、26.4.1 art 18431454296；三版本 `mission_inventory_actions ok=true`（open/logSlot40/chestSlot42/move2x2/takePlanks/planks8/equip/close/drop bread2→1/itemEntitySeen）、capabilities actions=11、`GEO_AUTONOMY_PROBE_OK`；DROP/OPEN/CLOSE/CLICK/MOVE/EQUIP 真机三版本成立；ATTACK_ENTITY/health 及 reference client 真机 job 待跑，未写已验证。

## 9. ATTACK_ENTITY 1.21.1 真机证据
- run `53218050504`（@788b530，job 164801939609，artifact 18432926963）success：`mission_attack_entity ok=true cowBefore health=10.0/maxHealth=10.0 alive=true → cowHealthBefore=10.0 cowHealthAfter=9.0`；`mission_inventory_actions` 全 true；`GEO_AUTONOMY_PROBE_OK`。ATTACK health 后置 1.21.1 成立；26.3/26.4.1 ATTACK 待 full 回归；USE_BLOCK 仅本地单测 50/50，未真机；reference client 真机 observe 待 @b5fafcb+ run；真实模型未跑。

## 10. USE_BLOCK/3x3 与 reference observe 真机
- run `53219144824`（@f7d147e，job 164805397591，art 18432513320）1.21.1 success：`mission_use_block_3x3_pickaxe ok=true placeTable=COMPLETED useBlock=true menuCid=1 planksSlots=[10,11,12] sticksSlots=[13,14] craft3x3=true takePick=true close=true`；`mission_attack_entity ok=true cow health 10→9`；`mission_inventory_actions` 全 true。**夹具语义，非从零生存**。
- reference external client 真机 observe：run `53218394377`（@b5fafcb，job 164803028625，art 18432544420）：`termination=OK observations=6 tool_calls=7 repairs=0 errors=0`，公开 MCP `tools/call`（state/inventory/entities/blocks/container），未 import Java；run `53218723214`/art 18432273484 亦确认 observe。
- **full 三版本 run `53219457773`（@f7d147e）三 jobs 全 success**：1.21.1 art 18432719029、26.3 art 18433771088、26.4.1 job 164806381617 success（artifact 见 run 页）；三版本 ATTACK/3x3/2x2/capabilities 13/reference client observe 均通过（夹具语义，非从零生存）。
- survival 探针（staged 夹具 + natural 部分）新增见 docs/MISSION-SURVIVAL.md，均未真机，未写已验证。

- **staged survival 1.21.1 全链真机通过**：run `53226185279`（@92daf39，job 164828256991，artifact 18436471050）：logs/planks/sticks/crafting_table/wooden_pickaxe/stone/stone_pickaxe/furnace 全 segment_ok，termination OK；outbound drop 1（block_delta 突发）→ auto-resync 恢复有效；staged 夹具非从零生存，不冒充 DoD；natural 模式仅 log→planks 部分待真机；equip/iron/深层矿/Nether 未覆盖。

- full 三版本 run `53229660786`（@06721e1，窗口 ±12/±6/±12）1.21.1/26.3/26.4.1 全 success（窗口全局无回归）；随后窗口调整到 ±8/±12/±8，需重跑 full 回归。

- **reference observe + action_replan 真机通过**：run `53235258134`（@dbaf2cd，job 164857603247，artifact 18440500929）1.21.1：observe termination OK（observations=6/tool_calls=7）；action_replan termination OK（observations=5/tool_calls=19/**repairs=1**/errors=0），真实 FAILED/PRECONDITION_FAILED → repair → COMPLETED；只公开 MCP/RPC。60min soak 3600s 已由 lead dispatch（结果未出）。

- **natural seed=2 log→planks 真机通过（部分）**：run `53236039085`（ref mission/natural-test @dbaf2cd，job 164860183120，art 18439703778）：termination OK mode=natural_partial observations=4 tool_calls=57 repairs=0 errors=0；自然 log 采 1→planks 4；无 setblock/give/teleport/effect；仅部分，非完整自然链。本地 natural 探针已扩到 3 logs→2x2/sticks/table→工作台→木镐→自然 stone 11→石镐/熔炉（未真机，local commit pending soak）。

- **natural 随机 spawn 限制结论**：seed=2 run 53236039085 成功 natural log→planks（partial）；同 seed run 53237308727（@7f70a46，art 18441057671）随机 spawn (-37,73,6) 20 候选全 NO_PATH，outbound drop 0、非 reliability；自然世界从零不作为阻塞/CI 必过，保留为限制/部分模式，成功/失败日志都记录，不用 console/give 冒充；staged 全链是世界夹具。
- 本地最终验证：Java `io.mcai.task` **50/50**（bdeb310 起无 Java 语义改动）、agent 边界扫描 0 命中、Python/bash 语法通过；最终 full 三版本回归在临时 ref @7f70a46 待结果；60min soak run 53235739811 待结果，不预填。

- **final-window 三版本回归通过**：临时 ref `mission/natural-test @7f70a46`，run `53237851002`，1.21.1/26.3/26.4.1 三 jobs 全 success（窗口 ±8/±12/±8、flush 限流、13 actions、observations、reference observe+action_replan、2x2/3x3/ATTACK 全过）。
- **Stage7 1.21.1 回归**：run `53238529413` / job `164868121183` success。
- **Stage6 回归**：run `53238788719` 全 5 jobs success（1.21.1 job 164868950689、26.3、26.4.1 job 164868950961、soak r1 164868950913、soak r2；Stage7/8 skipped）。
- 60min soak run `53235739811`（26.3 job 164859205407）仍 in_progress；结果/指标待补，不预填。

- **60min soak 最终通过 + 失败尝试保留**：① 53235739811/art18442927941 tasks807 success791 failed16（fixture ack race 嫌疑，92bae44 server barrier 修复）；② 53242984512/art18446085941 tasks918 success914 failed4（连续 place Fail/actual air；假设=野生被动生物阻挡 placement AABB，1300991 每轮 `kill @e[type=!minecraft:player]` + `PLACE_DIAG_BEFORE` 修复后验证）；③ **53251011054 @1300991/26.3 job164908068304/art18449441962 SUCCESS：tasks916 success916 failed0、elapsed 3600985ms、reconnects0、无 OUTBOUND_DROP/RESYNC/BACKLOG、PLACE_DIAG_BEFORE nearby=[]、PLACE 正常**；1.21.1 e2e job164908068045 success。RSS：client 1.44→1.59GB 平台（后30min +1.9MB/+0.12%）、service 84→297MB（peak297,416）、threads client 37→33/service 26→30；旧失败 run 1.78–1.83GB 参考；高 client RSS 为 26.3+软渲染/JVM 基线。两次旧失败 run/art 如实保留。
- **最终回归与证据汇总**：final-window full 三版本 53237851002（临时 ref @7f70a46）三 jobs success；Stage7 1.21.1 53238529413/job164868121183 success；Stage6 53238788719 五 jobs success（1.21.1 164868950689、26.4.1 164868950961、soak r1 164868950913/r2；Stage7/8 skipped）；reference observe 53218394377、action_replan 53235258134；natural partial 53236039085（seed2）+ 失败 53237308727；本地 Java task 50/50（bdeb310 起语义未变）；真实模型未运行（等凭据）。

- **最终 head `041a24c9f101b08a719c298bd5d567189e3aafb1` 的 Stage8 full / Java CI 首轮状态（如实，未写 CI 全绿）**：
  - full Stage8 run `53257565158`（@041a24c）：26.3 / 26.4.1 success；1.21.1 首 attempt 因 `netherObsOk=false` flake（server.log `Can't keep up! Running 3353ms or 67 ticks behind`，Nether fill 实际 `06:04:34` 才执行，probe 固定 sleep 3.2s 查询早于 fill）；单 job rerun `164930965485` attempt2 success，run 预期 success（2 attempts）；不改代码。
  - Java CI attempt3 run `53257495219`（@041a24c）：进行中/部分完成；3 个既有 `geopath-place-probe`（1.21.1/26.3/26.4.1 job 164930754565/097/450）失败在 `GEO_OPS_PROBE_FAILED chestplate slot not found: -1`：`GEO_OPS_PROBE_EQUIP_READY` 后 runner 立即 `give Tester minecraft:diamond_chestplate 1`（tools/run_geopath_place_probe.sh 168-172），高并发 44 jobs 下 server 执行 give 延迟，probe 立即读 inventory 未及；place/ops 其它步骤 ok，不是 Java 代码/最终动作回归；等单 job rerun；若仍失败再考虑脚本等待 give/服务端屏障（需新 head/重跑 CI，先不）。
  - 当前不能写 Java CI 全绿；PR/合并由 lead 在 CI/rerun 结果后执行。

- **Java CI attempt3/4 place/ops-probe harness 失败与修复（新 head）**：attempt3 run 53257495219 与 attempt4 rerun 中 8 个 job 均失败 `GEO_OPS_PROBE_FAILED chestplate slot not found: -1`（geopath-place-probe 3 版本、geopath-optin-probe 3 版本、resource-jvm-combo-versions 2 版本）。根因：`GeoPathOpsProbe` equip 段直接 `request_container` 读容器快照，但按现有语义未打开屏幕时 `container_snapshot open=false size=0 slots=[]`（container.get 语义）→ `findContainerSlot` 恒 -1；不是产品动作/Runtime bug（place/select/break/drop/use/pickup 均 ok）。修复（仅 probe 工具类+harness 脚本，不改产品运行时）：equip 前发送 `open_inventory` 并 drain，有界等待容器 `open=true` 且 chestplate slot 出现，再 `move_item` 到 slot 6，验证后 `close_screen`；错误日志追加 `containerOpen/size`；`run_geopath_place_probe.sh` 在 equip 的 give/summon 后追加 server-side `say MCAI_OPS_EQUIP_DONE_<n>` 屏障等 server.log 出现再让 probe 继续（最多 15s）。本地 `bash -n`、geopath 编译通过；旧 attempt3/4 失败保留不删；新 head 需重跑完整 Java CI + 最终 Stage8。

- **c3cbf93 CI 的第二个 ops-probe harness 缺口与修复（新 head）**：Java CI run 53264928738 中 place-probe 1.21.1/26.4.1 job 164952470968/989 在 `GEO_OPS_PROBE_FARM_READY` 失败 `GEO_OPS_PROBE_FAILED diamond_hoe missing from hotbar`：`GeoPathOpsProbe.awaitHotbarItem()` 直接 `requestContainer` 轮询 hotbar 36..44/main 9..35，但未先打开 inventory 屏幕；closed snapshot 为 open=false,size=0,slots=[] 恒拿不到 hotbar；equip 修复后 close_screen 暴露该旧缺口（farm hoe/seeds/bone_meal 及多个 awaitHotbarItem 调用受影响）。同时审计发现 opt-in elytra 段也直接 requestContainer；一并修：
  - `awaitHotbarItem`：先 `open_inventory`+drain，轮询 `open=true` 且 item 在 hotbar 36..44/main 9..35（必要时 move_item 到空 hotbar），所有返回路径前 `close_screen`+drain，确保后续 useBlock(till/plant/bone_meal) 无屏幕状态执行。
  - elytra equip：先 open_inventory+等 open=true 且 elytra slot，再 move_item→6 验证，close_screen；失败日志带 containerOpen/size。
  - 审计其余 requestContainer 调用：craft/furnace/enchant/anvil/grindstone/stonecutter/loom/smithing/cartography/beacon/brewing 均在 openBlockScreen 后；equip 已修；其余 await 用 inventory.get，不依赖容器屏幕。产品运行时/ActionRuntime 未改、断言未放宽。
  - 本地验证：geopath 全模块编译 OK、bash -n OK；旧 c3cbf93 run 53264928738/53264928745 已由 lead cancelled，失败保留；新 head 需重跑完整 Java CI/最终 Stage8。

# mc-ai Mission 能力/版本矩阵（截至本地 commit，soak 结果占位）

## 版本矩阵（Minecraft Java 1.21.1 / 26.3 / 26.4.1）
| 能力 | 1.21.1 | 26.3 | 26.4.1 | 证据/限制 |
|---|---|---|---|---|
| 观察 5 tools（state/inventory/entities/blocks/container，/rpc+MCP） | SUPPORTED | SUPPORTED | SUPPORTED | Stage8 run 53219457773/53229660786/53235258134；container.get 1.21.1 53203524689、三版本 53217365783；blocks.get 解码 `blocks/blockIds` |
| 窗口/体积 | ±8x/±12y/±8z，17×25×17=7225（agent BlockSampler 8192） | 同左 | 同左 | 代码 `TaskServiceMain/ObservationBroker`；±12/±6 真机全绿 53229660786；±8/±12 需最终 full 回归 |
| 环境字段（timeOfDay/rain/thunder/difficulty） | SUPPORTED | SUPPORTED | SUPPORTED | 1.21.1 Level.getDayTime/Level.getRain/Thunder/Difficulty；26.x clockManager+WorldClocks.OVERWORLD+RegistryAccess.getOrThrow(ResourceKey)；run 53214094907（377/363/535）；缺省=unknown |
| 动作 13（select_slot/break/place/use/interact/drop/open_inventory/close_screen/click_slot/move_item/equip_item/attack_entity/use_block） | SUPPORTED（真机） | SUPPORTED（真机） | SUPPORTED（真机） | 1.21.1：DROP/OPEN/CLOSE/CLICK/MOVE/EQUIP run 53216877368；USE_BLOCK/3x3 木镐 53219144824；ATTACK health 10→9 53218050504。三版本：2x2/容器 53217365783；ATTACK/3x3/capabilities 13/reference full 53219457773。注意 3x3/2x2 夹具语义 |
| containers/2x2/3x3 动作闭环 | SUPPORTED | SUPPORTED | SUPPORTED | scene `mission_inventory_actions`/`mission_use_block_3x3_pickaxe`（staged夹具）；真实从零自然链见限制 |
| GeoPath3D 能力/导航 | SUPPORTED WALK/SPRINT/SNEAK + steps/jump/fall；SWIM/CLIMB/载具 UNSUPPORTED | 同左 | 同左 | pin v0.6.0 SHA256；`capabilities.get` 三版本 0.6.0/17 entries/SWIM requestMode false；真实复杂地形（密林/悬崖/树冠）可达性仍受 GeoPath 判定 NO_PATH/UNREACHABLE |
| outbound/可靠流 | 限制：queue 1024；突发 block_delta 曾 drop 1（staged）/629（natural）；修 flush 128 deltas/64 chunk events per tick（自然 53233788696 无 drop，BLOCK_FLUSH_BACKLOG 1803/642/1142）；auto-resync 真机有效 53226185279；极端突发仍可能 unreliable→resync | 同左 | 同左 | 不盲目加容量；fake-bridge auto-resync 回归在 TaskServiceObservationReconnectFakeBridgeTest |
| staged survival 分段（世界夹具，非从零） | SUPPORTED | 待 full 回归 | 待 full 回归 | 1.21.1 run 53226185279/art 18436471050：logs→planks→sticks→table→放/use→木镐→stone→石镐→furnace 全 segment_ok；等三版本回归 |
| natural 自然世界从零 | 限制/部分（不作为CI阻塞） | 未验证 | 未验证 | seed 2 同 seed 两次：53236039085 成功 log→planks（natural_partial）；53237308727 随机 spawn (-37,73,6) 20 候选全 NO_PATH（地形/树冠，非 reliability，drop 0）；seed 424242/12345/42/2024/0 均 limitation/NO_PATH；本地代码已扩 3log→...→石镐/熔炉但未真机；随机 spawn 不稳定，如实保留限制，不 setblock/give/teleport/effect；staged 夹具不冒充从零 |
| reference external client | SUPPORTED（observe + action_replan） | 待真机（full job 可跑；26.x e2e 曾在 53219457773 跑 observe） | 待真机 | 独立 Python stdlib 仅 /rpc+/mcp；observe 53218394377 + action_replan 53235258134（obs5/calls19/repairs1/errors0，PRECONDITION_FAILED→repair→COMPLETED；只公开接口） |
| OpenAI-compatible model adapter | IMPLEMENTED，未真实模型运行 | 未运行 | 未运行 | `--model --goal`，env `MCAI_MODEL_BASE_URL/MCAI_MODEL_API_KEY/MCAI_MODEL_NAME`，不记录/打印 key；缺凭据报错退出；等用户凭据，不能算模型层证据 |
| 60min+ 混合长稳 + 15s RSS 时间序列 | SUPPORTED（26.3 soak run 53251011054 @1300991/job164908068304/art18449441962：tasks916 success916 failed0，elapsed 3600985ms，reconnects0，无 OUTBOUND_DROP/RESYNC/BACKLOG；1.21.1 e2e job164908068045 success） | SUPPORTED（同 26.3 soak；1.21.1/26.4.1 未单独 soak） | 未跑 | 旧两次失败保留：53235739811/art18442927941（16/807 fixture ack race 修前）、53242984512/art18446085941（4/918 假设野生物阻挡，1300991 每轮清所有非玩家实体+PLACE_DIAG_BEFORE 后 916/916）；RSS 新 run client 1.44→1.59GB 平台（后30min +1.9MB/+0.12%），threads 37→33；service 84→297MB（peak297,416），threads 26→30；旧失败 run client 1.78–1.83GB 平台（后30min +52MB/+3%）；高 client RSS 为 26.3+软渲染/JVM 基线，无持续泄漏迹象 |旧 RSS：client 1.42→1.81GB 预热后 1.78–1.83GB 平台（末 1.83GB；后1800s +52MB/+3%），service 79→290MB；高 client RSS 为软渲染/JVM 基线；不预填成功 |

## 已知限制/风险
- staged survival 是世界夹具（console floor/log/stone），不是从零自然生存；自然 spawn 随机/树冠/地形可达性使简单 MOVE 常 NO_PATH；后续可换 seed 2/999 或做探索/动态窗口；不 setblock/give/teleport/effect。
- outbound queue 1024 + flush 限流仍属于有界流；极端突发会触发 auto-resync；需 soak 观察 drop/backlog 频率。
- 26.x 环境/容器/菜单/攻击后置依赖反射 mapping；缺 mapping 字段缺失=unknown（不伪造）。
- 真实模型层未运行；不能把脚本 benchmark 当模型证据。
- 现有 Stage8/Stage7 旧证据保留；PR #162 最终完整 CI/三版本回归/合并由 lead 验收。

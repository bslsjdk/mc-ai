# P1 下一批计划（P2 协议 + 26.x 真机 CI 需求）

## 1. 立即（PR #141 合并后）
- 新增 26.3/26.4.1 `geopath-entity-probe` job：B 已让 `run_geopath_entity_probe.sh` 支持 `MCAI_MC_VERSION=26.3/26.4.1` + `MCAI_LAUNCHER_ARGS`（26.x 用 `--rendered` 或按现有 job 配置），验证 `action_attack(entityId)` 的 `GEO_ENTITY_PROBE_ARRIVED/OK`；通过后把 `entity.attack` 加 26.3/26.4.1 AVAILABLE。
- boat opt-in place job：`MCAI_OPS_BOAT=1` 跑 26.3/26.4.1（甚至 1.21.1）place（peaceful + 清 slime），收集 `BOAT_NEAR`/`BOAT_USE_RESULT`/`BOAT_PLACED`；默认仍 `BOAT_SKIPPED`，未过不标 capability。
- minecart power opt-in place job：`MCAI_OPS_MINECART_POWER=1` 跑 26.3/26.4.1 place（3 格轨道/lever/redstone_block 保留），收集 `MINECART_DIAG`/`MINECART_MOVE`；默认仍 skip，未过不标 capability。

## 2. P2 协议/控制侧（A 先落 schema/控制方法，B 真机探针；未验不标 supported）
- 钓鱼咬钩/收杆：`fishing.bite` 事件/观察（bobber 状态/咬钩/收杆结果），可复用 `world.entities` + `player.survival`；先补 `fishing` 子状态字段/观察，不加 capability 直到真机。
- 村民交易：B `4b574b1` 已实现 `villager.trades`（真实 MerchantMenu offers/level/xp/emeraldBalance）与 `trade.select`（click_menu_button 选 offer + 结果槽 QUICK_MOVE + stateDelta）；A 已加 `MCAI_OPS_VILLAGER=1` opt-in CI 步骤（与 boat/minecart/fishbite 同 job，continue-on-error 仅收日志）；真机前矩阵 NOT_VERIFIED。
- 专用菜单（铁砧外）：织布机/切石机/制图台/锻造台等先由通用 `container`/`click_container_slot` 覆盖，逐个补 schema 与真实探针。
- 载具：船/矿车控制（上下车/移动/转向/动力），`vehicle.board`/`vehicle.control` 只在 boat/minecart 基线通过后排。
- 死亡/重生已完成 `player.respawn`；睡眠/床交互、`game.mode` 已有；补 26.x 回归。
- 其他原版动作：盾牌/弩/三叉戟/鞘翅已在能力缺口文档，按 B 探针优先级逐项落协议 + 真机。

## 3. 验收与约束
- 26.3/26.4.1 长稳 2 轮 10min rendered+headless 0 失败是合并前置；当前 26.4.1 已 4 cycle 0 失败，26.3 仅剩 cycle1 `plan rejected: STALE live region version changed during planning` 3 例（等 B 修）。
- 外部/控制侧默认能力矩阵未验不标 AVAILABLE；资源实验仅做有数据、可回退项（当前无默认 JVM/资产改动，无收益不宣称）。


## 4. 收尾状态（2026-12-30）
- PR #142 已合并：26.x entity/boat/minecart/fishbite/villager/mount/grindstone/stonecutter/loom opt-in + P2 协议 + resource-skip A/B；三版 place/entity/external 绿；26.3/26.4.1 longrun 2-cycle 8 个 10min 运行 0 失败。
- 1.21.1 opt-in（boat/minecart/fishbite/villager/mount/grindstone/stonecutter/loom）已加 `geopath-optin-probe-1211` CI job（`MCAI_PLACE_TIMEOUT=300` + 各 `MCAI_OPS_*=1`，continue-on-error 仅收日志）；真机未跑前矩阵仍标未验。


- 1.21.1 villager：客户端实体未跟踪（plain/NBT 均不在 entitiesForRendering，sheep/pig 可见），已按技术限制记录，1.21.1 optin 强制步骤移除该步；26.x villager 仍强制通过。

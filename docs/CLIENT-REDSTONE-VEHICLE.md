# 红石（拉杆/红石灯）与载具（矿车）真实客户端探针（1.21.1）

日期：2026-12-29 · 范围：B（`GeoPathOpsProbe`）

## 红石
- `GEO_OPS_PROBE_REDSTONE_READY x=.. y=.. z=..`：脚本在目标处 `setblock lever[face=floor,facing=east]`
  与相邻 `redstone_lamp`；探针 `request_blocks` 确认两方块存在。
- `action_use` 点击拉杆 → 验证相邻红石灯 `stateIdAt` 改变（`REDSTONE_ON stateBefore=14 stateAfter=16`）；
  再次点击 → 验证 lamp stateId 回到原值（`REDSTONE_OFF state=14`）。真实方块状态变化驱动，
  不是只看命令返回。

## 载具（矿车）
- `GEO_OPS_PROBE_VEHICLE_READY`：脚本准备 `minecraft:rail` 并 `give minecraft:minecart 1`；
  探针确认轨道方块、选择矿车 hotbar 槽、对**轨道方块**执行 `action_use`（`MinecartItem.useOn`
  要求 clicked block 在 `BlockTags.RAILS`；之前点击地面对矿车无效），随后轮询
  `entities_snapshot` 出现 `minecraft:minecart`。
- 证据（run `52412057189`，place job `162126932624` success）：
  `GEO_OPS_PROBE_REDSTONE_ON stateBefore=14 stateAfter=16 ok=true`、
  `REDSTONE_OFF state=14 ok=true`、`REDSTONE_OK`、
  `VEHICLE_MINECART placed=true ok=true`、`VEHICLE_OK`、`GEO_OPS_PROBE_OK`。
- 未覆盖：上/下车（mount/riding）、船（需水域）、矿车移动/红石动力；后续按能力清单补。


## 16. 2026-12-29 第六轮补充
- 矿车上下车真机通过（run `52420240773` job `162156387829`）：`MINECART_MOUNT passenger=true ok=true`、
  `MINECART_DISMOUNT`（sneak 输入 + release_input 后 passenger=false）。
- 船（boat）**未解**：1.21.1 `action_use` 无坐标客户端预测返回 `FAIL`（BoatItem 唯一 FAIL 点为
  `noCollision` 放置碰撞）；水面移到脚部空气层/离玩家 2~4 格仍 FAIL，具体碰撞实体未定位。探针默认
  输出 `BOAT_SKIPPED reason=unresolved_BoatItem_prediction_collision`，`MCAI_OPS_BOAT=1` 可复现；
  不把 skipped 当通过；26.3 同样跳过（其余 26.3 ops 全通过，见交接 §15）。
- 矿车移动/红石动力、船上下/乘船未做。


## 17. 矿车动力场景（2026-12-29 修复）
- 1.21.1/26.3 真机均观察到：空矿车停在**单格** powered_rail 上、玩家已离开、lever 切换且 rail stateId 变为 powered，但矿车位置完全不动；空车静止时单格 powered rail 不足以启动（更接近原版需要轨道/乘员或已有速度）。
- 探针改为**3 格直线轨道（默认 north_south）**：中心 powered_rail，前后 `rail` + `rail`，旁边 lever 供能；玩家上下车后 tp 到旁 2 格，再拉杆验证 `MINECART_MOVE` 位移；不满足仍 fail，判据未放宽；骑乘重试 fallback 保留。
- 待真机验证；未过前不宣称。

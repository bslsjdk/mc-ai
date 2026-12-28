# blockchange 导航 recovery 失败（near-goal 单 waypoint）根因与修复

日期：2026-12-29 · 范围：B（mc-ai-geopath 导航会话）

## 失败现象
- CI run `52405724365` job `geopath-blockchange-probe` `162105730191`（commit `ae7ac67`）scenario B 失败：
  `GEO_NAV_PROBE_RECOVERY state=INVALIDATED detail=recovery path has <2 waypoints (waypoints=1)` 连续 2 次，
  `REPLAN_RETRY_EXHAUSTED`，随后顶层 `GEO_STATE_PROBE_ERROR java.lang.IllegalArgumentException:
  path with >=2 waypoints required`，probe exit 2。
- 日志链：scenario B 墙放在 `(14,-60,0)` 后路径绕过/跳过墙；约 100+ ticks 后墙下方草方块被随机 tick
  变成泥土（`GEO_NAV_PROBE_DELTA pos=14,-61,0 stateId=2 env=123`），`IncrementalTracker.bumpChunkAndNeighbours`
  按既有保守语义 bump 了斜对角 chunk `[1,-1]`（即使在路径附近且玩家已到 `x=21.41,z=-0.569`，距目标
  `21.5,-0.5` 仅 ~0.1）；`PathVersionGate` 对无 change record 解释的邻居 chunk version bump 判 STALE →
  recovery；在终点附近局部 planner 返回**单 waypoint 路径**；recovery 对 `<2 waypoints` 只 invalidate/replan；
  顶层 replan 的 `applyResult` 又把单 waypoint 路径直接传给 `ExecutionHandle`（其 compact constructor
  强制 `>=2 waypoints`）抛异常。
- 结论：不是放开验收判据的问题——导航 stale 检测/邻居 bump 的保守语义本身正确；两个真问题在 session：
  1) recovery 在终点附近对 planner 的 1-waypoint 路径无处理，反复重试耗尽；
  2) `applyResult`/`applyModePlan` 未防护 1-waypoint 路径，直接抛出未捕获异常导致探针进程失败。

## 修复（`GeoPathNavigationSession`，commit `f26591b`）
- 新增 `executablePath(Path, currentFeet)`：若 planner 返回单个 waypoint（当前 block cell 与 goal 同格），
  用当前玩家 feet 作为前缀合成 `[currentFeet, goalWaypoint]` 的合法 Path（保留原 movementProfile/
  environmentRevision），仍由原 controller + `NavigationArrivalVerifier` 判断是否真正到达；**未降低**
  到达容差/horizontal 0.6/vertical 0.5/onGround/support/inputReleased 判据。
- `applyResult` / `applyModePlan` 使用 executablePath；路径 chunk 版本仍按 executable waypoints 取 keys
  并校验 snapshot 覆盖完整。
- `recoveryTick` 对单 waypoint 路径用 executablePath；`TimedPath.of(executable, planStartTick,
  arrivalTick, dynamicRevision)` 重建 schedule gate 用的 timedPath，再做 `PlanScheduleGate.validate` 并
  要求 recovery snapshot 覆盖所有 path chunks；全部通过才恢复 RUNNING；不通过仍 invalidate/replan。

## 证据
- 修复后 run `52407744000`（commit `f26591b`）：`geopath-blockchange-probe` job `162112884555` **success**，
  同 run `geopath-place-probe` `162112884300` success、`geopath-delta-probe` `162112884368` success；
  run 19 success（+1 skipped 为 26.3 job 不在本 run）。scenario A/B/C 均通过。
- 继续跑多轮观察，不把单次通过当保证；如果后续复现保留 nav-a/b/c 与 client/server 日志。

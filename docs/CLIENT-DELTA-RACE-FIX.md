# block_delta / 快照 stateId 不一致（delta probe flake）根因与修复

日期：2026-12-29 · 范围：Agent B（mc-ai-bridge-agent）

## 根因

- 失败 run `52393455379` job `162064459966`（docs-only commit `26b0404`）：
  `GEO_NAV_PROBE_DELTA_VERIFY stateMatches=false snapshotState=4 deltaState=3 blockId=minecraft:stone`。
- `PacketHookTransformer` 原来在被 hook 的客户端包处理器**方法入口**调用
  `BridgeHooks.onBlockUpdatePacket(packet)`（记录 block pos），而 `IncrementalTracker.flush()` 在
  客户端 tick（`onClientTick` 末尾）读取 `level.getBlockState(pos)` 发出 `block_delta`。
  包处理器在网络线程入口记录 pos、随后才把新 BlockState 应用到 level；若客户端 tick 的 flush
  恰好发生在“记录 pos 之后、应用新状态之前”，flush 读到**旧 BlockState**，`block_delta.stateId`
  就是旧状态（3），而随后 `request_blocks` 快照读到新状态（4，stone）→ `stateMatches=false`。
  这是小概率时序竞态（同 commit 的 main push run 通过，故表现为 flake），不是 BlockSampler
  的 stateId 映射规则错误。
- 另外 `BlockSampler.stateIdFor` 使用 `IdentityHashMap<BlockState,Integer>`；状态对象由原版
  注册表复用；同一新状态在 delta/snapshot 中 id 一致，差异来自读取时机。

## 修复

- `PacketHookTransformer` 把 hook 从方法入口改到**处理器返回前**（`visitInsn(RETURN)` 前插入），
  即 `handleBlockUpdate`/`handleChunkBlocksUpdate`/`handleLevelChunkWithLight`/
  `handleForgetLevelChunk` 完成状态应用后再记录 pos；下一次客户端 tick flush 读到的一定是
  已应用的 BlockState。chunk load/unload 同样在处理器完成后记录。
- 本地用 ASM 9.7.1 对 1.21.1/26.3 字节码转换验证（26.3 经 ClassVersionCompat 归一化）；
  1.21.1 `geopath-delta-probe` 在 commit `920a49e` run `52398560041` job `162081390605` success
  （p3 分支）、且 place/ops 同 run success；最终 run `52400801843`（commit `f357ad9`）delta job
  `162089212713` 也 success；后续 CI 继续观察，不把单次通过当保证。

## 残余

- 264.3 的 packet hook 入口同样通过 exit hook 修复；26.3 state probe 已成功。
- 若未来出现“同一 pos 在 delta 前又变更”，delta 仍以 flush 时 level 状态为准（liveness 语义），
  由 `environmentVersion`/`seq` 单调与快照交叉验证兜底；本修复解决的是旧状态读取竞态。

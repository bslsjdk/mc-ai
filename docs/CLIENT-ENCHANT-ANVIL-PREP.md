# 附魔台 / 铁砧客户端侧准备（未真机验证，不宣称支持）

日期：2026-12-29 · 范围：B（Bridge Agent），按 A PR #133 schema 预实现，等合并后真机验证。

## 已实现（客户端侧，未验证）
- mapping（1.21.1/26.3，229 条目；coverage `missing_unexpected=0`）：
  `gamemode.clickMenuButton`（1.21.1 `MultiPlayerGameMode.handleInventoryButtonClick(int,int)`）、
  `enchantmentmenu.class/costs/enchantClue/levelClue`、`anvilmenu.class/setItemName`。
- 命令 `click_menu_button{requestId?, buttonId}`：读当前 `containerMenu` 的 containerId，调用
  `MultiPlayerGameMode.handleInventoryButtonClick(containerId,buttonId)`；带 requestId 回
  `action_result`（COMPLETED 带 `{containerId,buttonId}`）；映射缺失回 REJECTED/UNSUPPORTED。
- 命令 `anvil_rename{requestId?, text}`：当前菜单为 `AnvilMenu` 时调用原版 `setItemName(text)`；
  非铁砧菜单 REJECTED/NOT_APPLICABLE；映射缺失 REJECTED/UNSUPPORTED；带 requestId 回
  `action_result`（delta text；**未真实验证客户端是否发出 ServerboundRenameItemPacket/输出槽变化**）。
- `container_snapshot` 顶层可选 `enchantOptions:[{slot,levelCost,enchantmentId,level}]`：
  `EnchantmentMenu` 时读原版 `costs`/`enchantClue`/`levelClue` 数组，跳过空选项；当前
  `enchantmentId` 暂发空串（未接 enchant registry byId/key），不能当完整附魔 id 证据。
- 能力声明 `capabilities_snapshot` **未加入** click_menu_button/anvil_rename/enchant；真机验证前不宣称。
- 槽位 `components` 仍只有 damage/maxDamage；**enchantments/customName 尚未发射**（ItemStack 组件
  反射待接），附魔/铁砧真机验证需要的输出变化证据因此未齐。

## 待 PR #133 合并后真机验证
- 附魔台：setblock enchanting_table + 给剑/青金石/XP（server command `xp add`）+ 打开界面
  → `request_container` 读 `enchantOptions` → `click_menu_button` → 读组件 enchantments/等级变化；
- 铁砧：打开 anvil 菜单 + 放物品 → `anvil_rename` → 验证输出槽/`components.customName` 变化
  （并确认 rename 包是否需单独构造 `ServerboundRenameItemPacket` 发送）；
- 验证前不把 click_menu_button/anvil_rename 加入 capabilities 或 supported 矩阵。


## 2. 2026-12-29 客户端侧补充（仍未真机验证）
- `components.enchantments`：反射 `ItemStack.getEnchantments()` → `ItemEnchantments.entrySet()` →
  `Holder.value()` → `Enchantment.description().getString()` → Component.getString，key 暂用附魔
  显示名（1.21.1 附魔为数据驱动注册表，`BuiltInRegistries.ENCHANTMENT`/`registry.byId` 映射未命中，
  `enchantmentId` 仍空串；正式 ID 待接 registryAccess/Registry lookup）。
- `components.customName`：`ItemStack.getComponents()` → `DataComponentMap.get(DataComponents.CUSTOM_NAME)`
  → `Component.getString()`；无 custom name 不发射。
- 映射 242 条目（1.21.1，coverage `missing_unexpected=0`）；`components` 只在非空时发射；未加 capabilities。
- 待真机验证；不把未验证字段当 supported。


## 3. 真机探针与 registry 修复（2026-12-29，待 CI 验证）
- 修复 `enchantOptions.enchantmentId`：通过 `Level.registryAccess()` → `RegistryAccess.registryOrThrow(Registries.ENCHANTMENT)` → `IdMap.byId(id)` → `Registry.getKey`，不再留空串（1.21.1/26.3 均生成 mapping；1.21.1 `missing_unexpected=0`）。
- `anvil_rename` 现在在调用 `AnvilMenu.setItemName(text)` 后构造并发送 `ServerboundRenameItemPacket(text)`（`LocalPlayer.connection` + `ClientPacketListener.send`），否则服务端不知道改名。
- `GeoPathOpsProbe` 新增阶段 19/20：附魔台（setblock+剑+青金石+30 级 → 打开 → 放物品 → `enchantOptions` 非空且 enchantmentId 非空 → `click_menu_button` → 槽位 components.enchantments 非空）和铁砧（打开 → 放剑 → `anvil_rename` 发 packet → 输出槽出现剑 → QUICK_MOVE 取出 → components.customName=="McAiBlade"）；脚本 marker `ENCHANT_READY`/`ANVIL_READY` 自动清背包+给物品。
- 未真机通过前 capabilities_snapshot 仍不登记附魔/铁砧；失败按 probe 输出继续修。

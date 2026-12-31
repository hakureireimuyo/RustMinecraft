# 游戏模拟内核

**现行设计** · [文档导航](../README.md) · 相关：[架构](../architecture.md) · [方块与模型](blocks.md) · [存档](persistence.md)

`simulation` 是纯玩法规则库：只依赖 `content`，不碰窗口、GPU、文件、SQLite、环境变量或真实时钟。给定相同的内容、已就绪的世界、模拟步序号和有序操作，无窗口回放和游戏运行应产生完全相同的结果。

## 代码入口

| 要做的事 | 从这里开始 |
| --- | --- |
| 模拟入口、`Intent`、`Change`、固定步长 | [crates/simulation/src/lib.rs](../../crates/simulation/src/lib.rs) |
| 玩家运动、占格与操作命中 | [movement-core](../../crates/movement-core/src/lib.rs)、[interaction-core](../../crates/interaction-core/src/selection.rs)、[运动工位](../../factory/movement/README.md)、[交互工位](../../factory/interaction/README.md) |
| 多格对象根与成员查询 | [crates/simulation/src/occupancy.rs](../../crates/simulation/src/occupancy.rs) |
| 熔炉配方与加工步进 | [crates/simulation/src/furnace.rs](../../crates/simulation/src/furnace.rs) |
| 有限物品定义（`sand`、`jungle_log`、`glass`） | [crates/content/src/item.rs](../../crates/content/src/item.rs) |
| 宿主把操作翻译为输入并整批提交 | [src/world/edit.rs](../../src/world/edit.rs)、[src/world/database/runtime.rs](../../src/world/database/runtime.rs) |
| 区块更新资格 / 已发布根的计时 | [activity-core](../../crates/activity-core/src/lib.rs) / [src/world/simulation.rs](../../src/world/simulation.rs) |
| 游戏内指令 / 创造背包 / 有限背包界面 | [src/command.rs](../../src/command.rs) / [src/creative.rs](../../src/creative.rs) / [src/ui/inventory.rs](../../src/ui/inventory.rs) |
| 无窗口回放验证 | [src/app/playback.rs](../../src/app/playback.rs) |

## 职责边界

- `content`：只读的方块、物品、状态、支撑规则和已校验模型。
- `simulation`：根据 `Intent` 和只读世界查询计算 `Change` 列表或拒绝原因；按固定步推进工作对象。
- `movement-core` 根据宿主提供的体素、输入和时间计算运动状态与 `Body`。`interaction-core` 根据射线和完整对象产生 `Hit`。二者共用 `simulation` 的对象定义，游戏把结果组装为 `Intent`。
- `activity-core`：只依赖 `grid` 的区块坐标，从完整页请求中选择有更新资格的区块；不知道有哪些熔炉、哪些页已到达，也不负责计时。
- `voxel`：保存[段内精确状态](world-state.md#从格网到完整区块)，不保存熔炉库存或进度。模拟规则面向宿主提供的查询，不依赖段的压缩方式。
- 游戏宿主：维护活动区与已就绪的工作根、转换输入、校验旧状态、在同一事务内提交并发布。存储层不推断支撑或掉落。
- 表现层：只读已发布状态；关闭渲染也不影响模拟结果。

设计新操作时，先区分[空间变化与对象变化](world-state.md#一次修改如何保持一致)：搬走原件和拆除后放置新品，对库存与待办工作的影响不同。

## 一次世界操作

1. 宿主将射线命中、手持物、朝向和玩家包围盒转为 `Intent`（创造操作和 `/setblock` 走同一条提交路径）。
2. 模拟层查询已就绪活动区，严格区分空气、未就绪和越界；目标或必需支撑缺失时拒绝。
3. 计算最终状态，校验占格、支撑、合并半砖和玩家碰撞，并列出因失去支撑而脱落的附着物。
4. 返回有序 `Change` 列表（无变化则为空）。宿主在同一独占事务中逐格核对旧状态，任一项冲突整批取消。
5. 提交成功后才发布给碰撞、建网、光照和界面。

## 多格对象约定

当前接入 `door`（占格 `(1,2,1)`）和 `bench`（占格 `(2,1,1)`）：

- **根与成员**：根是旋转后占格的最小 XYZ 格，保存完整状态键；成员只存类型和相对根的偏移（仅用于存档，不生成模型或灯）。
- **查询一致**：从任一格取样、拆除、检查或开关都解析到根；放置新方块以实际命中格计算相邻格。
- **整批提交**：所有成员必须已就绪，跨段跨区块一次提交，失败无残留；移除支撑会一并拆掉整扇门。
- **跨界支撑**：两侧完整区块重新共同就绪时，只复查新交界两侧的候选列，不唤醒休眠邻居。

## 背包与熔炉

- **固定步**：以 50 ms（20 Hz）累计整数时间，长帧一次推进多步。暂停、加载页和游离视角冻结计时，打开面板不暂停。昼夜指令不影响炉内时间。
- **容器与配方**：每世界有九格有限背包（与无限创造快捷栏独立）。配方、燃烧步数和加工步数以 [furnace.rs](../../crates/simulation/src/furnace.rs) 为准。取空输入清除未完工进度；缺料或输出满不点新燃料；拆炉前先尝试把三槽全部放回背包，放不下则拒绝拆除；原地转向保留炉内容。
- **调度与保存**：只有玩家周围固定半径及额外指定区域内的就绪根参与推进（见[存档](persistence.md)），离开冻结、不补算。空炉不占 `block_entities` 记录。

未来的[非玩家操作](item-transfer.md#谁发起操作谁接收产物)需要明确消耗来源和回收去向；[自动合成](logistics.md)也要遵守同一套熔炉规则。

## 必须保持的约定

- 模拟规则不读取视距、帧率、渲染状态或磁盘布局。
- 未知页或远景数据不能当作空气或用于判定失去支撑。
- 同一份操作在 1/30/144 FPS 下产生完全相同的槽位、余火和步数。
- 移动实体留待后续立项，不提前在存档中预留占位字段。

## 已知限制

- 门直接切换开关两个端点，无中间动画和碰撞过渡。
- 长凳没有坐下行为；固定场景只支持纵向多格对象。
- 有限背包目前只服务一条熔炼配方；移动实体尚未实现。
- [活动范围工位](../../factory/activity/README.md#输入与判据)隔离的是现行规则。范围外冻结不等于[按工作来源登记、休眠和唤醒](simulation-scheduling.md#三种工作来源)，后者未实现。

## 验证

```bash
cargo test --locked -p content -p simulation       # 状态键、放置规则、熔炉步进
cargo run --locked -p activity -- check                 # 人工请求与就绪条件下的更新资格和实际步数
cargo test --locked block_commands_and_inspection       # 无窗口命令与检查
cargo test --locked multi_cell                          # 跨段、跨区块、孤儿存档拒绝
cargo test --locked furnace_panel_and_fixed_steps       # 1/30/144 FPS 回放一致性
cargo test --locked gameplay                            # 活动区、卸载、重开与写入失败
```

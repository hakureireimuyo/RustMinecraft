# 独立体素空间

**部分实现** · [工位验收](../../factory/voxel-spaces/README.md) · [游戏接入边界](../../docs/design/voxel-spaces.md)

[Spaces](src/lib.rs) 管理固定的 `SpaceId::WORLD` 和独立实例。每个实例直接给出局部到世界的刚性位姿。实例编号在本次会话中单调分配，解组后旧编号失效。

## 坐标和读取

- [Pose](src/pose.rs) 用双精度位置和旋转四元数构造。局部原点是零格的最小角。点按 `p_world = R p_local + t` 变换，逆变换为 `Rᵀ (p_world − t)`。方向和法线只乘旋转。转动中心由提供位姿的一方选择，若局部点 `c` 要落在世界点 `q`，平移量取 `q − R c`。
- [VoxelSpace](src/space.rs) 的三轴范围均为左闭右开，允许负坐标。用 `cell_center` 取世界格心，用 `cell_at` 把世界点逆变换后向下取整。每个格网独立判断，同一点可落入多个格网。
- 格网在给定边界内全部就绪，以 [CubeBlocks](../voxel/src/lib.rs) 按非空段保存 `StateId`。界内未分配的段为空气，越界读取返回 `OutOfBounds`。外部位姿变化只替换 `Pose`。
- [pick](src/lib.rs) 沿用玩家射程，`pick_with_reach` 允许工位指定有限线段长度。按射程排除远处空间，在各自的局部系调用 [target_in_grid](../interaction-core/src/selection.rs)。格面步进与模型求交均用双精度，按实际交点距离取最近命中，同距取较早创建的空间。结果含空间、局部命中格、根、局部放置面、世界命中点与对应世界法线。
- 编辑把命中空间的格网交给 [simulation](../simulation/src/lib.rs)。`Intent::Place` 需要局部视向和局部直立的角色框。熔炉槽位与计时按根格独立保存，`advance` 由宿主统一推进。

## 组装与解组

[迁移入口](src/migration.rs) 在独占内存快照上完成全部校验，成功后才改动来源和目标。

- `preview_assembly(origin, bounds, cells)` 指定主世界锚点、局部可编辑范围及主世界选区，返回去重并跳过空气后的源格集合或冲突原因。整件多格对象及其支撑必须一起迁移。留在原地的附着物也要保有支撑。预览只读，`assemble` 在提交时重新执行同一检查。组装后局部坐标为原坐标减锚点。
- `disassemble(id)` 取当前全部占格。逐一核对原点、三个基向量和实际格心能否落在目标格网上。按变换后各占格的最小角重建根，再从旋转后的状态生成成员。目标格必须为空，局部空洞允许保有原地建筑。
- 普通立方体和开关立方体支持立方格网旋转。门、长凳、熔炉和附着物要求局部向上方向仍为世界 +Y，水平朝向和墙面挂向随之转动。上下半砖允许翻转，侧立会被拒绝。
- 两次迁移都随根搬运炉内物品和余火。日常拆炉另走背包回收，容量不足时整批取消。

## 验证

```bash
cargo test --locked -p voxel-spaces-core -p voxel-spaces
```

[核心测试](src/tests.rs) 覆盖负段边界、大坐标、重叠格网、半砖、跨段成员、支撑切割、回写冲突、原址重建和带库存拆除。真实流式缺页、存档和物理调度的条件见[接入设计](../../docs/design/voxel-spaces.md#当前实现与接入边界)。

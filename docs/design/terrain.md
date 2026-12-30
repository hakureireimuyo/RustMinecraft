# 地形生成（`mc-terrain`）

**现行设计** · [文档导航](../README.md) · 相关：[架构](../architecture.md) · [自然基底](nature.md) · [群系](biomes.md) · [远景 LOD](lod.md)

`mc-terrain` 是确定性地形生成库：使用 `mc-grid` 的格网、`mc-content` 的方块和 `mc-nature` 的自然场，不碰文件、环境变量、窗口或 GPU。相同种子与参数始终生成相同的列数据。游戏层另提供 `superflat` 固定层生成（石头、泥土、草方块，无洞穴与植被）。

## 代码入口

| 要做的事 | 从这里开始 |
| --- | --- |
| 生成入口、列合成顺序、`ReliefInfo` | [crates/mc-terrain/src/terrain.rs](../../crates/mc-terrain/src/terrain.rs) |
| 气候场与群系权重 | [crates/mc-terrain/src/terrain/climate.rs](../../crates/mc-terrain/src/terrain/climate.rs) |
| 群系剖面调度与调参表 | [crates/mc-terrain/src/terrain/biomes.rs](../../crates/mc-terrain/src/terrain/biomes.rs)、[tuning.rs](../../crates/mc-terrain/src/terrain/biomes/tuning.rs) |
| 曲线原语与三维密度扰动 | [density.rs](../../crates/mc-terrain/src/terrain/density.rs)、[volume.rs](../../crates/mc-terrain/src/terrain/volume.rs) |
| 洞穴、水域、空岛、候选格 | [cave.rs](../../crates/mc-terrain/src/terrain/cave.rs)、[water.rs](../../crates/mc-terrain/src/terrain/water.rs)、[island.rs](../../crates/mc-terrain/src/terrain/island.rs)、[features.rs](../../crates/mc-terrain/src/terrain/features.rs) |
| 共享区块与段坐标、格网尺寸 | [mc-grid/coords.rs](../../crates/mc-grid/src/coords.rs)、[mc-grid/units.rs](../../crates/mc-grid/src/units.rs) |
| 以生成页为基准的瓦片键、可选世界高度、列表示 | [coords.rs](../../crates/mc-terrain/src/coords.rs)、[units.rs](../../crates/mc-terrain/src/units.rs)、[surface.rs](../../crates/mc-terrain/src/surface.rs) |
| 游戏侧门面与远景瓦片扩展 | [src/world/terrain.rs](../../src/world/terrain.rs)、[src/world/terrain/tile.rs](../../src/world/terrain/tile.rs) |
| 洞穴 LOD 跨层级回归 | [src/world/terrain/tests/cave_lod.rs](../../src/world/terrain/tests/cave_lod.rs) |

## 对上层提供的接口

- `TerrainConfig` / `Terrain`：按种子、世界高度和可选强制群系创建纯函数生成器。
- `generate_surface`：生成完整区块的逐列 `SolidSpan`（含洞穴、水、空岛、树木）。
- `sample_far_column`：直接生成单坐标简化列，供远景瓦片使用。
- `relief_info` / `environment`：查询主导群系、地表高度、材质与局部气候。

## 合成顺序与采样约定

列按固定顺序合成，模块之间通过 `ReliefInfo` 和升序半开区间 `SolidSpan` 交接：

1. 群系给出母体高度、表层材质和洞穴策略；
2. 水域先修订床面、水位、床材和最小覆土（挖洞前必须知道保护条件）；
3. 岩层生成、洞穴切除、填水、叠加空岛（空岛间距相对挖洞前地面计算，避免洞口拉低空岛）；
4. 精细页最后加入树木并归并区间。

| 特征 | 各尺度共享的决定 | 简化列允许省略的细节 |
| --- | --- | --- |
| 岩层 | 基准地表高度和表层材质 | 跳过地表三维密度扰动（水床列精细页也跳过） |
| 洞穴 | 候选格、洞室形状与覆土策略 | 仅竖井补查扰动顶盖；步长过宽时关闭窄入口 |
| 水域 | 床面、水位、床材和最小覆土 | 粗网格可能完全错过窄河段 |
| 空岛 | 候选格、群系足迹、材质、中心和厚度 | 省略三维细节，只保留宏观包络 |

不同步长入口的采样位置不同：

- 精细页 `generate_surface` 逐整数格采样。
- 粗生成页（步长 2/4/8）取单元中心 `min + (step - 1) / 2`，允许半格坐标。
- 远景瓦片按 [lod.rs](../../src/lod.rs) 选二次幂步长，在网格顶点调用简化列（即使步长为 1）；摘要按高度最多保留四层。

## 方块属性与碰撞

完整体素保存 [StateId](../../crates/mc-content/src/block/state.rs)；地表列、植被和材质使用 `BlockId`。碰撞和选取形状由模型提供，`replaceable`、`is_opaque`、`blocks_sight` 等定义在 [block.rs](../../crates/mc-content/src/block.rs)。细节见[方块与模型](blocks.md)。

## 已知限制

- 瓦片摘要每采样点最多保留最上方四层实体区间，超过会被截断。
- 粗采样可能完全漏掉细河、窄竖井或小型空岛；目前只有竖井有入口漏采检测并上报细化误差。
- 同一坐标在粗生成页和远景瓦片中的结果可能因采样偏移不同而有差异。

## 验证

```bash
cargo test --locked -p mc-grid -p mc-terrain
cargo test --locked
```

新增地貌时，先确认：存在性由哪些输入决定、最粗表示需要保留什么（注意四层上限）、完全漏采时允许消失还是必须上报细化。回归要覆盖负坐标、候选边界、邻级接缝和不同生成顺序。

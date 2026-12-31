# 地形生成（`terrain`）

**现行设计** · [跨模块接入](../../docs/design/terrain.md) · [群系规则](../../docs/design/biomes.md) · [地形概率与火山稀有度（待讨论）](docs/distribution.md)

`terrain` 是确定性地形生成库：使用 `grid` 的格网、`content` 的方块和 `nature-core` 的自然场，不碰文件、环境变量、窗口或 GPU。相同种子与参数始终生成相同的列数据。

## 代码入口

| 要做的事 | 从这里开始 |
| --- | --- |
| 生成入口、列合成顺序、`ReliefInfo` | [terrain.rs](src/terrain.rs) |
| 接收自然基底、检查群系分布 | [terrain/climate.rs](src/terrain/climate.rs) |
| 群系剖面调度与调参表 | [terrain/biomes.rs](src/terrain/biomes.rs)、[tuning.rs](src/terrain/biomes/tuning.rs) |
| 曲线原语与三维密度扰动 | [density.rs](src/terrain/density.rs)、[volume.rs](src/terrain/volume.rs) |
| 洞穴、水域、空岛、候选格 | [cave.rs](src/terrain/cave.rs)、[water.rs](src/terrain/water.rs)、[island.rs](src/terrain/island.rs)、[features.rs](src/terrain/features.rs) |
| 共享区块与段坐标、格网尺寸 | [grid/coords.rs](../grid/src/coords.rs)、[grid/units.rs](../grid/src/units.rs) |
| 以生成页为基准的瓦片键、可选世界高度、列表示 | [coords.rs](src/coords.rs)、[units.rs](src/units.rs)、[surface.rs](src/surface.rs) |

## 对上层提供的接口

- `TerrainConfig` / `Terrain`：按种子、世界高度和可选强制群系创建纯函数生成器。
- `generate_surface`：生成完整区块的逐列 `SolidSpan`（含洞穴、水、空岛、树木）。
- `sample_far_column`：直接生成单坐标简化列，供远景瓦片使用。
- `relief_info` / `environment`：查询主导群系、地表高度、材质与局部气候。

## 群系怎样参与生成

[自然基底](../nature-core/README.md#群系权重)提供同一位置的各类权重。[群系合成](src/terrain/biomes.rs)按权重混合母体高程，局部特征另有启用曲线。火山高原与火山锥、沙漠基底与沙丘可以有不同的作用范围。边界再叠加干草缓坡、山麓、石灰岩丘陵和火山碎屑坡等过渡特征。

主导群系参与洞穴与空岛许可。地表材质还取决于局部高度、岩性、裸露程度和含水量。核对每类地貌的连带影响时查[群系与地貌](../../docs/design/biomes.md)，控制地貌出现频率的候选方案见[分布讨论](docs/distribution.md)。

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
- 远景瓦片按 [lod-core](../lod-core/src/lib.rs) 选二次幂步长，在网格顶点调用简化列（即使步长为 1）；摘要按高度最多保留四层。

## 已知限制

- 瓦片摘要每采样点最多保留最上方四层实体区间，超过会被截断。
- 粗采样可能完全漏掉细河、窄竖井或小型空岛；目前只有竖井有入口漏采检测并上报细化误差。
- 同一坐标在粗生成页和远景瓦片中的结果可能因采样偏移不同而有差异。

## 验证

从仓库根目录运行 `cargo test --locked -p grid -p terrain`。单独核对自然群系分布时可运行以下已有报告。

```bash
cargo test --release --locked -p terrain climate_distribution_report -- --ignored --nocapture
```

报告按主导群系统计面积，按四邻域寻找连通区域。面积占比包括窗口边缘，完整区域的直径和碎片统计排除触边部分。横纵穿越长度按全部群系汇总。[统计实现](src/terrain/climate.rs)

新增地貌时，先确认：存在性由哪些输入决定、最粗表示需要保留什么（注意四层上限）、完全漏采时允许消失还是必须上报细化。回归要覆盖负坐标、候选边界、邻级接缝和不同生成顺序。

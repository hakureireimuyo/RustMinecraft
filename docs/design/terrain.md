# 地形生成与游戏接入

**现行设计** · [文档导航](../README.md) · 相关：[架构](../architecture.md) · [自然基底](nature.md) · [群系](biomes.md) · [远景 LOD](lod.md)

从[自然基底](nature.md)到可编辑世界，生成器决定指定坐标的地形，游戏决定何时物化、怎样缓存和按何种精度显示。列合成顺序和粗细采样约定由 [`terrain` 模块](../../crates/terrain/README.md)维护。关于火山等地貌应多常见，见[生成概率讨论](../../crates/terrain/docs/distribution.md)。

## 代码入口

| 要做的事 | 从这里开始 |
| --- | --- |
| 地形生成接口、基底和特征 | [地形模块](../../crates/terrain/README.md#代码入口)、[群系约定](biomes.md) |
| 草本候选、落点与覆盖摘要 | [vegetation-core](../../crates/vegetation-core/src/lib.rs)、[地表接入](../../src/world/source.rs)、[花田工位](../../factory/vegetation/src/main.rs) |
| 游戏侧门面与远景瓦片扩展 | [src/world/terrain.rs](../../src/world/terrain.rs)、[src/world/terrain/tile.rs](../../src/world/terrain/tile.rs) |
| 洞穴 LOD 跨层级回归 | [src/world/terrain/tests/cave_lod.rs](../../src/world/terrain/tests/cave_lod.rs) |

## 世界如何使用地形

- **精细页**通过 `generate_surface` 取得地表和实体区间，供游戏[物化与保存](persistence.md)。游戏另提供 `superflat` 固定层生成，包含石头、泥土和草方块。
- **远景瓦片**可以直接查询 `sample_far_column`，再按[远景 LOD](lod.md)选择摘要精度。检查同一山体在远近两处的差异时，先对齐采样坐标，再检查简化和层数限制。
- **草本与树木**分开核对。树木随精细列生成。自然地形首次物化时，`PlantSource::populate_page` 按世界坐标查询候选，只在可长草且上方为空的地表落地。已知植被列表（含空列表）优先。远处可以直接查询区域摘要，已生成页由体素恢复单株。核对方式见[固定花田](../../factory/vegetation/README.md)。

## 方块属性与碰撞

完整体素保存 [StateId](../../crates/content/src/block/state.rs)；地表列、植被和材质使用 `BlockId`。碰撞和选取形状由模型提供，`replaceable`、`is_opaque`、`blocks_sight` 等定义在 [block.rs](../../crates/content/src/block.rs)。细节见[方块与模型](blocks.md)。

## 验证

先在[地形模块](../../crates/terrain/README.md#验证)检查列，再用 `cargo test --locked` 和[游戏截图](../guide/debugging.md)检查物化、远景接缝和切换时的画面。跨系统检查见[程序化世界设计原则](world-generation.md#三类检查不能互相替代)。

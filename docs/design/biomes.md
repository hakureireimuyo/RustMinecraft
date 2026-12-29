# 群系与地貌设计

**现行设计** · [文档导航](../README.md) · 相关：[地形](terrain.md) · [自然基底](nature.md) · [远期方向](../status/roadmap.md)

六个群系（平原、干草原、荒漠、喀斯特、高寒、火山）由连续气候权重共同塑造地形，交界处叠加过渡地貌，树木、草本和薰衣草共享生境。

## 代码入口

| 要做的事 | 从这里开始 |
| --- | --- |
| 气候场、权重分区、主导群系 | [crates/mc-terrain/src/terrain/climate.rs](../../crates/mc-terrain/src/terrain/climate.rs) |
| 群系剖面调度、高度与材质合成 | [crates/mc-terrain/src/terrain/biomes.rs](../../crates/mc-terrain/src/terrain/biomes.rs) |
| 基准高程、振幅、波长、林地等调参 | [crates/mc-terrain/src/terrain/biomes/tuning.rs](../../crates/mc-terrain/src/terrain/biomes/tuning.rs) |
| 洞穴覆土策略 | [crates/mc-terrain/src/terrain/cave.rs](../../crates/mc-terrain/src/terrain/cave.rs) |
| 空岛足迹检查与记忆化 | [crates/mc-terrain/src/terrain/island.rs](../../crates/mc-terrain/src/terrain/island.rs) |
| 植被选址与远景森林摘要 | [crates/mc-terrain/src/terrain.rs](../../crates/mc-terrain/src/terrain.rs)、[src/world/terrain/tile/forest.rs](../../src/world/terrain/tile/forest.rs) |

## 数据流

1. 低频气候场（经 [mc-nature](nature.md) 的 `foundation.rs` 和 `climate.rs`）做固定 domain warp，产生 `temperature`、`moisture`、`province` 三个连续场。
2. 先分出火山省，再按温度分高寒/温暖，温暖区按湿度依次分荒漠、干草原、平原、喀斯特；用宽 smoothstep 保证权重非负且和为 1。
3. 混合高度：`H = Σ w_i * (B_i + Σ S_ij(w_i) * F_ij) + T`，`B_i` 为母体高程，`F_ij` 为局部特征，`S_ij` 为启用曲线，`T` 为边界过渡地貌起伏（干草缓坡、山麓、石灰岩丘陵、火山碎屑坡）。
4. 主导群系决定洞穴策略与空岛许可；地表材质按权重和局部特征选择；着色器只消费方块与材质数据，不按气候改写草地颜色。

| 群系 | 主导地貌 | 地表材质 | 洞穴策略 (`CavePolicy`) | 空岛 |
| --- | --- | --- | --- | --- |
| 平原 `plains` | 开阔缓丘与宽盆地 | 草 | `Allowed` | 允许（草） |
| 干草原 `steppe` | 缓丘与浅干沟 | 独立 `dry_grass` | `Allowed` | 允许（草） |
| 荒漠 `desert` | 沙丘与干旱台地 | 沙 / 台地裸岩 | 台地 `Allowed`；其余 `UndergroundOnly` | 禁止 |
| 喀斯特 `karst` | 石灰岩台地与塔峰 | 峰体裸岩 / 谷地草 | `Allowed` | 允许（草） |
| 高寒 `alpine` | 高原与 U 形冰川谷 | 雪 / 谷底冰 | `UndergroundOnly` | 允许（雪） |
| 火山 `volcanic` | 玄武岩高原与火山锥 | 玄武岩 | `Disabled` | 禁止 |

具体波长、阈值、高程范围和覆土值以 [climate.rs](../../crates/mc-terrain/src/terrain/climate.rs)、[tuning.rs](../../crates/mc-terrain/src/terrain/biomes/tuning.rs) 和 [cave.rs](../../crates/mc-terrain/src/terrain/cave.rs) 为准。

## 必须保持的约定

- **单群系调试**：`--biome <群系|none>` 或 `MC_BIOME` 只把权重覆写为单群系为 1，不绕过洞穴、空岛和植被规则。该参数参与缓存身份，强制地形不与自然分布共用缓存。
- **空岛足迹一致**：仅在命中候选格后检查椭圆足迹内全部整数列的主导群系；任一列属于荒漠或火山即整座拒绝，并按候选格键记忆化，确保与调用顺序和线程无关。
- **地下限定区**：精确列和粗列共用 `CavePolicy`；精确列额外检查密度扰动后的连续岩层覆土，粗列按基准高度保守裁剪。
- **生境共享**：树木、草本和薰衣草共用 `plant_site`（草面、坡度、洞口与空岛检查）。
- **缓存版本**：调整群系分布或高度后，同步核对 [store.rs](../../src/world/store.rs) 的生成语义版本和 [tile.rs](../../src/world/terrain/tile.rs) 的瓦片摘要版本。

## 已知限制

- `MC_PERSISTENCE` 只影响各群系内部的多八度起伏，不影响气候分区。
- 大步长远景瓦片可能漏掉沙丘、塔峰或空岛轮廓。
- 过渡带最大坡度受母体高差和过渡宽度共同制约；调整高程时需同步检查边界坡度。

## 验证

```bash
cargo test --locked -p mc-terrain
cargo run --release -- play --seed 42 --biome steppe   # 单群系检查
```

群系改动后同时检查四件事：大范围气候权重分布与碎片率、边界过渡坡度、各步长 LOD 与精确列误差、固定机位截图（过渡带种子见[游玩指南](../guide/play.md)）。历史实测见 [biome-results.md](../history/refactor/results/biome-results.md)。

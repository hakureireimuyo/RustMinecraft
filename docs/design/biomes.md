# 群系与地貌设计

**现行设计** · [文档导航](../README.md) · 相关：[地形](terrain.md) · [自然基底](nature.md) · [远期方向](../status/roadmap.md)

九类群系由连续的自然场权重共同塑造地形。主导群系、地表材质和独立山体分别有自己的判据。出现频率与火山稀有度见[分布讨论](../../crates/terrain/docs/distribution.md)。

## 代码入口

| 要做的事 | 从这里开始 |
| --- | --- |
| 气候场、权重分区、主导群系 | [自然基底](../../crates/nature-core/README.md#群系权重)、[分布报告](../../crates/terrain/src/terrain/climate.rs) |
| 群系剖面调度、高度与材质合成 | [crates/terrain/src/terrain/biomes.rs](../../crates/terrain/src/terrain/biomes.rs) |
| 基准高程、振幅、波长、林地等调参 | [crates/terrain/src/terrain/biomes/tuning.rs](../../crates/terrain/src/terrain/biomes/tuning.rs) |
| 洞穴覆土策略 | [crates/terrain/src/terrain/cave.rs](../../crates/terrain/src/terrain/cave.rs) |
| 空岛足迹检查与记忆化 | [crates/terrain/src/terrain/island.rs](../../crates/terrain/src/terrain/island.rs) |
| 植被选址与远景森林摘要 | [crates/terrain/src/terrain.rs](../../crates/terrain/src/terrain.rs)、[src/world/terrain/tile/forest.rs](../../src/world/terrain/tile/forest.rs) |

## 数据流

1. [自然基底](../../crates/nature-core/README.md#群系权重)按构造、岩性和水热条件分配每个位置的连续权重。
2. [地形模块](../../crates/terrain/README.md#群系怎样参与生成)混合母体高程和局部特征，再叠加过渡地貌。主导群系参与洞穴策略和空岛许可。
3. 地表材质还受坡面、湿度和岩层影响。下表列出典型地表。着色器消费方块与材质数据。

| 群系 | 主导地貌 | 地表材质 | 洞穴策略 (`CavePolicy`) | 空岛 |
| --- | --- | --- | --- | --- |
| 平原 `plains` | 缓丘与宽盆地 | 草、草甸 | `Allowed` | 草 |
| 干草原 `steppe` | 缓丘与浅干沟 | 干草、沙质土 | `Allowed` | 干草 |
| 荒漠 `desert` | 沙丘与干旱台地 | 沙、砂岩、裸岩 | 台地 `Allowed`，其余 `UndergroundOnly` | 禁止 |
| 喀斯特 `karst` | 石灰岩台地与塔峰 | 石灰岩、风化石灰岩、砾石 | `Allowed` | 干草 |
| 高寒 `alpine` | 高原与冰川谷 | 雪、冰、花岗岩 | `UndergroundOnly` | 雪 |
| 火山 `volcanic` | 玄武岩高原与火山锥 | 玄武岩、灰烬、黑曜石、凝固岩浆 | `Disabled` | 禁止 |
| 森林 `forest` | 丘陵与沟谷 | 草、沟底砾石 | `Allowed` | 草 |
| 沼泽 `marsh` | 低缓湿地与水道 | 泥、黏土、苔藓、草 | `Allowed` | 草 |
| 恶地 `badlands` | 干旱阶地与冲沟 | 陶瓦、红沙、砾石 | `Allowed` | 禁止 |

具体波长、阈值、高程范围和覆土值以 [foundation.rs](../../crates/nature-core/src/foundation.rs)、[tuning.rs](../../crates/terrain/src/terrain/biomes/tuning.rs) 和 [cave.rs](../../crates/terrain/src/terrain/cave.rs) 为准。

## 必须保持的约定

- **单群系调试**：`--biome <群系>` 或 `MC_BIOME` 进入强制采样分支，所选群系权重为 1，仍按各自规则判定洞穴、空岛和植被。`--biome none` 恢复自然分布。该参数参与缓存身份，强制地形不与自然分布共用缓存。
- **空岛足迹一致**：仅在命中候选格后检查椭圆足迹内全部整数列的主导群系；任一列属于荒漠、火山或恶地即整座拒绝，并按候选格键记忆化，确保与调用顺序和线程无关。
- **地下限定区**：精确列和粗列共用 `CavePolicy`；精确列额外检查密度扰动后的连续岩层覆土，粗列按基准高度保守裁剪。
- **生境共享**：树木、草本和薰衣草共用 `plant_site`（草面、坡度、洞口与空岛检查）。
- **缓存版本**：调整群系分布或高度后，同步核对 [store.rs](../../src/world/store.rs) 的生成语义版本和 [tile.rs](../../src/world/terrain/tile.rs) 的瓦片摘要版本。

## 已知限制

- `MC_PERSISTENCE` 只影响各群系内部的多八度起伏，不影响气候分区。
- 大步长远景瓦片可能漏掉沙丘、塔峰或空岛轮廓。
- 过渡带最大坡度受母体高差和过渡宽度共同制约；调整高程时需同步检查边界坡度。

## 验证

```bash
cargo test --locked -p terrain
cargo run --release --locked -p minecraft -- play --seed 42 --biome steppe
cargo run --release --locked -p minecraft -- capture --seed 42 --biome steppe --output captures/steppe.png
```

群系改动后同时检查四件事：大范围气候权重分布与碎片率、边界过渡坡度、各步长 LOD 与精确列误差、固定机位截图（过渡带种子见[游玩指南](../guide/play.md)）。历史实测见 [biome-results.md](../history/refactor/results/biome-results.md)。

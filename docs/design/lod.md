# 远景 LOD 与逐级聚合

**现行设计** · [文档导航](../README.md) · 相关：[存档](persistence.md) · [地形](terrain.md) · [方块与模型](blocks.md)

本页说明近景和远景如何共用已生成区块的体素派生数据、未生成区域如何复用算法瓦片缓存，以及按距离选级和按内容变化重算的规则。正式数据如何落盘见[存档](persistence.md)，地形生成算法见[地形](terrain.md)。

## 代码入口

| 要做的事 | 从这里开始 |
| --- | --- |
| LOD 步长与分层布局 | [src/lod.rs](../../src/lod.rs) |
| 近景网格生成、聚簇更新和绘制 | [建网器](../../src/world/mesher.rs)、[聚簇](../../src/render/cluster.rs)、[帧提交](../../src/render/frame.rs) |
| 远景瓦片调度、缓存与网格 | [src/world/terrain/tile.rs](../../src/world/terrain/tile.rs)、[scheduler.rs](../../src/world/terrain/tile/scheduler.rs)、[cache.rs](../../src/world/terrain/tile/cache.rs)、[mesh/joins.rs](../../src/world/terrain/tile/mesh/joins.rs) |
| 跨区块表面网格与无损叶节点 | [src/world/database/runtime/patches.rs](../../src/world/database/runtime/patches.rs)、[leaf.rs](../../src/world/database/runtime/patches/leaf.rs) |
| 算法瓦片缓存读写 | [src/world/database/runtime/generated.rs](../../src/world/database/runtime/generated.rs) |
| 远景瓦片 GPU 提交 | [src/render/tile.rs](../../src/render/tile.rs) |
| 森林代理摘要 | [src/world/terrain/tile/forest.rs](../../src/world/terrain/tile/forest.rs) |
| 离线追踪脚本 | [tools/lod_trace.py](../../tools/lod_trace.py) |
| 无窗口路线实测 | [src/world/database/runtime/scale.rs](../../src/world/database/runtime/scale.rs) |

## 核心机制

**LOD 1 是完整体素。** LOD 2 从叶节点提取上下外露面（忽略连续实心内部界面）；更粗一级覆盖四个直接子节点，沿用全局对齐的偶数采样点，把高度和上下材质一致的相邻区域合并成矩形。

**近景编辑按聚簇替换。** [世界提交](../../src/world/database/runtime.rs)成功后记录修改的区块坐标。[流式加载](../../src/world/streaming.rs)将它们与精化通知一并交给渲染器。每个通知使该区块及八邻页涉及的聚簇失效，每簇重新建网并整体上传，成功前继续绘制旧网格。步长 1 的贪心矩形受体素段边界约束，段索引用于剔除和绘制。[局部替换研究](../research/local-mesh-updates.md)的入口只在测试构建中可用。

- **近景与远景共用的叶节点**：`cache.sqlite` 的 `lod_patches` 深度 0 每区块一条记录（`MLLF` v2），无损保留列区间、材质与草本坐标。近景按需从中以步长 1/2/4/8 采样；远景自上向下取外露面。石台阶投影为一格石材，火把排除在高度合并之外；回到活动区后从体素段恢复特殊模型。
- **未生成区域的算法瓦片缓存**：仅当瓦片覆盖的全部采样位置（含共享边界与细分探针）都未生成时，才读写 `generated_tiles`（`MGTS` 与 `TILE_SUMMARY_VERSION`）。已有区块哪怕全空也优先采用真实数据；混合瓦片只缓存真实部分，未知部分按当前级直接采样，不写入整张算法瓦片。
- **按距离选级，按内容变化重算**：玩家在活动区修改只更新体素和空间修订号，不主动推算粗级。需要某级显示时，从目标级向下检查来源版本；命中即停止，未命中只补齐过期或缺失的直接子级。
- **发现未更新的修改**：检查覆盖范围内最新的**源数据**修订号（`spatial_revisions`），不能只看子缓存的写入时间。否则 LOD 1 已改而 LOD 2 未重建时，LOD 3 会误命中旧的 LOD 2。
- **版本与缓存复用**：`lod_patches` 按世界身份、恢复代次、空间修订号和节点坐标复用。算法瓦片按世界身份、生成语义版本、层级和坐标复用，有条数和单条体积上限，按写入顺序淘汰。缓存损坏或写失败时回退重新采样，不影响世界提交。
- **调度预算**：命名世界的瓦片任务用显式栈深度优先推进，每批限步数与时间目标，支持暂停恢复；同时在飞的批次数和预留内存有上限。只有完整且令牌有效的瓦片才能替换画面。

## 必须保持的约定

- 远景读取不激活区块，也不把算法估算值写成正式体素。
- 混合瓦片向上一级只提供真实网格部分，算法部分不参与父级真实网格聚合，以免后续无法干净地替换未生成区。
- 发布瓦片前核对来源版本和取消令牌，迟到的结果不能覆盖新数据。
- `cache.sqlite` 全部内容都可重建，清理后按需重算。

## 已知限制

- **水平漏采**：瓦片按固定顶点和探针采样，在大步长（层级 6/7）下可能跳过未落在采样点上的小型区块。
- **垂直截断**：`height_grid` 记录最高顶面，但分层网格 `layers` 每个采样点只保留最上方四段，第五段及以上的屋顶或悬挑会丢失几何。
- 混合瓦片仍需对未知位置重新采样。
- 实验性的三角形简化（`meshoptimizer`）和材质附图未接入游戏。

## 验证

```bash
cargo test -p minecraft --offline --locked saved_world_scale_route -- --ignored --nocapture --test-threads=1
cargo test -p minecraft --offline --locked saved_world_short_route -- --ignored --nocapture --test-threads=1
```

## 历史

网格对照实验、材质取色实验、折叠来源、编码占用和 P4 原型记录已归档至 [docs/history/lod/lod-experiments.md](../history/lod/lod-experiments.md)。

# 远景 LOD 与逐级聚合

**现行设计** · [文档导航](../README.md) · 相关：[存档](persistence.md) · [地形](terrain.md) · [方块与模型](blocks.md)

本页说明近景和远景如何共用已生成区块的体素派生数据、未生成区域如何复用算法瓦片缓存，以及按距离选级和按内容变化重算的规则。正式数据如何落盘见[存档](persistence.md)，地形生成算法见[地形](terrain.md)。

## 代码入口

| 要做的事 | 从这里开始 |
| --- | --- |
| LOD 布局、圆盘差分与远景选档 | [lod-core](../../crates/lod-core/src/lib.rs)、[demand.rs](../../crates/lod-core/src/demand.rs)、[tile.rs](../../crates/lod-core/src/tile.rs)、[固定路线](../../factory/lod/src/main.rs) |
| 视锥与分层深度剔除 | [视锥](../../crates/visibility-core/src/frustum.rs)、[CPU 判定](../../crates/visibility-core/src/hiz.rs)、[GPU 回读](../../src/render/hiz.rs)、[固定墙面](../../factory/visibility/src/main.rs) |
| 近景网格生成、聚簇更新和绘制 | [建网器](../../crates/mesh/src/mesher.rs)、[世界适配器](../../src/world/mesher.rs)、[聚簇](../../src/render/cluster.rs)、[帧提交](../../src/render/frame.rs) |
| 远景瓦片调度、缓存与网格 | [src/world/terrain/tile.rs](../../src/world/terrain/tile.rs)、[scheduler.rs](../../src/world/terrain/tile/scheduler.rs)、[cache.rs](../../src/world/terrain/tile/cache.rs)、[mesh/joins.rs](../../src/world/terrain/tile/mesh/joins.rs) |
| 邻接关系与外露侧壁 | [边缘槽](../../src/world/terrain/tile/mesh.rs)、[共享区间差](../../crates/mesh/src/side.rs)、[远山投影对照](lighting.md#远山投影工位) |
| 跨区块表面网格与无损叶节点 | [src/world/database/runtime/patches.rs](../../src/world/database/runtime/patches.rs)、[leaf.rs](../../src/world/database/runtime/patches/leaf.rs) |
| 算法瓦片缓存读写 | [src/world/database/runtime/generated.rs](../../src/world/database/runtime/generated.rs) |
| 远景瓦片 GPU 提交 | [src/render/tile.rs](../../src/render/tile.rs) |
| 进图顺序、首帧覆盖和离屏回放 | [加载阶段](../../src/app/loading.rs)、[覆盖统计](../../src/render/cluster/coverage.rs)、[存档回放](../../src/app/playback.rs) |
| 森林代理摘要 | [src/world/terrain/tile/forest.rs](../../src/world/terrain/tile/forest.rs) |
| 离线追踪脚本 | [tools/lod_trace.py](../../tools/lod_trace.py) |
| 无窗口路线实测 | [src/world/database/runtime/scale.rs](../../src/world/database/runtime/scale.rs) |

## 核心机制

**加载范围和选档。** `PageDisk` 按整数行区间枚举全量页或相对旧中心新增的页，交换中心可得到移出页。预生成使用同一个圆盘，按由近至远的方环顺序取页。`LodLayout` 负责距离带与滞回。游戏从瓦片摘要投影出实体高度范围、最大高度差和入口误差，核心直接借用摘要表选叶。近景只有在相交聚簇都可绘制时才完全接管一块瓦片。缺子或预算不足时优先保留可用父级覆盖。

**可见性。** 游戏将深度归约成分块的最近和最远值。`Capture` 使用同一帧的视图投影和包围盒构造可复用的遮挡快照。绘制时先核对视口、投影参数与几何代次，再按相机位移和各包围盒允许的半径判定。

**远景侧壁。** `mesh::exposed_side` 从本列实体段扣除邻列的有序遮挡段。已知空列露出整面，缺邻列时只封悬空层。近景接管的边界另由近远接缝处理。若只有相邻瓦片发生替换，[提交器](../../src/render/tile.rs)可在调度繁忙或达到帧预算时推迟显示接缝重建。[独立太阳投影网格](lighting.md#独立太阳投影网格)自行保留本瓦片的外缘截面。

**LOD 1 是完整体素。** LOD 2 从叶节点提取上下外露面（忽略连续实心内部界面）；更粗一级覆盖四个直接子节点，沿用全局对齐的偶数采样点，把高度和上下材质一致的相邻区域合并成矩形。

**近景编辑按聚簇替换。** [世界提交](../../src/world/database/runtime.rs)成功后记录修改的区块坐标。[流式加载](../../src/world/streaming.rs)将它们与精化通知一并交给渲染器。每个通知使该区块及八邻页涉及的聚簇失效，每簇重新建网并整体上传，成功前继续绘制旧网格。步长 1 的贪心矩形受体素段边界约束，段索引用于剔除和绘制。[局部替换和整理](../research/local-mesh-updates.md)由[建网工位](../../factory/meshing/README.md)驱动，游戏测试通过[离屏对照](../../src/render/cluster/local_update/overlay.rs)验收。

- **近景与远景共用的叶节点**：`cache.sqlite` 的 `lod_patches` 深度 0 每区块一条记录（`MLLF` v2），无损保留列区间、材质与草本坐标。近景按需从中以步长 1/2/4/8 采样；远景自上向下取外露面。石台阶投影为一格石材，火把排除在高度合并之外；回到活动区后从体素段恢复特殊模型。
- **未生成区域的算法瓦片缓存**：仅当瓦片覆盖的全部采样位置（含共享边界与细分探针）都未生成时，才读写 `generated_tiles`（`MGTS` 与 `TILE_SUMMARY_VERSION`）。已有区块哪怕全空也优先采用真实数据；混合瓦片只缓存真实部分，未知部分按当前级直接采样，不写入整张算法瓦片。
- **按距离选级，按内容变化重算**：玩家在活动区修改只更新体素和空间修订号，不主动推算粗级。需要某级显示时，从目标级向下检查来源版本；命中即停止，未命中只补齐过期或缺失的直接子级。
- **发现未更新的修改**：检查覆盖范围内最新的**源数据**修订号（`spatial_revisions`），不能只看子缓存的写入时间。否则 LOD 1 已改而 LOD 2 未重建时，LOD 3 会误命中旧的 LOD 2。
- **版本与缓存复用**：`lod_patches` 按世界身份、恢复代次、空间修订号和节点坐标复用。算法瓦片按世界身份、生成语义版本、层级和坐标复用，有条数和单条体积上限，按写入顺序淘汰。缓存损坏或写失败时回退重新采样，不影响世界提交。
- **调度预算**：命名世界的瓦片任务用显式栈深度优先推进，每批限步数与时间目标，支持暂停恢复；同时在飞的批次数和预留内存有上限。只有完整且令牌有效的瓦片才能替换画面。

### 进图和首帧

1. 标题页和直接启动共用[加载流程](../../src/app/loading.rs)。先用独立 HUD 呈现全屏动画，再打开世界。窗口继续处理事件，动画按时间刷新，两次刷新之间也可收取任务结果。
2. 先调度完整区块和外圈地表页。全部页面和存储事务完成后才创建世界渲染器，恢复存档累计时间并暂停计时。天空沿用实时游戏的分钟采样。
3. 生成近景聚簇并推进植被调度。近景接管范围稳定后，按当前视口、视距和大气可见度展开整圈远景树。等待全部请求、投影、接缝、上传重试和植被任务结束，检查当前代次的水平覆盖，再上传植被绘制计划。
4. 覆盖检查包含相机背后的目标根瓦片，每处都要有可绘制网格或该档明确的空列。边界顶点和细分探针不占本档面积。缺子级的临时父瓦片仍要等待。全部请求完成后，预算限制下保留的父瓦片可作为最终覆盖。离屏 `--converge-frame` 另要求未拒绝细分且几何连续稳定。
5. 首帧实际绘制天空、地形及当前开启的光照效果。交换链暂时不可用时重试，GPU 完成后恢复输入、计时和流式预算。发生存储错误，或全部队列清空后仍有覆盖缺口，会记录诊断并返回标题页。

## 必须保持的约定

- 远景读取不激活区块，也不把算法估算值写成正式体素。
- 混合瓦片向上一级只提供真实网格部分，算法部分不参与父级真实网格聚合，以免后续无法干净地替换未生成区。
- 发布瓦片前核对来源版本和取消令牌，迟到的结果不能覆盖新数据。
- `cache.sqlite` 全部内容都可重建，清理后按需重算。

## 已知限制

- **水平漏采**：瓦片按固定顶点和探针采样，在大步长（层级 6/7）下可能跳过未落在采样点上的小型区块。
- **垂直截断。** [摘要生成](../../src/world/terrain/tile.rs)用 `height_grid` 记录最高顶面，`layers` 按每列从下往上的顺序取前 `MAX_GRID_LAYERS` 段。超出上限的屋顶或悬挑会丢失几何。最高顶面本身无法恢复下方的空隙，见[山洞投影对照](lighting.md#独立太阳投影网格)。
- 混合瓦片仍需对未知位置重新采样。
- 实验性的三角形简化（`meshoptimizer`）和材质附图未接入游戏。

## 验证

[lod 工位](../../factory/lod/README.md)与 [visibility 工位](../../factory/visibility/README.md) 可独立核对选档和遮挡。真实存档路线使用下列命令。

```bash
cargo test --release -p minecraft --offline --locked saved_play_spawn_edit_move_reopen -- --ignored --nocapture
cargo test --release -p minecraft --offline --locked frontend_visual_smoke_capture -- --ignored
cargo test --release -p minecraft --offline --locked tile_upload_rollback_and_recovery_across_camera_jumps -- --ignored
cargo test -p minecraft --offline --locked saved_world_scale_route -- --ignored --nocapture --test-threads=1
cargo test -p minecraft --offline --locked saved_world_short_route -- --ignored --nocapture --test-threads=1
```

固定相机与时间核对游戏接入，等待网格及上传队列连续稳定后截图。对照两个版本时分别指定输出文件。

```bash
MC_VIEW_RADIUS=2 MC_LOAD_RADIUS=16 MC_FAR_RADIUS=1024 MC_OCCLUSION=1 MC_LIGHTING=classic \
  cargo run --release --locked -p minecraft -- capture --map door-study --seed 42 \
  --camera 8.5,16.62,12.5,0,-7.5 --time noon --resolution 640x360 --no-post \
  --converge-frame --wait 15 --output captures/module-split/current.png
```

## 历史

网格对照实验、材质取色实验、折叠来源、编码占用和 P4 原型记录已归档至 [docs/history/lod/lod-experiments.md](../history/lod/lod-experiments.md)。

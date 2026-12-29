# 性能优化记录（2026-12-20）

**历史记录** · [历史索引](../../README.md) · [当前进度](../../../status/progress.md)

本文只记录本轮性能分析与优化，不包含主菜单、加载界面、鞘翅或 F4 游离视角的功能说明。

## 测量环境与口径

- CPU：12th Gen Intel Core i5-12450H；GPU：NVIDIA GeForce RTX 3050 Laptop GPU 4 GB。
- 后端：Vulkan，驱动 591.86；`vsync=false`，实时窗口 1920×1080，FOV 70°。
- 世界：自然地形，种子 42，`detail=16`，`distance=192`，增强光照、阴影、Hi-Z 开启。
- 实时数据取 `play --seed 42 --metrics` 稳定后的一秒样本平均值；离线数据取 1280×720 的 12 秒 `capture`。
- 同一台机器连续运行会受 GPU 时钟和温度影响，因此同时记录帧数、区块吞吐和分项 CPU/GPU 时间，判断收益不只依赖单个 FPS 数字。

本地原始日志位于 `metrics/perf-live/`、`metrics/perf-opt1-live/`、`metrics/perf-final-live/` 和 `metrics/perf-*.log`。

## 基线定位

最初 1080p 实时采样中，平均帧时间 12.53 ms，但 CPU 侧 `mesh_ms` 为 9.48 ms、`upload_ms` 为 6.46 ms，GPU 总耗时只有 7.07 ms。主要开销并不在 GPU，而在主线程上传和远景瓦片更新：

- 远景存在约 1500 个叶瓦片；父瓦片细分时，周围叶子因邻居列表变化而整套重建。
- 前 4 秒约 3629 次瓦片重建中，约 2034 次只是邻居变化，字节量没有减少。
- 每个摘要发布都触发一次完整四叉树对账，并且 `near_changed` 时逐个重算全部瓦片的邻居、近景遮罩和世界接缝样本。
- 聚簇上传由 `queue.write_buffer` 同步写共享页；远景瓦片也逐块同步写入。
- 实时运行中每秒上传量可达百余 MB，上传与建网在低帧率阶段互相放大。

## 已保留的优化

### 1. 按时间派发地形任务

`src/app.rs` 的 `FrameBudget::for_elapsed` 从固定每帧任务数改为按时间换算吞吐目标：

- 完整区块约 512 个/秒；
- 地表区块约 4096 个/秒；
- 网格任务仍随帧数分配，低帧率时允许有上限的突发，并由主线程截止时间再次约束。

加载阶段使用单独预算：`full=128`、`surface=0`、`mesh=16`，主线程流式截止时间为 12 ms。这样任务吞吐不随帧率波动，也避免慢帧积压后一次补发过多任务。

### 2. 限制近景聚簇覆盖半径

`src/lod.rs` 新增 `NEAR_CLUSTER_MAX_RADIUS_BLOCKS = 1024`，更外层交给远景四叉树瓦片。此前默认视距下近景候选约 7200 个；限制后，全量收敛为 116965 个区块、近景聚簇约 97 MB、24 个共享页。该改动减少近景网格数量，也缩短初始加载后的主要生成压力。

### 3. 共享页上传改用暂存环

`src/render/mesh.rs` 新增 `SharedMeshPool::allocate_mesh_staged`，`src/render/mod.rs` 为渲染器增加 4 MB `wgpu::util::StagingBelt`：

- 实时聚簇上传走 `upload_cluster_staged`，一帧内多个聚簇共用一个传输命令缓冲；
- 远景瓦片也通过 `stage_tile_mesh` 写入暂存环，再一次性 `queue.submit`；
- 保留预览烘焙的同步直写路径；
- 替换同一瓦片键时复用原点 storage 槽位，减少 `OriginSlots` 回收与重新分配。

暂存环把多次同步 `queue.write_buffer` 的等待与分配合并为批量拷贝。强制写失败的 GPU 测试会验证预分配失败时新网格被延迟回收、旧瓦片整批恢复。

### 4. 远景调度改为增量展开

`src/world/terrain/tile/scheduler.rs` 拆开了“摘要版本”和“可见选择版本”：

- 新增 `queued` 集合，就绪堆不再重复放入同一瓦片；
- 新摘要发布时，`expand_published` 只检查该瓦片的细分条件并追加四个子任务，不再全量重建整棵 `requested` 树；
- `selection_revision` 只在根摘要完成、四个子摘要齐备，或视角、半径、近景覆盖改变时递增；
- `advance_view` 返回视角配置是否变化，`update_tiles` 在可见叶集合未变时直接跳过重选与 `enforce_2_to_1`。

这与原先每发布一个摘要就扫描整棵树的行为不同：后台完成普通子摘要时，不会再次触发全树选择。

### 5. 近景脏区与延迟邻居接缝

`src/render/cluster.rs` 在聚簇新增、替换或卸载时记录 `near_dirty_clusters`；`src/render/tile.rs` 只对与脏聚簇相邻的瓦片重算遮罩和世界接缝，其余瓦片复用已有的 `NearMask` 与 `TerrainJoin`。`NearMask` 与 `TerrainJoin` 增加了 `Clone/Copy`，避免重复分配。

摘要仍在后台批量生成时，只重建新瓦片和受近景变化影响的瓦片；仅邻居拓扑改变的旧瓦片继续使用当前接缝，并记入 `tile_deferred_neighbors`。调度器收敛后，每帧最多补齐 8 个延迟邻居瓦片，避免一次重建整圈叶子：

- 新瓦片、近景遮罩变化和世界接缝变化仍即时更新；
- 视角、半径和近景覆盖变化时只检查与被增删瓦片相接或重叠的叶子；
- `capture --converge` 与 `--converge-frame` 会同时检查 `tile_neighbors_settled()`，确保延迟接缝补齐后才判定收敛。

### 6. 加载与远处瓦片共享同一调度路径

`World::full_region_progress` 和 `Renderer::cluster_region_progress` 为加载界面提供真实进度；加载期间使用独立时间预算，不依赖固定帧数。该部分主要改善首屏等待时间的一致性，也为后续继续压缩加载耗时提供可观测口径。

## 实测对比

### 1080p 实时运行（15 秒窗口，稳定样本平均）

| 指标 | 优化前 | 第一轮调度/半径优化后 | 最终 |
| --- | ---: | ---: | ---: |
| 平均 FPS | 85.29 | 87.38 | **143.62** |
| 平均帧时间 | 12.53 ms | 11.90 ms | **7.44 ms** |
| 帧时间 P95 | 22.94 ms | 22.68 ms | **14.39 ms** |
| `mesh_ms` | 9.48 ms | 8.68 ms | **2.69 ms** |
| `upload_ms` | 6.46 ms | 5.86 ms | **1.58 ms** |
| 上传 P95 | 15.07 ms | 15.20 ms | **5.81 ms** |
| `render_ms` | 1.83 ms | 1.94 ms | 3.54 ms |
| GPU 主通道 | 4.53 ms | 4.62 ms | **3.86 ms** |
| GPU 总耗时 | 7.07 ms | 7.45 ms | **6.69 ms** |

最终平均 FPS 相比优化前提升约 68%，CPU 上传耗时下降约 76%，建网耗时下降约 72%。`render_ms` 上升是因为采样窗口内加载并绘制了更多区块和近景聚簇；GPU 总耗时仍低于 CPU 帧时间，当前剩余主要瓶颈开始转向 GPU 主通道和远端细节生成。

### 12 秒无窗口采集（1280×720，自然地形种子 42）

| 版本 | 帧数 | 已加载区块 | 待办区块 |
| --- | ---: | ---: | ---: |
| 最初基线 | 2373 | 25957 | 91008 |
| 第一轮优化 | 2137 | 40033 | 76932 |
| 最终版本 | **3619** | **43081** | **73884** |

最终版本相对最初基线帧数提升约 52%，同时间区块生成量提升约 66%。

### 完整收敛（`capture --converge-frame --wait 45`）

- 最终结果：`converged=true`，`stable=10/10`，`missing_blocks=0`，`pending_mesh=0`，`pending_upload=0`；共 116965 个区块、1373 个所需摘要全部就绪。
- 同一机位、约 25 秒窗口内从 6394 帧提升到 **7990 帧**，约提升 25%。
- 近景共享页约 97.3 MB / 24 页；远景共享页约 194.6 MB / 67 页。页数较早期版本有所上升，但常驻几何字节量基本不变，后续仍可单独优化页池回收节奏。

## 被回退的实验

以下改动经过实测后没有保留，避免后续审查误以为当前代码包含这些路径：

1. **把远景瓦片拆成核心地表与接缝两份网格**：邻居变化时只需重传接缝，实时上传字节从约 127 MB/秒降到约 55 MB/秒；但远景绘制批次近似翻倍，`render_ms` 上升，12 秒离线帧数从约 2700 降到约 2000，净收益为负，因此完整回退。
2. **每 100 ms 才刷新一次远景瓦片**：后台摘要会批量堆积，一次刷新需重建 39–145 个瓦片，出现 10–72 ms 的单帧尖峰；改为“生成期间延迟邻居，收敛后每帧 8 个补齐”。
3. **共享页池改为全局最佳适配 BTreeSet 索引**：分配查询变为 O(log n)，但游离区间被分散到更多页，远景页数从 60 增加到 65，额外占用约 20 MB 显存；本轮回退，保留原有按页首次适配和延迟回收逻辑。

## 验证

- `cargo test --locked`：**269 passed / 0 failed / 13 ignored**。
- `cargo build --release --locked`：通过。
- GPU 忽略测试 `render::tile::tests::tile_upload_rollback_and_recovery_across_camera_jumps`：通过，覆盖暂存上传失败后的整批回滚和恢复。
- `render::frame::snapshot_replays_frozen_submission_from_the_observer_camera` 与 `render::frame::snapshot_geometry_is_not_recullled_or_captured_for_the_observer`：通过，确认渲染提交快照相关回归未被破坏。
- 最终完整收敛截图：`captures/perf-final-converged2.png`，检查通过。
- 日志仍有既存的 `vs_sky` 缺少 `@invariant` 的验证警告，本轮没有新增 wgpu 验证错误。

## 审查入口

- `src/app.rs`：`FrameBudget` 与流式/加载预算。
- `src/lod.rs`：近景聚簇覆盖半径。
- `src/render/mesh.rs`、`src/render/mod.rs`：`StagingBelt`、共享页暂存上传、渲染器统计字段。
- `src/render/cluster.rs`、`src/render/cluster/coverage.rs`：聚簇上传批处理、近景脏区和覆盖进度。
- `src/render/tile.rs`：脏区筛选、延迟邻居预算、原点槽位复用、收敛判定。
- `src/world/terrain/tile/scheduler.rs`、`src/world/terrain/tile/scheduler/tests.rs`：增量展开与选择版本测试。
- `src/capture.rs`：等待延迟接缝完成后再判定截图收敛。

后续优先项建议转向 GPU 主通道（当前约 2.27M 三角形、主通道约 5 ms）和自然地形远景的生成精度；共享页页数和远景生成吞吐仍有继续压缩空间。

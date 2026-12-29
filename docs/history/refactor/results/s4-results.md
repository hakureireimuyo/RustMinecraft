# S4 异步流式、局部建网和背压记录

**历史记录** · [历史索引](../../README.md) · [当前进度](../../../status/progress.md)

[路线图](../world-render-refactor.md) · [S4 任务](../stages/s4-streaming.md) · [S3.5 记录](s3-5-results.md)

执行日期：2026-12-14。相关提交：`1f5b085`（异步流式调度）、`10fde8a`（异步建网与上传预算）、`87c2f65`（植被任务调度与热缓存基准）。

## 实现范围

### 1. 世界流式调度器（`src/world/streaming.rs`、`src/world/mod.rs`）

- `World` 的流式字段收敛为 `StreamState`，支持 `Async` 与受控测试用 `Manual` 两种后端；`advance_stream` 是非阻塞每帧入口，`stream` 保留同步兼容入口，`generate_batch`/`queue_entries` 保留给预览、bake 和工具。
- 需求集合按行区间增量更新：小幅移动只增删进入/离开的区域，移动超过 4 个区块、半径/算法变化或首次加载才重建需求集合。需求以 `Full` 全细节、`Surface` 粗精度分层，优先队列按精度层、距离中心和入队序号排序，并记录等待时间。
- 缓存读取和写入拆到独立有界 I/O 线程（请求队列 64 项）；计算任务在 Rayon 后台执行，主线程不等待整批磁盘/生成任务。任务令牌包含世界代次、任务号、位置和精度；瞬移、取消或配置变化后晚到的结果只累计 `dropped_stale`，不发布。
- 派发前预留内存额度（Full 64 KiB、Surface 16 KiB）并受最大在途数与 I/O 在途数限制；队列满时推迟任务并累计 `deferred_backpressure`。计算完成后按精度单调判断是否回写缓存；保存队列满时丢弃并累计 `cache_saves_dropped`，磁盘错误累计 `io_errors` 且不影响已发布地形。
- 流式统计与指标 CSV 新增在途、I/O 在途、预留峰值、过期丢弃、背压、保存丢弃和 I/O 错误列；不再用同步队列字段驱动游戏循环。

### 2. 网格局部快照与异步建网（`src/world/mesher.rs`、`src/render/cluster.rs`、`src/render/mod.rs`）

- `mesher` 提取 `MeshInput` 抽象，`World` 与新的不可变 `MeshSnapshot` 共用同一建网路径。快照复制目标区块、8 个邻居的表面页以及中心完整区块的必要时快照，保留有限预览世界“范围外为空”的语义。
- `Renderer::update` 不再同步建网：按预算从 `PartialCluster` 选取未完成分块，预扣快照字节额度（8 MiB 上限）后在 Rayon 上执行 `build_snapshot`；结果带回任务代次与分块号，渲染线程只接受当前代次且仍标记为在途的结果。旧结果不发布，额度在结果返回时归还。
- CPU 建网与 GPU 上传分离：完成的聚簇先进入 `pending_uploads`，按距离优先上传，受每帧 4 MiB 上传字节预算与 3 ms 上传时间预算限制；上传前保留退休网格继续绘制，直到新网格提交。失效或超范围时丢弃对应的待上传项并清理退休网格。
- `MemoryUsage`/指标 CSV 新增待上传聚簇与字节、在途建网数、建网预留与峰值列；`RenderStats` 继续区分 `mesh_build_ms`、`upload_ms` 和 `upload_bytes`。

### 3. 植被任务调度（`src/world/vegetation/scheduler.rs`）

- 新增 `VegetationScheduler`，把植被拆成特征描述、512×512 区域摘要和 64×64 近景实例三类任务；缓存键包含世界身份（种子、算法/高度摘要、生态版本）、区域/瓦片键、承载表面和摘要采样尺度。
- 摘要与特征任务不依赖精确页；实例任务受对应 64×64 瓦片的精确页就绪状态门控。页面失效会取消在途实例、释放预留额度并清除该瓦片的已发布实例；精确页恢复后重新派发。取消近景实例不会删除仍在使用的远景摘要。
- 与地形调度器同构地支持异步/手动执行器、在途与内存额度、每类任务每帧预算、按距离优先与等待饥饿提升、世界代次/任务令牌校验。切换种子会清空已发布摘要、实例和发布计数并递增代次；晚到的旧种子结果只计入 `dropped_stale`，不会发布。
- `World` 持有默认植被调度器（自然地形使用 `LavenderSource::natural(seed)`，固定场景为空源），提供 `vegetation()`/`vegetation_mut()`/`set_vegetation_source()` 接口。植被结果尚未接入渲染实例批次，视觉消费按路线图留给 S7。

## 测试与数值

```powershell
cargo test --locked
cargo check --locked --features rerun
cargo test --release --locked hot_cache_scheduler_benchmark -- --ignored --nocapture
cargo run --locked -- capture --mode play --seed 42 --camera 0,300,0,0,-15 --resolution 320x180 --wait 2 --output <临时路径>
```

结果：`cargo test --locked` 为 **156 passed / 0 failed / 6 ignored**；`cargo check --locked --features rerun` 无警告；无窗口流式 capture 输出 320×180 PNG（59,274 字节），临时截图已删除。

新增/更新的验收覆盖：

- 地形调度器：旧结果与取消任务不发布；粗 Surface 升级 Full 通知依赖方；队列饱和触发背压并最终收敛；100 次瞬移后在途数、预留额度和待办有界；磁盘读写失败不破坏已发布地形。
- 网格快照：`snapshot_build_matches_direct_mesh_build` 在 step=1/4 下比较直接建网与快照建网的面数、四边形、空洞、索引、分段计数和顶点，结果一致。
- 植被调度：
  - 花田边缘故意阻止精确页时，摘要和特征先发布，实例发布数为零；摘要与同步参考完全一致。解除延迟后，边缘瓦片实例向量与同步参考 `instances_in` 完全相同，键唯一且稳定排序，待办归零。
  - 切换种子后，晚到的旧摘要/旧实例/旧特征结果全部丢弃（`dropped_stale = 3`），新身份发布计数从零开始且所有发布键都带新身份。
  - 精确页失效取消在途实例并归还额度，恢复后实例与参考一致。
  - 100 次远距离瞬移中在途数、预留额度、优先队列、待办和缓存均保持有界；最终视图收敛到零待办、零在途、零预留。

### 性能观测

- release 热缓存移动调度基准（本机，300 次交替移动热区块，`advance_stream` 主线程耗时）：**P50 0.010 ms / P95 0.098 ms / P99 0.470 ms**，低于 S4 的 2 ms 初始目标。
- 上传与 GPU 等待分列在 `upload_ms`/`upload_bytes`/`pending_uploads` 与 GPU 时间戳；本轮环境没有单独记录 GPU 等待分布，留待 S6 共享缓冲和可见性阶段按基准机补测。

## 剩余风险与下一阶段依赖

- 植被调度器已有预算、取消和发布语义，但渲染器尚未绘制植株实例或远景覆盖层；S7 接入实例批次后需要再跑花田跨距离画面验收。
- `LavenderSource` 仍是 S3.5 的解析支撑与测试遮罩原型，尚未接入真实地形支撑层；精确页门控当前由调度器接口显式标记，后续 S5/S7 应与世界精度页状态直接联动。
- 网格上传预算以 CPU 侧 `PartialCluster::byte_size()` 估算，尚未包含 GPU 队列内部复制时间；实际设备上的上传长尾需要 GPU 时间戳和 S6 缓冲池验证。
- 旧世界存档与缓存仍按 S3 决定不迁移；S4 没有改动持久化格式。

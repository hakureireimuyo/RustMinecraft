# S6 共享 GPU 缓冲与可见性记录

**历史记录** · [历史索引](../../README.md) · [当前进度](../../../status/progress.md)

[路线图](../world-render-refactor.md) · [S6 任务](../stages/s6-gpu.md) · [S5 记录](s5-results.md)

执行日期：2026-12-14。前置提交：`c3e3efc`（S5 文档）。

## 实现范围

- 提交 `7150349`、`9d871a9`：新增 `RangePool` 分页范围分配器与 `SharedMeshPool`，近景聚簇和远景瓦片都改用共享顶点/索引页。
  - 分配句柄携带页号、页内偏移、长度和代次；支持对齐、最近适配、合并空闲区、多页扩展和失败回滚。
  - 替换时先分配新范围，旧范围延迟 2 帧回收；`capture` 输出 used/peak、碎片率和页数。
  - `capture` 日志可直接核对峰值和碎片，不依赖估算。
- 提交 `b72bf52`：把聚簇和瓦片的原点移入全局只读 storage buffer。
  - WGSL 的 `cluster_origins` 改为 storage array，顶点入口用 `@builtin(instance_index)` 取原点；group 2 每个 pass 只绑定一次。
  - `OriginSlots` 维护活跃槽位和 free list；网格退休/移除/清空时释放槽位，槽位可复用。
  - `draw_indexed` 使用单个实例范围，去掉每个对象单独创建 origin uniform 和 bind group 的开销。
- 提交 `f535860`：CPU 可见列表按批次键排序，并缓存整页绑定。
  - `DrawRun` 的排序键为管线、材质批次、池、顶点页、索引页和页内索引偏移；当前地形是单图集管线，材质批次键预留给后续多材质/植被。
  - 同一页上的绘制直接用整页绑定加 `base_vertex` 和页内索引偏移提交，不再每个网格重绑 vertex/index buffer。
  - F3、日志和 `capture submit` 增加 draw 数、页绑定次数和主线程提交 P95。
- 提交 `76b4957`：Hi-Z 快照绑定相机投影、视口和几何代次。
  - `CameraBinding` 记录视口、`fov_y`、近/远裁剪面；投影或视口变化时旧快照不参与遮挡剔除。
  - `geometry_generation` 在聚簇/瓦片网格新增、替换、移除和清空时递增；旧几何的遮挡结果不会用于新几何。
  - 冻结视角采样改用实际的冻结相机；位移计算不再把冻结视角特判为 0，避免拿普通视角快照剔除冻结画面。
  - 新瓦片/新单元天然不在快照 ID 表中；瞬移超出快照眼点位移半径；近裁剪面相交、视锥外或深度查询无可信阻挡时均保守可见。
  - 深度方向保持与主 pass 一致：主深度 `Less` + 清 1.0，Hi-Z 取最小值作为近深度、最大值判断整块阻挡是否更近。
- 提交 `fc6798e`：远景瓦片 GPU 上传失败时保留原有已绘制覆盖。
  - 先基于旧表构建候选；任一瓦片分配失败就回滚本次新增的上下页范围、恢复旧瓦片和旧父级，并暂停同一视角/版本的重复尝试。
  - 只有整次提交成功后才退休被替换的旧瓦片和旧父子覆盖。

## 验证与数值

```powershell
cargo test --locked
cargo check --locked --features rerun
cargo test --release --locked render::hiz::tests::gpu_depth_capture_returns_visibility_without_a_window -- --ignored --exact
cargo run --release --locked -- capture --mode play --seed 42 --camera 0,300,0,0,-15 --wait 12 --converge --resolution 1280x720 --output captures/s6-4096.png
MC_FAR_RADIUS=8192 cargo run --release --locked -- capture --mode play --seed 42 --camera 0,300,0,0,-15 --wait 25 --converge --resolution 1280x720 --output captures/s6-8192.png
```

结果：`cargo test --locked` 为 **182 passed / 0 failed / 6 ignored**；`cargo check --locked --features rerun` 通过；无窗口 GPU Hi-Z 回读测试通过；两次 release capture 收敛且无 wgpu 验证错误。

### 实测（release，RTX 3050 Laptop / Vulkan）

| 远景半径 | 收敛瓦片 | 帧数 | draw | 页绑定 | 剔除 CPU | 提交 P95 | cluster 池 used/峰值/碎片/页 | tile 池 used/峰值/碎片/页 |
|---|---:|---:|---:|---:|---:|---:|---|---|
| 4096 | 572/572 | 144 | 91 | 7 | 0.03 ms | 0.54 ms | 3.1 MiB / 3.1 MiB / 0.000 / 2 | 39.3 MiB / 39.3 MiB / 0.500 / 11 |
| 8192 | 3072/3072 | 771 | 694 | 68 | 0.21 ms | 1.05 ms | 34.5 MiB / 34.5 MiB / 0.090 / 9 | 197.6 MiB / 197.6 MiB / 0.836 / 53 |

8192 观测：`chunks=2949 full=1257 surface=1692 far_tiles=637`，`coarse=1.000 target=1.000 max_error_blocks=159`。

4096 的 640×360 冒烟另测 483 帧，`draws=376 binds=35 cull_ms=0.06 submit_p95_ms=0.68`；页绑定次数与池页数同量级，远低于逐网格绑定。

## 设计决定

- 保留直接 `draw_indexed`。wgpu 30.0.2 提供 `draw_indexed_indirect`、`multi_draw_indexed_indirect(_count)`，但 `first_instance` 非零受 `INDIRECT_FIRST_INSTANCE` 能力限制，multi-draw 也需设备/后端能力检查。当前主线程提交 P95 只有约 0.5–1.1 ms，CPU 提交不是瓶颈，没有证据值得引入间接绘制或计算剔除的复杂度。
- 共享池按需扩页，不设置固定显存上限；单页 4 MiB 上限内的网格都能成功分配。分配失败路径已具备回滚和父级兜底，但全局 VRAM 预算留给后续按设备限制统一接入。
- 旧存档、旧网格缓存和旧 GPU 布局不做兼容迁移。

## 剩余风险与后续

- 植被实例批次尚未接入渲染器：S3.5 已有 CPU 稳定实例/摘要调度器，但当前渲染只画近景聚簇和 S5 远景瓦片，花田实例与覆盖纹理留给 S7 的植被表示与混合阶段；届时需沿用本阶段的共享缓冲、稳定 ID 和批次排序约束，并补 `实例缓冲占用为零` 的远景覆盖档断言。
- 真实合成地貌在 8192 低角度地平线的轮廓误差、空岛竖直侧壁还需继续做画面验收；本阶段验证了缓冲、可见性和回收路径。
- 池碎片率在 8192 为 0.836（tile 索引池更明显）；当前依赖按内容指纹复用范围，若后续碎片影响峰值，可在后台整理空闲范围或按尺寸分级分配。

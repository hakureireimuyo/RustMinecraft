# S3.5 分层生态生成与植被 LOD 记录

**历史记录** · [历史索引](../../README.md) · [当前进度](../../../status/progress.md)

[路线图](../world-render-refactor.md) · [S3.5 任务](../stages/s3-5-vegetation.md) · [S3 记录](s3-results.md)

执行日期：2026-12-14。前置提交：`08c46d8`（S3）。

## 实现范围

- 新增 `src/world/vegetation.rs` 与 `src/world/vegetation/tests.rs`，提供纯 CPU 的薰衣草花田查询原型：
  - 稳定键 `FeatureKey`、`PlantKey` 与 FNV + SplitMix64 哈希流，分别派生存在性、形状、域扭曲、疏密、外观与植株参数；与遍历顺序、线程数和分区方式无关。
  - `WorldRect` 半开矩形、`FeatureDescriptor` 椭圆/矩形特征、连续域扭曲（默认幅度 24、波长 96）、边界权重 `1 - smoothstep(0.75, 1.0, d)` 和局部疏密变化。
  - 地表层 `SurfaceKey`（主地表、空岛、洞顶）与 `SupportProfile`：主地表缓坡、承载高度和坡度适宜度、空岛下方净空判断；薰衣草原型只接受主地表草地。
  - 测试生态遮罩 `ExclusionMask`：道路线段、水域椭圆、岩石椭圆和低透光林冠；道路/水域/岩石保留率为 0，林冠保留率 0.08。
  - `VegetationSource` 契约的完整实现：`features_in`、`sample_point`、`summarize_area`、`instances_in`。
  - 区域摘要按自适应 2×2 → 4×4 分层采样，累计覆盖面积 `W`、高度一阶/二阶矩和线性颜色矩，支持按面积加权的 `VegetationSummary::merge`，并记录采样数、细化次数、误差和预算截断标记。
  - 近景实例使用全局对齐的 2 方块抖动网格，半开范围归属唯一，按 `PlantKey` 稳定排序并输出唯一键。
  - 自然模式按 512×512 区域、每区域 2 个候选槽生成按种子的花田；测试模式可加入显式夹具特征。
  - 摘要结果携带 `instance_requests` 和 `chunk_requests` 统计，当前均为 0，明确区域查询不请求精确区块或单株生成。

- `src/world/terrain/tests.rs` 与 `src/world/tests.rs` 加入验收夹具验证。

## 测试与数值

```powershell
cargo test --locked
cargo check --locked --features rerun
cargo test --release --locked vegetation_summary_benchmark -- --ignored --nocapture
```

结果：`cargo test --locked` 为 **146 passed / 0 failed / 5 ignored**；`cargo check --features rerun` 通过。

覆盖的验收行为：

- 固定矩形满覆盖：64×64 查询内 16×16 矩形花田覆盖率为 **0.0625**；查询中心点在花田外仍能通过 `features_in` 命中。
- 种子 42、中心 `(1024,1024)`、半径 `240/130`、旋转 37°、密度 0.75 的主花田夹具：
  - 主花田冷摘要覆盖率 **0.1897**，热合并摘要 **0.1897**，密集参考遮罩 **0.1899**（差约 0.02 个百分点，门槛 ≤5 个百分点）；32×32 降采样二值化轮廓 IoU **0.9861**（门槛 ≥0.90）。
  - 摘要采样数 **9520**、细化 **339** 次（512×512 范围、16 方块足迹，冷摘要）。
- 道路、水域、岩石内部实例为零；林冠中心密度降到约 0.06；错误承载层（空岛、洞顶、错误 `top_y`）的采样和实例均为零；空岛上方的地面花田仍正常检出。
- 整片、2×2 分块、反向分块、四线程和卸载重载后的实例向量（按稳定键排序）完全一致，重复实例为零；跨四瓦片角点的花田无遗漏、无重复。
- 自然模式覆盖负坐标、跨区域特征、查询矩形不包含花田中心仍能发现特征，重载后摘要数值按位一致。
- 样本预算 100 时正确返回 `truncated = true`，样本数不超过预算。
- 远景摘要的 `instance_requests == 0`、`chunk_requests == 0`。

### 性能观测（release，RTX 3050 Laptop / 本机 CPU）

`vegetation_summary_benchmark`：512×512 范围、footprint 8、冷摘要 80 次，**P50 4.37 ms / P95 4.71 ms**，每轮约 35,888 个点样本；同范围近景实例 12,330 株，生成约 **8.66 ms**。

## 剩余风险与下一步

- 本阶段是 CPU 原型：地形支撑使用缓坡解析模型和测试遮罩，尚未把 `VegetationSource` 接入实际 `Terrain::generate_surface`、S4 调度预算或渲染实例批次；跨距离画面验收按路线图留给 S7。
- 自然花田目前按固定 512×512 区域和两个槽生成，未实现物种竞争、重叠生态合并后的多物种打包和细粒度缓存；S4 负责取消、乱序、缓存引用释放和预算限制。
- 区域摘要使用固定最大样本预算与自适应两档采样；后续可在 S4/S5 加入子摘要归并误差预算与 GPU 覆盖纹理打包。

---

下一阶段 [S4 异步流式、局部建网和背压](../stages/s4-streaming.md)

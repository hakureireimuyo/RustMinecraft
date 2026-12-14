# S2 稀疏立方体与尺寸实验记录

[路线图](../world-render-refactor.md) · [S2 任务](s2-sections.md) · [S1 记录](s1-results.md)

执行日期：2026-12-14。前置提交：`e6bc561`（S1）。

## 实现范围

- `src/world/chunk.rs`：
  - `BitMask`：低位在前、按字分块，支持空图、全满图、层 63、跨字计数，所有层号写入前检查。
  - `CubeBlocks::Uniform(BlockId)` 与 `CubeBlocks::Dense(Box<[BlockId]>)`，构造/验证长度与索引；均匀块和空层不分配稠密数组。
  - `SectionColumn`：维护 `known` / `occupied` / `materialized` 三个位图和按层号升序的物化立方块；`occupied ⊆ known` 只通过类型方法改变；非空未物化时 `get` 返回 `None` 由调用方回查精确列。
  - `Chunk` 改为保存精确 `SurfaceChunk` + 16³ `SectionColumn`，不再无条件分配 16×512×16 稠密数组；保留未物化回查、按层物化与 `materialize_all_occupied`。近景完整区块通过 `from_surface_ready` 物化已知非空层，空层与纯石均匀层保持零稠密分配。
- `src/world/surface.rs`：新增 `clipped_solid_runs(column, y0, y1)`，只遍历 `[max(start,y0), min(end,y1))`，材质仍用原始 `SolidSpan.end` 计算，避免截断后把地下泥土误算成草顶。
- `src/world/mesher.rs`：新增 `YRange`、`build_mesh_range` / `build_loaded_mesh_range` 和 `mesh_spans_range`；区间裁剪只限制输出所有权，遮挡与 AO 仍查询真实邻域；保留现有 16 高剔除分段。
- `src/world/chunk/tests.rs`（独立测试文件）：覆盖位图边界、立方块长度/索引、SectionColumn 状态不变量、空层/均匀层零分配、草顶裁剪、16³/32³/64³ 尺寸对照与基准。

## 正确性与场景覆盖

- 逐块查询在 16³、32³、64³ 三种粒度下与精确 `SurfaceChunk` 完全一致；外露面集合按世界坐标、方向和方块 ID 摘要比较也一致。
- 场景覆盖：空列、纯石、树冠、跨 Y=32/64 的洞穴与草顶、浮岛底面、负坐标区域、棋盘格空列。
- 空层其位图为已知非空=0，`materialize` 被拒绝且 `cube_bytes` 不增加；均匀立方块使用 `Uniform`，`byte_size = 0`。
- 裁剪测试验证草地 `[0,66)` 在 `[48,64)` 裁剪后 63 仍为泥土，不能重算出草顶。
- 范围建网测试验证各 Y 区间合并后的四边形（含方块 ID、AO 打包和位置）与完整网格按所有权筛选完全一致；纯石 16³ 区块仍生成六个外表面。

## 尺寸实验结果

命令：

```powershell
cargo test --release --locked section_size_benchmark -- --ignored --nocapture
cargo test --release --locked fixed_mesher_workload_benchmark -- --nocapture
```

实验区域：种子 42 的 `Natural` 精确页，36 页（含边界），内容区域 4×4 页、Y `[0,128)`，共 524,288 方块；外露单位面 12,092，摘要 `0xf954e4ca9963858c`。

| 方案 | 物化立方块 | Uniform / Dense | 物化提交 | 立方块字节 | 峰值驻留 | 整区重建 | 每百万方块 | 任务 P95 / P99 | 相对原稠密 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 原实现（精确页全量 16×512×16 稠密） | — | — | — | 4,194,304 B | 4,354,192 B | 0.41 ms | 0.79 ms | — | 基线 |
| 16³ | 128 | 67 / 34 | 101 | 278,528 B | 438,416 B | 1.11 ms | 2.12 ms | 11.9 / 18.9 µs | 峰值约 -90% |
| 32³ | 16 | 8 / 6 | 14 | 393,216 B | 553,104 B | 1.45 ms | 2.76 ms | 146.8 / 146.8 µs | 峰值约 -87% |
| 64³ | 2 | 1 / 1 | 2 | 524,288 B | 684,176 B | 2.41 ms | 4.60 ms | 1928.3 / 1928.3 µs | 峰值约 -84% |

说明：
- `pass_ms` / `每百万方块` 是收集精确页并物化目标粒度立方块的时间；`任务 P95/P99` 为每个立方块收集+物化任务的长尾；`峰值驻留` 含精确页与块存储估算。
- 32³、64³ 相对 16³ 在内存峰值与单任务长尾均落后超过 10%，且 64³ 单任务接近 2 ms；按路线图要求选择 **16³ + 按层物化** 作为当前默认，保留按需展开接口，不引入 Palette。

## 已知回归与处理

- `fixed_mesher_workload_benchmark` 在本轮由 S0 基线约 112.1 µs/build 升至约 207.0 µs/build（几何完全一致：`(1109, 597, 0, 2388, 3582)`）。原因是 AO 热路径从单一直达数组改为 SectionColumn 位图 + `CubeBlocks` 间接读取；收益是工作集峰值从 4.35 MB 降至 438 KB（约 -90%），且空层/均匀层零稠密分配。当前保留稀疏方案作为后续 S6 GPU/内存优化的基线，并在结果文档中记录该回归；后续若长尾预算不足，可在不改变 SectionColumn 真值的前提下为 AO 增加临时稠密视图。
- 未引入 Palette：当前 16³ 的稠密/均匀对比已满足内存目标，等 S3 高度扩展后再测 1/2/4/8 bit 调色板。
- 未把 mesher 改成直接消费 32³/64³ 网格：本轮验证了粒度选择与数据所有权，网格仍按 16 高分段输出并与完整网格对拍；S5 远景瓦片复用该布局。

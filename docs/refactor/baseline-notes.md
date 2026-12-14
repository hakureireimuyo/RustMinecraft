# 现有实现与风险定位

[路线图](../world-render-refactor.md) · [S0 基准](s0-baseline.md)


| 路径 | 已核实的行为 | 改动依据 |
|---|---|---|
| [settings](../../src/settings.rs)、[config](../../src/config.rs)、[LOD](../../src/lod.rs) | 默认 `detail=16`、`distance=96`，上限 192。网格步长 1/2/4/8/16，生成步长上限 8。默认 `generation_lod=false` | `natural` 远处也生成精确列。先测 `generation-lod`，保护显式选择的算法 |
| [streaming](../../src/world/streaming.rs)、[app](../../src/app.rs) | 超出 4 区块容差后重建圆形队列。Rayon 批次在调用方收集，随后写缓存。流式预算 3 ms | 单批计算和磁盘访问可能越过截止时间。按帧测长尾 |
| [chunk](../../src/world/chunk.rs)、[surface](../../src/world/surface.rs) | `Full` 同时有 `Vec<u16>` 和多层 `SolidSpan`。`Surface` 只保留列区间 | 单个完整柱为 16×512×16×2 B = 256 KiB。直接升到 2048 为 1 MiB，远景当前已有压缩 |
| [mesher](../../src/world/mesher.rs) | `mesh_spans` 是主要路径。`coarse_columns` 合并区间，区块边缘保留源列，逐层网格高 16 | 16×16 的边框占 60 个位置。即使步长 16 也会遍历水平格。稀疏源列可能由多个位置共享 |
| [cluster](../../src/render/cluster.rs)、[frame](../../src/render/frame.rs) | 4×4 水平区块组成聚簇。逐次从中心找可建网聚簇，每帧最多 4 区块和约 3 ms，旧网格放入 `retired` | 旧网格保留值得沿用。独立顶点、索引和原点绑定随聚簇数量增加 |
| [Hi-Z](../../src/render/hiz.rs)、[遮挡](../../src/world/occlusion.rs) | 已有分段包围盒和深度快照，Hi-Z 采集间隔 500 ms | 扩大尺度后需验证旧快照在移动、替换、洞口处的保守性 |
| [材质](../materials.md)、[纹理](../../src/texture/mod.rs)、[材质着色](../../shaders/material.wgsl) | 已有按面材质、纹理数组、视差、法线、AO、GGX 和自发光。三组纹理共用字节平均 Mip | 先排除缺失材质，再测远处暗化、斜视模糊、叶片稀疏和高光闪烁 |
| [阴影](../../src/render/shadow.rs)、[方块着色](../../shaders/chunk.wgsl)、[后处理](../../shaders/post.wgsl) | 三级 2048²，半径 112/384/1024，四次比较采样。上传非空聚簇会使所有级联失效。已有 HDR、Bloom、FXAA | 新地形可使阴影频繁重绘。当前距离雾向单一天空颜色混合 |

## 现有预算的量级

令旧半径为 `r`。队列计数为整数点 `x²+z² ≤ (r+1)²` 的数量。建网计数为满足 `16(x²+z²) ≤ (r−3)²` 的聚簇数乘 16。按静止相机、冷网格、每帧一次更新、恰好 60 FPS、每帧做满四块估算。

| 旧半径 | 世界半径 | 队列位置 | 候选建网区块 | 理想铺满时间 |
|---:|---:|---:|---:|---:|
| 96 | 1536 | 29,525 | 27,088 | 112.9 s |
| 192 | 3072 | 116,965 | 112,272 | 467.8 s |
| 256，假设放宽上限 | 4096 | 207,465 | 201,296 | 838.7 s |

以上估算针对整圈建网。首屏出现时间、可见轮廓覆盖时间和全部精度收敛时间分别计量。实际可达边缘还受邻居、相机在聚簇内的位置及加载余量影响。调度、GPU 和 I/O 的实际占比留给 S0 测量。

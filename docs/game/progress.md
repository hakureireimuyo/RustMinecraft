# 当前开发进度

**当前进度** · [文档导航](../README.md)

2026-12-21 更新云系与地形。其余阶段沿用 2026-12-16 的记录（基线 `9da5b66`）。

## 当前工作

| 主题 | 已落地 | 待办与依据 |
| --- | --- | --- |
| 世界持久化 | 当前仍使用 `.world`、`state.bin` 和区域缓存 | [P1 世界头原型](persistence.md#p1-世界头原型)已验证事务、锁与进度恢复，[P2 区块事务](section-persistence.md#p2-区块事务原型)已验证增量保存与恢复，[P3 活动区域](section-persistence.md#p3-活动区域原型)已验证同步加载、修改与冻结，待接异步调度和离线转换 |
| 逐级 LOD | [P4 逐级网格缓存](lod-storage.md#p4-逐级网格缓存原型)已验证真实区块按需合并、跨会话复用和缓存失败恢复，[有损对照](lod-storage.md#p4-有损简化与上下表面)已测单节点成本，[三角形追踪](lod-storage.md#追踪侧面倾斜与表面自交)已区分侧面倾斜、共面重叠与顶底面相交 | [逐级网格实验](lod-storage.md#网格对照实验)已测锁边代价，[材质实验](lod-storage.md#远景表面材质实验)对比逐面与烘焙，[三维对照](lod-storage.md#三维表面取色对照)已检查错层和颜色误差，[折叠实验](lod-storage.md#折叠来源与边界预算)已测来源和锁边下限，[边界实验](lod-storage.md#逐级边界和跨级过渡带)已测逐级轮廓与独立过渡带，[存储实验](lod-storage.md#网格编码与数据库占用)已测三级网格编码与 SQLite 页开销，[材质传递](lod-storage.md#逐级传递真实材质)已测逐面错配和细线丢失，[局部附图](lod-storage.md#三维表面的局部附图)已验证轴向分离，[混合材质成本](lod-storage.md#保留材质边界与附图的合计成本)已对比网格和附图总量，[合面前估算](lod-storage.md#合面前估算附图收益)已测 32 组样本，[三角形重采样](lod-storage.md#三角形局部颜色的逐级重采样)已测斜面成本与细线扩散，[共享顶图](lod-storage.md#多个三角形共享顶面颜色)已测单层表面，[斜面 UV](lod-storage.md#斜面纹理投影对照)已测拉伸与共享边连续性，[接缝色差](lod-storage.md#接缝色差与平均色)已测合成纹理，待测本地材质和运行时调度 |
| 地形生成 | [生成库](mc-terrain.md)按地貌归集精细与简化规则，水域先塑形再填水 | 粗格点漏采与摘要层数仍限制远景覆盖。回归范围见[提交台账](../agent-changes.md) |
| 天空与云层 | [增强天空](cloud-system.md)绘制二维远云。已移除停用的近景云和云影 | 按固定机位复核天气与光照。云类分布见[候选方向](future.md#天气与云系) |
| 自然地形 | 六个群系独立调参，已新增干草原与独立 `dry_grass` 方块材质。已删除群系专用纹理调色。新增 `--biome` / `MC_BIOME` 单群系调试参数与存档版本 3 | 验证干草原的画面与边界。[设计与资料](biomes.md) · [两轮实测](../history/refactor/results/biome-results.md) · [早期地貌](../history/refactor/results/terrain-history.md) |
| 植被 | 树木、草本和薰衣草共用 `plant_site`。树木生成体素与远景林地，草本和花田生成实例及摘要 | 已知近景草本面片轮廓明显，部分草坡侧面保留鲜绿色。连续移动体验待实机反馈 |
| 多尺度 LOD | 已完成 P1–P6，包含洞口漏采、树冠裁剪和往返飞行复测 | 补连续移动逐帧深度检查，比较驻留内存、GPU 页数和上传量。[过程与复测](../history/refactor/results/process-lod.md) · [R1 修复记录](../history/refactor/results/r1-repair-plan.md) |
| 增强光影 | 背光、大气、曝光与屏幕空间接触遮蔽已接入 | 按[固定机位](enhanced-lighting.md)复核背光、大气、[远云](cloud-system.md)和曝光。坡面亮点待补薰衣草材质 |
| 性能优化 | 时间预算、近景半径上限、共享页暂存上传、增量瓦片调度与延迟接缝 | 复测数据、回退方案与审查入口见[性能优化记录](../history/refactor/results/performance-optimization.md)；后续重点转向 GPU 主通道和自然地形远景生成成本 |

## 阶段进度

[阶段设计与实测对照](../history/README.md) · [验收协议](acceptance.md)

| 阶段 | 状态 | 说明 |
|---|---|---|
| S0 可复现基准 | 资源已复核 | 仓库默认包及显式包均绑定 6/42，解码失败 0，见 [R1 复测](../history/refactor/results/r1-repair-plan.md) |
| S1 坐标与世界尺度 | 完成 | 方块半径、缓存锚点与远景坐标；见 [s1-results.md](../history/refactor/results/s1-results.md) |
| S2 稀疏立方体与尺寸实验 | 完成 | `SectionColumn`、16³/32³/64³ 对照；见 [s2-results.md](../history/refactor/results/s2-results.md) |
| S3 高度与存档 | 完成 | 512/1024/2048、存档和缓存隔离；见 [s3-results.md](../history/refactor/results/s3-results.md) |
| S3.5 分层生态生成与植被 LOD | 完成（数据层） | 稳定特征/植株、摘要、实例调度原型；见 [s3-5-results.md](../history/refactor/results/s3-5-results.md) |
| S4 异步流式与背压 | 完成 | 取消、版本、预算、背压；见 [s4-results.md](../history/refactor/results/s4-results.md) |
| S5 四叉树远景与连续 LOD | 静态机位和回滚测试通过 | 已验证瞬移、折返、上传失败恢复，待连续移动逐帧深度检查，见 [R1 复测](../history/refactor/results/r1-repair-plan.md) |
| S6 共享 GPU 缓冲与可见性 | 完成 | 分页共享池、原点 storage、页排序绑定、Hi-Z 相机/几何代次、回收；见 [s6-results.md](../history/refactor/results/s6-results.md) |
| S7 材质与植被绘制 | 部分完成 | 已接入材质过滤和植被实例。待验证承载面与精确页依赖，补覆盖纹理、颜色补偿、植被投影及距离矩阵验收 |
| S8 阴影与大气 | 部分完成 | 植被已接收级联阴影，天空、地形和植被已共享大气计算。待验证分级更新、投影物变化与缓存失效 |
| S9 光场与反射 | 原型 | CPU 压缩光场已有单测。先验证跨块传播和移除光源，再接入世界与渲染，环境反射待做 |
| S10 时间稳定性与可选增强 | 部分完成 | 已接入接触遮蔽，动态云影已移除。抗锯齿、GTAO 和体积光待评估 |

早期数据见 [S0 基线](../history/refactor/results/s0-results.md)、[源码快照](../history/refactor/results/baseline-notes.md)和 [R1 审查](../history/refactor/results/r1-review.md)。S6 在 8192 方块半径下曾测得瓦片索引池碎片率约 0.836，复测时跟踪峰值。S7、S9 的实现细节与测试记录见[渲染记录](../history/refactor/results/render-history.md)。

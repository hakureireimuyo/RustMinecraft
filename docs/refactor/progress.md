# 开发进度与文档索引

2026-12-16 · 代码基线 `9da5b66` · [运行与命令](../../README.md) · [开发原则](../../AGENT.md) · [程序化世界的演化架构](../world-generation-architecture.md) · [材质包](../materials.md)

## 当前工作

| 主题 | 已落地 | 待办与依据 |
| --- | --- | --- |
| 自然地形 | 六个群系独立调参，已新增干草原与独立 `dry_grass` 方块材质。已删除群系专用纹理调色。新增 `--biome` / `MC_BIOME` 单群系调试参数与存档版本 3。生成语义版本 9，瓦片摘要版本 16 | 其余候选群系与局部水文地貌待逐步实现；先验证干草原的画面与边界。[设计与资料](biomes.md) · [两轮实测](results/biome-results.md) · [早期地貌](results/terrain-history.md) |
| 植被 | 树木、草本和薰衣草共用 `plant_site`。树木生成体素与远景林地，草本和花田生成实例及摘要 | 已知近景草本面片轮廓明显，部分草坡侧面保留鲜绿色。连续移动体验待实机反馈 |
| 多尺度 LOD | 已完成 P1–P6，包含洞口漏采、树冠裁剪和往返飞行复测 | 补连续移动逐帧深度检查，比较驻留内存、GPU 页数和上传量。[过程与复测](results/process-lod.md) · [R1 修复记录](results/r1-repair-plan.md) |
| 增强光影 | L1–L4 首版与屏幕空间接触遮蔽已接入 | 按[固定机位](enhanced-lighting.md)复核背光、大气、[远云](../cloud-system.md)和曝光。坡面亮点待补薰衣草材质 |
| 性能优化 | 时间预算、近景半径上限、共享页暂存上传、增量瓦片调度与延迟接缝 | 复测数据、回退方案与审查入口见[性能优化记录](results/performance-optimization.md)；后续重点转向 GPU 主通道和自然地形远景生成成本 |

## 阶段进度

[原始路线图与阶段设计](../world-render-refactor.md) · [验收协议](acceptance.md) · [技术参考](references.md) · [远期方向](future.md)

| 阶段 | 状态 | 说明 |
|---|---|---|
| S0 可复现基准 | 资源已复核 | 仓库默认包及显式包均绑定 6/42，解码失败 0，见 [R1 复测](results/r1-repair-plan.md) |
| S1 坐标与世界尺度 | 完成 | 方块半径、缓存锚点与远景坐标；见 [s1-results.md](results/s1-results.md) |
| S2 稀疏立方体与尺寸实验 | 完成 | `SectionColumn`、16³/32³/64³ 对照；见 [s2-results.md](results/s2-results.md) |
| S3 高度与存档 | 完成 | 512/1024/2048、存档和缓存隔离；见 [s3-results.md](results/s3-results.md) |
| S3.5 分层生态生成与植被 LOD | 完成（数据层） | 稳定特征/植株、摘要、实例调度原型；见 [s3-5-results.md](results/s3-5-results.md) |
| S4 异步流式与背压 | 完成 | 取消、版本、预算、背压；见 [s4-results.md](results/s4-results.md) |
| S5 四叉树远景与连续 LOD | 静态机位和回滚测试通过 | 已验证瞬移、折返、上传失败恢复，待连续移动逐帧深度检查，见 [R1 复测](results/r1-repair-plan.md) |
| S6 共享 GPU 缓冲与可见性 | 完成 | 分页共享池、原点 storage、页排序绑定、Hi-Z 相机/几何代次、回收；见 [s6-results.md](results/s6-results.md) |
| S7 材质与植被绘制 | 部分完成 | 已接入材质过滤和植被实例。待验证承载面与精确页依赖，补覆盖纹理、颜色补偿、植被投影及距离矩阵验收 |
| S8 阴影与大气 | 部分完成 | 植被已接收级联阴影，天空、地形和植被已共享大气计算。待验证分级更新、投影物变化与缓存失效 |
| S9 光场与反射 | 原型 | CPU 压缩光场已有单测。先验证跨块传播和移除光源，再接入世界与渲染，环境反射待做 |
| S10 时间稳定性与可选增强 | 部分完成 | 已接入接触遮蔽，动态云影已移除。抗锯齿、GTAO 和体积光待评估 |

早期数据见 [S0 基线](results/s0-results.md)、[源码快照](results/baseline-notes.md)和 [R1 审查](results/r1-review.md)。S6 在 8192 方块半径下曾测得瓦片索引池碎片率约 0.836，复测时跟踪峰值。S7、S9 的实现细节与测试记录见[渲染记录](results/render-history.md)。

## 维护约定

本页维护当前状态、待办和证据入口。专题方案记录设计决策和验收条件，`stages/` 保存 S 系列原始设计，`results/` 保存带基线的实验、审查和复测。交付时更新对应行并链接证据。历史数据保留当时的配置、版本与测量条件。

# 历史索引

**引导目录** · [文档导航](../README.md) · [当前进度](../status/progress.md)

按要追溯的决策查阅。记录中的“当前”、数值、命令和验收结论对应当时的版本。逐次改动范围和验证命令见[提交台账](agent-changes.md)。

## 世界与渲染重构

[原始路线图](refactor/world-render-refactor.md)保存 S0 至 S10 的阶段依赖和候选参数。下表将当时的设计和证据配对。一个阶段可能有多轮复测，后续修正见 [R1 审查](refactor/results/r1-review.md)与[修复和复测](refactor/results/r1-repair-plan.md)。

| 原始设计 | 实施记录或相关证据 |
| --- | --- |
| [S0 基准](refactor/stages/s0-baseline.md) | [源码快照](refactor/results/baseline-notes.md) · [基线测量](refactor/results/s0-results.md) |
| [S1 坐标](refactor/stages/s1-coordinates.md) | [尺度与缓存锚点](refactor/results/s1-results.md) |
| [S2 稀疏存储](refactor/stages/s2-sections.md) | [尺寸实验](refactor/results/s2-results.md) |
| [S3 高度与存档](refactor/stages/s3-height-storage.md) | [高度、生成与缓存](refactor/results/s3-results.md) |
| [S3.5 生态](refactor/stages/s3-5-vegetation.md) | [植被 LOD](refactor/results/s3-5-results.md) |
| [S4 流式加载](refactor/stages/s4-streaming.md) | [异步建网与背压](refactor/results/s4-results.md) |
| [S5 远景](refactor/stages/s5-terrain-lod.md) | [四叉树与连续 LOD](refactor/results/s5-results.md) |
| [S6 GPU](refactor/stages/s6-gpu.md) | [共享缓冲与可见性](refactor/results/s6-results.md) |
| [S7 材质](refactor/stages/s7-materials.md) · [S8 阴影](refactor/stages/s8-shadows-atmosphere.md) · [S9 光场](refactor/stages/s9-lighting.md) · [S10 时间稳定性](refactor/stages/s10-temporal.md) | [渲染记录](refactor/results/render-history.md)仅覆盖部分试验。各项完成度见[阶段进度](../status/progress.md) |

## 专题演变

- **地形**　[区域地貌](refactor/results/terrain-history.md) → [群系实测](refactor/results/biome-results.md) → [现行生成规则](../design/terrain.md)。
- **跨尺度与性能**　[按生成过程拆分 LOD](refactor/results/process-lod.md)记录 P1 至 P6 的取舍。[性能优化记录](refactor/results/performance-optimization.md)保存测量条件、成本与回退方法。
- **云系**　[方块云调整](clouds/cloud-adjustments.md)、[风格化设计](clouds/stylized-cloud-engine.md)、[柱壳原型](clouds/far-cloud-prototype.md)与[全景重构](clouds/cloud-rework-progress.md)分别记录不同尝试。实际生效路径见[游戏天空与云层](../design/sky.md)。

## 专题归档

- **远景 LOD 实验**　[网格、材质取色与 P4 原型记录](lod/lod-experiments.md)。
- **群系扩充资料**　[2026-12-16 群系与局部水文地貌梳理](terrain/biome-goals.md)。
- **早期提交台账**　[agent-changes.md](agent-changes.md)（新改动直接写在 git 提交信息中）。
- **三维碰撞**　[2026-12-30 复合实体、洞穴与旋转的查询对照](collision/shape-casts.md)，含终点漏检、微小间隙误判和旋转未收敛的复测条件。
- **刚体响应**　[2026-12-30 高速球撞静态石墙](collision/rigid-ccd.md)，区分位移截断、接触冲量和瞬时穿入。
- **体素光照**　[2026-12-30 点光源与太阳透射的地址覆盖对照](lighting/layouts.md)，含单射线与并行访问趋势相反的例子。
- **中庭实机基线**　[2026-12-30 RTX 5060 整帧分项与局部布局对照](lighting/atrium.md)，区分局部受光的净开销与尚未隔离的遮挡成本。
- **局部遮挡**　[2026-12-30 中庭四组实机对照和三维预判核对](lighting/precheck.md)，分别记录遮挡净开销、可提前判定的比例与摘要查询量。
- **空区跳步潜力**　[2026-12-30 沿原始射线统计区域占用](lighting/path-tiles.md)，比较三种尺寸在短射线、墙阵和洞穴中的查询代价。
- **八格打包与复用**　[2026-12-30 三场景路径预测与四组逻辑读字对照](lighting/word-packing.md)，区分改变字内布局和复用上一个字的效果。
- **局部掩码实机计时**　[2026-12-30 RTX 5060 四组逐像素与帧时间对照](lighting/word-timing.md)，复核少读掩码字能否缩短场景和整帧耗时。
- **近景编辑**　[2026-12-31 局部网格与共享页上传](lod/local-mesh-updates.md)，对照整簇、整页和按段更新的 CPU 工作量、写入字节与离屏绘制。
- **建网工位**　[2026-12-31 连续编辑与空闲整理](lod/meshing-replay.md)，比较四种更新策略的可见延迟、绘制范围和驻留成本。
- **远山投影**　[2026-12-31 低太阳下的缺墙、转身与整分钟对照](lighting/mountain.md)，记录固定地面逐点可见度和误剔除反例。
- **独立投影**　[2026-12-31 山洞、自然地形分块与瓦片更新](lighting/shadow-proxy.md)，记录分层投影的遮挡差异、建网时间、缓冲驻留和上传字节。

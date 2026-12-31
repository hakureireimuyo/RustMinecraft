# 动态编辑的局部网格更新

**建网工位验证中** · [技术参考](README.md) · [实测数据与复现](../history/lod/local-mesh-updates.md) · [现行近景更新](../design/lod.md#核心机制)

保留贪心合面。对已经驻留、步长为 1 的完整区块，按修改涉及的体素段判定失效，同一区块内连续的段共用一次建网。聚簇仍负责空间组织和初次批量上传。[共享核心](../../crates/mesh/src/lib.rs)提供发布表，[工位](../../factory/meshing/README.md)驱动候选策略，游戏在离屏测试中验收局部替换。

## 参考机制

- Rust `block-mesh` 0.2.0 的贪心建网在内部体素上使用 3×3×3 邻域，输入边界额外保留一层。这里从项目自己的外露面和角点 AO 读取范围推导反向依赖，沿用现有列区间和建网器。许可为 MIT 或 Apache-2.0。[算法说明](https://docs.rs/block-mesh/0.2.0/block_mesh/fn.greedy_quads.html) · [包声明](https://github.com/bonsairobo/block-mesh-rs/blob/main/Cargo.toml)
- Sodium 按区域组织上传，按段号与通道更新网格。已卸载段的任务会被跳过，段内根据提交时间筛掉旧结果。参考版本 `aa9d23a`，PolyForm Shield 1.0.0。只参考公开的调度和布局机制。下文的整批保留旧范围、失败回收和连续高度合批是本项目的实验方案。[区域上传](https://github.com/CaffeineMC/sodium/blob/aa9d23a023b9d501198eae4eca17d676ad8d8e94/common/src/main/java/net/caffeinemc/mods/sodium/client/render/chunk/region/RenderRegionManager.java#L64-L125) · [任务收集](https://github.com/CaffeineMC/sodium/blob/aa9d23a023b9d501198eae4eca17d676ad8d8e94/common/src/main/java/net/caffeinemc/mods/sodium/client/render/chunk/RenderSectionManager.java#L618-L631) · [段内版本](https://github.com/CaffeineMC/sodium/blob/aa9d23a023b9d501198eae4eca17d676ad8d8e94/common/src/main/java/net/caffeinemc/mods/sodium/client/render/chunk/RenderSection.java#L492-L529) · [许可](https://github.com/CaffeineMC/sodium/blob/aa9d23a023b9d501198eae4eca17d676ad8d8e94/LICENSE.md)
- 项目已有按页建网、按段分组的索引与跨帧退休的共享页。原先的子范围替换设想见 [S6](../history/refactor/stages/s6-gpu.md)，当前分配单位见 [聚簇上传](../../src/render/cluster.rs)。

## 为什么一格修改最多涉及八个段

[建网器](../../crates/mesh/src/mesher.rs)的面可见性读取外侧一格。每个角点的 AO 还在该平面读取两条边与对角。反过来，修改格 `p` 可能改变 `p + [-1,1]³` 内体素拥有的面。例如放置 `(0,32,0)` 的石头会改变 `(-1,31,-1)` 所在段的 AO，遍历六个面邻居会漏掉它。

1. 从一次成功提交的全部 `Change.cell` 出发，分别扩一格。对每个轴用欧几里得除法求两端段号，Y 先裁到世界内。每轴至多两个段号，段内、段面、段棱、段角分别至多涉及 1、2、4、8 段。对整批取并集。实际变化段可以更少。
2. 贪心矩形在水平方向受区块边界约束，在垂直方向受段边界约束。一个面键的变化可能改变段内整排矩形划分，重建完整段可以重新决定矩形与三角剖分。顶面归下方体素，多格模型归根格。按 `section_counts` 分索引，保留打包前的所有者段号。包围盒只用于可见性。
3. 对同一页内相邻的脏段，取首段下界到末段上界的半开区间调用建网器。读取仍有完整邻域，只限制输出。隔着干净段的修改各自保留范围。一次快照包含九页地表和中心体素段列，侧面临时掩码还受绝对高度影响。[段范围](../../crates/mesh/src/update.rs) · [全高度对照](../../factory/meshing/src/check.rs)

## GPU 替换的取舍

| 候选 | 编辑开销 | 需要承担的代价 |
| --- | --- | --- |
| 只重建受影响部分，随后重新打包上传整簇 | 省去其余区块的建网 | 需要保留其余几何，上传量仍按整簇计 |
| 整簇常驻，编辑段另分配范围 | 只写修改段，初始聚簇仍能连续绘制 | 原范围在整簇退休前仍占空间，覆盖处会打断连续绘制 |
| 全部按段独立分配 | 每段可单独更新和回收 | 需要实测大量分配、对齐开销和静止绘制成本 |

[离屏原型](../../src/render/cluster/local_update/overlay.rs)验证第二条路线。保留上次已发布的段表，同一批新编辑累积脏段并递增代次。过期结果在分配前丢弃。全部新范围申请成功后一次切换，任一分配失败时只退休本批新范围并保留待更新集合。空结果也会取消旧段的可见性。合批后允许分段替换，旧分配最后一个可见段消失时才退休。[共享发布表](../../crates/mesh/src/layout.rs)

主通道和太阳阴影必须读取同一份有效范围。基线按不透明、半透明、水面各自的索引区间跳过覆盖段，只有地址连续的范围才能合并。半透明和水面保留逐段排序，水面排除在投影之外。测试把这些范围临时映射为只读绘制视图，独立管理真实分配。游戏接入时需要在[帧提交](../../src/render/frame.rs)直接表达范围和所有权。

## 整理时机

[连续编辑回放](../history/lod/meshing-replay.md)区分两种积累。覆盖发生在整簇分配中间时，旧索引两侧可能要分别绘制。覆盖发生在分配末尾时，剩下的几何可能仍然连续，原分配中失去引用的字节仍会占用范围。单看覆盖段数或绘制范围数都无法同时判断这两项成本。

工位对照纯局部替换、空闲后重建整簇、仅在范围数超过非空通道数时整理。新编辑会抢占在途整理。评估时同时看被打断的建网量、写入量、旧分配残留字节、峰值和静止期间的绘制范围。实际绘制收益还取决于相机、排序和空闲持续时间。

## 接入前的验证顺序

1. [世界提交](../../src/world/database/runtime.rs)在存储成功且区块安装后保留整批修改格。[流式加载](../../src/world/streaming.rs)区分编辑通知和整页精化。步长切换、缺少精确邻域、尚未建好的聚簇和失效基线走现有完整重建，保留已显示版本。粗级采样的依赖需独立推导。
2. 用真实异步任务验证跨簇整批发布，处理连续修改、卸载重入和旧任务迟到。跨簇批次需要共同的发布条件和宿主生命周期标识。发布时同步更新包围盒、几何代次、Hi-Z、阴影和近远交界。F4 冻结帧引用的共享页要保留。
3. 在工位扩展持续挖建和不同空闲区间，测量绘制与重新上传的 GPU 成本，再用真实帧时间和可见延迟验收。静态网格的邻域只适用于当前面与 AO 规则，草本实例、光传播和阴影缓存各自维护依赖。

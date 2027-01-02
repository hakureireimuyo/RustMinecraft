# 外部资料与技术参考

**参考资料** · [文档导航](../README.md) · 相关：[space-lab](../tools/space-lab.md)、[程序化世界的演化架构](../design/world-generation.md)

遇到自然形态、光学表现、物理近似或跨尺度数据结构这类陌生问题时，先找前人验证过的公式、课件或开源实现，再移植和验证，不凭空试凑公式。本目录存三类内容：寻源方法、外部入口、按问题收集的资料专题。这里记录的是「外部怎么做」，不代表仓库已经实现；现行行为见[各模块和游戏接入页](../README.md#按模块查找)。

## 寻源四步

1. **拆成检索词。** 把模糊的现象描述换成「学科子领域 + 机制 + 运行约束」的英文词组，例如 `procedural terrain analytical derivative erosion`、`voxel clipmap seam transition`。连术语都不知道时，先查下表的综述门户或周刊索引。
2. **由近及远找来源。** 先找现成的 WGSL / GLSL / Rust 实现（自带常量和数值保护，移植最不易出错）；再看工业界课件，了解怎样裁剪到毫秒级预算；再查论文，并顺着引用（Cited by）找后人的实时简化版，或搜 `"论文标题" github`。接缝、闪烁、漏光、数值发散等论文不讲的问题去垂直社区查。
3. **写代码前对齐方案。** 选定方案后先与开发者确认下面五项（即《外部方案对齐卡》），再进入 `space-lab` 或生产模块：
   ```text
   方案来源：链接、论文/课件标题或开源仓库路径，具名机制
   核心公式与默认常量：原文表达式和经验参数区间，不无依据替换
   输入输出与坐标换算：世界/角度/屏幕空间、单位、值域、周期边界
   保留与裁剪边界：这次只复刻哪部分，舍弃什么
   最小核验：先用什么输入或原作测试条件确认移植无误
   ```
4. **单变量复刻，分层沉淀。** 先在 `space-lab` 或单测里复现原作行为，再接入项目数据。过程中的公式、参数表、候选对比和否定结论存进本目录的专题页。资料真正成为现行实现的依据后，才登记到下面的[已采用的技术参考](#已采用的技术参考)。

## 外部入口

| 类别 | 入口 | 用途与检索技巧 |
| --- | --- | --- |
| 论文 | [JCGT](https://jcgt.org/) | 工程向图形学期刊，几乎每篇附可运行代码；采样、滤波、阴影、大气、噪声 |
| 论文 | [Ke-Sen Huang 论文索引](http://kesen.realtimerendering.com/) | SIGGRAPH / EG / I3D / HPG 按年汇总，链到作者预印本 |
| 论文 | [arXiv cs.GR](https://arxiv.org/list/cs.GR/recent) · [HAL](https://hal.science/) | 开放全文；HAL 有大量欧洲团队的程序化地貌、水文、植被研究 |
| 论文 | [Semantic Scholar](https://www.semanticscholar.org/) | 从经典离线论文点 Cited By，加筛 `real-time` / `GPU` 找实时近似 |
| 课件 | [Advances in Real-Time Rendering](https://advances.realtimerendering.com/) | 商业引擎年度课件，含拟合曲线、LUT 尺寸、性能取舍；用 `site:` 检索 |
| 课件 | [Real-Time Rendering 门户](https://www.realtimerendering.com/) | 陌生渲染子领域先在这里理清技术路线 |
| 课件 | [GDC Vault 免费区](https://gdcvault.com/free) · [GPUOpen](https://gpuopen.com/) · [GPU Gems](https://developer.nvidia.com/gpugems/gpugems/contributors) | 帧预算、GPU 数据布局、阴影/AO/抗锯齿、自然特效 |
| 源码 | [Shadertoy](https://www.shadertoy.com/) · [Inigo Quilez 文章](https://iquilezles.org/articles/) | 几十行的最小 GLSL 原型、距离场、噪声导数、解析雾，适合放进 `space-lab` 对照 |
| 源码 | [GitHub 代码搜索](https://github.com/search) | 用 `language:WGSL` / `GLSL` / `Rust` 加算法名定位实现 |
| 源码 | [Bevy](https://github.com/bevyengine/bevy) | 同为 Rust + wgpu + WGSL，可直接对照绑定、着色器写法和内存对齐 |
| 源码 | [shaderLABS Wiki](https://wiki.shaderlabs.org/) | Minecraft 光影包和体素渲染经验：阴影偏移、半透明排序、方块植被受光、远景摘要 |
| 社区 | [Graphics Programming Weekly](https://www.jendrikillner.com/) | 带关键词索引的周刊，快速摸清某技术的主流解法 |
| 社区 | [Scratchapixel](https://www.scratchapixel.com/) · [Red Blob Games](https://www.redblobgames.com/) · [Catlike Coding](https://catlikecoding.com/) | 核对坐标变换、积分归一化、网格拓扑等基础推导 |
| 社区 | [Computer Graphics Stack Exchange](https://computergraphics.stackexchange.com/) | 切空间推导、能量守恒、采样权重、数值稳定性 |
| 社区 | [r/GraphicsProgramming](https://www.reddit.com/r/GraphicsProgramming/) · [r/VoxelGameDev](https://www.reddit.com/r/VoxelGameDev/) · [r/proceduralgeneration](https://www.reddit.com/r/proceduralgeneration/) | 论文不讲的工程问题，如 `lod seam`、`greedy meshing ao`、`taa ghosting` |

## 已采用的技术参考

下列资料是现有设计与实现实际依据的来源。涉及 `wgpu` 时以 `Cargo.lock` 锁定版本为准（`cargo doc --locked -p wgpu --no-deps` 查看本地文档）。

| 领域 | 资料 | 在本项目中的用途 |
| --- | --- | --- |
| 资产 | [Khronos glTF 2.0](https://registry.khronos.org/glTF/specs/2.0/glTF-2.0.html) · [glTF Validator](https://github.com/KhronosGroup/glTF-Validator) | GLB 结构、图片 URI 与内嵌数据、材质槽；独立检查导出原件。节点命名和方块交互规则由项目校验 |
| 资产 | [W3C PNG](https://www.w3.org/TR/png-3/) | 贴图原件采用标准 PNG，见[资产与资源包](../design/assets.md) |
| 资产 | [SQLite Archive Files](https://www.sqlite.org/sqlar.html) · [SQLite CLI](https://sqlite.org/cli.html) · [SQLite Backup API](https://www.sqlite.org/backup.html) | 资源包文件索引使用 SQLAR 未压缩子集，可用命令行提取；发行沿用源库快照 |
| 资产 | [glTF-Blender-IO](https://github.com/KhronosGroup/glTF-Blender-IO) · [sqlite3.Connection.serialize](https://docs.python.org/3/library/sqlite3.html#sqlite3.Connection.serialize) · [SQLite 序列化接口](https://www.sqlite.org/c3ref/serialize.html) | Blender 发布插件复用导出器扩展；发布前从写连接生成候选包 |
| 碰撞 | [Parry · cast_shapes](https://docs.rs/parry3d/latest/parry3d/query/details/fn.cast_shapes.html) · [ShapeCastOptions](https://docs.rs/parry3d/latest/parry3d/query/struct.ShapeCastOptions.html) · [PBRT 4e · Ray–Bounds Intersections](https://pbr-book.org/4ed/Shapes/Basic_Shape_Interface) | [工厂单次扫掠](../../factory/collision/docs/validation.md#碰撞工位的第二把尺)：Parry 取首次接触；独立参照把障碍向外扩张移动箱半边长，再按三轴区间求交。仅直线平移，不移植渲染用的远端放宽 |
| 刚体 | [Rapier · PhysicsPipeline](https://rapier.rs/docs/user_guides/rust/simulation_structures/) · [Baraff · 刚体动力学与冲量公式](rigid-body-dynamics.md#独立参照) | [工厂固定步实验](../../factory/collision/docs/validation.md#固定步实验)：角动量、落地与摩擦、复合形状、静态墙 CCD 对照 |
| 网格 | [0 FPS · Meshing in a Minecraft Game](https://0fps.net/2012/06/30/meshing-in-a-minecraft-game/) | 外露面与贪心合并对比，网格真值测试 |
| 网格 | [Binary Greedy Meshing v2](https://github.com/cgerikj/binary-greedy-meshing) | 占用掩码与批量面剔除。示例的 64 边长包含邻域，照搬会改变有效内部尺寸，AO 需独立验证 |
| 植被 | [GPU Gems · Waving Grass](https://developer.nvidia.com/gpugems/gpugems/part-i-natural-effects/chapter-7-rendering-countless-blades-waving-grass) | 花丛面片、方向变化和风摆；密度与位置由本项目生成器提供 |
| 植被 | [GPU Gems 2 · Virtual Botany](https://developer.nvidia.com/gpugems/gpugems2/part-i-geometric-complexity/chapter-1-toward-photorealism-virtual-botany) | 植被分层、远近代理与地面光照衔接 |
| 远景 | [GPU Gems 2 · Geometry Clipmaps](https://developer.nvidia.com/gpugems/gpugems2/part-i-geometric-complexity/chapter-2-terrain-rendering-using-gpu-based-geometry) | 分层定密度网格、增量更新与渐变；洞穴和空岛仍由多层数据表达 |
| 远景 | [Transvoxel](https://transvoxel.org/) | 参考二倍分辨率边界的过渡单元；轴对齐方块改用区间差和过渡面 |
| GPU | [wgpu RenderPass](https://docs.rs/wgpu/latest/wgpu/struct.RenderPass.html) · [WebGPU](https://www.w3.org/TR/webgpu/) · [WGSL](https://www.w3.org/TR/WGSL/) | 间接绘制、资源使用、采样限制、显式梯度、一致控制流、内存布局 |
| 光照工位 | [Parker 等，1999 · Memory Bricking](https://users.cs.utah.edu/~map/papers/tvcg99.pdf) · [Karras，2012 · Morton 编码](https://developer.nvidia.com/blog/thinking-parallel-part-iii-tree-construction-gpu/) | [工厂布局对照](../../factory/lighting/docs/validation.md)：固定尺寸体砖与坐标低位交错，不移植空间树、不改变射线跳步。分砖尺寸按本项目打包粒度选作对照，不直接套用论文性能结论 |
| 光照工位 | [Amanatides 与 Woo，1987 · 体素遍历](https://www.eecs.yorku.ca/~amana/research/grid.pdf) · [OpenVDB · 分级网格 DDA](https://www.openvdb.org/documentation/doxygen/DDA_8h_source.html) | 保留逐格 DDA 作参照，按二次幂对齐区域[统计实际路径上的空区](../../factory/lighting/docs/validation.md#沿路径统计空区)，没有引入 VDB 树或跳步。[整盒判空与实心截面](../../factory/lighting/docs/validation.md#三维遮挡预判)是另一组项目自定义判据 |
| 光照工位 | [NVIDIA · Coalesced Access](https://docs.nvidia.com/cuda/cuda-c-best-practices-guide/index.html#coalesced-access-to-global-memory) · [wgpu 时间戳示例](https://wgpu.rs/doc/wgpu_examples/timestamp_queries/index.html) | 分组按 32 字节区段计数只是一种合并访存模型，不是所有 GPU 的硬件契约。计时使用 pass 首尾时间戳差乘队列时间戳周期，独立于探针 |
| 光照 | [Filament · PBR](https://google.github.io/filament/main/filament.html) | 粗糙度参数化、能量守恒、直接光和 IBL |
| 光照工位 | [TheCMK · Mellow 3.5.1](mellow.md) · [Iris 光照坐标](https://shaders.properties/current/reference/attributes/gl_multitexcoord1/) | [固定场景移植](../../factory/lighting/docs/validation.md#光影包的固定场景移植)的双通道光级、静态阴影、昼夜配色、三级泛光与显示转换 |
| 局部光 | [Woo 与 Amanatides，1990 · Voxel Occlusion Testing](https://graphicsinterface.org/wp-content/uploads/gi1990-26.pdf) | [按光源和接收格缓存三态可见性](../design/lighting.md#静态遮挡与动态受光)，不确定时继续追踪。只借用视点无关的分类机制；整盒判空、实心截面、列位图和增量失效是项目自己的实现 |
| 光照 | [Cascaded Shadow Maps](https://learn.microsoft.com/en-us/windows/win32/dxtecharts/cascaded-shadow-maps) | 级联划分、投影拟合、PCF 和级联混合 |
| 光照工位 | [Epic · Proxy Geometry Shadows](shadow-proxy.md) | 让独立几何承担投影，按本项目的不透明列区间生成远山投影面 |
| 光照 | [Hillaire · Sky Atmosphere](https://github.com/sebh/UnrealEngineSkyAtmosphere) | 天空与大气透视统一计算的参考；`mellow-core` 区分受光空气单次散射与挡日山体本影的冷色多散射底色 |
| 体积光与日周辐射 | [Mitchell · GPU Gems 3 Ch. 13](https://developer.nvidia.com/gpugems/gpugems3/part-ii-light-and-shadows/chapter-13-volumetric-light-scattering-post-process) · Henyey-Greenstein (1941) Mie 相函数 · ISO 15469:2004 / CIE S 011 第 12 类晴空指标 | [mellow-core](../../crates/mellow-core/README.md) 的半分辨率屏幕空间深度山脊遮挡、齐次裁剪空间向日径向步进、Mie 前向散射丁达尔光束与日周光晕 |
| 后处理 | [XeGTAO](https://github.com/GameTechDev/XeGTAO) | 屏幕空间 AO 的深度预处理、估计与降噪参考 |
| 后处理 | [Jimenez · Dynamic Temporal AA](https://www.activision.com/cdn/research/Dynamic_Temporal_Antialiasing_and_Upsampling_in_Call_of_Duty_v4.pdf) | 历史重投影、邻域截断和残影诊断 |

## 资料专题

### 收集规则

- 按单一限定问题建档：`docs/research/<主题>.md`，小写英文加连字符（如 `voxel-lod-seams.md`），并在下面的[专题索引](#专题索引)登记一行。未登记的页面会被 `tools/check_docs.py` 报为不可达。
- 仍在回答同一问题的新资料追加到已有页末尾；物理前提、尺度或评价指标不同时另建新页。
- 可以存公式、量纲、默认常量、参考参数表、候选路线对比、失败条件和伪影修法、短小伪代码，尚未立项时也可以先存。
- 不存裸链接：关键公式、常量表和结论直接写进正文，原链接失效也能用。
- 每条资料标明状态，不与现行代码混淆。
- 许可证隔离：MIT / Apache-2.0 / BSD / CC0 代码可摘录短算子并注明出处；GPL / LGPL / 未声明许可证的项目只提炼公开的公式、机制和参数量级，不复制源码。

### 状态流转

| 状态 | 含义 | 同步其他文档 |
| --- | --- | --- |
| `备选收集` | 已收集，未实验 | 新建页时登记专题索引 |
| `试验台验证中` | 已提取对齐卡，在 `space-lab` 验证 | 实验页链接本页或原出处 |
| `已排除` | 实验推翻，写明反例与原因 | —— |
| `已采纳` | 成为现行实现的依据 | 行为写进模块文档或游戏设计页，来源登记到[已采用的技术参考](#已采用的技术参考) |

### 专题页模板

````markdown
# <专题标题：具体现象或机制>

**资料收集** · [外部资料与技术参考](README.md)

## 问题边界

- 要回答的问题：<一句话限定现象、输入条件与目标输出>
- 排除的范围：<不在本页混谈的尺度、维度或因素>
- 关联模块或实验：<如 labs/space-lab 某实验、crates/terrain 或待立项方向>

## 收集条目

### <作者/项目名 · 具名机制或数据名称>

- 来源与许可：<URL、作者、年份、章节或源码路径；代码仓库注明许可证>
- 原始前提：<坐标系、采样率、预计算 LUT、硬件特性或帧预算量级>
- 核心数据与机制：<公式、变量含义与单位、默认参数、伪代码、已知伪影与修法>
- 对本项目的映射与状态：`备选收集` | `试验台验证中` | `已采纳` | `已排除`，<可复刻部分、需要的换算；排除时写反例与原因>
````

### 专题索引

| 专题页 | 问题边界（回答什么 / 排除什么） | 已收集内容 | 状态 |
| --- | --- | --- | --- |
| [automation-control](automation-control.md) | 移动或休眠的装置怎样接收命令、反馈和唤醒；不选动力公式或物理库 | Create、Create Aeronautics、Sable、SimPy、Rapier 的公开文档与对照场景 | 备选收集 |
| [local-mesh-updates](local-mesh-updates.md) | 步长 1 下编辑一格需要重建哪些体素段，怎样局部上传和回收 | block-mesh 邻域、Sodium 区域上传、连续高度建网、共享页替换与后台整理 | 建网工位验证中 |
| [mellow](mellow.md) | 晴天固定场景下，光影包依赖哪些宿主输入，怎样区分受光与显示 | Mellow 3.5.1、Iris 输入与执行顺序、角点采样、原包算子核对方法 | 已采纳（光照工位） |
| [rigid-body-dynamics](rigid-body-dynamics.md) | 偏心碰撞如何改变平移和自转；不决定游戏集成 | Rapier、四元数与惯量、球撞箱和非主轴旋转对照 | 已采纳（工厂） |
| [shadow-proxy](shadow-proxy.md) | 远山到达而邻居缺失时如何保留侧壁投影，怎样检出填死空洞与换档误差 | Epic 代理投影、Godot 阴影网格、meshoptimizer 阴影索引与体素分层截面 | 光照工位验证中 |
| [sky-dome-volumetric-clouds](sky-dome-volumetric-clouds.md) | 天空域低空体积云的密度、步进、受光与缓存；不选型，不含地形云影与天气模拟 | Horizon、Nubis、Frostbite、Ghost of Tsushima、FFXV、Godot、bevy_elements 等；Quilez 二维层试验失败记录 | 备选收集；Quilez 用法已排除 |
| [voxel-cloud-morphology](voxel-cloud-morphology.md) | 有限体素网格内积云/层积云/浓积云的非对称骨架、热泡层级、Worley 侵蚀与悬挑整块化；不含远景排布与着色 | Bouthors & Neyret 2004 热泡簇、Webanck 2018 / Nubis Worley 侵蚀、Dobashi 2000 元胞整块化 | 试验台验证中 |

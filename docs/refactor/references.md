# 技术参考与外部知识链路

**参考资料** · [文档导航](../README.md) · [开发原则](../../AGENT.md) · [独立试验台](../../labs/space-lab/README.md)

[路线图](../world-render-refactor.md) · [S0 基准](stages/s0-baseline.md) · [演化架构](../world-generation-architecture.md)

自然地貌、云系受光、大气散射、体素远景 LOD 与实时光影属于已被工业界和开源社区充分研究的高维连续问题。面对这类现象，模型或开发者**不应凭空拼凑噪声与经验系数**，而应先沿本页链路定位成熟算法、公式或参考着色器，完成坐标与边界换算后再进入 `space-lab` 或生产模块复刻验证。

实现时以项目 `Cargo.lock` 和实际设备能力为准，尤其要核对 `wgpu` 版本、WGSL 语法约束与后端差异。

## 检索优先级与复刻对齐流程

按**可直接复刻程度**从高到低选择外部资料，尽量减少从纯理论推导到代码的跳跃：

| 优先级 | 资料形态 | 典型来源 | 适用原因 |
| --- | --- | --- | --- |
| **T0** | 可直接移植的参考源码 | Bevy WGSL、开源 MC 光影包/LOD Mod、作者官方 GitHub、`jcgt.org` 随刊代码、Shadertoy | 自带经验常数、边界钳制、数值保护和采样技巧，可直接翻译进 `space-lab` |
| **T1** | 工业界实时近似课件 | SIGGRAPH *Advances in Real-Time Rendering*、GDC 工程分享、引擎技术博客 | 已完成从离线物理方程到毫秒级近似曲线的裁剪，明确给出拟合项与省略项 |
| **T2** | 专题数学与程序化拆解 | Inigo Quilez、Red Blob Games、0 FPS、de Carpentier、Filament 文档 | 单一机制剖析透彻，提供解析导数、分步对照图和清晰伪代码 |
| **T3** | 垂直社区与学术原论文 | `r/VoxelGameDev`、`r/proceduralgeneration`、shaderLABS、LIRIS 论文库 | 适合定位特定伪影（接缝、漏光、闪烁）的工程修法或特殊地貌的建模框架 |

### 动手前先填《外部方案对齐卡》

开启新表现实验或替换核心生成/渲染公式前，先向开发者提交以下五项摘要，确认后再写代码：

```text
方案来源：论文 / 课件 / 开源仓库链接与具名算法（如 Schneider Beer-Powder、IQ 解析导数噪声）
核心公式与默认常量：列出将要移植的关键表达式及原文经验参数范围，不自行拍脑袋替换
输入输出与坐标换算：角度或世界坐标、单位、值域（线性光 / 归一化高度）、周期接缝约束
保留与裁剪边界：本次复刻保留哪些机制，明确省去哪些与当前目标无关的项（如多次弹射、体积步进）
最小原作核验：先用什么单频输入、极端光向或固定机位确认移植无误，再切入项目种子对比
```

---

## 一、云系、天空与大气散射

对应模块：[独立试验台 `far-cloud` / `skybox`](../../labs/space-lab/README.md) · [游戏天空与云层](../cloud-system.md) · [S8 阴影与大气](stages/s8-shadows-atmosphere.md)

| 阶段/主题 | 外部资料 | 可直接复刻的机制与在本项目中的用途 |
| --- | --- | --- |
| S8 / 大气与天空 | [Sébastien Hillaire · Sky Atmosphere](https://github.com/sebh/UnrealEngineSkyAtmosphere) | *EGSR 2020* 官方开源实现。提供多散射查找表、天空视角 LUT 与大气透视的统一物理计算，可用于对齐日出分层受光与远景空气透视 |
| 远云轮廓与多次散射 | [SIGGRAPH Advances in Real-Time Rendering](https://advances.realtimerendering.com/)（检索 *Horizon Zero Dawn* 2015 / *Nubis* 2017, 2022, 2023，Andrew Schneider） | 实时云工业基准：天气场驱动层云/积云分布、`Perlin-Worley` 基础包络叠腐蚀噪声、Beer-Lambert + Powder 亮边效应 + 双瓣 Henyey-Greenstein 相位函数近似多次散射。即使在二维或三截面远云中，其相位曲线与云底暗化公式也可直接复用 |
| 远云快速体积受光 | [Inigo Quilez · Directional Derivatives](https://iquilezles.org/articles/derivative/) | 沿太阳投影方向直接求密度/高度场的定向导数估算受光与自遮挡，无需构造完整三维法线即可在低空环带云或截面云上生成锐利的亮面鼓包与明暗交界 |
| 方块世界云与天气光影 | [Photon Shaders (`sixthsurge/photon`)](https://github.com/sixthsurge/photon) | 现代开源 Minecraft GLSL 光影包。可直接查阅其程序化云层、昼夜太阳色温、阴天散射衰减、体积雾与自动曝光在体素尺度下的参数联动 |
| WGSL 现成大气管线 | [Bevy Engine · `bevy_pbr` Atmosphere & Sky](https://github.com/bevyengine/bevy/tree/main/crates/bevy_pbr) | 同为 Rust + `wgpu` + WGSL 的生产级开源实现，适合直接核对 WGSL uniform 布局、采样器约束、天空与主场景曝光衔接代码 |

---

## 二、程序化地形、侵蚀地貌与水文

对应模块：[mc-terrain](../../crates/mc-terrain/README.md) · [群系数据流](biomes.md) · [演化架构](../world-generation-architecture.md) · [地形候选方向](future.md#地形候选方向)

| 阶段/主题 | 外部资料 | 可直接复刻的机制与在本项目中的用途 |
| --- | --- | --- |
| 山脊锐化与伪侵蚀噪声 | [Inigo Quilez · Value Noise Derivatives](https://iquilezles.org/articles/morenoise/) · [Domain Warping](https://iquilezles.org/articles/warp/) | 单次求值同时返回噪声值与解析梯度，利用梯度模长累积压制陡坡高频八度，无需离线水力侵蚀即可做出山脊风化与谷底平缓堆积；域扭曲用于岩层褶皱与流纹 |
| 侵蚀湍流与堆积扇 | [Giliam de Carpentier · Scape Procedural Extensions](https://www.decarpentier.nl/scape-procedural-extensions) | 提出 `Swiss Turbulence` 与 `Jordan Turbulence`（附完整 Shader 源码），专门用解析导数生成连贯山脊、U 型谷与山麓堆积扇，适合 `space-lab/terrain` 与高山/火山群系调优 |
| 水系连通、石拱与喀斯特 | [Éric Galin (LIRIS) · Procedural Terrain Publications](https://perso.liris.cnrs.fr/eric.galin/) | 收录 SIGGRAPH / Eurographics 程序化地形核心论文：*Terrain Generation Using Procedural Models Based on Hydrology*（2013，由粗到细的汇流树与河床下切）、*Arches*（隐式体积石拱与悬挑）、*Terrain Amplification* 与喀斯特溶洞/峰林建模 |
| 气候分区与流域网格 | [Red Blob Games · Making Maps with Noise Functions](https://www.redblobgames.com/maps/terrain-from-noise/) | 直观拆解高度重映射、温湿度群系查表、岛屿岸线衰减与多边形分水岭/河网构造，附交互图表与可读源码 |
| 多维样条与三维密度地形 | [Minecraft Wiki · Density Function](https://minecraft.wiki/w/Density_function) · [Misode Density Function Generator](https://misode.github.io/worldgen/density-function/) | 原版 1.18+ 通过大陆度、侵蚀度、峰谷度（PV）样条控制高度与三维挤压系数的完整工程范式，支持在线可视化验证曲线形态 |

---

## 三、体素网格、超远 LOD、GPU 驱动与光场

对应模块：[S2 稀疏分段](stages/s2-sections.md) · [S5 四叉树远景](stages/s5-terrain-lod.md) · [S6 共享 GPU 缓冲](stages/s6-gpu.md) · [S9 光场与反射](stages/s9-lighting.md)

| 阶段/主题 | 外部资料 | 可直接复刻的机制与在本项目中的用途 |
| --- | --- | --- |
| S2 / 体素建网基准 | [0 FPS · Meshing in a Minecraft Game](https://0fps.net/2012/06/30/meshing-in-a-minecraft-game/) | 对比逐面剔除与贪心合并的代数性质，设计网格面积与无裂缝真值测试 |
| S2 / 位运算贪心建网 | [Binary Greedy Meshing v2 (`cgerikj/binary-greedy-meshing`)](https://github.com/cgerikj/binary-greedy-meshing) | 64 位占用掩码批量面剔除与贪心合并。注意示例的 64 边长含 1 格邻域，移植时需核对有效内部尺寸与顶点 AO 分割条件 |
| S5 / 分层地形网格 | [NVIDIA GPU Gems 2 · Geometry Clipmaps](https://developer.nvidia.com/gpugems/gpugems2/part-i-geometric-complexity/chapter-2-terrain-rendering-using-gpu-based-geometry) | 借鉴以视点为中心的分层定步长网格、环形增量更新与层间过渡；洞穴与空岛仍由多层列区间表达 |
| S5 / 跨分辨率接缝 | [Eric Lengyel · Transvoxel](https://transvoxel.org/) | 参考二倍步长交界处的过渡单元拓扑与消缝原则；轴对齐体素瓦片使用高度区间差与裙边/过渡面实现等价闭合并防深度漏光 |
| S5/S6 / 体素超远视距工程参考 | [Distant Horizons](https://gitlab.com/distant-horizons-team/distant-horizons) · [Voxy (`MCRcortex/voxy`)](https://github.com/MCRcortex/voxy) | 两个成熟的开源超远视距体素渲染实现：可对照多尺度列摘要压缩、树冠与空岛粗采样保留规则、近远景深度/模板交界防闪烁，以及大规模 GPU 缓冲池分块回收策略 |
| S6/S7 / 图形 API 约束 | [wgpu `RenderPass`](https://docs.rs/wgpu/latest/wgpu/struct.RenderPass.html) · [WebGPU 规范](https://www.w3.org/TR/webgpu/) · [WGSL 规范](https://www.w3.org/TR/WGSL/) | 核对索引间接绘制、绑定限额、一致控制流下的显式梯度采样与内存对齐；运行 `cargo doc --locked -p wgpu --no-deps` 查看当前锁定版本接口 |
| S9 / 实时漫反射光场 | [Majercik et al. · DDGI (JCGT 2019)](https://jcgt.org/published/0008/02/01/) · [Alexander Sannikov · Radiance Cascades](https://github.com/Raikiri/RadianceCascadesPaper) | DDGI 给出带可见性矩估计的网格辐照度场插值，专门解决跨墙/跨体素漏光；Radiance Cascades 给出按距离与角分辨率级联的无噪点实时光场方案，两者均附完整公式与参考代码 |

---

## 四、材质、植被绘制、阴影与时间后处理

对应模块：[S3.5 植被数据](stages/s3-5-vegetation.md) · [S7 材质与植被](stages/s7-materials.md) · [增强光影](enhanced-lighting.md) · [S10 时间稳定性](stages/s10-temporal.md)

| 阶段/主题 | 外部资料 | 可直接复刻的机制与在本项目中的用途 |
| --- | --- | --- |
| S3.5/S7 / 草丛与植被层级 | [GPU Gems · Countless Blades of Waving Grass](https://developer.nvidia.com/gpugems/gpugems/part-i-natural-effects/chapter-7-rendering-countless-blades-waving-grass) · [GPU Gems 2 · Virtual Botany](https://developer.nvidia.com/gpugems/gpugems2/part-i-geometric-complexity/chapter-1-toward-photorealism-virtual-botany) | 交叉/星形花草面片排布、风场相位扰动、远近植被代理与地面受光衔接；植株稳定选址仍由本项目生成器提供 |
| S7 / 方块植被透光与纸片感消除 | [shaderLABS · Minecraft Shader Development Wiki](https://wiki.shaderlabs.org/) | 汇总方块世界渲染专有解法：草根法线向承载地形法线混合以消除面片生硬切割感、植被次表面背光透射、级联阴影法线偏移（防悬空与自阴影条纹）及 PBR 通道约定 |
| S7/S9 / PBR 标准模型 | [Google Filament · Physically Based Rendering](https://google.github.io/filament/main/filament.html) | 标准粗糙度重映射、多散射能量守恒、直接光 BRDF、环境 IBL 与自动曝光推导手册，所有公式均附生产级着色器代码 |
| S8 / 级联太阳阴影 | [Microsoft · Cascaded Shadow Maps](https://learn.microsoft.com/en-us/windows/win32/dxtecharts/cascaded-shadow-maps) | 对数/均匀级联划分、纹素对齐稳定投影（消除相机移动时阴影边缘抖动）、PCF 滤波与跨级联平滑混合 |
| S10 / 屏幕空间接触阴影 | [Bend Studio · Inside Bend: Screen Space Shadows](https://www.bendstudio.com/blog/inside-bend-screen-space-shadows/) | 附单文件开源着色器，沿屏幕空间太阳方向做短距深度步进，低成本补齐级联阴影分辨率不足导致的草根和方块缝隙浮空感 |
| S10 / 环境光遮蔽与时间抗锯齿 | [Intel · XeGTAO](https://github.com/GameTechDev/XeGTAO) · [Jorge Jimenez · Dynamic Temporal AA and Upsampling](https://www.activision.com/cdn/research/Dynamic_Temporal_Antialiasing_and_Upsampling_in_Call_of_Duty_v4.pdf) | XeGTAO 提供深度金字塔预处理、地平线积分 AO 与空间降噪源码；Jimenez 课件给出运动矢量历史重投影、YCoCg 邻域裁剪与鬼影诊断流程 |

---

## 五、高信噪比外部检索阵地（遇到未收录子问题时）

当上述固定条目未覆盖某个具体现象或工程伪影时，按问题类别直接前往以下阵地检索，避免在全网低质量问答中大海捞针：

| 检索阵地 | 入口链接 | 最适合查找什么 | 高效英文检索词配方示例 |
| --- | --- | --- | --- |
| **SIGGRAPH 实时渲染课件库** | [advances.realtimerendering.com](https://advances.realtimerendering.com/) | 2009 至今每年顶级主机/PC 游戏的云、水、大气、草地、阴影、TAA 完整工业参数与近似公式 | `site:advances.realtimerendering.com volumetric clouds phase powder` / `foliage normal blend` |
| **JCGT 图形学技术期刊** | [jcgt.org](https://jcgt.org/) | **强制附带可运行源码**的工程图形学论文（采样、蓝噪声、大气、阴影、辐照度场、水体） | `site:jcgt.org irradiance` / `shadow filtering` / `procedural noise` |
| **Inigo Quilez 技术专栏** | [iquilezles.org/articles](https://iquilezles.org/articles/) | SDF 组合、解析导数噪声、无网格光照导数、雾效积分、平滑极值函数（`smin`） | `site:iquilezles.org/articles fog` / `smin` / `fbm` |
| **Shadertoy 实时着色器库** | [shadertoy.com](https://www.shadertoy.com/) | 验证单一视觉现象的最短 GLSL 原型（云冠、大气日落、侵蚀山体、水面焦散） | `horizon clouds` / `eroded terrain derivative` / `atmosphere lut` |
| **Graphics Programming Weekly** | [jendrikillner.com](https://www.jendrikillner.com/) | 按关键词检索近数年所有精选实时渲染博客、GDC 解读与开源渲染器实现 | 直接站内搜索 `clouds`、`voxel`、`grass`、`csm`、`gtao`、`taa` |
| **体素游戏开发社区** | [r/VoxelGameDev](https://www.reddit.com/r/VoxelGameDev/) | 四叉树/八叉树区块接缝、贪心网格 AO 翻转、稀疏体素流式背压、跨区块光照传播 | `site:reddit.com/r/VoxelGameDev lod seam` / `greedy meshing ao` / `chunk lighting` |
| **程序化生成社区** | [r/proceduralgeneration](https://www.reddit.com/r/proceduralgeneration/) | 无边界流式河流、群系平滑过渡、确定性结构选址、跨采样步长一致性 | `site:reddit.com/r/proceduralgeneration infinite rivers chunk` / `biome transition` |
| **Minecraft 光影开发者维基** | [wiki.shaderlabs.org](https://wiki.shaderlabs.org/) | 专门针对轴对齐方块几何的阴影偏移、半透明水面、树叶透射和昼夜光照曲线 | `peter panning` / `foliage subsurface` / `aerial perspective` |
| **Bevy 引擎渲染源码** | [bevyengine/bevy (`crates/bevy_pbr`)](https://github.com/bevyengine/bevy/tree/main/crates/bevy_pbr) | 查阅已经用 **Rust + `wgpu` + WGSL** 跑通的现代渲染管线与着色器代码 | 在仓库内搜 `.wgsl`：`atmosphere`、`mesh_view_bindings`、`gtao`、`taa`、`tonemapping` |

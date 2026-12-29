# 技术参考与外部知识入口

**参考资料** · [文档导航](README.md) · [外部资料收集库](knowledge/README.md) · [开发原则](../AGENT.md) · [独立试验台](labs/README.md)

[路线图](history/refactor/world-render-refactor.md) · [S0 基准](history/refactor/stages/s0-baseline.md) · [演化架构](world-generation-architecture.md)

项目推进过程中会不断遇到新的未知复杂现象（无论是自然形态、光学表现、物理近似还是跨尺度数据结构）。文档不预先替所有未来问题准备固定答案，而是维护一套**可复用的外部寻源入口与复刻链路**：遇到超出直觉的未知问题时，模型或开发者不凭空试凑公式，而是通过下述入口定位前人已验证的数学模型、工业近似或开源代码，再降维成确定性的移植与验证。

---

## 未知问题的四步寻源与复刻链路

1. **术语化拆解（从现象到检索词）**
   不直接搜索模糊的主观描述（如“怎么让石头或云更有层次”），先拆成 **`学科子领域 + 几何/物理机制 + 运行约束`** 的英文专业词组（例如 `procedural terrain analytical derivative erosion`、`real-time horizon cloud directional derivative glsl`、`voxel clipmap seam transition`）。若连术语都未知，先在下方 **综述门户** 或 **周刊检索库** 查该领域的标准叫法。
2. **按“离代码距离”由近及远寻源**
   - 优先查 **参考源码与原型入口**：看是否有现成 WGSL / GLSL / Rust 实现（自带经验常量、数值保护和边界钳制，弱模型移植失误率最低）。
   - 其次查 **工业界实时课件入口**：看商业游戏如何把复杂物理方程裁剪到毫秒级预算，省掉了哪些次要项。
   - 再次查 **学术论文与预印本入口**：找到基础建模论文后，用正向引用（*Cited by*）继续搜后人的“实时简化版”，或用 `"论文标题" github` / `"作者姓氏" shadertoy` 查找社区开源复现。
   - 遇到接缝、闪烁、漏光、数值发散等论文未提及的工程病灶，去 **垂直社区入口** 检索踩坑记录。
3. **写代码前先对齐《外部方案对齐卡》**
   选定方案后先不改代码，提取以下五项与开发者确认：
   ```text
   方案来源：入口链接、论文/课件标题或开源仓库路径及具名机制
   核心公式与默认常量：原文关键表达式与经验参数区间，禁止无依据拍脑袋替换
   输入输出与坐标换算：世界/角度/屏幕空间、单位、值域（如线性光、归一化密度）与周期边界
   保留与裁剪边界：本次实验只复刻哪一部分机制，明确舍弃哪些无关复杂度
   最小原作核验：先用什么单频输入、极端角度或原作测试条件验证移植无误，再切入项目场景
   ```
4. **单变量复刻与分层沉淀**
   - 寻源过程中收集到的任何有价值的原始公式、经验常数表、多方案对比、社区排障线索与否定结论，按规范随手存入[外部资料收集库](knowledge/README.md)，允许在尚未写代码时松散积累，但必须锁死问题边界。
   - 先在 `space-lab` 或独立单测中复现原作预期行为，再接入项目数据。**只有当某份外部资料实际成为项目已采用或已立项阶段的依据时，才补入页末的[本项目已采用的技术参考](#本项目已采用的技术参考)**。

---

## 通用外部知识入口地图

### 1. 学术论文与随刊代码入口（找严谨数学建模与基础算法）

| 入口 | 特点与适用时机 | 检索技巧 |
| --- | --- | --- |
| [JCGT · 计算机图形学技术期刊](https://jcgt.org/) | 偏重工程落地的图形学期刊，**几乎每篇论文都强制附带可直接编译/运行的参考代码** | 优先在这里搜采样、滤波、阴影、大气、辐照度探针、噪声与几何求交 |
| [Ke-Sen Huang 顶会论文总索引](http://kesen.realtimerendering.com/) | 按年份汇总 SIGGRAPH、SIGGRAPH Asia、Eurographics、I3D、HPG 论文，直连作者主页的免费预印本与补充代码 | 已知大致方向或年份时，在对应会议页按关键词页内检索标题 |
| [arXiv 图形学 (`cs.GR`)](https://arxiv.org/list/cs.GR/recent) · [HAL Open Science](https://hal.science/) | 免费开放获取全文的预印本库；欧洲图形学团队（如 CNRS / INRIA 的程序化地貌、水文、植被研究）大量托管在 HAL | 搜自然现象建模（水系、侵蚀、裂纹、植物生长、体积散射）的完整公式与算法伪代码 |
| [Semantic Scholar](https://www.semanticscholar.org/) | 学术引用图谱检索 | 找到一篇经典离线论文后，点 **Cited By** 并加筛 `real-time` / `GPU` / `interactive`，快速定位后人的实时近似方案 |

### 2. 工业界实时方案与课件入口（找毫秒级近似公式与经验参数）

| 入口 | 特点与适用时机 | 检索技巧 |
| --- | --- | --- |
| [SIGGRAPH *Advances in Real-Time Rendering*](https://advances.realtimerendering.com/) | 2009 至今顶级商业游戏引擎的年度重磅课件（完整 PPT/PDF），包含生产环境实际使用的拟合曲线、LUT 维度和性能取舍 | `site:advances.realtimerendering.com <问题英文词>` |
| [Real-Time Rendering 资源门户](https://www.realtimerendering.com/) | 实时渲染各子领域的权威综述导航站，连接经典教材各章的最新外部资料与专题合集 | 面对陌生渲染子领域时，先从这里理清主流技术路线流派 |
| [GDC Vault 免费公开区](https://gdcvault.com/free) · [AMD GPUOpen](https://gpuopen.com/) · [NVIDIA GPU Gems 全集](https://developer.nvidia.com/gpugems/gpugems/contributors) | 游戏工业界的架构取舍、GPU 驱动管线、阴影/AO/抗锯齿开源库及自然特效分步实现 | 查帧预算分配、GPU 数据布局、硬件采样器特性与经典实时特效近似 |

### 3. 可直接移植的参考源码与原型入口（对代码复刻最友好）

| 入口 | 特点与适用时机 | 检索技巧 |
| --- | --- | --- |
| [Shadertoy](https://www.shadertoy.com/) · [Inigo Quilez 技术文章库](https://iquilezles.org/articles/) | 单文件最小可运行 GLSL 原型与基础图形数学原语（距离场、噪声解析导数、平滑组合、解析雾与定向导数光照） | 适合先抓出几十行的纯数学核心放进 `space-lab` 对照输入输出曲线 |
| [GitHub 代码搜索](https://github.com/search) | 直接在全网开源仓库定位具体实现代码，避免只看文字描述猜边界条件 | 善用语言过滤：`language:WGSL`、`language:GLSL`、`language:Rust` 加具体算子或论文算法名 |
| [Bevy Engine 源码](https://github.com/bevyengine/bevy) | 与本项目同属 **Rust + `wgpu` + WGSL** 技术栈的大型开源引擎，管线绑定、着色器语法与内存对齐可直接对照 | 在仓库内按 `.wgsl` 搜索对应渲染阶段，核对 `wgpu` 写法与一致控制流处理 |
| [shaderLABS Wiki](https://wiki.shaderlabs.org/) 及开源体素生态 | 聚集 Minecraft 光影包（GLSL）与开源体素渲染/超远 LOD 项目的实践经验，专门覆盖轴对齐方块几何特有的光学与接缝问题 | 遇到体素世界特有的阴影偏移、半透明排序、方块植被受光、远景列摘要问题时优先查同类开源仓库 |

### 4. 原理推导、周刊检索与垂直社区入口（找直觉图解与踩坑排查）

| 入口 | 特点与适用时机 | 检索技巧 |
| --- | --- | --- |
| [Graphics Programming Weekly](https://www.jendrikillner.com/) | 带全文关键词索引的实时图形编程周刊库，浓缩近数年数千篇高质量工程博客与开源 Demo | 输入任意陌生技术词，5 分钟内摸清业界近几年的主流解法与代表作者 |
| [Scratchapixel](https://www.scratchapixel.com/) · [Red Blob Games](https://www.redblobgames.com/) · [Catlike Coding](https://catlikecoding.com/) | 从零推导数学物理基础（光学传输、蒙特卡洛、栅格化）、网格/图算法/噪声重映射交互可视化，以及分步着色器教程 | 模型或开发者对坐标变换、积分归一化、网格拓扑关系不清晰时，用来核对基础推导 |
| [Computer Graphics Stack Exchange](https://computergraphics.stackexchange.com/) | 严谨的图形学垂直问答站 | 核对矩阵/切空间推导、能量守恒、采样权重与数值稳定性问题 |
| [r/GraphicsProgramming](https://www.reddit.com/r/GraphicsProgramming/) · [r/VoxelGameDev](https://www.reddit.com/r/VoxelGameDev/) · [r/proceduralgeneration](https://www.reddit.com/r/proceduralgeneration/) | 三大核心垂直社区，大量一线引擎、体素引擎与程序化生成开发者讨论未发表的工程细节 | 专门搜论文不讲的工程疑难（如 `lod seam`、`greedy meshing ao`、`infinite river chunk boundary`、`taa ghosting`） |

---

## 本项目已采用的技术参考

下列链接是本仓库现有阶段设计与实现已经实际依据的资料。实现时以项目 `Cargo.lock` 和实际设备能力为准，尤其要核对 `wgpu` 的版本和后端差异（可运行 `cargo doc --locked -p wgpu --no-deps` 查本地锁定版本）。

| 阶段 | 资料 | 在本项目中的用途 |
| --- | --- | --- |
| 资产阶段一至三 | [Khronos glTF 2.0](https://registry.khronos.org/glTF/specs/2.0/glTF-2.0.html) · [glTF Validator](https://github.com/KhronosGroup/glTF-Validator) | GLB 结构、图片 URI 与内嵌数据、材质槽和因子；独立检查导出原件。节点命名和方块交互规则另由项目校验 |
| 资产阶段二、三 | [W3C PNG](https://www.w3.org/TR/png-3/) | [贴图原件](game/asset-protocol.md#png-与九种材质属性)采用标准 PNG；静态、位深、尺寸与贴图用途是游戏的支持范围 |
| 资产阶段二 | [SQLite Archive Files](https://www.sqlite.org/sqlar.html) · [SQLite CLI](https://sqlite.org/cli.html) · [SQLite Backup API](https://www.sqlite.org/backup.html) | [文件索引](game/asset-protocol.md#容器约定)使用 SQLAR 未压缩普通文件子集，[独立实验](game/asset-protocol.md#不依赖游戏的容器实验)用命令行提取；发行沿用源库快照。名单、覆盖和多包组合校验由项目定义 |
| 资产阶段三 | [glTF-Blender-IO](https://github.com/KhronosGroup/glTF-Blender-IO) · [Python sqlite3.Connection.serialize](https://docs.python.org/3/library/sqlite3.html#sqlite3.Connection.serialize) · [SQLite 序列化接口](https://www.sqlite.org/c3ref/serialize.html) | [独立插件](game/asset-protocol.md#blender-发布)复用导出器扩展与导入访问器。发布前从写连接生成候选包，另用真实事务和 WAL 回归测试核对可见内容 |
| S2 | [0 FPS · Meshing in a Minecraft Game](https://0fps.net/2012/06/30/meshing-in-a-minecraft-game/) | 对比外露面与贪心合并，设计网格真值测试 |
| S2 | [Binary Greedy Meshing v2](https://github.com/cgerikj/binary-greedy-meshing) | 占用掩码、批量面剔除。示例的 64 边长包含邻域，照搬时会改变有效内部尺寸，AO 需独立验证 |
| S3.5/S7 | [GPU Gems · Rendering Countless Blades of Waving Grass](https://developer.nvidia.com/gpugems/gpugems/part-i-natural-effects/chapter-7-rendering-countless-blades-waving-grass) | 花丛面片、方向变化和风摆。区域密度与稳定位置由本项目生成器提供 |
| S3.5/S7 | [GPU Gems 2 · Toward Photorealism in Virtual Botany](https://developer.nvidia.com/gpugems/gpugems2/part-i-geometric-complexity/chapter-1-toward-photorealism-virtual-botany) | 植被分层、远近代理与地面光照衔接 |
| S5 | [NVIDIA GPU Gems 2 · Geometry Clipmaps](https://developer.nvidia.com/gpugems/gpugems2/part-i-geometric-complexity/chapter-2-terrain-rendering-using-gpu-based-geometry) | 借鉴分层定密度网格、增量更新与渐变。洞穴和空岛仍由多层数据表达 |
| S5 | [Eric Lengyel · Transvoxel](https://transvoxel.org/) | 参考二倍分辨率边界的过渡单元。该算法面向等值面，轴对齐方块使用区间差和过渡面 |
| S6 | [wgpu RenderPass](https://docs.rs/wgpu/latest/wgpu/struct.RenderPass.html) · [WebGPU](https://www.w3.org/TR/webgpu/) | 查看索引间接绘制、资源使用和采样限制 |
| S7 | [WGSL 规范](https://www.w3.org/TR/WGSL/) | 显式梯度、纹理采样、一致控制流和内存布局 |
| S7/S9 | [Google Filament · Physically Based Rendering](https://google.github.io/filament/main/filament.html) | 粗糙度参数化、能量守恒、直接光和 IBL |
| S8 | [Microsoft · Cascaded Shadow Maps](https://learn.microsoft.com/en-us/windows/win32/dxtecharts/cascaded-shadow-maps) | 级联划分、投影拟合、PCF 和级联混合 |
| S8 | [Sébastien Hillaire · Sky Atmosphere](https://github.com/sebh/UnrealEngineSkyAtmosphere) | 大气散射查找表、天空和大气透视的统一计算 |
| S10 | [Intel · XeGTAO](https://github.com/GameTechDev/XeGTAO) | 深度预处理、AO 估计、降噪及性能对照 |
| S10 | [Jorge Jimenez · Dynamic Temporal Antialiasing and Upsampling](https://www.activision.com/cdn/research/Dynamic_Temporal_Antialiasing_and_Upsampling_in_Call_of_Duty_v4.pdf) | 历史重投影、邻域截断和残影诊断 |

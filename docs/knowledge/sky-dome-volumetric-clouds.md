# 天空域体积云：密度、步进、缓存与多截面

**资料收集** · [资料收集库](README.md) · [外部知识入口](../references.md)

## 问题边界

- **要回答的问题**：只计算低空角域、保留多层嵌套时，外部成熟云算法分别依赖什么几何、噪声、照明与时间假设，其中哪些公式和常量可以在本项目复刻。
- **明确排除的范围**：本页只收资料，不选型、不给推荐、不改实验代码。地形云影、区域天气模拟、降水和云对地光照不在本页范围。各来源的性能数字来自各自的硬件、分辨率和场景，不能直接当作本项目的预算。
- **关联模块或实验**：`labs/space-lab` 的 far-cloud 实验；当前实现与固定机位见 [far-cloud 实验记录](../labs/far-cloud.md)。

---

## 收集条目

### Inigo Quilez · Dynamic Clouds：二维穹顶层与四样本太阳深度比较

- **来源与许可**：<https://iquilezles.org/articles/dynclouds/>，公开技术文章；原文包含旧式 ARB 汇编伪代码思路。这里只转述公式，不复制代码。
- **原始前提与约束**：原文称这是 "2D clouds that will hopefully successfully fake real volumetric clouds"，并明确假设 "we are always looking to the clouds from below"。一层二维 fBm 放在天空穹顶上，没有三维结构或法线。fBm 四层幅度为 0.5 / 0.25 / 0.125 / 0.0625；经阈值重映射 `remap(fbm, a, b)`，a 是云量阈值、b 控制锐度。沿太阳投影方向取 4 个云高度样本，与 `ray = 0.0, 0.3, 0.6, 0.9` 比较：`de = max(fbm − ray, 0)`，取平均后在亮、暗两色间插值。原作把四个样本预存到 RGBA 通道，每像素一次纹理读取；本项目移植时用四次过程噪声求值。
- **对本项目的映射与状态**：`已排除`（当前“同场三层嵌套”的用法）。2026-12-22 的 `--model dynclouds` 试验保留 0.25°–7.5° 带、三层嵌套与 `1.16 + 0.16z` 缩放剪切，阈值 0.50、锐度 0.22、太阳步长 0.65°，并接现有色板。开发者反馈画面效果很差；固定帧可见三层重复采样同一二维场后产生轮廓重影和偏软的 fBm 云带。此条只记录该用法失败，不代表对原作者或其他做法的评价。

### Schneider & Vos 2015 · The Real-time Volumetric Cloudscapes of Horizon: Zero Dawn

- **来源与许可**：SIGGRAPH 2015 Advances in Real-Time Rendering 课件，<https://www.advances.realtimerendering.com/s2015/The%20Real-time%20Volumetric%20Cloudscapes%20of%20Horizon%20-%20Zero%20Dawn%20-%20ARTR.pdf>；引用内容来自公开课件。
- **原始前提与约束**：球形大气壳内的三维体积密度，逐像素沿视线步进；天气图负责覆盖、降水与云类型的区域分布，噪声与高度剖面决定形状。
- **核心数据与机制**：
  - 噪声：基准 `128³` 四通道（一个 Perlin-Worley 加三个递增频率的 Worley）；细节 `32³` 三通道 Worley；`128²` curl 扰动。
  - 天气图：R 覆盖、G 降水、B 云类型；约 50% 覆盖转积云、70% 转积雨云。
  - 步进：先用大步长、低细节，遇到非零基础密度后退回并切到高细节；顶视 64 步，地平线方向升到约 128 步；在 35 km 半径内绘制，低空层 1.5–4 km。
  - 受光：Beer–Lambert × Henyey–Greenstein 相函数 × powder；沿太阳方向 6 次锥形采样，不透明的样本约在 `alpha > 0.3` 后可改用便宜噪声，原文称可使着色器快 2 倍。
  - 时域：四分之一分辨率缓冲，每帧只更新每个 4×4 像素块中的一个像素并重投影历史；PS4 上约 2 ms，不用重投影时约 20 ms。
- **对本项目的映射与状态**：`备选收集`。给出了完整“天气图 → 三维密度 → 步进 → 受光 → 时域”闭环，依赖 3D 噪声纹理/体积数据，不能直接套到只有角度域的三截面场。

### Schneider & Vos 2017 · Nubis: Authoring Real-Time Volumetric Cloudscapes with the Decima Engine

- **来源与许可**：SIGGRAPH 2017 Advances 课件，Guerrilla 官方页面 <https://www.guerrilla-games.com/read/nubis-authoring-real-time-volumetric-cloudscapes-with-the-decima-engine>（页面提供 PDF/PPT 下载）。
- **原始前提与约束**：与 Horizon 相同的三维体积步进框架，进一步说明噪声合成、天气编辑、动画与光照；面向主机实时运行。
- **核心数据与机制**：
  - `Perlin-Worley = remap(perlin, 1 − worley, 1, 0, 1)`；`base_cloud = remap(low_freq_noise, high_freq_noise, 1, 0, 1)`；覆盖度作为二次侵蚀 `remap`。
  - 风移与高度有关：`p += wind · time; p += height_fraction · wind · 500` 一类的偏移；砧顶用随高度变化的覆盖度指数。
  - 天气图约 100 km 尺度；云类型用二维/三维图组合；天气状态混合时间约 10–30 秒。
  - 步进 54–96 步；沿太阳 5 次锥形采样，近太阳样本用更低 LOD；连续 10 个零密度样本后回到大步长。
  - 光照：双 lobe HG；第二次 Beer–Lambert（多次散射近似）或 in-scatter probability；HDR 不截断。
  - 合成：重投影前对深度做最大值过滤；在透射率到 0.5 的平均深度处混合大气。
- **对本项目的映射与状态**：`备选收集`。其“噪声合成/覆盖侵蚀/锥形受光”公式比 2015 版更具体；仍需三维采样、低分辨率缓冲或时间历史。

### Schneider 2022/2023 · Nubis Evolved / Nubis³：envelope 与 value erosion

- **来源与许可**：据 [bevy_elements 的 cumulus-shape 研究笔记](https://raw.githubusercontent.com/dark-incorporated/bevy_elements/refs/heads/main/docs/research/cumulus-shape.md) 转引 SIGGRAPH Advances 2022/2023 的 Nubis 课件；本页未直接核对原 PDF 的公式图。
- **原始前提与约束**：面向三维体积密度与积云轮廓；用于减少高密度梯度造成的平台、阶梯和光滑穹顶感，让边缘由噪声雕出来。
- **核心数据与机制**：
  - 高度包络 `profile` 由底部、顶部和边缘梯度组成（Nubis Evolved 提到 `bottom = f²`、`top = (1 − f)^1.5` 的进光方向；笔记作者将其改成 C¹ 平滑形式）。
  - value erosion：`density = f · pow(saturate(noise − (1 − profile)), 0.27)`；Nubis³ 版本还有 `pow(density, lerp(0.3, 0.6, …))` 的锐化。
  - 噪声组合按高度在 wispy（Perlin 与反相 Worley）和 billowy（多频反相 Worley）之间混合；小指数让细噪声从边缘雕出云体轮廓，高密度核心保持浓密。
  - 该笔记还记录了实践陷阱：均匀的高度梯度会变成平顶；软 dome 因子会在噪声上留下台阶；detail 侵蚀太弱时只得到颗粒而不是云塔。
- **对本项目的映射与状态**：`备选收集`。这组公式面向“噪声剖面 → 密度”，可直接作用于任何能提供高度分数的密度场；不依赖步进次数本身。

### Hillaire 2016 · Physically Based Sky, Atmosphere and Cloud Rendering in Frostbite

- **来源与许可**：SIGGRAPH 2016 Physically Based Shading course notes，<https://media.contentapi.ea.com/content/dam/eacom/frostbite/files/s2016-pbs-frostbite-sky-clouds-new.pdf>。
- **原始前提与约束**：半分辨率体积步进 + 时间累积；大气与云使用统一物理量。公开课件第 5 节。
- **核心数据与机制**：
  - 消光系数来自测量区间：层云 `σ_t ∈ [0.04, 0.06] m⁻¹`，积云 `[0.05, 0.12] m⁻¹`，反照率约 1。
  - 均匀介质解析积分：`∫₀ᵈ e^(−σ_t x) S dx = (S − S e^(−σ_t d)) / σ_t`；笔记称 21 个采样可达到 512 样本的效果。
  - 双 lobe HG：`p = lerp(p_HG(g₀), p_HG(g₁), w)`；多次散射八度：`σ_s' = σ_s aⁿ`、`σ_e' = σ_e bⁿ`、`p'(θ) = p(θ cⁿ)`，需 `a ≤ b`。
  - 天气贴图 R 密度、G 类型；高度密度剖面查表；4 次递增距离的太阳阴影采样；时间指数移动平均与历史重投影。
  - 报告数据：720p 半分辨率 0.91 ms、1080p 1.60 ms（Xbox One，最坏地平线视角约 3/5 画面有云、16 次采样、N=2）。
- **对本项目的映射与状态**：`备选收集`。公式可用于任何体积步进式实现；其中“解析积分”能减少步进数，但是否适用于多截面 2D 层不能从前提出发。

### Patry 2021 · Real-Time Samurai Cinema（Ghost of Tsushima）

- **来源与许可**：SIGGRAPH 2021 Advances in Real-Time Rendering，<https://www.realtimerendering.com/advances/s2021/jpatry_advances2021.pdf>；数值据 [bevy_elements clouds 研究笔记](https://raw.githubusercontent.com/dark-incorporated/bevy_elements/refs/heads/main/docs/research/clouds.md) 的转引。
- **原始前提与约束**：不逐像素 raymarch；将云投影到 768² 的抛物面云图（paraboloid cloud map），用**时间切片**在约 60 帧内轮流更新；每帧只合成已完成的部分。
- **核心数据与机制**：
  - 密度抗锯齿用解析导数，而不是多次屏幕采样。
  - 受光用预计算的天空 LUT 做多次散射；HG 不对称度随透射率变化：背向散射 `g ≈ −0.15` 并乘约 2.16 补偿多次散射，前向 `g ≈ 0.85`，产生银边。
  - 与 Horizon/Frostbite 的每像素步进相比，这是把开销摊到多帧、并且先缓存到天空域的另一条路线。
- **对本项目的映射与状态**：`备选收集`。它仍需世界/云图生成与多帧历史；没有“同一三维体在多个截面采样”的假设。

### Hasegawa et al. 2017 · A Case Study of FINAL FANTASY XV（SIGGRAPH Asia Course）

- **来源与许可**：SIGGRAPH Asia 2017 Courses，DOI <https://doi.org/10.1145/3134472.3134475>；内容据检索摘要与会议页。
- **原始前提与约束**：将光线步进结果缓存到天空穹顶纹理，而不是每帧对每个摄像机视图重算。
- **核心数据与机制**：
  - 光线步进输出存入 `1536 × 1536 RGBA8` 纹理 ×3；天空穹顶切 64 片，每帧更新 1 片；
  - 时间累积使用 4 帧 ETM；最终把当前帧天空色再乘回去。
- **对本项目的映射与状态**：`备选收集`。是“天空穹顶缓存”路线的直接先例；原文片数、纹理数量和 ETM 帧数均是其实现取舍，不是普适常量。

### clayjohn · Godot Volumetric Cloud Demo v2

- **来源与许可**：<https://github.com/clayjohn/godot-volumetric-cloud-demo-v2>（README 公开；实现为 Godot 4.2+ 计算着色器 + sky shader）。
- **原始前提与约束**：用 3D 噪声体做半球光线步进的缓存版本，针对低开销更新而不是每帧全量重算。
- **核心数据与机制**：
  - 把半球渲染到纹理，半球的更新摊到 64 帧；两份缓存纹理之间插值以隐藏切换；
  - README 称比 v1 快约 20×；代价是更新很慢，太阳必须移动得慢才不显眼；
  - TODO 里仍写着层级化 raymarch 与更好的透射率 LUT；它需要 Forward+ 或 Mobile 后端。
- **对本项目的映射与状态**：`备选收集`。量化的缓存摊销与“时间连续性代价”可直接参考。

### bevy_elements 云研究笔记（第三方实现记录）

- **来源与许可**：[clouds.md](https://raw.githubusercontent.com/dark-incorporated/bevy_elements/refs/heads/main/docs/research/clouds.md)、[cumulus-shape.md](https://raw.githubusercontent.com/dark-incorporated/bevy_elements/refs/heads/main/docs/research/cumulus-shape.md)、[cloud-lighting.md](https://raw.githubusercontent.com/dark-incorporated/bevy_elements/refs/heads/main/docs/research/cloud-lighting.md)。是第三方对论文的阅读笔记和实现报告，不是原始论文。
- **原始前提与约束**：Bevy + WGSL 的实时天空与云；对 Horizon/Nubis/Frostbite 的公式做数值汇总，并记录自己的偏差。
- **核心数据与机制**：
  - `clouds.md` 约 125 KB：列出噪声配方（Perlin-Worley 3 层 128³ 与 detail 32³ 的具体 cell 数）、R/G/B 天气通道、覆盖侵蚀、步进梯度、6 个太阳光样本、powder、多次散射、时间重投影与实测 ms。
  - `cumulus-shape.md`：记录“高度剖面 + value erosion”与若干反例（平顶、台阶、弱 detail 侵蚀、纹理平铺尺度不当）。
  - 部分实测：`elements_clouds_*` pass 在 RTX 3090、1920×1080 PartlyCloudy 最小总耗时 Low 0.456 ms、Medium 0.298 ms、High 0.373 ms、Ultra 0.397 ms；High 在 4K 为 0.781 ms。不同 pass 的时间戳来自不同样本，笔记自身注明这不适合直接比较。
- **对本项目的映射与状态**：`备选收集`（作为检索与实现对照，不替代原始论文）。

### Platinguin · Godot-Cloud-Worlds

- **来源与许可**：<https://github.com/Platinguin/Godot-Cloud-Worlds>，README 写明是原型、非生产可用。
- **原始前提与约束**：可被玩家穿行的体积云；Godot 4.2.2。
- **核心数据与机制**：
  - 预烘焙 SDF 纹理引导射线步进，命中云表面后改成固定步长采样体积纹理；
  - 每个像素只做一次光方向步进（SDF 指导、步长可变，并随距离减少），而不是每个云内样本都算光；
  - 已知问题：不能生成 cubemap 反射、不能给物体投射阴影、后处理造成透明排序问题。
- **对本项目的映射与状态**：`备选收集`。SDF 引导跳步 + 一次光照步进，是减少体积采样负担的一种具体方案。

### GameCrew AI · Godot 4 Compatibility（WebGL 2）天空体积云

- **来源与许可**：<https://gamecrew.ai/techniques/godot/volumetric-clouds-sky-webgl>，一篇带完整 GDShader 代码的教程（2026-12-18 修订）。
- **原始前提与约束**：Godot 的 `shader_type sky` 中直接步进一个高度带 `[base_y, top_y]` 的云 slab，没有 3D 纹理；用程序化 3D hash fBm；兼容渲染器，性能有限。
- **核心数据与机制**：
  - 只对高于地平线一定角度的射线与云 slab 求交，然后 `20` 步（可见天空）/ `6` 步（`AT_CUBEMAP_PASS` 的辐照度缓存）步进；
  - `cloud_scale=0.0022`，云层 `140–320` 世界单位；three-octave 3D fBm 权重 0.55/0.30/0.15；
  - `sample_cloud` 先算 `profile = clamp(h/0.18)·clamp((1−h)/0.45)`，再 `d = clamp((n−(1−coverage))/max(0.1,coverage),0,1)·profile`；
  - Beer–Powder：`E(τ)=2·exp(−τ)·(1−exp(−2τ))`；双 lobe Henyey–Greenstein（g = −0.25 与 0.65，混合 0.72），并加 `silver` 权重；
  - 每步只在 `d > 0.003` 时取一次太阳方向样本 `d_sun`（偏移 36），`σ=0.048`，`dt` 积分。
- **对本项目的映射与状态**：`备选收集`。这是一个可直接对照的“低预算 sky shader 步进”样例，使用了 3D 噪声但只覆盖高度带，不是全天空；其正确性由教程作者声称的编译验证支撑，未见独立论文出处。

### Lithium-Voxel-Engine · voxel clouds

- **来源与许可**：<https://github.com/BerkZerker/Lithium-Voxel-Engine/blob/main/docs/systems/sky.md>（只转述设计文档，未复制代码，许可未在本轮核对）。
- **原始前提与约束**：体素世界中的可飞入云体积；默认不透明白块、密集堆叠，也可用 `--cloud-density 0.08` 做半透明边缘/薄云。
- **核心数据与机制**：
  - 2 m 立方格，每个 2 m 柱最多 128 个格（128-bit mask 掩码）；2D 基础密度为两层整数 value noise 加 coverage 阈值；按密度做二次衰减的穹顶高度；两层 3D value noise 侵蚀顶部与边缘；薄柱抬升云底形成“透镜”状底面，厚柱抬得少。
  - 5 级 clipmap：格边长 `2, 4, 8, 16, 32 m`，粗格要求覆盖其下至少一半的细格；分别覆盖约 1、2、4、8、16 km。每级有 1024×1024 列窗口（16 MiB）+ 阴影图（4 MiB）。
  - 绘制不用三角网格：射线先裁剪到云层 slab 和场景深度，再以块/超块最高格跳过，其余列用 2D DDA 找到列内的格；每段连续云格按进入点的受光与 Beer–Lambert 衰减合成。
  - 视程步进实际每帧只走 4×2 tile 中的 1 个像素，其余像素用上一帧沿同一视线的重投影历史；静止相机 8 帧收敛。移动相机另有深度检查、disocclusion 与最多 8 帧强制重走。
  - 受光仍非简单“方块面亮度”：进入点向太阳做 7 次、间距倍增的短步进，Beer–Lambert 加三个多次散射八度（前向 + 各向同性 lobe）；再乘天空/地面环境光；太阳阴影用 R32Float 云影图。
  - 文档的“被否决设计”表明确写着：像实心方块面那样给云受光被否决，改为每个进入点做短步进；高分辨率平滑体积噪声云被否决，改为体素格按体积着色。
  - 已知限制：快飞行时边缘可能滞后 1–2 帧/滑移几像素；粗一级 LOD 的云的形状会稍变；最粗级之外没有云。
- **对本项目的映射与状态**：`备选收集`。这是目前找到的、完整说明“方块云”数据、绘制、受光、LOD 与时间累积的公开实现记录，可逐段对照其成本与复杂度。

### nonamecrackers2/simple-clouds · Minecraft 的 GPU 体素云

- **来源与许可**：<https://github.com/nonamecrackers2/simple-clouds>；本轮只读项目简介，未核对许可证与全部源码。
- **原始前提与约束**：Minecraft 云与天气渲染 mod；计算着色器半实时生成云。
- **核心数据与机制**：公开简介称其用 compute shader 遍历 3D 体素网格，把每个立方格与多层 3D 噪声比较，命中的格生成顶点（`cube_mesh.comp`、`CloudMeshGenerator` 等）；支持客户端/服务端同步天气。即“GPU 上做体素占据 + 网格生成”，与 Lithium 的 DDA 路径不同。
- **对本项目的映射与状态**：`备选收集`。可作为“方块云网格化”路线的实例索引，未做性能或视觉验证。

### 2D 屏幕/天穹云参考（不是体积步进）

- **Godot Shaders · Smooth 2D Cloud**，<https://godotshaders.com/shader/smooth-2d-cloud/>：Perlin 与 Cellular 噪声相乘后阈值判别，并做了 35×35 的高斯模糊；`canvas_item` 屏幕空间着色器，CC0 许可。只提供二维轮廓/边缘形状参考，不含深度、光照与自阴影；状态 `备选收集`。
- **Alt-Tabby · 2D Clouds（drift，源自 Shadertoy 4tdSWr）**，<https://github.com/cwilliams5/Alt-Tabby/blob/a9ca8701adc19cc5674e9df131e592d5119e791b/src/shaders/2d_clouds.hlsl>：屏幕空间二维 fBm + ridged noise，参数 `cloudcover=0.2`、`cloudalpha=8.0` 等；只做平面噪声密度和颜色，不含体积深度；状态 `备选收集`。
- 一条未能定位原始链接的检索摘要称存在“sky shader 中投影到弯曲平面、无 raymarch、大噪声 + 反相 cellular puff、朝太阳重采样一次、共 7 次纹理采样”的 2D 云做法。检索只返回聚合页，**未核实作者/许可/源码**，仅作为继续检索的线索，不采用。

---

## 与本项目已有试验的关系

- 2026-12-21 曾短暂加入又撤回 `cloud-layer`：平面云层 `1.10–2.20 km`、固定观察高度 `0.12 km`、64 步中点采样、4 个太阳阴影样本、按步长淡出高频八度；记录称近地平线仍有颗粒/等高线残留。撤回后的代码与记录不在现行仓库中，相关记录见 git 历史 `6157c88` 与 `c482e73`。
- 当前 far-cloud 的 `domes`（椭球云冠 + 3 个深度截面 + 深度差分伪法线 + 2 个邻域遮蔽样本 + bump）仍是默认基线；`dynclouds` 是第一次外部算法试验，结果见上。

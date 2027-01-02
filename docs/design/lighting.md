# 增强光影

**现行设计** · [文档导航](../README.md) · 相关：[天空与云](sky.md) · [方块与模型](blocks.md) · [资产协议](assets.md)

游戏的[光影页](../guide/play.md#光照模式)提供三个方案。经典按方块朝向和昼夜调整材质亮度。增强与 Mellow 共用太阳级联阴影贴图、PBR、高度视差、点光源和玻璃透射资源；第二个光影由独立模块包 [mellow-core](../../crates/mellow-core/README.md) 维护地表与本影大气着色、天空日周辐射、沿山脊线的丁达尔体积光束及 Mellow 显示流程，第一个光影（增强）保持不变。

## 代码入口

| 要做的事 | 从这里开始 |
| --- | --- |
| 选择和保存方案 | [光影页](../../src/ui/frontend/lighting.rs)、[偏好](../../src/settings.rs)、[应用设置](../../src/render/mod.rs) |
| Mellow 独立光影与丁达尔光束 | [独立核心](../../crates/mellow-core/src/lib.rs)、[地表与本影大气](../../crates/mellow-core/src/light.wgsl)、[山脊光束](../../crates/mellow-core/src/shafts.wgsl)、[显示入口](../../crates/mellow-core/src/post.wgsl)、[游戏资源](../../src/render/post/mellow.rs) |
| 太阳级联阴影、时刻与 GPU 接入 | [投影与时间换算](../../crates/lighting-core/src/shadow.rs)、[游戏帧](../../src/render/frame.rs)、[矩阵绑定](../../src/render/shadow.rs) |
| 远山投影与加载顺序 | [工位](../../factory/lighting/src/frame/mountain.rs)、[侧壁判定](../../crates/mesh/src/side.rs)、[游戏瓦片提交](../../src/render/tile.rs)、[视觉时钟](../../src/render/clock.rs) |
| 独立太阳投影网格 | [按列生成几何](../../crates/mesh/src/shadow.rs)、[游戏适配](../../src/world/terrain/tile/mesh/shadow.rs)、[工位驻留和换档](../../factory/lighting/src/frame/mountain/proxy.rs)、[自然地形对照](../../factory/lighting/src/frame/mountain/proxy/natural.rs) |
| 环境光、直射、镜面、日照色板 | [light.wgsl](../../crates/lighting-core/src/light.wgsl)、[daylight.rs](../../crates/lighting-core/src/daylight.rs) |
| 全局参数、大气透视与天气 | [shaders/lighting.wgsl](../../shaders/lighting.wgsl)、[src/render/sky.rs](../../src/render/sky.rs) |
| 材质、法线、视差、AO | [shaders/material.wgsl](../../shaders/material.wgsl) |
| 地形与植被着色 | [shaders/chunk.wgsl](../../shaders/chunk.wgsl)、[shaders/vegetation.wgsl](../../shaders/vegetation.wgsl) |
| 局部点光源与玻璃透射 | [分灯](../../crates/lighting-core/src/bins.rs)、[local_lights.wgsl](../../crates/lighting-core/src/local_lights.wgsl)、[transmission.wgsl](../../crates/lighting-core/src/transmission.wgsl) |
| 静态遮挡缓存与动态受光 | [页更新](../../src/render/local_lights/occlusion.rs)、[按灯生成](../../crates/lighting-core/src/visibility.rs)、[片元查询](../../crates/lighting-core/src/visibility.wgsl) |
| HDR 曝光、泛光与接触遮蔽 | [公共参数](../../crates/lighting-core/src/post.rs)、[post.wgsl](../../crates/lighting-core/src/post.wgsl)、[blur.wgsl](../../crates/lighting-core/src/blur.wgsl)、[游戏管线](../../src/render/post.rs) |
| 工位光照图、参考受光和显示 | [有界体素光场](../../crates/voxel/src/light.rs)、[角点采样](../../factory/lighting/src/frame/lightmap.rs)、[mellow-core](../../crates/mellow-core/src/lib.rs) |

## 当前机制

`minecraft` 与 `lighting` 通过[工作区依赖](../../Cargo.toml)共用 [lighting-core](../../crates/lighting-core/README.md)。核心提供 CPU 算法、配套 WGSL 和默认的空观察点，不创建设备、不读取世界。改动核心会影响两个宿主的下次构建。[游戏管线](../../src/render/pipeline.rs)提供真实材质与天气、绑定、快照相机和绘制入口，按页增量刷新；[光照工位](../../factory/lighting/README.md)从固定快照完整打包，可替换观察点收集统计。

- **直射、补光与环境**：直射光、天空散射和地面反射分别控制；背光面保留层次。植被、方块与远景共用同一套光照计算。
- **太阳镜面反射**：几何面和材质法线都要朝向太阳，材质法线还要朝向观察者。视线与光线相抵、无法确定半程向量时不产生高光。只在写入半精度 HDR 目标时限制可表示的最大值，不把高光截到显示白色。
- **太阳级联阴影**：宿主把太阳方向和世界高度上限交给 [Projection](../../crates/lighting-core/src/shadow.rs)，由同一投影生成四级矩阵与着色器深度跨度。光线接近竖直时改用 Z 轴作为上方向，避免视图基退化。各级按纹素对齐减少移动抖动，游戏只在跨过对齐边界或太阳、几何变化时更新。
- **大气透视**：由天气与观察距离决定（不读取相机或地形高度），可见边缘再叠加裁剪淡出。方块、远景瓦片与植被共用同一公式。`MC_AERIAL_PERSPECTIVE=off` 可关闭。
- **增强显示**按太阳高度调整曝光并做 AgX 风格色调映射与泛光。降采样先用双线性采样覆盖源区域的四个象限，再提取亮度并模糊，避免细小高光漏采。合成时使用 FXAA，并读取深度重建位置，压暗凹角和物体根部。
- **Mellow Display（独立包 `mellow-core`）** 使用独立的地表受光与天空管线：背光自遮挡与超出 1024 格级联阴影后的低太阳体素台阶遮挡衔接，阴影内扣除朝太阳方位的低空暖色环境补光；挡住低太阳的山体视线空气柱落入山体本影，大气透视只混入冷色多散射天光基底，不再混入未遮挡日周橘红霞光。后处理在泛光前执行半分辨率屏幕空间深度遮挡径向步进（2×2 深度山脊抗锯齿、齐次裁剪空间向日步进、IGN 抖动与 Henyey-Greenstein Mie 前向相函数），生成沿山脊轮廓与山谷垭口散射的丁达尔体积光束，随后进入三级泛光（含低太阳暗剪影防洗白保护）与[曝光、Uchimura 色调映射、自然饱和度和抖动](../../crates/mellow-core/src/display.wgsl)。窗口变更尺寸时重建中间纹理与绑定，退出该档时释放。两种增强方案间切换时复用日照、远山投影和局部灯资源。
- **直通和界面**。经典、调试模式以及关闭后处理时直通场景颜色。HUD 在最终显示之后叠加。标题页选择会写入偏好，进图时才创建世界渲染器。暂停菜单使用同一页并立即应用设置。F7 切换增强总开关，经典期间记住显示偏好。
- **局部光与透射**：见[方块与模型](blocks.md)。

## 静态遮挡与动态受光

增强模式缓存的是**一格内任意起点到灯心所在格的确定遮挡结论**，不是最终亮度。先执行原来的同高度掩码排除，再按偏移后的起点格与灯心格的坐标差查表。地形、植被和带姿态的模型仍用当前像素的位置、法线、灯参数和观察距离计算受光。灯在同一格内移动或改变强度只更新灯表，不重算遮挡。

- **只跳过能证明的射线。** [按灯扫过四个水平方向的象限](../../crates/lighting-core/src/visibility.rs)，用位运算同时处理一列的接收高度。两端格围出的盒子除灯自身外全空，透射率必为一；严格位于两端之间的任一完整实心截面能保证透射率为零。其余按原 DDA 逐像素处理，保留半砖、彩色玻璃、边框和阴影边界。判据与[独立预判核对](../../factory/lighting/docs/validation.md#三维遮挡预判)相同，但不在片元里扫盒。
- **按源格共享，按页失效。** 一个灯心格可能出现在多个接收段，所有引用共享同一槽。复用遮挡页发布和卸载时提取的「非空、整格实体」两组列位图。只有位图改变才使本页和邻页的相关槽失效。跨段移动重新核对局部坐标和灯表，不读未加载区块。
- **每帧有上限。** [宿主](../../src/render/local_lights.rs)分帧生成并上传，先写位图再发布引用。还未更新的槽当帧即撤销；超出缓存容量、坐标范围或还未就绪的灯继续走原路径，不压低强度、不减少分段选灯上限。无灯时释放 CPU 缓存，切回经典模式时释放增强模式的 GPU 缓冲。

## 从工位接入游戏的前提

[四档对照](../../factory/lighting/README.md#光影表现对照)允许单独选受光或显示。游戏的 Mellow Display 对应工位的 `--look display`。带有光照图受光的 `lightmap` 和 `reference` 仍在[固定场景工位](../../factory/lighting/docs/validation.md#光影包的固定场景移植)验证。接入流式世界前需要解决下列输入问题。

| 目标 | 现成输入 | 接入时要验证的边界 |
| --- | --- | --- |
| 天空光、方块光和角点 AO | [有界求解器](../../crates/voxel/src/light.rs)、[页发布游标](../../src/world/streaming.rs)、[灯和动态控制](../../src/render/local_lights.rs) | 全量求解可作小场景真值。流式世界要处理未知邻页、上方遮挡、光源撤销、跨页传播和过期结果。卸载要检查驻留页，模型开关可能独立于页发布变化 |
| 光级送到地表 | [压缩顶点](../../crates/mesh/src/vertex.rs)、[贪心合面](../../crates/mesh/src/mesher.rs)、[受光入口](../../shaders/material.wgsl) | 合并只看方块、角点 AO 和熄灭状态。大面四角可能全暗而中心有光，见同一平地的[游戏建网测试](../../src/world/light.rs)和[工位角点测试](../../factory/lighting/src/frame/lightmap.rs)。可按表面位置采样独立光场，或按光级拆面再插值。前者需核对采样与遮挡边界，后者会增加几何量和改灯时的重建范围 |
| 跨帧抗锯齿、时域降噪 | [当前帧矩阵和整数锚点](../../src/render/uniforms.rs)、[场景颜色和深度](../../src/render/frame.rs) | 需要上一帧视图、锚点换算、历史缓冲及失效判据。移动模型要处理姿态变化，换世界、镜头跳转、分辨率变化和页面替换时需验证历史拒绝 |
| 远处遮挡和灯光 | [远景分层摘要](lod.md#核心机制)、[级联阴影](../../src/render/shadow.rs) | 粗级会丢细小遮挡和火把。先明确需保留的遮挡物、光源及近远交接范围，再验证切级连续性 |

光级和遮挡缓存都属于可重建的派生数据。检查动态光场时，对同一小场景依次执行加灯、隔墙、拆墙、灭灯和卸载重载。每次稳定后逐格对照已知完整邻域的全量解，再核对合并前后同一地面的内部采样。检查天窗还要覆盖开顶和封顶，竖直天空光的影响可沿整列传递。

## 已知限制

- 平坦无遮挡区域原本就能跳过遍历；密集玻璃和不规则洞穴常需精算。缓存不消除逐灯筛选，也不引入动态实体投影。
- 几何变化时四级阴影仍然整体失效重绘。
- 远景超出阴影范围后没有地形自遮挡近似。
- 游戏尚缺环境反射探针和间接光。工位的光级传播只记录两个标量，表面反射的能量和颜色需要其他数据。
- 动态云影已移除。

### 超远距离山体投影异常

- **加载初期的碎影。** 开发者观察到低太阳下远山的长影出现断裂和缺块。工位复现了缺邻居时山体丢失朝阳侧壁的情况。游戏用独立投影保留侧壁，并在[进图](lod.md#进图和首帧)时等待画外山体就绪。移动时仍可能遇到山体数据尚未到达或粗级漏采的情况。
- **背对山体时的错影。** 开发者观察到远山移出画面后投影可能改变。[游戏阴影绘制](../../src/render/frame.rs)按太阳视锥筛选已提交几何，工位固定几何与时刻后转身未出现差异。实时天空按整分钟更新，低太阳附近单次更新就能显著移动影边。游戏中需对照冻结时刻和实时时钟，按面向山体、背对、转回的顺序同时记录视觉时刻、几何代次、级联重绘和同一处地面的可见度。

### 远山投影工位

[远山实验](../../factory/lighting/README.md#远山投影对照)手动安排缺邻居、平地已到但山体沿用旧网格、接缝已重建三种状态。基线使用单层不透明列，中央山脊延伸到接缝，两翼终止于瓦片内部。工位按共享选档结果替换父子瓦片。

每组强制重绘四级太阳深度，另记相机视锥可见数。故障组故意先套相机视锥，验证能检出画外投影物丢失。接收面固定在世界坐标，调用 `lighting-core` 的 `sun_visibility` 逐点回读浮点可见度。转身时只改朝向，跨分钟时只改时刻。[实测与判据](../history/lighting/mountain.md)

### 独立太阳投影网格

开启增强光照和阴影后，游戏的[太阳深度绘制](../../src/render/frame.rs)使用近景聚簇和每块远景瓦片独立持有的投影网格。两者都按太阳级联视锥筛选。光照工位的 [`--compare proxy`](../../factory/lighting/README.md#独立投影对照)与游戏共用实体段建网算法。

- **按实体段建网。** `mesh::shadow::sun_quads` 接收按 Z 行、X 列排列的方格，每列由升序、不重叠的不透明高度区间 `[lo, hi)` 构成。内部扣除邻列遮挡，外缘逐段保留本列截面。两片相接处重合的实体截面位于实体内部，段间的空气仍可透光。太阳在上半球，背面剔除允许省去底面。核心沿行合并连续同高面，输出瓦片局部四角。
- **游戏的实体来源。** [瓦片适配器](../../src/world/terrain/tile/mesh/shadow.rs)用存档面片和算法摘要层还原本档列，排除近景已接管的单元，保留近景侧补面。实体按段顶材质筛选。树干、树冠和需要透明度裁剪的方块沿用材质顶点，水面排除，玻璃交给透射路径。
- **按瓦片持有缓冲。** 游戏沿用压缩顶点和共享显存池，两份网格共用整数原点，各自保存包围盒。内容、近景遮罩或近远接缝变化时，投影与显示网格整批提交，上传失败整批回滚。相邻远景换档只更新显示接缝。关闭阴影会退休投影分配，重新开启时补齐驻留瓦片。工位使用位置缓冲，每次观测强制重绘深度。
- **分开验证采样和分块。** 山脊和山洞与同档、跨瓦片查邻的逐列网格对照。只取最高面的反例会封死山洞。自然地形用同一批简化列分别构造整片和四块，原高度和统一平移后的掠射条件都逐格核对。平移量由中线的太阳射线算出。[方法来源](../research/shadow-proxy.md) · [实测](../history/lighting/shadow-proxy.md)

该路径依赖山体本身的数据。游戏的[水平漏采和垂直截断](lod.md#已知限制)也会影响投影。存档面片将相接的实体合并后，段顶材质只能近似代表整段的透光性。

## 验证

`cargo test --locked -p lighting-core` 无需 GPU，核对太阳轨迹、级联投影、遮挡失效与后处理参数。再在[独立光照工位](../../factory/lighting/README.md)对照复杂场景、各项光照贡献和 GPU 帧耗时。工厂的分砖和 Morton 不是游戏设置。两端共用算法，仍需在游戏检查日光透射、局部灯、页面修改和实际材质。

有可用 GPU 或软件 Vulkan 时，`cargo test --locked render::pipeline::tests -- --ignored` 直接调用生产着色器，检查反射方向和泛光降采样的像素权重，不依赖世界或本地材质包。

```bash
cargo test --release --locked -p minecraft -- --ignored --test-threads=1 mellow_display_switches frontend_visual_smoke_capture
cargo test --locked -p minecraft render::transmission::tests -- --ignored --test-threads=1
cargo test --locked -p minecraft torches_add_warm_light -- --ignored --test-threads=1
cargo test --locked -p minecraft dense_torch_frames -- --ignored --test-threads=1 --nocapture
MC_VIEW_RADIUS=2 MC_LOAD_RADIUS=16 MC_FAR_RADIUS=1024 MC_LIGHTING=enhanced \
  cargo run --release --locked -p minecraft -- capture --map door-study --seed 42 \
  --camera 8.5,16.62,12.5,0,-7.5 --time night --resolution 640x360 \
  --wait 3 --no-post --output captures/local-visibility/door.png
for preset in classic enhanced mellow; do
  MC_VIEW_RADIUS=2 MC_LOAD_RADIUS=16 MC_FAR_RADIUS=4096 MC_LIGHTING="$preset" MC_ATMOSPHERE=clear \
    cargo run --release --locked -p minecraft -- capture --seed 42 --resolution 960x540 \
    --time 42600 --converge-frame --wait 45 --output "captures/lighting-game/$preset.png"
done
```

`dense_torch_frames` 在超平坦空地和墙阵各测远近两个机位。从首帧开始逐帧核对预热期间的完整 RGBA，再在同一管线中清零或恢复缓存引用，与首帧对照，打印包含回读的稳定帧中位耗时。它不测冷启动和持续编辑的耗时，不能代替[独立显卡的无探针计时](../../factory/lighting/docs/local-lights.md#静态遮挡缓存对照)。`door-study` 的固定等待截图只核对近景，不保证远景收敛。

按同一机位依次拍 `noon`、`sunset`、`night`，并用 `MC_LIGHTING=classic` 与 `--no-post` 分别核对轮廓和曝光。不要同时换材质、调曝光和改光照。

## 候选方向

- 阴影级联边界与偏移优化、GTAO 与现有 AO 的取舍。
- 基于多层地形摘要的远山阴影/遮挡近似。
- 谷雾与体积散射。
- 跨区块天空光/方块光传播与间接光。
- 与天气联动的立体云层。

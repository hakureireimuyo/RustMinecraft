# Mellow 3.5.1 的光照图与显示流程

**已采纳（工位受光与显示、游戏显示）** · [外部资料](README.md) · [固定场景移植](../../factory/lighting/docs/validation.md#光影包的固定场景移植) · [四档重放](../../factory/lighting/README.md#光影表现对照)

## 光影包从哪里取得光

用火把举例。游戏知道哪一格有火把、哪一格有墙，算出每格的方块光与天空光。建网时把附近几格的值合成角点光级。Iris 负责让光影包能读到这些值，并在正确阶段调用它的着色器。Mellow 决定如何把这些数值变成表面颜色，随后处理整张画面的亮度和色彩。

| 层 | 交给下一层的数据 | 在本项目里的对应位置 |
| --- | --- | --- |
| 世界和建网 | 几何、法线、底色、遮蔽系数、方块光和天空光 | [固定场景](../../factory/lighting/src/frame/fixtures.rs)、[有界光场](../../crates/voxel/src/light.rs)、[顶点采样](../../factory/lighting/src/frame/lightmap.rs) |
| Iris 等光影加载器 | 着色器入口、各阶段的输入输出、纹理、相机、时间和天气参数 | [工位着色器装配](../../factory/lighting/src/shader.rs)、[渲染器](../../factory/lighting/src/frame/renderer.rs)、[后处理](../../factory/lighting/src/frame/post.rs)按需提供对应输入 |
| Mellow 光影包 | 顶点与片元受光、天空配色、全屏泛光与显示转换 | 编译进 `lighting-core` 的 [reference 模块](../../crates/lighting-core/src/reference.rs)。工位可组合受光与显示，[游戏光影页](../guide/play.md#光照模式)可选择显示部分 |

Iris 是 Minecraft Java 版的开源光影加载器。它规定了光影程序能读取什么、在什么时候执行。`gbuffers_terrain` 绘制地形，`composite` 系列对已有缓冲做全屏处理，`final` 负责送到屏幕。原包面向 Iris 和 OptiFine。工位使用 Rust、wgpu 和 WGSL，直接执行选定的移植逻辑。若要直接读取任意光影包 ZIP，还要实现文件约定、宏和配置、着色器兼容、资源绑定与各阶段执行顺序。

参考 [Iris 官网](https://www.irisshaders.dev/)、[程序执行顺序](https://shaders.properties/current/reference/programs/overview/)、[统一参数](https://shaders.properties/current/reference/uniforms/overview/)、[光照坐标](https://shaders.properties/current/reference/attributes/gl_multitexcoord1/)与 [Sodium 的角点采样机制](https://github.com/CaffeineMC/sodium/blob/dev/common/src/main/java/net/caffeinemc/mods/sodium/client/model/light/smooth/AoFaceData.java)。工位按自身介质和模型规则实现角点近似。

直接加载光影包时可评估 Rust 的 [horizon-shaders](https://github.com/horizon-rust/horizon/blob/main/crates/horizon-shaders/src/lib.rs)。它能读取目录或 ZIP、解析选项与宏、预处理 GLSL 并生成 Naga 模块和资源接口。[依赖清单](https://github.com/horizon-rust/horizon/blob/main/crates/horizon-shaders/Cargo.toml)还引用 Horizon 自身的核心库。宿主仍负责提供光级、相机和纹理，调度各阶段并更新随世界变化的缓存。该候选与本项目的 Mellow 兼容性尚待实测。

## 来源与范围

- TheCMK 的 [Mellow 3.5.1 发布页](https://modrinth.com/shader/mellow/version/PBhzx8fG)与[上游源码](https://codeberg.org/TheCMK/mellow-shader)。以发布包默认宏为准，项目 ID `BUxf36AP`，版本 ID `PBhzx8fG`。移植保留 [TheCMK 及 Uchimura 实现作者 Damien Seguin 的 MIT 声明](../../crates/lighting-core/src/reference/LICENSE)。
- 发布包 SHA-512 为 `62a1892563f27fc1ae66e047d52f2b9979c7a67c5dab3ad14089aac721f840d3f663e5b7903de0b21fe3c1798eb5eb698b867483cc32f405153803ee05e898c6`。
- 核对 `shaders/lib/settings.glsl`、`lib/light_colors.glsl` 和 `shaders.properties`。采用主世界默认色板 1、静态阴影、单色方块光、泛光和 Uchimura。宿主固定晴天、满月、界面亮度 0.5、夜视与黑暗效果为零。天空方向沿用项目太阳轨迹，群系天空输入取项目当前线性天顶色。
- 本次关注地表受光、背景天空渐变和显示。天气、云、雾、星空、地下天空压暗、水体、特殊材质与各维度逻辑在本次范围外。工位材质使用项目方块底色与固定玻璃混合。

## 地表受光

原包入口为 `program/gbuffers_terrain.vsh`、`program/gbuffers_terrain.fsh`。辅助函数见 `lib/util.glsl`、`lib/colors.glsl`、`global/lighting/lighting.glsl` 和 `global/lighting/shadows.glsl`。移植见 [surface.wgsl](../../crates/lighting-core/src/reference/surface.wgsl)。

1. **两路光级。** 顶点的 X 是方块光，Y 是天空光。对任一路光级 `k ∈ [0,15]`，原包快速路径读取 `16k`，转换为 `u = 16k/256 + 0.03125`，再算 `q = max(1.06667u − 0.0625, 0)`。方块光再取 `q^2.4001`，天空光保留 `q`。先做非线性变换，再插值到像素。
2. **角点遮蔽。** `separateAo=true`，原包将纹理色、顶点染色与角点 AO 相乘，再用 `c × (c × (0.305306011c + 0.682171111) + 0.012522878)` 转到线性空间。若提前线性化，墙角衰减会变。
3. **昼夜。** 项目一天 86400 秒，原包一天 24000 刻。将两者归一为相位 `t`。`min(2|sin(2πt)|, 1)` 给白天或夜晚权重，其余分配给日出或日落。原包另用弯曲的太阳角度控制日月直射的交替和淡出。环境光按法线朝向混合地平线色与天顶色，再与时段底色混合。
4. **静态可见度。** 朝向光源的表面取 `smoothstep(0.85, 0.96, 天空光)`。整级 13、14、15 对应的静态可见度约为 0、0.489、1。这个值描述天空开放程度，无法编码玻璃颜色，也无法定位特定方向上挡住太阳的横梁。
5. **合成。** 环境项在最低照明和方向补光之间按天空光插值。直射项为日月光色乘法线余弦与可见度。局部项以暖色 `(1, 0.75, 0.5)` 线性化后乘方块光。三项之和再乘线性底色。工位的每格方块光保留最强传播值，多盏灯叠加的结果会和项目逐灯求和不同。

## 全屏显示

原包入口为 `program/composite2` 到 `composite8` 以及 `program/final.fsh`，色调映射见 `global/post/tonemap.glsl`。移植见 [display.wgsl](../../crates/lighting-core/src/reference/display.wgsl)。

- 从全场景 HDR 颜色做三级泛光。第一级以 128 像素高为目标，最多半分辨率，之后逐级减半。下采样加权取 13 点，上采样取 4 点并叠加到细一级。工位使用独立纹理，原包把各级放在同一图集。
- 将三级叠加值除以 3 得到 `B`。在晴天，用 `(0.5 × 亮度(B) + 0.5) × 0.4 / 1.667` 作为从场景向 `B` 的混合比例。曝光乘 1.7，经 Uchimura 曲线压缩、`1/2.2` 次幂、自然饱和度 1.2 和 IGN 抖动输出。工位写入 sRGB 目标前反解硬件编码，避免二次增亮。
- 固定受光切换显示时，项目原有的 FXAA、接触遮蔽和暗角也会一起切换。定位单个算子时要看同一份 HDR 输入。PNG 上的截断值和抖动值不能反推完整 HDR。

## 核验边界

- 将发布包的 `get_lightmap`、`tweak_lightmap_vertex`、`tweak_lightmap`、`get_shadow_static`、昼夜配色、Uchimura、`apply_vibrance` 和 `ign` 函数放进 OpenGL 计算着色器，向 WGSL 提供同一批输入。覆盖全部 256 种整数光级组合和 64 组分数光级，穿插 16 个时刻、正反面和多档 HDR。显示核验从已叠加的泛光值开始。
- 工位保留白天、日落前和午夜的[固定输入](../../factory/lighting/src/shaders/reference_probe.wgsl)与[原 GLSL 输出](../../factory/lighting/src/frame/reference.rs)。`lighting check` 在 GPU 上核对数值、两种受光的后处理旁路一致性和重复出图。此检查独立于原包下载和 Java 客户端。
- 场景图对照的是项目原版与移植效果。宿主光场、网格、泛光纹理边缘和完整 Iris 帧的逐像素一致性仍需单独的输入与参照。游戏接入的依赖见[从工位接入游戏的前提](../design/lighting.md#从工位接入游戏的前提)。

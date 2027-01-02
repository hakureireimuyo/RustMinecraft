# Mellow 独立光影核心

**现行设计** · [光照共享核心](../lighting-core/README.md) · [光照工位](../../factory/lighting/README.md) · [游戏光影](../../docs/design/lighting.md)

`mellow-core` 独立承载第二个光影（Mellow）的着色算法与后处理参数，不依赖窗口、GPU、世界生成或第一个光影的后处理管线。`lighting` 工位与 `minecraft` 游戏宿主按需引用本包，保持第一个光影（`Enhanced`）不变。

## 职责与边界

| 部分 | 输入 | 职责 |
| --- | --- | --- |
| 地表与本影大气 (`surface_light_shader`) | `Globals`、四级太阳阴影贴图 | 背光自遮挡与级联阴影衔接、远景低太阳体素台阶遮挡、阴影内扣除日周低空暖补光、挡日山体本影冷色多散射大气透视 |
| 天空背景 (`sky_light_shader`、`SKY`) | `Globals`、远云函数 | 晴空日周辐射（CIE 第 12 类标准晴空散射指标）、叠加式日轮、月相与立方体星场 |
| 山脊丁达尔光束 (`shafts.wgsl`、`DisplayParams`) | 线性 HDR 场景纹理、深度纹理、相机方向投影矩阵、太阳方向与天气 | 半分辨率 2×2 深度山脊轮廓遮挡、齐次裁剪空间向日径向步进、IGN 抖动、Henyey-Greenstein Mie 前向相函数与 3×3 平滑滤波 |
| 显示与泛光 (`DISPLAY`、`post.wgsl`) | 叠加光束后的线性 HDR 场景 | 首级高光软压缩、三级降采样与两级上采样泛光、Uchimura 色调映射、自然饱和度与 IGN 抖动 |
| 光照图参考受光 (`SURFACE`) | 顶点双通道光级与角点 AO | 工位 `lightmap` 与 `reference` 档的 Mellow 3.5.1 原包受光对照 |

## 代码入口

| 目标 | 入口 |
| --- | --- |
| Rust 参数、尺寸与着色器拼装 | [lib.rs](src/lib.rs) |
| 动态阴影受光与本影大气透视 | [light.wgsl](src/light.wgsl) |
| 天空日周辐射与日轮 | [sky.wgsl](src/sky.wgsl) |
| 屏幕空间山脊丁达尔体积光束 | [shafts.wgsl](src/shafts.wgsl) |
| 三级泛光、Uchimura 调色与合成入口 | [display.wgsl](src/display.wgsl)、[post.wgsl](src/post.wgsl) |
| 光照图参考受光与开源许可 | [surface.wgsl](src/surface.wgsl)、[LICENSE](src/LICENSE) |

## 验证

`cargo test --locked -p mellow-core` 校验泛光与半分辨率光束尺寸、低太阳高度角与天气门控，以及全视角（含直视谷底与太阳跨过视场边缘）下的齐次裁剪空间步进稳定性。GPU 画面与原包算子核对见[光照工位](../../factory/lighting/README.md)与[游戏光影验收](../../docs/design/lighting.md#验证)。

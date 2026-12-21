# far-cloud · 极远低空双层云景

研究极远低空的云系如何通过角尺度、遮挡和空气透视表现远近，同时保留随太阳方向变化的体积受光。在一个全屏着色器里按观察方向采样两层同心天空壳。两层共用视点，距离只用于角域缩放，移动相机没有平移视差。

## 固定条件

- **环带矩形。** 横向覆盖完整 360° 方位角；纵向只覆盖 `0.25°–7.50°` 仰角，共 `7.25°` 高。仰角落在矩形之外时直接保留天空，因此这条带只能产生贴近地平线的远云，不会画出头顶近云。
- **远近投影。** 内外层距离比 1∶2，环向分别 48 和 96 格，采样坐标为方位角乘距离、仰角乘距离再减 1°。同样大小的外层云占约一半视角，更贴近地平线，混入更多天空色。两层用不同噪声偏移，先将外层与天空混合，再覆盖内层。内层完全不透明时跳过外层。
- **云系范围。** 周期扭曲后的方位分成五段，每段 72°。两层的中心反向错开至多各 11°，半宽分别为 10°–21° 和 15°–23°。两层在每段边界两侧各留至少 2° 空隙，避免一层填满另一层所有缺口。靠近云系两端逐渐降低云冠并淡出。角度限值在扭曲坐标下定义，实际视角随种子变化。
- **局部堆叠。** 每层内部用四格尺度的周期噪声控制连续云底，每簇有主冠与四个侧冠。云量、生长量和随机值共同决定侧冠上是否再长出一排小云团。
- **受光。** 各层用局部坐标 ±0.12° 的中心差分估算法线，按原始世界视线构造切空间，沿太阳投影取两处邻域深度估算遮蔽。近景亮面轮廓过渡宽度为局部 0.16°，宽视场按像素角宽放宽，暗面薄边混入更多天空色。每个参与受光的层采样七次高度场。层间只做透明度合成，省略互投阴影和体积散射。
- **背景。** 海面与天空仍是固定诊断色；天空渐变的方位依赖已改为连续的 `direction.x`，以免旧版背景在 `--yaw 180` 处的竖缝混入接缝验收。太阳参数只驱动云的受光，不改天空颜色或水面反光。

默认机位沿用 `yaw 0°`、`pitch −17.6°`、`fov 55°`，对照用 640×360；`pitch` 为负表示仰视。宽画幅看整条低空环带，缩小视场并把视线中心移到近地平线的 `--pitch -3 --fov 18` 可近看一块云体的明暗面。

## 复现与单变量对照

```powershell
$wide = @('--seed','7','--width','640','--height','360')
$close = $wide + @('--yaw','0','--pitch','-3','--fov','18')

foreach ($layer in 'inner','outer','both') {
    cargo run --locked -p space-lab -- capture far-cloud @close --layer $layer --output "captures/far-cloud-depth/$layer.png"
}
foreach ($yaw in 0,90,180,270) {
    cargo run --locked -p space-lab -- capture far-cloud @wide --pitch -3 --fov 60 --yaw $yaw --output "captures/far-cloud-depth/new$yaw.png"
}

# 宽幅默认帧：检查低空集中与四向周期
cargo run --locked -p space-lab -- capture far-cloud @wide --output captures/far-cloud-ring/default.png
cargo run --locked -p space-lab -- capture far-cloud @wide --yaw 180 --output captures/far-cloud-ring/yaw-180.png

# 同一云块：只改太阳方位（仰角同为 42°）
cargo run --locked -p space-lab -- capture far-cloud @close --sun-azimuth -146 --output captures/far-cloud-ring/sun-az-minus146.png
cargo run --locked -p space-lab -- capture far-cloud @close --sun-azimuth -100 --output captures/far-cloud-ring/sun-az-minus100.png
cargo run --locked -p space-lab -- capture far-cloud @close --sun-azimuth 146 --output captures/far-cloud-ring/sun-az-plus146.png

# 只改太阳高度
cargo run --locked -p space-lab -- capture far-cloud @close --sun-azimuth -146 --sun-elevation 20 --output captures/far-cloud-ring/sun-el-20.png
cargo run --locked -p space-lab -- capture far-cloud @close --sun-azimuth -146 --sun-elevation 60 --output captures/far-cloud-ring/sun-el-60.png
```

| 参数 | 默认值与范围 | 解释结果时的注意点 |
| --- | --- | --- |
| `--seed` | 7，u32 | 改变云簇参数、噪声偏移与海面波纹；`view` 按 N 换种子 |
| `--layer` | 默认 `both` | `inner` 只看内层，`outer` 只看外层，`both` 合成两层 |
| `--sun-azimuth` | −146°，−180° 至 180° | 世界方位角；`0°` 朝默认视线中心（−Z），正值转向 +X。只改变云体受光 |
| `--sun-elevation` | 42°，3° 至 85° | 太阳离地平线的高度；低于 3° 不建模，也不会改变天空配色 |
| `--detail` | 1，0 至 2 | 只缩放细尺度密度扰动及对应高度梯度 |
| `--haze` | 1，0 至 1.5 | 把云色向诊断天空色融合；阴影侧和受光侧使用不同权重，不是统一透明系数 |
| `--warmth` | 1，0 至 2 | 只调整高受光区的暖色 |
| `--exposure` | 1，0.25 至 3 | 作用于整张图，过高时亮部截断 |

## 观察记录与适用范围

### 双层角域投影

2026-12-21，RTX 5060 / Vulkan（621.24），640×360。按上述四向机位，每 0.25° 取最接近画面中心的机位，逐行投影到最近像素。带内任一 RGB 通道偏离诊断天空超过 8/255 即计为该方向有云。首尾相接统计最长连续角度，包含不同云团沿视线重叠的情况。

| 版本与种子 | 全周可见云总角度 | 最长连续角度 |
| --- | ---: | ---: |
| 单层 `cb9b6b0`，7 | 333.25° | 138° |
| 双层，7 | 209.75° | 54.75° |
| 双层，8 | 197° | 69.25° |
| 双层，42 | 203° | 39.25° |

种子 7 近景重复捕获一致，带外与基线逐像素一致。运行 `cargo test --locked -p space-lab --lib far_cloud -- --ignored` 复核四向亮云缺口、层间遮挡及太阳换向。五段分布的规律感和远近比例待观察，双层重叠的 GPU 成本待测。

### 连续云层和亮面边界（单层 `cb9b6b0`）

2026-12-21，RTX 5060 / Vulkan（621.24），640×360。用上面的默认宽幅比较种子 7 和 8，近景用种子 7、太阳方位 −100°。本地帧在 `captures/far-cloud-banks/`。

- 以带内任一 RGB 通道偏离同方向诊断天空超过 8/255 判为可见云。种子 7 相对 `649c4fb` 的最长连续可见列数从 316 增到 640，仅改云形时也为 640。种子 8、19、42、91、123 分别为 373、640、538、640、424。该指标只说明水平方向的覆盖。
- 固定新云形，仅比较受光和轮廓过渡调整前后的侧光近景。在带内绿通道超过 145 的像素上，与左、上邻像素的绿通道差绝对值取较大者，95 分位从 12 增至 26（满量程 255）。视觉上仍需判断小云团的重复感和亮面是否过硬。
- 种子 7 重复近景一致，宽幅和近景带外与基线逐像素一致。接缝近景中线邻列平均差 0.486/255，附近 33 对邻列中位数 0.655/255。用 `cargo test --locked -p space-lab --lib far_cloud -- --ignored` 检查密集和疏散区域、太阳换向与带外背景。额外形态采样的 GPU 成本待测。

### 首版云冠（`649c4fb`）

2026-12-21，RTX 5060 / Vulkan（621.24），种子 7，640×360。基线为 `25fb45c` 的周期噪声浮雕，近景出现横向拉长的薄片，受光还会改变边缘覆盖。用上面的近景参数，以像素中心反投影筛选带内像素，逐通道计算 RGB 绝对差。

- 同机位两次近景逐像素一致。与旧版比较，默认宽幅和近景的带外最大差均为零。加 `--yaw 180` 检查接缝，中线带内邻列平均差 0.407/255，附近 33 对邻列中位数 0.431/255。
- 太阳方位 −146° 与 +146° 的带内平均差由 7.00 降至 5.28/255。新版有 7601 个像素的 RGB 均值下降超过 15，6251 个上升超过 15。太阳高度 20° 与 60° 的带内平均差为 7.95/255。云形和受光一起变化，跨版本均差无法单独衡量受光质量。
- 用 `cargo test --locked -p space-lab --lib opposite_sun -- --ignored` 在有 GPU 的环境验证带外背景和双向明暗变化。云冠层次、背光轮廓和重复感仍需看固定帧判断。尚未测量 GPU 单帧成本。

[试验方法与记录模板](../../../README.md)

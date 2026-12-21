# far-cloud · 极远低空环形云带

研究极远、低空的体积云受光如何随太阳方向变化。实验先固定到最简单的平面环带：不构造世界空间云体，不做视线穿层积分，也不把云分布到整个球面；只在一块横向首尾相接、纵向很矮的矩形角域里画云，再按方位角与仰角映射回天空。

## 固定条件

- **环带矩形。** 横向覆盖完整 360° 方位角；纵向只覆盖 `0.25°–7.50°` 仰角，共 `7.25°` 高。仰角落在矩形之外时直接保留天空，因此这条带只能产生贴近地平线的远云，不会画出头顶近云。
- **首尾周期。** 方位角先归一化到一圈，再乘 `48` 个环向格；二维值噪声在格点层按整数周期 `48` 回绕，周期随八度一起翻倍（`48、96、…`）。域扭曲也只采样同一个周期场的偏移。于是方位接缝 `azimuth = ±180°` 两侧读取同一组格点，不靠后处理抹缝。
- **低空密度。** 纵向只用 `1.0` 个噪声格并随仰角提高而降低密度偏置；底边 `0–10%` 与顶边 `66–100%` 的高度窗平滑消隐。较低处形成连片云底，较高处只保留被抬起的云团，最后在 `7.50°` 前归零。这里的“体积”是角域高度场的浮雕近似，不是三维网格或穿层散射。
- **受光。** 密度场同时保存一个平滑的高度信号；对它沿方位与仰角做有限差分得到浮雕法线，再映射到该方位 `(东, 北, 外)` 切空间。太阳方向由 `--sun-azimuth`、`--sun-elevation` 给出，用半球包裹的 `dot(normal, sun)` 驱动冷暖色阶、受光/背光边缘软硬和大气融合。改变太阳角会改变同一云块的亮面朝向与阴影面积。
- **背景。** 海面与天空仍是固定诊断色；天空渐变的方位依赖已改为连续的 `direction.x`，以免旧版背景在 `--yaw 180` 处的竖缝混入接缝验收。太阳参数只驱动云的受光，不改天空颜色或水面反光。

默认机位沿用 `yaw 0°`、`pitch −17.6°`、`fov 55°`、640×360；`pitch` 为负表示仰视。宽画幅看整条低空环带，缩小视场并把视线中心移到近地平线的 `--pitch -3 --fov 18` 可近看一块云体的明暗面。

## 复现与单变量对照

```powershell
$wide = @('--seed','7','--width','640','--height','360')
$close = $wide + @('--yaw','0','--pitch','-3','--fov','18')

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
| `--seed` | 7，u32 | 改变周期密度场的偏移与海面波纹；`view` 按 N 换种子 |
| `--sun-azimuth` | −146°，−180° 至 180° | 世界方位角；`0°` 朝默认视线中心（−Z），正值转向 +X。只改变云体受光 |
| `--sun-elevation` | 42°，3° 至 85° | 太阳离地平线的高度；低于 3° 不建模，也不会改变天空配色 |
| `--detail` | 1，0 至 2 | 只缩放细尺度密度扰动及对应高度梯度 |
| `--haze` | 1，0 至 1.5 | 把云色向诊断天空色融合；阴影侧和受光侧使用不同权重，不是统一透明系数 |
| `--warmth` | 1，0 至 2 | 只调整高受光区的暖色 |
| `--exposure` | 1，0.25 至 3 | 作用于整张图，过高时亮部截断 |

## 观察记录与适用范围

2026-12-21，RTX 3050 Laptop / Vulkan（NVIDIA 591.86），640×360，默认参数：

- 重复捕获 `default-a.png`、`default-b.png` 的 SHA-256 均为 `d9abee20661725787f1ab3fd1fd5c4b08a270c3702ae05317fbd12d3e9bf1f56`；单次墙钟约 0.66–0.71 秒，包含启动、设备创建、读回和写文件，不是云着色 pass 的耗时。
- 接缝机位 `yaw 180, pitch -3, fov 18` 的画面中线两侧相邻列平均绝对差为 `0.296/255`，同一带内邻列中位数 `0.260`、最大 `0.340`，没有单列尖峰；宽幅 `yaw 180` 对应 `0.627`、中位数 `0.618`、最大 `0.698`。数值说明没有可见的单列断层，但最终是否接受仍需看图。
- 只用 `--sun-azimuth` 改变方向时，−146° 与 +146° 在云带行范围内平均绝对差 `4.259/255`、38.16% 像素变化；−146° 与 −100° 为 `5.898/255`、40.60% 像素变化。只把 `--sun-elevation` 从 20° 改为 60° 得到 `7.463/255`、42.70% 像素变化。数值只证明受光输出确实随太阳角改变，不能代替对亮暗面形状的判断。
- 宽幅四向机位 `yaw 0/90/180/270`、同一云块的三个方位与两个高度角、接缝近景均已留固定帧给开发者查看。当前是首轮可运行机制：云团仍偏柔软、近似被拉伸的浮雕块；亮暗来自单一高度梯度与方向光，没有自遮蔽积分、多次散射、阴影贴图、时间演化、风移或 GPU 计时。接缝连续性只说明周期构造一致，不表示云形美术已经通过。

上一版“三处固定局部云团 + 固定光向”的简化基线不再由当前代码产生，可在提交 `66e14a5` / `e2dd7ff` 查看；本轮直接替换为完整周期环带。迁移到[生产云层](../../../../../shaders/cloud.wgsl)前，应先由开发者判断浮雕受光能否表达极远体积云；通过后再单独研究真实太阳/天空色接入、动态与成本，不能把本实验的软轮廓和固定背景直接当作生产验收。

[试验方法与记录模板](../../../README.md)

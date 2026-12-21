# far-cloud · 极远低空环形云带

研究极远、低空的体积云受光如何随太阳方向变化。实验先固定到最简单的平面环带：不构造世界空间云体，不做视线穿层积分，也不把云分布到整个球面；只在一块横向首尾相接、纵向很矮的矩形角域里画云，再按方位角与仰角映射回天空。

## 固定条件

- **环带矩形。** 横向覆盖完整 360° 方位角；纵向只覆盖 `0.25°–7.50°` 仰角，共 `7.25°` 高。仰角落在矩形之外时直接保留天空，因此这条带只能产生贴近地平线的远云，不会画出头顶近云。
- **周期与云形。** 一圈 48 格。每个点考虑本格和左右邻格，按回绕后的格号和种子选择云簇参数，按未回绕的位置求相对距离。每簇共用低矮椭圆云底，主冠与四个侧冠平滑连接。生长量控制宽度和高度。形变与侵蚀噪声的周期随频率翻倍。透明度只取决于轮廓与高度，带底 10% 和带顶 18% 平滑淡出。
- **受光。** 从轮廓内的场值开方构造浮雕深度。用左右、上下各 0.12° 的中心差分求法线，把太阳方向投到局部切平面和朝向观察者的深度轴。沿太阳投影取两处邻域深度估算遮蔽，逆光时在薄边增加透光。带内有云片元合计七次场求值，空白处一次。单值高度场只能表现可见表面，无法表达前后云层重叠或真实体积散射。
- **背景。** 海面与天空仍是固定诊断色；天空渐变的方位依赖已改为连续的 `direction.x`，以免旧版背景在 `--yaw 180` 处的竖缝混入接缝验收。太阳参数只驱动云的受光，不改天空颜色或水面反光。

默认机位沿用 `yaw 0°`、`pitch −17.6°`、`fov 55°`，对照用 640×360；`pitch` 为负表示仰视。宽画幅看整条低空环带，缩小视场并把视线中心移到近地平线的 `--pitch -3 --fov 18` 可近看一块云体的明暗面。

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
| `--seed` | 7，u32 | 改变云簇参数、噪声偏移与海面波纹；`view` 按 N 换种子 |
| `--sun-azimuth` | −146°，−180° 至 180° | 世界方位角；`0°` 朝默认视线中心（−Z），正值转向 +X。只改变云体受光 |
| `--sun-elevation` | 42°，3° 至 85° | 太阳离地平线的高度；低于 3° 不建模，也不会改变天空配色 |
| `--detail` | 1，0 至 2 | 只缩放细尺度密度扰动及对应高度梯度 |
| `--haze` | 1，0 至 1.5 | 把云色向诊断天空色融合；阴影侧和受光侧使用不同权重，不是统一透明系数 |
| `--warmth` | 1，0 至 2 | 只调整高受光区的暖色 |
| `--exposure` | 1，0.25 至 3 | 作用于整张图，过高时亮部截断 |

## 观察记录与适用范围

2026-12-21，RTX 5060 / Vulkan（621.24），种子 7，640×360。基线为 `25fb45c` 的周期噪声浮雕，近景出现横向拉长的薄片，受光还会改变边缘覆盖。用上面的近景参数，以像素中心反投影筛选带内像素，逐通道计算 RGB 绝对差。

- 同机位两次近景逐像素一致。与旧版比较，默认宽幅和近景的带外最大差均为零。加 `--yaw 180` 检查接缝，中线带内邻列平均差 0.407/255，附近 33 对邻列中位数 0.431/255。
- 太阳方位 −146° 与 +146° 的带内平均差由 7.00 降至 5.28/255。新版有 7601 个像素的 RGB 均值下降超过 15，6251 个上升超过 15。太阳高度 20° 与 60° 的带内平均差为 7.95/255。云形和受光一起变化，跨版本均差无法单独衡量受光质量。
- 用 `cargo test --locked -p space-lab --lib opposite_sun -- --ignored` 在有 GPU 的环境验证带外背景和双向明暗变化。云冠层次、背光轮廓和重复感仍需看固定帧判断。尚未测量 GPU 单帧成本。

[试验方法与记录模板](../../../README.md)

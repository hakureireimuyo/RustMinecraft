# far-cloud · 极远低空体积云的纵深

[试验台命令](../README.md#命令) · [试验方法与记录模板](../../../docs/tools/space-lab.md#做一次有结论的实验) · [历次观察记录](../../../docs/tools/space-lab/far-cloud.md)

在地平线附近，用同一片体积云的前后截面表现云团之间的遮挡和厚度。固定机位比较 `1+3` 与 `all` 可以观察第二层的作用。固定三层云形，比较 `--bump 0` 和 `--bump 1` 可以观察亮面与过渡面的细节。

| 从远到近 | 在同一云体中采样的位置 | 可观察的效果 |
| --- | --- | --- |
| 第一层 | 后侧，z = +1 | 后侧云冠从侧面和间隙露出，空气透视较强 |
| 第二层 | 中段，z = 0 | 穿过较厚的云底和主冠，衔接前后突起 |
| 第三层 | 前侧，z = −1 | 靠近观察者的突起遮挡后方，保留清晰亮面 |

## 固定条件

- **共享形状。** 在 360° 周期角域的 48 格中，每个云簇共用一组由种子决定的云底、主冠和侧冠。每个椭球有自己的纵深中心与厚度。将截面到中心的偏移除以厚度，和横纵坐标一起求椭球内部的场值。三次采样共用云簇身份和噪声，薄的侧冠可能只与其中一层相交。
- **透视与遮挡。** 以云簇中心为横向缩放原点，按 `1.16 + 0.16 × z` 缩放采样坐标，越远看起来越小。云系沿纵深倾斜，各截面横向错开。按第三、第二、第一层顺序累积颜色和剩余透光率，完全遮住时停止。最后对整片云做一次边界淡出。相机平移没有视差。
- **范围。** 三层共用 `0.25°–7.50°` 仰角窗。周期扭曲后的方位分成五段，每段 72°，中心偏移最多 6°，半宽 18°–28°。各段之间留有三层共享的晴空间隙。
- **受光。** 三层共用一个世界太阳方向。每个截面由中心差分估算法线，再沿太阳投影取两处邻域深度模拟局部遮挡。天空、海面为固定诊断背景。三层采样近似纵深，省略穿层光照积分和层间投影。
- **表面起伏。** 每圈 624 和 1536 格的两组圆形凸起随种子和截面错开位置。直接计算每个凸起的坡度，扰动局部法线后按太阳方向求亮度差。原始受光量和云体厚度控制强度，深阴影和薄边逐渐减弱。每个像素覆盖 0.12 至 0.38 格时逐渐滤掉对应尺度。起伏只参与着色，三个截面的透明度与遮挡关系由原始场决定。

## 外部算法试验：Inigo Quilez 的 Dynamic Clouds

默认 `--model domes` 保持上面的椭球云冠三截面。`--model dynclouds` 把单个截面的形状和受光换成 Inigo Quilez 的 [Dynamic Clouds](https://iquilezles.org/articles/dynclouds/)：二维 fBm 经阈值重映射成云层密度，再从当前点沿太阳在穹顶切平面的方向取 4 个样本，与射线高度 `0.0, 0.3, 0.6, 0.9` 比较，用落在云内的样本比例得到受光遮挡；没有三维光线步进。

移植边界：

- **只算低空带。** 仍在原来的 360° × `0.25°–7.5°` 仰角带内执行，带外直接返回原有天空/海面。三层按原来的 z=+1/0/−1、`1.16 + 0.16z` 缩放和横向剪切采样同一个二维场，再由远到近合成；没有对整个天空或整个天球步进。
- **噪声与常量。** 沿用原有周期 fBm 基本元，不改用 2002 年原作的静态纹理。`uv = (方位/7.5°, 点高×2/7.5°)`，4 个八度，周期 48 格；原作的两个艺术控制量取 `threshold = 0.50`、`sharpness = 0.22`（暂不暴露为参数）；每个太阳样本的切平面步长为 `0.65°`，原作射线高度常量不变。
- **调色连接。** 原作最后用遮挡量在亮、暗两色间插值；这里复用 `cloud_palette`，取 `light = clamp(1 − 1.7×遮挡)`，再套用原有 haze、warmth、exposure 和边缘过渡。这是移植时唯一的调色适配，不是原作公式。
- **参数归属。** `--detail` 和 `--bump` 只属于 `domes`，对 `dynclouds` 不生效。两个模型共用 `--layer`、太阳方向、相机和海天背景；A/B 只改 `--model`。

```powershell
$close = @('--seed','7','--pitch','-3','--fov','18')
foreach ($model in 'domes','dynclouds') {
    cargo run --locked -p space-lab -- capture far-cloud @close --model $model --width 640 --height 360 --output "captures/far-cloud-external/close-$model.png"
}
```

## 复现与单变量对照

默认机位为 `yaw 0°`、`pitch −17.6°`、`fov 55°`。负 pitch 表示仰视。窗口中用鼠标转向，滚轮调视场，按 N 切换种子。

```powershell
$close = @('--seed','7','--pitch','-3','--fov','18')
cargo run --locked -p space-lab -- view far-cloud @close --layer all
cargo run --locked -p space-lab -- view far-cloud @close --layer '1+3'
cargo run --locked -p space-lab -- view far-cloud @close --layer 2

foreach ($bump in '0','1','1.6') {
    cargo run --locked -p space-lab -- capture far-cloud @close --width 640 --height 360 --bump $bump --output "captures/far-cloud-bumps/bump-$bump.png"
}

foreach ($layer in '1','2','3','1+3','all') {
    cargo run --locked -p space-lab -- capture far-cloud @close --width 640 --height 360 --layer $layer --output "captures/far-cloud-volume/$layer.png"
}
foreach ($yaw in 0,90,180,270) {
    cargo run --locked -p space-lab -- capture far-cloud --seed 7 --width 640 --height 360 --pitch -3 --fov 60 --yaw $yaw --output "captures/far-cloud-volume/new$yaw.png"
}
```

| 参数 | 默认值与范围 | 解释结果时的注意点 |
| --- | --- | --- |
| `--seed` | 7，u32 | 改变云簇参数、噪声偏移与海面波纹；`view` 按 N 换种子 |
| `--layer` | 默认 `all` | `1`、`2`、`3` 单看对应截面，`1+3` 去掉中段，`all` 合成三层 |
| `--model` | 默认 `domes` | `domes` 为椭球云冠三截面；`dynclouds` 在相同带框与三层中试 Quilez 二维动态云算法 |
| `--sun-azimuth` | −146°，−180° 至 180° | 世界方位角；`0°` 朝默认视线中心（−Z），正值转向 +X。只改变云体受光 |
| `--sun-elevation` | 42°，3° 至 85° | 三层共享的太阳仰角 |
| `--detail` | 1，0 至 2 | 只缩放细尺度密度扰动及对应高度梯度 |
| `--bump` | 1，0 至 2 | 亮面和过渡面的法线起伏强度，0 关闭，1.6 可检查较强的细节 |
| `--haze` | 1，0 至 1.5 | 把云色向诊断天空色融合；阴影侧和受光侧使用不同权重，不是统一透明系数 |
| `--warmth` | 1，0 至 2 | 控制云体亮面的暖色 |
| `--exposure` | 1，0.25 至 3 | 作用于整张图，过高时亮部截断 |

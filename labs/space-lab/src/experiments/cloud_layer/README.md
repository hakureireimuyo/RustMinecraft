# cloud-layer · 全景体积云层

研究一条视线穿过同一有限厚度层时，步进积分能否仅靠体积密度与太阳方向自遮蔽，在完整地平线上产生云隙、厚云遮挡和受光面。它与 [far-cloud](../far_cloud/README.md) 分开：那里用三个固定角度窗口和高度差分伪法线检查局部积云；这里不设角度窗口，不构造伪法线，先用固定太阳、固定水面和固定层高验证穿层积分，再谈动态、天气和游戏接入。

## 固定条件与观察区域

[着色器](cloud_layer.wgsl) 把视线与高度 `1.10–2.20 km` 的平面云层求交，观察点固定在 `0.12 km`。射线在层内均匀步进（默认 64 步，切片中点采样），每步从三维噪声得到密度；非零密度再沿固定太阳方向取 4 个样本做 Beer–Lambert 消光，累计沿视线的散射。方位不经过 `atan2` 分面，因此整圈使用同一个噪声场，`--yaw 90`、`180`、`270` 检查的是同一片云层的不同方向。

密度采样按步长淡出欠分辨的高频八度：否则近水平视线穿过远处云层时，固定步数无法分辨最细的噪声，会把连续介质采成颗粒或等高线条带。阴影步进共用该规则。当前固定帧使用中点采样而不是逐像素抖动：没有多帧累积时，抖动会把剩下的采样误差变成亮暗噪点。天空背景改用连续的东西向渐变，避免 far-cloud 在 `--yaw 180` 处的方位角分支竖缝混入连续性检查；海面反光仍保留以方位角定位的衰减带。

默认机位 `yaw 0°`、`pitch −10°`、`fov 65°`、640×360；`pitch` 为负表示仰视。海天背景沿用 far-cloud 的固定诊断配色，便于先判断云体本身；天空渐变的方位依赖已改为连续函数。

## 基线与单变量对照

```powershell
$common = @('--seed','7','--width','640','--height','360','--haze','0.85','--warmth','1','--detail','1','--exposure','1')
cargo run --locked -p space-lab -- capture cloud-layer @common --coverage 0.35 --output captures/lab/cloud-layer-sparse.png
cargo run --locked -p space-lab -- capture cloud-layer @common --coverage 0.55 --output captures/lab/cloud-layer-default.png
cargo run --locked -p space-lab -- capture cloud-layer @common --coverage 0.75 --output captures/lab/cloud-layer-dense.png
# 只转相机，检查 360° 连续性和受光方向
cargo run --locked -p space-lab -- capture cloud-layer @common --yaw 0   --output captures/lab/cloud-layer-yaw-0.png
cargo run --locked -p space-lab -- capture cloud-layer @common --yaw 90  --output captures/lab/cloud-layer-yaw-90.png
cargo run --locked -p space-lab -- capture cloud-layer @common --yaw 180 --output captures/lab/cloud-layer-yaw-180.png
cargo run --locked -p space-lab -- capture cloud-layer @common --yaw 270 --output captures/lab/cloud-layer-yaw-270.png
```

| 参数 | 默认值与范围 | 解释结果时的注意点 |
| --- | --- | --- |
| `--seed` | 7，u32 | 同时改变三维密度场位置；`view` 按 N 换种子 |
| `--coverage` | 0.55，0 至 1 | 只降低或提高密度阈值，不改层高和光向；晴空与全阴之间应出现可见云隙变化 |
| `--steps` | 64，8 至 64 | 只改变视线采样数；用于检查步进噪声与遮挡稳定性，不应当作性能结论 |
| `--detail` | 1，0 至 2 | 只缩放高频密度扰动，不改变宏观覆盖率阈值 |
| `--haze` | 0.85，0 至 1.5 | 每个散射样本按距观察点的距离向天空色融合；不是统一的透明系数 |
| `--warmth` | 1，0 至 2 | 只调整高受光样本的暖色 |
| `--exposure` | 1，0.25 至 3 | 作用于整张图，过高时亮部会截断 |

`--steps 8` 与 `--steps 64` 是同一份密度场的采样稳定性对照，不用于宣称速度提升。当前没有时间推进、风移、相位散射、阴影贴图、地形遮挡或性能计时，不能把本实验直接当作游戏云层的成本证据。

## 观察记录与适用范围

- 2026-12-21，RTX 3050 Laptop / Vulkan（NVIDIA 591.86）。同机复测基线 `far-cloud` 默认 480×270 两次 PNG 的 SHA-256 均为 `2ac66e042dd5bb2203d83c3a5e63b3af9a605a6fe6e3e96e67bf8666d0c94094`。
- `cloud-layer` 默认 640×360 固定帧两次捕获的 SHA-256 均为 `1eb6d1cb46259e77d047a84a3e7750c88438b87b96f8911a79d5a094e3411656`，单次墙钟约 0.8–0.9 秒，其中包含进程启动、设备创建、读回和写文件，不能当作 GPU 云层耗时。
- 只改 `--coverage`：`0.35` 为 `29b66ea679e9fcc1eb14a4833b85feb17664207268e102d0575c8e8211f4d09c`，`0.75` 为 `b69775d376185478f82658cfe4cc893f7ae6fbf6db76a08567d0cc5582b338e0`；分别有 60.6% 和 61.0% 的像素与原帧不同，说明覆盖阈值确实作用到了最终画面。是否达到想要的云隙密度仍由开发者看图判断。
- 只改 `--yaw`：`90`、`180`、`270` 的哈希依次为 `b45c21a15b2c755310705d2a17f609fddeb900d151cfbc83a41b753b7582b5ea`、`933e51fe44d528d9682fae96939fbef1189600fd3734f5dd46a8f95d72d7455a`、`78fcba81b90cff042c4130bfc5677c5022b89420a1d571247538ede341bdcd62`。四帧都来自同一世界密度场；原先位于 `yaw 180` 画面中线的天空分支竖缝已移除。yaw 变化还同时改变观察方向相对太阳的夹角，不能把四向差异单独归因于形态。
- 只改 `--steps`：8 步为 `80e64b661cc102ff691c89d7d4afe52f2956f20f77de8be3722f0cc6af5a49c2`，相对默认 64 步有 57.5% 的像素变化。固定步数会改变积分结果；本轮曾用 20/32 步看到近地平线的颗粒或等高线状采样误差，改为按步长淡出高频八度、64 步中点采样后减轻，但浅角地平线仍可能看到残留细纹。
- 当前限制：密度只有单一低八度宏观结构，外观偏光滑层状而不是多峰积云；自遮蔽只有 4 个固定阴影样本，没有相位函数、时间累积、风移、相位散射、阴影贴图、地形遮挡或 GPU 计时。开发者尚未对这些固定帧的云形、云隙、亮暗和地平线融合给出接受意见；下一项变量应先按反馈在“采样/抗锯齿”和“密度形态”之间选一项，而不是继续调色。

先把本页的固定条件与基线看清，再决定是改密度场、采样策略还是光照模型。只有这里的机制成立后，才按 [space-lab 说明](../../../README.md)迁移回游戏；迁移时要保留的只是公式和判断，不是背景色或相机常量。

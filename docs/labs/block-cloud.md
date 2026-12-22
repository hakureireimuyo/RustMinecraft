# block-cloud · 三级方块云原型

研究云方块生成算法的第一步：用少量确定性参数生成一朵可独立观察的方块云，再在观察世界里近距离摆放。当前只看结构，不接天空盒、不做贴图复用或时间更新。

## 固定条件

- **三套方块尺度。** 一个原型位于以云心为中心的 `48 × 28 × 36` 世界单位包络内，三层各自栅格化后由深度测试合成：
  - `4` 单位块：宏观云体。一个主穹顶、4–5 个侧穹顶和 2–3 个高塔，全部从同一云底向上隆起；`--erosion`（0–1，默认 0.35）用种子噪声削短宏观穹顶的顶部。最大值合成各穹顶高度，同层只提交外露面。
  - `2` 单位块：6–8 个坐在宏观穹顶表面的椭球团块，外加 1–2 个外围小团；团块中心由表面高度加一个突出量决定。
  - `1` 单位块：12–17 个小团块，其中约 45% 由 2 单位团块表面重新取点；它们只增加小尺度轮廓和起伏。
- **光照与背景。** 固定太阳方向 `(-0.45, 0.78, 0.43)`；每个外露面按法线正规一化后取离散的环境光加方向光，烘进顶点色（白蓝反照率，不做色调映射）。地面是 `8` 单位的浅棋盘，只为给出尺度和地平线；清屏色为固定天空蓝。没有游戏地形、天气或后处理。
- **观察世界。** 云底高度 `22`，地面在 `y=0`。`--count 1–5` 把多个种子（`seed, seed+1, …`）沿 X 横排，间距 `68`，各自独立生成。
- **相机默认值。** `--seed 7`，`--count 1`，`--yaw 24`，`--pitch −10`（仰视），`--fov 45`，`--distance 65 + 43 × (count − 1)`，目标 `(0, 30.5, 0)`。可用 `--distance`、`--target` 等覆盖。相机只改变观察位置，不改变云。
- **参数与保留物。** 只接受 `--seed`、`--count`、`--erosion` 和公共相机参数。`--count 3` 可看三个种子并排。`far-cloud` 的旧实验与本实验互不引用。

## 复现

```powershell
# 交互观察默认单朵云（近景）
cargo run --locked -p space-lab -- view block-cloud --seed 7

# 看三个种子并排：三朵都进入画面
cargo run --locked -p space-lab -- view block-cloud --seed 7 --count 3

# 绕到另一侧、把视野移近
cargo run --locked -p space-lab -- view block-cloud --seed 7 --yaw 155 --distance 52 --fov 40

# 固定帧，不需要窗口
cargo run --locked -p space-lab -- capture block-cloud --seed 7 --width 640 --height 360 --output captures/lab/block-cloud.png
cargo run --locked -p space-lab -- capture block-cloud --seed 7 --count 3 --width 640 --height 360 --output captures/lab/block-cloud-three.png
```

窗口里鼠标移动转向、滚轮缩放距离、`R` 复位相机、`Esc` 退出。种子 7 的固定帧为 RTX 3050 Laptop / Vulkan（NVIDIA 591.86）；图片在本地 `captures/lab/block-cloud-default.png` 与 `captures/lab/block-cloud-three.png`。

## 观察记录与适用范围

### 三级方块结构首次可观察

2026-12-22，RTX 3050 Laptop / Vulkan（591.86），640×360，种子 7，默认单朵。日志摘要：

```text
experiment=block-cloud hypothesis=seeded_block_cloud seed=7 count=1 erosion=0.350 grid=48x28x36
clouds=[7:blocks=468(coarse=74,medium=182,fine=212),faces=1058,top=18]
```

- 三套尺度共用云底和同一中心，粗尺度给出最大体块，2 单位块在表面起团，1 单位块在顶缘和团块上再起小尺度的折角。`--erosion 0` 与 `0.8` 的宏观层不同，`--seed 7` 与 `--seed 8` 的三层都不同；单元测试覆盖了这两项。
- 当前只按法线做离散面明暗（顶面、侧向、底面不同），没有逐顶点 AO、雾、阴影、自发光或半透明。同向平面之间没有额外描边，大体块内部的边界主要靠台阶轮廓和受光转向读出来。
- 层与层不互相裁剪：小团块压在大方块里的面仍然提交，只由深度遮挡；因此三角形数不是最终运行时预算。生成是纯 CPU 过程，默认单朵约 1.5 万三角形（含 8 单位地面棋盘），没有 GPU 或生成耗时目标。
- 这里没有评估“外形是否已经像云”，也没有做到多角度复用、等距投影、贴图烘焙或时间更新；这些都要等开发者先看过结构再推进。

[试验方法与记录模板](README.md)

# 方块云簇的观察记录与适用范围

[试验台](../space-lab.md) · [当前实验与复现命令](../../../labs/space-lab/docs/block-cloud.md) · [游戏中的天空与云](../../design/sky.md)

以下观测对应各自记录的实验条件与版本。当前的参数、算法和固定机位由 [`block-cloud` 实验](../../../labs/space-lab/docs/block-cloud.md) 维护。

## 粗长方盒原型、`4.8..90 km` 子母云簇场与画家算法由远及近叠绘

2026-12-22，RTX 5060 / Vulkan（NVIDIA 621.24），种子 7。日志摘要：

```text
experiment=block-cloud hypothesis=painter_splat_xz_cloudscape mode=sky player_y=120.0 cloud_y=1000.0 archetype=auto layer=all slices=64 crossfade=off seed=7 erosion=0.350 field_instances=1801 splat_quads=1801 depth_km=4.5..92.0 envelope=96x32x72(layers=8) atlas=4096x2688(6x32xz_x7el) band=6144x256(-0.06..16.67deg)
prototypes=[0(cumulus):blocks=152,boxes=8,layers=5,faces=238,culled=674,top=20.0;1(stratocumulus):blocks=158,boxes=6,layers=2,faces=298,culled=650,top=8.0;2(tower):blocks=340,boxes=17,layers=8,faces=404,culled=1636,top=32.0;3(cumulus):blocks=185,boxes=8,layers=4,faces=278,culled=832,top=16.0;4(stratocumulus):blocks=144,boxes=7,layers=2,faces=266,culled=598,top=8.0;5(tower):blocks=336,boxes=11,layers=7,faces=392,culled=1624,top=28.0]
```

- **方块世界四向正交网格统一**：将每朵云的世界摆放旋转自由度从 `0°..360°` 连续随机收敛为 `CardinalYaw`（仅 `0°/90°/180°/270°`），并将图集水平视线方位加密至 `32` 档且同簇共享视线基向后，消除了此前同一云簇内不同云块互呈任意歪斜角打架的违和感；正视东南西北时所有方块正面横平竖直，斜望东北/西北时全簇云块平行露出统一的 `90°` 立体方块转角。

- **消除三环断层与梳齿/蘑菇印章**：上一版（`62e95f5`）采用 `7.2 / 13.5 / 25 km` 三固定距离环槽位反查，在屏幕上呈现明显的三横排孤立云带，且 `3` 单位切椭圆与悬挑砧顶带来竖向梳齿条纹和重复蘑菇桩。改为 `6 × 4 × 6` 单调下支撑粗长方盒（单朵 `6–17` 个合并长方盒，外露面进一步从 `746–1046` 降至 `238–404`）并在 `4.8..90 km` 上将 `1801` 朵子母簇云块按距离严格由远及近贴片叠绘后，前景云底到天际线薄云连续层叠过渡，同时保留贯穿至 `90 km` 地平线的晴空走廊。
- **客观性能基线**：等距带采样使全屏天空开销与云量深度彻底解耦（RTX 5060 / Vulkan 下 `64` 分片后台更新 + 全屏等距带查找在 1080p 约 `0.20 ms`/帧、4K 约 `0.83 ms`/帧，天际线长焦特写相比逐像素程序化体积云 `far-cloud` 提速超过 `12×`）。五项无头 GPU 测试（含连续景深中段遮挡与晴空走廊、跨地平线高度升降跃迁、64 分片与单次叠绘逐像素一致）全部通过。

## 早期记录

- `62e95f5`（2026-12-22）：8 层各向异性扁云板 + 穿透弦长柔光 + `16×7` `XZ` 高度三角投影 + 无插值双缓冲。解决了地面仰视符号取反与交叉淡化双影，但三固定距离环反查导致远景断成三横排，且细网格椭圆切片存在梳齿边缘，已由本轮粗长方盒 + `4.8..90 km` 画家算法子母簇叠绘替代。
- `24d5001`（2026-12-22）：首版 `4/2/1` 统一体素 + 2 仰角切空间图集 + 三缓冲交叉淡化。
- `831afe3`（2026-12-22）：最初 `4/2/1` 三层独立网格近景原型。

[试验方法与记录模板](../space-lab.md)

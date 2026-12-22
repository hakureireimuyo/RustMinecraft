# block-cloud · 粗长方盒方块云簇与画家算法长景深叠绘

在 `96 × 32 × 72` 包络内用 `6 × 4 × 6` 粗体素长方盒直接拼装单调下支撑的风格化 Minecraft 云块原型（单朵仅 `6–17` 个合并长方盒），经 `16` 水平转盘 × `7` 档俯仰角正交预生成切空间法线与精确穿透弦长图集；远景在 `4.8 km .. 90 km` 二维 `XZ` 水平面上按区域气团与云街分布生成子母重叠云簇（约 `1800+` 朵），按水平距离由远及近严格排序后，用画家算法（硬件实例化四边形贴片 + 预乘 Alpha 混合）结合单次高度三角变换 $\theta = \arctan\big((Y_{\text{cloud}} - Y_{\text{player}}) / D\big)$ 直接叠绘到无插值双缓冲等距天空带上。

## 核心机制与固定条件

1. **纯粹单调下支撑的粗长方盒原型（`model.rs`）。**
   - 原型包络为 `96 × 32 × 72`（1 原型单位对应模拟世界 `12 m`，即 `1152 m × 384 m × 864 m`），采用 `16 × 8 × 12` 各向异性粗方块网格（单格宽深 `6.0`、层高 `4.0`）。
   - 摒弃产生梳齿条纹的细网格切椭圆与产生哑铃蘑菇印章的顶层悬挑砧顶，直接用轴对齐长方盒并集加自上而下 `enforce_vertical_support()` 单调支撑约束生成干净阶梯体块（任意上层方块下方必有实心支撑，零悬空倒挂，每朵云仅由 `6–17` 个干净合并长方盒、`230–404` 个外露面组成）：
     - `stratocumulus`（`1–2` 层，高 `8.0`）：宽扁平底主云板与侧翼延伸云片，用作区域云簇共享凝结底面；
     - `cumulus`（`4–5` 层，高 `16.0–20.0`）：平底阶梯收分主峰与非对称侧翼肩块；
     - `tower`（`7–8` 层，高 `28.0–32.0`）：宽厚金字塔式阶梯底座逐级托起的非对称浓积云主峰。
   - 外露面按 `2 × 2` 细分插值局部厚度、宽锥天空开口度与四向软自遮挡，消除石块凹角黑缝。

2. **`XZ` 转盘 × 7 档俯仰正交图集与解析穿透弦长（`2048 × 2688`）。**
   - 远景不考虑单朵云内部的三维透视近大远小变形，6 个原型以平行正交相机拍摄 `16` 个 `XZ` 水平转盘角 × `7` 档天空观察仰角（`-14°, -8.5°, -3.5°, 0°, +3.5°, +7.5°, +13°`，负角对应高空俯视受光云顶，正角对应地面仰视平暗云底），共 `672` 张 `128 × 64` 切片。
   - 双 pass 预烘：第一 pass 写入预乘切空间法线与软遮挡；第二 pass 对闭合水密外壳做正背面深度差无深度加性积分（`R16Float` 几何穿透弦长），驱动薄边 Beer–Lambert 半透明透射、多次散射柔光与逆光银边。

3. **`4.8..90 km` 二维 `XZ` 子母云簇场与画家算法由远及近叠绘（`6144 × 256` `Rgba16Float`）。**
   - 在 `4.8 km .. 90 km` 的 `28` 级对数径向环带内，由区域尺度（`~36 km`）气团、顺风云街（`~17 km`）与方位下沉晴空走廊包络调制，生成约 `300+` 个子母云簇（约 `1800+` 朵云实例）：每簇共享约 `Y_base ≈ 1000 m` 的抬升凝结高度，底部由 `2–3` 片半重叠 `stratocumulus` 平板连成统一暗底，周围簇拥 `2–5` 朵 `cumulus` 侧翼云团，强对流核心耸立 `1–2` 座 `tower` 主峰，让复杂区域云系由简单粗方块原型的空间排布与半重叠自然涌现。
   - **画家算法实例化叠绘**：全部实例按水平距离 $D = \sqrt{X^2 + Z^2}$ 由远及近严格降序排列。投影时以抬升凝结底面为锚点（$Y_{\text{center}} = Y_{\text{base}} + s \cdot Y_{\text{capture}}$，保证不同缩放尺寸的云块共享平整云底），由单次三角变换 $\theta = \arctan\big((Y_{\text{center}} - Y_{\text{player}}) / D\big)$ 同时确定天空投影仰角与图集俯仰档位，视张角直接正比于 $s / D$；GPU 侧单次实例化绘制 `draw(0..6, 0..quad_count)` 配合预乘 Alpha 混合与连续指数大气透视雾化（`4.5..92 km`），将近景大云到极远天际线薄云无缝叠合；跨 `±180°` 方位接缝的贴片在同一深度序原位双发（`u ± 1.0`），彻底消除接缝断裂与旧版三固定环造成的屏幕三横排断层。
   - **无插值双缓冲**：仅保留 `display` 与 `building` 双缓冲；后台按 `--slices`（默认 `64` 片）逐扇区 scissor 重绘期间前台只采样 `display`，全片完成后连同动态紧包仰角窗原子交换，无交叉淡化重影。

## 参数与复现

| 参数 | 默认值与范围 | 作用与交互说明 |
| --- | --- | --- |
| `--seed` | `7`，`u32` | 控制 6 个粗长方盒原型与 `4.8..90 km` 区域云簇排布；`view` 按 `N` 随机换种 |
| `--mode` | `sky` | `sky` 画家算法远景天空带；`near` 三维粗长方盒近景；`atlas` `7×6` 俯仰阶梯图集面板（`view` 按 `M` 切换） |
| `--player-y` | `120`，`-500..=4000` | 玩家世界高度（米，凝结云底在 `1000 m`）；`view` 按 `W / S` 或 `↑ / ↓` 每次升降 `180 m` |
| `--archetype` | `auto` | `auto` 混合三类云；`cumulus`、`stratocumulus`、`tower` 固定生成单一云类 |
| `--layer` | `all` | `sky` 模式下筛选深度段：`1`（`> 34 km` 极远景）、`2`（`14..34 km` 中景）、`3`（`4.8..14 km` 近景）、`1+3` 或 `all` |
| `--slices` | `64`，`1..=64` | 后台完成一轮等距带画家叠绘切分的方位扇区数（完成后原子切换，无渐变插值） |
| `--count` / `--erosion` | `1` / `0.35` | `near` 模式横排云数（`1..=5`，间距 `108`）与侧翼盒块修剪强度（`0..=1`） |
| `--sun-azimuth` / `--sun-elevation` | `-146°` / `42°` | 世界太阳方位角（`view` 按 `[` / `]` 旋转 `±15°`）与仰角 |
| `--haze` / `--warmth` / `--exposure` | `1` / `1` / `1` | 距离雾融合权重、亮面暖色权重与整体曝光 |

```powershell
# 交互观察 4.8..90km 长景深叠绘远景（按 W/S 或 ↑/↓ 从地面 120m 升至 >2000m 俯瞰云海；M 切 near/atlas；[ / ] 转太阳）
cargo run --locked -p space-lab -- view block-cloud --seed 7

# 近距离绕行查看纯粹 6×4×6 粗长方盒拼装的三类风格化 MC 云块原型
cargo run --locked -p space-lab -- view block-cloud --seed 7 --mode near --count 3

# 查看 6 个原型从 -14°（俯视受光云顶）到 +13°（仰视平暗云底）的 7 档高度视角图集
cargo run --locked -p space-lab -- view block-cloud --seed 7 --mode atlas

# 固定帧对比：地面宽幅、地面长焦近景（player-y 120）与高空俯瞰云海（player-y 2400）
cargo run --locked -p space-lab -- capture block-cloud --seed 7 --mode sky --player-y 120 --width 960 --height 540 --output captures/lab/block-cloud-sky-wide.png
cargo run --locked -p space-lab -- capture block-cloud --seed 7 --mode sky --player-y 120 --pitch -3.5 --fov 22 --width 960 --height 540 --output captures/lab/block-cloud-sky-close.png
cargo run --locked -p space-lab -- capture block-cloud --seed 7 --mode sky --player-y 2400 --pitch 4.5 --fov 26 --width 960 --height 540 --output captures/lab/block-cloud-sky-overlook.png
```

## 观察记录与适用范围

### 粗长方盒原型、`4.8..90 km` 子母云簇场与画家算法由远及近叠绘

2026-12-22，RTX 5060 / Vulkan（NVIDIA 621.24），种子 7。日志摘要：

```text
experiment=block-cloud hypothesis=painter_splat_xz_cloudscape mode=sky player_y=120.0 cloud_y=1000.0 archetype=auto layer=all slices=64 crossfade=off seed=7 erosion=0.350 field_instances=1801 splat_quads=1801 depth_km=4.5..92.0 envelope=96x32x72(layers=8) atlas=2048x2688(6x16xz_x7el) band=6144x256(-0.07..15.20deg)
prototypes=[0(cumulus):blocks=152,boxes=8,layers=5,faces=238,culled=674,top=20.0;1(stratocumulus):blocks=158,boxes=6,layers=2,faces=298,culled=650,top=8.0;2(tower):blocks=340,boxes=17,layers=8,faces=404,culled=1636,top=32.0;3(cumulus):blocks=185,boxes=8,layers=4,faces=278,culled=832,top=16.0;4(stratocumulus):blocks=144,boxes=7,layers=2,faces=266,culled=598,top=8.0;5(tower):blocks=336,boxes=11,layers=7,faces=392,culled=1624,top=28.0]
```

- **消除三环断层与梳齿/蘑菇印章**：上一版（`62e95f5`）采用 `7.2 / 13.5 / 25 km` 三固定距离环槽位反查，在屏幕上呈现明显的三横排孤立云带，且 `3` 单位切椭圆与悬挑砧顶带来竖向梳齿条纹和重复蘑菇桩。改为 `6 × 4 × 6` 单调下支撑粗长方盒（单朵 `6–17` 个合并长方盒，外露面进一步从 `746–1046` 降至 `238–404`）并在 `4.8..90 km` 上将 `1801` 朵子母簇云块按距离严格由远及近贴片叠绘后，前景云底到天际线薄云连续层叠过渡，同时保留贯穿至 `90 km` 地平线的晴空走廊。
- **客观性能基线**：等距带采样使全屏天空开销与云量深度彻底解耦（RTX 5060 / Vulkan 下 `64` 分片后台更新 + 全屏等距带查找在 1080p 约 `0.20 ms`/帧、4K 约 `0.83 ms`/帧，天际线长焦特写相比逐像素程序化体积云 `far-cloud` 提速超过 `12×`）。五项无头 GPU 测试（含连续景深中段遮挡与晴空走廊、跨地平线高度升降跃迁、64 分片与单次叠绘逐像素一致）全部通过。

### 早期记录

- `62e95f5`（2026-12-22）：8 层各向异性扁云板 + 穿透弦长柔光 + `16×7` `XZ` 高度三角投影 + 无插值双缓冲。解决了地面仰视符号取反与交叉淡化双影，但三固定距离环反查导致远景断成三横排，且细网格椭圆切片存在梳齿边缘，已由本轮粗长方盒 + `4.8..90 km` 画家算法子母簇叠绘替代。
- `24d5001`（2026-12-22）：首版 `4/2/1` 统一体素 + 2 仰角切空间图集 + 三缓冲交叉淡化。
- `831afe3`（2026-12-22）：最初 `4/2/1` 三层独立网格近景原型。

[试验方法与记录模板](README.md)

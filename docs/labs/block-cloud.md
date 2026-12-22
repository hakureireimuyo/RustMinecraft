# block-cloud · 风格化方块云与多视角等距远景带

用少量确定性的 `4 / 2 / 1` 多尺度体素云原型，经离屏多视角切空间几何图集预生成后，在 `360° × 0.25°..9.25°` 低空等距柱状带内按三层景深、镜像/方位复用与实时太阳重打光合成极远距离方块云系，并支持 64 片时间切片更新与三缓冲交叉淡化。通过 `--mode sky|near|atlas` 可在同一实验内逐级检查三维原型、预生成图集与远景天空带。

## 核心机制与固定条件

1. **多云类统一体素场与跨尺度外壳（`model.rs`）。**
   - 单个原型位于 `64 × 36 × 48` 的 `1` 单位基础网格内，`4 / 2 / 1` 三级方块按二进对齐写入同一占据场（粗尺度优先保留结构归属），相邻异尺度方块的接触面直接抵消，并经 6-邻接主连通分量过滤剔除孤立浮空碎块。
   - 提供三类风格化原型（`--archetype auto|cumulus|stratocumulus|tower`）：
     - `cumulus`（多峰积云）：平整核心云底加微抬薄缘、主穹顶、非对称侧肩与 2/1 单位顶缘阶梯；
     - `stratocumulus`（扁宽层积云簇）：沿倾斜轴延展的多核心低矮云板与横向阶梯裙边；
     - `tower`（塔状悬挑浓积云）：紧凑底座、拔高塔柱与高处外挑悬空砧顶（下方为真实净空）。
   - 每个外露面烘焙**与太阳无关**的固有几何光学量：外平面经典 Minecraft 四态顶点环境遮蔽（含消除阴影各向异性的四边形对角线翻转）、云内归一化高度、垂直天空开口度，以及沿 `+X / -X / +Z / -Z` 四个水平方位（仰角约 34°）步进体素场得到的斜向自遮挡系数。

2. **多视角切空间预乘几何图集（`2048 × 1152`，双 `Rgba8Unorm` 附件）。**
   - 默认按种子生成 `6` 个原型（`auto` 模式下三类各 2 个），对每个原型从 `16` 个水平方位角（间隔 `22.5°`）× `2` 个远景低仰角（`1.5°` 掠射视向与 `6.0°` 仰视视向）正交离屏光栅化为 `192` 张 `128 × 96` 切片，单次渲染 pass 完成。
   - 图集不烘死太阳颜色：附件 0 存预乘视线切空间法线 `(n_right, n_up)`、体素复合 AO 与轮廓覆盖度；附件 1 存旋转到该观察视角下的 `(occ_right, occ_left, occ_away)` 水平体素自遮挡与归一化高度。双线性采样后除以覆盖 Alpha 解预乘，消除轮廓边缘的背景黑边与法线串色。

3. **等距低空带三层复用、镜像重打光与分帧摊销（`6144 × 256` `Rgba16Float`）。**
   - 远景限制在 `360° × 0.25°..9.25°` 等距柱状带（`cos(9.25°) ≈ 0.987`），带外像素直接输出诊断海天背景。全周划分为 5 段带纵深剪切的区域云系与共享晴空间隙。
   - 三层景深由近到远提前终止累积：第 3 层（近，`52` 槽位，角宽约 `6.8°–9.8°`）、第 2 层（中，`84` 槽位，角宽约 `4.5°–6.7°`）、第 1 层（远，`136` 槽位，角宽约 `2.7°–4.2°`，云底更近地平线且大气透视更强）。翼部偏向扁宽 `stratocumulus`，核心允许高耸悬挑 `tower`。
   - 每个槽位独立选择原型、16 方位视角、仰角档位、纵横缩放与水平镜像。水平镜像时同步翻转切向法线 `n_right` 并交换左右体素自遮挡通道，使任意方位与镜像实例的受光面、阶梯阴影和逆光银边均与全局太阳严格一致。
   - 等距带维护 `prev / curr / building` 三缓冲环：`view` 模式下每帧仅通过 scissor 更新 `1 / slices`（默认 `1/64`，即 `96 × 256` 纹素）的方位扇区至后台缓冲，同时前台在已完成的两份完整环带间线性交叉淡化；天空着色器每像素在带内只做两次 `O(1)` 等距纹理读取。

## 参数与复现

| 参数 | 默认值与范围 | 作用与模式归属 |
| --- | --- | --- |
| `--seed` | `7`，`u32` | 控制 6 个原型结构、区域云系排布与海面波纹；`view` 按 `N` 随机换种 |
| `--mode` | `sky` | `sky` 观察等距远景天空带；`near` 近看三维体素原型与棋盘地面；`atlas` 检视 `8×6` 多视角重打光图集（`view` 按 `M` 切换） |
| `--archetype` | `auto` | `auto` 混合三类云；`cumulus`、`stratocumulus`、`tower` 固定生成单一云类 |
| `--layer` | `all` | `sky` 模式下切换 `1`（最远）、`2`（中层）、`3`（最近）、`1+3`（去掉中层）或 `all` |
| `--slices` | `64`，`1..=64` | 等距带完整刷新一次切分的方位扇区数 |
| `--count` | `1`，`1..=5` | `near` 模式下沿 X 轴并排摆放的云朵数（间距 `76`） |
| `--erosion` | `0.35`，`0..=1` | 宏观云顶与悬挑层的噪声削切强度 |
| `--sun-azimuth` | `-146°`，`-180°..=180°` | 世界太阳方位角（`0°` 朝 `-Z`，`view` 按 `[` / `]` 每次旋转 `15°`） |
| `--sun-elevation` | `42°`，`3°..=85°` | 世界太阳仰角 |
| `--haze` / `--warmth` / `--exposure` | `1` / `1` / `1` | 大气透视融合权重、亮面暖色权重与整体曝光 |

```powershell
# 交互观察极远距离等距天空带（M 切 near/atlas，[ / ] 转太阳看 64 帧分片交叉淡化，N 换种子）
cargo run --locked -p space-lab -- view block-cloud --seed 7

# 同机位对照远景天空带：宽幅、近景放大与去掉中层（1+3）
cargo run --locked -p space-lab -- capture block-cloud --seed 7 --mode sky --width 640 --height 360 --output captures/lab/block-cloud-sky-wide.png
cargo run --locked -p space-lab -- capture block-cloud --seed 7 --mode sky --pitch -3 --fov 18 --width 640 --height 360 --output captures/lab/block-cloud-sky-close.png
cargo run --locked -p space-lab -- capture block-cloud --seed 7 --mode sky --pitch -3 --fov 18 --layer 1+3 --width 640 --height 360 --output captures/lab/block-cloud-sky-1+3.png

# 近景检视三类三维方块云原型（积云 / 层积云 / 悬挑塔云）与预生成多视角图集面板
cargo run --locked -p space-lab -- capture block-cloud --seed 7 --mode near --count 3 --width 640 --height 360 --output captures/lab/block-cloud-near-three.png
cargo run --locked -p space-lab -- capture block-cloud --seed 7 --mode atlas --width 960 --height 540 --output captures/lab/block-cloud-atlas.png
```

## 观察记录与适用范围

### 多云类体素原型、多视角切空间图集与 64 片等距天空带闭环

2026-12-22，RTX 5060 / Vulkan（NVIDIA 621.24），种子 7，按上方命令捕获本地固定帧（`captures/lab/block-cloud-*.png`）。日志摘要：

```text
experiment=block-cloud hypothesis=multiview_equirect_block_clouds mode=sky archetype=auto layer=all slices=64 seed=7 erosion=0.350 grid=64x36x48 atlas=2048x1152(6x16x2views) band=6144x256(0.25..9.25deg) sun_azimuth=-146.0 sun_elevation=42.0
prototypes=[0(cumulus):blocks=313(4u=101,2u=84,1u=128),faces=3394,culled=994,top=21;1(stratocumulus):blocks=315(4u=105,2u=114,1u=96),faces=3934,culled=1408,top=14;2(tower):blocks=278(4u=139,2u=90,1u=49),faces=4390,culled=1072,top=32;3(cumulus):blocks=339(4u=105,2u=83,1u=151),faces=3404,culled=1070,top=22;4(stratocumulus):blocks=300(4u=91,2u=69,1u=140),faces=3448,culled=1038,top=12;5(tower):blocks=326(4u=142,2u=91,1u=93),faces=4362,culled=1172,top=35]
```

- **原型结构与跨尺度剔除**：种子 7 的 6 个原型共剔除 `6754` 个异尺度内部接触面；`stratocumulus` 顶高 `12–14`、`cumulus` 顶高 `21–22`、`tower` 顶高 `32–35`。CPU 单测验证三类原型均为单一 6-连通体（零浮空碎块），`tower` 存在超过 30 列下方净空（`y < 10` 全空、`y >= 16` 实心）的悬挑砧顶。
- **重打光一致性、三层遮挡与分帧等价性**：`cargo test --locked -p space-lab --lib block_cloud -- --ignored --test-threads=1` 四项无头 GPU 测试通过：
  - 太阳方位 `-125°` 与 `+125°` 互换时，`0.25°..9.25°` 等距带外像素逐位不变，带内含旋转与镜像复用的云团出现双向亮暗翻转；
  - 四向（`yaw 0/90/180/270`）均同时保留区域云系与晴空间隙，近景（`pitch -3, fov 18`）中 `all` 相对 `1+3` 与 `2` 均产生显著层间遮挡与填充差异；
  - `--slices 64` 分片 scissor 烘焙与 `--slices 1` 单次全带烘焙的最终天空帧逐像素一致（通道差 `<= 1`），无分片接缝。
- **当前边界**：实验内未建模相机平移视差、穿云过渡、高层平面卷云及地表云影；生产游戏 `src/render/sky` 尚未接入本链路，待开发者检视 `sky / near / atlas` 固定帧与交互表现后再决定迁入游戏的参数与纹理预算。

### 首版三级方块结构观察（`831afe3`）

2026-12-22，RTX 3050 Laptop / Vulkan（591.86），640×360，种子 7 单朵（`48×28×36` 包络，三层独立出面深度合成，固定顶点色，总块数 468）。该阶段确认了 `4 / 2 / 1` 三尺度分工的可行性，同时暴露了同向平面缺少体素 AO、层间内部面未裁剪及缺少远景复用管线的问题，已在本轮统一体素场与多视角图集方案中解决。

[试验方法与记录模板](README.md)

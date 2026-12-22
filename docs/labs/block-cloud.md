# block-cloud · 分层扁板方块云与高度三角投影等距带

用 8 层各向异性水平扁长方板生成风格化方块云原型，仅允许云体在 `XZ` 水平面绕 `Y` 轴旋转；经 `16` 水平转盘 × `7` 俯仰角离屏正交预生成切空间法线与精确视线穿透弦长厚度图集后，由玩家世界高度 $Y_{\text{player}}$、云层模拟高度 $Y_{\text{cloud}}$ 与各景深环固定水平距离 $D_L$ 做单次三角变换 $\theta = \arctan\big((Y_{\text{cloud}} - Y_{\text{player}}) / D_L\big)$，统一决定天空仰角与观察俯仰档位；双缓冲分片重烘完成后直接原子切换，不做新旧状态模糊交叉淡化。

## 核心机制与固定条件

1. **8 层各向异性水平扁云板生成器（`model.rs`）。**
   - 原型包络为 `96 × 32 × 72`（1 原型单位对应模拟世界 `12 m`，即约 `1152 m × 384 m × 864 m`）。水平面 `XZ` 采用 `3` 单位网格（`32 × 24`），纵向按 `8` 个离散水平云板层（单层厚 `2.5–4.5` 单位）组织，宽深远大于层厚。
   - 每层水平轮廓由多组拉伸椭圆云泡平滑并集加低频域扭曲采样后，经二维形态学填孔与去单格毛刺，保证每层均由 `>= 6` 单位的干净宽扁长方板组成（平均每朵云等价为 `38–78` 个合并长方盒），消除墙面 `1×1` 碎体素麻点：
     - `cumulus`（6 层，高 `23.5`）：宽阔平底主云板、侧翼漂移小扁云片与非对称多峰阶梯收分；
     - `stratocumulus`（4 层，高 `14.5`）：大跨度低矮水平云板与两端延伸裙边；
     - `tower`（8 层，高 `31.2`）：宽厚金字塔式阶梯底座托起对流主峰，顶层（第 7–8 层）沿盛行风向单侧平拉出薄悬挑砧板，告别“细柱顶厚盖”。
   - 跨层相邻面完全剔除，保留闭合水密外壳；取消石块感的凹角黑缝 AO，改为预计算局部厚度、宽锥天空散射开口度与四向软遮挡。

2. **`XZ` 转盘 × 俯仰阶梯正交图集与解析穿透弦长（`2048 × 2688`）。**
   - 远距环带不考虑云朵自身内部的近大远小透视形变，6 个原型全部以平行正交相机拍摄 `16` 个 `XZ` 水平转盘角 × `7` 档天空观察仰角（`-14°, -8.5°, -3.5°, 0°, +3.5°, +7.5°, +13°`，负角对应玩家高于云层向下俯视受光云顶，正角对应玩家低于云层向上仰视平暗云底），共 `672` 张 `128 × 64`（`2:1`）切片。
   - 双 pass 预烘：第一 pass 写入预乘视线切空间法线 `(n_right, n_up)`、天空散射开口度与水平自遮挡；第二 pass 对闭合水密外壳做无深度加性混合（正向面 `-z_ray`、背向面 `+z_ray`），精确积分每个像素穿过方块云体的几何弦长 $L_{\text{chord}}$（`R16Float`），据此做 Beer–Lambert 薄边半透明透射与多次散射柔光着色。

3. **玩家世界高度三角变换与无插值双缓冲等距带（`6144 × 256` `Rgba16Float`）。**
   - 云层基准模拟海拔固定在 `Y = 1000 m`（中心 `1192 m`，单槽带小幅个体高差），三层景深环固定在水平距离 `D_3 = 7.2 km`（`44` 槽）、`D_2 = 13.5 km`（`80` 槽）、`D_1 = 25.0 km`（`148` 槽，三环物理世界间距均为约 `1.05 km`）。
   - 同一环上云朵视张角固定为常数（`2 × 56 × 12 / D_L`），不随高度做三维透视缩放；仅由高差 $\Delta Y = Y_{\text{cloud}, i} - Y_{\text{player}}$ 与环距 $D_L$ 做一次 `atan2(ΔY, D_L)` 三角变换，同时确定该云在天空中的投影仰角与所取的图集俯仰行；水平仅取 `XZ` 平面转盘方位角，不做二维镜像翻转。
   - 等距柱状带的仰角窗口随 `--player-y` 自动紧包三环（如 `player_y = 120 m` 时为 `0.86°..12.75°`；升至 `player_y = 2200 m` 高空俯瞰时移至 `-12.14°..-0.68°`）。
   - **去掉交叉淡化模糊插值**：仅保留 `display` 与 `building` 双缓冲；后台按 `--slices`（默认 `64` 片）逐帧 scissor 烘焙新状态期间，前台始终只采样单一 `display` 缓冲保持锐利方块边缘，全片完成后与对应仰角窗口原子交换。

## 参数与复现

| 参数 | 默认值与范围 | 作用与交互说明 |
| --- | --- | --- |
| `--seed` | `7`，`u32` | 控制 6 个原型与远景排布；`view` 按 `N` 随机换种 |
| `--mode` | `sky` | `sky` 等距远景天空带；`near` 三维分层扁板近景；`atlas` `7×6` 俯仰阶梯（左俯视云顶 → 右仰视云底）图集面板（`view` 按 `M` 切换） |
| `--player-y` | `120`，`-500..=4000` | 玩家世界高度（米，云底在 `1000 m`）；`view` 按 `W / S` 或 `↑ / ↓` 每次升降 `180 m` |
| `--archetype` | `auto` | `auto` 混合三类云；`cumulus`、`stratocumulus`、`tower` 固定生成单一云类 |
| `--layer` | `all` | `sky` 模式下切换 `1`（`25 km`）、`2`（`13.5 km`）、`3`（`7.2 km`）、`1+3` 或 `all` |
| `--slices` | `64`，`1..=64` | 后台完成一轮等距带重算切分的方位扇区数（完成后直接切换，无渐变插值） |
| `--count` / `--erosion` | `1` / `0.35` | `near` 模式横排云数（`1..=5`，间距 `108`）与水平港湾侵蚀强度（`0..=1`） |
| `--sun-azimuth` / `--sun-elevation` | `-146°` / `42°` | 世界太阳方位角（`view` 按 `[` / `]` 旋转 `±15°`）与仰角 |
| `--haze` / `--warmth` / `--exposure` | `1` / `1` / `1` | 大气透视融合权重、亮面暖色权重与整体曝光 |

```powershell
# 交互观察远景天空带（按 W/S 或 ↑/↓ 从地面 120m 一直升到 >1500m 俯瞰云海；M 切 near/atlas；[ / ] 转太阳）
cargo run --locked -p space-lab -- view block-cloud --seed 7

# 近距离绕行查看重构后的三类 8 层水平扁板方块云模型
cargo run --locked -p space-lab -- view block-cloud --seed 7 --mode near --count 3

# 查看 6 个原型从 -14°（俯视受光云顶）到 +13°（仰视平暗云底）的 7 档高度视角图集
cargo run --locked -p space-lab -- view block-cloud --seed 7 --mode atlas

# 固定帧对比：地面仰望（player-y 120）与高空俯瞰云海（player-y 2200）
cargo run --locked -p space-lab -- capture block-cloud --seed 7 --mode sky --player-y 120 --pitch -5.5 --fov 20 --width 640 --height 360 --output captures/lab/block-cloud-sky-close.png
cargo run --locked -p space-lab -- capture block-cloud --seed 7 --mode sky --player-y 2200 --pitch 5.5 --fov 24 --width 640 --height 360 --output captures/lab/block-cloud-sky-overlook.png
```

## 观察记录与适用范围

### 分层扁长方板、穿透弦长柔光与高度三角投影重构

2026-12-22，RTX 5060 / Vulkan（NVIDIA 621.24），种子 7。日志摘要：

```text
experiment=block-cloud hypothesis=anisotropic_slab_xz_height_projection mode=sky player_y=120.0 cloud_y=1000.0 archetype=auto layer=all slices=64 crossfade=off seed=7 erosion=0.350 envelope=96x32x72(tiers=8) atlas=2048x2688(6x16xz_x7el) band=6144x256(0.86..12.75deg)
prototypes=[0(cumulus):slabs=715,boxes=57,tiers=6,faces=746,culled=3544,top=23.5;1(stratocumulus):slabs=690,boxes=51,tiers=4,faces=820,culled=3320,top=14.5;2(tower):slabs=887,boxes=78,tiers=8,faces=1046,culled=4276,top=31.2;3(cumulus):slabs=829,boxes=71,tiers=6,faces=856,culled=4118,top=23.5;4(stratocumulus):slabs=630,boxes=38,tiers=4,faces=746,culled=3034,top=14.5;5(tower):slabs=856,boxes=62,tiers=8,faces=990,culled=4146,top=31.2]
```

- **几何收敛与光学厚度**：每个原型的外露面从旧 `4/2/1` 等边碎体素版的 `3394–4816` 个降至 `746–1046` 个干净扁平台阶面（等价为 `38–78` 个宽扁长方板）；闭合外壳弦长积分让单层薄裙边与伴生小云片自然半透明，消除了旧版内部凹角黑缝与蘑菇细柱。
- **统一高度投影与无插值切换**：同时修正了旧版正仰角下相机 `to_eye.y` 符号取反导致地面视角误拍到云顶的缺陷。`cargo test --locked -p space-lab --lib block_cloud -- --ignored --test-threads=1` 五项无头 GPU 测试通过（新增 `player_y = 120` 地平线上仰望云底到 `player_y = 2200` 地平线下俯瞰受光云顶的跨视平线跃迁验证，以及零交叉淡化下 64 片与 1 片烘焙逐像素一致验证）。

### 早期记录

- `24d5001`（2026-12-22）：首版 `4/2/1` 统一体素 + 2 仰角切空间图集 + 三缓冲交叉淡化。实机检查发现 `1:1:1` 等边体素切球产生碎石麻点与蘑菇细柱、实心 AO 黑缝像石块、随机视角缺少高度几何约束且三缓冲交叉淡化在移动/重烘时引入双影模糊，已由本轮分层扁云板与高度三角投影方案替代。
- `831afe3`（2026-12-22）：最初 `4/2/1` 三层独立网格近景原型。

[试验方法与记录模板](README.md)

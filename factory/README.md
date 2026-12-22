# mc-factory · 统一部件母机与持续总装产线

**工厂平台** · [文档导航](../docs/README.md) · [项目架构](../docs/architecture.md) · [自然骨架](../crates/mc-nature/README.md)

专门制造、测量、打磨世界标准部件并持续总装出独立游戏版本的统一母机平台。它与最终游戏装配**同一份底层部件库**（`mc-nature`、`mc-terrain`），不复制实验代码，同时保持游戏运行时对工厂零依赖。

## 入驻工位

| 工位代号 | 挂载部件与定型产物 | 可独立观测、查看与修改的内容 |
| --- | --- | --- |
| `foundation` | `mc-nature::foundation` → `assets/parts/foundation.part` (`MCFD v1`) | 21 个静态自然属性基底通道 + 9 类群系权重；18 项构造、风系、雨影、降温、蒸发与干湿阈值参数；逐点差值场 `Δ` |
| `dynamic` | `mc-nature::dynamic` → `assets/parts/dynamic.part` (`MCDY v1`) | 限定空间窗口内 20 个动态气象通道（实时气温、移动锋面、雨带、冬晨辐射雾、静风饱和雾、低/中/高三层独立云潜势）；昼夜与 32 日季节倍速推演；12 项演化参数与 3 项干预偏移 |
| `terrain` | `mc-terrain`（实时耦合当前工位参数） | 在不进 3D 游戏的前提下，实时核验自然基底参数变化对下游真实地表高程、水面、洞穴覆土许可与树木/草本/薰衣草适生度的影响及高程差值 `ΔH` |

## 常用命令

```powershell
# 查看所有工位、通道、参数旋钮与当前标准件修订状态
cargo run --locked -p mc-factory -- stations

# 打开交互式多工位母机窗口（Tab 切换工位，[/] 切换通道，方向键调参，D 切换 Δ 差值，F5 定型落盘）
cargo run --locked -p mc-factory -- view foundation --seed 42
cargo run --locked -p mc-factory -- view dynamic --seed 42 --extent 16384

# 无窗口高倍探针：单点全因果链拆解 + 限定空间全通道分位数统计（支持 --set 预演参数修改）
cargo run --locked -p mc-factory -- inspect foundation --seed 42 --at -2400,-8192 --set rain_shadow_loss=0.45
cargo run --locked -p mc-factory -- inspect dynamic --seed 42 --time 21600 --day 24

# 无窗口导出带游标因果读数与横截面剖面曲线的观测图或 Δ 差值图
cargo run --locked -p mc-factory -- capture foundation --channel rainfall --diff --set rain_shadow_loss=0.48 --output captures/factory/rain-diff.png
cargo run --locked -p mc-factory -- capture dynamic --channel mid_cumulus --time 21600 --output captures/factory/cumulus-noon.png

# 冲压定型标准件（执行插槽契约门禁校验并原子写入 assets/parts/*.part）
cargo run --locked -p mc-factory -- stamp all

# 全厂部件插槽契约总检 & 持续总装出独立游戏发行包
cargo run --locked -p mc-factory -- check
cargo run --locked -p mc-factory -- assemble --pack assets/assets/pbr/exports --output dist/minecraft.zip
```

## 交互工位快捷键（`view`）

- `Tab`：在 `FOUNDATION`（自然基底）↔ `DYNAMIC`（动态环境）↔ `TERRAIN`（地形耦合核验）工位间无缝切换（未落盘的参数修改实时跨工位生效）
- `[` / `]`：切换当前工位的观测通道
- `W A S D`：`平移限定空间观测窗口`；鼠标滚轮或 `-` / `=`：缩放观测半径（`512 m` 至 `65536 m`）
- 鼠标移动：实时定位游标探针，右侧面板显示该点完整因果推导链，底部绘制穿过游标的东西向一维剖面
- `↑` / `↓`：选择可调参数旋钮；`←` / `→`：减小 / 增大当前参数（按住 `Shift` 精细微调）
- `D`：开启 / 关闭 **`Δ` 差值场视图**（实时显示 `当前打磨态 − 已定型基线态` 的空间差异）
- `Space`：播放 / 暂停动态环境时间流；`,` / `.`：前后步进 1 小时；`<` / `>`（`Shift + ,/.`）：前后步进 1 个游戏日（观察 32 天季节轮转）；`M`：切换大气驱动模式
- `R`：将当前工位参数重置回已定型基线；`F5`：运行插槽契约质检并将当前部件冲压定型至 `assets/parts/*.part`

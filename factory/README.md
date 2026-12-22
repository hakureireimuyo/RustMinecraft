# mc-factory · 自然与环境高倍观测台

**观测夹具** · [文档导航](../docs/README.md) · [项目架构](../docs/architecture.md) · [自然骨架](../crates/mc-nature/README.md)

专门用于观测、查看和局部试调不可见底层机制的高精度工作台。它与游戏直接共用真实的 `mc-nature` 与 `mc-terrain` 代码模块（不复制算法，也不引入额外的二进制零件落盘或自动质检流程）；调好机制或参数后直接在源码和真实游戏环境中联调落地。

## 观测工位

| 工位代号 | 连接模块 | 可独立观测与试调的内容 |
| --- | --- | --- |
| `foundation` | `mc-nature::foundation` | 21 个静态自然属性基底通道 + 9 类群系权重；18 项构造、风系、雨影、降温、蒸发与干湿阈值旋钮；相对代码基线的差值场 `Δ` |
| `dynamic` | `mc-nature::dynamic` | 限定空间窗口内 20 个动态气象通道（实时气温、移动锋面、雨带、冬晨辐射雾、静风饱和雾、低/中/高三层独立云潜势）；昼夜与 32 日季节倍速推演；14 项演化与临时干预旋钮 |
| `terrain` | `mc-terrain`（实时耦合当前试调参数） | 实时查看自然基底参数调整对下游地表高程、水深、洞穴覆土许可与树木/草本/薰衣草生境适生度的影响及高程差值 `ΔH` |

## 命令

```powershell
# 列出各工位可观测通道与试调参数名
cargo run --locked -p mc-factory -- stations

# 打开交互式观测窗口（Tab 切工位，[/] 切通道，方向键试调参数，D 看差值 Δ，R 恢复代码基线）
cargo run --locked -p mc-factory -- view foundation --seed 42
cargo run --locked -p mc-factory -- view dynamic --seed 42 --extent 16384

# 无窗口探针：单点全因果链拆解 + 限定空间全通道分位数统计
cargo run --locked -p mc-factory -- inspect foundation --seed 42 --at -2400,-8192 --diff --set rain_shadow_loss=0.45
cargo run --locked -p mc-factory -- inspect dynamic --seed 42 --time 21600 --day 24

# 无窗口导出带游标因果读数与横截面剖面曲线的 PNG
cargo run --locked -p mc-factory -- capture foundation --channel rainfall --diff --set rain_shadow_loss=0.48 --output captures/factory/rain-diff.png
```

## 交互窗口快捷键（`view`）

- `Tab`：在 `FOUNDATION` ↔ `DYNAMIC` ↔ `TERRAIN` 工位间切换（内存中的试调参数实时跨工位生效）
- `[` / `]`：切换观测通道
- `W A S D` / `L`：平移限定空间观测窗口；滚轮或 `-` / `=`：缩放观测半径（`512 m` 至 `65536 m`）
- 鼠标移动：定位游标探针，右侧面板显示该坐标完整因果链，底部绘制东西向一维横截面剖面
- `↑` / `↓`：选择试调参数；`←` / `→`：减小 / 增大参数（按住 `Shift` 精细微调）
- `D`：开启 / 关闭 **`Δ` 差值视图**（`当前试调态 − 代码基线态`）
- `Space`：播放 / 暂停时间演化；`,` / `.`：前后步进 1 小时；`<` / `>`（`Shift + ,/.`）：前后步进 1 个游戏日；`M`：切换大气模式；`R`：恢复代码基线

# 自然与环境工位

**独立工位** · [工厂导航](../../docs/tools/factory.md) · [组装原则](../../docs/design/factory.md) · [自然基底](../../crates/nature-core/README.md) · [地形](../../crates/terrain/README.md)

| 工位 | 连接模块 | 观测与试调内容 |
| --- | --- | --- |
| `foundation` | `nature_core::foundation` | 静态自然基底通道、群系权重、构造/风系/雨影/干湿参数与相对基线的差值 `Δ` |
| `dynamic` | `nature_core::dynamic` | 限定空间内的动态气象通道（气温、锋面、雨带、雾、三层云潜势）、昼夜与季节推演 |
| `terrain` | `terrain` | 当前试调参数对地表高程、水深、洞穴覆土和生境适生度的影响及高程差 `ΔH` |

## 命令

下列命令从仓库根目录运行。

```bash
cargo run --locked -p nature -- stations                                  # 列出通道与参数名
cargo run --locked -p nature -- view foundation --seed 42                 # 打开交互窗口
cargo run --locked -p nature -- view dynamic --seed 42 --extent 16384
cargo run --locked -p nature -- inspect foundation --seed 42 --at -2400,-8192 --diff --set rain_shadow_loss=0.45
cargo run --locked -p nature -- capture foundation --channel rainfall --diff --set rain_shadow_loss=0.48 --output captures/factory/rain-diff.png
```

## 交互快捷键（`view`）

- `Tab`：在三个自然场工位之间切换（内存中的试调参数跨工位生效）
- `[` / `]`：切换通道；`D`：开关 `Δ` 差值视图；`R`：恢复代码基线
- `W A S L`：平移窗口；滚轮或 `-` / `=`：缩放半径
- 鼠标移动：游标因果链探针 + 东西向剖面曲线
- `↑` / `↓` 选参数，`←` / `→` 调整（按住 `Shift` 微调）
- `Space` 播放/暂停时间；`,` / `.` 步进 1 小时；`<` / `>` 步进 1 日；`M` 切换大气模式

## 怎样区分火山区和单座火山

固定种子、中心和观察范围。在 `foundation` 查看 `volcanic_province`，它是经过映射的火山权重。切到 `dominant_biome`，查看哪些位置的主导群系为火山。再到 `terrain` 核对相同位置的高程，观察高原与山锥轮廓。`province_scale` 与 `volcanic_ramp_lo` 是工位已有的区域试调入口。跨种子面积统计见[分布报告](../../crates/terrain/README.md#验证)，独立山体和遭遇距离的定义见[后续讨论](../../crates/terrain/docs/distribution.md)。

## 代码入口

| 要改的东西 | 从这里开始 |
| --- | --- |
| 自然场通道与调参、键鼠、地图 | [workstation.rs](src/workstation.rs)、[fields.rs](src/fields.rs)、[canvas.rs](src/canvas.rs) |

# mc-factory · 自然与环境观测台

**工具** · [文档导航](../README.md) · [组装工厂的开发原则](../dev/workflow.md#工厂组装的是模块和运行条件) · 相关：[项目架构](../architecture.md) · [自然基底](../design/nature.md) · [地形](../design/terrain.md)

在游戏窗口外直接观测、查询和试调不可见的自然场。它直接调用真实的 `mc-nature` 和 `mc-terrain` 代码，不复制算法，也不产生额外的资产格式。调好参数后回到源码和游戏里联调。

## 代码入口

| 要做的事 | 从这里开始 |
| --- | --- |
| 入口与命令解析 | [factory/src/main.rs](../../factory/src/main.rs)、[factory/src/lib.rs](../../factory/src/lib.rs) |
| 工位定义（`foundation` / `dynamic` / `terrain`） | [factory/src/workstation.rs](../../factory/src/workstation.rs) |
| 交互窗口与绘制 | [factory/src/view.rs](../../factory/src/view.rs)、[factory/src/canvas.rs](../../factory/src/canvas.rs)、[factory/src/pipeline.rs](../../factory/src/pipeline.rs) |

## 工位

| 工位 | 连接模块 | 观测与试调内容 |
| --- | --- | --- |
| `foundation` | `mc-nature::foundation` | 静态自然基底通道、群系权重、构造/风系/雨影/干湿参数与相对基线的差值 `Δ` |
| `dynamic` | `mc-nature::dynamic` | 限定空间内的动态气象通道（气温、锋面、雨带、雾、三层云潜势）、昼夜与季节推演 |
| `terrain` | `mc-terrain` | 当前试调参数对地表高程、水深、洞穴覆土和生境适生度的影响及高程差 `ΔH` |

## 命令

```bash
cargo run --locked -p mc-factory -- stations                                  # 列出通道与参数名
cargo run --locked -p mc-factory -- view foundation --seed 42                 # 打开交互窗口
cargo run --locked -p mc-factory -- view dynamic --seed 42 --extent 16384
cargo run --locked -p mc-factory -- inspect foundation --seed 42 --at -2400,-8192 --diff --set rain_shadow_loss=0.45
cargo run --locked -p mc-factory -- capture foundation --channel rainfall --diff --set rain_shadow_loss=0.48 --output captures/factory/rain-diff.png
```

## 交互快捷键（`view`）

- `Tab`：切换工位（内存中的试调参数跨工位生效）
- `[` / `]`：切换通道；`D`：开关 `Δ` 差值视图；`R`：恢复代码基线
- `W A S D` / `L`：平移窗口；滚轮或 `-` / `=`：缩放半径
- 鼠标移动：游标因果链探针 + 东西向剖面曲线
- `↑` / `↓` 选参数，`←` / `→` 调整（按住 `Shift` 微调）
- `Space` 播放/暂停时间；`,` / `.` 步进 1 小时；`<` / `>` 步进 1 日；`M` 切换大气模式

# mc-factory · 组装工厂

**工具** · [文档导航](../README.md) · [组装工厂的开发原则](../dev/workflow.md#工厂组装的是模块和运行条件) · 相关：[项目架构](../architecture.md) · [自然基底](../design/nature.md) · [地形](../design/terrain.md)

不启动游戏，不打开世界存档。`stations` 列出工位，`inspect` 输出文本，`capture` 导出 PNG，`view` 打开交互窗口。只有 `view` 需要桌面和图形适配器。模块边界及代码入口见[工厂设计](../design/factory.md)。

## 连续碰撞工位

```bash
cargo run --locked -p mc-factory -- check collision
cargo run --locked -p mc-factory -- view collision --case wall
cargo run --locked -p mc-factory -- inspect collision --case wall --at 0.25
cargo run --locked -p mc-factory -- capture collision --case graze --at 0.5 --output captures/factory/graze.png
```

`check collision` 依次检查 `wall`（石墙）、`empty`（移除石墙）、`overlap`（起点穿入）、`graze`（贴顶擦过）、`gap`（贴顶再升 1/16 格）和 `slab`（从下半砖上方经过）。不接受参数覆盖，首次不符即报错退出。`inspect` 显示实际输入、重放命令、端点关系、首次接触及法线、[参照区间与比较结果](../design/factory.md#碰撞工位的第二把尺)，便于查看任意输入的偏差。

**试一次反向运动：** `cargo run --locked -p mc-factory -- inspect collision --start 2,8.5,0.5 --delta -3,0,0 --side 0.5 --at 0.25`。`--start` 是中心，`--delta` 是全程非零位移（各分量不超过 ±1024 格），`--side` 是边长（1/16 至 16 格）。`--case` 提供初值，显式参数覆盖它。`--at` 只移动探针，取值 `0..1`。

窗口上方为正视图，下方为俯视图。灰框是两端，橙框是首次接触，蓝框是探针，底部色带是参照区间。按 `H` 对齐首次接触，再向右步进，观察**如果不做阻挡响应**，原轨迹在什么位置与障碍重叠。

- `Space` 播放或暂停；`←` / `→` 或滚轮前后步进，方向键按住 `Shift` 可微调。
- `↑` / `↓` 将整条轨迹升降 1/16 格并重新查询。`R` 恢复当前场景预设。
- `Tab` / `Shift+Tab` 切换下一个 / 上一个场景。`P` 在启动终端打印当前 `inspect` 命令，可改成 `view` 或 `capture` 重放。`Esc` 退出。

## 自然与环境工位

| 工位 | 连接模块 | 观测与试调内容 |
| --- | --- | --- |
| `foundation` | `mc-nature::foundation` | 静态自然基底通道、群系权重、构造/风系/雨影/干湿参数与相对基线的差值 `Δ` |
| `dynamic` | `mc-nature::dynamic` | 限定空间内的动态气象通道（气温、锋面、雨带、雾、三层云潜势）、昼夜与季节推演 |
| `terrain` | `mc-terrain` | 当前试调参数对地表高程、水深、洞穴覆土和生境适生度的影响及高程差 `ΔH` |

### 命令

```bash
cargo run --locked -p mc-factory -- stations                                  # 列出通道与参数名
cargo run --locked -p mc-factory -- view foundation --seed 42                 # 打开交互窗口
cargo run --locked -p mc-factory -- view dynamic --seed 42 --extent 16384
cargo run --locked -p mc-factory -- inspect foundation --seed 42 --at -2400,-8192 --diff --set rain_shadow_loss=0.45
cargo run --locked -p mc-factory -- capture foundation --channel rainfall --diff --set rain_shadow_loss=0.48 --output captures/factory/rain-diff.png
```

### 交互快捷键（`view`）

- `Tab`：在三个自然场工位之间切换（内存中的试调参数跨工位生效）
- `[` / `]`：切换通道；`D`：开关 `Δ` 差值视图；`R`：恢复代码基线
- `W A S L`：平移窗口；滚轮或 `-` / `=`：缩放半径
- 鼠标移动：游标因果链探针 + 东西向剖面曲线
- `↑` / `↓` 选参数，`←` / `→` 调整（按住 `Shift` 微调）
- `Space` 播放/暂停时间；`,` / `.` 步进 1 小时；`<` / `>` 步进 1 日；`M` 切换大气模式

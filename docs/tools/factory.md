# mc-factory · 组装工厂

**工具** · [文档导航](../README.md) · [组装工厂的开发原则](../dev/workflow.md#工厂组装的是模块和运行条件) · 相关：[项目架构](../architecture.md) · [自然基底](../design/nature.md) · [地形](../design/terrain.md)

不启动游戏，不打开世界存档。`stations` 列出工位，`inspect` 输出文本。自然场与碰撞还支持 `capture` 导出 PNG 和 `view` 打开交互窗口。只有 `view` 需要桌面；光照工位需要无窗口计算适配器。模块边界及代码入口见[工厂设计](../design/factory.md)。

## 体素光照工位

```bash
cargo run --locked -p mc-factory -- check lighting
cargo run --locked -p mc-factory -- inspect lighting
cargo run --locked -p mc-factory -- inspect lighting --case walls --ray 24
cargo run --locked --release -p mc-factory -- bench lighting --case walls --samples 15
```

三条命令都比较 `Linear`（游戏原布局）、`Brick`（分砖）与 `Morton`（局部位交错）。先看输出首行的设备、后端和驱动。软件 Vulkan 可验证逻辑，不可用来选择显卡上的最快方案。无计算适配器时可执行 `cargo test --locked -p mc-factory lighting` 检查 CPU 寻址、打包槽位和报告统计，不能替代着色器对照。

- `check lighting` 固定全套场景，不接受参数。先核对手算探针，再逐射线比较四个输出分量；首次不符返回非零退出码。
- `inspect lighting` 对照读取顺序和地址。`reads` 是体素取数次数；`distinct64/ray` 是每条射线涉及的不同 64 字节区段数的均值；`grouped32/ray` 是每组 32 条射线在每次读取时涉及的不同 32 字节区段数之和除以射线总数。二者都不是缓存未命中次数。[如何解释两者相反的情况](../history/lighting/layouts.md)。
- `--ray 0..4095` 必须搭配 `--case`。逐步输出缓存内格坐标、相对绑定起点的字节偏移和字内位移，末尾列起点、灯心或太阳方向、线性 RGB 与第四分量（太阳为边框权重，局部光固定为 1）。改变编号只改变报告。
- `bench lighting` 使用无探针版本，需要 `TIMESTAMP_QUERY`，不支持时明确报错。`--samples 1..100` 为每轮计时次数（默认 15）；每轮先预热一次，三轮轮换布局顺序，报告各轮 P50/P95/P99 的中位数（微秒）。采样少时尾分位可能同为最大值。另列 CPU 构造工位缓冲的中位耗时，**不是**游戏增量更新、上传或整帧时间。

`inspect`、`bench` 不给 `--case` 时遍历全部场景：

| 场景 | 保持与改变的条件 |
| --- | --- |
| `local-x`、`local-y`、`local-z` | 整组平行射线沿指定轴穿过一层玻璃，比较同长度不同方向 |
| `torches`、`walls` | 同一片接收面向 8×8 个灯心发射，每个采样点指定一盏灯；后者加入石头、上下半砖和玻璃 |
| `shuffled` | 只打乱 `walls` 的射线顺序，检验相邻线程共享地址的影响 |
| `sun-up`、`sun-slant` | 同一组分层玻璃；改变平行太阳光方向，保留玻璃包围盒裁切 |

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

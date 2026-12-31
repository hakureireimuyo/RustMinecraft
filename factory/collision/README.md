# 连续碰撞工位

**独立工位** · [工厂导航](../../docs/tools/factory.md) · [组装原则](../../docs/design/factory.md) · [固定步、局部体素与扫掠判据](docs/validation.md) · [游戏接入方向](../../docs/design/collision.md)

下列命令从仓库根目录运行。

```bash
cargo run --locked -p collision -- check
cargo run --locked -p collision -- view --case voxel
cargo run --locked -p collision -- view --case upper --step 31
cargo run --locked -p collision -- inspect --case ccd --step 2
cargo run --locked -p collision -- capture --case upper --step 31 --camera -28,20,4.2,-0.25,0,0
cargo run --locked -p collision -- view --case wall
cargo run --locked -p collision -- inspect --case wall --at 0.25
cargo run --locked -p collision -- capture --case graze --at 0.5 --output captures/factory/graze.png
```

`collision check` 无窗口运行几何和动力学两组固定对照，不接受参数覆盖。必检项首次不符就报错退出。`CONTROL` 是故意关掉连续碰撞的负对照；`LIMIT` 指必检项之外的精度目标未达标，**不会令退出码非零**。高速球未穿墙不代表球面没有短暂穿入，见[高速撞墙对照](../../docs/history/collision/rigid-ccd.md)。

## 三维刚体回放

`view`、`inspect`、`capture` 用相同的 `--case` 和整数 `--step`。第 0 步是初态（默认），随后每步 1/60 秒。每个场景加载时生成一段有限记录，窗口初始暂停。`inspect` 打印当前步的质心、物体原点、速度、角速度、四元数（x、y、z、w）、自转角动量和各接触冲量。`capture` 默认输出 `captures/factory/rigid/<场景>-<步号>.png`。

| `--case` | 步号 | 看什么 |
| --- | --- | --- |
| `center`、`upper`、`lower` | 0..60 | 球正中、偏上、偏下撞自由箱。用同一机位对比第 30、31、60 步的冲量和旋转 |
| `spin` | 0..60 | 非主轴自由旋转；角速度会变，检查世界系角动量和动能漂移 |
| `drop`、`bounce` | 0..180 | 只改恢复系数，比较落地与反弹 |
| `ice`、`slide` | 0..120 | 只改摩擦系数，比较滑行距离和末速度 |
| `tumble` | 0..240 | 倾斜箱体从静止落下，触地后翻倒、侧躺和落稳 |
| `arch`、`leg` | 0..60 | 同一三部件拱架居中跨过石块，或横移一格让负 Z 支腿撞上石块 |
| `ccd`、`discrete` | 0..60、0..2 | 高速球撞一格厚石墙，先比较第 1、2 步，再看开启 CCD 后的恢复 |
| `voxel`、`voxel-open`、`voxel-missing` | 0..120、0..120、0..59 | [同一路径](#体素世界对照)遇到石墙、开口或缺段 |
| `voxel-slab`、`voxel-upper` | 0..120 | 同一格的下半砖与上半砖；比较穿过与反弹 |

白点是质心，红绿蓝短轴随局部坐标系旋转。青色 `V` 是线速度，粉色 `L` 是自转角动量，箭头长度有上限；`W` 是角速度。橙点和箭头显示本步有效法向冲量的位置与方向，**指向受力一方的推力方向**，长度不表示大小。侧栏 `JN` 为各法向冲量大小之和，展开第一个接触；完整列表用 `inspect`。时间线橙色标记有冲量的步，可能是持续支撑，不一定是新撞击。`first_impulse` 是首次冲量步，不是精确接触时刻。

- `Space` 播放或暂停，`Shift+Space` 倒放。`←` / `→` 暂停并翻一帧，`↓` / `↑` 在 1、1/2、1/4、1/8 倍速间切换。`H` 跳到首次冲量，没冲量时保持原位。
- 左键拖动或 `IJKL` 环绕，滚轮缩放，`WASD` 水平移动，`Q` / `E` 降低 / 升高。`F` 把环绕中心对准当前第一个接触，没有接触时对准最后一个动态刚体的质心。
- `Tab` / `Shift+Tab` 切换刚体预设，`R` 回到当前预设的初态、原速和默认机位，`Esc` 退出。`P` 打印可复用的 `inspect` 命令，改成 `view` 或 `capture` 即可复现该步和机位。
- `--camera yaw,pitch,span,x,y,z` 依次是环绕方位角（±180°）、仰角（±85°）、正交视口短边跨度（0.5..64 格）、目标点（各分量 ±128 格）。跨机器对比截图时也固定 `--width`、`--height`，默认 1120×680。

## 体素世界对照

运行 `cargo run --locked -p collision -- view --case voxel`，按 `Space` 播放，`H` 定位首次冲量，`←` / `→` 对照前后一步。按 `Tab` 依次切换为开口、缺段、下半砖、上半砖；换场景后再按 `Space`。五组使用相同的球、初速度与机位，场景是[工位手工装配的体素段](docs/validation.md#局部体素场景)，不需要游戏存档。

```bash
cargo run --locked -p collision -- inspect --case voxel --step 61
cargo run --locked -p collision -- capture --case voxel --step 61 --camera -28,26,8.5,0,16.5,0.5
cargo run --locked -p collision -- capture --case voxel-open --step 110 --camera -28,26,8.5,0,16.5,0.5
cargo run --locked -p collision -- capture --case voxel-missing --step 59 --camera -28,26,8.5,0,16.5,0.5
```

右侧 `SIDE VIEW` 只画球所在的 Z 行，不受前排方块遮挡。蓝线和橙线分别画出记录中的去程与回程。命中后对应碰撞框变橙，`inspect` 在冲量步指出格、状态和部件序号。`PEAK DEPTH` 是球面越过墙面最深的距离，标 `LIMIT` 表示未达到精度目标。

红线框标出路径需要的首个未知格，不是碰撞框。缺段组在第 59 步结束，`NOT READY` / `WAIT 60` 表示第 60 步所需的段不齐；不会把球速度改成零。`--step 60` 在这个预设中会报超出记录范围。

## 单箱几何扫掠

`wall`（默认石墙）、`empty`（移除石墙）、`overlap`（起点穿入）、`graze`（贴顶擦过）、`gap`（贴顶再升 1/16 格）和 `slab`（从下半砖上方经过）保留独立的几何查询。`inspect` 显示实际输入、重放命令、端点关系、首次接触及法线、[参照区间与比较结果](docs/validation.md#碰撞工位的第二把尺)。下列参数只用于扫掠，不与刚体的 `--step`、`--camera` 混用。

**试一次反向运动：** `cargo run --locked -p collision -- inspect --start 2,8.5,0.5 --delta -3,0,0 --side 0.5 --at 0.25`。`--start` 是中心，`--delta` 是全程非零位移（各分量不超过 ±1024 格），`--side` 是边长（1/16 至 16 格）。`--case` 提供初值，显式参数覆盖它。`--at` 只移动探针，取值 `0..1`。

窗口上方为正视图，下方为俯视图。灰框是两端，橙框是首次接触，蓝框是探针，底部色带是参照区间。按 `H` 对齐首次接触，再向右步进，观察**如果不做阻挡响应**，原轨迹在什么位置与障碍重叠。

- `Space` 播放或暂停；`←` / `→` 或滚轮前后步进，方向键按住 `Shift` 可微调。
- `↑` / `↓` 将整条轨迹升降 1/16 格并重新查询。`R` 恢复当前场景预设。
- `Tab` / `Shift+Tab` 切换下一个 / 上一个场景。`P` 在启动终端打印当前 `inspect` 命令，可改成 `view` 或 `capture` 重放。`Esc` 退出。

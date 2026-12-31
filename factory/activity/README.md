# 世界活动范围工位

**独立工位** · [工厂导航](../../docs/tools/factory.md) · [组装原则](../../docs/design/factory.md) · [更新资格](../../crates/activity-core/README.md) · [游戏异地对照](../../docs/dev/simulation-validation.md)

下列命令从仓库根目录运行。

用三台同初态的熔炉观察[早期范围选择器](#输入与判据)。先看完整页请求 `full_requests`，再看有更新资格的区块 `selected`，最后看本步真正推进的根 `advanced_roots`。三个数量不必相等。

```bash
cargo run --locked -p activity -- check
cargo run --locked -p activity -- inspect --case trip --step 1070
cargo run --locked -p activity -- inspect --player 0,0 --full-radius 8 --radius 4 --pin off
cargo run --locked -p activity -- capture --case range --step 1100
cargo run --locked -p activity -- capture --case trip --step 1070
cargo run --locked -p activity -- view --case trip
```

`check` 核对两组固定输入的整个区块集合和每步炉内状态，首次偏差即报告步号、区块或炉子、条件和双方结果。`--step` 取 1000..1200，1000 是初态，`view` 默认从这里暂停，`inspect` 和 `capture` 默认取 1100。PNG 默认写入 `captures/factory/activity/<场景>-<步号>.png`，可用 `--output` 改路径。窗口与截图可用 `--width`、`--height` 改尺寸，默认 1120×680。

| 场景 | 对照与判据 |
| --- | --- |
| `range`（默认） | A 在玩家脚下，B 在远处被额外指定，C 只请求完整页。默认 A、B 第 1100 步各首次产出一块玻璃，C 的计时与三槽不动。 |
| `trip`（固定输入） | 第 1021 步玩家到 B，重叠只推一次。第 1041 步到 C 并撤销 B，第 1061 步重新指定 B 但缺页，第 1081 步 B 就绪。B 从累计 40 步继续，不补算；B、C 第 1140 步首次产出。 |

- **读图**：每格一个区块，向右为 +X，向下为 +Z。黄框是玩家，B 下划线表示指定。绿格为选中且就绪，蓝格仅有完整数据，橙格等待页，暗格无请求。右侧 `STEP` 表示本步推进，`HOLD` 表示未推进；下方三条轨迹的绿色表示实际推进，橙色表示等待。
- **回放**：`Tab` 切换场景，`Space` 播放或暂停，左右键或滚轮单步，`Shift` 加左右键跳 20 步，`Home` / `End` 到首尾，`P` 打印重放参数，`R` 回到默认初态，`Esc` 退出。
- **只改 `range`**：`--player X,Z`（各轴 -8..8，`WASD`），`--full-radius` 与 `--radius`（0..10 个区块，分别用 `-` / `+` 与 `[` / `]`），`--pin on|off`（`B`），`--ready on|off`（`M`）。调参从初态重算并停在原步号，不是给历史插入事件。

熔炉只是计步参照。完整页请求与就绪时刻由工位给出；这不是自动登记、休眠唤醒、真实缺页恢复或[游戏重开](../../docs/dev/simulation-validation.md)的验收。

## 输入与判据

**哪些区块有资格更新，哪些炉子在这一步真的推进了？** `activity` 与游戏通过[根工作区](../../Cargo.toml)依赖同一份 `activity-core`。这是从游戏隔离出的早期范围选择器，不是通用调度器。接口由研究需要决定，游戏跟进适配，核心不接收工位的观察回调。

1. **给定请求。** 工位用手工圆盘代替流式加载，额外指定的 B 也请求完整页。核心只计算 `完整页请求 ∩ (玩家更新圆 ∪ 额外指定)`，不根据熔炉状态猜测哪些区块该请求。
2. **分别验证资格和推进。** 工位人为控制 B 的页是否就绪。每步只对选中、已就绪且仍有工作的根调用一次 `simulation` 的熔炉规则。游戏则依赖[实际发布与卸载](../../docs/design/persistence.md#活动区只有一个调度入口)，不读取工位记录。
3. **只读回放。** 固定初态生成逐步记录。`check` 在输入变化时按手算的圆盘行宽核对完整请求和更新集合，包括没有熔炉的区块；每步核对三台炉的推进次数、三槽、进度和余火。调参从初态重算；翻看历史不重跑、不参与判定。

这里的冻结来自范围或就绪条件，不是设备主动休眠。机械与信号如何登记工作、何时唤醒或撤销，留给[按需模拟](../../docs/design/simulation-scheduling.md#三种工作来源)。工位没有真实磁盘、存档事务或异步加载，不能代替[游戏异地对照](../../docs/dev/simulation-validation.md)。

## 代码入口

| 要改的东西 | 从这里开始 |
| --- | --- |
| 活动范围共享核心 / 游戏接入 | [activity-core](../../crates/activity-core/src/lib.rs) / [simulation.rs](../../src/world/simulation.rs) |
| 活动范围实验与手算对照 | [命令](src/main.rs)、[场景与记录](src/experiment.rs)、[判据](src/check.rs) |
| 活动范围回放与显示 | [会话](src/session.rs)、[面板](src/panel.rs)、[回放测试](src/tests.rs) |

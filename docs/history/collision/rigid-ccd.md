# 高速球撞静态石墙：不穿墙不等于不穿入

**实测记录 · 2026-12-30** · [历史索引](../README.md) · [工位设计](../../design/collision.md) · [求解器机制](../../research/rigid-body-dynamics.md#重力接触和连续碰撞)

锁定 Rapier 0.36.1、Parry 0.31.1，步长 1/60 秒。球质量 1 kg、半径 0.125，起点 `(-2,1.5,0.5)`，初速 `(240,0,0)`，无重力、无摩擦、恢复系数为零。石墙由 `x=0`、`y=0..2`、`z=-1..1` 九个石块构成，使用默认状态的实际碰撞框。球在一整步内自由移动 4 格，两个端点都与墙分离；几何相切时球心 `x=-0.125`。

```bash
cargo run --locked -p collision -- inspect --case discrete --step 1
cargo run --locked -p collision -- inspect --case ccd --step 1
cargo run --locked -p collision -- inspect --case ccd --step 2
cargo run --locked -p collision -- inspect --case ccd --step 60
```

| 世界级 `max_ccd_substeps` | 步号 | 球心 x | vx | 本步法向冲量大小 |
| --- | --- | --- | --- | --- |
| 0，离散 | 1 | 2.000000 | 240 | 0 |
| 1，连续 | 1 | -0.120000 | 240 | 0 |
| 1，连续 | 2 | -0.098267 | 0 | 240 |
| 1，连续 | 60 | -0.124999 | 0 | 0（已休眠） |

仅把球的 `ccd_enabled` 设为 `false` 仍会在第 1 步截短位移，不能构成离散负对照。连续组第 1 步的位置符合扫掠目标间距，第 2 步才收到来自 `stone[0,1,0]`、沿负 X 的冲量。球心始终留在入射侧，但球面相对近墙面的最大穿入为 **0.02673256 格**（第 2 步），超过原定 **0.005 格** 的全程目标。末步恢复到相切附近不能证明这个目标通过。没有改动墙面、球半径或求解参数来消除偏差。

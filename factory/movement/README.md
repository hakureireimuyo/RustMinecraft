# 玩家运动工位

**固定场景** · [工厂导航](../../docs/tools/factory.md#固定场景工位) · [共享核心与游戏的分工](../../docs/design/factory.md#固定场景工位) · [玩家操作](../../docs/guide/play.md)

**帧率会影响滑翔吗，半砖能否迈上去？** [movement-core](../../crates/movement-core/src/lib.rs) 接收相机、输入、时间与 `CollisionWorld` 查询。

## 运行与读数

从仓库根目录运行。`check` 核对固定预期，`inspect` 同时打印样本数据。

```bash
cargo run --locked -p movement -- check
cargo run --locked -p movement -- inspect course
cargo test --locked -p movement -p movement-core
```

`course` 输出两种帧率下的位置和速度、着地与迈步的脚底坐标，以及入水、上浮和下潜高度。

## 输入与判据

[工位](src/main.rs)负责滑翔、迈步与游泳的固定对照。同一滑翔动作按两种帧率推进。按模型几何检查落脚高度，另查游泳、双击与多格对象缺失。

游戏负责[查询适配](../../src/player.rs)、键鼠、真实帧时间和相机控制。

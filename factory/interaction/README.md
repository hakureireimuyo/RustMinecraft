# 方块与对象交互工位

**固定场景** · [工厂导航](../../docs/tools/factory.md#固定场景工位) · [共享核心与游戏的分工](../../docs/design/factory.md#固定场景工位) · [方块与模型](../../docs/design/blocks.md)

**射线选中哪个格子，动作作用于哪个实例？** [interaction-core](../../crates/interaction-core/src/lib.rs) 接收射线、世界高度、完整对象与节点动作。

## 运行与读数

从仓库根目录运行。`check` 核对固定预期，`inspect` 同时打印样本数据。

```bash
cargo run --locked -p interaction -- check
cargo run --locked -p interaction -- inspect objects
cargo test --locked -p interaction -p interaction-core
```

`objects` 输出命中格、对象根、法线、局部高度，以及火把动作前后的光源位置与强度。

## 输入与判据

[工位](src/main.rs)负责射线与火把动作的固定对照。按固定几何核对命中格、根格和法线，按指定位移检查灯位，拒绝无效动作后对比原控制表。

游戏负责[查询对象](../../src/world/selection.rs)、[回收失效实例](../../src/world/model_controls.rs)、操作提交与 GPU 上传。

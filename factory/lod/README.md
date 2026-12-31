# 近远景选档工位

**固定场景** · [工厂导航](../../docs/tools/factory.md#固定场景工位) · [共享核心与游戏的分工](../../docs/design/factory.md#固定场景工位) · [远景 LOD](../../docs/design/lod.md)

**移动时增删哪些页，何时保留父瓦片？** [lod-core](../../crates/lod-core/src/lib.rs) 接收中心、半径、相机、瓦片误差和已提交聚簇。

## 运行与读数

从仓库根目录运行。`check` 核对固定预期，`inspect` 同时打印样本数据。

```bash
cargo run --locked -p lod -- check
cargo run --locked -p lod -- inspect route
cargo test --locked -p lod -p lod-core
```

`route` 输出预生成页数、前后中心、页数、距离与实际步长，再输出各阶段的叶数、缺子和预算拒绝次数。

## 输入与判据

[工位](src/main.rs)负责移动与瓦片细化的固定对照。方形内逐点验算[圆盘差分和预生成顺序](../../crates/lod-core/src/demand.rs)。用指定叶列表核对[全量和单根选档](../../crates/lod-core/src/tile.rs)。

游戏负责[加载和卸载](../../src/world/streaming.rs)、[提供瓦片摘要](../../src/world/terrain/tile.rs)、维护队列和发布代次。

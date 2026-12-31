# 植被落点工位

**固定场景** · [工厂导航](../../docs/tools/factory.md#固定场景工位) · [共享核心与游戏的分工](../../docs/design/factory.md#固定场景工位) · [地形和植被](../../docs/design/terrain.md)

**相邻地表页会重复种植或覆盖存档吗？** [vegetation-core](../../crates/vegetation-core/src/lib.rs) 接收种子、承载面、遮罩与地表页。

植被工位与游戏集成测试通过 `fixtures` 特性共用[花田样本](../../crates/vegetation-core/src/fixture.rs)。游戏单独构建时只引入生成算法。

## 运行与读数

从仓库根目录运行。`check` 核对固定预期，`inspect` 同时打印样本数据。

```bash
cargo run --locked -p vegetation -- check
cargo run --locked -p vegetation -- inspect field
cargo test --locked -p vegetation -p vegetation-core
```

`field` 按页输出候选数和实落数。场景含裸岩与占用格，另查道路、水面、岩石遮罩。

## 输入与判据

[工位](src/main.rs)负责花田与空页的固定对照。四页查询合并后与整片逐株比较。用固定裸岩带和遮挡带的坐标算出应落地的格子，检查已知空页。

游戏负责[选择地形源](../../src/world/source.rs)、[异步调度](../../src/world/vegetation/scheduler.rs)、持久化和绘制。

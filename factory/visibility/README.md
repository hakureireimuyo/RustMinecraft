# 主视图可见性工位

**固定场景** · [工厂导航](../../docs/tools/factory.md#固定场景工位) · [共享核心与游戏的分工](../../docs/design/factory.md#固定场景工位) · [视锥与遮挡](../../docs/design/lod.md)

**墙体开口、相机移动会怎样影响遮挡？** [visibility-core](../../crates/visibility-core/src/lib.rs) 接收相机、矩阵、包围盒及深度区间。

## 运行与读数

从仓库根目录运行。`check` 核对固定预期，`inspect` 同时打印样本数据。

```bash
cargo run --locked -p visibility -- check
cargo run --locked -p visibility -- inspect wall
cargo test --locked -p visibility -p visibility-core
```

`wall` 按包围盒输出视锥相交、是否隐藏及两次位移后的复用结果。深度由工位构造，真实回读用 `cargo test --locked -p minecraft gpu_depth_capture_returns_visibility_without_a_window -- --ignored` 验收。

## 输入与判据

[工位](src/main.rs)负责墙体开口与移动的固定对照。墙前、墙后、视口边缘和视锥外的盒子有明确预期。打开一个深度格，再检查平移、投影或几何变化后的复用条件。

游戏负责[深度归约、回读和耗时](../../src/render/hiz.rs)、[实际绘制列表](../../src/render/frame.rs)。

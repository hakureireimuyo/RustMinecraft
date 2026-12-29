# S1 解耦坐标与世界尺度

**历史方案** · [历史索引](../../README.md) · [当前进度](../../../status/progress.md)

[路线图](../world-render-refactor.md) · [验收与交付](../../../dev/testing.md) · [技术参考](../../../research/README.md)

前置阅读 [S0](s0-baseline.md)。本阶段交付目标为把距离统一为方块，分离生成页与渲染尺寸。

1. 在 [units](../../../../src/units.rs) 定义世界方块距离、生成页边长、体素块边长、渲染聚簇边长、世界上下界。优先使用可校验的构造函数。先在原尺寸下替换语义，按用途逐个迁移 `CHUNK_SIZE_Y`、`CHUNK_SIZE_X`、`CHUNK_SIZE_Z`。
2. 在 [coords](../../../../src/world/coords.rs) 保留二维生成页键 `ChunkPos`，新增 `SectionPos { x, y, z }`、`TileKey { level, x, z }`。坐标转换用 `div_euclid` 与 `rem_euclid`。中间乘法、距离平方与跨边界加法采用扩宽或检查运算。世界边界和所有瓦片统一半开区间。
3. 在 [settings](../../../../src/settings.rs)、[config](../../../../src/config.rs)、[菜单](../../../../src/ui/menu.rs)、[CLI](../../../../src/cli.rs)、[bake](../../../../src/world/bake.rs) 统一入口。首版保留现有 `detail/distance` 的 16 方块计量语义，在唯一入口转成方块。界面同时显示方块半径。`LodLayout`、相机、雾、剔除、HUD、预览、导出均从同一布局读取。S5 再放宽上限。
4. 核对 [camera](../../../../src/camera.rs)、[player](../../../../src/player.rs)、[uniforms](../../../../src/render/uniforms.rs) 与着色器。大世界使用整数锚点和小浮点偏移，在高精度域先减相机原点，统一处理主视图、阴影、剔除、纹理相位和历史矩阵。远裁剪面覆盖水平距离与垂直高差组成的视线距离。雾和水平加载半径分开定义，避免高空俯视近地面被雾完全吞没。

## S1 验收

测试 X/Z 为 `-65,-33,-32,-1,0,31,32,63,64` 的坐标往返、跨原点与大坐标运动。默认半径仍为 256/1536，预览边长与原版一致。检查 512 高度下固定样本哈希、雾参数和裁剪。相机跨锚点时纹理相位连续，朝向切换时视锥内近景完整。

本次执行记录见 [S1 坐标与世界尺度记录](../results/s1-results.md)。

---

下一阶段 [S2](s2-sections.md)

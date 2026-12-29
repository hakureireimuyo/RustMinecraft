# S1 坐标与世界尺度记录

**历史记录** · [历史索引](../../README.md) · [当前进度](../../../status/progress.md)

[路线图](../world-render-refactor.md) · [S1 任务](../stages/s1-coordinates.md) · [S0 基线](s0-results.md)

执行日期：2026-12-14。前置提交：`ff9503a`（S0 基线）。

## 实现范围

- `src/units.rs`：统一命名 `GENERATION_PAGE_X/Z`、`VOXEL_SECTION_SIZE/HEIGHT`、`RENDER_CLUSTER_CHUNKS/BLOCKS`、`WORLD_MIN_Y/WORLD_HEIGHT/WORLD_MAX_Y`；新增半开 `WorldBounds` 与拒绝负数的 `BlockRadius`。世界内垂直边界统一为 `[0, 512)`。
- `src/world/coords.rs`：保留二维生成页键 `ChunkPos`（原点乘法改为检查溢出），新增三维 `SectionPos` 与远景 `TileKey`；换算使用 `div_euclid` / `rem_euclid`，越界返回 `None`。
- `src/lod.rs`：`LodLayout` 内部统一以方块为半径。`from_block_radii` 是唯一规范构造；`from_chunk_radii` 仅在设置/命令入口把生成页半径乘以 16。层级、滞回、生成步长、雾（默认 `1024..1459.2` 方块）、远裁剪面（覆盖 `hypot(水平半径, 512)` 并留余量）都从同一布局推导。
- `src/settings.rs`：`detail_blocks()` / `distance_blocks()` / `layout()` 作为单一换算入口；默认仍为 256 / 1536 方块。菜单和 F3 同时显示生成页半径与方块半径。
- `src/world/streaming.rs`、`bake.rs`、`src/render/cluster.rs`、`render/cluster/preview.rs`：流式队列、卸载半径、全细节升级、LOD 选档、预览烘焙全部改为方块半径；圆形队列与距离平方用扩宽 i64 计算。
- `src/camera.rs`、`render/uniforms.rs`、`render/frame.rs`、`render/hiz.rs`、`shaders/chunk.wgsl`：渲染使用相机世界整数锚点。顶点、阴影级联、Hi-Z 投影和剔除包围盒在“世界坐标减锚点”的相对坐标中计算；纹理 UV 与区块随机色仍由世界整数坐标导出，跨锚点相位连续。远裁剪面覆盖水平与垂直高差。
- `src/world` 中的 `CHUNK_SIZE_X/Y/Z` 按语义迁移为生成页边长与世界高度；`src/preview.rs` 预览边长仍为 256 方块。

## 数据格式与兼容

- 世界/场景/缓存二进制格式未改动。
- `settings.json` 仍使用 `detail` / `distance` 的生成页数值（×16 方块），在进入布局前调用唯一换算入口。
- `bake --detail --distance` 仍按生成页输入，输出同时打印方块半径。

## 验证命令与结果

```powershell
cargo test --locked
cargo check --locked --features rerun
cargo build --release --locked
.\target\release\minecraft.exe capture --map grass-parallax --time noon --resolution 640x360 --output captures\S1-check.png
.\target\release\minecraft.exe capture --mode play --algorithm natural --seed 42 --camera 0,300,0,0,-15 --time sunset --wait 6 --resolution 1920x1080 --output captures\S1-natural-42-sunset.png
.\target\release\minecraft.exe new s1bake --seed 42 --algorithm natural --force
.\target\release\minecraft.exe bake s1bake --detail 1 --distance 2
```

- `cargo test --locked`：120 passed，0 failed，3 ignored。
- 新增测试覆盖：X/Z 在 `-65,-33,-32,-1,0,31,32,63,64` 的往返与大坐标换算；体素段半开 Y 范围；远景瓦片键；默认布局在生成页/方块入口一致且雾参数不变；相机跨整数锚点投影连续；四方向转向后近景仍在视锥内；默认预览边长保持 256。
- 冻结地形真值测试 `frozen_terrain_truth_512_matches_baseline` 继续通过（种子 42/999 摘要与 S0 相同），证明此次尺度重构未改变精确地形。
- `cargo check --locked --features rerun` 通过。
- 无窗口 `capture` 成功（预览与游戏流式模式均通过 WGSL 校验）；S1 与 S0 同参数日落图平均像素差约 0.02/255，差异来自流式加载时刻与后处理舍入。
- `bake s1bake --detail 1 --distance 2` 成功输出 29 个区块（全细节 1 页 / 16 方块，总半径 2 页 / 32 方块）。

## 剩余风险与后续

- 太阳阴影矩阵现在以相机锚点为原点；跨大坐标的图像对照留待 S8 做相机轨迹与阴影切分验收。
- 预览相机仍以 `width * 6` 决定远裁剪面，尚未接入统一布局；S5 远景阶段再统一。
- 地形内部仍在用 512 高度常量，S3 再迁到可配置高度与存档。

# Minecraft：Rust 体素地形实验

一个用 Rust、wgpu 和 winit 构建的桌面体素世界。**游戏模式**随玩家移动加载区块；**地形预览**一次性生成有边界的世界，适合从高处比较地貌、种子和采样精度。

**本仓库不提供纹理资源（PNG 贴图）**，只提供材质映射。没有贴图也能运行，程序会显示占位贴图。如需替换，请自备有权使用的纹理，并按[纹理资源说明](assets/textures/README.md)配置。

## 快速开始

安装支持 Rust 2024 edition 的最新稳定版 Rust 和 Cargo，并确保图形驱动支持 wgpu 桌面后端。从仓库根目录运行：

```powershell
# 直接查看一张随机自然地图
cargo run --release -- --preview

# 进入游戏模式
cargo run --release

# 显示详细帮助并退出，不打开窗口（也支持 --help 和 -h）
cargo run --release -- help
```

## 浏览与复现地形

预览默认显示一张边长 **16 个区块（256 方块）**、生成步长为 **4** 的随机地图。相机从中心附近的地形上方开始，不随地图尺寸抬高。按 **R** 换种子并回到低空起点；遇到想保留的地图，记下 F3 面板里的 `SEED`。平原、高原、山峰、低谷和峡谷由同一套自然地形算法组合生成，不需要选择地形类型。

| 预览参数 | 作用 |
| --- | --- |
| `--size <倍数>x` | 边长乘以正整数倍，默认 `1x`。`--size 10x` 生成 2560 × 2560 方块（160 × 160 个区块）；区块总数是默认值的 100 倍。 |
| `--generation-step 1\|2\|4\|8` | 控制全图生成采样间距。1 保留精确地形；2、4、8 近似地表和空岛，不生成树木与洞穴。 |
| `--seed <整数>` | 使用指定种子，范围为 0 到 4294967295；省略则随机。 |

例如，用同一个种子和边界比较快速概览与精确地形：

```powershell
cargo run --release -- --preview --size 4x --seed 42 --generation-step 8
cargo run --release -- --preview --size 4x --seed 42 --generation-step 1
```

**生成 LOD 和渲染 LOD 不同**：前者决定这次生成了哪些数据；后者根据相机距离简化或细化网格。飞近粗采样区域不会补出洞穴。要判断局部细节，请固定种子并以步长 1 重开预览。比较生成算法前后的结果时，还应记录代码版本。

| 操作 | 地形预览 | 游戏模式 |
| --- | --- | --- |
| 左键 / 鼠标移动 | 抓取光标 / 环视 | 同左 |
| WASD | 自由移动，也支持方向键；持续移动 3 秒从游戏基础飞行速度加速到 10 倍，松开停下后重置 | 移动；滑翔时 A/D 滚转 |
| Space / 左 Shift | 上升 / 下降，同样随持续移动加速 | Space 随移动状态跳跃或展翼；自由飞行时左 Shift 下降、左 Ctrl 加速 |
| Home / R | 回到低空起点 / 生成新的随机地图 | — |
| F3 / Esc | 显隐提示 / 释放光标 | 显隐调试面板 / 打开或关闭设置 |
| F4 | — | 切换快照视角，检查冻结的世界和剔除结果 |

## 调试与开发

- **地图**：`--map natural` 使用自然地形；游戏模式下 `--map generation-lod` 用于对比远景稀疏生成与近景细化。`--map occlusion-test` 是固定的遮挡测试场，不用于浏览随机地貌。
- **性能**：加 `--metrics` 将每秒统计写入 `metrics/`；可用 `MC_METRICS_DIR` 更改目录。游戏设置保存在启动目录的 `settings.json`。
- **源码入口**：[地貌高度](src/world/terrain/landforms.rs)、[洞穴、空岛与植被](src/world/terrain.rs)、[区块网格](src/world/mesher.rs)、[预览渲染 LOD](src/render/cluster/preview.rs)。

```powershell
cargo test --locked
# 单独测量不同生成步长的耗时和地表高度误差
cargo test --release --locked generation_lod_benchmark -- --ignored --nocapture
```

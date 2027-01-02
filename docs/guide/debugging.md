# 调试、截图与性能

[文档导航](../README.md) · [命令行](cli.md) · [测试方法](../dev/testing.md)

## 无窗口截图 `capture`

不创建窗口，把离屏渲染结果保存为 PNG。用于对比种子、机位、光照和改动前后的画面。

```bash
# 固定场景 + 指定相机（x,y,z,yaw,pitch，单位为方块和度）
cargo run --release -- capture --map grass-parallax --camera 8,33,17,14,-27 \
  --resolution 1920x1080 --output captures/grass.png

# 流式世界：等待地形稳定后再截图，超时以非零状态退出
cargo run --release -- capture --seed 42 --camera 0,300,0,0,-15 \
  --converge-frame --wait 30 --output captures/landscape.png

# 关闭后处理，单独检查光照；固定太阳时刻
cargo run --release -- capture --map grass-parallax --time noon --no-post --output captures/raw.png
```

| 选项 | 说明 |
| --- | --- |
| `--camera` | `x,y,z,yaw,pitch`；省略时使用场景的默认相机 |
| `--wait` | 等待秒数（默认 2）；带收敛选项时作为超时时间 |
| `--converge-frame` | 等待近景和远景连续多帧稳定 |
| `--converge` | 只等待远景瓦片收敛（与上一个选项互斥） |
| `--time` | `day`、`noon`、`sunset`、`night`、`midnight`、`sunrise` 或秒数 |
| `--no-post` | 关闭 HDR 后处理 |
| `--resolution` / `--output` | 默认 1280×720 / `captures/capture.png` |

截图日志会输出覆盖率、待处理网格、共享池占用和提交耗时，字段含义见 [capture.rs](../../src/capture.rs)。

标题界面的截图测试：`cargo test --locked frontend_visual_smoke -- --ignored --nocapture`，输出到 `captures/frontend-*.png`。

## 运行日志

运行日志默认关闭。玩家可在标题界面或暂停菜单的 **SETTINGS → RUNTIME LOG** 中实时开启或关闭（写入 `settings.json`），开发时也可在命令行加 `--runtime-log` 单次强制开启：

```bash
cargo run --release -- --runtime-log
cargo run --release -- play hills --runtime-log --metrics
```

开启后生成一份 `runtime-*.log`（开发模式写到工作目录 `logs/`，发行模式直接生成在可执行文件相同位置），记录设备、加载、编辑、保存、警告和错误；进入世界后，大约每秒写一行帧时间、队列、网格和上传状态。报告问题时附上这份日志。日志可能包含世界名、坐标、本机路径和硬件信息，分享前请检查。日志字段在 [runtime_log.rs](../../src/runtime_log.rs) 中定义。

## 开发模式与发行模式

日常 `cargo run` / `cargo run --release` 为**开发模式**；由 [package_release.py](../../tools/package_release.py) 使用 `--profile dist --features dist` 构建的产物为**发行模式**（路径边界见 [paths.rs](../../src/paths.rs)）：

| 维度 | 开发模式 | 发行模式（`feature = "dist"`） |
| --- | --- | --- |
| 终端与报错 | 保留控制台终端，`RUST_LOG` 默认 `info` | Windows 使用 GUI 子系统无黑框终端；启动失败或崩溃写入 `crash.log` |
| 运行日志 | 默认关闭，开启后写 `./logs/runtime-*.log` | 默认关闭，在 `SETTINGS` 开启后直接写到程序同目录 |
| 设置与存档位置 | 相对当前工作目录（`settings.json`、`worlds/`、`backups/`） | 锚定在程序所在目录；macOS `.app` 包内或只读目录自动回退到系统用户数据目录 |
| 调试入口 | 开放全部 `MC_*` 实验环境变量与菜单渲染调试 `MODE` | 屏蔽实验性 `MC_*` 变量（保留 `MC_RESOURCE_PACK`），菜单隐藏调试 `MODE` |

## 性能曲线与指标

- 游戏中按 **F6** 显示最近 120 秒的 FPS、GPU 耗时、区块数和地形内存曲线。
- 启动时加 `--metrics`，会把每秒样本写入 `metrics/` 目录的 CSV（可用 `MC_METRICS_DIR` 修改目录），包含 P50/P95/P99、队列、缓存命中、上传量和显存估算。列定义见 [metrics.rs](../../src/metrics.rs)。
- 按 **F3** 显示调试面板：坐标、太阳高度角、LOD 分层、雾的距离等。

## 天空与地形调试开关

| 环境变量 | 作用 |
| --- | --- |
| `MC_LIGHTING=classic\|enhanced\|mellow` | 固定[光影方案](play.md#光照模式)。后两档在贴图模式开启后处理时可对照显示效果 |
| `MC_ATMOSPHERE=overcast` 等 | 固定天气 |
| `MC_CLOUD_DEBUG=none\|off` | 隐藏云层 / 关闭调试过滤 |
| `MC_AERIAL_PERSPECTIVE=off` | 关闭距离雾和地平线着色 |
| `MC_WOBBLE=0` | 关闭地形的三维扰动，只保留高度场 |
| `MC_BIOME=<群系>` | 只生成一个群系 |

完整列表以 [config.rs](../../src/config.rs) 为准，环境变量都在这里读取。唯一的例外是 `MC_NO_MSAA`，它在 [pipeline.rs](../../src/render/pipeline.rs) 中读取。

## 用 Rerun 检查地形生成

不用开游戏窗口，就能把原点附近的地形导出为三维网格、洞穴点云和俯视高度图，方便对比算法改动前后的结果。

```bash
cargo install rerun-cli --locked
cargo run --release --features rerun -- export rerun --seed 42                      # 导出后直接打开查看器
cargo run --release --features rerun -- export rerun --seed 42 --output before.rrd  # 只写文件
```

`--export-step` 控制采样步长（1–16）。实现见 [viz.rs](../../src/world/viz.rs)。

## 其他工具

- 不可见的自然场（气候、锋面、云潜势）用[自然工位](../../factory/nature/README.md)查看。
- 研究箱体一步越过障碍时的首次接触，用[连续碰撞工位](../../factory/collision/README.md)。它不运行游戏中的玩家移动。
- 单独研究一种画面表现，用 [space-lab](../tools/space-lab.md)。
- 远景 LOD 的离线追踪脚本：[lod_trace.py](../../tools/lod_trace.py)。

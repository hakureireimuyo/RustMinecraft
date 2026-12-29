# S0 建立可复现基准，确认资源生效

**历史方案** · [历史索引](../../README.md) · [当前进度](../../../status/progress.md)

[路线图](../world-render-refactor.md) · [验收与交付](../../../dev/testing.md) · [技术参考](../../../research/README.md)

前置阅读 [源码基线](../results/baseline-notes.md)。本阶段交付目标为冻结地形真值、资源绑定和性能基线。

**改动入口**为 [assets](../../../../src/assets.rs)、[材质加载](../../../../src/texture/source.rs)、[capture](../../../../src/capture.rs)、[metrics](../../../../src/metrics.rs)、[GPU 计时](../../../../src/render/timing.rs)。

1. 记录 `git rev-parse HEAD`、`git status --short`、CPU、GPU、驱动、后端、分辨率、FOV、线程数、VSync、画质和电源模式。用固定种子 42、999，固定上午、正午、日落和夜间的相机。每组冷、热各跑三次，保留每次原始结果。
2. 基线工作区的未跟踪资源在 `assets/assets/pbr/exports/`。程序先找可执行文件旁的 `assets`，再找工作目录 `assets` 下的 `pbr/*`。核对 `blocks.json`、`manifest.json`、贴图和实际绑定层。用显式资源包做对照，再决定是否调整本地资源布局或打包步骤。资源提供者和分发权限由维护者确认。避免将本机嵌套路径写进加载规则。
3. 增加可观察数据，包括有效包路径、已绑定方块面数、缺失面及回退原因。默认运行与显式指定相同资源时应有相同绑定。单独验证无资源、坏清单、缺图、覆盖顺序。
4. 保存原版 `natural` 与 `generation-lod` 对照。以同一精确地形的块查询与外露面集作为真值，记录种子、采样坐标及摘要算法。先冻结 512 高度的对照数据，后续重构继续使用。
5. 现有 CSV 按秒汇总。增加逐帧直方图或样本输出计算 P50/P95/P99。采集队列深度、最老任务延迟、丢弃原因、缓存命中率、上传字节、各级网格数、draw 数、CPU 驻留数据和 GPU 已分配字节。GPU 时间戳不可用时标记缺测，单独核对后处理是否计入总耗时。

## 当前可用命令

在仓库根目录的新 PowerShell 会话中执行。带窗口的 `play` 由执行者完成路线后退出。测试输出应包含实际运行用例数。

```powershell
git status --short
cargo test --locked
cargo test --release --locked generation_lod_benchmark -- --ignored --nocapture
cargo test --release --locked fixed_mesher_workload_benchmark -- --nocapture
cargo test --release --locked fixed_occlusion_workload_benchmark -- --nocapture
cargo test --release --locked classification_benchmark -- --ignored --nocapture
cargo build --release --locked
.\target\release\minecraft.exe help capture
.\target\release\minecraft.exe maps
.\target\release\minecraft.exe capture --map grass-parallax --time noon --resolution 1920x1080 --output captures/S0-default.png
```

若本地资源仍在基线嵌套目录，使用下列设置。其他环境将路径指向实际含两份清单的目录。每次运行使用独立的输出名。

```powershell
$env:MC_RESOURCE_PACK = (Resolve-Path 'assets/assets/pbr/exports').Path
$env:MC_VIEW_RADIUS = '16'
$env:MC_LOAD_RADIUS = '96'
$env:MC_STAGE = 'S0-natural-42'
.\target\release\minecraft.exe capture --map grass-parallax --time noon --resolution 1920x1080 --output captures/S0-pack.png
.\target\release\minecraft.exe capture --mode play --algorithm natural --seed 42 --camera 0,300,0,0,-15 --time sunset --wait 6 --resolution 1920x1080 --output captures/S0-natural.png
.\target\release\minecraft.exe capture --mode play --algorithm generation-lod --seed 42 --camera 0,300,0,0,-15 --time sunset --wait 6 --resolution 1920x1080 --output captures/S0-lod.png
.\target\release\minecraft.exe capture --mode play --algorithm generation-lod --seed 42 --camera 0,300,0,0,-15 --time sunset --wait 6 --resolution 1920x1080 --no-post --output captures/S0-lod-raw.png
.\target\release\minecraft.exe play --seed 42 --algorithm natural --metrics
$env:MC_STAGE = 'S0-lod-42'
.\target\release\minecraft.exe play --seed 42 --algorithm generation-lod --metrics
```

冷、热缓存实验另用新建的具名测试世界，每组用唯一名称。第一次 `play` 生成并写盘，第二次用相同参数重开。`bake` 的命中对照另建世界。匿名运行适合比较生成路径。`--detail`、`--distance` 当前属于 `bake`。`capture --wait 6` 只控制时间，固定时间图用于加载进度。S0 增加覆盖率记录，S5 增加收敛帧捕获与超时诊断后再做最终画质比较。

## S0 验收

提供两条算法的三轮记录、能证明实际加载的材质清单摘要、同机位原始与后处理图、近景真值样本。若环境缺少 GPU，继续 CPU 验证，GPU 项标为待测。基线失败附复现命令和错误信息。

本次执行记录见 [S0 基线记录](../results/s0-results.md)。

---

下一阶段 [S1](s1-coordinates.md)

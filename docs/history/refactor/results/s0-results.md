# S0 基线记录

**历史记录** · [历史索引](../../README.md) · [当前进度](../../../game/progress.md)

[路线图](../world-render-refactor.md) · [S0 任务](../stages/s0-baseline.md) · [验收协议](../../../game/acceptance.md)

执行日期：2026-12-14。代码基线：`4212989`（工作区在开始 S0 前无已跟踪改动）。

## 环境

| 项 | 值 |
|---|---|
| 系统 | Windows，PowerShell 7 会话从仓库根目录启动 |
| CPU | 12th Gen Intel(R) Core(TM) i5-12450H，12 逻辑核 |
| GPU | NVIDIA GeForce RTX 3050 Laptop GPU（独立显卡） |
| 驱动 / 后端 | NVIDIA 591.86 / Vulkan |
| 分辨率 | 1920×1080（离屏 capture 与 `play` 窗口实际配置一致） |
| FOV | 70.0°（垂直视野） |
| 线程 | Rayon 12 线程 |
| VSync | 开 |
| 画质 | `mode=TEXTURED`、`hiz=true`、`shadows=true`、PBO/视差与 PBR 表面光照开启、HDR 后处理开启、`detail=16`、`distance=96` |
| 电源模式 | 未取得跨平台查询接口，记为系统默认，未单独控制 |

## 本阶段实现的观察能力

- 材质加载日志与 `MaterialReport`：有效资源根目录、每个已加载/跳过的包、绑定面、回退面、无绑定面、解码失败面、纹理层数、尺寸、高度面与法线/AO 面。
- 指标 CSV 保留原有按秒列，追加 `frame_p50_ms`、`frame_p95_ms`、`frame_p99_ms`，以及 stream / 建网 / 上传 P95、上传字节、队列深度、最老任务等待时间、相机移动与半径变化丢弃数、缓存命中/未命中/命中率、部分聚簇与退休聚簇数、CPU 部分网格字节、GPU 聚簇缓冲与 GPU 资源估算 MiB。
- 新 CSV 在表头之前写入 `# key=value` 环境/配置元数据；GPU 时间戳不可用时仍写 `-1` 标记缺测。
- GPU 时间戳新增 `Post` span，后处理阶段计入 `gpu_total_ms`（旧版本只统计阴影、天空、主通道、Hi-Z、HUD，不含后处理）。
- 冻结 512 高度精确地形真值测试：`world::tests::frozen_terrain_truth_512_matches_baseline`，用 FNV-1a 64、方块名、固定采样坐标和固定外露面集合记录摘要，不依赖内部数字 ID 或压缩顶点格式。

## 冻结真值

采样区块：`(0,0)`、`(-1,2)`、`(5,-3)`、`(-22,7)`。方块查询局部坐标：`x,z ∈ {0,5,10,15}`，`y ∈ {0,16,31,63,127,255,383,511}`。外露面扫描每个采样区块的所有实心方块，按邻居 `is_opaque` 决定外露，摘要写入世界坐标、面序号和方块名。

| 种子 | 方块查询摘要 | 外露面摘要 |
|---:|---|---|
| 42 | `0xcf6de4f346131cc7` | `0x4c80364ccb80362c` |
| 999 | `0x0df7d1f0a4a05b26` | `0x8c08830d337ecdf3` |

## 材质资源核对

- 显式资源包使用 `MC_RESOURCE_PACK=assets\assets\pbr\exports`；本地默认发现路径为 `assets\pbr\exports`，两者 `blocks.json` 与 `manifest.json` 内容哈希一致。
  - `blocks.json` SHA-256：`3C31887A6F959F570B2FED090B6B18F5A9B750ABFDD2A47BF96B0A8B6C4B4920`
  - `manifest.json` SHA-256：`D3A1D6574496916BF84FDB32BEF72969FCF7492B1B48315D8C6E2F08F555668D`
- 实际绑定：`grass` 6 个面绑定到 6 个导出材质；`new_block` 未注册。总计 **6/36 面已绑定**，30 面无绑定回退，解码失败 0，纹理数组 **7 层（含回退层）× 16px**，高度面 6，法线/AO 面 0。
- 默认运行与显式指定同一资源包输出 PNG 字节一致：`captures/S0-default.png` 与 `captures/S0-pack.png` 的 SHA-256 均为 `80BE1588CEA48CDA7B4646B3271C1704E5AF55AEADAF508B5EC6CF8C012FC80A`。
- 测试覆盖：无资源、坏清单、缺颜色图解码失败回退、覆盖顺序、默认发现与显式包绑定一致。加载规则未加入本机 `assets/assets/...` 硬编码路径；仓库资源布局是否调整仍由维护者决定。

## 测试与基准

```powershell
cargo test --locked
cargo test --release --locked generation_lod_benchmark -- --ignored --nocapture
cargo test --release --locked fixed_mesher_workload_benchmark -- --nocapture
cargo test --release --locked fixed_occlusion_workload_benchmark -- --nocapture
cargo test --release --locked classification_benchmark -- --ignored --nocapture
cargo check --locked --features rerun
cargo build --release --locked
```

- `cargo test --locked`：113 passed，0 failed，3 ignored（release 基准用例）。
- `generation_lod_benchmark`：338 区块，精确生成 39.11 ms；步长 2 为 2.02 ms（19.3×，地面 MAE 0.30，最大 2，空岛 IoU 0.966）；步长 4 为 0.63 ms（62.1×，MAE 0.63，最大 6，IoU 0.941）；步长 8 为 0.27 ms（142.6×，MAE 1.29，最大 12，IoU 0.895）。
- `fixed_mesher_workload_benchmark`：中位 112.1 µs/build，几何计数 `(1109, 597, 0, 2388, 3582)`。
- `fixed_occlusion_workload_benchmark`：基线记账 0.000 µs/chunk，LOS 分类 0.20 µs/chunk；剔除 14/25 区块，9932/17452 三角形（56.9%）。
- `classification_benchmark`：4096 节，中位 0.503 ms，隐藏 2876。
- `cargo check --locked --features rerun` 通过。

## GPU 运行基线（约 8–9 秒窗口，每组合并三轮每秒样本）

原始 CSV 与日志：`metrics/S0/`（未入库，本地保留）。每组三轮，表内为每秒行的中位数汇总。

| 组 | 行数 | FPS | 帧 P50/P95/P99 ms | GPU 总 ms（后处理 ms） | 流式 P95 ms | 建网 P95 ms | 上传 P95 ms | 已载入区块 | 地形内存 MB | 缓存命中率 | GPU 估算 MB |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `natural` seed 42（匿名） | 24 | 164.5 | 6.08 / 6.66 / 7.28 | 1.10（0.29） | 0.64 | 0.45 | 0.20 | 1648 | 296.2 | 0 | 105.9 |
| `natural` seed 999（匿名） | 24 | 164.5 | 6.08 / 6.62 / 7.36 | 0.98（0.29） | 0.60 | 0.42 | 0.20 | 1666 | 296.4 | 0 | 101.8 |
| `generation-lod` seed 42（匿名） | 24 | 164.5 | 6.08 / 6.62 / 7.06 | 1.04（0.29） | 0.53 | 0.41 | 0.17 | 1636 | 294.6 | 0 | 105.3 |
| `generation-lod` seed 999（匿名） | 24 | 164.5 | 6.08 / 6.62 / 7.26 | 0.97（0.29） | 0.54 | 0.43 | 0.18 | 1680 | 294.9 | 0 | 101.1 |
| 冷缓存 `natural` seed 42（具名世界） | 21 | 139.8 | 6.42 / 13.81 / 20.41 | 0.77（0.29） | 10.57 | 0.45 | 0.26 | 922 | 233.3 | 0（未命中累计 4027） | 95.4 |
| 热缓存 `natural` seed 42（具名世界） | 21 | 164.5 | 6.08 / 6.70 / 7.33 | 0.99（0.29） | 0.61 | 0.43 | 0.25 | 1097 | 267.6 | 0.917 | 101.1 |
| 冷缓存 `generation-lod` seed 42（具名世界） | 21 | 138.6 | 6.07 / 13.10 / 15.27 | 0.78（0.29） | 9.70 | 0.47 | 0.26 | 934 | 235.3 | 0（未命中累计 4663） | 95.4 |
| 热缓存 `generation-lod` seed 42（具名世界） | 21 | 164.8 | 6.07 / 6.56 / 7.32 | 1.00（0.29） | 0.68 | 0.48 | 0.22 | 1101 | 268.5 | 0.956 | 101.1 |

说明：
- 冷缓存条目为删除 `worlds/<名字>/` 后首次打开具名世界；热缓存为同世界立即重开。冷缓存每轮命中数为 0，热缓存命中率 91.7%–95.6%。
- GPU 时间戳在本机可用；部分行 `gpu_hiz_ms` / `gpu_hud_ms` 为 `-1`（该 pass 本帧未测量或结果尚未回读），未按 0 计入平均。新增 `gpu_post_ms` 在本机为 0.29 ms 左右并已包含在 `gpu_total_ms`。
- `stream_p95_ms` 冷启动/首次队列阶段会接近帧预算上限（约 9.7–10.6 ms），热缓存与匿名持续运行阶段约 0.5–0.7 ms；后续 S4 需要处理该长尾。
- `oldest_task_ms` 在首次加载尚未清空队列时持续增长，反映队列整圈尚未完成；`queue_depth` 与旧 `pending` 列并存，便于对照旧脚本。

## 对照图

`captures/`（均未入库，本地保留）：
- 材质/光照：`S0-default.png`、`S0-pack.png`、`S0-post-check.png`
- 种子 42/999 自然地形：`S0-natural-{42,999}-{morning,noon,sunset,night}.png`（上午使用 `--time 162`）
- 种子 42/999 生成 LOD：`S0-lod-{42,999}.png`、`S0-lod-{42,999}-raw.png`（`--no-post`）
- capture 日志：`captures/S0-captures.log`

## 未验证 / 风险

- 未在无 GPU 环境运行窗口；GPU 时间戳不可用时的 `-1` 路径由指标单测覆盖，未在真实驱动缺测设备复测。
- 未对全部时间点的对比图做人工逐像素差异审阅；本阶段只冻结文件与哈希。
- `assets/pbr/` 与 `assets/assets/pbr/` 两处本地资源同时存在；本阶段不改动用户本地资源，仓库资源归属与发行打包仍需维护者确认。
- 指标 CSV 的 GPU 显存为估算值（按渲染器创建的纹理/缓冲大小累计），不是驱动全局分配统计。

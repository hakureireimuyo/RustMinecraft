# S5 四叉树远景与连续 LOD 记录

**历史记录** · [历史索引](../../README.md) · [当前进度](../../../status/progress.md)

[路线图](../world-render-refactor.md) · [S5 任务](../stages/s5-terrain-lod.md) · [S4 记录](s4-results.md)

执行日期：2026-12-14。相关提交：`fa4294d`、`c62a11b`、`432864f`、`c75b9ac`、`0a90303`、`5181308`、`946de6d`、`da3c212`、`049b68f`、`2deb885`。

## 实现范围

- **地貌瓦片摘要**（`src/world/terrain/tile.rs`）：
  - `TileKey` 支持 `L0..L7`，边长 `32 × 2^level`，采样间隔 `2^level`，负坐标父/子换算使用欧几里得取整。
  - 每块瓦片采样 `33×33` 共享边顶点，加 `32×32` 单元中心与边中点探针；同级相邻瓦片公共边使用同一世界整数坐标，高度严格一致。
  - 摘要包含最高面网格、按顶点保存的多层实体 `TileLayerGrid`（顶面/底面，最多 4 层）、高度/实体上下界、纵向实体带覆盖率、表面材质权重和误差探针结果。
  - 自然地形直接采样共享地貌函数（地面 + 空岛），固定场景读取场景列数据。
- **纯 LOD 选档**（`src/lod.rs`、`src/world/terrain/tile.rs`）：
  - 距离带、层级滞回、焦距、屏幕投影误差和 `Refine/Keep/Merge` 判定均为纯函数。
  - `select_visible_tiles` 从有界根瓦片集合出发，按 AABB 距离、误差和预算细化；仅在四个子摘要都就绪时替换父级，否则保留父级并记录缺失依赖。
  - `inner_radius_blocks` 跳过完全落在近景覆盖内的瓦片，避免重复生成/上传。
- **异步瓦片调度**（`src/world/terrain/tile/scheduler.rs`）：
  - `Async`/`Manual` 双后端，Rayon 后台计算，任务令牌 + 世界代次校验。
  - 父级兜底、按需细化、切换源/失效丢弃旧结果、在途与预留字节预算、背压统计。
  - `convergence_status` 提供期望/就绪/待办/在途、粗覆盖、目标覆盖、最大探针误差、缺失依赖、预算拒绝和未完成键列表。
- **帧边界几何与接缝**（`src/world/terrain/tile/mesh.rs`）：
  - 摘要高度网格转为压缩 `Vertex` 高度场网格；多层摘要生成顶层顶面、悬空层顶面和悬空层底面。
  - `enforce_2_to_1` 在粗邻片层差超过一级且子摘要就绪时拆分子片；`constrain_fine_edge_to_coarse` 将细侧 33 点边约束到粗侧 17 点线性插值。
  - 约束同时应用到各层顶面；生成帧内检查无父子重复、叶节点层差 ≤1。
- **渲染器与入口**（`src/render/tile.rs`、`frame.rs`、`app.rs`、`capture.rs`）：
  - 瓦片网格按摘要内容指纹增量缓存，仅新建/替换变化瓦片；上传计入 `upload_bytes/upload_ms`。
  - 远景瓦片参与主渲染与阴影渲染，视锥剔除；主通道跳过近景半径内瓦片。
  - `zfar` 和雾按远景半径扩展；默认覆盖半径至少 4096，可用 `MC_FAR_RADIUS` 覆盖（1024–32768）。
  - F3 增加 `FAR TILES`、`TILE CACHE/PENDING/ACTIVE/STALE`。
  - `capture --converge`：以 `--wait` 为超时等待瓦片收敛并输出报告；超时写图后返回错误。

## 验证

```powershell
cargo test --locked
cargo check --locked --features rerun
cargo run --release --locked -- capture --mode play --seed 42 --camera 0,2500,0,0,-55 --resolution 480x270 --converge --wait 20 --output <临时路径>
$env:MC_FAR_RADIUS='8192'; cargo run --release --locked -- capture --mode play --seed 42 --camera 0,2500,0,0,-55 --resolution 480x270 --converge --wait 30 --output <临时路径>
```

- `cargo test --locked`：**179 passed / 0 failed / 6 ignored**；`cargo check --locked --features rerun` 无警告。
- 测试覆盖：
  - 瓦片父子/负坐标、共享边高度一致、中心/边探针误差、固定场景摘要。
  - 层级距离带、滞回、投影误差阈值、预算/缺失摘要/缺失子级选择、近景半径排除。
  - 调度器父级兜底、旧源结果不发布、100 次视野跳变有界、收敛状态字段。
  - 全层级 `L1..L7` × 四方向 × 负坐标的 2∶1 接缝约束；部分悬空层只生成实际存在的顶/底面；叶集合无父子重复且相邻层差 ≤1。
  - `--converge` CLI 解析、默认关闭、非 capture 命令拒绝。
- release 无窗口 capture 记录（相机 `0,2500,0,0,-55`，480×270）：
  - 默认远景半径（至少 4096）：约 3 秒收敛，`desired=1884 ready=1884 pending=0 active=0 coarse=1.000 target=1.000 max_error_blocks=159 missing=0`，约 472 帧，`far_tiles≈440`。
  - `MC_FAR_RADIUS=8192`：约 18 秒收敛（含进程启动），`desired=2836 ready=2836 pending=0 active=0 coarse=1.000 target=1.000 max_error_blocks=159 missing=0`，714 帧，`far_tiles=469`。
- 性能修复记录：瓦片网格改为内容指纹增量缓存前，480×270/8 秒约 201 帧；修复后约 3505 帧；1280×720/6 秒约 2286 帧。

## 剩余风险与未完成项

- 远景网格目前只生成各层顶面与悬空层底面，尚未生成空岛周边竖直裙边/侧壁，侧面观察仍可能露出边缘；跨瓦片边界的侧壁也待补。
- 合成台阶、峡谷、天然拱门、洞口等真实地貌场景目前以通用多层摘要/网格单元测试覆盖，尚未做每个场景的截图轮廓误差对比。
- 未注入 GPU 上传失败；渲染器当前对上传失败没有回退路径。
- 近景仍由现有区块聚簇绘制，远景瓦片在其半径外接管；跨越近远边界的 L0 瓦片可能被渲染过滤，极小范围交接空隙需截图确认。
- 8192 只在固定高视角验证了收敛和绘制数量；低角度地平线、全部相邻档位、每级瓦片数/轮廓误差与 GPU 长尾仍需补充基准和诊断图。
- `MC_FAR_RADIUS` 尚未写入 `settings.json` 或菜单设置。

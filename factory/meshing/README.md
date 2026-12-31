# 近景建网工位

**独立工位** · [工厂导航](../../docs/tools/factory.md) · [组装原则](../../docs/design/factory.md) · [建网核心](../../crates/mesh/README.md) · [局部更新调研](../../docs/research/local-mesh-updates.md)

工位直接生成地形、体素段与编辑轨迹。下列命令从仓库根目录运行，只需 CPU。省略 `--out 路径` 时把 CSV 写到标准输出。

```bash
cargo test --locked -p mesh -p meshing
cargo run --release --locked -p meshing -- check
cargo run --release --locked -p meshing -- inspect surface --out metrics/meshing/surface.csv
cargo run --release --locked -p meshing -- inspect replay --out metrics/meshing/replay.csv
```

- `check` 同时执行两组对照，包括负坐标、世界边界、对角 AO、连续高度合批、失败回收与迟到任务。几何差异输出场景、段号、通道和首个不同的顶点。
- `surface` 在种子 42 和 999 上分别放拆。每行对应一种粒度和一个动作。比较 `dirty` 候选段、`changed` 实际变化段、快照次数与字节、快照/建网/打包微秒、顶点、索引、非空写入数及有效字节。八个地表点的写入字节会与[游戏离屏样本](../../docs/history/lod/local-mesh-updates.md)核对。
- `replay` 在超平坦地表 `flat`、种子 42 的 Y=520 上空 `seed42` 和原始列顶 `ground42` 重放相同动作。`positions` 按竖线分隔每个格子的 X Y Z，`block` 记录写入的方块编号。每帧最多完成四个任务，跨帧累积到整批发布。第 0 帧记录初始驻留，写入统计从编辑开始。

| 回放字段 | 读法 |
| --- | --- |
| `policy` | `cluster` 每批重建整簇，`local` 按连续高度替换，`idle` 在有覆盖的空闲帧开始整理，`ranges` 还要求范围数大于非空通道数 |
| `phase`、`revision`、`visible_revision` | 当前任务、最新编辑代次、已发布代次。整理成功沿用内容代次 |
| `published`、`delay_frames`、`discarded_tasks` | 发生切换、从最早待发布编辑到切换的模拟帧差、被新编辑作废的已建任务。只在内容发布行读延迟 |
| `draw_ranges`、`active_passes`、`covered` | 同一分配同通道可连续绘制的索引范围数、非空通道数、上次整簇发布以来覆盖过的段数 |
| `live_bytes`、`hidden_bytes`、`padding_bytes` | 发布表持有的对齐字节，其中已经失去索引引用的几何和对齐填充分别列出 |
| `retired_bytes`、`peak_bytes`、`capacity_bytes` | 等待回收的字节、整个回放截至本帧的同时占用峰值、当前页容量。顶点和索引池各自按最大空闲范围占总空闲量的补数记碎片率 |

工位的 `bytes` 来自真实建网与打包结果，范围占用由 CPU 分配器记录。逐帧时间只覆盖标出的计算环节，绘制范围未计相机剔除与透明排序。真实设备提交和像素对照另见[离屏验收与复现](../../docs/history/lod/meshing-replay.md#游戏离屏验收)。

## 输入与判据

`meshing` 与游戏使用同一份 [mesh](../../crates/mesh/src/lib.rs)。工位给出已就绪的地形和编辑格，独立决定任务预算、派发顺序、故障和整理时机。游戏以已发布的世界页和真实 GPU 做验收，正常游戏按[聚簇更新](../../docs/design/lod.md#核心机制)。

局部路径沿用[核心的失效、打包和单簇发布约定](../../crates/mesh/README.md#局部更新)。单点对照始终重建编辑页及其八邻页。连续回放以整簇直接建网为参照，独立分类通道，逐帧核对各段的有序三角形顶点、AO 和材质。发布前比上次成功版本，整理后仍比同一版本。故障对照另查过期写入、回退与末次引用。跨簇原子提交、卸载重入和 F4 冻结引用仍待验证。

## 代码入口

| 要改的东西 | 从这里开始 |
| --- | --- |
| 近景建网核心与世界适配器 | [mesh](../../crates/mesh/src/lib.rs)、[游戏世界](../../src/world/mesher.rs)、[离屏验收](../../src/render/cluster/local_update/overlay.rs) |
| 建网工位输入与采集 | [命令](src/main.rs)、[地形](src/scene.rs)、[测量](src/measure.rs)、[全高度参照](src/check.rs) |
| 连续编辑、整理与故障注入 | [帧回放](src/replay.rs)、[分配观测](src/arena.rs)、[失败对照](src/replay/faults.rs) |

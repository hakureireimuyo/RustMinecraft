# 局部光与射线的对照命令

[光照工位](../README.md) · [输入与判据](validation.md) · [共享核心](../../../crates/lighting-core/README.md)

下列命令从仓库根目录运行。

## 局部光四组对照

保持同一机位、时刻、灯和体素缓存，每次只选一行。三个局部光开关互斥，都不改变日光玻璃过滤和模型自发光。

| 三维帧参数 | 保留的局部计算 |
| --- | --- |
| 默认 | 筛灯、受光、实体与半砖遮挡、玻璃吸收和边框遮光 |
| `--without local-filter` | 筛灯、受光、原来的快速排除和逐格遮挡；玻璃不再削弱局部光 |
| `--without local-occlusion` | 筛灯、距离衰减、法线和受光累加；不查遮挡摘要，不走局部 DDA |
| `--without local` | 不计算局部受光，包括筛灯 |

按[中庭实机基线](../../../docs/history/lighting/atrium.md)复测（PowerShell）：

```powershell
cargo build --release --locked -p lighting
$exe = '.\target\release\lighting.exe'
$scene = @('--scene', 'atrium', '--width', '1920', '--height', '1080')
& $exe inspect @scene
& $exe bench @scene --samples 30
& $exe bench @scene --samples 30 --without local-filter
& $exe bench @scene --samples 30 --without local-occlusion
& $exe bench @scene --samples 30 --without local
foreach ($channel in 'candidates', 'dda', 'voxel-reads') {
    & $exe capture @scene --channel $channel
}
```

相邻两行 `bench` 的 `scene` 耗时差，依次估计局部玻璃处理、剩余遮挡路径、筛灯与受光累加的净影响。代码专化和执行并行度也可能改变，不能把差值当成单条指令或单次访存的耗时。把 `atrium` 换成 `walls` 可复测大量穿过玻璃的射线；`inspect` 接受相同的局部光开关。

- `inspect` 和三张热力图只看每像素最近的可见不透明面。`candidates` 是候选灯引用次数，`eligible` 是通过筛选的次数，其中 `dda` 实际进入局部遍历，`bypassed` 未进入。`voxel_reads` 是逻辑读格次数，不是不同字地址数或硬件缓存计数。
- `local dda` 按最终结果分为 `clear`（畅通）、`blocked`（完全阻断）、`filtered`（部分衰减）。`local reads/dda` 按单条射线读取格数分桶，不是几何距离。`0` 桶已经进入遍历但没读格，和 `bypassed` 不同。分类之和、各桶之和都应等于 `dda`。
- `sun_filtered` 是受日光过滤的像素数，不是局部射线数。日光的 `dda` 只计进入玻璃包围盒的射线。不同光照贡献的像素数可能重叠。
- `capture` / `view` 的 `--channel candidates`、`dda`、`voxel-reads` 使用固定色阶：黑色表示没有不透明面，深蓝为零，橙色分别表示每像素达到或超过 64、64、512 次。超出色阶只影响显示，不截断 `inspect` 统计。

## 局部掩码字四组对照

这组实验保留全部局部光计算，只改变[掩码字打包与复用](validation.md#局部掩码字的打包与复用)。在同一设备先核对，再计时。`--compare words` 只用于三维 `inspect` 和 `bench`，不能再指定 `--local-layout`、`--word-cache`、`--precheck`、`--path-tiles` 或关闭局部光环节。

| 组别 | 单独重放参数 | 每个 32 位字覆盖 | 何时读字 |
| --- | --- | --- | --- |
| A（默认） | `--local-layout linear --word-cache off` | 1×8×1 | 每次读格 |
| B | `--local-layout linear --word-cache on` | 1×8×1 | 每条射线首次读格或换字 |
| C | `--local-layout cube --word-cache off` | 2×2×2 | 每次读格 |
| D | `--local-layout cube --word-cache on` | 2×2×2 | 每条射线首次读格或换字 |

```powershell
cargo build --release --locked -p lighting
if ($LASTEXITCODE) { throw 'build failed' }
$exe = '.\target\release\lighting.exe'
& $exe check
if ($LASTEXITCODE) { throw 'check failed' }
foreach ($name in 'atrium', 'walls', 'cave') {
    $scene = @('--scene', $name, '--width', '1920', '--height', '1080', '--compare', 'words')
    & $exe inspect @scene
    if ($LASTEXITCODE) { throw "$name inspection failed" }
    & $exe bench @scene --samples 30
    if ($LASTEXITCODE) { throw "$name benchmark failed" }
}
```

- `inspect` 先列 A 组基线，再报告四组逻辑读字。`word_reads` 是着色器执行掩码加载的次数，`reused = voxel_reads − word_reads`，括号内为复用次数占读格次数的比例；没有读格时为 `n/a`。两者都不是硬件缓存计数。D 组可与同设备、同参数的[边长 2 路径探针](#沿路径统计空区)的 `tile_queries` 核对。
- `words A/B/C/D identical` 表示除读字外的逐像素计数和最终 RGBA8 均一致。出现偏差会报错并给出复现参数；可用 `lighting capture --scene atrium --local-layout cube --word-cache on --output captures/factory/atrium-D.png` 单独导出。`view` 也接受单组参数。
- `bench` 分别预热四组，以 ABCD、BCDA、CDAB、DABC 轮换顺序计时，每组每轮采集 `--samples` 帧。比较 A/B 和 C/D 判断复用成本，比较 A/C 和 B/D 判断布局差异。先看 `scene`，再核对 `total` 和尾部耗时。四组同时保留各自的渲染资源，显存紧张时可改用单组命令。
- `CPU build once` 对应首组，`local_pack` 是 `volumes+bins` 中分配并填充局部掩码缓冲的部分，各组各取一次，不是每帧更新成本。`--word-cache` 不改变 CPU 数据，与 `--refresh cached` 复用太阳阴影无关。[对照依据与软件验证](../../../docs/history/lighting/word-packing.md)。

## 静态遮挡缓存对照

三维 `inspect`、`bench`、`capture`、`view` 可传 `--visibility-cache off|on`。工厂默认 `off` 保留原始 DDA 参照，游戏增强模式自动启用。`on` 跳过[确定畅通或阻断的射线](validation.md#静态遮挡缓存)，不能同时用 `--compare words`、`--precheck audit` 或 `--path-tiles`。不影响 `--case` 的单射线实验。

```bash
cargo build --release --locked -p lighting
target/release/lighting check
for cache in off on; do
  target/release/lighting inspect --scene walls --visibility-cache "$cache"
  target/release/lighting capture --scene walls --visibility-cache "$cache" \
    --channel dda --output "captures/local-visibility/walls-dda-$cache.png"
  target/release/lighting bench --scene walls --width 1920 --height 1080 \
    --visibility-cache "$cache" --samples 30
done
```

将 `dda` 换成 `final` 核对最终图。`inspect` 的 `bypassed` 包含原有快速排除及缓存确定的畅通和阻断，`local dda` 只统计实际遍历。`static visibility` 列出缓冲净荷及计入 `volumes+bins` 的一次性构建耗时。用同一设备对照 `scene` 和 `total`，另测 `atrium`、`cave` 和 `courtyard`；读格减少比例不是帧率增幅。

## 三维遮挡预判

`lighting inspect --precheck audit` 只验证[三维占用摘要](validation.md#三维遮挡预判)，**不会跳过射线**。需要完整局部光，不与 `--without local`、`local-filter`、`local-occlusion` 或独立射线 `--case` 混用。普通 `inspect`、`capture`、`view` 和 `bench` 不构建预判摘要。

```powershell
cargo build --release --locked -p lighting
$exe = '.\target\release\lighting.exe'
& $exe check
foreach ($name in 'atrium', 'courtyard', 'walls', 'cave') {
    & $exe inspect --scene $name --width 1920 --height 1080 --precheck audit
}
```

- `precheck audit` 单列摘要的净荷、每条区域记录大小和 CPU 一次构建耗时，不计入 `volumes+bins`。
- `precheck vs dda` 中的 `clear`、`blocked`、`fallback` 分别表示可判畅通、可判阻断、无法确定，分母是原先实际进入局部 DDA 的射线，不含已被快速排除的 `bypassed`。空地可能没有 DDA，分母为零时显示 `n/a`。
- `mismatches` 必须为零。预判与原 DDA 透射率不符时命令失败，报告误判数及第一个出错像素的行优先序号（从零开始）。同一设备、同一参数下，加开关前后的原始计数应一致。
- `potential_voxel_reads_saved` 是判对的射线原本读取的格数；`tile_reads` 是为所有实际 DDA 做预判时查询的区域记录数，包含最终回退的射线。两种读取宽度不同，不能直接相减或当作显存流量。实测对照见[预判覆盖与查询代价](../../../docs/history/lighting/precheck.md)。

## 沿路径统计空区

`lighting inspect --path-tiles 2|4|8|all` 只观测[原始局部 DDA 读到的区域](validation.md#沿路径统计空区)，不跳步。`all` 在同一次命令里跑一帧基线和三个独立尺寸，不是多级串联；指定一个边长只测该尺寸。仅供三维 `inspect`，不能与 `--precheck`、`--case` 或局部光消融混用。

```powershell
cargo build --release --locked -p lighting
$exe = '.\target\release\lighting.exe'
& $exe check
foreach ($name in 'atrium', 'walls', 'cave', 'courtyard') {
    & $exe inspect --scene $name --width 1920 --height 1080 --path-tiles all
}
```

- `all` 行统计原始 DDA，包括 `zero_reads`；`1-8`、`9-16`、`17+` 按原始实际读格次数分组，不是几何距离。没有进入 DDA 的 `bypassed` 不在其中。分母为零时显示 `n/a`。
- `tile_queries` 是沿射线进入区域的次数，`empty_tiles` 是其中完全为空的次数。不同射线进入同一区域分别计数。`potential_voxel_reads_saved` 只统计这些空区内的原始读格，不是整条射线的读取总数。
- `queries/dda` 是每条射线平均查询次数，`saved/query` 是每次查询可能省掉的读格。`modeled_word_reads = voxel_reads − potential_voxel_reads_saved + tile_queries`，括号给出相对原读格数的变化。按一次查询和一次读格各取一个 32 位字估算，即使开启字复用也以逐格读取为参照，**不代表硬件访存或提速**。各尺寸单列位图净荷和构建时间。
- 同一像素的可见性、长度桶、读格总量与基线不符，或空区域内出现非空格时，命令报错并给出像素序号。结果示例见[沿线空区与查询成本](../../../docs/history/lighting/path-tiles.md)。

## 射线诊断

显式传 `--case` 才切换到微基准；`--case all` 跑全部，不和三维选项混用。`--scene walls` 是光栅化场景，`--case walls` 是单独的射线集。

```bash
cargo run --locked -p lighting -- inspect --case walls --ray 24
cargo run --release --locked -p lighting -- bench --case all --samples 15
```

`inspect` 对照三种布局：`distinct64/ray` 是每条射线涉及的不同 64 字节区段数的均值，`grouped32/ray` 是每组 32 条射线在每次读取时涉及的不同 32 字节区段数之和除以射线总数。[二者可能相反](../../../docs/history/lighting/layouts.md)。`--ray 0..4095` 配单个 `--case`，逐步输出格坐标、字节偏移、字内位移和结果。`bench` 轮换三种布局的测量顺序，仅计计算 pass（微秒），另列 CPU 样本打包耗时。

| 场景 | 保持与改变的条件 |
| --- | --- |
| `local-x`、`local-y`、`local-z` | 整组平行射线沿指定轴穿过一层玻璃，比较同长度不同方向 |
| `torches`、`walls` | 同一片接收面向 8×8 个灯心发射，每个采样点指定一盏灯；后者加入石头、上下半砖和玻璃 |
| `shuffled` | 只打乱 `walls` 的射线顺序，检验相邻线程共享地址的影响 |
| `sun-up`、`sun-slant` | 同一组分层玻璃；改变平行太阳光方向，保留玻璃包围盒裁切 |

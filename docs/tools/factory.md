# 工厂中的独立程序

**工具** · [文档导航](../README.md) · [组装工厂的开发原则](../dev/workflow.md#工厂组装的是模块和运行条件) · 相关：[项目架构](../architecture.md) · [自然基底](../design/nature.md) · [地形](../design/terrain.md)

`factory/` 只是目录。直接运行[固定场景工位](#固定场景工位)、[meshing](#近景建网工位)、[activity](#世界活动范围工位)、[lighting](#体素光照工位)、[collision](#连续碰撞工位) 或 [nature](#自然与环境工位)，不启动游戏，不打开世界存档。在仓库根目录用 `cargo run --locked -p lighting -- --help`；进入 `factory/lighting/` 后，直接用 `cargo run --locked -- --help`。其他程序同理。输出路径相对当前工作目录，下文命令均在仓库根目录运行。

`inspect` 输出文本，`capture` 导出 PNG，`view` 打开交互窗口。只有 `view` 需要桌面；光照还需要图形适配器。用程序自己的 `--help` 查看场景和选项。**运行光照或碰撞时，命令后不再写工位名**；PowerShell 的 `$scene` 也从 `--scene` 开始。模块边界见[工厂设计](../design/factory.md)。

## 固定场景工位

从仓库根目录运行。每行是独立的 CPU 程序。`check` 通过时打印判据摘要，失败时返回非零退出码。`inspect` 在核对过程中输出实测数据。[每个核心接收的输入与游戏接入点](../design/factory.md#固定场景工位)

| 问题 | 独立验收 | 查看固定样本 |
| --- | --- | --- |
| 相邻地表页会重复种植或覆盖存档吗 | `cargo run --locked -p vegetation -- check` | `cargo run --locked -p vegetation -- inspect field` |
| 移动时增删哪些页，何时保留父瓦片 | `cargo run --locked -p lod -- check` | `cargo run --locked -p lod -- inspect route` |
| 墙体开口、相机移动会怎样影响遮挡 | `cargo run --locked -p visibility -- check` | `cargo run --locked -p visibility -- inspect wall` |
| 帧率会影响滑翔吗，半砖能否迈上去 | `cargo run --locked -p movement -- check` | `cargo run --locked -p movement -- inspect course` |
| 射线选中哪个格子，动作作用于哪个实例 | `cargo run --locked -p interaction -- check` | `cargo run --locked -p interaction -- inspect objects` |

- `field` 按页输出候选数和实落数。场景含裸岩与占用格，另查道路、水面、岩石遮罩。
- `route` 输出预生成页数、前后中心、页数、距离与实际步长，再输出各阶段的叶数、缺子和预算拒绝次数。
- `wall` 按包围盒输出视锥相交、是否隐藏及两次位移后的复用结果。深度由工位构造，真实回读用 `cargo test --locked -p minecraft gpu_depth_capture_returns_visibility_without_a_window -- --ignored` 验收。
- `course` 输出两种帧率下的位置和速度、着地与迈步的脚底坐标，以及入水、上浮和下潜高度。
- `objects` 输出命中格、对象根、法线、局部高度，以及火把动作前后的光源位置与强度。

单独运行一个模块的工位与核心测试，例如 `cargo test --locked -p movement -p movement-core`。用 `cargo tree --locked --workspace -i movement-core` 检查游戏和工位指向的源码。

## 近景建网工位

[独立工位](../design/factory.md#近景建网工位)直接生成地形、体素段与编辑轨迹。下列命令只需 CPU。省略 `--out 路径` 时把 CSV 写到标准输出。

```bash
cargo test --locked -p mesh -p meshing
cargo run --release --locked -p meshing -- check
cargo run --release --locked -p meshing -- inspect surface --out metrics/meshing/surface.csv
cargo run --release --locked -p meshing -- inspect replay --out metrics/meshing/replay.csv
```

- `check` 同时执行两组对照，包括负坐标、世界边界、对角 AO、连续高度合批、失败回收与迟到任务。几何差异输出场景、段号、通道和首个不同的顶点。
- `surface` 在种子 42 和 999 上分别放拆。每行对应一种粒度和一个动作。比较 `dirty` 候选段、`changed` 实际变化段、快照次数与字节、快照/建网/打包微秒、顶点、索引、非空写入数及有效字节。八个地表点的写入字节会与[游戏离屏样本](../history/lod/local-mesh-updates.md)核对。
- `replay` 在超平坦地表 `flat`、种子 42 的 Y=520 上空 `seed42` 和原始列顶 `ground42` 重放相同动作。`positions` 按竖线分隔每个格子的 X Y Z，`block` 记录写入的方块编号。每帧最多完成四个任务，跨帧累积到整批发布。第 0 帧记录初始驻留，写入统计从编辑开始。

| 回放字段 | 读法 |
| --- | --- |
| `policy` | `cluster` 每批重建整簇，`local` 按连续高度替换，`idle` 在有覆盖的空闲帧开始整理，`ranges` 还要求范围数大于非空通道数 |
| `phase`、`revision`、`visible_revision` | 当前任务、最新编辑代次、已发布代次。整理成功沿用内容代次 |
| `published`、`delay_frames`、`discarded_tasks` | 发生切换、从最早待发布编辑到切换的模拟帧差、被新编辑作废的已建任务。只在内容发布行读延迟 |
| `draw_ranges`、`active_passes`、`covered` | 同一分配同通道可连续绘制的索引范围数、非空通道数、上次整簇发布以来覆盖过的段数 |
| `live_bytes`、`hidden_bytes`、`padding_bytes` | 发布表持有的对齐字节，其中已经失去索引引用的几何和对齐填充分别列出 |
| `retired_bytes`、`peak_bytes`、`capacity_bytes` | 等待回收的字节、整个回放截至本帧的同时占用峰值、当前页容量。顶点和索引池各自按最大空闲范围占总空闲量的补数记碎片率 |

工位的 `bytes` 来自真实建网与打包结果，范围占用由 CPU 分配器记录。逐帧时间只覆盖标出的计算环节，绘制范围未计相机剔除与透明排序。真实设备提交和像素对照另见[离屏验收与复现](../history/lod/meshing-replay.md#游戏离屏验收)。

## 世界活动范围工位

用三台同初态的熔炉观察[早期范围选择器](../design/factory.md#世界活动范围工位)。先看完整页请求 `full_requests`，再看有更新资格的区块 `selected`，最后看本步真正推进的根 `advanced_roots`。三个数量不必相等。

```bash
cargo run --locked -p activity -- check
cargo run --locked -p activity -- inspect --case trip --step 1070
cargo run --locked -p activity -- inspect --player 0,0 --full-radius 8 --radius 4 --pin off
cargo run --locked -p activity -- capture --case range --step 1100
cargo run --locked -p activity -- capture --case trip --step 1070
cargo run --locked -p activity -- view --case trip
```

`check` 核对两组固定输入的整个区块集合和每步炉内状态，首次偏差即报告步号、区块或炉子、条件和双方结果。`--step` 取 1000..1200，1000 是初态，`view` 默认从这里暂停，`inspect` 和 `capture` 默认取 1100。PNG 默认写入 `captures/factory/activity/<场景>-<步号>.png`，可用 `--output` 改路径。窗口与截图可用 `--width`、`--height` 改尺寸，默认 1120×680。

| 场景 | 对照与判据 |
| --- | --- |
| `range`（默认） | A 在玩家脚下，B 在远处被额外指定，C 只请求完整页。默认 A、B 第 1100 步各首次产出一块玻璃，C 的计时与三槽不动。 |
| `trip`（固定输入） | 第 1021 步玩家到 B，重叠只推一次。第 1041 步到 C 并撤销 B，第 1061 步重新指定 B 但缺页，第 1081 步 B 就绪。B 从累计 40 步继续，不补算；B、C 第 1140 步首次产出。 |

- **读图**：每格一个区块，向右为 +X，向下为 +Z。黄框是玩家，B 下划线表示指定。绿格为选中且就绪，蓝格仅有完整数据，橙格等待页，暗格无请求。右侧 `STEP` 表示本步推进，`HOLD` 表示未推进；下方三条轨迹的绿色表示实际推进，橙色表示等待。
- **回放**：`Tab` 切换场景，`Space` 播放或暂停，左右键或滚轮单步，`Shift` 加左右键跳 20 步，`Home` / `End` 到首尾，`P` 打印重放参数，`R` 回到默认初态，`Esc` 退出。
- **只改 `range`**：`--player X,Z`（各轴 -8..8，`WASD`），`--full-radius` 与 `--radius`（0..10 个区块，分别用 `-` / `+` 与 `[` / `]`），`--pin on|off`（`B`），`--ready on|off`（`M`）。调参从初态重算并停在原步号，不是给历史插入事件。

熔炉只是计步参照。完整页请求与就绪时刻由工位给出；这不是自动登记、休眠唤醒、真实缺页恢复或[游戏重开](../dev/simulation-validation.md)的验收。

## 体素光照工位

默认研究一个完整的离屏光照帧。先用 `view` 看最终画面，用 `capture` 保存[同机位对照](#光影表现对照)。实现并确认目标效果后，再用 `inspect` 和 `bench` 分析这套实现。工厂和游戏[共享光照核心](../design/factory.md#共享核心与独立验收)，但渲染环境不同，工位测试不能代替游戏回归。

```bash
cargo run --locked -p lighting -- check
cargo run --locked -p lighting -- view --scene atrium
cargo run --locked -p lighting -- capture --scene atrium --channel transmission
cargo run --locked -p lighting -- inspect --scene courtyard --width 1920 --height 1080
cargo run --locked -p lighting -- inspect --scene walls --width 1920 --height 1080
cargo run --release --locked -p lighting -- bench --scene atrium --width 1920 --height 1080 --samples 15
cargo run --release --locked -p lighting -- bench --scene atrium --width 1920 --height 1080 --samples 15 --local-layout brick --sun-layout linear
```

| `--scene` | 固定输入与问题 |
| --- | --- |
| `atrium`（默认） | 白天多层中庭，楼廊、半砖阶梯、不同高度的模型灯、立柱与彩色天窗；阴影、透射和局部光如何共同作用？ |
| `courtyard` / `walls` | 午夜同机位、同一片 64 支火把，后者加石墙和红玻璃；同高度快速排除省掉了多少遍历？ |
| `cave` | 固定种子与页坐标的真实地形切片，在暴露岩面布置萤石；验证不规则地形、多高度遮挡及负坐标 |

- `--width`、`--height`：默认 640×360，单边 16..4096 像素。`--time`：当天秒数 0..86400，默认按场景设置。`--local-layout` 和 `--sun-layout` 分别选 `linear`、`brick`、`morton`，默认均为 `linear`。仅局部光还可选 `cube`，或用 `--word-cache on` [复用同一条射线内的掩码字](#局部掩码字四组对照)。改变参数只影响本次实验。
- `--without` 可重复。可在下表的局部光模式之外关闭 `shadow`（太阳深度）、`sun-filter`（日光玻璃过滤）或 `post`（保留 HDR 到显示图的直通输出，`inspect` 不执行后处理）。
- `capture` / `view` 可用 `--look` 选择下方四档。共同通道为 `final`、`ambient`、`direct`（含夜间月光）、`local`、`shadow`（可见度）。分量图直通输出。默认写 `captures/factory/lighting-场景-通道.png`，非默认档位在场景后附加档名。用 `--output` 区分时刻和其他参数。
- `view` 的 `1`–`4` 切换档位，`Tab` / `Shift+Tab` 换场景并采用其默认时刻，`[` / `]` 换通道，左右键进退一小时（按住 `Shift` 为一分钟），`L` / `S` / `O` 切换局部光、阴影和后处理，`P` 打印截图命令，`Esc` 退出。项目原有受光还支持 `V` 轮换局部光模式、`G` 切换日光玻璃过滤。只在参数改变时重新渲染，窗口缩放只影响显示。
- `bench`：要求 `TIMESTAMP_QUERY`。`--refresh cached`（默认）预热后复用静态阴影，`every` 每帧重绘，夜间或关闭时标 `off`。使用无探针的正常绘制，分别报告阴影、场景、后处理和首尾总跨度（毫秒，含阶段间间隔）；不含上传、回读和 CPU 构建。`--samples 1..100` 为每轮采样数，默认 15，取各轮对应分位数的中位数。单组跑三轮，`--compare words` 跑四轮。短跑只验证计时链路，软件 Vulkan 不用于判断显卡收益。
- `lighting check` 核对[原包数值样本与四档切换](../design/factory.md#光影包的固定场景移植)、手算与逐射线结果、四场景的掩码字对照、预判及沿路径统计与原始 DDA、[静态遮挡缓存的遍历计数与像素](#静态遮挡缓存对照)、中庭和带墙灯阵的四组局部光计数、中庭三组局部光／日光布局组合的最终像素。无适配器时 `cargo test --locked -p lighting` 只验证 CPU 部分。

### 远山投影对照

[固定山脊和地面](../design/lighting.md#远山投影工位)使用独立的 `mountain` 命令。两条命令都打印数据，`capture` 还会写出九宫格 PNG，支持 `--output 路径`。用 `lighting check` 自动核对接缝、父子换档、转身、故障注入与整分钟对照。

```bash
cargo run --locked -p lighting -- inspect mountain
cargo run --locked -p lighting -- capture mountain
```

默认文件为 `captures/factory/lighting-mountain.png`。各格均为同一地面的俯视图，向右为 +X，向下为 +Z，每像素一格。深蓝表示阴影，浅黄表示日照。

- **上排**从左到右依次是缺邻居、邻居已到但尚未重建接缝、接缝已补齐。观察中央影带和上下两翼。
- **中排**为四个子瓦片接管、使用补齐的父级原地转身、转身时故意让相机视锥剔除投影物。转回和仅三个子瓦片就绪的结果看文本。
- **下排**前两幅只推进一个视觉时钟步长。右图在第二个时刻撤去邻居，红色标出相对中图丢失的阴影。

`camera` 是相机视锥内的瓦片数，`draws` 是各级太阳深度绘制次数之和，`wall` 是山脊东侧接缝处朝 +X 的侧壁面积。`shadow` 统计可见度小于 0.5 的格数，`lost` 和 `gained` 分别统计跨过阈值的丢影和增影，`changed` 和 `max_delta` 比较原始浮点值。前两排以补齐的父级为基线，下排分别对照前一分钟和同一时刻的完整接缝。[实测数据](../history/lighting/mountain.md)

### 独立投影对照

```bash
cargo run --release --locked -p lighting -- inspect mountain --compare proxy
cargo run --release --locked -p lighting -- capture mountain --compare proxy
cargo run --release --locked -p lighting -- check
```

[`--compare proxy`](../design/lighting.md#独立太阳投影网格)先打印远山基线，再用同一批受影点检查独立投影。`capture` 默认输出 `captures/factory/lighting-mountain-proxy.png`，可指定 `--output 路径`。红色标出相对参照丢失的阴影，青色标出额外遮挡。

- **上排**依次为缺邻居的旧网格、单独驻留的山体投影、补齐接缝的 L4 参照。
- **中排**依次为贯通山洞的逐列参照、保留全部实体段的投影、只保留最高顶面并填满下方的反例。
- **下排**以完整 L3 为参照，左图继续使用 L4，中图切换到四个独立 L3，右图为 L3 参照。

文本中 `rebuild` 和 `upload` 给出本次新建的瓦片数和位置缓冲字节。`triangles` 和 `bytes` 统计当前集合的三角形与位置缓冲总量，每块只计一次。独立投影的 `wall` 包含实体在边界处的完整截面。`proxy CPU` 从已备好的列开始计时，报告单块建网微秒数的 P50、P95。时间范围包括顶点展开和包围盒计算。地形采样、GPU 上传与绘制都在计时范围外。

`natural` 记录固定种子、原点、步长与多段列数。比较同一分辨率的整片和四块，`dy=0` 是原高度，另一组把整片沿 Y 平移到影边穿过受影面的高度。`check` 跳过计时，逐格核对与同档参照的明暗，检查重建范围、转身、卸载重载、时刻、山洞反例和自然地形分块。[测量条件和开销](../history/lighting/shadow-proxy.md)

### 光影表现对照

用 `cargo run --release --locked -p lighting -- view --scene atrium --time 14400 --width 960 --height 540` 打开固定机位。窗口数字键对应下表，终端显示档名和重放参数。移植自 [Mellow 3.5.1](../research/mellow.md) 的算法随工位编译，运行只需本项目和可用的图形适配器。

| 按键 | `--look` | 表面受光与天空 | HDR 画面如何显示 |
| --- | --- | --- | --- |
| `1` | `native`（默认） | 项目点光、级联阴影、玻璃透射 | 项目后处理 |
| `2` | `lightmap` | 移植光照图、静态阴影、角点 AO | 项目后处理 |
| `3` | `display` | 项目点光、级联阴影、玻璃透射 | 移植泛光、曝光和调色 |
| `4` | `reference` | 移植光照图、静态阴影、角点 AO | 移植泛光、曝光和调色 |

先看 `1 ↔ 3` 的显示差异，再看 `1 ↔ 2` 的受光差异，最后看 `4` 的组合。白天看天窗和楼梯，日落前看侧墙和楼廊，午夜看灯下和灯间。反馈只需给出时刻、档位和位置，例如「午夜保留 1 的火把，墙角喜欢 4」。洞穴和墙阵用来复核。场景采用方块底色，游戏真实材质要单独验收。

- `1`、`3` 另有 `transmission`（太阳透射率）、`emission`（自发光）与射线热力图。`inspect` 和 `bench` 只测项目原有路径。
- `2`、`4` 另有 `sky-level`（天空光级）、`block-level`（方块光级）、`ao`（角点遮蔽系数）。仅可关闭 `local`、`shadow`（静态直射遮挡）和 `post`。这两档按顶点光级取光，布局、射线缓存和玻璃过滤选项会报错。切换到另一档时按名称保留共同通道，缺少该通道时回到 `final`。进入光照图档会复位原有受光专用的过滤开关。

一次导出五组同机位对照。可更换 `$out` 保留不同版本。

```powershell
cargo build --release --locked -p lighting
if ($LASTEXITCODE) { throw 'build failed' }
$exe = '.\target\release\lighting.exe'
$size = @('--width', '960', '--height', '540')
$out = "captures/factory/lighting-$(git rev-parse --short HEAD)/comparison"
foreach ($name in 'atrium', 'cave', 'walls') {
    $times = switch ($name) {
        'atrium' { 14400, 41400, 64800 }
        'cave'   { 14400 }
        'walls'  { 64800 }
    }
    foreach ($t in $times) {
        foreach ($look in 'native', 'lightmap', 'display', 'reference') {
            & $exe capture @size --scene $name --time $t --look $look --output "$out/$name-$t-$look.png"
            if ($LASTEXITCODE) { throw "$name $t $look failed" }
        }
    }
}
```

找出想改变的区域后，固定同一场景和时刻，按需导出分量。以下接着使用上面的变量，以白天中庭为例。比较未提交的不同版本时手动区分 `$out`，不要覆盖原图。

```powershell
$scene = @('--scene', 'atrium', '--time', '14400')
foreach ($look in 'native', 'reference') {
    $channels = @('ambient', 'direct', 'local', 'shadow')
    if ($look -eq 'native') { $channels += 'transmission', 'emission' }
    else { $channels += 'sky-level', 'block-level', 'ao' }
    foreach ($channel in $channels) {
        & $exe capture @size @scene --look $look --channel $channel --output "$out/atrium-14400-$look-$channel.png"
        if ($LASTEXITCODE) { throw "$look $channel failed" }
    }
}
& $exe capture @size @scene --without post --output "$out/atrium-14400-no-post.png"
```

- 先比较 `final` 和 `no-post`，区分后处理与场景受光。直通图也要写入显示用 PNG，过亮处会截断，不是 HDR 测量值，不能直接把各分量 PNG 相加还原最终图。
- 检查背光与补光看 `ambient`；检查日照和材质高光看 `direct`，再用 `shadow`、`transmission` 区分太阳遮挡和日光玻璃透射；灯照到的表面看 `local`，发光物体本身看 `emission`。`shadow` 不是火把的阴影图。
- 每次只改一个环节，对照前后的 `final`，在 `walls` 和 `cave` 复核。开发者认可的版本才是后续优化参照。截图目录不入库，另行保留认可的 PNG、对应提交和参数；移动稳定性和实际材质仍需在游戏中判断。

### 局部光四组对照

保持同一机位、时刻、灯和体素缓存，每次只选一行。三个局部光开关互斥，都不改变日光玻璃过滤和模型自发光。

| 三维帧参数 | 保留的局部计算 |
| --- | --- |
| 默认 | 筛灯、受光、实体与半砖遮挡、玻璃吸收和边框遮光 |
| `--without local-filter` | 筛灯、受光、原来的快速排除和逐格遮挡；玻璃不再削弱局部光 |
| `--without local-occlusion` | 筛灯、距离衰减、法线和受光累加；不查遮挡摘要，不走局部 DDA |
| `--without local` | 不计算局部受光，包括筛灯 |

按[中庭实机基线](../history/lighting/atrium.md)复测（PowerShell）：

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

### 局部掩码字四组对照

这组实验保留全部局部光计算，只改变[掩码字打包与复用](../design/factory.md#局部掩码字的打包与复用)。在同一设备先核对，再计时。`--compare words` 只用于三维 `inspect` 和 `bench`，不能再指定 `--local-layout`、`--word-cache`、`--precheck`、`--path-tiles` 或关闭局部光环节。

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
- `CPU build once` 对应首组，`local_pack` 是 `volumes+bins` 中分配并填充局部掩码缓冲的部分，各组各取一次，不是每帧更新成本。`--word-cache` 不改变 CPU 数据，与 `--refresh cached` 复用太阳阴影无关。[对照依据与软件验证](../history/lighting/word-packing.md)。

### 静态遮挡缓存对照

三维 `inspect`、`bench`、`capture`、`view` 可传 `--visibility-cache off|on`。工厂默认 `off` 保留原始 DDA 参照，游戏增强模式自动启用。`on` 跳过[确定畅通或阻断的射线](../design/factory.md#静态遮挡缓存)，不能同时用 `--compare words`、`--precheck audit` 或 `--path-tiles`。不影响 `--case` 的单射线实验。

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

### 三维遮挡预判

`lighting inspect --precheck audit` 只验证[三维占用摘要](../design/factory.md#三维遮挡预判)，**不会跳过射线**。需要完整局部光，不与 `--without local`、`local-filter`、`local-occlusion` 或独立射线 `--case` 混用。普通 `inspect`、`capture`、`view` 和 `bench` 不构建预判摘要。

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
- `potential_voxel_reads_saved` 是判对的射线原本读取的格数；`tile_reads` 是为所有实际 DDA 做预判时查询的区域记录数，包含最终回退的射线。两种读取宽度不同，不能直接相减或当作显存流量。实测对照见[预判覆盖与查询代价](../history/lighting/precheck.md)。

### 沿路径统计空区

`lighting inspect --path-tiles 2|4|8|all` 只观测[原始局部 DDA 读到的区域](../design/factory.md#沿路径统计空区)，不跳步。`all` 在同一次命令里跑一帧基线和三个独立尺寸，不是多级串联；指定一个边长只测该尺寸。仅供三维 `inspect`，不能与 `--precheck`、`--case` 或局部光消融混用。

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
- 同一像素的可见性、长度桶、读格总量与基线不符，或空区域内出现非空格时，命令报错并给出像素序号。结果示例见[沿线空区与查询成本](../history/lighting/path-tiles.md)。

### 射线诊断

显式传 `--case` 才切换到微基准；`--case all` 跑全部，不和三维选项混用。`--scene walls` 是光栅化场景，`--case walls` 是单独的射线集。

```bash
cargo run --locked -p lighting -- inspect --case walls --ray 24
cargo run --release --locked -p lighting -- bench --case all --samples 15
```

`inspect` 对照三种布局：`distinct64/ray` 是每条射线涉及的不同 64 字节区段数的均值，`grouped32/ray` 是每组 32 条射线在每次读取时涉及的不同 32 字节区段数之和除以射线总数。[二者可能相反](../history/lighting/layouts.md)。`--ray 0..4095` 配单个 `--case`，逐步输出格坐标、字节偏移、字内位移和结果。`bench` 轮换三种布局的测量顺序，仅计计算 pass（微秒），另列 CPU 样本打包耗时。

| 场景 | 保持与改变的条件 |
| --- | --- |
| `local-x`、`local-y`、`local-z` | 整组平行射线沿指定轴穿过一层玻璃，比较同长度不同方向 |
| `torches`、`walls` | 同一片接收面向 8×8 个灯心发射，每个采样点指定一盏灯；后者加入石头、上下半砖和玻璃 |
| `shuffled` | 只打乱 `walls` 的射线顺序，检验相邻线程共享地址的影响 |
| `sun-up`、`sun-slant` | 同一组分层玻璃；改变平行太阳光方向，保留玻璃包围盒裁切 |

### 验证共享光照核心

算法与配套着色器只改 [lighting-core](../../crates/lighting-core/src/lib.rs)，无需复制文件。第一条命令应列出 `lighting` 和 `minecraft` 两个使用者。前两条命令不需要 GPU。

```bash
cargo tree --locked --workspace -i lighting-core
cargo test --locked -p lighting-core -p voxel -p lighting
cargo run --locked -p lighting -- check
```

接口变化时检查两端的资源绑定和调用入口，再运行 `cargo test --workspace --locked` 和[游戏光影验收](../design/lighting.md#验证)。

## 连续碰撞工位

```bash
cargo run --locked -p collision -- check
cargo run --locked -p collision -- view --case voxel
cargo run --locked -p collision -- view --case upper --step 31
cargo run --locked -p collision -- inspect --case ccd --step 2
cargo run --locked -p collision -- capture --case upper --step 31 --camera -28,20,4.2,-0.25,0,0
cargo run --locked -p collision -- view --case wall
cargo run --locked -p collision -- inspect --case wall --at 0.25
cargo run --locked -p collision -- capture --case graze --at 0.5 --output captures/factory/graze.png
```

`collision check` 无窗口运行几何和动力学两组固定对照，不接受参数覆盖。必检项首次不符就报错退出。`CONTROL` 是故意关掉连续碰撞的负对照；`LIMIT` 指必检项之外的精度目标未达标，**不会令退出码非零**。高速球未穿墙不代表球面没有短暂穿入，见[高速撞墙对照](../history/collision/rigid-ccd.md)。

### 三维刚体回放

`view`、`inspect`、`capture` 用相同的 `--case` 和整数 `--step`。第 0 步是初态（默认），随后每步 1/60 秒。每个场景加载时生成一段有限记录，窗口初始暂停。`inspect` 打印当前步的质心、物体原点、速度、角速度、四元数（x、y、z、w）、自转角动量和各接触冲量。`capture` 默认输出 `captures/factory/rigid/<场景>-<步号>.png`。

| `--case` | 步号 | 看什么 |
| --- | --- | --- |
| `center`、`upper`、`lower` | 0..60 | 球正中、偏上、偏下撞自由箱。用同一机位对比第 30、31、60 步的冲量和旋转 |
| `spin` | 0..60 | 非主轴自由旋转；角速度会变，检查世界系角动量和动能漂移 |
| `drop`、`bounce` | 0..180 | 只改恢复系数，比较落地与反弹 |
| `ice`、`slide` | 0..120 | 只改摩擦系数，比较滑行距离和末速度 |
| `tumble` | 0..240 | 倾斜箱体从静止落下，触地后翻倒、侧躺和落稳 |
| `arch`、`leg` | 0..60 | 同一三部件拱架居中跨过石块，或横移一格让负 Z 支腿撞上石块 |
| `ccd`、`discrete` | 0..60、0..2 | 高速球撞一格厚石墙，先比较第 1、2 步，再看开启 CCD 后的恢复 |
| `voxel`、`voxel-open`、`voxel-missing` | 0..120、0..120、0..59 | [同一路径](#体素世界对照)遇到石墙、开口或缺段 |
| `voxel-slab`、`voxel-upper` | 0..120 | 同一格的下半砖与上半砖；比较穿过与反弹 |

白点是质心，红绿蓝短轴随局部坐标系旋转。青色 `V` 是线速度，粉色 `L` 是自转角动量，箭头长度有上限；`W` 是角速度。橙点和箭头显示本步有效法向冲量的位置与方向，**指向受力一方的推力方向**，长度不表示大小。侧栏 `JN` 为各法向冲量大小之和，展开第一个接触；完整列表用 `inspect`。时间线橙色标记有冲量的步，可能是持续支撑，不一定是新撞击。`first_impulse` 是首次冲量步，不是精确接触时刻。

- `Space` 播放或暂停，`Shift+Space` 倒放。`←` / `→` 暂停并翻一帧，`↓` / `↑` 在 1、1/2、1/4、1/8 倍速间切换。`H` 跳到首次冲量，没冲量时保持原位。
- 左键拖动或 `IJKL` 环绕，滚轮缩放，`WASD` 水平移动，`Q` / `E` 降低 / 升高。`F` 把环绕中心对准当前第一个接触，没有接触时对准最后一个动态刚体的质心。
- `Tab` / `Shift+Tab` 切换刚体预设，`R` 回到当前预设的初态、原速和默认机位，`Esc` 退出。`P` 打印可复用的 `inspect` 命令，改成 `view` 或 `capture` 即可复现该步和机位。
- `--camera yaw,pitch,span,x,y,z` 依次是环绕方位角（±180°）、仰角（±85°）、正交视口短边跨度（0.5..64 格）、目标点（各分量 ±128 格）。跨机器对比截图时也固定 `--width`、`--height`，默认 1120×680。

### 体素世界对照

运行 `cargo run --locked -p collision -- view --case voxel`，按 `Space` 播放，`H` 定位首次冲量，`←` / `→` 对照前后一步。按 `Tab` 依次切换为开口、缺段、下半砖、上半砖；换场景后再按 `Space`。五组使用相同的球、初速度与机位，场景是[工位手工装配的体素段](../design/collision.md#局部体素场景)，不需要游戏存档。

```bash
cargo run --locked -p collision -- inspect --case voxel --step 61
cargo run --locked -p collision -- capture --case voxel --step 61 --camera -28,26,8.5,0,16.5,0.5
cargo run --locked -p collision -- capture --case voxel-open --step 110 --camera -28,26,8.5,0,16.5,0.5
cargo run --locked -p collision -- capture --case voxel-missing --step 59 --camera -28,26,8.5,0,16.5,0.5
```

右侧 `SIDE VIEW` 只画球所在的 Z 行，不受前排方块遮挡。蓝线和橙线分别画出记录中的去程与回程。命中后对应碰撞框变橙，`inspect` 在冲量步指出格、状态和部件序号。`PEAK DEPTH` 是球面越过墙面最深的距离，标 `LIMIT` 表示未达到精度目标。

红线框标出路径需要的首个未知格，不是碰撞框。缺段组在第 59 步结束，`NOT READY` / `WAIT 60` 表示第 60 步所需的段不齐；不会把球速度改成零。`--step 60` 在这个预设中会报超出记录范围。

### 单箱几何扫掠

`wall`（默认石墙）、`empty`（移除石墙）、`overlap`（起点穿入）、`graze`（贴顶擦过）、`gap`（贴顶再升 1/16 格）和 `slab`（从下半砖上方经过）保留独立的几何查询。`inspect` 显示实际输入、重放命令、端点关系、首次接触及法线、[参照区间与比较结果](../design/factory.md#碰撞工位的第二把尺)。下列参数只用于扫掠，不与刚体的 `--step`、`--camera` 混用。

**试一次反向运动：** `cargo run --locked -p collision -- inspect --start 2,8.5,0.5 --delta -3,0,0 --side 0.5 --at 0.25`。`--start` 是中心，`--delta` 是全程非零位移（各分量不超过 ±1024 格），`--side` 是边长（1/16 至 16 格）。`--case` 提供初值，显式参数覆盖它。`--at` 只移动探针，取值 `0..1`。

窗口上方为正视图，下方为俯视图。灰框是两端，橙框是首次接触，蓝框是探针，底部色带是参照区间。按 `H` 对齐首次接触，再向右步进，观察**如果不做阻挡响应**，原轨迹在什么位置与障碍重叠。

- `Space` 播放或暂停；`←` / `→` 或滚轮前后步进，方向键按住 `Shift` 可微调。
- `↑` / `↓` 将整条轨迹升降 1/16 格并重新查询。`R` 恢复当前场景预设。
- `Tab` / `Shift+Tab` 切换下一个 / 上一个场景。`P` 在启动终端打印当前 `inspect` 命令，可改成 `view` 或 `capture` 重放。`Esc` 退出。

## 自然与环境工位

| 工位 | 连接模块 | 观测与试调内容 |
| --- | --- | --- |
| `foundation` | `nature_core::foundation` | 静态自然基底通道、群系权重、构造/风系/雨影/干湿参数与相对基线的差值 `Δ` |
| `dynamic` | `nature_core::dynamic` | 限定空间内的动态气象通道（气温、锋面、雨带、雾、三层云潜势）、昼夜与季节推演 |
| `terrain` | `terrain` | 当前试调参数对地表高程、水深、洞穴覆土和生境适生度的影响及高程差 `ΔH` |

### 命令

```bash
cargo run --locked -p nature -- stations                                  # 列出通道与参数名
cargo run --locked -p nature -- view foundation --seed 42                 # 打开交互窗口
cargo run --locked -p nature -- view dynamic --seed 42 --extent 16384
cargo run --locked -p nature -- inspect foundation --seed 42 --at -2400,-8192 --diff --set rain_shadow_loss=0.45
cargo run --locked -p nature -- capture foundation --channel rainfall --diff --set rain_shadow_loss=0.48 --output captures/factory/rain-diff.png
```

### 交互快捷键（`view`）

- `Tab`：在三个自然场工位之间切换（内存中的试调参数跨工位生效）
- `[` / `]`：切换通道；`D`：开关 `Δ` 差值视图；`R`：恢复代码基线
- `W A S L`：平移窗口；滚轮或 `-` / `=`：缩放半径
- 鼠标移动：游标因果链探针 + 东西向剖面曲线
- `↑` / `↓` 选参数，`←` / `→` 调整（按住 `Shift` 微调）
- `Space` 播放/暂停时间；`,` / `.` 步进 1 小时；`<` / `>` 步进 1 日；`M` 切换大气模式

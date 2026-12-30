# mc-factory · 组装工厂

**工具** · [文档导航](../README.md) · [组装工厂的开发原则](../dev/workflow.md#工厂组装的是模块和运行条件) · 相关：[项目架构](../architecture.md) · [自然基底](../design/nature.md) · [地形](../design/terrain.md)

不启动游戏，不打开世界存档。`stations` 列出工位，`inspect` 输出文本，`capture` 导出 PNG，`view` 打开交互窗口。只有 `view` 需要桌面；光照工位需要图形适配器。模块边界见[工厂设计](../design/factory.md)。

## 体素光照工位

默认研究一个完整的离屏光照帧。先用 `inspect` 确定负载，`capture` 分离各项贡献，再用 `bench` 在相同输入下逐项比较。工厂运行的是[自己的候选核心](../design/factory.md#光照工位的对照方法)，不是游戏当前版本的回归测试。

```bash
cargo run --locked -p mc-factory -- check lighting
cargo run --locked -p mc-factory -- view lighting --scene atrium
cargo run --locked -p mc-factory -- capture lighting --scene atrium --channel transmission
cargo run --locked -p mc-factory -- inspect lighting --scene courtyard --width 1920 --height 1080
cargo run --locked -p mc-factory -- inspect lighting --scene walls --width 1920 --height 1080
cargo run --release --locked -p mc-factory -- bench lighting --scene atrium --width 1920 --height 1080 --samples 15
cargo run --release --locked -p mc-factory -- bench lighting --scene atrium --width 1920 --height 1080 --samples 15 --local-layout brick --sun-layout linear
```

| `--scene` | 固定输入与问题 |
| --- | --- |
| `atrium`（默认） | 白天多层中庭，楼廊、半砖阶梯、不同高度的模型灯、立柱与彩色天窗；阴影、透射和局部光如何共同作用？ |
| `courtyard` / `walls` | 午夜同机位、同一片 64 支火把，后者加石墙和红玻璃；同高度快速排除省掉了多少遍历？ |
| `cave` | 固定种子与页坐标的真实地形切片，在暴露岩面布置萤石；验证不规则地形、多高度遮挡及负坐标 |

- `--width`、`--height`：默认 640×360，单边 16..4096 像素。`--time`：当天秒数 0..86400，默认按场景设置。`--local-layout` 和 `--sun-layout` 分别选 `linear`、`brick`、`morton`，默认均为 `linear`。改变参数只影响本次实验。
- `--without` 可重复。可在下表的局部光模式之外关闭 `shadow`（太阳深度）、`sun-filter`（日光玻璃过滤）或 `post`（保留 HDR 到显示图的直通输出，`inspect` 不执行后处理）。
- `capture` / `view` 的 `--channel` 可选 `final`、`ambient`、`direct`（含夜间月光）、`local`、`shadow`（太阳可见度）、`transmission`（太阳透射率）、`emission`。分量图不做最终调色。默认写 `captures/factory/lighting-场景-通道.png`；用 `--output` 区分不同参数的截图。
- `view`：`Tab` / `Shift+Tab` 换场景并采用其默认时刻，`[` / `]` 换通道，左右键进退一小时（按住 `Shift` 为一分钟），`V` 按下表轮换局部光模式，`L` 关闭局部光或恢复完整模式，`S` / `G` / `O` 切换太阳阴影、太阳透射和后处理，`P` 打印当前截图命令，`Esc` 退出。只在参数改变时重新渲染，窗口缩放只影响显示。
- `bench`：要求 `TIMESTAMP_QUERY`。`--refresh cached`（默认）预热后复用静态阴影，`every` 每帧重绘，夜间或关闭时标 `off`。使用无探针的正常绘制，分别报告阴影、场景、后处理和首尾总跨度（毫秒，含阶段间间隔）；不含上传、回读和 CPU 构建。`--samples 1..100` 为每轮采样数，默认 15，取三轮各分位数的中位数。短跑只验证计时链路，软件 Vulkan 不用于判断显卡收益。
- `check lighting` 不接受覆盖参数。核对手算与逐射线结果、三维场景的负载条件、中庭和带墙灯阵的四组局部光计数、中庭三组局部光／日光布局组合的最终像素。无适配器时 `cargo test --locked -p mc-factory lighting` 只验证 CPU 部分。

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
cargo build --release --locked -p mc-factory
$exe = '.\target\release\mc-factory.exe'
$scene = @('lighting', '--scene', 'atrium', '--width', '1920', '--height', '1080')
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

### 射线诊断

显式传 `--case` 才切换到微基准；`--case all` 跑全部，不和三维选项混用。`--scene walls` 是光栅化场景，`--case walls` 是单独的射线集。

```bash
cargo run --locked -p mc-factory -- inspect lighting --case walls --ray 24
cargo run --release --locked -p mc-factory -- bench lighting --case all --samples 15
```

`inspect` 对照三种布局：`distinct64/ray` 是每条射线涉及的不同 64 字节区段数的均值，`grouped32/ray` 是每组 32 条射线在每次读取时涉及的不同 32 字节区段数之和除以射线总数。[二者可能相反](../history/lighting/layouts.md)。`--ray 0..4095` 配单个 `--case`，逐步输出格坐标、字节偏移、字内位移和结果。`bench` 轮换三种布局的测量顺序，仅计计算 pass（微秒），另列 CPU 样本打包耗时。

| 场景 | 保持与改变的条件 |
| --- | --- |
| `local-x`、`local-y`、`local-z` | 整组平行射线沿指定轴穿过一层玻璃，比较同长度不同方向 |
| `torches`、`walls` | 同一片接收面向 8×8 个灯心发射，每个采样点指定一盏灯；后者加入石头、上下半砖和玻璃 |
| `shuffled` | 只打乱 `walls` 的射线顺序，检验相邻线程共享地址的影响 |
| `sun-up`、`sun-slant` | 同一组分层玻璃；改变平行太阳光方向，保留玻璃包围盒裁切 |

## 移植光照核心

两端不自动同步。开发者决定采用候选版本时，在仓库根目录用 `git status --short -- src/render/lighting_core` 检查未提交的改动，用 `git diff --no-index src/render/lighting_core factory/src/lighting/core` 检查全部差异，尤其是实验期间游戏侧单独修复的问题。保留需要的改动后，选用下列一种方式**预览**：

```bash
rsync -rcni --delete factory/src/lighting/core/ src/render/lighting_core/
```

```powershell
robocopy factory\src\lighting\core src\render\lighting_core /MIR /L
```

核对源、目标和删除清单后，去掉 `rsync` 的 `n` 或 `robocopy` 的 `/L` 才会实际镜像。**只替换 `lighting_core`，不要镜像整个 `src/render`。** 移除的核心文件会从目标同步删除。`git diff --no-index src/render/lighting_core factory/src/lighting/core` 可复核是否一致。检查新文件与删除，接口有变化时人工调整宿主，运行 `cargo test --workspace --locked` 和[游戏光影验收](../design/lighting.md#验证)。不把这种操作放到日常编译或测试里。

## 连续碰撞工位

```bash
cargo run --locked -p mc-factory -- check collision
cargo run --locked -p mc-factory -- view collision --case wall
cargo run --locked -p mc-factory -- inspect collision --case wall --at 0.25
cargo run --locked -p mc-factory -- capture collision --case graze --at 0.5 --output captures/factory/graze.png
```

`check collision` 依次检查 `wall`（石墙）、`empty`（移除石墙）、`overlap`（起点穿入）、`graze`（贴顶擦过）、`gap`（贴顶再升 1/16 格）和 `slab`（从下半砖上方经过）。不接受参数覆盖，首次不符即报错退出。`inspect` 显示实际输入、重放命令、端点关系、首次接触及法线、[参照区间与比较结果](../design/factory.md#碰撞工位的第二把尺)，便于查看任意输入的偏差。

**试一次反向运动：** `cargo run --locked -p mc-factory -- inspect collision --start 2,8.5,0.5 --delta -3,0,0 --side 0.5 --at 0.25`。`--start` 是中心，`--delta` 是全程非零位移（各分量不超过 ±1024 格），`--side` 是边长（1/16 至 16 格）。`--case` 提供初值，显式参数覆盖它。`--at` 只移动探针，取值 `0..1`。

窗口上方为正视图，下方为俯视图。灰框是两端，橙框是首次接触，蓝框是探针，底部色带是参照区间。按 `H` 对齐首次接触，再向右步进，观察**如果不做阻挡响应**，原轨迹在什么位置与障碍重叠。

- `Space` 播放或暂停；`←` / `→` 或滚轮前后步进，方向键按住 `Shift` 可微调。
- `↑` / `↓` 将整条轨迹升降 1/16 格并重新查询。`R` 恢复当前场景预设。
- `Tab` / `Shift+Tab` 切换下一个 / 上一个场景。`P` 在启动终端打印当前 `inspect` 命令，可改成 `view` 或 `capture` 重放。`Esc` 退出。

## 自然与环境工位

| 工位 | 连接模块 | 观测与试调内容 |
| --- | --- | --- |
| `foundation` | `mc-nature::foundation` | 静态自然基底通道、群系权重、构造/风系/雨影/干湿参数与相对基线的差值 `Δ` |
| `dynamic` | `mc-nature::dynamic` | 限定空间内的动态气象通道（气温、锋面、雨带、雾、三层云潜势）、昼夜与季节推演 |
| `terrain` | `mc-terrain` | 当前试调参数对地表高程、水深、洞穴覆土和生境适生度的影响及高程差 `ΔH` |

### 命令

```bash
cargo run --locked -p mc-factory -- stations                                  # 列出通道与参数名
cargo run --locked -p mc-factory -- view foundation --seed 42                 # 打开交互窗口
cargo run --locked -p mc-factory -- view dynamic --seed 42 --extent 16384
cargo run --locked -p mc-factory -- inspect foundation --seed 42 --at -2400,-8192 --diff --set rain_shadow_loss=0.45
cargo run --locked -p mc-factory -- capture foundation --channel rainfall --diff --set rain_shadow_loss=0.48 --output captures/factory/rain-diff.png
```

### 交互快捷键（`view`）

- `Tab`：在三个自然场工位之间切换（内存中的试调参数跨工位生效）
- `[` / `]`：切换通道；`D`：开关 `Δ` 差值视图；`R`：恢复代码基线
- `W A S L`：平移窗口；滚轮或 `-` / `=`：缩放半径
- 鼠标移动：游标因果链探针 + 东西向剖面曲线
- `↑` / `↓` 选参数，`←` / `→` 调整（按住 `Shift` 微调）
- `Space` 播放/暂停时间；`,` / `.` 步进 1 小时；`<` / `>` 步进 1 日；`M` 切换大气模式

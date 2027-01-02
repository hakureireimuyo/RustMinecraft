# 体素光照工位

**独立工位** · [工厂导航](../../docs/tools/factory.md) · [组装原则](../../docs/design/factory.md) · [共享核心](../../crates/lighting-core/README.md) · [输入与判据](docs/validation.md) · [游戏光影](../../docs/design/lighting.md)

下列命令从仓库根目录运行。

默认研究一个完整的离屏光照帧。先用 `view` 看最终画面，用 `capture` 保存[同机位对照](#光影表现对照)。实现并确认目标效果后，再用 `inspect` 和 `bench` 分析这套实现。工厂和游戏[共享光照核心](../../crates/lighting-core/README.md#共享核心与独立验收)，但渲染环境不同，工位测试不能代替游戏回归。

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
| `ridge` | 远山锯齿山脊与前景山梁正面遮挡低角度日出；对照挡日山体冷暗剪影与沿山脊垭口散射的丁达尔体积光束 |

- `--width`、`--height`：默认 640×360，单边 16..4096 像素。`--time`：当天秒数 0..86400，默认按场景设置。`--local-layout` 和 `--sun-layout` 分别选 `linear`、`brick`、`morton`，默认均为 `linear`。仅局部光还可选 `cube`，或用 `--word-cache on` [复用同一条射线内的掩码字](docs/local-lights.md#局部掩码字四组对照)。改变参数只影响本次实验。
- `--without` 可重复。可在下表的局部光模式之外关闭 `shadow`（太阳深度）、`sun-filter`（日光玻璃过滤）或 `post`（保留 HDR 到显示图的直通输出，`inspect` 不执行后处理）。
- `capture` / `view` 可用 `--look` 选择下方四档。共同通道为 `final`、`ambient`、`direct`（含夜间月光）、`local`、`shadow`（可见度）。分量图直通输出。默认写 `captures/factory/lighting-场景-通道.png`，非默认档位在场景后附加档名。用 `--output` 区分时刻和其他参数。
- `view` 的 `1`–`5` 切换档位，`Tab` / `Shift+Tab` 换场景并采用其默认时刻，`[` / `]` 换通道，左右键进退一小时（按住 `Shift` 为一分钟），`L` / `S` / `O` 切换局部光、阴影和后处理，`P` 打印截图命令，`Esc` 退出。项目原有受光与 `mellow` 还支持 `V` 轮换局部光模式、`G` 切换日光玻璃过滤。只在参数改变时重新渲染，窗口缩放只影响显示。
- `bench`：要求 `TIMESTAMP_QUERY`。`--refresh cached`（默认）预热后复用静态阴影，`every` 每帧重绘，夜间或关闭时标 `off`。使用无探针的正常绘制，分别报告阴影、场景、后处理和首尾总跨度（毫秒，含阶段间间隔）；不含上传、回读和 CPU 构建。`--samples 1..100` 为每轮采样数，默认 15，取各轮对应分位数的中位数。单组跑三轮，`--compare words` 跑四轮。短跑只验证计时链路，软件 Vulkan 不用于判断显卡收益。
- `lighting check` 核对[原包数值样本与四档切换](docs/validation.md#光影包的固定场景移植)、手算与逐射线结果、四场景的掩码字对照、预判及沿路径统计与原始 DDA、[静态遮挡缓存的遍历计数与像素](docs/local-lights.md#静态遮挡缓存对照)、中庭和带墙灯阵的四组局部光计数、中庭三组局部光／日光布局组合的最终像素。无适配器时 `cargo test --locked -p lighting` 只验证 CPU 部分。

## 远山投影对照

[固定山脊和地面](../../docs/design/lighting.md#远山投影工位)使用独立的 `mountain` 命令。两条命令都打印数据，`capture` 还会写出九宫格 PNG，支持 `--output 路径`。用 `lighting check` 自动核对接缝、父子换档、转身、故障注入与整分钟对照。

```bash
cargo run --locked -p lighting -- inspect mountain
cargo run --locked -p lighting -- capture mountain
```

默认文件为 `captures/factory/lighting-mountain.png`。各格均为同一地面的俯视图，向右为 +X，向下为 +Z，每像素一格。深蓝表示阴影，浅黄表示日照。

- **上排**从左到右依次是缺邻居、邻居已到但尚未重建接缝、接缝已补齐。观察中央影带和上下两翼。
- **中排**为四个子瓦片接管、使用补齐的父级原地转身、转身时故意让相机视锥剔除投影物。转回和仅三个子瓦片就绪的结果看文本。
- **下排**前两幅只推进一个视觉时钟步长。右图在第二个时刻撤去邻居，红色标出相对中图丢失的阴影。

`camera` 是相机视锥内的瓦片数，`draws` 是各级太阳深度绘制次数之和，`wall` 是山脊东侧接缝处朝 +X 的侧壁面积。`shadow` 统计可见度小于 0.5 的格数，`lost` 和 `gained` 分别统计跨过阈值的丢影和增影，`changed` 和 `max_delta` 比较原始浮点值。前两排以补齐的父级为基线，下排分别对照前一分钟和同一时刻的完整接缝。[实测数据](../../docs/history/lighting/mountain.md)

## 独立投影对照

```bash
cargo run --release --locked -p lighting -- inspect mountain --compare proxy
cargo run --release --locked -p lighting -- capture mountain --compare proxy
cargo run --release --locked -p lighting -- check
```

[`--compare proxy`](../../docs/design/lighting.md#独立太阳投影网格)先打印远山基线，再用同一批受影点检查独立投影。`capture` 默认输出 `captures/factory/lighting-mountain-proxy.png`，可指定 `--output 路径`。红色标出相对参照丢失的阴影，青色标出额外遮挡。

- **上排**依次为缺邻居的旧网格、单独驻留的山体投影、补齐接缝的 L4 参照。
- **中排**依次为贯通山洞的逐列参照、保留全部实体段的投影、只保留最高顶面并填满下方的反例。
- **下排**以完整 L3 为参照，左图继续使用 L4，中图切换到四个独立 L3，右图为 L3 参照。

文本中 `rebuild` 和 `upload` 给出本次新建的瓦片数和位置缓冲字节。`triangles` 和 `bytes` 统计当前集合的三角形与位置缓冲总量，每块只计一次。独立投影的 `wall` 包含实体在边界处的完整截面。`proxy CPU` 从已备好的列开始计时，报告单块建网微秒数的 P50、P95。时间范围包括顶点展开和包围盒计算。地形采样、GPU 上传与绘制都在计时范围外。

`natural` 记录固定种子、原点、步长与多段列数。比较同一分辨率的整片和四块，`dy=0` 是原高度，另一组把整片沿 Y 平移到影边穿过受影面的高度。`check` 跳过计时，逐格核对与同档参照的明暗，检查重建范围、转身、卸载重载、时刻、山洞反例和自然地形分块。[测量条件和开销](../../docs/history/lighting/shadow-proxy.md)

## 光影表现对照

用 `cargo run --release --locked -p lighting -- view --scene atrium --time 14400 --width 960 --height 540` 打开固定机位。窗口数字键对应下表，终端显示档名和重放参数。移植自 [Mellow 3.5.1](../../docs/research/mellow.md) 的算法随工位编译，运行只需本项目和可用的图形适配器。

| 按键 | `--look` | 表面受光与天空 | HDR 画面如何显示 |
| --- | --- | --- | --- |
| `1` | `native`（默认） | 项目点光、级联阴影、玻璃透射 | 项目后处理 |
| `2` | `lightmap` | 移植光照图、静态阴影、角点 AO | 项目后处理 |
| `3` | `display` | 项目点光、级联阴影、玻璃透射 | 移植泛光、曝光和调色 |
| `4` | `reference` | 移植光照图、静态阴影、角点 AO | 移植泛光、曝光和调色 |
| `5` | `mellow` | `mellow-core` 动态阴影、低太阳剪影与本影大气 | `mellow-core` 山脊丁达尔体积光束、泛光和调色 |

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

## 局部光与射线

对照固定场景下的[四组局部光](docs/local-lights.md#局部光四组对照)、[掩码字与读取复用](docs/local-lights.md#局部掩码字四组对照)、[静态缓存](docs/local-lights.md#静态遮挡缓存对照)、[三维遮挡](docs/local-lights.md#三维遮挡预判)、[空区统计](docs/local-lights.md#沿路径统计空区)与[单条射线](docs/local-lights.md#射线诊断)。

## 验证共享光照核心

算法与配套着色器只改 [lighting-core](../../crates/lighting-core/src/lib.rs)，无需复制文件。第一条命令应列出 `lighting` 和 `minecraft` 两个使用者。前两条命令不需要 GPU。

```bash
cargo tree --locked --workspace -i lighting-core
cargo test --locked -p lighting-core -p voxel -p lighting
cargo run --locked -p lighting -- check
```

接口变化时检查两端的资源绑定和调用入口，再运行 `cargo test --workspace --locked` 和[游戏光影验收](../../docs/design/lighting.md#验证)。

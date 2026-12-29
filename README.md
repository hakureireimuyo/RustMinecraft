# Minecraft：Rust 体素地形实验

**运行手册** · [项目文档导航](docs/README.md) · [必读框架](docs/architecture.md) · [当前进度](docs/game/progress.md) · [未来目标](docs/game/future.md) · [历史索引](docs/history/README.md)

一个用 Rust、wgpu 和 winit 构建的桌面体素世界。可选择自然地形或超平坦地形，区块随玩家移动流式加载。

游戏使用 CPU 线程池并行生成区块。游戏模式按由近到远的顺序分批加载，每批之间检查帧预算；线程数不改变同一种子的地形。需要限制线程数时，可在启动前设置 `RAYON_NUM_THREADS`。

研究单个表现问题时，先看 [Space Lab 的对照方法与回归流程](docs/labs/README.md)。运行 `cargo run --locked -p space-lab -- list` 可列出独立的地形、天空和远云实验。要在不进入 3D 游戏的情况下直接观测、查看和试调主导地形与天气的自然基底分布及限定空间动态环境场，使用 [mc-factory 高倍观测台](docs/factory/README.md)（`cargo run --locked -p mc-factory -- stations`）。要核对实际世界的生成规则，使用 [mc-terrain](docs/game/mc-terrain.md) 和离屏截图。验证远云回归时开启增强光照。

默认使用经典光照，按方块朝向和昼夜亮度显示材质原色，使用方形日月与透明水面。云层、雾、大气透视、实时阴影、视差、PBR 和泛光仅在增强模式下生效。按 **F7** 或在 Esc 暂停菜单的 **LIGHTING** 一行切换 `CLASSIC` / `ENHANCED`，选择会保存。截图对照可设置 `MC_LIGHTING=classic` 或 `MC_LIGHTING=enhanced`。

所有地图共用 [v2 SQLite 资源包](docs/game/materials.md)。无需外部包即可启动：普通方块按方块 ID 显示回退色，特殊模型、树叶、玻璃和冰有内置资源。增强光影开启时，**P** 切换像素高度视差，**O** 切换表面光照（法线、材质 AO、反射、发光），菜单中可单独切换太阳阴影；后处理会叠加基于场景深度的接触遮蔽。

## 快速开始

安装支持 Rust 2024 edition 的最新稳定版 Rust 和 Cargo，并确保图形驱动支持 wgpu 桌面后端。从仓库根目录运行：

```powershell
# 打开标题主界面，在界面里创建、调整参数或加载存档
cargo run --release

# 直接进入临时超平坦世界
cargo run --release -- play --algorithm superflat --height 512

# 进入游戏模式
cargo run --release -- play

# 显示详细帮助并退出，不打开窗口（也支持 --help 和 -h）
cargo run --release -- help
```

### 标题主界面

无参数启动会先进入 640×360 虚拟画布等比缩放的标题页，顶部菜单栏提供 **PLAY / CREATE / LOAD / SETTINGS / EXIT**：

- **PLAY** 显示已保存世界数量和最近存档，可直接新建、加载或打开最近世界。
- **CREATE** 填写世界名和种子，选择 **NATURAL** 或 **SUPERFLAT**，设置世界高度。自然地形还可指定群系。种子留空时会在创建时随机生成并固定。点击 **CREATE AND ENTER WORLD** 保存并进入。
- **LOAD** 扫描 `worlds/*.world`，展示种子、算法、高度和群系；损坏或不完整的存档行会直接显示失败原因。
- **SETTINGS** 提供与游戏内一致的光照、天气、远景大气透视开关、遮挡、阴影、视差、PBR、垂直同步、视距和渲染模式选项，修改后自动写入 `settings.json`。`AERIAL PERSPECTIVE` / `MC_AERIAL_PERSPECTIVE=off` 可关闭全局距离雾与地平线着色，而不改变天空盒云层。

界面支持鼠标点击、键盘输入与 Tab/Enter/Esc；HUD 字模只包含 ASCII，因此界面文字和世界名使用英文/ASCII。游戏内按 Esc 打开暂停菜单，可从 **SAVE & QUIT TO TITLE** 返回标题页并重新扫描存档。显式命令行 `play`、`open` 仍会直接进入世界。

### 创造背包与超平坦测试

在 **CREATE** 中选择 **SUPERFLAT**，或用 `cargo run --release -- play --algorithm superflat --height 512` 启动一次性世界。地面为一层石头、四层泥土和一层草方块，顶部高度为 6。要保留建筑，请使用下方的 `new lab` 和 `play lab`。

普通游玩默认启用创造背包，每格无限取用。按 **E** 打开，点下方快捷栏选择目标格，再点上方物品装备。按 **E** 或 **Esc** 关闭。快捷栏每次进入世界重置，方块编辑随命名存档保存。无名游玩和临时覆盖生成参数的世界在退出时丢弃编辑。

瞄准 6 格内的方块，左键移除，右键放置，中键取样。手持石半砖点击侧面时，命中上半区（含中线）放上半砖，下半区放下半砖。点整块顶面向上放下半砖，点底面向下放上半砖。点半砖朝向格内空缺的面可补成石头。跨格贴合的两块半砖可分别拆除。火把按点击的完整支撑面落地或挂墙，背包另有熄灭的萤石与火把。放置熔炉时炉口朝向玩家，同一物品可放置为四个方向。选中水时能直接瞄准和移除水，其他物品的射线穿过水。每次点击操作一次。F4 游离视角不能建造。

运行 `cargo run --locked -- play --map door-study`，可直接试用跨越两个体素段的门。对准上半扇或下半扇，右键开关，左键拆整扇，中键取样。开关后的门板若会与玩家重叠，操作会取消。移除地面支撑会拆掉整扇门。创造背包中的长凳横占两格，朝向随放置方向改变，暂时不能坐下。

### 熔炉与有限背包

1. 在命名世界用创造背包放置一个 `furnace`。按 **F7** 选择增强光影，可以观察炉膛自发光与附近的火光。
2. 按 **T**，依次执行 `/give sand 2` 和 `/give jungle_log 1`。`/bag` 显示当前世界的九格有限背包。创造快捷栏仍可无限建造。
3. 右键熔炉。点击下方的沙子和原木，材料自动进入对应炉槽。左键转移一个，右键转移整栈。点击上方任一炉槽可取回物品。按 **E** 或 **Esc** 关闭。按住 **Shift** 右键可贴着炉子放置方块。
4. 一根原木燃烧 10 秒，每 5 秒将一个沙子烧成一块玻璃。打开面板时继续加工。输出已满或没有原料时不会再点燃新原木，已经点燃的燃料会继续消耗。取空输入会清除本件进度。

熔炉按每秒 20 步运行。离开玩家周围半径 4 个区块的范围且没有系统额外指定时冻结，返回后继续。暂停菜单和游离视角也暂停加工，`/time` 不改变炉内时间。命名世界退出重开后恢复槽位、余火和进度。拆炉时会尝试将槽内物品全部放回背包，空间不足则保留整座炉子。配方、时钟与存档边界见 [K3 背包与熔炉](docs/game/simulation.md#k3-背包与熔炉)。

## 命令行：命令 + 世界配置

命令行使用 `minecraft [<命令> [<世界名>] [选项]]`。省略全部参数时打开标题主界面，给出命令时直接执行。`new` 把参数写进 `worlds/<名字>.world`，之后 `play`、`open`、`export` 和主界面的 `LOAD` 都读同一份存档。命令后面再给的选项只覆盖这一次运行。命名游玩会另外保存完整体素、游戏时间、背包和方块实体。截图和导出沿用生成参数，不读取玩家编辑。

| 命令 | 作用 |
| --- | --- |
| `new <名字>` | 创建世界文件并固定一个随机种子；已有同名文件时报错，已有体素时 `--force` 也不能更换生成参数 |
| `set <名字>` | 修改已有世界的参数 |
| `show <名字>` / `list` / `delete <名字>` | 查看、列出、删除世界（`delete` 连同体素、进度和缓存一起删） |
| `maps` | 列出生成算法和 `assets/scenes` 里的固定地图 |
| `roster` | 创建或同步 v2 包（默认 `assets/pbr/materials.sqlite`），刷新材质资格和模型状态，保留绑定及原件 |
| `models [模型.glb]` | 校验内置的标准 glTF 模型，或按文件名对应的方块校验单个 .glb，无需启动窗口 |
| `play [<名字>]` | 流式加载、无限世界的游戏模式 |
| `open <名字>` | 加载命名世界并进入游戏 |
| `bake <名字>` | 按游戏内的精度分层预生成地形缓存，见下文 |
| `capture [<名字>]` | 无窗口渲染一帧到 PNG，可指定相机、等待时间与分辨率 |
| `export rerun [<名字>]` | 无窗口导出 Rerun，见下文 |

世界参数在 `new` / `set` / `play` / `open` / `export` / `bake` / `capture` 上通用：`--seed <整数|random>`、`--algorithm natural|superflat`、`--map <地图|none>`、`--height <512|1024|2048>`、`--biome <群系|none>`；`--biome` 可强制只生成一个群系（`plains`、`desert`、`karst`、`alpine`、`volcanic`、`steppe`），`none` 恢复气候分布，也可用环境变量 `MC_BIOME`。远景粗覆盖默认至少 4096 方块，可用环境变量 `MC_FAR_RADIUS` 覆盖（单位方块，范围 1024–32768）。`--map` 的固定地图优先于 `--algorithm`，给 `--algorithm` 会清掉固定地图。`--height` 默认 2048 格。512 和 1024 格世界会压缩 300 格以上的山体，低地和水位沿用同一套生成规则。

省略世界名时使用临时世界，默认算法为 `natural`。

存档是自有紧凑二进制（小端，魔数 `MCWL`，版本号 4）：定长头记录算法、世界高度和强制群系编号，后面按标志位追加种子与固定地图名。全部字段都做范围检查，截断、未知版本、非法高度、非法群系编号、多余字节都会直接报错；`show` 打印可读摘要而不是原始字节。格式不做向后兼容：旧版本世界文件会报错，需要重新创建（`new <名字> --height ...`）。

```powershell
# 超平坦测试世界，也可在新建世界界面切换算法到 SUPERFLAT
cargo run --release -- new lab --algorithm superflat --height 512
cargo run --release -- play lab

cargo run --release -- new hills --seed 999 --algorithm natural
cargo run --release -- bake hills --detail 16 --distance 96
cargo run --release -- play hills --metrics
cargo run --release -- list
```

### 截图自动验收

`capture --converge-frame --wait 30` 等待地形连续 10 帧稳定。流式模式会等待区块、植被、远景摘要和延后的瓦片接缝刷新就绪，并检查具备完整邻居的近景聚簇是否已提交。同时检查几何版本及已提交网格的水平覆盖。超时会保存诊断 PNG 并以非零状态退出。

日志中的 `drawable_blocks`、`empty_blocks`、`missing_blocks` 按聚簇和瓦片的水平投影面积计数，单位为方块平方，包含视锥外的目标区域。`pending_mesh` 统计可建网但仍未提交或排队上传的聚簇，`pending_upload` 统计待上传聚簇和等待重试的远景批次。网格内部裂缝仍需看截图或深度图。只验收远景摘要时使用 `--converge`，两个选项互斥。

主界面的文字、面板和命中布局可用无窗口截图检查：`cargo test --locked frontend_visual_smoke -- --ignored --nocapture` 会按当前 `worlds/` 写出 `captures/frontend-title.png`、`frontend-create.png`、`frontend-load.png` 和 `frontend-settings.png`。

### 存档管理

命名世界首次游玩建库后，可以用以下命令管理快照。备份、恢复或清缓存前请先退出该世界。

```sh
minecraft backup hills
minecraft storage hills
# 将示例编号换成 storage 列出的快照编号
minecraft restore hills --snapshot 14-0123456789abcdef
minecraft clear-cache hills
```

`backup` 将世界库保存到 `backups/<世界身份>/` 并校验完整区块。`storage` 列出世界库、缓存库和快照的字节数。`restore` 只接受同一世界的快照编号，先保存当前状态，再恢复体素、背包、方块实体与游戏时间。需要撤销恢复时，可使用命令输出的恢复前快照编号。主库无法打开或不能通过备份校验时停止操作。快照不含 `.world` 启动参数，跨机器备份请同时保留该文件。详见[存档管理与恢复](docs/game/persistence.md)。

`clear-cache` 只删除 `cache.sqlite` 和对应的日志文件。保留正式存档、备份和 `bake` 生成的区域文件，之后按需重建远景。

### 地形缓存与预生成

**世界库已升至第 4 版。** 旧库和旧快照不提供迁移，请保留旧文件，用新名称创建世界。

**备份前退出世界，同时保留 `worlds/hills.world` 和 `worlds/hills/world.sqlite`。** 同名目录里有正式数据，不能整体当缓存清理。

| 文件 | 用途 |
| --- | --- |
| `worlds/hills.world` | 种子、算法、世界高度、群系与固定地图名 |
| `worlds/hills/world.sqlite` | 世界身份、生成定义、游戏时间、背包、方块实体、完整区块和体素段。包括已生成的空区块 |
| `worlds/hills/world.lock` | 游玩时的独占写锁，退出时释放 |
| `worlds/hills/cache.sqlite` | 近景和远景共用的无损地表叶节点、按需合并的跨区块表面网格和算法瓦片，退出后可清理 |
| `worlds/hills/seed-*/regions/` | 可选的 `bake` 预生成结果，仅在世界库没有对应区块时参与加载 |

命名游玩只为玩家附近和系统指定的活动区加载或生成完整体素。方块修改直接提交到所在体素段。离开活动区后，显示需要哪一级才派生哪一级，已有缓存按世界身份与来源版本复用。未知区域可用算法直接生成远景。重开时不会补算离线时间。

首次创建世界库后，修改种子、高度、群系或地图请另建世界。临时命令行覆盖这些参数时使用临时世界。首次创建 `world.sqlite` 时游戏时间从零开始，旧版 `state.bin` 不参与读写，也不会阻止建库。

`bake` 可在游玩前生成指定范围的基础地形。预生成不会将区域标记为已经活动过，也不会覆盖玩家改动。

```powershell
# 近处 16 区块全细节，总共 96 区块
cargo run --release -- bake hills --detail 16 --distance 96
```

- 半径内先铺 `detail + 4` 区块的完整精度列数据（可直接转成完整区块，不用再采样噪声）。
- 外圈只缓存地表列。自然地形保留精确列，超平坦的均匀地层可按渲染网格压缩。
- 预生成只关心写盘，每批生成完就丢掉内存区块，峰值内存与出生点附近的细节区大小无关。
- `--detail` / `--distance` 省略时取 `settings.json` 的 `detail` / `distance`。
- `bake` 先校验预生成范围，仅在存档缺少种子且未传 `--seed` 时写回种子。`show <名字>` 会显示当前身份的地形缓存是否已生成。

### 无窗口截图

`capture` 不创建窗口：渲染完成后把离屏纹理读回成 PNG，适合对比不同种子、相机和光照参数。

```powershell
# 固定场景，相机位置 + 角度（度）
cargo run --release -- capture --map grass-parallax \
  --camera 8,33,17,14,-27 --resolution 1920x1080 --output captures/grass.png

# 流式世界：先等 6 秒让远处区块加载完
cargo run --release -- capture --seed 42 \
  --camera 0,300,0,0,-15 --wait 6 --output captures/landscape.png

# 关闭 HDR 后处理，对比原始光照
cargo run --release -- capture --seed 42 \
  --camera 0,300,0,0,-15 --wait 6 --no-post --output captures/raw.png

# 固定太阳时刻：蓝调时刻与正午各一张
cargo run --release -- capture --map grass-parallax --time 940 --output captures/blue-hour.png
cargo run --release -- capture --map grass-parallax --time noon --output captures/noon.png
```

`--camera` 是 `x,y,z,yaw,pitch`（方块 + 度），省略时用地图的默认相机；`--wait` 默认 2 秒，`--resolution` 默认 1280×720，`--output` 默认 `captures/capture.png`，`--time` 固定太阳时刻（支持 `day`、`noon`、`sunset`、`night`、`midnight`、`sunrise` 或 0–86400 秒）。加 `--converge` 时 `capture` 等待远景瓦片与接缝收敛，`--wait` 作为超时时间；日志会报告期望/就绪/待办瓦片、粗覆盖、目标覆盖、最大误差和未完成列表，超时不会写出正常退出。`capture` 还会输出共享池 used/peak/碎片/页数，以及主线程提交 P95、draw 数和页绑定次数。

## 用 Blender 制作方块

独立插件 `MinecraftPbrBlenderExpand` 6.0 可在 Blender 5.1+ 中直接发布 v2 包。插件不随游戏仓库分发，也不是游戏运行依赖。**从旧工程升级先备份 `.blend`、`library.sqlite` 和旧游戏库**，按[重新发布步骤](docs/game/materials.md#从旧库重新发布)另建新包，不要把 v2 包交给 5.1 版插件。

1. 在游戏仓库运行 `cargo run --locked -- roster --output work/materials.sqlite`。在插件仓库运行 `python3 scripts/package.py`，从磁盘安装生成的 `dist/mc_pbr_manager.zip`。在插件偏好设置中将「游戏校验程序」指向可信的 `target/debug/minecraft` 绝对路径（Windows 为 `minecraft.exe`）。
2. 3D 视图按 `N`，在「MC PBR」中把「v2 游戏包」指向新包，「内置 GLB 目录」指向 [crates/mc-content/models/](crates/mc-content/models/)，刷新名单并载入方块。保存工程和母库只保存制作稿。
3. 「发布材质」更新本地面配对及引用的 PNG；「发布当前定义」或「发布场景定义」一起更新 GLB 与相应的 UV 贴图。每次发布都由游戏检查完整候选包，通过后才提交。运行 `MC_RESOURCE_PACK=work/materials.sqlite cargo run --locked -- play --map door-study` 查看，修改后需重启。

制作门时把 `panel` 的物体原点放在铰链轴，勾选「预览开门」后生成方向实例即可对照开关。占格按游戏 XYZ 填写，门为 `(1,2,1)`，长凳为 `(2,1,1)`。每种只制作一份几何，放置时由游戏同步变换网格、框和绑定灯。

方块模型采用 Khronos glTF 2.0 二进制（`.glb`）。[六个内置模型](crates/mc-content/models/)无需资源包即可使用。用 Blender 内置导出器导出以方块 ID 命名的 `.glb` 后，运行 `cargo run -- models exports/torch.glb` 校验单个文件；不传路径则校验内置模型。**校验不会安装模型。** 见[模型格式与坐标](docs/game/block-architecture.md#gltf-模型库)和[材质协议](docs/game/materials.md)。

### 使用 v2 模型和贴图

在仓库根目录用内置门走一遍名单、导入、组合检查和导出。选择尚未使用的包名和输出目录；导出不会覆盖同名文件。

```bash
cargo run --locked -- roster --output door.sqlite
cargo run --locked -- pack import door.sqlite crates/mc-content/models/door.glb --as models/blocks/door.glb
cargo run --locked -- pack check --combine door.sqlite
cargo run --locked -- pack export-model exported models/blocks/door.glb door.sqlite
MC_RESOURCE_PACK=door.sqlite cargo run --locked -- play --map door-study
```

`pack check` 检查单个包的原件；`pack check --combine base.sqlite door.sqlite` 按从低到高的优先级校验模型、绑定和贴图。`pack export-model exported models/blocks/door.glb base.sqlite door.sqlite` 按同一顺序导出有效 GLB 及相对 URI 引用的 PNG。内嵌图保留在 GLB 内；内置门的 `timber` 是游戏约定的材质名，不是 URI，单独导出该门不会附带木纹。

用 `pack import door.sqlite <源目录>` 可批量导入按 `models/blocks/`、`textures/<材质名>/` 排列的原件。`pack import` 也能直接建包；`roster` 用于补齐制作名单，不会自动建立面绑定。把包放进 `assets/pbr/`，或用 `MC_RESOURCE_PACK` 指定最后覆盖的包（PowerShell：`$env:MC_RESOURCE_PACK = 'door.sqlite'`），修改后重启。自动发现的旧库会报警并跳过；显式指定旧库、对其写入或用于发行均会失败。详见[资源包协议](docs/game/asset-protocol.md)。

## 携带材质的发行包

下面发布刚生成的 `door.sqlite`。要叠加其他包，按从低到高的优先级重复传 `--pack`，例如 `--pack base.sqlite --pack door.sqlite`。不自动加入开发目录或环境变量指定的包。

```powershell
python tools/package_release.py --pack door.sqlite --output dist/minecraft.zip
```

脚本通过 SQLite 备份接口读取已提交的内容（包括 WAL），用本次构建的 `minecraft pack check --combine` 校验所有快照和最终引用，再将同一批快照依次写入 ZIP 的 `assets/pbr/0000.sqlite` 等文件。制作母库、草稿表或缺失依赖都会阻止发布，失败不会替换上一版 ZIP。解压后保留程序旁的 `assets/` 目录，运行 `minecraft`，不需要 Git、Python 或联网下载。

## 固定场景：离线生成，运行时只读

从仓库根目录运行 `cargo run --release -- play --map grass-parallax` 可看草地，换成 `occlusion-test` 可看遮挡场，`door-study` 可对照同一扇门的开关姿态。这些地图都来自[二进制场景存档](assets/scenes/)。P 和 O 同时关闭即可查看基础色和原有世界光照。

新增场景只需要一个独立脚本。参考 [草地生成器](tools/scenes/grass_platform.py)：向 [公共写入器](tools/scenes/scene_file.py) 提供名称、宽深、相机和每列的 `(起始 Y, 结束 Y, 方块名)`。区间左闭右开、升序不重叠；空列用空列表。支持负原点、有限边界或 X/Z 周期重复。

在[门的示例](tools/scenes/door_study.py)中，`(15, 17, "door[facing=south,open=true]")` 表示一扇完整的门。区间必须恰好两格且不超过所选世界高度。按列生成的场景只支持纵向多格对象，横跨两列的长凳请在游玩中放置。

场景存档（`assets/scenes/<名称>.scene`）同样是自有二进制：魔数 `MCSN`、版本号 2、宽深、原点、标志、相机，接着是「区间调色板」和每列的 `u8` 调色板索引。调色板只存方块名而不存内部 ID，所以调整方块表顺序不会让旧场景失效；读取时会校验区间顺序、索引范围和剩余字节。

例如运行 `python tools/scenes/grass_platform.py` 会重建草地场景存档。将新脚本写出的 `assets/scenes/<名称>.scene` 随项目分发，直接用 `play --map <名称>` 打开，或用 `new <世界名> --map <名称>` 存成世界；玩家不需要 Python，也不需要重新编译。保存的调色板引用已注册的方块名，与材质文件及 GPU 层号无关。

## 浏览与复现地形

自然地形由气候场划分群系。各群系以平滑权重过渡，决定主导地貌和地表材质；群系内部再生成缓丘、沙丘、浅干沟、峰林、冰川谷和火山锥，不需要选择地形类型。用 `--biome <群系>` 或 `MC_BIOME=<群系>` 可以强制整张地图只出现一个群系，便于单独查看地貌；`--biome none` 恢复完整气候分布。干草原使用独立方块 `dry_grass` 和草黄色/暗橄榄色缺图回退，不直接复用草方块材质。

游戏使用 24 小时昼夜循环。用 `/time set`、`/time add` 和 `/time freeze` 改变时间。

自然地图中的洞室分两种。**贴地空腔**来自三维密度扰动，遍布全图：密度由「高度场 + 3D 噪声」决定，表面因此会折出悬崖、悬垂和岩洞，扰动范围固定在高度场 ±18 格以内，带外仍然必然实心。**洞室**按群系许可：平原、干草原、喀斯特与荒漠台地保留洞室和窄竖井；荒漠其他区域与高寒只生成地下洞室并限制最小覆土；火山禁止洞穴。空岛独立选址，每片 768 × 768 方块区域约有 1/8 的机会产生一座候选岛；候选岛会检查椭圆足迹内的主导群系，只出现在平原、干草原、喀斯特或高寒上空，材质随群系为草或雪，小地图看不到空岛是正常的。设置 `MC_WOBBLE=0` 可以关掉三维扰动，回到纯高度场地形做对比。

平原靠近荒漠时，先经过干草原：缓坡逐渐变干，林地变疏，草本保留而树木稀疏；进入荒漠后沙丘随干旱程度增强。进入高寒区前先经过山麓丘陵。树木、草本和薰衣草共用群系权重、地表和坡度判断。过渡带宽度随局部气候梯度变化。

从出生点观察过渡带可运行 `cargo run --release -- play --seed 4754`。下表的种子按 `X=0, Z=-300` 附近的气候权重筛选，沿 X 轴从负向正移动可进入平原。

| 种子 | 平原相邻群系 |
| --- | --- |
| 4754 | 荒漠 |
| 3763 | 高寒 |
| 9554 | 喀斯特 |
| 19179 | 火山 |

| 操作 | 游戏模式 |
| --- | --- |
| 左键 / 鼠标移动 | 未抓取时左键恢复，抓取后移动鼠标环视 |
| E / 1–9 / 滚轮 | 开关创造背包 / 选中快捷格 / 循环切换 |
| 左键 / 右键 / 中键 | 移除 / 放置 / 取样 |
| 右键熔炉 / Shift + 右键 | 操作熔炉 / 在相邻格放置 |
| WASD | 行走和自由飞行时移动；鞘翅滑翔只由鼠标朝向控制，A/D 不再滚转 |
| Space / 左 Shift | Space 跳跃；下落或自由飞行时按 Space 展开鞘翅；双击 Space 进入自由飞行；Shift 下降或游泳下潜 |
| F3 / Esc | 显隐调试面板 / 打开或关闭暂停菜单 |
| F4 | 从当前第一人称相机进入游离视角；退出后不保留旧观察点，角色移动后再次按 F4 会复制新的当前位置和朝向 |
| T 或 / | 打开指令输入条 |

鞘翅滑翔使用 Java 原版 20 TPS 运动公式：水平动量按 90% 旧方向 + 10% 视线水平投影混合，俯冲把下落速度转为前进速度，抬头把水平速度转成升力并损失速度，急转会掉速。A/D 不产生滚转，右键不提供推进；落地、撞墙或入水后收翼恢复行走。

F4 游离视角用于检查第一人称帧实际提交了哪些几何：进入时锁存该帧的视锥、Hi-Z 遮挡、背面判定、植被和排序结果，世界网格及环境时间同时冻结。游离相机只更换观察矩阵，不能重新运行视锥或 Hi-Z 剔除；退出后的下一次 F4 会从新的当前视角重新锁存提交集合。

### 世界加载与缓存

Play 模式进入世界时会先显示加载界面：按 `detail` 半径和三圈安全边距完成出生点附近的全精度区块，并建好留出边界余量的近景网格；命名存档还会等待新生成的完整区块提交。加载完成前不接收移动和视角输入，进入游戏后当前位置地形已经可直接绘制，外层可见范围继续在后台补齐。

命名世界的完整区块写入 `worlds/<名字>/world.sqlite`。再次进入时优先读取已保存的体素。加载界面在读库占主导时显示 `READING SAVED TERRAIN`，日志分别记录读取和新建的区块数。

## 游戏内指令

按 **T** 或 **/** 打开底部的输入条（自带前导 `/`），Enter 执行，Esc 关闭并重新抓住鼠标。控制台打开期间移动和视角输入暂停，反馈显示在输入条上方，6 秒后消失。

| 指令 | 作用 |
| --- | --- |
| `/help` | 列出全部可用指令 |
| `/time set <day\|noon\|sunset\|night\|midnight\|sunrise\|秒>` | 把时间设到指定时刻 |
| `/time add <秒>` | 在当前时间上加减，超出昼夜周期自动回绕 |
| `/time freeze [on\|off]` | 冻结 / 恢复时间流动，省略参数等于 `on` |
| `/time query` | 显示当前时间和冻结状态 |
| `/inspect` | 沿第一人称视线查询 6 格内命中的方块坐标和完整状态。射线可以穿过台阶上半格和火把周围的空隙 |
| `/give 物品 数量` | 向有限背包补给 1 至 64 个 `sand`、`jungle_log` 或 `glass`，放不下则取消 |
| `/bag` | 查看有限背包的非空格号、物品和数量 |
| `/discard 格号 数量` | 从指定背包格永久移除物品，例如 `/discard 1 2`。格号为 1 至 9，数量不足时取消 |
| `/setblock X Y Z 方块状态` | 修改活动区内的方块，命名世界立即保存。使用绝对整数坐标，例如 `/setblock 0 100 0 glowstone[lit=false]`。裸名 `glowstone` 默认点亮，熄灭时关闭自发光与默认点灯。`air` 表示挖空 |

在活动区内用 `/setblock 0 100 0 stone_slab` 放置下半格石台阶，`stone_slab[half=top]` 放置上半格。`/setblock 1 100 0 torch` 放置点亮的落地火把。墙挂示例为 `/setblock 2 100 0 torch[lit=true,mount=west]`，将 `true` 改为 `false` 可熄灭。请按当前位置替换坐标。`mount` 表示支撑所在方向，可选 `floor`、`north`、`east`、`south`、`west`。显式属性按示例顺序完整填写。命令允许悬空放置。增强光影下，头部的 PBR 遮罩和绑定点灯随 `lit` 开关。

`/setblock 3 100 0 furnace[facing=east]` 把炉口朝东。`facing` 可选 `north`、`east`、`south`、`west`，裸名 `furnace` 默认朝北。用 `/inspect` 查看完整状态。命名世界将朝向写入段调色板，退出重开后保留。原地转向保留[熔炉](#熔炉与有限背包)中的物品、燃料余量与加工进度。

在超平坦世界试用 `/setblock 0 6 0 door[facing=north,open=false]` 和 `/setblock -1 6 2 bench[facing=north]`。后者横跨 X 为 -1 和 0 的两个区块。`/inspect` 在任一格都显示根坐标和完整状态。`/setblock` 替换成员会清除原对象，额外占用的格子必须已就绪且可替换。跨界悬空的墙挂火把在两侧区块重新激活时会失去支撑并被清除。

一个昼夜周期是 86400 秒（真实 24 小时），**0 秒就是日出**：`day`/`sunrise` = 0、`noon` = 21600、`sunset` = 43200、`night` ≈ 45969（天文曙暮光结束）、`midnight` = 64800，`/time set` 只接受 `0..86400`。实时画面的太阳、天空色、天气和云层周转每 60 秒取一次新状态，水面与植被动画仍连续更新；截图、冻结和显式设置的时间保持精确。天气锋面也按同样的昼夜比例放慢，冻结后太阳、阴影、天空和云全部静止。

命名世界的累计游戏时间保存在 `worlds/<名字>/world.sqlite`：每 5 秒的自动保存和新区块写入共用后台队列。修改时间、返回标题和正常退出时会等待已入队的写入完成。主动保存时间失败时会显示提示并保留会话，排除故障后可重试。定时进度写入失败会在下一周期重试。再次载入同一存档会从上次时刻和季节进度继续。临时世界和 `capture` 不写这份状态。

增强模式在天空盒内绘制[远景云](docs/game/cloud-system.md)。自动天气通过局地温湿度、降水、季节和锋面估算云量，太阳方向和昼夜相位驱动受光及周转。云层覆盖天空背景，地形和植被接收太阳级联阴影。

太阳阴影分四级，覆盖半径为 12、72、288、1024 格，每级 1536²。近处每格 64 个阴影纹素。各级在半径的 82% 到 98% 之间混合，最远级淡出。光空间按 16 个纹素对齐，移动时只重画跨过对齐边界的级别。太阳方向或投影几何变化仍会触发更新。

太阳高度角决定光照阶段（见 [sky.rs](src/render/sky.rs)）：

| 太阳高度角 | 阶段 | 画面 |
| --- | --- | --- |
| > +6° | 白昼 | 正常日照，阴影最短 |
| +6°..0° | 黄金时刻 | 低角度暖光，阴影拉长 |
| 0°..-6° | 民用曙暮光 | 地平线橙红，天空仍亮 |
| -6°..-12° | 蓝调时刻 | 余晖只在太阳方向，天空转深蓝 |
| -12°..-18° | 天文曙暮光 | 只剩很暗的蓝紫余光 |
| < -18° | 夜晚 | 月光与星空 |

阶段之间不做硬切换：天空、太阳、环境光和霞光都在相邻关键帧之间用 smoothstep 插值；直射光在 0° 到 -1° 之间淡出，阴影随之关闭。F3 面板显示 `SUN <高度角> DEG <阶段>`，`/time query` 也会带上阶段。

指令大小写不敏感，前导 `/` 可省略；指令输入当前只接受 ASCII 字符（HUD 文字排版由 `glyphon` 与内置开源等宽矢量字体 `DejaVu Sans Mono` 渲染）。

## LOD 分层、雾与远裁剪面

设置里的 `DETAIL` 是**全细节半径**（区块），`DISTANCE` 是**加载/可见半径**（区块）。设置文件与命令行保留生成页数值，进入布局、流式加载与渲染后统一换算为方块半径（1 区块 = 16 方块，默认 256 / 1536 方块），界面同时显示两者。其余距离全部由这两个数推导，保证渲染、生成和雾不会各算一套：

| 距离（区块） | LOD 步长（方块，`DETAIL = 16`） |
| --- | --- |
| 0 – 16 | 1（逐方块） |
| 16 – 32 | 2 |
| 32 – 64 | 4 |
| 64 – 96 | 8（在 `DISTANCE = 96` 处截断） |

- **任意加载半径**：每层终点是上一层起点的两倍，最后一层在 `DISTANCE` 处截断；步长封顶 16。层数随 `DISTANCE / DETAIL` 自动增减，不需要手工改 1/2/4。
- **远景生成**：区块的列采样步长取同一簇在渲染时使用的步长（最多 8），所以网格不会比底层数据更细；走近时再逐圈细化。
- **远景大气透视**：只由天气和观察距离决定。晴天与自动天气保持很高的可见度，远处物体仅逐渐混入空气色并保留清晰轮廓；薄雾、地面雾、浓雾与风暴才缩短消光距离，并在最外圈 LOD 边界把物体逐渐羽化到天空色。消光不再读取相机或地形高度。
- **远裁剪面**：比地形范围多 64 方块。旧版本固定 1000，`DISTANCE` 超过约 62 区块时远景其实被裁掉了。
- **切档滞回**：区块距离要离开当前档位 8 个区块才会重建网格，避免在分界线附近来回「变脸」。

F3 面板会同时显示生成页半径与方块半径（如 `DETAIL 16CH/256B  LOAD 96CH/1536B`），分层用方块表示（如 `1<256 2<512 4<1024 8<1536`），增强模式显示雾的起止米数，经典模式显示 `FOG OFF`。

## 调试与开发

### 无窗口验证方块交互

`cargo test --locked -p mc-content -p mc-simulation` 可以独立验证状态、模型交互框和放置规则。`cargo test --locked block_commands_and_inspection` 会在临时世界中用 `/setblock` 放置熔炉并用 `/inspect` 读取朝向，全程无需创建图形设备。完整流程见[游戏模拟内核](docs/game/simulation.md)与[验收步骤](docs/game/acceptance.md#游戏模拟内核)。

### 运行日志

```bash
# 从标题界面开始记录，可在同一次运行中退出并重开世界
cargo run --release -- --runtime-log

# 直接打开命名世界，同时保留原有性能 CSV 和曲线
cargo run --release -- play hills --runtime-log --metrics
```

`--runtime-log` 默认关闭，也支持 `open`。每次启动在工作目录生成一份 `logs/runtime-*.log`，终端会打印文件名。它独立于 `--metrics`、F6 和控制台的 `RUST_LOG` 过滤。复现时先静止，再沿同一路线往返，最后正常退出。上传对应的 `.log` 即可。文件可能包含世界名、种子、坐标、本机资源路径、硬件信息和驱动报错，请在分享前检查。

- 每条事件带进程启动后的毫秒数和线程名。日志涵盖设备、会话、设置、加载、编辑、保存、警告与错误。正常结束时 `end dropped=N` 记录后台写入队列满时丢弃的条数。强制结束可能丢失末尾记录。
- 进入世界后约每秒输出帧时间分位数、视角、区块和远景队列、植被、网格与上传状态。`work` 中每项按调用次数、累计毫秒、最大单次毫秒排列，统计上次汇报以来完成的调用。父子步骤和多个工作线程的时间会重叠，不能直接相加。缓存命中等纯计数只看第一项。
- `DB_WAIT` 和 `DB_ACCESS` 区分等待读库与持锁访问，`WRITE_WAIT` 和 `COMMIT` 对应新区块写入。`TILE_HIT`、`TILE_GEN`、`TILE_MIXED` 分别统计算法瓦片复用、首次或重新采样、含已知体素的摘要生成。`ACQUIRE`、`SUBMIT`、`PRESENT` 记录 CPU 在获取窗口帧、完成编码并提交、呈现上的耗时。GPU 时间不可用时记为 `-1`。

### 性能曲线与调试选项

- **实时分析**：在游戏窗口按 `F6`，显示最近 120 秒的四条曲线，再按一次返回。横轴从左（旧）到右（新）；每条曲线独立缩放，显示最新值和窗口峰值。FPS 为每秒采样窗口的平均帧率，GPU MS 为有效渲染阶段耗时之和（不支持时显示 `N/A`），CHUNKS 为已加载区块数，TERRAIN MIB 为地形数据估算内存，不是进程总内存。
- **天空诊断** 设置 `MC_LIGHTING=enhanced` 和 `MC_ATMOSPHERE=overcast`，用 `MC_CLOUD_DEBUG=none` 隐藏云层，用 `off` 关闭调试过滤。两组保留相同天气和光照。截图日志中的 `gpu_sky_ms` 统计完整天空绘制，见[固定机位对照](docs/game/cloud-system.md)。
- **地图**：`--algorithm natural` 使用自然地形；`--algorithm superflat` 提供平坦建造场地。`--map occlusion-test` 是固定的遮挡测试场，不用于浏览随机地貌。`maps` 命令列出所有可选项。
- **记录**：默认只在内存中保留曲线。加 `--metrics` 会直接显示图表，并将同一批每秒样本写入 `metrics/`；隐藏图表不影响记录。可用 `MC_METRICS_DIR` 更改输出目录。CSV 表头前的 `# key=value` 行记录环境、分辨率、FOV、线程、画质和材质绑定摘要；每秒行同时给出逐帧样本算出的 P50/P95/P99，以及队列深度、最老任务等待、丢弃、缓存命中、上传字节和内存/显存估算；流式与建网预算另列在 `stream_in_flight`、`reserved_bytes`、`deferred_backpressure`、`mesh_in_flight`、`mesh_reserved_bytes`、`pending_uploads` 等列。GPU 时间戳不可用时写 `-1`，后处理耗时单独列在 `gpu_post_ms` 并计入 `gpu_total_ms`。游戏设置保存在启动目录的 `settings.json`。材质加载日志会列出有效资源包路径、绑定面数和回退原因。
- **源码入口**：[气候场与群系权重](crates/mc-terrain/src/terrain/climate.rs)、[群系剖面与局部特征](crates/mc-terrain/src/terrain/biomes.rs)、[曲线原语](crates/mc-terrain/src/terrain/density.rs)、[三维密度场](crates/mc-terrain/src/terrain/volume.rs)、[洞穴、空岛与植被](crates/mc-terrain/src/terrain.rs)、[区块网格](src/world/mesher.rs)、[后处理与接触遮蔽](src/render/post.rs)、[聚簇渲染](src/render/cluster.rs)。
- **地形调参**见[地貌与植被参数](crates/mc-terrain/src/terrain/biomes/tuning.rs)。气候阈值在 `climate.rs`，三维扰动在 `volume.rs`。各参数的作用和缓存版本见[群系设计](docs/game/biomes.md)。

## 用 Rerun 快速验证地形生成

改动生成算法后，不必先跑窗口：用可选的 `rerun` feature 把原点附近的地形导出成三维网格、洞穴点云和俯视高度图，直接在 [Rerun](https://rerun.io) 里对比改前改后的种子、尺寸与采样步长。

```powershell
# 首次安装查看器（或从 https://github.com/rerun-io/rerun/releases 下载）
cargo install rerun-cli --locked

# 生成后自动启动查看器（需要 rerun 命令在 PATH 中）
cargo run --release --features rerun -- export rerun --seed 42

# 只写文件，稍后手动打开；算法改动前后各存一份，便于并排对比
cargo run --release --features rerun -- export rerun --seed 42 --output before.rrd
rerun before.rrd
```

导出内容：

| 实体 | 内容 |
| --- | --- |
| `terrain/surface` | 按列采样的地表网格，逐顶点按方块着色；相邻列有高差时补断面 |
| `terrain/caves` | 洞穴与空岛暴露的天花板/地板点云（步长 1 保留所有列） |
| `terrain/heightmap` | 俯视高度图，颜色 = 地表材质，亮度 = 相对高度 |
| `terrain/summary` | 种子、耗时、区块数、内存、顶点/三角形数 |

`--export-step` 只控制导出网格的采样步长，默认 1，可指定 1 到 16，向上取整到 2 的幂。原点周围 256 × 256 方块始终生成精确列。导出使用 CPU，省略种子时会随机生成并打印。

```powershell
cargo test --locked
# 单独测量不同生成步长的耗时和地表高度误差
cargo test -p mc-terrain --release --locked generation_lod_benchmark -- --ignored --nocapture
```

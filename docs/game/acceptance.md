# 验收协议与交付模板

**验收方法** · [文档导航](../README.md)

[路线图](../history/refactor/world-render-refactor.md) · [S0 基准](../history/refactor/stages/s0-baseline.md)


## 游戏模拟内核

1. 运行 `cargo test --locked -p mc-content -p mc-simulation`，核对[状态键和放置属性](../../crates/mc-content/src/block/state.rs)与[无窗口操作](../../crates/mc-simulation/tests/edits.rs)。改换模型后，几何覆盖可以变化，已注册支撑规则应保持不变。
2. 运行 `cargo test --locked block_commands_and_inspection`，确认图形设备尚未创建时能在临时世界中放置熔炉并读取朝向。上格已有熔炉时不能放门。移除熔炉后再放门，检查上半扇应返回下格坐标、朝向和开关。命令必须拒绝直接放置成员或写入未就绪区域。
3. 运行 `cargo test --locked support_loss_commits` 和 `cargo test --locked stale_neighbor_cancels`。前者覆盖多区块修改、写入失败和重开，后者模拟某个相邻格的持久状态已经变化。两种失败都不能发布部分结果。
4. 运行 `cargo test --locked multi_cell` 验证[跨段和跨区块操作](../../src/world/database/runtime/tests/multi_cell.rs)。检查 `y=15/16` 的门只建网一次，两半均可操作，开关同步改变碰撞，重开后保持。长凳横跨 `x=-1/0` 或 `z=-1/0`，第二个区块写入失败时两侧都不变。取样与检查返回根，相邻放置从命中格计算。跨界火把需覆盖两种区块恢复顺序。
5. 运行 `cargo test --locked rejects_orphans`，核对只有根或只有成员的存档即使段校验和正确也会拒绝。运行 `cargo test --locked world::scene` 检查固定场景对占格、世界高度和状态键的限制。
6. 运行 `cargo test --workspace --locked`，核查游戏行为、工厂和实验室的依赖边界。后续阶段的反例见[内核验收表](simulation.md#实施与验收)。

### 熔炉、背包与恢复

1. 运行 `cargo test --locked -p mc-simulation --test furnace` 和 `cargo test --locked furnace_panel_and_fixed_steps`。比较相同操作在每秒 1、30、144 帧下的槽位、余火与加工步数，另测长帧、输出满、原料取空和背包容量。
2. 运行 `cargo test --locked gameplay` 和 `cargo test --locked database::containers`。检查离开计时区后仍驻留、卸载、折返和重开四种情况。跨区块两台炉子同时出料时令第二条更新失败，两台都应停在第 99 步。恢复写入后再推进一步，两台各有一块玻璃。错根、损坏记录和非法计时都应拒绝加载或恢复。
3. 用未占用的名字执行 `minecraft new kiln --seed 42 --height 512 --algorithm superflat` 和 `minecraft play kiln`。放置熔炉，输入 `/give sand 2`、`/give jungle_log 1`，右键开炉，右键依次投入两栈。首件完成前退出，执行 `minecraft backup kiln` 并记下编号。重开后等燃尽并取走产物，`/bag` 应显示 `1 GLASS X2`。退出后检查空炉不再占用 `block_entities` 记录。
4. 执行 `minecraft restore kiln --snapshot <编号>`，核对炉内两份沙子、原来的计时和空背包。再用命令返回的恢复前快照编号恢复，确认背包中有两块玻璃，炉内为空。每次恢复前都要退出游玩会话。
5. 有离屏图形设备时运行 `cargo test --locked furnace_gpu -- --ignored --nocapture`。测试固定种子 42、午夜、增强光影、关闭太阳阴影、回退材质和 800×450 分辨率。相机为 `(32.5,7,35)`，偏航 0、俯仰 −0.2 弧度。[测试](../../src/render/local_lights/tests.rs)在 `target/furnace-study/` 写出 `cold.png`、`hot.png`、`panel.png`、`mask.png`、`out.png`，分别对应空炉、燃烧、开面板、只保留材质自发光和燃尽。任一 RGB 通道相差超过 10 计为变化像素。材质和局部灯应各改变超过 10 个像素，开面板超过 100 个，燃尽与空炉之间为零。

## Blender 方块资产

以下为内置 GLB、制作工具和场景检查。标准原件往返、PNG 编译、模型引用与发行另按[分步验收](asset-protocol.md#实施顺序与验收)执行。插件和游戏仓库独立，游戏测试不要求安装 Blender。

1. 运行 `cargo run --locked -- roster --output <临时目录>/assets/pbr/materials.sqlite`。重复同步保留已有材质和面绑定，模型名单与游戏状态一致。运行 `cargo run --locked -- models` 校验内置模型，再用 `cargo run --locked -- models crates/mc-content/models/door.glb` 校验单个文件。传入缺失或损坏的 GLB 时命令必须返回非零状态。
2. 按[插件发布验收](#blender-插件发布)比较重新导出的几何与材质语义；只对入库后未改动的原件要求逐字节一致。隐藏框保持根空间坐标，未绑定补光不进入资产。整格碰撞的凹网格应保留炉膛，切石机的选取范围可高于其底座碰撞。门的四向开关与长凳的四向预览都须在声明的占格内。
3. 在独立资产目录以相同相机、种子、时间和 `--no-post` 对照默认材质与测试材质库。检查近景模型顶点、投影和逐面材质，记录绑定面、回退面、隔离包数、实际提交量与共享页占用。`models` 命令不安装外部 GLB；用 v2 资源包和 `MC_RESOURCE_PACK` 在同一构建上对照。
4. 在命名世界同一段内放四个朝向的熔炉。用 `/inspect` 核对炉口朝向，退出重开再查。`furnace_direction_survives_a_real_save_and_reopen` 覆盖此流程。非法键 `furnace[facing=up]` 必须拒绝。
5. 切换同一支火把的落地和四面挂墙姿态，核对与支撑面接触、头部点灯和斜向选取。程序只改变一个实例的 `body` 与 `flame`，同页其他实例保持原状。`local_lights` 的离屏测试验证动作与遮罩改变不重建地形，区块卸载应释放临时控制。
6. 运行 `minecraft play --map door-study`，从门的上下两格试验开关、取样和拆除。使用下列命令记录近景。场景包含打开和关闭的同款门、中柱的墙挂火把及两台熔炉。固定三秒只用于观察近景，远景收敛另测。

```bash
MC_LIGHTING=enhanced minecraft capture --map door-study --seed 42 \
  --camera 8.5,16.62,12.5,0,-7.5 --time noon --resolution 960x540 \
  --wait 3 --no-post --output captures/door-study.png
```

### Blender 插件发布

独立插件仓库使用 6.0，游戏仓库先执行 `cargo build --release --locked`。在插件仓库中将 `GAME` 设为可信的 `target/release/minecraft` 绝对路径，`MODELS` 设为游戏仓库的 `crates/mc-content/models/` 绝对路径。使用未占用的输出目录。以下 `python` 指提供 Blender 5.1.2 后台 `bpy`、内置 glTF 模块和 SQLite 序列化支持的解释器；用 Blender 命令行的等价写法见插件 README。

```bash
python3 -m unittest discover -s tests -v
python3 scripts/package.py
python tests/blender_integration.py --game "$GAME" --models "$MODELS"
python scripts/build_examples.py --game "$GAME" --models "$MODELS" --output dist/blocks --all-models
python scripts/build_examples.py --game "$GAME" --models "$MODELS" --output dist/examples
"$GAME" pack check --combine dist/blocks/assets/pbr/materials.sqlite
"$GAME" pack export dist/blocks/assets/pbr/materials.sqlite out
```

1. 用打包后的插件重开工程副本，确认母库和游戏包均指向副本内部。完整工程 36 个定义，示例工程 8 个定义、8 个 GLB 草稿，其中 6 个已登记。完整包应有 36 个 GLB 和 42 张 PNG。按节点和材质比较三角形绕序、逐角 UV、轴心、根空间框、灯附着目标与参数，允许浮点舍入及图元重排。核对 16、32、64、128 四档图片的行序、透明像素下 RGB、法线、ORM、发光与中性值。
2. 逐个比较 `out` 文件和 `sqlar.data`。在示例副本把 `stone` 的网格分配给 `edge` 并发布当前定义，运行 `"$GAME" pack export-model out-edge models/blocks/stone.glb dist/examples/assets/pbr/materials.sqlite`。应得到 GLB 及基础色、法线、ORM、发光四张 PNG。让 Khronos glTF Validator 按相对路径读依赖，再在未启用 MC PBR 的 Blender 导入，确认贴图齐全。只有具名槽的模型不应凭名字附送图片。
3. 把半高碰撞的草稿改为已登记的整格方块，或在 WAL 中提交缺图绑定，再尝试发布。校验应定位原因并保留上一个已提交版本。模拟 SQL 写入失败、导出器中断，核对无半批原件、临时对象或损坏的旧草稿。缺少配套母库时不能用起始色覆盖已发布套装。
4. 用独立目录和工程副本另建包重发，核对原 `.blend`、母库、旧游戏库的哈希均未改变。固定 `door-study` 机位分别显式指定阶段二对照包、重发包和新示例包，记录绑定面、隔离数、图层与逐像素差异。软件渲染和后台脚本不代替桌面操作、真实显卡或美术验收。

### v2 模型与引用

1. `cargo test --locked -p mc-content block::catalog` 核对所有姿态的交互约束、绑定灯、材质因子与不支持的特性。`cargo test --locked texture::v2::tests` 核对模型覆盖、面清空、读快照、整包隔离、显式包报错、失败后重试和带依赖导出。
2. 在独立目录放好 `assets/scenes/`。准备 `base.sqlite`（含 `textures/timber/basecolor.png`、`textures/walnut/basecolor.png`）和 `override.sqlite`（含内置长凳及修改后的门）。门的 `timber` 材质显式引用 `../../textures/walnut/basecolor.png`，另嵌入一张自发光 PNG。用 `minecraft pack check --combine base.sqlite override.sqlite` 检查，再用 `minecraft pack export-model out models/blocks/door.glb base.sqlite override.sqlite` 导出。应只有门和胡桃木基础色两个原件，分别与输入逐字节相同。缺失底包应失败且不创建输出目录。
3. 先在无包目录用上面的 `door-study` 命令截图，再将底包放进 `assets/pbr/` 并设置 `MC_RESOURCE_PACK` 指向覆盖包，换输出名复拍。对照场景改用 `--map grass-parallax --camera 8,33,17,14,-27`，其余参数保持一致。记录任一 RGB 通道绝对差超过 10 的像素数；三秒固定等待不能证明远景已收敛。另跑[熔炉离屏检查](#熔炉背包与恢复)。

### v2 名单与发行

1. 运行 `cargo test --locked texture::roster`、`cargo test --locked texture::v2::tests::release` 与 `python3 -m unittest tools.test_package_release`。在空目录运行 `minecraft roster --output base.sqlite`，导入[模型与引用](#v2-模型与引用)的底包原件，按[逐面绑定示例](materials.md#名单与面绑定)设置配对。再次同步，确认 SQLAR 原件、面绑定、显式清空和旧排序不变；`model_roster` 应与当前状态一致。
2. 从仓库根目录执行 `python3 tools/package_release.py --pack <底包.sqlite> --pack <覆盖包.sqlite> --output <临时目录>/game.zip`。让写入程序保持 WAL 连接，提交一个尚未检查点落盘的绑定。应按传入顺序校验 `0000.sqlite`、`0001.sqlite`，不引入本机 `assets/pbr/` 或 `MC_RESOURCE_PACK`。自动化测试会在构建中和校验后修改源库，逐字节比较检查过的快照与 ZIP 条目。
3. 解压到新目录，在不含 `assets/` 的其他工作目录运行解包程序的 `models`、`pack check --combine <解包目录>/assets/pbr/0000.sqlite <解包目录>/assets/pbr/0001.sqlite` 及门场景截图。检查快照有已提交的绑定、无旁路日志依赖，包内仅有指定快照、程序、场景和字体许可。用 `pack export-model` 再次比对原件。
4. 保留成功 ZIP 的哈希。分别用 v1、`kind=library`、带草稿表的包、无效绑定及缺底包的覆盖包重新发布，命令均须失败且旧 ZIP 哈希不变。单独自动发现 v1 应报警、隔离并使用内置回退；显式指定 v1 启动应在创建设备前失败。用 `roster` 和 `pack import` 写入旧库也应失败，原库哈希不变。
5. 用同一份 release 程序、同一机位各测无包、单包、多包。启动日志记录入选来源、隔离数、外部 PNG 读取量、编译套数、四张数组含 mip 的估算字节和素材准备耗时。`capture startup: first_submit_ms` 从 CLI 启动准备开始算到首帧提交返回，包含资源、设备和场景初始化，不是 GPU 完成时间。Linux 下可用 `/usr/bin/time -v` 记录整个进程的峰值 RSS。固定等待时长不保证远景收敛，一次观测不用于比较性能优劣。

## 重复测量

| 场景 | 执行方式 | 核心观测 |
|---|---|---|
| A 初生 | 42、999，固定 `0,300,0,0,-15`，冷/热各三次 | 首张可绘帧、粗覆盖、精度收敛、空洞 |
| B 匀速飞行 | 记录相机轨迹，沿 X 以 64 方块/秒飞行 60 秒，反向返回。固定时刻 | 帧时间长尾、缓存复用、上传与释放 |
| C 边界振荡 | 横跨 LOD 阈值和负坐标原点，反复转向 180°，上下穿越 Y=32/64 | 重建次数、裂缝、Hi-Z 误剔除、AO 接缝 |
| D 高空 | 2048 世界升至 Y=1800，俯视后平视，向远处瞬移再返回 | 远裁剪面、高差、浮岛底面、过期任务 |
| E 材质与光照 | `grass-parallax`、`occlusion-test` 和补充场景，固定正午、日落与夜间 | 法线方向、裁剪、阴影切分、暗部层次 |
| F 饱和与恢复 | 限制队列、模拟缓存写失败、迟到结果、上传额度不足，解除限制 | 有界内存、最终收敛、精度单调、旧网格释放 |
| G 薰衣草田 | [S3.5](../history/refactor/stages/s3-5-vegetation.md) 固定花田，冷启动远景、接近、离开、反向重载，按 [S7](../history/refactor/stages/s7-materials.md) 切档 | 实例一致率、重复数、覆盖面积误差、轮廓 IoU、颜色跳变、远景实例数 |

路线回放和覆盖率捕获属于待实现测试能力。优先使用已有 `capture`、`--metrics`、F3、F6 和固定场景，复用相机输入与时间源。人工飞行记录标明不可精确复现。截图对比锁定太阳、分辨率、镜头、种子、资源和收敛条件。时间滤波使用相同历史预热帧数。

## 判定方法

**正确性门槛**。近景真值匹配、已知区域无裂缝、无无效 GPU 访问、无过期结果覆盖、无存档破坏。每阶段执行 `cargo test --locked`。触及命令或资源时执行真实入口。涉及可选 Rerun 时执行 `cargo check --locked --features rerun`，在可用环境运行一次导出。新增测试放入对应现有测试模块。格式和行为变化同步 README、帮助与工具。

**性能目标**。先选定参考机和 1920×1080 画质，固定 VSync 状态。记录原基线和同距离改造结果。以下是目标预算，执行者填写硬件后再锁定发布阈值。

| 指标 | 计算口径 | 初始目标 |
|---|---|---|
| 粗轮廓 T95 | 从世界请求开始，对视锥内目标水平区域按固定面积网格采样。已有可绘父级或已确认空的点占比首次连续 10 帧 ≥95% | 4096 半径冷启动 ≤3 s，另记进程启动耗时 |
| 精度收敛 | 所需叶节点和过渡边达到目标精度，静态需求无有效待办 | 记录 T99 与全部完成时间，超时列出依赖 |
| 帧时间 | 预热后逐帧记录，静止与移动分别报 P50/P95/P99，三轮取中位值并附范围 | 4096 半径 P95 ≤16.67 ms，P99 ≤33.3 ms。8192 单列 |
| 调度 | 主线程需求更新、派发和收取结果，上传单列 | P95 ≤2 ms，后续争取 1 ms |
| 驻留资源 | 页、区块、快照、退休网格、上传队列和缓冲池分别报峰值与稳态 | 不超配置预算，重复路线后无持续增长 |
| 轮廓质量 | 在参考视域挑选窗口离线生成高精度图，对比地形遮罩边缘最近像素距离，缺失结构另计 | 初始 P95 ≤2 px，重大地貌缺失为零 |

计时与画质分开验证。回归超过基线 10% 时给出复测、原因、收益和处理决定。受限硬件缺测填“待测”。资源压力下优先保留碰撞精度与可绘父级，降低远景细化、远级阴影更新和可选后处理。回退以最近通过验收的阶段为单位，保持持久化副本可恢复。

## 每阶段提交给维护者的记录

```markdown
### S_  阶段名称 / 提交号 / 日期
- 实现范围与涉及路径
- 与本设计不同的选择、依据和可复现对照
- 数据格式及现有世界处理结果
- 环境、完整命令、通过/失败/忽略的用例数
- 对照图、原始指标文件和未通过场景
- 剩余风险、恢复方式和下一阶段依赖

| 指标 | 基线 | 改后 | 变化 | 目标 | 结论 |
|---|---:|---:|---:|---:|---|
| P95 帧时间 ms | | | | | |
| P99 建网任务 ms | | | | | |
| T95 覆盖 s | | | | | |
| CPU/GPU 峰值 MiB | | | | | |
| GPU 阴影/主通道 ms | | | | | |
| 裂缝、漏面、过期发布次数 | | | | 0 | |
| 花田覆盖偏差（百分点） | | | | ≤5 | |
| 主花田轮廓 IoU | | | | ≥0.90 | |
| 植株位置与外观一致率 | | | | 100% | |
| 远景单株生成数 | | | | 0 | |
```

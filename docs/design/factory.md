# 组装工厂的代码设计

**现行设计** · [文档导航](../README.md) · [开发原则](../dev/workflow.md) · [命令与按键](../tools/factory.md) · [项目架构](../architecture.md)

`factory/` 存放独立研究程序和工厂共用库，没有自己的清单、入口或运行时。**每项独立研究是一个 Cargo 包。** 各程序自己选择依赖、实验条件、交互方式和验收标准。它们可以复用稳定输入和显示库，不能引用其他研究的候选实现。

## 代码入口

| 要改的东西 | 从这里开始 |
| --- | --- |
| 各程序的启动与命令 | [光照](../../factory/lighting/src/main.rs) / [命令](../../factory/lighting/src/cli.rs)、[碰撞](../../factory/collision/src/main.rs) / [命令](../../factory/collision/src/cli.rs)、[自然场](../../factory/nature/src/main.rs) / [命令](../../factory/nature/src/cli.rs) |
| 可选的窗口、输入转发、基础绘图和 PNG 输出 | `mc-view` 的 [Panel 与 GpuPresenter](../../factory/mc-view/src/lib.rs)、[画布](../../factory/mc-view/src/canvas.rs)、[截图](../../factory/mc-view/src/capture.rs) |
| 自然场通道与调参、键鼠、地图 | [workstation.rs](../../factory/nature/src/workstation.rs)、[fields.rs](../../factory/nature/src/fields.rs)、[canvas.rs](../../factory/nature/src/canvas.rs) |
| 碰撞场景、实际查询、几何参照与比较 | [sweep.rs](../../factory/collision/src/sweep.rs) 的 `CASES`、`Sweep`、`Record` |
| 碰撞参数、重放、检查与投影 | [session.rs](../../factory/collision/src/sweep/session.rs)、[panel.rs](../../factory/collision/src/sweep/panel.rs) |
| 反例、回放与离屏一致性 | [tests.rs](../../factory/collision/src/sweep/tests.rs) |
| 光照候选核心 / 游戏稳定核心 | [工厂 core](../../factory/lighting/src/core/mod.rs) / [游戏 lighting_core](../../src/render/lighting_core/mod.rs) |
| 三维输入、网格、体素缓存与光源 | [fixtures.rs](../../factory/lighting/src/frame/fixtures.rs)、[mesh.rs](../../factory/lighting/src/frame/mesh.rs)、[volumes.rs](../../factory/lighting/src/frame/volumes.rs) |
| 工厂帧、计时和交互 | [frame.rs](../../factory/lighting/src/frame.rs)、[renderer.rs](../../factory/lighting/src/frame/renderer.rs)、[timing.rs](../../factory/lighting/src/frame/timing.rs)、[view.rs](../../factory/lighting/src/frame/view.rs) |
| 局部光对照、逐像素计数、射线分布和热力图 | [options.rs](../../factory/lighting/src/frame/options.rs)、[local_lights.wgsl](../../factory/lighting/src/core/local_lights.wgsl)、[metrics.wgsl](../../factory/lighting/src/shaders/metrics.wgsl)、[metrics.rs](../../factory/lighting/src/frame/metrics.rs) |
| 三维占用摘要、预判、DDA 核对和报告 | [occupancy.rs](../../factory/lighting/src/core/occupancy.rs)、[occupancy.wgsl](../../factory/lighting/src/core/occupancy.wgsl)、[audit.wgsl](../../factory/lighting/src/shaders/audit.wgsl)、[audit.rs](../../factory/lighting/src/frame/audit.rs) |
| 原始 DDA 路径上的区域占用与读取估算 | [path.rs](../../factory/lighting/src/frame/path.rs)、[path_tiles.wgsl](../../factory/lighting/src/shaders/path_tiles.wgsl)、[手算对照](../../factory/lighting/src/frame/path/tests.rs) |
| 光照分量、材质受光与最终显示 | [frame.wgsl](../../factory/lighting/src/shaders/frame.wgsl)、[light.wgsl](../../factory/lighting/src/core/light.wgsl)、[post.rs](../../factory/lighting/src/frame/post.rs)、[post.wgsl](../../factory/lighting/src/core/post.wgsl) |
| 独立射线、打包、着色器组装与地址对照 | [rays.rs](../../factory/lighting/src/rays.rs)、[scene.rs](../../factory/lighting/src/scene.rs)、[layout.rs](../../factory/lighting/src/layout.rs)、[shader.rs](../../factory/lighting/src/shader.rs)、[trace.rs](../../factory/lighting/src/trace.rs) |

## 一次实验，几种读法

```text
场景预设 + 覆盖参数 → Sweep → mc-content 碰撞框 → Parry 扫掠与逐轴区间参照 → Record
Record + 手算预期 → check
Record + 探针位置 → inspect / view / capture
```

1. **条件由工位提供。** 场景给出初值，再应用命令行覆盖。轨迹高度等实验条件改变时重新查询；记录保留实际使用的输入。重放命令包括覆盖值，不只记场景名。
2. **计算不依赖窗口。** `Record::run` 用同一份几何分别求实测和参照。保留二者，不用参照修补实测。`check` 还要和独立手算的预期核对，首次偏差即停止。空形状是合法的无障碍输入，查询不支持或形状超出工位能力则报错。
3. **探针不是操作。** `Session` 的播放、暂停、跳转只改变观测位置，不重跑扫掠。帧间隔只决定播放速度；探针能越过首次接触，展示的是请求轨迹，不是物体已经穿墙或被求解器挡住。自然场则按自己的时间和采样范围查询。
4. **显示是末端。** `Panel::input` 解释键鼠，`tick` 决定是否继续刷新，`draw(&self)` 只读绘制。自然场和碰撞的窗口与 PNG 共用 `draw`，文本报告与固定对照不初始化 GPU。光照的窗口与 PNG 共用 `picture` 离屏渲染，窗口只展示最近一次结果。暂停时窗口等待输入，不空转。

## 光照工位的对照方法

**问题：复杂场景里哪些表面收到哪些光，代价出在哪个环节？** [光照工位](../tools/factory.md#体素光照工位)默认走三维帧。改变算法、采样、光源选择、材质受光或编码都属于实验；地址对照只是定位问题的一把尺。

### 性能与表现两条路线

两条路线共用场景、机位、时间、候选核心与输出，不维护两套渲染器。区别在于**什么结果允许改变**，不是 CPU 与 GPU 的分工。

| 路线 | 固定什么 | 改什么 | 怎样验收 |
| --- | --- | --- | --- |
| 性能 | 受光规则、材质、显示参数和参考画面 | 布局、遍历、剔除和复用 | 先核对透射与像素，再用同设备无探针 `bench` 比较耗时和资源代价 |
| 表现 | 场景、机位和未研究的环节 | 光源与遮挡模型、间接光、材质响应或后处理，每次选一项 | 用[分量图和最终图](../tools/factory.md#光影表现对照)说明哪里变了，由开发者判断目标效果，同时记录新增耗时 |

例如把点光源硬阴影改成有宽度的半影，是改变光照模型。先保留一份可重放的参考图，再研究怎样用较少采样复现它。若近似会改变画面，先明确允许的误差和不能出现的漏光、闪烁等现象，不能只凭帧时间判定通过。已验收的新效果可以成为下一轮性能对照的基线。

### 独立演化与移植

| 边界 | 包含 | 不包含 |
| --- | --- | --- |
| 复用输入 | `mc-terrain` 的地形页与坐标、`mc-content` 的模型几何、灯参数和介质属性、昼夜周期 | 游戏世界实例、渲染器、游戏目录中的 WGSL |
| 可替换核心 | 太阳与级联矩阵、日照色板、[分段选灯](../../factory/lighting/src/core/bins.rs)、[CPU 与 GPU 寻址](../../factory/lighting/src/core/layout.rs)、局部遮挡与透射、环境光、直射、高光、后处理公式 | 窗口、世界发布、GPU 资源分配、命令行、探针缓冲与报告 |
| 工厂宿主 | 构造快照和接收面、完整打包、独立资源绑定、分量显示、计数和计时 | 游戏的增量调度、材质包、存档与玩家交互 |
| 游戏宿主 | 读取已发布页、脏页更新、实际材质与天气、绑定和提交、游戏回归测试 | 工厂预设、替身、调参面板、实验记录 |

`factory/lighting/src/core/` 和 `src/render/lighting_core/` 是两个普通目录，各自的 `mod.rs` 只装配本目录的实现。它们**允许不同**。工厂可以增加子文件、修改数据结构或改变接口，游戏仍可单独编译；工厂的对照测试不要求两个目录随时相等。修改核心时不要从外面反向引用宿主，宿主负责提供输入、调用入口和消费结果。两边的验收测试都在替换目录之外。

移植单位是核心目录，不是分支、整个工位或若干手选函数。先在工位固定输入验收，确认目标目录没有待保留的改动，再[预览和执行目录替换](../tools/factory.md#移植光照核心)。接口有变化就人工调整调用端和绑定；不生成兼容层。游戏仍需独立做[光影验收](lighting.md#验证)，尤其是实际资源布局、跨页编辑和帧时间。

### 帧级观测

1. **输入和绘制。** 固定方块快照、相机、时刻和分辨率，提取模型灯、选出每个接收段的候选灯、生成局部遮挡与日光透射缓存。白天可渲染四级太阳深度，玻璃不写入。普通帧绘制不透明面、天空和排序的玻璃，再由 HDR 做泛光、接触遮蔽和色调映射。调试通道直接输出所选量。
2. **诊断。** 同一受光函数的观察点可接空操作、计数或地址记录。计数帧将单次片元的局部工作量、透射结果与日光统计、局部射线长度分布分别写入三个整数附件。深度测试保留同一最近不透明面，不把过绘、混合层或天空加入统计。`inspect` 逐像素校验后按 64 位整数求和；热力图读取相同附件，按固定色阶显示，不是硬件缓存计数。
3. **计时。** 普通帧不编入工厂计数器和地址记录。用 GPU 时间戳分别量阴影、场景、后处理和首尾总跨度，区分静态复用与强制重绘。CPU 单列一次构造快照、网格、缓存和分灯的耗时，不是游戏的增量更新成本。
4. **限制。** 固定机位、单采样、方块底色和简化材质，不加载完整材质包，不模拟流式发布、动态实体、云雾、远景 LOD 或游戏帧调度。对照图与数据供开发者判断，不是游戏截图或游戏 FPS。

### 局部光对照的不变量

- **只改变要测的计算。** 保留同一份灯引用、体素掩码、占用摘要和日光数据。`LOCAL_GLASS_FILTER` 与 `LOCAL_OCCLUSION` 是默认开启的 WGSL 管线常量，由工厂宿主对普通表面和诊断片元使用相同配置。关闭过滤不移除玻璃格，只跳过光学厚度和边框计算；关闭遮挡还跳过高度摘要查询和 DDA，仍筛灯并累加受光。关闭整个局部受光则不进入选灯循环，不影响模型自发光。
- **先分流，再分类。** 通过距离、法线和贡献筛选的引用分为未遍历与实际 DDA。后者按最终透射率分为全零、部分衰减、无衰减，穿过玻璃又撞墙只算全零。每条 DDA 结束时按实际逻辑读取次数入桶并清零，包括提前退出和零次读取；未遍历的引用不入桶。
- **计数不得溢出。** 每像素各结果与各桶的上界是[每段选灯上限](../../factory/lighting/src/core/bins.rs)，可在一个 16 位分量中装两个字节计数。逐格读取总数单独占一个 16 位分量。改变上限、缓存边长或遍历方式时须复核[位宽和分桶约束](../../factory/lighting/src/frame/metrics.rs)。桶内射线数之和必须等于 DDA 次数，总读数必须落在各桶允许的范围内。

### 三维遮挡预判

[预判核对模式](../tools/factory.md#三维遮挡预判)只回答「哪些原本需要 DDA 的线段能提前确定结果，证明它要查多少数据」。沿用[固定区域和体素遍历的思路](../research/README.md#已采用的技术参考)，但预判检查的是两端格子围出的整盒，不是再跑一条粗 DDA。

1. **同一快照，两种表示。** 宿主把局部缓存坐标下的掩码同时交给原打包器和候选核心。核心按立方区域存两张位图，第一张标记半砖和整格实体，第二张标记玻璃和整格实体。按位或得到一切可能影响透射的格，按位与只得到整格实体。摘要不依赖原体素的地址布局，也不读取日光缓存。
2. **只接受充分条件。** 在原同高度快速排除之后，取已偏移的起点格和灯心格，逐区域裁出与整数包围盒重叠的部分。除灯自身格外全空才能判畅通。对每个轴，只把严格位于两端之间的格层列为候选；盒内任一非整格实体都排除它所在的三张截面。扫完后若仍有完整实心截面，线段必穿过它，才判阻断。若已见非空且候选截面全被排除，可提前判未知。端点越界、跨度超过[查询上限](../../factory/lighting/src/core/occupancy.wgsl)也回退，不裁短射线。
3. **预判不参与受光。** 只在核对帧绑定摘要。DDA 前记录预测，DDA 后逐射线对照 RGB 全一或全零；部分衰减不能判作畅通或阻挡。第四个整数附件随同原计数接受深度测试，保留判定、误判、潜在可省读格数与摘要查询次数。三个去向之和必须等于原 DDA 次数。`lighting check` 还对照同设备无预判帧的全部原始计数；[专项测试](../../factory/lighting/src/frame/audit/tests.rs)覆盖跨区域单孔、光源自身、半砖、玻璃、越界和故障注入。

### 沿路径统计空区

[路径模式](../tools/factory.md#沿路径统计空区)不判定整条线段。它问的是：若仅在整块为空时跨过该块，原本执行的读格里有多少能省？借用[分级网格的对齐方式](../research/README.md#已采用的技术参考)，没有实现另一条 DDA。

1. **占用条件。** 工厂从同一份局部掩码为每个指定尺寸生成独立位图。每区一位，任一非零掩码都置位，包括离开射线的障碍、半砖、玻璃和有掩码的灯自身。位图不按射线挖孔。原始 DDA 不读光源格，不计入可省读取。
2. **沿原路径计数。** 核心只把实际读取的格坐标和掩码交给观察点。每条射线首次读格或换区时查询一次位图，区内复用结果。直线在每个轴上单调，不会离开后再返回同一区域。零长度步、越界段、撞墙后的剩余路径和既有快速排除不产生查询。空区内读到非零掩码必须报错。
3. **按像素核对。** 同一快照先跑普通计数帧，每个边长再跑一帧，避免把全部射线回读到 CPU。四个整数附件分别保留长度分布（两个空闲高位标记可见和错误）和三个长度组的读格、查询、空区、可省读格。逐像素与基线核对可见性、长度桶和总读格；边长 `e` 的区域至多穿过 `3(e−1)` 个内部格面，因而每次进入后最多读 `3e−2` 格。嵌套区域变大时，查询次数、空区次数和可省读格数都不能增加。

### 射线级观测

显式 `--case` 用手给的格子和射线跳过光栅化与筛灯，复用**工厂自身**的 [DDA 与局部光](../../factory/lighting/src/core/local_lights.wgsl)、[太阳透射](../../factory/lighting/src/core/transmission.wgsl)和[寻址](../../factory/lighting/src/core/layout.wgsl)。先在帧里确认问题，再在这里隔离单个因素。

| 缓存 | Linear（生产基线） | Brick | Morton |
| --- | --- | --- | --- |
| 局部遮挡 | 每个 XZ 页内按列连续存竖直字 | 同一高度字层内按 4×4 列分砖 | 页内按 16³ 段，交错 X、Z 的低位和竖直字层的一位，再交错 X、Z 剩余位 |
| 太阳透射 | X 最快，依次 Z、Y | 4³ 砖内依次按 X、Z、Y 排列 | 16³ 段内交错 X、Z、Y，段间线性排列 |

局部遮挡仍用每字八格的竖直打包，页连续；太阳仍每字十格，先排索引再跨砖打包，不补齐每砖尾部。只在局部二次幂域交错位，不对整个非二次幂体积编码。[全域单测](../../factory/lighting/src/rays/tests.rs)逐格检查槽位无重复、无空洞和页归属。

1. **正确性。** 固定探针覆盖空气、实体、半砖上下、光源自身、负向跨字、跨页、玻璃内部起射和边框。例：穿过两整格红玻璃，RGB 应是单格透射率逐通道平方；在末格中点起射则开平方。手算允许各分量绝对误差 `1e-4`。同设备的三种布局逐射线输出必须有限且数值相等，不能用颜色均值掩盖错格。
2. **访存。** `inspect` 用[独立插桩](../../factory/lighting/src/trace.wgsl)记录每次索引读取的格坐标和字地址，逐步比对路径与 Rust 打包地址，输出再对照无探针原布局。按绑定基址 64 字节对齐、保留真实表头偏移建模。单射线去重衡量沿途复用；分组按第几次读取去重，估计同时访存的集中程度。不模拟真实子组宽度、指令调度或缓存驻留。
3. **耗时。** `bench --case` 不编入地址探针，只给计算 pass 两端写时间戳，换算为微秒；输入生成、上传、结果回读和计时查询解析均在区间外。CPU 单列从稀疏格清单构建缓冲的耗时。不凭地址覆盖更换游戏布局。

## 碰撞工位的第二把尺

只测边长固定、姿态不变的轴对齐箱体。起点是中心 `p`，位移 `d` 的单位是格，参数 `t ∈ [0,1]` 是整段比例，不是秒。静止方块的最小角在 `(0,8,0)`，从[方块状态](../../crates/mc-content/src/block/state.rs)取实际碰撞框，不用选取框、占格或显示网格。

- **实测**：将 `d` 作为单位时间内的速度，静止箱速度为零。Parry 查询上限为 1，目标间距为零，开始已重叠也报告。报告中的法线是静止箱的外法线；本工位没有旋转。保留 Parry 默认特性，锁定版本的箱体分派需要 `alloc`。
- **参照**：沿每个轴把障碍 `[lo, hi]` 向外扩张移动箱半边长 `r`，求 `lo-r ≤ p+t·d ≤ hi+r` 的时间区间。负向运动交换两端；零速度轴在区间内就不限制时间，在区间外则全程无解。用双精度把三轴区间与 `[0,1]` 取交集，下界是首次接触。闭区间保留刚好擦边和终点接触。来源见[技术参考](../research/README.md#已采用的技术参考)。
- **判据**：命中与否必须一致，未收敛不能通过。命中时分别检查时间比例误差和中心位置各分量的误差，界限在 [sweep.rs](../../factory/collision/src/sweep.rs)。它们是工位验收阈值，不是放大碰撞框的余量。两条路径共用内容定义，不能据此证明模型的框本身正确。

手算基准：边长 `0.5`，从 `(-1,8.5,0.5)` 沿 `+X` 移动 3 格。石头的 X 区间为 `[0,1]`，中心进入 `[-0.25,1.25]` 的时间为 `[0.25,0.75]`。因此两个端点都分离，首次接触中心却在 `x=-0.25`。移除石头后整段无接触。把箱底升到石头顶面，接触不等于穿入；再升 `1/16` 格则应全程分离。

## 什么时候扩展工厂

新研究直接建 `factory/<名称>/Cargo.toml` 和 `factory/<名称>/src/main.rs`，包名和程序名与目录名一致。[根工作区](../../Cargo.toml)按 `factory/*` 收录，不需要改其他程序。先写无窗口输入、第一条可手算的判据和失败输出，再决定是否接入 `mc-view`。观察工具不能持有研究状态、命令表或候选核心。

同一研究内的不同观测方式不另起程序。`nature` 的三个视图共享一组试调参数，切换视图才能直接检查气候变化怎样传到地表。`lighting` 的性能与表现对照使用同一个候选核心。新增需要独立演化和验收的模块时则另建程序，不往这些程序的命令表里加入口。

将来验证固定步实体时，区分**推进一步**和**翻看已有一步**。到那时才需要真实的有序输入、步号和事件记录，不把本工位的连续比例强制作为公共时间。只有已经稳定、需要共同维护的能力才提取为共享模块；手工布局、参照计算、故障注入和视图留在工厂，游戏不反向依赖工厂。

## 验证与限制

用 `cargo test --locked -p lighting`、`cargo test --locked -p collision` 或 `cargo test --locked -p nature` 单独验收。`cargo test --locked -p space-lab --test boundaries` 检查包边界。共享工作区和锁文件意味着清单必须有效，但单独编译一个程序不检查另一个程序的 Rust 源码。

有计算适配器时用 `cargo test --locked -p lighting -- --ignored` 检查光照结果和地址探针。[碰撞固定对照](../tools/factory.md#连续碰撞工位)只组装一处已知的静止形状，不读取世界、不判断缺页，也不创建实体、处理旋转或决定接触后的滑动。真实体素和实体调度的验收另见[当前进度](../status/progress.md)。

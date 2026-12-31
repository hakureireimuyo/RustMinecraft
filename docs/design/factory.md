# 组装工厂的代码设计

**现行设计** · [文档导航](../README.md) · [开发原则](../dev/workflow.md) · [命令与按键](../tools/factory.md) · [项目架构](../architecture.md)

`factory/` 存放独立研究程序和工厂共用库，没有自己的清单、入口或运行时。**每项独立研究是一个 Cargo 包。** 各程序自己选择依赖、实验条件、交互方式和验收标准。它们可以复用稳定输入和显示库，不能引用其他研究的候选实现。

## 代码入口

| 要改的东西 | 从这里开始 |
| --- | --- |
| 各程序的启动与命令 | [光照](../../factory/lighting/src/main.rs) / [命令](../../factory/lighting/src/cli.rs)、[碰撞](../../factory/collision/src/main.rs) / [命令](../../factory/collision/src/cli.rs)、[自然场](../../factory/nature/src/main.rs) / [命令](../../factory/nature/src/cli.rs) |
| 固定场景的独立输入与判据 | [植被](../../factory/vegetation/src/main.rs)、[选档](../../factory/lod/src/main.rs)、[可见性](../../factory/visibility/src/main.rs)、[运动](../../factory/movement/src/main.rs)、[交互](../../factory/interaction/src/main.rs) |
| 近景建网核心与世界适配器 | [mesh](../../crates/mesh/src/lib.rs)、[游戏世界](../../src/world/mesher.rs)、[离屏验收](../../src/render/cluster/local_update/overlay.rs) |
| 建网工位输入与采集 | [命令](../../factory/meshing/src/main.rs)、[地形](../../factory/meshing/src/scene.rs)、[测量](../../factory/meshing/src/measure.rs)、[全高度参照](../../factory/meshing/src/check.rs) |
| 连续编辑、整理与故障注入 | [帧回放](../../factory/meshing/src/replay.rs)、[分配观测](../../factory/meshing/src/arena.rs)、[失败对照](../../factory/meshing/src/replay/faults.rs) |
| 活动范围共享核心 / 游戏接入 | [activity-core](../../crates/activity-core/src/lib.rs) / [simulation.rs](../../src/world/simulation.rs) |
| 活动范围实验与手算对照 | [命令](../../factory/activity/src/main.rs)、[场景与记录](../../factory/activity/src/experiment.rs)、[判据](../../factory/activity/src/check.rs) |
| 活动范围回放与显示 | [会话](../../factory/activity/src/session.rs)、[面板](../../factory/activity/src/panel.rs)、[回放测试](../../factory/activity/src/tests.rs) |
| 可选的窗口、输入转发、基础绘图和 PNG 输出 | `view` 的 [Panel 与 GpuPresenter](../../factory/view/src/lib.rs)、[画布](../../factory/view/src/canvas.rs)、[截图](../../factory/view/src/capture.rs) |
| 自然场通道与调参、键鼠、地图 | [workstation.rs](../../factory/nature/src/workstation.rs)、[fields.rs](../../factory/nature/src/fields.rs)、[canvas.rs](../../factory/nature/src/canvas.rs) |
| 碰撞场景、实际查询、几何参照与比较 | [sweep.rs](../../factory/collision/src/sweep.rs) 的 `CASES`、`Sweep`、`Record` |
| 刚体碰撞、四元数、角动量和三维回放 | [刚体代码入口](collision.md#代码入口)、[逐步记录](../../factory/collision/src/rigid.rs)、[对照](../../factory/collision/src/rigid/check.rs) |
| 扫掠参数、重放、检查与投影 | [session.rs](../../factory/collision/src/sweep/session.rs)、[panel.rs](../../factory/collision/src/sweep/panel.rs) |
| 反例、回放与离屏一致性 | [tests.rs](../../factory/collision/src/sweep/tests.rs) |
| 光照共享核心 / 两端的着色器装配 | [lighting-core](../../crates/lighting-core/src/lib.rs) / [光照工位](../../factory/lighting/src/shader.rs)、[游戏](../../src/render/pipeline.rs) |
| 三维输入、网格、体素缓存与光源 | [fixtures.rs](../../factory/lighting/src/frame/fixtures.rs)、[mesh.rs](../../factory/lighting/src/frame/mesh.rs)、[volumes.rs](../../factory/lighting/src/frame/volumes.rs) |
| 光影包的光级、受光和显示 | [光场](../../crates/voxel/src/light.rs)、[角点采样](../../factory/lighting/src/frame/lightmap.rs)、[受光](../../crates/lighting-core/src/reference/surface.wgsl)、[显示](../../crates/lighting-core/src/reference/display.wgsl) |
| 参考管线入口与原包样本核对 | [地表](../../factory/lighting/src/shaders/lightmap.wgsl)、[后处理](../../factory/lighting/src/shaders/reference_post.wgsl)、[固定输入](../../factory/lighting/src/shaders/reference_probe.wgsl)、[数值与像素核对](../../factory/lighting/src/frame/reference.rs) |
| 工厂帧、计时和交互 | [frame.rs](../../factory/lighting/src/frame.rs)、[renderer.rs](../../factory/lighting/src/frame/renderer.rs)、[timing.rs](../../factory/lighting/src/frame/timing.rs)、[view.rs](../../factory/lighting/src/frame/view.rs) |
| 远山投影、换档、转身与整分钟对照 | [实验与判据](../../factory/lighting/src/frame/mountain.rs)、[山体](../../factory/lighting/src/frame/mountain/ridge.rs)、[GPU 探针](../../factory/lighting/src/frame/mountain/probe.rs)、[固定受影面](../../factory/lighting/src/shaders/receiver.wgsl) |
| 独立太阳投影、分层山洞与分块开销 | [投影建网](../../crates/mesh/src/shadow.rs)、[缓冲更新与参照](../../factory/lighting/src/frame/mountain/proxy.rs)、[自然地形分块](../../factory/lighting/src/frame/mountain/proxy/natural.rs) |
| 局部光对照、逐像素计数、射线分布和热力图 | [options.rs](../../factory/lighting/src/frame/options.rs)、[local_lights.wgsl](../../crates/lighting-core/src/local_lights.wgsl)、[metrics.wgsl](../../factory/lighting/src/shaders/metrics.wgsl)、[metrics.rs](../../factory/lighting/src/frame/metrics.rs) |
| 局部掩码字打包、复用和逐像素核对 | [核心寻址](../../crates/lighting-core/src/layout.rs)、[工厂打包与组别](../../factory/lighting/src/layout.rs)、[words.rs](../../factory/lighting/src/frame/words.rs) |
| 三维占用摘要、预判、DDA 核对和报告 | [occupancy.rs](../../crates/lighting-core/src/occupancy.rs)、[occupancy.wgsl](../../crates/lighting-core/src/occupancy.wgsl)、[audit.wgsl](../../factory/lighting/src/shaders/audit.wgsl)、[audit.rs](../../factory/lighting/src/frame/audit.rs) |
| 静态可见性生成、查询与边界测试 | [visibility.rs](../../crates/lighting-core/src/visibility.rs)、[visibility.wgsl](../../crates/lighting-core/src/visibility.wgsl)、[边界测试](../../crates/lighting-core/src/visibility/tests.rs) |
| 原始 DDA 路径上的区域占用与读取估算 | [path.rs](../../factory/lighting/src/frame/path.rs)、[path_tiles.wgsl](../../factory/lighting/src/shaders/path_tiles.wgsl)、[手算对照](../../factory/lighting/src/frame/path/tests.rs) |
| 光照分量、材质受光与最终显示 | [frame.wgsl](../../factory/lighting/src/shaders/frame.wgsl)、[light.wgsl](../../crates/lighting-core/src/light.wgsl)、[post.rs](../../factory/lighting/src/frame/post.rs)、[post.wgsl](../../crates/lighting-core/src/post.wgsl) |
| 独立射线、打包、着色器组装与地址对照 | [rays.rs](../../factory/lighting/src/rays.rs)、[scene.rs](../../factory/lighting/src/scene.rs)、[layout.rs](../../factory/lighting/src/layout.rs)、[shader.rs](../../factory/lighting/src/shader.rs)、[trace.rs](../../factory/lighting/src/trace.rs) |

## 一次实验，几种读法

```text
场景预设 + 覆盖参数 → Sweep → content 碰撞框 → Parry 扫掠与逐轴区间参照 → Record
Record + 手算预期 → check
Record + 探针位置 → inspect / view / capture
独立刚体初态 + 可选的局部体素快照 → 就绪检查与 Rapier 固定步模拟 → 部件、接触冲量与逐步运动状态
逐步记录 + 独立判据 → check；逐步记录 + 步号与机位 → inspect / view / capture
```

1. **条件由工位提供。** 场景给出初值，再应用命令行覆盖。轨迹高度等实验条件改变时重新查询；记录保留实际使用的输入。重放命令包括覆盖值，不只记场景名。
2. **计算不依赖窗口。** `Record::run` 用同一份几何分别求实测和参照。保留二者，不用参照修补实测。`check` 还要和独立手算的预期核对，首次偏差即停止。空形状是合法的无障碍输入，查询不支持或形状超出工位能力则报错。
3. **探针不是操作。** 播放、暂停、跳转只改变观测位置，不重跑扫掠或重复响应。扫掠探针展示请求轨迹，能越过首次接触；刚体时间游标展示求解后的实际运动。自然场则按自己的时间和采样范围查询。
4. **显示是末端。** `Panel::input` 解释键鼠，`tick` 决定是否继续刷新，`draw(&self)` 只读绘制。活动范围、自然场和碰撞的窗口与 PNG 共用 `draw`，文本报告与固定对照不初始化 GPU。光照的三维场景窗口与 PNG 共用 `picture` 离屏渲染，远山对照图与文本共用 GPU 回读的地面可见度。暂停时窗口等待输入，不空转。

## 固定场景工位

[五个无窗口程序](../tools/factory.md#固定场景工位)各自构造场景。`check` 与 `inspect` 执行同一组计算和断言，后者还输出各步数据。每个程序都可以单独构建。场景组装和预期值放在对应的 `factory/` 包内。植被工位与游戏集成测试通过 `fixtures` 特性共用[花田样本](../../crates/vegetation-core/src/fixture.rs)，游戏单独构建时只引入生成算法。

| 核心与输入 | 工位如何核对 | 游戏负责的部分 |
| --- | --- | --- |
| [vegetation-core](../../crates/vegetation-core/src/lib.rs) 接收种子、承载面、遮罩与地表页 | 四页查询合并后与整片逐株比较。用固定裸岩带和遮挡带的坐标算出应落地的格子，检查已知空页 | [选择地形源](../../src/world/source.rs)、[异步调度](../../src/world/vegetation/scheduler.rs)、持久化和绘制 |
| [lod-core](../../crates/lod-core/src/lib.rs) 接收中心、半径、相机、瓦片误差和已提交聚簇 | 方形内逐点验算[圆盘差分和预生成顺序](../../crates/lod-core/src/demand.rs)。用指定叶列表核对[全量和单根选档](../../crates/lod-core/src/tile.rs) | [加载和卸载](../../src/world/streaming.rs)、[提供瓦片摘要](../../src/world/terrain/tile.rs)、维护队列和发布代次 |
| [visibility-core](../../crates/visibility-core/src/lib.rs) 接收相机、矩阵、包围盒及深度区间 | 墙前、墙后、视口边缘和视锥外的盒子有明确预期。打开一个深度格，再检查平移、投影或几何变化后的复用条件 | [深度归约、回读和耗时](../../src/render/hiz.rs)、[实际绘制列表](../../src/render/frame.rs) |
| [movement-core](../../crates/movement-core/src/lib.rs) 接收相机、输入、时间与 `CollisionWorld` 查询 | 同一滑翔动作按两种帧率推进。按模型几何检查落脚高度，另查游泳、双击与多格对象缺失 | [查询适配](../../src/player.rs)、键鼠、真实帧时间和相机控制 |
| [interaction-core](../../crates/interaction-core/src/lib.rs) 接收射线、世界高度、完整对象与节点动作 | 按固定几何核对命中格、根格和法线，按指定位移检查灯位，拒绝无效动作后对比原控制表 | [查询对象](../../src/world/selection.rs)、[回收失效实例](../../src/world/model_controls.rs)、操作提交与 GPU 上传 |

`movement` 使用游戏的逐轴接触和固定步滑翔。[碰撞研究](collision.md)独立验证扫掠和刚体求解。`visibility` 处理主视图几何的遮挡，局部光源的透射和遮挡由 [lighting-core](lighting.md) 处理。

## 近景建网工位

[meshing](../tools/factory.md#近景建网工位) 与游戏使用同一份 [mesh](../../crates/mesh/src/lib.rs)。工位给出已就绪的地形和编辑格，独立决定任务预算、派发顺序、故障和整理时机。游戏以已发布的世界页和真实 GPU 做验收，正常游戏按[聚簇更新](lod.md#核心机制)。

1. **输入与建网。** 两个宿主实现 [MeshInput](../../crates/mesh/src/mesher.rs)。快照复制九页地表和中心体素段列，游戏继续按原任务预算额外预留中心地表。局部路径要求步长 1、精确地表邻域和完整物化的中心段列。宿主负责确认基线就绪、坐标原点和贪心模式相同。
2. **失效与打包。** [编辑范围](../../crates/mesh/src/update.rs)覆盖外露面和角点 AO 的一格邻域。同页连续段共用一次建网，按原段号拆分结果。[索引打包](../../crates/mesh/src/pack.rs)依次输出不透明、半透明和水的范围。工位以段号标识归属，游戏从原始索引计算可见包围盒。
3. **单簇发布。** [发布表](../../crates/mesh/src/layout.rs)把每份分配与仍可绘制的段集合关联。更改累积待更新段并推进代次。宿主预检代次、申请整批新范围，核心再次核对代次、数量与归属。空结果也会移除原来的段。分配失去最后一个可见段后才交还宿主，由[范围池](../../crates/mesh/src/pool.rs)延迟回收。过期、缺包或分配失败时旧表继续可用。整理只改布局，沿用内容版本。
4. **独立判据。** 单点对照始终重建编辑页及其八邻页。连续回放以整簇直接建网为参照，独立分类通道，逐帧核对各段的有序三角形顶点、AO 和材质。发布前比上次成功版本，整理后仍比同一版本。故障对照另查过期写入、回退与末次引用。跨簇原子提交、卸载重入和 F4 冻结引用仍待验证。

## 世界活动范围工位

**哪些区块有资格更新，哪些炉子在这一步真的推进了？** [activity](../tools/factory.md#世界活动范围工位) 与游戏通过[根工作区](../../Cargo.toml)依赖同一份 `activity-core`。这是从游戏隔离出的早期范围选择器，不是通用调度器。接口由研究需要决定，游戏跟进适配，核心不接收工位的观察回调。

1. **给定请求。** 工位用手工圆盘代替流式加载，额外指定的 B 也请求完整页。核心只计算 `完整页请求 ∩ (玩家更新圆 ∪ 额外指定)`，不根据熔炉状态猜测哪些区块该请求。
2. **分别验证资格和推进。** 工位人为控制 B 的页是否就绪。每步只对选中、已就绪且仍有工作的根调用一次 `simulation` 的熔炉规则。游戏则依赖[实际发布与卸载](persistence.md#活动区只有一个调度入口)，不读取工位记录。
3. **只读回放。** 固定初态生成逐步记录。`check` 在输入变化时按手算的圆盘行宽核对完整请求和更新集合，包括没有熔炉的区块；每步核对三台炉的推进次数、三槽、进度和余火。调参从初态重算；翻看历史不重跑、不参与判定。

这里的冻结来自范围或就绪条件，不是设备主动休眠。机械与信号如何登记工作、何时唤醒或撤销，留给[按需模拟](simulation-scheduling.md#三种工作来源)。工位没有真实磁盘、存档事务或异步加载，不能代替[游戏异地对照](../dev/simulation-validation.md)。

## 光照工位的对照方法

**问题：复杂场景里希望光怎样照亮表面，怎样把这种效果做出来？** [光照工位](../tools/factory.md#体素光照工位)默认走三维帧。先研究画面，效果确定后再研究怎样降低这套实现的成本。

### 先确定表现，再优化性能

**现状截图不是效果目标。** 两个阶段使用同一个 `lighting-core` 核心。探索时允许改变受光规则，不要求与旧画面逐像素相等，也不根据旧算法的耗时排除新的渲染方法。只有开发者认可了可重放的实现，才有性能优化需要保持的结果。

1. **确定画面目标。** 先看[固定机位的最终图](../tools/factory.md#光影表现对照)。由开发者指出希望改变的区域、光照关系和要保留的细节，再用分量图定位原因。如果问题依赖贴图、材质或特定地形，先补足相应输入，不在简化场景里用调色代替。
2. **做出参考效果。** 依据[研究方法](../research/README.md#寻源四步)对齐实现方案，先做能说明效果的版本，允许高采样或离线渲染。固定机位、时刻、材质和未研究的环节，一次对照一个变化。由开发者在目标场景和复核场景确认，保留实现版本、重放参数和参考图。
3. **再优化已实现的技术。** 对认可的版本重新定位开销，再决定是否改变采样、遍历或复用策略。先核对约定的画面与数值，再用同设备无探针 `bench` 对照。近似方案先约定误差和不可接受的漏光、闪烁等现象；改变表现目标时回到上一步。

例如研究局部光半影时，先让开发者对照同一盏灯下贴近地面的物体和悬空物体的投影。若认可的是随距离变化的软边，之后减少采样时要保留这种变化，而不是复现原先的硬边。

### 共享核心与独立验收

| 边界 | 包含 | 不包含 |
| --- | --- | --- |
| 复用输入 | `terrain` 的地形页和经它重导出的 `grid` 坐标、`content` 的模型几何、灯参数和介质属性、`voxel` 的有界光场、昼夜周期 | 游戏世界实例、渲染器、游戏目录中的 WGSL |
| [远山投影](lighting.md#远山投影工位) | `lod-core` 选档、`mesh` 侧壁判定和独立投影几何、`visibility-core` 视锥与相机、`terrain` 的简化列。工位持有逐瓦片位置缓冲 | 游戏的瓦片调度、存档摘要、共享显存页和级联缓存 |
| `lighting-core` | 太阳与级联矩阵、日照色板、[分段选灯](../../crates/lighting-core/src/bins.rs)、[CPU 与 GPU 寻址](../../crates/lighting-core/src/layout.rs)、局部遮挡与透射、环境光、直射、高光、[后处理参数](../../crates/lighting-core/src/post.rs)与配套 WGSL | 窗口、世界发布、GPU 资源分配、命令行、探针缓冲与报告 |
| 工厂宿主 | 构造快照和接收面、完整打包、独立资源绑定、分量显示、计数和计时 | 游戏的增量调度、材质包、存档与玩家交互 |
| 游戏宿主 | 读取已发布页、脏页更新、实际材质与天气、绑定和提交、游戏回归测试 | 工厂预设、替身、调参面板、实验记录 |

`lighting` 与 `minecraft` 都从[工作区](../../Cargo.toml)引用同一份 `lighting-core`。核心从 `grid` 取段尺寸、从 `nature-core` 取昼夜周期；宿主传入世界高度上限、时刻、相机和局部光源等数据。核心不依赖地形生成器，也不需要编译任何宿主就能跑单测。

在核心修改规则和着色器，在工位构造输入和判据。核心变化随两端重新构建生效，接口变化要同时适配两个宿主。工位的观察点、布局选择和测试开关不会自动开启游戏功能。固定输入通过后，还要单独做[游戏光影验收](lighting.md#验证)，尤其是实际资源布局、跨页编辑和帧时间。

### 光影包的固定场景移植

[Mellow 3.5.1 的晴天主世界算法](../research/mellow.md)分为受光和显示两部分，`capture` 和 `view` 可以[交叉组合四档](../tools/factory.md#光影表现对照)。四档共享方块、底色、相机、太阳方向、玻璃排序、深度测试与 HDR 场景目标。工位原版的点光源、日光透射和阴影深度只在选择原有受光时构建。

1. **宿主提供光级。** 对固定快照的包围盒外扩一格空气，`LightField` 从顶部逐列求天空光，从模型灯求方块光，再分别向六邻格传播。每格每路四位，保留最强到达值。场景外侧与顶部按开放空间处理，洞穴只代表切片内的遮挡。
2. **网格提供角点。** 在面外的中心、两侧和对角格取样，两侧封闭时排除对角。每路用最小非零值填补零邻点后求均值，全零保持黑。角点 AO 由邻格不透明性近似。灯体用自身光级。非立方模型按主法线选邻格，半砖的光场衰减仍按整格实体计算。
3. **受光输出线性 HDR。** 顶点阶段转换光级并计算方向相关的环境光。片元先把 AO 乘进 sRGB 底色，再线性化。天空光控制环境补光和静态直射可见度，方块光使用统一暖色。标量场缺少逐灯颜色、玻璃吸收与入射方向，移植受光看不到原版彩色天窗投影。玻璃表面仍按工位的透明度混合。
4. **显示消费同一类 HDR 输入。** 参考路径使用三级全图泛光、曝光、Uchimura、自然饱和度与抖动。分级纹理替代原包的图集，边缘采样和尺寸取整有差异。原有后处理还包括接触遮蔽和抗锯齿，因此切换显示会同时改变这些环节。分量图和关闭后处理都走共同直通。

`lighting check` 以原 GLSL 的固定输出核对移植算子，验证四档可区分、关闭后处理后同受光两档逐字节相同、重复渲染结果相同。工位使用逐格几何、简化底色与晴天输入，游戏还需验证[合面、动态光场与流式边界](lighting.md#从工位接入游戏的前提)。

### 帧级观测

1. **输入和绘制。** 固定方块快照、相机、时刻和分辨率，提取模型灯、选出每个接收段的候选灯、生成局部遮挡与日光透射缓存。白天可渲染四级太阳深度，玻璃不写入。普通帧绘制不透明面、天空和排序的玻璃，再由 HDR 做泛光、接触遮蔽和色调映射。调试通道直接输出所选量。
2. **诊断。** 同一受光函数的观察点可接空操作、计数或地址记录。计数帧将单次片元的局部工作量、透射结果与日光统计、局部射线长度分布分别写入三个整数附件。深度测试保留同一最近不透明面，不把过绘、混合层或天空加入统计。`inspect` 逐像素校验后按 64 位整数求和；热力图读取相同附件，按固定色阶显示，不是硬件缓存计数。
3. **计时。** 普通帧不编入工厂计数器和地址记录。用 GPU 时间戳分别量阴影、场景、后处理和首尾总跨度，区分静态复用与强制重绘。CPU 单列一次构造快照、网格、缓存和分灯的耗时，不是游戏的增量更新成本。
4. **限制。** 固定机位、单采样、方块底色和简化材质，不加载完整材质包，不模拟流式发布、动态实体、云雾、远景 LOD 或游戏帧调度。对照图与数据供开发者判断，不是游戏截图或游戏 FPS。

### 局部光对照的不变量

- **只改变要测的计算。** 保留同一份灯引用、体素掩码、占用摘要和日光数据。`LOCAL_GLASS_FILTER` 与 `LOCAL_OCCLUSION` 是默认开启的 WGSL 管线常量，由工厂宿主对普通表面和诊断片元使用相同配置。关闭过滤不移除玻璃格，只跳过光学厚度和边框计算；关闭遮挡还跳过高度摘要查询和 DDA，仍筛灯并累加受光。关闭整个局部受光则不进入选灯循环，不影响模型自发光。
- **先分流，再分类。** 通过距离、法线和贡献筛选的引用分为未遍历与实际 DDA。后者按最终透射率分为全零、部分衰减、无衰减，穿过玻璃又撞墙只算全零。每条 DDA 结束时按实际逻辑读取次数入桶并清零，包括提前退出和零次读取；未遍历的引用不入桶。
- **计数不得溢出。** 每像素各结果与各桶的上界是[每段选灯上限](../../crates/lighting-core/src/bins.rs)，可在一个 16 位分量中装两个字节计数。逐格读取总数单独占一个 16 位分量。改变上限、缓存边长或遍历方式时须复核[位宽和分桶约束](../../factory/lighting/src/frame/metrics.rs)。桶内射线数之和必须等于 DDA 次数，总读数必须落在各桶允许的范围内。

### 局部掩码字的打包与复用

[四组对照](../tools/factory.md#局部掩码字四组对照)分开改变「一个字装哪八格」和「是否复用上一次读到的字」。不改原始 DDA、灯列表、同高度快速排除或日光缓存，不额外生成位图。空字仍按原顺序逐格处理，例如射线离开玻璃进入空气时仍须检查边框。

1. **打包。** 每格四位，局部缓存仍按 XZ 页连续存放。Linear 的一个字覆盖 1×8×1，Cube 覆盖对齐的 2×2×2。两者在页内都让 Y 方向的字连续。Cube 取 X、Z、Y 各自最低位，依次作为字内槽号的低、中、高位。页内字地址和位移由[共享核心](../../crates/lighting-core/src/layout.rs)同时定义 Rust 与 WGSL 两端；宿主只负责按快照填充和绑定。
2. **复用。** 每次调用 `local_transmission` 都从无效字地址开始。只在原本要读格的步骤计算完整字地址；关闭复用则每格加载，开启后仅首格或地址改变才加载。命中时仍按当前格重新取四位，缓存不能跨灯或跨射线。布局和开关在着色器装配时固定，不在遍历中选择算法。
3. **核对。** 在加载处统计读字，在解码后统计读格。诊断用格坐标除以字覆盖尺寸独立核对逐步加载决定，不调用被测地址公式。每像素读字数至少为非零读格射线数，最多为读格数。除读字数外，所有计数、长度桶和最终 RGBA8 都要与 A 组逐像素相等。逐射线透射另用手算探针和固定负载核对。逻辑加载减少不代表硬件缓存命中或整帧提速。

### 三维遮挡预判

[预判核对模式](../tools/factory.md#三维遮挡预判)只回答「哪些原本需要 DDA 的线段能提前确定结果，证明它要查多少数据」。沿用[固定区域和体素遍历的思路](../research/README.md#已采用的技术参考)，但预判检查的是两端格子围出的整盒，不是再跑一条粗 DDA。

1. **同一快照，两种表示。** 宿主把局部缓存坐标下的掩码同时交给原打包器和共享核心的占用摘要模块。核心按立方区域存两张位图，第一张标记半砖和整格实体，第二张标记玻璃和整格实体。按位或得到一切可能影响透射的格，按位与只得到整格实体。摘要不依赖原体素的地址布局，也不读取日光缓存。
2. **只接受充分条件。** 在原同高度快速排除之后，取已偏移的起点格和灯心格，逐区域裁出与整数包围盒重叠的部分。除灯自身格外全空才能判畅通。对每个轴，只把严格位于两端之间的格层列为候选；盒内任一非整格实体都排除它所在的三张截面。扫完后若仍有完整实心截面，线段必穿过它，才判阻断。若已见非空且候选截面全被排除，可提前判未知。端点越界、跨度超过[查询上限](../../crates/lighting-core/src/occupancy.wgsl)也回退，不裁短射线。
3. **预判不参与受光。** 只在核对帧绑定摘要。DDA 前记录预测，DDA 后逐射线对照 RGB 全一或全零；部分衰减不能判作畅通或阻挡。第四个整数附件随同原计数接受深度测试，保留判定、误判、潜在可省读格数与摘要查询次数。三个去向之和必须等于原 DDA 次数。`lighting check` 还对照同设备无预判帧的全部原始计数；[专项测试](../../factory/lighting/src/frame/audit/tests.rs)覆盖跨区域单孔、光源自身、半砖、玻璃、越界和故障注入。

### 静态遮挡缓存

[缓存对照](../tools/factory.md#静态遮挡缓存对照)在同一快照上一次构建[按灯的静态遮挡结论](lighting.md#静态遮挡与动态受光)，实际跳过可判定的射线，不绑定预判摘要。`lighting check` 用独立的逐射线预判核对四个固定场景：所有灯都能装下时，缓存版的实际 DDA 数必须等于预判回退数，阻断与读格差值必须与预判相符。另核对选灯、玻璃衰减次数、局部光图和最终图。游戏侧还需验证失效、分帧回退和跨页编辑。

### 沿路径统计空区

[路径模式](../tools/factory.md#沿路径统计空区)不判定整条线段。它问的是：若仅在整块为空时跨过该块，原本执行的读格里有多少能省？借用[分级网格的对齐方式](../research/README.md#已采用的技术参考)，没有实现另一条 DDA。

1. **占用条件。** 工厂从同一份局部掩码为每个指定尺寸生成独立位图。每区一位，任一非零掩码都置位，包括离开射线的障碍、半砖、玻璃和有掩码的灯自身。位图不按射线挖孔。原始 DDA 不读光源格，不计入可省读取。
2. **沿原路径计数。** 核心只把实际读取的格坐标和掩码交给观察点。每条射线首次读格或换区时查询一次位图，区内复用结果。直线在每个轴上单调，不会离开后再返回同一区域。零长度步、越界段、撞墙后的剩余路径和既有快速排除不产生查询。空区内读到非零掩码必须报错。
3. **按像素核对。** 同一快照先跑普通计数帧，每个边长再跑一帧，避免把全部射线回读到 CPU。四个整数附件分别保留长度分布（两个空闲高位标记可见和错误）和三个长度组的读格、查询、空区、可省读格。逐像素与基线核对可见性、长度桶和总读格；边长 `e` 的区域至多穿过 `3(e−1)` 个内部格面，因而每次进入后最多读 `3e−2` 格。嵌套区域变大时，查询次数、空区次数和可省读格数都不能增加。

### 射线级观测

显式 `--case` 用手给的格子和射线跳过光栅化与筛灯，复用 **`lighting-core`** 的 [DDA 与局部光](../../crates/lighting-core/src/local_lights.wgsl)、[太阳透射](../../crates/lighting-core/src/transmission.wgsl)和[寻址](../../crates/lighting-core/src/layout.wgsl)。先在帧里确认问题，再在这里隔离单个因素。

| 缓存 | Linear（生产基线） | Brick | Morton |
| --- | --- | --- | --- |
| 局部遮挡 | 每个 XZ 页内按列连续存竖直字 | 同一高度字层内按 4×4 列分砖 | 页内按 16³ 段，交错 X、Z 的低位和竖直字层的一位，再交错 X、Z 剩余位 |
| 太阳透射 | X 最快，依次 Z、Y | 4³ 砖内依次按 X、Z、Y 排列 | 16³ 段内交错 X、Z、Y，段间线性排列 |

`--case` 的三种局部布局均用每字八格的竖直打包，页连续；太阳仍每字十格，先排索引再跨砖打包，不补齐每砖尾部。只在局部二次幂域交错位，不对整个非二次幂体积编码。[全域单测](../../factory/lighting/src/rays/tests.rs)逐格检查槽位无重复、无空洞和页归属。`check` 另把局部光射线送给[四组打包与复用策略](#局部掩码字的打包与复用)，和无探针 Linear 基线逐射线比较。

1. **正确性。** 固定探针覆盖空气、实体、半砖上下、光源自身、负向跨字、跨页、玻璃内部起射和边框。例：穿过两整格红玻璃，RGB 应是单格透射率逐通道平方；在末格中点起射则开平方。手算允许各分量绝对误差 `1e-4`。同设备的三种布局逐射线输出必须有限且数值相等，不能用颜色均值掩盖错格。
2. **访存。** `inspect` 用[独立插桩](../../factory/lighting/src/trace.wgsl)记录每次索引读取的格坐标和字地址，逐步比对路径与 Rust 打包地址，输出再对照无探针原布局。按绑定基址 64 字节对齐、保留真实表头偏移建模。单射线去重衡量沿途复用；分组按第几次读取去重，估计同时访存的集中程度。不模拟真实子组宽度、指令调度或缓存驻留。
3. **耗时。** `bench --case` 不编入地址探针，只给计算 pass 两端写时间戳，换算为微秒；输入生成、上传、结果回读和计时查询解析均在区间外。CPU 单列从稀疏格清单构建缓冲的耗时。不凭地址覆盖更换游戏布局。

## 碰撞工位的第二把尺

只测边长固定、姿态不变的轴对齐箱体。起点是中心 `p`，位移 `d` 的单位是格，参数 `t ∈ [0,1]` 是整段比例，不是秒。静止方块的最小角在 `(0,8,0)`，从[方块状态](../../crates/content/src/block/state.rs)取实际碰撞框，不用选取框、占格或显示网格。

- **实测**：将 `d` 作为单位时间内的速度，静止箱速度为零。Parry 查询上限为 1，目标间距为零，开始已重叠也报告。报告中的法线是静止箱的外法线；这条扫掠路径没有旋转。保留 Parry 默认特性，锁定版本的箱体分派需要 `alloc`。
- **参照**：沿每个轴把障碍 `[lo, hi]` 向外扩张移动箱半边长 `r`，求 `lo-r ≤ p+t·d ≤ hi+r` 的时间区间。负向运动交换两端；零速度轴在区间内就不限制时间，在区间外则全程无解。用双精度把三轴区间与 `[0,1]` 取交集，下界是首次接触。闭区间保留刚好擦边和终点接触。来源见[技术参考](../research/README.md#已采用的技术参考)。
- **判据**：命中与否必须一致，未收敛不能通过。命中时分别检查时间比例误差和中心位置各分量的误差，界限在 [sweep.rs](../../factory/collision/src/sweep.rs)。它们是工位验收阈值，不是放大碰撞框的余量。两条路径共用内容定义，不能据此证明模型的框本身正确。

手算基准：边长 `0.5`，从 `(-1,8.5,0.5)` 沿 `+X` 移动 3 格。石头的 X 区间为 `[0,1]`，中心进入 `[-0.25,1.25]` 的时间为 `[0.25,0.75]`。因此两个端点都分离，首次接触中心却在 `x=-0.25`。移除石头后整段无接触。把箱底升到石头顶面，接触不等于穿入；再升 `1/16` 格则应全程分离。

## 什么时候扩展工厂

新研究直接建 `factory/<名称>/Cargo.toml` 和 `factory/<名称>/src/main.rs`，包名和程序名与目录名一致。[根工作区](../../Cargo.toml)按 `factory/*` 收录，不需要改其他程序。先写无窗口输入、第一条可手算的判据和失败输出，再决定是否接入 `view`。观察工具不能持有研究状态、命令表或业务核心。

同一研究内的不同观测方式不另起程序。`nature` 的三个视图共享一组试调参数，切换视图才能直接检查气候变化怎样传到地表。`lighting` 的性能与表现对照使用同一个 `lighting-core` 核心。新增需要独立演化和验收的模块时则另建程序，不往这些程序的命令表里加入口。

固定步实验要区分**推进一步**和**翻看已有一步**，不把扫掠的连续比例强制作为公共时间。需要和游戏运行同一实现时，[把核心放在独立包中](../dev/workflow.md#工厂组装的是模块和运行条件)。手工布局、参照计算、故障注入和视图留在工厂，游戏不反向依赖工厂。

## 验证与限制

[固定场景工位](../tools/factory.md#固定场景工位)各自带有回归测试。其他工位用 `cargo test --locked -p meshing -p mesh`、`cargo test --locked -p activity -p activity-core`、`cargo test --locked -p lighting -p lighting-core -p voxel`、`cargo test --locked -p collision` 或 `cargo test --locked -p nature` 单独验收。`cargo test --locked -p space-lab --test boundaries` 检查包边界和两个宿主的核心依赖路径。共享工作区和锁文件意味着清单必须有效，但单独编译一个程序不检查另一个程序的 Rust 源码。

有计算适配器时用 `cargo test --locked -p lighting -- --ignored` 检查光照结果和地址探针。[碰撞固定对照](../tools/factory.md#连续碰撞工位)将单箱几何扫掠和[刚体模拟](collision.md)分开验收。前者有可调轨迹与投影，后者可按步检查三维姿态和接触响应，并在[手工格网](collision.md#局部体素场景)区分空气和缺段。两者都不读游戏存档。正式世界和实体调度的验收另见[当前进度](../status/progress.md)。

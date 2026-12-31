# 组装工厂的代码设计

**现行设计** · [文档导航](../README.md) · [开发原则](../dev/workflow.md) · [命令与按键](../tools/factory.md) · [项目架构](../architecture.md)

`factory/` 存放独立研究程序和工厂共用库，没有自己的清单、入口或运行时。**每项独立研究是一个 Cargo 包。** 各程序自己选择依赖、实验条件、交互方式和验收标准。它们可以复用稳定输入和显示库，不能引用其他研究的候选实现。

## 代码入口

| 要改的东西 | 从这里开始 |
| --- | --- |
| 各程序的启动与命令 | [光照](../../factory/lighting/src/main.rs) / [命令](../../factory/lighting/src/cli.rs)、[碰撞](../../factory/collision/src/main.rs) / [命令](../../factory/collision/src/cli.rs)、[自然场](../../factory/nature/src/main.rs) / [命令](../../factory/nature/src/cli.rs) |
| 固定输入与游戏分工 | [植被、选档、可见性、运动与交互](#固定场景工位) |
| 气候到地表的连续场 | [自然工位](../../factory/nature/README.md#代码入口)、[自然基底](../../crates/nature-core/README.md)、[地形](../../crates/terrain/README.md) |
| 建网、发布与连续编辑 | [建网工位](../../factory/meshing/README.md#代码入口)、[建网核心](../../crates/mesh/README.md) |
| 区块请求、更新资格与模拟推进 | [活动范围工位](../../factory/activity/README.md#代码入口)、[更新资格](../../crates/activity-core/README.md) |
| 光照、投影与后处理 | [光照工位](../../factory/lighting/docs/validation.md#代码入口)、[共享核心与独立验收](../../crates/lighting-core/README.md#共享核心与独立验收) |
| 刚体回放与几何扫掠 | [碰撞工位](../../factory/collision/docs/validation.md#代码入口)、[游戏接入方向](collision.md) |
| 固定格网与可编辑实例之间的变换 | [平台工位](../../factory/voxel-spaces/README.md)、[空间核心](../../crates/voxel-spaces-core/README.md)、[游戏接入方向](voxel-spaces.md) |
| 可选的窗口、输入转发、基础绘图和 PNG 输出 | `view` 的 [Panel 与 GpuPresenter](../../factory/view/src/lib.rs)、[画布](../../factory/view/src/canvas.rs)、[碰撞和平台共用的正交投影与深度测试](../../factory/view/src/raster.rs)、[截图](../../factory/view/src/capture.rs) |

## 一次实验，几种读法

工位准备固定输入和预期值，核心求出实际结果。`check` 用独立的判据核对结果，`inspect`、`view` 和 `capture` 读取同一组观测量。修改输入时重新计算，切换观察位置或翻看已记录的步号时只读。具体的数据流见[碰撞扫掠与刚体回放](../../factory/collision/docs/validation.md#一次实验几种读法)。

**显示是末端。** [Panel](../../factory/view/src/lib.rs) 用 `input` 处理键盘、移动和滚轮，工位可指定拖动键，用 `press` 处理其他鼠标按键，用 `clear_cursor` 清除失效坐标。`tick` 决定是否继续刷新，`draw(&self)` 只读绘制。活动范围、自然场、碰撞和[实时组装](../../factory/voxel-spaces/README.md#实时组装与建造)的窗口与 PNG 共用 `draw`，文本报告与固定对照不初始化 GPU。光照的三维场景窗口与 PNG 共用 `picture` 离屏渲染，远山对照图与文本共用 GPU 回读的地面可见度。暂停时窗口等待输入，不空转。

## 固定场景工位

[五个无窗口程序](../tools/factory.md#固定场景工位)各自构造场景。`check` 与 `inspect` 执行同一组计算和断言，后者还输出各步数据。每个程序都可以单独构建。场景组装和预期值放在对应的 `factory/` 包内。

| 工位 | 核心与输入 | 固定样本 |
| --- | --- | --- |
| [植被落点](../../factory/vegetation/README.md#输入与判据) | [vegetation-core](../../crates/vegetation-core/src/lib.rs) 接收种子、承载面、遮罩与地表页 | 花田与空页 |
| [近远景选档](../../factory/lod/README.md#输入与判据) | [lod-core](../../crates/lod-core/src/lib.rs) 接收中心、半径、相机、瓦片误差和已提交聚簇 | 移动与瓦片细化 |
| [主视图可见性](../../factory/visibility/README.md#输入与判据) | [visibility-core](../../crates/visibility-core/src/lib.rs) 接收相机、矩阵、包围盒及深度区间 | 墙体开口与移动 |
| [玩家运动](../../factory/movement/README.md#输入与判据) | [movement-core](../../crates/movement-core/src/lib.rs) 接收相机、输入、时间与 `CollisionWorld` 查询 | 滑翔、迈步与游泳 |
| [方块与对象交互](../../factory/interaction/README.md#输入与判据) | [interaction-core](../../crates/interaction-core/src/lib.rs) 接收射线、世界高度、完整对象与节点动作 | 射线与火把动作 |

`movement` 使用游戏的逐轴接触和固定步滑翔。[碰撞研究](collision.md)独立验证扫掠和刚体求解。`visibility` 处理主视图几何的遮挡，局部光源的透射和遮挡由 [lighting-core](../../crates/lighting-core/README.md) 处理。

## 光照工位的对照方法

两个宿主共享[光照算法与着色器](../../crates/lighting-core/README.md)。工位在固定输入下分别核对[表现目标、帧级观测与射线](../../factory/lighting/docs/validation.md)，游戏在实际世界里检查[资源绑定与编辑后的更新](lighting.md#验证)。

### 三维遮挡预判

用两端格围出的整盒判断哪些线段可以提前确定结果。对照时同时查看[结果一致性与预判代价](../../factory/lighting/docs/validation.md#三维遮挡预判)。

### 沿路径统计空区

沿原始逐格路径统计可跳过的空区域，按[占用条件与读取规则](../../factory/lighting/docs/validation.md#沿路径统计空区)估算潜在收益。

## 碰撞工位的第二把尺

单箱扫掠把三轴区间与闭区间 `[0,1]` 求交，保留擦边和终点接触。用[独立手算与实测](../../factory/collision/docs/validation.md#碰撞工位的第二把尺)检查首次接触，再分别核对[局部世界的数据就绪条件](../../factory/collision/docs/validation.md#局部体素场景)与刚体响应。

## 什么时候扩展工厂

新研究直接建 `factory/<名称>/Cargo.toml` 和 `factory/<名称>/src/main.rs`，包名和程序名与目录名一致。[根工作区](../../Cargo.toml)按 `factory/*` 收录，不需要改其他程序。在包内的 `README.md` 记录研究问题、复现命令、判据和游戏边界，并在[工位导航](../tools/factory.md)登记。先写无窗口输入、第一条可手算的判据和失败输出，再决定是否接入 `view`。观察工具不能持有研究状态、命令表或业务核心。

同一研究内的不同观测方式不另起程序。`nature` 的三个视图共享一组试调参数，切换视图才能直接检查气候变化怎样传到地表。`lighting` 的性能与表现对照使用同一个 `lighting-core` 核心。新增需要独立演化和验收的模块时则另建程序，不往这些程序的命令表里加入口。

固定步实验要区分**推进一步**和**翻看已有一步**，不把扫掠的连续比例强制作为公共时间。需要和游戏运行同一实现时，[把核心放在独立包中](../dev/workflow.md#工厂组装的是模块和运行条件)。手工布局、参照计算、故障注入和视图留在工厂，游戏不反向依赖工厂。

## 验证与限制

[固定场景工位](../tools/factory.md#固定场景工位)各自带有回归测试。其他工位用 `cargo test --locked -p meshing -p mesh`、`cargo test --locked -p activity -p activity-core`、`cargo test --locked -p lighting -p lighting-core -p voxel`、`cargo test --locked -p collision` 或 `cargo test --locked -p nature` 单独验收。`cargo test --locked -p space-lab --test boundaries` 检查包边界和两个宿主的核心依赖路径。共享工作区和锁文件意味着清单必须有效，但单独编译一个程序不检查另一个程序的 Rust 源码。

有计算适配器时用 `cargo test --locked -p lighting -- --ignored` 检查光照结果和地址探针。[碰撞固定对照](../../factory/collision/README.md)将单箱几何扫掠和[刚体模拟](collision.md)分开验收。前者有可调轨迹与投影，后者可按步检查三维姿态和接触响应，并在[手工格网](../../factory/collision/docs/validation.md#局部体素场景)区分空气和缺段。两者都不读游戏存档。正式世界和实体调度的验收另见[当前进度](../status/progress.md)。

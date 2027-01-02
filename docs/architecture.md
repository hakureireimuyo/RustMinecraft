# 项目架构

[文档导航](README.md) · [工程规范](dev/conventions.md)

本页回答三个问题：系统分哪几层、每样东西的代码在哪里、跨模块时必须遵守什么。模块内部约定和复现命令见[按模块查找](README.md#按模块查找)。`design/` 记录游戏接入和跨模块约定。

## 工作区

项目按[实验室、组装工厂与游戏](dev/workflow.md)分工。实验室验证原理，工厂让模块独立演化，游戏负责接入与验收。三者是开发环境，不是逐层依赖的三个库。下表列出当前已经接入的能力。

共享库和工位直接按职责命名，目录名与 Cargo 包名一致。两者同名时，工位使用短名（如 `lighting`），共享库加 `-core`（如 `lighting-core`，在 Rust 中写作 `lighting_core`）。

| 包 | 路径 | 职责 | 可以依赖 |
| --- | --- | --- | --- |
| `minecraft` | `src/` | 游戏宿主：窗口、调度、存档、GPU、界面 | 全部底层库 |
| `grid` | `crates/grid` | 格网尺寸、区块、段与渲染聚簇坐标、纵向边界和半径 | 无 |
| `nature-core` | [`crates/nature-core`](../crates/nature-core/README.md) | 自然基底：气候、构造、动态天气 | 纯计算库 |
| `terrain` | [`crates/terrain`](../crates/terrain/README.md) | 确定性地形生成 | `grid`、`content`、`nature-core` |
| `content` | `crates/content` | 方块、物品、模型等只读内容 | 纯计算库 |
| `voxel` | `crates/voxel` | 稀疏体素段、已知与占用状态、精确格读写、有界天空光与方块光 | `content` |
| `simulation` | `crates/simulation` | 玩法规则（放置、拆除、熔炉） | `content` |
| `activity-core` | [`crates/activity-core`](../crates/activity-core/README.md) | 早期调度模型：从完整页请求中选择可更新区块 | `grid` |
| `vegetation-core` | `crates/vegetation-core` | 草本候选、地表落点、实例和区域摘要 | `grid`、`content`、`terrain` |
| `lod-core` | `crates/lod-core` | 圆盘范围差分、近景距离带与滞回、远景选档 | `grid`、`glam` |
| `visibility-core` | `crates/visibility-core` | 相机、视锥和 Hi-Z 深度判定 | `glam` |
| `movement-core` | `crates/movement-core` | 玩家运动、占格、碰撞和模式转换 | `visibility-core` 的相机、`content`、`simulation`、`glam` |
| `interaction-core` | `crates/interaction-core` | 方块射线命中、节点姿态和光源覆盖 | `content`、`simulation`、`glam` |
| `voxel-spaces-core` | [`crates/voxel-spaces-core`](../crates/voxel-spaces-core/README.md) | 工位使用的独立格网、刚性变换、跨格网选取、组装与解组 | `grid`、`voxel`、`content`、`simulation`、`interaction-core`、`glam` |
| `mesh` | [`crates/mesh`](../crates/mesh/README.md) | 贪心建网、远景侧壁与独立太阳投影几何、段范围、通道打包、分配和发布表 | `grid`、`content`、`terrain`、`voxel`、`bytemuck` |
| `lighting-core` | [`crates/lighting-core`](../crates/lighting-core/README.md) | 日照、级联阴影、局部光与透射、增强后处理参数和 WGSL 源码 | `grid`、`nature-core`、`glam`、`bytemuck` |
| `mellow-core` | [`crates/mellow-core`](../crates/mellow-core/README.md) | 第二光影独立核心：低太阳远山剪影、本影大气、山脊丁达尔光束、光照图参考受光与 Mellow 显示 | `glam`、`bytemuck` |
| `activity` | [`factory/activity`](../factory/activity/README.md) | 构造范围与缺页输入，用三台熔炉对照实际推进步数 | `activity-core`、`simulation`、`view` 等 |
| `vegetation` | [`factory/vegetation`](../factory/vegetation/README.md) | 四页花田落点与遮罩对照 | `vegetation-core`、`grid`、`content`、`terrain` |
| `lod` | [`factory/lod`](../factory/lod/README.md) | 跨零点路线、档位切换、预算、缺页与接管 | `lod-core`、`grid` |
| `visibility` | [`factory/visibility`](../factory/visibility/README.md) | 固定深度图、开口及相机变化 | `visibility-core`、`glam` |
| `movement` | [`factory/movement`](../factory/movement/README.md) | 体素赛道、滑翔帧率与运动模式回放 | `movement-core`、`visibility-core`、`content`、`simulation`、`glam` |
| `interaction` | [`factory/interaction`](../factory/interaction/README.md) | 拾取边界、跨格归属、实例动作与灯位 | `interaction-core`、`content`、`simulation`、`glam` |
| `meshing` | [`factory/meshing`](../factory/meshing/README.md) | 固定地形、局部编辑、逐帧对照、故障注入与 CSV | `mesh`、`grid`、`voxel`、`content`、`terrain` |
| `lighting` | [`factory/lighting`](../factory/lighting/README.md) | 固定场景受光与显示对照、远山投影、射线诊断与性能对照 | `lighting-core`、`lod-core`、`mesh`、`visibility-core`、`voxel`、`content`、`nature-core`、`terrain`、`view`、GPU 等通用库 |
| `collision` | [`factory/collision`](../factory/collision/README.md) | 连续碰撞查询、局部体素场景、刚体固定步对照与三维回放 | `grid`、`voxel`、`content`、`view`、Parry、Rapier 等通用库 |
| `voxel-spaces` | [`factory/voxel-spaces`](../factory/voxel-spaces/README.md) | 选区组装、给定轨迹上的实时建造、迁移和三维回放 | `voxel-spaces-core`、`content`、`simulation`、`glam`、`view` |
| `nature` | [`factory/nature`](../factory/nature/README.md) | 自然场观测、试调与地表响应 | `nature-core`、`terrain`、`view` 等 |
| `view` | `factory/view` | 工厂共用的窗口、RGBA 绘图和 PNG 输出 | 通用库，不依赖任何业务包 |
| `space-lab` | [`labs/space-lab`](../labs/space-lab/README.md) | 独立的画面试验，不依赖任何业务库 | 通用库 |

`factory/` 只存放[独立研究程序](design/factory.md)和它们的共用库，各包在根工作区平级。研究程序不互相依赖，不依赖游戏或实验室。`view` 只提供显示能力，不注册或启动研究。`tools/` 留给外部工具和脚本，不存放工厂程序的运行依赖。底层库不碰窗口、GPU、SQLite、图像解码和日志，游戏不依赖工厂或实验室。包边界由 [boundaries.rs](../labs/space-lab/tests/boundaries.rs) 检查。

**两个宿主共享同一份算法。** [工位和游戏](dev/workflow.md#工厂组装的是模块和运行条件)通过[工作区路径](../Cargo.toml)引用相同的核心。固定输入和对照判据由工位提供，游戏适配真实世界与硬件。光照核心嵌入 WGSL 文本，两端各自绑定资源、组装管线并验收。

**按需要装配。** 判断更新范围只需要 `grid` 的区块坐标，不必生成地形或读取体素。[碰撞工位](../factory/collision/docs/validation.md#局部体素场景)用同一套坐标、`voxel` 段列和 `content` 碰撞框手工装配局部场景。游戏才把地形列、体素段和熔炉记录组合成[完整区块](design/world-state.md#从格网到完整区块)，负责加载、提交与发布。

## 一帧画面的数据流

```mermaid
flowchart LR
  N["nature-core 自然基底"] --> T["terrain 地形"]
  T --> V["vegetation-core 草本"]
  V --> S["streaming 流式调度"]
  T --> S
  D["lod-core 近远景选档"] --> S
  DB[("world.sqlite / cache.sqlite")] <--> S
  S --> M["mesh 近景建网 / tile 远景建网"]
  P["movement-core 玩家包围盒"] --> A["游戏操作"]
  I["interaction-core 射线命中"] --> A
  A --> SIM["simulation 玩法"]
  SIM --> E["游戏提交"] --> DB
  C["visibility-core 相机与遮挡"] --> R
  M --> R["render 渲染"]
  N --> R
  L["lighting-core 光影核心"] --> R
```

| 层 | 负责什么 | 交给下一层 | 设计 |
| --- | --- | --- | --- |
| 自然基底 | 根据种子算出连续的气候与构造场，推演动态天气 | `FoundationSample`、`EnvironmentSite`、`DynamicSample` | [nature](design/nature.md) |
| 世界配置与存储 | 解析世界身份，判断已有数据能否复用 | 生成参数、缓存页 | [persistence](design/persistence.md) |
| 地形生成 | 根据请求的精度生成高程、岩层、洞穴、水和植被 | 地表信息、实体区间 `SolidSpan` | [terrain](design/terrain.md) · [biomes](design/biomes.md) |
| 流式加载与远景瓦片 | 根据视点、覆盖范围和误差安排请求 | 区块、瓦片摘要 | [lod](design/lod.md) |
| 方块与模型 | 方块状态、占格、glTF 几何与光源 | 角点表、放置表 | [blocks](design/blocks.md) |
| 玩法 | 计算一次操作带来的全部修改 | 修改集合，由宿主整批提交 | [simulation](design/simulation.md) |
| 建网 | 从已有数据构造表面，处理邻接边界 | 几何与材质 ID | [blocks](design/blocks.md) · [lod](design/lod.md) |
| 渲染 | GPU 资源管理，绘制天空、地形、光照和后处理 | 当前帧 | [sky](design/sky.md) · [lighting](design/lighting.md) |

请求由上层发起，结果从底层往上交付。近景精确页和远景瓦片分别生成：远景直接采样简化列，所以即使近景完全正确，远景也可能漏掉一座岛。

## 代码地图

| 要改的东西 | 从这里开始 |
| --- | --- |
| 程序入口、命令行解析 | [main.rs](../src/main.rs) → [cli.rs](../src/cli.rs) → [launch.rs](../src/launch.rs) |
| 环境变量、运行路径、启动配置 / 用户设置 | [config.rs](../src/config.rs)、[paths.rs](../src/paths.rs) / [settings.rs](../src/settings.rs) |
| 标题和暂停共用的光影页 / 方案切换 | [ui/frontend/lighting.rs](../src/ui/frontend/lighting.rs) / [app.rs](../src/app.rs) |
| 窗口事件循环、游戏会话 | [app.rs](../src/app.rs)、[app/](../src/app/) |
| 进入地图、加载动画与首帧检查 | [app/loading.rs](../src/app/loading.rs)、[ui/loading.rs](../src/ui/loading.rs)、[整圈覆盖](../src/render/cluster/coverage.rs) |
| 玩家运动 / 世界查询 / 输入 | [movement-core](../crates/movement-core/src/lib.rs) / [player.rs](../src/player.rs) / [input.rs](../src/input.rs) |
| 相机 / 视锥 / Hi-Z 判定 | [camera.rs](../crates/visibility-core/src/camera.rs) / [frustum.rs](../crates/visibility-core/src/frustum.rs) / [hiz.rs](../crates/visibility-core/src/hiz.rs) |
| 游戏内指令 / 创造背包 | [command.rs](../src/command.rs) / [creative.rs](../src/creative.rs) |
| 区块和段坐标 / 格网尺寸与边界 / 游戏视距 / 渲染聚簇 | [grid/coords.rs](../crates/grid/src/coords.rs) / [grid/units.rs](../crates/grid/src/units.rs) / [src/units.rs](../src/units.rs) / [cluster.rs](../crates/grid/src/cluster.rs) |
| 自然基底与天气 | [自然场协议](../crates/nature-core/README.md) · [crates/nature-core/src/](../crates/nature-core/src/) |
| 地形算法（气候、群系、洞穴、空岛、水） | [地形生成](../crates/terrain/README.md) · [crates/terrain/src/terrain/](../crates/terrain/src/terrain/) |
| 方块状态、模型、物品 | [crates/content/src/](../crates/content/src/) |
| 稀疏体素段与层状态 / 游戏区块装配 | [voxel](../crates/voxel/src/lib.rs) / [world/chunk.rs](../src/world/chunk.rs) |
| 有界光场求解 / 工位角点采样 / 光影包算法 | [light.rs](../crates/voxel/src/light.rs) / [lightmap.rs](../factory/lighting/src/frame/lightmap.rs) / [mellow-core](../crates/mellow-core/src/lib.rs) |
| 放置、拆除、熔炉规则 | [crates/simulation/src/](../crates/simulation/src/) |
| 区块更新资格 / 独立对照 | [activity-core](../crates/activity-core/src/lib.rs) / [activity 工位](../factory/activity/README.md#输入与判据) |
| 把玩法结果提交到世界 | [world/edit.rs](../src/world/edit.rs)、[world/simulation.rs](../src/world/simulation.rs) |
| 世界文件 `.world` / 二进制读写 | [world/spec.rs](../src/world/spec.rs) / [world/binary.rs](../src/world/binary.rs) |
| SQLite 存档、活动区、备份恢复 | [world/database/](../src/world/database/) |
| 流式加载与调度 | [world/streaming.rs](../src/world/streaming.rs)、[world/source.rs](../src/world/source.rs) |
| LOD 分层 / 加载页差分 / 四叉树选档 / 游戏摘要 | [lod-core](../crates/lod-core/src/lib.rs) / [demand.rs](../crates/lod-core/src/demand.rs) / [tile.rs](../crates/lod-core/src/tile.rs) / [world/terrain/tile.rs](../src/world/terrain/tile.rs) |
| 近景建网、模型与压缩顶点 / 局部编辑对照 | [mesher.rs](../crates/mesh/src/mesher.rs)、[models.rs](../crates/mesh/src/mesher/models.rs)、[vertex.rs](../crates/mesh/src/vertex.rs) / [meshing 工位](../factory/meshing/README.md#输入与判据) |
| 远景侧壁判定 / 游戏接缝 / 工位远山投影 | [side.rs](../crates/mesh/src/side.rs) / [joins.rs](../src/world/terrain/tile/mesh/joins.rs) / [mountain.rs](../factory/lighting/src/frame/mountain.rs) |
| 独立太阳投影几何 / 游戏适配与驻留 / 工位对照 | [shadow.rs](../crates/mesh/src/shadow.rs) / [实体列](../src/world/terrain/tile/mesh/shadow.rs)、[上传](../src/render/tile.rs) / [proxy.rs](../factory/lighting/src/frame/mountain/proxy.rs) |
| 世界建网适配 / 地表列遮挡查询 | [world/mesher.rs](../src/world/mesher.rs) / [world/occlusion.rs](../src/world/occlusion.rs) |
| 射线选取 / 模型控制 / 游戏接入 | [selection.rs](../crates/interaction-core/src/selection.rs) / [controls.rs](../crates/interaction-core/src/controls.rs) / [拾取](../src/world/selection.rs)、[实例](../src/world/model_controls.rs) |
| 局部与世界坐标 / 实例迁移 / 运动中编辑 | [位姿](../crates/voxel-spaces-core/src/pose.rs) / [预览、组装与解组](../crates/voxel-spaces-core/src/migration.rs) / [实时工位](../factory/voxel-spaces/src/live.rs) / [固定回放](../factory/voxel-spaces/src/platform.rs) |
| 植被生成 / 调度 / 绘制 | [vegetation-core](../crates/vegetation-core/src/lib.rs) / [scheduler.rs](../src/world/vegetation/scheduler.rs) / [render/vegetation.rs](../src/render/vegetation.rs) |
| 固定场景 / 预生成 / Rerun 导出 | [world/scene.rs](../src/world/scene.rs) / [world/bake.rs](../src/world/bake.rs) / [world/viz.rs](../src/world/viz.rs) |
| GPU 上下文 | [gpu/](../src/gpu/) |
| 渲染总入口、聚簇绘制、Hi-Z | [render/mod.rs](../src/render/mod.rs)、[render/cluster.rs](../src/render/cluster.rs)、[render/hiz.rs](../src/render/hiz.rs) |
| 天空与昼夜 / 阴影 / 后处理 | [render/sky.rs](../src/render/sky.rs)、[render/clock.rs](../src/render/clock.rs) / [render/shadow.rs](../src/render/shadow.rs) / [render/post.rs](../src/render/post.rs) |
| Mellow 独立光影与山脊丁达尔光束 / 游戏资源 / 工位资源 | [mellow-core](../crates/mellow-core/src/lib.rs)、[shafts.wgsl](../crates/mellow-core/src/shafts.wgsl)、[post.wgsl](../crates/mellow-core/src/post.wgsl) / [mellow.rs](../src/render/post/mellow.rs) / [post.rs](../factory/lighting/src/frame/post.rs) |
| 点光源 / 玻璃透射 | [render/local_lights.rs](../src/render/local_lights.rs) / [render/transmission.rs](../src/render/transmission.rs) |
| 通道打包 / CPU 范围池 / GPU 绑定 | [pack.rs](../crates/mesh/src/pack.rs) / [pool.rs](../crates/mesh/src/pool.rs) / [render/mesh.rs](../src/render/mesh.rs) |
| 光照算法与配套着色器 / 游戏绑定及其他着色器 | [lighting-core](../crates/lighting-core/src/lib.rs) / [render/pipeline.rs](../src/render/pipeline.rs)、[shaders/](../shaders/) |
| 资源包、单文件内嵌与贴图编译 | [assets.rs](../src/assets.rs)、[build.rs](../build.rs)、[texture/](../src/texture/) |
| 发行打包与三端发布 | [package_release.py](../tools/package_release.py)、[release.yml](../.github/workflows/release.yml) |
| 界面（标题、菜单、HUD、背包） | [ui/](../src/ui/)、[render/hud.rs](../src/render/hud.rs) |
| 无窗口截图 / 性能指标 / 运行日志 | [capture.rs](../src/capture.rs) / [metrics.rs](../src/metrics.rs) / [runtime_log.rs](../src/runtime_log.rs) |
| 独立工位 / 共享核心与宿主的边界 | [工厂代码入口](design/factory.md#代码入口) |

## 跨模块约定

- **体素是空间基础，不是全部玩法状态。** 普通地形以体素为准；设备的独立状态与工作不必编码进格子，也不能只靠坐标判断是不是原件。见[体素、对象与模拟的职责边界](design/world-state.md)。
- **实体化后仍可编辑、交互和更新（工位）。** 方块操作及其后续更新在[目标实例的域](design/voxel-spaces.md#操作属于哪个域)内执行。实例彼此平级，位姿变化只作用于局部和世界之间的变换。游戏侧还需接入精确页、物理和存档。
- **物流计划不持有物品（远期）。** [端口](design/item-transfer.md#端口不是库存)只提供访问，实际库存由容器或运输对象持有；[自动合成](design/logistics.md)安排生产，不代替设备结算消耗和产出。
- **世界生成是纯函数。** 参数和坐标固定时，移动相机只改变请求的范围和精度，不改变结果。生成器决定东西放在哪里，游戏决定什么时候生成。
- **精度有方向。** 同一份缓存身份下，精细页可以满足粗页请求，反过来不行。瓦片摘要另有采样位置和层数限制，不能只看步长就认为两种表示等价。
- **持久数据与派生数据分开存放。** `.world` 和 `world.sqlite` 是正式数据，`cache.sqlite` 可以随时重建。改变生成语义时要更新缓存身份或版本号。显示设置不影响生成。
- **LOD 优先使用完整体素。** 已生成的部分由精细级逐级聚合，未生成的部分直接按目标精度采样。读取远景不会激活区块。
- **进图按完整首帧放行。** 应用先显示加载页，基础地形就绪后再准备渲染数据。当前视距的整圈 [LOD 和接缝](design/lod.md#进图和首帧)就绪并完成首次绘制后，才启动玩法时钟、输入和常规流式调度。
- **更新资格不等于推进。** 现有模型只在完整页请求中选出玩家附近或额外指定的区块。游戏只推进其中已就绪、有工作的根；离开冻结，返回不补算。按工作原因登记、唤醒与休眠见[按需模拟与活动段（远期，未实现）](design/simulation-scheduling.md)。
- **玩法修改整批提交。** 模拟层计算出全部修改，宿主校验后一次写入，失败就整体取消，然后才发布给渲染层。
- **自然场在被量化成方块或像素之前就可以单独测试。** 天气和气候问题先在 [nature](../factory/nature/README.md) 里检查，再查地形或着色器。

## 自研与第三方库

与体素尺度和体素光学紧密相关的部分自己实现：地形、分页共享缓冲、压缩顶点、Hi-Z、远景 LOD、体素光照和玻璃透射。通用能力用成熟的单点库：`glam`（数学）、`glyphon`（文字）、`gltf` / `image`（资产解析）。`parry3d` 做几何查询，`rapier3d` 推进刚体，两者仅用于[碰撞工位](design/collision.md)，游戏尚未接入。后续按需接入 `hecs`（实体）、`kira`（音频）。不整体迁移到通用引擎。

## 从症状找第一个偏差

例子：「靠近后，空岛才突然出现」。固定种子和机位，逐层往下检查：

1. 同一坐标的精确列和简化列是否都包含岛？瓦片实际采样到了哪些坐标？
2. 摘要是否截掉了上层区间（漏采和容量不足要分开处理）？
3. 摘要里有岛时：瓦片是否就绪，网格是否保留了这一层，切换期间是否仍有覆盖？
4. 几何已经提交时：再查剔除、深度和大气。

气候和天气问题也照这个思路：先在 `nature` 中确认自然场是否正确，再找地形生成或天空着色在哪一步丢了信息。

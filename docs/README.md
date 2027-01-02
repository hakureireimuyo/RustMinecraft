# 文档导航

按你要做的事选择入口。每类信息只放在一个位置，规则见[文档维护](dev/docs.md)。

## 我想……

| 目的 | 入口 |
| --- | --- |
| 了解这个项目 | [根目录 README](../README.md) |
| 玩游戏、查按键和指令 | [游玩指南](guide/play.md) |
| 使用命令行、管理存档 | [命令行](guide/cli.md) |
| 截图、看日志、分析性能 | [调试](guide/debugging.md) |
| 做模型和贴图、打发行包 | [资产制作](guide/assets.md) |
| 开始参与开发 | [项目架构](architecture.md) → [工程规范](dev/conventions.md) → [按模块查找](#按模块查找) |
| 拿到新目标，不知道该先做什么 | [实验室、组装工厂与游戏](dev/workflow.md)：选择最小验证环境，明确何时接入游戏 |
| 判断新状态该放在格子、对象还是模拟系统里 | [体素、对象与模拟的职责边界](design/world-state.md)：格网与体素段、区块装配、状态归属与整批修改 |
| 不知道从哪里验证世界模拟 | [从一台熔炉开始](dev/simulation-validation.md)：先分清更新范围与实际推进，再做游戏异地对照 |
| 找到某样东西的代码 | [代码地图](architecture.md#代码地图)，或下表各设计页的「代码入口」 |
| 了解当前在做什么 | [当前进度](status/progress.md) · [远期方向](status/roadmap.md) |
| 安排开发顺序，判断哪些工作可以并行 | [开发科技树](status/tech-tree.md)：各分支的验收前置与合流场景 |

## 按模块查找

共享库的接口和约定放在库目录，工位的复现命令和判据放在工位目录。涉及游戏装配时，从同一行进入对应的设计页。

| 研究对象 | 模块内文档 | 独立验证 | 游戏接入 |
| --- | --- | --- | --- |
| 气候、构造与天气 | [nature-core](../crates/nature-core/README.md) | [自然场观测](../factory/nature/README.md) | [自然场的使用方](design/nature.md) |
| 地形与群系 | [terrain](../crates/terrain/README.md) · [地貌出现频率与稀有火山（待讨论）](../crates/terrain/docs/distribution.md) | [火山区与山锥](../factory/nature/README.md#怎样区分火山区和单座火山) | [地形生成](design/terrain.md) · [群系](design/biomes.md) |
| 建网与投影几何 | [mesh](../crates/mesh/README.md) | [局部更新回放](../factory/meshing/README.md) · [独立投影](../factory/lighting/README.md#独立投影对照) | [远景 LOD](design/lod.md) |
| 光照与后处理 | [lighting-core](../crates/lighting-core/README.md) · [mellow-core](../crates/mellow-core/README.md) | [固定场景](../factory/lighting/README.md) · [局部光](../factory/lighting/docs/local-lights.md) | [游戏光影](design/lighting.md) |
| 区块更新资格 | [activity-core](../crates/activity-core/README.md) | [三台熔炉](../factory/activity/README.md) | [活动区](design/persistence.md#活动区只有一个调度入口) |
| 独立体素空间 | [voxel-spaces-core](../crates/voxel-spaces-core/README.md) | [选区组装与运动中建造](../factory/voxel-spaces/README.md#实时组装与建造) | [接入边界](design/voxel-spaces.md#当前实现与接入边界) |
| 三维碰撞 | [固定步与扫掠判据](../factory/collision/docs/validation.md) | [碰撞回放](../factory/collision/README.md) | [接入方向](design/collision.md) |

[植被](../factory/vegetation/README.md)、[选档](../factory/lod/README.md)、[可见性](../factory/visibility/README.md)、[玩家运动](../factory/movement/README.md)和[方块交互](../factory/interaction/README.md)各有一个固定场景，工位页给出核心输入和游戏侧的对照点。

## 游戏与跨模块设计（`design/`）

| 子系统 | 解决什么 |
| --- | --- |
| [自然基底](design/nature.md) | 地形、游戏环境和天空如何取用同一套自然场 |
| [地形生成](design/terrain.md) | 地形列怎样交给近景物化、植被和远景瓦片 |
| [群系](design/biomes.md) | 气候怎样决定地貌和地表，以及调参入口 |
| [程序化世界设计原则](design/world-generation.md) | 设计生成算法时，怎样划定问题、组合结果、保留粗精度下的关键特征 |
| [存档](design/persistence.md) | 世界库、活动区、区块提交、备份与恢复 |
| [远景 LOD](design/lod.md) | 已生成和未生成区域怎样共用远景，缓存与逐级聚合 |
| [方块与模型](design/blocks.md) | 方块状态、glTF 模型、交互、点光源与透射 |
| [游戏模拟](design/simulation.md) | 放置与拆除、多格对象、背包与熔炉 |
| [资产协议](design/assets.md) | SQLite 资源包、GLB/PNG、多包覆盖与发行 |
| [天空与云](design/sky.md) | 昼夜、天气、远景云 |
| [光影](design/lighting.md) | 经典、增强与 Mellow Display，阴影、大气和后处理 |
| [组装工厂](design/factory.md) | 共享核心、宿主接入和固定场景的独立判据 |
| [运动中的可建造世界](design/voxel-spaces.md) | 工位中的局部格网、位姿变换、选取与迁移，游戏接入和实体约束待验证 |
| [三维刚体模拟与碰撞查询](design/collision.md) | [体素世界对照](../factory/collision/README.md#体素世界对照)、落地与摩擦、复合拱架、高速撞墙和三维只读回放；尚未接入游戏 |

## 远期设计（未实现）

- [按需模拟与 16³ 活动段](design/simulation-scheduling.md)：让远方设备按需运行，区分更新、只读和休眠。
- [红石激活信号与动态连接](design/redstone.md)：信号传播、设备响应、活塞改线和机载反馈。
- [物品、容器与资源守恒](design/item-transfer.md)：物品状态、共享库存、端口权限和原子交接。
- [物流、生产与自动合成](design/logistics.md)：订单预留、配方依赖、独立货箱运输与箱内物品交接。

## 开发工具

- [工厂中的独立程序](tools/factory.md)按研究问题选择工位，查看命令约定和对应的历史实测。
- [Space Lab 试验台](../labs/space-lab/README.md)提供高度场、天空盒和两种云的实验。[实验方法与迁移](tools/space-lab.md)说明怎样固定条件和带回游戏。

## 开发规范（`dev/`）

- [工程规范](dev/conventions.md)：格式、命令行、模块边界、测试、提交。
- [测试方法](dev/testing.md)：重复测量、截图对照、判定方法。
- [文档维护](dev/docs.md)：信息放在哪里、怎样防止文档臃肿。
- [AI 助手协作规则](../AGENTS.md)

## 资料与历史

- [研究方法与外部资料](research/README.md)：遇到未知问题时如何查找成熟方案，以及已收集的资料。
- [历史归档](history/README.md)：旧路线图、阶段报告、实验记录。内容冻结，数字和结论只对当时的版本有效。

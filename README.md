# RustMinecraft

用 Rust、[wgpu](https://wgpu.rs) 和 winit 编写的桌面体素世界，研究的重点是**超远视距的程序化地形与渲染**。世界由气候驱动的群系生成，随玩家移动流式加载，远处地形按距离逐级降低精度，可以一直看到数千方块之外。玩法部分已经实现了建造和简单的机器（熔炉），作为后续扩展的基础。

## 现有功能

- **地形**：[九种群系](docs/design/biomes.md)（平原、干草原、荒漠、喀斯特、高寒、火山、森林、沼泽、恶地），由气候场平滑过渡；有洞穴、悬崖、空岛、水域和植被。同一种子总是生成相同的地形。
- **超远视距**：近景逐方块绘制，远景用分层 LOD 和共享 GPU 缓冲，按帧预算多线程生成。
- **存档**：命名世界保存在 SQLite 中，支持备份、恢复和缓存重建。
- **玩法**：创造背包、方块放置规则、多格对象（门、长凳）、熔炉和有限背包、游戏内指令。
- **画面**：在[光影页](docs/guide/play.md#光照模式)选择经典、增强或由独立模块包维护的 [Mellow](crates/mellow-core/README.md)。两种增强方案共用昼夜与天气、远景云、级联阴影、PBR、视差和点光源，Mellow 独立提供低太阳远山剪影、本影大气透视、山脊丁达尔体积光束与三级泛光调色。
- **资产**：标准 glTF 模型和 PNG 贴图，打包在 SQLite 资源包中，可以用独立的 Blender 插件发布。
- **开发工具**：无窗口截图、运行日志、性能曲线、Rerun 地形导出、[组装工厂](docs/tools/factory.md)（[植被、选档、可见性、运动和交互](docs/tools/factory.md#固定场景工位)、[世界活动范围对照](factory/activity/README.md)、[局部建网回放](factory/meshing/README.md)、[固定场景光影对照](factory/lighting/README.md#光影表现对照)、[自然场观测](factory/nature/README.md)、[独立体素空间与运动中建造](factory/voxel-spaces/README.md)、[体素碰撞对照](factory/collision/README.md#体素世界对照)与[三维刚体回放](factory/collision/README.md#三维刚体回放)）、[独立画面试验台](labs/space-lab/README.md)。

项目处于活跃开发阶段，存档格式不向后兼容。当前进度见 [status/progress.md](docs/status/progress.md)。

## 快速开始

需要最新稳定版 Rust（2024 edition），以及支持 wgpu 桌面后端（Vulkan / Metal / DX12）的显卡驱动。

```bash
cargo run --release                 # 打开标题界面
cargo run --release -- play         # 直接进入临时世界
cargo run --release -- help         # 命令行帮助
cargo test --locked                 # 运行测试
```

按键与玩法见[游玩指南](docs/guide/play.md)，命令与存档见[命令行](docs/guide/cli.md)。

## 仓库结构

| 目录 | 内容 |
| --- | --- |
| `src/` | 游戏程序：窗口、世界调度、存档、渲染、界面 |
| `crates/grid` | 区块、体素段与渲染聚簇坐标、尺寸、边界和半径（无依赖） |
| [`crates/nature-core`](crates/nature-core/README.md) | 自然基底：气候、构造、动态天气（纯计算） |
| [`crates/terrain`](crates/terrain/README.md) | 确定性地形生成（纯计算） |
| `crates/vegetation-core` | 草本密度场、逐页落点、稳定实例与区域摘要 |
| `crates/lod-core` | 加载页范围与差分、近景档位和远景四叉树选档 |
| `crates/visibility-core` | 相机与视锥、分层深度判定和快照复用 |
| `crates/content` | 方块、物品、模型等只读内容 |
| `crates/voxel` | 稀疏体素段、精确方块状态读写与压缩、有界体素光场（纯计算） |
| `crates/simulation` | 玩法规则：放置、拆除、熔炉（纯计算） |
| `crates/movement-core` | 玩家行走、游泳、飞行、滑翔和体素接触 |
| `crates/interaction-core` | 方块射线选取、实例姿态与绑定光源控制 |
| [`crates/voxel-spaces-core`](crates/voxel-spaces-core/README.md) | 独立体素格网、局部与世界变换、跨格网选取与迁移（工位） |
| [`crates/activity-core`](crates/activity-core/README.md) | 工位与游戏共用的早期区块更新范围模型（纯计算） |
| [`crates/mesh`](crates/mesh/README.md) | 建网工位与游戏共用的贪心建网、压缩顶点、分通道打包与范围管理 |
| [`crates/lighting-core`](crates/lighting-core/README.md) | 光照工位与游戏共用的基础光影算法、参数与 WGSL（不创建设备） |
| [`crates/mellow-core`](crates/mellow-core/README.md) | 第二个光影独立核心：低太阳远山剪影、本影大气、山脊丁达尔光束与 Mellow 显示 |
| `shaders/` | 游戏的 WGSL 绑定、绘制入口与其他着色器 |
| `factory/` | [各自可运行的研究程序](docs/tools/factory.md)与共用显示库 `view/` |
| [`labs/space-lab`](labs/space-lab/README.md) | 独立画面算法试验台 |
| `tools/` | 外部工具和脚本：文档检查、场景生成、发行打包等 |
| `assets/` | 固定场景、字体、资源包目录 |

各模块的职责和代码地图见[项目架构](docs/architecture.md)。

## 文档

- [文档导航](docs/README.md)：所有文档的入口
- [实验室、组装工厂与游戏](docs/dev/workflow.md)：基础还在变化时，怎样独立推进局部设计并接入游戏
- [项目架构](docs/architecture.md)：分层、代码地图、跨模块约定
- [工程规范](docs/dev/conventions.md)与[文档维护规则](docs/dev/docs.md)：参与开发前必读
- [AGENTS.md](AGENTS.md)：AI 助手协作规则

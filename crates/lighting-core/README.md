# 光照共享核心

**现行设计** · [光照工位](../../factory/lighting/README.md) · [游戏光影](../../docs/design/lighting.md) · [工位判据](../../factory/lighting/docs/validation.md)

`lighting` 与 `minecraft` 都从[工作区](../../Cargo.toml)引用同一份 `lighting-core`。核心从 `grid` 取段尺寸、从 `nature-core` 取昼夜周期；宿主传入世界高度上限、时刻、相机和局部光源等数据。核心不依赖地形生成器，也不需要编译任何宿主就能跑单测。

## 共享核心与独立验收

| 边界 | 包含 | 不包含 |
| --- | --- | --- |
| 复用输入 | `terrain` 的地形页和经它重导出的 `grid` 坐标、`content` 的模型几何、灯参数和介质属性、`voxel` 的有界光场、昼夜周期 | 游戏世界实例、渲染器、游戏目录中的 WGSL |
| [远山投影](../../docs/design/lighting.md#远山投影工位) | `lod-core` 选档、`mesh` 侧壁判定和独立投影几何、`visibility-core` 视锥与相机、`terrain` 的简化列。工位持有逐瓦片位置缓冲 | 游戏的瓦片调度、存档摘要、共享显存页和级联缓存 |
| `lighting-core` | 太阳与级联矩阵、日照色板、[分段选灯](src/bins.rs)、[CPU 与 GPU 寻址](src/layout.rs)、局部遮挡与透射、环境光、直射、高光、[后处理参数](src/post.rs)与配套 WGSL | 窗口、世界发布、GPU 资源分配、命令行、探针缓冲与报告 |
| 工厂宿主 | 构造快照和接收面、完整打包、独立资源绑定、分量显示、计数和计时 | 游戏的增量调度、材质包、存档与玩家交互 |
| 游戏宿主 | 读取已发布页、脏页更新、实际材质与天气、绑定和提交、游戏回归测试 | 工厂预设、替身、调参面板、实验记录 |

在核心修改规则和着色器，在工位构造输入和判据。核心变化随两端重新构建生效，接口变化要同时适配两个宿主。工位的观察点、布局选择和测试开关不会自动开启游戏功能。固定输入通过后，还要单独做[游戏光影验收](../../docs/design/lighting.md#验证)，尤其是实际资源布局、跨页编辑和帧时间。

## 代码入口

| 目标 | 入口 |
| --- | --- |
| 昼夜、太阳轨迹与级联 | [日照](src/daylight.rs)、[投影](src/shadow.rs) |
| 分段选灯、体素寻址与可见性 | [分灯](src/bins.rs)、[布局](src/layout.rs)、[占用](src/occupancy.rs)、[静态遮挡](src/visibility.rs) |
| 受光与透射 | [日照和材质](src/light.wgsl)、[局部灯](src/local_lights.wgsl)、[介质](src/transmission.wgsl) |
| 项目显示、Mellow 独立光影包 | [项目后处理](src/post.rs)、[mellow-core](../mellow-core/README.md)、[许可](../mellow-core/src/LICENSE) |

## 验证

`cargo test --locked -p lighting-core` 检查纯计算部分。两端的 WGSL 绑定和实际绘制分别在[工位](../../factory/lighting/README.md#验证共享光照核心)和[游戏](../../docs/design/lighting.md#验证)验收。

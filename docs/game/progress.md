# 当前开发进度

**当前进度** · [文档导航](../README.md)

2026-12-29 **资产公共协议阶段二已完成 [2D 正式切换](acceptance.md#v2-名单与发行)。** 名单、导入、启动与发行只支持 v2。`roster` 在一个事务中同步 37 个材质槽和 63 个模型状态；发行用本次构建的游戏校验将写入 ZIP 的同一批 SQLite 快照。6 套旧材质在仓库外转为 8 张 PNG，重建新包后固定门场景与旧版逐像素相同。已验证携带 WAL 提交的三包发行、独立解压运行及五类失败保留旧 ZIP。旧库需[另行发布](materials.md#从旧库重新发布)，不自动升级。阶段三为独立 Blender 插件改造，Blender 实机互操作、硬件性能和美术效果仍待验收。

2026-12-29 **资产公共协议已接入 2C：[模型覆盖、标准纹理引用与带依赖导出](asset-protocol.md#模型与材质如何关联)。** 启动时先从同一批 SQLite 快照构建候选模型和材质，全部通过后一次安装。显式包失败后可在同一进程修复重试；自动包的可定位错误会撤下整包，跨包冲突不猜测来源。`pack export-model` 原样保留 GLB 和相对 URI 依赖。实测门场景变化 26,407 像素，草地对照与熔炉燃尽后均为 0；[复现步骤](acceptance.md#v2-模型与引用)和[记录](../agent-changes.md)区分客观结果与未验收项。

2026-12-28 **资产公共协议阶段二推进至 2B（[协议说明](asset-protocol.md)）。** 在 2A [v2 SQLAR 原件容器](../../src/assets/pack.rs)基础上，已接入 [v2 PNG 材质编译器](../../src/texture/v2.rs)、第四张 `Rgba8UnormSrgb` 真彩色自发光纹理数组与 `minecraft pack check --combine` 多包叠加检查。运行时合并逻辑目录后再按需读取胜出 PNG（被覆盖文件不读 BLOB），普通方块面与模型材质槽共享同一纹理层，保留非对称法线单次翻转、未预乘半透明边缘、ORM 通道、独立 F0、高度视差和真彩色发光 mip。严格发行检查另读每个包的全部原件。

2026-12-28 已按[自研与第三方库的分工](../architecture.md#自研与第三方库的分工)收口工作区公共依赖并接入 `glyphon` 文字排版。`src/render/hud.rs` 移除源码硬编码的 5×7 ASCII 点阵表与单通道字符图集，内置开源矢量字体 `DejaVu Sans Mono`，禁用宿主机系统字体扫描以保证跨机器渲染一致。纯色底板与性能折线保留无纹理 2D 几何通道，并按调用顺序与各文字层交替混合，界面层仍为无 GPU 依赖的纯状态视图。后续依次推进 SQLite 资产库公共协议阶段二、`parry3d` 连续几何查询与 `hecs` 实体容器。

2026-12-27 已接入 [K3 背包与熔炉](simulation.md#k3-背包与熔炉)。右键开炉，沙子和原木加工成玻璃。背包、炉槽与计时保存在第 4 版世界库，离开活动区冻结。燃烧控制原有 Blender 网格的自发光与绑定灯。无窗口验证覆盖 1、30、144 帧每秒回放、写入失败、重开和恢复。当前有限背包只服务一条熔炼配方，下一阶段 K4 关注移动实体。

2026-12-27 已接入 [K2 多格对象](simulation.md#k2-多格对象的约定)。门的上下两格共用一份朝向、开关和网格。长凳可横跨区块，放置与拆除一次提交。跨界墙挂在相邻区块再次就绪时复查支撑。`minecraft play --map door-study` 可对照门的开关。门直接切换姿态，长凳没有坐下动作。按列生成的固定场景仅支持纵向多格对象。

2026-12-27 [游戏模拟内核 K0、K1](simulation.md) 已接入。`mc-content` 统一管理类型化状态、模型和支撑属性。`mc-simulation` 统一计算创造放置、拆除和管理员编辑的修改集合。无需创建窗口或 GPU 即可验证方块交互，存档冲突会取消整个操作。[验收步骤](acceptance.md#游戏模拟内核)覆盖命令、跨区块附着物和写入失败。

2026-12-27 资产改用公共协议（[决策](../architecture.md#资产采用公共协议)）。阶段一已完成：`glam` 下沉到底层库；6 个特殊方块从自定义 MCMD 无损转为标准 glTF 2.0 `.glb`，内置于 `mc-content`，`assets/models/blocks.mcmodel` 已删除。`minecraft models` 校验内置模型，传入文件名则校验单个导出文件。[阶段二](asset-protocol.md)完成后，阶段三再将 Blender 插件改为调用内置 glTF 导出器，删除 MCMD 打包器。

2026-12-27 已接入 [模型库](block-architecture.md#gltf-模型库)。默认立方体保留合并建网，其他造型使用网格和 UV。熔炉四向放置后能存档重开，火把的十种状态共享一套网格、材质和绑定灯。节点姿态、自发光倍率和点灯强度可按实例临时控制。实体骨骼动画、复杂网格局部光遮挡和远景细节仍待接入。

2026-12-27 [方块架构 P2.1 与 P2.2](block-architecture.md) 已接入近景光源索引和增强光影点光源。火把与萤石按状态照亮地形和草本。P2.3 已接入整格实体和上下半砖的局部硬阴影。P2.4 已接入点光源穿过玻璃时的透射、染色与边框投影。P2.5 已接入同层光线遮挡筛选和远处弱光淡出。

2026-12-27 [方块架构 P1](block-architecture.md) 已接入树叶裁剪、玻璃和冰的混合回退材质、近景部件面覆盖判断、活动区支撑失效更新。红、绿、蓝染色玻璃已接入创造背包和近景太阳光 RGB 透射。

2026-12-27 新建世界可直接选择 `natural` 或 `superflat`。超平坦地面高度为 6。游戏移除固定范围预览和实验性稀疏地形生成，保留流式渲染和已编辑区块的逐级 LOD。世界规格为 MCWL v4，固定场景为 MCSN v2，旧版世界需要重新创建。

2026-12-27 已完成[方块架构 P0.2 和 P0.3](block-architecture.md)。上下半砖和十种火把状态已接入近景建网、碰撞、`/inspect` 和保存。独立光场可验证开关。已接入创造背包、九格快捷栏、鼠标放置、取样、移除和放置时支撑校验。

2026-12-26 的[方块架构路线](block-architecture.md)已完成 P0.1。命名世界按状态保存 16³ 区段，旧库需要另建世界。

2026-12-21 更新云系与地形。其余阶段沿用 2026-12-16 的记录（基线 `9da5b66`）。

## 当前工作

| 主题 | 已落地 | 待办与依据 |
| --- | --- | --- |
| 资产公共协议 | [阶段二 2A 至 2D](asset-protocol.md#实施顺序与验收)已完成：SQLAR 原件、标准材质、模型覆盖、名单与发行快照统一为 v2 | 阶段三：独立 Blender 插件改用标准 GLB 和 PNG 发布，核对外部工具互操作 |
| 世界持久化 | 命名游玩已接入 [SQLite 存档](persistence.md)、[活动区加载与体素段修改](section-persistence.md)，可用 `/setblock` 验证 | 新区块和定时进度已接入[后台写入](../../src/world/streaming/writer.rs)，支持[命令行备份、恢复与缓存清理](persistence.md#正式维护入口)，主库损坏后的独立副本救援待实现 |
| 逐级 LOD | 近景和远景共用[无损叶节点](lod-storage.md#近景和远景共用的叶节点)，跨区块网格按需逐级合并，冷缓存重建可分批暂停和恢复。已完成[无窗口路线实测](lod-storage.md#无窗口路线实测) | [算法瓦片缓存](lod-storage.md#未生成区域的算法瓦片缓存)已支持跨会话复用，混合瓦片仍需采样未知部分。每个采样点保留最上方四层，细小结构可能被略过，侧壁和接缝在绘制前生成 |
| 地形生成 | [生成库](mc-terrain.md)按地貌归集精细与简化规则，水域先塑形再填水 | 粗格点漏采与摘要层数仍限制远景覆盖。回归范围见[提交台账](../agent-changes.md) |
| 天空与云层 | [增强天空](cloud-system.md)绘制二维远云。已移除停用的近景云和云影 | 按固定机位复核天气与光照。云类分布见[候选方向](future.md#天气与云系) |
| 自然地形 | 六个群系独立调参，已新增干草原与独立 `dry_grass` 方块材质。已删除群系专用纹理调色。新增 `--biome` / `MC_BIOME` 单群系调试参数与存档版本 3 | 验证干草原的画面与边界。[设计与资料](biomes.md) · [两轮实测](../history/refactor/results/biome-results.md) · [早期地貌](../history/refactor/results/terrain-history.md) |
| 植被 | 树木、草本和薰衣草共用 `plant_site`。树木、[草丛与薰衣草](section-persistence.md#草丛和薰衣草)均存为体素，草本沿用实例绘制 | 已知近景草本面片轮廓明显，部分草坡侧面保留鲜绿色。连续移动体验待实机反馈 |
| 多尺度 LOD | 已完成 P1–P6，包含洞口漏采、树冠裁剪和往返飞行复测 | 补连续移动逐帧深度检查，比较驻留内存、GPU 页数和上传量。[过程与复测](../history/refactor/results/process-lod.md) · [R1 修复记录](../history/refactor/results/r1-repair-plan.md) |
| 增强光影 | 背光、大气、曝光与屏幕空间接触遮蔽已接入 | 按[固定机位](enhanced-lighting.md)复核背光、大气、[远云](cloud-system.md)和曝光。坡面亮点待补薰衣草材质 |
| 性能优化 | 时间预算、近景半径上限、共享页暂存上传、增量瓦片调度与延迟接缝 | 复测数据、回退方案与审查入口见[性能优化记录](../history/refactor/results/performance-optimization.md)；后续重点转向 GPU 主通道和自然地形远景生成成本 |

## 阶段进度

[阶段设计与实测对照](../history/README.md) · [验收协议](acceptance.md)

| 阶段 | 状态 | 说明 |
|---|---|---|
| S0 可复现基准 | 资源已复核 | 仓库默认包及显式包均绑定 6/42，解码失败 0，见 [R1 复测](../history/refactor/results/r1-repair-plan.md) |
| S1 坐标与世界尺度 | 完成 | 方块半径、缓存锚点与远景坐标；见 [s1-results.md](../history/refactor/results/s1-results.md) |
| S2 稀疏立方体与尺寸实验 | 完成 | `SectionColumn`、16³/32³/64³ 对照；见 [s2-results.md](../history/refactor/results/s2-results.md) |
| S3 高度与存档 | 完成 | 512/1024/2048、存档和缓存隔离；见 [s3-results.md](../history/refactor/results/s3-results.md) |
| S3.5 分层生态生成与植被 LOD | 完成（数据层） | 稳定特征/植株、摘要、实例调度原型；见 [s3-5-results.md](../history/refactor/results/s3-5-results.md) |
| S4 异步流式与背压 | 完成 | 取消、版本、预算、背压；见 [s4-results.md](../history/refactor/results/s4-results.md) |
| S5 四叉树远景与连续 LOD | 静态机位和回滚测试通过 | 已验证瞬移、折返、上传失败恢复，待连续移动逐帧深度检查，见 [R1 复测](../history/refactor/results/r1-repair-plan.md) |
| S6 共享 GPU 缓冲与可见性 | 完成 | 分页共享池、原点 storage、页排序绑定、Hi-Z 相机/几何代次、回收；见 [s6-results.md](../history/refactor/results/s6-results.md) |
| S7 材质与植被绘制 | 部分完成 | 已接入材质过滤和植被实例。待验证承载面与精确页依赖，补覆盖纹理、颜色补偿、植被投影及距离矩阵验收 |
| S8 阴影与大气 | 部分完成 | 植被已接收级联阴影，天空、地形和植被已共享大气计算。已接入四级阴影和分级移动更新，几何变化仍整体失效。待实机验证远景过渡和移动性能 |
| S9 光场与反射 | 原型 | CPU 压缩光场已有单测。先验证跨块传播和移除光源，再接入世界与渲染，环境反射待做 |
| S10 时间稳定性与可选增强 | 部分完成 | 已接入接触遮蔽，动态云影已移除。抗锯齿、GTAO 和体积光待评估 |

早期数据见 [S0 基线](../history/refactor/results/s0-results.md)、[源码快照](../history/refactor/results/baseline-notes.md)和 [R1 审查](../history/refactor/results/r1-review.md)。S6 在 8192 方块半径下曾测得瓦片索引池碎片率约 0.836，复测时跟踪峰值。S7、S9 的实现细节与测试记录见[渲染记录](../history/refactor/results/render-history.md)。

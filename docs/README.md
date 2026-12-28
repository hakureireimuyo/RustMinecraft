# 项目文档导航

全部项目文档统一收拢在 `docs/` 下，按**全局框架、游戏本体（`game/`）、工厂（`factory/`）、实验室（`labs/`）、外部知识库（`knowledge/`）与历史归档（`history/`）**分层维护。

第一次参与开发，先读下面两篇。接手已有工作，先查[游戏当前进度](game/progress.md)。只想运行游戏，直接看[快速开始](../README.md#快速开始)。

## 一、全局框架与外部知识

1. [项目架构与三大部分分工](architecture.md)解释**游戏本体、工厂、实验室**各自的职责边界，以及从底层自然骨架到最终画面的数据流。
2. [开发原则](../AGENT.md)约定协作时机、模块协议边界、验证与交付。
3. [程序化世界的演化架构](world-generation-architecture.md)约定跨自然场、地貌、水文、植被与云系的组合和生成 LOD 规则。
4. [技术参考与外部知识入口](references.md)提供未知复杂问题的四步寻源复刻链路与通用论文/课件/源码入口；探索期收集到的原始公式、常数表与对比笔记存入[外部资料收集库](knowledge/README.md)。

## 二、按三大代码区域查阅

### 1. 游戏本体与核心模块（`docs/game/`）

| 要解决的问题 | 入口文档 | 适用范围 |
| --- | --- | --- |
| 谁决定世界如何变化，如何脱离窗口验证规则 | [游戏模拟内核](game/simulation.md) · [多格对象](game/simulation.md#k2-多格对象的约定) · [熔炉](game/simulation.md#k3-背包与熔炉) | 内容注册、根与成员、跨区块提交、固定步与容器，K0 至 K4 的验收边界 |
| 机械装置和载具运动时，方块怎样继续工作和建造 | [运动中的可建造世界](game/voxel-spaces.md) | 长期架构目标：局部体素空间、机械连接、物理交互、归属迁移与分阶段验证 |
| 方块状态怎样驱动模型、交互与光源 | [方块状态、模型与光照](game/block-architecture.md) | 体素身份、Blender 模型、独立框和点灯、分阶段验收 |
| 隐形的自然基底与动态气象有哪些协议字段 | [自然基底与动态环境](game/mc-nature.md) | `crates/mc-nature` 静态分布与限定空间动态环境场 |
| 洞穴、空岛、水域怎样组合，粗采样会丢什么 | [地形生成](game/mc-terrain.md) | `crates/mc-terrain` 生成接口、事实归属、页与瓦片 |
| 气候怎样决定地貌和植被 | [群系数据流](game/biomes.md) · [候选地貌与水文](game/biome-goals.md) | 群系剖面实现与调参 |
| 天气如何影响画面，云层怎样调试 | [游戏天空与云层](game/cloud-system.md) | 运行时天空着色路径、参数和固定机位 |
| 已生成和未生成区块如何共用远景 | [远景 LOD 数据设计](game/lod-storage.md) | 下一版列摘要、混合来源与缓存复用 |
| 世界身份、进度、缓存和故障恢复如何划分 | [世界存档](game/persistence.md) · [完整区块加载与保存](game/section-persistence.md) | SQLite 世界库、区块提交、活动区、背包与方块实体 |
| 怎样用一个 SQLite 包分发标准模型和贴图 | [资产公共协议阶段二](game/asset-protocol.md) | 下一开发主线：GLB 与 PNG 原件、SQLAR 文件索引、多包覆盖、迁移和分步验收 |
| 当前方块如何绑定贴图 | [方块身份与材质库](game/materials.md) | 现行 v1 九通道材质库、名单同步与资源制作 |
| 怎样复核背光、大气和曝光 | [增强光影](game/enhanced-lighting.md) | 画面目标与复拍方法 |
| 现在做到哪、如何验收、以后做什么 | [当前进度](game/progress.md) · [验收协议](game/acceptance.md) · [未来目标](game/future.md) | 现行交付状态、客观门限与远期扩展边界 |

### 2. 工厂：高倍观测与局部试调（`docs/factory/`）

| 要解决的问题 | 入口文档 | 适用范围 |
| --- | --- | --- |
| 如何在游戏外直接查看和试调不可见的自然场、动态气象与地形响应 | [自然与环境高倍观测台](factory/README.md) | `factory` 多工位通道热力图、游标全因果探针、横截面剖面与参数差值 `Δ` |

### 3. 实验室：脱离系统的独立表现试验（`docs/labs/`）

| 要解决的问题 | 入口文档 | 适用范围 |
| --- | --- | --- |
| 如何脱离全部业务耦合，单独比较和复刻一种视觉表现机制 | [Space Lab 试验台](labs/README.md) | 实验隔离规则，以及 [terrain](labs/terrain.md)、[skybox](labs/skybox.md)、[far-cloud](labs/far-cloud.md)、[block-cloud](labs/block-cloud.md) 独立实验 |

## 三、历史与文档维护

- **历史归档**：早期路线图、阶段任务书、实测数据与已停用的云系原型统一封存在 [历史索引](history/README.md)（`docs/history/`）与 [提交台账](agent-changes.md)。
- **维护文档**：新增或修改文档前读[文档如何随项目演化](maintenance.md)，所有项目文档统一放入 `docs/` 对应子目录，并运行 `python tools/check_docs.py` 核验可达性与相对链接。

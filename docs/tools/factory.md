# 工厂中的独立程序

**工具** · [文档导航](../README.md) · [组装工厂的开发原则](../dev/workflow.md#工厂组装的是模块和运行条件) · 相关：[项目架构](../architecture.md) · [自然基底](../design/nature.md) · [地形](../design/terrain.md)

在仓库根目录执行 `cargo run --locked -p lighting -- --help`，或进入 `factory/lighting/` 运行 `cargo run --locked -- --help`。其他工位用各自的包名。各页示例均从仓库根目录运行，输出路径相对当前工作目录。工位独立运行，输入由各自的场景提供。见[工厂设计](../design/factory.md)。

`inspect` 输出文本，`capture` 导出 PNG，`view` 打开交互窗口。具体支持的命令见各工位的 `--help`。光照需要图形适配器。光照和碰撞的命令在 `--` 后直接写操作名，光照示例中的 PowerShell 变量 `$scene` 从 `--scene` 开始。

| 工位 | 从哪个问题开始 |
| --- | --- |
| [固定场景](#固定场景工位) | 用手工输入验证植被、选档、可见性、运动或交互 |
| [自然与环境](../../factory/nature/README.md) | 怎样对照[火山省、主导群系和山锥](../../factory/nature/README.md#怎样区分火山区和单座火山) |
| [世界活动范围](../../factory/activity/README.md) | 有完整页请求的区块何时推进熔炉 |
| [独立体素空间](../../factory/voxel-spaces/README.md) | 怎样框选组装平台，在持续平移和旋转中开门、拆放、投料，再解组回原址 |
| [近景建网](../../factory/meshing/README.md) | 单格编辑、逐帧发布与整理分别改写了哪些段 |
| [体素光照](../../factory/lighting/README.md) | 如何固定机位比较[光影表现](../../factory/lighting/README.md#光影表现对照)、投影与局部遮挡 |
| [连续碰撞](../../factory/collision/README.md) | 如何检查[局部体素](../../factory/collision/README.md#体素世界对照)、[刚体回放](../../factory/collision/README.md#三维刚体回放)与[单箱扫掠](../../factory/collision/README.md#单箱几何扫掠) |

## 固定场景工位

以下 CPU 程序各自提供 `check` 与 `inspect`。前者通过时打印判据摘要，失败时返回非零退出码。后者同时输出实测数据。点击工位名查看命令、输入和游戏接入点。

| 工位 | 问题 | 样本 |
| --- | --- | --- |
| [vegetation](../../factory/vegetation/README.md) | 相邻地表页会重复种植或覆盖存档吗 | `field` |
| [lod](../../factory/lod/README.md) | 移动时增删哪些页，何时保留父瓦片 | `route` |
| [visibility](../../factory/visibility/README.md) | 墙体开口、相机移动会怎样影响遮挡 | `wall` |
| [movement](../../factory/movement/README.md) | 帧率会影响滑翔吗，半砖能否迈上去 | `course` |
| [interaction](../../factory/interaction/README.md) | 射线选中哪个格子，动作作用于哪个实例 | `objects` |

单独运行一个模块的工位与核心测试，例如 `cargo test --locked -p movement -p movement-core`。用 `cargo tree --locked --workspace -i movement-core` 检查游戏和工位指向的源码。

## 近景建网工位

[编辑与回放命令](../../factory/meshing/README.md)给出写入字节、可见代次和整理开销等字段的读法。对照[逐帧实测](../history/lod/meshing-replay.md)时，先核对地形、编辑轨迹和发布策略。

## 体素光照工位

按[光照工位说明](../../factory/lighting/README.md)固定场景、机位和时刻。下列入口把各组实验的复现条件与实测记录对应起来。

### 远山投影对照

[复现低太阳角下的换档与转身](../../factory/lighting/README.md#远山投影对照)，对照[固定受影面的实测结果](../history/lighting/mountain.md)。

### 独立投影对照

[检查投影几何的缺邻与孔洞](../../factory/lighting/README.md#独立投影对照)，对照[独立投影实测](../history/lighting/shadow-proxy.md)。

### 局部光四组对照

[逐项开关局部光计算](../../factory/lighting/docs/local-lights.md#局部光四组对照)，对照[中庭实测](../history/lighting/atrium.md)。

### 局部掩码字四组对照

[切换打包与读取方式](../../factory/lighting/docs/local-lights.md#局部掩码字四组对照)，对照[读字计数](../history/lighting/word-packing.md)和[帧计时](../history/lighting/word-timing.md)。

### 三维遮挡预判

[核对整盒预判与逐格遍历](../../factory/lighting/docs/local-lights.md#三维遮挡预判)，对照[预判实测](../history/lighting/precheck.md)。

### 沿路径统计空区

[统计原射线路径穿过的空区](../../factory/lighting/docs/local-lights.md#沿路径统计空区)，对照[读取量估算](../history/lighting/path-tiles.md)。

# Agent 改动与提交台账

**历史记录** · [文档导航](../README.md) · [历史索引](README.md)

每次独立改动对应一个提交；本文件记录提交标题、范围、行为变化和验证结果。

## 2026-12-29

### 记录资产协议阶段三：Blender 插件 MC PBR 6.0 与 v2 游戏包互操作验收

- 独立仓库 `MinecraftPbrBlenderExpand` 提交 `05ed438`，插件版本 6.0.0，实测 Blender 5.1.2 后台 `bpy`。更新[操作手册](../guide/assets.md)、[制作边界](../design/assets.md)与[验收步骤](../design/assets.md#验证)。制作母库仍私有；模型、PNG 和本次修改的关系在同一写事务中经游戏检查后提交。游戏代码和默认资产未改。
- 插件 `python3 -m unittest discover -s tests -v` 16 项通过，含 SQL 写入失败回滚；`python3 scripts/package.py` 打包 33 个模块，两次 ZIP 一致。`tests/blender_integration.py` 验证四档 PNG、模型与灯、WAL 中的缺失引用、错误碰撞框及导出中断保护。打包版重开 `scripts/build_examples.py` 生成的 36 个定义和 8 个示例，回读已登记定义的几何、UV、材质、轴心、框和灯一致。实际旧工程仅含 34 个定义；副本重发 36 张 PNG，与阶段二对照包的 8 张同名图逐像素一致。旧库、母库和 `.blend` 的 SHA-256 均未改变。
- `minecraft pack check --combine` 检查完整包、示例包与重发包；`pack export` 的 78 个原件（120,108 B）、`pack export-model` 的 5 个原件（5,372 B）均与对应 SQLAR 行逐字节相同。显式法线贴图模型补导切线后，Khronos glTF Validator 校验 36 个模型、8 个草稿、1 个显式引用模型，0 错误、0 警告。未启用插件的 Blender 通过相对 URI 载入四张 PNG。安装包、工程、重发包及显式引用样本留在本地 `dist/asset-3/`。
- 同一 release 程序、Vulkan llvmpipe、增强光影，固定 `door-study`、种子 42、正午、960×540、`--wait 3 --no-post`。阶段二对照包 → 重发包：绑定均为 6/247，逐像素相同。对照包 → 新示例包：绑定变为 25/247，任一 RGB 通道差超过 10 的像素为 142,675。三次均隔离 0 包、14 层，近景共享池 98,160 B / 2 页，提交分别为 33、61、39 次。远景未收敛；桌面操作、物理显卡与美术效果未验收。截图和日志在本地 `captures/asset-3/`。
- `cargo test --workspace --locked` 489 通过、42 跳过；`python3 -m unittest tools.test_package_release` 4 项通过；`python3 tools/check_docs.py`、`git diff --cached --check` 通过。前一游戏仓库提交 `f6b3d54`。

### 实现资产协议 2D：名单、启动和发行统一使用 v2 资源包

- [名单](../../src/texture/roster.rs)、导入与绑定共用[写事务](../../src/assets/pack.rs)，补表、写入与模型状态刷新失败一起回滚。删除 v1 私有通道编解码和启动探测分支。无包也走 v2 编译，自动发现的 v1 报警隔离，显式加载或写入 v1 拒绝并提示备份和重新发布。无包测试不再读取开发机材质库。
- [发行脚本](../../tools/package_release.py)按显式顺序备份 SQLite，用本次构建的 `minecraft pack check --combine` 严格校验每包原件、最终尺寸及依赖，再原样写入同一批快照。实测三包 ZIP 含程序、三份快照、三个固定场景和字体许可；解压后从无资产的工作目录运行，确认尚在 WAL 中的 `stone.top` 绑定生效。门 GLB 和相对依赖 PNG 导出逐字节相同。v1、制作库、额外草稿表、无效绑定、缺图五次发行失败后，原 ZIP 哈希均未变化。
- 旧库和制作工程先备份，在独立目录将 6 套材质转为 8 张 PNG（639 B），用 `roster` 建库并重复同步 37 个材质槽、63 个模型状态，再次导出全部 PNG 与输入相同。旧版与迁移版门场景逐像素相同；旧游戏库、母库和 `.blend` 哈希均未改变。测试用包与 ZIP 留在本地 `dist/asset-2d/`，未覆盖默认库，未提交素材或转换脚本。
- [固定机位验收](../design/assets.md#验证)：解包 release、Vulkan llvmpipe、增强光影、种子 42、正午、960×540、`--wait 3 --no-post`。无包 → 三包（迁移包、木纹包、门与长凳覆盖包），任一 RGB 通道差超过 10 的像素为门 26,407、草地 0；仅自动发现 v1 时隔离 1 包，门与无包逐像素相同。截图及日志在本地 `captures/asset-2d/render-final/`。

| 门场景 | 绑定 / 总数 | 外部 PNG 张数 / 字节 | 编译套数 / 层数 | 四数组含 mip 估算 B | 素材准备 ms | 首次提交 ms | 进程峰值 RSS KiB |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 无包 | 0 / 247 | 0 / 0 | 0 / 14 | 76,384 | 0.91 | 441.73 | 284,488 |
| 迁移包 | 6 / 247 | 8 / 639 | 6 / 14 | 76,384 | 1.68 | 440.76 | 284,616 |
| 三包 | 9 / 248 | 10 / 829 | 9 / 16 | 87,296 | 5.29 | 442.99 | 281,480 |

外部 PNG 统计不含 GLB、内嵌图片和数据库页；三包另有两个 GLB 共 20,256 B。首次提交不等于 GPU 完成，峰值包含软件渲染和世界加载。这是单次观测，远景未收敛，不能推断真实硬件的性能或画面质量。独立 Blender 插件发布与实机互操作仍待阶段三。

`cargo test --workspace --locked` 489 通过、42 跳过；另跑 `cargo test --locked furnace_gpu -- --ignored --nocapture` 通过，遮罩、灯、面板、燃尽变化像素分别为 2,059、111,131、329,719、0。`python3 -m unittest tools.test_package_release` 4 项通过；改动 Rust 文件的 `rustfmt --check`、`python3 tools/check_docs.py` 和 `git diff --cached --check` 通过。前一提交 `8dfc33b`。

### 实现资产协议 2C：校验后安装 GLB 覆盖，按标准材质引用导出依赖

- [内容库](../../crates/mc-content/src/block/catalog.rs)区分具名套装与有独立槽位、图片和因子的标准材质，逐姿态核对占格、碰撞、选取、控制节点及绑定灯。[宿主](../../src/assets.rs)从同一批只读快照准备模型目录和纹理层，校验后才发布目录并把材质直接交给窗口或离屏渲染。可定位的自动发现坏包整包隔离后重算；显式包错误和无法归因的组合冲突拒绝启动。
- 实跑 `minecraft models`、`pack import`、`pack check --combine` 和 `pack export-model`。底包提供 `timber` 和 `walnut` 基础色，覆盖包提供门、长凳；导出的门（含内嵌自发光 PNG，12,936 字节）和相对路径引用的基础色（95 字节）均经 `cmp` 验证。Khronos glTF Validator 2.0.0-dev.3.10 读取导出文件与相对依赖，0 错误、0 警告、2 条提示。单独显式指定缺图覆盖包时，`capture` 在创建设备前失败且未写图。
- [固定机位](../design/assets.md#验证)使用 Vulkan llvmpipe、增强光影、种子 42、正午、960×540、`--wait 3 --no-post`。无包 → 双包：绑定 0/247 → 2/248，回退 247 → 246，解码失败均为 0，纹理层 14 → 15；双包读取 2 张外部图共 190 字节。任一 RGB 通道差超过 10：`door-study` 26,407 像素，`grass-parallax` 0（逐像素相同）。门场景提交 38 → 59 次，近景共享池均为 98,160 字节、2 页；远景未收敛，不据此推断硬件性能或美术质量。截图在本地 `captures/asset-2c/`。
- `cargo test --workspace --locked` 489 通过、42 跳过；另跑 `cargo test --locked furnace_gpu -- --ignored --nocapture` 通过，自发光、灯、面板、燃尽分别变化 2,059、111,131、329,719、0 像素。`python3 -m unittest tools.test_package_release` 3 项通过。改动的 Rust 文件通过 `rustfmt --check`，`python3 tools/check_docs.py` 与 `git diff --cached --check` 通过。Blender 实机导入、实际显卡帧耗与视觉确认待测；`roster` 和发行仍为 v1。

## 2026-12-28

### 实现资产协议 2B：v2 标准 PNG 多包材质编译与真彩色自发光纹理数组

- 依据[资产公共协议阶段二](../design/assets.md#png-与九种材质属性)：为材质管线新增第四张 `Rgba8UnormSrgb` 真彩色自发光纹理数组（`@group(1) @binding(8)`，`shaders/chunk.wgsl` 与 `shaders/material.wgsl`）及线性辐射率域平均的 `mipmap::Kind::Emissive`，替代原先 `albedo * scalar` 的单通道近似，内置回退与现行 v1 兼容路径保持亮度等价。
- 新增 [`src/texture/v2.rs`](../../src/texture/v2.rs) 及 `minecraft pack check --combine <包...>`：先按包顺序合并逻辑路径与面绑定（`faces` 模式显式空材质切断下层继承且不再回查下层），仅按需读取并解码最终胜出的原件（被覆盖文件不读 BLOB）；解码 `basecolor`（未预乘 Alpha，不透明方块拒绝含透明像素材质）、`normal`（正半球 Z 校验、仅翻转一次 Y→V）、`orm`（`R=AO, G=Roughness, B=Metallic`）、彩色 `emissive`、灰度 `height` 与独立 `f0`，普通方块面与模型具名槽共享同一纹理层，拒绝跨包同套贴图尺寸冲突。
- `cargo test --workspace --locked` 全部通过（游戏本体 386 项，新增彩色发光 mip、六通道标准 PNG 编译与普通/模型槽共享、多包增量继承/被覆盖 BLOB 跳过/显式清空绑定/尺寸冲突单测）。实跑 `minecraft pack check` 单包与 `--combine` 增量包叠加校验、`python3 -m unittest tools.test_package_release` 3 项、`python3 tools/check_docs.py` 与 `git diff --cached --check` 均通过。

### 实现资产协议 2A：v2 SQLAR 标准原件容器与 pack 导入导出校验

- 依据[资产公共协议阶段二](../design/assets.md#容器约定)新增 [`src/assets/pack.rs`](../../src/assets/pack.rs) 与 `minecraft pack <import|list|check|export>`，`mc-content` 补充 `inspect_glb_images` 向宿主返回 GLB 声明的相对图片 URI 或内嵌 PNG 切片（根包不直接依赖 `gltf`）。按 `format_version = 2`、`kind = pack` 和 `sqlar` 未压缩普通文件子集原样存取 `.glb` 与静态 8 位正方形 `.png`，枚举目录只读元数据不加载 BLOB。
- 批量导入在单事务内原子校验提交，任一项失败或提交异常完整回滚且不改写既有 v1 库；校验覆盖规范路径、相对 URI 越根、保留设备名、伪后缀、PNG 块链 CRC32/逐字节截断/尾随多余字节/APNG、同材质贴图尺寸冲突、SQLAR 压缩行与非普通文件 `mode`、导入导出符号链接越界。现行渲染、默认 `roster` 与发行脚本仍保持 v1，留待 2B 至 2D 切换。
- `cargo test --workspace --locked` 全部通过（游戏本体 383 项，含 5 组容器往返、逐字节截断与回滚单测及 CLI 解析单测）。实跑 `minecraft pack import/list/check/export` 导入 `door.glb`（12,540 字节）与带自定义 `tEXt` 块的 PNG（425 字节），并用 SQLite CLI 3.45.1 `-readonly` 执行 `.archive -t` 与 `.archive -x` 独立提取，两组输出与输入原件 `cmp` 逐字节一致。`python3 -m unittest tools.test_package_release` 3 项、`python3 tools/check_docs.py` 和 `git diff --cached --check` 通过。

### 将标准 GLB 与 PNG 原件及 SQLite 轻量资源包列为下一开发主线

- 新增[资产公共协议阶段二](../design/assets.md)，明确制作文件、SQLite 文件索引与绑定、运行时编译的分工。记录九种材质属性的映射、引用与多包覆盖、原件导出、v1 切换和四步验收。同步导航、架构、进度、验收与规范来源，修正插件模型发布和发行包说明。
- SQLite CLI 3.45.1 在临时 SQLAR 样包上以 `-readonly` 执行 `.archive -t` 和 `.archive -x`，`door.glb`（12540 字节）和 PNG（2138 字节）均通过 `cmp`。仅验证容器互操作，游戏仍使用内置 GLB 和 v1 材质库。仅改文档，`python3 tools/check_docs.py` 与 `git diff --cached --check` 通过。

### 将运动中仍可建造和交互的局部体素空间定为长期架构目标

- 新增[运动中的可建造世界](../design/voxel-spaces.md)，区分空间归属、物理约束和功能连接。简单部件不必各建格网，组装体保留真实方块和方块实体，迁移不触发拆除回收。
- 同步导航、项目架构、远期目标、模拟与方块说明。以移动平台上第 99 步的熔炉为对照，记录分阶段验证与失败条件。仅更新文档，不改变运行时、依赖、存档或当前验收范围。`python3 tools/check_docs.py` 与 `git diff --cached --check` 通过。

### 记录体素世界与传统 3D 物理网格的桥接架构方向

- `22f00fa` 的早期方案（已由[局部体素空间方案](../design/voxel-spaces.md)替代）：静态地形保持现有体素存储与建网管线，动态组装结构从体素原子抽离为标准 3D 网格与 3D 物理刚体。
- 记录体素世界兼容传统 3D 物理世界所需的四个对接核心（基于 `parry3d::shape::Voxels` 消除内部接缝的静态地形碰撞桥、方块簇与 3D 网格/复合刚体的原子烘焙协议、统一射线拾取与活动区局部物理锚点、共享深度/PBR 材质/太阳阴影/近景点光源的标准 3D 渲染通道），以及前期 `parry3d` + 远期同源确定性 `rapier3d` 的分步接入边界。仅更新文档，不提前引入未使用的运行时模块；`python3 tools/check_docs.py` 与 `git diff --check` 通过。

### 收口工作区公共依赖，HUD 文字排版换用 glyphon 与内置矢量字体

- 依据[自研与第三方库的分工](../architecture.md#自研与第三方库)：将 `wgpu`、`winit`、`bytemuck`、`image`、`log`、`env_logger`、`pollster`、`serde` 收口至根 `[workspace.dependencies]`，统一游戏本体、`mc-factory` 与 `space-lab` 的依赖声明，并在 `boundaries.rs` 将 `glyphon`、`kira`、`cpal` 列入底层库禁用的宿主依赖黑名单。
- 根包引入 `glyphon 0.12`（与 `wgpu 30.0` 同版本共享），删除 `src/render/hud.rs` 的 5×7 `"0/1"` ASCII 位图表和 128×64 字符贴图，精简 `shaders/hud.wgsl` 为无纹理纯色几何通道。内置 `assets/fonts/DejaVuSansMono.ttf` 及许可证，不扫描宿主机系统字体目录；按绘制顺序归并连续矩形与连续文字图层，保留弹窗遮罩、背包、熔炉和控制台背景板对底层文字的半透明遮盖关系。主界面、暂停菜单、加载页、背包角标与 F3 面板改用 `Hud::text_width` 实测排版宽度。
- `cargo test --workspace --locked` 通过 468 项（其中游戏本体 377 项，新增矢量字体整形光栅化、线性缩放度量与交错图层顺序单测；无头 GPU 忽略项 42 项，当前服务器未安装 Vulkan ICD 驱动）。`cargo check --locked -p minecraft --features rerun`、`cargo fmt --check`、`python3 tools/check_docs.py`、`python3 -m unittest tools.test_package_release` 3 项和 `git diff --check` 均通过。

## 2026-12-27

### 下沉 glam 数学库，方块模型改用标准 glTF 2.0 二进制

- 依据[自研与第三方库的分工](../architecture.md#自研与第三方库)和[资产采用公共协议](../design/assets.md)：`glam` 进入 `mc-content` 与 `mc-simulation`，`Placement`、`PointLight`、`MeshNode`、`Body`、`Bounds::overlaps` 与 `Facing::toward` 改用 `Mat3`/`Vec3`/`Vec2`，三角形与 UV 退化判断改用 `DVec3`/`DVec2`。依赖测试改为只禁止平台与宿主依赖。
- 一次性脚本把 `glowstone`、`stone_slab`、`torch`、`furnace`、`door`、`bench` 从 MCMD v2 无损转为 `.glb`，内置于 `crates/mc-content/models/`，删除 `assets/models/blocks.mcmodel` 与 MCMD 解码器。网格节点原点即旋转轴心，`collision*`/`selection*` 节点提供交互框，`KHR_lights_punctual` 提供点光源。占格与上半砖、火把墙挂的第二姿态移入注册表，普通立方体不再需要模型记录。`minecraft models [模型.glb]` 按文件名校验单个导出文件；发行包不再携带模型文件。
- `cargo test --workspace --offline` 全部通过，其中 `mc-content` 12 项、游戏 374 项（忽略 30 项）。火把十态、熔炉四向灯位、门开关灯位与长凳四框的既有断言在新资产上原样通过。`minecraft models` 与 `minecraft models crates/mc-content/models/door.glb` 实际运行通过，`python -m unittest tools.test_package_release` 3 项和 `python tools/check_docs.py` 通过。SQLite 资产库与 Blender 插件尚未切换，见[当前进度](../status/progress.md)。

### 按固定步推进熔炉，原子保存背包与方块实体

- [K3 背包与熔炉](../design/simulation.md#背包与熔炉)在 `mc-content` 登记物品和方块实体类型，`mc-simulation` 每秒推进 20 步。右键开炉，左键移一个、右键移整栈。九格有限背包与创造快捷栏独立。一根原木可烧两份沙子。只推进玩家周围半径 4 个区块及系统指定区块内已就绪的工作对象，离开冻结。余火控制 Blender 网格自发光和绑定灯，程序可独立覆盖。
- [世界库第 4 版](../design/persistence.md#世界库)新增 MCBG v1 背包与 MCBE v1 稀疏根记录。投料、取物、点火、出料、熄灭和拆炉在提交后发布。计时变化合并到检查点，写入失败或快速折返保留最新值。转向保留炉内数据，拆除时背包装不下则取消。旧库与旧快照不迁移，需保留原件并另建世界。
- `cargo test --locked` 通过 374 项，默认忽略 30 项。`cargo test --workspace --locked` 通过 464 项，默认忽略 42 项。无窗口回放覆盖 1、30、144 帧每秒。跨区块两台炉子同时出料时注入第二次写入失败，两台都停在第 99 步，重试一步重开后各有一块玻璃。`cargo build --locked`、两个核心库的格式及 Clippy 全目标检查、`python3 -m unittest tools.test_package_release` 的 3 项测试、`python3 tools/check_docs.py` 和 `git diff --check` 均通过。
- 实际运行 `minecraft models`、`roster`、`new`、`show`、`play`、`storage`、`backup`、`restore`。在 Xvfb 的 1280×720 游戏窗口中投料，第 29 步关窗。重开读取 113 个区块，新生成 0 个，取货后 `/bag` 显示 `1 GLASS X2`。双向恢复分别读回余火 171 步、加工 29 步与空背包，以及两块玻璃与空炉。示例存档解压后独立重开也能取货。
- 软件 Vulkan 运行 `local_lights` 和 `transmission`，含默认忽略项共 12 项通过。[熔炉离屏测试](../design/simulation.md#验证)的材质、灯、面板和熄灭对照分别变化 2,057、111,653、323,964、0 个像素。`minecraft capture` 复测 `door-study`，种子 42、正午、增强光影、960×540、等待 3 秒和 `--no-post`，近景共享池 98,160 字节，222 个面回退，解码失败 0，远景未收敛。自动自发光与显式动作共用 512 个 GPU 节点。当前只有一条配方，尚未实现生存采集与移动实体。

### 按根状态管理多格方块，接入双格门、长凳和活动边界复查

- [K2 多格对象](../design/simulation.md#多格对象约定)沿用 MCMD v2 与 MCVS v2。门和长凳各用一份 Blender 定义，原有 34 个定义未变。根保存朝向及开关，其余格只记录所属类型和相对偏移。放置变换同步作用于网格、碰撞、选取和绑定灯。默认立方体沿用合并建网。
- 取样、拆除、开关和程序控制解析到根，相邻放置保留实际命中格。模拟层核对旧命中的根和状态，全体成员就绪才允许修改。跨段、跨区块一次提交，失败不发布。载入与备份检查根和成员的双向引用。休眠区块重新就绪时复查两侧墙挂支撑。
- `cargo test --locked` 通过 364 项，默认忽略 29 项。`cargo test --workspace --locked` 通过 451 项，默认忽略 41 项。另用软件 Vulkan 运行 `local_lights` 和 `transmission`，含默认忽略项共 10 项通过。两个核心库的格式检查及 Clippy 全目标检查、发行脚本 3 项测试、`python3 tools/check_docs.py` 和 `git diff --check` 均通过。
- 实际运行 `minecraft models`、`roster`、`maps`、`new`、`show`。63 个公开非空气状态包含 60 个静态状态，按 ID 共用 36 个模型，材质名单含 37 个槽位。缺少新定义的旧库被拒绝。最高点为 513 格的场景在 512 格世界创建前报错，1024 格可创建。插件仓库 `74c30b9` 通过 13 项单测和 Blender 5.1.2 后台联调。解压后重开两个原生工程，36 个正式定义与 8 个示例均能按原始字节回导。
- [门的离屏场景](../design/assets.md#验证)使用 llvmpipe Vulkan、种子 42、正午、960×540、等待 3 秒和 `--no-post`。两次截图一致，近景共享池使用 98,160 字节，222 个未绑定面回退，解码失败 0。远景未收敛，未启动桌面交互窗口。门只切换开关端点。长凳用于验证横向占格，未实现坐下。固定场景仅能按列生成纵向多格对象。

### 提取共享内容与无窗口模拟规则，统一方块操作和跨区块提交

- [K1 实现](../design/simulation.md)将模型、类型化状态与共享二进制读写从地形库移到 `mc-content`。挂法、半砖高度、开关和朝向由合法属性组合产生。支撑与视线属性独立登记，沿用原有方块的支撑能力。没有更改存档或 Blender 资产格式。
- `mc-simulation` 只依赖内容库。创造交互和管理员指令共用规则，统一计算上下和水平附着物变化。宿主按区块核对修改前的状态，一次提交后发布。旧命中、未就绪目标、存档冲突和写入失败均有反例。`/setblock` 和 `/inspect` 可以在创建图形设备前运行。昼夜指令仍使用渲染器，未加入多格对象或定时模拟。
- `cargo test --locked` 通过 358 项。`cargo test --workspace --locked` 通过 440 项，默认忽略 41 项。另用软件 Vulkan 运行 `local_lights` 和 `transmission`，含默认忽略项共 10 项通过。两个新库的 `cargo fmt --check` 与 Clippy 全目标检查通过，未启动交互窗口。
- 实际运行 `minecraft models` 和 `minecraft roster`。对照改动前的程序，51 行模型状态和 35 行材质名单逐项一致。`python3 tools/check_docs.py`、`git diff --check` 通过。

### 明确游戏模拟内核的世界数据归属与分阶段验收

- [K0 设计](../design/simulation.md)确定内容、模拟、宿主和表现的职责，说明世界修改、活动区、失败回滚和时间推进的约束。门、熔炼与生物分别作为 K2 至 K4 的验收场景。
- 更新架构、导航与进度，P2.6 的稀疏实例随 K3 实施。此次仅调整文档，`python3 tools/check_docs.py` 和 `git diff --check` 通过。

### 按放置状态保存熔炉朝向并共享 Blender 网格与绑定灯

- 配套插件 5.0 的 `MCMD v2` 以方块 ID 为键，34 个定义覆盖 48 个静态状态。默认立方体保留地形合并，其他造型使用带原点的 UV 网格。火把十个状态共享一个连通网格、一套 PBR 材质和一盏头部灯。半砖高度、火把挂法与熔炉朝向同时作用于网格、灯和交互框。
- 创造放置让炉口朝向玩家，命令和固定场景可指定 `furnace[facing=east]`。沿用 `MCVS v2` 段调色板。真实世界重开还原四个方向，另测纯四向段只写四个键和 1024 字节索引。熔炉没有冶炼行为。
- 每个网格顶点仍为 12 字节，保留 16 位状态编号。程序按位置和名称临时控制节点、发光倍率与点灯强度，区块卸载或状态替换时释放。逐帧姿态不改变交互框。多格放置与生物骨骼运行时尚未接入。
- `cargo test --workspace --locked` 通过 432 项，默认忽略 41 项。软件 Vulkan 用 `--include-ignored` 运行 `local_lights` 和 `transmission` 共通过 10 项。发行脚本 3 项测试、文档检查、`minecraft roster` 和 `minecraft models` 通过，旧版模型库被明确拒绝。
- 插件仓库 `c8fd7ca` 通过 12 项单测和 Blender 5.1.2 后台联调。安装包重开 34 个游戏定义与 7 个示例，回导字节一致。固定种子 42、正午、960×540、等待 3 秒、增强光影和 `--no-post`，两组放置对照的 6 套网格材质均解码成功，近景共享池各用 62,688 字节。软件 Vulkan 远景未收敛，未启动交互窗口。

### 从 Blender 模型库加载方块几何、交互框、点灯与逐面 UV 材质

- 默认模型迁入 `assets/models/blocks.mcmodel`。游戏维护合法状态、行为和专用渲染，`roster` 同步名单，`models` 校验完整资产。启动和发行包校验同一格式。占格、碰撞、选取与显式绑定的灯独立，现有状态仅支持单格。
- 规则整块保留合并建网。近景方盒可与 UV 三角形混用，主画面与太阳阴影共享角点。补齐格内裁剪边界、混合顶点段对齐、超常规页分配和实际索引统计。远景与局部点光遮挡仍用近似。
- `cargo test --workspace --locked` 通过 427 项，默认忽略 40 项。软件 Vulkan 单独跑 `local_lights` 和 `transmission` 通过 8 项。`python3 -m unittest tools.test_package_release` 通过 3 项。`minecraft roster`、`minecraft models`、文档检查和插件 11 项单元测试通过。Blender 5.1.2 实测全部 44 个状态逐字节往返，并重开 7 个示例完成局部发布验证。
- 在隔离副本借用 `obsidian`、`stone_slab` 渲染炉膛与带锯片的底座。固定种子 42、正午、960×540、等待 3 秒、关闭后处理，额外 5 个网格材质槽均成功加载。16×16 密集炉膛测试提交约 6.94 MiB 近景网格，软件 Vulkan 为 8.3 帧/秒。只验证近景提交，远景未收敛，未启动交互窗口。

### 筛除同层空光路并按距离淡出微弱局部照明

- 为每个接收页维护邻域的逐层 X/Z 占用掩码，新增约 43 KiB GPU 预留。近处保留全部贡献，16 至 48 格逐渐淡出弱光。潜在遮挡与玻璃仍走逐格检查。
- 软件 Vulkan 400×224、64 支火把、固定场景对照，渲染含读回的中位耗时在空地近景和远景分别由 183.7、53.9 ms 降至 44.7、22.0 ms，带墙和染色玻璃时由 180.1、56.4 ms 降至 140.6、45.4 ms。四组图像各 RGB 通道最大差值为 1。结果仅代表本次服务器离屏测试。
- 工作区通过 418 项，默认忽略 40 项。另跑软件 Vulkan 离屏通过 8 项。文档检查通过，未启动窗口。

### 为火把和萤石接入玻璃透射与彩色投影

- 在局部光遮挡路径上累计实际穿越厚度，共用太阳光的玻璃吸收参数和边框过滤函数。局部遮挡缓存由 343 KiB 增至 686 KiB，范围不变。
- 工作区通过 417 项，默认忽略 39 项。软件 Vulkan 离屏验证通过 7 项，覆盖 20 条光线、午夜关太阳阴影后的两类光源、玻璃换色和拆除恢复。文档检查通过，未启动窗口。
- 雪地对照发现无资源包时发亮的萤石会照亮周围，但自身表面过暗。后续需单独处理点亮状态的回退自发光。

### 为火把和萤石接入近景实体与半砖硬阴影

- 对已有完整页生成每格两位的遮挡缓存，编辑或卸载时按页更新。接收面至光源的有限线段跳过光源自身，检查整格与上下半格。新增 GPU 预留 343 KiB，不扩大活动范围。
- 离屏验证在午夜关闭太阳阴影，跨区块检查整块挡光、拆墙还原、上下半砖对不同高度火把的相反遮挡关系和萤石自身透出。当前未接入玻璃染色和软阴影。
- 工作区通过 417 项，默认忽略 39 项。软件 Vulkan 离屏验证通过 7 项，文档检查通过，未启动窗口。

### 接入近景光源索引和火把、萤石的动态照明

- 增强光影从已加载完整页提取模型点光源，按 16³ 接收段筛选。地形与草本接收局部漫反射，太阳阴影关闭时仍可使用。每段最多 64 个光源，尚未处理穿墙和玻璃过滤。
- 火把燃烧端缺少贴图时单独自发光。软件 Vulkan 午夜测试中，同一草地像素从 `[4, 26, 13]` 变为单支 `[79, 101, 20]`、双支 `[112, 136, 32]`，熄灭与拆除后恢复原值。
- 工作区通过 417 项，默认忽略 39 项。另跑离屏验证通过 7 项。覆盖墙挂方向、跨段、卸载重载、密集光源上限和夜间地面读回。文档检查通过，未启动窗口。

### 分离玻璃边框投影与介质透射

- 保持普通玻璃一格 80% 透射率，为外表面增加约 1/16 格宽的边框投影，内部接缝不投影。调整地形与草本的中性补光，保留染色玻璃的逐通道吸收。
- 玻璃网格上传并开启后处理后，正午草地绿色通道在无遮挡、投影中心和边框分别为 148、136、90。35° 斜射时分别为 127、112、78。
- 工作区通过 415 项，默认忽略 38 项。软件 Vulkan 离屏通过 6 项，覆盖 12 条光线、两种太阳角度、染色与拆除还原。文档检查通过，未启动窗口。

### 为普通玻璃增加随穿越厚度变化的浅色投影

- 普通玻璃和空气分开编码。普通玻璃每格透射 80% 的太阳直射光，保留原有染色玻璃参数。近景介质缓存每个 32 位字存十格，GPU 缓冲约 200 KiB。
- 工作区离线测试通过 415 项，默认忽略 38 项。软件 Vulkan 离屏验证 10 条光线、普通玻璃地面变暗、染色过滤和拆除还原。文档检查通过，未启动窗口。

### 接入染色玻璃和近景太阳光 RGB 透射

- 创造背包加入红、绿、蓝染色玻璃。普通和染色玻璃的表面贴图与介质透射独立，玻璃跳过二值阴影深度写入。
- 增强光影使用近景 80³ 介质缓存。仅从已有完整区块提取染色玻璃，沿太阳光线累计各段吸收。地形直射光、太阳高光和草本接收过滤后的光。缓存外玻璃只显示表面颜色。
- 工作区离线测试通过 415 项，默认忽略 38 项。软件 Vulkan 离屏通过 6 项，含 7 条光线的透射数值读回、超平坦地面换色及拆除还原、光照开关、两项快照和存档移动重开。未启动窗口。

### 分离树叶裁剪和玻璃混合并在支撑失效时同步移除附着物

- 树叶裁剪后写深度，玻璃和冰继续混合。三者支持内置回退贴图和外部透明度材质。精确近景仅剔除确认被同区块不透明邻面完全覆盖的部件面。
- 创造放置与世界编辑共用模型附着方向。活动区内撤去支撑时，同一事务清除依赖它的火把和草本。跨区块、跨段、熄灭状态、方向不匹配、失败回滚及重开已覆盖。
- 工作区离线测试通过 414 项，默认忽略 36 项。另用软件 Vulkan 通过保存编辑后移动重开、光照切换及两项快照回归。文档检查通过，未启动窗口。

### 新建世界直接选择自然或超平坦并移除游戏内地形预览和实验生成算法

- 新建页并列显示 `NATURAL` 和 `SUPERFLAT`。超平坦不显示或保存群系，重开后仍按平地高度出生。游戏、固定场景和离屏截图统一流式加载。移除预览会话、烘焙上传分支、`generation-lod`、相关参数、设置及 CSV 列。
- 世界规格更新为 MCWL v4，场景更新为 MCSN v2，重建两份场景资产。旧格式直接拒绝。自然地形的稀疏整页采样仅保留在生成器测试中。游戏继续使用远景瓦片、渲染网格分级和已编辑体素的逐级缓存。可选 Rerun 导出固定读取原点周围 256 × 256 方块的精确列。
- `cargo test --workspace --offline --locked` 通过 412 项，默认忽略 36 项。`cargo build -p minecraft`、`cargo check -p minecraft --features rerun` 和 `python3 tools/check_docs.py` 通过。在临时目录验证 `new`、`set`、`show`、`list`，另核对 `maps` 和 `help`。
- 软件 Vulkan 离屏运行前端截图、保存编辑后移动重开、光照切换和两项游离相机回归，共 5 项通过。`minecraft capture --algorithm superflat --seed 42 --height 512 --resolution 640x360 --converge-frame --wait 30` 使用视距 2/16 区块、远景半径 1024 格、回退材质，连续 10 帧稳定，缺失覆盖为 0。未启动窗口。

### 根据命中高度放置上下半砖并仅合并同格互补状态

- 注册上半砖模型和状态，背包、取样共用一种石半砖。侧面按射线命中高度选半格，内侧水平面补全本格。跨格贴合仍可独立拆除、存储、碰撞与选取。
- `cargo test --workspace --offline --locked` 通过 419 项，忽略 36 项。覆盖斜射命中、天花板放置、两格贴合、单独移除、补全、重载和碰撞。`cargo build -p minecraft`、`python3 tools/check_docs.py` 和软件 Vulkan 离屏 `saved_play_spawn_edit_move_reopen` 通过。未运行窗口。

### 收紧近景太阳阴影并按四级光空间网格复用深度图

- 四层 1536²，半径 12/72/288/1024 格。近级每格 64 纹素，深度图 48 降至 36 MiB。每级一次双线性深度比较，法线偏移随纹素变化，混合在有效投影内完成。以绝对光空间格缓存，整数相机锚点变化只重算采样矩阵。GPU 阴影计时覆盖当帧首个至最后一个脏层。几何变化仍使全部级联失效。
- `minecraft capture --map edge --time 7200 --resolution 800x600 --no-post --wait 3`，`MC_LIGHTING=enhanced`，软件 Vulkan 回退材质。临时固定场景为 32×32 石面，高 6，X=14、Z=14–17 墙高至 9，相机 `[16,9,20,0,-0.65]`。Y=200–350 每行从 X=450 向右测绿色通道 78 到 133 的边缘宽度，中位数 20 降至 2 像素。末轮旧版 32.8 FPS，新着色器首次 24.2、重复 34.7 FPS，仅供离屏验证，未验证独显性能。旧版仅计最后一层阴影，耗时不可直接比较。
- `cargo test --workspace --offline --locked` 通过 417 项，忽略 36 项。软件 Vulkan 单独运行 `lighting_toggle_restores_classic_sky_and_releases_shadow_maps`、`snapshot_replays_frozen_submission_from_the_observer_camera`、`saved_play_spawn_edit_move_reopen`。`cargo build -p minecraft` 和 `python3 tools/check_docs.py` 通过，未启动窗口。

### 同款石半砖点击顶面时原格替换为石头

- 检查完整石头与玩家的碰撞，保留侧面相邻放置，复用单格写入。`cargo test --workspace --offline --locked` 通过 416 项，忽略 36 项，覆盖补全、玩家阻挡、侧面和卸载折返。`python3 tools/check_docs.py` 通过。未运行窗口。

### 接入创造背包、快捷栏和第一人称建造

- Play 默认提供九格无限快捷栏、E 键背包、准星与鼠标放置、移除、取样。沿实际命中面选格，检查玩家碰撞和放置支撑，复用活动体素写入。无名游玩和参数覆盖使用独立 SQLite 临时库。修正超平坦菜单摘要与 `show` 的群系提示。
- `cargo test --workspace --offline --locked` 通过 415 项，忽略 36 项。覆盖输入隔离、格子命中、负坐标、火把、水、台阶与卸载折返。`cargo check -p minecraft`、`cargo build -p minecraft`、`python3 tools/check_docs.py`、临时目录 `new` 和 `show` 通过。
- 软件 Vulkan 回退材质下，`saved_play_spawn_edit_move_reopen` 和 `tile_upload_rollback_and_recovery_across_camera_jumps` 两项离屏回归通过，含背包绘制与创造放置后重开。`minecraft capture --mode play --algorithm superflat --seed 42 --height 512 --resolution 640x360 --converge-frame --wait 30 --output /tmp/superflat-ready.png` 在测试视距下 634/634 瓦片就绪，未启动窗口。

### 新增超平坦测试世界并统一近景与远景地层

- 菜单和命令行可选 `superflat`，支持预览、命名存档和编辑后重开。
- `cargo test --workspace --offline --locked` 通过 411 项，忽略 36 项。`cargo build -p minecraft`、临时目录 `new lab --algorithm superflat --height 512`、`show lab`、`maps` 和 `python3 tools/check_docs.py` 通过。未运行窗口。

### 台阶与火把接入部件建网、独立碰撞和射线选取

- 下半格石台阶支持滑翔落地与步行跨级。火把有五种安装方向，每种支持点亮和熄灭，头部与显式点光源共享变换。`/inspect` 查询第一人称视线命中的状态。部件复用现有材质和 12 字节顶点，远景瓦片略去火把并将台阶近似为石材。
- `cargo test --workspace --offline --locked` 通过 410 项，忽略 36 项。覆盖方向、开关、半格碰撞与选取、重载、分段建网和远景投影。软件 Vulkan 离屏回归 `saved_play_spawn_edit_move_reopen`、`tile_upload_rollback_and_recovery_across_camera_jumps` 通过，采用回退材质。`cargo check -p minecraft`、`cargo build -p minecraft`、`python3 tools/check_docs.py` 通过。未运行窗口程序。

### 模型分别声明几何、透明方式、光学介质和局部光源

- 地形分批和材质名单读取模型，保留原有通道。移除方块定义上的发光与衰减等级。独立光场按状态解析模型，验证萤石开关后邻格亮度为 14、0、14。实时局部照明尚未接入。
- `cargo test --workspace --offline --locked` 通过 407 项，忽略 36 项。软件 Vulkan 离屏回归 `saved_play_spawn_edit_move_reopen` 和 `tile_upload_rollback_and_recovery_across_camera_jumps` 均通过，使用回退材质。`cargo check -p minecraft`、`cargo build -p minecraft` 和 `python3 tools/check_docs.py` 通过。未运行窗口程序。

## 2026-12-26

### 完整体素按注册状态编辑、保存和重载

- 用 16 位状态替换段内方块编号，保留材质和地表的方块查询。命令可切换萤石状态。世界库第 3 版与 MCVS 第 2 版拒绝旧输入。
- `cargo test --workspace --offline --locked` 通过 406 项，忽略 36 项，覆盖同段双状态重开、负坐标、全部状态往返和逐字节截断。`cargo check -p minecraft` 与 `python3 tools/check_docs.py` 通过。

### 记录方块状态、模型与手工光源的分阶段设计

- 明确稳定状态键、模型与材质边界、活动区和光照职责，列出分阶段验收条件。`python3 tools/check_docs.py` 通过。

### 分离方块碰撞、选取、替换和渲染属性

- 行走、滑翔和植株支撑按整格碰撞判断。玻璃、树叶和冰可提供支撑并阻挡玩家，视线剔除仍可穿过。选取与替换属性供后续普通交互使用，`/setblock` 保留直接编辑能力。
- 地形分批依据绘制类型分配立方体、透明材质和水面，跳过空气与植被实例。用石头构造 LOD 几何覆盖测试，混合批次核对实际索引。新增全表属性、碰撞、支撑和重载回归。
- `cargo test --workspace --offline --locked` 通过 403 项，忽略 36 项。软件 Vulkan 离屏回归 `saved_play_spawn_edit_move_reopen` 和 `tile_upload_rollback_and_recovery_across_camera_jumps` 均通过。`cargo check -p minecraft` 和 `python3 tools/check_docs.py` 通过，未启动窗口。

### 草丛和薰衣草随区块体素生成、编辑和保存

- 新区块首次物化时把草丛和薰衣草写入空气格。命名世界沿用体素段和方块名调色板。读库时从体素提取草本索引，旧区块不补种。移除不透明支撑可同时清除跨段植株。草本可穿过，不生成地形立方体面。
- `MLLF` 第 2 版缓存地表与单株位置。实例绘制优先读取已知区块，空列表同样屏蔽程序化候选。保留未知区域预览和风摆。远处区域摘要仍是概率统计。新增原地编辑、迟到候选、跨区段支撑、存档重开和叶缓存校验回归。
- `cargo test --workspace --offline --locked` 通过 401 项，忽略 36 项。软件 Vulkan 离屏复跑 `saved_play_spawn_edit_move_reopen` 和 `tile_upload_rollback_and_recovery_across_camera_jumps` 均通过。`cargo check -p minecraft`、`cargo build -p minecraft` 和 `python3 tools/check_docs.py` 通过，未启动窗口。

### 远景按变更分支向渲染器提交叶瓦片差异

- 调度器按四叉树根记录最近一次选择变化的版本。渲染器按已提交版本重选变化分支，局部更新叶集合与邻接关系。上传失败撤销暂存的叶变更，重试可读取同一批变化。完整调度、预算受限、近景覆盖变化或层差需要连锁拆分时回到全量选择。
- 子节点使用定长数组，增量选择跳过距离排序，超出局部或全局预算时保留完整路径的距离优先级。新增跨版本追赶、预算回退、上传回退与接缝连锁拆分对照。
- `cargo test --workspace --offline --locked` 通过 398 项，忽略 36 项。另跑 `compare_branch_selection_updates`，三轮各 100 次合成移动的最终叶集合逐步一致，选择与边界差分平均每步全量 0.534 毫秒、增量 0.258 毫秒，不含 GPU。软件 Vulkan 离屏上传失败恢复和存档重开测试通过。`cargo check -p minecraft`、`cargo build -p minecraft` 和 `python3 tools/check_docs.py` 通过，未启动窗口。

### 局部检查远景瓦片层差与接缝并按变更提交网格

- 缓存已提交的叶集合与尚缺子摘要的边界。根据叶集合差异沿边定位邻居，局部传播 2:1 平衡拆分。近景变化按聚簇反查附近瓦片，邻居高度原地更新时同步重建受影响的接缝。首次加载和大范围切换保留整组检查。
- 延迟补缝复用已提交的拓扑，只处理待办项。网格上传成功后才提交增删和替换，失败保留原网格、原点槽与拓扑。可见集合变化时仍需收集叶键并做集合差分。
- `cargo test --workspace --offline --locked` 通过 397 项，忽略 35 项。另跑 `compare_local_tile_edges`，4096 瓦片局部拆分与合并 100 次，每次复查至多 8 块，结果与全量一致，CPU 平均 1.50 毫秒降至 0.42 毫秒。软件 Vulkan 离屏上传失败恢复与存档重开测试通过。`cargo check -p minecraft`、`cargo build -p minecraft` 和 `python3 tools/check_docs.py` 通过，未启动窗口。

### 近景覆盖部分子瓦片时及时切换远景父子网格

- 远景调度器判定子级就绪时只等待已请求的兄弟节点。被近景完全覆盖的子瓦片无需生成，最后一个可见子瓦片到达即可通知渲染器更新。
- `cargo test --workspace --offline --locked` 中 `near_covered_sibling_does_not_block_edge_publication` 及原有的整组发布测试通过。

### 按 16³ 区段切换距离 LOD 并局部更新远景四叉树

- 远景与植被按相机所在区段中心选档，实际相机仍负责投影和剔除。区段内不定时重选，来源、地表、可见配置和异步发布独立生效。植被缓存各组最近切档余量。
- 已收敛的远景按三维距离和投影误差计算子树安全半径，跳过未越界的子树，局部拆分或合并。根范围、近景覆盖或配置变化以及未收敛时保留完整调度路径。可见集合变化时仍进行全局接缝检查。
- `cargo test --workspace --offline --locked` 通过 394 项，忽略 34 项。72 个移动、升降和折返样本的请求与可见集合均与相同区段中心的全量重算一致。另跑两项 CPU 对照和两项软件 Vulkan 离屏测试，覆盖远景上传失败恢复、传送、编辑和重开，全部通过。`cargo build -p minecraft` 和 `python3 tools/check_docs.py` 通过。未启动窗口。

### 按空间分组复用植被绘制批次并跳过重复上传

- 游戏与离屏采集按 128 格分组缓存植被批次。实例页、地表发布、区块装卸和植株跨级触发对应组重算。覆盖统计随视角更新，批次未变时保留 GPU 缓冲区。调度已完成且需求范围相同时跳过重建队列。
- `cargo test -p minecraft vegetation::cache -- --include-ignored --nocapture` 比较跨级、负坐标、地表和页面变化。合成 65536 株、60 帧移动时绘制计划逐帧一致，完整规划平均 6.81 毫秒，缓存路径 1.59 毫秒。固定地面高度，仅测 CPU 分组规划。
- `cargo test --workspace --offline --locked` 通过 391 项，忽略 34 项。另跑 `saved_play_spawn_edit_move_reopen` 软件 Vulkan 离屏存档回归通过。`cargo check -p minecraft` 和 `python3 tools/check_docs.py` 通过。未启动窗口。

### 移动时复用细分结果不变的远景瓦片集合

- 已收敛时比较根范围、配置和各层细分结果，叶数上界超过预算时仍按距离重选。待处理数量由请求、已发布和失效集合的大小计算。
- `cargo test -p minecraft terrain::tile::scheduler` 通过 7 项。`compare_settled_tile_motion -- --ignored --nocapture` 在 1165 个合成叶瓦片上逐帧比较 100 次，集合一致，完整调度与选择平均 925 微秒，复用检查 65 微秒。仅测 CPU，未包含网格和 GPU。

### 新增独立的实机运行日志并记录存档与渲染过程

- 标题界面、`play`、`open` 和 `preview` 可传 `--runtime-log`，每次启动写入一份 `logs/runtime-*.log`。记录会话事件、警告与错误，每秒汇总区块、LOD、植被、网格、存储等待与窗口呈现。后台使用有界队列，正常退出排空。原有 `--metrics` CSV 保持独立。
- `cargo test --workspace --offline --locked` 通过 389 项，忽略 32 项。另跑 `saved_play_spawn_edit_move_reopen` 软件 Vulkan 离屏测试，检查区块生成、读库、方块修改、进度保存与重开事件，结束时丢弃 0 条。未启动窗口。
- `cargo check -p minecraft`、`cargo build -p minecraft` 和 `python3 tools/check_docs.py` 通过。临时目录用缺失存档测试两开关的四种组合，`RUST_LOG=off` 下独立日志仍保留启动失败原因。

### 修复后台读库期间退出后立即重开的世界写锁冲突

- 关闭会话时等待当前数据库读取结束，撤销旧区块和远景任务的读库入口。后台写线程仍完成已接收的存档请求。
- `closing_world_releases_lock_even_with_an_active_reader` 在修复前重现无法取得世界写锁，修复后立即重开成功，旧读取句柄失效。退出排空测试和软件 Vulkan 离屏游玩测试也通过，未运行窗口。
- `cargo test --workspace --offline --locked` 通过 387 项，忽略 32 项。`cargo check -p minecraft`、`cargo build -p minecraft` 和 `python3 tools/check_docs.py` 通过。

### 修正命名世界加载提示并离屏验证出生、编辑和重开

- 加载界面和日志按成功交付的完整区块区分读库与新建。离屏测试与游戏共用出生就绪条件，使用临时命名世界和正式渲染器。
- `cargo test -p minecraft saved_play_spawn_edit_move_reopen -- --ignored --nocapture` 在软件 Vulkan 下通过。默认出生区首次新建 1257 个完整区块，重开全部读库。缩小视距后移动 384 格再返回，检查萤石体素和中心像素，重开后再次检查并确认时间恢复到 123 秒。未启动窗口。
- `cargo test --workspace --offline --locked` 通过 386 项，忽略 32 项。`cargo check -p minecraft`、`cargo build -p minecraft` 和 `python3 tools/check_docs.py` 通过。

### 接入命名世界备份、恢复、空间查询与缓存清理命令

- `backup` 发布前逐区块校验，`restore` 先保留当前快照再事务恢复同一世界。`storage` 列出快照编号与磁盘占用，`clear-cache` 预检路径后只清理缓存库及日志。写操作与游玩共用世界锁。
- 在临时目录实际运行四个命令，强制终止未提交的 SQLite 写入进程，重新开库保留 45 秒进度，恢复至 12 秒后用恢复前快照回到 45 秒。测试另覆盖体素恢复、坏段、写锁、符号链接和非法编号。未启动窗口。
- `cargo build -p minecraft --offline --locked`、`cargo check -p minecraft --offline --locked` 通过。`cargo test --workspace --offline --locked` 通过 386 项，忽略 31 项。`python3 tools/check_docs.py` 通过。

### 保存进度失败时保留当前世界并允许重试

- 返回标题、切换世界和主动关闭窗口都等待显式保存成功。定时进度写入失败提示后继续重试。区块读写失败和后台写线程断开仍按存储故障处理。
- 将世界库临时切成只读，检查保存失败保留旧进度，恢复可写后在原会话保存并重开。已通过退出排空、自动保存重试及工作区回归测试，未运行窗口程序。

### 为命名世界增加有容量上限的算法远景瓦片缓存

- `cache.sqlite` 新增 `generated_tiles`，同步和后台查询先检查完整区块，再按需解码纯算法瓦片。混合输入、共享边界上的真实体素优先。每个世界最多 8192 条，压缩后每条最多 16 KiB。
- 新增八级摘要往返、截断和非法输入、跨会话修复、边界修改与淘汰测试。[长路线复测](../design/lod.md#验证)复走 1304 次纯算法请求全部命中，累计等待从 8874 降至 2203 毫秒，首次探索多用 570 毫秒。
- `cargo check -p minecraft --offline --locked` 通过。`cargo test --workspace --offline --locked` 通过 382 项，忽略 31 项。单独运行 `saved_world_short_route` 和 `saved_world_scale_route` 均通过。`python3 tools/check_docs.py` 通过。未启动窗口。

### 验证命名世界长距离往返时的存档与逐级 LOD 复用

- 新增长短两条无窗口测试路线，仅在测试构建统计区块流式加载、瓦片任务和地表缓存。检查活动范围、预算回收、修改与进度重开、复走写入的来源版本。游戏运行逻辑和存档格式保持不变。
- [长路线](../design/lod.md#验证)五趟共 10240 格，完整区块保持 1009 个。复走时叶节点查询全部命中，仅补建终点两个过期粗级节点。纯算法摘要占复走瓦片任务累计耗时的 86.2%。
- `cargo check -p minecraft --offline --locked` 通过。`cargo test --workspace --offline --locked` 通过 378 项，忽略 31 项。另单独运行 `saved_world_short_route` 和 `saved_world_scale_route`，均通过。`python3 tools/check_docs.py` 通过。未启动窗口。

### 让近景降级和远景网格共用无损地表叶节点

- 删除独立地表页的读写。`lod_patches` 深度 0 合并完整区间相同的相邻列，近景按请求步长采样，远景提取最上方四层外露面。粗级仍只存简化网格。降级优先复用尚未卸载的精确列，冷加载直接从体素段恢复列。
- 在临时世界遮蔽体素段表后，并发近景和远景请求对同一区块只写入一次。释放完整区块后四档精度仍可查询。测试覆盖深层实体、内部材质、空隙、覆盖材质、截断与非法矩形。
- `cargo check -p minecraft --offline --locked` 通过。`cargo test --workspace --offline --locked` 共 378 通过、29 忽略、0 失败。`python3 tools/check_docs.py` 检查 64 页、829 个链接，0 错误。未运行窗口程序。

### 将远景网格冷缓存重建拆成可暂停和取消的批次

- 命名世界按深度优先顺序分批构建，单批最多 32 步，时间目标 3 毫秒。最多同时派发两批，暂停任务保留预算和父级进度，不持有数据库锁。取消时丢弃过期进度，完整结果才进入渲染。
- 64 个区块的测试覆盖预算占满时继续推进、取消暂停和已派发任务、避免部分发布，以及重开世界后清空测试缓存并经 Rayon 重建。异步结果与同步查询一致。
- `cargo check -p minecraft --offline --locked` 通过。`cargo test --workspace --offline --locked` 共 376 通过、29 忽略、0 失败。`python3 tools/check_docs.py` 检查 64 页、828 个链接，0 错误。未运行窗口程序。

### 将按需合并的跨区块表面网格接入远景绘制

- 命名世界在 `cache.sqlite` 中按空间版本保存上下表面矩形。每级只从四个直接子节点降采样并重新合面，命中后停止向下读取。活动区共享精确数据，未知采样点仍走算法。每个采样点保留最上方四层。
- 正式瓦片直接绘制真实矩形并裁掉近景覆盖，侧壁和接缝沿用邻居判断。负坐标下四个区块拼成的 32×32 平台只发射一对水平面，保留上下不同材质。单区块修改后依次请求三个精度各写入一个节点，重复请求无新增写入。
- `cargo check -p minecraft --offline --locked` 通过。`cargo test --workspace --offline --locked` 共 375 通过、29 忽略、0 失败。`python3 tools/check_docs.py` 检查 64 页、828 个链接，0 错误。未运行窗口程序。

### 将新区块提交和定时进度保存移入世界写入线程

- 命名世界以后台队列顺序写入新区块和定时进度，显式保存等待回执，退出排空已接收的请求。活动区索引独立加锁，提交期间保留任务预算并阻止重复派发。离开后到达的回执不能把过期区块发布回近景。
- 取消对旧版独立时间文件的检测与阻断，不读写或转换旧进度。当前世界库仍校验格式和生成定义。
- `cargo check -p minecraft --offline --locked` 通过。`cargo test --workspace --offline --locked` 共 373 通过、29 忽略、0 失败，覆盖阻塞写入时移动与返回、退出排空、批量失败和自动保存失败后恢复。`python3 tools/check_docs.py` 检查 64 页、828 个链接，0 错误。未运行窗口程序。

### 将命名世界的体素存档、活动区和按需远景接入正式游戏

- 游戏会话使用 `world.sqlite` 保存定义、进度和体素段。玩家与系统请求共用活动集合，后台读取和生成完成后先校验任务，再批量提交新块。新增 `/setblock`，事务成功后发布近景刷新。
- `cache.sqlite` 按需复用步长 1、2、4、8 的地表页。远景瓦片共享活动区地表，未知区域采用算法，已生成空列保持为空。变化区块离开活动区后刷新相交瓦片，保留旧覆盖直至新结果就绪。
- 临时覆盖不写回。锁冲突、旧时间文件、损坏记录和定义冲突均显式报错。保留 `bake` 作为生成前的可选输入。当前沿用瓦片网格，尚未接入跨区块三角形简化，主线程批量提交的帧耗时待本地评估。
- 无窗口验证通过。`cargo check -p minecraft --offline --locked`，`cargo test --workspace --offline --locked` 共 369 通过、29 忽略、0 失败。`python3 tools/check_docs.py` 检查 64 页，0 错误。未启动窗口程序。

### 对比共享顶面颜色与逐三角形附图的逐级传递

- [共享顶图实验](lod/lod-experiments.md#多个三角形共享顶面颜色)检查解码后的单层顶图过滤、简化面取色与附加字节数。三级雪线目标全部命中，背景无变色，台地存在侧面取顶图的情况。仅修改无窗口测试和文档。
- 带 meshoptimizer 0.20 运行 `cargo test -p minecraft lod_storage::bench::transfer -- --include-ignored --nocapture` 通过 6 项。`cargo test --workspace --offline --locked -j 3` 通过 363 项，忽略 29 项。`python3 tools/check_docs.py` 检查文档链接。

### 验证斜面局部颜色随解码网格逐级传递

- [三角形颜色对照](lod/lod-experiments.md#三角形局部颜色的逐级重采样)复用台地、雪线和逐级简化。LOD 4 保留 14/15 个雪线区域，同时有 9 个背景区域变色。仅修改无窗口实验和文档。
- 带 meshoptimizer 0.20 运行 `cargo test -p minecraft lod_storage::bench::transfer -- --include-ignored --nocapture` 通过 5 项。`cargo test --workspace --offline --locked -j 3` 通过 362 项，忽略 29 项。`python3 tools/check_docs.py` 检查文档链接。

### 验证合面前按连续色带估算附图收益

- [估算对照](lod/lod-experiments.md#合面前估算附图收益)比较 32 组样本的三级压缩成本，限制为单向切换。连续色带法比事后最小值多 727 B。只改无窗口实验与文档。
- `cargo test -p minecraft lod_chart -- --nocapture --test-threads=1` 通过 3 项。`cargo test --workspace --offline --locked -j 3` 通过 361 项，忽略 28 项。`rustc --edition 2021 -O src/world/mesher/tests/lod_projection/charts/cost/timing.rs -o /tmp/lod-chart-time && /tmp/lod-chart-time` 单片计数和选择约 92 至 165 ns。`python3 tools/check_docs.py` 检查文档链接。

### 对比混合材质边界与局部附图的合计成本

- [八组轴向样本](lod/lod-experiments.md#保留材质边界与附图的合计成本)对比网格和附图的压缩载荷，分开检查原格细节和远景像素均色。只改无窗口测试与文档。
- `cargo test -p minecraft lod_chart -- --nocapture` 通过 2 项。`cargo test --workspace --offline --locked -j 3` 通过 360 项，忽略 28 项。`python3 tools/check_docs.py` 检查文档链接。

### 测量斜面共享边的分级贴图色差与平均色误差

- [固定 mip 对照](lod/lod-experiments.md#接缝色差与平均色)按原始面绑定读取本地 SQLite，单列回退与非不透明边。服务器无真实材质库，以细条和宽条验证差异。只改无窗口测试与文档。
- 带追踪库运行 `cargo test -p minecraft active::lod::tests::lossy -- --include-ignored --nocapture` 通过 7 项。临时宽条纹 SQLite 库下运行 `lossy::trace --include-ignored` 通过 4 项。`cargo test --workspace --offline --locked -j 3` 通过 359 项，忽略 28 项。`python3 tools/check_docs.py` 检查文档链接。

### 对比逐级简化斜面的原面与主轴纹理投影

- [无窗口 UV 对照](lod/lod-experiments.md#斜面纹理投影对照)复用共同简化分组，检查六向映射、拉伸、UV 退化与共享边连续性。仅修改测试和文档。地形 LOD 4 主轴投影消除了 20 个 UV 压成线的情况，166 条检查边中 16 条相位不连续。
- 带追踪库运行 `cargo test -p minecraft active::lod::tests::lossy -- --include-ignored --nocapture` 通过 7 项。`cargo test --workspace --offline --locked -j 3` 通过 358 项，忽略 28 项。`python3 tools/check_docs.py` 检查文档链接。

### 追踪双层台阶的可见石面并独立检查网格自交

- [来源与相交回归](lod/lod-experiments.md#追踪侧面倾斜与表面自交)记录简化前后存活面编号，对比原库与临时追踪库的索引。16 个俯视石头样本来自 4 个外露侧面。另查出 50 对顶底面交叉和 32 对共面重叠。仅修改无窗口测试、工具与文档。
- 带追踪库运行 `cargo test -p minecraft active::lod::tests::lossy -- --include-ignored --nocapture` 通过 5 项。`cargo test --workspace --offline --locked -j 3` 通过 357 项，忽略 27 项。`python3 tools/check_docs.py` 检查文档链接。

### 对比逐级有损简化的网格成本与上下表面错配

- [P4 有损对照](lod/lod-experiments.md#p4-有损简化与上下表面)使用存档区块和双层台阶，保留外壁至父级裁剪，按绘制类别检查开放边。比较四种简化策略，分别记录最近面错配和俯视、仰视材质。仅新增无窗口实验和回归，不改游戏或存档入口。
- `cargo test -p minecraft active::lod::tests::lossy -- --include-ignored --nocapture` 通过 3 项。`cargo test -p minecraft lod_storage -- --include-ignored` 通过 6 项。`cargo test --workspace --offline --locked -j 3` 通过 356 项，忽略 26 项。`python3 tools/check_docs.py` 检查文档链接。

### 验证正式体素网格的按需逐级合并与跨会话缓存

- [P4 原型](lod/lod-experiments.md#p4-逐级网格缓存原型)连接活动区块、世界空间版本和独立 SQLite 缓存。验证已知空气、负坐标、跨界材质、逐级与跳级请求、未提交网格、写入失败和恢复。仅测试构建启用。
- 16 个真实地形区块无损合并后，最大单节点载荷由 2,760 字节增至 18,210 字节，后续需要验证有损简化预算。`cargo test -p minecraft world::database -- --nocapture` 通过 26 项。`cargo test --workspace --offline --locked -j 3` 通过 354 项，忽略 25 项。`python3 tools/check_docs.py` 检查文档链接。未启动窗口程序。

### 验证活动区域的体素修改、冻结与重入

- [P3 同步原型](../design/persistence.md)合并活动区域，直接修改当前体素，复用玩家碰撞、射线遮挡和近景建网。新增地形与待保存修改共同提交，失败后保留冻结副本。游戏存档入口未切换。
- `cargo test -p minecraft world::database` 通过 18 项。`cargo test --workspace --offline --locked -j 3` 通过 346 项，忽略 25 项。`python3 tools/check_docs.py` 检查文档链接。未启动窗口程序。

### 剔除竖直相邻实体材质之间的内部面

- [近景建网](../../src/world/mesher.rs)检查上下接触段，避免按实际体素材质分段后在石头和泥土之间生成不可见的面。保留水床和岸边，对照逐方块建网的面数、材质和 AO。
- `cargo test -p minecraft world::mesher::tests` 通过 26 项，忽略 2 项。`cargo test --workspace --offline --locked -j 3` 通过 342 项，忽略 25 项。`python3 tools/check_docs.py` 检查链接。

### 验证完整体素区段的增量保存与跨区块事务恢复

- [P2 区块事务](../design/persistence.md)增加名称调色板、紧密索引、区块存在性、空间修订和恢复代次。验证真实区块重开、局部更新、全空气、损坏与失败回滚。仅测试构建使用临时库，未切换存档。
- `cargo test -p minecraft world::database -- --nocapture` 通过 14 项。`cargo test --workspace --offline --locked -j 3` 通过 342 项，忽略 25 项。`python3 tools/check_docs.py` 检查链接。

### 验证世界数据库身份、事务保存与备份恢复

- [P1 世界头原型](../design/persistence.md)使用临时 SQLite 库，验证单写者、过期写入、更新和提交失败、备份校验及恢复后的修订号。仅测试构建启用，未切换游戏读写路径。
- `cargo test -p minecraft world::database` 通过 7 项。`cargo test --workspace --offline --locked -j 3` 通过 335 项，忽略 25 项。`python3 tools/check_docs.py` 检查链接。

### 对照三维表面分块烘焙与混色附图成本

- [轴向对照](lod/lod-experiments.md#三维表面的局部附图)覆盖桥、洞穴、台阶和生成地形。验证逐级解码、独立过滤与留边，未改运行时。
- `cargo test -p minecraft lod_charts -- --nocapture` 通过。`cargo test --workspace --offline --locked -j 3` 通过 328 项，忽略 25 项。`python3 tools/check_docs.py` 检查链接。

### 验证逐级网格材质传递与细线丢失

- [材质传递实验](lod/lod-experiments.md#逐级传递真实材质)复用三级简化网格，对比重心、七点投票与固定几何下的错配下限，验证交叉细线逐级过滤后的底色和压缩成本。仅改测试与文档。
- `cargo test -p minecraft lod_storage -- --include-ignored --nocapture` 通过 6 项。`cargo test --workspace --offline --locked -j 3` 通过 327 项，忽略 25 项。`python3 tools/check_docs.py` 检查链接。

### 实测多级 LOD 网格编码与 SQLite 缓存成本

- [存储实验](lod/lod-experiments.md#网格编码与数据库占用)对比三级真实地形网格的两种编码、两档压缩、两种合成材质输入和 SQLite 表布局及页大小。增加损坏记录和重开回归。仅使用临时数据库，未改游戏运行时或存档。
- `cargo test -p minecraft lod_storage -- --include-ignored --nocapture` 通过 3 项。`cargo test --workspace --offline --locked -j 3` 通过 325 项，忽略 24 项。`python3 tools/check_docs.py` 检查链接。

### 验证相邻区块独立简化边界和跨级过渡带

- [边界实验](lod/lod-experiments.md#逐级边界和跨级过渡带)用 16 个区块检查角点释放、三轮轮廓一致性和过渡带边配对，增加薄层交叉反例。仅改测试和文档，未改存档或运行时。
- `cargo test -p minecraft lod_seams -- --nocapture` 通过 4 项。`cargo test --workspace --offline --locked -j 3` 通过 323 项，忽略 23 项。`python3 tools/check_docs.py` 检查链接。

### 验证贪心网格切边、折叠来源与远景边界预算

- [几何实验](lod/lod-experiments.md#折叠来源与边界预算)记录临时 meshoptimizer 探针结果，新增真实地形切边回归，检查跨区块分点、面积及朝向。未改运行时和存档。
- `cargo test -p minecraft lod_edges -- --nocapture` 通过。`cargo test --workspace --offline --locked -j 3` 通过 319 项，忽略 23 项。`python3 tools/check_docs.py` 检查链接。

### 对比三维远景的投影选层和顶点颜色误差

- [三维表面对照](lod/lod-experiments.md#三维表面取色对照)覆盖生成地形、桥、空心建筑、悬空平台和拟合斜坡。记录六向投影的错层、漏采与材质表达成本。仅新增测试和研究记录。
- `cargo test -p minecraft lod_projection -- --nocapture` 通过 3 项。`cargo test --workspace --offline --locked -j 3` 通过 318 项，忽略 23 项。`python3 tools/check_docs.py` 检查链接。

### 对比远景逐面材质、烘焙底色和混合表示

- [远景表面材质实验](lod/lod-experiments.md#远景表面材质实验)新增可复测的 CPU 夹具，比较五种不透明平面在四级采样下的三角形数、估算字节和颜色误差。没有改变存档、运行时和依赖。
- `cargo test -p minecraft compare_lod_surface_materials -- --nocapture` 通过。`cargo test --workspace --offline --locked -j 3` 通过 315 项，忽略 23 项。`python3 tools/check_docs.py` 检查链接。

### 用真实区块对比逐级网格简化的材质、朝向和锁边约束

- [实验与设计](lod/lod-experiments.md#网格对照实验)记录 16 个区块的三轮简化和合成材质对照。候选缓存改为带材质的真实表面网格，保留来源隔离和按需更新。未改游戏代码或依赖。
- 临时无窗口 `export_hlod_research` 测试通过，使用 meshoptimizer 0.20 对比输出三角形和开放边。`python3 tools/check_docs.py` 检查文档链接。

### 用 Rust 原型验证逐级 LOD 的分层统计与按需重建

- [LOD 原型](lod/lod-experiments.md#rust-原型验证范围)按高度累加材质列数，隔离算法估算与已生成区域。增加 5 个无窗口测试，覆盖连续修改、跨级请求、已知空列、七层平台、桥墩与读取失败。未改变游戏存档和绘制路径。
- `cargo test --workspace --offline --locked -j 3` 通过 314 项，忽略 23 项，失败 0 项。`python3 tools/check_docs.py` 检查文档链接。

### 以完整体素为 LOD 1，按距离逐级更新

- [LOD 数据设计](../design/lod.md)、区块与持久化设计、架构和未来目标。已生成区域仅从相邻精细级聚合，未生成区域按目标精度采样。内容变化只更新来源版本，后续按需重建。
- 临时二维四叉树模型检查连续修改、逐级离开、折返、跨级请求和新生成空区域。`python3 tools/check_docs.py` 检查链接。未改动运行时。

### 设计两类 LOD 来源共用的多层列与瓦片更新协议

- [远景 LOD 数据设计](../design/lod.md)、区块存储提案与导航。记录现有四层截断和粗网格漏采边界，提出区块列复用、按范围选源和局部细化方案。未接入运行时。
- 枚举 0 至 7 级顶点和误差探针。无窗口运行 `cargo test --locked --offline -p minecraft world::terrain::tile` 和 `world::terrain::tests::cave_lod` 两组既有测试，共 36 项通过、1 项忽略。`python3 tools/check_docs.py` 检查链接。

### 统一活动区域调度，按完整体素是否存在选择 LOD 来源

- [区块设计](../design/persistence.md)、存档提案、架构和未来目标。玩家附近改为系统默认指定的活动区域。已生成区块的 LOD 源于当前体素，有效结果跨会话复用，连续修改后按需合并重算。未生成区块使用低精度算法。
- 更新区域重叠、混合来源瓦片和缓存丢失时的验收条件。`python3 tools/check_docs.py` 检查链接。尚未改动运行时。

### 区分远景显示、完整区块加载与局部模拟

- [存档提案](../design/persistence.md)与[区块设计](../design/persistence.md)改为保存当前完整体素，取代上一版差量方案。只有玩家靠近或系统指定才能完整加载。同步架构、导航与未来目标。
- 增加清缓存后远眺、全空气区块及系统单独加载的验收条件。`python3 tools/check_docs.py` 检查文档链接。未切换运行时或现有存档。

### 细化区块修改、局部暂停和跨区块保存设计

- [区块修改与保存](../design/persistence.md)、存档提案与文档导航。补充段内编码、地形读取入口、休眠边界、旧任务失效和事务确认条件。尚未切换运行时。
- 临时 SQLite 实验覆盖两个写入失败点、正常提交重开与复合主键查询。检查 4096 个段内位置和 8 个水平坐标。`python3 tools/check_docs.py` 检查文档链接。

### 限定游戏逻辑更新范围，排除自然演化

- [架构约定](../architecture.md)、[持久化设计](../design/persistence.md)和[未来目标](../status/roadmap.md)区分模拟范围与加载、显示范围。区域停用即冻结，重新激活不补算。保留现有昼夜和天气显示。
- `python3 tools/check_docs.py` 检查文档链接。仅更新设计，未改运行时或存档。

### 提出世界身份、进度与缓存分离的持久化设计

- [持久化设计提案](../design/persistence.md)、文档导航和当前进度。整理现有同名覆盖、临时游玩、读档失败的风险，提出按世界事务保存、故障恢复和离线转换方案。未改变运行时或迁移现有文件。
- 临时 SQLite 库实验验证写入进程在提交前退出后可读取原记录，同名重建后旧身份条件更新影响零行。`python3 tools/check_docs.py` 通过。

### 用 SQLite 一致快照校验和打包材质库

- `tools/package_release.py`、`tools/test_package_release.py`、`docs/game/materials.md`。只读备份各源库，将已提交的 WAL 数据纳入快照，校验后打包同一文件。校验失败时保留已有 ZIP。
- `python3 -B -m unittest tools.test_package_release` 两项通过。用开发版可执行文件和 `roster` 生成的真实库验证 ZIP 解压后包含已提交的 WAL 记录。`python3 tools/check_docs.py` 通过。

### 隔离命令行临时参数与存档种子写回

- `src/cli.rs`、`src/cli/tests.rs`、`README.md`。显式随机种子只在本次运行生成，首次固定种子时只更新原存档的种子字段。`bake` 先检查范围再固定种子。
- `cargo test --workspace --locked --offline` 通过 309 项，忽略 23 项。无窗口运行 `new`、`bake`、`show`，确认失败和成功的临时预生成都保持原存档字节不变。`rustfmt --edition 2024 --check src/cli.rs` 通过。

### 迁移至 SQLite 9 通道二进制材质库与半透明方块渲染管线，隔离本地资产与工程数据

- 范围：`.gitignore`、`Cargo.{toml,lock}`、`crates/mc-terrain/src/block.rs`、`shaders/material.wgsl`、`src/{app,assets,capture,cli}.rs`、`src/cli/tests.rs`、`src/render/{cluster,frame,mesh,pipeline,tile}.rs`、`src/texture/{mod,roster,schema,source}.rs`、`src/texture/source/tests.rs`、`src/world/{mesher,scene}.rs`、`tools/package_release.py`（移除 `assets/assets/**` 与 `tools/import_legacy_pack.py`）、[README](../../README.md) 与 [方块身份与材质库](../design/assets.md)。
- 行为：
  - **SQLite 9 通道原始二进制材质协议（`src/texture/{schema,roster,source}.rs`）**：弃用 LabPBR PNG 贴图集与 JSON 清单，改为通过静态内置 `rusqlite` + `flate2` 直接加载 `format_version = 1` 的 `.sqlite` 资源库；将 `color`、`opacity`、`normal_xy`、`ao`、`height`（固定 `±1/64` 方块基准）、`roughness`、`metallic`、`f0` 与 `emissive` 解耦为 9 个支持常数折叠与无损 `zlib` 压缩的独立逻辑通道。新增 `minecraft roster` 命令将非空气方块 ID 与半透明管线声明增量同步至 `block_roster` 表。
  - **半透明材质方块渲染管线（`block.rs`、`render/*`、`shaders/material.wgsl`）**：新增 `glass` 方块并在 `BlockInfo` 声明 `translucent` 标记（`oak_leaves`、`ice`、`glass`），与水体共用透明渲染通道按由远及近顺序执行 Alpha 混合，阴影通道按 `0.5` 阈值裁切。
  - **代码仓库零二进制数据隔离与发行校验（`.gitignore`、`tools/package_release.py`）**：彻底删除旧版 `assets/assets/` 贴图与导出包；在 `.gitignore` 中统一忽略 `/assets/blender/`、`/assets/pbr/`、`*.sqlite*`、`*.blend*` 及 `*.zip` 打包产物，使代码仓库不携带任何制作工程或材质数据库（无本地库时按方块 ID 纯色回退），仅在运行 `tools/package_release.py --pack <db.sqlite>` 构建发行包时只读校验表结构与通道字节长度并打入发行 ZIP。
- 验证：`rustfmt --edition 2024 --check`（变更 Rust 文件全部通过）；`cargo test --locked --workspace --quiet`（307 项通过、23 项忽略，含无本地材质库回退、SQLite 多库叠加、损坏通道隔离与 `roster` 增量迁移断言）；`python tools/check_docs.py`（61 页 0 错误）与 `git diff --cached --check` 通过。补记上一提交哈希 `c1ea0c1`。

## 2026-12-23

### 解耦 block-cloud 实验模块并基于层级热泡、Worley 侵蚀与元胞整块化重构云体素生成算法 — `c1ea0c1`

- 范围：`labs/space-lab/src/experiments/block_cloud/{mod.rs,config.rs,voxel.rs,mesh.rs,field.rs,atlas.rs,band.rs,pipeline.rs,tests.rs}`（移除 `model.rs`）、[block-cloud 实验记录](../tools/space-lab/block-cloud.md)、[体素云形态资料收集](../research/voxel-cloud-morphology.md) 与 [资料收集库索引](../research/README.md)。
- 行为：
  - **按职责解耦 `block_cloud` 模块**：将原集中在 `mod.rs` 与 `model.rs` 的代码拆分为 `voxel`（纯云方块体素生成）、`mesh`（水密外壳与软遮挡顶点烘焙）、`field`（`4.8..90 km` 世界四向正交云簇与画家算法投影）、`atlas`（`32×7` 正交法线/遮挡与穿透弦长图集）、`band`（双缓冲分片等距天空带）、`pipeline`（近景渲染器与管线工具）及 `config`（CLI 解析与相机默认），远景场分布、投影窗口与着色管线逐值保持不变。
  - **重构云方块体素生成算法（`voxel.rs`）**：在 `96×32×72` 固定包络内升级为 `24×12×18` 各向异性粗方块网格，弃用居中堆叠矩形与一刀切垂直削切，结合外部过程化云形态文献实现三段生成：① 按种子选取新月弧、L 形折钩、曲折云脊、双核鞍谷与主团伴生碎云五类非居中平面骨架，以超椭球平滑并集与黄金角顺风偏转递归萌发多级热泡（Bouthors & Neyret 2004），区分带裂隙凹湾的 `stratocumulus`、多峰不对称 `cumulus` 与顺风悬挑砧顶 `incus` / 双塔 `tower`；② 叠加两八度三维欧氏 Worley `F1` 外壳侵蚀与负空间干空气切口雕刻菜花状裂谷（Webanck 2018 / Nubis）；③ 经三维元胞自动机邻域凝结与孤立毛刺消散整块化（Dobashi 2000），并以锚定悬臂支撑（主干水平邻域 `≥ 2` 禁绝窄茎蘑菇桩，允许中低层 `1` 格鼓包底切与高层 `2` 格砧顶厚实悬挑）定型。
- 验证：`cargo fmt -p space-lab -- --check`；`cargo clippy --locked -p space-lab --all-targets -- -D warnings`；`cargo test --locked -p space-lab`（20 项通过，含跨种子 Jaccard 形态差异度与无单格悬挑毛刺断言）；GPU `cargo test --locked -p space-lab --lib block_cloud -- --ignored --test-threads=1`（5 项通过）；RTX 5060 / Vulkan 捕获 `near`、`atlas` 与 `sky` 固定帧；`python tools/check_docs.py`（62 页 0 错误）与 `git diff --cached --check` 通过。补记上一提交哈希 `e2f6460`。

## 2026-12-22

### 锁死 block-cloud 云体世界 XZ 四向正交旋转并加密 32 档视线图集与正交风向平移 — `e2f6460`

- 范围：`labs/space-lab/src/experiments/block_cloud/{mod.rs,model.rs,tests.rs,distant_sky.wgsl}`、[block-cloud 实验记录](../tools/space-lab/block-cloud.md) 与 [试验台索引](../tools/space-lab.md)。
- 行为：
  - **四向正交世界摆放约束（`CardinalYaw`）**：移除云实例在世界 `XZ` 平面 `0°..360°` 连续随机旋转，以枚举 `CardinalYaw` 在类型层面严格限制为 `0° / 90° / 180° / 270°` 四个正交朝向；子母簇内部偏移按粗方块网格（`84 m`）沿世界 `X / Z` 轴正交对齐并共享共面凝结平底 `cluster_base_y`，消除不同云块互呈任意斜角打架的非方块感。
  - **`32` 档视线图集与同簇平行块边对齐**：将正交图集水平视线方位从 `16` 档加密至 `32` 档（`4096×2688`，`4` 个正交向的精确 `8` 倍）；同一云簇内重叠成员共享簇中心视线方位档并按 `CardinalYaw` 偏移精确整数倍（`k × 8` 档），使同簇所有方块棱边在屏幕上严格平行，斜望方位统一呈现立体方块直角转角；动态风场由绕玩家圆周旋转改为沿世界 `+X` 正交轴整簇平移并实时重排由远及近画家深度序，保持世界方块坐标轴恒定不转。
- 验证：`cargo fmt -p space-lab -- --check`；`cargo clippy --locked -p space-lab --all-targets -- -D warnings`；`cargo test --locked --workspace --quiet`（303 通过、23 忽略，新增四向正交角度与 `+X` 风向平移深度序断言）；GPU `cargo test --locked -p space-lab --lib block_cloud -- --ignored --test-threads=1`（5 项通过）；RTX 5060 / Vulkan 捕获正北正交、斜向与高空俯瞰固定帧；`python tools/check_docs.py`（61 页 0 错误）与 `git diff --cached --check` 通过。补记上一提交哈希 `b1a80ff`。

### 重构 block-cloud 为纯粹粗长方盒原型、4.8..90 km 二维子母云簇场与画家算法由远及近叠绘 — `b1a80ff`

- 范围：`labs/space-lab/src/experiments/block_cloud/{mod.rs,model.rs,tests.rs,distant_sky.wgsl}`、[block-cloud 实验记录](../tools/space-lab/block-cloud.md) 与 [试验台索引](../tools/space-lab.md)。
- 行为：
  - **纯粹单调下支撑的粗长方盒原型（`model.rs`）**：弃用 `3` 单位切椭圆与顶层悬挑砧板，改为 `16×8×12` 粗网格（`6×4×6` 块量子）下直接用轴对齐长方盒并集加自上而下 `enforce_vertical_support()` 单调下支撑约束生成 `stratocumulus`（`1–2` 层平底板）、`cumulus`（`4–5` 层阶梯云团）与 `tower`（`7–8` 层宽肩金字塔浓积云主峰），单朵云收敛为 `6–17` 个干净长方盒与 `238–404` 个外露面（面内 `2×2` 细分插值软光学属性），彻底消除竖向梳齿条纹与蘑菇悬挑印章。
  - **`4.8..90 km` 连续二维 `XZ` 子母云簇分布与画家算法实例化叠绘（`model.rs`、`mod.rs`、`distant_sky.wgsl`）**：删除导致屏幕断成三横排孤立云带的三环片元网格反查，改为在 `4.8..90 km` 的 `28` 级对数径向环带内按区域气团（`~36 km`）、顺风云街（`~17 km`）与方位下沉晴空走廊生成子母重叠云簇（种子 7 共 `1801` 朵：底部半重叠 `stratocumulus` 锚定共享凝结底面 `Y≈1000m`，外围簇拥 `cumulus`，核心耸立 `tower`）；按水平距离 `sqrt(X^2 + Z^2)` 严格由远及近降序排序，结合单次高度三角投影 `atan2(Y_center - Y_player, D)` 与硬件预乘 Alpha 混合执行实例化四边形贴片叠绘（跨 `±180°` 接缝贴片在同深度序原位双发，配 `4.5..92 km` 连续指数距离雾与无插值双缓冲原子切换）。
- 验证：`cargo fmt -p space-lab -- --check`；`cargo clippy --locked -p space-lab --all-targets -- -D warnings`；`cargo test --locked --workspace --quiet`；GPU `cargo test --locked -p space-lab --lib block_cloud -- --ignored --test-threads=1`（5 项通过：单调下支撑零悬挑、由远及近严格深度序、跨地平线高度升降跃迁、连续景深重叠与晴空走廊、64 分片与单次叠绘逐像素一致）；RTX 5060 / Vulkan 捕获 `sky`（宽幅、长焦近景、`player-y 2400` 高空俯瞰）、`near`（三云类粗长方盒）与 `atlas` 固定帧；`python tools/check_docs.py` 与 `git diff --cached --check` 通过。补记上一提交哈希 `62e95f5`。

### 重构 block-cloud 为分层扁长方板穿透柔光模型、XZ 高度三角正交投影与无插值双缓冲 — `62e95f5`

- 范围：`labs/space-lab/src/experiments/block_cloud/{mod.rs,model.rs,tests.rs,block_cloud.wgsl,distant_sky.wgsl}`、[block-cloud 实验记录](../tools/space-lab/block-cloud.md) 与 [试验台索引](../tools/space-lab.md)。
- 行为：
  - **分层各向异性扁长方板与穿透厚度柔光**：弃用会产生碎石麻点与蘑菇桩的 `4/2/1` 等边正方体切球及石缝黑线 AO，改为 `96×32×72` 包络下的 8 层水平扁云板（`3` 单位水平格网加形态学去单格毛刺，单朵等价 `38–78` 个宽扁长方盒，外露面缩减至 `746–1046` 个），并在多视角图集新增闭合外壳正背面深度差加性积分（`R16Float` 解析几何弦长），实现薄裙边与伴生小云片的 Beer–Lambert 半透明过渡及内部多次散射柔光。
  - **统一 `XZ` 水平转盘 + 玩家/云层高差单次三角投影**：云体仅绕 `Y` 轴在 `XZ` 水平面旋转（取消随机视角与 2D 镜像），预拍 `16` 水平方位 × `7` 档观察仰角（`-14°..+13°`）正交图集并修正地面仰视时 `to_eye.y` 的俯仰符号；设定云层模拟高度 `Y=1000m` 与三环固定水平距离 `7.2 / 13.5 / 25.0 km`，同一环视张角保持常数不做三维透视缩放，仅由 `atan2(Y_cloud - Y_player, D_L)` 同时决定天空仰角、图集俯仰档位与动态等距带仰角窗。新增 `--player-y` 与窗口 `W/S`、`↑/↓` 高度升降控制（从地面仰望平暗云底平滑过渡到高空俯瞰受光云海）。
  - **移除重计算交叉淡化插值**：将等距带改为 `display / building` 双缓冲，后台分片重烘期间前台始终采样单一完整缓冲，全片完成后连同仰角窗原子切换，消除交叉淡化双影模糊。
- 验证：`cargo fmt -p space-lab -- --check`；`cargo clippy --locked -p space-lab --all-targets -- -D warnings`；`cargo test --locked --workspace --quiet`（304 通过、23 忽略）；GPU `cargo test --locked -p space-lab --lib block_cloud -- --ignored --test-threads=1`（5 项通过，含 `player_y = 120` 与 `2200` 跨地平线高度投影跃迁）；RTX 5060 / Vulkan 捕获地面宽幅、地面近景、高空俯瞰、三维近景与 `7×6` 俯仰图集固定帧；`python tools/check_docs.py`（61 页 0 错误）与 `git diff --cached --check` 通过。补记上一提交哈希 `24d5001`。

### 实现 block-cloud 多云类体素生成器、多视角切空间图集与 64 片等距远景天空带 — `24d5001`

- 范围：`labs/space-lab/src/experiments/block_cloud/{mod.rs,model.rs,tests.rs,block_cloud.wgsl,distant_sky.wgsl}`、[block-cloud 实验记录](../tools/space-lab/block-cloud.md) 与 [试验台索引](../tools/space-lab.md)；不改游戏本体代码与 `far-cloud`。
- 行为：
  - **多云类统一体素原型（`model.rs`）**：扩展至 `64×36×48` 统一 `1` 单位体素场，按二进对齐写入 `4 / 2 / 1` 三级结构，消除异尺度内部接触面并清理非连通浮空碎块；新增 `cumulus`（多峰积云）、`stratocumulus`（扁宽层积云簇）与 `tower`（带悬空砧顶的浓积云）三类原型（`--archetype`），每面烘焙 Minecraft 四态顶点 AO（含对角线翻转）、云内相对高度、天空开口度与四方位体素斜向自遮挡。
  - **多视角切空间图集与等距远景带复用（`mod.rs`、`distant_sky.wgsl`）**：默认 `--mode sky` 将 6 个原型从 `16` 方位 × `2` 低仰角单 pass 正交预烘为 `2048×1152` 双 `Rgba8Unorm` 预乘切空间几何/遮挡图集；在 `360° × 0.25°..9.25°` 等距柱状带（`6144×256` `Rgba16Float`）内按 5 段区域云系与 3 层景深（`52 / 84 / 136` 槽位，`--layer` 可分层对照）执行多视角旋转、缩放与水平镜像复用（镜像时同步翻转切向法线 X 与左右自遮挡），按全局太阳实时重打光；支持 `--slices 1..64` 分片更新与三缓冲交叉淡化，天空像素在带内 `O(1)` 采样。保留 `--mode near` 三维近景与 `--mode atlas` 图集检视，`view` 支持 `M` 切模式、`N` 换种子、`[` / `]` 旋转太阳观察分帧过渡。
- 验证：`cargo fmt -p space-lab -- --check`；`cargo clippy --locked -p space-lab --all-targets -- -D warnings`；`cargo test --locked --workspace --quiet`（303 通过、22 忽略）；GPU `cargo test --locked -p space-lab --lib block_cloud -- --ignored --test-threads=1`（4 项通过：带外不变与双向太阳重打光、四向晴空间隙与三层遮挡、64 片分帧与单次全带逐像素一致、`near`/`atlas` 重打光）；RTX 5060 / Vulkan 捕获 `sky`（宽幅、近景、`1+3`）、`near`（三朵三云类）与 `atlas` 固定帧；`python tools/check_docs.py`（61 页 0 错误）与 `git diff --cached --check` 通过。补记前两笔提交哈希 `2150a76` 与 `831afe3`。

### 记录 block-cloud 的多尺度、多视角与等距天空带设计方向 — `2150a76`

- 范围：[block-cloud 实验记录](../tools/space-lab/block-cloud.md) 增加“设计方向（2026-12-22 对齐，尚未实现）”一节；不改代码。
- 内容：记下多尺度方块原型（4/2/1）、一个原型多视角观察与缩放/位置复用、低空等距投影带、保留多层嵌套、以及把缓慢变化摊到时间上的方向；同时列出尚未定的部分（层数、光照状态、更新频率、预烘或运行时分摊）与当前已实现边界。仅第 1 条原型近景观察已实现。
- 验证：`python tools/check_docs.py`（61 页 0 错误）。

### 新增 block-cloud：4 / 2 / 1 三级方块云原型与近景观察 — `831afe3`

- 范围：新增 `labs/space-lab/src/experiments/block_cloud/{mod.rs,model.rs,block_cloud.wgsl}`，在 `experiments/mod.rs` 注册；新增 [实验记录](../tools/space-lab/block-cloud.md) 并更新 [实验室索引](../tools/space-lab.md) 与 [文档导航](../README.md)。`far-cloud` 未改。
- 行为：`block-cloud` 在 `48×28×36` 包络内用三套网格生成一朵云：`4` 单位主穹顶/侧穹顶/高塔，`2` 单位表面团块，`1` 单位顶缘小团（同一云底、各层只出外露面、深度缓冲合成）。种子决定结构，`--erosion` 改变宏观顶部。观察世界含棋盘地面、固定光照顶点色和可绕行相机；默认单朵近景，`--count 1–5` 按 `seed, seed+1, …` 横排并按数量调整默认距离。
- 验证：`cargo fmt -p space-lab -- --check`；`cargo clippy --locked -p space-lab --all-targets -- -D warnings`；`cargo test --locked -p space-lab --quiet`（17 通过、5 忽略；边界测试 2 通过）；RTX 3050 Laptop / Vulkan 640×360 捕获种子 7 单朵（468 方块：粗 74、中 182、细 212）与三朵对照；`python tools/check_docs.py`（61 页 0 错误）。

### 补充体素方块云实现资料

- 范围：[sky-dome-volumetric-clouds](../research/sky-dome-volumetric-clouds.md) 增加 Lithium-Voxel-Engine 的 voxel clouds 与 nonamecrackers2/simple-clouds 两条；不改代码，不选型。
- 内容：方块云的列掩码、穹顶与三维侵蚀、clipmap LOD、DDA 绘制、1/8 像素重投影时间累积、进入点短光步进；simple-clouds 的 GPU 体素占据加网格生成。两条均标为 `备选收集`。
- 验证：`python tools/check_docs.py`。

### 收集天空域体积云的外部算法资料

- 范围：新增 [sky-dome-volumetric-clouds](../research/sky-dome-volumetric-clouds.md)，并在[资料收集库索引](../research/README.md)登记；不改实验或生产代码，不选型。
- 内容：Horizon / Nubis / Nubis Evolved、Frostbite、Ghost of Tsushima、FFXV、Godot 半球缓存、bevy_elements 研究笔记、Godot-Cloud-Worlds、GameCrew 天空 shader 及若干二维云参考的公式、常量、前提与限制；记录 Quilez Dynamic Clouds 在当前三截面用法中被判定效果很差的否定结果。
- 验证：`python tools/check_docs.py`（60 页 0 错误）。

### 在 far-cloud 的低空三截面中试 Inigo Quilez 的 Dynamic Clouds

- 范围：`labs/space-lab/src/experiments/far_cloud/` 与 [实验记录](../tools/space-lab/far-cloud.md)。新增 `--model domes|dynclouds`，默认 `domes` 不变；`dynclouds` 仍在原来的 360° × 0.25°–7.5° 低空带内，对三层嵌套的同一二维周期 fBm 场做阈值重映射，并用四个太阳方向样本和射线高度 `0 / 0.3 / 0.6 / 0.9` 估算受光遮挡；不计算整个天空盒，没有三维光线步进。算法与改变后的调色连接、固定常量见实验记录。
- 验证：`cargo fmt -p space-lab -- --check`；`cargo test --locked -p space-lab --quiet`（12 通过、5 忽略）；GPU `cargo test --locked -p space-lab --lib far_cloud -- --ignored --test-threads=1`（5 通过，含新增的带外不变、带内变化断言）；RTX 3050 Laptop / Vulkan 下 640×360 宽幅与近景固定帧对照见实验记录。

### 将全项目文档统一收拢至 `docs/` 并按游戏本体、工厂、实验室与历史分层组织

- 目录归拢：将原先分散在 `crates/*/`、`factory/`、`labs/space-lab/**/` 的说明文档及平铺在 `docs/` 与 `docs/refactor/` 下的现行/历史文档统一纳入 `docs/` 分层目录：`docs/game/`（游戏本体与 `mc-nature`、`mc-terrain` 现行设计及进度/验收/未来目标）、`docs/factory/`（高倍观测台说明）、`docs/labs/`（独立表现试验台及各实验说明）、`docs/knowledge/`（外部资料收集库）与 `docs/history/`（旧路线图、`stages/`、`results/` 及 4 篇旧云系历史记录）；通用外部知识入口上移至 [docs/references.md](../research/README.md)。
- 导航与职责说明：重写 [docs/README.md](../README.md)，并在 [docs/architecture.md](../architecture.md) 与 [docs/maintenance.md](../dev/docs.md) 中明确“游戏本体 · 工厂 · 实验室”三大部分的代码边界与统一文档目录规范；全量更新 59 页中的相对链接与锚点，补记上一提交哈希 `79fd480`。
- 验证：`python tools/check_docs.py`（59 页 0 错误）、`cargo test --locked -p space-lab --test boundaries` 与 `git diff --cached --check` 通过。

### 移除二进制零件冲压与自动质检产线，将 `mc-factory` 收敛为纯高倍观测与试调台 — `79fd480`

- 删除过度字面化的零件资产与质检产线机制：移除 `assets/parts/*.part`、`crates/mc-nature/src/part.rs`（`MCFD`/`MCDY` 二进制格式与 `validate_contract` 自动质检）、`crates/mc-nature/src/binary.rs`、`src/world/parts.rs` 运行时加载器、`src/world/store.rs` 中的零件指纹字段及 `tools/package_release.py` 的零件打包。
- 将 `mc-factory` 收敛为纯代码协议驱动的高倍观测与内存试调工具（仅保留 `stations`、`view`、`inspect`、`capture`），保留 `crates/mc-nature` 的静态自然场与限定空间动态环境数据结构协议解耦；同步修正 [docs/architecture.md](../architecture.md)、[AGENT.md](../../AGENTS.md)、[factory/README.md](../tools/factory.md) 与 [crates/mc-nature/README.md](../design/nature.md)，明确不将概念比喻字面化为多余的资产格式或质检产线。补记上一提交哈希 `0c0967c`。
- 验证：`cargo fmt -p mc-factory -p mc-nature -- --check`、`cargo clippy --locked --no-deps -p mc-factory -p mc-nature --all-targets -- -D warnings`、`cargo test --locked --workspace --quiet`（通过 297 项，忽略 17 项）、`python tools/check_docs.py`（59 页 0 错误）与 `git diff --cached --check` 均通过。

### 搭建统一多工位部件母机 `mc-factory` 并冲压入库首批自然标准件 — `0c0967c`

- 新增统一部件母机与持续总装产线 [factory/README.md](../tools/factory.md)（工作区包 `mc-factory`）：
  - **多工位统一底座**：入驻 `foundation`（自然属性基础分布，30 通道 + 18 项参数旋钮）、`dynamic`（限定空间动态环境，20 通道 + 昼夜与 32 日季节推演 + 14 项演化与干预旋钮）和 `terrain`（下游地形物化实时耦合核验，6 通道）三大工位，支持 `Tab` 跨工位热切换、`D` 键 `Δ` 差值场对比、游标全因果链探针与东西向一维横截面剖面仪。
  - **命令行观测与总装产线**：提供 `stations`、`view`（交互式 `winit + wgpu` 窗口）、`inspect`（单点因果拆解 + 限定空间全通道分位数报告）、`capture`（确定性仪表盘与差值图 PNG）、`stamp`（契约质检并原子冲压 `assets/parts/*.part`）、`check`（全厂部件与下游插槽耦合门禁）及 `assemble`（质检后联动 `tools/package_release.py` 产出携带 `assets/parts/*.part` 的独立游戏发行包）。
- 首次运行 `mc-factory stamp all` 冲压入库 `assets/parts/foundation.part`（`MCFD v1`, rev 1）与 `assets/parts/dynamic.part`（`MCDY v1`, rev 1），并在 [boundaries.rs](../../labs/space-lab/tests/boundaries.rs) 中守卫产品游戏对 `mc-factory` 保持零反向依赖。补记上一提交哈希 `4f42ff3`。
- 验证：`cargo fmt -p mc-factory -- --check`、`cargo clippy --locked --no-deps -p mc-factory -p mc-nature --all-targets -- -D warnings`、`cargo run --locked -p mc-factory -- check`、`cargo test --locked --workspace --quiet`（通过 300 项，忽略 17 项）、`python tools/check_docs.py`（59 页 0 错误）与 `git diff --cached --check` 均通过。

### 建立标准部件二进制规格、插槽契约门禁与产品总装缓存隔离 — `4f42ff3`

- 标准部件规格与契约（`crates/mc-nature/src/part.rs`，后已移除）：将共享二进制读写原语下沉至 `mc-nature::binary`，新增版本化小端二进制部件 `FoundationPart`（`MCFD v1`）与 `DynamicPart`（`MCDY v1`），提供插槽契约门禁 `validate_contract()`（检验参数定义域、干湿阈值不重叠、九群系权重归一化及各大气模式输出值域）、稳定指纹 `digest()`、同目录临时文件原子写入，以及截断/错版本/未知标志/多余字节/非法区间回归单测。
- 产品总装插槽与缓存隔离（`src/world/parts.rs` 后已移除、[src/config.rs](../../src/config.rs)、[src/world/store.rs](../../src/world/store.rs)）：游戏启动时自动从 `assets/parts/` 装配工厂定型的自然基底与动态环境部件（缺省时回退第 1 代保底规格确保任意进度均可总装，文件损坏时显式报错）；`TerrainConfig` 与 `Renderer::update_weather` 贯通部件参数，`CacheKey`（`MCCH v4`）纳入 `FoundationParams::digest()` 使工厂更新自然基底后自动隔离地形缓存目录。
- 更新 [docs/architecture.md](../architecture.md) 与 [AGENT.md](../../AGENTS.md) 中的“工厂与产品理论”为统一多工位母机、标准插槽隔离进度与持续总装出厂模型，并补记上一提交哈希 `0e564ce`。
- 验证：`cargo test --locked --workspace --quiet`（通过 299 项，忽略 17 项）、`python tools/check_docs.py`（58 页 0 错误）与 `git diff --cached --check` 均通过。

### 确立工厂与产品架构理论并抽离底层自然骨架 `mc-nature` — `0e564ce`

- 架构与文档：在 [docs/architecture.md](../architecture.md) 与 [AGENT.md](../../AGENTS.md) 中写入“工厂与产品理论（母机精度高于产品、标准件分件制造与总装）”，并将世界分层起点明确为底层自然属性与动态环境骨架。
- 新增零外部依赖的最底层核心库 [crates/mc-nature](../design/nature.md)：
  - `foundation`（静态自然属性基础分布）：将写死的气候与构造常数结构化为 `FoundationParams`，通过 `FoundationSample` 与 `FoundationChannel` 完整暴露构造扭曲、大陆与褶皱隆起、盛行风偏转、地形抬升与雨影、海洋暴露、基底温度、水汽、长期降水、有效土壤湿度、岩性/火山省及九类群系权重等 21 个核心中间物理通道。
  - `dynamic`（限定空间动态环境系统）：将原本分散在 `mc-terrain::environment` 与 `src/render/sky`（移除 `src/render/sky/cloud.rs`）中的气象动力学统一收拢至底层，结构化 `DynamicParams` 与 `DynamicOverride`，在 `DynamicSample` 与 `DynamicChannel` 中完整保留季节、日照加热、锋面、静风度、降雨、冬晨辐射雾、饱和浓雾以及分层保留的低层层云（`low_stratus`）、中层积云（`mid_cumulus`）与高层卷云（`high_cirrus`）潜势。
  - `domain`（限定空间观测域与差值量具）：提供 `BoundedDomain`、`FieldGrid` 与 `NatureModel`，支持在任意有界空间窗口和时间切片上直接采样静态/动态通道、提取剖面、统计分位数并计算参数修改或时间演化的差值场 `Δ`。
- 总装回接与边界测试：`mc-terrain` 与 `minecraft::render::sky` 改为单向消费 `mc-nature`（默认参数下世界地形真值与天气行为逐位不变），同步更新 `labs/space-lab/tests/boundaries.rs` 依赖拓扑测试。补记上一提交哈希 `2cf1ec1`。
- 验证：`cargo fmt -p mc-nature -- --check`、`cargo clippy --locked -p mc-nature --all-targets -- -D warnings`、`cargo test --locked --workspace --quiet`（通过 296 项，忽略 17 项）、`python tools/check_docs.py`（58 页 0 错误）与 `git diff --cached --check` 均通过。

### 重构协作原则为面向基本原理与架构透明度的时机驱动沟通 — `2cf1ec1`

- 更新[开发原则](../../AGENTS.md)：移除模型无法感知的“10～15 分钟”定时汇报与易引发黑盒狂奔的“已授权后续步骤继续执行”表述，改为以**保持系统白盒可理解、避免长时间独自长考**为核心的时机判断规则。
- 明确沟通抽象层级与提交准则：交流聚焦解决问题的基本原理、系统框架、模块边界与路线取舍，不汇报具体函数与变量细节；明确“实现前原理与结构对齐、思考分岔或实验受挫、跨越原理验证点或架构层次”三类主动沟通时机；Git 提交时机由模型按每次变更能否清晰描述并闭合一个独立问题自行判断。补记上一提交哈希 `bc5ca11`。
- 验证：`python tools/check_docs.py` 与 `git diff --cached --check` 通过。

### 建立按问题边界分档且允许松散增长的外部资料收集库 — `bc5ca11`

- 新增[外部资料与数据收集库](../research/README.md)：将探索期收集的原始外部数据（公式、量纲与经验常数表、实测区间、多方案对比、社区排障结论及否定原因）与正式设计承诺分离，允许在未立项或未写代码时按专题文件松散追加。
- 约定不丢失结构的底线契约：禁止裸链接空壳（关键公式与常量需自包含入库）、明确开源代码许可证隔离（GPL 等仅提炼公开公式与机制，不复制代码）、每个专题页头部锁死“要回答的问题 / 明确排除的范围”，单条记录固定“来源与许可、原始前提、核心数据、项目映射状态”四要素，并由 `tools/check_docs.py` 强制校验所有新增专题页必须登记至收集库索引。
- 同步从[外部知识入口](../research/README.md)、[文档导航](../README.md)、[维护规则](../dev/docs.md)与[开发原则](../../AGENTS.md)接入收集库与正式参考页的流转关系，并补记上一提交哈希 `318ee24`。
- 验证：`python tools/check_docs.py` 与 `git diff --cached --check` 通过。

### 将外部知识文档收敛为面向未知问题的通用寻源入口与复刻链路 — `318ee24`

- 重组[技术参考与外部知识入口](../research/README.md)：移除预先针对单一具体地貌与云系铺开的静态资料表，改为面向任意未知复杂问题的**四步寻源与复刻链路**（术语化拆解 → 按离代码距离寻源 → 《外部方案对齐卡》 → 单变量复刻与按需沉淀）与**四大类通用外部知识入口地图**（学术论文与随刊代码入口、工业界实时课件入口、可直接移植源码与原型入口、原理推导与垂直社区入口），页末仅保留项目已实际采用的 S2–S10 参考表。同步微调 [AGENT.md](../../AGENTS.md)、[docs/README.md](../README.md) 与 [labs/space-lab/README.md](../tools/space-lab.md) 入口措辞，并补记上一提交哈希 `20f07fc`。
- 验证：`python tools/check_docs.py` 与 `git diff --cached --check` 通过。

### 整理按问题域索引的外部知识链路与先检索后复刻规范 — `20f07fc`

- 扩充[技术参考与外部知识链路](../research/README.md)：在保留原有 S2–S10 参考条目的基础上，新增 T0–T3 资料优先级与《外部方案对齐卡》模板，按“云系与大气”、“程序化地形与水文”、“体素网格/超远 LOD/光场”、“材质/植被/阴影/时间后处理”四大问题域补充经核验的工业界课件、论文与开源实现（含 Guerrilla Nubis、IQ 解析导数/定向导数、de Carpentier 侵蚀湍流、LIRIS 水文/石拱/喀斯特、Photon Shaders、Distant Horizons、Voxy、DDGI、Radiance Cascades、Bend Studio 接触阴影、shaderLABS 与 Bevy WGSL 源码），并整理 9 个高信噪比外部检索阵地及英文检索词配方。
- 同步从[开发原则](../../AGENTS.md)、[试验台说明](../tools/space-lab.md)、[文档导航](../README.md)与[维护规则](../dev/docs.md)接入“先检索外部成熟方案对齐公式与常量，再复刻验证”的流程约定。本次仅更新文档。
- 验证：`python tools/check_docs.py` 检查 56 页、local links 零错误，`git diff --cached --check` 无空白或格式错误。

### 为极远体积云的亮面与过渡面添加两种尺度的起伏

- 仅改 `space-lab/far-cloud`。周期凸起扰动受光法线，按像素角宽过滤细节，`--bump` 独立控制强度。测试移至同模块 `tests.rs`。详见[固定机位对照](../tools/space-lab/far-cloud.md)。
- `cargo test --locked -p space-lab --lib far_cloud -- --ignored` 四项通过。RTX 5060 Vulkan、种子 7、640×360 下，`--bump 0` 与 `73343a6` 的默认宽幅及近景逐像素一致。启用后亮面和过渡面的邻像素差均增加，低空范围外差值为零。

### 用同一片极远体积云的三个截面表现纵深

- 限于 `space-lab/far-cloud`，撤下半球高云和分层日照。三层共享低空云系、云冠与太阳方向，第二层采样云体中段。新增 `--layer 1+3` 对照，详见[实验记录](../tools/space-lab/far-cloud.md)。
- `cargo test --locked --workspace --quiet` 通过 293 项、忽略 16 项，另跑 `cargo test --locked -p space-lab --lib far_cloud -- --ignored` 三项通过。实验包 fmt 和 Clippy 通过。种子 7 近景开关第二层时 13423 个像素变化超过 8/255。三组种子全周最长连续可见云段为 43°–62.25°。

### 按从远到近的顺序合成三层远云并模拟日出分层受光

- `space-lab/far-cloud` 默认合成三层。第一层最远，覆盖上半球；第二、三层沿用双层版本的较远和较近低云。`--layer 1|2|3|low|all` 分层对照，太阳仰角下限扩至 −6°。详见[实验记录](../tools/space-lab/far-cloud.md)。
- `cargo test --locked -p space-lab --lib far_cloud -- --ignored` 四项通过。种子 7 白天近景的第二、三层及其合成与 `213effa` 对应帧一致。太阳仰角 −2.5°、−1.15°、0° 时亮区依次出现在第一、第二、第三层。

## 2026-12-21

### 用内外两层天空投影分隔低空云系

- 范围为 `space-lab/far-cloud`。内外层以 1∶2 距离投影，错开云系并共享晴空间隙，保留原低空范围和世界太阳方向。`view` 与 `capture` 可用 `--layer both|inner|outer` 对照。详见[实验记录](../tools/space-lab/far-cloud.md)。
- `cargo test --locked --workspace --quiet` 通过 293 项、忽略 16 项，`cargo test --locked -p space-lab --lib far_cloud -- --ignored` 通过三项。种子 7 四向捕获中，最长连续可见云段由 138° 降至 54.75°。种子 8 和 42 分别为 69.25° 和 39.25°。目前用角尺度和空气透视表现距离，未建模平移视差。

### 让多云区连成云层并收紧云冠亮面边界

- 仅改 `space-lab/far-cloud`。跨格云底连接密集区域，部分厚云侧冠叠加小云团。收窄亮面与局部遮挡过渡，暗面薄边增加天空色。条件及对照见[实验记录](../tools/space-lab/far-cloud.md)。
- `cargo test --locked --workspace --quiet` 通过 293 项、忽略 15 项，`cargo test --locked -p space-lab --lib far_cloud -- --ignored` 两项通过，实验包 fmt 和 Clippy 通过。种子 7 宽幅最长连续云段由 316 列增至 640 列，种子 8 为 373 列。固定云形的侧光亮部绿通道邻差 95 分位由 12 增至 26。

### 调整远云环带的云冠轮廓与局部遮蔽

- 仅改 `space-lab/far-cloud`，在原 48 格周期环带里平滑连接云底和云冠，以中心差分和两处邻域深度估算受光，透明度独立于太阳角。固定帧和限制见[实验记录](../tools/space-lab/far-cloud.md)。
- `cargo test --locked --workspace --quiet` 通过 293 项、忽略 14 项，另行运行 `cargo test --locked -p space-lab --lib opposite_sun -- --ignored` 通过。实验包 fmt、Clippy 通过。RTX 5060 Vulkan 固定近景重复一致，宽幅与近景带外像素相较基线差值为零，视觉效果待判断。

### 将极远远云实验替换为低空周期环带与太阳方向受光 — `25fb45c`

- 范围：仅 `labs/space-lab` 的 `far-cloud`（WGSL、配置与 uniform、CLI 说明、就近 README）及试验台索引；`far-cloud` 直接替换上一版三处局部云团与固定光向，生产云层、游戏运行时和 `cloud-layer` 均不涉及。
- 行为：云场只画在横向完整 360°、纵向 `0.25°–7.50°` 仰角的矩形角域内；环向基础 48 格按整数周期回绕，所有 fBm 八度周期随频率翻倍，域扭曲只采样同一周期场；带外不生成云，纵向密度权重随仰角衰减并在上下边界淡出。低空厚度由矩形约束，仍以角域密度/高度浮雕和有限差分法线受光，不做世界空间穿层积分或球面分布。新增 `--sun-azimuth`（−180° 至 180°，默认 −146°）与 `--sun-elevation`（3° 至 85°，默认 42°），在方位局部切空间与世界太阳方向做包裹漫反射；调整冷暖色阶、边缘软硬和阴影侧大气融合以随太阳方向变化。天空诊断渐变改用连续 `direction.x`，移除旧版 `--yaw 180` 背景分支竖缝。摘要移除 `density_hint`，改报环带范围、格数与太阳角。
- 验证：`cargo fmt -p space-lab -- --check`、`git diff --check`、`cargo clippy --locked -p space-lab --all-targets -- -D warnings`、`cargo test --locked -p space-lab` 与 `tools/check_docs.py` 均通过；清理本地包链接缓存后 `cargo test --locked --workspace --quiet` 通过 293 项、13 项忽略（`mc-terrain` 42、`minecraft` 237、`space-lab` 12 单元与 2 边界）。RTX 3050 Laptop / Vulkan 640×360：默认帧两次 SHA-256 均为 `d9abee20661725787f1ab3fd1fd5c4b08a270c3702ae05317fbd12d3e9bf1f56`；`yaw 180` 近景接缝两侧列差 `0.296/255`，局部中位 `0.260`、最大 `0.340`，无单列尖峰。太阳方位 −146° 与 +146° 对照在云带内有 38.16% 像素变化，太阳高度 20° 与 60° 对照有 42.70% 像素变化；完成宽幅 0/90/180/270° 机位与 3 方位/2 高度角固定帧，详见实验 README。当前云形仍偏柔和浮雕，未实现真实自遮蔽、多次散射、动画或 GPU 计时，视觉是否接受由开发者判断。

### 按阅读目的组织项目文档并建立同步维护规则

- 新增[文档导航](../README.md)、[项目架构](../architecture.md)、[维护规则](../dev/docs.md)与[历史索引](README.md)。分开当前进度、局部设计、候选方向和历史证据，修正地形链接、版本归属与云影状态。
- 新增 `python tools/check_docs.py` 检查项目文档可达性、行内相对链接及标题锚点。检查通过，`cargo test --locked --quiet` 通过 237 项，忽略 11 项。

### 记录程序化世界的演化架构与生成 LOD 约定

- 新增[架构文档](../design/world-generation.md)，以同云量天气、河床与洞穴、空岛和竖井为例，说明如何独立研究、约定输入输出、处理组合冲突及验证跨尺度行为。附可复用的设计记录模板。
- 从项目首页、开发原则、进度索引、云系和地形说明接入，修正进度页的云影状态。本次仅更新文档。
- `cargo test --locked --quiet` 通过 237 项，忽略 11 项。Python 检查新增相对链接、表格列数和代码块闭合，`git diff --cached --check` 检查空白。

### 按地貌归集精细与粗采样规则，明确生成 LOD 边界

- `mc-terrain` 将洞室、竖井与覆土判定归入 cave，空岛选址、包络和密度归入 island，岩层展开归入 volume。水域继续在挖洞前塑形、挖洞后填水。去掉空岛密度网格从未读取的第二个噪声通道。保留原有查询接口与页、瓦片的采样位置。
- 地形文档补充选址、近似表示、漏采与四层摘要上限，云系统文档记录环境、形态和受光的后续研究边界。扩展水床测试和洞室上方空岛跨层级测试。
- `cargo test --locked -p mc-terrain -p minecraft` 共 279 项通过，13 项忽略。对照 `c50b21c`，种子 42、7、20261208，扰动开关各一轮，10 处参考点的 240 个页记录和 29,160 个简化列结果（含洞口标记，步长 1 至 32）逐字节一致。固定点回归另覆盖瓦片步长 64 与 128。

### 清理停用的近景云与云影，独立编译天空并分离远云采样和受光

- 游戏运行时移除被常量关闭的 CPU 云团、实例 LOD、多余绘制、云影缓存与绑定、空统计和专属测试。天气只向全景提供单一云量，复用 weather.w，Globals 缩减 80 字节。地形级联阴影与谷雾保留。历史实现可以从 `cddbf00` 查阅。
- 天空着色器独立编译，沿用主场景深度和采样数。全景入口分别调用轮廓采样与受光计算。新增 `MC_CLOUD_DEBUG=none` 可保留天气并隐藏云，`off` 关闭过滤。移除无效的 capture clouds 统计，gpu_sky_ms 改为实测主 pass 内的天空区间。扩展入口和复现步骤见[游戏天空与云层](../design/sky.md)。
- `cargo test --locked -p minecraft` 236 通过、11 忽略。另跑 `cargo test --locked -p minecraft render::frame:: -- --ignored --test-threads=1` 3 通过，覆盖增强开关、远云隐藏与恢复、相机快照。
- RTX 5060 / Vulkan，grass-parallax，种子 42，640×360，等待 0.3 秒。经典、增强阴天、隐藏云、浓雾使用正午相机 `0,140,0,0,4`，自动天气日落用 `0,10,0,35,-15 --no-post`，ground 正午用 `0,10,0,10,-25`。六组与清理前 PNG 逐字节一致。隐藏云的旧对照为 `clusters`，新对照为 `none`。

### 整理 space-lab 实验边界与对照方法

- 范围覆盖试验台、根 README 的研究入口和生产地形链接。各实验就近维护说明、参数帮助、创建逻辑、着色器及参数测试。注册集中在 `experiments/mod.rs`，窗口转发专属按键，天空自行解释经过时间，远云独占 N 提示。地形摘要补充观察目标。
- 试验台总说明记录问题划分、控制变量、失败记录、生产专项验证与集成回归。各实验说明提供可复现对照和适用范围，地形示例显式冻结机位。
- `cargo test --locked --workspace` 300 项通过，13 项忽略。试验台 fmt、Clippy 全目标严格检查通过。RTX 5060 / Vulkan 下，三个默认实验 480×270 PNG 与整理前逐字节相同。三组文档对照各自得到两张不同的图，已检查相对链接及 list、help。三个 view 窗口各启动 3 秒，日志中的 N 提示仅出现在远云，未模拟鼠标键盘输入。

### 将 space-lab 收口为无生产依赖的算法试验台 — `b6d9584`

- 范围：`labs/space-lab` 的公共参数层、实验注册、天空配置、地形算法/网格/着色器、依赖边界测试和文档；同步修正 `mc-terrain` 与根 README 的依赖说明。游戏运行时代码和生产生成算法不变。
- 行为：lab 移除最后一个仓库内依赖 `mc-terrain`，公共选项只保留输出尺寸与路径；每个实验自己解析参数，跨实验选项直接报错。`terrain` 改为目录内独立的种子梯度噪声高度场，固定方向光与高度/坡度诊断色带，只暴露种子、格数、跨度、起伏、频率、倍频、持久度、间隙度、脊线混合和域扭曲；不再读取游戏时间、群系、环境、天气、方块表或存档。
- 边界：`space-lab` 无任何 Cargo 路径依赖，`minecraft` 不依赖 `space-lab`；`mc-terrain` 只保留为游戏运行时的生产基础，并与实验区使用完全不同的实现。
- 验证：`cargo fmt -p space-lab -- --check`；`cargo test --locked --workspace` 共 297 通过、13 个原有基准/GPU 用例忽略（基础库 42、游戏 244、lab 单元 9、边界 2）。NVIDIA RTX 3050 / Vulkan 固定 640×360：`terrain.png` 两轮 SHA-256 前缀均为 `cd9e0b733004ea46`，默认假设得到 16641 顶点、32768 三角形、实际高度 `21.2..101.3`；只改 `--ridge 0 --warp 0` 的 `terrain-smooth.png` 为 `acfcefd359d5520f`、高度 `23.5..89.6`，证明变量确实作用到最终画面。`skybox.png` 仍为 `fb9cbb281177c273`，午夜对照为 `137f82ab23771d0b`；两个 `view` 窗口均实际启动并保持运行。

### 新增独立空间实验区 space-lab — `4f74287`

- 范围：新增 `labs/space-lab` 独立包、窗口与离屏渲染器、CLI、边界测试和说明文档；根工作区登记新成员，根 README 增加入口，游戏运行时代码不变。
- 行为：`space-lab list` 列出 `skybox` 与 `terrain`；`capture` 无窗口输出 PNG，`view` 提供独立环绕相机；`skybox` 用光线映射验证太阳、昼夜配色、地平线和星空；`terrain` 直接调用 `mc_terrain::Terrain::generate_far_surface`，支持种子、世界高度、群系、持久度、扰动、尺寸和生成步长，并报告生成与建网耗时。
- 边界：`space-lab` 仅依赖 `mc-terrain` 与平台基础库，不依赖 `minecraft`；游戏也不依赖 `space-lab`。自动测试检查两边 Cargo 元数据，禁止新增向上或反向依赖。
- 验证：`cargo fmt -p space-lab -- --check`；`cargo test --locked --workspace` 共 296 通过、13 个原有基准/GPU 用例忽略，其中 `mc-terrain` 42、游戏 244、lab 单元 8、边界 2。NVIDIA RTX 3050 / Vulkan 固定 640×360 捕获成功：`skybox.png` 两轮 SHA-256 前缀均为 `fb9cbb281177c273`，午夜 `skybox-night.png` 为 `137f82ab23771d0b`；`terrain --seed 42 --size 1x --generation-step 4` 两轮均为 `fb7154ef3bb6d045`，4096 采样列、43964 顶点、21982 三角形。`view skybox` 与 `view terrain` 隐藏窗口启动 3 秒均保持运行并输出 GPU/控件日志。

### 提取确定性地形生成基础层 — `4b2bf96`

- 范围：新增零依赖库 `crates/mc-terrain`；迁移 `src/world/terrain` 的纯生成模块、噪声、方块表、坐标、列表面与二进制读写原语；游戏侧改为兼容门面和瓦片扩展 trait。
- 行为：生成算法、参数、列数据和缓存格式保持不变；`mc-terrain` 不访问 GPU、窗口、环境变量或文件系统，供游戏和后续独立实验区共同向下引用。
- 验证：`cargo check --offline --tests` 无警告；`cargo test --locked -p mc-terrain` 42 通过、2 个基准忽略；`cargo test --locked` 244 通过、11 个原有 GPU/基准用例忽略；冻结地形真值、区块体素、洞穴 LOD、植被与瓦片摘要测试均通过。

## 2026-12-20

### 天空盒远景云与近景 LOD — `407754b`

- 范围：`shaders/cloud.wgsl`、云系统渲染模块、着色器入口与捕获统计。
- 变化：最远云层进入天空盒片元；近景云团使用粗块 LOD 与云影，但通过 `NEAR_CLOUD_LOD_ENABLED = false` 暂时关闭。
- 验证：release 构建和固定机位离屏捕获；近景关闭时 `clusters=0`、`backdrop=true`、`draw_clusters=0`。

### 天气分级的大气透视与开关 — `507b311`

- 范围：远景大气参数、距离雾着色器、设置菜单、标题页设置与环境变量覆盖。
- 变化：移除地形高度密度；晴好天气只做远距离着色，恶劣天气增强消光与地平线软化；新增 `AERIAL PERSPECTIVE` 与 `MC_AERIAL_PERSPECTIVE`。
- 验证：`cargo test --locked render::sky::tests` 9 项通过；默认、关闭、薄雾三种固定机位捕获成功。

### 真实 24 小时昼夜与分钟步进 — `12271a2`

- 范围：昼夜时钟、渲染视觉时间、天气锋面速率、时间命令和说明文档。
- 变化：一天改为 86,400 秒；太阳、天空色、天气与云层周转每 60 秒取一次新状态；天气锋面按同一比例放慢；水面与植被继续使用连续时间。
- 验证：`cargo check --locked --tests`；时钟 2 项、时间命令 2 项、天空天气 9 项、太阳与阴影 6 项通过；release `--time noon` 实际捕获成功。

### 提交与协作规则 — `d90c90e`

- 范围：`AGENT.md`、本台账与云系统进度文档。
- 变化：要求每个独立改动立即单独提交，并记录范围、行为、验证和提交对应关系。

### 本地工具目录 — `392c403`

- 范围：`.gitignore`。
- 变化：忽略本机 `.serena/` 工作目录，避免工具元数据进入版本库。

### 远景云独立垂直结构与随机尺度云泡 — `adbffc1`

- 范围：仅 `shaders/cloud.wgsl` 远景云生成及对应云重构文档。
- 变化：用三组独立周期一维场生成宏观云团、底高和厚度；使用局部归一化高度实现底部宽羽化、顶部窄收边的非对称密度；Worley 特征点在完整格内随机偏移，半径按 0.55～1.65 缩放并带独立横纵比例；保留原有颜色、光照、遮挡/透射和 Rust 管线。
- 验证：`cargo build --release --locked`；晴空、关闭全局大气透视、仅天空盒远景的固定机位捕获成功；正午机位 `gpu_main_ms = 0.499`，近景云实例为 0。

### 说明文档与提交台账 — `b9854b5`

- 范围：`README.md`、`docs/agent-changes.md`。
- 变化：同步天气分级大气透视、24 小时昼夜与分钟步进的使用说明，并补记对应提交哈希。

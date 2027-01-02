# 资产协议：标准文件与 SQLite 资源包

**现行设计** · [文档导航](../README.md) · 相关：[架构](../architecture.md) · [方块与模型](blocks.md) · [操作步骤](../guide/assets.md)

模型是完整的 glTF 2.0 二进制（`.glb`），贴图是完整的 PNG。SQLite 资源包只负责按逻辑路径索引、组织和分发这些原件，并记录方块名单和六面绑定，不替代文件本身的协议。本页规定容器格式、模型与贴图的关联方式、多包覆盖和错误处理，以及运行时怎样编译成 GPU 材质。玩法语义（占格、支撑、朝向、光学介质）归[方块注册表](blocks.md)，不写进资源包。世界库、区块、固定场景和玩家设置不属于资源包。命令和制作步骤见[资产操作手册](../guide/assets.md)。

## 代码入口

| 要做的事 | 从这里开始 |
| --- | --- |
| 资源目录定位、启动时一次编译模型与材质 | [src/assets.rs](../../src/assets.rs) |
| SQLAR 容器、路径规则、导入导出、多包组合 `PackSet` | [src/assets/pack.rs](../../src/assets/pack.rs) |
| PNG 套装与 glTF 材质编译、面绑定合并、整包隔离 | [src/texture/v2.rs](../../src/texture/v2.rs) |
| 资源包发现顺序、六面名称、内置回退贴图、中性值 | [src/texture/source.rs](../../src/texture/source.rs) |
| `roster` 名单同步 | [src/texture/roster.rs](../../src/texture/roster.rs) |
| 材质库、面绑定布局、纹理数组上传 | [src/texture/mod.rs](../../src/texture/mod.rs)、[src/texture/gpu.rs](../../src/texture/gpu.rs) |
| 按用途生成 mip | [src/texture/mipmap.rs](../../src/texture/mipmap.rs) |
| glTF 解析、模型上限、内置模型 | [crates/content/src/block/catalog.rs](../../crates/content/src/block/catalog.rs) |
| glTF 材质描述（具名套装或标准材质） | [crates/content/src/block/catalog/material.rs](../../crates/content/src/block/catalog/material.rs) |
| 命令行 `roster`、`models`、`pack` | [src/cli.rs](../../src/cli.rs) |
| 单文件内嵌快照、发行打包与三端构建 | [build.rs](../../build.rs)、[tools/package_release.py](../../tools/package_release.py)、[测试](../../tools/test_package_release.py)、[release.yml](../../.github/workflows/release.yml) |
| 材质着色（视差、自发光） | [shaders/material.wgsl](../../shaders/material.wgsl) |

## 设计判断

一个资源包是否合格，按三个独立问题判断：

1. 原件是否保留：未编辑文件的输入字节、数据库 BLOB 和导出结果逐字节相同。
2. 离开游戏能否使用：按原相对路径导出模型和它引用的图片，通用 glTF 工具和图片编辑器能直接打开。游戏特有的六面绑定不要求外部工具理解。
3. 进入游戏后是否正确：模型、六面绑定、透明度、光照和交互按最终组合验证。两个分别合法的文件组合后仍可能出错。

用 SQLite 是为了索引、事务和可复制的快照：按路径查一行即可取出原件，不必展开目录；多个文件和绑定可以作为一个版本原子发布。它不以“更快、更小”为前提。顶点、像素、动画曲线都不拆进数据库。

| 层次 | 负责 | 不负责 |
| --- | --- | --- |
| 制作工具 | 产出标准 GLB 与 PNG；工程和草稿留在制作端 | —— |
| 资源包 | 用逻辑路径索引原件，名单、六面绑定、版本、原子发布 | 不拆媒体内容，不建与文件头重复的属性表 |
| `content` | 稳定名称、占格、支撑、允许的模型；从字节解析 glTF | 不碰 SQLite、磁盘路径、图片解码或 GPU |
| 宿主运行时 | 选择来源、解析图片 URI、`image` 解码、生成材质层与 mip | 不把槽号、缓存写回原件 |

## 容器约定

资源包是带 `.sqlite` 后缀的 SQLite 数据库，`meta` 中 `kind = pack`、`format_version = 2`。这个版本与 glTF 版本、世界库版本无关。游戏只读写 v2。

原件存在 SQLite 官方 SQLAR 表的未压缩普通文件子集中，不另建存相同内容的表：

| `sqlar` 字段 | 约定 |
| --- | --- |
| `name` | 主键，包内规范相对路径，是文件身份 |
| `mode` | 普通文件，写 `0100644`；拒绝目录、符号链接、设备文件 |
| `mtime` | 可固定为 0；不参与覆盖优先级或相等判断 |
| `sz` | 必须等于 `length(data)`，并满足类型上限 |
| `data` | 非空，PNG 或 GLB 的全部原始字节，无包头、无 Base64、无二次压缩 |

通用工具产生的压缩行不是合法原件。读取时核对实际类型、长度和内容，不只看后缀。

除 `sqlar` 和 `meta` 外只允许以下关系表，纯原件包可以省略：

| 表 | 用途 |
| --- | --- |
| `block_roster` | 已注册方块和制作提示（`translucent`），绑定模式 `all`/`faces` 与 `all_material` |
| `block_faces` | 以 `(block_id, face)` 唯一定位的逐面材质名 |
| `model_roster` | 游戏注册表导出的可制作状态及模型限制 `(state_key, block_id, mode)`；不复制 GLB |

可以建索引，不能夹带其他用户表。草稿、笔刷、图层留在制作端；带额外表的数据库读取和发行都会失败。

路径规则：

- 以 `/` 分隔，从包根开始。模型放 `models/blocks/<方块名>.glb`，具名套装放 `textures/<材质名>/<用途>.png`。名称取稳定的方块名或材质名，不用显示名或运行时编号。
- 拒绝空段、`.`、`..`、反斜杠、盘符、绝对路径、控制字符、重复键、大小写折叠后冲突的键。不靠静默改名修复。
- GLB 里的图片 URI 相对模型所在目录解析，`..` 可以回到包根但不能越过。只接受包内相对路径或 GLB 内嵌 PNG；拒绝网络地址、`file:`、查询串和片段，不回退到当前目录找图。

## 方块身份、名单与面绑定

六面键为 `right`、`left`、`top`、`bottom`、`front`、`back`，方块用[注册表](../../crates/content/src/block.rs)里的稳定名称（如 `dry_grass`）。运行时槽位和纹理层号不写入任何文件。

- `mode = 'all'`：非空 `all_material` 绑定六面；空值表示本包不声明，继承下层。
- `mode = 'faces'`：只看 `block_faces`。缺行继承下层，空字符串显式清空并回到内置回退，非空值是具名套装名。
- 名单外的方块可以留在名单里，但不能声明生效的绑定。重复绑定、无对应名单行的逐面绑定在组合时报错。
- `translucent` 只是制作提示，不能放宽 Rust 注册规则。
- [名单同步](../../src/texture/roster.rs)在一个事务内按注册顺序追加缺少的方块、更新 `translucent`、刷新 `model_roster`。已有排序、未知行、绑定和原件保持不变，重复运行结果相同。
- 导入同名 PNG 不会自动给普通立方体配对；模型按方块名发布。

没有外部资源时的回退：火把、石半砖、熔炉、门和长凳用到的七套 UV 材质（`torch`、`stone_slab`、`brick`、`soot`、`iron`、`embers`、`timber`）有内置初始贴图；树叶、玻璃和冰按方块各有一层内置贴图；其他立方体按方块显示纯色；缺失且没有内置贴图的网格材质用石材回退色。显式绑定指向缺失或损坏的文件不是合法回退。

## 模型与材质如何关联

模型的坐标、节点、交互框和灯的约定见[方块与模型](blocks.md)。几何缓冲必须内嵌在 GLB 的 BIN 块。一个 GLB 的材质有两种来源，按单个材质判断：

| 来源 | 解析方式 |
| --- | --- |
| 声明了标准纹理绑定 | 按 glTF 材质槽、纹理索引和因子解释。相对 URI 指向包内图片，内嵌 PNG 从数据视图读取。不与同名游戏套装合并，未声明的槽也不从套装补齐 |
| 只有材质名、没有纹理引用 | 只有该方块已约定的具名槽，才按名字查 `textures/<材质名>/`。这是游戏约定，外部工具不会据此还原贴图。其他纯因子材质按 glTF 解释 |

- 显式引用的文件必须存在且可解码，失效时不猜同名材质。
- 同一张 `orm.png` 被遮蔽槽和金属粗糙度槽同时引用时，前者只读 R，后者只读 G、B。只声明后者就不读 R。
- 内嵌图没有独立路径，替换它要重发整个 GLB。希望多个包单独换图，制作时就用相对 URI。
- 同名但纹理或因子不同的两个材质不能仅凭名字合并。
- 只支持 glTF 的一个子集：`TEXCOORD_0`，`alphaMode` 为 `OPAQUE` 或阈值 0.5 的 `MASK`，扩展只认 `KHR_lights_punctual`。不支持的必需特性要报出具体原因，不能导入成功却丢效果。Alpha 混合和玻璃透射只给注册为这类介质的方块。
- 门和长凳共享具名材质 `timber`，门的金属件复用 `iron`。更换全局 `timber` 影响所有使用者；只想改门时给门独立材质。

## PNG 与九种材质属性

九种材质属性（颜色、不透明度、法线、AO、粗糙度、金属度、自发光、高度、F0）分布在六张标准 PNG 中。文件名是项目约定，图片本身是普通 PNG。首批是静态 8 位正方形纹理，同一套内尺寸一致，分辨率取 16/32/64/128，不同套装可以混用。

| 文件 | 含义 | 说明 |
| --- | --- | --- |
| `basecolor.png` | RGB 为 sRGB 基础色，A 为线性不透明度（非预乘），无 A 视为不透明 | 套装入口，必需。能否透明由注册规则决定 |
| `normal.png` | 线性 RGB 表示切线空间 XYZ，+X 右、+Y 上、+Z 朝外 | 坐标系差异在运行时转换，只翻一次 Y |
| `orm.png` | 线性 R=AO、G=粗糙度、B=金属度 | 名字本身不建立 glTF 绑定 |
| `emissive.png` | sRGB 彩色自发光 | 只让像素自身发亮，不产生点光源 |
| `height.png` | 线性灰度，128 为零位移，0/255 对应向内/向外 1/64 格 | 项目约定，不改几何和碰撞 |
| `f0.png` | 线性灰度，电介质反射率 | 项目约定，不挤占金属度 |

- 按用途解释样本，不对所有 PNG 统一做 sRGB 转换。基础色和自发光因子在线性域相乘，其余通道不做颜色校正。
- 缺省值有两个来源，不能混用。具名套装缺可选图时用项目中性值（平面法线、AO 满、中等粗糙度、非金属、零高度、默认 F0、无自发光，见 [source.rs](../../src/texture/source.rs)）。显式 glTF 材质遵守规范默认值。
- 粗糙度在编译时换算为 GPU 用的光滑度，只换算一次；mip 和层尺寸适配只改运行时副本。
- 显式材质的 Alpha 模式与目标方块的渲染规则不符时拒绝绑定，不改方块的玩法或光学属性。

## 多包覆盖与错误处理

1. 来源顺序固定。便携与开发版优先取可执行文件旁的 `assets/`，没有时用工作目录的 `assets/`；`assets/pbr/` 下按 `base.sqlite`、`local.sqlite`、`materials.sqlite`、其余文件名排序，`MC_RESOURCE_PACK` 最后生效且不重复加载。单文件发行版先挂载编译期内嵌快照，仅叠加程序旁显式放置的 `assets/` 或 `MC_RESOURCE_PACK`，不读取当前工作目录。没有包也能运行，程序不创建空库。
2. 先合并路径，再解析引用。同一路径取优先级最高的完整文件，不拼通道、不拼节点。只替换基础色可以继承下层的其他图；尺寸不一致时整套报错，不偷偷缩放。
3. 文件覆盖和面绑定分开合并，规则见上节。
4. 外观覆盖不能改变玩法。替换模型必须保持各姿态的占格、碰撞、选取、控制节点和灯的绑定，与内置模型（或默认立方体）逐状态一致。
5. 区分缺省和损坏。没装包、没声明覆盖、合法省略可选图才是正常回退。版本错误、坏文件、显式引用缺失、模型违反方块规则都要报出来源包、逻辑路径和原因。自动发现的包出错时整包隔离、重选剩余组合；显式指定的包出错，或冲突无法归因到单个包时，直接失败，不保留半套资源。

错误报告要能回答“这张图最终来自哪个包，被哪个模型或哪个面引用”。

## 运行时编译

1. 宿主只读打开各包，在同一批读取快照中完成索引和内容读取。先查键、大小和关系，只读最终胜出的原件，不把所有 BLOB 读入内存。
2. 合并模型覆盖，按 [catalog.rs](../../crates/content/src/block/catalog.rs) 的单文件大小和复杂度上限校验。`content` 只接收字节，返回模型和材质引用；图片 URI 由宿主解析，`image` 从内存解码。解码前检查文件大小、尺寸和像素预算。
3. `ModelCatalog::prepare` 构建候选目录，宿主按其材质顺序生成纹理层，成功后 `install` 一次发布。这一步必须在任何世界线程或隐式模型查询之前完成。主菜单、游玩、离屏捕获和 `pack check` 用同一套选择规则（[`Selection`](../../src/assets.rs)）。
4. 生成面绑定、纹理数组和 mip，核对层数和设备上限。渲染循环只用已解析的句柄，不逐帧查 SQL。修改资源后需重启，没有热重载。

## 发行

[发行脚本](../../tools/package_release.py)默认按与游戏一致的优先级收集 `assets/pbr/*.sqlite`，也支持显式 `--pack` 覆盖顺序或 `--no-packs` 仅打包内置资源（未找到包且未传 `--no-packs` 时直接失败）：

- 每个源库经 SQLite Backup API 生成独立 `DELETE` 日志快照（含已提交 WAL），由本次构建的程序执行 `pack check --combine` 校验最终打包快照；制作母库（`kind = library`）、带额外表的包、v1 包均被拒绝。
- 同时产出两类运行形态与两类归档：便携包（Windows/macOS `.zip`、Linux 保留可执行权限的 `.tar.gz`）；单文件程序（编译期由 `MC_EMBED_ASSETS_DIR` 经 [build.rs](../../build.rs) 将快照与固定场景编入只读数据段，运行时用 `rusqlite` `deserialize_bytes` 零拷贝只读挂载，并在空目录执行 `pack check --embedded` 自检）；macOS 另由 `hdiutil` 生成含 `RustMinecraft.app` 的 `.dmg`；同时输出 `*-assets.zip` 与叠加 `git archive` 的 `*-source-with-assets.zip`。
- `--publish <tag>` 先核对 `gh` 登录与清洁 Git 工作区，全部校验和原子写盘成功后才推送标签、调用 `gh release create/upload` 上传资产包与本机产物，触发 [release.yml](../../.github/workflows/release.yml) 在 Windows、macOS（`arm64` / `x86_64`）与 Linux 拉取同一份 `*-assets.zip` 原生构建回传，并在上传完成后自动清理本地 `dist/releases/` 下的打包产物与旧版本目录。

## 从旧库重新发布

v1 私有通道库和旧插件的 MCMD 不能直接使用；游戏不解码、不自动升级、不双写。旧素材在制作端一次性转换后重新发布（操作见[资产操作手册](../guide/assets.md)），转换规则：

- 颜色和不透明度合成非预乘基础色图。
- 旧法线只有 XY，按旧零点恢复方向并补正 Z、归一化。
- AO、粗糙度、金属度按 RGB 排列成 `orm.png`。
- 旧发光是单个强度：用线性基础色乘线性强度，再编码为 sRGB 彩色发光图，不能把强度字节复制成三个通道。

转换不承诺逐像素等价。逐字节保证从标准原件首次入库开始。导出的文件目录不包含名单和绑定，备份要复制整个 SQLite 快照。

Blender 插件（独立仓库 `MinecraftPbrBlenderExpand`）向同一容器发布：每次操作在目标包的写事务内写入改动，用同一连接序列化出候选快照，交给用户指定的 `minecraft` 执行 `pack check --combine`，通过才提交，失败回滚。游戏不读取 `.blend`、制作母库或草稿。

## 运行时材质效果

- 高度视差：读高度图，按上面的固定物理基准追踪，没有高度变化的面不追踪。不改轮廓、碰撞和阴影几何。
- 表面光照：解码切线法线、AO、粗糙度、金属度/F0 和自发光。关闭它不影响地形日照、阴影和顶点 AO。金属高光只来自太阳，没有环境反射探针。
- 透明：树叶按 0.5 阈值裁剪并写深度；玻璃、染色玻璃和冰走 Alpha 混合；水用专用着色器。
- 远近一致：近景和远景按世界坐标和种子叠加宏观色差。近处保持最近邻像素边缘，远处混入三线性各向异性采样（`MC_ANISOTROPY`，见[调试手册](../guide/debugging.md)）。

## 已知限制

- 只处理已注册方块的模型和材质，不能用资源包注册新玩法、新方块或改变占格。
- 不支持动画纹理、骨骼动画播放和热重载；字体和音频不在资源包内。
- glTF 只支持上文的子集。
- 只有材质名的模型导出后，外部工具无法凭名字还原游戏贴图；内置门和长凳都属于这种情况，验证相对 URI 导出要另备带图片引用的模型。

## 验证

```bash
cargo test --locked -p content block::catalog   # 各姿态交互约束、绑定灯、材质因子、不支持的特性
cargo test --locked texture::v2::tests             # 模型覆盖、面清空、读快照、整包隔离、失败后重试、带依赖导出、发行检查
cargo test --locked texture::roster                # 重复同步不改原件和绑定
python3 -m unittest tools.test_package_release     # 快照含 WAL、校验后源库变化不混入 ZIP
MC_RESOURCE_PACK="$PWD/dist/asset-6.0.1/examples/assets/pbr/materials.sqlite" \
  cargo test --locked published_pack_preserves_block_interactions -- --ignored --test-threads=1
```

[已发布模型的交互测试](../../src/world/database/runtime/tests/multi_cell.rs)需单独运行，避免其他测试先初始化全局模型目录。将路径换成实际发布的包；必须包含门、长凳和火把的 GLB。测试只加载该包，复查门开关与碰撞、跨区块长凳的选取和拆除、挂墙火把的支撑更新。

真实命令（在临时目录执行，步骤细节见[资产操作手册](../guide/assets.md)）：

1. `minecraft models` 校验内置模型；`minecraft models <文件>.glb` 校验单个文件，缺失或损坏时返回非零。
2. 准备底包和覆盖包（覆盖包里的门用相对 URI 引用底包图片），`pack check --combine` 后用 `pack export-model` 导出门模型。只应得到门和它显式引用的图片，与输入逐字节相同；缺底包时失败且不创建输出目录。导出结果可再用 SQLite CLI 的 `.archive -x`、Khronos glTF Validator 和未装插件的 Blender 独立检查。
3. 发行：`python3 tools/package_release.py --pack <底包> --pack <覆盖包> --output <临时目录>/game.zip`。解压到新目录，在不含 `assets/` 的工作目录运行解包程序的 `models`、`pack check --combine` 和门场景截图。再用 v1、`kind=library`、带草稿表、无效绑定、缺底包的覆盖包重试，均应失败且旧 ZIP 不变。
4. 画面：按[示例包截图对照](../guide/assets.md#示例包截图对照)检查门与草地，另跑[熔炉离屏测试](blocks.md#验证)。

# 方块身份与 SQLite 资源包

**局部设计** · [文档导航](../README.md)

**名单、导入、运行时和发行只使用 v2。** [资源定位器](../../src/assets.rs)优先使用可执行文件旁的 `assets/`，没有该目录时才使用工作目录的 `assets/`。从 `scenes/` 读取固定场景，从 `pbr/` 发现资源包。没有包也能运行，程序不会创建空库或改写旧库。

火把只引用一套 `torch` 材质，16×16 模板的顶端四行是发光区域。`lit=false` 将表面发光倍率和默认灯强度置零。石半砖使用 `stone_slab`，熔炉使用 `brick`、`soot`、`iron` 和 `embers`。门和长凳共享 `timber`，门的金属件复用 `iron`。这七套 UV 材质在缺少外部资产时有内置初始贴图。萤石的两种状态共享 `glowstone` 材质。PBR 自发光贴图只改变表面亮度，替换贴图不会修改模型的光源列表。世界光源和光学属性的归属见[方块状态、模型与光照](block-architecture.md)。

没有外部绑定时，树叶、各色玻璃和冰按方块 ID 各共享一层内置 16×16 贴图，其余默认立方体按 ID 显示纯色。显式绑定指向缺失或损坏的文件不是合法回退。游戏在安装模型目录前完成整批校验，不在绘制期间查库。

六面配对使用[方块注册表](../../crates/mc-content/src/block.rs)中的稳定名称，例 `dry_grass`。模型按方块 ID 发布。默认立方体使用方块名与面方向查找材质。运行时槽位和纹理层号都不写入模型文件。

网格可单独画镂空熔炉的外壳、炉口、内壁和炉床。锯片与半砖底座均用网格 UV，可独立展开和分配材质。真实开口与齿形需要建模，凹凸贴图只提供局部表面细节。网格透明度采用 0.5 阈值裁剪，混合与玻璃透射仍使用注册的专用方块。缺失且没有内置初始贴图的网格材质使用石材回退色。加载会检查去重后的纹理层数是否超过渲染上限。

## v2 标准模型与贴图

- 具名套装以 `textures/<名称>/basecolor.png` 为入口；`normal`、`orm`、`emissive`、`height` 和 `f0` 可选。普通面和已约定的无纹理模型槽共用同一套装。详见[贴图映射](asset-protocol.md#png-与九种材质属性)。
- GLB 显式引用的纹理按 glTF 槽位和因子解释。相对 URI 从模型目录解析，内嵌图随模型保留；同一路径的像素可以复用，但同名、不同因子的材质不会共用解释结果。只支持 `TEXCOORD_0`、`OPAQUE` 或阈值 0.5 的 `MASK`。标准材质未声明的槽不从同名套装补齐。
- [编译器](../../src/texture/v2.rs)先合并路径及面绑定，再按需解码。自动发现的包若有可归因的错误，会整包隔离并重新选择模型和贴图；显式包出错或无法归因到单个包的组合冲突直接报错，不保留半套资源。校验与导出示例见[运行手册](../../README.md#使用-v2-模型和贴图)。

## 名单与面绑定

`minecraft roster` 默认创建或维护 `assets/pbr/materials.sqlite`。用 `minecraft roster --output base.sqlite` 指定新包。`pack import` 可以直接创建 v2 包，不要求先同步名单。

- [名单同步](../../src/texture/roster.rs)在一个事务内按注册顺序追加缺少的方块、更新 `translucent` 并刷新 `model_roster(state_key, block_id, mode)`。现有排序、未知方块、绑定和 SQLAR 原件保留。`translucent` 是制作提示，不能越过 Rust 注册规则。模型状态资格见 [glTF 模型库](block-architecture.md#gltf-模型库)。
- `block_roster.mode = 'all'` 时，非空 `all_material` 绑定整块，空值不覆盖下层。`mode = 'faces'` 时，只看 `block_faces`：缺行继承下层，空字符串显式清空，非空值是具名套装名。同步名单本身不会分配新纹理层。未知方块可以保留在名单中，但不能声明生效的绑定。
- `roster` 的“已配对”按库内有非空绑定的方块计数。`pack check --combine` 和启动日志按最终生效的六面及模型材质槽计数。例如只有 `torch` 套装时，没有手工配对也能替换火把的具名槽。

例如用 `roster` 建库并导入 `textures/granite/basecolor.png` 后，可用 SQLite 工具在这个新包中设置石头顶面；同名绑定已存在时，下例会更新该面。其他未声明的面仍可继承底包。

```sql
BEGIN;
UPDATE block_roster SET mode = 'faces' WHERE block_id = 'stone';
INSERT INTO block_faces(block_id, face, material) VALUES ('stone', 'top', 'granite')
ON CONFLICT(block_id, face) DO UPDATE SET material = excluded.material;
COMMIT;
```

再用 `minecraft pack check --combine base.sqlite` 校验实际组合。模型按方块名发布，导入同名 PNG 不会给普通立方体自动配对。

## 从旧库重新发布

1. 先备份 v1 游戏库、制作母库和 `.blend` 工程。库仍在使用时用 SQLite 备份接口，不能只复制主文件而漏掉 WAL。不要改版本号冒充 v2，也不要把旧库当作新包的写入目标。
2. 运行 `minecraft roster --output base.sqlite` 新建游戏包。使用[独立插件 6.0](../../README.md#用-blender-制作方块)打开工程副本，确认母库指向配套的 `library.sqlite` 副本，游戏包指向 `base.sqlite`。刷新名单，核对整块绑定、逐面选择和显式清空，再发布材质和已登记定义。旧工程没有的方块无需补做，游戏会使用内置模型。
3. 使用其他制作工具时，导出标准原件后运行 `minecraft pack import base.sqlite <原件目录>`，另外建立面配对。旧颜色和不透明度合为非预乘基础色图，法线 XY 补正 Z，AO、粗糙度和金属度按 RGB 排列。旧发光强度乘**线性**基础色，再编码为 sRGB 彩色发光图。见[逐项映射和中性值](asset-protocol.md#png-与九种材质属性)。
4. 运行 `minecraft pack check --combine base.sqlite`，做[固定机位对照](acceptance.md#blender-插件发布)，确认后再使用或发行。仅导出文件目录不能备份名单和绑定，也不能无损恢复绘制画布。旧插件 5.1 的 MCMD 和 v1 通道库不可直接使用；游戏不解码旧库、不自动升级、不双写。

## 多库叠加与发行打包

开发时可用 `MC_RESOURCE_PACK` 指向任意外部 `.sqlite` 资源库。游戏会自动发现 `assets/pbr/` 下的 `.sqlite` 文件，按 `base.sqlite` → `local.sqlite` → `materials.sqlite` → 其余按文件名排序叠加，环境变量指定的库最后覆盖。未绑定任何面的方块以及 `faces` 模式下未声明的面均保留低优先级库的绑定；在已启用多面模式的方块上显式存入空材质名的面则清除绑定并使用内置回退材质。

[发行脚本](../../tools/package_release.py)只接收显式 `--pack` 列表。每个只读源库经 SQLite 备份接口生成包含已提交 WAL 页的独立快照，关闭快照后由本次构建的游戏执行 `pack check --combine`。检查覆盖每包全部原件、胜出贴图的尺寸、最终模型依赖和面绑定。制作库、额外用户表和旧包均被拒绝。多库不是同一个事务；有相互依赖的更新时，应在发布前协调好源库版本。

校验后不再读取源库。相同快照按顺序写入 ZIP 的 `assets/pbr/0000.sqlite` 等路径，另含游戏程序、固定场景及内置字体许可；临时 ZIP 完成后才替换成品。见[发行命令](../../README.md#携带材质的发行包)。

## 运行时材质效果

- **P：高度视差**。使用线性的法线高度纹理 `A` 分量；128 为零，0/255 是向内/向外各 1/64 方块（固定物理基准，不可调强度）。没有高度变化的面不追踪。此效果不改变轮廓、碰撞和阴影贴图几何。
- **O：表面光照**。解码切线法线、材质 AO、粗糙度、金属/F0 和自发光。关闭不会关掉地形日照、阴影或顶点 AO。`oak_leaves` 裁剪透明像素，其余像素写深度。`glass`、三种染色玻璃和 `ice` 走 Alpha 混合通道，水体使用专用着色器。金属高光来自太阳，没有环境反射探针。
- **宏观色差与各向异性过滤**：近景和远景共用绝对世界坐标与地形种子，4～32 方块轻微色差，64～512 方块按海拔与坡度在湿润绿、干燥暖色和裸岩色之间过渡。16/32/64/128 的材质可混用，近景保持最近邻像素边缘，远处混入三线性各向异性采样（`MC_ANISOTROPY=1|4|8|16`，默认 4）。

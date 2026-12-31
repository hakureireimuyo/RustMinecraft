# 方块状态、模型与光照

**现行设计** · [文档导航](../README.md) · 相关：[资产协议](assets.md) · [模拟内核](simulation.md) · [存档](persistence.md) · [远景 LOD](lod.md)

本页说明一个方块由哪些部分组成：注册表里的状态和玩法属性，glTF 模型提供的几何、交互框和点光源，以及近景渲染怎样使用它们（建网、选取、局部点光源、玻璃透射）。资源包的容器和材质规则见[资产协议](assets.md)；放置、拆除、支撑等玩法判断由[模拟内核](simulation.md)执行；状态怎样落盘见[存档](persistence.md)。

## 代码入口

| 要做的事 | 从这里开始 |
| --- | --- |
| 加方块、改属性组合、支撑能力、介质 | [crates/content/src/block.rs](../../crates/content/src/block.rs) |
| 状态索引、规范键解析、朝向/挂法/半砖转换 | [crates/content/src/block/state.rs](../../crates/content/src/block/state.rs) |
| glTF 解析、模型上限、内置模型、第二姿态 | [crates/content/src/block/catalog.rs](../../crates/content/src/block/catalog.rs) |
| 放置变换（朝向、上半砖、挂墙） | [crates/content/src/block/catalog/placement.rs](../../crates/content/src/block/catalog/placement.rs) |
| 几何类型、光学介质与透射率 | [crates/content/src/block/model.rs](../../crates/content/src/block/model.rs) |
| 1/16 格包围盒 | [crates/content/src/block/parts.rs](../../crates/content/src/block/parts.rs) |
| 内置 GLB | [crates/content/models/](../../crates/content/models/) |
| 近景建网（立方体合并、网格模型） | [共享建网器](../../crates/mesh/src/mesher.rs)、[网格模型](../../crates/mesh/src/mesher/models.rs)、[世界适配器](../../src/world/mesher.rs) |
| 共享角点表、放置表 | [src/texture/model_vertices.rs](../../src/texture/model_vertices.rs)、[src/render/model_poses.rs](../../src/render/model_poses.rs) |
| 程序控制节点姿态和灯 | [节点与光源控制](../../crates/interaction-core/src/controls.rs)、[src/world/model_controls.rs](../../src/world/model_controls.rs) |
| 射线选取 | [射线与模型求交](../../crates/interaction-core/src/selection.rs)、[游戏适配器](../../src/world/selection.rs) |
| 近景点光源索引、局部遮挡缓存 | [灯页管理](../../src/render/local_lights.rs)、[分段选灯](../../crates/lighting-core/src/bins.rs)、[局部遮挡缓存](../../src/render/local_lights/occlusion.rs)、[local_lights.wgsl](../../crates/lighting-core/src/local_lights.wgsl) |
| 近景玻璃透射 | [src/render/transmission.rs](../../src/render/transmission.rs)、[transmission.wgsl](../../crates/lighting-core/src/transmission.wgsl) |
| 地形顶点格式 | [shaders/chunk.wgsl](../../shaders/chunk.wgsl) |
| 有界体素光场与工位角点光级 | [光场求解](../../crates/voxel/src/light.rs)、[工位采样](../../factory/lighting/src/frame/lightmap.rs) |

## 方块状态

- 每个体素占一个 16 位 `StateId`。[注册表](../../crates/content/src/block.rs)为每种方块列出合法属性组合，第一项是默认状态。[状态表](../../crates/content/src/block/state.rs)在编译期建立索引。
- 规范键由同一组属性生成，命令、存档和名单都用它。裸名选默认状态：`stone_slab` 是下半砖，`stone_slab[half=top]` 是上半砖。未注册、缺项、重复或顺序错误的键一律拒绝。
- 存档按键而不是运行时编号保存（段调色板），所以调整内部编号不改变存档含义。朝向没有单独的列。固定场景也可以写完整状态键。远景列只保留方块 ID。
- 放置时沿玩家视线反向取水平主轴，炉口朝向玩家；正上正下取北。北为 −Z，东为 +X。`/inspect` 显示完整键。
- 熔炉的槽位和计时按需保存在根格的方块实体中，见[模拟内核](simulation.md)。新增属性时，先判断它属于[空间状态还是独立对象](world-state.md#新增一种状态应该放在哪里)。

## glTF 模型库

模型采用 glTF 2.0 二进制。分工固定：

- 游戏注册表负责名单、行为、支撑、介质、透明管线、占格、第二放置姿态和回退颜色。
- `.glb` 负责几何、UV、材质名或标准材质、节点原点、交互框和点光源。

没有模型文件的普通六面方块是默认立方体，参与贪心合并。玻璃、冰和树叶限定为默认立方体。内置六个模型：`glowstone`（只有点光源的立方体）、`stone_slab`、`torch`、`furnace`、`door`、`bench`。测试和独立地形工具使用同一份内置资产。

资源包里的 `models/blocks/<方块名>.glb` 可以替换外观，但各姿态的占格、碰撞、选取、控制节点和灯的绑定必须与内置模型一致。启动时先 `prepare` 候选目录，宿主编译材质后 `install` 一次发布，之后目录不变（见[资产协议](assets.md)）。`minecraft models` 只构建候选目录做校验，不写全局模型库。

### 建模空间

- glTF 右手系，`+Y` 向上，1 米 = 1 格，北为 `-Z`。文件原点是根格最小角。Blender 内置导出器自动完成 Z 上到 Y 上的换算。UV 原点在左上。
- 占格由注册表声明（门 `(1,2,1)`，长凳 `(2,1,1)`，其余一格），不从顶点或框反推。网格、框和灯必须留在占格内。
- 第二姿态（上半砖上移半格、火把北墙的倾角和偏移）写在[注册规则](../../crates/content/src/block/catalog.rs)，其余朝向绕竖直轴旋转。Blender 只做一种姿态。
- 每个模型的节点、框、灯、三角形数和全库材质名数都有上限，常量在 [catalog.rs](../../crates/content/src/block/catalog.rs)。缓冲必须内嵌在 BIN 块。

| glTF 元素 | 游戏含义 |
| --- | --- |
| 带网格的节点 | 程序控制节点。名字为 1–63 个 ASCII 字母、数字、`_`、`.`、`-`，全局平移是旋转轴心。图元必须是三角形，每个图元引用一个有名字的材质 |
| 名字以 `collision` / `selection` 开头的网格节点 | 碰撞或选取框，取变换后的包围盒，须对齐 1/16 格，不渲染。没有选取框时沿用碰撞 |
| `KHR_lights_punctual` 点光源 | 绑定到最近的网格祖先节点并随其运动。节点名是灯 ID；`color` 线性 RGB，`intensity` 是游戏相对强度，`range` 必填且有上限。`extras.source_radius`、`extras.casts_shadows` 可写在灯或节点上 |

没有网格的模型视为默认立方体，可以只带光源（萤石）。

### 几何与程序控制

- `Geometry::Cube` 用方块自己的六面材质，保留贪心合并。`Geometry::Mesh` 用于半砖、火把、熔炉、门和长凳，读取全部三角形和逐角 UV，镂空模型即使整格碰撞也保留所有表面。
- [共享角点表](../../src/texture/model_vertices.rs)存位置、UV、法线、切线、节点和材质索引；[放置表](../../src/render/model_poses.rs)存每个状态的姿态，以及按格坐标排序的稀疏实例覆盖。主画面和太阳阴影共用这两张表。
- 地形顶点 12 字节。网格顶点用第四分量最高两位 `11` 标记，并携带角点索引和完整状态编号；普通地形携带方块 ID、面、AO 和树冠覆盖率。布局以 [chunk.wgsl](../../shaders/chunk.wgsl) 为准，主画面和阴影通道共用。
- 多格网格和点灯只由根格生成一次。视锥和 Hi-Z 按旋转后的完整占格保守包围。

[程序接口](../../src/world/model_controls.rs)按坐标和节点名控制一个实例，不改存档、不复制网格、不重建地形：

```rust
world.pose_node(cell, "body", glam::Quat::IDENTITY, glam::Vec3::ZERO, Some(0.5))?;
world.set_model_light(cell, "flame", 0.3)?;
world.clear_model_controls(cell);
```

- `pose_node` 在绑定姿态上绕节点原点旋转，再平移并应用放置变换；绑定灯跟随。自发光参数 `None` 表示跟随方块状态或熔炉余火。`set_model_light` 设置一盏灯的绝对强度，0 为关闭。
- 同时控制的节点和灯数有上限（`MAX_TARGETS`）。多格对象可从任一格定位根，须完整加载。根状态改变或根所在区块卸载时释放控制。
- 熔炉的 `shell` 自发光遮罩和 `fire` 灯由余火自动开关，显式覆盖优先，清除后立即跟随余火。点火、熄灭不换模型、不写新键、不重建网格。GPU 节点名额先给显式控制，剩余按根格坐标分给燃烧中的熔炉；超出的只是不显示自动自发光，熔炼和灯照常。
- 门开关直接切换两个姿态：关闭时面向北，打开时绕 `panel` 节点原点转四分之一圈，网格、框、灯同时变换。长凳朝南北时沿 +X 延伸，朝东西时沿 +Z。

## 交互与遮挡

- 碰撞和选取形状各自可以是空、整格、单箱或多箱，整格走快速路径。[射线](../../crates/interaction-core/src/selection.rs)在有限距离内用 DDA 穿格，逆变换到模型空间与选取箱求交，只接受当前格内的交点，所以斜插火把不会误选包围盒空角。碰撞用变换后向外取整的轴对齐箱。
- 中键、左键、`/inspect` 和门的右键开关作用于整个对象；在对象旁放置方块用实际命中格。
- 半砖：点侧面按交点高度选上下半格，中线归上；顶面放下半砖，底面放上半砖；点下半砖顶面或上半砖底面时优先填本格空缺。目标格已有互补半砖时按整块 `stone` 检查玩家碰撞并原格合并。相邻格的两块半砖各自保存。步行可跨上半格高差。
- 支撑：`StateId::support_offset()` 从挂法或落地属性得到支撑格。能否提供支撑由注册的 `supports_attachment` 决定：玻璃、冰、树叶能，半砖、火把、熔炉、门、长凳不能。换视觉网格不影响支撑。失去支撑时只移除确实依附于该格的火把、草本或整扇门。
- 面剔除：六个方向分别标记空、完整或局部覆盖，只有确认邻面完全遮住时才删面。网格模型只有在单节点、六个方向都能拼成一个对齐 1/16 格的闭合长方体时才提供覆盖信息；复杂形状保守保留。
- 视线遮挡、碰撞、面覆盖和光学透射是四种独立查询。

## 发光与透射

- 模型显式列出零到多个点光源，每盏给出位置、线性 RGB、强度、发光尺寸、射程和是否投影。墙挂火把的灯和几何共享变换，熄灭时关闭。PBR 自发光贴图只让像素自身发亮，不会生成世界光源；场景补光也不进入资产。
- `glowstone[lit=false]` 和熄灭的火把与点亮状态共用模型和材质，只关闭默认灯和自发光倍率。
- 光学介质由注册的 `Medium` 决定（如 `Medium::Glass` 的四种玻璃），透射按 `T = exp(-sigma_a * d)` 逐通道计算，d 为实际穿越长度，连续介质在线性空间相乘。给出参考厚度透射率时先换算吸收系数。Alpha 混合与透射率互相独立。数值在 [model.rs](../../crates/content/src/block/model.rs)。

近景 GPU 缓存以相机所在段为中心，只读已加载的完整区块，不请求地形、不写存档、相机转向不重建：

| 缓存 | 内容 | 更新时机 |
| --- | --- | --- |
| [玻璃透射](../../src/render/transmission.rs) | 每格一个小的介质索引 | 跨段、范围内区块发布、含玻璃的区块卸载 |
| [点光源索引](../../src/render/local_lights.rs) | 每个接收段距中心最近的若干盏灯（`LIMIT`） | 区块发布替换对应页，卸载移除，跨段重建 |
| [局部遮挡](../../src/render/local_lights/occlusion.rs) | 每格区分空气、上/下半砖、整格实体、四种玻璃；另存每页可能挡光的坐标掩码 | 编辑、卸载、重载按页替换，跨段重建 |
| [静态遮挡结论](lighting.md#静态遮挡与动态受光) | 灯心格到接收格的畅通、阻断或需逐格检查 | 光源换格或遮挡页变化时分帧刷新，未就绪时实时计算 |

- 太阳：增强光影开启阴影时，[着色器](../../crates/lighting-core/src/transmission.wgsl)把接收点朝太阳的射线裁到玻璃范围，逐格累加吸收再求指数，作用于地形和草本的直射光与高光。玻璃不写二值阴影深度，避免和吸收重复遮光。玻璃外表面按距边缘的距离近似 1/16 格宽的边框阴影，内部接缝不加深；这是视觉近似，不读贴图、不模拟折射。
- 点光源：[着色器](../../crates/lighting-core/src/local_lights.wgsl)只遍历接收段的灯，按法线、距离、半径和射程算漫反射，在色调映射前叠加。开启 `casts_shadows` 的灯先查同高度掩码与静态遮挡结论，无法确定时从接收面朝灯心逐格检查：整块实体挡光，半砖只在光线穿过其半格时挡光，玻璃按同一吸收和边框规则染色。远离相机时逐步提高弱光阈值并淡出，不重建索引。点光源不依赖太阳阴影开关。

## 活动范围与远景

只有活动区物化完整体素，卸载即冻结，不补算离线演化。近景按区块发布更新光源和遮挡缓存，卸载时释放。远景简化列不保留精细网格，省略门和长凳，不反向写体素，也不会因可见而激活世界，详见[远景 LOD](lod.md)。

## 当前已覆盖的能力

- 有限状态与规范键，接通命令、内存、完整段存档和固定场景。
- 几何、材质和显式点光源分离；状态切换可增删光源，换材质不改光源。
- 独立的碰撞与选取形状；半砖、四向熔炉、十种状态的火把、八种状态的门、四向长凳。
- 透明分通道（树叶裁剪、玻璃与冰混合、水专用），面覆盖，附着规则与跨区块失去支撑。
- 近景玻璃对太阳和点光源的有色透射；近景点光源索引、硬阴影遮挡和远距淡出。
- 程序控制节点姿态和灯，熔炉余火自动联动。

## 必须保持的约定

- 占格、支撑、介质只来自注册表，换模型不能改变既有存档的含义。
- 灯只来自模型的显式声明，不从贴图亮度推导。
- 近景 GPU 缓存都是可丢弃的派生数据：不写存档、不请求加载、不触发建网。
- 主画面和阴影通道共用同一套顶点格式、角点表和放置表。

## 已知限制

- 局部点光源只有硬阴影；未加载页、树叶、流体和火把细部不挡局部光。每段灯数有上限，密集场景会丢贡献，远处不合并光源。
- 范围外的玻璃只显示表面颜色，不投有色影。
- 交互框跟随放置和门的开关，不跟随逐帧程序动画。没有 glTF 动画播放和骨骼蒙皮。
- 支撑未细分为逐面或土壤规则。面覆盖不支持细分掩码。
- [工位光照图](../../factory/lighting/docs/validation.md#光影包的固定场景移植)按介质和模型灯强度求出标量光级。游戏使用逐灯受光，跨页光场和间接光仍待研究。

## 验证

[交互工位](../../factory/interaction/README.md)用内置模型检查跨格选取、节点动作和绑定光源。游戏侧再核对真实存档与资源包。

```bash
cargo test --locked -p content -p simulation      # 状态键、放置属性、模型约束
cargo test --locked -p content block::catalog         # 各姿态交互约束、绑定灯
cargo test --locked furnace_direction_survives_a_real_save_and_reopen
cargo test --locked furnace_gpu -- --ignored --nocapture # 有离屏设备时：熔炉余火、材质自发光、局部灯
```

- `minecraft models` 校验内置模型；`furnace[facing=up]` 这类非法键必须被拒绝。
- 门和火把场景（近景观察，固定等待不代表远景收敛）：

```bash
MC_LIGHTING=enhanced minecraft capture --map door-study --seed 42 \
  --camera 8.5,16.62,12.5,0,-7.5 --time noon --resolution 960x540 \
  --wait 3 --no-post --output captures/door-study.png
```

- 玻璃：超平坦世界开启增强光影和阴影，`/time set noon`、`/time freeze on`，在浅色地面上方悬放普通和染色玻璃，对比单层、同色叠层、异色叠层和移除后。
- 点光源：午夜在超平坦地面并排放两支火把再逐一移除；在火把旁依次放石墙和各色玻璃，观察背光一侧的阴影和颜色。
- 其余手工检查（火把挂墙姿态、四向熔炉重开）见[测试方法](../dev/testing.md)。

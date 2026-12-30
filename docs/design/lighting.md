# 增强光影

**现行设计** · [文档导航](../README.md) · 相关：[天空与云](sky.md) · [方块与模型](blocks.md) · [资产协议](assets.md)

游戏提供两种光照模式（F7 切换，或 `MC_LIGHTING=classic|enhanced`）：经典模式按方块朝向和昼夜显示固定亮度与材质原色；增强模式叠加太阳级联阴影、大气透视、PBR、高度视差、点光源、玻璃透射、屏幕空间接触遮蔽和 HDR 后处理。

## 代码入口

| 要做的事 | 从这里开始 |
| --- | --- |
| 太阳级联阴影 | [src/render/shadow.rs](../../src/render/shadow.rs) |
| 共享光照与大气透视 | [shaders/lighting.wgsl](../../shaders/lighting.wgsl)、[src/render/sky.rs](../../src/render/sky.rs) |
| 材质、法线、视差、AO | [shaders/material.wgsl](../../shaders/material.wgsl) |
| 地形与植被着色 | [shaders/chunk.wgsl](../../shaders/chunk.wgsl)、[shaders/vegetation.wgsl](../../shaders/vegetation.wgsl) |
| 局部点光源与玻璃透射 | [shaders/local_lights.wgsl](../../shaders/local_lights.wgsl)、[shaders/transmission.wgsl](../../shaders/transmission.wgsl) |
| HDR 曝光、泛光与接触遮蔽 | [src/render/post.rs](../../src/render/post.rs)、[shaders/post.wgsl](../../shaders/post.wgsl) |
| 体素光场原型（未接入） | [src/world/light.rs](../../src/world/light.rs) |

## 当前机制

- **直射、补光与环境**：直射光、天空散射和地面反射分别控制；背光面保留层次。植被、方块与远景共用同一套光照计算。
- **太阳镜面反射**：几何面和材质法线都要朝向太阳，材质法线还要朝向观察者。视线与光线相抵、无法确定半程向量时不产生高光。只在写入半精度 HDR 目标时限制可表示的最大值，不把高光截到显示白色。
- **太阳级联阴影**：四级级联，按纹素对齐减少移动抖动，只在跨过对齐边界或太阳/几何变化时更新。参数见 [shadow.rs](../../src/render/shadow.rs)。
- **大气透视**：由天气与观察距离决定（不读取相机或地形高度），可见边缘再叠加裁剪淡出。方块、远景瓦片与植被共用同一公式。`MC_AERIAL_PERSPECTIVE=off` 可关闭。
- **后处理与接触遮蔽**：场景先画入 HDR 缓冲，按太阳高度调整曝光并做 AgX 风格色调映射与泛光。泛光降采样先用双线性采样覆盖源区域的四个象限，再提取亮度并模糊，避免细小高光在采样点之间漏掉。非调试路径的增强后处理读取深度重建位置，压暗凹角和物体根部（`--no-post` 可跳过）。
- **局部光与透射**：见[方块与模型](blocks.md)。

## 已知限制

- 几何变化时四级阴影仍然整体失效重绘。
- 远景超出阴影范围后没有地形自遮挡近似。
- 没有环境反射探针和间接光；[体素光场](../../src/world/light.rs)仍为原型。
- 动态云影已移除。

## 验证

局部遮挡和太阳透射的逐格访问可在[独立光照工位](../tools/factory.md#体素光照工位)重放，比较原布局、分砖和局部 Morton。后两者只用于工厂，不是游戏设置，也不改变世界或存档。

有可用 GPU 或软件 Vulkan 时，`cargo test --locked render::pipeline::tests -- --ignored` 直接调用生产着色器，检查反射方向和泛光降采样的像素权重，不依赖世界或本地材质包。

```bash
MC_LIGHTING=enhanced cargo run --release -- capture --seed 42 \
  --camera -318,225,-90,-32,-12 --resolution 960x540 --time noon \
  --converge-frame --wait 45 --output captures/lit-noon.png
```

按同一机位依次拍 `noon`、`sunset`、`night`，并用 `MC_LIGHTING=classic` 与 `--no-post` 分别核对轮廓和曝光。不要同时换材质、调曝光和改光照。

## 候选方向

- 阴影级联边界与偏移优化、GTAO 与现有 AO 的取舍。
- 基于多层地形摘要的远山阴影/遮挡近似。
- 谷雾与体积散射。
- 跨区块天空光/方块光传播与间接光。
- 与天气联动的立体云层。

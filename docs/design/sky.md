# 天空与云层

**现行设计** · [文档导航](../README.md) · 相关：[自然基底](nature.md) · [光影](lighting.md) · [远期方向](../status/roadmap.md)

当前运行时只在增强光照下于天空盒内绘制二维远云。经典光照绘制方形日月，浓雾完全覆盖天空时直接返回雾色。

## 代码入口

| 要做的事 | 从这里开始 |
| --- | --- |
| 时间、天气采样与太阳阶段参数 | [src/render/sky.rs](../../src/render/sky.rs)、[src/render/clock.rs](../../src/render/clock.rs)、[日照色板](../../crates/lighting-core/src/daylight.rs) |
| 分层云潜势与覆盖率（纯计算） | [crates/nature-core/src/dynamic.rs](../../crates/nature-core/src/dynamic.rs) |
| 帧参数 `weather` 打包 | [src/render/frame.rs](../../src/render/frame.rs)、[src/render/uniforms.rs](../../src/render/uniforms.rs) |
| 天空合成顺序 | [shaders/sky.wgsl](../../shaders/sky.wgsl) |
| 远云轮廓与受光 | [shaders/cloud.wgsl](../../shaders/cloud.wgsl) |
| 管线与 GPU 计时切分 | [src/render/pipeline.rs](../../src/render/pipeline.rs)、[src/render/timing.rs](../../src/render/timing.rs) |

## 数据流

1. [sky.rs](../../src/render/sky.rs) 调用 `nature_core::dynamic`，从累计时间、下垫面和天气预设得到降水、阴天程度、谷雾和分层云潜势。实时视觉时间按分钟步进，固定截图用指定时刻。
2. [frame.rs](../../src/render/frame.rs) 把结果打包到 `weather`（`x/y/z` 为谷雾、地平线淡出、阴天程度，`w` 为云量 `0..1`）。隐藏云时只清零 `w`，阴天对直射光的衰减保留。
3. `sky.wgsl` 的 `fs_sky` 在深度等于远平面时按顺序计算：日月星空 → `cloud.wgsl::skybox_far_clouds` → 雾色。输出为线性 HDR 颜色，曝光与色调映射交给后处理。

## 必须保持的约定

- 跨方位接缝连续，像素导数在提前返回前计算；`skybox_far_clouds` 在无云或未命中时原样返回背景色。
- 修改全局 uniform 时同步 [uniforms.rs](../../src/render/uniforms.rs) 与 [lighting.wgsl](../../shaders/lighting.wgsl)。
- 保留只隐藏云层的对照（`MC_CLOUD_DEBUG=none`），不要用 `MC_ATMOSPHERE=off` 代替（那会同时改天气）。

## 太阳高度角阶段

阶段之间用 smoothstep 过渡，直射光和阴影在日落前后淡出。[阶段分类](../../src/render/sky.rs)与[日照配色](../../crates/lighting-core/src/daylight.rs)分别维护：白昼（> +6°）、黄金时刻（+6°..0°）、民用曙暮光（0°..−6°）、蓝调时刻（−6°..−12°）、天文曙暮光（−12°..−18°）、夜晚（< −18°）。

## 已知限制

- 全景云只接收单一方向和角尺度云量，无法表现云底海拔、穿云、视差或地面云影。
- 晴天预设仍允许少量云；地形遮挡或高仰角都可能让画面看不到云。

## 验证

```bash
MC_LIGHTING=enhanced MC_ATMOSPHERE=overcast MC_CLOUD_DEBUG=off \
  cargo run --locked -- capture --map grass-parallax --seed 42 --time noon \
  --camera 0,140,0,0,4 --resolution 640x360 --wait 0.3 --output captures/cloud-off.png
# 改 MC_CLOUD_DEBUG=none 再拍一张对照
cargo test --locked -p minecraft render::frame:: -- --ignored --test-threads=1
```

历史云系方案见 [docs/history/clouds/](../history/clouds/cloud-rework-progress.md)。

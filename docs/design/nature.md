# 自然基底与动态环境（`nature-core`）

**现行设计** · [文档导航](../README.md) · 相关：[架构](../architecture.md) · [地形](terrain.md) · [天空与云](sky.md) · [观测台](../tools/factory.md)

`nature-core` 是纯计算的底层自然场库：只依赖纯计算 crate，不碰体素、文件、环境变量、窗口或 GPU。上游是世界种子与参数，下游是 `terrain`（消费静态基底生成地貌）、渲染层（消费动态环境驱动天空与云雾）和 `nature`（直接观测与试调）。

## 代码入口

| 要做的事 | 从这里开始 |
| --- | --- |
| 静态气候、构造、雨影、群系权重 | [crates/nature-core/src/foundation.rs](../../crates/nature-core/src/foundation.rs) |
| 动态锋面、气温、雾、三层云潜势 | [crates/nature-core/src/dynamic.rs](../../crates/nature-core/src/dynamic.rs) |
| 有界观测域与试调差值 `Δ` | [crates/nature-core/src/domain.rs](../../crates/nature-core/src/domain.rs) |
| 基础噪声原语 | [crates/nature-core/src/noise.rs](../../crates/nature-core/src/noise.rs) |

## 核心协议

- **静态基底（`foundation`）**：纯函数 `(seed, FoundationParams, x, z) -> FoundationSample`。计算构造扭曲、大陆与褶皱隆起、纬度带、盛行风与雨影、海洋水汽、基底均温、长期降水、有效土壤湿度、岩性/火山省及九类群系连续权重，并保留完整中间量供 `FoundationChannel` 单通道观测。
- **动态环境（`dynamic`）**：以 `EnvironmentSite` 为输入，结合 `DynamicParams`、`DynamicOverride`、累计时间（昼夜 + 季节相位）与天气模式，输出 `DynamicSample`：移动锋面、实时气温/湿度/静风度、降水率、辐射雾与饱和雾，以及分别保留的低层层云、中层积云、高层卷云潜势。渲染层只做光学映射，不重算气象规则。
- **观测域（`domain`）**：`BoundedDomain`、`FieldGrid`、`NatureModel` 用于在窗口和时间切片上批量采样、提取剖面和计算参数差值 `Δ`。

## 必须保持的约定

- 相同参数和坐标永远返回相同结果，不读取全局状态或环境变量。
- 天气与云类问题先在 [自然场程序](../tools/factory.md#自然与环境工位) 里核查未坍缩的连续场，再排查下游地形或着色器。

## 验证

```bash
cargo test --locked -p nature-core
cargo test --locked --workspace
```

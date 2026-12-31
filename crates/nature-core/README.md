# 自然基底与动态环境（`nature-core`）

**现行设计** · [自然场的使用方](../../docs/design/nature.md) · [观测与试调](../../factory/nature/README.md) · [地形生成](../terrain/README.md)

`nature-core` 是纯计算的底层自然场库：只依赖纯计算 crate，不碰体素、文件、环境变量、窗口或 GPU。上游是世界种子与参数，下游是 `terrain`（消费静态基底生成地貌）、渲染层（消费动态环境驱动天空与云雾）和 `nature`（直接观测与试调）。

## 代码入口

| 要做的事 | 从这里开始 |
| --- | --- |
| 静态气候、构造、雨影、群系权重 | [foundation.rs](src/foundation.rs) |
| 动态锋面、气温、雾、三层云潜势 | [dynamic.rs](src/dynamic.rs) |
| 有界观测域与试调差值 `Δ` | [domain.rs](src/domain.rs) |
| 基础噪声原语 | [noise.rs](src/noise.rs) |

## 核心协议

- **静态基底（`foundation`）**：纯函数 `(seed, FoundationParams, x, z) -> FoundationSample`。计算构造扭曲、大陆与褶皱隆起、纬度带、盛行风与雨影、海洋水汽、基底均温、长期降水、有效土壤湿度、岩性/火山省及九类群系连续权重，并保留完整中间量供 `FoundationChannel` 单通道观测。
- **动态环境（`dynamic`）**：以 `EnvironmentSite` 为输入，结合 `DynamicParams`、`DynamicOverride`、累计时间（昼夜 + 季节相位）与天气模式，输出 `DynamicSample`：移动锋面、实时气温/湿度/静风度、降水率、辐射雾与饱和雾，以及分别保留的低层层云、中层积云、高层卷云潜势。渲染层只做光学映射，不重算气象规则。
- **观测域（`domain`）**：`BoundedDomain`、`FieldGrid`、`NatureModel` 用于在窗口和时间切片上批量采样、提取剖面和计算参数差值 `Δ`。

## 群系权重

[静态采样](src/foundation.rs)将同一位置的环境信息分给九类群系。以下顺序影响哪些类型会相互挤占空间。

1. 在扭曲坐标上采样火山省场。用 `volcanic_ramp` 映射火山权重，再从剩余部分按构造隆起分出高寒地带。
2. 根据土壤湿度将余量分到干旱、半干旱与湿润区域。土壤湿度受水汽输送、降水、雨影、温度和局部起伏影响。
3. 干旱区按丘陵条件分出恶地和荒漠。半干旱区按石灰岩与湿度分出喀斯特和干草原。湿润区先分出沼泽，再由湿度分出森林，余量为平原。
4. `BiomeWeights::dominant` 取局部最大权重，同值按固定顺序裁决。强制群系时走单独分支，所选群系权重为一。

`volcanic_province`、各群系权重和 `dominant_biome` 都能在[自然工位](../../factory/nature/README.md)观测。权重描述局部混合，世界面积占比由采样统计得到。下游的[火山锥分布问题](../terrain/docs/distribution.md)还涉及地形模块的候选格与形状。

## 必须保持的约定

- 相同参数和坐标永远返回相同结果，不读取全局状态或环境变量。
- 天气与云类问题先在 [自然场程序](../../factory/nature/README.md) 里核查未坍缩的连续场，再排查下游地形或着色器。

## 验证

```bash
cargo test --locked -p nature-core
cargo test --locked --workspace
```

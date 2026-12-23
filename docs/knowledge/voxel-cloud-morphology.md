# 离散积云与体素方块云形态生成

**资料收集** · [资料收集库](README.md) · [外部知识入口](../references.md)

## 问题边界

- **要回答的问题**：在有限三维体素网格内生成风格化方块云原型时，外部成熟算法如何打破对称居中金字塔模板，构造平凝结底面、非对称多核云脊、菜花状隆起悬挑与积雨云砧顶，同时消除单格毛刺与窄茎蘑菇桩。
- **明确排除的范围**：不包含远景水平分布场、多视角图集渲染、画家算法叠绘、光线步进照明与动态天气演化。
- **关联模块或实验**：`labs/space-lab/src/experiments/block_cloud/voxel.rs`；实验说明见 [block-cloud](../labs/block-cloud.md)。

---

## 收集条目

### Bouthors & Neyret 2004 · Modeling Clouds Shape（层级热泡球簇与平底截断）

- **来源与许可**：Eurographics 2004 Short Papers（INRIA / HAL `inria-00537472`），<https://hal.science/inria-00537472>；仅提炼公开几何建模规则。
- **原始前提与约束**：针对积云（Cumulus）菜花状分形轮廓的过程化隐式场建模，避免均匀噪声切球带来的圆饼或单峰穹顶感。
- **核心数据与机制**：
  - **平底凝结面（LCL）**：积云底部由上升湿空气达到抬升凝结高度决定，基础热泡沿水平骨架排布并被 $y = 0$ 凝结平面截平。
  - **递归子热泡（Blob Hierarchy）**：子球在母球上半球表面萌发（极角偏向顶面与下风侧，方位角按黄金角加随机扰动散开），半径衰减比 $r_{\text{child}} / r_{\text{parent}} \in [0.5, 0.8]$，中心间距使子球向外鼓出约半个子半径，经平滑隐式并集（smooth union）融合成多峰菜花状云冠。
- **对本项目的映射与状态**：`试验台验证中`
  在 `voxel.rs` 中将基础骨架拆为新月弧、L 形折钩、曲折云脊、双核鞍谷与主团伴生碎云五类非居中拓扑，再用超椭球平滑并集与黄金角上风/下风子热泡递归生成多峰主塔与侧翼肩块。

### Webanck et al. 2018 · Procedural Cloudscapes & Schneider 2017/2022 · Nubis（隐式包络减三维 Worley 胞状侵蚀）

- **来源与许可**：Webanck, Cortial, Guérin, Galin, *Computer Graphics Forum* (Eurographics 2018)；Schneider, SIGGRAPH 2017/2022 *Nubis* 课件；仅提炼公开密度合成公式。
- **原始前提与约束**：过程化对流层多云类三维密度场构造。
- **核心数据与机制**：
  - 形状算子 $s(\mathbf{p}) = \max\big(\phi(\mathbf{p}) - \delta(\mathbf{p}),\, 0\big)$，其中 $\phi(\mathbf{p})$ 为低频宏观控制原语包络，$\delta(\mathbf{p})$ 为多八度三维欧氏 Worley（Cellular `F1`）距离场。
  - `F1` 在胞心处为 `0`（保留圆润鼓包核心），在胞界脊线处趋近 `1`（向内雕刻出深邃的菜花状裂谷与凹湾）；侵蚀权重随高度上升与外壳暴露度递增，保护致密核心与平坦云底不被掏空。
- **对本项目的映射与状态**：`试验台验证中`
  在 `24 × 12 × 18` 各向异性粗体素网格上对超椭球热泡包络执行两八度三维欧氏 Worley `F1` 外壳侵蚀，并结合负空间干空气切口雕出层积云裂隙与积云内湾。

### Dobashi et al. 2000 · 元胞自动机相变整块化与锚定悬臂支撑

- **来源与许可**：SIGGRAPH 2000 *A Simple, Efficient Method for Realistic Animation of Clouds*；仅提炼三维体素邻域相变与消散思想。
- **原始前提与约束**：三维布尔体素网格上的 `hum`（水汽）、`act`（凝结激活）、`cld`（云体）邻域转移与边缘消散 `p_ext`。
- **核心数据与机制**：
  - 连续隐式场直接阈值体素化会在方块边缘留下单格梳齿毛刺与斜角针孔；借助三维 Moore（26 邻域）与水平四邻域的凝结闭合（凹角与高水汽口袋转实）加孤立单格刺消散，可将噪声等值面结晶为横平竖直的粗方块阶梯。
  - **锚定悬臂支撑（Anchored Cantilever Support）**：完全禁止悬挑（要求每格正下方必有方块）会把所有云削成呆板金字塔；完全放开则会产生细茎蘑菇桩。限制承重主干水平邻域 $\ge 2$，并允许从承重主干横向悬挑 $1$ 格（中低层积云鼓包底切）至 $2$ 格（高层顺风积雨云砧顶 `incus`）且悬挑块自身水平邻域 $\ge 2$，即可兼顾真实积云悬挑剪影与稳固的方块体量。
- **对本项目的映射与状态**：`试验台验证中`
  已落地于 `voxel.rs` 的 `run_cellular_block_regularization` 与 `enforce_anchored_cantilever_support`。

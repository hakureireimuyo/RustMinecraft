# space-lab

以最终结果为导向的表现算法试验台。每个实验从一个明确、狭窄的假设开始，只保留验证该假设所需的变量，用最短路径看到结果，再把结论带回游戏里思考如何实现。

这里不是游戏的缩微版，也不是生产地形预览器。它不读取游戏世界、时间、天气、群系、设置、材质包或存档，不从 `minecraft` 或 `mc-terrain` 导入任何代码。

## 边界

```text
minecraft 游戏运行时 ──▶ crates/mc-terrain（生产地形基础）

labs/space-lab
  ├─▶ wgpu / winit         设备、窗口、管线
  ├─▶ glam                 相机数学
  ├─▶ bytemuck / image     上传与参考图
  └─▶ 本目录内各实验自己的算法、着色器和参数
```

- 仓库内路径依赖：**无**。`tests/boundaries.rs` 读取 Cargo 元数据，禁止 lab 重新依赖仓库内任何 crate，也禁止游戏依赖 lab。
- 公共代码只提供 GPU 设备、窗口事件循环、环绕相机、离屏 PNG 读回和空间注册；它不知道群系、天气、方块或生产地形。
- 每个实验拥有自己的配置解析、算法、网格/数据和 WGSL。实验之间不互相引用；删除一个实验只需移除它的目录和注册表条目。

## 快速使用

```powershell
# 列出当前实验
cargo run -p space-lab --locked -- list

# 固定参数捕获；默认写入 captures/lab/<experiment>.png
cargo run -p space-lab --locked -- capture skybox
cargo run -p space-lab --locked -- capture terrain

# 独立交互窗口
cargo run -p space-lab --locked -- view skybox
cargo run -p space-lab --locked -- view terrain
```

公共选项只有运行环境相关的三项：

| 选项 | 默认 | 作用 |
| --- | --- | --- |
| `--width <px>` | `1280` | PNG 或初始窗口宽度，范围 1..=8192 |
| `--height <px>` | `720` | PNG 或初始窗口高度，范围 1..=8192；不是地形高度 |
| `--output <png>` | `captures/lab/<experiment>.png` | 仅 `capture`，指定参考图路径 |

`view` 控制：左键拖动环绕，滚轮缩放，`R` 恢复初始相机，`Esc` 退出。

## 实验一：`terrain` 有种子高度场假设

这个实验只回答一个问题：**把平滑多频噪声与脊线多频噪声混合，能否稳定、快速地产生有结构的山脊高度场？**

固定前提：

- 结果是单值二维高度场，默认跨度 256、表面起伏幅度 120；不生成洞穴、悬空、水体、方块、生物群系、气候或树木。
- 着色只用于读图：固定一个来自左上方的方向光、固定环境填充、固定天空色雾，以及只看高度和坡度的诊断色带。没有游戏时间、天气、纹理或 PBR。
- 每格高度是 `(x, z)` 的纯函数；细节来自实验目录内的私有梯度噪声与确定性种子置换表，不调用生产地形库。
- 网格是连续的 `(cells+1)²` 顶点高度面，法线由相邻采样中心差分求得，默认 16641 顶点、32768 三角形。

默认捕获：

```powershell
cargo run -p space-lab --locked -- capture terrain `
  --width 640 --height 360 --seed 42 --cells 128 `
  --frequency 2.2 --octaves 5 --ridge 0.65 --warp 0.25 `
  --output captures/lab/terrain.png
```

| 选项 | 默认 | 范围 | 控制的假设 |
| --- | --- | --- | --- |
| `--seed <u32>` | `42` | u32 | 置换表与整体地貌相位 |
| `--cells <n>` | `128` | 16..=512 | 每边采样单元数；只改变分辨率，不改变理想高度函数 |
| `--extent <f32>` | `256` | 32..=4096 | 世界跨度；会改变归一化后的采样范围 |
| `--relief <f32>` | `120` | 1..=2048 | 高度场最大起伏幅度；另加固定 4.0 基底 |
| `--frequency <f32>` | `2.2` | 0.1..=32 | 单位跨度内的基础噪声周期数 |
| `--octaves <n>` | `5` | 1..=8 | 频率倍乘次数 |
| `--persistence <f32>` | `0.5` | 0..=1 | 每层振幅衰减 |
| `--lacunarity <f32>` | `2.0` | 1..=4 | 每层频率倍乘 |
| `--ridge <f32>` | `0.65` | 0..=1 | `0` 为纯平滑 fBM，`1` 为纯加权脊线噪声 |
| `--warp <f32>` | `0.25` | 0..=2 | 用低维噪声弯曲采样域，打破规则走向 |
| `--yaw / --pitch / --distance / --fov / --target` | 实验默认 | 同相机约束 | 只改变观察机位 |

可直接做单变量对照；两条命令只改变 `ridge` 和 `warp`：

```powershell
cargo run -p space-lab --locked -- capture terrain --seed 42 --output captures/lab/terrain-ridged.png
cargo run -p space-lab --locked -- capture terrain --seed 42 --ridge 0 --warp 0 --output captures/lab/terrain-smooth.png
```

捕获结束会打印所有实际输入、实际高度范围/均值、顶点与三角形数、采样耗时和建网耗时。`terrain` 会拒绝 `--time`、`--biome` 等不属于该假设的选项，防止实验悄悄混入第二套机制。

当前算法位于 [`src/experiments/terrain/field.rs`](src/experiments/terrain/field.rs)，GPU 呈现位于同目录 `mod.rs` 和相邻 `terrain.wgsl`。

## 实验二：`skybox` 程序化天空穹顶

这个实验独立验证方向映射、太阳光晕、昼夜配色、地平线过渡和星空；不读取游戏天空、云、天气或材质。

```powershell
cargo run -p space-lab --locked -- capture skybox --time 30600 --yaw 58 --pitch -20
cargo run -p space-lab --locked -- capture skybox --time 64800 --yaw 58 --pitch -12 --output captures/lab/skybox-night.png
```

`--time` 是一天内秒数：`0` 日出、`21600` 正午、`43200` 日落、`64800` 午夜；这是此实验自己的简化太阳模型。还支持 `--yaw`、`--pitch`、`--distance`、`--fov`、`--target`。它不接受地形参数。

## 添加下一个实验

适合直接新建一个实验的问题包括：某种脊线/侵蚀/阶梯化地形算法、某套天空盒方向映射、云层 LOD 生成与合并策略、局部光柱或海面等单一环境效果。

1. 在 `src/experiments/<名字>/` 新建目录，写清一句可证伪的假设和固定前提。
2. 在自己的模块里定义 `Config` 和严格校验的选项；不要往公共 `CommonOptions` 加领域字段。
3. 纯算法先返回 CPU 数据并配确定性和边界测试；需要看图时再在自己的 `mod.rs` 和 WGSL 中上传、着色。
4. 在 `experiments/mod.rs` 注册一个 `ExperimentConfig` 分支，并在 `SpaceKind` 增加名字。其他实验无需改动。
5. 用固定参数捕获参考图，由开发者判断效果并决定下一轮只改哪个变量。

实验成功后，把获得的认识或经过改写的实现带回游戏。游戏不得依赖 lab；如果某个能力确实成为游戏与实验共同需要的生产基础，应像 `mc-terrain` 一样独立成无平台依赖的基础 crate，而不是让实验台承担运行时职责。

## 验证

```powershell
cargo test --locked -p space-lab
cargo fmt -p space-lab -- --check
```

含 CLI/实验选项隔离、相机、独立高度场的确定性/种子差异/有效变量/网格边界，以及“lab 无仓库内依赖、游戏不依赖 lab”的自动检查。

# terrain · 有种子的高度场

[试验台命令](../README.md#命令) · [试验方法与记录模板](../../../docs/tools/space-lab.md#做一次有结论的实验) · [观察与游戏复核](../../../docs/tools/space-lab/terrain.md)

这个实验只回答一个问题：**把平滑多频噪声与脊线多频噪声混合，能否稳定、快速地产生有结构的山脊高度场？**

## 固定前提

- 结果是单值二维高度场，默认跨度 256、表面起伏幅度 120；不生成洞穴、悬空、水体、方块、生物群系、气候或树木。
- 着色只用于读图：固定一个来自左上方的方向光、固定环境填充、固定天空色雾，以及只看高度和坡度的诊断色带。没有游戏时间、天气、纹理或 PBR。
- 每格高度是 `(x, z)` 的纯函数；细节来自实验目录内的私有梯度噪声与确定性种子置换表，不调用生产地形库。
- 网格是连续的 `(cells+1)²` 顶点高度面，法线由相邻采样中心差分求得，默认 16641 顶点、32768 三角形。

## 复现默认参数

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
| `--extent <f32>` | `256` | 32..=4096 | 世界跨度。固定格数与频率时水平拉伸地形，归一化采样范围相同 |
| `--relief <f32>` | `120` | 1..=2048 | 高度场最大起伏幅度；另加固定 4.0 基底 |
| `--frequency <f32>` | `2.2` | 0.1..=32 | 单位跨度内的基础噪声周期数 |
| `--octaves <n>` | `5` | 1..=8 | 频率倍乘次数 |
| `--persistence <f32>` | `0.5` | 0..=1 | 每层振幅衰减 |
| `--lacunarity <f32>` | `2.0` | 1..=4 | 每层频率倍乘 |
| `--ridge <f32>` | `0.65` | 0..=1 | `0` 为纯平滑 fBM，`1` 为纯加权脊线噪声 |
| `--warp <f32>` | `0.25` | 0..=2 | 用低维噪声弯曲采样域，打破规则走向 |
| `--yaw / --pitch / --distance / --fov / --target` | 实验默认 | 同相机约束 | 只改变观察机位 |

## 对照脊线权重

[采样与建网](../src/experiments/terrain/field.rs) 先把世界坐标按跨度归一化，再用域扭曲扰动采样点，混合平滑与脊线分量，最后做非线性高度映射。[相机和绘制](../src/experiments/terrain/mod.rs) 使用[诊断着色器](../src/experiments/terrain/terrain.wgsl)。平均高度和高度范围只描述分布，无法单独判断山脊是否连贯。

默认目标为 `(0, 平均高度 × 0.45, 0)`，距离为跨度 × 1.08，yaw 32°、pitch 30°、垂直视场角 55°。平均高度会随算法改变。对照时显式固定目标和距离，避免机位、雾起点跟着变化。

```powershell
$terrainArgs = @('--seed','42','--cells','128','--warp','0.25','--target','0,26,0','--distance','276.48','--yaw','32','--pitch','30','--fov','55','--width','640','--height','360')
cargo run --locked -p space-lab -- capture terrain @terrainArgs --ridge 0.65 --output captures/lab/ridge-065.png
cargo run --locked -p space-lab -- capture terrain @terrainArgs --ridge 0 --output captures/lab/ridge-000.png
```

研究扭曲时固定 ridge 再改变 warp。滚轮改变相机距离。当前投影远平面为 5000，允许输入更大的相机距离，拉远后可能只剩背景。相机距离过小也可能进入地表。

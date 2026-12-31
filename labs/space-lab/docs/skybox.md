# skybox · 方向与昼夜

[试验台命令](../README.md#命令) · [试验方法与记录模板](../../../docs/tools/space-lab.md#做一次有结论的实验) · [观察与游戏复核](../../../docs/tools/space-lab/skybox.md)

研究固定观察方向下，太阳轨迹能否连续驱动天空、地平线和星空的变化。先核对太阳方向与地平线位置，再判断亮度和配色。视野中没有太阳时，先确认朝向和视场角是否覆盖太阳。

[配置与时钟](../src/experiments/skybox/mod.rs) 把相机方向基向量、视场角、宽高比和实验时刻传给[天空着色器](../src/experiments/skybox/skybox.wgsl)。每个像素重建一条方向射线，按太阳高度混合昼夜和曙暮色，再叠加光晕、日盘与星点。地平线以下是诊断背景。大气、天气、云层和游戏后处理都省略了。

## 固定机位比较时刻

```powershell
cargo run --locked -p space-lab -- capture skybox --time 30600 --yaw 58 --pitch -20 --fov 65 --output captures/lab/sky-day.png
cargo run --locked -p space-lab -- capture skybox --time 64800 --yaw 58 --pitch -20 --fov 65 --output captures/lab/sky-night.png
```

- `--time` 以秒为单位，默认 30600。0 为日出、21600 为正午、43200 为日落、64800 为午夜，按 86400 秒循环。日出指向正 X 一侧，日落指向负 X 一侧。
- `capture` 固定输入时刻。`view` 从输入时刻起每秒推进 180 个实验秒，完整周期为 8 分钟。`R` 只复位相机。比较固定时刻时使用离屏图。
- 默认 yaw 58°、pitch −20°、垂直视场角 65°、目标原点、距离 8。着色器只读取方向，平移目标或改变距离通常看不到变化。滚轮改变视场角，交互范围为 10° 至 110°。

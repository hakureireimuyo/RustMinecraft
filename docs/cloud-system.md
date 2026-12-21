# 游戏天空与云层

2026-12-21 的运行时基线只在增强天空中合成二维远云。经典模式绘制独立的方形日月，浓雾完全覆盖天空时直接返回雾色。调试前先确认光照模式、天气、机位和时间。晴天预设仍允许少量云，遮住天空的地形和过高的仰角都可能使画面中看不到云。

## 改动入口

| 要改变的行为 | 入口与约束 |
| --- | --- |
| 时间或天气采样 | [天空和天气](../src/render/sky.rs) 从累计时间、环境和天气预设得到降水、阴天程度、谷雾及云量。实时视觉时间按分钟步进，固定截图使用指定时刻 |
| 天气对云量的影响 | [覆盖率](../src/render/sky/cloud.rs) 是纯计算。自动天气取低、中、高三种贡献的最大值，高层乘 0.82。三种贡献共同驱动一个全景 |
| CPU 与 GPU 的数据约定 | [帧参数](../src/render/frame.rs) 把云量放入 `weather.w`，范围 0 至 1。`x/y/z` 依次为谷雾、地平线淡出、阴天程度。隐藏云时只清零 w，阴天对直射光的衰减仍生效 |
| 天空合成顺序 | [sky.wgsl](../shaders/sky.wgsl) 的 `fs_sky` 重建世界方向，先算日月星空，再调用 `skybox_far_clouds`，最后应用雾色。深度等于远平面时才写色，透明水面随后绘制 |
| 云团位置、轮廓与受光 | [cloud.wgsl](../shaders/cloud.wgsl) 负责方向采样和线性颜色合成。天空通过一个函数传入背景色、单位视线与覆盖率 |
| GPU 资源与性能 | [create_sky_pipeline](../src/render/pipeline.rs) 将公共光照、云、天空独立编译，管线只绑定全局 uniform。天空与不透明物体共用主渲染 pass，在天空绘制前[切分 GPU 时间戳](../src/render/timing.rs) |

## 扩展时需要保留的约定

1. **形态。** `sample_cloud_surface` 根据周期方位角、仰角和像素角宽计算云团包络、相对高度、云泡与细节。方位角按整圈归一化，仰角使用弧度。跨越方位接缝需连续，云底允许负仰角。像素导数在逐像素提前返回之前计算。
2. **受光。** `cloud_illumination` 把观察方向和太阳放在同一风移坐标系。宏观坡度还会沿受光方向再采样一次环形噪声。轮廓与坡度都调用 \`cloud_cluster_wave\`，替换宏观场时在此统一频率与偏移。密度边缘保留过渡区，供亮边与暗边使用不同宽度。
3. **合成。** `skybox_far_clouds` 在云量过低或没有命中时返回原始天空。输入输出均为线性颜色，曝光与色调映射由后处理负责。保留只隐藏云层的对照，才能区分太阳、雾、云体和后处理的影响。
4. **空间能力。** 全景只有方向与角尺度，无法推导实际云底海拔、穿云深度或地面云影。未来需要视差、穿越、投影时，先明确世界空间数据的生成者、有效范围和生命周期，再按需增加绑定、渲染阶段及统计。地形级联阴影、谷雾和云层可各自验证。
5. **布局。** 修改全局数据时同步 [Rust Globals](../src/render/uniforms.rs) 与 [WGSL Globals](../shaders/lighting.wgsl)。检查增强与经典切换、植被、透明水面、深度测试和多采样。当前天空共用主场景采样数。

## 未来扩展方向：把环境成因和可见特征分开验证

跨模块的研究方法与同云量对照示例见[程序化世界的演化架构](world-generation-architecture.md)。

当前全景只接收一个云量值。若不同天气最后得到相同云量，在相同时间和方向下，形态生成器无法区分成因。太阳和阴天程度仍能改变颜色。下列分工是下一步的设计假设，尚未接入运行时。

| 独立问题 | 固定什么 | 观察什么 |
| --- | --- | --- |
| 环境怎样改变云的类型分布 | 种子、相同云量、机位与光照 | 湿冷、对流与锋面条件下，各形态所占比例是否有可辨差异 |
| 某类云有哪些稳定特征 | 分布、覆盖率与受光 | 层状云的横向连续性、积云的垂直发展、薄云的方向性 |
| 多类云怎样共存和过渡 | 候选位置与局部形态 | 遮挡、云隙、随天气连续变化时是否突然切换 |
| 怎样在粗尺度保留辨识度 | 同一世界区域、时间与候选身份 | 允许消失的细纹，必须保留的轮廓和明暗分区 |

先给每类形态定义可观察的特征，再决定环境数据需要保留哪些维度。原始温度、湿度、季节与锋面可以共同作用于分布决策。具体轮廓只消费决策结果，受光使用形态输出与太阳方向。若以后加入有实际位置的云团，跨尺度选址与可见细节的区分可参考[地貌的生成约定](../crates/mc-terrain/README.md)。当前纯角度全景仍按像素角宽过滤细节。

## 固定机位对照

以下 PowerShell 命令从仓库根目录运行，环境变量只在子进程内修改。固定地图与相机，分别捕获含云和无云的增强天空。

```powershell
cargo build --locked -p minecraft
foreach ($filter in 'off', 'none') {
    $start = [System.Diagnostics.ProcessStartInfo]::new()
    $start.FileName = (Resolve-Path 'target/debug/minecraft.exe').Path
    $start.UseShellExecute = $false
    $start.EnvironmentVariables['MC_LIGHTING'] = 'enhanced'
    $start.EnvironmentVariables['MC_ATMOSPHERE'] = 'overcast'
    $start.EnvironmentVariables['MC_CLOUD_DEBUG'] = $filter
    $start.Arguments = "capture --map grass-parallax --seed 42 --time noon --camera 0,140,0,0,4 --resolution 640x360 --wait 0.3 --output captures/cloud-$filter.png"
    $process = [System.Diagnostics.Process]::Start($start)
    $process.WaitForExit()
    if ($process.ExitCode -ne 0) { throw "capture failed ($filter)" }
}
```

`off` 表示关闭过滤，`none` 表示隐藏全部云。旧的 `backdrop/far/all` 仍显示远云，`clusters/near/shadow/shadows` 仍隐藏远云。切换到 `MC_ATMOSPHERE=off` 会同时改变天气，无法用于单独判断云的贡献。

形态调整还要对比正午、低太阳、逆光、背光和跨方位接缝。必要时加 `--no-post` 核对线性光照到输出之间的差异。用相同设备、尺寸和场景重复测试，`gpu_sky_ms` 包含整片天空及该 pass 的收尾成本，不能直接当作云层单独耗时。设备缺少时间戳支持或尚无有效样本时会显示负值。

```powershell
cargo test --locked -p minecraft
cargo test --locked -p minecraft render::frame:: -- --ignored --test-threads=1
```

第二条需要 GPU。它额外覆盖增强与经典切换、隐藏和恢复远云以及冻结相机快照。

## 历史方案

提交 `407754b` 已关闭近景 LOD，`adbffc1` 调整了全景的垂直结构。清理前的版本 `cddbf00` 保留 CPU 云团、实例 LOD、云影缓存和诊断的完整源码。旧链路常量关闭后仍占用初始化资源并输出零值统计，现已移除。历史方案见[远云调整记录](cloud-rework-progress.md)、[方块云尝试](cloud-adjustments.md)和[长期设计](stylized-cloud-engine.md)。

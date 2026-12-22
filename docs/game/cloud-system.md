# 游戏天空与云层

**局部设计** · [文档导航](../README.md)

2026-12-21 的运行时基线只在增强天空中合成二维远云。经典模式绘制独立的方形日月，浓雾完全覆盖天空时直接返回雾色。调试前先确认光照模式、天气、机位和时间。晴天预设仍允许少量云，遮住天空的地形和过高的仰角都可能使画面中看不到云。

## 改动入口

| 要改变的行为 | 入口与约束 |
| --- | --- |
| 时间或天气采样 | [天空光学映射](../../src/render/sky.rs) 调用底层[动态环境系统](../../crates/mc-nature/src/dynamic.rs)，从累计时间、下垫面与天气预设得到降水、阴天程度、谷雾及分层云潜势。实时视觉时间按分钟步进，固定截图使用指定时刻 |
| 天气对云量的影响 | [分层云潜势与覆盖率](../../crates/mc-nature/src/dynamic.rs) 是纯计算：分别保留低层层云、中层对流积云和高层锋前卷云潜势，全景覆盖率取三者最大贡献（高层乘 0.82） |
| CPU 与 GPU 的数据约定 | [帧参数](../../src/render/frame.rs) 把云量放入 `weather.w`，范围 0 至 1。`x/y/z` 依次为谷雾、地平线淡出、阴天程度。隐藏云时只清零 w，阴天对直射光的衰减仍生效 |
| 天空合成顺序 | [sky.wgsl](../../shaders/sky.wgsl) 的 `fs_sky` 重建世界方向，先算日月星空，再调用 `skybox_far_clouds`，最后应用雾色。深度等于远平面时才写色，透明水面随后绘制 |
| 云团位置、轮廓与受光 | [cloud.wgsl](../../shaders/cloud.wgsl) 负责方向采样和线性颜色合成。天空通过一个函数传入背景色、单位视线与覆盖率 |
| GPU 资源与性能 | [create_sky_pipeline](../../src/render/pipeline.rs) 将公共光照、云、天空独立编译，管线只绑定全局 uniform。天空与不透明物体共用主渲染 pass，在天空绘制前[切分 GPU 时间戳](../../src/render/timing.rs) |

## 扩展时需要保留的约定

1. **形态。** `sample_cloud_surface` 根据周期方位角、仰角和像素角宽计算云团包络、相对高度、云泡与细节。方位角按整圈归一化，仰角使用弧度。跨越方位接缝需连续，云底允许负仰角。像素导数在逐像素提前返回之前计算。
2. **受光。** `cloud_illumination` 把观察方向和太阳放在同一风移坐标系。宏观坡度还会沿受光方向再采样一次环形噪声。轮廓与坡度都调用 \`cloud_cluster_wave\`，替换宏观场时在此统一频率与偏移。密度边缘保留过渡区，供亮边与暗边使用不同宽度。
3. **合成。** `skybox_far_clouds` 在云量过低或没有命中时返回原始天空。输入输出均为线性颜色，曝光与色调映射由后处理负责。保留只隐藏云层的对照，才能区分太阳、雾、云体和后处理的影响。
4. **空间能力。** 全景只有方向与角尺度，无法推导实际云底海拔、穿云深度或地面云影。未来需要视差、穿越、投影时，先明确世界空间数据的生成者、有效范围和生命周期，再按需增加绑定、渲染阶段及统计。地形级联阴影、谷雾和云层可各自验证。
5. **布局。** 修改全局数据时同步 [Rust Globals](../../src/render/uniforms.rs) 与 [WGSL Globals](../../shaders/lighting.wgsl)。检查增强与经典切换、植被、透明水面、深度测试和多采样。当前天空共用主场景采样数。

云类分布与天气过渡的研究问题见[未来目标](future.md#天气与云系)。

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

提交 `407754b` 已关闭近景 LOD，`adbffc1` 调整了全景的垂直结构。清理前的版本 `cddbf00` 保留 CPU 云团、实例 LOD、云影缓存和诊断的完整源码。旧链路常量关闭后仍占用初始化资源并输出零值统计，现已移除。历史方案见[远云调整记录](../history/clouds/cloud-rework-progress.md)、[方块云尝试](../history/clouds/cloud-adjustments.md)和[长期设计](../history/clouds/stylized-cloud-engine.md)。

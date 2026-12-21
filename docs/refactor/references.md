# 技术参考与适用边界

**参考资料** · [文档导航](../README.md)

[路线图](../world-render-refactor.md) · [S0 基准](stages/s0-baseline.md)


下列链接用于理解算法与接口。实现时以项目 `Cargo.lock` 和实际设备能力为准，尤其要核对 wgpu 的版本和后端差异。

| 阶段 | 资料 | 在本项目中的用途 |
|---|---|---|
| S2 | [0 FPS · Meshing in a Minecraft Game](https://0fps.net/2012/06/30/meshing-in-a-minecraft-game/) | 对比外露面与贪心合并，设计网格真值测试 |
| S2 | [Binary Greedy Meshing v2](https://github.com/cgerikj/binary-greedy-meshing) | 占用掩码、批量面剔除。示例的 64 边长包含邻域，照搬时会改变有效内部尺寸，AO 需独立验证 |
| S3.5/S7 | [GPU Gems · Rendering Countless Blades of Waving Grass](https://developer.nvidia.com/gpugems/gpugems/part-i-natural-effects/chapter-7-rendering-countless-blades-waving-grass) | 花丛面片、方向变化和风摆。区域密度与稳定位置由本项目生成器提供 |
| S3.5/S7 | [GPU Gems 2 · Toward Photorealism in Virtual Botany](https://developer.nvidia.com/gpugems/gpugems2/part-i-geometric-complexity/chapter-1-toward-photorealism-virtual-botany) | 植被分层、远近代理与地面光照衔接 |
| S5 | [NVIDIA GPU Gems 2 · Geometry Clipmaps](https://developer.nvidia.com/gpugems/gpugems2/part-i-geometric-complexity/chapter-2-terrain-rendering-using-gpu-based-geometry) | 借鉴分层定密度网格、增量更新与渐变。洞穴和空岛仍由多层数据表达 |
| S5 | [Eric Lengyel · Transvoxel](https://transvoxel.org/) | 参考二倍分辨率边界的过渡单元。该算法面向等值面，轴对齐方块使用区间差和过渡面 |
| S6 | [wgpu RenderPass](https://docs.rs/wgpu/latest/wgpu/struct.RenderPass.html) · [WebGPU](https://www.w3.org/TR/webgpu/) | 查看索引间接绘制、资源使用和采样限制。运行 `cargo doc --locked -p wgpu --no-deps` 查本地版本 |
| S7 | [WGSL 规范](https://www.w3.org/TR/WGSL/) | 显式梯度、纹理采样、一致控制流和内存布局 |
| S7/S9 | [Google Filament · Physically Based Rendering](https://google.github.io/filament/main/filament.html) | 粗糙度参数化、能量守恒、直接光和 IBL |
| S8 | [Microsoft · Cascaded Shadow Maps](https://learn.microsoft.com/en-us/windows/win32/dxtecharts/cascaded-shadow-maps) | 级联划分、投影拟合、PCF 和级联混合 |
| S8 | [Sébastien Hillaire · Sky Atmosphere](https://github.com/sebh/UnrealEngineSkyAtmosphere) | 大气散射查找表、天空和大气透视的统一计算 |
| S10 | [Intel · XeGTAO](https://github.com/GameTechDev/XeGTAO) | 深度预处理、AO 估计、降噪及性能对照 |
| S10 | [Jorge Jimenez · Dynamic Temporal Antialiasing and Upsampling](https://www.activision.com/cdn/research/Dynamic_Temporal_Antialiasing_and_Upsampling_in_Call_of_Duty_v4.pdf) | 历史重投影、邻域截断和残影诊断 |

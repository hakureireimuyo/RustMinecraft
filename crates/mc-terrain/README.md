# mc-terrain

确定性地形生成基础层。它只依赖标准库，不访问文件系统、环境变量、GPU、窗口或实验区；相同种子和参数始终产生相同的列数据。

## 依赖方向

```text
minecraft 游戏（渲染、瓦片 LOD、流式加载、缓存）
  └─▶ mc-terrain（地形、群系、洞穴、水体、空岛、树木选址）

labs/space-lab（独立空间与预览）
  └─▶ mc-terrain
```

两个上层互不依赖。游戏里的 `world::terrain::tile` 只把 LOD 和渲染所需的瓦片摘要作为扩展 trait 接在共享生成器上；不把这些概念放回基础层。

## 对实验区提供的能力

- `TerrainConfig` / `Terrain`：按种子、高度和可选的强制群系创建确定性生成器。
- `generate_surface`：生成一个完整区块的逐列实心区间，包含洞穴、水体、空岛和树木。
- `generate_far_surface`：按 `ColumnStep` 采样粗列，供预览和远景直接使用。
- `relief_info` / `environment`：查询主导群系、地表高度、地表材质及局部气候。
- `SurfaceChunk` / `SolidSpan`：与 GPU 无关的列数据，可自由转换成网格、高度图或分析摘要。

## 验证

```powershell
cargo test --locked -p mc-terrain
cargo test --locked
```

第一条验证纯生成核心；第二条同时验证游戏的区块、植被、网格、流式加载和冻结地形真值。

//! Only the purely generated summary is reusable without a voxel revision.
use super::*;
use crate::world::binary::{Reader, Writer};
use flate2::{Compression, Decompress, FlushDecompress, Status, write::ZlibEncoder};
use std::io::Write;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const POINTS: usize = GRID * GRID;
const MAX_RAW: usize = 64 * 1024;

impl TileSummary {
    pub(in crate::world) fn pack_generated(&self) -> Result<Vec<u8>> {
        if !self.patches.is_empty() {
            return Err("真实网格不可写入算法缓存".into());
        }
        let mut w = Writer::new(8192);
        w.bytes(b"MGTS");
        w.u16(TILE_SUMMARY_VERSION);
        let e = self.error;
        for v in [
            self.min_height,
            self.max_height,
            self.min_solid,
            self.max_solid,
            e.max_height_delta,
            e.entrance_error,
            e.missing_solid_samples,
            e.probes,
        ] {
            w.u16(v);
        }
        for &v in &self.height_grid {
            w.u16(v);
        }
        let mut palette = Vec::new();
        for &id in self
            .layers
            .iter()
            .flat_map(|l| &l.materials)
            .chain(self.material_weights.iter().map(|p| &p.0))
        {
            if !palette.contains(&id) {
                palette.push(id);
            }
        }
        w.u8(palette.len().try_into()?);
        for &id in &palette {
            let name = block::info(id).name.as_bytes();
            w.u8(name.len().try_into()?);
            w.bytes(name);
        }
        let index = |id| palette.iter().position(|&v| v == id).unwrap() as u8;
        w.u8(self.layers.len().try_into()?);
        for layer in &self.layers {
            for &v in layer.bottom.iter().chain(&layer.top) {
                w.u16(v);
            }
            w.u16(layer.materials.len().try_into()?);
            for &id in &layer.materials {
                w.u8(index(id));
            }
        }
        w.u16(self.solid_bands.len().try_into()?);
        for band in &self.solid_bands {
            w.u16(band.start);
            w.u16(band.end);
            w.f32(band.coverage);
        }
        w.u8(self.material_weights.len().try_into()?);
        for &(id, weight) in &self.material_weights {
            w.u8(index(id));
            w.f32(weight);
        }
        w.u16(self.forest.trees.len().try_into()?);
        for tree in &self.forest.trees {
            for v in [tree.x, tree.z, tree.base, tree.top] {
                w.u16(v);
            }
        }
        w.bytes(&self.forest.coverage);
        let raw = w.finish();
        if raw.len() > MAX_RAW {
            return Err("算法摘要过大".into());
        }
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
        encoder.write_all(&raw)?;
        Ok(encoder.finish()?)
    }

    pub(in crate::world) fn unpack_generated(
        key: TileKey,
        height: usize,
        bytes: &[u8],
    ) -> Result<Self> {
        let mut decoder = Decompress::new(true);
        let mut raw = Vec::with_capacity(MAX_RAW + 1);
        let status = decoder.decompress_vec(bytes, &mut raw, FlushDecompress::Finish)?;
        if status != Status::StreamEnd
            || raw.len() > MAX_RAW
            || decoder.total_in() != bytes.len() as u64
        {
            return Err("算法摘要长度错误".into());
        }
        Self::read_generated(key, height, &raw)
    }

    fn read_generated(key: TileKey, height: usize, raw: &[u8]) -> Result<Self> {
        let mut r = Reader::new(raw);
        if r.take(4)? != b"MGTS" || r.u16()? != TILE_SUMMARY_VERSION {
            return Err("未知算法瓦片版本".into());
        }
        let (min_height, max_height, min_solid, max_solid) =
            (r.u16()?, r.u16()?, r.u16()?, r.u16()?);
        let error = TileError {
            max_height_delta: r.u16()?,
            entrance_error: r.u16()?,
            missing_solid_samples: r.u16()?,
            probes: r.u16()?,
        };
        let step = key.sample_step();
        if min_height > max_height
            || max_height as usize > height
            || min_solid > max_solid
            || max_solid != max_height
            || error.max_height_delta as usize > height
            || error.entrance_error > step as u16
            || error.missing_solid_samples > error.probes
            || error.probes as usize
                != if step > 1 {
                    3 * TILE_SAMPLE_CELLS * TILE_SAMPLE_CELLS
                } else {
                    0
                }
        {
            return Err("算法摘要高度或误差越界".into());
        }
        let grid = |r: &mut Reader<'_>| -> Result<Vec<u16>> {
            let mut values = Vec::with_capacity(POINTS);
            for _ in 0..POINTS {
                values.push(r.u16()?);
            }
            Ok(values)
        };
        let height_grid = grid(&mut r)?;
        if height_grid
            .iter()
            .any(|h| !(min_height..=max_height).contains(h))
        {
            return Err("算法高度越界".into());
        }
        let mut palette = vec![];
        for _ in 0..r.u8()? {
            let n = r.u8()? as usize;
            let id = block::id_named(std::str::from_utf8(r.take(n)?)?).ok_or("未知算法材质")?;
            if id == block::AIR || palette.contains(&id) {
                return Err("算法调色板非法".into());
            }
            palette.push(id);
        }
        let material = |i: u8| palette.get(i as usize).copied().ok_or("算法材质索引越界");
        let count = r.u8()? as usize;
        if count > MAX_GRID_LAYERS {
            return Err("算法瓦片层数越界".into());
        }
        let mut layers: Vec<TileLayerGrid> = Vec::with_capacity(count);
        for _ in 0..count {
            let bottom = grid(&mut r)?;
            let top = grid(&mut r)?;
            for i in 0..POINTS {
                if top[i] == 0 && bottom[i] == 0 {
                    continue;
                }
                if bottom[i] >= top[i]
                    || top[i] > height_grid[i]
                    || layers
                        .last()
                        .is_some_and(|prev| prev.top[i] == 0 || prev.top[i] > bottom[i])
                {
                    return Err("算法实体层越界".into());
                }
            }
            let n = r.u16()? as usize;
            if n != 1 && n != POINTS {
                return Err("算法材质数量错误".into());
            }
            let mut materials = Vec::with_capacity(n);
            for &slot in r.take(n)? {
                materials.push(material(slot)?);
            }
            layers.push(TileLayerGrid {
                bottom,
                top,
                materials,
            });
        }
        let mut solid_bands: Vec<TileSolidBand> = Vec::new();
        for _ in 0..r.u16()? {
            let (start, end, coverage) = (r.u16()?, r.u16()?, r.f32()?);
            if start < min_solid
                || start >= end
                || end > max_solid
                || !(0.0..=1.0).contains(&coverage)
                || solid_bands.last().is_some_and(|b| b.end >= start)
            {
                return Err("算法高度带非法".into());
            }
            solid_bands.push(TileSolidBand {
                start,
                end,
                coverage,
            });
        }
        let mut material_weights = vec![];
        for _ in 0..r.u8()? {
            let (id, weight) = (material(r.u8()?)?, r.f32()?);
            if !(0.0..=1.0).contains(&weight)
                || material_weights.iter().any(|&(other, _)| other == id)
            {
                return Err("算法材质权重非法".into());
            }
            material_weights.push((id, weight));
        }
        material_weights.sort_by_key(|p| p.0);
        let mut forest = forest::Forest::default();
        let trees = r.u16()?;
        if step > 8 && trees != 0 {
            return Err("粗级树冠格式错误".into());
        }
        for _ in 0..trees {
            let (x, z, base, top) = (r.u16()?, r.u16()?, r.u16()?, r.u16()?);
            if i32::from(x.max(z)) >= key.width_blocks() || base >= top || top > max_height {
                return Err("算法树冠越界".into());
            }
            forest.trees.push(forest::Canopy { x, z, base, top });
        }
        if step > 8 {
            forest.coverage = r.take(POINTS)?.to_vec();
        }
        r.finish()?;
        Ok(Self {
            key,
            forest,
            patches: vec![],
            height_grid,
            layers,
            min_height,
            max_height,
            min_solid,
            max_solid,
            solid_bands,
            material_weights,
            error,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::TerrainConfig;

    #[test]
    fn generated_tile_round_trips_all_levels() -> Result<()> {
        let terrain = Terrain::new(TerrainConfig::from_seed(42).with_height(512));
        for level in 0..=TILE_MAX_LEVEL {
            let key = TileKey::new(level, -1, 0);
            let original = terrain.tile_summary(key);
            let bytes = original.pack_generated()?;
            assert_eq!(TileSummary::unpack_generated(key, 512, &bytes)?, original);
        }
        Ok(())
    }

    #[test]
    fn generated_tile_rejects_truncation_version_bounds_and_trailing_data() -> Result<()> {
        let terrain = Terrain::new(TerrainConfig::from_seed(42).with_height(512));
        let key = TileKey::new(0, 0, 0);
        let mut bytes = terrain.tile_summary(key).pack_generated()?;
        let read = |b: &[u8]| TileSummary::unpack_generated(key, 512, b);
        for n in 0..bytes.len() {
            assert!(read(&bytes[..n]).is_err());
        }
        let mut raw = Vec::with_capacity(MAX_RAW);
        Decompress::new(true).decompress_vec(&bytes, &mut raw, FlushDecompress::Finish)?;
        bytes.push(0);
        assert!(read(&bytes).is_err());
        for i in [0, 4, 9, 23] {
            let mut bad = raw.clone();
            bad[i] = 255;
            assert!(TileSummary::read_generated(key, 512, &bad).is_err());
        }
        raw.push(0);
        assert!(TileSummary::read_generated(key, 512, &raw).is_err());
        Ok(())
    }
}

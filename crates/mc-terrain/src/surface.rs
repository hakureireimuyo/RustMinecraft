//! 逐列保存有序、不相交的实心区间。非实心草本另存派生索引。
//! 近景从这些区间填充方块，远景直接合并区间，不扫描整列体素。

use std::mem::size_of;

use crate::block::{self, BlockId};
use crate::coords::{GENERATION_PAGE_X, GENERATION_PAGE_Z};

use super::binary::{Reader, Writer};

/// 列顶覆盖层材质。覆盖厚度按材质固定，其余仍是 `base` 岩层。
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Surface {
    Bare = 0,
    Grass = 1,
    Sand = 2,
    Snow = 3,
    Ice = 4,
    Basalt = 5,
    DryGrass = 6,
    Limestone = 7,
    RedSand = 8,
    Terracotta = 9,
    Gravel = 10,
    Mud = 11,
    Clay = 12,
    Moss = 13,
    Ash = 14,
    Granite = 15,
    Sandstone = 16,
    SandySoil = 17,
    PrairieGrass = 18,
    WeatheredLimestone = 19,
    Obsidian = 20,
    SolidMagma = 21,
}

impl Surface {
    pub fn supports_grass(self) -> bool {
        matches!(self, Self::Grass | Self::DryGrass | Self::PrairieGrass)
    }

    pub fn from_u8(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Bare),
            1 => Some(Self::Grass),
            2 => Some(Self::Sand),
            3 => Some(Self::Snow),
            4 => Some(Self::Ice),
            5 => Some(Self::Basalt),
            6 => Some(Self::DryGrass),
            7 => Some(Self::Limestone),
            8 => Some(Self::RedSand),
            9 => Some(Self::Terracotta),
            10 => Some(Self::Gravel),
            11 => Some(Self::Mud),
            12 => Some(Self::Clay),
            13 => Some(Self::Moss),
            14 => Some(Self::Ash),
            15 => Some(Self::Granite),
            16 => Some(Self::Sandstone),
            17 => Some(Self::SandySoil),
            18 => Some(Self::PrairieGrass),
            19 => Some(Self::WeatheredLimestone),
            20 => Some(Self::Obsidian),
            21 => Some(Self::SolidMagma),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SolidSpan {
    pub start: u16,
    pub end: u16,
    pub base: BlockId,
    pub surface: Surface,
}

impl SolidSpan {
    pub fn material(self, y: u16) -> BlockId {
        let depth = self.end.saturating_sub(1).saturating_sub(y);
        if depth == 0 {
            return match self.surface {
                Surface::Bare => self.base,
                Surface::Grass => block::GRASS,
                Surface::Sand => block::SAND,
                Surface::Snow => block::SNOW,
                Surface::Ice => block::ICE,
                Surface::Basalt => block::BASALT,
                Surface::Obsidian => block::OBSIDIAN,
                Surface::SolidMagma => block::SOLID_MAGMA,
                Surface::DryGrass => block::DRY_GRASS,
                Surface::Limestone => block::LIMESTONE,
                Surface::RedSand => block::RED_SAND,
                Surface::Terracotta => block::TERRACOTTA,
                Surface::Gravel => block::GRAVEL,
                Surface::Mud => block::MUD,
                Surface::Clay => block::CLAY,
                Surface::Moss => block::MOSS,
                Surface::Ash => block::ASH,
                Surface::Granite => block::GRANITE,
                Surface::Sandstone => block::SANDSTONE,
                Surface::SandySoil => block::SANDY_SOIL,
                Surface::PrairieGrass => block::PRAIRIE_GRASS,
                Surface::WeatheredLimestone => block::WEATHERED_LIMESTONE,
            };
        }
        match self.surface {
            Surface::Grass | Surface::DryGrass | Surface::PrairieGrass if depth <= 4 => block::DIRT,
            Surface::SandySoil if depth <= 3 => block::SANDY_SOIL,
            Surface::Sand if depth <= 4 => block::SAND,
            Surface::Sand | Surface::Sandstone if depth <= 12 => block::SANDSTONE,
            Surface::WeatheredLimestone if depth <= 2 => block::WEATHERED_LIMESTONE,
            Surface::Limestone | Surface::WeatheredLimestone if depth <= 56 => match y % 17 {
                0..=1 | 9 => block::WEATHERED_LIMESTONE,
                _ => block::LIMESTONE,
            },
            Surface::RedSand if depth <= 2 => block::RED_SAND,
            Surface::RedSand | Surface::Terracotta if depth <= 48 => match y % 13 {
                0..=2 => block::OCHRE,
                8 => block::SANDSTONE,
                _ => block::TERRACOTTA,
            },
            Surface::Gravel if depth <= 3 => block::GRAVEL,
            Surface::Mud | Surface::Clay if depth <= 6 => block::CLAY,
            Surface::Moss if depth <= 4 => block::DIRT,
            Surface::Ash if depth <= 3 => block::BASALT,
            Surface::Granite if depth <= 16 => block::GRANITE,
            Surface::Snow if depth <= 2 => block::SNOW,
            Surface::Ice if depth <= 12 => block::ICE,
            Surface::Obsidian if depth <= 3 => block::OBSIDIAN,
            Surface::SolidMagma if depth <= 2 => block::SOLID_MAGMA,
            Surface::Basalt if depth <= 4 => block::BASALT,
            Surface::Obsidian | Surface::SolidMagma if depth <= 18 => block::BASALT,
            _ => self.base,
        }
    }

    pub fn is_bare(self) -> bool {
        self.surface == Surface::Bare
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ColumnStep {
    Exact = 1,
    Two = 2,
    Four = 4,
    Eight = 8,
}

impl ColumnStep {
    pub fn step(self) -> u8 {
        self as u8
    }

    pub fn from_step(step: u8) -> Option<Self> {
        match step {
            1 => Some(Self::Exact),
            2 => Some(Self::Two),
            4 => Some(Self::Four),
            8 => Some(Self::Eight),
            _ => None,
        }
    }

    /// 只接受 1、2、4、8，避免写出无法复现的世界文件。
    pub fn named(name: &str) -> Option<Self> {
        name.parse::<u8>().ok().and_then(Self::from_step)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlantVoxel {
    pub x: u8,
    pub z: u8,
    pub y: u16,
    pub id: BlockId,
}

#[derive(Clone)]
pub struct SurfaceChunk {
    pub step: ColumnStep,
    offsets: Vec<u32>,
    spans: Vec<SolidSpan>,
    max_y: usize,
    /// Derived from voxels. None denotes unexplored terrain, Some([]) a known empty page.
    plants: Option<std::sync::Arc<[PlantVoxel]>>,
}

impl SurfaceChunk {
    pub fn new() -> Self {
        Self::at_step(ColumnStep::Exact)
    }

    pub fn at_step(step: ColumnStep) -> Self {
        let columns = (GENERATION_PAGE_X / step as usize) * (GENERATION_PAGE_Z / step as usize);
        let mut offsets = Vec::with_capacity(columns + 1);
        offsets.push(0);
        Self {
            step,
            offsets,
            spans: Vec::with_capacity(columns),
            max_y: 0,
            plants: None,
        }
    }

    /// 按 z、x 的顺序追加列；整区块的累计区间数可能超过 65535。
    pub fn push_column(&mut self, spans: &[SolidSpan]) {
        self.spans.extend_from_slice(spans);
        self.offsets
            .push(u32::try_from(self.spans.len()).expect("区块累计实心区间数超出 u32 范围"));
        if let Some(top) = spans.last() {
            self.max_y = self.max_y.max(top.end as usize);
        }
    }

    #[inline]
    pub fn column(&self, x: usize, z: usize) -> &[SolidSpan] {
        let step = self.step as usize;
        let i = (z / step) * (GENERATION_PAGE_X / step) + x / step;
        &self.spans[self.offsets[i] as usize..self.offsets[i + 1] as usize]
    }

    /// 遍历实际的采样列（步长 > 1 时每列代表 `step × step` 个方块）。
    ///
    /// 返回 `(局部 x, 局部 z, 列宽, 该列的实心区间)`，坐标都是区块内起点。
    pub fn sampled_columns(
        &self,
    ) -> impl Iterator<Item = (usize, usize, usize, &[SolidSpan])> + '_ {
        let width = self.step as usize;
        let columns = GENERATION_PAGE_X / width;
        (0..columns).flat_map(move |z| {
            (0..columns).map(move |x| {
                let i = z * columns + x;
                let spans = &self.spans[self.offsets[i] as usize..self.offsets[i + 1] as usize];
                (x * width, z * width, width, spans)
            })
        })
    }

    pub fn set_plants(&mut self, mut plants: Vec<PlantVoxel>) {
        plants.sort_unstable_by_key(|p| (p.z, p.x, p.y));
        self.plants = Some(plants.into());
    }

    pub fn plants(&self) -> Option<&[PlantVoxel]> {
        self.plants.as_deref()
    }

    pub fn get(&self, x: usize, y: usize, z: usize) -> BlockId {
        if let Some(plants) = self.plants()
            && let Ok(i) = plants
                .binary_search_by_key(&(z, x, y), |p| (p.z as usize, p.x as usize, p.y as usize))
        {
            return plants[i].id;
        }
        self.column(x, z)
            .iter()
            .find(|span| (span.start as usize..span.end as usize).contains(&y))
            .map_or(block::AIR, |span| span.material(y as u16))
    }

    pub fn max_y(&self) -> usize {
        self.max_y
    }

    /// 把一列裁剪到 `[y0, y1)`，但材质仍按原始区间的 `end` 计算。
    ///
    /// 草顶和下方泥土依赖完整 `SolidSpan.end`，不能用截断后的区间重新推断。
    pub fn clipped_solid_runs(
        column: &[SolidSpan],
        y0: u16,
        y1: u16,
    ) -> impl Iterator<Item = (u16, BlockId)> + '_ {
        column.iter().flat_map(move |span| {
            let lo = span.start.max(y0);
            let hi = span.end.min(y1);
            (lo..hi).map(move |y| (y, span.material(y)))
        })
    }

    pub fn byte_size(&self) -> usize {
        self.offsets.capacity() * size_of::<u32>() + self.spans.capacity() * size_of::<SolidSpan>()
            + self.plants.as_deref().map_or(0, size_of_val)
    }

    pub fn step(&self) -> ColumnStep {
        self.step
    }

    /// 区块缓存的记录格式：`u8` 步长 + 每列 `u16` 区间数 + 区间
    /// （`u16` 起点、`u16` 终点、`u8` 方块、`u8` 标志）。
    /// 只按列顺序写区间，不写偏移表：列数由步长唯一确定，读回时重新累计。
    /// 预生成地形只保存实体列。正式区块的植株随体素段保存。
    pub fn write_record(&self) -> Vec<u8> {
        let columns = self.offsets.len().saturating_sub(1);
        let mut writer = Writer::new(4 + columns * 2 + self.spans.len() * 6);
        writer.u8(self.step.step());
        for i in 0..columns {
            let spans = &self.spans[self.offsets[i] as usize..self.offsets[i + 1] as usize];
            writer.u16(u16::try_from(spans.len()).expect("单列实心区间数超出 u16 范围"));
            for span in spans {
                writer.u16(span.start);
                writer.u16(span.end);
                writer.u8(span.base as u8);
                writer.u8(span.surface as u8);
            }
        }
        writer.finish()
    }

    pub fn from_record(bytes: &[u8], height: usize) -> Result<Self, String> {
        let mut reader = Reader::new(bytes);
        let raw_step = reader.u8()?;
        let step = ColumnStep::from_step(raw_step)
            .ok_or_else(|| format!("非法采样步长: {raw_step}；可用：1、2、4、8"))?;
        let columns = (GENERATION_PAGE_X / step as usize) * (GENERATION_PAGE_Z / step as usize);
        let mut surface = Self::at_step(step);
        let mut spans = Vec::new();
        for _ in 0..columns {
            let count = reader.u16()? as usize;
            if count > height {
                return Err(format!("列内实心区间过多: {count}"));
            }
            spans.clear();
            let mut previous_end = 0u16;
            for _ in 0..count {
                let start = reader.u16()?;
                let end = reader.u16()?;
                let base = BlockId::from(reader.u8()?);
                let raw_surface = reader.u8()?;
                if start >= end || end as usize > height {
                    return Err(format!("非法实心区间: {start}..{end}"));
                }
                if start < previous_end {
                    return Err("实心区间没有按 Y 升序排列或互相重叠".into());
                }
                if base as usize >= block::INFO.len() || block::is_plant(base) {
                    return Err(format!("未知方块编号: {base}"));
                }
                let surface = Surface::from_u8(raw_surface)
                    .ok_or_else(|| format!("未知覆盖材质: {raw_surface}"))?;
                previous_end = end;
                spans.push(SolidSpan {
                    start,
                    end,
                    base,
                    surface,
                });
            }
            surface.push_column(&spans);
        }
        reader.finish()?;
        Ok(surface)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cover_materials_round_trip_and_reject_unknown_ids() {
        let spans = [
            SolidSpan {
                start: 0,
                end: 10,
                base: block::STONE,
                surface: Surface::Sand,
            },
            SolidSpan {
                start: 20,
                end: 40,
                base: block::STONE,
                surface: Surface::Ice,
            },
            SolidSpan {
                start: 40,
                end: 50,
                base: block::STONE,
                surface: Surface::Basalt,
            },
        ];
        let mut surface = SurfaceChunk::new();
        for _ in 0..GENERATION_PAGE_X * GENERATION_PAGE_Z {
            surface.push_column(&spans);
        }
        let record = surface.write_record();
        let loaded = SurfaceChunk::from_record(&record, 64).unwrap();
        assert_eq!(loaded.column(3, 5), spans);
        assert_eq!(spans[0].material(9), block::SAND);
        assert_eq!(spans[0].material(5), block::SAND);
        assert_eq!(spans[0].material(4), block::SANDSTONE);
        assert_eq!(spans[1].material(39), block::ICE);
        assert_eq!(spans[1].material(27), block::ICE);
        assert_eq!(spans[1].material(26), block::STONE);
        assert_eq!(spans[2].material(49), block::BASALT);
        assert_eq!(spans[2].material(44), block::STONE);
        let mut bad = record.clone();
        let surface_offset = 1 + 2 + 2 + 2 + 1;
        bad[surface_offset] = 99;
        assert!(SurfaceChunk::from_record(&bad, 64).is_err());
    }

    #[test]
    fn badlands_bands_align_across_different_column_heights() {
        let cliff = SolidSpan {
            start: 0,
            end: 152,
            base: block::STONE,
            surface: Surface::Terracotta,
        };
        let ledge = SolidSpan {
            end: 140,
            surface: Surface::RedSand,
            ..cliff
        };
        assert_eq!(ledge.material(139), block::RED_SAND);
        assert_eq!(cliff.material(130), block::OCHRE);
        assert_eq!(cliff.material(125), block::SANDSTONE);
        for y in 110..137 {
            assert_eq!(ledge.material(y), cliff.material(y));
        }
    }

    #[test]
    fn dry_grass_has_its_own_block_and_subsoil() {
        let span = SolidSpan {
            start: 0,
            end: 10,
            base: block::STONE,
            surface: Surface::DryGrass,
        };
        assert_eq!(span.material(9), block::DRY_GRASS);
        assert_eq!(span.material(6), block::DIRT);
        assert_eq!(span.material(5), block::DIRT);
        assert_eq!(span.material(4), block::STONE);
        assert_eq!(
            Surface::from_u8(Surface::DryGrass as u8),
            Some(Surface::DryGrass)
        );
        assert_eq!(block::id_named("dry_grass"), Some(block::DRY_GRASS));
    }

    #[test]
    fn alternating_layers_do_not_wrap_the_last_column_offset() {
        let spans: Vec<_> = (1..512)
            .step_by(2)
            .map(|y| SolidSpan {
                start: y,
                end: y + 1,
                base: block::STONE,
                surface: Surface::Bare,
            })
            .collect();
        let mut surface = SurfaceChunk::new();
        for _ in 0..GENERATION_PAGE_X * GENERATION_PAGE_Z {
            surface.push_column(&spans);
        }
        assert_eq!(surface.column(15, 15), spans);
        assert_eq!(surface.get(15, 511, 15), block::STONE);
    }
}

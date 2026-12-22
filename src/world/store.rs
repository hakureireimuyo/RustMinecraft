//! 世界地形缓存：把生成过的列数据按精度写进按内容身份隔离的目录。
//!
//! 区块生成是纯函数，但重算要花 CPU；缓存只是同一份数据的磁盘副本，
//! 所以任何精度（1/2/4/8）都单独保存，读回时按精度复用：
//! 细的可以当粗的用，粗的不能当细的用。没有方块更新机制，
//! 缓存条目不会过期。
//!
//! # 区域文件
//!
//! 32 × 32 个区块一个文件，`r.<rx>.<rz>.mcr`，小端：
//!
//! ```text
//! 0..4       魔数 "MCRG"
//! 4..6       版本 u16（当前 2）
//! 6..8       保留
//! 8..4104    1024 个扇区偏移 u32（4 KiB 扇区，0 = 空）
//! 4104..8200 1024 个记录长度 u32（字节）
//! 8200..12288 对齐到 3 个扇区
//! 12288..    记录区，每条记录按 4 KiB 对齐
//! ```
//!
//! 记录内容由 [`SurfaceChunk::write_record`] 定义。覆盖写时如果新记录塞得进
//! 原来的扇区就原地写，否则追加到文件末尾；旧扇区不回收（缓存可随时重建）。
//!
//! # 目录
//!
//! `worlds/<名字>/<identity>/`：身份包含种子、世界高度、生成算法、有效噪声参数、
//! 页尺寸与格式/语义版本。临时换种子或换高度会落到另一份缓存，不会复用错误数据。

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use super::binary::{Reader, Writer};
use super::coords::{ChunkPos, GENERATION_PAGE_X, GENERATION_PAGE_Z};
use super::source::Algorithm;
use super::spec::WorldSpec;
use super::surface::SurfaceChunk;
use super::terrain::{Biome, TerrainConfig};

const SECTOR: u64 = 4096;
const HEADER_SECTORS: u32 = 3;
const HEADER_LEN: u64 = HEADER_SECTORS as u64 * SECTOR;
const REGION_MAGIC: &[u8; 4] = b"MCRG";
const REGION_VERSION: u16 = 2;
const META_MAGIC: &[u8; 4] = b"MCCH";
const META_VERSION: u16 = 4;
const META_FILE: &str = "cache.meta";
const REGION_DIR: &str = "regions";
const SIDE: i32 = 32;
const ENTRIES: usize = (SIDE * SIDE) as usize;
const OFFSET_TABLE: u64 = 8;
const LENGTH_TABLE: u64 = OFFSET_TABLE + ENTRIES as u64 * 4;
const CACHE_IDENTITY_VERSION: u32 = 4;
const GENERATION_SEMANTICS_VERSION: u32 = 14;

/// 缓存身份：所有会影响精确列内容的参数（含自然基底部件参数指纹）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CacheKey {
    seed: u32,
    height: u16,
    algorithm: Algorithm,
    persistence_bits: u32,
    wobble: bool,
    biome: u8,
    foundation_digest: u64,
}

impl CacheKey {
    pub fn from_terrain(config: &TerrainConfig, algorithm: Algorithm) -> Self {
        Self {
            seed: config.seed,
            height: u16::try_from(config.height).expect("世界高度不超过 u16"),
            algorithm,
            persistence_bits: config.persistence.to_bits(),
            wobble: config.wobble,
            biome: biome_code(config.biome),
            foundation_digest: config.foundation.digest(),
        }
    }

    pub fn seed(&self) -> u32 {
        self.seed
    }

    pub fn height(&self) -> usize {
        usize::from(self.height)
    }

    fn algorithm_code(&self) -> u8 {
        match self.algorithm {
            Algorithm::Natural => 0,
            Algorithm::GenerationLod => 1,
        }
    }

    fn decode_algorithm(code: u8) -> Option<Algorithm> {
        match code {
            0 => Some(Algorithm::Natural),
            1 => Some(Algorithm::GenerationLod),
            _ => None,
        }
    }

    fn hash(&self) -> u64 {
        fn bytes(hash: &mut u64, data: &[u8]) {
            for &byte in data {
                *hash ^= u64::from(byte);
                *hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        bytes(&mut hash, b"MC-CACHE");
        bytes(&mut hash, &CACHE_IDENTITY_VERSION.to_le_bytes());
        bytes(&mut hash, &GENERATION_SEMANTICS_VERSION.to_le_bytes());
        bytes(&mut hash, &self.seed.to_le_bytes());
        bytes(&mut hash, &self.height.to_le_bytes());
        bytes(&mut hash, &[self.algorithm_code()]);
        bytes(&mut hash, &self.persistence_bits.to_le_bytes());
        bytes(&mut hash, &[u8::from(self.wobble), self.biome]);
        bytes(&mut hash, &self.foundation_digest.to_le_bytes());
        bytes(&mut hash, &(GENERATION_PAGE_X as u32).to_le_bytes());
        bytes(&mut hash, &(GENERATION_PAGE_Z as u32).to_le_bytes());
        bytes(&mut hash, &(crate::units::VOXEL_SECTION_SIZE as u32).to_le_bytes());
        hash
    }

    fn directory_name(&self) -> String {
        format!(
            "seed-{}-h{}-{:016x}",
            self.seed,
            self.height,
            self.hash()
        )
    }
}

pub struct ChunkStore {
    regions: PathBuf,
    key: CacheKey,
    open: Mutex<HashMap<(i32, i32), Region>>,
}

impl ChunkStore {
    /// 打开（或创建）某个缓存身份的目录。
    pub fn open(name: &str, key: CacheKey) -> Result<Self, String> {
        let dir = key_dir(name, &key)?;
        let regions = dir.join(REGION_DIR);
        let meta_path = dir.join(META_FILE);
        let existing = read_meta(&meta_path);
        if existing.as_ref() != Some(&key) && regions.exists() {
            log::warn!("{} 的缓存身份不匹配，清空该缓存", dir.display());
            std::fs::remove_dir_all(&regions)
                .map_err(|err| format!("{}: {err}", regions.display()))?;
        }
        std::fs::create_dir_all(&regions)
            .map_err(|err| format!("{}: {err}", regions.display()))?;
        write_meta(&meta_path, &key)?;
        Ok(Self {
            regions,
            key,
            open: Mutex::new(HashMap::new()),
        })
    }

    /// 该缓存身份是否已经有缓存（`show` 用）。
    pub fn exists(name: &str, key: &CacheKey) -> bool {
        key_dir(name, key)
            .map(|dir| dir.join(REGION_DIR).exists())
            .unwrap_or(false)
    }

    /// 该缓存身份对应的目录。
    pub fn dir(name: &str, key: &CacheKey) -> Result<PathBuf, String> {
        key_dir(name, key)
    }

    pub fn key(&self) -> &CacheKey {
        &self.key
    }

    /// 读一个区块；没有缓存时返回 `None`。
    pub fn load(&self, pos: ChunkPos) -> Result<Option<SurfaceChunk>, String> {
        let (rx, rz, index) = key(pos);
        let path = self.region_path(rx, rz);
        let mut file = match File::open(&path) {
            Ok(file) => file,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(format!("{}: {err}", path.display())),
        };
        let (offset, len) =
            read_entry(&mut file, index).map_err(|err| format!("{}: {err}", path.display()))?;
        if len == 0 {
            if offset != 0 {
                return Err(format!("{}: 非法空缓存条目偏移 {offset}", path.display()));
            }
            return Ok(None);
        }
        let sectors = u64::from(len).div_ceil(SECTOR);
        let end = u64::from(offset)
            .checked_add(sectors)
            .ok_or_else(|| format!("{}: 缓存偏移溢出", path.display()))?;
        let file_sectors = file
            .metadata()
            .map_err(|err| format!("{}: {err}", path.display()))?
            .len()
            .div_ceil(SECTOR);
        if offset < HEADER_SECTORS || end > file_sectors {
            return Err(format!(
                "{}: 非法缓存条目（扇区 {offset}+{sectors}，文件 {file_sectors} 扇区）",
                path.display()
            ));
        }
        let mut bytes = vec![0u8; len as usize];
        file.seek(SeekFrom::Start(u64::from(offset) * SECTOR))
            .map_err(|err| format!("{}: {err}", path.display()))?;
        file.read_exact(&mut bytes)
            .map_err(|err| format!("{}: {err}", path.display()))?;
        SurfaceChunk::from_record(&bytes, self.key.height())
            .map(Some)
            .map_err(|err| format!("{}: {err}", path.display()))
    }

    /// 写一个区块的列数据。是否允许覆盖更细的缓存由调用方按精度决定。
    pub fn save(&self, pos: ChunkPos, surface: &SurfaceChunk) -> Result<(), String> {
        if surface.max_y() > self.key.height() {
            return Err(format!(
                "区块 {pos:?} 的列高 {} 超出缓存世界高度 {}",
                surface.max_y(),
                self.key.height()
            ));
        }
        let record = surface.write_record();
        let len = u32::try_from(record.len())
            .map_err(|_| format!("区块 {pos:?} 的缓存记录过大: {} 字节", record.len()))?;
        let (rx, rz, index) = key(pos);
        let mut open = self
            .open
            .lock()
            .map_err(|_| "地形缓存锁已损坏".to_string())?;
        let region = match open.entry((rx, rz)) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                let path = self.region_path(rx, rz);
                entry.insert(Region::open(&path)?)
            }
        };
        region
            .write(index, &record, len)
            .map_err(|err| format!("{}: {err}", region.path.display()))
    }

    fn region_path(&self, rx: i32, rz: i32) -> PathBuf {
        self.regions.join(format!("r.{rx}.{rz}.mcr"))
    }
}

fn key(pos: ChunkPos) -> (i32, i32, usize) {
    let rx = pos.x.div_euclid(SIDE);
    let rz = pos.z.div_euclid(SIDE);
    let lx = pos.x.rem_euclid(SIDE) as usize;
    let lz = pos.z.rem_euclid(SIDE) as usize;
    (rx, rz, lz * SIDE as usize + lx)
}

fn key_dir(name: &str, key: &CacheKey) -> Result<PathBuf, String> {
    Ok(WorldSpec::dir(name)?.join(key.directory_name()))
}

const BIOME_COUNT: u8 = Biome::ALL.len() as u8;

fn biome_code(biome: Option<Biome>) -> u8 {
    biome.map_or(0, |biome| biome.index() as u8 + 1)
}

fn read_meta(path: &Path) -> Option<CacheKey> {
    let bytes = std::fs::read(path).ok()?;
    let mut reader = Reader::new(&bytes);
    if reader.take(4).ok()? != META_MAGIC || reader.u16().ok()? != META_VERSION {
        return None;
    }
    let seed = reader.u32().ok()?;
    let height = reader.u16().ok()?;
    let algorithm = CacheKey::decode_algorithm(reader.u8().ok()?)?;
    let persistence_bits = reader.u32().ok()?;
    let wobble = match reader.u8().ok()? {
        0 => false,
        1 => true,
        _ => return None,
    };
    let biome = reader.u8().ok()?;
    if biome > BIOME_COUNT {
        return None;
    }
    let foundation_digest = reader.u64().ok()?;
    reader.finish().ok()?;
    Some(CacheKey {
        seed,
        height,
        algorithm,
        persistence_bits,
        wobble,
        biome,
        foundation_digest,
    })
}

fn write_meta(path: &Path, key: &CacheKey) -> Result<(), String> {
    let mut writer = Writer::new(33);
    writer.bytes(META_MAGIC);
    writer.u16(META_VERSION);
    writer.u32(key.seed);
    writer.u16(key.height);
    writer.u8(key.algorithm_code());
    writer.u32(key.persistence_bits);
    writer.u8(u8::from(key.wobble));
    writer.u8(key.biome);
    writer.u64(key.foundation_digest);
    std::fs::write(path, writer.finish()).map_err(|err| format!("{}: {err}", path.display()))
}

fn read_entry(file: &mut File, index: usize) -> std::io::Result<(u32, u32)> {
    let mut header = [0u8; 8];
    file.seek(SeekFrom::Start(0))?;
    file.read_exact(&mut header)?;
    if &header[..4] != REGION_MAGIC {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "不是区域缓存文件（魔数不匹配）",
        ));
    }
    if u16::from_le_bytes([header[4], header[5]]) != REGION_VERSION {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "不支持的缓存版本",
        ));
    }
    let mut offset = [0u8; 4];
    file.seek(SeekFrom::Start(OFFSET_TABLE + index as u64 * 4))?;
    file.read_exact(&mut offset)?;
    let mut len = [0u8; 4];
    file.seek(SeekFrom::Start(LENGTH_TABLE + index as u64 * 4))?;
    file.read_exact(&mut len)?;
    Ok((u32::from_le_bytes(offset), u32::from_le_bytes(len)))
}

struct Region {
    path: PathBuf,
    file: File,
    offsets: [u32; ENTRIES],
    lengths: [u32; ENTRIES],
    end_sector: u32,
}

impl Region {
    fn open(path: &Path) -> Result<Self, String> {
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .map_err(|err| format!("{}: {err}", path.display()))?;
        let len = file
            .metadata()
            .map_err(|err| format!("{}: {err}", path.display()))?
            .len();
        let mut offsets = [0u32; ENTRIES];
        let mut lengths = [0u32; ENTRIES];
        if len == 0 {
            let mut header = vec![0u8; HEADER_LEN as usize];
            header[..4].copy_from_slice(REGION_MAGIC);
            header[4..6].copy_from_slice(&REGION_VERSION.to_le_bytes());
            file.seek(SeekFrom::Start(0))
                .and_then(|_| file.write_all(&header))
                .map_err(|err| format!("{}: {err}", path.display()))?;
        } else {
            let mut header = vec![0u8; HEADER_LEN as usize];
            file.seek(SeekFrom::Start(0))
                .and_then(|_| file.read_exact(&mut header))
                .map_err(|err| format!("{}: {err}", path.display()))?;
            if &header[..4] != REGION_MAGIC {
                return Err(format!("{}: 不是区域缓存文件", path.display()));
            }
            if u16::from_le_bytes([header[4], header[5]]) != REGION_VERSION {
                return Err(format!("{}: 不支持的缓存版本", path.display()));
            }
            for (i, entry) in offsets.iter_mut().enumerate() {
                let at = OFFSET_TABLE as usize + i * 4;
                *entry = u32::from_le_bytes(header[at..at + 4].try_into().unwrap());
            }
            for (i, entry) in lengths.iter_mut().enumerate() {
                let at = LENGTH_TABLE as usize + i * 4;
                *entry = u32::from_le_bytes(header[at..at + 4].try_into().unwrap());
            }
            let file_sectors = len.div_ceil(SECTOR) as u32;
            for i in 0..ENTRIES {
                if lengths[i] == 0 {
                    if offsets[i] != 0 {
                        return Err(format!("{}: 条目 {i} 有偏移但没有长度", path.display()));
                    }
                    continue;
                }
                let sectors = lengths[i].div_ceil(SECTOR as u32);
                let end = offsets[i]
                    .checked_add(sectors)
                    .ok_or_else(|| format!("{}: 条目 {i} 扇区溢出", path.display()))?;
                if offsets[i] < HEADER_SECTORS || end > file_sectors {
                    return Err(format!("{}: 条目 {i} 的扇区越界", path.display()));
                }
            }
        }
        let end_sector = len.div_ceil(SECTOR).max(HEADER_SECTORS as u64) as u32;
        Ok(Self {
            path: path.to_owned(),
            file,
            offsets,
            lengths,
            end_sector,
        })
    }

    fn write(&mut self, index: usize, record: &[u8], len: u32) -> std::io::Result<()> {
        let sectors = record.len().div_ceil(SECTOR as usize) as u32;
        let old_sectors = self.lengths[index].div_ceil(SECTOR as u32);
        let offset = if self.lengths[index] == 0 || sectors > old_sectors {
            let offset = self.end_sector;
            self.end_sector += sectors;
            offset
        } else {
            self.offsets[index]
        };
        self.file.seek(SeekFrom::Start(offset as u64 * SECTOR))?;
        self.file.write_all(record)?;
        let written = (record.len() as u64).div_ceil(SECTOR);
        if written < u64::from(sectors) {
            let pad = sectors as usize * SECTOR as usize - record.len();
            self.file.write_all(&vec![0u8; pad])?;
        }
        self.offsets[index] = offset;
        self.lengths[index] = len;
        self.file
            .seek(SeekFrom::Start(OFFSET_TABLE + index as u64 * 4))?;
        self.file.write_all(&offset.to_le_bytes())?;
        self.file
            .seek(SeekFrom::Start(LENGTH_TABLE + index as u64 * 4))?;
        self.file.write_all(&len.to_le_bytes())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::surface::{ColumnStep, SolidSpan, Surface};
    use super::*;
    use crate::world::block;
    use crate::world::coords::{GENERATION_PAGE_X, GENERATION_PAGE_Z};
    use crate::world::source::Algorithm;

    fn cache_key(seed: u32) -> CacheKey {
        CacheKey::from_terrain(&TerrainConfig::from_seed(seed), Algorithm::Natural)
    }

    fn cache_key_with_height(seed: u32, height: usize) -> CacheKey {
        CacheKey::from_terrain(
            &TerrainConfig::from_seed(seed).with_height(height),
            Algorithm::Natural,
        )
    }

    fn temp_store(seed: u32) -> (ChunkStore, PathBuf, String, CacheKey) {
        let name = format!("cache-test-{}-{seed}", std::process::id());
        let dir = WorldSpec::dir(&name).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let key = cache_key(seed);
        (ChunkStore::open(&name, key.clone()).unwrap(), dir, name, key)
    }

    fn sample_surface() -> SurfaceChunk {
        let mut surface = SurfaceChunk::at_step(ColumnStep::Exact);
        for _ in 0..GENERATION_PAGE_X * GENERATION_PAGE_Z {
            surface.push_column(&[SolidSpan {
                start: 40,
                end: 64,
                base: block::STONE,
                surface: Surface::Grass,
            }]);
        }
        surface
    }

    #[test]
    fn chunks_round_trip_through_region_files_and_seed_is_pinned() {
        let (store, dir, name, key) = temp_store(12345);
        let pos = ChunkPos::new(-3, 70);
        let surface = sample_surface();
        assert!(store.load(pos).unwrap().is_none());
        store.save(pos, &surface).unwrap();
        let loaded = store.load(pos).unwrap().expect("cached chunk");
        assert_eq!(loaded.step(), surface.step());
        assert_eq!(loaded.get(3, 40, 3), block::STONE);
        assert_eq!(loaded.get(3, 62, 3), block::DIRT);
        assert_eq!(loaded.get(3, 63, 3), block::GRASS);
        assert_eq!(loaded.get(3, 64, 3), block::AIR);
        assert!(ChunkStore::exists(&name, &key));
        assert!(!ChunkStore::exists(&name, &cache_key(999)));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn different_seeds_use_separate_caches() {
        let (store, dir, name, key) = temp_store(1);
        let pos = ChunkPos::new(0, 0);
        store.save(pos, &sample_surface()).unwrap();
        drop(store);
        let other = ChunkStore::open(&name, cache_key(999)).unwrap();
        assert!(other.load(pos).unwrap().is_none(), "不同种子不能共用缓存");
        drop(other);
        // 原种子的缓存仍然可用，临时换种子不会删掉它。
        let original = ChunkStore::open(&name, key).unwrap();
        assert!(original.load(pos).unwrap().is_some());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn height_algorithm_and_noise_settings_isolate_caches() {
        let name = format!("cache-identity-{}", std::process::id());
        let dir = WorldSpec::dir(&name).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let pos = ChunkPos::new(0, 0);
        let base_config = TerrainConfig::from_seed(7).with_height(512);
        let base = CacheKey::from_terrain(&base_config, Algorithm::Natural);
        let tall = CacheKey::from_terrain(
            &base_config.with_height(2048),
            Algorithm::Natural,
        );
        let lod = CacheKey::from_terrain(&base_config, Algorithm::GenerationLod);
        let mut noisy = base_config;
        noisy.persistence = 0.9;
        let noisy = CacheKey::from_terrain(&noisy, Algorithm::Natural);
        let mut flat = base_config;
        flat.wobble = false;
        let flat = CacheKey::from_terrain(&flat, Algorithm::Natural);
        let forced = CacheKey::from_terrain(
            &base_config.with_biome(Some(Biome::Steppe)),
            Algorithm::Natural,
        );
        let other_forced = CacheKey::from_terrain(
            &base_config.with_biome(Some(Biome::Desert)),
            Algorithm::Natural,
        );

        assert_ne!(base.directory_name(), tall.directory_name());
        assert_ne!(base.directory_name(), lod.directory_name());
        assert_ne!(base.directory_name(), noisy.directory_name());
        assert_ne!(base.directory_name(), flat.directory_name());
        assert_ne!(base.directory_name(), forced.directory_name());
        assert_ne!(forced.directory_name(), other_forced.directory_name());

        let mut custom_foundation = base_config.foundation;
        custom_foundation.rain_shadow_loss = 0.55;
        let restamped = CacheKey::from_terrain(
            &base_config.with_foundation(custom_foundation),
            Algorithm::Natural,
        );
        assert_ne!(
            base.directory_name(),
            restamped.directory_name(),
            "工厂修改自然基底部件后必须隔离地形缓存目录"
        );

        let store = ChunkStore::open(&name, base.clone()).unwrap();
        store.save(pos, &sample_surface()).unwrap();
        let tall_store = ChunkStore::open(&name, tall.clone()).unwrap();
        assert!(tall_store.load(pos).unwrap().is_none(), "不同高度不能共用缓存");
        let forced_store = ChunkStore::open(&name, forced).unwrap();
        assert!(forced_store.load(pos).unwrap().is_none(), "强制群系不能共用缓存");
        let original = ChunkStore::open(&name, base).unwrap();
        assert!(original.load(pos).unwrap().is_some());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn overwriting_stays_readable() {
        let (store, dir, _, _) = temp_store(2);
        let pos = ChunkPos::new(31, -1);
        store.save(pos, &sample_surface()).unwrap();
        let mut coarse = SurfaceChunk::at_step(ColumnStep::Eight);
        for _ in 0..(GENERATION_PAGE_X / 8) * (GENERATION_PAGE_Z / 8) {
            coarse.push_column(&[SolidSpan {
                start: 0,
                end: 8,
                base: block::STONE,
                surface: Surface::Bare,
            }]);
        }
        store.save(pos, &coarse).unwrap();
        let loaded = store.load(pos).unwrap().unwrap();
        assert_eq!(loaded.step(), coarse.step());
        assert_eq!(loaded.get(0, 0, 0), block::STONE);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn tall_alternating_record_crosses_64k_without_truncation() {
        let name = format!("cache-large-{}", std::process::id());
        let dir = WorldSpec::dir(&name).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let key = cache_key_with_height(2048, 2048);
        let store = ChunkStore::open(&name, key.clone()).unwrap();
        let pos = ChunkPos::new(0, 0);
        let mut surface = SurfaceChunk::at_step(ColumnStep::Exact);
        let spans: Vec<_> = (1..2048)
            .step_by(2)
            .map(|y| SolidSpan {
                start: y,
                end: y + 1,
                base: block::STONE,
                surface: Surface::Bare,
            })
            .collect();
        for i in 0..GENERATION_PAGE_X * GENERATION_PAGE_Z {
            if i < 16 {
                surface.push_column(&spans);
            } else {
                surface.push_column(&[]);
            }
        }
        let record_len = surface.write_record().len();
        assert!(record_len > u16::MAX as usize, "record {record_len}");
        store.save(pos, &surface).unwrap();
        let loaded = store.load(pos).unwrap().expect("large record");
        assert_eq!(loaded.column(0, 0), spans.as_slice());
        assert_eq!(loaded.get(0, 2047, 0), block::STONE);
        assert!(ChunkStore::exists(&name, &key));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn corrupt_records_and_region_entries_are_rejected() {
        let bytes = sample_surface().write_record();
        for cut in [0, 1, 4, bytes.len() - 1] {
            assert!(
                SurfaceChunk::from_record(&bytes[..cut], crate::units::DEFAULT_WORLD_HEIGHT)
                    .is_err(),
                "cut={cut}"
            );
        }
        let mut trailing = bytes.clone();
        trailing.push(0);
        assert!(
            SurfaceChunk::from_record(&trailing, crate::units::DEFAULT_WORLD_HEIGHT).is_err()
        );
        let mut bad_base = bytes.clone();
        bad_base[3] = 0xFF;
        assert!(
            SurfaceChunk::from_record(&bad_base, crate::units::DEFAULT_WORLD_HEIGHT).is_err()
        );
        assert!(
            SurfaceChunk::from_record(&bytes, 32).is_err(),
            "高度 32 不能读出 40..64 的列"
        );

        let (store, dir, _, _) = temp_store(3);
        let pos = ChunkPos::new(0, 0);
        store.save(pos, &sample_surface()).unwrap();
        let (rx, rz, _) = key(pos);
        let path = store.regions.join(format!("r.{rx}.{rz}.mcr"));
        drop(store);

        let mut version = std::fs::read(&path).unwrap();
        version[4..6].copy_from_slice(&1u16.to_le_bytes());
        std::fs::write(&path, version).unwrap();
        let (store, _, _, _) = temp_store_existing(&path, 3);
        assert!(store.load(pos).is_err(), "旧缓存版本应报错");
        drop(store);

        let mut bad_offset = std::fs::read(&path).unwrap();
        bad_offset[4..6].copy_from_slice(&REGION_VERSION.to_le_bytes());
        bad_offset[8..12].copy_from_slice(&0u32.to_le_bytes());
        std::fs::write(&path, bad_offset).unwrap();
        let loaded = temp_store_existing(&path, 3).0.load(pos);
        assert!(loaded.is_err(), "记录偏移落在头部内应报错");
        let _ = std::fs::remove_dir_all(dir);
    }

    fn temp_store_existing(region_path: &Path, seed: u32) -> (ChunkStore, (), (), CacheKey) {
        let name = region_path
            .parent()
            .and_then(Path::parent)
            .and_then(Path::parent)
            .and_then(Path::file_stem)
            .and_then(|name| name.to_str())
            .unwrap()
            .to_owned();
        let key = cache_key(seed);
        let store = ChunkStore::open(&name, key.clone()).unwrap();
        (store, (), (), key)
    }
}

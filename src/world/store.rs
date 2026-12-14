//! 世界地形缓存：把生成过的列数据按精度写进 `worlds/<名字>/seed-<种子>/regions/`。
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
//! 4..6       版本 u16（当前 1）
//! 6..8       保留
//! 8..4104    1024 个扇区偏移 u32（4 KiB 扇区，0 = 空）
//! 4104..6152 1024 个记录长度 u16（字节）
//! 6152..8192 对齐到 2 个扇区
//! 8192..     记录区，每条记录按 4 KiB 对齐
//! ```
//!
//! 记录内容由 [`SurfaceChunk::write_record`] 定义。覆盖写时如果新记录塞得进
//! 原来的扇区就原地写，否则追加到文件末尾；旧扇区不回收（缓存可随时重建）。
//!
//! # 目录
//!
//! `worlds/<名字>/seed-<种子>/regions/`：每个种子一份缓存。临时用 `--seed`
//! 打开别的种子时不会动到原种子的数据；`worlds/<名字>/seed-<种子>/cache.meta`
//! 记录这份缓存对应的种子，读回时逐项校验。

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use super::binary::{Reader, Writer};
use super::coords::ChunkPos;
use super::spec::WorldSpec;
use super::surface::SurfaceChunk;

const SECTOR: u64 = 4096;
const HEADER_SECTORS: u32 = 2;
const HEADER_LEN: u64 = HEADER_SECTORS as u64 * SECTOR;
const REGION_MAGIC: &[u8; 4] = b"MCRG";
const REGION_VERSION: u16 = 1;
const META_MAGIC: &[u8; 4] = b"MCCH";
const META_VERSION: u16 = 1;
const META_FILE: &str = "cache.meta";
const REGION_DIR: &str = "regions";
const SIDE: i32 = 32;
const ENTRIES: usize = (SIDE * SIDE) as usize;
const OFFSET_TABLE: u64 = 8;
const LENGTH_TABLE: u64 = OFFSET_TABLE + ENTRIES as u64 * 4;

pub struct ChunkStore {
    regions: PathBuf,
    open: Mutex<HashMap<(i32, i32), Region>>,
}

impl ChunkStore {
    /// 打开（或创建）某个种子的缓存目录。
    pub fn open(name: &str, seed: u32) -> Result<Self, String> {
        let dir = seed_dir(name, seed)?;
        let regions = dir.join(REGION_DIR);
        std::fs::create_dir_all(&regions)
            .map_err(|err| format!("{}: {err}", regions.display()))?;
        let meta_path = dir.join(META_FILE);
        if let Some(existing) = read_meta(&meta_path) {
            if existing != seed {
                // 目录名已经带了种子；元数据不一致说明文件被手动改过，直接重建。
                log::warn!(
                    "{} 的元数据种子是 {existing}，与目录不符，清空该缓存",
                    dir.display()
                );
                std::fs::remove_dir_all(&regions)
                    .map_err(|err| format!("{}: {err}", regions.display()))?;
                std::fs::create_dir_all(&regions)
                    .map_err(|err| format!("{}: {err}", regions.display()))?;
            }
        }
        write_meta(&meta_path, seed)?;
        Ok(Self {
            regions,
            open: Mutex::new(HashMap::new()),
        })
    }

    /// 该种子是否已经有缓存（`show` 用）。
    pub fn exists(name: &str, seed: u32) -> bool {
        seed_dir(name, seed)
            .map(|dir| dir.join(REGION_DIR).exists())
            .unwrap_or(false)
    }

    /// 该种子的缓存目录。
    pub fn dir(name: &str, seed: u32) -> Result<PathBuf, String> {
        seed_dir(name, seed)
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
            return Ok(None);
        }
        let mut bytes = vec![0u8; usize::from(len)];
        file.seek(SeekFrom::Start(offset as u64 * SECTOR))
            .map_err(|err| format!("{}: {err}", path.display()))?;
        file.read_exact(&mut bytes)
            .map_err(|err| format!("{}: {err}", path.display()))?;
        SurfaceChunk::from_record(&bytes, crate::units::DEFAULT_WORLD_HEIGHT)
            .map(Some)
            .map_err(|err| format!("{}: {err}", path.display()))
    }

    /// 写一个区块的列数据。是否允许覆盖更细的缓存由调用方按精度决定。
    pub fn save(&self, pos: ChunkPos, surface: &SurfaceChunk) -> Result<(), String> {
        let record = surface.write_record();
        let len = u16::try_from(record.len())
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

fn seed_dir(name: &str, seed: u32) -> Result<PathBuf, String> {
    Ok(WorldSpec::dir(name)?.join(format!("seed-{seed}")))
}

fn read_meta(path: &Path) -> Option<u32> {
    let bytes = std::fs::read(path).ok()?;
    let mut reader = Reader::new(&bytes);
    if reader.take(4).ok()? != META_MAGIC || reader.u16().ok()? != META_VERSION {
        return None;
    }
    let seed = reader.u32().ok()?;
    reader.finish().ok()?;
    Some(seed)
}

fn write_meta(path: &Path, seed: u32) -> Result<(), String> {
    let mut writer = Writer::new(10);
    writer.bytes(META_MAGIC);
    writer.u16(META_VERSION);
    writer.u32(seed);
    std::fs::write(path, writer.finish()).map_err(|err| format!("{}: {err}", path.display()))
}

fn read_entry(file: &mut File, index: usize) -> std::io::Result<(u32, u16)> {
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
    let mut len = [0u8; 2];
    file.seek(SeekFrom::Start(LENGTH_TABLE + index as u64 * 2))?;
    file.read_exact(&mut len)?;
    Ok((u32::from_le_bytes(offset), u16::from_le_bytes(len)))
}

struct Region {
    path: PathBuf,
    file: File,
    offsets: [u32; ENTRIES],
    lengths: [u16; ENTRIES],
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
        let mut lengths = [0u16; ENTRIES];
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
                let at = LENGTH_TABLE as usize + i * 2;
                *entry = u16::from_le_bytes(header[at..at + 2].try_into().unwrap());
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

    fn write(&mut self, index: usize, record: &[u8], len: u16) -> std::io::Result<()> {
        let sectors = record.len().div_ceil(SECTOR as usize) as u32;
        let old_sectors = u32::from(self.lengths[index]).div_ceil(SECTOR as u32);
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
            .seek(SeekFrom::Start(LENGTH_TABLE + index as u64 * 2))?;
        self.file.write_all(&len.to_le_bytes())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::surface::{ColumnStep, SolidSpan};
    use super::*;
    use crate::world::block;
    use crate::world::coords::{GENERATION_PAGE_X, GENERATION_PAGE_Z};

    fn temp_store(seed: u32) -> (ChunkStore, PathBuf, String) {
        let name = format!("cache-test-{}-{seed}", std::process::id());
        let dir = WorldSpec::dir(&name).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        (ChunkStore::open(&name, seed).unwrap(), dir, name)
    }

    fn sample_surface() -> SurfaceChunk {
        let mut surface = SurfaceChunk::at_step(ColumnStep::Exact);
        for _ in 0..GENERATION_PAGE_X * GENERATION_PAGE_Z {
            surface.push_column(&[SolidSpan {
                start: 40,
                end: 64,
                base: block::STONE,
                grassy: true,
            }]);
        }
        surface
    }

    #[test]
    fn chunks_round_trip_through_region_files_and_seed_is_pinned() {
        let (store, dir, name) = temp_store(12345);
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
        assert!(ChunkStore::exists(&name, 12345));
        assert!(!ChunkStore::exists(&name, 999));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn different_seeds_use_separate_caches() {
        let (store, dir, name) = temp_store(1);
        let pos = ChunkPos::new(0, 0);
        store.save(pos, &sample_surface()).unwrap();
        drop(store);
        let other = ChunkStore::open(&name, 999).unwrap();
        assert!(other.load(pos).unwrap().is_none(), "不同种子不能共用缓存");
        drop(other);
        // 原种子的缓存仍然可用，临时换种子不会删掉它。
        let original = ChunkStore::open(&name, 1).unwrap();
        assert!(original.load(pos).unwrap().is_some());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn overwriting_stays_readable() {
        let (store, dir, _) = temp_store(2);
        let pos = ChunkPos::new(31, -1);
        store.save(pos, &sample_surface()).unwrap();
        let mut coarse = SurfaceChunk::at_step(ColumnStep::Eight);
        for _ in 0..(GENERATION_PAGE_X / 8) * (GENERATION_PAGE_Z / 8) {
            coarse.push_column(&[SolidSpan {
                start: 0,
                end: 8,
                base: block::STONE,
                grassy: false,
            }]);
        }
        store.save(pos, &coarse).unwrap();
        let loaded = store.load(pos).unwrap().unwrap();
        assert_eq!(loaded.step(), coarse.step());
        assert_eq!(loaded.get(0, 0, 0), block::STONE);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn corrupt_records_are_rejected() {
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
    }
}

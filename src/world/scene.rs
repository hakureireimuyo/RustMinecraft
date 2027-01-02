//! 固定场景：一次性从二进制存档读入的不可变列调色板，没有每个夹具的特判。
//!
//! # 场景存档（`assets/scenes/<名字>.scene`）
//!
//! 小端；定长头 + 调色板 + 每列索引：
//!
//! ```text
//! 0..4   魔数 "MCSN"
//! 4..6   版本 u16（当前 2）
//! 6..8   宽 u16
//! 8..10  深 u16
//! 10..14 原点 x i32
//! 14..18 原点 z i32
//! 18     标志 u8：bit0 = X/Z 周期重复
//! 19..39 相机 5 × f32：x、y、z、yaw、pitch
//! 39..41 调色板列数 u16（1..=255）
//! 之后每列：区间数 u16，再逐区间
//!   起始 Y u16、结束 Y u16（左闭右开）、方块名或完整状态名长度 u8 + UTF-8
//! 最后 宽×深 个 u8：调色板索引，按 z 再 x
//! ```
//!
//! 调色板存稳定名称，不存内部 ID：方块表调整顺序不会让旧场景失效。
//! 读取时校验区间顺序、索引范围和剩余字节；坏文件直接报错，不猜。

use super::{
    binary::{Reader, Writer},
    block,
    coords::{ChunkPos, GENERATION_PAGE_X, GENERATION_PAGE_Z},
    surface::{ColumnStep, SolidSpan, Surface, SurfaceChunk},
};
use crate::units::DEFAULT_WORLD_HEIGHT;

const MAGIC: &[u8; 4] = b"MCSN";
const VERSION: u16 = 2;
const FLAG_REPEAT: u8 = 1;
const HEADER_LEN: usize = 41;
const MAX_PALETTE: usize = 255;

#[derive(Debug, PartialEq)]
pub struct Scene {
    pub name: String,
    pub camera: [f32; 5],
    origin: [i32; 2],
    repeat: bool,
    palette: Vec<Vec<SolidSpan>>,
    // Exact state keys for variants and multi-cell roots. Surface/LOD columns keep base IDs.
    variants: std::collections::BTreeMap<(usize, usize), block::StateId>,
    grid: Vec<Vec<usize>>,
}

impl Scene {
    /// `assets/scenes` 与内嵌场景中可加载的场景名；两者都不存在时返回空列表。
    pub fn names() -> Vec<String> {
        Self::names_from(
            crate::assets::runtime_scenes_dir().as_deref(),
            crate::assets::embedded_scenes(),
        )
    }

    fn names_from(scenes_dir: Option<&std::path::Path>, embedded: &[(&str, &[u8])]) -> Vec<String> {
        let mut names = std::collections::BTreeSet::new();
        for &(stem, _) in embedded {
            if valid_name(stem) {
                names.insert(stem.to_owned());
            }
        }
        if let Some(dir) = scenes_dir
            && let Ok(entries) = std::fs::read_dir(dir)
        {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|s| s.to_str()) == Some("scene")
                    && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
                    && valid_name(stem)
                {
                    names.insert(stem.to_owned());
                }
            }
        }
        names.into_iter().collect()
    }

    pub fn load(name: &str) -> Result<Self, String> {
        Self::load_from(
            name,
            crate::assets::runtime_scenes_dir().as_deref(),
            crate::assets::embedded_scenes(),
        )
    }

    fn load_from(
        name: &str,
        scenes_dir: Option<&std::path::Path>,
        embedded: &[(&str, &[u8])],
    ) -> Result<Self, String> {
        if !valid_name(name) {
            return Err(format!("非法场景名: {name}"));
        }
        if let Some(dir) = scenes_dir {
            let path = dir.join(format!("{name}.scene"));
            if path.is_file() {
                let bytes =
                    std::fs::read(&path).map_err(|err| format!("{}: {err}", path.display()))?;
                let mut scene =
                    Self::from_bytes(&bytes).map_err(|err| format!("{}: {err}", path.display()))?;
                scene.name = name.into();
                return Ok(scene);
            }
        }
        if let Some(&(_, bytes)) = embedded.iter().find(|&&(stem, _)| stem == name) {
            let mut scene = Self::from_bytes(bytes)
                .map_err(|err| format!("embedded://assets/scenes/{name}.scene: {err}"))?;
            scene.name = name.into();
            return Ok(scene);
        }
        let fallback = scenes_dir
            .map(std::path::Path::to_path_buf)
            .unwrap_or_else(|| crate::assets::root().join("scenes"))
            .join(format!("{name}.scene"));
        let bytes =
            std::fs::read(&fallback).map_err(|err| format!("{}: {err}", fallback.display()))?;
        let mut scene =
            Self::from_bytes(&bytes).map_err(|err| format!("{}: {err}", fallback.display()))?;
        scene.name = name.into();
        Ok(scene)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        let mut reader = Reader::new(bytes);
        if reader.take(4)? != MAGIC {
            return Err("不是场景存档（魔数不匹配）".into());
        }
        let version = reader.u16()?;
        if version != VERSION {
            return Err(format!("不支持的场景版本: {version}（当前 {VERSION}）"));
        }
        let width = usize::from(reader.u16()?);
        let height = usize::from(reader.u16()?);
        if width == 0 || height == 0 {
            return Err("场景宽高必须为正".into());
        }
        let origin = [reader.i32()?, reader.i32()?];
        let flags = reader.u8()?;
        if flags & !FLAG_REPEAT != 0 {
            return Err(format!("无法识别的场景标志: {flags:#04x}"));
        }
        let mut camera = [0.0; 5];
        for value in &mut camera {
            *value = reader.f32()?;
        }
        if !camera.iter().all(|value| value.is_finite()) {
            return Err("相机参数必须是有限数".into());
        }
        let palette_len = usize::from(reader.u16()?);
        if palette_len == 0 || palette_len > MAX_PALETTE {
            return Err(format!("调色板列数超出范围: {palette_len}"));
        }
        let mut palette = Vec::with_capacity(palette_len);
        let mut variants = std::collections::BTreeMap::new();
        for column in 0..palette_len {
            let span_count = usize::from(reader.u16()?);
            let mut spans = Vec::with_capacity(span_count);
            let mut previous_end = 0;
            for index in 0..span_count {
                let start = reader.u16()?;
                let end = reader.u16()?;
                let name_len = usize::from(reader.u8()?);
                if name_len == 0 {
                    return Err("方块名为空".into());
                }
                let name = std::str::from_utf8(reader.take(name_len)?)
                    .map_err(|_| "方块名不是 UTF-8".to_string())?;
                let state = block::StateId::from_command(name)
                    .ok_or_else(|| format!("未知方块状态: {name}"))?;
                let base = state.block();
                if start < previous_end
                    || start >= end
                    || usize::from(end) > DEFAULT_WORLD_HEIGHT
                    || base == block::AIR
                    || block::is_plant(base)
                {
                    return Err(format!("非法实心区间 {start}..{end}（{name}）"));
                }
                let [width, height, depth] = state.resolve().model.cells;
                if width != 1 || depth != 1 {
                    return Err(format!(
                        "固定场景按列生成，不能声明横跨多列的 {name}，请在世界中放置"
                    ));
                }
                if height > 1 && end - start != u16::from(height) {
                    return Err(format!("场景中的 {name} 需要独占连续 {height} 格"));
                }
                if height > 1 || name != block::INFO[base as usize].name {
                    variants.insert((column, index), state);
                }
                spans.push(SolidSpan {
                    start,
                    end,
                    base,
                    surface: Surface::Bare,
                });
                previous_end = end;
            }
            palette.push(spans);
        }
        let cells = width.checked_mul(height).ok_or("场景过大")?;
        let indices = reader.take(cells)?;
        let mut grid = Vec::with_capacity(height);
        for z in 0..height {
            let mut row = Vec::with_capacity(width);
            for x in 0..width {
                let index = usize::from(indices[z * width + x]);
                if index >= palette_len {
                    return Err(format!("调色板索引越界: {index}"));
                }
                row.push(index);
            }
            grid.push(row);
        }
        reader.finish()?;
        Ok(Self {
            name: String::new(),
            camera,
            origin,
            repeat: flags & FLAG_REPEAT != 0,
            palette,
            variants,
            grid,
        })
    }

    pub(super) fn validate_height(&self, height: u16) -> Result<(), String> {
        if let Some(top) = self
            .palette
            .iter()
            .filter_map(|col| col.last().map(|s| s.end))
            .max()
            && top > height
        {
            return Err(format!(
                "场景 {} 需要至少 {top} 格，当前世界高度为 {height}，请提高 --height 或降低场景最高点",
                self.name
            ));
        }
        Ok(())
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>, String> {
        let width = self.grid.first().map_or(0, Vec::len);
        let height = self.grid.len();
        if width == 0 || height == 0 {
            return Err("场景不能为空".into());
        }
        let width = u16::try_from(width).map_err(|_| "场景宽超过 65535".to_string())?;
        let height = u16::try_from(height).map_err(|_| "场景深超过 65535".to_string())?;
        if self.palette.is_empty() || self.palette.len() > MAX_PALETTE {
            return Err(format!("调色板列数超出范围: {}", self.palette.len()));
        }
        let mut flags = 0;
        if self.repeat {
            flags |= FLAG_REPEAT;
        }
        let mut writer = Writer::new(HEADER_LEN + 32);
        writer.bytes(MAGIC);
        writer.u16(VERSION);
        writer.u16(width);
        writer.u16(height);
        writer.i32(self.origin[0]);
        writer.i32(self.origin[1]);
        writer.u8(flags);
        for value in self.camera {
            writer.f32(value);
        }
        writer.u16(self.palette.len() as u16);
        for (id, column) in self.palette.iter().enumerate() {
            let span_count =
                u16::try_from(column.len()).map_err(|_| "调色板列区间过多".to_string())?;
            writer.u16(span_count);
            for (index, span) in column.iter().enumerate() {
                let name = self
                    .variants
                    .get(&(id, index))
                    .map_or_else(|| block::info(span.base).name, |s| s.key());
                let name_len =
                    u8::try_from(name.len()).map_err(|_| format!("方块名过长: {name}"))?;
                writer.u16(span.start);
                writer.u16(span.end);
                writer.u8(name_len);
                writer.bytes(name.as_bytes());
            }
        }
        for row in &self.grid {
            if row.len() != usize::from(width) {
                return Err("网格行宽与表头不一致".into());
            }
            for &index in row {
                writer.u8(u8::try_from(index).map_err(|_| "调色板索引超过 255".to_string())?);
            }
        }
        Ok(writer.finish())
    }

    fn palette_id(&self, x: i32, z: i32) -> Option<usize> {
        let coordinate = |world: i32, origin: i32, size: usize| {
            let local = i64::from(world) - i64::from(origin);
            if self.repeat {
                local.rem_euclid(size as i64) as usize
            } else {
                local as usize
            }
        };
        let x = coordinate(x, self.origin[0], self.grid[0].len());
        let z = coordinate(z, self.origin[1], self.grid.len());
        self.grid.get(z).and_then(|row| row.get(x)).copied()
    }

    pub(super) fn column(&self, x: i32, z: i32) -> &[SolidSpan] {
        self.palette_id(x, z).map_or(&[], |id| &self.palette[id])
    }

    pub(super) fn apply_variants(&self, pos: ChunkPos, chunk: &mut super::chunk::Chunk) {
        if self.variants.is_empty() {
            return;
        }
        let (ox, oz) = pos.origin();
        for z in 0..GENERATION_PAGE_Z {
            for x in 0..GENERATION_PAGE_X {
                let Some(id) = self.palette_id(ox + x as i32, oz + z as i32) else {
                    continue;
                };
                for (&(_, index), &state) in self.variants.range((id, 0)..=(id, usize::MAX)) {
                    let span = self.palette[id][index];
                    if state.members().is_empty() {
                        for y in span.start..span.end {
                            chunk.apply_scene_state(x, y as usize, z, state);
                        }
                    } else {
                        let y = usize::from(span.start);
                        chunk.apply_scene_state(x, y, z, state);
                        for &([_, dy, _], member) in state.members() {
                            chunk.apply_scene_state(x, y + dy as usize, z, member);
                        }
                    }
                }
            }
        }
    }

    pub(super) fn surface(&self, pos: ChunkPos) -> SurfaceChunk {
        let (ox, oz) = pos.origin();
        let mut surface = SurfaceChunk::at_step(ColumnStep::Exact);
        for z in 0..GENERATION_PAGE_Z {
            for x in 0..GENERATION_PAGE_X {
                surface.push_column(self.column(ox + x as i32, oz + z as i32));
            }
        }
        surface
    }
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Scene {
        Scene {
            name: "sample".into(),
            camera: [0.0, 4.0, 0.0, 0.0, 0.0],
            origin: [-1, 5],
            repeat: false,
            variants: Default::default(),
            palette: vec![
                Vec::new(),
                vec![SolidSpan {
                    start: 2,
                    end: 3,
                    base: block::GRASS,
                    surface: Surface::Bare,
                }],
            ],
            grid: vec![vec![1, 0]],
        }
    }

    #[test]
    fn finite_and_repeating_scenes_sample_saved_columns_at_negative_origins() {
        let scene = Scene::from_bytes(&sample().to_bytes().unwrap()).unwrap();
        assert_eq!(scene.column(-1, 5)[0].base, block::GRASS);
        assert!(scene.column(-2, 5).is_empty());
        assert!(scene.column(1, 5).is_empty());

        let mut repeating = sample();
        repeating.repeat = true;
        let scene = Scene::from_bytes(&repeating.to_bytes().unwrap()).unwrap();
        assert_eq!(scene.column(-3, -100), scene.column(-1, 5));
    }

    #[test]
    fn selected_world_height_must_fit_the_whole_door() {
        let mut scene = sample();
        let door = block::StateId::from_command("door").unwrap();
        scene.variants.insert((1, 0), door);
        let span = &mut scene.palette[1][0];
        span.base = door.block();
        span.start = 511;
        span.end = 513;
        let parsed = Scene::from_bytes(&scene.to_bytes().unwrap()).unwrap();
        assert!(parsed.validate_height(512).unwrap_err().contains("513"));
        assert!(parsed.validate_height(1024).is_ok());
        scene.palette[1][0].start = 510;
        scene.palette[1][0].end = 512;
        assert!(scene.validate_height(512).is_ok());
    }

    #[test]
    fn scene_columns_expand_one_vertical_object_and_reject_partial_ones() {
        let mut scene = sample();
        let door = block::StateId::from_command("door[facing=west,open=true]").unwrap();
        scene.variants.insert((1, 0), door);
        scene.palette[1][0].base = door.block();
        assert!(Scene::from_bytes(&scene.to_bytes().unwrap()).is_err());
        scene.palette[1][0].end = 4;
        let parsed = Scene::from_bytes(&scene.to_bytes().unwrap()).unwrap();
        let pos = ChunkPos::new(-1, 0);
        let mut chunk = crate::world::chunk::Chunk::from_surface_ready(parsed.surface(pos), 512);
        parsed.apply_variants(pos, &mut chunk);
        assert_eq!(chunk.sections().voxel_state(0, [15, 2, 5]), Some(door));
        assert_eq!(
            chunk.sections().voxel_state(0, [15, 3, 5]),
            Some(door.members()[0].1)
        );
        for invalid in [
            door.members()[0].1,
            block::StateId::from_command("bench").unwrap(),
        ] {
            scene.variants.insert((1, 0), invalid);
            assert!(Scene::from_bytes(&scene.to_bytes().unwrap()).is_err());
        }
    }

    #[test]
    fn fixed_scene_retains_oriented_state_in_exact_sections() {
        let mut scene = sample();
        scene.palette[1][0].base = block::FURNACE;
        let state = block::StateId::from_key("furnace[facing=east]").unwrap();
        scene.variants.insert((1, 0), state);
        let mut bytes = scene.to_bytes().unwrap();
        let parsed = Scene::from_bytes(&bytes).unwrap();
        assert_eq!(parsed.to_bytes().unwrap(), bytes);
        let pos = ChunkPos::new(-1, 0);
        let mut chunk = crate::world::chunk::Chunk::from_surface_ready(parsed.surface(pos), 512);
        parsed.apply_variants(pos, &mut chunk);
        assert_eq!(chunk.sections().voxel_state(0, [15, 2, 5]), Some(state));
        let idx = bytes.windows(4).position(|w| w == b"east").unwrap();
        bytes[idx] = b'X';
        assert!(Scene::from_bytes(&bytes).is_err());
    }

    #[test]
    fn round_trips_every_field_and_rejects_corruption() {
        let scene = sample();
        let bytes = scene.to_bytes().unwrap();
        assert_eq!(&bytes[..4], MAGIC);
        let mut decoded = Scene::from_bytes(&bytes).unwrap();
        assert_eq!(decoded.name, "", "文件名由 load 填入，字节里不带名字");
        decoded.name = scene.name.clone();
        assert_eq!(decoded, scene);

        for cut in 0..bytes.len() {
            assert!(Scene::from_bytes(&bytes[..cut]).is_err(), "cut={cut}");
        }
        let mut wrong_magic = bytes.clone();
        wrong_magic[0] = b'X';
        assert!(Scene::from_bytes(&wrong_magic).is_err());
        let mut wrong_version = bytes.clone();
        wrong_version[4] = 9;
        assert!(Scene::from_bytes(&wrong_version).is_err());
        let mut unknown_flag = bytes.clone();
        unknown_flag[18] |= 2;
        assert!(Scene::from_bytes(&unknown_flag).is_err());
        let mut trailing = bytes.clone();
        trailing.push(0);
        assert!(Scene::from_bytes(&trailing).is_err());
    }

    #[test]
    fn invalid_spans_and_palette_indices_are_rejected() {
        let mut overlap = sample();
        overlap.palette[1] = vec![
            SolidSpan {
                start: 2,
                end: 4,
                base: block::STONE,
                surface: Surface::Bare,
            },
            SolidSpan {
                start: 3,
                end: 5,
                base: block::STONE,
                surface: Surface::Bare,
            },
        ];
        assert!(Scene::from_bytes(&overlap.to_bytes().unwrap()).is_err());

        let mut bad_index = sample();
        bad_index.grid[0][0] = 2;
        assert!(Scene::from_bytes(&bad_index.to_bytes().unwrap()).is_err());

        let mut empty_block = sample();
        empty_block.palette[1][0].base = block::AIR;
        assert!(Scene::from_bytes(&empty_block.to_bytes().unwrap()).is_err());
    }

    #[test]
    fn scene_names_live_next_to_the_scene_files() {
        assert!(valid_name("occlusion-test"));
        assert!(!valid_name("../x"));
        assert!(!valid_name("场景"));
    }

    #[test]
    fn embedded_scenes_load_without_disk_and_yield_to_adjacent_disk_override() {
        let embedded_scene = sample();
        let embedded_bytes = embedded_scene.to_bytes().unwrap();
        let embedded = [
            ("embedded-only", embedded_bytes.as_slice()),
            ("shared", embedded_bytes.as_slice()),
        ];

        assert_eq!(
            Scene::names_from(None, &embedded),
            vec!["embedded-only".to_owned(), "shared".to_owned()]
        );
        let loaded = Scene::load_from("embedded-only", None, &embedded).unwrap();
        assert_eq!(loaded.name, "embedded-only");
        assert_eq!(loaded.camera, embedded_scene.camera);

        let unique = format!(
            "minecraft-scene-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let dir = std::env::temp_dir().join(unique);
        std::fs::create_dir_all(&dir).unwrap();
        let mut override_scene = sample();
        override_scene.camera = [1.0, 2.0, 3.0, 4.0, 5.0];
        std::fs::write(
            dir.join("shared.scene"),
            override_scene.to_bytes().unwrap(),
        )
        .unwrap();

        assert_eq!(
            Scene::names_from(Some(&dir), &embedded),
            vec!["embedded-only".to_owned(), "shared".to_owned()]
        );
        let overridden = Scene::load_from("shared", Some(&dir), &embedded).unwrap();
        assert_eq!(overridden.camera, [1.0, 2.0, 3.0, 4.0, 5.0]);
        assert!(Scene::load_from("missing", Some(&dir), &embedded).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }
}

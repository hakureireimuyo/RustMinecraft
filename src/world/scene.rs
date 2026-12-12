//! Immutable palette of columns read once from disk; no fixture-specific generation here.
use super::{
    block,
    coords::{CHUNK_SIZE_X, CHUNK_SIZE_Y, CHUNK_SIZE_Z, ChunkPos},
    surface::{ColumnStep, SolidSpan, SurfaceChunk},
};
use serde::Deserialize;

#[derive(Deserialize)]
struct File {
    version: u32,
    origin: [i32; 2],
    #[serde(default)]
    repeat: bool,
    #[serde(default)]
    preview: bool,
    camera: [f32; 5],
    palette: Vec<Vec<(u16, u16, String)>>,
    grid: Vec<Vec<usize>>,
}

#[derive(Debug, PartialEq)]
pub struct Scene {
    pub name: String,
    pub camera: [f32; 5],
    pub preview: bool,
    origin: [i32; 2],
    repeat: bool,
    palette: Vec<Vec<SolidSpan>>,
    grid: Vec<Vec<usize>>,
}

impl Scene {
    /// `assets/scenes` 里可加载的地图名；目录不存在时返回空列表。
    pub fn names() -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(crate::assets::root().join("scenes")) else {
            return Vec::new();
        };
        let mut names: Vec<String> = entries
            .filter_map(|entry| {
                let path = entry.ok()?.path();
                if path.extension()? != "json" {
                    return None;
                }
                let stem = path.file_stem()?.to_str()?;
                let valid = !stem.is_empty()
                    && stem
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_');
                valid.then(|| stem.to_owned())
            })
            .collect();
        names.sort();
        names
    }

    pub fn load(name: &str) -> Result<Self, String> {
        if name.is_empty()
            || !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
        {
            return Err(format!("非法场景名: {name}"));
        }
        let path = crate::assets::root()
            .join("scenes")
            .join(format!("{name}.json"));
        let bytes = std::fs::read(&path).map_err(|err| format!("{}: {err}", path.display()))?;
        let file: File =
            serde_json::from_slice(&bytes).map_err(|err| format!("{}: {err}", path.display()))?;
        Self::from_file(name, file).map_err(|err| format!("{}: {err}", path.display()))
    }

    fn from_file(name: &str, file: File) -> Result<Self, String> {
        let width = file.grid.first().map_or(0, Vec::len);
        if file.version != 1
            || width == 0
            || file
                .grid
                .iter()
                .any(|r| r.len() != width || r.iter().any(|&id| id >= file.palette.len()))
        {
            return Err("invalid scene version, grid shape or palette index".into());
        }
        let mut palette = Vec::new();
        for column in file.palette {
            let mut spans = Vec::new();
            let mut previous_end = 0;
            for (start, end, block_name) in column {
                let base = block::id_named(&block_name)
                    .ok_or_else(|| format!("unknown block: {block_name}"))?;
                if start < previous_end
                    || start >= end
                    || end as usize > CHUNK_SIZE_Y
                    || base == block::AIR
                {
                    return Err(format!("invalid solid span {start}..{end} ({block_name})"));
                }
                spans.push(SolidSpan {
                    start,
                    end,
                    base,
                    grassy: false,
                });
                previous_end = end;
            }
            palette.push(spans);
        }
        Ok(Self {
            name: name.into(),
            preview: file.preview,
            camera: file.camera,
            origin: file.origin,
            repeat: file.repeat,
            grid: file.grid,
            palette,
        })
    }

    fn column(&self, x: i32, z: i32) -> &[SolidSpan] {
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
        self.grid
            .get(z)
            .and_then(|row| row.get(x))
            .map_or(&[], |&id| &self.palette[id])
    }

    pub(super) fn surface(&self, pos: ChunkPos, step: ColumnStep) -> SurfaceChunk {
        let (ox, oz) = pos.origin();
        let mut surface = SurfaceChunk::at_step(step);
        let stride = step as usize;
        for z in (0..CHUNK_SIZE_Z).step_by(stride) {
            for x in (0..CHUNK_SIZE_X).step_by(stride) {
                surface.push_column(
                    self.column(ox + (x + stride / 2) as i32, oz + (z + stride / 2) as i32),
                );
            }
        }
        surface
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> File {
        serde_json::from_str(
            r#"{"version":1,"origin":[-1,5],"camera":[0,4,0,0,0],
            "palette":[[],[[2,3,"grass"]]],"grid":[[1,0]]}"#,
        )
        .unwrap()
    }

    #[test]
    fn finite_and_repeating_scenes_sample_saved_columns_at_negative_origins() {
        let scene = Scene::from_file("finite", sample()).unwrap();
        assert_eq!(scene.column(-1, 5)[0].base, block::GRASS);
        assert!(scene.column(-2, 5).is_empty());
        assert!(scene.column(1, 5).is_empty());
        let mut file = sample();
        file.repeat = true;
        let scene = Scene::from_file("repeat", file).unwrap();
        assert_eq!(scene.column(-3, -100), scene.column(-1, 5));
    }

    #[test]
    fn invalid_palette_references_and_overlapping_spans_are_rejected() {
        let mut file = sample();
        file.grid[0][0] = 2;
        assert!(Scene::from_file("broken", file).is_err());
        let mut file = sample();
        file.palette[1].push((2, 4, "stone".into()));
        assert!(Scene::from_file("broken", file).is_err());
    }
}

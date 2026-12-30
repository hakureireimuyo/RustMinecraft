//! Build both volumes from the same immutable snapshot. No world publication state.

use super::super::core::bins::{self, Light};
use super::super::core::visibility::{self, Cache, Column};
use glam::IVec3;
use mc_content::block::{self, Bounds, Medium};

use super::super::layout::{Field, Packing};
use super::audit::Summary;
use super::fixtures::Fixture;
use super::options::{Analysis, Options};
use super::path::TileMap;

pub(super) struct Volumes {
    pub local: Vec<u32>,
    pub local_pack_time: std::time::Duration,
    pub visibility: Vec<u32>,
    pub visibility_time: std::time::Duration,
    pub sun: Vec<u32>,
    pub lamps: usize,
    pub glass: usize,
    pub max_span: usize,
    pub dropped: usize,
    pub summary: Option<Summary>,
    pub path_tiles: Vec<TileMap>,
}

fn relative(p: IVec3, origin: IVec3, side: i32) -> Option<[usize; 3]> {
    let v = p - origin;
    (v.min_element() >= 0 && v.max_element() < side).then(|| v.to_array().map(|i| i as usize))
}

impl Volumes {
    pub fn build(f: &Fixture, opts: &Options) -> Self {
        let center = (f.eye / 16.).floor().as_ivec3();
        let local_origin = (center - 3) * 16;
        let sun_origin = (center - 2) * 16;
        let mut masks = Vec::new();
        let mut glass = Vec::new();
        let mut lamps = Vec::new();
        for (&pos, &id) in &f.blocks {
            let p = IVec3::from_array(pos);
            let model = block::info(id).model;
            for light in model.active_lights() {
                let range = if light.casts_shadows {
                    light.range
                } else {
                    -light.range
                };
                let pos = (p - local_origin).as_vec3() + model.placement.point(light.position);
                lamps.push(Light {
                    position_range: pos.extend(range).to_array(),
                    energy_radius: (light.linear_rgb * light.intensity)
                        .extend(light.source_radius)
                        .to_array(),
                });
            }
            let code = match model.medium {
                Medium::Glass(tint) => {
                    if let Some(cell) = relative(p, sun_origin, 80) {
                        glass.push((cell, tint as u32));
                    }
                    3 + tint as u32
                }
                Medium::Solid => {
                    u32::from(model.covers_face(1, false, Bounds::FULL))
                        | (u32::from(model.covers_face(1, true, Bounds::FULL)) << 1)
                }
                _ => 0,
            };
            if code != 0
                && let Some(cell) = relative(p, local_origin, 112)
            {
                masks.push((cell, code));
            }
        }
        let (summary, path_tiles) = match opts.analysis {
            Analysis::Standard => (None, Vec::new()),
            Analysis::Audit => (Some(Summary::build(&masks)), Vec::new()),
            Analysis::Path(edges) => (
                None,
                edges
                    .iter()
                    .map(|&edge| TileMap::build(edge, &masks))
                    .collect(),
            ),
        };
        let start = std::time::Instant::now();
        let mut local = Packing::Local(opts.local_layout).pack(&masks);
        let local_pack_time = start.elapsed();
        let mut sun = Packing::Sun(opts.sun_layout).pack(&glass);
        local[..3].copy_from_slice(&local_origin.as_uvec3().to_array());
        sun[..3].copy_from_slice(&sun_origin.as_uvec3().to_array());
        let rows = Field::Local.data_start() + Field::Local.words();
        for &([x, y, z], _) in &masks {
            // The same-height fast path must see blockers across page boundaries.
            for pz in (z / 16).saturating_sub(1)..=(z / 16 + 1).min(6) {
                for px in (x / 16).saturating_sub(1)..=(x / 16 + 1).min(6) {
                    let i = rows + ((pz * 7 + px) * 112 + y) * 2;
                    local[i] |= 1 << (x & 31);
                    local[i + 1] |= 1 << (z & 31);
                }
            }
        }
        let (spans, packed, dropped) = bins::pack(&lamps);
        let mut visibility = Vec::new();
        let mut visibility_time = std::time::Duration::ZERO;
        if opts.visibility_cache {
            let start = std::time::Instant::now();
            let mut cache = Cache::default();
            let mut pages = vec![[Column::default(); 256]; 49];
            for &([x, y, z], mask) in &masks {
                pages[z / 16 * 7 + x / 16][z % 16 * 16 + x % 16].include(y, y + 1, mask);
            }
            for (i, page) in pages.iter().enumerate() {
                cache.replace_page(i % 7, i / 7, page);
            }
            cache.reindex(&packed);
            visibility.resize(visibility::BYTES / 4, 0);
            cache.flush(visibility::CAPACITY, |offset, data| {
                visibility[offset..offset + data.len()].copy_from_slice(data);
            });
            visibility_time = start.elapsed();
        }
        let indices = bytemuck::cast_slice(&spans);
        local[4..4 + indices.len()].copy_from_slice(indices);
        if !packed.is_empty() {
            local.truncate(local.len() - 8);
            local.extend_from_slice(bytemuck::cast_slice(&packed));
        }
        let max_span = spans.iter().map(|span| span[1] as usize).max().unwrap_or(0);
        Self {
            local,
            local_pack_time,
            visibility,
            visibility_time,
            sun,
            lamps: lamps.len(),
            glass: glass.len(),
            max_span,
            dropped,
            summary,
            path_tiles,
        }
    }
}

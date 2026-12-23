use bytemuck::{Pod, Zeroable};

use super::voxel::{Rng, fbm2, value_noise};

/// Base physical scale (meters per prototype unit) at `instance.scale == 1.0`.
pub const WORLD_METERS_PER_UNIT: f32 = 14.0;
/// World XZ cluster snap quantum in prototype units (`6.0 * 14.0 = 84.0 m`).
const CLUSTER_GRID_UNIT: f32 = 6.0;

pub const PROTO_CAPTURE_CENTER_Y: f32 = 14.0;
pub const ORTHO_HALF_W: f32 = 56.0;
pub const ORTHO_HALF_H: f32 = 28.0;
pub const ORTHO_HALF_D: f32 = 68.0;

/// Simulated lifting condensation level (cloud flat base altitude) in world meters.
pub const CLOUD_BASE_WORLD_Y: f32 = 1000.0;
pub const MIN_FIELD_DIST_M: f32 = 4_500.0;
pub const MAX_FIELD_DIST_M: f32 = 92_000.0;

/// Four orthogonal block-world orientations in the `XZ` horizontal plane around `+Y`.
/// Non-90° world rotations are unrepresentable so every cloud's block edges stay strictly
/// parallel to the global Minecraft `X` and `Z` axes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardinalYaw {
    Deg0 = 0,
    Deg90 = 1,
    Deg180 = 2,
    Deg270 = 3,
}

impl CardinalYaw {
    pub const fn from_quarter(quarter: u32) -> Self {
        match quarter & 3 {
            0 => Self::Deg0,
            1 => Self::Deg90,
            2 => Self::Deg180,
            _ => Self::Deg270,
        }
    }

    pub const fn quarter_turns(self) -> u32 {
        self as u32
    }

    pub const fn degrees(self) -> f32 {
        (self as u32 as f32) * 90.0
    }
}

/// One placed cloud instance in world `(X, Y, Z)` coordinates (`XZ` horizontal plane, `Y` altitude),
/// aligned strictly to the 4 cardinal block-world axes and sorted back-to-front by `distance_m`.
#[derive(Clone, Copy, Debug)]
pub struct WorldCloudInstance {
    pub x_m: f32,
    pub base_y_m: f32,
    pub z_m: f32,
    pub cluster_x_m: f32,
    pub cluster_z_m: f32,
    pub distance_m: f32,
    pub scale: f32,
    pub proto_idx: u32,
    pub cardinal_yaw: CardinalYaw,
    /// `1` = ultra-far (> 34 km), `2` = mid (14..34 km), `3` = near (4.5..14 km).
    pub depth_band: u8,
}

/// GPU instance data for one 2D quad splatted onto the equirectangular horizon band.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct BandQuadInstance {
    /// `[u_center, v_center, u_half, v_half]` in normalized `[0..1]` equirectangular coordinates.
    pub uv_rect: [f32; 4],
    /// `[proto_idx, az_idx, el_idx, distance_km]`
    pub atlas_and_dist: [f32; 4],
    /// `[azimuth_rad, elevation_rad, scale_tint, _pad]`
    pub angles: [f32; 4],
}

fn stretch01(v: f32, gain: f32) -> f32 {
    ((v - 0.5) * gain + 0.5).clamp(0.0, 1.0)
}

fn weather_envelope_xz(x_km: f32, z_km: f32, wind_cos: f32, wind_sin: f32, seed: u32) -> f32 {
    let along = (x_km * wind_cos + z_km * wind_sin) * 0.022;
    let across = (-x_km * wind_sin + z_km * wind_cos) * 0.058;
    let synoptic = stretch01(fbm2(x_km * 0.028 + 13.7, z_km * 0.028 - 9.1, seed, 2), 1.75);
    let street = stretch01(fbm2(along - 4.3, across + 8.1, seed ^ 0xA511_E9B3, 3), 1.65);

    let az = x_km.atan2(-z_km);
    let phase1 = ((seed & 0xFFFF) as f32) * 0.0017;
    let phase2 = ((seed >> 16) as f32) * 0.0023;
    let corridor =
        (0.52 + 0.32 * (2.0 * az + phase1).sin() + 0.25 * (az - phase2).cos()).clamp(0.0, 1.0);

    let local_moisture = 0.55 * synoptic + 0.45 * street;
    local_moisture * (0.36 + 0.84 * corridor)
}

/// Generates a continuous `4.5 km .. 92 km` 2D `XZ` cloudscape organized into overlapping
/// mother-daughter cloud clusters, sorted strictly back-to-front by distance `sqrt(X^2 + Z^2)`.
pub fn build_distant_cloud_field(seed: u32) -> Vec<WorldCloudInstance> {
    let mut rng = Rng::new(seed ^ 0xC10D_F1E1);
    let wind_angle = rng.range(0.0, std::f32::consts::TAU);
    let (wind_sin, wind_cos) = wind_angle.sin_cos();

    let radial_ranks = 28usize;
    let r_min = 4_800.0f32;
    let r_max = 90_000.0f32;
    let growth = (r_max / r_min).powf(1.0 / (radial_ranks as f32));

    let mut instances = Vec::with_capacity(2600);

    for rank in 0..radial_ranks {
        let r0 = r_min * growth.powi(rank as i32);
        let r1 = r0 * growth;
        let r_mid = 0.5 * (r0 + r1);
        let dist_t = ((r_mid - r_min) / (r_max - r_min)).clamp(0.0, 1.0);

        let target_cluster_spacing_m = 2_350.0 + 3_150.0 * dist_t;
        let circumference = std::f32::consts::TAU * r_mid;
        let az_cells = ((circumference / target_cluster_spacing_m).round() as usize).max(12);

        for cell in 0..az_cells {
            let cell_seed = seed
                .wrapping_add((rank as u32) * 4099)
                .wrapping_add((cell as u32) * 131);
            let mut local_rng = Rng::new(cell_seed);

            let az = ((cell as f32) + local_rng.range(0.12, 0.88)) * std::f32::consts::TAU
                / (az_cells as f32);
            let radius = local_rng.range(r0, r1);
            let cx = radius * az.sin();
            let cz = -radius * az.cos();

            let env = weather_envelope_xz(cx * 0.001, cz * 0.001, wind_cos, wind_sin, seed);
            if env < 0.46 {
                continue;
            }
            let strength = ((env - 0.46) / 0.36).clamp(0.08, 1.0);

            let block_grid_m = CLUSTER_GRID_UNIT * WORLD_METERS_PER_UNIT;
            let snap_xz = |v: f32| (v / block_grid_m).round() * block_grid_m;
            let cx = snap_xz(cx);
            let cz = snap_xz(cz);

            let base_wave =
                value_noise(cx * 0.00008 + 5.2, cz * 0.00008 - 3.4, seed ^ 0x1B87_3593) - 0.5;
            let cluster_base_y = CLOUD_BASE_WORLD_Y + (base_wave * 2.0).round() * 28.0;

            let dist_scale_boost = 1.0 + 0.55 * dist_t;
            let cluster_radius_m = (1_150.0 + 1_350.0 * strength) * dist_scale_boost;
            let spine_along_x = (local_rng.next_u32() & 1) == 0;

            let push_member = |list: &mut Vec<WorldCloudInstance>,
                               mx: f32,
                               my: f32,
                               mz: f32,
                               scale: f32,
                               proto_idx: u32,
                               cardinal_yaw: CardinalYaw| {
                let mx = snap_xz(mx);
                let mz = snap_xz(mz);
                let d = mx.hypot(mz);
                if !(MIN_FIELD_DIST_M..=MAX_FIELD_DIST_M).contains(&d) {
                    return;
                }
                let depth_band = depth_band_for_distance(d);
                list.push(WorldCloudInstance {
                    x_m: mx,
                    base_y_m: my,
                    z_m: mz,
                    cluster_x_m: cx,
                    cluster_z_m: cz,
                    distance_m: d,
                    scale,
                    proto_idx,
                    cardinal_yaw,
                    depth_band,
                });
            };

            let deck_count = 2 + usize::from(strength > 0.55);
            for i in 0..deck_count {
                let t = if deck_count > 1 {
                    (i as f32 / (deck_count - 1) as f32) - 0.5
                } else {
                    0.0
                };
                let along_off = t * cluster_radius_m * 1.02;
                let side_off = local_rng.range(-0.24, 0.24) * cluster_radius_m;
                let (dx, dz) = if spine_along_x {
                    (along_off, side_off)
                } else {
                    (side_off, along_off)
                };
                let variant = if local_rng.unit() > 0.5 { 4 } else { 1 };
                let yaw = CardinalYaw::from_quarter(local_rng.next_u32());
                push_member(
                    &mut instances,
                    cx + dx,
                    cluster_base_y,
                    cz + dz,
                    local_rng.range(1.10, 1.50) * dist_scale_boost,
                    variant,
                    yaw,
                );
            }

            let puff_count = 2 + ((strength * 3.2) as usize);
            for _ in 0..puff_count {
                let dx = local_rng.range(-0.72, 0.72) * cluster_radius_m;
                let dz = local_rng.range(-0.72, 0.72) * cluster_radius_m;
                let variant = if local_rng.unit() > 0.5 { 3 } else { 0 };
                let yaw = CardinalYaw::from_quarter(local_rng.next_u32());
                push_member(
                    &mut instances,
                    cx + dx,
                    cluster_base_y,
                    cz + dz,
                    local_rng.range(0.84, 1.28) * dist_scale_boost,
                    variant,
                    yaw,
                );
            }

            if strength > 0.42 {
                let peak_count = 1 + usize::from(strength > 0.78);
                for _ in 0..peak_count {
                    let dx = local_rng.range(-0.28, 0.28) * cluster_radius_m;
                    let dz = local_rng.range(-0.28, 0.28) * cluster_radius_m;
                    let variant = if local_rng.unit() > 0.5 { 5 } else { 2 };
                    let yaw = CardinalYaw::from_quarter(local_rng.next_u32());
                    push_member(
                        &mut instances,
                        cx + dx,
                        cluster_base_y,
                        cz + dz,
                        local_rng.range(0.96, 1.42) * dist_scale_boost,
                        variant,
                        yaw,
                    );
                }
            }
        }
    }

    instances.sort_by(|a, b| b.distance_m.total_cmp(&a.distance_m));
    instances
}

fn depth_band_for_distance(distance_m: f32) -> u8 {
    if distance_m > 34_000.0 {
        1
    } else if distance_m > 14_000.0 {
        2
    } else {
        3
    }
}

fn wrap_signed_coord(value: f32, half_extent: f32) -> f32 {
    let span = 2.0 * half_extent;
    (value + half_extent).rem_euclid(span) - half_extent
}

pub fn nearest_pitch_row_index(sky_el_deg: f32, pitch_degs: &[f32; 7]) -> u32 {
    let mut best = 0u32;
    let mut best_diff = f32::INFINITY;
    for (idx, &deg) in pitch_degs.iter().enumerate() {
        let diff = (sky_el_deg - deg).abs();
        if diff < best_diff {
            best_diff = diff;
            best = idx as u32;
        }
    }
    best
}

pub fn project_field_to_band_quads(
    field: &[WorldCloudInstance],
    player_y: f32,
    wind_x_m: f32,
    layer_mask: [bool; 3],
    pitch_row_degs: &[f32; 7],
    azimuth_views: u32,
) -> ([f32; 2], Vec<BandQuadInstance>) {
    assert!(
        azimuth_views >= 4 && azimuth_views.is_multiple_of(4),
        "azimuth_views ({azimuth_views}) must be a positive multiple of 4 cardinal directions"
    );
    let quarter_step = azimuth_views / 4;
    let base_tile_w_m = 2.0 * ORTHO_HALF_W * WORLD_METERS_PER_UNIT;
    let capture_center_offset_m = PROTO_CAPTURE_CENTER_Y * WORLD_METERS_PER_UNIT;
    let has_wind_shift = wind_x_m.abs() > 1e-3;

    let mut min_deg = f32::INFINITY;
    let mut max_deg = f32::NEG_INFINITY;

    struct Projected {
        az_deg: f32,
        el_deg: f32,
        ang_w_deg: f32,
        ang_h_deg: f32,
        proto_idx: u32,
        az_idx: u32,
        el_idx: u32,
        dist_km: f32,
        scale_tint: f32,
    }

    let mut temp = Vec::with_capacity(field.len());
    for inst in field {
        let (x_m, z_m, cl_x_m, cl_z_m, distance_m, depth_band) = if has_wind_shift {
            let cl_x = wrap_signed_coord(inst.cluster_x_m + wind_x_m, MAX_FIELD_DIST_M);
            let x = cl_x + (inst.x_m - inst.cluster_x_m);
            let z = inst.z_m;
            let d = x.hypot(z);
            if !(MIN_FIELD_DIST_M..=MAX_FIELD_DIST_M).contains(&d) {
                continue;
            }
            (x, z, cl_x, inst.cluster_z_m, d, depth_band_for_distance(d))
        } else {
            (
                inst.x_m,
                inst.z_m,
                inst.cluster_x_m,
                inst.cluster_z_m,
                inst.distance_m,
                inst.depth_band,
            )
        };

        let mask_idx = (depth_band.saturating_sub(1) as usize).min(2);
        if !layer_mask[mask_idx] {
            continue;
        }

        let center_y_m = inst.base_y_m + inst.scale * capture_center_offset_m;
        let el_rad = (center_y_m - player_y).atan2(distance_m);
        let el_deg = el_rad.to_degrees();

        let ang_w_deg = ((base_tile_w_m * inst.scale) / distance_m).to_degrees();
        let ang_h_deg = ang_w_deg * 0.5;

        min_deg = min_deg.min(el_deg - ang_h_deg * 0.5 - 0.35);
        max_deg = max_deg.max(el_deg + ang_h_deg * 0.5 + 0.35);

        let az_deg = x_m.atan2(-z_m).to_degrees();

        let cluster_az_deg = cl_x_m.atan2(-cl_z_m).to_degrees();
        let cluster_turntable_deg = (-cluster_az_deg).rem_euclid(360.0);
        let base_az_idx = ((cluster_turntable_deg / 360.0 * (azimuth_views as f32)).round() as u32)
            % azimuth_views;
        let yaw_shift = inst.cardinal_yaw.quarter_turns() * quarter_step;
        let az_idx = (base_az_idx + azimuth_views - yaw_shift) % azimuth_views;
        let el_idx = nearest_pitch_row_index(el_deg, pitch_row_degs);

        temp.push(Projected {
            az_deg,
            el_deg,
            ang_w_deg,
            ang_h_deg,
            proto_idx: inst.proto_idx,
            az_idx,
            el_idx,
            dist_km: distance_m * 0.001,
            scale_tint: inst.scale.clamp(0.6, 2.2),
        });
    }

    if has_wind_shift {
        temp.sort_by(|a, b| b.dist_km.total_cmp(&a.dist_km));
    }

    let window = if min_deg.is_finite() && max_deg.is_finite() {
        let bottom = min_deg.clamp(-45.0, 42.0);
        let top = max_deg.clamp(bottom + 2.0, 45.0);
        [bottom, top]
    } else {
        [0.5, 10.5]
    };
    let band_span = (window[1] - window[0]).max(0.5);

    let mut quads = Vec::with_capacity(temp.len() + 64);
    for p in temp {
        let u_center = (p.az_deg + 180.0) / 360.0;
        let v_center = (window[1] - p.el_deg) / band_span;
        let u_half = (p.ang_w_deg / 360.0) * 0.5;
        let v_half = (p.ang_h_deg / band_span) * 0.5;

        let make_quad = |uc: f32| BandQuadInstance {
            uv_rect: [uc, v_center, u_half, v_half],
            atlas_and_dist: [
                p.proto_idx as f32,
                p.az_idx as f32,
                p.el_idx as f32,
                p.dist_km,
            ],
            angles: [
                p.az_deg.to_radians(),
                p.el_deg.to_radians(),
                p.scale_tint,
                0.0,
            ],
        };

        quads.push(make_quad(u_center));
        if u_center - u_half < 0.0 {
            quads.push(make_quad(u_center + 1.0));
        } else if u_center + u_half > 1.0 {
            quads.push(make_quad(u_center - 1.0));
        }
    }

    (window, quads)
}

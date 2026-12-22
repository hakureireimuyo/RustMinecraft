//! 群系地貌：气候和区域起伏共同决定九种主导地貌。
//!
//! 高度按连续权重叠加，山麓和干草原在相邻气候之间独立塑形。
//! 主导群系保留给洞穴、空岛等区域许可；调试可强制单一群系权重。

mod tuning;
use super::cell_hash;
use super::climate::{self, Biome, Climate, FoundationParams};
use super::density::smoothstep;
use super::features::{self, CavePolicy};
use crate::noise::Perlin;
use crate::surface::Surface;
use tuning::*;

const VOLCANO_SEED: u32 = 0x51e7_2a4f;

#[derive(Clone, Copy, Debug, Default)]
pub struct Habitat {
    pub trees: f32,
    pub grass: f32,
    pub lavender: f32,
    pub grass_color: [f32; 3],
}

pub struct BiomeSample {
    pub drainage: super::water::Drainage,
    pub height: f32,
    pub surface: Surface,
    pub cave_policy: CavePolicy,
    pub biome: Biome,
    pub habitat: Habitat,
}

#[cfg(test)]
pub fn sample(
    seed: u32,
    noise: &Perlin,
    persistence: f32,
    forced: Option<Biome>,
    x: f32,
    z: f32,
) -> BiomeSample {
    sample_with(
        seed,
        noise,
        &FoundationParams::default(),
        persistence,
        forced,
        x,
        z,
    )
}

pub fn sample_with(
    seed: u32,
    noise: &Perlin,
    foundation: &FoundationParams,
    persistence: f32,
    forced: Option<Biome>,
    x: f32,
    z: f32,
) -> BiomeSample {
    let climate = climate::sample_with(noise, foundation, x, z, forced);
    let weights = climate.weights;
    let (biome, _) = weights.dominant();
    let mut base = 0.0;
    let mut feature = 0.0;
    let mut mesa_active = false;
    let mut limestone = 0.0;
    let mut ice_cover = 0.0;

    let forest = weights.get(Biome::Forest);
    let marsh = weights.get(Biome::Marsh);
    let badlands = weights.get(Biome::Badlands);
    let w_karst = weights.get(Biome::Karst);
    // Rainfall feeds surface channels, while porous limestone drains underground.
    let runoff =
        smoothstep(climate.rainfall, 0.23, 0.57) * (1.0 - 0.92 * smoothstep(w_karst, 0.12, 0.58));
    let plateau = climate::plateau(weights);
    let drainage = super::water::Drainage::sample_with(noise, foundation, x, z, runoff, plateau);
    let mut channel = 0.0;
    if forest + marsh + badlands > 0.0 {
        let bend = noise.get(x / 115.0 + 28.3, z / 115.0 - 17.2);
        let tributary = noise.get((x + 36.0 * bend) / 265.0 - 11.7, z / 265.0 + 31.8);
        let gully = 1.0 - smoothstep(tributary.abs(), 0.035, 0.23);
        channel = gully.max(drainage.valley * runoff);
        let hills = noise.fbm(x / 240.0 + 3.6, z / 240.0 - 9.2, 3, 2.0, persistence);
        base += forest * (136.0 + 40.0 * hills - 13.0 * channel);
        base += marsh * (103.0 + 5.0 * hills - 5.0 * channel + 2.0 * bend);

        // Smooth the edges of each bench while retaining a broad, flat tread.
        let level = (18.0 * hills - 38.0 * channel) / 9.0;
        let bench = level.floor() + smoothstep(level - level.floor(), 0.22, 0.78);
        base += badlands * (153.0 + 9.0 * bench);
    }

    let w_plains = weights.get(Biome::Plains);
    if w_plains > 0.0 {
        base += w_plains * plains_base(noise, persistence, x, z);
    }

    let w_steppe = weights.get(Biome::Steppe);
    if w_steppe > 0.0 {
        base += w_steppe * steppe_base(noise, persistence, x, z);
    }

    let w_desert = weights.get(Biome::Desert);
    if w_desert > 0.0 {
        base += w_desert * desert_base(noise, persistence, x, z);
        let sand = DUNES.contribution(w_desert);
        if sand > 0.0 {
            feature += sand * dunes(seed, noise, x, z);
        }
        let plateau = MESA.contribution(smoothstep(w_desert, 0.15, 0.68));
        if plateau > 0.0 {
            let rock = smoothstep(
                noise.get(x / MESA_REGION + 43.1, z / MESA_REGION - 28.7),
                0.05,
                0.35,
            );
            let mesa =
                features::mesa(seed, noise, x, z).unwrap_or(0.0) * rock * plateau * MESA_GAIN;
            feature += mesa;
            mesa_active = mesa > MESA_ROCK_HEIGHT;
        }
    }

    if w_karst > 0.0 {
        base += w_karst * karst_base(noise, persistence, x, z);
        let strength = KARST_RELIEF.contribution(w_karst);
        if w_karst > 0.20 {
            limestone = karst(noise, x, z, climate.rainfall);
            feature += strength * limestone;
        }
    }

    let w_alpine = weights.get(Biome::Alpine);
    if w_alpine > 0.0 {
        base += w_alpine * 210.0;
        let strength = VALLEYS.contribution(w_alpine);
        if strength > 0.0 {
            let (valley, floor) = alpine_valley(seed, noise, x, z);
            // 抬升整片谷底，再沿山脊叠加山系和主峰。外围山丘只有较小的相对高差。
            let ridge = 1.0 - valley;
            let massif = alpine_base(noise, persistence, x, z);
            let highland = floor + plateau * (305.0 + 0.14 * massif);
            let shoulder = ridge * (260.0 + plateau * 0.22 * massif);
            let mut summit = 0.0;
            if climate.highland_core > 0.0 {
                // 让相邻山峰共享一次宽阔的抬升，沿山脊渐次降低到山鞍。
                let uplift = noise.get(x / 3100.0 + 8.2, z / 3100.0 - 17.5);
                let prominence = 0.18 + 0.72 * smoothstep(uplift, -0.28, 0.42);
                summit =
                    climate.highland_core * ridge.powi(2) * (massif - 600.0).max(0.0) * prominence;
            }
            feature += strength * (highland + shoulder + summit - 210.0);
            ice_cover = smoothstep(strength * valley, ICE_COVER.start, ICE_COVER.full)
                * (1.0 - smoothstep(climate.temperature, 0.10, 0.32));
        }
    }

    let w_volcanic = weights.get(Biome::Volcanic);
    if w_volcanic > 0.0 {
        base += w_volcanic * volcanic_base(noise, persistence, x, z);
        let strength = CONES.contribution(w_volcanic);
        if strength > 0.0 {
            feature += strength * volcanic_cones(seed, noise, x, z);
        }
    }

    // 在气候过渡带形成宽缓丘陵，山麓之后逐渐进入深切谷和裸露岩脊。
    let temperate = w_plains + w_karst + w_steppe + forest + marsh;
    let mut transition = 0.0;
    for (overlap, (scale, amplitude)) in [
        (w_desert * temperate, STEPPE),
        (w_alpine * (1.0 - w_alpine), FOOTHILLS),
        (w_karst * w_steppe, LIMESTONE_HILLS),
        (w_volcanic * (1.0 - w_volcanic), ASH_SLOPES),
    ] {
        if overlap > 0.0 {
            let hills = noise.fbm(x / scale + 8.3, z / scale - 26.9, 3, 2.0, persistence);
            transition += 4.0 * overlap * amplitude * hills;
        }
    }
    // Use world coordinates for both exact columns and distant tile samples.
    let patch = noise.get(x / 42.0 + 9.3, z / 42.0 - 23.5);
    let fine = noise.get(x / 13.0 - 12.5, z / 13.0 + 6.7);
    let roughness = 1.0 + 2.0 * (w_alpine + w_volcanic + forest) - 0.65 * marsh - 0.65 * w_desert;
    let relief = climate.relief * (1.0 - marsh);
    let rugged = w_karst + forest + w_alpine + w_volcanic + badlands;
    let mut erosion = 0.0;
    if rugged > 0.0 {
        let wash = noise.get(x / 86.0 + patch * 0.2, z / 130.0 + 29.3);
        erosion = rugged * climate.rainfall * 8.0 * (1.0 - smoothstep(wash.abs(), 0.01, 0.21));
    }
    // 同一片褶皱在不同气候区表现为高原、林地山丘或石灰岩脊。
    let foothills = 185.0 * w_steppe
        + 255.0 * w_desert
        + 330.0 * forest
        + 395.0 * w_karst
        + 340.0 * badlands
        + 32.0 * marsh;
    if foothills > 0.0 && w_plains < 0.5 {
        let belt = noise.get(x / 1780.0 + 41.7, z / 2150.0 - 12.9);
        if belt > 0.18 {
            let spine = noise.get(x / 530.0 + 2.4, z / 710.0 - 14.3);
            let ridge = (1.0 - spine.abs()).powi(2);
            base += foothills
                * smoothstep(belt, 0.18, 0.55)
                * (0.35 + 0.65 * ridge)
                * (1.0 - smoothstep(w_plains, 0.0, 0.5));
        }
    }
    let height = base + relief + transition + feature + roughness * (2.4 * patch + fine) - erosion;
    let exposure = patch + 0.32 * fine;
    let bank = drainage.valley * runoff * (1.0 - smoothstep(height, 115.0, 145.0));
    let soil = climate.soil + 0.055 * exposure + 0.045 * bank;
    let snowline = 910.0 + 410.0 * climate.temperature + 65.0 * exposure;
    let surface = if biome == Biome::Volcanic {
        let fissure = noise.get(x / 96.0 + 0.23 * patch, z / 138.0 - 7.5).abs();
        if feature > 410.0 && fissure < 0.045 + 0.025 * exposure {
            Surface::SolidMagma
        } else if feature > 180.0 && (fissure < 0.10 || exposure > 0.27) {
            Surface::Obsidian
        } else if exposure < -0.17 {
            Surface::Ash
        } else {
            Surface::Basalt
        }
    } else if mesa_active {
        if exposure > 0.0 {
            Surface::Sandstone
        } else {
            Surface::Bare
        }
    } else if w_karst > 0.36 + 0.18 * exposure {
        let outcrop = limestone + 22.0 * exposure + 12.0 * w_karst;
        if outcrop > 28.0 {
            Surface::Limestone
        } else if outcrop > 10.0 {
            Surface::WeatheredLimestone
        } else if limestone < -12.0 {
            Surface::Gravel
        } else if exposure < -0.18 {
            Surface::SandySoil
        } else {
            Surface::DryGrass
        }
    } else if badlands > 0.44 + 0.20 * exposure {
        if channel > 0.93 {
            Surface::Gravel
        } else if channel > 0.18 || exposure > 0.22 {
            Surface::Terracotta
        } else {
            Surface::RedSand
        }
    } else if marsh > 0.43 + 0.22 * exposure {
        if channel > 0.75 {
            Surface::Clay
        } else if channel > 0.28 || exposure < -0.12 {
            Surface::Mud
        } else if exposure > 0.16 {
            Surface::Moss
        } else {
            Surface::Grass
        }
    } else if forest > 0.40 && channel > 0.9 {
        Surface::Gravel
    } else if forest > 0.40 && exposure < -0.32 {
        Surface::Moss
    } else if ice_cover > 0.65 && height > snowline - 110.0 {
        Surface::Ice
    } else if w_alpine > 0.45 && height > snowline && exposure < 0.33 {
        Surface::Snow
    } else if w_alpine > 0.62 || (w_alpine > 0.35 && exposure > 0.26) {
        Surface::Granite
    } else if soil < 0.28 && w_desert > 0.38 {
        Surface::Sand
    } else if soil < 0.32 && w_desert + w_steppe + badlands > 0.40 {
        Surface::SandySoil
    } else if soil < 0.45 {
        Surface::DryGrass
    } else if soil < 0.55 {
        Surface::PrairieGrass
    } else {
        Surface::Grass
    };
    let cave_policy = match biome {
        Biome::Volcanic => CavePolicy::Disabled,
        Biome::Alpine => CavePolicy::UndergroundOnly { min_cover: 32 },
        Biome::Desert if mesa_active => CavePolicy::Allowed,
        Biome::Desert => CavePolicy::UndergroundOnly { min_cover: 24 },
        Biome::Plains
        | Biome::Karst
        | Biome::Steppe
        | Biome::Forest
        | Biome::Marsh
        | Biome::Badlands => CavePolicy::Allowed,
    };
    let habitat = if surface.supports_grass() {
        habitat(climate, noise, x, z, height, feature)
    } else {
        Habitat::default()
    };
    BiomeSample {
        height,
        surface,
        cave_policy,
        biome,
        habitat,
        drainage,
    }
}

// 先求气候适生度，再扣除高海拔、岩坡与冠层占用，最后由各物种采样。
fn habitat(climate: Climate, noise: &Perlin, x: f32, z: f32, height: f32, feature: f32) -> Habitat {
    let weights = climate.weights;
    let plains = weights.get(Biome::Plains);
    let karst = weights.get(Biome::Karst);
    let steppe = weights.get(Biome::Steppe);
    let forest = weights.get(Biome::Forest);
    let marsh = weights.get(Biome::Marsh);
    let moisture = smoothstep(climate.soil, 0.27, 0.64) * (1.0 - 0.85 * karst);
    let shelter = (1.0 - smoothstep(height, 155.0, 225.0)) * (1.0 - smoothstep(feature, 2.0, 8.0));
    let grove = noise.get(x / WOODLAND_SCALE + 19.7, z / WOODLAND_SCALE - 5.3);
    let woodland = smoothstep(grove, -0.34, 0.25).max(0.78 * forest);
    let trees = (plains * PLAINS_TREES
        + karst * KARST_TREES
        + steppe * STEPPE_TREES
        + forest
        + 0.18 * marsh)
        * moisture
        * shelter
        * woodland;
    let exposure = noise.get(x / MEADOW_SCALE - 12.7, z / MEADOW_SCALE + 21.3);
    let meadow = smoothstep(exposure, -0.45, 0.35) * (1.0 - trees);
    let grass = moisture * (0.12 + 0.50 * meadow);
    let lavender =
        moisture * shelter * (plains + 0.25 * karst + 0.15 * steppe) * (1.0 - woodland * 0.9);
    let dry = 1.0 - smoothstep(climate.soil, 0.28, 0.63);
    let grass_color = [0.10 + dry * 0.32, 0.23 + dry * 0.09, 0.038 + dry * 0.08];
    Habitat {
        trees,
        grass,
        lavender,
        grass_color,
    }
}

fn plains_base(noise: &Perlin, persistence: f32, x: f32, z: f32) -> f32 {
    let rolling = noise.fbm(
        x / PLAINS.scale + 8.7,
        z / PLAINS.scale - 4.3,
        2,
        2.0,
        persistence,
    );
    let detail = noise.fbm(
        x / PLAINS.detail_scale - 13.1,
        z / PLAINS.detail_scale + 21.6,
        2,
        2.0,
        persistence,
    );
    let basin = smoothstep(
        noise.get(x / BASIN_SCALE - 71.3, z / BASIN_SCALE + 33.7),
        0.18,
        0.55,
    );
    PLAINS.elevation + PLAINS.amplitude * rolling + PLAINS.detail_amplitude * detail
        - BASIN_DEPTH * basin
}

fn steppe_base(noise: &Perlin, persistence: f32, x: f32, z: f32) -> f32 {
    let rolling = noise.fbm(
        x / STEPPE_RELIEF.scale + 21.4,
        z / STEPPE_RELIEF.scale - 6.8,
        2,
        2.0,
        persistence,
    );
    let detail = noise.get(
        x / STEPPE_RELIEF.detail_scale - 7.5,
        z / STEPPE_RELIEF.detail_scale + 18.2,
    );
    let swale = smoothstep(
        noise.get(x / STEPPE_SWALE_SCALE + 41.2, z / STEPPE_SWALE_SCALE - 17.8),
        0.18,
        0.52,
    );
    STEPPE_RELIEF.elevation
        + STEPPE_RELIEF.amplitude * rolling
        + STEPPE_RELIEF.detail_amplitude * detail
        - STEPPE_SWALE_DEPTH * swale
}

fn desert_base(noise: &Perlin, persistence: f32, x: f32, z: f32) -> f32 {
    let swell = noise.fbm(
        x / DESERT.scale + 17.2,
        z / DESERT.scale - 9.8,
        2,
        2.0,
        persistence,
    );
    let detail = noise.get(
        x / DESERT.detail_scale + 26.4,
        z / DESERT.detail_scale - 5.3,
    );
    DESERT.elevation + DESERT.amplitude * swell + DESERT.detail_amplitude * detail
}

fn dunes(seed: u32, noise: &Perlin, x: f32, z: f32) -> f32 {
    let (sin, cos) = axis(seed, 0x91d4_3b27);
    let across = x * cos + z * sin;
    let along = -x * sin + z * cos;
    let phase =
        across / DUNE_WAVELENGTH + 0.38 * noise.get(across / 230.0 + 12.3, along / 520.0 - 8.6);
    let p = phase - phase.floor();
    let ridge = if p < DUNE_CREST {
        smoothstep(p, 0.0, DUNE_CREST)
    } else {
        1.0 - smoothstep(p, DUNE_CREST, 1.0)
    };
    let amplitude = 0.72 + 0.28 * noise.get(x / 420.0 + 7.2, z / 420.0 - 33.9);
    ridge * amplitude * DUNE_HEIGHT
}

fn karst_base(noise: &Perlin, persistence: f32, x: f32, z: f32) -> f32 {
    let swell = noise.fbm(
        x / KARST.scale - 31.6,
        z / KARST.scale + 64.8,
        2,
        2.0,
        persistence,
    );
    let detail = noise.get(x / KARST.detail_scale + 11.4, z / KARST.detail_scale - 22.7);
    KARST.elevation + KARST.amplitude * swell + KARST.detail_amplitude * detail
}

// A shared folded limestone bed is incised along two families of joints.
// The same fractures control exposed rock, gullies and closed depressions.
fn karst(noise: &Perlin, x: f32, z: f32, rain: f32) -> f32 {
    let fold = noise.fbm(x / 450.0 + 12.8, z / 450.0 - 7.9, 3, 2.0, 0.5);
    let u = 0.8 * x + 0.6 * z + 95.0 * fold;
    let v = 0.8 * z - 0.6 * x + 46.0 * fold;
    let joint = noise.get(u / 105.0 - 21.3, v / 330.0 + 17.6).abs();
    let cross = noise.get(u / 260.0 + 7.4, v / 128.0 - 31.1).abs();
    let groove = 1.0 - smoothstep(joint, 0.012, 0.25);
    let ravine = 1.0 - smoothstep(cross, 0.018, 0.19);
    let sink = groove * ravine;
    let erosion = (33.0 * groove + 19.0 * ravine + 20.0 * sink) * (0.65 + 0.65 * rain);
    let flutes = noise.get(u / 18.0, v / 56.0).abs();
    let bed = 32.0 + 39.0 * fold - erosion + 11.0 * flutes;
    let layer = bed / 8.0;
    let fraction = layer - layer.floor();
    bed + 2.8 * (smoothstep(fraction, 0.24, 0.76) - fraction)
}

fn alpine_base(noise: &Perlin, persistence: f32, x: f32, z: f32) -> f32 {
    let broad = noise.fbm(
        x / ALPINE.scale + 29.4,
        z / ALPINE.scale - 11.6,
        2,
        2.0,
        persistence,
    );
    let spine = noise.get(
        x / ALPINE.detail_scale - 8.2,
        z / ALPINE.detail_scale + 15.9,
    );
    let ridge = (1.0 - spine.abs()).powi(2);
    ALPINE.elevation + ALPINE.amplitude * broad + ALPINE.detail_amplitude * ridge
}

fn alpine_valley(seed: u32, noise: &Perlin, x: f32, z: f32) -> (f32, f32) {
    let wx = x + 420.0 * noise.get(x / 2200.0 + 14.8, z / 2200.0 - 27.1);
    let wz = z + 420.0 * noise.get(x / 2500.0 - 33.6, z / 2500.0 + 6.4);
    let (sin, cos) = axis(seed, 0xd591_3e18);
    let across = wx * cos + wz * sin;
    let along = wz * cos - wx * sin;
    // 主谷沿山系贯通，支谷向主谷汇合，分水岭保留尖锐山脊。
    let bend = noise.get(across / 2900.0, along / 1900.0) * 680.0;
    let fold = ((across + bend) / VALLEY_SCALE).rem_euclid(1.0);
    let flank = 2.0 * fold.min(1.0 - fold);
    let branch = noise.get(wx / 670.0 + 7.3, wz / 870.0 - 19.4).abs();
    let incision = 0.25 * (1.0 - smoothstep(branch, 0.01, 0.39));
    let ridge = flank * smoothstep(flank, 0.0, 0.20) * (1.0 - incision);
    let floor = 218.0 + 90.0 * noise.get(wx / 1250.0, wz / 1600.0);
    (1.0 - ridge, floor)
}

fn volcanic_base(noise: &Perlin, persistence: f32, x: f32, z: f32) -> f32 {
    let swell = noise.fbm(
        x / VOLCANIC.scale + 37.6,
        z / VOLCANIC.scale - 16.3,
        2,
        2.0,
        persistence,
    );
    let detail = noise.get(
        x / VOLCANIC.detail_scale - 12.8,
        z / VOLCANIC.detail_scale + 29.5,
    );
    VOLCANIC.elevation + VOLCANIC.amplitude * swell + VOLCANIC.detail_amplitude * detail
}

fn volcanic_cones(seed: u32, noise: &Perlin, x: f32, z: f32) -> f32 {
    let (cx, cz) = (
        (x / VOLCANO_CELL).floor() as i32,
        (z / VOLCANO_CELL).floor() as i32,
    );
    let mut peak = 0.0_f32;
    let warp = 45.0 * noise.get(x / 470.0, z / 590.0);
    for dz in -1..=1 {
        for dx in -1..=1 {
            let cone = cone_height(seed, cx + dx, cz + dz, x + warp, z - warp);
            peak = peak.max(cone);
        }
    }
    let flutes = noise.get(x / 146.0 + 6.3, z / 196.0 - 11.7).abs();
    peak * (1.0 - 0.11 * flutes)
}

fn cone_height(seed: u32, cx: i32, cz: i32, x: f32, z: f32) -> f32 {
    let hash = cell_hash(seed ^ VOLCANO_SEED, cx, cz);
    let jitter = |bits: u32| 0.25 + ((hash >> bits) & 255u32) as f32 / 510.0;
    let center_x = (cx as f32 + jitter(8)) * VOLCANO_CELL;
    let center_z = (cz as f32 + jitter(16)) * VOLCANO_CELL;
    let radius =
        CONE_RADIUS.0 + ((hash >> 24) & 31u32) as f32 * ((CONE_RADIUS.1 - CONE_RADIUS.0) / 31.0);
    let distance = (x - center_x).hypot(z - center_z);
    if distance >= radius {
        return 0.0;
    }
    let height =
        CONE_HEIGHT.0 + ((hash >> 20) & 15u32) as f32 * ((CONE_HEIGHT.1 - CONE_HEIGHT.0) / 15.0);
    let t = 1.0 - distance / radius;
    let rim = radius * 0.22;
    let cone = height * t * (0.65 + 0.35 * t);
    let r = distance / rim;
    if r >= 1.65 {
        return cone;
    }
    // 环壁内侧陡降，外侧汇入山坡。倾斜和缺口朝向由各自的火山中心决定。
    let (sin, cos) = axis(hash, 0x718b_4f21);
    let along = ((x - center_x) * cos + (z - center_z) * sin) / rim;
    let across = ((z - center_z) * cos - (x - center_x) * sin) / rim;
    let wall = smoothstep(r, 0.46, 1.0);
    let tilt = 0.075 * along;
    let breach = smoothstep(-along, 0.46, 0.94) * (1.0 - smoothstep(across.abs(), 0.05, 0.36));
    let damage = 0.04 + 0.19 * (hash & 255) as f32 / 255.0;
    let crater = height * (0.83 + tilt - CRATER_DEPTH_RATIO * (1.0 - wall) - damage * breach);
    crater + (cone - crater) * smoothstep(r, 1.0, 1.65)
}

fn axis(seed: u32, salt: u32) -> (f32, f32) {
    let mixed = (seed ^ salt).wrapping_mul(0x9e37_79b9);
    let angle = (mixed >> 8) as f32 / (1u32 << 24) as f32 * std::f32::consts::TAU;
    angle.sin_cos()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steppe_has_an_independent_climate_region_and_profile() {
        let noise = Perlin::new(42);
        let mut counts = [0usize; climate::BIOME_COUNT];
        for z in (-12288..12288).step_by(64) {
            for x in (-12288..12288).step_by(64) {
                let weights = climate::weights(&noise, x as f32, z as f32);
                counts[weights.dominant().0.index()] += 1;
            }
        }
        for biome in Biome::ALL {
            assert!(counts[biome.index()] > 0, "{biome:?} missing");
        }
        let (x, z) = (-2816.0, -8192.0);
        let weights = climate::weights(&noise, x, z);
        assert_eq!(weights.dominant().0, Biome::Steppe);
        let steppe = sample(42, &noise, 0.5, None, x, z);
        assert_eq!(steppe.biome, Biome::Steppe);
        assert_eq!(steppe.surface, Surface::DryGrass);
        assert!(steppe.habitat.grass > 0.0 && steppe.habitat.trees < 0.5);
        let desert = sample(42, &noise, 0.5, Some(Biome::Desert), x, z);
        assert_eq!(desert.biome, Biome::Desert);
        assert!(desert.habitat.grass == 0.0 && desert.habitat.trees == 0.0);
    }

    #[test]
    fn transition_profiles_have_independent_fades_and_intermediate_relief() {
        assert!(DUNES.contribution(0.4) > 0.0);
        assert!(VALLEYS.contribution(0.4) > 0.0);
        assert_eq!(KARST_RELIEF.contribution(0.4), 0.0);
        assert_eq!(MESA.contribution(0.4), 0.0);
        assert_eq!(CONES.contribution(0.4), 0.0);
        for fade in [DUNES, MESA, KARST_RELIEF, VALLEYS, CONES] {
            assert_eq!(fade.contribution(fade.start), 0.0);
            assert_eq!(fade.contribution(1.0), 1.0);
        }
        let noise = Perlin::new(42);
        let (x, z) = (11328.0, -12224.0);
        let weights = climate::weights(&noise, x, z);
        let dry = weights.get(Biome::Desert);
        assert!((0.45..0.55).contains(&dry));
        let steppe = sample(42, &noise, 0.5, None, x, z);
        let simple_mix = weights.get(Biome::Plains) * plains_base(&noise, 0.5, x, z)
            + weights.get(Biome::Steppe) * steppe_base(&noise, 0.5, x, z)
            + dry * desert_base(&noise, 0.5, x, z)
            + DUNES.contribution(dry) * dunes(42, &noise, x, z);
        assert!((steppe.height - simple_mix).abs() > 0.01);
        assert_eq!(steppe.surface, Surface::SandySoil);
        assert_eq!(steppe.habitat.trees, 0.0);
    }

    #[test]
    fn karst_has_dry_rock_beds_and_incised_valleys() {
        let noise = Perlin::new(42);
        let mut rock = 0;
        let mut lowest = f32::MAX;
        let mut highest = f32::MIN;
        for z in (-512..512).step_by(8) {
            for x in (-512..512).step_by(8) {
                let site = sample(42, &noise, 0.5, Some(Biome::Karst), x as f32, z as f32);
                assert!(!matches!(
                    site.surface,
                    Surface::Grass | Surface::PrairieGrass
                ));
                rock += usize::from(matches!(
                    site.surface,
                    Surface::Limestone | Surface::WeatheredLimestone
                ));
                highest = highest.max(site.height);
                lowest = lowest.min(site.height);
            }
        }
        assert!(rock > 128 * 128 / 2);
        assert!(highest - lowest > 55.0);
    }

    #[test]
    fn biome_samples_are_deterministic() {
        let noise = Perlin::new(42);
        let first = sample(42, &noise, 0.5, None, 123.0, -456.0);
        let again = sample(42, &noise, 0.5, None, 123.0, -456.0);
        assert_eq!(first.height, again.height);
        assert_eq!(first.surface, again.surface);
        assert_eq!(first.biome, again.biome);
        assert_eq!(first.cave_policy, again.cave_policy);
    }
}

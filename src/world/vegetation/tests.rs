use super::*;
use std::collections::HashSet;

fn tiny_field_source() -> (PlantSource, FeatureKey) {
    let mut source = PlantSource::empty(42)
        .with_support(SupportProfile::flat(80.0))
        .add_feature(FeatureDescriptor::new(
            FeatureKey::new(
                VEGETATION_VERSION,
                42,
                Species::Lavender,
                0,
                0,
                0,
                SurfaceKind::Ground,
            ),
            [8.0, 8.0],
            [8.0, 8.0],
            0.0,
            1.0,
        ));
    let mut feature = source.features.remove(0);
    feature.shape = FeatureShape::Rect;
    feature.warp_amplitude = 0.0;
    feature.local_variation = 0.0;
    feature.update_bounds();
    source.features.push(feature);
    let key = source.features[0].key;
    (source, key)
}

#[test]
fn tiny_rect_field_reports_six_point_two_five_percent_coverage() {
    let (source, key) = tiny_field_source();
    let bounds = WorldRect::new(0.0, 0.0, 64.0, 64.0);
    let summary = source.summarize_area(SurfaceKey::ground(), bounds, 1.0);
    assert!(
        (summary.coverage() - 0.0625).abs() < 1e-6,
        "{}",
        summary.coverage()
    );
    assert!((summary.covered_area - 256.0).abs() < 1e-3);
    assert!(summary.samples >= 4096);
    assert_eq!(summary.instance_requests, 0);
    assert_eq!(summary.chunk_requests, 0);
    assert_eq!(summary.feature_keys, vec![key]);

    let center = WorldXZ::new(32.0, 32.0);
    assert_eq!(
        source.sample_point(SurfaceKey::ground(), center).density,
        0.0
    );
    let discovered = source.features_in(bounds);
    assert_eq!(discovered.len(), 1);
    assert_eq!(discovered[0].key, key, "中心点在花田外也应发现相交特征");
    let instances = source.instances_in(SurfaceKey::ground(), bounds);
    assert!(!instances.is_empty());
    assert!(instances.iter().all(|instance| {
        instance.position[0] >= 0.0
            && instance.position[0] < 16.0
            && instance.position[1] >= 0.0
            && instance.position[1] < 16.0
    }));
    for instance in &instances {
        assert!(instance.height > 0.0);
        assert!(instance.position[0] >= 0.0 && instance.position[0] < 16.0);
    }
}

#[test]
fn tiny_field_budget_truncation_is_reported() {
    let (source, _) = tiny_field_source();
    let bounds = WorldRect::new(0.0, 0.0, 64.0, 64.0);
    let summary = source.summarize_area_with_budget(SurfaceKey::ground(), bounds, 1.0, 100);
    assert!(summary.truncated);
    assert!(summary.samples <= 100);
    assert!(summary.coverage() > 0.0);
}

#[test]
fn fixture_masks_reject_road_water_rock_and_shade_canopy() {
    let source = PlantSource::fixture(42);
    let ground = SurfaceKey::ground();
    let road = WorldXZ::new(1030.0, 950.0);
    let water = WorldXZ::new(1110.0, 1070.0);
    let rock = WorldXZ::new(940.0, 1085.0);
    let canopy = WorldXZ::new(1020.0, 920.0);
    assert_eq!(source.sample_point(ground, road).density, 0.0);
    assert_eq!(source.sample_point(ground, water).density, 0.0);
    assert_eq!(source.sample_point(ground, rock).density, 0.0);
    let canopy_density = source.sample_point(ground, canopy).density;
    assert!(
        canopy_density > 0.0 && canopy_density < 0.15,
        "{canopy_density}"
    );

    let bounds = WorldRect::from_center_radius([1024.0, 1024.0], [260.0, 210.0]);
    let instances = source.instances_in(ground, bounds);
    assert!(!instances.is_empty());
    for instance in &instances {
        let p = WorldXZ::new(instance.position[0], instance.position[1]);
        assert!(!inside_road(p), "instance on road: {:?}", p);
        assert!(!inside_ellipse(p, [1110.0, 1070.0], [45.0, 30.0]), "water");
        assert!(!inside_ellipse(p, [940.0, 1085.0], [32.0, 26.0]), "rock");
        assert!(
            source.sample_point(ground, p).density > 0.0,
            "instance at zero density: {p:?}"
        );
    }
    let keys: HashSet<_> = instances.iter().map(|instance| instance.key).collect();
    assert_eq!(keys.len(), instances.len(), "实例键不应重复");
}

fn inside_road(point: WorldXZ) -> bool {
    let (a, b) = ([880.0f32, 900.0], [1180.0f32, 1000.0]);
    let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
    let t = (((point.x - a[0]) * dx + (point.z - a[1]) * dz) / (dx * dx + dz * dz)).clamp(0.0, 1.0);
    let px = a[0] + dx * t;
    let pz = a[1] + dz * t;
    (point.x - px).powi(2) + (point.z - pz).powi(2) <= 25.0
}

fn inside_ellipse(point: WorldXZ, center: [f32; 2], radii: [f32; 2]) -> bool {
    ((point.x - center[0]) / radii[0]).powi(2) + ((point.z - center[1]) / radii[1]).powi(2) <= 1.0
}

#[test]
fn island_above_field_keeps_ground_layer_and_rejects_wrong_layer() {
    let source = PlantSource::fixture(42);
    let point = WorldXZ::new(1060.0, 1040.0);
    let ground_y = source.support.ground_height(point.x, point.z);
    let island_y = source.support.island_surface_y(point.x, point.z).unwrap();
    assert!(island_y > ground_y + 100.0);
    assert!(source.sample_point(SurfaceKey::ground(), point).density > 0.0);
    assert_eq!(
        source
            .sample_point(SurfaceKey::floating_island(island_y as u16), point)
            .density,
        0.0
    );
    assert_eq!(
        source
            .sample_point(SurfaceKey::cave_ceiling(ground_y as u16 + 20), point)
            .density,
        0.0
    );
    let wrong_ground = SurfaceKey {
        kind: SurfaceKind::Ground,
        top_y: island_y as u16,
    };
    assert_eq!(source.sample_point(wrong_ground, point).density, 0.0);
    let bounds = WorldRect::from_center_radius([point.x, point.z], [8.0, 8.0]);
    assert!(
        source
            .instances_in(SurfaceKey::floating_island(island_y as u16), bounds)
            .is_empty()
    );
    assert!(!source.instances_in(SurfaceKey::ground(), bounds).is_empty());
}

#[test]
fn natural_meadows_share_the_tree_habitat_and_reject_barren_ground() {
    let terrain = crate::world::terrain::Terrain::new(
        crate::world::terrain::TerrainConfig::from_seed(42),
    );
    let source = PlantSource::on_terrain(42, terrain.clone());
    let ground = SurfaceKey::ground();
    let desert = WorldRect::from_center_radius([-5760.0, -8192.0], [24.0, 24.0]);
    assert!(source.instances_in(ground, desert).is_empty());
    assert_eq!(source.summarize_area(ground, desert, 8.0).coverage(), 0.0);

    let region = WorldRect::from_center_radius([-2816.0, -8192.0], [900.0, 900.0]);
    let mut found = [false; 2];
    for field in source.features_in(region) {
        let bounds = WorldRect::from_center_radius(field.center, [32.0, 32.0]);
        let plants = source.instances_in(ground, bounds);
        for plant in plants {
            let [x, z] = plant.position;
            let (height, habitat) = terrain.plant_site(x.floor(), z.floor()).unwrap();
            match plant.key.species {
                Species::Grass => {
                    assert!(habitat.grass > 0.0 && plant.feature.is_none());
                    found[0] = true;
                }
                Species::Lavender => {
                    assert!(habitat.lavender > 0.0 && plant.feature.is_some());
                    if !found[1] {
                        println!("lavender at {x},{height},{z}");
                    }
                    found[1] = true;
                }
            }
        }
        if found == [true, true] {
            break;
        }
    }
    assert_eq!(found, [true, true]);
}

#[test]
fn natural_features_are_seed_stable_and_work_at_negative_coordinates() {
    let source = PlantSource::natural(42);
    let bounds = WorldRect::new(-768.0, -768.0, 256.0, 256.0);
    let features = source.features_in(bounds);
    assert!(!features.is_empty());
    assert!(features.windows(2).all(|pair| pair[0].key < pair[1].key));
    assert!(features.iter().any(|feature| feature.key.region_x < 0));
    assert!(
        features
            .iter()
            .all(|feature| feature.key.seed == 42 && feature.key.surface == SurfaceKind::Ground)
    );

    let feature = features
        .iter()
        .find(|feature| feature.key.region_x < 0 && feature.key.region_z < 0)
        .unwrap();
    let query = WorldRect::new(
        feature.bounds.min_x,
        feature.bounds.min_z,
        feature.bounds.min_x + 32.0,
        feature.bounds.min_z + 32.0,
    );
    assert!(
        !query.contains(WorldXZ::new(feature.center[0], feature.center[1])),
        "查询矩形应不包含花田中心"
    );
    let discovered = source.features_in(query);
    assert!(discovered.iter().any(|item| item.key == feature.key));
    let a = source.summarize_area(SurfaceKey::ground(), query, 4.0);
    assert_eq!(
        a.feature_keys,
        discovered.iter().map(|f| f.key).collect::<Vec<_>>()
    );
    let reloaded = PlantSource::natural(42);
    let b = reloaded.summarize_area(SurfaceKey::ground(), query, 4.0);
    assert_eq!(a.coverage().to_bits(), b.coverage().to_bits());
    assert_eq!(a.covered_area.to_bits(), b.covered_area.to_bits());
    assert_eq!(a.samples, b.samples);
}

#[test]
fn main_field_summary_matches_exact_mask_and_merged_children() {
    let source = PlantSource::fixture(42);
    let bounds = WorldRect::new(768.0, 768.0, 1280.0, 1280.0);
    let ground = SurfaceKey::ground();
    let footprint = 16.0;
    let cold = source.summarize_area(ground, bounds, footprint);
    assert!(cold.coverage() > 0.0);
    assert_eq!(cold.instance_requests, 0);
    assert_eq!(cold.chunk_requests, 0);
    assert!(!cold.truncated);
    assert!(cold.samples > 0);
    assert!(
        cold.feature_keys
            .iter()
            .any(|key| key == &fixture_feature(42).key)
    );

    let halves = [
        WorldRect::new(768.0, 768.0, 1024.0, 1024.0),
        WorldRect::new(1024.0, 768.0, 1280.0, 1024.0),
        WorldRect::new(768.0, 1024.0, 1024.0, 1280.0),
        WorldRect::new(1024.0, 1024.0, 1280.0, 1280.0),
    ];
    let parts: Vec<_> = halves
        .iter()
        .map(|bounds| source.summarize_area(ground, *bounds, footprint))
        .collect();
    let hot = VegetationSummary::merge(&parts);
    assert!((hot.area - cold.area).abs() < 1e-3);
    assert!((hot.coverage() - cold.coverage()).abs() < 1e-5);
    assert_eq!(hot.samples, cold.samples);
    assert_eq!(hot.feature_keys, cold.feature_keys);

    let features = source.features_in(bounds);
    let reference = reference_coverage(&source, &features, bounds, 32, 8);
    assert!(
        (cold.coverage() - reference).abs() <= 0.05,
        "cold {} reference {}",
        cold.coverage(),
        reference
    );
    assert!(
        (hot.coverage() - reference).abs() <= 0.05,
        "hot {} reference {}",
        hot.coverage(),
        reference
    );

    let mut summary_mask = Vec::with_capacity(32 * 32);
    let mut reference_mask = Vec::with_capacity(32 * 32);
    let cell = 16.0;
    for gz in 0..32 {
        for gx in 0..32 {
            let rect = WorldRect::new(
                768.0 + gx as f32 * cell,
                768.0 + gz as f32 * cell,
                768.0 + (gx + 1) as f32 * cell,
                768.0 + (gz + 1) as f32 * cell,
            );
            let summary = source.summarize_area(ground, rect, cell);
            summary_mask.push(summary.coverage() >= 0.25);
            reference_mask.push(reference_cell(&source, &features, rect, 8) >= 0.25);
        }
    }
    let intersection = summary_mask
        .iter()
        .zip(&reference_mask)
        .filter(|(a, b)| **a && **b)
        .count();
    let union = summary_mask
        .iter()
        .zip(&reference_mask)
        .filter(|(a, b)| **a || **b)
        .count();
    let iou = intersection as f32 / union.max(1) as f32;
    assert!(
        iou >= 0.90,
        "IoU {iou}, intersection {intersection}, union {union}"
    );
}

fn reference_coverage(
    source: &PlantSource,
    features: &[FeatureDescriptor],
    bounds: WorldRect,
    cells: usize,
    samples_per_axis: usize,
) -> f32 {
    let mut total = 0.0f32;
    let mut count = 0usize;
    let cell_w = bounds.width() / cells as f32;
    let cell_h = bounds.depth() / cells as f32;
    for gz in 0..cells {
        for gx in 0..cells {
            let rect = WorldRect::new(
                bounds.min_x + gx as f32 * cell_w,
                bounds.min_z + gz as f32 * cell_h,
                bounds.min_x + (gx + 1) as f32 * cell_w,
                bounds.min_z + (gz + 1) as f32 * cell_h,
            );
            total += reference_cell(source, features, rect, samples_per_axis);
            count += 1;
        }
    }
    total / count as f32
}

fn reference_cell(
    source: &PlantSource,
    features: &[FeatureDescriptor],
    rect: WorldRect,
    samples_per_axis: usize,
) -> f32 {
    let mut sum = 0.0f32;
    let mut count = 0usize;
    for iz in 0..samples_per_axis {
        for ix in 0..samples_per_axis {
            let x = rect.min_x + (ix as f32 + 0.5) / samples_per_axis as f32 * rect.width();
            let z = rect.min_z + (iz as f32 + 0.5) / samples_per_axis as f32 * rect.depth();
            let point = WorldXZ::new(x, z);
            sum += source
                .sample_point_with(SurfaceKey::ground(), point, features)
                .coverage;
            count += 1;
        }
    }
    sum / count as f32
}

#[test]
#[ignore = "release-mode vegetation summary timing experiment"]
fn vegetation_summary_benchmark() {
    use std::time::Instant;
    const RUNS: usize = 80;
    let source = PlantSource::fixture(42);
    let bounds = WorldRect::new(768.0, 768.0, 1280.0, 1280.0);
    let mut micros = Vec::with_capacity(RUNS);
    for _ in 0..RUNS {
        let start = Instant::now();
        let summary = source.summarize_area(SurfaceKey::ground(), bounds, 8.0);
        std::hint::black_box(summary);
        micros.push(start.elapsed().as_secs_f64() * 1_000_000.0);
    }
    micros.sort_by(f64::total_cmp);
    let p = |p: f64| micros[((p * RUNS as f64).ceil() as usize - 1).min(RUNS - 1)];
    let instances_start = Instant::now();
    let instances = source.instances_in(SurfaceKey::ground(), bounds);
    let instances_ms = instances_start.elapsed().as_secs_f64() * 1000.0;
    eprintln!(
        "vegetation summary: p50={:.1}us p95={:.1}us samples={}; instances={} in {:.2}ms",
        p(0.50),
        p(0.95),
        source
            .summarize_area(SurfaceKey::ground(), bounds, 8.0)
            .samples,
        instances.len(),
        instances_ms
    );
}

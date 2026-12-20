use super::*;
use crate::render::sky::CloudDeck;

fn weather(coverage: f32, environment: [f32; 4]) -> Weather {
    Weather {
        ground: 0.0,
        fog: 0.0,
        overcast: 0.0,
        rain: 0.0,
        clouds: [
            CloudDeck::default(),
            CloudDeck {
                base: CLOUD_BASE,
                coverage,
                thickness: 360.0,
            },
            CloudDeck::default(),
        ],
        cloud_environment: environment,
    }
}

fn blocks(cluster: &CloudCluster, lod: ClusterLod) -> Vec<CloudBlock> {
    let mut out = Vec::new();
    boxes_for(cluster, lod, |block| out.push(block));
    out
}

#[test]
fn catalog_is_deterministic_world_seeded_and_makes_large_clusters() {
    let recipe = weather(0.75, [0.80, 0.68, 0.55, 0.62]);
    let a = generate_clusters(&recipe, 42);
    let b = generate_clusters(&recipe, 42);
    assert_eq!(a, b);
    assert_ne!(a, generate_clusters(&recipe, 43));
    assert!(a.iter().any(|cluster| cluster.kind == ClusterKind::Tower));
    assert!(a.iter().any(|cluster| cluster.kind == ClusterKind::Bank));
    assert!(a.iter().all(|cluster| {
        cluster.center.is_finite()
            && cluster.half_extent.x >= 560.0
            && cluster.half_extent.y >= 400.0
            && cluster.rise >= 120.0
            && cluster.rise <= 900.0
            && (0.80..=0.94).contains(&cluster.density)
            && cluster.min_y() >= CLOUD_BASE
            && cluster.max_y() <= CLOUD_BASE + 48.0 + 900.0
    }));
}

#[test]
fn dry_air_suppresses_towers_that_moist_convection_allows() {
    let dry = generate_clusters(&weather(0.22, [0.497, 0.113, 0.687, 0.557]), 42);
    let moist = generate_clusters(&weather(0.75, [0.95, 0.72, 0.48, 0.68]), 42);
    assert!(!dry.iter().any(|cluster| cluster.kind == ClusterKind::Tower));
    assert!(
        !dry.is_empty(),
        "dry weather still keeps low stratiform banks"
    );
    assert!(
        moist
            .iter()
            .any(|cluster| cluster.kind == ClusterKind::Tower)
    );
}

#[test]
fn more_weather_coverage_keeps_existing_clusters_and_adds_more() {
    let thin = generate_clusters(&weather(0.20, [0.5, 0.4, 0.5, 0.5]), 9);
    let dense = generate_clusters(&weather(0.86, [0.5, 0.4, 0.5, 0.5]), 9);
    assert!(thin.len() < dense.len());
    let dense_keys: std::collections::HashSet<_> = dense
        .iter()
        .map(|cluster| {
            (
                cluster.shape_seed,
                cluster.center.x.to_bits(),
                cluster.center.y.to_bits(),
            )
        })
        .collect();
    assert!(thin.iter().all(|cluster| dense_keys.contains(&(
        cluster.shape_seed,
        cluster.center.x.to_bits(),
        cluster.center.y.to_bits()
    ))));
}

#[test]
fn projected_size_selects_lod_with_hysteresis() {
    let radius = 1000.0;
    let focal = 100.0;
    assert_eq!(select_lod(radius, 800.0, focal, None), ClusterLod::Detailed);
    assert_eq!(select_lod(radius, 1800.0, focal, None), ClusterLod::Merged);
    assert_eq!(select_lod(radius, 4000.0, focal, None), ClusterLod::Coarse);

    // 96 px 低于进入细档的 104 px，但高于细档降出的 88 px。
    assert_eq!(
        select_lod(radius, radius * focal / 96.0, focal, None),
        ClusterLod::Merged
    );
    assert_eq!(
        select_lod(
            radius,
            radius * focal / 96.0,
            focal,
            Some(ClusterLod::Detailed)
        ),
        ClusterLod::Detailed
    );
    // 66 px 低于重新进入细档的 104 px，但高于中档降出的 33 px。
    assert_eq!(
        select_lod(
            radius,
            radius * focal / 66.0,
            focal,
            Some(ClusterLod::Detailed)
        ),
        ClusterLod::Merged
    );
    // 36 px 在默认阈值下仍是中档；降到 35 px 时，已在中档的云团继续保留中档。
    assert_eq!(
        select_lod(
            radius,
            radius * focal / 35.0,
            focal,
            Some(ClusterLod::Merged)
        ),
        ClusterLod::Merged
    );
}

#[test]
fn every_lod_uses_few_coarse_blocks_inside_the_same_cluster_envelope() {
    let clusters = generate_clusters(&weather(0.8, [0.9, 0.75, 0.4, 0.7]), 42);
    for kind in [ClusterKind::Tower, ClusterKind::Bank] {
        let cluster = clusters
            .iter()
            .find(|cluster| cluster.kind == kind)
            .unwrap();
        let expected = match kind {
            ClusterKind::Tower => [9, 5, 3],
            ClusterKind::Bank => [7, 4, 2],
        };
        for (lod, expected_count) in [ClusterLod::Detailed, ClusterLod::Merged, ClusterLod::Coarse]
            .into_iter()
            .zip(expected)
        {
            let parts = blocks(cluster, lod);
            assert_eq!(parts.len(), expected_count, "{kind:?} {lod:?}");
            for block in parts {
                assert!(block.center.is_finite() && block.half.is_finite());
                assert!(block.half.cmpgt(Vec3::splat(1.0)).all());
                assert!(block.center.y - block.half.y >= cluster.base_y - 0.01);
                assert!(block.center.y + block.half.y <= cluster.max_y() + 0.01);
                assert!((block.center.x - block.half.x).abs() <= cluster.half_extent.x + 0.01);
                assert!((block.center.x + block.half.x).abs() <= cluster.half_extent.x + 0.01);
                assert!((block.center.z - block.half.z).abs() <= cluster.half_extent.y + 0.01);
                assert!((block.center.z + block.half.z).abs() <= cluster.half_extent.y + 0.01);
            }
        }
        let coarse = blocks(cluster, ClusterLod::Coarse);
        let widest = coarse.iter().map(|block| block.half.x).fold(0.0, f32::max);
        assert!(widest > 250.0, "最低档也保留数百米量级的大块");
    }
}

#[test]
fn shadow_cache_projects_the_same_cluster_geometry() {
    let cluster = CloudCluster {
        center: Vec2::ZERO,
        base_y: 900.0,
        half_extent: Vec2::new(300.0, 250.0),
        rise: 400.0,
        apparent_radius: 390.0,
        kind: ClusterKind::Tower,
        density: 0.9,
        tone: 0.4,
        lean: Vec2::ZERO,
        shape_seed: 7,
    };
    let sun = Vec3::new(0.25, 0.90, 0.0).normalize();
    let size = SHADOW_SIZE as usize;
    let mut bytes = vec![255u8; size * size];
    let report = build_shadow_cache(&[cluster], 0, Vec2::ZERO, sun, 100.0, &mut bytes);
    assert!(report.boxes > 0 && report.ray_hits > 0);
    assert!(bytes.iter().any(|value| *value < 250));

    let mut repeated = vec![255u8; size * size];
    build_shadow_cache(&[cluster], 0, Vec2::ZERO, sun, 100.0, &mut repeated);
    assert_eq!(bytes, repeated);

    let mut lower = cluster;
    lower.base_y -= 120.0;
    let mut lower_bytes = vec![255u8; size * size];
    build_shadow_cache(&[lower], 0, Vec2::ZERO, sun, 100.0, &mut lower_bytes);
    assert_ne!(
        bytes, lower_bytes,
        "cloud height must move the projected shadow"
    );
}

#[test]
fn debug_modes_only_filter_observation_layers() {
    assert_eq!(CloudDebug::parse("clusters"), Some(CloudDebug::Clusters));
    assert_eq!(CloudDebug::parse("far"), Some(CloudDebug::Backdrop));
    assert_eq!(CloudDebug::parse("shadow"), Some(CloudDebug::ShadowOnly));
    assert_eq!(CloudDebug::parse("fragments"), None);
    assert!(CloudDebug::Off.renders_clusters() && CloudDebug::Off.renders_backdrop());
    assert!(!CloudDebug::Backdrop.renders_clusters() && CloudDebug::Backdrop.renders_backdrop());
    assert!(CloudDebug::Clusters.renders_clusters() && !CloudDebug::Clusters.renders_backdrop());
    assert!(
        !CloudDebug::ShadowOnly.renders_clusters() && !CloudDebug::ShadowOnly.renders_backdrop()
    );
}

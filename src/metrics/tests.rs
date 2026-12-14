    use super::*;

    #[test]
    fn iso8601_matches_known_utc_timestamps() {
        assert_eq!(iso8601(0), "1970-01-01T00:00:00Z");
        // 2026-12-08T10:07:17Z
        assert_eq!(iso8601(1_796_724_437), "2026-12-08T10:07:17Z");
        assert_eq!(iso8601(1_709_164_800), "2024-02-29T00:00:00Z");
    }

    #[test]
    fn one_second_aggregates_into_a_single_row() {
        let dir = std::env::temp_dir().join(format!(
            "minecraft-metrics-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut metrics = Metrics::create_with_metadata(
            &dir,
            "cpu",
            "gpu",
            &[("resolution", "1920x1080".to_string())],
        )
        .unwrap();
        let frame = Frame {
            frame_ms: 20.0,
            render_ms: 4.0,
            cull_ms: 1.0,
            upload_bytes: 100,
            triangles: 1000,
            gpu: [0.5, 0.1, 3.0, 0.4, 0.05, 0.2],
            ..Default::default()
        };
        let mut trends = Trends::default();
        let start = trends.last;
        assert!(trends.record(start, frame, 500, 128.5).is_none());
        assert!(trends.record(start, frame, 500, 128.5).is_none());
        let acc = trends
            .record(start + std::time::Duration::from_secs(1), frame, 500, 128.5)
            .unwrap();
        let point = trends.points.back().unwrap();
        assert_eq!(
            (point.fps, point.chunks, point.memory_mb),
            (50.0, 500, 128.5)
        );
        assert!((point.gpu_ms.unwrap() - 4.25).abs() < 0.0001);
        metrics
            .write_row(
                acc,
                Row {
                    quads: 10,
                    faces: 20,
                    holes: 0,
                    vertices: 40,
                    indices: 60,
                    lod: "1x3".into(),
                    clusters: 3,
                    mode: "TEXTURED",
                    hiz: true,
                    shadows: true,
                    vsync: false,
                    generation_lod: false,
                    detail: 16,
                    distance: 96,
                    loaded: 500,
                    full: 300,
                    surface: 200,
                    pending: 7,
                    memory_mb: 128.5,
                    pos: [1.0, 2.0, 3.0],
                    chunk: [0, 0],
                    stream: StreamStats {
                        queue_depth: 7,
                        oldest_task_ms: 12.5,
                        dropped_camera_move: 2,
                        dropped_radius_change: 1,
                        cache_hits: 3,
                        cache_misses: 1,
                        in_flight: 4,
                        io_in_flight: 2,
                        reserved_bytes: 128 * 1024,
                        max_reserved_bytes_seen: 256 * 1024,
                        dropped_stale: 0,
                        deferred_backpressure: 0,
                        cache_saves_dropped: 0,
                        io_errors: 0,
                    },
                    memory: MemoryUsage {
                        partial_clusters: 2,
                        retired_clusters: 1,
                        cluster_count: 4,
                        cpu_partial_bytes: 1024,
                        gpu_cluster_bytes: 4096,
                        gpu_bytes_estimate: 16 * 1024 * 1024,
                        pending_uploads: 1,
                        pending_upload_bytes: 2048,
                        mesh_in_flight: 2,
                        mesh_reserved_bytes: 4096,
                        mesh_reserved_peak_bytes: 8192,
                        far_tiles: 0,
                        gpu_tile_bytes: 0,
                    },
                },
            )
            .unwrap();
        let csv = fs::read_to_string(metrics.path()).unwrap();
        let metadata_line = csv.lines().position(|l| l == "# resolution=1920x1080").unwrap();
        let header_line = csv.lines().position(|l| l.starts_with("time,")).unwrap();
        assert!(metadata_line < header_line);
        let rows: Vec<_> = csv.lines().filter(|l| !l.starts_with('#')).collect();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].split(',').count(), rows[1].split(',').count());
        let cols: Vec<_> = rows[1].split(',').collect();
        assert_eq!((cols[3], cols[4], cols[6]), ("TEXTURED", "1", "0"));
        // 3 帧 × 20 ms → FPS 50
        assert_eq!((cols[10], cols[11]), ("50.0", "3"));
        // GPU 列：六个 pass + 合计
        let gpu_start = cols.len() - 7 - 34;
        assert_eq!(
            &cols[gpu_start..gpu_start + 7],
            &["0.50", "0.10", "3.00", "0.40", "0.05", "0.20", "4.25"]
        );
        let tail = &cols[cols.len() - 34..];
        assert_eq!(&tail[..3], &["20.00", "20.00", "20.00"]);
        assert_eq!(tail[7], "300");
        assert_eq!(&tail[8..11], &["7", "12.50", "2"]);
        assert_eq!(&tail[14..16], &["0.750", "2"]);
        assert_eq!(tail[20], "16.00");
        assert_eq!(&tail[29..34], &["2", "4096", "8192", "1", "2048"]);
        metrics.writer.flush().unwrap();
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn percentiles_use_nearest_rank_and_missing_samples_return_zero() {
        let values: Vec<f32> = (1..=100).map(|v| v as f32).collect();
        assert_eq!(percentiles(&values), (50.0, 95.0, 99.0));
        assert_eq!(percentiles(&[7.0]), (7.0, 7.0, 7.0));
        assert_eq!(percentiles(&[]), (0.0, 0.0, 0.0));
    }

    #[test]
    fn history_expires_and_missing_gpu_is_not_a_zero_measurement() {
        let mut trends = Trends::default();
        let start = trends.last;
        for second in 1..=Trends::SECONDS + 1 {
            let f = Frame {
                gpu: [-1.0; SPANS],
                ..Default::default()
            };
            trends.record(start + std::time::Duration::from_secs(second), f, 2, 1.0);
        }
        assert_eq!(trends.points.len(), Trends::SECONDS as usize);
        assert!(trends.points.iter().all(|p| p.gpu_ms.is_none()));
        let late = start + std::time::Duration::from_secs(300);
        trends.record(
            late,
            Frame {
                gpu: [0.0; SPANS],
                ..Default::default()
            },
            0,
            0.0,
        );
        assert_eq!(trends.points.len(), 1);
        assert_eq!(trends.points[0].gpu_ms, Some(0.0));
    }

use super::*;

#[test]
fn packed_counts_separate_zero_length_bypass_and_filtered_rays() {
    let counters = Counters {
        audit: None,
        local: vec![[64, 63, 62, 1300], [4, 3, 0, 0], [64; 4]],
        other: vec![[20 | (40 << 8), 1300, 3, 63], [0, 0, 0, 1], [0; 4]],
        lengths: vec![
            [1 | (5 << 8), 2 | (6 << 8), 3 | (7 << 8), 4 | (34 << 8)],
            [0; 4],
            [0; 4],
        ],
    };
    let s = counters.totals(false).unwrap();
    assert_eq!(s.visible, 2);
    assert_eq!((s.sun_traced, s.sun_reads, s.sun_filtered), (1, 3, 1));
    assert_eq!(s.lengths, [1, 2, 3, 4, 5, 6, 7, 34]);
    assert_eq!((s.blocked, s.local_filtered), (20, 40));
    assert_eq!((s.word_reads, s.sun_traced, s.sun_reads), (1300, 1, 3));
    assert!(s.report().contains("dda=62 bypassed=4"));
    assert!(s.report().contains("clear=2 blocked=20 filtered=40"));
}

#[test]
fn inconsistent_pixels_cannot_cancel_out_in_the_totals() {
    let mut counters = Counters {
        audit: None,
        local: vec![[1, 1, 1, 1]; 2],
        other: vec![[0, 1, 0, 1]; 2],
        lengths: vec![[0, 1, 0, 0]; 2],
    };
    assert!(counters.totals(false).is_ok());
    counters.local[0][2] = 0;
    counters.local[1][2] = 2;
    assert!(counters.totals(false).unwrap_err().contains("pixel=0"));
    counters.local = vec![[1, 1, 1, 1]; 2];
    counters.other[0][0] = 1 | (1 << 8);
    assert!(counters.totals(false).is_err());
    counters.other[0][0] = 0;
    for reads in [0, 5] {
        counters.local[0][3] = reads;
        assert!(counters.totals(false).is_err());
    }
}

#[test]
fn word_loads_are_per_ray_and_do_not_replace_voxel_counts() {
    let mut counters = Counters {
        audit: None,
        local: vec![[3, 3, 3, 8]],
        other: vec![[0, 2, 0, 1]],
        lengths: vec![[1, 2, 0, 0]],
    };
    let s = counters.totals(true).unwrap();
    assert_eq!((s.local_reads, s.word_reads), (8, 2));
    assert_eq!(s.words(), "word_reads=2 reused=6 (75.00%)");
    assert!(counters.totals(false).is_err());
    counters.other[0][3] |= 64;
    assert!(counters.totals(true).is_err());
    counters.other[0][3] = 1;
    for invalid in [0, 1, 9] {
        counters.other[0][1] = invalid;
        assert!(counters.totals(true).unwrap_err().contains("pixel=0"));
    }
    assert!(Stats::default().words().contains("n/a"));
}

#[test]
fn heatmaps_use_fixed_scales_and_distinguish_zero_work_from_background() {
    let counters = Counters {
        audit: None,
        local: vec![[0; 4], [0; 4], [64, 48, 32, 128], [64, 64, 64, 1024]],
        other: vec![[0; 4], [0, 0, 0, 1], [0, 0, 0, 1], [0, 0, 0, 1]],
        lengths: vec![[0; 4]; 4],
    };
    assert!(Heatmap::for_channel("local").is_none());
    for (name, value) in [("candidates", 1.), ("dda", 0.5), ("voxel-reads", 0.25)] {
        let rgba = Heatmap::for_channel(name).unwrap().pixels(&counters);
        assert_eq!(&rgba[0..4], [0, 0, 0, 255]);
        assert_eq!(&rgba[4..8], sequential_color(0.));
        assert_ne!(rgba[0..4], rgba[4..8]);
        assert_eq!(&rgba[8..12], sequential_color(value));
        assert_eq!(&rgba[12..16], sequential_color(1.));
    }
}

use super::{SIDE, Sample, Samples, proxy::Comparison};
use std::path::PathBuf;
use view::{
    FrameOpts,
    canvas::{BG, TEXT_ACCENT, TEXT_MAIN, draw_text, lerp_rgb, put_pixel},
    save_pixels,
};

pub(super) fn save(samples: &Samples, output: Option<PathBuf>) -> Result<(), String> {
    grid(
        [
            ("MISSING NEIGHBOR", &samples.missing, None),
            ("DEFERRED SEAM", &samples.deferred, None),
            ("JOINED L4", &samples.joined, None),
            ("REFINED L3", &samples.refined, None),
            ("TURN 180", &samples.away, None),
            ("FAULT / CAMERA CULL", &samples.fault, None),
            ("PREVIOUS MINUTE", &samples.earlier, None),
            ("NEXT MINUTE", &samples.later, None),
            (
                "MISSING / RED = LOST SHADOW",
                &samples.later_missing,
                Some(&samples.later),
            ),
        ],
        output,
        "lighting-mountain",
    )
}

pub(super) fn proxy(s: &Samples, p: &Comparison, output: Option<PathBuf>) -> Result<(), String> {
    grid(
        [
            ("MISSING / RED = LOST", &s.missing, Some(&s.joined)),
            ("PROXY / RIDGE ONLY", &p.alone, Some(&s.joined)),
            ("JOINED L4 REFERENCE", &s.joined, None),
            ("TUNNEL REFERENCE", &p.tunnel_reference, None),
            ("PROXY / LAYERS", &p.tunnel, Some(&p.tunnel_reference)),
            (
                "HEIGHT / CYAN = EXTRA",
                &p.envelope,
                Some(&p.tunnel_reference),
            ),
            ("HOLD L4 VS L3", &p.held, Some(&s.refined)),
            ("PROXY / FOUR L3", &p.refined, Some(&s.refined)),
            ("JOINED L3 REFERENCE", &s.refined, None),
        ],
        output,
        "lighting-mountain-proxy",
    )
}

fn grid(
    cells: [(&str, &Sample, Option<&Sample>); 9],
    output: Option<PathBuf>,
    name: &str,
) -> Result<(), String> {
    const GAP: usize = 20;
    const LABEL: usize = 46;
    const W: usize = 3 * SIDE + 4 * GAP;
    const H: usize = 3 * (SIDE + LABEL) + 4 * GAP;
    let mut pixels = BG.repeat(W * H);
    for (i, (name, sample, reference)) in cells.into_iter().enumerate() {
        let x = GAP + (i % 3) * (SIDE + GAP);
        let y = GAP + (i / 3) * (SIDE + LABEL + GAP);
        draw_text(&mut pixels, W, H, x, y, 2, name, TEXT_MAIN);
        let caption = format!(
            "{} S   {:.3} DEG   SHADOW {} / {}   WALL AREA {}",
            sample.time,
            sample.elevation(),
            sample.shadowed(),
            SIDE * SIDE,
            sample.seam_area
        );
        draw_text(&mut pixels, W, H, x, y + 24, 1, &caption, TEXT_ACCENT);
        for (j, &v) in sample.visibility.iter().enumerate() {
            let color = if v >= 0.5 && reference.is_some_and(|s| s.visibility[j] < 0.5) {
                [252, 106, 83, 255]
            } else if v < 0.5 && reference.is_some_and(|s| s.visibility[j] >= 0.5) {
                [46, 211, 221, 255]
            } else {
                lerp_rgb([33, 57, 86], [255, 237, 188], v)
            };
            put_pixel(&mut pixels, W, H, x + j % SIDE, y + LABEL + j / SIDE, color);
        }
    }
    save_pixels(
        pixels,
        FrameOpts {
            width: W as u32,
            height: H as u32,
            output,
        },
        format!("captures/factory/{name}.png"),
    )
}

//! Window events change the experiment; redraws only present the last completed image.
use image::{RgbaImage, imageops};

use super::options::{LocalMode, Look};
use super::{Command, Gpu, Options, SCENES, picture, replay};
use view::{Input, KeyCode, Panel};

struct Viewer {
    gpu: Gpu,
    opts: Options,
    image: RgbaImage,
}

fn capture(gpu: &Gpu, opts: &Options) -> Result<RgbaImage, String> {
    let [w, h] = opts.size;
    RgbaImage::from_raw(w, h, picture(gpu, opts)?).ok_or_else(|| "光照画面尺寸不匹配".into())
}

pub(crate) fn view(args: &[String]) -> Result<(), String> {
    let opts = Options::parse(Command::View, args)?;
    let [w, h] = opts.size;
    let gpu = Gpu::new(false)?;
    let image = capture(&gpu, &opts)?;
    replay(&opts);
    view::run_window(Viewer { gpu, opts, image }, w.max(640), h.max(420))
}

impl Panel for Viewer {
    const TITLE: &'static str = "Lighting | 1 native  2 lightmap  3 display  4 reference  5 mellow | Tab scene | [ ] channel | arrows time | P replay";

    fn tick(&mut self, _: f32) -> bool {
        false
    }

    fn draw(&self, width: u32, height: u32) -> Vec<u8> {
        if (width, height) == self.image.dimensions() {
            return self.image.as_raw().clone();
        }
        // Resizing the window must not change the camera aspect or the experiment resolution.
        let (w, h) = self.image.dimensions();
        let scale = (width as f64 / w as f64).min(height as f64 / h as f64);
        let fit = |n| ((n as f64 * scale).round() as u32).max(1);
        let (w, h) = (fit(w), fit(h));
        let scaled = imageops::resize(&self.image, w, h, imageops::FilterType::Nearest);
        let mut canvas = RgbaImage::from_pixel(width, height, image::Rgba([0, 0, 0, 255]));
        imageops::replace(
            &mut canvas,
            &scaled,
            ((width - w) / 2).into(),
            ((height - h) / 2).into(),
        );
        canvas.into_raw()
    }

    fn input(&mut self, event: Input) -> Result<bool, String> {
        let Input::Key(key, shift) = event else {
            return Ok(false);
        };
        let opts = &mut self.opts;
        let channels = opts.look.channels();
        match key {
            KeyCode::Digit1
            | KeyCode::Digit2
            | KeyCode::Digit3
            | KeyCode::Digit4
            | KeyCode::Digit5 => {
                opts.look = match key {
                    KeyCode::Digit1 => Look::Native,
                    KeyCode::Digit2 => Look::Lightmap,
                    KeyCode::Digit3 => Look::Display,
                    KeyCode::Digit4 => Look::Reference,
                    _ => Look::Mellow,
                };
                opts.channel = opts
                    .look
                    .channels()
                    .iter()
                    .position(|&name| name == channels[opts.channel])
                    .unwrap_or(0);
                if opts.look.lightmap() {
                    opts.sun_filter = true;
                    if opts.local != LocalMode::Off {
                        opts.local = LocalMode::Full;
                    }
                }
            }
            KeyCode::Tab => {
                let i = SCENES.iter().position(|&s| s == opts.scene).unwrap();
                let step = if shift { SCENES.len() - 1 } else { 1 };
                opts.scene = SCENES[(i + step) % SCENES.len()];
                opts.time = Options::preset(opts.scene).time;
            }
            KeyCode::BracketLeft => {
                opts.channel = (opts.channel + channels.len() - 1) % channels.len()
            }
            KeyCode::BracketRight => opts.channel = (opts.channel + 1) % channels.len(),
            KeyCode::ArrowLeft | KeyCode::ArrowRight => {
                let step = if shift { 60. } else { 3600. };
                let delta = if key == KeyCode::ArrowLeft {
                    -step
                } else {
                    step
                };
                opts.time = (opts.time + delta).rem_euclid(nature_core::DAY_CYCLE_SECONDS);
            }
            KeyCode::KeyL => {
                opts.local = if opts.local == LocalMode::Off {
                    LocalMode::Full
                } else {
                    LocalMode::Off
                };
            }
            KeyCode::KeyV if !opts.look.lightmap() => opts.local = opts.local.next(),
            KeyCode::KeyS => opts.shadows = !opts.shadows,
            KeyCode::KeyG if !opts.look.lightmap() => opts.sun_filter = !opts.sun_filter,
            KeyCode::KeyO => opts.post = !opts.post,
            KeyCode::KeyP => {
                replay(opts);
                return Ok(false);
            }
            _ => return Ok(false),
        }
        self.image = capture(&self.gpu, opts)?;
        replay(opts);
        Ok(true)
    }
}

#[cfg(test)]
#[test]
#[ignore = "requires a headless render adapter"]
fn panel_preserves_the_experiment_on_redraw_and_replays_key_changes() {
    let mut opts = Options::preset("courtyard");
    opts.size = [96, 54];
    let gpu = Gpu::new(false).unwrap();
    let image = capture(&gpu, &opts).unwrap();
    let mut panel = Viewer { gpu, opts, image };
    let original = panel.draw(96, 54);
    assert!(!panel.tick(1.));
    assert!(!panel.input(Input::Key(KeyCode::KeyP, false)).unwrap());
    let canvas = panel.draw(96, 64);
    assert_eq!(&canvas[5 * 96 * 4..59 * 96 * 4], original);
    for key in [
        KeyCode::Tab,
        KeyCode::BracketRight,
        KeyCode::ArrowLeft,
        KeyCode::KeyV,
    ] {
        assert!(panel.input(Input::Key(key, true)).unwrap());
    }
    assert_eq!(panel.opts.scene, "atrium");
    assert_eq!(panel.opts.time, Options::preset("atrium").time - 60.);
    assert_eq!(panel.opts.look.channels()[panel.opts.channel], "ambient");
    assert_eq!(panel.opts.local, LocalMode::OpaqueOnly);
    assert!(panel.opts.replay().contains("--without local-filter"));
    assert_eq!(
        panel.draw(96, 54),
        picture(&panel.gpu, &panel.opts).unwrap()
    );
    for (key, look, channel) in [
        (KeyCode::Digit2, Look::Lightmap, "ambient"),
        (KeyCode::Digit4, Look::Reference, "ambient"),
        (KeyCode::BracketLeft, Look::Reference, "final"),
        (KeyCode::BracketLeft, Look::Reference, "ao"),
        (KeyCode::Digit3, Look::Display, "final"),
        (KeyCode::Digit1, Look::Native, "final"),
    ] {
        assert!(panel.input(Input::Key(key, false)).unwrap());
        assert_eq!(panel.opts.look, look);
        assert_eq!(look.channels()[panel.opts.channel], channel);
        assert_eq!(panel.opts.time, Options::preset("atrium").time - 60.);
        assert_eq!(panel.opts.local, LocalMode::Full);
    }
}

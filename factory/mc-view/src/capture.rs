use std::path::PathBuf;

use crate::Panel;

pub struct FrameOpts {
    pub width: u32,
    pub height: u32,
    pub output: Option<PathBuf>,
}

impl Default for FrameOpts {
    fn default() -> Self {
        Self {
            width: 1120,
            height: 680,
            output: None,
        }
    }
}

impl FrameOpts {
    pub fn set(&mut self, flag: &str, value: &str) -> Result<(), String> {
        match flag {
            "--width" => {
                self.width = value
                    .parse::<u32>()
                    .map_err(|_| "--width 需要像素整数")?
                    .clamp(640, 4096)
            }
            "--height" => {
                self.height = value
                    .parse::<u32>()
                    .map_err(|_| "--height 需要像素整数")?
                    .clamp(420, 4096)
            }
            "--output" => self.output = Some(PathBuf::from(value)),
            _ => {
                return Err(format!("未知选项 `{flag}`；用 `--help` 查看本程序的选项"));
            }
        }
        Ok(())
    }
}

pub fn capture(panel: &impl Panel, opts: FrameOpts, default_path: String) -> Result<(), String> {
    let pixels = panel.draw(opts.width, opts.height);
    save_pixels(pixels, opts, default_path)
}

pub fn save_pixels(pixels: Vec<u8>, opts: FrameOpts, default_path: String) -> Result<(), String> {
    let out_path = opts.output.unwrap_or_else(|| PathBuf::from(default_path));
    if let Some(parent) = out_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("无法创建输出目录 {}: {e}", parent.display()))?;
    }
    let img = image::RgbaImage::from_raw(opts.width, opts.height, pixels)
        .ok_or_else(|| "画面像素缓冲尺寸不匹配".to_string())?;
    img.save_with_format(&out_path, image::ImageFormat::Png)
        .map_err(|e| format!("写入 PNG {} 失败: {e}", out_path.display()))?;
    println!(
        "captured {} ({}x{})",
        out_path.display(),
        opts.width,
        opts.height,
    );
    Ok(())
}

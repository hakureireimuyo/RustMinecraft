//! HUD：屏幕空间 2D 几何底板与 `glyphon` 矢量文字排版。
//!
//! - 纯色矩形与性能趋势折线走无纹理的 2D 三角形管线（[`shaders/hud.wgsl`]）；
//! - 文字整形、字形光栅化与动态图集交给 `glyphon`（`cosmic-text` + `etagere`）；
//! - 内置开源等宽矢量字体 `DejaVu Sans Mono`，不扫描宿主机系统字体目录，保证跨环境渲染与离屏测试一致；
//! - 按实际调用顺序把连续矩形与连续文字归并成交替图层（[`Layer`]），在同一 RenderPass 内按序混合，
//!   保证弹窗遮罩、背包面板和控制台背景板严格覆盖底层文字。

use std::{ops::Range, sync::Arc};
use wgpu::util::DeviceExt;

mod trends;

const BUILTIN_FONT: &[u8] = include_bytes!("../../assets/fonts/DejaVuSansMono.ttf");
const FONT_FAMILY: &str = "DejaVu Sans Mono";
/// 既有界面按 `8.0 * scale` 设计单行高度；`9.6 * scale` 字号下大写字母高约 `7.0 * scale`。
const LINE_BOX: f32 = 8.0;
const FONT_PX: f32 = 9.6;
const INITIAL_RECT_VERTICES: usize = 8192;
/// `glyphon` 初始分配一张 256² 单通道遮罩图集与一张 256² 彩色图集。
const INITIAL_ATLAS_BYTES: usize = 256 * 256 * (1 + 4);
const RENDERER_BUFFER_BYTES: usize = 4096;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct RectVertex {
    pos: [f32; 2],
    color: [f32; 4],
}

impl RectVertex {
    const ATTRS: [wgpu::VertexAttribute; 2] =
        wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x4];

    fn layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Self>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &Self::ATTRS,
        }
    }
}

struct TextItem {
    left: f32,
    top: f32,
    color: glyphon::Color,
}

#[derive(Debug, PartialEq, Eq)]
enum Layer {
    Rects(Range<u32>),
    Text {
        items: Range<usize>,
        renderer: usize,
    },
}

pub struct Hud {
    rect_pipeline: wgpu::RenderPipeline,
    rect_buffer: wgpu::Buffer,
    rect_capacity: usize,
    rect_vertices: Vec<RectVertex>,

    font_system: glyphon::FontSystem,
    swash_cache: glyphon::SwashCache,
    viewport: glyphon::Viewport,
    atlas: glyphon::TextAtlas,
    text_renderers: Vec<glyphon::TextRenderer>,
    active_text_renderers: usize,

    buffers: Vec<glyphon::Buffer>,
    measure_buffer: glyphon::Buffer,
    items: Vec<TextItem>,
    layers: Vec<Layer>,
    screen: (f32, f32),
}

impl Hud {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("hud-rect-shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../../shaders/hud.wgsl").into()),
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("hud-rect-pipeline-layout"),
            bind_group_layouts: &[],
            immediate_size: 0,
        });

        let rect_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("hud-rect-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(RectVertex::layout())],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let rect_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("hud-rect-vertices"),
            contents: &vec![0u8; INITIAL_RECT_VERTICES * std::mem::size_of::<RectVertex>()],
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        });

        let mut font_system = build_font_system();
        let swash_cache = glyphon::SwashCache::new();
        let cache = glyphon::Cache::new(device);
        let viewport = glyphon::Viewport::new(device, &cache);
        // 既有 UI 颜色直接以渲染目标线性空间给出；ColorMode::Web 原样输出 u8/255，不重复做 sRGB 幂变换。
        let atlas = glyphon::TextAtlas::with_color_mode(
            device,
            queue,
            &cache,
            format,
            glyphon::ColorMode::Web,
        );
        let measure_buffer = new_line_buffer(&mut font_system);

        Self {
            rect_pipeline,
            rect_buffer,
            rect_capacity: INITIAL_RECT_VERTICES,
            rect_vertices: Vec::with_capacity(4096),
            font_system,
            swash_cache,
            viewport,
            atlas,
            text_renderers: Vec::new(),
            active_text_renderers: 0,
            buffers: Vec::new(),
            measure_buffer,
            items: Vec::new(),
            layers: Vec::new(),
            screen: (1.0, 1.0),
        }
    }

    pub(crate) fn byte_size(&self) -> usize {
        self.rect_buffer.size() as usize
            + INITIAL_ATLAS_BYTES
            + self.text_renderers.len() * RENDERER_BUFFER_BYTES
    }

    /// 开始新一帧（`screen` 是物理像素尺寸）。
    pub fn begin(&mut self, screen: (f32, f32)) {
        self.rect_vertices.clear();
        self.items.clear();
        self.layers.clear();
        self.active_text_renderers = 0;
        self.screen = screen;
        self.atlas.trim();
    }

    /// 测量单行文字在给定 `scale` 下的排版宽度（与 `text` 使用完全一致的字号与整形参数）。
    pub fn text_width(&mut self, scale: f32, text: &str) -> f32 {
        measure_text_width(&mut self.font_system, &mut self.measure_buffer, scale, text)
    }

    /// 画一个半透明或实心矩形（背景板、图标色块、折线段）。
    pub fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: [f32; 4]) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let start = self.rect_vertices.len() as u32;
        let (sw, sh) = (self.screen.0.max(1.0), self.screen.1.max(1.0));
        let ndc = |px: f32, py: f32| -> [f32; 2] { [2.0 * px / sw - 1.0, 1.0 - 2.0 * py / sh] };

        let p0 = ndc(x, y);
        let p1 = ndc(x + w, y);
        let p2 = ndc(x + w, y + h);
        let p3 = ndc(x, y + h);

        self.rect_vertices.extend_from_slice(&[
            RectVertex { pos: p0, color },
            RectVertex { pos: p1, color },
            RectVertex { pos: p2, color },
            RectVertex { pos: p0, color },
            RectVertex { pos: p2, color },
            RectVertex { pos: p3, color },
        ]);
        let end = self.rect_vertices.len() as u32;
        push_rect_layer(&mut self.layers, start..end);
    }

    /// 画单行矢量文字（左上角 `(x, y)` 对应 `8.0 * scale` 行盒顶部）。
    pub fn text(&mut self, x: f32, y: f32, scale: f32, color: [f32; 4], text: &str) {
        if scale <= 0.0 || !text.chars().any(|ch| !ch.is_whitespace()) {
            return;
        }
        let index = self.items.len();
        if index == self.buffers.len() {
            self.buffers.push(new_line_buffer(&mut self.font_system));
        }
        shape_line(&mut self.buffers[index], &mut self.font_system, scale, text);

        self.items.push(TextItem {
            left: x,
            top: y - (FONT_PX - LINE_BOX) * 0.1 * scale,
            color: to_glyphon_color(color),
        });
        push_text_layer(&mut self.layers, &mut self.active_text_renderers, index);
    }

    /// 上传矩形顶点并光栅化本帧各文字层的字形图集。
    pub fn finish(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        if self.rect_vertices.len() > self.rect_capacity {
            self.rect_capacity = self.rect_vertices.len().next_power_of_two();
            self.rect_buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("hud-rect-vertices"),
                size: (self.rect_capacity * std::mem::size_of::<RectVertex>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        if !self.rect_vertices.is_empty() {
            queue.write_buffer(
                &self.rect_buffer,
                0,
                bytemuck::cast_slice(&self.rect_vertices),
            );
        }

        let width = (self.screen.0.round() as u32).max(1);
        let height = (self.screen.1.round() as u32).max(1);
        self.viewport
            .update(queue, glyphon::Resolution { width, height });

        while self.text_renderers.len() < self.active_text_renderers {
            self.text_renderers.push(glyphon::TextRenderer::new(
                &mut self.atlas,
                device,
                wgpu::MultisampleState::default(),
                None,
            ));
        }

        let bounds = glyphon::TextBounds {
            left: 0,
            top: 0,
            right: width as i32,
            bottom: height as i32,
        };
        for layer in &self.layers {
            let Layer::Text { items, renderer } = layer else {
                continue;
            };
            let areas = items.clone().map(|i| glyphon::TextArea {
                buffer: &self.buffers[i],
                left: self.items[i].left,
                top: self.items[i].top,
                scale: 1.0,
                bounds,
                default_color: self.items[i].color,
                custom_glyphs: &[],
            });
            self.text_renderers[*renderer]
                .prepare(
                    device,
                    queue,
                    &mut self.font_system,
                    &mut self.atlas,
                    &self.viewport,
                    areas,
                    &mut self.swash_cache,
                )
                .expect("prepare HUD glyphon text layer");
        }
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        for layer in &self.layers {
            match layer {
                Layer::Rects(range) => {
                    pass.set_pipeline(&self.rect_pipeline);
                    pass.set_vertex_buffer(0, self.rect_buffer.slice(..));
                    pass.draw(range.clone(), 0..1);
                }
                Layer::Text { renderer, .. } => {
                    self.text_renderers[*renderer]
                        .render(&self.atlas, &self.viewport, pass)
                        .expect("render HUD glyphon text layer");
                }
            }
        }
    }
}

fn build_font_system() -> glyphon::FontSystem {
    let mut db = glyphon::fontdb::Database::new();
    db.load_font_source(glyphon::fontdb::Source::Binary(Arc::new(BUILTIN_FONT)));
    db.set_monospace_family(FONT_FAMILY);
    db.set_sans_serif_family(FONT_FAMILY);
    glyphon::FontSystem::new_with_locale_and_db("en-US".to_owned(), db)
}

fn new_line_buffer(font_system: &mut glyphon::FontSystem) -> glyphon::Buffer {
    let mut buffer = glyphon::Buffer::new(font_system, glyphon::Metrics::new(FONT_PX, FONT_PX));
    buffer.set_wrap(glyphon::Wrap::None);
    buffer.set_size(None, None);
    buffer
}

fn shape_line(
    buffer: &mut glyphon::Buffer,
    font_system: &mut glyphon::FontSystem,
    scale: f32,
    text: &str,
) {
    let font_size = (FONT_PX * scale).max(0.5);
    buffer.set_metrics(glyphon::Metrics::new(font_size, font_size));
    let attrs = glyphon::Attrs::new().family(glyphon::Family::Name(FONT_FAMILY));
    buffer.set_text(text, &attrs, glyphon::Shaping::Advanced, None);
    buffer.shape_until_scroll(font_system, false);
}

fn measure_text_width(
    font_system: &mut glyphon::FontSystem,
    buffer: &mut glyphon::Buffer,
    scale: f32,
    text: &str,
) -> f32 {
    if scale <= 0.0 || text.is_empty() {
        return 0.0;
    }
    shape_line(buffer, font_system, scale, text);
    buffer
        .layout_runs()
        .map(|run| run.line_w)
        .fold(0.0, f32::max)
}

fn to_glyphon_color([r, g, b, a]: [f32; 4]) -> glyphon::Color {
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    glyphon::Color::rgba(byte(r), byte(g), byte(b), byte(a))
}

fn push_rect_layer(layers: &mut Vec<Layer>, vertices: Range<u32>) {
    if let Some(Layer::Rects(existing)) = layers.last_mut()
        && existing.end == vertices.start
    {
        existing.end = vertices.end;
    } else {
        layers.push(Layer::Rects(vertices));
    }
}

fn push_text_layer(layers: &mut Vec<Layer>, active_renderers: &mut usize, index: usize) {
    if let Some(Layer::Text { items, .. }) = layers.last_mut()
        && items.end == index
    {
        items.end = index + 1;
    } else {
        let renderer = *active_renderers;
        *active_renderers += 1;
        layers.push(Layer::Text {
            items: index..index + 1,
            renderer,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_vector_font_shapes_and_rasterizes_without_missing_glyphs() {
        let mut font_system = build_font_system();
        let mut swash_cache = glyphon::SwashCache::new();
        let mut buffer = new_line_buffer(&mut font_system);
        let mut text = String::from(crate::command::HELP);
        text.push_str(" abcdefghijklmnopqrstuvwxyz0123456789 :/-()%,<>|+[]!?=#*_Δ→×°");
        for line in text.lines().filter(|l| !l.is_empty()) {
            shape_line(&mut buffer, &mut font_system, 1.0, line);
            let glyphs: Vec<_> = buffer
                .layout_runs()
                .flat_map(|run| run.glyphs.iter().cloned())
                .collect();
            assert!(!glyphs.is_empty(), "expected shaped glyphs for {line:?}");
            for glyph in glyphs {
                assert_ne!(
                    glyph.glyph_id, 0,
                    "bundled font returned .notdef glyph for {line:?}"
                );
                let slice = &line[glyph.start..glyph.end];
                if slice.chars().all(char::is_whitespace) {
                    continue;
                }
                let physical = glyph.physical((0.0, 0.0), 2.0);
                let image = swash_cache
                    .get_image(&mut font_system, physical.cache_key)
                    .as_ref()
                    .unwrap_or_else(|| panic!("failed to rasterize glyph {slice:?}"));
                assert!(
                    image.placement.width > 0 && image.data.iter().any(|&a| a > 0),
                    "rasterized glyph {slice:?} produced empty alpha mask"
                );
            }
        }
    }

    #[test]
    fn text_width_scales_linearly_and_is_monotonic_in_length() {
        let mut font_system = build_font_system();
        let mut buffer = new_line_buffer(&mut font_system);
        let w_short = measure_text_width(&mut font_system, &mut buffer, 1.0, "PLAY");
        let w_long = measure_text_width(&mut font_system, &mut buffer, 1.0, "SETTINGS");
        let w_2x = measure_text_width(&mut font_system, &mut buffer, 2.0, "PLAY");
        assert!(w_short > 0.0);
        assert!((w_long - 2.0 * w_short).abs() < 0.05);
        assert!((w_2x - 2.0 * w_short).abs() < 0.05);
    }

    #[test]
    fn interleaved_rects_and_text_preserve_draw_order_while_coalescing_runs() {
        let mut layers = Vec::new();
        let mut renderers = 0;
        push_rect_layer(&mut layers, 0..6);
        push_rect_layer(&mut layers, 6..12);
        push_text_layer(&mut layers, &mut renderers, 0);
        push_text_layer(&mut layers, &mut renderers, 1);
        push_rect_layer(&mut layers, 12..18);
        push_text_layer(&mut layers, &mut renderers, 2);
        assert_eq!(renderers, 2);
        assert_eq!(
            layers,
            vec![
                Layer::Rects(0..12),
                Layer::Text {
                    items: 0..2,
                    renderer: 0,
                },
                Layer::Rects(12..18),
                Layer::Text {
                    items: 2..3,
                    renderer: 1,
                },
            ]
        );
    }
}

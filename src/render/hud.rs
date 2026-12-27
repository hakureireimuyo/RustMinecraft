//! HUD：屏幕空间文字（F3 调试面板）。
//!
//! # 为什么不引外部字体库
//!
//! 拉不到依赖时也能跑：字体用 **5×7 位图**直接写在源码里，
//! 每个字符用 7 行 `"0/1"` 字符串描述，肉眼可校对、随时能改。
//! 启动时展开成一张 128×64 的单通道纹理（16 列 × 8 行，每格 8×8）。
//!
//! # 渲染方式
//!
//! 文字 = 一堆带纹理的屏幕空间四边形：
//!
//! ```text
//! 字符 → 图集里的格子 UV → 两个三角形 → NDC 坐标 → 无深度测试直接叠在画面上
//! ```
//!
//! 顶点坐标在 CPU 上就从「像素」转成 NDC，shader 里什么都不用算。
//!
//! # 混合
//!
//! `BlendState::ALPHA_BLENDING`（SrcAlpha / OneMinusSrcAlpha）。
//! 背景板用一个 alpha=0.5 的纯色矩形，文字用 alpha=1 的白色 ——
//! 两者共用同一条管线，只是顶点色不同。

use wgpu::util::DeviceExt;

mod trends;

const CELL: u32 = 8;
const COLS: u32 = 16;
const ROWS: u32 = 8;
/// 纯白色格子（做背景板用），放在图集最后一格
const SOLID_CELL: u32 = COLS * ROWS - 1;

/// 字符 → 7 行 × 5 列的点阵，`/` 分隔行。
/// 只收 ASCII 里调试面板会用到的字符，其余字符按空格处理。
const GLYPHS: &[(char, &str)] = &[
    (' ', "00000/00000/00000/00000/00000/00000/00000"),
    ('A', "01110/10001/10001/11111/10001/10001/10001"),
    ('B', "11110/10001/10001/11110/10001/10001/11110"),
    ('C', "01110/10001/10000/10000/10000/10001/01110"),
    ('D', "11110/10001/10001/10001/10001/10001/11110"),
    ('E', "11111/10000/10000/11110/10000/10000/11111"),
    ('F', "11111/10000/10000/11110/10000/10000/10000"),
    ('G', "01110/10001/10000/10111/10001/10001/01111"),
    ('H', "10001/10001/10001/11111/10001/10001/10001"),
    ('I', "01110/00100/00100/00100/00100/00100/01110"),
    ('J', "00111/00010/00010/00010/00010/10010/01100"),
    ('K', "10001/10010/10100/11000/10100/10010/10001"),
    ('L', "10000/10000/10000/10000/10000/10000/11111"),
    ('M', "10001/11011/10101/10101/10001/10001/10001"),
    ('N', "10001/11001/10101/10011/10001/10001/10001"),
    ('O', "01110/10001/10001/10001/10001/10001/01110"),
    ('P', "11110/10001/10001/11110/10000/10000/10000"),
    ('Q', "01110/10001/10001/10001/10101/10010/01101"),
    ('R', "11110/10001/10001/11110/10100/10010/10001"),
    ('S', "01111/10000/10000/01110/00001/00001/11110"),
    ('T', "11111/00100/00100/00100/00100/00100/00100"),
    ('U', "10001/10001/10001/10001/10001/10001/01110"),
    ('V', "10001/10001/10001/10001/10001/01010/00100"),
    ('W', "10001/10001/10001/10101/10101/11011/10001"),
    ('X', "10001/10001/01010/00100/01010/10001/10001"),
    ('Y', "10001/10001/01010/00100/00100/00100/00100"),
    ('Z', "11111/00001/00010/00100/01000/10000/11111"),
    ('a', "00000/00000/01110/00001/01111/10001/01111"),
    ('b', "10000/10000/11110/10001/10001/10001/11110"),
    ('c', "00000/00000/01111/10000/10000/10000/01111"),
    ('d', "00001/00001/01111/10001/10001/10001/01111"),
    ('e', "00000/00000/01110/10001/11111/10000/01110"),
    ('f', "00110/01001/01000/11100/01000/01000/01000"),
    ('g', "00000/01111/10001/10001/01111/00001/01110"),
    ('h', "10000/10000/11110/10001/10001/10001/10001"),
    ('i', "00100/00000/01100/00100/00100/00100/01110"),
    ('j', "00010/00000/00110/00010/00010/10010/01100"),
    ('k', "10000/10000/10010/10100/11000/10100/10010"),
    ('l', "01100/00100/00100/00100/00100/00100/01110"),
    ('m', "00000/00000/11010/10101/10101/10101/10101"),
    ('n', "00000/00000/11110/10001/10001/10001/10001"),
    ('o', "00000/00000/01110/10001/10001/10001/01110"),
    ('p', "00000/11110/10001/10001/11110/10000/10000"),
    ('q', "00000/01111/10001/10001/01111/00001/00001"),
    ('r', "00000/00000/10110/11001/10000/10000/10000"),
    ('s', "00000/00000/01111/10000/01110/00001/11110"),
    ('t', "01000/01000/11100/01000/01000/01001/00110"),
    ('u', "00000/00000/10001/10001/10001/10011/01101"),
    ('v', "00000/00000/10001/10001/10001/01010/00100"),
    ('w', "00000/00000/10001/10001/10101/10101/01010"),
    ('x', "00000/00000/10001/01010/00100/01010/10001"),
    ('y', "00000/10001/10001/10001/01111/00001/01110"),
    ('z', "00000/00000/11111/00010/00100/01000/11111"),
    ('0', "01110/10001/10011/10101/11001/10001/01110"),
    ('1', "00100/01100/00100/00100/00100/00100/01110"),
    ('2', "01110/10001/00001/00010/00100/01000/11111"),
    ('3', "11111/00010/00100/00010/00001/10001/01110"),
    ('4', "00010/00110/01010/10010/11111/00010/00010"),
    ('5', "11111/10000/11110/00001/00001/10001/01110"),
    ('6', "00110/01000/10000/11110/10001/10001/01110"),
    ('7', "11111/00001/00010/00100/01000/01000/01000"),
    ('8', "01110/10001/10001/01110/10001/10001/01110"),
    ('9', "01110/10001/10001/01111/00001/00010/01100"),
    ('.', "00000/00000/00000/00000/00000/01100/01100"),
    (':', "00000/01100/01100/00000/01100/01100/00000"),
    ('-', "00000/00000/00000/11111/00000/00000/00000"),
    ('_', "00000/00000/00000/00000/00000/00000/11111"),
    ('/', "00001/00010/00010/00100/01000/01000/10000"),
    ('(', "00010/00100/01000/01000/01000/00100/00010"),
    (')', "01000/00100/00010/00010/00010/00100/01000"),
    ('%', "11001/11010/00010/00100/01000/01011/10011"),
    (',', "00000/00000/00000/00000/01100/01100/01000"),
    ('<', "00010/00100/01000/10000/01000/00100/00010"),
    ('>', "01000/00100/00010/00001/00010/00100/01000"),
    ('|', "00100/00100/00100/00100/00100/00100/00100"),
    ('[', "01110/01000/01000/01000/01000/01000/01110"),
    (']', "01110/00010/00010/00010/00010/00010/01110"),
    ('+', "00000/00100/00100/11111/00100/00100/00000"),
    ('!', "00100/00100/00100/00100/00100/00000/00100"),
    ('?', "01110/10001/00001/00010/00100/00000/00100"),
    ('=', "00000/11111/00000/11111/00000/00000/00000"),
    ('#', "01010/11111/01010/01010/11111/01010/00000"),
    ('*', "00000/10101/01110/11111/01110/10101/00000"),
];

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct HudVertex {
    pos: [f32; 2],
    uv: [f32; 2],
    color: [f32; 4],
}

impl HudVertex {
    const ATTRS: [wgpu::VertexAttribute; 3] =
        wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x4];

    fn layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Self>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &Self::ATTRS,
        }
    }
}

const MAX_VERTICES: u32 = 24576;

pub struct Hud {
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    vertex_buffer: wgpu::Buffer,
    vertex_count: u32,
    vertices: Vec<HudVertex>,
    /// 字符 → 图集格子编号（-1 表示不支持）
    lookup: [i16; 128],
    screen: (f32, f32),
}

impl Hud {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        let (atlas, lookup) = build_font();

        let width = COLS * CELL;
        let height = ROWS * CELL;

        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("hud-font-atlas"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            // 单通道就够：只需要「有没有像素」这一个信息
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });

        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &atlas,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );

        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("hud-font-sampler"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("hud-bind-group-layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("hud-bind-group"),
            layout: &bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("hud-shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../../shaders/hud.wgsl").into()),
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("hud-pipeline-layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("hud-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(HudVertex::layout())],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                // 屏幕空间矩形不需要剔除（正反面都可能出现）
                cull_mode: None,
                ..Default::default()
            },
            // 不做深度测试：HUD 永远在最上层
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

        let vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("hud-vertices"),
            contents: &vec![0u8; (MAX_VERTICES as usize) * std::mem::size_of::<HudVertex>()],
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        });

        Self {
            pipeline,
            bind_group,
            vertex_buffer,
            vertex_count: 0,
            vertices: Vec::with_capacity(4096),
            lookup,
            screen: (1.0, 1.0),
        }
    }

    pub(crate) fn byte_size(&self) -> usize {
        self.vertex_buffer.size() as usize + (COLS * CELL * ROWS * CELL) as usize
    }

    /// 开始新一帧（`screen` 是物理像素尺寸）
    pub fn begin(&mut self, screen: (f32, f32)) {
        self.vertices.clear();
        self.screen = screen;
    }

    /// 画一个半透明矩形（背景板）
    pub fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: [f32; 4]) {
        let (u0, v0, u1, v1) = cell_uv(SOLID_CELL);
        self.push_quad(x, y, w, h, u0, v0, u1, v1, color);
    }

    /// 画一行字（左上角定位，`scale` = 每个像素放大几倍）
    pub fn text(&mut self, x: f32, y: f32, scale: f32, color: [f32; 4], text: &str) {
        let advance = CELL as f32 * scale;
        let mut pen_x = x;

        for ch in text.chars() {
            let idx = ch as usize;
            if idx < self.lookup.len() {
                let cell = self.lookup[idx];
                if cell >= 0 {
                    let (u0, v0, u1, v1) = cell_uv(cell as u32);
                    self.push_quad(pen_x, y, advance, advance, u0, v0, u1, v1, color);
                }
            }
            pen_x += advance;
        }
    }

    fn push_quad(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        u0: f32,
        v0: f32,
        u1: f32,
        v1: f32,
        color: [f32; 4],
    ) {
        if self.vertices.len() as u32 + 6 > MAX_VERTICES {
            return;
        }

        let (sw, sh) = self.screen;
        // 像素 → NDC
        let ndc = |px: f32, py: f32| -> [f32; 2] {
            [2.0 * px / sw.max(1.0) - 1.0, 1.0 - 2.0 * py / sh.max(1.0)]
        };

        let p0 = ndc(x, y);
        let p1 = ndc(x + w, y);
        let p2 = ndc(x + w, y + h);
        let p3 = ndc(x, y + h);

        let mut push = |pos: [f32; 2], uv: [f32; 2]| {
            self.vertices.push(HudVertex { pos, uv, color });
        };

        push(p0, [u0, v0]);
        push(p1, [u1, v0]);
        push(p2, [u1, v1]);
        push(p0, [u0, v0]);
        push(p2, [u1, v1]);
        push(p3, [u0, v1]);
    }

    /// 把本帧的顶点上传到 GPU
    pub fn finish(&mut self, queue: &wgpu::Queue) {
        self.vertex_count = self.vertices.len() as u32;
        if self.vertex_count > 0 {
            queue.write_buffer(
                &self.vertex_buffer,
                0,
                bytemuck::cast_slice(&self.vertices),
            );
        }
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.vertex_count == 0 {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_vertex_buffer(0, self.vertex_buffer.slice(..));
        pass.draw(0..self.vertex_count, 0..1);
    }
}

/// 图集里某个格子的 UV 范围
fn cell_uv(cell: u32) -> (f32, f32, f32, f32) {
    let col = cell % COLS;
    let row = cell / COLS;
    let (w, h) = (COLS as f32, ROWS as f32);
    (
        col as f32 / w,
        row as f32 / h,
        (col + 1) as f32 / w,
        (row + 1) as f32 / h,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn console_text_has_a_glyph_for_every_character() {
        let (_, lookup) = build_font();
        let mut text = String::from(crate::command::HELP);
        text.push_str("abcdefghijklmnopqrstuvwxyz0123456789 :/-()%,<>|+");
        for ch in text.chars().filter(|ch| *ch != '\n') {
            assert!(lookup[ch as usize] >= 0, "missing glyph for {ch:?}");
        }
    }
}

/// 把字符串点阵展开成图集位图，同时建立「字符 → 格子」查找表。
fn build_font() -> (Vec<u8>, [i16; 128]) {
    let width = COLS * CELL;
    let height = ROWS * CELL;
    let mut atlas = vec![0u8; (width * height) as usize];
    let mut lookup = [-1i16; 128];

    let mut put = |x: u32, y: u32| {
        atlas[(y * width + x) as usize] = 255;
    };

    for (i, (ch, art)) in GLYPHS.iter().enumerate() {
        let cell = i as u32;
        if cell >= SOLID_CELL {
            break;
        }
        lookup[*ch as usize] = cell as i16;

        let cx = (cell % COLS) * CELL;
        let cy = (cell / COLS) * CELL;

        for (row, line) in art.split('/').enumerate() {
            for (col, c) in line.chars().enumerate() {
                if c == '1' && row < CELL as usize && col < CELL as usize {
                    put(cx + col as u32, cy + row as u32);
                }
            }
        }
    }

    // 最后一格整块填满，用作纯色背景板
    let sx = (SOLID_CELL % COLS) * CELL;
    let sy = (SOLID_CELL / COLS) * CELL;
    for y in 0..CELL {
        for x in 0..CELL {
            put(sx + x, sy + y);
        }
    }

    (atlas, lookup)
}

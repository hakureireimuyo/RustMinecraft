use super::super::{
    render::{self, Draw, Stage},
    renderer::{Globals, shadow_map},
};
use super::ridge::{EYE, FLOOR, Tile};
use crate::{gpu::Gpu, shader};
use glam::{Mat4, Vec3};
use visibility_core::{Camera, frustum::Frustum};
use wgpu::{BindingResource, BufferUsages as Usage, TextureView};

pub(super) const SIDE: usize = 384;

#[derive(PartialEq, Eq)]
pub(super) enum Casters {
    Sun,
    // Fault injection: discard offscreen casters before testing the light frustum.
    CameraThenSun,
}

pub(super) struct Sample {
    pub visibility: Vec<f32>,
    pub time: f32,
    pub camera_tiles: usize,
    pub shadow_draws: usize,
    pub seam_area: u32,
    pub triangles: u32,
    pub vertex_bytes: u64,
}

pub(super) struct Resident {
    buffer: wgpu::Buffer,
    vertices: u32,
    min: Vec3,
    max: Vec3,
    seam_area: u32,
}

impl Resident {
    pub fn bytes(&self) -> u64 {
        self.buffer.size()
    }

    pub fn triangles(&self) -> u32 {
        self.vertices / 3
    }
}

pub(super) struct Probe<'a> {
    gpu: &'a Gpu,
    params: wgpu::Buffer,
    layers: Vec<TextureView>,
    target: TextureView,
    depth: Draw,
    receiver: Draw,
}

impl<'a> Probe<'a> {
    pub fn new(gpu: &'a Gpu) -> Result<Self, String> {
        let module = render::shader(gpu, &shader::mountain())?;
        let params = gpu.buffer(size_of::<Globals>(), Usage::UNIFORM | Usage::COPY_DST);
        let (map, sampler, layers) = shadow_map(gpu, true);
        let depth = Draw::new(
            gpu,
            &module,
            Stage::TerrainShadow,
            &[params.as_entire_binding()],
        )?;
        let half = SIDE as f32 * 0.5;
        let origin = Vec3::new(EYE.x - half, f32::from(FLOOR), EYE.z - half) - EYE.floor();
        let grid = render::buffer(gpu, &[origin.extend(0.).to_array()], Usage::UNIFORM);
        let target = render::target(gpu, [SIDE as u32; 2], 1, render::VISIBILITY);
        let receiver = Draw::new(
            gpu,
            &module,
            Stage::Receiver,
            &[
                params.as_entire_binding(),
                BindingResource::TextureView(&map),
                BindingResource::Sampler(&sampler),
                grid.as_entire_binding(),
            ],
        )?;
        Ok(Self {
            gpu,
            params,
            layers,
            target,
            depth,
            receiver,
        })
    }

    pub fn upload(&self, tile: &Tile) -> Resident {
        Resident {
            buffer: render::buffer(self.gpu, &tile.vertices, Usage::VERTEX),
            vertices: tile.vertices.len() as u32,
            min: tile.min,
            max: tile.max,
            seam_area: tile.seam_area,
        }
    }

    pub fn measure(
        &self,
        tiles: &[Tile],
        camera: &Camera,
        time: f32,
        casters: Casters,
    ) -> Result<Sample, String> {
        let uploaded: Vec<_> = tiles.iter().map(|t| self.upload(t)).collect();
        self.measure_resident(&uploaded, camera, time, casters)
    }

    // Reuse the vertex buffers, but force a full shadow redraw for every observation.
    pub fn measure_resident<'t>(
        &self,
        tiles: impl IntoIterator<Item = &'t Resident>,
        camera: &Camera,
        time: f32,
        casters: Casters,
    ) -> Result<Sample, String> {
        assert_eq!(camera.position, EYE, "山体和受影面共用固定相机锚点");
        let vp = camera.view_proj_relative(camera.anchor(), 16. / 9.);
        let view = Frustum::from_view_proj(vp);
        let globals = Globals::for_camera(camera.position, vp, time, true);
        self.gpu
            .queue
            .write_buffer(&self.params, 0, bytemuck::bytes_of(&globals));
        let mut camera_tiles = 0;
        let mut seam_area = 0;
        let mut triangles = 0;
        let mut vertex_bytes = 0;
        let mut batches = Vec::new();
        for tile in tiles {
            seam_area += tile.seam_area;
            triangles += tile.triangles();
            vertex_bytes += tile.bytes();
            let visible = view.intersects_aabb(tile.min, tile.max);
            camera_tiles += usize::from(visible);
            if visible || casters == Casters::Sun {
                batches.push(tile);
            }
        }

        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        let mut shadow_draws = 0;
        for (i, layer) in self.layers.iter().enumerate() {
            let matrix = Mat4::from_cols_array_2d(&globals.light_view_proj[i]);
            let light = Frustum::from_view_proj(matrix);
            let mut pass =
                render::pass(&mut encoder, "mountain shadow", &[], Some(layer), &mut None);
            for tile in &batches {
                if light.intersects_aabb(tile.min, tile.max) {
                    pass.set_vertex_buffer(0, tile.buffer.slice(..));
                    self.depth.run(&mut pass, 0..tile.vertices, i as u32);
                    shadow_draws += 1;
                }
            }
        }
        {
            let targets = std::slice::from_ref(&self.target);
            let mut pass =
                render::pass(&mut encoder, "ground visibility", targets, None, &mut None);
            self.receiver.run(&mut pass, 0..3, 0);
        }
        self.gpu.queue.submit([encoder.finish()]);
        let visibility = render::read::<f32>(self.gpu, &self.target)?;
        if visibility.len() != SIDE * SIDE || visibility.iter().any(|v| !(0.0..=1.0).contains(v)) {
            return Err("远山地面探针读回的尺寸或可见度越界".into());
        }
        Ok(Sample {
            visibility,
            time,
            camera_tiles,
            shadow_draws,
            seam_area,
            triangles,
            vertex_bytes,
        })
    }
}

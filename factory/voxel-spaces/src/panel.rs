use crate::platform::{Frame, OBSTRUCTION, Replay, WORLD};
use content::block::{self, Geometry, StateId};
use glam::{DVec3, IVec3, Quat, Vec3};
use simulation::Cell;
use view::canvas::{BG, BORDER, PANEL_BG, TEXT_DIM, TEXT_MAIN, TEXT_OK, draw_text, fill_rect};
use view::raster::{Projection, Viewport};
use view::{Input, KeyCode, Panel};
use voxel_spaces_core::Pose;

pub type Color = [u8; 4];
pub const STATIC: Color = [140, 159, 184, 255];
pub const A: Color = [255, 171, 81, 255];
pub const B: Color = [86, 205, 192, 255];
pub const BLOCKED: Color = [255, 89, 92, 255];
pub const RAY: Color = [252, 230, 102, 255];
const AXES: [Color; 3] = [[255, 103, 106, 255], TEXT_OK, [105, 165, 255, 255]];

pub const TOP: usize = 48;
pub const FOOT: usize = 63;

pub fn scene_width(width: usize) -> usize {
    width - (width / 4).clamp(220, 300)
}

pub struct Camera {
    yaw: f32,
    pitch: f32,
    zoom: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            yaw: -27.,
            pitch: 29.,
            zoom: 1.,
        }
    }
}

impl Camera {
    pub fn projection(&self, width: usize, height: usize) -> Projection<Vec3> {
        let rotation = Quat::from_rotation_y(self.yaw.to_radians())
            * Quat::from_rotation_x(-self.pitch.to_radians());
        let pixels_per_block = (height as f32 / 10.5).min(width as f32 / 15.);
        Projection {
            target: Vec3::new(0., 2., 0.5),
            basis: (rotation * Vec3::X, rotation * Vec3::Y, rotation * Vec3::Z),
            span: width.min(height) as f32 / pixels_per_block * self.zoom,
        }
    }

    pub fn input(&mut self, event: Input) -> bool {
        match event {
            Input::Key(KeyCode::KeyR, _) => *self = Self::default(),
            Input::Cursor {
                drag: Some((dx, dy)),
                ..
            } => {
                self.yaw = (self.yaw - dx * 0.3).rem_euclid(360.);
                self.pitch = (self.pitch + dy * 0.3).clamp(-85., 85.);
            }
            Input::Scroll(n) => self.zoom = (self.zoom * 0.88_f32.powf(n)).clamp(0.25, 3.),
            _ => return false,
        }
        true
    }

    pub fn viewport<'a>(&self, pixels: &'a mut [u8], w: usize, h: usize) -> Viewport<'a> {
        let (width, height) = (scene_width(w), h - TOP - FOOT);
        let camera = self.projection(width, height);
        let mut view = Viewport::new(pixels, w, TOP, width, height, camera);
        for i in -8..=8 {
            let tint = if i == 0 { BORDER } else { [34, 44, 57, 255] };
            for (x, z) in [(Vec3::X, Vec3::Z), (Vec3::Z, Vec3::X)] {
                let center = z * i as f32;
                view.line(
                    view.project(center - 8. * x),
                    view.project(center + 8. * x),
                    tint,
                    false,
                );
            }
        }
        view
    }
}

pub fn draw_axes(view: &mut Viewport, pose: Pose) {
    let origin = pose.point_to_world(DVec3::ZERO).as_vec3();
    for (axis, tint) in DVec3::AXES.into_iter().zip(AXES) {
        view.arrow(origin, pose.vector_to_world(axis).as_vec3(), tint);
    }
    view.marker(origin, 3, TEXT_MAIN);
}

pub struct Panel3d {
    replay: Replay,
    step: usize,
    camera: Camera,
}

impl Panel3d {
    pub fn new(replay: Replay, step: usize) -> Result<Self, String> {
        if step >= replay.frames.len() {
            return Err(format!("--step 范围为 0..={}", replay.frames.len() - 1));
        }
        Ok(Self {
            replay,
            step,
            camera: Camera::default(),
        })
    }

    fn scene(&self, pixels: &mut [u8], width: usize, height: usize) {
        let frame = &self.replay.frames[self.step];
        let mut view = self.camera.viewport(pixels, width, height);
        for (id, space) in frame.spaces.iter() {
            let color = if id == WORLD {
                STATIC
            } else if id == self.replay.a {
                A
            } else {
                B
            };
            for (cell, state) in space.occupied() {
                if state.member_offset().is_none() {
                    draw_block(&mut view, space.pose(), cell, state, color);
                }
            }
        }
        if let Ok(grid) = frame.spaces.get(self.replay.a) {
            draw_axes(&mut view, grid.pose());
        }
        if let Some((eye, hit)) = frame.probe {
            view.arrow(eye.as_vec3(), (hit.world_point - eye).as_vec3(), RAY);
            view.marker(hit.world_point.as_vec3(), 4, RAY);
        }
        if frame.blocked() {
            let center = IVec3::from_array(OBSTRUCTION).as_vec3() + 0.5;
            view.marker(center, 7, BG);
            view.marker(center, 5, BLOCKED);
        }
    }
}

pub fn draw_block(view: &mut Viewport, pose: Pose, cell: Cell, state: StateId, color: Color) {
    let base = IVec3::from_array(cell).as_vec3();
    let world = |p: Vec3| pose.point_to_world((base + p).as_dvec3()).as_vec3();
    let model = state.resolve().model;
    let tint = match state.block() {
        block::GLOWSTONE => RAY,
        block::BASALT => BLOCKED,
        _ => color,
    };
    let light = Vec3::new(-0.5, 0.8, 0.35).normalize();
    let triangle = |view: &mut Viewport, points: [Vec3; 3]| {
        let [p, q, r] = points;
        let normal = (q - p).cross(r - p).normalize_or_zero();
        let shade = 0.56 + 0.44 * normal.dot(light).max(0.);
        let [red, green, blue, _] = tint.map(|v| (v as f32 * shade) as u8);
        view.triangle(points.map(|p| view.project(p)), [red, green, blue, 255]);
    };
    match &model.geometry {
        Geometry::Invisible | Geometry::PlantInstance => {}
        Geometry::Cube | Geometry::Fluid => {
            for i in 0..3 {
                let [u, v, w] = [i, (i + 1) % 3, (i + 2) % 3].map(|i| Vec3::AXES[i]);
                for origin in [Vec3::ZERO, u] {
                    let [a, b, c, d] = [origin, origin + v, origin + v + w, origin + w].map(world);
                    if origin == u {
                        triangle(view, [a, b, c]);
                        triangle(view, [a, c, d]);
                    } else {
                        triangle(view, [a, c, b]);
                        triangle(view, [a, d, c]);
                    }
                }
                for start in [Vec3::ZERO, v, w, v + w] {
                    view.line(
                        view.project(world(start)),
                        view.project(world(start + u)),
                        BG,
                        false,
                    );
                }
            }
        }
        Geometry::Mesh(nodes) => {
            let meshes = block::mesh_library();
            for node in nodes.iter() {
                for index in node.triangles.clone() {
                    let corners = meshes.triangles[index as usize].corners;
                    triangle(
                        view,
                        corners
                            .map(|[x, y, z, ..]| world(model.placement.point(Vec3::new(x, y, z)))),
                    );
                }
            }
        }
    }
}

pub fn triple(p: DVec3) -> String {
    format!("{:5.2}  {:5.2}  {:5.2}", p.x, p.y, p.z)
}

impl Panel for Panel3d {
    const TITLE: &'static str = "Voxel spaces | Left / Right step | Drag orbit | Wheel zoom";

    fn draw(&self, width: u32, height: u32) -> Vec<u8> {
        let (w, h) = (width.max(640) as usize, height.max(420) as usize);
        let mut pixels = vec![0; w * h * 4];
        let left = scene_width(w);
        let bottom = h - FOOT;
        let frame: &Frame = &self.replay.frames[self.step];
        fill_rect(&mut pixels, w, h, 0, 0, w, h, BG);
        fill_rect(
            &mut pixels,
            w,
            h,
            left,
            TOP,
            w - left,
            bottom - TOP,
            PANEL_BG,
        );
        self.scene(&mut pixels, w, h);
        let mut label =
            |x, y, scale, s: &str, color| draw_text(&mut pixels, w, h, x, y, scale, s, color);
        label(
            16,
            16,
            2,
            &format!("VOXEL SPACES  /  {}", frame.name),
            TEXT_MAIN,
        );
        label(
            left + 14,
            19,
            1,
            &format!("STEP  {} / {}", self.step, self.replay.frames.len() - 1),
            TEXT_DIM,
        );
        let row = ((bottom - 70) / 15).clamp(18, 30);
        let mut line = |n: usize, s: &str, color| label(left + 14, 63 + n * row, 1, s, color);
        for (n, (id, name, color)) in [
            (WORLD, "WORLD", STATIC),
            (self.replay.a, "A", A),
            (self.replay.b, "B", B),
        ]
        .into_iter()
        .enumerate()
        {
            if let Ok(grid) = frame.spaces.get(id) {
                line(
                    n,
                    &format!("{name:<8} {:2} CELLS", grid.occupied().count()),
                    color,
                );
            }
        }
        if let Ok(grid) = frame.spaces.get(self.replay.a) {
            let pose = grid.pose();
            line(4, "A  /  WORLD ORIGIN", A);
            line(5, &triple(pose.point_to_world(DVec3::ZERO)), TEXT_MAIN);
            for (n, axis) in DVec3::AXES.into_iter().enumerate() {
                let vector = triple(pose.vector_to_world(axis));
                line(6 + n, &format!("{}  {vector}", ["X", "Y", "Z"][n]), AXES[n]);
            }
        }
        line(10, "FURNACE", TEXT_DIM);
        line(
            11,
            &format!(
                "COOK {}    BURN {}    GLASS {}",
                frame.furnace.cook(),
                frame.furnace.burn(),
                frame.output()
            ),
            TEXT_MAIN,
        );
        if let Some((_, hit)) = frame.probe {
            line(
                13,
                &format!(
                    "CELL {:?}  ROOT {:?}",
                    hit.local.cell, hit.local.object.root
                ),
                RAY,
            );
            line(14, &format!("WORLD N  {}", triple(hit.world_normal)), RAY);
        } else if frame.blocked() {
            line(13, &format!("OCCUPIED  {OBSTRUCTION:?}"), BLOCKED);
        }
        label(
            16,
            bottom + 15,
            1,
            "LEFT / RIGHT   STEP     HOME / END   FIRST / LAST",
            TEXT_MAIN,
        );
        label(
            16,
            bottom + 36,
            1,
            "DRAG   ORBIT     WHEEL   ZOOM     R   RESET CAMERA",
            TEXT_DIM,
        );
        pixels
    }

    fn input(&mut self, event: Input) -> Result<bool, String> {
        let last = self.replay.frames.len() - 1;
        match event {
            Input::Key(KeyCode::ArrowLeft, _) => self.step = self.step.saturating_sub(1),
            Input::Key(KeyCode::ArrowRight, _) => self.step = (self.step + 1).min(last),
            Input::Key(KeyCode::Home, _) => self.step = 0,
            Input::Key(KeyCode::End, _) => self.step = last,
            other => return Ok(self.camera.input(other)),
        }
        Ok(true)
    }

    fn tick(&mut self, _: f32) -> bool {
        false
    }
}

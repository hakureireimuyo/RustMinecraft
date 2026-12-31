//! Orthographic projection: depth is affine in screen space, including across a triangle.

use crate::canvas::put_pixel;
use glam::Vec3 as Vector;

type Color = [u8; 4];

/// Camera basis in right, up, eye order. Accept the host's vector type at the boundary.
pub struct Projection<V> {
    pub target: V,
    pub basis: (V, V, V),
    pub span: f32,
}

pub struct Viewport<'a> {
    pixels: &'a mut [u8],
    stride: usize,
    top: usize,
    width: usize,
    height: usize,
    depth: Vec<f32>,
    target: Vector,
    basis: (Vector, Vector, Vector),
    scale: f32,
}

impl<'a> Viewport<'a> {
    pub fn new<V: Into<[f32; 3]>>(
        pixels: &'a mut [u8],
        stride: usize,
        top: usize,
        width: usize,
        height: usize,
        camera: Projection<V>,
    ) -> Self {
        let (right, up, eye) = camera.basis;
        let vector = |v: V| Vector::from_array(v.into());
        Self {
            pixels,
            stride,
            top,
            width,
            height,
            depth: vec![f32::NEG_INFINITY; width * height],
            target: vector(camera.target),
            basis: (vector(right), vector(up), vector(eye)),
            scale: width.min(height) as f32 / camera.span,
        }
    }

    pub fn project(&self, p: impl Into<[f32; 3]>) -> Vector {
        let d = Vector::from_array(p.into()) - self.target;
        let (right, up, eye) = self.basis;
        Vector::new(
            self.width as f32 * 0.5 + d.dot(right) * self.scale,
            self.height as f32 * 0.5 - d.dot(up) * self.scale,
            d.dot(eye),
        )
    }

    fn pixel(&mut self, x: usize, y: usize, z: f32, color: Color) {
        let depth = &mut self.depth[y * self.width + x];
        if z >= *depth {
            *depth = z;
            put_pixel(
                self.pixels,
                self.stride,
                self.top + self.height,
                x,
                self.top + y,
                color,
            );
        }
    }

    pub fn triangle(&mut self, [a, b, c]: [Vector; 3], color: Color) {
        let (lo, hi) = (a.min(b).min(c), a.max(b).max(c));
        let u = b - a;
        let v = c - a;
        let area = u.x * v.y - u.y * v.x;
        if area.abs() < 1.0e-5 {
            return;
        }
        for y in lo.y.ceil() as usize..=(hi.y.floor() as usize).min(self.height - 1) {
            let dy = y as f32 - a.y;
            for x in lo.x.ceil() as usize..=(hi.x.floor() as usize).min(self.width - 1) {
                let dx = x as f32 - a.x;
                let s = (dx * v.y - dy * v.x) / area;
                let t = (dy * u.x - dx * u.y) / area;
                if s >= 0.0 && t >= 0.0 && s + t <= 1.0 {
                    self.pixel(x, y, a.z + s * u.z + t * v.z, color);
                }
            }
        }
    }

    // Clip before walking the segment: zooming into a small part can put endpoints far offscreen.
    pub fn line(&mut self, a: Vector, b: Vector, color: Color, overlay: bool) {
        let delta = b - a;
        let (mut lo, mut hi) = (0.0_f32, 1.0_f32);
        for (axis, size) in [(0, self.width), (1, self.height)] {
            let max = (size - 1) as f32;
            if delta[axis] == 0.0 {
                if !(0.0..=max).contains(&a[axis]) {
                    return;
                }
            } else {
                let l = -a[axis] / delta[axis];
                let h = (max - a[axis]) / delta[axis];
                lo = lo.max(l.min(h));
                hi = hi.min(l.max(h));
            }
        }
        if lo > hi {
            return;
        }
        let steps = ((hi - lo) * delta.x.abs().max(delta.y.abs()))
            .ceil()
            .max(1.0) as usize;
        for i in 0..=steps {
            let p = a + delta * (lo + (hi - lo) * i as f32 / steps as f32);
            let x = (p.x.round() as usize).min(self.width - 1);
            let y = (p.y.round() as usize).min(self.height - 1);
            let z = if overlay {
                f32::INFINITY
            } else {
                p.z + 0.75 / self.scale
            };
            self.pixel(x, y, z, color);
        }
    }

    pub fn marker(&mut self, point: impl Into<[f32; 3]>, radius: i32, color: Color) {
        let p = self.project(point);
        for dy in -radius..=radius {
            for dx in -radius..=radius {
                let x = p.x.round() as i32 + dx;
                let y = p.y.round() as i32 + dy;
                if dx * dx + dy * dy <= radius * radius
                    && (0..self.width as i32).contains(&x)
                    && (0..self.height as i32).contains(&y)
                {
                    self.pixel(x as usize, y as usize, f32::INFINITY, color);
                }
            }
        }
    }

    pub fn arrow<V: Into<[f32; 3]>>(&mut self, origin: V, vector: V, color: Color) {
        let origin = Vector::from_array(origin.into());
        let vector = Vector::from_array(vector.into());
        let a = self.project(origin);
        let b = self.project(origin + vector);
        let d = (b - a).with_z(0.0);
        if d.length_squared() < 1.0 {
            return;
        }
        let dir = d.normalize();
        let side = Vector::new(-dir.y, dir.x, 0.0);
        let size = (d.length() * 0.3).min(9.0);
        for i in -1..=1 {
            let offset = side * i as f32;
            self.line(a + offset, b + offset, color, true);
            for wing in [-0.5, 0.5] {
                self.line(
                    b + offset,
                    b + offset + (side * wing - dir) * size,
                    color,
                    true,
                );
            }
        }
    }
}

//! One top chart per node, only for fixtures with exactly one top per column.
use super::*;
use std::io::Read;

#[derive(Default)]
pub(super) struct Tops(BTreeMap<(u16, u16), Rgb>);
impl Tops {
    pub fn insert(&mut self, q: Vec3, id: BlockId) {
        assert!(self
            .0
            .insert((q.x as u16, q.z as u16), block::info(id).color)
            .is_none());
    }
    pub fn merge(&mut self, other: Self) {
        for (k, v) in other.0 {
            assert!(self.0.insert(k, v).is_none());
        }
    }
    pub fn reduce(self, origin: Point, level: u8) -> (Self, usize) {
        let step = 1u16 << (level - 2);
        assert_eq!(self.0.len(), 256);
        let at = |x, z| (origin[0] + x * step, origin[2] + z * step);
        let mut pixels = vec![];
        for z in 0..8u16 {
            for x in 0..8u16 {
                let sum = [(0, 0), (1, 0), (0, 1), (1, 1)]
                    .into_iter()
                    .map(|(dx, dz)| linear(self.0[&at(x * 2 + dx, z * 2 + dz)]))
                    .sum::<Vec3>();
                pixels.push(encode_color(sum * 0.25));
            }
        }
        // Node key gives origin and scale. A constant still needs its RGB value.
        let constant = pixels.iter().all(|p| p == &pixels[0]);
        let mut w = Writer::new(0);
        w.bytes(b"LTOP");
        w.u8(1);
        w.u8(u8::from(constant));
        for p in pixels.iter().take(if constant { 1 } else { 64 }) {
            w.bytes(p);
        }
        let raw = w.finish();
        let blob = compress(&raw, Compression::default());
        let mut data = vec![];
        flate2::read::ZlibDecoder::new(&blob[..])
            .read_to_end(&mut data)
            .unwrap();
        assert_eq!(raw, data);
        let mut r = Reader::new(&data);
        assert_eq!(r.take(4).unwrap(), b"LTOP");
        assert_eq!(r.u8().unwrap(), 1);
        let solid = match r.u8().unwrap() {
            0 => None,
            1 => Some(r.take(3).unwrap().try_into().unwrap()),
            _ => panic!(),
        };
        let mut out = Self::default();
        for i in 0..64u16 {
            let rgb = solid.unwrap_or_else(|| r.take(3).unwrap().try_into().unwrap());
            assert_eq!(rgb, pixels[i as usize]);
            out.0.insert(at(i % 8 * 2, i / 8 * 2), rgb);
        }
        r.finish().unwrap();
        (out, blob.len())
    }
    pub fn lookup(&self, q: Vec3, origin: Point, level: u8) -> Rgb {
        let step = 1u16 << (level - 1);
        let cell =
            |v: f32, o: u16| o + (((v - o as f32) / step as f32).floor() as u16).min(7) * step;
        self.0[&(cell(q.x, origin[0]), cell(q.z, origin[2]))]
    }
}

// Find the position a fragment on the selected triangle would actually use.
pub(super) fn top_point(f: &Face, q: Vec3) -> Option<Vec3> {
    let [a, b, c] = f.p;
    let n = (b - a).cross(c - a);
    if n.y <= 0. {
        return None;
    }
    let p = q - n * ((q - a).dot(n) / n.length_squared());
    let edges = [(a, b), (b, c), (c, a)];
    if edges
        .iter()
        .all(|&(u, v)| (v - u).cross(p - u).dot(n) >= 0.)
    {
        return Some(p);
    }
    edges
        .map(|(u, v)| {
            let e = v - u;
            u + e * ((q - u).dot(e) / e.length_squared()).clamp(0., 1.)
        })
        .into_iter()
        .min_by(|u, v| u.distance_squared(q).total_cmp(&v.distance_squared(q)))
}
#[test]
fn projected_position_and_winding() {
    let [a, b, c] = [Vec3::ZERO, Vec3::Z * 4., Vec3::new(4., 4., 0.)];
    let face = |p| Face::new(p, [block::STONE; 2]);
    let f = face([a, b, c]);
    assert_eq!(top_point(&f, Vec3::new(2., 0., 1.)), Some(Vec3::ONE));
    assert_eq!(top_point(&f, -Vec3::ONE), Some(a));
    assert_eq!(top_point(&face([a, c, b]), Vec3::ONE), None);
}

//! The winding and vertex order of the decoded mesh define the color coordinates.
use super::*;
mod experiment;
mod shared;
type Tri = [Vec3; 3];
type Rgb = [u8; 3];
fn children([a, b, c]: Tri) -> [Tri; 4] {
    let (d, e, f) = ((a + b) * 0.5, (b + c) * 0.5, (c + a) * 0.5);
    [[a, d, f], [d, b, e], [f, e, c], [e, f, d]]
}
fn linear(rgb: Rgb) -> Vec3 {
    Vec3::from_array(rgb.map(|v| {
        let x = v as f32 / 255.;
        if x <= 0.04045 {
            x / 12.92
        } else {
            ((x + 0.055) / 1.055).powf(2.4)
        }
    }))
}
fn encode_color(c: Vec3) -> Rgb {
    c.to_array().map(|x| {
        let s = if x <= 0.0031308 {
            12.92 * x
        } else {
            1.055 * x.powf(1. / 2.4) - 0.055
        };
        (s * 255.).round() as u8
    })
}
fn color(face: &Face) -> Rgb {
    block::info(face.ids[0]).color
}

// Each level quarters the triangle. A closest point on a shared edge uses
// the first matching child, just like the existing nearest-face baseline.
fn sample(face: &Face, patch: &[Rgb], q: Vec3) -> Rgb {
    if patch.is_empty() {
        return color(face);
    }
    let mut p = face.p;
    let mut pixels = patch;
    while pixels.len() > 1 {
        let sub = children(p).map(|t| Face::new(t, face.ids));
        let i = nearest(&sub, q);
        p = sub[i].p;
        let n = pixels.len() / 4;
        pixels = &pixels[i * n..(i + 1) * n];
    }
    pixels[0]
}
#[derive(Default)]
struct Surface {
    faces: Vec<Face>,
    patches: Vec<Vec<Rgb>>,
}
impl Surface {
    fn at(&self, q: Vec3) -> Rgb {
        let i = nearest(&self.faces, q);
        sample(&self.faces[i], &self.patches[i], q)
    }
    fn bake(&self, target: &Face, level: u8) -> Vec<Rgb> {
        let [a, b, c] = target.p;
        let area = (b - a).cross(c - a).length() * 0.5;
        let width = (1u32 << (level - 1)) as f32;
        let mut cells = vec![target.p];
        while area > width * width * cells.len() as f32 && cells.len() < 16 {
            cells = cells.into_iter().flat_map(children).collect();
        }
        let mut pixels: Vec<_> = cells
            .into_iter()
            .map(|cell| {
                let sum = children(cell)
                    .map(|t| linear(self.at(t.into_iter().sum::<Vec3>() / 3.)))
                    .into_iter()
                    .sum::<Vec3>();
                encode_color(sum * 0.25)
            })
            .collect();
        if pixels.iter().all(|p| *p == pixels[0]) {
            pixels.truncate(usize::from(pixels[0] != color(target)));
        }
        pixels
    }
}
fn roundtrip(patches: &[Vec<Rgb>]) -> (Vec<Vec<Rgb>>, usize) {
    if patches.iter().all(Vec::is_empty) {
        return (vec![vec![]; patches.len()], 0);
    }
    let mut w = Writer::new(0);
    w.bytes(b"LTRI");
    w.u8(1);
    w.u32(patches.len() as u32);
    for patch in patches {
        w.u8(patch.len() as u8);
        for c in patch {
            w.bytes(c);
        }
    }
    let raw = w.finish();
    let blob = compress(&raw, Compression::default());
    let mut bytes = vec![0; raw.len() + 1];
    let mut z = Decompress::new(true);
    assert_eq!(
        z.decompress(&blob, &mut bytes, FlushDecompress::Finish)
            .unwrap(),
        Status::StreamEnd
    );
    assert_eq!(z.total_in(), blob.len() as u64);
    assert_eq!(z.total_out(), raw.len() as u64);
    let mut r = Reader::new(&bytes[..raw.len()]);
    assert_eq!(r.take(4).unwrap(), b"LTRI");
    assert_eq!(r.u8().unwrap(), 1);
    assert_eq!(r.u32().unwrap() as usize, patches.len());
    let result: Vec<Vec<Rgb>> = (0..patches.len())
        .map(|_| {
            let n = r.u8().unwrap();
            assert!(matches!(n, 0 | 1 | 4 | 16));
            (0..n)
                .map(|_| r.take(3).unwrap().try_into().unwrap())
                .collect()
        })
        .collect();
    r.finish().unwrap();
    assert_eq!(result, patches);
    (result, blob.len())
}
#[test]
fn inclined_patch_roundtrip() {
    let p = [Vec3::ZERO, Vec3::new(4., 2., 0.), Vec3::new(0., 1., 4.)];
    let face = Face::new(p, [block::STONE; 2]);
    let cells: Vec<_> = children(p).into_iter().flat_map(children).collect();
    let pixels = (0..16).map(|i| [i, 32, 80]).collect();
    let (decoded, _) = roundtrip(&[vec![], vec![[4; 3]], vec![[2; 3]; 4], pixels]);
    for (i, t) in cells.into_iter().enumerate() {
        let q = t.into_iter().sum::<Vec3>() / 3.;
        assert_eq!(sample(&face, &decoded[3], q), [i as u8, 32, 80]);
    }
    assert_eq!(roundtrip(&[vec![]]).1, 0);
}

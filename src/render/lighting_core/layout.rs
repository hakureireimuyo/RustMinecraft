//! Default layout of independently uploaded local pages and the contiguous sun volume.
#[derive(Clone, Copy)]
pub enum Layout {
    Linear,
}

pub const LOCAL_LAYOUT: Layout = Layout::Linear;
pub const SUN_LAYOUT: Layout = Layout::Linear;

impl Layout {
    pub fn local_word(self, x: usize, z: usize, layer: usize) -> usize {
        (z * 16 + x) * 14 + layer
    }
    pub fn sun_cell(self, x: usize, y: usize, z: usize) -> usize {
        (y * 80 + z) * 80 + x
    }
}

pub fn addressing(_: Layout, _: Layout) -> String {
    include_str!("layout.wgsl").to_owned()
}

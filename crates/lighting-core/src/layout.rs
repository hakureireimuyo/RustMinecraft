#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    Linear,
    Brick,
    Morton,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalLayout {
    Column(Layout),
    Cube,
}

fn interleave(x: usize, z: usize, y: usize, axes: usize) -> usize {
    let mut code = 0;
    for bit in 0..4 {
        let bits = ((x >> bit) & 1) | (((z >> bit) & 1) << 1) | (((y >> bit) & 1) << 2);
        code |= bits << (bit * axes);
    }
    code
}

pub const LOCAL_LAYOUT: LocalLayout = LocalLayout::Column(Layout::Linear);
pub const SUN_LAYOUT: Layout = Layout::Linear;

impl LocalLayout {
    /// Each XZ page owns 3584 words. Linear and Cube both keep Y as the fastest word axis.
    pub fn address(self, [x, y, z]: [usize; 3]) -> (usize, u32) {
        let page = (z / 16 * 7 + x / 16) * 3584;
        let (x, z) = (x % 16, z % 16);
        let (word, slot) = match self {
            Self::Column(layout) => (layout.local_word(x, z, y / 8), y % 8),
            Self::Cube => {
                let word = (z / 2 * 8 + x / 2) * 56 + y / 2;
                let slot = (x & 1) | ((z & 1) << 1) | ((y & 1) << 2);
                (word, slot)
            }
        };
        (page + word, (slot * 4) as u32)
    }
}

impl Layout {
    pub const ALL: [Self; 3] = [Self::Linear, Self::Brick, Self::Morton];

    /// Word inside a 16 x 16 page. Layer is the vertical word index, not a voxel Y.
    fn local_word(self, x: usize, z: usize, layer: usize) -> usize {
        match self {
            Layout::Linear => (z * 16 + x) * 14 + layer,
            Layout::Brick => layer * 256 + (z / 4 * 4 + x / 4) * 16 + z % 4 * 4 + x % 4,
            Layout::Morton => {
                // Each 16^3 section has only two word layers: insert just one Y bit.
                let xz = interleave(x, z, 0, 2);
                layer / 2 * 512 + (xz / 4 * 8) + (layer % 2 * 4) + xz % 4
            }
        }
    }
    pub fn sun_cell(self, x: usize, y: usize, z: usize) -> usize {
        match self {
            Layout::Linear => (y * 80 + z) * 80 + x,
            Layout::Brick => {
                let brick = (y / 4 * 20 + z / 4) * 20 + x / 4;
                brick * 64 + (y % 4 * 4 + z % 4) * 4 + x % 4
            }
            Layout::Morton => {
                let section = (y / 16 * 5 + z / 16) * 5 + x / 16;
                section * 4096 + interleave(x, z, y, 3)
            }
        }
    }
}

pub fn addressing(local: LocalLayout, sun: Layout, cache: bool) -> String {
    let local_word = match local {
        LocalLayout::Column(Layout::Linear) => {
            "(page * 256 + cell.z % 16 * 16 + cell.x % 16) * 14 + cell.y / 8"
        }
        LocalLayout::Column(Layout::Brick) => "brick_word(cell, page)",
        LocalLayout::Column(Layout::Morton) => "morton_word(cell, page)",
        LocalLayout::Cube => {
            "(page * 64 + cell.z % 16 / 2 * 8 + cell.x % 16 / 2) * 56 + cell.y / 2"
        }
    };
    let local_slot = match local {
        LocalLayout::Column(_) => "cell.y % 8",
        LocalLayout::Cube => "(cell.x & 1) | ((cell.z & 1) << 1u) | ((cell.y & 1) << 2u)",
    };
    let sun_cell = match sun {
        Layout::Linear => "u32((cell.y * side + cell.z) * side + cell.x)",
        Layout::Brick => "brick_cell(cell)",
        Layout::Morton => "morton_cell(cell)",
    };
    let mut source = format!(
        r#"
const LOCAL_WORD_CACHE: bool = {cache};
fn local_word(cell: vec3<i32>, page: i32) -> u32 {{ return u32({local_word}); }}
fn local_shift(cell: vec3<i32>) -> u32 {{ return u32(4 * ({local_slot})); }}
fn sun_cell(cell: vec3<i32>, side: i32) -> u32 {{ return {sun_cell}; }}
"#
    );
    source.push_str(include_str!("layout.wgsl"));
    source
}

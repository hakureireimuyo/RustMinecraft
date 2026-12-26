//! Per-node estimates from prepartitioned, row-major material IDs only.
#[derive(Default, Clone, Copy, Debug)]
pub(super) struct Estimate {
    pub edges: usize,
    pub runs: usize,
    pub bytes: [usize; 3],
}
impl Estimate {
    pub fn add(&mut self, ids: &[u16], n: usize) {
        // A bit marks the start of a run. A matching run in the preceding
        // row needs no new rectangle if both ends and the ID agree.
        assert!(n.is_power_of_two() && n <= 8 && ids.len() == n * n);
        let mut previous = 0u16;
        let mut edges = 0;
        let mut rectangles = 0;
        for (y, row) in ids.chunks_exact(n).enumerate() {
            let mut starts = 1u16 << n | 1;
            for x in 0..n {
                if x > 0 && row[x] != row[x - 1] {
                    starts |= 1 << x;
                    edges += 1;
                }
                if y > 0 && row[x] != ids[(y - 1) * n + x] {
                    edges += 1;
                }
            }
            let mut bits = starts;
            while bits > 1 << n {
                let x = bits.trailing_zeros() as usize;
                bits &= bits - 1;
                let end = bits.trailing_zeros() as usize;
                let mask = ((1u16 << (end + 1)) - 1) & !((1u16 << x) - 1);
                if y == 0 || (previous & mask) != (starts & mask) || row[x] != ids[(y - 1) * n + x]
                {
                    rectangles += 1;
                }
            }
            previous = starts;
        }
        if edges == 0 {
            return;
        }
        self.edges += edges;
        self.runs += rectangles - 1;
        for (i, bytes) in self.bytes.iter_mut().enumerate() {
            let side = (n >> (i + 1)).max(1);
            *bytes += 10 + if side == 1 { 4 } else { 4 * (side + 2).pow(2) };
        }
    }
    pub fn choose(&self, i: usize) -> [bool; 2] {
        // Two triangles per removed rectangle, three u16 indices and one
        // palette byte each. Leave shared vertices out of the estimate.
        [self.edges, self.runs].map(|count| 14 * count > 9 + self.bytes[i])
    }
}

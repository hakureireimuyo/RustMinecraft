use super::*;
use predict::Estimate;
#[derive(Default)]
pub(super) struct Trial {
    pub estimate: Estimate,
    pub cost: [[usize; 2]; 3],
}
#[derive(Default, Debug)]
pub(super) struct Report {
    best: usize,
    chain_best: usize,
    chain_extra: [usize; 4],
    mistakes: [usize; 4],
    extra: [usize; 4],
    worst: [usize; 4],
}
impl Report {
    pub fn record(&mut self, name: &str, t: Trial) {
        // A node can switch to a chart once. Coarser levels cannot recover IDs.
        let totals: [usize; 4] = std::array::from_fn(|switch| {
            t.cost
                .iter()
                .enumerate()
                .map(|(i, c)| c[usize::from(i >= switch)])
                .sum()
        });
        let minimum = *totals.iter().min().unwrap();
        self.chain_best += minimum;
        for k in 0..4 {
            let switch = (0..3)
                .find(|&i| {
                    let [edge, run] = t.estimate.choose(i);
                    [edge, run, false, true][k]
                })
                .unwrap_or(3);
            self.chain_extra[k] += totals[switch] - minimum;
        }
        let mut loss = [[0; 2]; 3];
        for (i, [mesh, chart]) in t.cost.into_iter().enumerate() {
            let best = mesh.min(chart);
            self.best += best;
            let [edge, run] = t.estimate.choose(i);
            for (k, use_chart) in [edge, run, false, true].into_iter().enumerate() {
                let regret = if use_chart { chart } else { mesh } - best;
                self.extra[k] += regret;
                self.mistakes[k] += usize::from(regret > 0);
                self.worst[k] = self.worst[k].max(regret);
                if k < 2 {
                    loss[i][k] = regret;
                }
            }
        }
        println!("trial {name} {:?} loss={loss:?}", t.estimate);
    }
    pub fn print(&self, label: &str) {
        println!("selection {label} {self:?}");
    }
}

#[test]
fn lod_chart_selection() {
    let mut estimate = Estimate::default();
    estimate.add(&[1; 64], 8);
    assert_eq!(estimate.bytes, [0; 3]);
    let split = std::array::from_fn::<_, 64, _>(|i| u16::from(i % 8 >= 4));
    estimate.add(&split, 8);
    assert_eq!((estimate.edges, estimate.runs), (8, 1));
    assert_eq!(estimate.choose(2), [true, false]);
    let mut report = Report::default();
    for kind in [
        "vertical",
        "horizontal",
        "diagonal",
        "islands",
        "blocks",
        "noise",
    ] {
        for k in 1..=4u16 {
            let mut rays = Rays::new();
            for x in 0..16u16 {
                for y in 0..16u16 {
                    let snow = match kind {
                        "vertical" => x / k % 2 == 0,
                        "horizontal" => y / k % 2 == 0,
                        "diagonal" => x + y < 10 + 2 * k,
                        "islands" => x % (k + 2) == 1 && y % (k + 2) == 1,
                        "blocks" => (x / (k + 1) + y / (k + 1)) % 2 == 0,
                        _ => (x * 59 + y * 31 + x * y * 13 + 17 * k) % 97 < k * 10,
                    };
                    rays.entry((2, x, y))
                        .or_default()
                        .insert(1, if snow { block::SNOW } else { block::BASALT });
                }
            }
            let name = format!("{kind}-{k}");
            report.record(&name, measure(&name, rays));
        }
    }
    report.print("additional");
}

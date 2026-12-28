use super::{DARK, GOLD, Hud, StateId, WHITE, icon};
use mc_simulation::{Bag, COOK_STEPS, FUEL_STEPS, Furnace, Slot, Stack, Transfer};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Bag(usize),
    Furnace(Slot),
}

struct Layout {
    x: f32,
    y: f32,
    size: f32,
}

impl Layout {
    fn new((width, height): (u32, u32)) -> Self {
        let (w, h) = (width as f32, height as f32);
        let size = (w / 10.).min(h / 6.5).clamp(1., 68.);
        Self {
            x: (w - 9. * size) / 2.,
            y: (h - 5.5 * size) / 2.,
            size,
        }
    }

    fn targets(&self) -> impl Iterator<Item = (Target, f32, f32)> + '_ {
        Slot::ALL
            .into_iter()
            .zip([0., 2., 8.])
            .map(|(slot, i)| {
                (
                    Target::Furnace(slot),
                    self.x + i * self.size,
                    self.y + 1.15 * self.size,
                )
            })
            .chain((0..9).map(|i| {
                (
                    Target::Bag(i),
                    self.x + i as f32 * self.size,
                    self.y + 3.25 * self.size,
                )
            }))
    }

    fn hit(&self, (x, y): (f64, f64)) -> Option<Target> {
        self.targets().find_map(|(target, l, t)| {
            ((l..l + self.size).contains(&(x as f32)) && (t..t + self.size).contains(&(y as f32)))
                .then_some(target)
        })
    }
}

impl Target {
    fn stack(self, bag: Bag, machine: Furnace) -> Option<Stack> {
        match self {
            Self::Bag(i) => bag.slots()[i],
            Self::Furnace(slot) => machine.stack(slot),
        }
    }
}

pub fn click(
    screen: (u32, u32),
    cursor: (f64, f64),
    bag: Bag,
    machine: Furnace,
    whole: bool,
) -> Option<Transfer> {
    let target = Layout::new(screen).hit(cursor)?;
    let stack = target.stack(bag, machine)?;
    let count = if whole { stack.count() } else { 1 };
    Some(match target {
        Target::Bag(index) => Transfer::Deposit { index, count },
        Target::Furnace(slot) => Transfer::Withdraw { slot, count },
    })
}

pub(super) fn draw(
    hud: &mut Hud,
    screen: (u32, u32),
    cursor: Option<(f64, f64)>,
    bag: Bag,
    machine: Furnace,
) {
    let layout = Layout::new(screen);
    let hover = cursor.and_then(|p| layout.hit(p));
    let Layout { x, y, size: s } = layout;
    let scale = s / 40.;
    let steel = [0.27, 0.34, 0.39, 1.];
    let ember = [1., 0.38, 0.11, 1.];
    hud.rect(0., 0., screen.0 as f32, screen.1 as f32, [0., 0., 0., 0.48]);
    hud.rect(x - s * 0.3, y - s * 0.25, s * 9.6, s * 6., DARK);
    hud.text(x, y, scale * 1.35, GOLD, "FURNACE");
    hud.text(x + 6.1 * s, y, scale, WHITE, "E/ESC TO CLOSE");
    for (column, label) in [(0., "SAND"), (2., "LOG"), (8., "GLASS")] {
        hud.text(x + column * s, y + 0.78 * s, scale, WHITE, label);
    }
    for (row, label, ticks, max, color) in [
        (1.0, "FIRE", machine.burn(), FUEL_STEPS, ember),
        (1.7, "COOK", machine.cook(), COOK_STEPS, GOLD),
    ] {
        let (l, t) = (x + 3.65 * s, y + row * s);
        let ratio = f32::from(ticks) / f32::from(max);
        hud.text(
            l,
            t,
            scale,
            WHITE,
            &format!(
                "{label}  {:4.1} / {:.0} S",
                ticks as f32 / 20.,
                max as f32 / 20.
            ),
        );
        hud.rect(l, t + 0.3 * s, 3.7 * s, 0.12 * s, steel);
        if ticks > 0 {
            hud.rect(l, t + 0.3 * s, 3.7 * s * ratio, 0.12 * s, color);
        }
    }
    hud.text(x, y + 2.8 * s, scale, GOLD, "BAG");
    if let Some(item) = hover.and_then(|target| target.stack(bag, machine)) {
        let name = item.item().name().replace('_', " ").to_ascii_uppercase();
        hud.text(
            x + s,
            y + 2.8 * s,
            scale,
            WHITE,
            &format!("{name} X{}", item.count()),
        );
    }
    for (target, l, t) in layout.targets() {
        let border = if Some(target) == hover { GOLD } else { steel };
        hud.rect(l + 1., t + 1., s - 2., s - 2., border);
        hud.rect(l + 0.05 * s, t + 0.05 * s, 0.9 * s, 0.9 * s, DARK);
        if let Some(item) = target.stack(bag, machine) {
            icon(
                hud,
                l,
                t,
                s,
                StateId::default_for(item.item().block()).unwrap(),
            );
            let count = item.count().to_string();
            let width = hud.text_width(scale, &count);
            hud.rect(
                l + 0.92 * s - width - 0.04 * s,
                t + 0.65 * s,
                width + 0.08 * s,
                0.3 * s,
                DARK,
            );
            hud.text(l + 0.92 * s - width, t + 0.7 * s, scale, WHITE, &count);
        }
    }
    hud.text(
        x,
        y + 4.65 * s,
        scale,
        WHITE,
        "LEFT MOVE ONE    RIGHT MOVE STACK",
    );
    hud.text(
        x,
        y + 5.1 * s,
        scale,
        GOLD,
        "/GIVE SAND 2    /GIVE JUNGLE_LOG 1",
    );
}

#[test]
fn furnace_hit_boxes_use_the_draw_layout_at_all_sizes() {
    use mc_simulation::Item;
    let stack = Stack::new(Item::Sand, 7).unwrap();
    let bag = Bag::from_slots([Some(stack); 9]);
    let machine = Furnace::from_parts([Some(stack), None, None], 0, 0).unwrap();
    for screen in [(320, 240), (1280, 720), (800, 1200)] {
        let layout = Layout::new(screen);
        for (target, x, y) in layout.targets() {
            let p = (
                (x + layout.size * 0.5) as f64,
                (y + layout.size * 0.5) as f64,
            );
            assert_eq!(layout.hit(p), Some(target));
            for (whole, count) in [(true, 7), (false, 1)] {
                assert_eq!(
                    click(screen, p, bag, machine, whole),
                    match target {
                        Target::Bag(index) => Some(Transfer::Deposit { index, count }),
                        Target::Furnace(Slot::Input) => Some(Transfer::Withdraw {
                            slot: Slot::Input,
                            count
                        }),
                        _ => None,
                    }
                );
            }
        }
        assert_eq!(click(screen, (0., 0.), bag, machine, true), None);
    }
}

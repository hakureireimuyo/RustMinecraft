use crate::{
    creative::{Inventory, SLOTS},
    render::hud::Hud,
    world::block::{self, StateId},
};
pub mod furnace;

#[derive(Clone, Copy)]
pub struct View<'a> {
    pub inventory: &'a Inventory,
    pub cursor: Option<(f64, f64)>,
    pub furnace: Option<(mc_simulation::Bag, mc_simulation::Furnace)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Slot {
    Item(usize),
    Bar(usize),
}
struct Layout {
    x: f32,
    grid: f32,
    bar: f32,
    size: f32,
}
impl Layout {
    fn new((w, h): (u32, u32), inv: &Inventory) -> Self {
        let rows = inv.catalog.len().div_ceil(SLOTS) as f32;
        let (w, h) = (w as f32, h as f32);
        let size = (w / (SLOTS as f32 + 1.))
            .min(h / (rows + 3.5))
            .min(64.)
            .max(1.);
        let grid = h * 0.5 - (rows + 1.) * size * 0.5;
        let bar = if inv.open() {
            grid + (rows + 0.75) * size
        } else {
            h - 1.2 * size
        };
        Self {
            x: (w - size * SLOTS as f32) * 0.5,
            grid,
            bar,
            size,
        }
    }
    fn pos(&self, slot: Slot) -> (f32, f32) {
        let (i, y) = match slot {
            Slot::Item(i) => (i, self.grid + (i / SLOTS) as f32 * self.size),
            Slot::Bar(i) => (i, self.bar),
        };
        (self.x + (i % SLOTS) as f32 * self.size, y)
    }
    fn hit(&self, inv: &Inventory, (x, y): (f64, f64)) -> Option<Slot> {
        (0..SLOTS)
            .map(Slot::Bar)
            .chain((0..inv.catalog.len()).map(Slot::Item))
            .find(|&slot| {
                let (l, t) = self.pos(slot);
                (l..l + self.size).contains(&(x as f32)) && (t..t + self.size).contains(&(y as f32))
            })
    }
}

pub fn click(inv: &mut Inventory, screen: (u32, u32), cursor: (f64, f64)) {
    match Layout::new(screen, inv).hit(inv, cursor) {
        Some(Slot::Bar(i)) => inv.selected = i,
        Some(Slot::Item(i)) => inv.slots[inv.selected] = inv.catalog[i],
        None => {}
    }
}
const WHITE: [f32; 4] = [0.97, 0.98, 1., 1.];
const GOLD: [f32; 4] = [1., 0.74, 0.25, 1.];
const DARK: [f32; 4] = [0.025, 0.04, 0.06, 0.92];
fn icon(hud: &mut Hud, x: f32, y: f32, size: f32, item: StateId) {
    let id = item.block();
    let [r, g, b] = block::info(id).color.map(|v| v as f32 / 255.);
    let shade = |f: f32| [r * f, g * f, b * f, 1.];
    let u = size / 16.;
    let mut rect =
        |a: f32, c: f32, w: f32, h: f32, color| hud.rect(x + a * u, y + c * u, w * u, h * u, color);
    if id == block::TORCH {
        rect(7., 5., 2., 9., [0.52, 0.31, 0.14, 1.]);
        rect(
            6.,
            2.,
            4.,
            4.,
            if !item.is_lit() { shade(0.3) } else { GOLD },
        );
    } else if block::is_plant(id) {
        for i in 0..5 {
            let h = if i % 2 == 0 { 6. } else { 10. };
            rect(3. + i as f32 * 2., 13. - h, 1.6, h, shade(1.));
        }
    } else {
        let top = if matches!(item.properties(), block::Properties::Slab { .. }) {
            7.
        } else {
            3.
        };
        let light = if item.lit() == Some(false) { 0.45 } else { 1. };
        rect(3., top, 10., 13. - top, shade(light * 0.78));
        rect(3., top, 10., 2., shade(light));
        rect(11., top + 2., 2., 11. - top, shade(light * 0.55));
        if block::is_glass(id) {
            rect(4., 5., 7., 7., DARK);
            rect(5., 6., 1., 3., WHITE);
        }
    }
}

pub fn draw(hud: &mut Hud, screen: (u32, u32), view: View<'_>) {
    if let Some((bag, machine)) = view.furnace {
        furnace::draw(hud, screen, view.cursor, bag, machine);
        return;
    }
    let inv = view.inventory;
    let layout = Layout::new(screen, inv);
    let s = layout.size;
    let (w, h) = (screen.0 as f32, screen.1 as f32);
    let scale = s / 32.;
    let hover = view
        .cursor
        .filter(|_| inv.open())
        .and_then(|p| layout.hit(inv, p));
    let name = match hover {
        Some(Slot::Item(i)) => inv.catalog[i],
        Some(Slot::Bar(i)) => inv.slots[i],
        None => inv.held(),
    };
    let mut label = block::info(name.block())
        .name
        .replace('_', " ")
        .to_ascii_uppercase();
    if name.lit() == Some(false) {
        label.push_str(" OFF");
    }
    let text_w = label.len() as f32 * 8. * scale;
    if inv.open() {
        hud.rect(0., 0., w, h, [0., 0., 0., 0.48]);
        hud.rect(
            layout.x - 0.25 * s,
            layout.grid - s,
            9.5 * s,
            layout.bar - layout.grid + 2.25 * s,
            DARK,
        );
        hud.text(
            layout.x,
            layout.grid - 0.65 * s,
            scale,
            GOLD,
            "CREATIVE   /   E TO CLOSE",
        );
    } else {
        for (t, color) in [(4., DARK), (2., WHITE)] {
            hud.rect((w - 16.) / 2., (h - t) / 2., 16., t, color);
            hud.rect((w - t) / 2., (h - 16.) / 2., t, 16., color);
        }
        hud.rect(
            (w - text_w) * 0.5 - s * 0.2,
            layout.bar - s * 0.58,
            text_w + s * 0.4,
            s * 0.5,
            DARK,
        );
    }
    hud.text(
        (w - text_w) * 0.5,
        layout.bar - s * 0.46,
        scale,
        WHITE,
        &label,
    );
    for slot in (0..SLOTS)
        .map(Slot::Bar)
        .chain((0..if inv.open() { inv.catalog.len() } else { 0 }).map(Slot::Item))
    {
        let (x, y) = layout.pos(slot);
        let selected = slot == Slot::Bar(inv.selected);
        let border = if selected {
            GOLD
        } else if Some(slot) == hover {
            WHITE
        } else {
            [0.29, 0.34, 0.37, 0.95]
        };
        hud.rect(x + 1., y + 1., s - 2., s - 2., border);
        let inset = if selected { s * 0.08 } else { s * 0.05 };
        hud.rect(x + inset, y + inset, s - 2. * inset, s - 2. * inset, DARK);
        let item = match slot {
            Slot::Item(i) => inv.catalog[i],
            Slot::Bar(i) => inv.slots[i],
        };
        icon(hud, x, y, s, item);
        if let Slot::Bar(i) = slot {
            hud.text(
                x + s * 0.08,
                y + s * 0.08,
                scale * 0.65,
                WHITE,
                &(i + 1).to_string(),
            );
        }
    }
}

#[test]
fn grid_and_click_share_coordinates() {
    let mut inv = Inventory {
        panel: crate::creative::Panel::Creative,
        ..Default::default()
    };
    for screen in [(320, 240), (1280, 720), (800, 1200)] {
        let layout = Layout::new(screen, &inv);
        let center = |slot| {
            let (x, y) = layout.pos(slot);
            ((x + layout.size / 2.) as f64, (y + layout.size / 2.) as f64)
        };
        click(&mut inv, screen, center(Slot::Bar(8)));
        for i in 0..inv.catalog.len() {
            click(&mut inv, screen, center(Slot::Item(i)));
            assert_eq!(inv.slots[8], inv.catalog[i]);
        }
        assert_eq!(
            layout.hit(&inv, center(Slot::Item(inv.catalog.len()))),
            None
        );
    }
}

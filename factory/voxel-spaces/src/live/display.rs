use super::*;
use crate::panel::{
    A, B, BLOCKED, Color, FOOT, RAY, STATIC, TOP, draw_axes, draw_block, scene_width, triple,
};
use simulation::Rejected;
use view::canvas::{BG, PANEL_BG, TEXT_ACCENT, TEXT_DIM, TEXT_MAIN, TEXT_OK, draw_text, fill_rect};
use view::raster::Viewport;

fn outline(view: &mut Viewport, pose: Pose, cell: Cell, tint: Color, overlay: bool) {
    let base = IVec3::from_array(cell).as_dvec3();
    for axis in 0..3 {
        let [u, v, w] = [axis, (axis + 1) % 3, (axis + 2) % 3].map(|i| DVec3::AXES[i]);
        for offset in [DVec3::ZERO, v, w, v + w] {
            let a = pose.point_to_world(base + offset);
            let b = a + pose.vector_to_world(u);
            view.line(
                view.project(a.as_vec3()),
                view.project(b.as_vec3()),
                tint,
                overlay,
            );
        }
    }
}

fn issue(error: Error) -> (String, Option<Cell>) {
    match error {
        Error::PartialObject(p) => (format!("PARTIAL OBJECT {p:?}"), Some(p)),
        Error::BrokenSupport(p) => (format!("CHECK SUPPORT {p:?}"), Some(p)),
        Error::Occupied(p) => (format!("OCCUPIED {p:?}"), Some(p)),
        Error::Outside(p) => (format!("OUT OF BOUNDS {p:?}"), None),
        Error::EmptySelection => ("EMPTY SELECTION".into(), None),
        Error::Inventory(reason) => (reason.into(), None),
        Error::Rule(Rejected::Blocked) => ("PLACEMENT BLOCKED".into(), None),
        Error::Rule(Rejected::Unsupported) => ("NEEDS SUPPORT".into(), None),
        _ => (format!("{error:?}"), None),
    }
}

impl Live {
    pub(super) fn grid_label(&self, id: SpaceId) -> (&'static str, Color) {
        if id == WORLD {
            ("WORLD", STATIC)
        } else if id == self.reference {
            ("B", B)
        } else {
            ("A", A)
        }
    }

    fn render_scene(
        &self,
        pixels: &mut [u8],
        w: usize,
        h: usize,
        hit: Option<SpaceHit>,
        fault: Option<Cell>,
    ) {
        let mut view = self.camera.viewport(pixels, w, h);
        for (id, grid) in self.spaces.iter() {
            let (_, tint) = self.grid_label(id);
            for (cell, state) in grid.occupied() {
                if state.member_offset().is_none() {
                    draw_block(&mut view, grid.pose(), cell, state, tint);
                }
            }
        }
        match &self.mode {
            Mode::Select(selection) => {
                for &cell in &selection.cells {
                    outline(&mut view, Pose::IDENTITY, cell, TEXT_OK, true);
                }
                view.marker(
                    Pose::IDENTITY.cell_center(selection.anchor).as_vec3(),
                    5,
                    RAY,
                );
                view.marker(
                    Pose::IDENTITY.cell_center(selection.corner).as_vec3(),
                    4,
                    TEXT_ACCENT,
                );
            }
            Mode::Moving(flight) => {
                draw_axes(&mut view, self.spaces.get(flight.id).unwrap().pose())
            }
            Mode::Build => {}
        }
        if let Some((space, cell)) = self.furnace {
            outline(
                &mut view,
                self.spaces.get(space).unwrap().pose(),
                cell,
                TEXT_OK,
                false,
            );
        }
        if let Some(hit) = hit {
            let pose = self.spaces.get(hit.space).unwrap().pose();
            outline(&mut view, pose, hit.local.cell, RAY, true);
            view.marker(hit.world_point.as_vec3(), 3, RAY);
            view.arrow(
                hit.world_point.as_vec3(),
                hit.world_normal.as_vec3() * 0.55,
                RAY,
            );
        }
        if let Some(cell) = fault {
            outline(&mut view, Pose::IDENTITY, cell, BLOCKED, true);
        }
    }

    pub(super) fn render(&self, w: usize, h: usize) -> Vec<u8> {
        let left = scene_width(w);
        let bottom = h - FOOT;
        let mut pixels = BG.repeat(w * h);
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
        let hit = self.aimed().map(|(hit, _, _)| hit);
        let (name, help, status) = match &self.mode {
            Mode::Select(selection) => (
                "ASSEMBLY",
                "GREEN SELECTED   RED CONFLICT   YELLOW ANCHOR   BLUE CORNER",
                selection.validate(&self.spaces).and(self.message),
            ),
            Mode::Build => (
                "BUILD",
                "A START SELECTION   LEFT REMOVE   RIGHT PLACE / USE",
                self.message,
            ),
            Mode::Moving(_) => (
                "IN FLIGHT",
                "LEFT REMOVE   RIGHT PLACE / USE   D RETURN AND DOCK   C CLOSE FURNACE",
                self.message,
            ),
        };
        let (message, fault, color) = match status {
            Ok(text) => (text.to_owned(), None, TEXT_OK),
            Err(error) => {
                let (text, cell) = issue(error);
                (text, cell, BLOCKED)
            }
        };
        self.render_scene(&mut pixels, w, h, hit, fault);
        let mut label =
            |x, y, scale, text: &str, color| draw_text(&mut pixels, w, h, x, y, scale, text, color);
        label(16, 16, 2, &format!("VOXEL SPACES  /  {name}"), TEXT_MAIN);
        label(
            left + 14,
            19,
            1,
            if self.paused { "PAUSED" } else { "LIVE" },
            TEXT_ACCENT,
        );
        label(16, bottom + 15, 1, help, TEXT_MAIN);
        label(
            16,
            bottom + 36,
            1,
            "MIDDLE DRAG ORBIT   WHEEL ZOOM   R CAMERA   SPACE PAUSE   RIGHT ARROW STEP   ESC EXIT",
            TEXT_DIM,
        );
        let row = ((bottom - TOP - 20) / 16).min(31);
        let mut line = |n: usize, s: &str, color| label(left + 14, TOP + 13 + row * n, 1, s, color);
        line(0, &message, color);
        if let Some(hit) = hit {
            let (label, tint) = self.grid_label(hit.space);
            let object = hit.local.object;
            line(
                2,
                &format!("{label}  /  {}", object.state.definition().name),
                tint,
            );
            line(
                3,
                &format!("CELL {:?}  N {:?}", hit.local.cell, hit.local.normal),
                RAY,
            );
            line(4, &format!("ROOT {:?}", object.root), TEXT_MAIN);
        } else {
            line(2, "AIM AT A BLOCK", TEXT_DIM);
        }
        match &self.mode {
            Mode::Select(selection) => {
                line(
                    6,
                    &format!("{} SELECTED CELLS", selection.cells.len()),
                    TEXT_OK,
                );
                line(7, &format!("ANCHOR {:?}", selection.anchor), RAY);
                line(8, &format!("CORNER {:?}", selection.corner), TEXT_ACCENT);
                line(10, "A   NEW ANCHOR", TEXT_MAIN);
                line(11, "LEFT   OPPOSITE CORNER", TEXT_MAIN);
                line(12, "UP / DOWN   CORNER HEIGHT", TEXT_MAIN);
                line(13, "RIGHT   ADD / REMOVE OBJECT", TEXT_MAIN);
                line(14, "ENTER   ASSEMBLE", TEXT_OK);
                line(15, "C   CANCEL AND BUILD", TEXT_DIM);
            }
            Mode::Moving(_) | Mode::Build => {
                if let Mode::Moving(flight) = &self.mode {
                    let grid = self.spaces.get(flight.id).unwrap();
                    line(
                        5,
                        &format!(
                            "A  {:.2} S   {} CELLS",
                            flight.elapsed.as_secs_f64(),
                            grid.occupied().count()
                        ),
                        A,
                    );
                    line(
                        6,
                        &format!("ORIGIN {}", triple(grid.pose().point_to_world(DVec3::ZERO))),
                        TEXT_DIM,
                    );
                }
                line(
                    8,
                    &format!("HELD  {}", self.held.definition().name),
                    TEXT_ACCENT,
                );
                line(9, "1 GLOWSTONE   2 STONE   3 DOOR", TEXT_MAIN);
                line(10, "4 FURNACE     5 SLAB", TEXT_MAIN);
                let count = |item| {
                    self.bag
                        .slots()
                        .iter()
                        .flatten()
                        .filter(|s| s.item() == item)
                        .map(|s| u16::from(s.count()))
                        .sum::<u16>()
                };
                line(
                    12,
                    &format!(
                        "BAG  SAND {}  LOG {}  GLASS {}",
                        count(Item::Sand),
                        count(Item::JungleLog),
                        count(Item::Glass)
                    ),
                    TEXT_MAIN,
                );
                if let Some((space, cell)) = self.furnace
                    && let Some(furnace) = self.spaces.get(space).unwrap().furnace(cell)
                {
                    let (label, tint) = self.grid_label(space);
                    line(13, &format!("FURNACE {label}  {cell:?}"), tint);
                    let [sand, log, glass] =
                        Slot::ALL.map(|slot| furnace.stack(slot).map_or(0, Stack::count));
                    line(
                        14,
                        &format!("F SAND {sand}   G LOG {log}   H GLASS {glass}"),
                        TEXT_OK,
                    );
                    line(
                        15,
                        &format!("COOK {}   BURN {}", furnace.cook(), furnace.burn()),
                        TEXT_MAIN,
                    );
                } else {
                    line(13, "RIGHT CLICK A FURNACE", TEXT_DIM);
                    line(14, "F SAND   G LOG   H TAKE GLASS", TEXT_DIM);
                }
            }
        }
        pixels
    }
}

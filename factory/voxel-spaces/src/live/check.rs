//! Replay window inputs at the default projection. Pixel coordinates are independent
//! of the ray computation so that a changed view or a stale target fails the check.
use super::*;
use simulation::{COOK_STEPS, FUEL_STEPS};

impl Live {
    pub(super) fn point(&mut self, x: u16, y: u16) -> crate::Result<()> {
        self.input(Input::Cursor {
            width: 1120,
            height: 680,
            x: f32::from(x),
            y: f32::from(y),
            drag: None,
        })?;
        Ok(())
    }

    fn click_cell(&mut self, button: MouseButton, id: SpaceId, cell: Cell) -> crate::Result<()> {
        let hit = self.aimed().map(|(hit, _, _)| hit);
        if hit.map(|h| (h.space, h.local.cell)) != Some((id, cell)) {
            return Err(format!("期望命中 {id:?} {cell:?}，实际 {hit:?}").into());
        }
        self.press(button);
        self.message?;
        Ok(())
    }

    pub fn check() -> crate::Result<Self> {
        use KeyCode::*;
        use MouseButton::{Left, Right};
        let mut live = Self::new()?;
        let before = live.spaces.clone();
        live.input(Input::Key(KeyC, false))?;
        live.point(202, 428)?;
        live.input(Input::Key(KeyA, false))?;
        live.point(384, 457)?;
        live.click_cell(Left, WORLD, [-2, 0, 1])?;
        live.input(Input::Key(ArrowUp, false))?;
        live.input(Input::Key(Enter, false))?;
        if live.message != Err(Error::PartialObject([-3, 1, 0])) || live.spaces != before {
            return Err("半扇门应当拒绝组装并保留原件".into());
        }
        live.point(287, 330)?;
        live.click_cell(Right, WORLD, [-3, 2, 0])?;
        let Mode::Select(selection) = &live.mode else {
            return Err("选区意外丢失".into());
        };
        selection.validate(&live.spaces)?;
        if selection.anchor != ANCHOR || selection.cells.len() != 14 {
            return Err("自选范围未包含整座平台或误选码头".into());
        }
        live.input(Input::Key(ArrowUp, false))?;
        live.input(Input::Key(Enter, false))?;
        let Mode::Moving(flight) = &live.mode else {
            return Err("补全门后组装失败".into());
        };
        let a = flight.id;
        let dock = live.spaces.get(WORLD)?.clone();
        live.tick(1.);
        live.point(270, 294)?;
        live.click_cell(Right, a, [1, 2, 1])?;
        live.point(253, 347)?;
        live.click_cell(Right, a, [0, 1, 1])?;
        live.input(Input::Key(KeyF, false))?;
        live.input(Input::Key(KeyG, false))?;
        live.tick(0.25);
        live.point(302, 399)?;
        live.click_cell(Right, a, [0, 0, 2])?;
        live.tick(0.25);
        live.point(303, 344)?;
        live.click_cell(Left, a, [0, 1, 2])?;
        if live.spaces.get(a)?.state([0, 1, 2]) != Ok(StateId::AIR) {
            return Err("拆除后仍占格".into());
        }
        live.tick(0.5);
        live.point(313, 366)?;
        live.click_cell(Right, a, [0, 0, 2])?;
        live.tick(4.);
        let grid = live.spaces.get(a)?;
        let oven = grid.furnace([0, 1, 1]).ok_or("移动平台熔炉丢失")?;
        if grid.object([1, 2, 1]).map_err(Error::from)?.state
            != block(block::DOOR).toggled().unwrap()
            || grid.state([0, 1, 2]) != Ok(block(block::GLOWSTONE))
            || oven.stack(Slot::Output) != Some(Stack::new(Item::Glass, 1)?)
            || oven.burn() != FUEL_STEPS - COOK_STEPS
            || oven.cook() != 0
            || live.spaces.get(WORLD)? != &dock
            || live.spaces.get(live.reference)? != before.get(live.reference)?
        {
            return Err(format!("运动中开门、拆放、熔炼或隔离检查失败，炉状态 {oven:?}").into());
        }
        live.input(Input::Key(KeyH, false))?;
        if !live
            .bag
            .slots()
            .contains(&Some(Stack::new(Item::Glass, 1)?))
            || !live.bag.slots().contains(&Some(Stack::new(Item::Sand, 7)?))
            || !live
                .bag
                .slots()
                .contains(&Some(Stack::new(Item::JungleLog, 3)?))
            || live
                .spaces
                .get(a)?
                .furnace([0, 1, 1])
                .unwrap()
                .stack(Slot::Output)
                .is_some()
        {
            return Err("取出玻璃后炉槽与背包不一致".into());
        }
        live.clear_cursor();
        Ok(live)
    }

    pub fn inspect(&self) {
        if let Mode::Moving(flight) = &self.mode {
            println!(
                "time={:?} anchor={} pose={:?}",
                flight.elapsed,
                flight.origin,
                flight.pose()
            );
        }
        for (id, grid) in self.spaces.iter() {
            let (label, _) = self.grid_label(id);
            println!("{label} {id:?} cells={}", grid.occupied().count());
            for (cell, state) in grid.occupied() {
                if state.member_offset().is_none() && state.block() != block::STONE {
                    println!("  {cell:?} {}", state.key());
                    if let Some(furnace) = grid.furnace(cell) {
                        println!("  {furnace:?}");
                    }
                }
            }
        }
        println!("bag={:?}", self.bag);
    }
}

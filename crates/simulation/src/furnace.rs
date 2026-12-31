//! Pure container operations. The host publishes both returned values together.
use super::Item;

pub const COOK_STEPS: u16 = 100;
pub const FUEL_STEPS: u16 = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stack {
    item: Item,
    count: u8,
}

impl Stack {
    pub fn new(item: Item, count: u8) -> Result<Self, &'static str> {
        if !(1..=Item::LIMIT).contains(&count) {
            return Err("COUNT MUST BE 1 TO 64");
        }
        Ok(Self { item, count })
    }

    pub fn item(self) -> Item {
        self.item
    }

    pub fn count(self) -> u8 {
        self.count
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Bag([Option<Stack>; 9]);

impl Bag {
    pub fn from_slots(slots: [Option<Stack>; 9]) -> Self {
        Self(slots)
    }

    pub fn slots(&self) -> &[Option<Stack>; 9] {
        &self.0
    }

    pub fn discard(mut self, index: usize, count: u8) -> Result<Self, &'static str> {
        take(self.0.get_mut(index).ok_or("INVALID BAG SLOT")?, count)?;
        Ok(self)
    }

    pub fn insert(mut self, stack: Stack) -> Result<Self, &'static str> {
        let mut left = stack.count;
        for other in self.0.iter_mut().flatten().filter(|s| s.item == stack.item) {
            let n = left.min(Item::LIMIT - other.count);
            other.count += n;
            left -= n;
            if left == 0 {
                return Ok(self);
            }
        }
        let empty = self.0.iter_mut().find(|s| s.is_none()).ok_or("BAG FULL")?;
        *empty = Some(Stack {
            count: left,
            ..stack
        });
        Ok(self)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    Input,
    Fuel,
    Output,
}

impl Slot {
    pub const ALL: [Self; 3] = [Self::Input, Self::Fuel, Self::Output];

    pub fn item(self) -> Item {
        match self {
            Self::Input => Item::Sand,
            Self::Fuel => Item::JungleLog,
            Self::Output => Item::Glass,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transfer {
    Deposit { index: usize, count: u8 },
    Withdraw { slot: Slot, count: u8 },
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Furnace {
    slots: [Option<Stack>; 3],
    burn: u16,
    cook: u16,
}

impl Furnace {
    pub fn from_parts(
        slots: [Option<Stack>; 3],
        burn: u16,
        cook: u16,
    ) -> Result<Self, &'static str> {
        let furnace = Self { slots, burn, cook };
        if Slot::ALL
            .into_iter()
            .any(|slot| furnace.stack(slot).is_some_and(|s| s.item != slot.item()))
            || burn >= FUEL_STEPS
            || cook >= COOK_STEPS
            || (cook > 0 && !furnace.can_cook())
        {
            return Err("INVALID FURNACE DATA");
        }
        Ok(furnace)
    }

    pub fn stack(self, slot: Slot) -> Option<Stack> {
        self.slots[slot as usize]
    }

    pub fn burn(self) -> u16 {
        self.burn
    }

    pub fn cook(self) -> u16 {
        self.cook
    }

    pub fn recover(self, bag: Bag) -> Result<Bag, &'static str> {
        self.slots.into_iter().flatten().try_fold(bag, Bag::insert)
    }

    pub fn transfer(mut self, mut bag: Bag, action: Transfer) -> Result<(Self, Bag), &'static str> {
        match action {
            Transfer::Deposit { index, count } => {
                let src = bag.0.get_mut(index).ok_or("INVALID BAG SLOT")?;
                let item = src.ok_or("EMPTY BAG SLOT")?.item;
                let slot = match item {
                    Item::Sand => Slot::Input,
                    Item::JungleLog => Slot::Fuel,
                    Item::Glass => return Err("USE SAND OR JUNGLE LOG"),
                };
                take(src, count)?;
                self.add(slot, count)?;
            }
            Transfer::Withdraw { slot, count } => {
                bag = bag.insert(take(&mut self.slots[slot as usize], count)?)?;
                if self.stack(Slot::Input).is_none() {
                    self.cook = 0;
                }
            }
        }
        Ok((self, bag))
    }

    fn add(&mut self, slot: Slot, count: u8) -> Result<(), &'static str> {
        let total = self.stack(slot).map_or(0, Stack::count) + count;
        self.slots[slot as usize] =
            Some(Stack::new(slot.item(), total).map_err(|_| "FURNACE SLOT FULL")?);
        Ok(())
    }

    fn can_cook(self) -> bool {
        self.stack(Slot::Input).is_some()
            && self
                .stack(Slot::Output)
                .is_none_or(|s| s.count < Item::LIMIT)
    }

    pub fn working(self) -> bool {
        self.burn > 0 || (self.can_cook() && self.stack(Slot::Fuel).is_some())
    }

    pub fn needs_commit(self, next: Self) -> bool {
        self.slots != next.slots || (self.burn > 0) != (next.burn > 0)
    }

    /// Skip to the next fuel or recipe boundary. A long frame costs at most one
    /// iteration per boundary, even when the machine runs out of work early.
    pub fn advance(mut self, mut steps: u64) -> Self {
        while steps != 0 && self.working() {
            if self.burn == 0 {
                take(&mut self.slots[Slot::Fuel as usize], 1).unwrap();
                self.burn = FUEL_STEPS;
            }
            let cooking = self.can_cook();
            let mut span = u64::from(self.burn).min(steps) as u16;
            if cooking {
                span = span.min(COOK_STEPS - self.cook);
                self.cook += span;
                if self.cook == COOK_STEPS {
                    take(&mut self.slots[Slot::Input as usize], 1).unwrap();
                    self.add(Slot::Output, 1).unwrap();
                    self.cook = 0;
                }
            }
            self.burn -= span;
            steps -= u64::from(span);
        }
        self
    }
}

fn take(slot: &mut Option<Stack>, count: u8) -> Result<Stack, &'static str> {
    let old = slot.ok_or("EMPTY SLOT")?;
    let taken = Stack::new(old.item, count)?;
    let left = old.count.checked_sub(count).ok_or("NOT ENOUGH ITEMS")?;
    *slot = (left != 0).then_some(Stack { count: left, ..old });
    Ok(taken)
}

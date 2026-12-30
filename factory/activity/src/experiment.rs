//! A small host: supply page requests and delayed publication, then record
//! the actual furnace rules once per eligible root and simulation step.

use mc_activity::{Area, ChunkPos, PLAYER_RADIUS};
use mc_simulation::{Furnace, Item, Slot, Stack};
use std::{collections::HashSet, rc::Rc};

pub const START: u16 = 1000;
pub const END: u16 = 1200;
pub const NEAR: ChunkPos = ChunkPos::new(0, 0);
pub const REMOTE: ChunkPos = ChunkPos::new(-7, 0);
pub const OUTER: ChunkPos = ChunkPos::new(5, 0);
pub const ROOTS: [(&str, ChunkPos); 3] = [("A", NEAR), ("B", REMOTE), ("C", OUTER)];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Inputs {
    pub player: ChunkPos,
    pub full_radius: u16,
    pub radius: u16,
    pub pin: bool,
    pub ready: bool,
}

impl Default for Inputs {
    fn default() -> Self {
        Self {
            player: NEAR,
            full_radius: 6,
            radius: PLAYER_RADIUS,
            pin: true,
            ready: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Case {
    Range(Inputs),
    Trip,
}

impl Case {
    fn inputs(self, step: u16) -> Inputs {
        match self {
            Self::Range(inputs) => inputs,
            Self::Trip => Inputs {
                player: match step {
                    ..=1020 => NEAR,
                    1021..=1040 => REMOTE,
                    _ => OUTER,
                },
                pin: !(1041..=1060).contains(&step),
                ready: !(1061..=1080).contains(&step),
                ..Inputs::default()
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zone {
    Outside,
    Waiting,
    FullOnly,
    Update,
}

pub struct Scope {
    pub inputs: Inputs,
    pub full: HashSet<ChunkPos>,
    pub selected: HashSet<ChunkPos>,
}

impl Scope {
    fn new(inputs: Inputs) -> Self {
        // Stand in for streaming. An explicit request supplies a full page
        // even outside the player's disk, but does not guarantee publication.
        let center = inputs.player;
        let disk = Area {
            center,
            radius: inputs.full_radius,
        };
        let r = i32::from(disk.radius);
        let pins = HashSet::from_iter(inputs.pin.then_some(REMOTE));
        let mut full = pins.clone();
        for z in center.z - r..=center.z + r {
            for x in center.x - r..=center.x + r {
                let pos = ChunkPos::new(x, z);
                if disk.contains(pos) {
                    full.insert(pos);
                }
            }
        }
        let mut selected = HashSet::new();
        Area {
            center,
            radius: inputs.radius,
        }
        .select_updates(&full, &pins, &mut selected);
        Self {
            inputs,
            full,
            selected,
        }
    }

    pub fn zone(&self, pos: ChunkPos) -> Zone {
        if !self.full.contains(&pos) {
            Zone::Outside
        } else if pos == REMOTE && !self.inputs.ready {
            Zone::Waiting
        } else if self.selected.contains(&pos) {
            Zone::Update
        } else {
            Zone::FullOnly
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Machine {
    pub furnace: Furnace,
    pub ticks: u16,
    pub advanced: bool,
}

impl Machine {
    fn loaded() -> Self {
        let sand = Stack::new(Item::Sand, 1).unwrap();
        let fuel = Stack::new(Item::JungleLog, 1).unwrap();
        Self {
            furnace: Furnace::from_parts([Some(sand), Some(fuel), None], 0, 0).unwrap(),
            ticks: 0,
            advanced: false,
        }
    }

    pub fn slots(self) -> [u8; 3] {
        Slot::ALL.map(|slot| self.furnace.stack(slot).map_or(0, Stack::count))
    }
}

pub struct Sample {
    pub scope: Rc<Scope>,
    pub machines: [Machine; 3],
}

pub struct Record {
    pub case: Case,
    samples: Vec<Sample>,
}

impl Record {
    pub fn run(case: Case) -> Self {
        let mut machines = [Machine::loaded(); 3];
        let mut scope = Rc::new(Scope::new(case.inputs(START)));
        let mut samples = Vec::with_capacity(usize::from(END - START + 1));
        for step in START..=END {
            let inputs = case.inputs(step);
            if scope.inputs != inputs {
                scope = Rc::new(Scope::new(inputs));
            }
            for ((_, pos), machine) in ROOTS.into_iter().zip(&mut machines) {
                machine.advanced =
                    step != START && scope.zone(pos) == Zone::Update && machine.furnace.working();
                if machine.advanced {
                    machine.furnace = machine.furnace.advance(1);
                    machine.ticks += 1;
                }
            }
            samples.push(Sample {
                scope: Rc::clone(&scope),
                machines,
            });
        }
        Self { case, samples }
    }

    pub fn at(&self, step: u16) -> &Sample {
        &self.samples[usize::from(step - START)]
    }
}

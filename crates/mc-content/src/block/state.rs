use super::{
    AIR, BlockId, Definition, INFO, Model, STONE_SLAB, Shape, WATER, accepts_opacity, catalog,
    id_named, is_plant,
};
use glam::Vec2;
use std::sync::LazyLock;

/// Only registered states can enter a voxel. Numeric slots are process-local.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
#[repr(transparent)]
pub struct StateId(u16);

#[derive(Clone, Copy, Debug)]
pub struct BlockState {
    pub block: BlockId,
    pub key: &'static str,
    pub model: &'static Model,
}

/// Horizontal front direction in game coordinates. The authored front points north (-Z).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Facing {
    North,
    East,
    South,
    West,
}

impl Facing {
    pub const ALL: [Self; 4] = [Self::North, Self::East, Self::South, Self::West];

    pub fn toward(dir: Vec2) -> Self {
        if dir.x.abs() > dir.y.abs() {
            if dir.x > 0. { Self::East } else { Self::West }
        } else if dir.y > 0. {
            Self::South
        } else {
            Self::North
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::North => "north",
            Self::East => "east",
            Self::South => "south",
            Self::West => "west",
        }
    }

    pub fn offset(self) -> [i32; 3] {
        match self {
            Self::North => [0, 0, -1],
            Self::East => [1, 0, 0],
            Self::South => [0, 0, 1],
            Self::West => [-1, 0, 0],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mount {
    Floor,
    Wall(Facing),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Properties {
    Plain,
    Grounded,
    Lit(bool),
    Mounted {
        lit: bool,
        mount: Mount,
    },
    Slab {
        upper: bool,
        full: BlockId,
    },
    Facing(Facing),
    Hinged {
        facing: Facing,
        open: bool,
    },
    /// Save-only reference. No copy of the root's mutable properties lives here.
    Member([u8; 3]),
}

pub(super) const SWITCH: [Properties; 2] = [Properties::Lit(true), Properties::Lit(false)];
pub(super) const HORIZONTAL: [Properties; 4] = {
    let [n, e, s, w] = Facing::ALL;
    [
        Properties::Facing(n),
        Properties::Facing(e),
        Properties::Facing(s),
        Properties::Facing(w),
    ]
};
pub(super) const DOOR: [Properties; 9] = {
    let mut states = [Properties::Member([0, 1, 0]); 9];
    let mut i = 0;
    while i < 8 {
        states[i] = Properties::Hinged {
            facing: Facing::ALL[i % 4],
            open: i >= 4,
        };
        i += 1;
    }
    states
};
pub(super) const BENCH: [Properties; 6] = [
    HORIZONTAL[0],
    HORIZONTAL[1],
    HORIZONTAL[2],
    HORIZONTAL[3],
    Properties::Member([1, 0, 0]),
    Properties::Member([0, 0, 1]),
];
pub(super) const MOUNTED: [Properties; 10] = {
    let mut states = [Properties::Plain; 10];
    let mut i = 0;
    while i < states.len() {
        let mount = match i % 5 {
            0 => Mount::Floor,
            side => Mount::Wall(Facing::ALL[side - 1]),
        };
        states[i] = Properties::Mounted { lit: i < 5, mount };
        i += 1;
    }
    states
};

pub(super) const fn slab(full: BlockId) -> [Properties; 2] {
    [
        Properties::Slab { upper: false, full },
        Properties::Slab { upper: true, full },
    ]
}

// Keep the default slots in BlockId order. Each block's other states occupy a contiguous range.
const EXTRA_START: [usize; INFO.len() + 1] = {
    let mut starts = [INFO.len(); INFO.len() + 1];
    let mut i = 0;
    while i < INFO.len() {
        assert!(!INFO[i].states.is_empty());
        starts[i + 1] = starts[i] + INFO[i].states.len() - 1;
        i += 1;
    }
    starts
};

static STATES: [(BlockId, Properties); StateId::COUNT] = {
    let mut states = [(AIR, Properties::Plain); StateId::COUNT];
    let mut i = 0;
    while i < INFO.len() {
        states[i] = (i as BlockId, INFO[i].states[0]);
        let mut j = 1;
        while j < INFO[i].states.len() {
            states[EXTRA_START[i] + j - 1] = (i as BlockId, INFO[i].states[j]);
            j += 1;
        }
        i += 1;
    }
    states
};

static KEYS: LazyLock<[String; StateId::COUNT]> = LazyLock::new(|| {
    std::array::from_fn(|i| {
        let (block, props) = STATES[i];
        let name = INFO[block as usize].name;
        match props {
            Properties::Plain | Properties::Grounded => name.to_owned(),
            Properties::Lit(lit) => format!("{name}[lit={lit}]"),
            Properties::Mounted { lit, mount } => {
                let side = match mount {
                    Mount::Floor => "floor",
                    Mount::Wall(side) => side.name(),
                };
                format!("{name}[lit={lit},mount={side}]")
            }
            // The lower slab has always used its bare name in MCVS and MCMD rosters.
            Properties::Slab { upper: false, .. } => name.to_owned(),
            Properties::Slab { upper: true, .. } => format!("{name}[half=top]"),
            Properties::Facing(side) => format!("{name}[facing={}]", side.name()),
            Properties::Hinged { facing, open } => {
                format!("{name}[facing={},open={open}]", facing.name())
            }
            Properties::Member([x, y, z]) => format!("{name}[part={x}_{y}_{z}]"),
        }
    })
});

impl StateId {
    pub const AIR: Self = Self(AIR);
    pub const COUNT: usize = EXTRA_START[INFO.len()];

    pub fn default_for(block: BlockId) -> Option<Self> {
        (usize::from(block) < INFO.len()).then_some(Self(block))
    }

    pub fn stone_slab(upper: bool) -> Self {
        Self(STONE_SLAB).with_half(upper).unwrap()
    }

    pub fn block(self) -> BlockId {
        STATES[self.slot()].0
    }

    pub fn definition(self) -> &'static Definition {
        &INFO[self.block() as usize]
    }

    pub fn properties(self) -> Properties {
        STATES[self.slot()].1
    }

    pub fn collision(self) -> &'static Shape {
        &catalog::model(self).collision
    }

    pub(super) fn with_properties(self, properties: Properties) -> Option<Self> {
        let index = self
            .definition()
            .states
            .iter()
            .position(|&p| p == properties)?;
        let block = self.block();
        Some(if index == 0 {
            Self(block)
        } else {
            Self((EXTRA_START[block as usize] + index - 1) as u16)
        })
    }

    pub fn key(self) -> &'static str {
        &KEYS[self.slot()]
    }

    pub fn facing(self) -> Option<Facing> {
        match self.properties() {
            Properties::Facing(side) | Properties::Hinged { facing: side, .. } => Some(side),
            _ => None,
        }
    }

    pub fn with_facing(self, facing: Facing) -> Option<Self> {
        self.with_properties(match self.properties() {
            Properties::Hinged { open, .. } => Properties::Hinged { facing, open },
            _ => Properties::Facing(facing),
        })
    }

    pub fn toggled(self) -> Option<Self> {
        let Properties::Hinged { facing, open } = self.properties() else {
            return None;
        };
        self.with_properties(Properties::Hinged {
            facing,
            open: !open,
        })
    }

    pub fn member_offset(self) -> Option<[i32; 3]> {
        match self.properties() {
            Properties::Member(delta) => Some(delta.map(i32::from)),
            _ => None,
        }
    }

    /// Offsets and save keys for the other cells, after applying the root's orientation.
    pub fn members(self) -> &'static [([i32; 3], Self)] {
        &catalog::model(self).members
    }

    pub fn with_half(self, upper: bool) -> Option<Self> {
        let Properties::Slab { full, .. } = self.properties() else {
            return None;
        };
        self.with_properties(Properties::Slab { upper, full })
    }

    pub fn with_mount(self, mount: Mount) -> Option<Self> {
        self.with_properties(Properties::Mounted {
            lit: self.is_lit(),
            mount,
        })
    }

    pub fn support_offset(self) -> Option<[i32; 3]> {
        match self.properties() {
            Properties::Grounded
            | Properties::Hinged { .. }
            | Properties::Mounted {
                mount: Mount::Floor,
                ..
            } => Some([0, -1, 0]),
            Properties::Mounted {
                mount: Mount::Wall(side),
                ..
            } => Some(side.offset()),
            _ => None,
        }
    }

    pub fn lit(self) -> Option<bool> {
        match self.properties() {
            Properties::Lit(lit) | Properties::Mounted { lit, .. } => Some(lit),
            _ => None,
        }
    }

    pub fn is_lit(self) -> bool {
        self.lit() == Some(true)
    }

    pub fn model_mode(self) -> &'static str {
        match self.block() {
            AIR | WATER => "procedural",
            id if is_plant(id) => "procedural",
            id if accepts_opacity(id) => "cube",
            _ => "block",
        }
    }

    pub fn slot(self) -> usize {
        usize::from(self.0)
    }

    pub fn from_slot(slot: u16) -> Option<Self> {
        (usize::from(slot) < Self::COUNT).then_some(Self(slot))
    }

    pub fn resolve(self) -> BlockState {
        BlockState {
            block: self.block(),
            key: self.key(),
            model: catalog::model(self),
        }
    }

    pub fn all() -> impl Iterator<Item = Self> {
        (0..Self::COUNT).map(|i| Self(i as u16))
    }

    pub fn roster() -> impl Iterator<Item = Self> {
        Self::all().filter(|&s| s != Self::AIR && s.member_offset().is_none())
    }

    /// Exact match also rejects missing, duplicate and out-of-order properties.
    pub fn from_key(key: &str) -> Option<Self> {
        Self::all().find(|s| s.key() == key)
    }

    pub fn from_command(text: &str) -> Option<Self> {
        id_named(text)
            .and_then(Self::default_for)
            .or_else(|| Self::from_key(text).filter(|s| s.member_offset().is_none()))
    }
}

const _: () = assert!(StateId::COUNT <= u16::MAX as usize + 1);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stable_keys_are_unique_and_complete() {
        assert_eq!(size_of::<StateId>(), 2);
        for id in StateId::all() {
            let state = id.resolve();
            assert_eq!(id.with_properties(id.properties()), Some(id));
            assert_eq!(StateId::from_key(state.key), Some(id));
            assert_eq!(id.block(), state.block);
            assert_eq!(
                StateId::from_command(INFO[state.block as usize].name),
                StateId::default_for(state.block)
            );
        }
        assert!(StateId::default_for(u16::MAX).is_none());
        for bad in [
            "glowstone",
            "glowstone[]",
            "glowstone[lit=1]",
            "glowstone[lit=true,lit=false]",
            "stone[lit=true]",
        ] {
            assert!(StateId::from_key(bad).is_none());
        }
    }

    #[test]
    fn placement_properties_preserve_canonical_names_and_reject_invalid_transitions() {
        assert_eq!(StateId::stone_slab(false).key(), "stone_slab");
        assert_eq!(StateId::stone_slab(true).key(), "stone_slab[half=top]");
        assert_eq!(StateId::from_key("stone_slab[half=bottom]"), None);
        for side in Facing::ALL {
            let furnace = StateId::from_command("furnace")
                .unwrap()
                .with_facing(side)
                .unwrap();
            assert_eq!(furnace.key(), format!("furnace[facing={}]", side.name()));
            assert_eq!(furnace.with_mount(Mount::Floor), None);
            for lit in [true, false] {
                let floor = StateId::from_key(&format!("torch[lit={lit},mount=floor]")).unwrap();
                let wall = floor.with_mount(Mount::Wall(side)).unwrap();
                assert_eq!(
                    wall.key(),
                    format!("torch[lit={lit},mount={}]", side.name())
                );
                assert_eq!(wall.support_offset(), Some(side.offset()));
                assert_eq!(wall.with_mount(Mount::Floor), Some(floor));
                assert_eq!(wall.with_facing(side), None);
                assert_eq!(wall.with_half(true), None);
            }
        }
    }
}

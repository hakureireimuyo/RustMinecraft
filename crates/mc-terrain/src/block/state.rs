use super::{
    AIR, BlockId, GLOWSTONE, INFO, Model, STONE_SLAB, TORCH, WATER, accepts_opacity, catalog,
    id_named, is_plant,
};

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

// The first slot per definition is its default. Extra variants follow all defaults.
const EXTRA: &[(BlockId, &str)] = &[
    (GLOWSTONE, "glowstone[lit=false]"),
    (TORCH, "torch[lit=true,mount=north]"),
    (TORCH, "torch[lit=true,mount=east]"),
    (TORCH, "torch[lit=true,mount=south]"),
    (TORCH, "torch[lit=true,mount=west]"),
    (TORCH, "torch[lit=false,mount=floor]"),
    (TORCH, "torch[lit=false,mount=north]"),
    (TORCH, "torch[lit=false,mount=east]"),
    (TORCH, "torch[lit=false,mount=south]"),
    (TORCH, "torch[lit=false,mount=west]"),
    (STONE_SLAB, "stone_slab[half=top]"),
];

impl StateId {
    pub const AIR: Self = Self(AIR);
    pub const COUNT: usize = INFO.len() + EXTRA.len();

    pub fn default_for(block: BlockId) -> Option<Self> {
        (usize::from(block) < INFO.len()).then_some(Self(block))
    }

    pub fn stone_slab(upper: bool) -> Self {
        if upper {
            Self::from_key("stone_slab[half=top]").unwrap()
        } else {
            Self(STONE_SLAB)
        }
    }

    pub fn block(self) -> BlockId {
        let i = usize::from(self.0);
        if i < INFO.len() {
            self.0
        } else {
            EXTRA[i - INFO.len()].0
        }
    }

    pub fn key(self) -> &'static str {
        let i = usize::from(self.0);
        if i >= INFO.len() {
            return EXTRA[i - INFO.len()].1;
        }
        match self.0 {
            GLOWSTONE => "glowstone[lit=true]",
            TORCH => "torch[lit=true,mount=floor]",
            _ => INFO[i].name,
        }
    }

    pub fn is_lit(self) -> bool {
        self.key().split_once('[').is_some_and(|(_, fields)| {
            fields
                .trim_end_matches(']')
                .split(',')
                .any(|v| v == "lit=true")
        })
    }

    pub fn model_mode(self) -> &'static str {
        match self.block() {
            AIR | WATER => "procedural",
            id if is_plant(id) => "procedural",
            id if accepts_opacity(id) => "cube",
            _ => "parts",
        }
    }

    pub(super) fn slot(self) -> usize {
        usize::from(self.0)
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

    /// Exact match also rejects missing, duplicate and out-of-order properties.
    pub fn from_key(key: &str) -> Option<Self> {
        Self::all().find(|s| s.key() == key)
    }

    pub fn from_command(text: &str) -> Option<Self> {
        id_named(text)
            .and_then(Self::default_for)
            .or_else(|| Self::from_key(text))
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
}

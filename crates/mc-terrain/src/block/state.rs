use super::{AIR, BlockId, GLOWSTONE, INFO, Model, id_named, model};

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
const EXTRA: &[BlockState] = &[BlockState {
    block: GLOWSTONE,
    key: "glowstone[lit=false]",
    model: &model::CUBE,
}];

impl StateId {
    pub const AIR: Self = Self(AIR);
    pub const COUNT: usize = INFO.len() + EXTRA.len();

    pub fn default_for(block: BlockId) -> Option<Self> {
        (usize::from(block) < INFO.len()).then_some(Self(block))
    }

    pub fn block(self) -> BlockId {
        let i = usize::from(self.0);
        if i < INFO.len() {
            self.0
        } else {
            EXTRA[i - INFO.len()].block
        }
    }

    pub fn resolve(self) -> BlockState {
        let i = usize::from(self.0);
        if i >= INFO.len() {
            return EXTRA[i - INFO.len()];
        }
        BlockState {
            block: self.0,
            model: INFO[i].model,
            key: match self.0 {
                GLOWSTONE => "glowstone[lit=true]",
                _ => INFO[i].name,
            },
        }
    }

    pub fn all() -> impl Iterator<Item = Self> {
        (0..Self::COUNT).map(|i| Self(i as u16))
    }

    /// Exact match also rejects missing, duplicate and out-of-order properties.
    pub fn from_key(key: &str) -> Option<Self> {
        Self::all().find(|s| s.resolve().key == key)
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

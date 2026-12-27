//! Inventory identity is independent of the placed block's properties.
use crate::block::{self, BlockId};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    Sand,
    JungleLog,
    Glass,
}

impl Item {
    pub const ALL: [Self; 3] = [Self::Sand, Self::JungleLog, Self::Glass];
    pub const LIMIT: u8 = 64;

    pub fn name(self) -> &'static str {
        block::INFO[self.block() as usize].name
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|item| item.name() == name)
    }

    pub fn block(self) -> BlockId {
        match self {
            Self::Sand => block::SAND,
            Self::JungleLog => block::JUNGLE_LOG,
            Self::Glass => block::GLASS,
        }
    }
}

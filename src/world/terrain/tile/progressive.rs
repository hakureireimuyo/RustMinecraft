//! CPU prototype. A cell covers disjoint columns, excluding shared mesh vertices.
mod bands;
#[cfg(test)]
mod tests;

use super::{BlockId, block};
use bands::Bands;
use std::{collections::HashMap, sync::Arc};

type Point = [i32; 2];

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
struct Cell {
    level: u8,
    origin: Point,
}

impl Cell {
    fn containing(point: Point, level: u8) -> Self {
        assert!((1..=16).contains(&level)); // area must fit u32
        let side = 1 << (level - 1);
        Self {
            level,
            origin: point.map(|v| v.div_euclid(side) * side),
        }
    }

    fn side(self) -> i32 {
        1 << (self.level - 1)
    }

    fn children(self) -> [Self; 4] {
        let [x, z] = self.origin;
        let half = self.side() / 2;
        [[x, z], [x + half, z], [x, z + half], [x + half, z + half]].map(|origin| Self {
            level: self.level - 1,
            origin,
        })
    }
}

// One cache per world and generator configuration. None means entirely unexplored.
trait Source {
    type Error;
    fn revision(&self, cell: Cell) -> Result<Option<u64>, Self::Error>;
    fn column(&self, point: Point) -> Result<Bands, Self::Error>;
    fn estimate(&self, point: Point, step: i32) -> Bands;
}

#[derive(Default)]
struct Known {
    area: u32,
    bands: Arc<Bands>,
    unknown_sample: Option<Point>,
}

struct Entry {
    revision: Option<u64>,
    known: Arc<Known>,
    display: Option<Arc<Bands>>,
}

#[derive(Default)]
struct Cache(HashMap<Cell, Entry>);

impl Cache {
    fn request<S: Source>(&mut self, source: &S, cell: Cell) -> Result<Arc<Bands>, S::Error> {
        assert!(cell.level >= 2);
        let known = self.resolve(source, cell, true)?;
        let entry = self.0.get_mut(&cell).unwrap();
        Ok(entry
            .display
            .get_or_insert_with(|| {
                let Some(point) = known.unknown_sample else {
                    return known.bands.clone();
                };
                let estimate = source.estimate(point, cell.side());
                let missing = (cell.side() as u32).pow(2) - known.area;
                Arc::new(Bands::merge([
                    (known.bands.as_ref(), 1),
                    (&estimate, missing),
                ]))
            })
            .clone())
    }

    fn resolve<S: Source>(
        &mut self,
        source: &S,
        cell: Cell,
        target: bool,
    ) -> Result<Arc<Known>, S::Error> {
        let revision = source.revision(cell)?;
        if let Some(entry) = self.0.get(&cell)
            && entry.revision == revision
        {
            return Ok(entry.known.clone());
        }
        let known = if revision.is_none() {
            Arc::new(Known {
                unknown_sample: Some(cell.origin),
                ..Known::default()
            })
        } else if cell.level == 1 {
            return Ok(Arc::new(Known {
                area: 1,
                bands: Arc::new(source.column(cell.origin)?),
                unknown_sample: None,
            }));
        } else {
            let mut children = Vec::with_capacity(4);
            for child in cell.children() {
                children.push(self.resolve(source, child, false)?);
            }
            Arc::new(Known {
                area: children.iter().map(|c| c.area).sum(),
                bands: Arc::new(Bands::merge(children.iter().map(|c| (c.bands.as_ref(), 1)))),
                unknown_sample: children.iter().find_map(|c| c.unknown_sample),
            })
        };
        if target || revision.is_some() {
            self.0.insert(
                cell,
                Entry {
                    revision,
                    known: known.clone(),
                    display: None,
                },
            );
        }
        Ok(known)
    }
}

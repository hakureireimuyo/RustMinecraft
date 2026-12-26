use super::{BlockId, block};
use std::collections::BTreeMap;

#[derive(Debug, PartialEq, Eq)]
struct Band {
    start: u16,
    end: u16,
    counts: Vec<(BlockId, u32)>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Bands(Vec<Band>);

impl Bands {
    pub(super) fn column(blocks: impl IntoIterator<Item = (u16, BlockId)>) -> Self {
        let mut bands = Self::default();
        for (y, id) in blocks {
            if id == block::AIR {
                continue;
            }
            if let Some(last) = bands.0.last_mut()
                && last.end == y
                && last.counts == [(id, 1)]
            {
                last.end += 1;
            } else {
                bands.0.push(Band {
                    start: y,
                    end: y + 1,
                    counts: vec![(id, 1)],
                });
            }
        }
        bands
    }

    // Only band boundaries can change the material histogram.
    pub(super) fn merge<'a>(sources: impl IntoIterator<Item = (&'a Self, u32)>) -> Self {
        let mut events = BTreeMap::<u16, Vec<(BlockId, i64)>>::new();
        for (bands, weight) in sources {
            for band in &bands.0 {
                for &(id, count) in &band.counts {
                    let delta = i64::from(count) * i64::from(weight);
                    events.entry(band.start).or_default().push((id, delta));
                    events.entry(band.end).or_default().push((id, -delta));
                }
            }
        }
        let mut result = Self::default();
        let mut active = BTreeMap::new();
        let mut start = 0;
        for (end, changes) in events {
            if !active.is_empty() {
                let counts: Vec<_> = active.iter().map(|(&id, &n)| (id, n)).collect();
                if let Some(last) = result.0.last_mut()
                    && last.end == start
                    && last.counts == counts
                {
                    last.end = end;
                } else {
                    result.0.push(Band { start, end, counts });
                }
            }
            for (id, delta) in changes {
                let count = active.entry(id).or_insert(0);
                *count = u32::try_from(i64::from(*count) + delta).unwrap();
                if *count == 0 {
                    active.remove(&id);
                }
            }
            start = end;
        }
        result
    }

    pub(super) fn at(&self, y: u16) -> &[(BlockId, u32)] {
        let i = self.0.partition_point(|band| band.end <= y);
        self.0
            .get(i)
            .filter(|band| band.start <= y)
            .map_or(&[], |band| &band.counts)
    }
}

//! 单个已就绪近景聚簇的发布表。句柄由宿主拥有，提交只转移所有权，不执行上传。
//! 覆盖时从旧范围删去所有被替换段（包括变空的段），最后一个可见段移除才归还整块。
use crate::{
    cluster::ClusterPos,
    update::{Band, bands},
};
use grid::coords::{ChunkPos, SectionPos};
use std::collections::BTreeSet;

pub trait SectionSource {
    /// 打包前的体素段号。只返回还有索引的段，每段至多一次。
    fn owners(&self) -> impl Iterator<Item = SectionPos>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Patch,
    Rebuild,
    Compact,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    cluster: ClusterPos,
    revision: u64,
    kind: Kind,
    bands: Vec<Band>,
}

impl Plan {
    pub fn kind(&self) -> Kind {
        self.kind
    }
    /// 局部任务按此顺序提交，每个范围一个结果。整簇重建和整理各提交一个结果。
    pub fn bands(&self) -> &[Band] {
        &self.bands
    }
}

struct Allocation<T> {
    item: T,
    visible: BTreeSet<SectionPos>,
}

pub struct Layout<T> {
    cluster: ClusterPos,
    revision: u64,
    published: u64,
    dirty: BTreeSet<SectionPos>,
    covered: BTreeSet<SectionPos>,
    live: Vec<Allocation<T>>,
}

fn cluster_of(s: SectionPos) -> ClusterPos {
    ClusterPos::from_chunk(ChunkPos::new(s.x, s.z))
}

impl<T: SectionSource> Layout<T> {
    pub fn new(cluster: ClusterPos, base: T) -> Self {
        let visible = base.owners().collect::<BTreeSet<_>>();
        assert!(visible.iter().all(|&s| cluster_of(s) == cluster));
        Self {
            cluster,
            revision: 0,
            published: 0,
            dirty: BTreeSet::new(),
            covered: BTreeSet::new(),
            live: vec![Allocation {
                item: base,
                visible,
            }],
        }
    }

    /// 调用方在更新前按聚簇划分影响集合。每次编辑使所有在途计划失效。
    pub fn invalidate(&mut self, sections: BTreeSet<SectionPos>) {
        if sections.is_empty() {
            return;
        }
        assert!(sections.iter().all(|&s| cluster_of(s) == self.cluster));
        self.revision = self.revision.checked_add(1).expect("建网代次溢出");
        self.dirty.extend(sections);
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn published(&self) -> u64 {
        self.published
    }
    pub fn dirty(&self) -> &BTreeSet<SectionPos> {
        &self.dirty
    }
    pub fn covered(&self) -> &BTreeSet<SectionPos> {
        &self.covered
    }

    pub fn plan(&self, kind: Kind) -> Option<Plan> {
        let groups = match kind {
            Kind::Compact if self.dirty.is_empty() && !self.covered.is_empty() => Vec::new(),
            Kind::Rebuild if !self.dirty.is_empty() => Vec::new(),
            Kind::Patch if !self.dirty.is_empty() => bands(&self.dirty),
            _ => return None,
        };
        Some(Plan {
            cluster: self.cluster,
            revision: self.revision,
            kind,
            bands: groups,
        })
    }

    /// 可在设备分配前预检，真正切换时再次校验，防止迟到的整理覆盖新编辑。
    pub fn current(&self, plan: &Plan) -> bool {
        self.cluster == plan.cluster
            && self.revision == plan.revision
            && self.plan(plan.kind).as_ref() == Some(plan)
    }

    fn validate(&self, plan: &Plan, items: &[T]) -> Option<Vec<BTreeSet<SectionPos>>> {
        if !self.current(plan) || items.len() != plan.bands.len().max(1) {
            return None;
        }
        let mut owners = Vec::with_capacity(items.len());
        for (i, item) in items.iter().enumerate() {
            let mut visible = BTreeSet::new();
            for key in item.owners() {
                if cluster_of(key) != self.cluster
                    || plan.bands.get(i).is_some_and(|band| !band.contains(key))
                    || !visible.insert(key)
                {
                    return None;
                }
            }
            owners.push(visible);
        }
        Some(owners)
    }

    /// 成功返回待退休的旧分配和空结果。过期、缺项或归属错误会退回整批新分配。
    pub fn publish(&mut self, plan: &Plan, items: Vec<T>) -> Result<Vec<T>, Vec<T>> {
        let Some(owners) = self.validate(plan, &items) else {
            return Err(items);
        };
        if plan.kind == Kind::Patch {
            for old in &mut self.live {
                old.visible.retain(|s| !self.dirty.contains(s));
            }
            self.covered.append(&mut self.dirty);
        } else {
            for old in &mut self.live {
                old.visible.clear();
            }
            self.dirty.clear();
            self.covered.clear();
        }
        self.live.extend(
            items
                .into_iter()
                .zip(owners)
                .map(|(item, visible)| Allocation { item, visible }),
        );
        self.published = plan.revision;
        Ok(self
            .live
            .extract_if(.., |a| a.visible.is_empty())
            .map(|a| a.item)
            .collect())
    }

    pub fn live(&self) -> impl Iterator<Item = (&T, &BTreeSet<SectionPos>)> {
        self.live.iter().map(|a| (&a.item, &a.visible))
    }

    pub fn into_items(self) -> impl Iterator<Item = T> {
        self.live.into_iter().map(|a| a.item)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    impl SectionSource for Vec<SectionPos> {
        fn owners(&self) -> impl Iterator<Item = SectionPos> {
            self.iter().copied()
        }
    }

    #[test]
    fn reject_wrong_owners_missing_packets_and_a_late_compaction() {
        let a = SectionPos::new(0, 0, 0);
        let b = SectionPos::new(1, 0, 0);
        let mut layout = Layout::new(ClusterPos { x: 0, z: 0 }, vec![a, b]);
        layout.invalidate(BTreeSet::from([a, b]));
        let patch = layout.plan(Kind::Patch).unwrap();
        for invalid in [
            vec![vec![a]],
            vec![vec![b], vec![a]],
            vec![vec![a, a], vec![]],
        ] {
            assert_eq!(layout.publish(&patch, invalid.clone()), Err(invalid));
            assert_eq!(layout.live().next().unwrap().1, &BTreeSet::from([a, b]));
            assert_eq!(layout.published(), 0);
            assert!(layout.current(&patch));
        }
        layout.publish(&patch, vec![vec![a], vec![]]).unwrap();
        let late = layout.plan(Kind::Compact).unwrap();
        layout.invalidate(BTreeSet::from([a]));
        let clear = layout.plan(Kind::Patch).unwrap();
        layout.publish(&clear, vec![vec![]]).unwrap();
        assert!(layout.publish(&late, vec![vec![a]]).is_err());
        assert_eq!(layout.live().count(), 0);
        assert_eq!(layout.published(), 2);
    }
}

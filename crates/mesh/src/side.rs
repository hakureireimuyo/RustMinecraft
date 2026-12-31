/// 从当前实体段扣除邻列中按高度升序排列的遮挡段，逐段输出外露侧壁。
/// 邻列缺失时只封悬空层。已知空列则会露出包含地底的整个侧面。
pub fn exposed_side(
    mut lo: u16,
    hi: u16,
    neighbor: Option<impl Iterator<Item = (u16, u16)>>,
    mut emit: impl FnMut(u16, u16),
) {
    if neighbor.is_none() && lo == 0 {
        return;
    }
    for (start, end) in neighbor.into_iter().flatten() {
        if start >= hi {
            break;
        }
        if lo < start {
            emit(lo, start);
        }
        lo = lo.max(end);
        if lo >= hi {
            return;
        }
    }
    if lo < hi {
        emit(lo, hi);
    }
}

#[cfg(test)]
#[test]
fn missing_empty_and_layered_neighbors_expose_different_walls() {
    let walls = |lo, neighbor: Option<&[(u16, u16)]>| {
        let mut ranges = Vec::new();
        exposed_side(lo, 90, neighbor.map(|s| s.iter().copied()), |a, b| {
            ranges.push((a, b));
        });
        ranges
    };
    assert!(walls(0, None).is_empty());
    assert_eq!(walls(25, None), [(25, 90)]);
    assert_eq!(walls(0, Some(&[])), [(0, 90)]);
    assert_eq!(walls(0, Some(&[(0, 40), (60, 70)])), [(40, 60), (70, 90)]);
}

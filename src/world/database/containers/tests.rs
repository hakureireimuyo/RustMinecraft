use super::*;
use crate::world::{
    block,
    database::{
        Session,
        tests::{Temp, state, terrain},
    },
};

const ROOT: Cell = [-1, 31, 3];
const PAGE: ChunkPos = ChunkPos::new(-1, 0);

fn hot() -> Furnace {
    Furnace::from_parts(
        [Some(Stack::new(Item::Sand, 2).unwrap()), None, None],
        173,
        27,
    )
    .unwrap()
}

fn sealed(mut data: Vec<u8>, root: Option<Cell>) -> Vec<u8> {
    data.truncate(data.len() - 4);
    data.extend_from_slice(&checksum(root, &data).to_le_bytes());
    data
}

#[test]
fn container_formats_validate_names_counts_roles_timers_and_framing() -> Result<()> {
    let bag = Bag::default().insert(Stack::new(Item::Glass, 64)?)?;
    let inventory = encode_bag(bag);
    let machine = encode_entity(ROOT, hot());
    assert_eq!(decode_bag(&inventory)?, bag);
    assert_eq!(decode_entity(ROOT, &machine)?, hot());
    assert!(decode_entity([1, 31, 3], &machine).is_err());
    assert!(decode_entity(ROOT, &encode_entity(ROOT, Furnace::default())).is_err());
    for (data, root, invalid) in [
        (&inventory, None, &[0, 4, 5, 6, 11][..]),
        (&machine, Some(ROOT), &[0, 4, 5, 12, 13, 17, 21, 23][..]),
    ] {
        let bad = |b: &[u8]| match root {
            Some(p) => decode_entity(p, b).is_err(),
            None => decode_bag(b).is_err(),
        };
        for n in 0..data.len() {
            assert!(bad(&data[..n]));
        }
        for &index in invalid {
            let mut copy = data.clone();
            copy[index] = 255;
            assert!(bad(&sealed(copy, root)), "{index}");
        }
        let mut extra = data.clone();
        extra.push(0);
        assert!(bad(&sealed(extra, root)));
        let mut wrong_crc = data.clone();
        *wrong_crc.last_mut().unwrap() ^= 1;
        assert!(bad(&wrong_crc));
    }
    let mut wrong = machine.clone();
    wrong[12..19].rotate_right(1);
    assert!(decode_entity(ROOT, &sealed(wrong, Some(ROOT))).is_err());
    assert!(Furnace::from_parts([None; 3], 0, 1).is_err());
    Ok(())
}

#[test]
fn restore_replays_player_and_entity_together_and_rejects_corrupt_snapshots() -> Result<()> {
    let dir = Temp::new();
    let path = dir.0.join("world.sqlite");
    let copy = dir.0.join("backup.sqlite");
    let mut session = Session::open(&path, Some(terrain()))?;
    let mut page = Voxels::empty(&session.header, PAGE)?;
    page.set(ROOT, block::FURNACE)?;
    let bag = Bag::default().insert(Stack::new(Item::Sand, 4)?)?;
    let changes = Changes::from([(ROOT, (Furnace::default(), hot()))]);
    session.save_batch(state(10.), &mut [page], bag, &changes)?;
    session.backup(&copy)?;
    let clear = Changes::from([(ROOT, (hot(), Furnace::default()))]);
    session.save_batch(state(15.), &mut [], Bag::default(), &clear)?;
    session.restore(&copy, &dir.0.join("before.sqlite"))?;
    assert_eq!(session.header.bag, bag);
    assert_eq!(session.load(PAGE)?.unwrap().entities[&ROOT], hot());
    let current = session.header.clone();
    Connection::open(&copy)?.execute("UPDATE block_entities SET payload=x'00'", [])?;
    assert!(
        session
            .restore(&copy, &dir.0.join("before2.sqlite"))
            .is_err()
    );
    assert_eq!(session.header, current);
    assert_eq!(session.load(PAGE)?.unwrap().entities[&ROOT], hot());

    let wrong = [-2, 31, 3];
    session.db.execute(
        "UPDATE block_entities SET x=-2,payload=?",
        [encode_entity(wrong, hot())],
    )?;
    assert!(session.load(PAGE).is_err());
    assert!(session.backup(&dir.0.join("invalid.sqlite")).is_err());
    session.db.execute("UPDATE block_entities SET x=0", [])?;
    assert!(session.load(PAGE).is_err());
    Ok(())
}

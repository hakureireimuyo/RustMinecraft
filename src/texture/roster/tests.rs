use super::*;
use rusqlite::Connection;
use std::fs;

fn temp_db_path(label: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "mc-roster-db-{label}-{}-{}.sqlite",
        std::process::id(),
        getrandom::u32().unwrap_or(0)
    ))
}

#[test]
fn creates_sqlite_roster_from_non_air_blocks_and_stays_idempotent() {
    let path = temp_db_path("create");
    let blocks: Vec<&str> = crate::world::block::material_names().collect();
    assert!(!blocks.contains(&"air"));
    assert!(blocks.contains(&"stone") && blocks.contains(&"grass"));

    let first = sync(&path, &blocks).unwrap();
    assert!(first.created);
    assert_eq!(first.total, blocks.len());
    assert_eq!(first.added.len(), blocks.len());
    assert_eq!(first.bound, 0);
    assert!(first.preserved_unknown.is_empty());
    assert!(pack::check_pack(&path).unwrap().is_empty());
    let conn = Connection::open(&path).unwrap();
    conn.execute(
        "INSERT INTO model_roster VALUES ('stale', 'stale', 'parts')",
        [],
    )
    .unwrap();

    let second = sync(&path, &blocks).unwrap();
    assert!(!second.created);
    assert_eq!(second.total, blocks.len());
    assert!(second.added.is_empty());
    use crate::world::block::StateId;
    let count: usize = conn
        .query_row("SELECT COUNT(*) FROM model_roster", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, StateId::roster().count());
    for state in StateId::roster() {
        let mode: String = conn
            .query_row(
                "SELECT mode FROM model_roster WHERE state_key = ?1",
                [state.key()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(mode, state.model_mode());
    }
    drop(conn);
    let _ = fs::remove_file(path);
}

#[test]
fn sync_preserves_originals_order_bindings_and_explicit_clears() {
    let path = temp_db_path("preserve");
    let model = "models/blocks/door.glb";
    let bytes = include_bytes!("../../../crates/mc-content/models/door.glb");
    pack::import_staged(
        &path,
        &[pack::StagedFile {
            logical_path: model.into(),
            bytes: bytes.to_vec(),
        }],
    )
    .unwrap();
    pack::set_block_faces(&path, "grass", &[("top", "moss"), ("front", "")]).unwrap();
    pack::set_block_all(&path, "custom_ore", "ore").unwrap();
    pack::set_block_all(&path, "glass", "panel").unwrap();
    let conn = Connection::open(&path).unwrap();
    conn.execute("UPDATE block_roster SET translucent = 0", [])
        .unwrap();
    let report = sync(&path, &["stone", "grass", "glass", "ice"]).unwrap();
    assert_eq!(report.added, ["stone", "ice"]);
    assert_eq!(report.preserved_unknown, ["custom_ore"]);
    assert_eq!((report.total, report.bound), (5, 3));
    assert_eq!(pack::read_original(&path, model).unwrap(), bytes);
    let field = |sql| {
        conn.query_row::<String, _, _>(sql, [], |r| r.get(0))
            .unwrap()
    };
    assert_eq!(
        field(
            "SELECT group_concat(block_id, ',') FROM (SELECT block_id FROM block_roster ORDER BY sort_order)"
        ),
        "grass,custom_ore,glass,stone,ice"
    );
    assert_eq!(
        field("SELECT material FROM block_faces WHERE block_id='grass' AND face='front'"),
        ""
    );
    assert_eq!(
        field("SELECT material FROM block_faces WHERE block_id='grass' AND face='top'"),
        "moss"
    );
    assert_eq!(
        field("SELECT all_material FROM block_roster WHERE block_id='custom_ore'"),
        "ore"
    );
    assert_eq!(
        field(
            "SELECT group_concat(block_id, ',') FROM (SELECT block_id FROM block_roster WHERE translucent = 1 ORDER BY sort_order)"
        ),
        "glass,ice"
    );
    drop(conn);
    fs::remove_file(path).unwrap();
}

#[test]
fn roster_failure_rolls_back_model_refresh_and_partial_additions() {
    let path = temp_db_path("rollback");
    sync(&path, &["stone"]).unwrap();
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(
        "INSERT INTO model_roster VALUES ('stale','stone','cube');
         UPDATE block_roster SET sort_order = 9223372036854775806;",
    )
    .unwrap();
    let err = sync(&path, &["stone", "ice", "glass"]).unwrap_err();
    assert!(err.contains("排序号") && err.contains("glass"));
    assert_eq!(
        conn.query_row("SELECT count(*) FROM block_roster", [], |r| r
            .get::<_, usize>(0))
            .unwrap(),
        1
    );
    assert!(
        conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM model_roster WHERE state_key = 'stale')",
            [],
            |r| r.get::<_, bool>(0)
        )
        .unwrap()
    );
    drop(conn);
    fs::remove_file(path).unwrap();
}

#[test]
fn roster_rejects_foreign_files_wrong_versions_authoring_and_drafts_without_edits() {
    let path = temp_db_path("reject");
    fs::write(&path, b"not SQLite").unwrap();
    assert!(sync(&path, &["stone"]).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"not SQLite");
    fs::remove_file(&path).unwrap();
    for (sql, expected) in [
        (
            "UPDATE meta SET value='99' WHERE key='format_version'",
            "99",
        ),
        (
            "UPDATE meta SET value='library' WHERE key='kind'",
            "library",
        ),
        ("CREATE TABLE drafts(data BLOB)", "drafts"),
    ] {
        sync(&path, &["stone"]).unwrap();
        Connection::open(&path).unwrap().execute_batch(sql).unwrap();
        let before = fs::read(&path).unwrap();
        assert!(sync(&path, &["glass"]).unwrap_err().contains(expected));
        assert!(pack::check_pack(&path).unwrap_err().contains(expected));
        assert_eq!(fs::read(&path).unwrap(), before);
        fs::remove_file(&path).unwrap();
    }
}

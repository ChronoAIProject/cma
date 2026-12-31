use cma_core_store::workspace_directory_tombstones::{
    append_dir_tombstones, clear_dir_tombstones, parse_dir_tombstones,
    rules::{tombstone_is_control, tombstone_parent_matches, TombstoneParentFacts},
    DirTombstone, IncarnationPath,
};
use mongodb::bson::{doc, Bson};

#[test]
fn tombstone_text_preserves_home_and_component_rules() {
    let parent = || TombstoneParentFacts {
        owner: "owner",
        revision: 7,
        status: "active",
    };
    assert!(tombstone_parent_matches(parent(), parent()));
    assert!(!tombstone_parent_matches(
        parent(),
        TombstoneParentFacts {
            revision: 6,
            ..parent()
        }
    ));
    assert!(!tombstone_parent_matches(
        parent(),
        TombstoneParentFacts {
            owner: "other",
            ..parent()
        }
    ));
    let retired = || TombstoneParentFacts {
        status: "retired",
        ..parent()
    };
    assert!(!tombstone_parent_matches(retired(), retired()));
    assert!((0..=0x10ffff)
        .filter_map(char::from_u32)
        .all(|c| tombstone_is_control(c as u32) == c.is_control()));
    let good = IncarnationPath {
        incarnation_id: "run-1".into(),
        path: "/home/cma/.project/tree".into(),
    };
    for path in [
        "/home/cma/",
        "/home/cma/a/../b",
        "/home/cma/a/./b",
        "/home/cma/a//b",
        "/outside/a",
        "/home/cma/a\u{85}",
    ] {
        let bad = IncarnationPath {
            path: path.into(),
            ..good.clone()
        };
        assert!(append_dir_tombstones("home-a", &[bad]).is_err());
    }
    assert!(append_dir_tombstones(
        "home-a",
        &[IncarnationPath {
            incarnation_id: "".into(),
            ..good.clone()
        }]
    )
    .is_err());
    assert!(append_dir_tombstones("home-a", &[]).ok().unwrap().is_none());
    assert_eq!(
        append_dir_tombstones("home-a", &[good.clone(), good])
            .ok()
            .unwrap(),
        Some(doc! {
            "$addToSet":{"pending_dir_tombstones":{"$each":[
                {"home_identity":"home-a", "incarnation_id":"run-1", "path":"/home/cma/.project/tree"},
            ]}},
        })
    );
    let local = DirTombstone {
        home_identity: "home-a".into(),
        incarnation_id: "run-1".into(),
        path: "/home/cma/.project/tree".into(),
    };
    let foreign = DirTombstone {
        home_identity: "home-b".into(),
        ..local.clone()
    };
    assert!(clear_dir_tombstones("home-a", &[local.clone(), foreign]).is_err());
    assert_eq!(
        clear_dir_tombstones("home-a", &[local.clone()])
            .ok()
            .unwrap(),
        Some(doc! {
            "$pull":{"pending_dir_tombstones":{"$in":[
                {"home_identity":"home-a", "incarnation_id":"run-1", "path":"/home/cma/.project/tree"},
            ]}},
        })
    );
    let stored = doc! {"rows":[
        {"home_identity":"home-b", "incarnation_id":"", "path":"/foreign"},
        {"home_identity":"home-a", "incarnation_id":"run-1", "path":"/home/cma/.project/tree"},
    ]};
    assert_eq!(
        parse_dir_tombstones(stored.get("rows"), "home-a")
            .ok()
            .unwrap(),
        vec![local]
    );
    assert!(parse_dir_tombstones(Some(&Bson::Null), "home-a").is_err());
}

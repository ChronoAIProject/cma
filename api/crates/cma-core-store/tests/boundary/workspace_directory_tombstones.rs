use cma_core_store::workspace_directory_tombstones::{
    append_dir_tombstones, clear_dir_tombstones, parse_dir_tombstones,
    rules::{tombstone_parent_matches, tombstone_path_allowed, TombstoneParentFacts},
    DirTombstone, IncarnationPath,
};
use layer2_core::{sandbox::SandboxHome, SandboxId};
use layer3_adapter::{HomeVolumeMode, HomeVolumePolicy};
use mongodb::bson::{doc, Bson};

fn policy() -> HomeVolumePolicy {
    HomeVolumePolicy {
        mode: HomeVolumeMode::LegacySnapshot,
        storage_class: "standard".into(),
        capacity_gib: 20,
        template_name: "template-a".into(),
        template_generation: "generation-a".into(),
    }
}

#[test]
fn tombstone_parent_keeps_its_whole_home() {
    let home = |volume: &str, released| {
        let mut home = SandboxHome::reserve(&SandboxId("sbx_a".into()), policy()).unwrap();
        home.request.volume_id = volume.into();
        home.released = released;
        Some(Box::new(home))
    };
    let (kept, foreign) = (home("home_a", false), home("home_b", false));
    let (released, missing) = (home("home_a", true), None);
    let parent = |status, home| TombstoneParentFacts {
        owner: "owner",
        revision: 7,
        status,
        home,
    };
    let accepts =
        |observed| tombstone_parent_matches(parent("active", &kept), observed, PartialEq::eq);
    assert!(accepts(parent("active", &kept)));
    for other in [&foreign, &released, &missing] {
        assert!(!accepts(parent("active", other)));
    }
    assert!(!accepts(TombstoneParentFacts {
        revision: 6,
        ..parent("active", &kept)
    }));
    assert!(!accepts(TombstoneParentFacts {
        owner: "other",
        ..parent("active", &kept)
    }));
    assert!(!accepts(parent("paused", &kept)));
    assert!(!tombstone_parent_matches(
        parent("retired", &kept),
        parent("retired", &kept),
        PartialEq::eq
    ));
}

#[test]
fn tombstone_text_preserves_home_and_component_rules() {
    // Every scalar, as part of a name and as part of an incarnation.
    for c in (0..=0x10ffff).filter_map(char::from_u32) {
        let mut text = String::from("/home/cma/a");
        text.push(c);
        text.push('b');
        assert_eq!(tombstone_path_allowed("run", &text), !c.is_control());
        assert_eq!(
            tombstone_path_allowed(&text, "/home/cma/a"),
            !c.is_control()
        );
    }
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
        clear_dir_tombstones("home-a", std::slice::from_ref(&local))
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

#[test]
fn confirmed_directories_keep_their_order_and_complete_identity() {
    use layer2_core::sandbox::store::SandboxStoreError;
    use cma_core_store::workspace_admission_retry::ApplyError;

    let missing = doc! {};
    assert!(matches!(
        parse_dir_tombstones(missing.get("rows"), "home-a"),
        Ok(rows) if rows.is_empty()
    ));
    assert!(matches!(
        parse_dir_tombstones(Some(&Bson::Array(Vec::new())), "home-a"),
        Ok(rows) if rows.is_empty()
    ));
    for malformed_field in [Bson::Null, Bson::String("bad".into())] {
        assert!(matches!(
            parse_dir_tombstones(Some(&malformed_field), "home-a"),
            Err(ApplyError::Domain(SandboxStoreError::Corrupt(message)))
                if message == "directory tombstones are not an array"
        ));
    }

    let first = DirTombstone {
        home_identity: "home-a".into(),
        incarnation_id: "old".into(),
        path: "/home/cma/shared".into(),
    };
    let second = DirTombstone {
        incarnation_id: "new".into(),
        ..first.clone()
    };
    let foreign = DirTombstone {
        home_identity: "home-b".into(),
        path: "/foreign".into(),
        ..second.clone()
    };
    let old = mongodb::bson::serialize_to_bson(&first).unwrap();
    let new = mongodb::bson::serialize_to_bson(&second).unwrap();
    let other = mongodb::bson::serialize_to_bson(&foreign).unwrap();
    assert_eq!(clear_dir_tombstones("home-a", &[]).ok().unwrap(), None);
    assert_eq!(
        clear_dir_tombstones("home-a", &[second.clone(), first.clone(), second.clone()])
            .ok().unwrap(),
        Some(doc! {"$pull": {"pending_dir_tombstones": {"$in": [
            new.clone(), old.clone(), new.clone()
        ]}}})
    );
    assert!(matches!(
        clear_dir_tombstones("home-a", &[first.clone(), foreign]),
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    ));
    let pending = Bson::Array(vec![new.clone(), other.clone(), old, new]);
    assert_eq!(
        parse_dir_tombstones(Some(&pending), "home-a").ok().unwrap(),
        [second.clone(), first.clone(), second]
    );
    let invalid = mongodb::bson::serialize_to_bson(&DirTombstone {
        path: "/outside".into(),
        ..first
    }).unwrap();
    let malformed = Bson::String("bad".into());
    for (pending, is_path_error) in [
        (Bson::Array(vec![invalid.clone(), malformed.clone()]), true),
        (Bson::Array(vec![malformed, invalid]), false),
    ] {
        let result = parse_dir_tombstones(Some(&pending), "home-a");
        if is_path_error {
            assert!(matches!(result, Err(ApplyError::Domain(SandboxStoreError::InvalidTransaction(_)))));
        } else {
            assert!(matches!(result, Err(ApplyError::Domain(SandboxStoreError::Corrupt(_)))));
        }
    }
}

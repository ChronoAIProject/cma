use cma_pools::runtime_activity_collection_policy::{
    contains_runtime_activity_collection, other_runtime_activity_collections_are_distinct,
    valid_runtime_activity_collection_inventory, ObservedCollectionIdentity,
};

#[test]
fn runtime_activity_collection_inventory_matches_the_entire_set() {
    let expected = ["sandboxes", "agents", "sessions"];
    let sandbox = ObservedCollectionIdentity {
        name: "sandboxes",
        kind: "collection",
        read_only: false,
        uuid: 101,
    };
    let agent = ObservedCollectionIdentity {
        name: "agents",
        uuid: 102,
        ..sandbox
    };
    let session = ObservedCollectionIdentity {
        name: "sessions",
        uuid: 103,
        ..sandbox
    };
    for rows in [
        [sandbox, agent, session],
        [session, agent, sandbox],
        [agent, sandbox, session],
    ] {
        assert!(valid_runtime_activity_collection_inventory(
            &expected, &rows
        ));
    }
    for changed in [
        ObservedCollectionIdentity {
            uuid: sandbox.uuid,
            ..session
        },
        ObservedCollectionIdentity {
            name: sandbox.name,
            ..session
        },
        ObservedCollectionIdentity {
            name: "old_sessions",
            ..session
        },
        ObservedCollectionIdentity {
            kind: "view",
            ..session
        },
        ObservedCollectionIdentity {
            read_only: true,
            ..session
        },
    ] {
        assert!(!valid_runtime_activity_collection_inventory(
            &expected,
            &[sandbox, agent, changed]
        ));
    }
    assert!(!valid_runtime_activity_collection_inventory(
        &expected,
        &[sandbox, agent]
    ));
    assert!(!valid_runtime_activity_collection_inventory(
        &expected,
        &[sandbox, agent, session, session]
    ));
    assert!(contains_runtime_activity_collection(&expected, "sessions"));
    assert!(!contains_runtime_activity_collection(
        &expected,
        "old_sessions"
    ));
    assert!(other_runtime_activity_collections_are_distinct(
        &[sandbox, agent, session],
        2
    ));
    assert!(!other_runtime_activity_collections_are_distinct(
        &[sandbox],
        1
    ));
    assert!(!other_runtime_activity_collections_are_distinct(
        &[sandbox, agent, sandbox],
        2
    ));
    assert!(!other_runtime_activity_collections_are_distinct(
        &[
            sandbox,
            agent,
            ObservedCollectionIdentity {
                uuid: sandbox.uuid,
                ..session
            }
        ],
        2
    ));
}

use cma_core_store::agent_failure_pacing::{
    discovery::{pipeline_hint, DiscoveryScope, DUE_WORK_INDEX, PACED_WORK_INDEX},
    discovery_rules::{startup_page_accepted, startup_row_accepted, StartupRow},
};
use cma_sandbox_domain::placement::WorkScope;
use mongodb::options::Hint;

#[test]
fn a_startup_page_keeps_its_limits_and_placement() {
    let accepted = |limit, cursor| startup_page_accepted(limit, 200, cursor);
    assert!(accepted(1, None) && accepted(200, None) && accepted(200, Some(true)));
    assert!(!accepted(0, None) && !accepted(201, None) && !accepted(1, Some(false)));
}

#[test]
fn a_startup_row_needs_its_own_scanned_shard() {
    let row = StartupRow {
        id: b"agent",
        ready_at: b"1970-01-01T00:00:00Z",
        ready_ms: Some(0),
        stored_shard: Some(9),
        sandbox_shard: 9,
    };
    let scope = |buckets| WorkScope {
        member_instance_id: "member",
        protocol: 1,
        buckets,
        placement_revision: 4,
    };
    let scanned = scope(&[2, 9, 40]);
    assert!(startup_row_accepted(&scanned, &row));
    for buckets in [&[][..], &[2, 8, 10, 40]] {
        assert!(!startup_row_accepted(&scope(buckets), &row));
    }
    for refused in [
        StartupRow { id: b"", ..row },
        // The same instant written with an offset instead of Z.
        StartupRow {
            ready_at: b"1970-01-01T00:00:00+00:00",
            ..row
        },
        StartupRow {
            ready_at: b"",
            ..row
        },
        StartupRow {
            ready_ms: Some(-1),
            ..row
        },
        StartupRow {
            ready_ms: None,
            ..row
        },
        StartupRow {
            stored_shard: Some(8),
            ..row
        },
        StartupRow {
            stored_shard: None,
            ..row
        },
    ] {
        assert!(!startup_row_accepted(&scanned, &refused), "{refused:?}");
    }
}

#[test]
fn the_outer_scan_uses_the_index_of_its_first_arm() {
    let scope = |ordinary, paced| DiscoveryScope {
        ordinary,
        paced,
        inspection_park: true,
        ownership_hints: true,
    };
    for (ordinary, paced, expected) in [
        (true, true, Some(DUE_WORK_INDEX)),
        (true, false, Some(DUE_WORK_INDEX)),
        (false, true, Some(PACED_WORK_INDEX)),
        (false, false, None),
    ] {
        let scope = scope(ordinary, paced);
        let name = match pipeline_hint(scope) {
            Some(Hint::Name(name)) => Some(name),
            Some(other) => panic!("unexpected hint {other:?}"),
            None => None,
        };
        assert_eq!(name.as_deref(), expected);
        assert_eq!(scope.is_empty(), expected.is_none());
    }
}

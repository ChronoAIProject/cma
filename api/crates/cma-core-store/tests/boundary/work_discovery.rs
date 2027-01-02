use cma_core_store::agent_failure_pacing::{
    discovery::{pipeline_hint, DiscoveryScope, DUE_WORK_INDEX, PACED_WORK_INDEX},
    discovery_rules::{
        cooldown_match, discovery_plan, marker_reads, named_startup_owners, startup_page_accepted,
        startup_row_accepted, DiscoveryArms, DiscoveryRequest, HeldOperation, HeldStep,
        RefusedStep, StartupRow, WorkIndex,
    },
};
use cma_sandbox_domain::placement::WorkScope;
use layer2_core::sandbox::AgentStatus;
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

#[test]
fn a_discovery_reads_only_its_requested_arms() {
    for bits in 0..32_u8 {
        let [ordinary, paced, hints, hints_enabled, include_claimed] =
            [0, 1, 2, 3, 4].map(|bit| bits & (1 << bit) != 0);
        let plan = discovery_plan(&DiscoveryRequest {
            ordinary,
            paced,
            hints,
            hints_enabled,
            include_claimed,
        });
        let arms = match (ordinary, paced) {
            (true, true) => DiscoveryArms::Union,
            (true, false) => DiscoveryArms::Due,
            (false, true) => DiscoveryArms::Paced,
            (false, false) => DiscoveryArms::Empty,
        };
        assert_eq!(plan.arms, arms);
        assert_eq!(plan.hints, hints && hints_enabled);
        assert_eq!(plan.unclaimed_only, !include_claimed);
    }
}

#[test]
fn a_refusal_holds_only_the_same_step() {
    let step = |status, operation, skill, first_message| {
        cooldown_match(&RefusedStep {
            status,
            operation,
            skill,
            first_message,
        })
    };
    for status in [
        AgentStatus::Starting,
        AgentStatus::Ready,
        AgentStatus::Working,
        AgentStatus::Stopping,
        AgentStatus::Deleting,
    ] {
        assert_eq!(
            step(status, true, false, false).operation,
            HeldOperation::Exact
        );
        let expected = if status == AgentStatus::Starting {
            HeldOperation::NotStarting
        } else {
            HeldOperation::Unchecked
        };
        assert_eq!(step(status, false, true, true).operation, expected);
        assert_eq!(
            step(status, true, true, true).ready.is_some(),
            status == AgentStatus::Ready
        );
    }
    let held = |open| {
        if open {
            HeldStep::Exact
        } else {
            HeldStep::NoneOpen
        }
    };
    for (skill, message) in [(false, false), (false, true), (true, false), (true, true)] {
        let ready = step(AgentStatus::Ready, false, skill, message)
            .ready
            .unwrap();
        assert_eq!(
            (ready.skill, ready.first_message),
            (held(skill), held(message))
        );
    }
}

#[test]
fn a_marker_is_read_only_for_enabled_work() {
    for arm in [None, Some(WorkIndex::Due), Some(WorkIndex::Paced)] {
        for (park, hints) in [(false, false), (false, true), (true, false), (true, true)] {
            let reads = marker_reads(arm, park, hints);
            assert_eq!(reads.inspection_park, arm.is_some() && park);
            assert_eq!(reads.ownership_hints, arm.is_some() && hints);
        }
    }
}

#[test]
fn only_named_startup_owners_are_looked_up() {
    let owners = [Some("b"), None, Some(""), Some("a"), Some("b")];
    assert_eq!(named_startup_owners(&owners), Some(vec!["b", "a", "b"]));
    assert_eq!(named_startup_owners(&[None, Some("")]), None);
    assert_eq!(named_startup_owners(&[]), None);
}

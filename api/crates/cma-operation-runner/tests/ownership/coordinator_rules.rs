use cma_operation_runner::agent_ownership::{
    coordinator_rules::{
        acquisition_is_deferred, acquisition_is_traced, another_member_is_preferred,
        defer_idle_prompt, preference_parent, waits_for_agent_turn,
        cleanup_is_due, failures_are_contained, handoff_is_considered, local_authority_counts,
        maintenance_point, retirement_source, rotation_index, MaintenancePoint,
    },
    MaintenancePolicy, RetirementIntent, Validity,
};

#[test]
fn only_the_containment_policy_contains_failures() {
    assert!(failures_are_contained(MaintenancePolicy::ContainFailures));
    assert!(!failures_are_contained(MaintenancePolicy::Legacy));
}

#[test]
fn a_step_without_a_serving_member_stops_or_fails() {
    assert_eq!(maintenance_point(true, false), MaintenancePoint::Continue);
    assert_eq!(maintenance_point(true, true), MaintenancePoint::Continue);
    assert_eq!(maintenance_point(false, true), MaintenancePoint::Stop);
    assert_eq!(maintenance_point(false, false), MaintenancePoint::Fail);
}

#[test]
fn only_a_running_write_or_a_skipped_heartbeat_defers() {
    assert!(acquisition_is_deferred(Some(true), 0));
    assert!(!acquisition_is_deferred(Some(false), 3));
    assert!(acquisition_is_deferred(None, 1));
    assert!(!acquisition_is_deferred(None, 0));
}

#[test]
fn only_a_named_request_about_the_same_agent_is_traced() {
    assert!(acquisition_is_traced(1, true, true));
    assert!(!acquisition_is_traced(0, true, true));
    assert!(!acquisition_is_traced(1, false, true));
    assert!(!acquisition_is_traced(1, true, false));
}

#[test]
fn only_a_serving_member_hands_out_a_current_authority() {
    assert!(local_authority_counts(true, true));
    assert!(!local_authority_counts(false, true));
    assert!(!local_authority_counts(true, false));
}

#[test]
fn a_pass_names_every_entry_once() {
    for count in 0..6 {
        for start in 0..count {
            let mut seen: Vec<usize> = (0..count)
                .map(|offset| rotation_index(start, offset, count).unwrap())
                .collect();
            assert_eq!(seen[0], start);
            seen.sort_unstable();
            assert_eq!(seen, (0..count).collect::<Vec<_>>());
        }
        assert_eq!(rotation_index(0, count, count), None);
        assert_eq!(rotation_index(count, 0, count), None);
    }
    let last = usize::MAX - 1;
    assert_eq!(rotation_index(last, last, usize::MAX), Some(last - 1));
}

#[test]
fn only_a_current_owner_that_stays_is_considered() {
    assert!(handoff_is_considered(true, false));
    assert!(!handoff_is_considered(true, true));
    assert!(!handoff_is_considered(false, false));
}

#[test]
fn only_another_member_with_room_is_preferred() {
    assert!(another_member_is_preferred(Some(("b", true)), "a"));
    assert!(!another_member_is_preferred(Some(("b", false)), "a"));
    assert!(!another_member_is_preferred(Some(("a", true)), "a"));
    assert!(!another_member_is_preferred(None, "a"));
}

#[test]
fn the_policy_names_what_asks_for_cleanup() {
    assert!(cleanup_is_due(true, true, false));
    assert!(!cleanup_is_due(true, false, true));
    assert!(cleanup_is_due(false, false, true));
    assert!(!cleanup_is_due(false, true, false));
}

#[test]
fn every_ended_authority_keeps_its_source() {
    let sources = [
        (
            Validity::Live {
                until: 5u64,
                heartbeat_mark: None,
            },
            None,
        ),
        (
            Validity::ReceiverCancelled {
                previous_until: 5,
                source: "receiver",
            },
            Some("receiver"),
        ),
        (Validity::Revoked("drain"), Some("drain")),
        (
            Validity::Expired {
                previous_until: 5,
                mark: None,
            },
            Some("lease_expired"),
        ),
        (
            Validity::Retiring {
                intent: RetirementIntent::Inactive,
            },
            Some("inactive"),
        ),
        (
            Validity::Retiring {
                intent: RetirementIntent::Cooperative,
            },
            Some("cooperative"),
        ),
        (Validity::Unpublished, Some("unpublished")),
    ];
    for (state, source) in sources {
        assert_eq!(retirement_source(state), source);
    }
}

#[test]
fn only_undispatched_turn_commands_wait() {
    assert!(waits_for_agent_turn(false, true, false, false));
    assert!(waits_for_agent_turn(false, false, true, false));
    assert!(waits_for_agent_turn(false, false, false, true));
    assert!(!waits_for_agent_turn(false, false, false, false));
    assert!(!waits_for_agent_turn(true, true, false, false));
}

#[test]
fn a_prompt_waits_only_for_another_preferred_member() {
    assert!(defer_idle_prompt(true, None, true, Some(true)));
    assert!(!defer_idle_prompt(false, None, true, Some(true)));
    assert!(!defer_idle_prompt(true, Some(3), true, Some(true)));
    assert!(!defer_idle_prompt(true, None, false, Some(true)));
    assert!(!defer_idle_prompt(true, None, true, None));
    assert!(!defer_idle_prompt(true, None, true, Some(false)));
}

#[test]
fn only_an_idle_unowned_agent_reads_its_parent_preference() {
    let parent = String::from("sandbox");
    let mut reads = Vec::new();
    for (live, turn, unowned, parent) in [
        (false, None, true, Some(&parent)),
        (true, Some(3), true, Some(&parent)),
        (true, None, false, Some(&parent)),
        (true, None, true, None),
        (true, None, true, Some(&parent)),
    ] {
        let preferred = preference_parent(live, turn, unowned, parent).map(|actual| {
            reads.push(actual);
            true
        });
        assert_eq!(defer_idle_prompt(live, turn, unowned, preferred), preferred == Some(true));
    }
    assert_eq!(reads, [&parent]);
}

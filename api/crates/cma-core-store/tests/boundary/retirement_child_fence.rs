use cma_core_store::sandbox_storage::retirement_child_fence::rules::{
    child_fence_parent_result, child_fence_query, child_fence_step, child_fence_write_result,
    FenceObservation, FenceStep,
};

#[test]
fn every_agent_of_a_retirement_belongs_to_it_at_every_place() {
    use cma_core_store::sandbox_storage::retirement_child_fence::rules::{
        every_retirement_participant_matches, RetirementParticipant,
    };
    let own = RetirementParticipant {
        sandbox: "sandbox-a",
        owner: "owner-a",
        debt_is_local: true,
    };
    let admitted =
        |agents: &[_]| every_retirement_participant_matches("sandbox-a", "owner-a", agents);
    assert!(admitted(&[]) && admitted(&[own]) && admitted(&[own; 3]));
    for place in 0..3 {
        for foreign in [
            RetirementParticipant {
                sandbox: "sandbox-b",
                ..own
            },
            RetirementParticipant {
                owner: "owner-b",
                ..own
            },
            RetirementParticipant {
                debt_is_local: false,
                ..own
            },
        ] {
            let mut agents = [own; 3];
            agents[place] = foreign;
            assert!(!admitted(&agents), "{place} {foreign:?}");
        }
    }
}

#[test]
fn one_outside_debt_of_a_later_agent_holds_the_whole_retirement() {
    use cma_core_store::sandbox_storage::retirement_child_fence::rules::{
        every_retirement_participant_matches, RetirementParticipant,
    };
    use layer2_core::sandbox::retirement_debt_rules::every_effect_is_retirement_local;
    use layer2_core::sandbox::AgentEffect::{self, *};
    let agent = |effects: &[AgentEffect]| RetirementParticipant {
        sandbox: "sandbox-a",
        owner: "owner-a",
        debt_is_local: every_effect_is_retirement_local(effects),
    };
    let admitted =
        |agents: &[_]| every_retirement_participant_matches("sandbox-a", "owner-a", agents);
    let settled = agent(&[AddWorktree, MaterializeHome]);
    assert!(admitted(&[settled, agent(&[]), agent(&[OpenConversation])]));
    for mixed in [[AddWorktree, RemoveHome], [RemoveHome, AddWorktree]] {
        assert!(!admitted(&[settled, agent(&mixed)]), "{mixed:?}");
        assert!(!admitted(&[agent(&mixed), settled]), "{mixed:?}");
    }
}

#[test]
fn matches_both_retirement_participant_identifiers() {
    use cma_core_store::sandbox_storage::retirement_child_fence::rules::retirement_participant_matches;

    assert!(retirement_participant_matches(
        "sandbox-a",
        "owner-a",
        "sandbox-a",
        "owner-a"
    ));
    assert!(!retirement_participant_matches(
        "sandbox-a",
        "owner-a",
        "sandbox-b",
        "owner-a"
    ));
    assert!(!retirement_participant_matches(
        "sandbox-a",
        "owner-a",
        "sandbox-a",
        "owner-b"
    ));
    assert!(!retirement_participant_matches(
        "sandbox-a",
        "owner-a",
        "owner-a",
        "sandbox-a"
    ));
}

#[test]
fn requires_the_same_session_parent_observation_after_unmatched_writes() {
    assert!(matches!(
        child_fence_step(FenceObservation::WriteMatched(1)),
        FenceStep::Allow
    ));
    for count in [0, 2, u64::MAX] {
        assert!(matches!(
            child_fence_step(FenceObservation::WriteMatched(count)),
            FenceStep::ReadParent
        ));
    }
    assert!(matches!(
        child_fence_step(FenceObservation::ParentPresent(false)),
        FenceStep::Allow
    ));
    assert!(matches!(
        child_fence_step(FenceObservation::ParentPresent(true)),
        FenceStep::Refuse
    ));
}

#[test]
fn child_write_plan_matches_the_same_parent_and_excludes_both_retirement_markers() {
    let plan = child_fence_query("sbx_parent", 1);
    assert_eq!(plan.parent, ("_id", "sbx_parent"));
    assert_eq!(plan.schema, ("document_schema_version", 1));
    assert_eq!(plan.action, "native_retirement_action_v1");
    assert_eq!(plan.seal, "retirement_seal");
    assert_eq!(plan.exists, ("$exists", false));
    assert_eq!(plan.status, ("status", "$nin", ["retiring", "retired"]));
    assert_eq!(plan.update, ("$inc", "native_retirement_writer_fence", 1));
    assert_eq!(plan.projection, ("_id", 1));
}

#[test]
fn only_a_single_matched_write_completes_the_fence() {
    assert_eq!(child_fence_write_result(Ok::<_, &str>(1)), Ok(true));
    for count in [0, 2, u64::MAX] {
        assert_eq!(child_fence_write_result(Ok::<_, &str>(count)), Ok(false));
    }
    assert_eq!(
        child_fence_write_result(Err("write interrupted")),
        Err("write interrupted")
    );
}

#[test]
fn only_a_missing_parent_allows_a_child_after_an_unmatched_write() {
    assert_eq!(child_fence_parent_result::<u32, &str>(Ok(None)), Ok(true));
    assert_eq!(
        child_fence_parent_result(Ok::<_, &str>(Some(19))),
        Ok(false)
    );
    assert_eq!(
        child_fence_parent_result::<u32, &str>(Err("parent read interrupted")),
        Err("parent read interrupted")
    );
}

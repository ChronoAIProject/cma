use cma_sandbox_domain::owner_pause::{credit_pause_agent_ready, credit_pause_cause, revive_may_write, OwnerPauseCause};

#[test]
fn credit_source_keeps_the_actual_terminal_evidence() {
    use cma_sandbox_domain::owner_pause::source_terminal::{
        credit_source_terminal_result, CreditSourceEvidenceError::{Apply, Block, LegacyContradiction},
    };
    let route = credit_source_terminal_result::<u64, u64>;
    assert_eq!(route(Ok(Ok(true))), Ok(true));
    assert_eq!(route(Ok(Ok(false))), Ok(false));
    assert_eq!(route(Ok(Err(11))), Err(11));
    assert_eq!(route(Err(Apply(13))), Err(13));
    assert_eq!(route(Err(Block(15))), Ok(false));
    assert_eq!(route(Err(LegacyContradiction(17))), Ok(false));
}

#[test]
fn credit_source_requires_terminal_dispatch_generation() {
    use cma_sandbox_domain::owner_pause::source_terminal::credit_source_dispatch_matches;

    assert!(credit_source_dispatch_matches(true, Some(7), 7));
    assert!(!credit_source_dispatch_matches(false, Some(7), 7));
    assert!(!credit_source_dispatch_matches(true, None, 7));
    assert!(!credit_source_dispatch_matches(true, Some(8), 7));
}

#[test]
fn credit_source_requires_original_agent_birth_and_closed_turn() {
    use cma_sandbox_domain::owner_pause::source_terminal::{
        credit_source_custody_matches, CreditSourceCustody,
    };
    let expected = CreditSourceCustody { payer: "payer", sandbox: "parent", agent_created_at: "birth" };
    let other_payer = CreditSourceCustody { payer: "other", ..expected };
    let other_sandbox = CreditSourceCustody { sandbox: "other", ..expected };
    let other_birth = CreditSourceCustody { agent_created_at: "old", ..expected };

    assert!(credit_source_custody_matches(expected, expected, 7, None));
    assert!(credit_source_custody_matches(expected, expected, 7, Some(8)));
    assert!(!credit_source_custody_matches(expected, expected, 7, Some(7)));
    assert!(!credit_source_custody_matches(expected, other_payer, 7, None));
    assert!(!credit_source_custody_matches(expected, other_sandbox, 7, None));
    assert!(!credit_source_custody_matches(expected, other_birth, 7, None));
}

#[test]
fn credit_pause_cohort_requires_every_agent_and_receipt() {
    use cma_sandbox_domain::owner_pause::{
        credit_pause_cohort, CreditPauseAgentBirth, CreditPauseCohort, CreditPauseCohortMember,
    };

    let first = CreditPauseAgentBirth { agent: "first", created_at: "first-birth" };
    let second = CreditPauseAgentBirth { agent: "second", created_at: "second-birth" };
    let a = CreditPauseCohortMember { payer: "payer", sandbox: "parent", birth: first, ready: true };
    let b = CreditPauseCohortMember { birth: second, ..a };
    let busy = CreditPauseCohortMember { ready: false, ..b };
    let foreign_owner = CreditPauseCohortMember { payer: "other", ..b };
    let foreign_sandbox = CreditPauseCohortMember { sandbox: "other", ..b };
    let stale = CreditPauseAgentBirth { created_at: "old-birth", ..second };
    let missing = CreditPauseAgentBirth { agent: "absent", ..second };

    assert_eq!(credit_pause_cohort("payer", "parent", &[], &[]), CreditPauseCohort::Ready);
    assert_eq!(credit_pause_cohort("payer", "parent", &[a, b], &[second, first]), CreditPauseCohort::Ready);
    assert_eq!(credit_pause_cohort("payer", "parent", &[a, busy], &[first]), CreditPauseCohort::Pending);
    assert_eq!(credit_pause_cohort("payer", "parent", &[a, b], &[first, stale]), CreditPauseCohort::Pending);
    assert_eq!(credit_pause_cohort("payer", "parent", &[a, b], &[first, missing]), CreditPauseCohort::Pending);
    assert_eq!(credit_pause_cohort("payer", "parent", &[busy, foreign_owner], &[]), CreditPauseCohort::WrongLineage);
    assert_eq!(credit_pause_cohort("payer", "parent", &[a, foreign_sandbox], &[]), CreditPauseCohort::WrongLineage);
}

#[test]
fn credit_dispatch_requires_the_exact_fence() {
    use cma_sandbox_domain::owner_pause::{credit_dispatch_route, CreditDispatchRoute::*};

    let route = |reservation, dispatch, fence, retained| {
        credit_dispatch_route(reservation, dispatch, fence, retained, u64::eq)
    };
    assert_eq!(route(false, false, None, None), Ordinary);
    assert_eq!(route(false, false, Some(&5), None), ReadReservation);
    for (reservation, dispatch) in [(false, true), (true, false), (true, true)] {
        assert_eq!(route(reservation, dispatch, None, None), ReadReservation);
        assert_eq!(route(reservation, dispatch, Some(&5), Some(None)), Refuse);
        assert_eq!(route(reservation, dispatch, Some(&5), Some(Some(&6))), Refuse);
        assert_eq!(route(reservation, dispatch, Some(&5), Some(Some(&5))), Credit);
        assert_eq!(route(reservation, dispatch, None, Some(Some(&5))), Refuse);
    }
    assert_eq!(route(false, false, Some(&5), Some(Some(&5))), Refuse);
    assert_eq!(route(false, false, None, Some(None)), Refuse);
    let unexpected = |_: &u64, _: &u64| panic!("the reservation pair is absent");
    assert_eq!(credit_dispatch_route(true, false, Some(&5), None, unexpected), ReadReservation);
    assert_eq!(credit_dispatch_route(true, false, Some(&5), Some(None), unexpected), Refuse);
    assert_eq!(credit_dispatch_route(true, false, None, Some(Some(&5)), unexpected), Refuse);
    assert_eq!(
        credit_dispatch_route(true, false, Some(&5), Some(Some(&6)), |observed, issued| {
            (*observed, *issued) == (6, 5)
        }),
        Credit,
    );
}

#[test]
fn credit_dispatch_marker_requires_exactly_one_write() {
    use cma_sandbox_domain::owner_pause::credit_dispatch_write_accepted;

    assert!(!credit_dispatch_write_accepted(0));
    assert!(credit_dispatch_write_accepted(1));
    assert!(!credit_dispatch_write_accepted(2));
    assert!(!credit_dispatch_write_accepted(u64::MAX));
}

#[test]
fn credit_interrupt_retries_only_an_undispatched_refusal() {
    use cma_sandbox_domain::owner_pause::{
        credit_interrupt_retryable,
        CreditInterruptRejection::{self, AuthorityRevoked, QueueTimeout},
        CreditInterruptStatus::{Failed, Queued},
    };

    for code in [AuthorityRevoked, QueueTimeout] {
        assert!(credit_interrupt_retryable(
            Failed,
            Some(code),
            true,
            true,
            true,
            true,
            true
        ));
        assert!(!credit_interrupt_retryable(
            Queued,
            Some(code),
            true,
            true,
            true,
            true,
            true
        ));
        assert!(!credit_interrupt_retryable(
            Failed,
            Some(code),
            false,
            true,
            true,
            true,
            true
        ));
        assert!(!credit_interrupt_retryable(
            Failed,
            Some(code),
            true,
            false,
            true,
            true,
            true
        ));
        assert!(!credit_interrupt_retryable(
            Failed,
            Some(code),
            true,
            true,
            false,
            true,
            true
        ));
        assert!(!credit_interrupt_retryable(
            Failed,
            Some(code),
            true,
            true,
            true,
            false,
            true
        ));
        assert!(!credit_interrupt_retryable(
            Failed,
            Some(code),
            true,
            true,
            true,
            true,
            false
        ));
    }
    for code in [
        CreditInterruptRejection::SandboxReviveTimeout,
        CreditInterruptRejection::AuthorityUnavailable,
        CreditInterruptRejection::CredentialSetupRequired,
        CreditInterruptRejection::ConnectionsRequired,
        CreditInterruptRejection::AgentUnavailable,
        CreditInterruptRejection::TargetTurnChanged,
        CreditInterruptRejection::RuntimeUnavailable,
        CreditInterruptRejection::RuntimeLost,
        CreditInterruptRejection::ExecutionFailed,
        CreditInterruptRejection::OwnerBudgetExhausted,
        CreditInterruptRejection::TurnBudgetExhausted,
        CreditInterruptRejection::BudgetUnavailable,
        CreditInterruptRejection::PlatformBudgetExhausted,
        CreditInterruptRejection::SessionCapacityUnavailable,
    ] {
        assert!(!credit_interrupt_retryable(
            Failed,
            Some(code),
            true,
            true,
            true,
            true,
            true
        ));
    }
    assert!(!credit_interrupt_retryable(
        Failed, None, true, true, true, true, true
    ));
}

#[test]
fn credit_interrupt_matches_exact_agent_generation_and_turn() {
    use cma_sandbox_domain::owner_pause::{
        credit_interrupt_target_matches, CreditInterruptCoordinates, CreditInterruptSnapshot,
    };

    let target = CreditInterruptCoordinates {
        payer: "payer", sandbox: "sandbox", agent: "agent", created_at: "birth",
        generation: 12, turn: 36,
    };
    let observed = CreditInterruptSnapshot {
        payer: target.payer, sandbox: target.sandbox, agent: target.agent,
        created_at: target.created_at, generation: Some(12), active_turn: Some(36),
    };
    assert!(credit_interrupt_target_matches(target, observed));
    for changed in [
        CreditInterruptSnapshot { payer: "other", ..observed },
        CreditInterruptSnapshot { sandbox: "other", ..observed },
        CreditInterruptSnapshot { agent: "other", ..observed },
        CreditInterruptSnapshot { created_at: "later", ..observed },
        CreditInterruptSnapshot { generation: Some(13), ..observed },
        CreditInterruptSnapshot { active_turn: Some(37), ..observed },
        CreditInterruptSnapshot { active_turn: None, ..observed },
    ] {
        assert!(!credit_interrupt_target_matches(target, changed));
    }
    assert!(!credit_interrupt_target_matches(
        CreditInterruptCoordinates { generation: 0, turn: 0, ..target },
        CreditInterruptSnapshot { generation: Some(0), active_turn: Some(0), ..observed },
    ));
}

#[test]
fn credit_interrupt_action_refuses_pause_and_requires_the_exact_agent() {
    use cma_sandbox_domain::owner_pause::{
        credit_interrupt_action_target_matches, CreditInterruptSnapshot, CreditStopAction,
    };
    use cma_types::AgentId;

    let target = CreditStopAction::Interrupt {
        agent: AgentId("agent".into()),
        agent_created_at: "birth".into(),
        agent_runtime_generation: 12,
        turn: 36,
    };
    let observed = CreditInterruptSnapshot {
        payer: "payer",
        sandbox: "sandbox",
        agent: "agent",
        created_at: "birth",
        generation: Some(12),
        active_turn: Some(36),
    };
    assert!(credit_interrupt_action_target_matches(
        "payer", "sandbox", &target, observed
    ));
    assert!(!credit_interrupt_action_target_matches(
        "payer",
        "sandbox",
        &CreditStopAction::Pause,
        observed
    ));
    for changed in [
        CreditInterruptSnapshot {
            payer: "other",
            ..observed
        },
        CreditInterruptSnapshot {
            sandbox: "other",
            ..observed
        },
        CreditInterruptSnapshot {
            agent: "other",
            ..observed
        },
        CreditInterruptSnapshot {
            created_at: "later",
            ..observed
        },
        CreditInterruptSnapshot {
            generation: Some(13),
            ..observed
        },
        CreditInterruptSnapshot {
            active_turn: Some(37),
            ..observed
        },
        CreditInterruptSnapshot {
            active_turn: None,
            ..observed
        },
    ] {
        assert!(!credit_interrupt_action_target_matches(
            "payer", "sandbox", &target, changed
        ));
    }
    for (generation, turn) in [(0, 36), (12, 0)] {
        let zero = CreditStopAction::Interrupt {
            agent: AgentId("agent".into()),
            agent_created_at: "birth".into(),
            agent_runtime_generation: generation,
            turn,
        };
        assert!(!credit_interrupt_action_target_matches(
            "payer",
            "sandbox",
            &zero,
            CreditInterruptSnapshot {
                generation: Some(generation),
                active_turn: Some(turn),
                ..observed
            },
        ));
    }
}

#[test]
fn credit_pause_agent_requires_a_settled_turn_and_writer() {
    use cma_sandbox_domain::status::AgentStatus::*;

    for (status, turn, timeout, work, stop, expected) in [
        (Ready, None, false, true, false, true),
        (Paused, None, false, true, false, true),
        (Ready, Some(4), false, true, false, false),
        (Ready, None, true, true, false, false),
        (Ready, None, false, false, false, false),
        (Ready, None, false, true, true, false),
        (Starting, None, false, true, false, false),
        (Working, None, false, true, false, false),
        (WaitingApproval, None, false, true, false, false),
    ] {
        assert_eq!(
            credit_pause_agent_ready(status, turn, timeout, work, stop, false, false),
            expected,
        );
    }
    assert!(!credit_pause_agent_ready(Ready, None, false, true, false, true, false));
    assert!(!credit_pause_agent_ready(Ready, None, false, true, false, false, true));
}

#[test]
fn credit_pause_cause_keeps_the_exact_episode() {
    for (person, service, standing, episode, expected) in [
        ("a", "b", 1, None, None),
        ("a", "b", 1, Some(0), None),
        ("a", "b", 1, Some(2), None),
        ("a", "b", 1, Some(1), Some(("a", "b", 1))),
        ("a", "b", 3, Some(1), Some(("a", "b", 1))),
        ("a", "b", 3, Some(3), Some(("a", "b", 3))),
        ("a", "c", 3, Some(1), Some(("a", "c", 1))),
        ("c", "b", 3, Some(1), Some(("c", "b", 1))),
        (
            "a",
            "b",
            u64::MAX,
            Some(u64::MAX),
            Some(("a", "b", u64::MAX)),
        ),
    ] {
        let cause = credit_pause_cause(person, service, standing, episode);
        let key = cause
            .as_ref()
            .map(|OwnerPauseCause::CreditStop(episode)| episode.key());
        assert_eq!(key, expected);
    }
}

#[test]
fn revive_preflight_keeps_read_only_replay_outside_the_gate() {
    use cma_sandbox_domain::{status::SandboxStatus::*, OpExecPhase::*};

    for (status, phase, runtime, pending_pause, preflight) in [
        (Active, Some(Executing), true, true, false),
        (Paused, None, false, false, true),
        (Pausing, Some(Executing), true, false, true),
        (Pausing, Some(Executing), false, false, false),
        (Pausing, Some(FencingRollback), true, false, false),
        (Reviving, Some(Executing), false, true, true),
        (Reviving, Some(Executing), true, false, false),
        (Reviving, None, false, true, false),
    ] {
        assert_eq!(
            revive_may_write(status, phase, runtime, pending_pause),
            preflight
        );
    }
}

#[test]
fn credit_pause_fresh_drain_requires_the_original_active_target() {
    use cma_sandbox_domain::{
        owner_pause::{credit_pause_target_matches, CreditPauseCoordinates, CreditPauseSnapshot},
        status::SandboxStatus,
    };

    let target = CreditPauseCoordinates {
        payer: "payer",
        sandbox: "sandbox",
        created_at: "original birth",
        generation: 4,
    };
    let observed = CreditPauseSnapshot {
        payer: "payer",
        sandbox: "sandbox",
        created_at: "original birth",
        status: SandboxStatus::Active,
        retired_at: None,
        generation: Some(4),
        generation_high_water: 4,
    };
    assert!(credit_pause_target_matches(target, Some(observed)));
    assert!(!credit_pause_target_matches(target, None));
    for moved in [
        CreditPauseSnapshot { payer: "other payer", ..observed },
        CreditPauseSnapshot { sandbox: "other sandbox", ..observed },
        CreditPauseSnapshot { created_at: "replacement birth", ..observed },
        CreditPauseSnapshot { status: SandboxStatus::Pausing, ..observed },
        CreditPauseSnapshot { retired_at: Some("retired"), ..observed },
        CreditPauseSnapshot { generation: None, ..observed },
        CreditPauseSnapshot { generation: Some(5), ..observed },
        CreditPauseSnapshot { generation_high_water: 5, ..observed },
    ] {
        assert!(!credit_pause_target_matches(target, Some(moved)));
    }
    assert!(!credit_pause_target_matches(
        CreditPauseCoordinates { generation: 0, ..target },
        Some(CreditPauseSnapshot { generation: Some(0), generation_high_water: 0, ..observed }),
    ));
}

#[test]
fn credit_pause_drain_keeps_the_first_pending_control() {
    use cma_sandbox_domain::owner_pause::{
        credit_drain_step, CreditDrainState, CreditDrainStep, CreditInterruptProgress,
    };
    let first = credit_drain_step(CreditDrainState::Clear, CreditInterruptProgress::<u64>::Pending);
    let CreditDrainStep::Continue(state, None) = first else {
        panic!("the original pending turn is still outstanding");
    };
    assert!(matches!(
        credit_drain_step(state, CreditInterruptProgress::Settled(17)),
        CreditDrainStep::Continue(CreditDrainState::Pending, Some(17))
    ));
    assert!(matches!(
        credit_drain_step(state, CreditInterruptProgress::<u64>::TargetChanged),
        CreditDrainStep::TargetChanged
    ));
    assert!(matches!(
        credit_drain_step(state, CreditInterruptProgress::<u64>::StandingUnconfirmed),
        CreditDrainStep::StandingUnconfirmed
    ));
}

#[test]
fn credit_pause_drain_keeps_one_restriction_episode() {
    use cma_sandbox_domain::owner_pause::credit_pause_episode_matches;
    let original = credit_pause_cause("a", "service", 6, Some(6)).unwrap();
    for (person, service, revision, episode, matches) in [
        ("a", "service", 6, 6, true),
        ("a", "service", 8, 6, true),
        ("a", "service", 8, 8, false),
        ("a", "other service", 6, 6, false),
        ("b", "service", 6, 6, false),
    ] {
        let refreshed = credit_pause_cause(person, service, revision, Some(episode)).unwrap();
        assert_eq!(credit_pause_episode_matches(original, refreshed), matches);
    }
}

#[test]
fn credit_pause_drain_selects_all_observed_active_turns() {
    use cma_sandbox_domain::owner_pause::credit_active_turns;
    assert_eq!(
        credit_active_turns(&[
            (Some(9), Some(31)),
            (None, None),
            (Some(23), Some(18)),
            (Some(9), Some(45)),
        ]),
        Some(vec![(0, 9, 31), (2, 23, 18), (3, 9, 45)])
    );
    assert_eq!(
        credit_active_turns(&[(Some(9), Some(31)), (Some(23), None)]),
        None
    );
    assert_eq!(
        credit_active_turns(&[(Some(23), None), (Some(9), Some(31))]),
        None
    );
    assert_eq!(
        credit_active_turns(&[(None, None), (None, Some(31))]),
        Some(vec![])
    );
    assert_eq!(credit_active_turns(&[]), Some(vec![]));
}

#[test]
fn credit_episode_retains_exact_receipt_custody() {
    use cma_sandbox_domain::owner_pause::episode_receipts::{
        credit_episode_receipt_route, CreditEpisodeReceipt, CreditEpisodeReceiptRoute::*,
    };
    let receipt = CreditEpisodeReceipt { agent: "agent", born_at: "birth", turn: 5, generation: 6 };
    assert_eq!(credit_episode_receipt_route("payer", "other", true, Some(receipt), receipt), WrongPayer);
    assert_eq!(credit_episode_receipt_route("payer", "payer", true, Some(receipt), receipt), UndispatchedRefusal);
    assert_eq!(credit_episode_receipt_route("payer", "payer", false, Some(receipt), receipt), ConsumeReceipt);
    assert_eq!(credit_episode_receipt_route("payer", "payer", false, None, receipt), UnlistedControl);
    for actual in [
        CreditEpisodeReceipt { agent: "other", ..receipt },
        CreditEpisodeReceipt { born_at: "old", ..receipt },
        CreditEpisodeReceipt { turn: 7, ..receipt },
        CreditEpisodeReceipt { generation: 8, ..receipt },
    ] {
        assert_eq!(credit_episode_receipt_route("payer", "payer", false, Some(receipt), actual), ReceiptChanged);
    }
}

#[test]
fn credit_episode_requires_cutoff_or_terminal_source() {
    use cma_sandbox_domain::owner_pause::episode_receipts::{credit_episode_evidence, CreditEpisodeEvidence::*};
    assert!(matches!(credit_episode_evidence(Some("cutoff"), true), Cutoff("cutoff")));
    assert!(matches!(credit_episode_evidence(Some("cutoff"), false), Cutoff("cutoff")));
    assert!(matches!(credit_episode_evidence(None::<&str>, true), TerminalSource));
    assert!(matches!(credit_episode_evidence(None::<&str>, false), Pending));
}

#[test]
fn credit_episode_distinct_and_complete() {
    use cma_sandbox_domain::owner_pause::episode_receipts::{
        credit_episode_expectations_complete, credit_episode_expectations_distinct,
    };
    assert!(credit_episode_expectations_distinct(0, 0));
    assert!(credit_episode_expectations_distinct(2, 2));
    assert!(!credit_episode_expectations_distinct(2, 1));
    assert!(!credit_episode_expectations_distinct(1, 2));
    assert!(credit_episode_expectations_complete(0));
    assert!(!credit_episode_expectations_complete(1));
}

#[test]
fn credit_interrupt_advances_only_a_qualified_attempt() {
    use cma_sandbox_domain::owner_pause::interrupt_reservation::{
        credit_interrupt_reservation_step, CreditInterruptAttempt as Attempt, CreditInterruptReservationStep as Step,
    };
    let initial = Attempt {
        completed: false,
        undispatched_refusal: false,
        attempt: 0,
        receipt: "receipt",
        source: "original-source",
    };
    assert!(matches!(
        credit_interrupt_reservation_step(None::<Attempt<&str, &str>>),
        Step::Reserve { attempt: 0, source: None }
    ));
    assert!(matches!(
        credit_interrupt_reservation_step(Some(Attempt { completed: true, ..initial })),
        Step::Replay("receipt")
    ));
    assert!(matches!(
        credit_interrupt_reservation_step(Some(Attempt { completed: true, undispatched_refusal: true, ..initial })),
        Step::Replay("receipt")
    ));
    assert!(matches!(credit_interrupt_reservation_step(Some(initial)), Step::Pending));
    let retry = |attempt| {
        credit_interrupt_reservation_step(Some(Attempt { undispatched_refusal: true, attempt, ..initial }))
    };
    assert!(matches!(retry(0), Step::Reserve { attempt: 1, source: Some("original-source") }));
    assert!(matches!(
        retry(i64::MAX as u64 - 1),
        Step::Reserve { attempt: 9_223_372_036_854_775_807, source: Some("original-source") }
    ));
    assert!(matches!(retry(i64::MAX as u64), Step::AttemptExhausted));
    assert!(matches!(retry(u64::MAX), Step::AttemptExhausted));
}

#[test]
fn credit_interrupt_requires_one_exact_source() {
    use cma_sandbox_domain::owner_pause::interrupt_reservation::{
        credit_interrupt_source_count, credit_interrupt_source_matches, CreditInterruptSourceCount::*,
    };
    assert_eq!(credit_interrupt_source_count(0), Missing);
    assert_eq!(credit_interrupt_source_count(1), Single);
    assert_eq!(credit_interrupt_source_count(2), Conflicting);
    assert_eq!(credit_interrupt_source_count(usize::MAX), Conflicting);
    assert!(credit_interrupt_source_matches(None, "cmd", "response"));
    assert!(credit_interrupt_source_matches(Some(("cmd", "response")), "cmd", "response"));
    assert!(!credit_interrupt_source_matches(Some(("old", "response")), "cmd", "response"));
    assert!(!credit_interrupt_source_matches(Some(("cmd", "old")), "cmd", "response"));
}

#[test]
fn credit_interrupt_marker_never_falls_back_on_corruption() {
    use cma_sandbox_domain::owner_pause::interrupt_authority::{credit_interrupt_marker, CreditInterruptMarker::*};
    assert!(matches!(credit_interrupt_marker(Ok(None::<u64>), false), Ordinary));
    assert!(matches!(credit_interrupt_marker(Ok(None::<u64>), true), Corrupt));
    assert!(matches!(credit_interrupt_marker::<u64>(Err(()), false), Corrupt));
    assert!(matches!(credit_interrupt_marker(Ok(Some(8)), true), Credit(8)));
}

#[test]
fn credit_interrupt_authority_binds_every_retained_field() {
    use cma_sandbox_domain::owner_pause::interrupt_authority::{
        credit_interrupt_identity_matches, CreditInterruptFacts, CreditInterruptIdentity,
    };
    use cma_types::{resource_access::{ResourceActor, ResourceOwner}, SubjectId};
    let expected = CreditInterruptIdentity {
        source_reference: "episode", command: "command", authority: "authority",
        correlation: "key", key_digest: "digest", policy: 0,
    };
    let actual = CreditInterruptIdentity { policy: 1, ..expected };
    let payer = SubjectId::new("payer");
    let principal = ResourceOwner::Person { subject: payer.clone() };
    let actor = ResourceActor::Api { subject: SubjectId::new("internal"), delegation_id: None };
    let facts = CreditInterruptFacts {
        valid_episode: true, interrupt: true, owner: &principal, payer: &payer,
        actor: &actor, internal_subject: "internal", api_source: true, has_grant: false,
        has_replay_principal: false,
    };
    let exact = |expected, actual, facts| {
        credit_interrupt_identity_matches(expected, actual, facts, Some(&7), Some(&7), u64::eq)
    };
    assert!(exact(expected, actual, facts));
    let higher = CreditInterruptIdentity { policy: 9, ..expected };
    assert!(exact(higher, higher, facts));
    for changed in [
        CreditInterruptIdentity { source_reference: "other", ..actual },
        CreditInterruptIdentity { command: "other", ..actual },
        CreditInterruptIdentity { authority: "other", ..actual },
        CreditInterruptIdentity { correlation: "other", ..actual },
        CreditInterruptIdentity { key_digest: "other", ..actual },
        CreditInterruptIdentity { policy: 0, ..actual },
        CreditInterruptIdentity { policy: 2, ..actual },
    ] {
        assert!(!exact(expected, changed, facts));
    }
    let organization = ResourceOwner::Organization { subject: payer.clone() };
    let other_person = ResourceOwner::Person { subject: SubjectId::new("other") };
    let delegated = ResourceActor::Api {
        subject: SubjectId::new("internal"), delegation_id: Some("delegation".into()),
    };
    let human = ResourceActor::Human { subject: SubjectId::new("internal") };
    let other_actor = ResourceActor::Api { subject: SubjectId::new("other"), delegation_id: None };
    for changed in [
        CreditInterruptFacts { valid_episode: false, ..facts },
        CreditInterruptFacts { interrupt: false, ..facts },
        CreditInterruptFacts { owner: &organization, ..facts },
        CreditInterruptFacts { owner: &other_person, ..facts },
        CreditInterruptFacts { actor: &delegated, ..facts },
        CreditInterruptFacts { actor: &human, ..facts },
        CreditInterruptFacts { actor: &other_actor, ..facts },
        CreditInterruptFacts { api_source: false, ..facts },
        CreditInterruptFacts { has_grant: true, ..facts },
        CreditInterruptFacts { has_replay_principal: true, ..facts },
    ] {
        assert!(!exact(expected, actual, changed));
    }
    for (saved, work, accepted) in [
        (None, None, true), (Some(&7), None, false), (None, Some(&7), false),
        (Some(&7), Some(&8), false),
    ] {
        assert_eq!(credit_interrupt_identity_matches(expected, actual, facts, saved, work, u64::eq), accepted);
    }
}

#[test]
fn credit_interrupt_live_authority_requires_unmodified_target() {
    use cma_sandbox_domain::owner_pause::interrupt_authority::{
        credit_interrupt_candidate_matches, credit_interrupt_live_custody, credit_interrupt_live_source_matches,
    };
    assert!(credit_interrupt_candidate_matches(&7, &7, "deadline", "deadline", false, u64::eq));
    assert!(!credit_interrupt_candidate_matches(&7, &8, "deadline", "deadline", false, u64::eq));
    assert!(!credit_interrupt_candidate_matches(&7, &7, "deadline", "later", false, u64::eq));
    assert!(!credit_interrupt_candidate_matches(&7, &7, "deadline", "deadline", true, u64::eq));
    assert!(credit_interrupt_live_custody(true, true, 0, 0, None));
    assert!(credit_interrupt_live_custody(true, true, 2, 2, Some(true)));
    assert!(!credit_interrupt_live_custody(true, false, 2, 2, Some(true)));
    assert!(!credit_interrupt_live_custody(false, true, 2, 2, Some(true)));
    assert!(!credit_interrupt_live_custody(true, true, 3, 2, Some(true)));
    assert!(!credit_interrupt_live_custody(true, true, 2, 2, Some(false)));
    assert!(credit_interrupt_live_source_matches(false, Some(3), 3));
    assert!(!credit_interrupt_live_source_matches(true, Some(3), 3));
    assert!(!credit_interrupt_live_source_matches(false, None, 3));
    assert!(!credit_interrupt_live_source_matches(false, Some(4), 3));
}

#[test]
fn credit_stop_commit_requires_exact_confirmation() {
    use cma_sandbox_domain::owner_pause::stop_commit::{
        credit_stop_commit_effect, CreditStopCommit as Commit, CreditStopCommitEffect as Effect,
        CreditStopWrite::{Interrupt, Pause},
    };
    for write in [Interrupt, Pause] {
        assert!(matches!(credit_stop_commit_effect::<u64>(write, Commit::Committed), Effect::Notify));
        assert!(matches!(credit_stop_commit_effect::<u64>(write, Commit::Retry), Effect::Pending));
        assert!(matches!(credit_stop_commit_effect(write, Commit::Failed(72)), Effect::Unavailable(72)));
    }
    assert!(matches!(credit_stop_commit_effect(Interrupt, Commit::Unknown(71)), Effect::Pending));
    assert!(matches!(credit_stop_commit_effect(Pause, Commit::Unknown(71)), Effect::ConfirmPause(71)));
}

#[test]
fn credit_interrupt_commit_requires_new_admission() {
    use cma_sandbox_domain::owner_pause::stop_commit::{
        credit_interrupt_admission_effect, credit_interrupt_body_error,
        CreditInterruptAdmissionEffect::{Commit, Retain},
        CreditInterruptBodyError::{Busy, Changed, Unavailable},
        CreditInterruptBodyFailure as Failure,
    };
    assert_eq!(credit_interrupt_admission_effect(true, true), Commit);
    for (staged, pending) in [(false, false), (true, false), (false, true)] {
        assert_eq!(credit_interrupt_admission_effect(staged, pending), Retain);
    }
    assert_eq!(credit_interrupt_body_error(Failure::StaleClaim), Changed);
    assert_eq!(credit_interrupt_body_error(Failure::QueueFull), Busy);
    assert_eq!(credit_interrupt_body_error(Failure::Driver { confirmed_retry: true }), Busy);
    assert_eq!(credit_interrupt_body_error(Failure::Driver { confirmed_retry: false }), Unavailable);
}

#[test]
fn credit_pause_replay_requires_same_incarnation() {
    use cma_sandbox_domain::owner_pause::{
        pause_admission::{credit_pause_incarnation_matches, credit_pause_retained_replay},
        CreditPauseCoordinates, CreditPauseSnapshot,
    };
    use cma_sandbox_domain::status::SandboxStatus::*;
    let target = CreditPauseCoordinates { payer: "payer", sandbox: "sandbox", created_at: "birth", generation: 9 };
    let snapshot = CreditPauseSnapshot {
        payer: "payer", sandbox: "sandbox", created_at: "birth",
        status: Paused, retired_at: None, generation: None, generation_high_water: 9,
    };
    assert!(credit_pause_incarnation_matches(target, snapshot));
    for changed in [
        CreditPauseSnapshot { payer: "other", ..snapshot },
        CreditPauseSnapshot { sandbox: "other", ..snapshot },
        CreditPauseSnapshot { created_at: "old", ..snapshot },
        CreditPauseSnapshot { retired_at: Some("retired"), ..snapshot },
        CreditPauseSnapshot { generation_high_water: 10, ..snapshot },
    ] {
        assert!(!credit_pause_incarnation_matches(target, changed));
    }
    use cma_sandbox_domain::lease::MajorOpKind::{PauseSandbox, ReviveSandbox};
    let cause = Some("credit_stop");
    let operation = Some((PauseSandbox, "operation"));
    assert!(credit_pause_retained_replay(Paused, cause, operation, "operation"));
    assert!(credit_pause_retained_replay(Pausing, cause, operation, "operation"));
    assert!(!credit_pause_retained_replay(Active, cause, operation, "operation"));
    assert!(!credit_pause_retained_replay(Pausing, None, operation, "operation"));
    assert!(!credit_pause_retained_replay(Pausing, Some("manual"), operation, "operation"));
    assert!(!credit_pause_retained_replay(Pausing, cause, operation, "other"));
    assert!(!credit_pause_retained_replay(Pausing, cause, None, "operation"));
    assert!(!credit_pause_retained_replay(
        Pausing, cause, Some((ReviveSandbox, "operation")), "operation",
    ));
}

#[test]
fn credit_pause_opens_only_for_pause() {
    use cma_sandbox_domain::owner_pause::{pause_admission::credit_pause_action_allowed, CreditStopAction};
    assert!(credit_pause_action_allowed(&CreditStopAction::Pause));
    assert!(!credit_pause_action_allowed(&CreditStopAction::Interrupt {
        agent: cma_types::AgentId("agent".to_owned()),
        agent_created_at: "birth".to_owned(),
        agent_runtime_generation: 15,
        turn: 9,
    }));
}

#[test]
fn credit_pause_aborts_without_a_staged_receipt() {
    use cma_sandbox_domain::owner_pause::stop_commit::{
        credit_pause_transaction, CreditPauseFailure, CreditPauseStage, CreditPauseTransaction,
    };
    let route = credit_pause_transaction::<u64, u64, u64>;
    assert!(matches!(route(Ok(CreditPauseStage::NoWrite(2))), CreditPauseTransaction::AbortWithProgress(2)));
    assert!(matches!(route(Ok(CreditPauseStage::Staged(3))), CreditPauseTransaction::Commit(3)));
    assert!(matches!(route(Err(CreditPauseFailure::Conflict)), CreditPauseTransaction::AbortAndWait));
    assert!(matches!(
        route(Err(CreditPauseFailure::Driver { error: 9, confirmed_retry: true })),
        CreditPauseTransaction::AbortAndWait,
    ));
    assert!(matches!(
        route(Err(CreditPauseFailure::Driver { error: 4, confirmed_retry: false })),
        CreditPauseTransaction::AbortAndPropagate(4),
    ));
    assert!(matches!(route(Err(CreditPauseFailure::Domain(5))), CreditPauseTransaction::AbortAndPropagate(5)));
}
#[test]
fn credit_pause_fresh_work_qualifies_owner_and_epoch() {
    use cma_sandbox_domain::owner_pause::pause_admission::{
        credit_pause_fresh_route, credit_pause_owner_epoch, CreditPauseFreshRoute::*,
    };
    assert_eq!(credit_pause_fresh_route(Some(false), true), TargetChanged);
    assert_eq!(credit_pause_fresh_route(Some(false), false), TargetChanged);
    assert_eq!(credit_pause_fresh_route(Some(true), true), Stage);
    assert_eq!(credit_pause_fresh_route(Some(true), false), PendingDrain);
    assert_eq!(credit_pause_fresh_route(None, true), Stage);
    assert_eq!(credit_pause_fresh_route(None, false), PendingDrain);
    assert_eq!(credit_pause_owner_epoch(0, false), Some(1));
    assert_eq!(credit_pause_owner_epoch(0, true), None);
    assert_eq!(credit_pause_owner_epoch(9, false), Some(9));
    assert_eq!(credit_pause_owner_epoch(9, true), Some(9));
}

#[test]
fn credit_interrupt_access_error_keeps_classification() {
    use cma_sandbox_domain::owner_pause::interrupt_authority::{
        credit_interrupt_lookup_error, CreditInterruptLookupError as Error,
        CreditInterruptLookupFailure as Failure,
    };
    for (failure, error) in [
        (Failure::StaleClaim, Error::Conflict),
        (Failure::Conflict, Error::Conflict),
        (Failure::NotFound, Error::NotFound),
        (Failure::Corrupt, Error::Corrupt),
        (Failure::Other, Error::Unavailable),
    ] {
        assert_eq!(credit_interrupt_lookup_error(failure), error);
    }
}
#[test]
fn credit_interrupt_replay_requires_exact_target_and_payer() {
    use cma_sandbox_domain::owner_pause::{
        interrupt_reservation::{credit_interrupt_personal_policy, credit_interrupt_saved_target_matches},
        CreditStopAction, CreditStopTarget,
    };
    let target = CreditStopTarget {
        sandbox: cma_types::SandboxId("sandbox".into()),
        sandbox_created_at: "sandbox birth".into(),
        runtime_generation: 9,
        action: CreditStopAction::Interrupt {
            agent: cma_types::AgentId("agent".into()),
            agent_created_at: "agent birth".into(),
            agent_runtime_generation: 18,
            turn: 7,
        },
    };
    assert!(credit_interrupt_saved_target_matches(&target, &target, "payer", "payer"));
    assert!(!credit_interrupt_saved_target_matches(&target, &target, "payer", "other"));
    let changed = CreditStopTarget { runtime_generation: 10, ..target.clone() };
    assert!(!credit_interrupt_saved_target_matches(&target, &changed, "payer", "payer"));
    let changed = CreditStopTarget { action: CreditStopAction::Pause, ..target.clone() };
    assert!(!credit_interrupt_saved_target_matches(&target, &changed, "payer", "payer"));
    assert!(credit_interrupt_personal_policy::<u64>(None));
    assert!(credit_interrupt_personal_policy::<u64>(Some(Ok(true))));
    assert!(!credit_interrupt_personal_policy::<u64>(Some(Ok(false))));
    assert!(!credit_interrupt_personal_policy(Some(Err(9u64))));
}

#[test]
fn credit_interrupt_apply_stages_only_a_reserved_command() {
    use cma_sandbox_domain::owner_pause::interrupt_reservation::{
        credit_interrupt_apply_effect, CreditInterruptApplyEffect as Effect, CreditInterruptApplyResult as Outcome,
    };
    assert_eq!(credit_interrupt_apply_effect(Outcome::Existing), Effect::StagedPending);
    assert_eq!(credit_interrupt_apply_effect(Outcome::NotAdmitted), Effect::StandingUnconfirmed);
    assert_eq!(credit_interrupt_apply_effect(Outcome::Missing), Effect::Corrupt);
    assert_eq!(credit_interrupt_apply_effect(Outcome::MissingAfterOutputAdvance), Effect::Corrupt);
}
#[test]
fn credit_pause_requires_every_reply_to_settle_in_order() {
    use cma_sandbox_domain::owner_pause::drain::credit_drain_completion;

    assert_eq!(credit_drain_completion(vec![None, Some(23)]), None);
    assert_eq!(credit_drain_completion(vec![Some(17), None]), None);
    assert_eq!(
        credit_drain_completion(vec![Some(17), Some(23)]),
        Some(vec![17, 23])
    );
    assert_eq!(credit_drain_completion::<u64>(vec![]), Some(vec![]));
}

#[test]
fn credit_pause_drain_observes_each_original_slot() {
    use cma_sandbox_domain::owner_pause::drain_agent::{
        credit_pause_drain_agent, CreditPauseAgentFacts, CreditPauseOperationState as Operation,
        CreditPauseSkillState as Skill, FirstMessageDelivery as First,
    };
    use cma_sandbox_domain::status::AgentStatus;

    let facts = CreditPauseAgentFacts {
        status: AgentStatus::Paused,
        turn: None,
        timeout: false,
        operation_lease: false,
        cleanup_count: 0,
        cleanup_not_before: None,
        latest_skill: Some(Skill::Failed),
        requested_stop: false,
        operation: Some(Operation::WriteConfirmed),
        first_message: Some(First::Queued),
    };
    assert!(credit_pause_drain_agent(&facts));
    assert!(credit_pause_drain_agent(&CreditPauseAgentFacts {
        first_message: Some(First::Failed),
        ..facts
    }));
    for fact in [
        CreditPauseAgentFacts {
            first_message: Some(First::WriteConfirmed),
            ..facts
        },
        CreditPauseAgentFacts {
            operation: Some(Operation::RecoveryRequired),
            ..facts
        },
        CreditPauseAgentFacts {
            latest_skill: Some(Skill::Pending),
            ..facts
        },
        CreditPauseAgentFacts {
            operation_lease: true,
            ..facts
        },
        CreditPauseAgentFacts {
            cleanup_count: 1,
            ..facts
        },
        CreditPauseAgentFacts {
            cleanup_not_before: Some(""),
            ..facts
        },
        CreditPauseAgentFacts {
            timeout: true,
            ..facts
        },
        CreditPauseAgentFacts {
            requested_stop: true,
            ..facts
        },
        CreditPauseAgentFacts {
            turn: Some(0),
            ..facts
        },
        CreditPauseAgentFacts {
            status: AgentStatus::Stopped,
            ..facts
        },
    ] {
        assert!(!credit_pause_drain_agent(&fact));
    }
}

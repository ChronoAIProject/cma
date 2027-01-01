use cma_core_store::create_rollback::rules::{
    detached_home_step_one_answer,
    detached_home_step_rule,
    detached_cleanup_admitted_one_answer,
    detached_cleanup_rule,
    home_cleanup_target_one_answer,
    home_cleanup_target_rule,
};
use cma_core_store::create_rollback::rules::{
    compact_home_receipt_matches, detached_cleanup_admitted, detached_cleanup_member_matches,
    detached_home_route, detached_home_step, detached_stored_home, home_cleanup_target,
    ordinary_home_route, prepared_agent_lease_matches, startup_child_admitted,
    startup_failure_class, startup_failure_route, startup_identity, startup_lineage_matches,
    startup_publication, startup_receipt_matches, startup_write_authority, DetachedHomeStep,
    DetachedStoredHome, OrdinaryHomeRoute, RollbackHomeCandidate,
    StartupFailureRoute, StartupIdentity, StartupPublication,
};
use cma_sandbox_domain::{
    lease::{LeaseObservation, MajorOpKind},
    status::AgentStatus,
    OpExecPhase,
};
use vstd::prelude::*;

verus! {
    pub fn compact_home_receipts_require_exact_volume(compact: &str, attachment: &str) {
        let same = compact_home_receipt_matches("vol-1", "vol-1");
        let different = compact_home_receipt_matches("vol-1", "vol-2");
        assert(same && !different); // checks compact_home_receipt_rule with create_rollback_client::compact_home_receipts_require_exact_volume in create_rollback::detached_home_authority_serializes_identical_home_receipt_compactly_and_round_trips

        let matches = compact_home_receipt_matches(compact, attachment);
        assert(matches <==> compact@ == attachment@);
    }

    pub fn linked_startup_identity(lifecycle: Option<&str>, owner: &str, key: &str) {
        let chosen = startup_identity(lifecycle, owner, key);
        let recorded = startup_identity(Some("op-original"), "subject", "creation");
        let derived = startup_identity(None, "subject", "creation");
        let ghost exact =
            (match lifecycle {
                Some(original) => chosen matches StartupIdentity::Recorded(selected)
                    && selected@ == original@,
                None => chosen matches StartupIdentity::Ingress {
                    owner: subject, route, key: creation,
                } && subject@ == owner@ && route@ == "start_agent"@ && creation@ == key@,
            })
            && (recorded matches StartupIdentity::Recorded(id) && id@ == "op-original"@)
            && (derived matches StartupIdentity::Ingress { owner: subject, route, key: creation }
                && subject@ == "subject"@ && route@ == "start_agent"@ && creation@ == "creation"@);
        assert(exact); // checks startup_identity_rule with create_rollback_client::linked_startup_identity in create_rollback::startup_operation_identity_preserves_recorded_keys_and_ingress_scope
    }

    pub fn linked_prepared_agent_lease(expected: &str, observed: &LeaseObservation<'_>) {
        let allowed = prepared_agent_lease_matches(expected, observed);
        let initial = LeaseObservation {
            id: "op-original",
            kind: MajorOpKind::StartAgent,
            fence: 1,
            owner: "member",
            until_ms: 40,
            deadline_ms: 50,
            phase: OpExecPhase::Executing,
            origin: 1,
        };
        let accepts = prepared_agent_lease_matches("op-original", &initial);
        let refuses = prepared_agent_lease_matches("op-other", &initial);
        let replaced = LeaseObservation { fence: 2, ..initial };
        let refuses_replacement = prepared_agent_lease_matches("op-original", &replaced);
        let ghost exact = accepts && !refuses && !refuses_replacement
            && (allowed <==> observed.id@ == expected@
                && observed.kind is StartAgent && observed.phase is Executing
                && observed.fence == 1 && observed.origin == 1);
        assert(exact); // checks prepared_agent_lease_rule with create_rollback_client::linked_prepared_agent_lease in create_rollback::prepared_agent_lease_requires_the_original_executing_reservation
    }

    pub fn linked_startup_lineage(
        parent: (&str, &str, Option<&str>),
        agent: (&str, &str, Option<&str>),
        status: AgentStatus,
    ) {
        let allowed = startup_lineage_matches(parent, agent, status);
        let original = ("sandbox-a", "subject-a", Some("op-original"));
        let foreign = ("sandbox-a", "subject-b", Some("op-original"));
        let accepts = startup_lineage_matches(original, original, AgentStatus::Starting);
        let refuses = startup_lineage_matches(original, foreign, AgentStatus::Starting);
        let ghost exact = accepts && !refuses && (allowed <==> status is Starting
            && parent.0@ == agent.0@ && parent.1@ == agent.1@
            && (match (parent.2, agent.2) {
                (Some(parent_operation), Some(agent_operation)) =>
                    parent_operation@ == agent_operation@,
                _ => false,
            }));
        assert(exact); // checks startup_lineage_rule with create_rollback_client::linked_startup_lineage in create_rollback::startup_lineage_requires_the_original_starting_child
    }

    pub fn linked_startup_receipt(agent: &str, receipt_agent: Option<&str>, has_hold: bool) {
        let allowed = startup_receipt_matches(agent, receipt_agent, has_hold);
        let accepts = startup_receipt_matches("agt-a", Some("agt-a"), true);
        let refuses = startup_receipt_matches("agt-a", Some("agt-b"), false);
        let refuses_missing = startup_receipt_matches("agt-a", None, true);
        let ghost exact = accepts && !refuses && !refuses_missing
            && (allowed <==> (receipt_agent is None && !has_hold)
                || (receipt_agent matches Some(id) && id@ == agent@));
        assert(exact); // checks startup_receipt_rule with create_rollback_client::linked_startup_receipt in create_rollback::startup_receipt_requires_the_exact_child_when_present
    }

    pub fn linked_startup_failure_route(kind: Option<MajorOpKind>, holder: &str) {
        let decision = startup_failure_route(kind, holder);
        let cold = startup_failure_route(Some(MajorOpKind::ProvisionSandbox), "unclaimed");
        let refused = startup_failure_route(Some(MajorOpKind::ProvisionSandbox), "member-a");
        let restart = startup_failure_route(Some(MajorOpKind::ReviveSandbox), "member-a");
        let missing = startup_failure_route(None, "unclaimed");
        let ghost exact = (match decision {
            StartupFailureRoute::Original => kind != Some(MajorOpKind::ProvisionSandbox),
            StartupFailureRoute::RequireNoRuntimeEffects { class } =>
                kind == Some(MajorOpKind::ProvisionSandbox) && holder@ == "unclaimed"@
                    && class@ == "agent_parent_failed"@,
            StartupFailureRoute::Conflict => kind == Some(MajorOpKind::ProvisionSandbox)
                && holder@ != "unclaimed"@,
        }) && (cold matches StartupFailureRoute::RequireNoRuntimeEffects { class }
            && class@ == "agent_parent_failed"@)
            && refused is Conflict && restart is Original && missing is Original;
        assert(exact); // checks startup_failure_route_rule with create_rollback_client::linked_startup_failure_route in create_rollback::startup_parent_failure_requires_unclaimed_custody
    }

    pub fn linked_startup_write_authority(operation: &str, fence: u64, settled: u64, current: u64) {
        let actual = startup_write_authority(operation, fence, settled, current);
        let accepted = startup_write_authority("op-a", 4, 9, 8);
        let refused = startup_write_authority("op-a", 4, 9, 9_223_372_036_854_775_808);
        let ghost exact = (match &actual {
            Some(fields) => fields.operation_id@ == operation@
                && fields.fence as int == fence as int
                && fields.settled_revision as int == settled as int
                && fields.current_revision as int == current as int,
            None => fence >= 0x8000_0000_0000_0000u64 || settled >= 0x8000_0000_0000_0000u64
                || current >= 0x8000_0000_0000_0000u64,
        }) && (&accepted matches Some(fields) && fields.operation_id@ == "op-a"@
            && fields.fence == 4 && fields.settled_revision == 9 && fields.current_revision == 8)
            && refused is None;
        assert(exact); // checks startup_write_authority_rule with create_rollback_client::linked_startup_write_authority in create_rollback::startup_write_keeps_original_operation_and_separate_revisions
    }

    pub fn linked_startup_publication(write: u64, event: &str, command: Option<u64>) {
        let plan = startup_publication(write, event, command);
        let with_receipt = startup_publication(9u64, "parent-sandbox", Some(3u64));
        let without_receipt = startup_publication(9u64, "parent-sandbox", None::<u64>);
        let ghost exact = (plan@[0] matches Some(StartupPublication::WriteAgent(value))
                && value == write)
            && (plan@[1] matches Some(StartupPublication::AppendParentEvent(value))
                && value@ == event@)
            && (match command {
                Some(value) => plan@[2] == Some(StartupPublication::SettleCommand(value)),
                None => plan@[2] is None,
            })
            && with_receipt@[0] == Some(StartupPublication::WriteAgent(9u64))
            && (with_receipt@[1] matches Some(StartupPublication::AppendParentEvent(sandbox))
                && sandbox@ == "parent-sandbox"@)
            && with_receipt@[2] == Some(StartupPublication::SettleCommand(3u64))
            && without_receipt@[2] is None;
        assert(exact); // checks startup_publication_rule with create_rollback_client::linked_startup_publication in create_rollback::startup_publication_writes_agent_before_parent_and_command
    }

    pub fn linked_detached_home_route(kind: MajorOpKind, has_observed: bool, input: Option<(u64, Option<u64>)>) {
        let decision = detached_home_route(kind, has_observed, input);
        let provisioning = detached_home_route(MajorOpKind::ProvisionSandbox, false, Some((17u64, Some(29u64))));
        let competing = detached_home_route(MajorOpKind::ProvisionSandbox, true, Some((17u64, Some(29u64))));
        let foreign = detached_home_route(MajorOpKind::ReviveSandbox, false, Some((17u64, Some(29u64))));
        let ghost exact = (match decision {
            Ok(None) => input is None,
            Ok(Some((home, authority))) => kind is ProvisionSandbox && !has_observed
                && input == Some((home, Some(authority))),
            Err(()) => input is Some && (kind != MajorOpKind::ProvisionSandbox || has_observed
                || (input matches Some((_, authority)) && authority is None)),
        }) && provisioning == Ok(Some((17u64, 29u64))) && competing == Err(()) && foreign == Err(());
        assert(exact); // checks detached_home_route_rule with create_rollback_client::linked_detached_home_route in create_rollback::detached_home_requires_exclusive_provisioning_and_native_authority
    }

    pub fn linked_ordinary_home_route(
        home: u64, released: bool, has_receipt: bool, has_native_pool: bool, observation: Option<Option<u64>>,
    ) {
        let decision = ordinary_home_route(Some(RollbackHomeCandidate {
            home, released, has_receipt, has_native_pool,
        }), observation);
        let pending = ordinary_home_route(Some(RollbackHomeCandidate {
            home: 13u64, released: false, has_receipt: false, has_native_pool: false,
        }), Some(Some(21u64)));
        let settled = ordinary_home_route(Some(RollbackHomeCandidate {
            home: 13u64, released: false, has_receipt: true, has_native_pool: false,
        }), Some(Some(21u64)));
        let ghost available = !released && !has_receipt && !has_native_pool;
        let ghost exact = (match observation {
            Some(Some(receipt)) if available => decision == OrdinaryHomeRoute::Bind(home, receipt),
            None if available => decision == OrdinaryHomeRoute::Release(home),
            Some(_) if !available => decision is Conflict,
            _ => decision is Keep,
        }) && pending == OrdinaryHomeRoute::Bind(13u64, 21u64) && settled is Conflict;
        assert(exact); // checks ordinary_home_route_rule with create_rollback_client::linked_ordinary_home_route in create_rollback::ordinary_home_routes_only_pending_unattached_records
    }

    pub fn linked_detached_stored_home(home: u64, released: bool, receipt: bool, pool: bool) {
        let action = detached_stored_home(Some(RollbackHomeCandidate {
            home, released, has_receipt: receipt, has_native_pool: pool,
        }));
        let absent = detached_stored_home(None::<RollbackHomeCandidate<u64>>);
        let eligible = detached_stored_home(Some(RollbackHomeCandidate {
            home: 33u64, released: false, has_receipt: true, has_native_pool: false,
        }));
        let refused = detached_stored_home(Some(RollbackHomeCandidate {
            home: 33u64, released: true, has_receipt: true, has_native_pool: false,
        }));
        let ghost exact = (match action {
            DetachedStoredHome::Install => false,
            DetachedStoredHome::Conflict => released || pool,
            DetachedStoredHome::CheckRequest(id) => id == home && !released && !pool && !receipt,
            DetachedStoredHome::CheckReceipt(id) => id == home && !released && !pool && receipt,
        }) && absent is Install && eligible == DetachedStoredHome::CheckReceipt(33u64)
            && refused is Conflict;
        assert(exact); // checks detached_stored_home_rule with create_rollback_client::linked_detached_stored_home in create_rollback::detached_stored_home_only_reuses_unreleased_non_pool_records
    }

    pub fn linked_detached_cleanup_member(member: (&str, &str), retained: (&str, &str)) {
        let same = detached_cleanup_member_matches(member, retained);
        let accepts = detached_cleanup_member_matches(("sbx-a", "uid-a"), ("sbx-a", "uid-a"));
        let wrong_name = detached_cleanup_member_matches(("sbx-b", "uid-a"), ("sbx-a", "uid-a"));
        let wrong_uid = detached_cleanup_member_matches(("sbx-a", "uid-b"), ("sbx-a", "uid-a"));
        let ghost exact = (same <==> member.0@ == retained.0@ && member.1@ == retained.1@)
            && accepts && !wrong_name && !wrong_uid;
        assert(exact); // checks detached_cleanup_member_rule with create_rollback_client::linked_detached_cleanup_member in create_rollback::detached_cleanup_requires_same_member_name_and_uid
    }

    pub fn linked_startup_child(status: AgentStatus, lease: bool, receipt: Option<&str>, hold: bool) {
        let original = ("sandbox-a", "subject-a", Some("op-original"));
        let foreign = ("sandbox-b", "subject-a", Some("op-original"));
        let allowed = startup_child_admitted(original, original, status, lease, ("agt-a", receipt, hold));
        let accepts = startup_child_admitted(original, original, AgentStatus::Starting, true, ("agt-a", None, false));
        let other_parent = startup_child_admitted(foreign, original, AgentStatus::Starting, true, ("agt-a", None, false));
        let other_lease = startup_child_admitted(original, original, AgentStatus::Starting, false, ("agt-a", None, false));
        let other_receipt = startup_child_admitted(original, original, AgentStatus::Starting, true, ("agt-a", Some("agt-b"), false));
        let ghost exact = accepts && !other_parent && !other_lease && !other_receipt
            && (allowed <==> status is Starting && lease && (match receipt {
                Some(id) => id@ == "agt-a"@,
                None => !hold,
            }));
        assert(exact); // checks startup_child_rule with create_rollback_client::linked_startup_child in create_rollback::startup_child_needs_lineage_lease_and_receipt_together
    }

    pub fn linked_startup_failure_class(effect_free: bool, class: &'static str) {
        let restart = startup_failure_class(StartupFailureRoute::Original, effect_free);
        let refused = startup_failure_class(StartupFailureRoute::Conflict, effect_free);
        let cold = startup_failure_class(StartupFailureRoute::RequireNoRuntimeEffects { class }, effect_free);
        let ghost exact = restart == Ok::<Option<&'static str>, ()>(None) && refused is Err
            && (if effect_free { cold == Ok::<Option<&'static str>, ()>(Some(class)) } else { cold is Err });
        assert(exact); // checks startup_failure_class_rule with create_rollback_client::linked_startup_failure_class in create_rollback::startup_failure_class_refuses_a_child_with_runtime_effects
    }

    pub fn linked_detached_home_step(home: u64, request: u64, receipt: u8) {
        let absent = detached_home_step(DetachedStoredHome::<u64>::Install, request, receipt,
            |_held: &u64, _wanted: u64| -> (same: bool) requires false, { true },
            |_held: &u64, _wanted: u8| -> (same: bool) requires false, { true });
        let compare_request = |held: &u64, wanted: u64| -> (same: bool)
            ensures same == (*held == wanted), { *held == wanted };
        let compare_receipt = |held: &u64, wanted: u8| -> (same: bool)
            ensures same == (*held == wanted as u64), { *held == wanted as u64 };
        assert(compare_request.ensures((&home, request), home == request));
        assert(compare_receipt.ensures((&home, receipt), home == receipt as u64));
        let pending = detached_home_step(DetachedStoredHome::CheckRequest(home), request, receipt, compare_request,
            |_held: &u64, _wanted: u8| -> (same: bool) requires false, { true });
        let bound = detached_home_step(DetachedStoredHome::CheckReceipt(home), request, receipt,
            |_held: &u64, _wanted: u64| -> (same: bool) requires false, { true },
            compare_receipt);
        let refused = detached_home_step(DetachedStoredHome::<u64>::Conflict, request, receipt,
            |_held: &u64, _wanted: u64| -> (same: bool) requires false, { true },
            |_held: &u64, _wanted: u8| -> (same: bool) requires false, { true });
        let ghost exact = absent is Install && refused is Conflict
            && (if home == request { pending == DetachedHomeStep::Bind(home) } else { pending is Conflict })
            && (if home == receipt as u64 { bound is Keep } else { bound is Conflict });
        assert(exact); // checks detached_home_step_rule with create_rollback_client::linked_detached_home_step in create_rollback::detached_home_step_binds_or_keeps_only_the_same_record
    }

    pub fn linked_detached_cleanup(members: &[(&str, &str)], at: usize)
        requires
            at < members@.len(),
            members@[at as int].0@ == "sbx-a"@,
            members@[at as int].1@ == "uid-a"@,
    {
        let retained = ("sbx-a", "uid-a");
        let compare_claim = |claim: u64, origin: u64| -> (same: bool)
            ensures same == (claim == origin), { claim == origin };
        assert(compare_claim.ensures((7u64, 7u64), true));
        assert(compare_claim.ensures((8u64, 7u64), false));
        let listed = detached_cleanup_admitted(Some((7u64, members)), 7u64, retained, compare_claim);
        let other_claim = detached_cleanup_admitted(Some((8u64, members)), 7u64, retained, compare_claim);
        let missing = detached_cleanup_admitted(None::<(u64, &[(&str, &str)])>, 7u64, retained,
            |_claim: u64, _origin: u64| -> (same: bool) requires false, { true });
        let others = [("sbx-b", "uid-a"), ("sbx-a", "uid-b")];
        let foreign = detached_cleanup_admitted(Some((7u64, &others)), 7u64, retained, compare_claim);
        proof {
            reveal_strlit("sbx-a");
            reveal_strlit("sbx-b");
            reveal_strlit("uid-a");
            reveal_strlit("uid-b");
            assert("sbx-a"@[4] != "sbx-b"@[4]);
            assert("uid-a"@[4] != "uid-b"@[4]);
            assert(others@.len() == 2 && others@[0].0@ == "sbx-b"@ && others@[1].1@ == "uid-b"@);
        }
        assert(members@[at as int].0@ == retained.0@ && members@[at as int].1@ == retained.1@);
        let ghost exact = listed && !other_claim && !missing && !foreign;
        assert(exact); // checks detached_cleanup_rule with create_rollback_client::linked_detached_cleanup in create_rollback::detached_cleanup_needs_the_claim_and_its_member
    }

    pub fn linked_home_cleanup_target(cleanup: u64, native: u8) {
        let nothing = home_cleanup_target(None::<u64>, Some(native),
            |_cleanup: &u64, _native: &u8| -> (same: bool) requires false, { true });
        let without_pool = home_cleanup_target(Some(cleanup), None::<u8>,
            |_cleanup: &u64, _native: &u8| -> (same: bool) requires false, { true });
        let compare = |cleanup: &u64, native: &u8| -> (same: bool)
            ensures same == (*cleanup == *native as u64), { *cleanup == *native as u64 };
        assert(compare.ensures((&cleanup, &native), cleanup == native as u64));
        let target = home_cleanup_target(Some(cleanup), Some(native), compare);
        let ghost exact = nothing == Ok::<Option<(u8, u64)>, ()>(None)
            && without_pool == Err::<Option<(u8, u64)>, ()>(())
            && (if cleanup == native as u64 { target == Ok::<Option<(u8, u64)>, ()>(Some((native, cleanup))) } else { target == Err::<Option<(u8, u64)>, ()>(()) });
        assert(exact); // checks home_cleanup_target_rule with create_rollback_client::linked_home_cleanup_target in create_rollback::home_cleanup_is_recorded_only_for_the_same_request
    }

proof fn detached_home_step_has_unique_result<H, Q, P, F: FnOnce(&H, Q) -> bool, G: FnOnce(&H, P) -> bool>(
    stored: DetachedStoredHome<H>,
    request: Q,
    receipt: P,
    same_request: F,
    same_receipt: G,
    one: DetachedHomeStep<H>,
    other: DetachedHomeStep<H>,
)
    requires
        detached_home_step_one_answer(stored, request, receipt, same_request, same_receipt),
        detached_home_step_rule(stored, request, receipt, same_request, same_receipt, one),
        detached_home_step_rule(stored, request, receipt, same_request, same_receipt, other),
    ensures
        one == other,
{
}

proof fn detached_cleanup_admitted_has_unique_result<C, O, F: FnOnce(C, O) -> bool>(
    cleanup: Option<(C, &[(&str, &str)])>,
    origin: O,
    retained: (&str, &str),
    same_claim: F,
    one: bool,
    other: bool,
)
    requires
        detached_cleanup_admitted_one_answer(cleanup, origin, same_claim),
        detached_cleanup_rule(cleanup, origin, retained, same_claim, one),
        detached_cleanup_rule(cleanup, origin, retained, same_claim, other),
    ensures
        one == other,
{
}

proof fn home_cleanup_target_has_unique_result<C, N, F: FnOnce(&C, &N) -> bool>(
    cleanup: Option<C>,
    native: Option<N>,
    same_request: F,
    one: Result<Option<(N, C)>, ()>,
    other: Result<Option<(N, C)>, ()>,
)
    requires
        home_cleanup_target_one_answer(cleanup, native, same_request),
        home_cleanup_target_rule(cleanup, native, same_request, one),
        home_cleanup_target_rule(cleanup, native, same_request, other),
    ensures
        one == other,
{
    match (cleanup, native) {
        (Some(recorded), Some(pool)) => {
            let first = choose |same: bool|
                #[trigger] same_request.ensures((&recorded, &pool), same)
                    && if same { one == Ok::<Option<(N, C)>, ()>(Some((pool, recorded))) } else { one == Err::<Option<(N, C)>, ()>(()) };
            let second = choose |same: bool|
                #[trigger] same_request.ensures((&recorded, &pool), same)
                    && if same { other == Ok::<Option<(N, C)>, ()>(Some((pool, recorded))) } else { other == Err::<Option<(N, C)>, ()>(()) };
            assert(first == second);
        },
        _ => {},
    }
}

}

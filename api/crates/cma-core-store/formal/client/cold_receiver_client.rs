use cma_core_store::create_rollback::cold_receiver_rules::{
    cold_receiver, has_cold_receiver, home_was_dispatched, receiver_marker, receiver_parent, receiver_pool_matches,
    receiver_runtime_is_current, unqualified, HomeDispatchRead, ReceiverClaim, ReceiverHome, ReceiverPool,
    ReceiverReceipt, ReceiverRuntime, ReceiverVerdict,
};
use cma_core_store::create_rollback::home_dispatch_rules::HomeMarker;
use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};
use cma_core_store::create_rollback::cold_receiver_rules::{cold_receiver_rule, receiver_marker_rule, receiver_parent_rule, receiver_pool_rule};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
    fn claim(sandbox_name: Option<&'static str>, runtime_generation: u64, request: u64) -> (claim: ReceiverClaim<'static, u64>)
        ensures claim == (ReceiverClaim { uid: "uid", name: "claim", sandbox_name, runtime_generation, request }),
    {
        ReceiverClaim { uid: "uid", name: "claim", sandbox_name, runtime_generation, request }
    }

    pub fn missing_proof_contradicts_only_a_detached_authority() {
        let detached = unqualified(true);
        let attached = unqualified(false);
        assert(detached is Contradicted && attached is Absent); // checks unqualified_receiver_rule with cold_receiver_client::missing_proof_contradicts_only_a_detached_authority in cold_receiver::a_receiver_needs_the_exact_marker_and_authority
    }

    pub fn only_a_cold_create_has_this_receiver() {
        let cold = has_cold_receiver(MajorOpKind::ProvisionSandbox);
        let prepared = has_cold_receiver(MajorOpKind::ClaimPreparedSandbox);
        assert(cold && !prepared); // checks cold_create_rule with cold_receiver_client::only_a_cold_create_has_this_receiver in cold_receiver::a_receiver_needs_the_exact_marker_and_authority
    }

    pub fn a_foreign_marker_is_no_receiver(stored: u64, detached: bool) {
        let marker = receiver_marker(detached, Some(stored), 1u64, 2u64, |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right });
        let missing = receiver_marker(detached, None, 1u64, 2u64, |_left: u64, _right: u64| -> (same: bool) requires false, { true });
        let ghost refused = if detached { ReceiverVerdict::Contradicted } else { ReceiverVerdict::Absent };
        let ghost exact = missing == refused && marker == (if stored == 1 || stored == 2 { ReceiverVerdict::Qualified } else { refused });
        assert(exact); // checks receiver_marker_rule with cold_receiver_client::a_foreign_marker_is_no_receiver in cold_receiver::a_receiver_needs_the_exact_marker_and_authority
    }

    pub fn a_rollback_proves_its_home_request(parent: u64, sent: bool, fault: u8) {
        let executing = receiver_parent(OpExecPhase::Executing,
            || -> (read: Result<u64, u8>) ensures read == Ok::<u64, u8>(parent), { Ok(parent) },
            || -> (read: Result<(u64, bool), u8>) requires false, { Err(fault) });
        let proved = receiver_parent(OpExecPhase::FencingRollback,
            || -> (read: Result<u64, u8>) requires false, { Err(fault) },
            || -> (read: Result<(u64, bool), u8>) ensures read == Ok::<(u64, bool), u8>((parent, sent)), { Ok((parent, sent)) });
        let foreign = receiver_parent(OpExecPhase::FencingRollback,
            || -> (read: Result<u64, u8>) requires false, { Ok(parent) },
            || -> (read: Result<(u64, bool), u8>) ensures read == Err::<(u64, bool), u8>(fault), { Err(fault) });
        assert(executing == Ok::<u64, u8>(parent) && proved == Ok::<u64, u8>(parent) && foreign == Err::<u64, u8>(fault)); // checks receiver_parent_rule with cold_receiver_client::a_rollback_proves_its_home_request in cold_receiver::a_rollback_reads_both_forms_of_its_home_marker
    }

    pub fn a_runtime_belongs_to_this_generation(generation: u64, boot: &str) {
        let unstarted = receiver_runtime_is_current(ReceiverRuntime { provision_generation: Some(generation), boot_id: None }, generation);
        let ungenerated = receiver_runtime_is_current(ReceiverRuntime { provision_generation: None, boot_id: Some(boot) }, generation);
        let started = receiver_runtime_is_current(ReceiverRuntime { provision_generation: Some(generation), boot_id: Some(boot) }, generation);
        let ghost bytes = boot.spec_bytes();
        let ghost lower_hex = bytes.len() == 32
            && forall|i: int| 0 <= i < 32 ==> 48 <= #[trigger] bytes[i] <= 57 || 97 <= bytes[i] <= 102;
        assert(unstarted && !ungenerated && started == lower_hex); // checks receiver_runtime_rule with cold_receiver_client::a_runtime_belongs_to_this_generation in cold_receiver::a_receiver_needs_the_exact_marker_and_authority
    }

    pub fn a_held_claim_is_the_origin_claim(request: u64) {
        let origin = claim(Some("member"), 7, 3);
        let held = ReceiverPool { cleaned: false, cleanup_recorded: false, claim: Some(claim(Some("member"), 7, request)) };
        let exact = receiver_pool_matches(Some(held), origin, 7, |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right });
        let cleaning = receiver_pool_matches(Some(ReceiverPool { cleanup_recorded: true, ..held }), origin, 7, |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right });
        let unnamed = receiver_pool_matches(Some(ReceiverPool { claim: Some(claim(None, 7, 3)), ..held }), origin, 7, |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right });
        let later = receiver_pool_matches(Some(held), origin, 8, |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right });
        let missing = receiver_pool_matches(None, origin, 7, |_left: u64, _right: u64| -> (same: bool) requires false, { true });
        assert(exact == (request == 3) && !cleaning && !unnamed && !later && !missing); // checks receiver_pool_rule with cold_receiver_client::a_held_claim_is_the_origin_claim in cold_receiver::a_receiver_needs_the_exact_marker_and_authority
    }

    pub fn a_receiver_is_bound_to_this_create(released: bool) {
        let origin = claim(Some("member"), 7, 3);
        let held = ReceiverPool { cleaned: false, cleanup_recorded: false, claim: Some(origin) };
        let home = ReceiverHome { released: false, receipt: Some(ReceiverReceipt { origin: Some(origin) }), is_valid: true, pool: Some(held) };
        let runtime = ReceiverRuntime { provision_generation: Some(7), boot_id: None };
        let attached = cold_receiver(false, Some(ReceiverHome { released, ..home }), Some(runtime), 7, |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right });
        let detached = cold_receiver(true, Some(ReceiverHome { pool: None, ..home }), Some(runtime), 7, |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right });
        let foreign = cold_receiver(true, Some(ReceiverHome { receipt: Some(ReceiverReceipt { origin: Some(claim(Some("member"), 6, 3)) }), ..home }), Some(runtime), 7, |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right });
        let restarted = cold_receiver(true, Some(home), Some(ReceiverRuntime { provision_generation: Some(8), ..runtime }), 7, |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right });
        let unbound = cold_receiver(true, None::<ReceiverHome<'static, u64>>, Some(runtime), 7, |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right });
        let unreceipted = cold_receiver(true, Some(ReceiverHome { receipt: None, ..home }), Some(runtime), 7, |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right });
        let ordinary = cold_receiver(false, Some(ReceiverHome { receipt: Some(ReceiverReceipt { origin: None }), ..home }), Some(runtime), 7, |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right });
        let ghost exact = attached == (if released { ReceiverVerdict::Absent } else { ReceiverVerdict::Qualified })
            && detached is Qualified && foreign is Contradicted && restarted is Contradicted
            && unbound is Absent && unreceipted is Absent && ordinary is Absent;
        assert(exact); // checks cold_receiver_rule with cold_receiver_client::a_receiver_is_bound_to_this_create in cold_receiver::a_receiver_needs_the_exact_marker_and_authority
    }

    pub fn a_sent_home_request_has_its_exact_marker() {
        let missing = home_was_dispatched(HomeDispatchRead::Missing);
        let single = home_was_dispatched(HomeDispatchRead::Marker(Some(HomeMarker::Single)));
        let plain = home_was_dispatched(HomeDispatchRead::Marker(Some(HomeMarker::Plain)));
        let foreign = home_was_dispatched(HomeDispatchRead::Marker(Some(HomeMarker::Foreign)));
        let unowned = home_was_dispatched(HomeDispatchRead::Marker(None));
        let other = home_was_dispatched(HomeDispatchRead::Other);
        let ghost exact = missing == Ok::<bool, ()>(false) && single == Ok::<bool, ()>(true) && plain == Ok::<bool, ()>(true)
            && foreign is Err && unowned is Err && other is Err;
        assert(exact); // checks home_dispatch_rule with cold_receiver_client::a_sent_home_request_has_its_exact_marker in cold_receiver::a_rollback_reads_both_forms_of_its_home_marker
    }

    proof fn receiver_marker_has_one_answer<D, F: Fn(D, D) -> bool>(
        detached: bool, observed: Option<D>, plain: D, journaled: D, same: F,
        one: ReceiverVerdict, other: ReceiverVerdict,
    )
        requires
            observed matches Some(stored) ==> cma_core_store::rules::answers_one_result_for(same, stored, plain) && cma_core_store::rules::answers_one_result_for(same, stored, journaled),
            receiver_marker_rule(detached, observed, plain, journaled, same, one),
            receiver_marker_rule(detached, observed, plain, journaled, same, other),
        ensures
            one == other,
    {
    }

    proof fn receiver_parent_has_one_answer<S, E, F: FnOnce() -> Result<S, E>, G: FnOnce() -> Result<(S, bool), E>>(
        phase: OpExecPhase, read: F, read_rollback: G,
        one: Result<S, E>, other: Result<S, E>,
    )
        requires
            phase is Executing ==> cma_core_store::rules::answers_one_result(read),
            phase is FencingRollback ==> cma_core_store::rules::answers_one_result(read_rollback),
            receiver_parent_rule(phase, read, read_rollback, one),
            receiver_parent_rule(phase, read, read_rollback, other),
        ensures
            one == other,
    {
    }

    proof fn receiver_pool_matches_has_one_answer<Q, F: FnOnce(Q, Q) -> bool>(
        pool: Option<ReceiverPool<'_, Q>>, origin: ReceiverClaim<'_, Q>, generation: u64, same_request: F,
        one: bool, other: bool,
    )
        requires
            pool matches Some(held) ==> held.claim matches Some(claim) ==> cma_core_store::rules::answers_one_result_for(same_request, claim.request, origin.request),
            receiver_pool_rule(pool, origin, generation, same_request, one),
            receiver_pool_rule(pool, origin, generation, same_request, other),
        ensures
            one == other,
    {
    }

    proof fn cold_receiver_has_one_answer<Q, F: FnOnce(Q, Q) -> bool>(
        detached: bool, home: Option<ReceiverHome<'_, Q>>, runtime: Option<ReceiverRuntime<'_>>, generation: u64, same_request: F,
        one: ReceiverVerdict, other: ReceiverVerdict,
    )
        requires
            home matches Some(home) ==> home.receipt matches Some(receipt) ==> receipt.origin matches Some(origin) ==> home.pool matches Some(held) ==> held.claim matches Some(claim) ==> cma_core_store::rules::answers_one_result_for(same_request, claim.request, origin.request),
            cold_receiver_rule(detached, home, runtime, generation, same_request, one),
            cold_receiver_rule(detached, home, runtime, generation, same_request, other),
        ensures
            one == other,
    {
    }
}

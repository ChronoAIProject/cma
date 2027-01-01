use cma_core_store::create_rollback::cold_receiver_rules::{
    cold_receiver, has_cold_receiver, home_was_dispatched, receiver_marker, receiver_parent, receiver_pool_matches,
    receiver_runtime_is_current, unqualified, HomeDispatchRead, ReceiverClaim, ReceiverHome, ReceiverPool,
    ReceiverReceipt, ReceiverRuntime, ReceiverVerdict,
};
use cma_core_store::create_rollback::cold_receiver_rules::{one_claim_comparison, one_receiver_comparison, one_receiver_parent};
use cma_core_store::create_rollback::home_dispatch_rules::{one_marker_form, HomeMarker};
use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
    pub open spec fn claim_of<Q>(sandbox_name: Option<&'static str>, runtime_generation: u64, request: Q) -> ReceiverClaim<'static, Q> {
        ReceiverClaim { uid: "uid", name: "claim", sandbox_name, runtime_generation, request }
    }

    pub open spec fn held_pool<Q>(request: Q) -> Option<ReceiverPool<'static, Q>> {
        Some(ReceiverPool { cleaned: false, cleanup_recorded: false, claim: Some(claim_of(Some("member"), 7, request)) })
    }

    pub open spec fn attached_home<Q>(request: Q, asked: Q) -> Option<ReceiverHome<'static, Q>> {
        Some(ReceiverHome { released: false, receipt: Some(ReceiverReceipt { origin: Some(claim_of(Some("member"), 7, asked)) }), is_valid: true, pool: held_pool(request) })
    }

    pub open spec fn started() -> Option<ReceiverRuntime<'static>> {
        Some(ReceiverRuntime { provision_generation: Some(7), boot_id: None })
    }

    fn claim<Q>(sandbox_name: Option<&'static str>, runtime_generation: u64, request: Q) -> (claim: ReceiverClaim<'static, Q>)
        ensures claim == claim_of(sandbox_name, runtime_generation, request),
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

    pub fn a_foreign_marker_is_no_receiver<D: Copy, F: Copy + Fn(D, D) -> bool>(old: D, posted: D, stranger: D, plain: D, journaled: D, same: F, detached: bool)
        requires
            one_marker_form(Some(old), plain, journaled, same), same.ensures((old, plain), true),
            one_marker_form(Some(posted), plain, journaled, same), same.ensures((posted, plain), false), same.ensures((posted, journaled), true),
            one_marker_form(Some(stranger), plain, journaled, same), same.ensures((stranger, plain), false), same.ensures((stranger, journaled), false),
    {
        let historical = receiver_marker(detached, Some(old), plain, journaled, same);
        let sent = receiver_marker(detached, Some(posted), plain, journaled, same);
        let foreign = receiver_marker(detached, Some(stranger), plain, journaled, same);
        let missing = receiver_marker(detached, None, plain, journaled, |stored: D, form: D| -> (same: bool) requires false, { true });
        let ghost refused = if detached { ReceiverVerdict::Contradicted } else { ReceiverVerdict::Absent };
        let ghost exact = historical is Qualified && sent is Qualified && foreign == refused && missing == refused;
        assert(exact); // checks receiver_marker_rule with cold_receiver_client::a_foreign_marker_is_no_receiver in cold_receiver::a_receiver_needs_the_exact_marker_and_authority
    }

    pub fn a_rollback_proves_its_home_request<T: Copy, E: Copy, F: FnOnce() -> Result<T, E>, G: FnOnce() -> Result<(T, bool), E>, K: FnOnce() -> Result<(T, bool), E>>(
        parent: T, sent: bool, fault: E, read: F, read_proved: G, read_fault: K,
    )
        requires
            one_receiver_parent(OpExecPhase::Executing, read, read_proved), read.ensures((), Ok(parent)),
            one_receiver_parent(OpExecPhase::FencingRollback, read, read_proved), read_proved.ensures((), Ok((parent, sent))),
            one_receiver_parent(OpExecPhase::FencingRollback, read, read_fault), read_fault.ensures((), Err(fault)),
    {
        let executing = receiver_parent(OpExecPhase::Executing, read, || -> (read: Result<(T, bool), E>) requires false, { Err(fault) });
        let proved = receiver_parent(OpExecPhase::FencingRollback, || -> (read: Result<T, E>) requires false, { Err(fault) }, read_proved);
        let foreign = receiver_parent(OpExecPhase::FencingRollback, || -> (read: Result<T, E>) requires false, { Ok(parent) }, read_fault);
        assert(executing == Ok::<T, E>(parent) && proved == Ok::<T, E>(parent) && foreign == Err::<T, E>(fault)); // checks receiver_parent_rule with cold_receiver_client::a_rollback_proves_its_home_request in cold_receiver::a_rollback_reads_both_forms_of_its_home_marker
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

    pub fn a_held_claim_is_the_origin_claim<Q: Copy, F: Copy + FnOnce(Q, Q) -> bool>(own: Q, foreign: Q, asked: Q, same_request: F)
        requires
            one_claim_comparison(held_pool(own), claim_of(Some("member"), 7, asked), 7, same_request), same_request.ensures((own, asked), true),
            one_claim_comparison(held_pool(foreign), claim_of(Some("member"), 7, asked), 7, same_request), same_request.ensures((foreign, asked), false),
    {
        let unread = |held: Q, original: Q| -> (same: bool) requires false, { true };
        let origin = claim(Some("member"), 7, asked);
        let held = ReceiverPool { cleaned: false, cleanup_recorded: false, claim: Some(claim(Some("member"), 7, own)) };
        let exact = receiver_pool_matches(Some(held), origin, 7, same_request);
        let resized = receiver_pool_matches(Some(ReceiverPool { claim: Some(claim(Some("member"), 7, foreign)), ..held }), origin, 7, same_request);
        let cleaning = receiver_pool_matches(Some(ReceiverPool { cleanup_recorded: true, ..held }), origin, 7, unread);
        let cleaned = receiver_pool_matches(Some(ReceiverPool { cleaned: true, ..held }), origin, 7, unread);
        let unnamed = receiver_pool_matches(Some(ReceiverPool { claim: Some(claim(None, 7, own)), ..held }), origin, 7, unread);
        let later = receiver_pool_matches(Some(held), origin, 8, unread);
        let missing = receiver_pool_matches(None, origin, 7, unread);
        assert(exact && !resized && !cleaning && !cleaned && !unnamed && !later && !missing); // checks receiver_pool_rule with cold_receiver_client::a_held_claim_is_the_origin_claim in cold_receiver::a_receiver_needs_the_exact_marker_and_authority
    }

    pub fn a_receiver_is_bound_to_this_create<Q: Copy, F: Copy + FnOnce(Q, Q) -> bool>(own: Q, foreign: Q, asked: Q, same_request: F)
        requires
            one_receiver_comparison(false, attached_home(own, asked), started(), 7, same_request), same_request.ensures((own, asked), true),
            one_receiver_comparison(false, attached_home(foreign, asked), started(), 7, same_request), same_request.ensures((foreign, asked), false),
    {
        let unread = |held: Q, original: Q| -> (same: bool) requires false, { true };
        let origin = claim(Some("member"), 7, asked);
        let held = ReceiverPool { cleaned: false, cleanup_recorded: false, claim: Some(claim(Some("member"), 7, own)) };
        let home = ReceiverHome { released: false, receipt: Some(ReceiverReceipt { origin: Some(origin) }), is_valid: true, pool: Some(held) };
        let runtime = ReceiverRuntime { provision_generation: Some(7), boot_id: None };
        let attached = cold_receiver(false, Some(home), Some(runtime), 7, same_request);
        let resized = cold_receiver(false, Some(ReceiverHome { pool: Some(ReceiverPool { claim: Some(claim(Some("member"), 7, foreign)), ..held }), ..home }), Some(runtime), 7, same_request);
        let released = cold_receiver(false, Some(ReceiverHome { released: true, ..home }), Some(runtime), 7, unread);
        let detached = cold_receiver(true, Some(ReceiverHome { pool: None, ..home }), Some(runtime), 7, unread);
        let other = cold_receiver(true, Some(ReceiverHome { receipt: Some(ReceiverReceipt { origin: Some(claim(Some("member"), 6, asked)) }), ..home }), Some(runtime), 7, unread);
        let restarted = cold_receiver(true, Some(home), Some(ReceiverRuntime { provision_generation: Some(8), ..runtime }), 7, unread);
        let unbound = cold_receiver(true, None::<ReceiverHome<'static, Q>>, Some(runtime), 7, unread);
        let unreceipted = cold_receiver(true, Some(ReceiverHome { receipt: None, ..home }), Some(runtime), 7, unread);
        let ordinary = cold_receiver(false, Some(ReceiverHome { receipt: Some(ReceiverReceipt { origin: None }), ..home }), Some(runtime), 7, unread);
        let ghost exact = attached is Qualified && resized is Absent && released is Absent
            && detached is Qualified && other is Contradicted && restarted is Contradicted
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

    #[allow(unused_imports)]
    use cma_core_store::create_rollback::cold_receiver_rules::*;

    /// The same inputs have one answer.
    proof fn receiver_marker_has_one_answer<D: Copy, Call4: Fn(D, D) -> bool>(
        detached: bool, observed: Option<D>, plain: D, journaled: D, same: Call4, one: ReceiverVerdict, other: ReceiverVerdict,
    )
        requires
            one_marker_form(observed, plain, journaled, same),
            receiver_marker_rule(detached, observed, plain, journaled, same, one),
            receiver_marker_rule(detached, observed, plain, journaled, same, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn receiver_parent_has_one_answer<S, E, Call1: FnOnce() -> Result<S, E>, Call2: FnOnce() -> Result<(S, bool), E>>(
        phase: OpExecPhase, read: Call1, read_rollback: Call2, one: Result<S, E>, other: Result<S, E>,
    )
        requires
            one_receiver_parent(phase, read, read_rollback),
            receiver_parent_rule(phase, read, read_rollback, one),
            receiver_parent_rule(phase, read, read_rollback, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn receiver_pool_matches_has_one_answer<Q, Call3: FnOnce(Q, Q) -> bool>(
        pool: Option<ReceiverPool<'_, Q>>, origin: ReceiverClaim<'_, Q>, generation: u64, same_request: Call3, one: bool, other: bool,
    )
        requires
            one_claim_comparison(pool, origin, generation, same_request),
            receiver_pool_rule(pool, origin, generation, same_request, one),
            receiver_pool_rule(pool, origin, generation, same_request, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn cold_receiver_has_one_answer<Q, Call4: FnOnce(Q, Q) -> bool>(
        detached: bool, home: Option<ReceiverHome<'_, Q>>, runtime: Option<ReceiverRuntime<'_>>, generation: u64, same_request: Call4, one: ReceiverVerdict, other: ReceiverVerdict,
    )
        requires
            one_receiver_comparison(detached, home, runtime, generation, same_request),
            cold_receiver_rule(detached, home, runtime, generation, same_request, one),
            cold_receiver_rule(detached, home, runtime, generation, same_request, other),
        ensures
            one == other,
    {
    }
}

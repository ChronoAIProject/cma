use cma_core_store::create_rollback::cold_receiver_rules::{
    cold_receiver, home_was_dispatched, receiver_marker, receiver_pool_matches, unqualified,
    HomeDispatchRead, ReceiverBinding, ReceiverClaim, ReceiverPool, ReceiverVerdict,
};
use vstd::prelude::*;

verus! {
    fn claim(sandbox_name: Option<&'static str>, runtime_generation: u64) -> (claim: ReceiverClaim<'static>)
        ensures claim == (ReceiverClaim { uid: "uid", name: "claim", sandbox_name, runtime_generation }),
    {
        ReceiverClaim { uid: "uid", name: "claim", sandbox_name, runtime_generation }
    }

    pub fn missing_proof_contradicts_only_a_detached_authority() {
        let detached = unqualified(true);
        let attached = unqualified(false);
        assert(detached is Contradicted && attached is Absent); // checks unqualified_receiver_rule with cold_receiver_client::missing_proof_contradicts_only_a_detached_authority in cold_receiver::a_receiver_needs_the_exact_marker_and_authority
    }

    pub fn a_foreign_marker_is_no_receiver() {
        let exact = receiver_marker(true, true);
        let attached = receiver_marker(false, false);
        let detached = receiver_marker(true, false);
        assert(exact is Qualified && attached is Absent && detached is Contradicted); // checks receiver_marker_rule with cold_receiver_client::a_foreign_marker_is_no_receiver in cold_receiver::a_receiver_needs_the_exact_marker_and_authority
    }

    pub fn a_held_claim_is_the_origin_claim() {
        let origin = claim(Some("member"), 7);
        let held = ReceiverPool { cleaned: false, cleanup_recorded: false, claim: Some(origin), request_matches: true };
        let exact = receiver_pool_matches(Some(held), origin, 7);
        let cleaning = receiver_pool_matches(Some(ReceiverPool { cleanup_recorded: true, ..held }), origin, 7);
        let unnamed = receiver_pool_matches(Some(ReceiverPool { claim: Some(claim(None, 7)), ..held }), origin, 7);
        let later = receiver_pool_matches(Some(held), origin, 8);
        let missing = receiver_pool_matches(None, origin, 7);
        assert(exact && !cleaning && !unnamed && !later && !missing); // checks receiver_pool_rule with cold_receiver_client::a_held_claim_is_the_origin_claim in cold_receiver::a_receiver_needs_the_exact_marker_and_authority
    }

    pub fn a_receiver_is_bound_to_this_create() {
        let origin = claim(Some("member"), 7);
        let held = ReceiverPool { cleaned: false, cleanup_recorded: false, claim: Some(origin), request_matches: true };
        let bound = ReceiverBinding { provision_generation: Some(7), boot_is_valid: true, home_is_valid: true, origin: Some(origin), pool: Some(held) };
        let attached = cold_receiver(false, Some(bound), 7);
        let detached = cold_receiver(true, Some(ReceiverBinding { pool: None, ..bound }), 7);
        let foreign = cold_receiver(true, Some(ReceiverBinding { origin: Some(claim(Some("member"), 6)), ..bound }), 7);
        let restarted = cold_receiver(false, Some(ReceiverBinding { boot_is_valid: false, ..bound }), 7);
        let unbound = cold_receiver(true, None, 7);
        let ordinary = cold_receiver(false, Some(ReceiverBinding { origin: None, ..bound }), 7);
        assert(attached is Qualified && detached is Qualified && foreign is Contradicted && restarted is Absent && unbound is Absent && ordinary is Absent); // checks cold_receiver_rule with cold_receiver_client::a_receiver_is_bound_to_this_create in cold_receiver::a_receiver_needs_the_exact_marker_and_authority
    }

    pub fn a_sent_home_request_has_its_exact_marker() {
        let missing = home_was_dispatched(HomeDispatchRead::Missing);
        let exact = home_was_dispatched(HomeDispatchRead::Marker { has_home: true, matches: true });
        let foreign = home_was_dispatched(HomeDispatchRead::Marker { has_home: true, matches: false });
        let unowned = home_was_dispatched(HomeDispatchRead::Marker { has_home: false, matches: true });
        let other = home_was_dispatched(HomeDispatchRead::Other);
        assert(missing == Ok::<bool, ()>(false) && exact == Ok::<bool, ()>(true) && foreign is Err && unowned is Err && other is Err); // checks home_dispatch_rule with cold_receiver_client::a_sent_home_request_has_its_exact_marker in cold_receiver::a_rollback_reads_both_forms_of_its_home_marker
    }
}

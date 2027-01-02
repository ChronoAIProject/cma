use super::sandbox_dispatch_rules::context_identity_except_expiry;
use cma_runtime_wire::owner_protocol::sandbox_owner_token_result;
use cma_sandbox_domain::lease::lease_facts;
use cma_sandbox_domain::placement::{bucket_assignment_result, WorkScope};

verus! {

pub open spec fn receiver_identity_admitted(claim: &OperationContext, observed: SandboxAuthorityObservation<'_>) -> bool {
    let lease = lease_facts(&claim.lease);
    match observed {
        SandboxAuthorityObservation::Receiver(observed) => {
            let token = observed.token;
            claim.owner_epoch > 0 && token.epoch == claim.owner_epoch
                && sandbox_owner_token_result(token, token.epoch > 0)
                && observed.handle@.len() > 0 && token.member@ == lease.4
                && token.sandbox@ == claim.sandbox_id.0@
        },
        SandboxAuthorityObservation::UndispatchedCreate => lease.1 is ProvisionSandbox
            && claim.quiescence_target matches QuiescenceTarget::Allocation { claim: None, controller: None, .. },
    }
}

pub open spec fn receiver_target_admitted(claim: &OperationContext, observed: SandboxAuthorityObservation<'_>) -> bool {
    let lease = lease_facts(&claim.lease);
    match observed {
        SandboxAuthorityObservation::Receiver(observed) => !(lease.1 is PauseSandbox)
            || (claim.quiescence_target matches QuiescenceTarget::RetainedRuntime { runtime_id, boot_id, home_identity }
                && observed.handle@ == runtime_id@ && observed.token.boot@ == boot_id@
                && observed.token.home@ == home_identity@ && observed.token.generation == claim.runtime_generation),
        SandboxAuthorityObservation::UndispatchedCreate => lease.1 is ProvisionSandbox
            && claim.quiescence_target matches QuiescenceTarget::Allocation { claim: None, controller: None, .. },
    }
}

pub open spec fn sandbox_authority_result(claim: &OperationContext, observed: SandboxAuthorityObservation<'_>, remaining_ns: Option<u128>, result: AuthorityDecision) -> bool {
    let eligible = receiver_identity_admitted(claim, observed);
    let allowed = remaining_ns matches Some(remaining) && remaining > 0 && receiver_target_admitted(claim, observed);
    &&& (result is Observe <==> eligible && remaining_ns is None)
    &&& (result is Authorize <==> eligible && allowed)
    &&& (result is Refuse <==> !eligible || (remaining_ns is Some && !allowed))
}

pub open spec fn scope_stage(exact: bool, placement: Option<bool>, result: AuthorityDecision) -> bool {
    &&& (result is Observe <==> exact && placement is None)
    &&& (result is Authorize <==> exact && (placement matches Some(placed) && placed))
    &&& (result is Refuse <==> !exact || (placement matches Some(placed) && !placed))
}

pub open spec fn scope_claim_result(expected: &OperationContext, observed: &OperationContext, placement: Option<bool>, result: AuthorityDecision) -> bool {
    scope_stage(context_identity_except_expiry(observed, expected), placement, result)
}

pub open spec fn scope_read_identity_result(placed: bool, claim: &OperationContext, candidate: &str, member: &str, result: bool) -> bool {
    result <==> placed && claim.sandbox_id.0@ == candidate@ && lease_facts(&claim.lease).4 == member@
}

pub open spec fn scope_renewed_read_result(expected: &OperationContext, observed: &OperationContext, placement: Option<bool>, result: AuthorityDecision) -> bool {
    let exact = context_identity_except_expiry(observed, expected) && lease_facts(&observed.lease).5 >= lease_facts(&expected.lease).5;
    scope_stage(exact, placement, result)
}

pub open spec fn scope_binding_result(expected_epoch: u64, committed_epoch: u64, binding: Option<bool>, result: AuthorityDecision) -> bool {
    &&& (result is Observe <==> expected_epoch != committed_epoch && binding is None)
    &&& (result is Authorize <==> expected_epoch == committed_epoch || (binding matches Some(matches) && matches))
    &&& (result is Refuse <==> expected_epoch != committed_epoch && (binding matches Some(matches) && !matches))
}

pub open spec fn scope_receiver_binding_result(expected: ReceiverBinding<'_>, observed: ReceiverBinding<'_>, placement: Option<bool>, result: AuthorityDecision) -> bool {
    let exact = (expected.handle@, expected.sandbox@, expected.generation, expected.boot@, expected.home@)
        == (observed.handle@, observed.sandbox@, observed.generation, observed.boot@, observed.home@);
    scope_stage(exact, placement, result)
}

pub open spec fn scope_entry_result(remaining_ns: u128, witness: Option<&str>, result: Option<Option<&str>>) -> bool {
    &&& (result is Some <==> remaining_ns > 0)
    &&& (remaining_ns > 0 ==> result == Some(witness))
}

pub open spec fn scope_assigns_shard_result(scope: &WorkScope<'_>, member: &str, shard: u16, canonical: u16, result: bool) -> bool {
    let identity = scope.member_instance_id@ == member@ && shard == canonical;
    &&& (!identity ==> !result)
    &&& (identity ==> bucket_assignment_result(scope.buckets@, shard, result))
}

pub open spec fn scope_completion_result<T>(observed: Option<Option<T>>, result: ScopeCompletion<T>) -> bool {
    &&& (result is PlacementEnded <==> observed is None)
    &&& (observed matches Some(output) ==> result == ScopeCompletion::Complete(output))
}

}
